use super::*;
use solidcraft_derive::json;

/// The volumes of the design's bodies, by name.
fn volumes(s: &mut Session) -> Vec<(String, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap())).collect()
}

/// Whether `op` of `A` and `B` gives one body of `want` mm3, or is refused with the design left as
/// it was: never another volume without a message.
fn right_or_refused(s: &mut Session, op: &str, want: f64) {
    let before = volumes(s);
    let done = s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": op}));
    let after = volumes(s);
    match done {
        Ok(_) => assert!(after.len() == 1 && (after[0].1 - want).abs() < 1e-5, "{op}: {after:?}, not {want}"),
        Err(e) => {
            assert_eq!(after, before, "{op}: the design is as it was: {e}");
            assert!(e.to_string().contains("a separate piece of one body was put on the wrong side"), "{op}: says what is wrong: {e}");
        }
    }
}

/// tangency-labs/solidcraft#39067: a tube with both rims of its bore rounded by 0.3 and a box whose
/// side stops 1.7e-7 short of the bore's wall. The box covers a piece of the tube on either side of
/// the bore's nearest point, and 0.71.0 kept only one of them in the intersection, 207.554 of
/// 354.256211008 (worked out by integrating the exact sections), without a message.
///
/// Both pieces are there, as two bodies. The box's side at 7.499999829 meets the bore of
/// 7.5 at 0.0016 mm to either side of its nearest point (the root of 7.5^2 - 7.499999829^2), so
/// 0.0032 mm part them, far over the resolution of 0.00001 mm.
#[test]
fn an_intersection_beside_a_rounded_bore_never_loses_a_piece() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 13.982509917284993, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -5], "axis": "Z", "radius": 7.5, "height": 30, "operation": "cut", "targets": ["A"]}));
    let rims = [[-4.284303031468855, 6.1558709809861005, 20.0], [-4.284303031468855, 6.1558709809861005, 0.0]];
    run(&mut s, "solid.fillet", json!({"edges": rims, "radius": 0.3}));
    let plane =
        json!({"origin": [0, 0, -1], "x_dir": [0.5712404041958473, -0.8207827974648134, 0], "y_dir": [0.8207827974648134, 0.5712404041958473, 0]});
    run(&mut s, "sketch.create", json!({"name": "S", "plane": plane}));
    let (x0, x1, y0, y1) = (-8.58282430714188, 10.104739546618422, 3.1024231381745526, 7.499999828891064);
    run(&mut s, "sketch.line", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10.092232172290965, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "intersect"}));
    // (#41541) both pieces, one body each
    let after = volumes(&mut s);
    let sum: f64 = after.iter().map(|(_, v)| v).sum();
    assert!(after.len() == 2 && (sum - 354.256211008).abs() < 1e-5, "{after:?}");
}

/// The same with a bore of radius 12 rounded by 1.541 and a box side 1.5e-7 past its wall. The
/// intersection kept 39.402 of 216.818147621 and the cut left 18848.539 for 18671.123700403 (both
/// worked out by integrating the exact sections), each without a message.
#[test]
fn a_cut_and_an_intersection_past_a_rounded_bore_never_lose_a_piece() {
    for (op, want) in [("cut", 18671.123700403), ("intersect", 216.818147621)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 19.06675507115564, "height": 27.5, "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -5], "axis": "Z", "radius": 12, "height": 37.5, "operation": "cut", "targets": ["A"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[-12, 0, 27.5], [-12, 0, 0]], "radius": 1.541}));
        let plane = json!({"origin": [0, 0, 16.71377737392017], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        run(&mut s, "sketch.create", json!({"name": "S", "plane": plane}));
        let (x0, x1, y0, y1) = (-6.417227076070317, 10.764743664234437, 8.696142507294066, 12.000000151942773);
        run(&mut s, "sketch.line", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 11.78622262607983, "operation": "new", "body_name": "B"}));
        right_or_refused(&mut s, op, want);
    }
}

