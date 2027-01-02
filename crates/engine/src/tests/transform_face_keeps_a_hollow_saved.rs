use super::*;
use solidcraft_derive::json;

/// A 60 x 60 x 50 block with a closed hollow whose floor plan is an L: 24 x 10 and 12 x 12 in front
/// of its right half. The hollow is 12 high up to x = 4, and its top rises by a tenth from there to
/// its right wall at x = 16.
fn block_with_a_hollow() -> Session {
    let mut s = Session::default();
    let at = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut s, "sketch.create", json!({"plane": at(0.0)}));
    run(&mut s, "sketch.line", json!({"points": [[-8, 0], [4, 0], [4, -12], [16, -12], [16, 10], [-8, 10], [-8, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "operation": "new", "body_name": "Core"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 12], [4, 12], [24, 14], [24, 40], [-20, 40], [-20, 12]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 80, "direction": "symmetric", "operation": "new", "body_name": "Above"}));
    run(&mut s, "solid.combine", json!({"target": "Core", "tools": ["Above"], "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-30, -30, -20], "length": 60, "width": 60, "height": 50, "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Core"], "operation": "cut"}));
    s
}

const BLOCK: f64 = 60.0 * 60.0 * 50.0;
/// The L is 384 mm² and 12 high; over the 22 mm deep right half the rise adds 0.1 x 12² / 2 a mm.
const HOLLOW: f64 = 384.0 * 12.0 + 22.0 * 0.1 * 144.0 / 2.0;

/// Transform Face on a wall of a closed hollow never fills the hollow (#46738): the block came out as
/// if nothing had been cut from it, with no message. The wall at x = 4 moved 1 into the material and
/// the flat half of the top moved 1 down, where the sloped half takes it over from x = -6, either
/// give the body by hand or say why not, and then the block keeps its hollow. The wall at x = 16
/// has always moved right.
#[test]
fn a_moved_wall_never_fills_the_hollow_it_belongs_to() {
    for (face, by, hollow, builds) in [
        ([4.0, -6.0, 6.0], [-1.0, 0.0, 0.0], HOLLOW + 12.0 * 12.0, false),
        ([-2.0, 5.0, 12.0], [0.0, 0.0, -1.0], HOLLOW - 10.0 * (2.0 + 10.0 / 2.0), false),
        ([16.0, 0.0, 6.0], [1.0, 0.0, 0.0], HOLLOW + 22.0 * (13.2 + 13.3) / 2.0, true),
    ] {
        let mut s = block_with_a_hollow();
        let before = volume(&mut s);
        assert!(rel(before, BLOCK - HOLLOW) < 1e-9, "the block: {before}");
        let made = s.execute("solid.transform_face", &json!({"face": face, "translate": by}));
        let now = volume(&mut s);
        match made {
            Ok(_) => assert!(rel(now, BLOCK - hollow) < 1e-9, "{face:?} by {by:?}: {now}"),
            Err(e) => {
                let why = e.to_string();
                assert!(!builds && why.contains("hollow"), "{face:?} by {by:?}: {why}");
                assert!(rel(now, BLOCK - HOLLOW) < 1e-9, "{face:?} by {by:?}: {now}");
            }
        }
    }
}

/// A wall moved all the way across a closed hollow closes it, and just short of that it does not; a
/// second hollow stays (beside one the move by exactly 20 is refused, as it was before). The hollow
/// is 20 x 16 x 12 in a 70 x 60 x 50 block, the second 4 x 4 x 4.
#[test]
fn a_wall_moved_across_a_hollow_closes_it() {
    const SOLID: f64 = 70.0 * 60.0 * 50.0;
    let hollow = 20.0 * 16.0 * 12.0;
    for (second, by, left) in [(false, -19.0, 16.0 * 12.0), (false, -20.0, 0.0), (true, -20.5, 64.0)] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-20, -20, -20], "length": 70, "width": 60, "height": 50, "operation": "new", "body_name": "Block"}),
        );
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 16, "height": 12, "operation": "cut", "targets": ["Block"]}));
        if second {
            run(&mut s, "solid.box", json!({"corner": [30, 0, 0], "length": 4, "width": 4, "height": 4, "operation": "cut", "targets": ["Block"]}));
        }
        let before = volume(&mut s);
        let cut = hollow + if second { 64.0 } else { 0.0 };
        assert!(rel(before, SOLID - cut) < 1e-9, "the block: {before}");
        run(&mut s, "solid.transform_face", json!({"face": [20, 8, 6], "translate": [by, 0, 0]}));
        let now = volume(&mut s);
        assert!(rel(now, SOLID - left) < 1e-9, "second {second}, by {by}: {now}");
    }
}

