use super::*;

/// Runs `commands`, each with its parameters; the last must combine two bodies. The volume of what it
/// leaves, or its error.
fn combined(commands: &[(&str, Value)]) -> std::result::Result<f64, String> {
    let pieces = combined_pieces(commands)?;
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    Ok(pieces[0])
}

/// As [`combined`], with the volume of each body it leaves.
fn combined_pieces(commands: &[(&str, Value)]) -> std::result::Result<Vec<f64>, String> {
    let mut s = crate::session();
    let ((id, params), before) = commands.split_last().expect("commands");
    for (id, params) in before {
        run(&mut s, id, params.clone());
    }
    s.execute(id, params).map_err(|e| e.to_string())?;
    let m = run(&mut s, "inspect.measure", json!({}));
    Ok(m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect())
}

/// #36862: a plate whose side is within 6e-5 of a box's top from x = 1.354 on, and starts 7.6e-6 below
/// it. The place where it comes up through the top at the start, at x = 0.002, was given to the faces as
/// a crossing of its own; its vertex reached the side's end and the cut was refused. The plate has
/// 27.2882415 mm³; what hangs below the top is 0.00014 mm³, which may stay.
#[test]
fn a_side_that_starts_a_hair_below_a_box_is_still_cut() {
    let volume = combined(&[
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        (
            "sketch.spline.control_knots",
            json!({"points": [[0.0, -7.575845968739974e-06], [0.2870363438116208, 0.0021138023450402383], [0.8240726876232416, -0.0002780116357156951], [1.4611416674017923, 0.0], [2.348210647180343, 0.0], [3.198243283147273, 0.0], [3.798275919114203, -0.00012027698404238165], [4.298275919114203, 0.0], [4.548275919114203, 0.0]], "degree": 4, "knots": [0.0, 0.0, 0.0, 0.0, 0.0, 1.1481453752464832, 2.148145375246483, 2.548275919114203, 3.548275919114203, 4.548275919114203, 4.548275919114203, 4.548275919114203, 4.548275919114203, 4.548275919114203]}),
        ),
        ("sketch.line", json!({"points": [[0.0, -7.575845968739974e-06], [0, 3], [4.548275919114203, 3], [4.548275919114203, 0.0]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "distance": 2, "operation": "new", "body_name": "Plate"})),
        ("solid.box", json!({"corner": [-1, -5, -1], "length": 6.548275919114203, "width": 5, "height": 4, "operation": "new", "body_name": "Box"})),
        ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "cut"})),
    ]);
    let exact = 27.288101308374365;
    assert!(volume.as_ref().is_ok_and(|v| (v - exact).abs() < 2e-4), "{volume:?}");
}

/// #36862: a small tilted plate whose side runs along a box's top, rises 1e-5 off it and dips through it
/// by 0.13. The rise is within the bodies' tolerance: a crossing beside it made an overlap the check
/// refused. The overlap is the integral of the dip, 0.014910052 mm³.
#[test]
fn a_side_that_rises_a_hair_before_it_dips_still_meets_the_box() {
    let volume = combined(&[
        (
            "sketch.create",
            json!({"name": "P", "plane": {"origin": [-14.739209906460555, 13.310551970676826, -16.78755292878371], "x_dir": [-0.0, 0.8855556172779349, 0.4645333666245042], "y_dir": [-0.8408037544116, 0.25147051455650077, -0.47938671954492706]}}),
        ),
        (
            "sketch.spline.control_point_5",
            json!({"points": [[0.0, 0.0], [0.2, 0.0], [0.4, 0.0], [0.6000000000000001, 0.0074320721957124615], [0.8, -0.26170775810617386], [1.0, 0.0], [1.2000000000000002, 0.0], [1.4000000000000001, 0.0], [1.6, 0.0], [1.8, 0.0], [2.0, 0.0], [2.2, 0.0]]}),
        ),
        ("sketch.line", json!({"points": [[2.2, 0.0], [2.2, 0.6000000000000001], [0, 0.6000000000000001], [0, 0.0]], "infer": false})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "P", "distance": 0.4, "operation": "new", "body_name": "Plate"})),
        (
            "sketch.create",
            json!({"name": "Q", "plane": {"origin": [-14.630941897045519, 13.388668250418295, -16.936468626333227], "x_dir": [-0.0, 0.8855556172779349, 0.4645333666245042], "y_dir": [-0.8408037544116, 0.25147051455650077, -0.47938671954492706]}}),
        ),
        ("sketch.rectangle.two_point", json!({"p0": [-0.2, -0.6000000000000001], "p1": [2.4000000000000004, 0]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Q", "distance": 0.5, "operation": "new", "body_name": "Box"})),
        ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "intersect", "name": "J"})),
    ]);
    let exact = 0.014910051593937025;
    assert!(volume.as_ref().is_ok_and(|v| (v - exact).abs() < 1e-6), "{volume:?}");
}

