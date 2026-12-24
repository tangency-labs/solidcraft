use super::*;

/// The volume and face count of the design's one body.
fn measured(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap())
}

/// `box-near-rounded-bore-0.69.0.sc`, saved by the 0.69.0 release CLI: a tube (radius 15, bore
/// 7.5, z -27.5 to 0) with both rims of the bore rounded by 1, less a box over the bottom rim
/// whose side y = 7.49999998 stops 2e-8 short of the bore. The box leaves the bore there, so it
/// takes two separate pieces out of the tube, one on each side of x = 0. 0.69.0 took out only one
/// of them, without an error.
///
/// The volume, with R(z) the bore's radius at the height z: 7.5, and on the round
/// 8.5 - sqrt(1 - t^2) at t from 0 to 1 into it. The tube is
/// `27.5 pi (15^2 - 7.5^2) - 2 (integral of pi (R^2 - 7.5^2) dt)` = 14558.125290355, and the box
/// takes the integral over its height, from the tube's bottom to z = -24.183373468777877, of the
/// part of its rectangle outside the circle R(z), 57.503976953.
///
/// Opened, the saved body is shown, the rebuild says it came out differently and keeps it, and
/// after Undo the body has both pieces taken out.
#[test]
fn a_cut_beside_a_rounded_bore_saved_by_0_69_0_takes_out_both_pieces() {
    let (saved, right) = (14504.099264390, 14500.621313402);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/box-near-rounded-bore-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let shown = measured(&mut opened);
    assert!(rel(shown.0, saved) < 1e-9 && shown.1 == 10, "shown as 0.69.0 saved it: {shown:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = measured(&mut opened);
    assert!(rel(kept.0, saved) < 1e-9 && kept.1 == 10, "kept as saved: {kept:?}");
    run(&mut opened, "edit.undo", json!({}));
    let now = measured(&mut opened);
    assert!(rel(now.0, right) < 1e-9 && now.1 == 12, "{now:?} against {right}: {said}");
}

/// #34746: a tube (radius 16, bore 12, height 10, both rims of the bore rounded 0.3) less a box
/// that begins 0.593 beside the bore's nearest point and whose side stops 4.5e-10 short of it. It
/// was refused with `Bad CurveCusp` while the check of a span judged another curve than the one drawn.
///
/// The volume, with R(z) the bore's radius at the height z (12, and 12.3 - sqrt(0.09 - (0.3 - t)^2)
/// at t from 0 to 0.3 into a rim): the tube, 3515.655000490, less the integral over the height of
/// the part of the box's rectangle between the circles R(z) and 16, 247.916083709.
#[test]
fn a_box_beginning_beside_a_rounded_bore_s_nearest_point_is_cut_out() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 16, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -5], "axis": [0, 0, 1], "radius": 12, "height": 20, "operation": "cut", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[-12, 0, 10], [-12, 0, 0]], "radius": 0.3}));
    let size = json!({"corner": [-0.5931276746102196, 8, -1.0], "length": 20, "width": 3.9999999995481015, "height": 12.0, "body_name": "B"});
    run(&mut s, "solid.box", size);
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
    let (got, want) = (measured(&mut s).0, 3267.738916780);
    assert!(rel(got, want) < 1e-6, "{got} against {want}");
}

/// `box-near-rounded-bore-0.70.0.sc`, saved by the 0.70.0 release CLI: a tube (radius
/// 9.662633304877374, bore 5, height 20) with both rims of the bore rounded by 1, less a box over
/// its whole height whose side stops 5.3e-8 short of the bore. The round's edge crosses the side
/// at two points 1.5e-3 apart, of which the solve gave one, and 0.70.0 took out only the smaller
/// of the two pieces, without an error (tangency-labs/solidcraft#38099).
///
/// The volume, as for the design above: the tube, 4281.506574043, less the box's part of it,
/// 52.891527147.
///
/// Opened, the saved body is shown, the rebuild says it came out differently and keeps it, and
/// after Undo the body has both pieces taken out.
#[test]
fn a_cut_beside_a_rounded_bore_saved_by_0_70_0_takes_out_both_pieces() {
    let (saved, right) = (4276.873228477, 4228.615046896);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/box-near-rounded-bore-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let shown = measured(&mut opened).0;
    assert!(rel(shown, saved) < 1e-9, "shown as 0.70.0 saved it: {shown}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = measured(&mut opened).0;
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let now = measured(&mut opened).0;
    assert!(rel(now, right) < 1e-9, "{now} against {right}: {said}");
}

/// tangency-labs/solidcraft#38099: a box that begins a few hundredths beside the bore's nearest
/// point, with its side just short of it, is cut out of the tube. The first four had built, and
/// are refused where the two crossing curves beside that point are told apart (#34746): they are
/// done again without it. The next two were refused before, and build with it once no edge of the
/// bore is copied onto the side. With both crossings of the round's edge given, the last left the
/// smaller of its two pieces standing, 0.0155 mm³, and passed every check: a face of the piece had
/// the class of the wrong side, which another of its edges contradicts, so it is done again with
/// one crossing.
///
/// The volumes are worked out as for the designs above.
#[test]
fn a_box_corner_beside_a_rounded_bore_s_nearest_point_still_cuts() {
    // the tube's radius, bore, rounds and height; the box's corner and size; the volume
    let cuts = [
        ([7.0, 3.0, 1.5, 10.0], [-0.016676793280963685, -1.0, 4.0], [11.0, 3.9999999978663086, 8.0], 1134.936945636),
        ([7.0, 3.0, 0.3, 10.0], [-0.018982686553620558, -1.0, 4.0], [11.0, 3.999999929756554, 8.0], 1152.180902370),
        ([9.0, 5.0, 0.3, 10.0], [-0.02289844210496014, 1.0, -1.0], [13.0, 3.9999999913706685, 5.0], 1682.525526629),
        ([16.0, 12.0, 0.3, 10.0], [-0.03092346124401098, 8.0, -1.0], [20.0, 3.9999999910852684, 5.0], 3416.534570565),
        (
            [20.145385816758377, 12.0, 1.0, 27.5],
            [-0.09408310561540682, 4.716254513772087, 14.010773320605004],
            [22.609328552005416, 7.283745344241899, 14.489226679394996],
            21586.586111870,
        ),
        (
            [10.163504763491826, 5.0, 1.5, 20.0],
            [-6.987114904752595, 2.813150235928767, -1.0],
            [7.013074875494621, 2.186849734011914, 13.280123775148013],
            4779.295646654,
        ),
        (
            [12.934597566208545, 7.862, 1.873, 27.5],
            [-5.985077211956538, 3.4011608780204696, -1.0],
            [6.297537234346524, 4.460838543367429, 29.5],
            8902.948930379,
        ),
    ];
    for ([outer, bore, round, height], corner, [length, width, tall], want) in cuts {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": outer, "height": height, "body_name": "A"}));
        let hole = json!({"base": [0, 0, -5], "axis": [0, 0, 1], "radius": bore, "height": height + 10.0, "operation": "cut", "targets": ["A"]});
        run(&mut s, "solid.cylinder", hole);
        run(&mut s, "solid.fillet", json!({"edges": [[-bore, 0, height], [-bore, 0, 0]], "radius": round}));
        run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": tall, "body_name": "B"}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
        let got = measured(&mut s).0;
        assert!((got - want).abs() < 1e-5, "bore {bore}, box from {corner:?}: {got} against {want}");
    }
}