/// A cylinder of radius 7.006 cut by one 0.00003 thinner that crosses it at 70 degrees: the two
/// curves they cross in all but meet, and an edge of the cut runs back over another. A step off it
/// crosses both, which is no sign of a lost piece: the cut is right, and stays built.
/// The volume is 2 * 3650.194647, the two pieces left.
#[test]
fn a_cut_whose_edges_run_over_each_other_is_not_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 30], "axis": [0, 0, -1], "radius": 7.006, "height": 60, "body_name": "A"}));
    let (base, axis) =
        ([-27.762491621559832, 4.895309833651904, 10.260604299770065], [0.9254165783983233, -0.16317591116653518, -0.3420201433256688]);
    run(&mut s, "solid.cylinder", json!({"base": base, "axis": axis, "radius": 7.0059700000000005, "height": 60, "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
    let after = volumes(&mut s);
    assert!(after.len() == 1 && (after[0].1 - 7300.389295).abs() < 1e-4, "{after:?}");
}

/// `lost-piece-beside-rounded-bore-0.71.0.sc`: the intersection above, saved by the 0.71.0 release
/// CLI with the one piece it kept. Opened, that is shown and kept, and the rebuild adds the piece
/// that was lost and says so.
///
/// The saved piece can't be verified here, so it is kept with those words, and Undo shows the rebuild,
/// whole. The lost piece is shown beside it all the same, as `main` does (decision 247).
#[test]
fn an_intersection_0_71_0_saved_with_a_lost_piece_is_shown_as_saved_and_reported() {
    let saved = 207.55407385067633;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/lost-piece-beside-rounded-bore-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    let shown = volumes(&mut s);
    assert!(shown.len() == 1 && (shown[0].1 - saved).abs() < 1e-6, "shown as 0.71.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    let kept = volumes(&mut s);
    assert!(kept.iter().any(|(_, v)| (v - saved).abs() < 1e-6), "the saved body is kept: {kept:?}, {said}");
    let sum: f64 = kept.iter().map(|(_, v)| v).sum();
    assert!(kept.len() == 2 && (sum - 354.256211008).abs() < 1e-5, "the lost piece is there: {kept:?}, {said}");
    assert!(said.contains("A (1) (146.702 mm³) was not in the design when it was saved"), "{said} | {kept:?}");
    assert!(said.contains("Kept A Saved Model") && said.contains("could not be verified") && said.contains("Undo shows the rebuild"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volumes(&mut s);
    assert!(rebuilt.len() == 2 && (rebuilt.iter().map(|(_, v)| v).sum::<f64>() - 354.256211008).abs() < 1e-5, "both pieces: {rebuilt:?}");
}

/// The other operations of this kind that came out wrong without a message before #39477: a tube
/// with its bore's upper rim or both rims rounded, and a box whose side runs `past` the bore's wall
/// (short of it where negative). Found among 7,060 random ones, up to 177 mm3 off. The volumes are
/// integrated from the exact sections, without the kernel.
///
/// Each part: `[bore radius, outer radius, round, height, past, angle of the box]`, whether the
/// lower rim is rounded too, the box's `[x0, x1, y0, z0, z1]`, and each operation's volume. An
/// intersection can be two pieces, one on either side of the bore's nearest point: their sum counts.
#[test]
fn boxes_that_all_but_touch_a_rounded_bore_never_lose_a_piece() {
    type Part = ([f64; 6], bool, [f64; 5], &'static [(&'static str, f64)]);
    let parts: &[Part] = &[
        (
            [12.0, 19.06675507115564, 1.541, 27.5, 1.5194277287770138e-07, 0.0],
            true,
            [-6.417227076070317, 10.764743664234437, 8.696142507294066, 16.71377737392017, 28.5],
            &[("cut", 18671.1237004), ("intersect", 216.8181476)],
        ),
        (
            [3.0, 10.523720961243985, 1.0, 27.5, -9.161674399335341e-07, 0.0],
            true,
            [-5.5843549612026875, 0.2187710053025338, 2.321911224835768, 12.36980606170191, 28.5],
            &[("cut", 8738.07307), ("intersect", 43.6911401)],
        ),
        (
            [4.067, 10.093160589827672, 1.5, 10.0, -6.338877411988454e-07, 0.0],
            true,
            [-5.852279518005962, 0.3764208936797536, 1.3287670785181769, 6.872072014525666, 11.0],
            &[("cut", 2629.8842367), ("intersect", 24.1703742)],
        ),
        (
            [7.5, 12.52247062739913, 1.5, 10.0, 3.2675629187783945e-09, 0.0],
            true,
            [-4.823359039310216, 6.724116305919107, 3.7456593054300438, -1.0, 11.0],
            &[("cut", 3014.2184139), ("intersect", 97.4975596)],
        ),
        (
            [5.0, 13.136485229478174, 1.5, 27.5, -6.512989436748348e-07, 0.0],
            true,
            [-0.3577581592117574, 5.614322865283645, 2.329822961369992, 9.545099181771015, 28.5],
            &[("cut", 12600.5936093), ("intersect", 115.9294499)],
        ),
        (
            [5.0, 11.813777705779383, 0.628, 10.0, -1.5285697232804736e-06, 0.0],
            true,
            [-0.2630256092564925, 8.503752195372979, 4.180330356501653, -1.0, 4.2603787083648585],
            &[("cut", 3570.6875629), ("intersect", 23.0218593)],
        ),
        (
            [5.0, 13.902468244175218, 0.9, 20.0, -2.2760901692373165e-06, 0.0],
            true,
            [-0.1783857529499496, 3.0486924222791023, 1.9168449772337532, -1.0, 6.899817871603528],
            &[("cut", 10555.2925532), ("intersect", 6.6041482)],
        ),
        (
            [5.0, 9.924693680488298, 1.628, 20.0, -1.2475583957968245e-06, 0.0],
            true,
            [-0.34279784351457815, 7.285364020245197, 1.9883773384662344, -1.0, 8.587456939043578],
            &[("cut", 4479.4959739), ("intersect", 100.2801604)],
        ),
        (
            [5.0, 13.188674705913556, 1.081, 27.5, -1.6428632841942678e-06, 0.0],
            true,
            [-0.23971727259944725, 8.459302734551127, 3.1056105962058274, -1.0, 15.703760357704715],
            &[("cut", 12681.5119996)],
        ),
        (
            [3.0, 9.467343855641008, 1.0, 20.0, -2.6230365264046825e-06, 0.0],
            true,
            [-1.7021790941749966, 0.2772190363613791, 2.017500345592829, 13.91641743291357, 21.0],
            &[("cut", 5055.8694128)],
        ),
        (
            [12.0, 18.45746734494182, 1.0, 10.0, -2.8326409796768495e-06, 0.0],
            true,
            [-0.47791814111715375, 15.047857040439329, 4.763420012211318, -1.0, 11.0],
            &[("cut", 5643.3862199)],
        ),
        (
            [7.5, 12.219886452643413, 1.0, 20.0, -1.2374899565596698e-06, 0.0],
            true,
            [-0.4140342104489458, 2.652428491001822, 5.194875128043941, -1.0, 21.0],
            &[("cut", 5819.2593771)],
        ),
        (
            [3.0, 9.404478733468283, 0.3, 10.0, -2.101829657701591e-06, 0.0],
            true,
            [-0.267418293843106, 5.955299882438103, 2.3652142072146494, -1.0, 6.375753725823512],
            &[("cut", 2476.0853543)],
        ),
        (
            [7.5, 13.258270000065771, 1.5, 27.5, -2.171449424378962e-06, 0.0],
            true,
            [-14.874306207048836, 0.37703976955960417, 5.805096844022926, -1.0, 28.5],
            &[("cut", 9900.135552)],
        ),
        (
            [5.0, 13.871724856065626, 1.0, 10.0, -1.3935131506627289e-06, 0.0],
            true,
            [-3.8120708261264036, 0.3911412722634111, 2.8122283885650883, -1.0, 11.0],
            &[("cut", 5226.3822567)],
        ),
        (
            [3.0, 10.132676832144716, 1.5, 10.0, -1.9544356831577766e-06, 0.0],
            true,
            [-1.659161069791074, 0.16390569278434833, 1.3017886905651754, -1.0, 11.0],
            &[("cut", 2920.3618365)],
        ),
        (
            [3.0, 10.378791043319236, 1.5, 20.0, 2.8902688767704878e-08, 0.0],
            true,
            [-1.3748549128180858, 0.10741543623877992, 1.9220182646780053, -1.0, 21.0],
            &[("cut", 6179.801014)],
        ),
        (
            [3.0, 8.02388296554965, 1.0, 10.0, -8.936088687975256e-07, 1.783376797661634],
            true,
            [-1.445076200534583, 2.5727321351104777, 1.4382758336864874, -1.0, 3.5301694875573086],
            &[("intersect", 3.9731886)],
        ),
        (
            [7.5, 14.834914429361852, 1.0, 10.0, -2.8830286036211948e-06, std::f64::consts::FRAC_PI_2],
            true,
            [-6.926058996689407, 0.4220401733832001, 3.9060905374004737, -1.0, 11.0],
            &[("cut", 5042.3250266), ("intersect", 83.5511598)],
        ),
        (
            [12.0, 19.192655474128117, 1.5, 27.5, -2.1645747422187688e-06, std::f64::consts::FRAC_PI_2],
            true,
            [-0.24402311234184776, 16.489718491136568, 7.533782026207765, -1.0, 28.5],
            &[("cut", 18133.1199909), ("intersect", 1175.1761309)],
        ),
        (
            [11.924, 18.026626420338317, 1.5, 20.0, -1.7886032353428973e-06, 3.9554559411860244],
            false,
            [-0.46630450680468405, 22.60158127531985, 6.76955080203353, -1.0, 21.0],
            &[("cut", 10583.2992161), ("intersect", 863.756538)],
        ),
        (
            [7.5, 14.71242847390706, 1.5, 20.0, -1.4198971241803715e-06, std::f64::consts::FRAC_PI_2],
            true,
            [-0.2653202522756334, 10.366602826016608, 5.354332550308525, -1.0, 21.0],
            &[("cut", 9732.9144776), ("intersect", 285.5562694)],
        ),
    ];
    let mut wrong = Vec::new();
    for &([bore, outer, round, high, past, angle], both, [x0, x1, y0, z0, z1], wants) in parts {
        let (sin, cos) = angle.det_sin_cos();
        for &(op, want) in wants {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": outer, "height": high, "body_name": "A"}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"base": [0, 0, -5], "axis": "Z", "radius": bore, "height": high + 10.0, "operation": "cut", "targets": ["A"]}),
            );
            let rim = |z: f64| [-bore * cos, -bore * sin, z];
            let rims = if both { vec![rim(high), rim(0.0)] } else { vec![rim(high)] };
            run(&mut s, "solid.fillet", json!({"edges": rims, "radius": round}));
            let plane = json!({"origin": [0.0, 0.0, z0], "x_dir": [cos, sin, 0.0], "y_dir": [-sin, cos, 0.0]});
            run(&mut s, "sketch.create", json!({"name": "S", "plane": plane}));
            let y1 = bore + past;
            run(&mut s, "sketch.line", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": z1 - z0, "operation": "new", "body_name": "B"}));
            let before = volumes(&mut s);
            let done = s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": op}));
            let after = volumes(&mut s);
            let total: f64 = after.iter().map(|(_, v)| v).sum();
            let (fine, said) = match done {
                Ok(_) => ((total - want).abs() < 1e-5, String::from("built")),
                Err(e) => (after == before, e.to_string()),
            };
            if !fine {
                wrong.push(format!("{op}, bore {bore}, {past} past it: {after:?}, not {want}: {said}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `gap-of-a-plate-cut-free-0.74.0.sc`: a plate of 100 by 50, 1 mm thick, joined to a slab 1 mm thick
/// under all of it. The plate has two groups of four holes of radius 5 that touch round a gap of
/// 100 - 25 pi mm² each. The slab under the left half is then cut away, which leaves the left gap a
/// piece of its own. 0.74.0 lost both gaps, so the body comes out differently and is kept as saved.
/// The left gap shares no material with it: it is shown and said, though another step made the body.
#[test]
fn a_gap_0_74_0_lost_and_a_later_cut_frees_is_shown_beside_the_kept_plate() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/gap-of-a-plate-cut-free-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let gap = 100.0 - 25.0 * std::f64::consts::PI;
    let saved = 7500.0 - 200.0 * std::f64::consts::PI - 2.0 * gap;
    run(&mut s, "doc.open", json!({ "path": path }));
    let shown = volumes(&mut s);
    assert!(shown.len() == 1 && (shown[0].1 - saved).abs() < 1e-6, "shown as 0.74.0 saved it: {shown:?}, not {saved}");
    let said = s.settle_recheck(true).join(" ");
    let mut kept: Vec<f64> = volumes(&mut s).into_iter().map(|(_, v)| v).collect();
    kept.sort_by(f64::total_cmp);
    assert!(kept.len() == 2 && (kept[0] - gap).abs() < 1e-6 && (kept[1] - saved).abs() < 1e-6, "{kept:?}: {said}");
    assert!(said.contains("A came out differently") && said.contains("A (1) (21.460 mm³) was not in the design when it was saved"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt: f64 = volumes(&mut s).iter().map(|(_, v)| v).sum();
    assert!((rebuilt - (saved + 2.0 * gap)).abs() < 1e-6, "both gaps: {rebuilt}");
}