/// #36862: a plate with a side of 160 control points that crosses a box's top again and again, and twice
/// changes sides along a stretch that lies on it. The faces are not split along such a stretch, so the
/// box cut by the plate cannot be made; with the one clean crossing between them split, it came out as
/// 762.292621 mm³, the deepest dip left out. It is the integral, 761.546452 mm³, or refused.
#[test]
fn a_box_cut_by_a_side_that_changes_sides_along_its_top_is_right_or_refused() {
    let script: Value = serde_json::from_str(include_str!("../../../src/tests/fixtures/side-along-a-box-160-points.json")).unwrap();
    let commands: Vec<(&str, Value)> = script["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["command"].as_str().unwrap(), c["params"].clone()))
        .filter(|(id, _)| *id != "inspect.measure")
        .collect();
    match combined(&commands) {
        Ok(volume) => assert!((volume - 761.546451860475).abs() < 1e-3, "{volume}"),
        Err(why) => assert!(why.contains("SMLib boolean"), "{why}"),
    }
}

/// #36862: a side 0.13 below a box's top that touches it at x = 13.514, dips 5e-5 under it again and
/// comes through it at x = 15.511, by 1.3e-4. With that crossing split, the overlap kept the piece
/// between the two, 0.00003 mm³, and lost the rest. It is the integral, 0.226227 mm³, or refused.
#[test]
fn an_overlap_beside_a_touch_and_a_shallow_crossing_is_whole_or_refused() {
    let commands = [
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        (
            "sketch.spline.control_knots",
            json!({"points": [[0.0, -0.12837835407838316], [5.330346264904229, 0.01699485654203266], [10.660692529808458, -0.0019194548335049672], [15.991038794712686, 0.00013312329939920103]], "degree": 3, "knots": [0.0, 0.0, 0.0, 0.0, 15.991038794712686, 15.991038794712686, 15.991038794712686, 15.991038794712686]}),
        ),
        (
            "sketch.line",
            json!({"points": [[0.0, -0.12837835407838316], [0, 3], [15.991038794712686, 3], [15.991038794712686, 0.00013312329939920103]]}),
        ),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "distance": 0.5, "operation": "new", "body_name": "Plate"})),
        (
            "solid.box",
            json!({"corner": [-1, -5, -1], "length": 17.991038794712686, "width": 5, "height": 2.5, "operation": "new", "body_name": "Box"}),
        ),
        ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "intersect"})),
    ];
    let near = |volume: std::result::Result<f64, String>, exact: f64| match volume {
        Ok(volume) => assert!((volume - exact).abs() < 1e-4, "{volume}"),
        Err(why) => assert!(why.contains("SMLib boolean"), "{why}"),
    };
    near(combined(&commands), 0.226227);
    // the plate cut by the box, which is made
    let mut cut = commands;
    cut[cut.len() - 1].1["operation"] = json!("cut");
    let volume = combined(&cut);
    assert!(volume.as_ref().is_ok_and(|v| (v - 23.986544).abs() < 1e-4), "{volume:?}");
}

/// A plate whose side starts `low` below a box's top, runs flush with it, rises above it at control
/// point 9 (`rise`) and dips again: the volume of the two's overlap.
fn overlap_beside_a_low_rise(low: f64, rise: f64, degree: usize) -> std::result::Result<f64, String> {
    let mut points: Vec<[f64; 2]> = (0..14).map(|x| [f64::from(x), 0.0]).collect();
    points[0][1] = low;
    points[1][1] = low;
    points[9][1] = rise;
    points[10][1] = -0.3;
    let last = (14 - degree) as f64;
    let knots: Vec<f64> = vec![0.0; degree].into_iter().chain((0..=14 - degree).map(|k| k as f64)).chain(vec![last; degree]).collect();
    combined(&[
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        ("sketch.spline.control_knots", json!({"points": points, "degree": degree, "knots": knots})),
        ("sketch.line", json!({"points": [[0.0, low], [0, 3], [13, 3], [13.0, 0.0]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "distance": 0.5, "operation": "new", "body_name": "Plate"})),
        ("solid.box", json!({"corner": [-1, -5, -1], "length": 15, "width": 5, "height": 2.5, "operation": "new", "body_name": "Box"})),
        ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "intersect"})),
    ])
}

