use super::*;

/// Runs `commands`, each with its parameters; the last must combine two bodies. The volume of what it
/// leaves, or its error.
fn combined(commands: &[(&str, Value)]) -> std::result::Result<f64, String> {
    let mut s = Session::default();
    let ((id, params), before) = commands.split_last().expect("commands");
    for (id, params) in before {
        run(&mut s, id, params.clone());
    }
    s.execute(id, params).map_err(|e| e.to_string())?;
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    Ok(bodies[0]["volume_mm3"].as_f64().unwrap())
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
    let script: Value = serde_json::from_str(include_str!("fixtures/side-along-a-box-160-points.json")).unwrap();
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
/// refused: since #37415 for the rise it lost, which is not run again.
#[test]
fn an_overlap_refused_both_ways_gives_the_refusal_there_was_before() {
    let volume = solidcraft_kernel::rigor::following_designs(|| overlap_beside_a_low_rise(-0.01, 0.02, 4));
    match volume {
        Ok(volume) => assert!((volume - 0.143195).abs() < 1e-4, "{volume}"),
        Err(why) => assert!(why.contains("SMLib's check refuses the result") || why.contains("an intersection was missed"), "{why}"),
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

/// #36862: a side that starts 0.006 below a box's top, rises 0.0002 above it, dips 0.044 through it and
/// then runs flush. With its crossings split, the piece with the second dip and the flush run was taken
/// for flush all along: the overlap was 0.075346 mm³ and the cut 360.629870. Each is the integral,
/// 0.706145 and 359.999072 mm³, or refused.
#[test]
fn a_second_dip_before_a_flush_run_is_not_lost() {
    let mut points: Vec<[f64; 2]> = (0..16).map(|x| [f64::from(x), 0.0]).collect();
    points[0][1] = -0.006041811619078899;
    points[1][1] = -0.006041811619078899;
    points[5][1] = 0.0028596693534500106;
    points[6][1] = -0.08139031766507335;
    for (operation, exact) in [("intersect", 0.706145), ("cut", 359.999072)] {
        let mut commands = plate_with_side(&points, 5, 8.0);
        commands.push(("solid.box", json!({"corner": [-1, -5, -1], "length": 17, "width": 5, "height": 10, "operation": "new", "body_name": "Box"})));
        commands.push(("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": operation})));
        match combined(&commands) {
            Ok(volume) => assert!((volume - exact).abs() < 2e-4, "{operation}: {volume}"),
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
    let mut s = Session::default();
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

/// #37415: a box less a plate whose lower side starts flush with the box's top, rises from it by
/// 0.0021 and then dips into it by 0.08. The right body was refused: it was held against a point of the
/// rise in the plane of the plate's end face, where it was read as inside. The volume is the box's less
/// the integral of the spline's negative part (by Gauss's rule over 1500 pieces), 2 high.
#[test]
fn a_box_cut_by_a_side_that_rises_before_it_dips_is_not_refused() {
    let volume = solidcraft_kernel::rigor::following_designs(|| {
        combined(&[
            ("sketch.create", json!({"plane": "XY", "name": "S"})),
            (
                "sketch.spline.control_knots",
                json!({"points": [[0, 0], [1.2521888463635782, 0], [2.5043776927271564, 0], [3.7565665390907346, 0.02665775190716007], [5.008755385454313, -0.08055816559637684]], "degree": 4, "knots": [0, 0, 0, 0, 0, 1, 1, 1, 1, 1]}),
            ),
            ("sketch.line", json!({"points": [[0, 0], [0, 3], [5.008755385454313, 3], [5.008755385454313, -0.08055816559637684]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 2, "operation": "new", "body_name": "Plate"})),
            (
                "solid.box",
                json!({"corner": [-1, -5, -1], "length": 7.008755385454313, "width": 5, "height": 4, "operation": "new", "body_name": "Box"}),
            ),
            ("solid.combine", json!({"target": "Box", "tools": ["Plate"], "operation": "cut"})),
        ])
    });
    assert!(volume.as_ref().is_ok_and(|v| (v - 140.061494380979).abs() < 2e-6), "{volume:?}");
}

/// #37415: a 40 x 8 x 1 plate whose lower side waves through a box's top by up to 0.004 mm, joined to
/// the box and a lid at once, and one joined to a box and a cube 9 mm away from it. Both unions are
/// right and were refused: at the plate's lower edge the dip is 0.0017 deep, and the plate's flat face
/// comes out of the union with a tolerance of 0.0034, so the check of the dips took a point in the
/// material for one on that face. The volumes are those of the bodies less what two of them share: the
/// plate is 320 less the integral of its side, 319.970250690 and 320.012848999 mm³. The first box
/// (252) holds 0.009547709 of its plate and the lid (72) 24; the second box (378) holds 0.023534885.
#[test]
fn a_plate_whose_side_waves_through_a_box_is_joined_to_two_bodies_at_once() {
    let one = [
        0.0023970917930908296,
        -0.004665439444396798,
        0.003666651336964463,
        -0.00016623633691389365,
        -0.003407764476166045,
        0.005824367056444193,
        -0.0036842855098869584,
        0.0017632913653513448,
        0.005552328989163737,
        -0.0011239151556916278,
        0.0031662878056985546,
    ];
    let two = [
        0.0013589204153233983,
        -0.0026105838129512754,
        -0.0006723792261101622,
        -0.0010404939793138192,
        0.0022207945453708686,
        0.0002633094582004447,
        0.0007878844037220875,
        -0.0012542309189838763,
        -0.0011759526416283716,
        -0.002482321352085883,
        0.0021047472949493515,
        -0.0010400050183638778,
    ];
    let first_box = json!({"corner": [6, -3, -1], "length": 28, "width": 3, "height": 3, "operation": "new", "body_name": "Box"});
    let lid = json!({"corner": [8, 7, 0], "length": 24, "width": 3, "height": 1, "operation": "new", "body_name": "Other"});
    let second_box = json!({"corner": [-1, -3, -1], "length": 42, "width": 3, "height": 3, "operation": "new", "body_name": "Box"});
    let cube = json!({"corner": [49, 0, 0], "length": 1, "width": 1, "height": 1, "operation": "new", "body_name": "Other"});
    for (heights, others, want) in [(&one[..], [first_box, lid], 619.960702980868), (&two[..], [second_box, cube], 698.989314114860)] {
        let volume = solidcraft_kernel::rigor::following_designs(|| {
            let last = (heights.len() - 1) as f64;
            let points: Vec<[f64; 2]> = heights.iter().enumerate().map(|(i, &y)| [40.0 * i as f64 / last, y]).collect();
            let mut commands = plate_with_side(&points, 3, 1.0);
            for (id, params) in &mut commands {
                if *id == "sketch.line" {
                    *params = json!({"points": [points[0], [0, 8], [40, 8], points[points.len() - 1]], "infer": false});
                }
            }
            commands.extend(others.map(|other| ("solid.box", other)));
            commands.push(("solid.combine", json!({"target": "Plate", "tools": ["Box", "Other"], "operation": "join"})));
            combined(&commands)
        });
        assert!(volume.as_ref().is_ok_and(|v| (v - want).abs() < 2e-5), "{volume:?} for {want}");
    }
}

/// #37415: a plate whose lower side waves through the box's top at a clear angle, joined to the box,
/// to the box and a peg that stands 2 mm out of it (1 x 2 x 4 mm more) at once, and cut by a box. The
/// first join and the cut came out with a rise or dip of the side lost, 0.0085 and 0.138 mm³ too large:
/// the body was held against a side's dips only where the side met the face all but flush. Right or
/// refused, but not wrong. The volumes are the integrals of the splines.
#[test]
fn a_side_that_waves_through_a_face_loses_no_rise_without_a_word() {
    let (joined, all_joined, cut) = solidcraft_kernel::rigor::following_designs(|| {
        let plate_and_box = [
            (
                "sketch.create",
                json!({"plane": {"origin": [-25.093478921666794, -12.18145253815144, 11.594475900296132], "x_dir": [0.9445348952283061, -0.2496736284915601, 0.21334692623028606], "y_dir": [0.2555574545637114, 0.9667938701796348, 0.0]}, "name": "S"}),
            ),
            (
                "sketch.spline.control_knots",
                json!({"points": [[0.0, -0.0057408791216837715], [1.0, -0.023821768560421532], [2.0, 0.04509216778846635], [3.0, -0.041496292835053517], [4.0, -0.04285168493442146], [5.0, 0.03925342518757956], [6.0, 0.046318485421873654], [7.0, -0.009699926855520277], [8.0, -0.029245016184441953], [9.0, 0.03435581802565861], [10.0, 0.03020745376145144], [11.0, 0.043206799708380414]], "degree": 5, "knots": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 7.0, 7.0, 7.0, 7.0, 7.0]}),
            ),
            ("sketch.line", json!({"points": [[0.0, -0.0057408791216837715], [0, 3], [11.0, 3], [11.0, 0.043206799708380414]], "infer": false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 2.0, "operation": "new", "body_name": "Plate"})),
            (
                "sketch.create",
                json!({"plane": {"origin": [-24.887216421165686, -12.235974935557843, 10.617499396449652], "x_dir": [0.9445348952283061, -0.2496736284915601, 0.21334692623028606], "y_dir": [0.2555574545637114, 0.9667938701796348, 0.0]}, "name": "Q"}),
            ),
            ("sketch.rectangle.two_point", json!({"p0": [-1, -5], "p1": [12.0, 0]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Q", "distance": 4.0, "operation": "new", "body_name": "Box"})),
        ];
        let join = ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "join"}));
        let joined = combined(&[&plate_and_box[..], &[join]].concat());
        let with_a_peg = [
            (
                "sketch.create",
                json!({"plane": {"origin": [-24.887216421165686, -12.235974935557843, 10.617499396449652], "x_dir": [0.9445348952283061, -0.2496736284915601, 0.21334692623028606], "y_dir": [0.2555574545637114, 0.9667938701796348, 0.0]}, "name": "R"}),
            ),
            ("sketch.rectangle.two_point", json!({"p0": [0, -7], "p1": [1, -4]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "R", "distance": 4.0, "operation": "new", "body_name": "Peg"})),
            ("solid.combine", json!({"target": "Plate", "tools": ["Box", "Peg"], "operation": "join"})),
        ];
        let all_joined = combined(&[&plate_and_box[..], &with_a_peg].concat());
        let cut = combined(&[
            (
                "sketch.create",
                json!({"plane": {"origin": [-21.49761449122316, -23.08609714303607, 36.216787353168996], "x_dir": [0.7203982595586294, -0.27807663972911373, 0.6353736932403343], "y_dir": [0.3601073650578569, 0.932910866927322, 0.0]}, "name": "S"}),
            ),
            (
                "sketch.spline.control_knots",
                json!({"points": [[0.0, -0.02377789510795435], [1.0, -0.0069699291551383324], [2.0, 0.0010783636743662353], [3.0, -0.02731993848773706], [4.0, 0.009627787428355863], [5.0, 0.04681911169128769], [6.0, 0.020195415932098254], [7.0, 0.012146601385989463], [8.0, -0.038820206962766], [9.0, 0.029285503223196382], [10.0, 0.007337382797547601], [11.0, -0.041917516959769474], [12.0, -0.024931985877128506]], "degree": 3, "knots": [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 10.0, 10.0, 10.0]}),
            ),
            ("sketch.line", json!({"points": [[0.0, -0.02377789510795435], [0, 3], [12.0, 3], [12.0, -0.024931985877128506]], "infer": false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 8.0, "operation": "new", "body_name": "Plate"})),
            (
                "sketch.create",
                json!({"plane": {"origin": [-20.904867468239505, -23.314899889535926, 35.44458254229423], "x_dir": [0.7203982595586294, -0.27807663972911373, 0.6353736932403343], "y_dir": [0.3601073650578569, 0.932910866927322, 0.0]}, "name": "Q"}),
            ),
            ("sketch.rectangle.two_point", json!({"p0": [-1, -5], "p1": [13.0, 0]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Q", "distance": 10.0, "operation": "new", "body_name": "Box"})),
            ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "cut"})),
        ]);
        (joined, all_joined, cut)
    });
    for (volume, want) in [(joined, 325.7410388840242), (all_joined, 333.7410388840242), (cut, 287.2782756878351)] {
        assert!(volume.as_ref().map_or(true, |v| (v - want).abs() < 2e-5), "{volume:?} for {want}");
    }
}