/// The same for a hollow with two of its upright edges rounded by 3: its flat wall at x = 20 is 13
/// wide, and moved across it still closes all 16 of the hollow.
#[test]
fn a_wall_moved_across_a_rounded_hollow_closes_it() {
    const SOLID: f64 = 70.0 * 60.0 * 50.0;
    let rounds = 2.0 * (9.0 - std::f64::consts::PI * 9.0 / 4.0) * 12.0;
    for by in [-20.0, -20.5] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-20, -20, -20], "length": 70, "width": 60, "height": 50, "operation": "new", "body_name": "Block"}),
        );
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 16, "height": 12, "operation": "new", "body_name": "Hollow"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 6], [20, 16, 6]], "radius": 3}));
        run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Hollow"], "operation": "cut"}));
        let before = volume(&mut s);
        assert!(rel(before, SOLID - 20.0 * 16.0 * 12.0 + rounds) < 1e-9, "the block: {before}");
        run(&mut s, "solid.transform_face", json!({"face": [20, 6, 6], "translate": [by, 0, 0]}));
        let now = volume(&mut s);
        assert!(rel(now, SOLID) < 1e-9, "by {by}: {now}");
    }
}

/// A block 80 x 80 x 70 with a hollow in it that stands askew, turned by 40 or by 33 and 21 degrees:
/// `make` draws the body `Hollow`, and is given where a point of it lies, by its own axes.
fn block_round_an_askew_hollow(turn: [f64; 2], make: impl FnOnce(&mut Session, &dyn Fn([f64; 3]) -> [f64; 3])) -> Session {
    let [(sin, cos), (slant, straight)] = turn.map(|degrees| degrees.to_radians().sin_cos());
    let at = |[x, y, z]: [f64; 3]| {
        let along = x * straight - y * slant;
        [along * cos + z * sin, x * slant + y * straight, z * cos - along * sin]
    };
    let mut s = Session::default();
    make(&mut s, &at);
    let block = json!({"corner": [-40, -40, -30], "length": 80, "width": 80, "height": 70, "operation": "new", "body_name": "Block"});
    run(&mut s, "solid.box", block);
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Hollow"], "operation": "cut"}));
    s
}

/// Open a sketch on the hollow's cross plane `z` over its bottom.
fn sketch_across(s: &mut Session, at: &dyn Fn([f64; 3]) -> [f64; 3], z: f64, name: &str) {
    let (x, y) = (at([1.0, 0.0, 0.0]), at([0.0, 1.0, 0.0]));
    run(s, "sketch.create", json!({"plane": {"origin": at([0.0, 0.0, z]), "x_dir": x, "y_dir": y}, "name": name}));
}

/// The same where the hollow is round at its corners and stands askew in the block: 12 x 10 and 10
/// high, its upright edges rounded by 2 (with the top's rounds the corners are parts of balls), by 3
/// (parts of rings) or by 1, and its top edges by 2, or by 2.5 over the corners of 1. Its flat bottom
/// moved up by just more than its height closes it.
#[test]
fn a_bottom_moved_through_a_turned_hollow_with_round_corners_closes_it() {
    const SOLID: f64 = 80.0 * 80.0 * 70.0;
    // the cross section `w` in from the walls has corners round by `corner` - w, or sharp ones; over
    // the top's rounds w = `top` (1 - cos a) at the height `top` sin a over their foot
    let hollow = |corner: f64, top: f64| {
        let plan = |w: f64| (12.0 - 2.0 * w) * (10.0 - 2.0 * w) - (4.0 - std::f64::consts::PI) * (corner - w).max(0.0).powi(2);
        let steps = 20_000;
        let step = std::f64::consts::FRAC_PI_2 / f64::from(steps);
        let slice = |i: i32| {
            let a = (f64::from(i) + 0.5) * step;
            plan(top * (1.0 - a.cos())) * top * a.cos() * step
        };
        plan(0.0) * (10.0 - top) + (0..steps).map(slice).sum::<f64>()
    };
    for (turn, corner, top) in [([40.0, 0.0], 2.0, 2.0), ([33.0, 21.0], 2.0, 2.0), ([40.0, 0.0], 3.0, 2.0), ([40.0, 0.0], 1.0, 2.5)] {
        // (under the wider round a move by 11 is refused, before this change too)
        let moves: &[f64] = if corner < top { &[10.01, 10.2] } else { &[10.01, 10.2, 11.0] };
        for &by in moves {
            let what = format!("corners of {corner} under {top}, turned by {turn:?}, by {by}");
            let mut up = [0.0; 3];
            let mut s = block_round_an_askew_hollow(turn, |s, at| {
                sketch_across(s, at, 0.0, "Plan");
                run(s, "sketch.line", json!({"points": [[-6, -5], [6, -5], [6, 5], [-6, 5]], "closed": true}));
                run(s, "sketch.finish", json!({}));
                run(s, "solid.extrude", json!({"distance": 10, "operation": "new", "body_name": "Hollow"}));
                let sides = [[6.0, 0.0, 10.0], [-6.0, 0.0, 10.0], [0.0, 5.0, 10.0], [0.0, -5.0, 10.0]].map(at);
                let signs = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)];
                let upright = signs.map(|(x, y)| at([x * 6.0, y * 5.0, 5.0]));
                if corner == top {
                    run(s, "solid.fillet", json!({"edges": [sides, upright].concat(), "radius": top}));
                } else {
                    run(s, "solid.fillet", json!({"edges": upright, "radius": corner}));
                    let arc = corner * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
                    let arcs = signs.map(|(x, y)| at([x * (6.0 - arc), y * (5.0 - arc), 10.0]));
                    run(s, "solid.fillet", json!({"edges": [sides, arcs].concat(), "radius": top}));
                }
                up = at([0.0, 0.0, by]);
            });
            let before = volume(&mut s);
            // (a round wider than the corner it runs over leaves the corner's own shape to the kernel)
            let near = if corner < top { 1e-5 } else { 1e-9 };
            assert!(rel(before, SOLID - hollow(corner, top)) < near, "{what}, the block: {before}");
            run(&mut s, "solid.transform_face", json!({"face": [0, 0, 0], "translate": up}));
            let now = volume(&mut s);
            assert!(rel(now, SOLID) < 1e-9, "{what}: {now}");
        }
    }
}