/// #36862: a side that rises 0.0003 above a box's top and dips again. With the crossings beside the
/// rise split, the overlap is refused; it is then made as before, without them: the integral,
/// 0.168395 mm³, but for the thin gap the rise leaves.
#[test]
fn an_overlap_refused_with_the_crossings_split_is_made_without() {
    let volume = overlap_beside_a_low_rise(-0.03572132473552633, 0.0068798870580812025, 5);
    assert!(volume.as_ref().is_ok_and(|v| (v - 0.168395).abs() < 2e-4), "{volume:?}");
}

/// #36862: where the rise is 0.0033, the overlap made without the crossings leaves out more of the gap,
/// and in the app's own mode ("Certify geometry" off) the check refuses it, as before. The answer is
/// that refusal, not the one with the crossings split: the app runs an operation refused in that way
/// again, certified, and showed the body then, 0.142115 mm³. It is the integral, 0.143195 mm³, or
/// refused.
#[test]
fn an_overlap_refused_both_ways_gives_the_refusal_there_was_before() {
    let volume = solidcraft_kernel::rigor::following_designs(|| overlap_beside_a_low_rise(-0.01, 0.02, 4));
    match volume {
        Ok(volume) => assert!((volume - 0.143195).abs() < 1e-4, "{volume}"),
        Err(why) => assert!(why.contains("SMLib's check refuses the result"), "{why}"),
    }
}

/// The plate of `points` (a side of `degree` with simple knots, 3 high, `thick` thick) as commands.
fn plate_with_side(points: &[[f64; 2]], degree: usize, thick: f64) -> Vec<(&'static str, Value)> {
    let spans = points.len() - degree;
    let knots: Vec<f64> = vec![0.0; degree].into_iter().chain((0..=spans).map(|k| k as f64)).chain(vec![spans as f64; degree]).collect();
    let (first, last) = (points[0], points[points.len() - 1]);
    vec![
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        ("sketch.spline.control_knots", json!({"points": points, "degree": degree, "knots": knots})),
        ("sketch.line", json!({"points": [first, [0, 3], [last[0], 3], last]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "distance": thick, "operation": "new", "body_name": "Plate"})),
    ]
}

/// #35484: three more sides that rise a little above a box's top and then dip through it, whose first
/// result the check refuses with "Certify geometry" off. The certified second try gave a body without the
/// thin gap under the rise: 0.113266 and 0.155836 mm³ of overlap, and 264.000000 mm³ left by a cut. Each is
/// the integral of the side, or refused in the words of the first try.
#[test]
fn a_second_try_does_not_lose_the_gap_under_a_low_rise() {
    let side = |ends: f64, count: usize, at: usize, rise: f64, dip: f64| {
        let mut points: Vec<[f64; 2]> = (0..count).map(|x| [x as f64, 0.0]).collect();
        (points[0][1], points[1][1], points[at][1], points[at + 1][1]) = (ends, ends, rise, dip);
        points
    };
    let mut first = side(-0.015359586892169746, 16, 10, 0.010592747110862548, -0.04362597663769994);
    first[2][1] = -0.0004246302294928772;
    let second = side(-0.0017021832988646807, 13, 10, 0.011566482468777839, -0.030855737331215077);
    let third = side(-0.008251418851187702, 12, 9, 0.01653503727569753, -0.052064670985232625);
    for (points, degree, thick, operation, exact) in
        [(first, 3, 2.0, "intersect", 0.120225), (second, 4, 8.0, "intersect", 0.181874), (third, 4, 8.0, "cut", 263.966369)]
    {
        let mut commands = plate_with_side(&points, degree, thick);
        let length = points.len() + 1;
        commands.push((
            "solid.box",
            json!({"corner": [-1, -5, -1], "length": length, "width": 5, "height": thick + 2.0, "operation": "new", "body_name": "Box"}),
        ));
        commands.push(("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": operation})));
        match solidcraft_kernel::rigor::following_designs(|| combined(&commands)) {
            Ok(volume) => assert!((volume - exact).abs() < 1e-4, "{operation}: {volume}, not {exact}"),
            Err(why) => assert!(why.contains("SMLib's check refuses the result"), "{operation}: {why}"),
        }
    }
}

