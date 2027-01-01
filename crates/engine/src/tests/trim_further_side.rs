//! Surface Trim with Extend where the side of a folded sheet nearest the other surface can't be
//! continued to it (#42489): its other sides are still tried, as far as they can come down on it.

use super::*;

fn area(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{m}"));
    body["area_mm2"].as_f64().unwrap()
}

/// A sheet on two feet over a floor. The foot at x = -5 narrows from 6 at z = 10 to 0.4 at z = 1, so
/// its sides cross before z = 0; the one at x = 5 runs straight down. Only that one is continued:
/// the sheet is 10 × 6, (6 + 0.4) / 2 × 9 and 6 × 10, 148.8 mm², and the floor keeps x = −10…5
/// of its 2 mm, 30.
#[test]
fn a_foot_that_narrows_leaves_the_other_foot_to_reach_the_floor() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "STop", "plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[-5, 0], [5, 0], [5, 6], [-5, 6]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "STop", "body_name": "Top"}));
    run(&mut s, "sketch.create", json!({"name": "SNear", "plane": {"origin": [-5, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [6, 10], [3.2, 1], [2.8, 1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "SNear", "body_name": "Near"}));
    run(&mut s, "sketch.create", json!({"name": "SFar", "plane": {"origin": [5, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [6, 10], [6, 2], [0, 2]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "SFar", "body_name": "Far"}));
    run(&mut s, "surface.stitch", json!({"bodies": ["Top", "Near", "Far"], "allow_open": true}));
    run(&mut s, "sketch.create", json!({"name": "SFloor", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 2], [10, 2], [10, 4], [-10, 4]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "SFloor", "body_name": "Floor"}));
    run(&mut s, "surface.trim", json!({"body": "Top", "keep": [0, 3, 10], "keep_with": [0, 3, 0], "extend": true, "with": "Floor"}));
    assert!(rel(area(&mut s, "Top"), 148.8) < 1e-6, "{}", area(&mut s, "Top"));
    assert!(rel(area(&mut s, "Floor"), 30.0) < 1e-6, "{}", area(&mut s, "Floor"));
}

/// A straight leg and an arc over a floor. The arc ends nearest the floor, but its circle, about
/// (3.212, 5.892) with a radius of 3.842, never comes down to it; the straight leg does.
/// The sheet is 6 times the leg from (0, 8) to z = 0 and the arc, 144.033 mm²; the floor is 6 times
/// its width from the leg's foot, x = −4.178 · 8 / 3.984 = −8.390, to 0.581, 53.823.
#[test]
fn an_arc_that_never_comes_down_leaves_the_straight_leg_to_reach_the_floor() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "S1", "plane": {"origin": [0, 2, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-4.178, 4.016], [0, 8]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [3.212, 5.892], "start": [0, 8], "end": [6.223, 3.506], "clockwise": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S1", "distance": 6, "body_name": "Sheet", "curves": ["l1", "a1"]}));
    run(&mut s, "sketch.create", json!({"name": "S2", "plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-28, -4], "p1": [0.581, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S2", "body_name": "Floor"}));
    run(&mut s, "surface.trim", json!({"body": "Sheet", "with": "Floor", "keep": [-2.089, -1, 6.008], "keep_with": [-5.39, -1, 0], "extend": true}));
    assert!((area(&mut s, "Sheet") - 144.03).abs() < 5e-3, "{}", area(&mut s, "Sheet"));
    assert!((area(&mut s, "Floor") - 53.82).abs() < 5e-3, "{}", area(&mut s, "Floor"));
}

/// #42489: the free end of `B` runs level above `Base` and never comes down on it. The trim is
/// refused for its nearest side, and that end is not lengthened to its fold looking for the base.
#[test]
fn an_end_that_runs_level_above_the_base_is_refused_for_its_nearest_side() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "S1", "plane": {"origin": [0, 50, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [50, 4], "end": [100, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S1", "distance": 60, "body_name": "Base", "curves": ["a1"]}));
    run(&mut s, "sketch.create", json!({"name": "S2", "plane": {"origin": [0, 0, 6], "x_dir": [1, 0, 0], "y_dir": [0, 0.6, 0.8]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S2", "body_name": "A"}));
    run(&mut s, "sketch.create", json!({"name": "S3", "plane": {"origin": [20, 30, 6], "x_dir": [0, -1, 0], "y_dir": [1, 0, 0]}}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0.0, 0], [10.0, -1.5], [20.0, -2.0], [30.0, -1.5], [40.0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S3", "distance": 6, "body_name": "B", "curves": ["s1"]}));
    run(&mut s, "surface.trim", json!({"body": "B", "with": "A", "keep": [19, 25, 9.0], "keep_with": [5, 0.75, 7], "extend": true, "stitch": true}));
    let e = s
        .execute(
            "surface.trim",
            &json!({"body": "Base", "with": "B", "keep": [5, 40, 1], "keep_with": [[19, 25, 9.0], [5, 0.75, 7]], "extend": true, "stitch": true}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("can't be extended to meet the other one") && e.contains("their extensions part"), "{e}");
}
