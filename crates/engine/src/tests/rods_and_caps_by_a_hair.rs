use super::*;

/// #38744: four rods of radius 2 and height 20 from about one point, turned a few degrees from
/// each other, their end caps up to 1.5e-4 mm apart, joined at once. The rim of one cap runs
/// 3.6e-5 mm inside the next for a tenth of a millimetre before it leaves it, and the join needs
/// that stretch. 520.29 mm³ is the volume from slices of the four rods, taken without the kernel.
#[test]
fn rods_whose_caps_cross_by_a_hair_join() {
    let mut s = Session::default();
    for (name, z, axis) in [
        ("B0", 24.089_944_456_064_625, [0.951_412_062_773_034_9, 0.307_920_585_232_554_3, 0.0]),
        ("B1", 24.089_913_485_678_988, [0.909_776_315_681_499_7, 0.415_098_850_185_104_84, 0.0]),
        ("B2", 24.089_980_697_199_07, [0.856_112_674_374_954_3, 0.516_789_211_163_084_7, 0.0]),
        ("B3", 24.090_058_447_286_548, [0.791_130_610_610_029_2, 0.611_647_248_792_800_9, 0.0]),
    ] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0.0, 0.0, z], "axis": axis, "radius": 2.0, "height": 20.0, "operation": "new", "body_name": name}),
        );
    }
    run(&mut s, "solid.combine", json!({"target": "B0", "tools": ["B1", "B2", "B3"], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    let got = volume(&mut s);
    assert!(rel(got, 520.29) < 1e-4, "{got}");
}

/// #37969: two upright cylinders that overlap by 4e-5 and 1e-3 mm, their end caps 2e-5 mm apart.
/// They share a sliver: two circular segments, each under `half width x overlap`, over the lower
/// height. The intersection came back as the whole first cylinder, its wall in several faces. It
/// must be the sliver or be refused.
#[test]
fn the_common_part_of_cylinders_overlapping_by_a_hair_is_never_a_whole_one() {
    for (a, b, h, hb, overlap, at) in
        [(6.134_f64, 6.75_f64, 15.06, 13.31, 4e-5, [300.0, 40.0, -7.0]), (673.764, 384.628, 519.12, 407.88, 1e-3, [0.0; 3])]
    {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": at, "axis": [0, 0, 1], "radius": a, "height": h, "body_name": "A"}));
        let beside = [at[0] + a + b - overlap, at[1], at[2] + 2e-5];
        run(&mut s, "solid.cylinder", json!({"base": beside, "axis": [0, 0, 1], "radius": b, "height": hb, "operation": "new", "body_name": "B"}));
        if s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).is_ok() {
            // Within the box around the lens of the two circles.
            let most = overlap * 2.0 * (2.0 * overlap * a.max(b)).sqrt() * hb;
            let got = volume(&mut s);
            assert!(got <= most * 1.01, "radius {a} and {b}: {got} mm³, at most {most}");
        }
    }
}
