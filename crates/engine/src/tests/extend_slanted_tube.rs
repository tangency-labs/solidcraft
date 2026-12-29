use super::*;
use std::f64::consts::PI;

/// The tube `S` of radius 10 about z over the xy plane, cut off at the plane z = 22 − `slope` x.
fn tube(slope: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "A", "plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "A", "distance": 60, "body_name": "S"}));
    let plane = json!({"origin": [0, 0, 22], "normal": [slope, 0, 1]});
    run(&mut s, "surface.trim", json!({"body": "S", "plane": plane, "keep": on(1.0)}));
    s
}

/// The point of the tube `z` up, 2 radians round.
fn on(z: f64) -> [f64; 3] {
    [-4.161_468_365, 9.092_974_268, z]
}

fn area(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    m["bodies"][0]["area_mm2"].as_f64().unwrap()
}

fn assert_area(s: &mut Session, name: &str, want: f64) {
    let got = area(s, name);
    assert!(rel(got, want) < 1e-6, "{name}: {got}, not {want}");
}

/// The slanted rim up to z = 35, which releases to 0.76.0 refuse, and the flat rim at the seam's other end
/// 5 further, in either order: 2 π 10 (35 + 5). The flat rim's distance edited to 7, and undone.
#[test]
fn a_tube_cut_at_a_slant_is_extended_at_both_its_rims() {
    let up = json!({"body": "S", "edges": [on(22.0 + 4.161_468_365)], "up_to": {"origin": [0, 0, 35], "normal": [0, 0, 1]}, "name": "Up"});
    let down = json!({"body": "S", "edges": [on(0.0)], "distance": 5, "name": "Down"});
    for (order, first) in [([&up, &down], 35.0), ([&down, &up], 27.0)] {
        let mut s = tube(1.0);
        assert_area(&mut s, "S", 440.0 * PI);
        run(&mut s, "surface.extend", order[0].clone());
        assert_area(&mut s, "S", 20.0 * PI * first);
        run(&mut s, "surface.extend", order[1].clone());
        assert_area(&mut s, "S", 800.0 * PI);
        run(&mut s, "timeline.edit", json!({"feature": "Down", "set": {"distance": 7}}));
        assert_area(&mut s, "S", 840.0 * PI);
        run(&mut s, "edit.undo", json!({}));
        assert_area(&mut s, "S", 800.0 * PI);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    }
}

/// A 60 square at z = 30 and the tube trim each other and extend. Cut at slope 0.6 the tube's rim is all
/// below the square, 16 to 28 up: releases to 0.76.0 refuse it, now it is extended to it, 2 π 10 · 30. At
/// slope 1 the rim is 12 to 32 up. Those releases build that and leave the rim as it is, so it stays so:
/// 10 ∫ min(30, 22 − 10 cos t) dt = 440 π − 10 (20 sin a − 16 a), cos a = 0.8. The square loses its disc.
#[test]
fn a_trim_the_releases_build_beside_a_slanted_rim_stays_as_they_build_it() {
    let a = cad_geom::det::acos(0.8);
    for (slope, tube_area) in [(0.6, 600.0 * PI), (1.0, 440.0 * PI - 10.0 * (20.0 * 0.6 - 16.0 * a))] {
        let mut s = tube(slope);
        run(&mut s, "sketch.create", json!({"name": "F", "plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[-30, -30], [30, -30], [30, 30], [-30, 30]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "F", "body_name": "F"}));
        run(&mut s, "surface.trim", json!({"body": "F", "with": "S", "keep": [25, 25, 30], "keep_with": on(1.0), "extend": true}));
        assert_area(&mut s, "S", tube_area);
        assert_area(&mut s, "F", 3600.0 - 100.0 * PI);
    }
}
