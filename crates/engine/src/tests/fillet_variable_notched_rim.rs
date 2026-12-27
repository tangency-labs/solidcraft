use super::*;

/// A 50 x 50 x 20 plate with a bore of radius `bore` whose top edge has a notch across it, `2 half`
/// wide, 3 deep and out to x = `-out`, and the rest of that edge, through `at`, rounded from radius `a`
/// at one side of the notch to `b` at the other.
fn rounded_rim([bore, half, out]: [f64; 3], at: [f64; 2], a: f64, b: f64) -> f64 {
    let x = -(bore * bore - half * half).sqrt();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "axis": "Z", "radius": bore, "height": 30, "operation": "cut", "targets": ["B"]}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-out, -half, 17], "length": 12, "width": 2.0 * half, "height": 5, "operation": "cut", "targets": ["B"]}),
    );
    run(
        &mut s,
        "solid.fillet",
        json!({"type": "variable", "radius": a, "radius2": b, "body": "B", "edges": [[at[0], at[1], 20]], "start": [x, -half, 20]}),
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
        let got = rounded_rim([10.0, 1.0, 17.0], [6.824755168458302, -7.309084545317676], a, b);
        assert!((got - want).abs() < near, "{a} to {b}: {got}, want {want}");
    }
}

/// #38863: a rim that builds only with the slight corners of its radius left unsplit, as every round
/// was before those were split. The volume is worked out as above, for a bore of radius 14.75 and a
/// notch 7.32 wide, out to 21.3387: 36182.1018 unrounded, less the 4.6095 the round takes.
#[test]
fn a_wide_notchs_rim_is_rounded_with_a_radius_that_changes() {
    let got = rounded_rim([14.75, 3.66, 21.3387], [13.960908055074531, -4.759784267984746], 0.4002, 0.5931);
    assert!((got - 36_177.492_3).abs() < 3e-3, "{got}");
}

/// Two discs of radius `disc` and height 20 cut off at y = `-cut`, the rim rounded from `a` to `b`
/// mm, `r` running with the angle. For each radian the round takes
/// `disc (1 - pi/4) r^2 - (5/6 - pi/4) r^3`, and beyond the axis planes through the rim's ends what
/// lies up to the cut: at `p` from the axis the cut is `asin(cut / p) - asin(cut / disc)` further
/// round, and the round is `r - sqrt(r^2 - (r - (disc - p))^2)` deep. The first takes 5.859 in all; the
/// ball's sections lean off the axis planes, which makes it 5.855. With the law going straight on past
/// its fit from the first try it came out as 4.431, without a word. The second takes 2.259; 0.73.0
/// took 1.895, without a word.
#[test]
fn a_round_that_changes_along_a_cut_off_discs_rim_is_whole() {
    for (disc, cut, a, b) in [(5.967, 1.506, 1.4902, 0.7509), (4.601, -0.849, 0.2404, 1.4963)] {
        let past = f64::det_asin(cut / disc);
        let turn = PI + 2.0 * past;
        let q = PI / 4.0;
        let (squares, cubes) = ((a * a + a * b + b * b) / 3.0, (a + b) * (a * a + b * b) / 4.0);
        let mut want = turn * (disc * (1.0 - q) * squares - (5.0 / 6.0 - q) * cubes);
        for r in [a, b] {
            let n = 20_000;
            let step = r / f64::from(n);
            for i in 0..n {
                let x = (f64::from(i) + 0.5) * step;
                let deep = r - f64::sqrt(r * r - (r - x) * (r - x));
                want += (f64::det_asin(cut / (disc - x)) - past) * (disc - x) * deep * step;
            }
        }
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": disc, "height": 20, "body_name": "B"}));
        let away = json!({"corner": [-60, -120.0 - cut, -5], "length": 120, "width": 120, "height": 60, "operation": "cut", "targets": ["B"]});
        run(&mut s, "solid.box", away);
        let whole = volume(&mut s);
        let start = [f64::sqrt(disc * disc - cut * cut), -cut, 20.0];
        let round = json!({"type": "variable", "radius": a, "radius2": b, "body": "B", "edges": [[0, disc, 20]], "start": start});
        run(&mut s, "solid.fillet", round);
        let took = whole - volume(&mut s);
        assert!((took - want).abs() < 0.002 * want, "{took}, want {want}");
    }
}