/// #36862: a side that starts 0.006 below a box's top, rises 0.0002 above it, dips 0.044 through it and
/// then runs flush. With its crossings split, the piece with the second dip and the flush run was taken
/// for flush all along: the overlap was 0.075346 mm³ and the cut 360.629870. Each is the integral,
/// 0.706145 (one piece for each dip) and 359.999072 mm³, or refused.
#[test]
fn a_second_dip_before_a_flush_run_is_not_lost() {
    let mut points: Vec<[f64; 2]> = (0..16).map(|x| [f64::from(x), 0.0]).collect();
    points[0][1] = -0.006041811619078899;
    points[1][1] = -0.006041811619078899;
    points[5][1] = 0.0028596693534500106;
    points[6][1] = -0.08139031766507335;
    for (operation, count, exact) in [("intersect", 2, 0.706145), ("cut", 1, 359.999072)] {
        let mut commands = plate_with_side(&points, 5, 8.0);
        commands.push(("solid.box", json!({"corner": [-1, -5, -1], "length": 17, "width": 5, "height": 10, "operation": "new", "body_name": "Box"})));
        commands.push(("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": operation})));
        match combined_pieces(&commands) {
            Ok(pieces) => assert!(pieces.len() == count && (pieces.iter().sum::<f64>() - exact).abs() < 2e-4, "{operation}: {pieces:?}"),
            Err(why) => assert!(why.contains("SMLib boolean"), "{operation}: {why}"),
        }
    }
}

/// #36862: a plate whose side starts flush with a plane, rises off it, dips through it by 0.23 and runs
/// flush again, split by that plane. It gave the piece cut off, 0.798992 mm³, and the whole plate,
/// 84.785045 mm³. The pieces add up to the plate, or the split is refused.
#[test]
fn a_split_along_a_flush_side_that_dips_gives_no_material_twice() {
    let mut points: Vec<[f64; 2]> = (0..15).map(|x| [f64::from(x), 0.0]).collect();
    points[3][1] = 0.1;
    points[4][1] = -0.5;
    let mut s = crate::session();
    for (id, params) in plate_with_side(&points, 5, 2.0) {
        run(&mut s, id, params);
    }
    let split = json!({"body": "Plate", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}});
    if s.execute("solid.split_body", &split).is_ok() {
        let m = run(&mut s, "inspect.measure", json!({}));
        let pieces: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
        assert!((pieces.iter().sum::<f64>() - 84.785045).abs() < 1e-4, "{pieces:?}");
    }
}

/// #41551: joins of a plate and a box 5 deep whose face the plate's side runs along in low waves, each
/// against the integral of the side. The first side rises 0.0023 over the face, dips 0.0044 under it
/// and ends with a wave 0.00024 high: that last crossing was left out as too shallow, and the whole
/// side past the first one was taken for the face (299.982855 mm³). The second only dips under the
/// face, touching it at both ends and along one stretch between, so the join is the box; a dip between
/// two touches was taken for the face too (219.948413 mm³). The third is #41653's, inside the box like the
/// second (179.983148 mm³).
#[test]
fn a_shallow_wave_along_a_face_does_not_lose_the_dip_beside_it() {
    let rises_and_dips = [
        0.0,
        0.0,
        0.0,
        0.004308307093408153,
        -0.004930108360244756,
        -0.004250994423851819,
        -0.003985325842979835,
        0.0,
        0.0,
        0.0,
        0.0,
        -0.0004000604362617588,
        0.0005366735067926098,
        0.0,
    ];
    let only_dips = [0.0, 0.0, -0.0027433912569958074, -0.005588872222175514, 0.0, 0.0, 0.0, 0.0, -0.019560114606859476, 0.0];
    let inside = [0.0, 0.0, 0.0, 0.0, -0.002065593126462084, -0.002127940847344858, -0.004791905552981235, 0.0];
    for (heights, exact) in [(&rises_and_dips[..], 300.005848), (&only_dips[..], 220.0), (&inside[..], 180.0)] {
        let points: Vec<[f64; 2]> = (0_u32..).zip(heights).map(|(x, y)| [f64::from(x), *y]).collect();
        let length = points[points.len() - 1][0];
        let spans = length - 2.0;
        let mut knots = vec![0.0; 4];
        knots.extend((1_u32..).map(f64::from).take_while(|u| *u < spans));
        knots.extend([spans; 4]);
        let volume = combined(&[
            ("sketch.create", json!({"plane": "XY", "name": "S"})),
            ("sketch.spline.control_knots", json!({"points": points, "degree": 3, "knots": knots})),
            ("sketch.line", json!({"points": [[0.0, 0.0], [0, -3.0], [length, -3.0], [length, 0.0]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 2.0, "operation": "new", "body_name": "A"})),
            (
                "solid.box",
                json!({"corner": [-1.0, -5.0, -1.0], "length": length + 2.0, "width": 5.0, "height": 4.0, "operation": "new", "body_name": "B"}),
            ),
            ("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"})),
        ]);
        assert!(volume.as_ref().is_ok_and(|v| (v - exact).abs() < 1e-6), "{exact}: {volume:?}");
    }
}