/// The same with free-form walls, a loft from 12 x 10 at the bottom to a circle of radius 4 at the
/// top, 10 higher. (Moved by 11 it is refused, before this change too, for the walls can't follow.)
#[test]
fn a_bottom_moved_through_a_turned_lofted_hollow_closes_it() {
    const SOLID: f64 = 80.0 * 80.0 * 70.0;
    for by in [10.01, 10.2] {
        let mut up = [0.0; 3];
        let mut s = block_round_an_askew_hollow([40.0, 0.0], |s, at| {
            sketch_across(s, at, 0.0, "A");
            run(s, "sketch.line", json!({"points": [[-6, -5], [6, -5], [6, 5], [-6, 5]], "closed": true}));
            run(s, "sketch.finish", json!({}));
            sketch_across(s, at, 10.0, "B");
            run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
            run(s, "sketch.finish", json!({}));
            run(s, "solid.loft", json!({"sections": [{"sketch": "A"}, {"sketch": "B"}], "operation": "new", "body_name": "Hollow"}));
            up = at([0.0, 0.0, by]);
        });
        // (no cross section of the hollow is smaller than the circle)
        let before = volume(&mut s);
        assert!(before < SOLID - 160.0 * std::f64::consts::PI, "the block: {before}");
        run(&mut s, "solid.transform_face", json!({"face": [0, 0, 0], "translate": up}));
        let now = volume(&mut s);
        assert!(rel(now, SOLID) < 1e-9, "by {by}: {now}");
    }
}

/// A round hollow closes the same way, with Offset Face as with Transform Face: its top moved down by
/// all of its height of 12 leaves none of it, and by 11.99 a disc of 0.01.
#[test]
fn a_round_hollow_closes_when_its_top_reaches_its_bottom() {
    const SOLID: f64 = 70.0 * 60.0 * 50.0;
    let disc = std::f64::consts::PI * 64.0;
    for (by, left) in [(11.99, 0.01 * disc), (12.0, 0.0)] {
        for offset in [false, true] {
            let mut s = Session::default();
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-20, -20, -20], "length": 70, "width": 60, "height": 50, "operation": "new", "body_name": "Block"}),
            );
            run(&mut s, "solid.cylinder", json!({"base": [10, 8, 0], "radius": 8, "height": 12, "operation": "cut", "targets": ["Block"]}));
            let before = volume(&mut s);
            assert!(rel(before, SOLID - 12.0 * disc) < 1e-9, "the block: {before}");
            if offset {
                run(&mut s, "solid.offset_face", json!({"faces": [[10, 8, 12]], "distance": by}));
            } else {
                run(&mut s, "solid.transform_face", json!({"face": [10, 8, 12], "translate": [0, 0, -by]}));
            }
            let now = volume(&mut s);
            assert!(rel(now, SOLID - left) < 1e-9, "offset {offset}, by {by}: {now}");
        }
    }
}
