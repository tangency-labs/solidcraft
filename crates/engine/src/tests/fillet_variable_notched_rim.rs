use super::*;

/// A 50 x 50 x 20 plate with a bore of radius 10 whose top edge has a notch 2 wide and 3 deep across
/// it, and the rest of that edge rounded from radius `a` at one side of the notch to `b` at the other.
fn rounded_rim(a: f64, b: f64) -> f64 {
    let x = -(99.0_f64).sqrt();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "axis": "Z", "radius": 10, "height": 30, "operation": "cut", "targets": ["B"]}));
    run(&mut s, "solid.box", json!({"corner": [-17, -1, 17], "length": 12, "width": 2, "height": 5, "operation": "cut", "targets": ["B"]}));
    run(
        &mut s,
        "solid.fillet",
        json!({"type": "variable", "radius": a, "radius2": b, "body": "B", "edges": [[6.824755168458302, -7.309084545317676, 20]], "start": [x, -1, 20]}),
    );
    volume(&mut s)
}

/// #38863: these were refused. Unrounded the plate holds 43674.714542 mm³ (the box less `2000 pi` less
/// the notch, 3 times the integral of `17 - (100 - y^2)^0.5` from y = -1 to 1). A round of radius r
/// takes, for each radian about the bore, `10 (1 - pi/4) r^2 + (5/6 - pi/4) r^3`, up to the notch's
/// walls. From 0.473 to 0.245 and from 1 to 0.5, r running with the angle, that leaves 43672.960160
/// (0.70.0 made 43672.9616) and 43666.957664; the ball's sections there lean off the bore's axis planes
/// by the slope of r, 0.004 and 0.008, so the volume may be off by that squared of what is taken, under
/// 0.001, and by what lies between those planes and the notch's walls.
#[test]
fn a_notched_bores_rim_is_rounded_with_a_radius_that_changes() {
    for (a, b, want, near) in [(0.473, 0.245, 43_672.960_160, 3e-3), (1.0, 0.5, 43_666.957_664, 3e-2)] {
        let got = rounded_rim(a, b);
        assert!((got - want).abs() < near, "{a} to {b}: {got}, want {want}");
    }
}