/// #41551, review: a plate whose side starts with a wave 0.00017 over a box's face, dips 0.0014 through
/// it and rises 0.00026 again. With every crossing split the first wave was still taken for the face, and
/// as it is too low to be placed the overlap came out as 2999.666523 mm³ and the cut as 0.048954 mm³. Each
/// is the integral of the side, or refused.
#[test]
fn a_wave_too_low_to_be_placed_is_not_lost_without_a_word() {
    let heights = [0.0, 0.0005417376851903249, -0.00115064205279384, -0.0017159242050389897, 0.0, 0.0004332088748510983, 0.0, 0.0];
    let points: Vec<[f64; 2]> = (0_u32..).zip(heights).map(|(x, y)| [f64::from(x) * 100.0 / 7.0, y]).collect();
    for (operation, exact) in [("intersect", 2999.647347), ("cut", 0.068130)] {
        let volume = combined(&[
            ("sketch.create", json!({"plane": "XY", "name": "S"})),
            (
                "sketch.spline.control_knots",
                json!({"points": points, "degree": 3, "knots": [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0]}),
            ),
            ("sketch.line", json!({"points": [[0, 0], [0, -3], [100, -3], [100, 0]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 10.0, "operation": "new", "body_name": "P"})),
            ("solid.box", json!({"corner": [-1, -5, -1], "length": 102, "width": 5, "height": 12.0, "operation": "new", "body_name": "B"})),
            ("solid.combine", json!({"target": "P", "tools": ["B"], "operation": operation})),
        ]);
        match volume {
            Ok(volume) => assert!((volume - exact).abs() < 1e-5, "{operation}: {volume}"),
            Err(why) => assert!(why.contains("SMLib boolean"), "{operation}: {why}"),
        }
    }
}

/// A plate whose side runs flush with a box's top, dips 0.0005 into the box, rises 0.0001 off it,
/// dips 0.02 and then leaves it, joined to the box. With the box's top imprinted on the plate's end
/// faces beside the low rise, the join lost the first dip, 0.0015 mm³, and said nothing. The volume
/// is the box's and the integral of the side above the box's top, 2 high.
#[test]
fn a_join_along_a_flush_side_with_low_waves_keeps_the_first_dip() {
    let mut points: Vec<[f64; 2]> = (0..12).map(|x| [f64::from(x), 0.0]).collect();
    for (at, y) in
        [(6, -0.0009206763217282915), (7, 0.00024267975625028146), (9, 0.0004876060363073902), (10, -0.06374378765623923), (11, 0.29874009708285293)]
    {
        points[at][1] = y;
    }
    let (first, last) = (points[0], points[11]);
    let mut knots = vec![0.0; 4];
    knots.extend((0..=8).map(f64::from));
    knots.extend([8.0; 4]);
    let volume = combined(&[
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        ("sketch.spline.control_knots", json!({"points": points, "degree": 4, "knots": knots})),
        ("sketch.line", json!({"points": [first, [0, -3], [11, -3], last]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "distance": 2, "operation": "new", "body_name": "Plate"})),
        ("solid.box", json!({"corner": [-1, -5, -1], "length": 13, "width": 5, "height": 4, "operation": "new", "body_name": "Box"})),
        ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "join"})),
    ]);
    let exact = 260.0 + 0.3030944599685;
    assert!(volume.as_ref().is_ok_and(|v| (v - exact).abs() < 1e-6), "{volume:?}");
}
