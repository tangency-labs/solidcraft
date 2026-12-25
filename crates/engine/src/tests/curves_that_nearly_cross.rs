use super::*;

/// The volume of the design's solids, `count` of them and all closed.
fn volume_of(s: &mut Session, count: usize) -> f64 {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(s, "inspect.measure", json!({}));
    let solids = m["bodies"].as_array().unwrap();
    assert_eq!(solids.len(), count);
    assert!(solids.iter().all(|b| b["closed"] == true));
    solids.iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum()
}

fn near(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() < rel * want, "{got}, want {want}");
}

/// #39943: a plate 90 x 40 x 5 with a hole of radius 7, both rims rounded by 1, in common with a box
/// whose side ends 1e-6 past the hole's wall. The box's side and the rounded wall meet along two
/// curves that pass each other within that, and the sliver between them was refused. The volume is
/// the box's part of the plate less the hole's area under it, integrated over the height. The hole parts
/// it into two solids.
#[test]
fn a_box_side_a_hair_past_a_rounded_hole_intersects_the_plate() {
    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "SA"})),
        ("sketch.line", json!({"points": [[-45, -20], [45, -20], [45, 20], [-45, 20], [-45, -20]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SA", "distance": 5, "operation": "new", "body_name": "A"})),
        ("solid.cylinder", json!({"base": [0, 0, -5], "axis": "Z", "radius": 7, "height": 15, "operation": "cut", "targets": ["A"]})),
        ("solid.fillet", json!({"edges": [[-7, 0, 5], [-7, 0, 0]], "radius": 1})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, -2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "SB"})),
        ("sketch.line", json!({"points": [[-45.3, 0], [8.1, 0], [8.1, 7.000001], [-45.3, 7.000001], [-45.3, 0]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SB", "distance": 9, "operation": "new", "body_name": "B"})),
        ("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "intersect"})),
    ] {
        run(&mut s, command, params);
    }
    near(volume_of(&mut s, 2), 1465.319772, 1e-6);
}

/// #39943: two cylinders of nearly one radius that cross at 16.6 degrees, joined: what both hold less
/// what is in common, 299.95454984, which the same two intersected give.
#[test]
fn two_cylinders_of_nearly_one_radius_join() {
    let mut s = Session::default();
    let (ra, rb, h) = (2.638, 2.637961502071782, 21.104);
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, -10.552], "axis": [0, 0, 1], "radius": ra, "height": h, "operation": "new", "body_name": "A"}),
    );
    let (base, axis) = ([-3.0235918166289957, -4.277080436412776e-05, -10.109529985435236], [0.28654205995346815, 0.0, 0.958067663517365]);
    run(&mut s, "solid.cylinder", json!({"base": base, "axis": axis, "radius": rb, "height": h, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    near(volume_of(&mut s, 1), std::f64::consts::PI * h * (ra * ra + rb * rb) - 299.95454984, 1e-6);
}

/// A post with a side boss, its foot rounded by 2 and both rims by 2.8, shelled through the boss's
/// end, walls 0.5 and 1.5. The shell's volume is the post's less its cavity's: the post drawn that
/// much smaller, its foot's round that much larger.
#[test]
fn a_rounded_post_with_a_side_boss_shells() {
    let post = |s: &mut Session, t: f64| {
        let (r, boss) = (10.0 - t, 5.8 - t);
        run(
            s,
            "solid.cylinder",
            json!({"base": [0, 0, t], "axis": [0, 0, 1], "radius": r, "height": 20.0 - 2.0 * t, "operation": "new", "body_name": "A"}),
        );
        run(
            s,
            "solid.cylinder",
            json!({"base": [0, 0, 10], "axis": [0, -1, 0], "radius": boss, "height": 20, "operation": "join", "targets": ["A"]}),
        );
        run(s, "solid.fillet", json!({"edges": [[0, -r, 10.0 + boss]], "radius": 2.0 + t}));
        run(s, "solid.fillet", json!({"edges": [[-0.8 * r, 0.6 * r, 20.0 - t], [-0.8 * r, 0.6 * r, t]], "radius": 2.8 - t}));
        volume_of(s, 1)
    };
    for wall in [0.5, 1.5] {
        let mut s = Session::default();
        let whole = post(&mut s, 0.0);
        let cavity = post(&mut Session::default(), wall);
        run(&mut s, "solid.shell", json!({"faces": [[0, -20, 10]], "thickness": wall}));
        near(volume_of(&mut s, 1), whole - cavity, 1e-4);
    }
}

/// A post of height 22.819 with a side boss, its foot rounded by 3.331: the bottom rim is rounded by
/// 3.322. What that takes off is a fillet's section, turned round the axis: the corner's square less
/// a quarter disc, each with its centroid.
#[test]
fn the_bottom_rim_of_a_post_with_a_side_boss_is_rounded() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 22.819, "operation": "new", "body_name": "A"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 11.4095], "axis": [0, -1, 0], "radius": 4.91, "height": 20, "operation": "join", "targets": ["A"]}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[0, -10, 16.3195]], "radius": 3.331}));
    let before = volume_of(&mut s, 1);
    run(&mut s, "solid.fillet", json!({"edges": [[-8, 6, 0]], "radius": 3.322}));
    let (pi, r): (f64, f64) = (std::f64::consts::PI, 3.322);
    let square = r * r * (10.0 - r / 2.0);
    let disc = pi * r * r / 4.0 * (10.0 - r + 4.0 * r / (3.0 * pi));
    near(before - volume_of(&mut s, 1), 2.0 * pi * (square - disc), 1e-4);
}
