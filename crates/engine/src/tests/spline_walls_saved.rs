use super::*;

fn opened(file: &str) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let reply = run(&mut s, "doc.open", json!({ "path": path }));
    let said = format!("{reply} {}", s.settle_recheck(true).join(" "));
    (s, said)
}

/// #32052: `fillet-spline-side-0.69.0.sc` and `-0.70.0.sc`, saved by those releases: a plate whose
/// one side is a closed spline with a corner, a hole and a box joined to it, its top edge chamfered
/// by 0.02 mm and rounded by 0.2. Saved with the joint knots in the spline's side, the design keeps them
/// and opens as it was saved. Drawn anew, the side has none, and the round is still found where it
/// meets that side: the same volume, 15.151865 mm³ in both releases, to what the round is
/// approximated to (0.001 mm over an edge of about 9).
#[test]
fn a_round_beside_a_spline_side_saved_by_0_69_0_and_0_70_0_opens_and_is_made_anew() {
    let whole = 15.151_865_407;
    for file in ["fillet-spline-side-0.69.0.sc", "fillet-spline-side-0.70.0.sc"] {
        let (mut s, said) = opened(file);
        assert!(!said.contains("came out differently") && !said.contains("no longer builds"), "{file}: {said}");
        assert!(s.undo.is_empty(), "{file}: nothing to undo");
        run(&mut s, "timeline.compute_all", json!({}));
        let got = volume(&mut s);
        assert!((got - whole).abs() < 1e-6, "{file}: {got}");
    }
    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        (
            "sketch.spline.fit_point",
            json!({"points": [[1003.6821200090129, 2.0], [1002.7832049893648, 3.4385737342304923], [1001.189712401989, 3.2158867618729676], [1000.5344838691001, 2.0], [1001.2259218755238, 0.6743801223703734], [1002.8516337788154, 0.5092602085127325], [1003.6821200090129, 2.0]]}),
        ),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "distance": 2.0, "operation": "new", "body_name": "A"})),
        (
            "solid.cylinder",
            json!({"base": [1002.0930582436632, 1.7479524746020687, -0.1], "axis": [0, 0, 1], "height": 3.0, "radius": 0.3926525266420826, "body_name": "T0"}),
        ),
        ("solid.combine", json!({"target": "A", "tools": ["T0"], "operation": "cut"})),
        (
            "solid.box",
            json!({"corner": [1002.5515960397017, 3.1017166599116797, 1.6245938696398623], "length": 1.6224338973792816, "width": 1.221074610818138, "height": 0.40842015239951607, "body_name": "T1"}),
        ),
        ("solid.combine", json!({"target": "A", "tools": ["T1"], "operation": "join"})),
        ("solid.chamfer", json!({"body": "A", "edges": [[1003.6821200090129, 2.0, 2.0]], "distance": 0.020000000000000004})),
        ("solid.fillet", json!({"body": "A", "edges": [[1003.6821200090129, 2.0, 2.0]], "radius": 0.2})),
    ] {
        run(&mut s, command, params);
    }
    let got = volume(&mut s);
    assert!((got - whole).abs() < 1e-3, "made anew: {got}");
}

/// #32052: a plate whose lower side touches the line y = 0 from below along a quintic spline that
/// parts from it very slowly, turned in space, and the part of it below that line: two pieces that
/// taper to nothing at the touch, where two faces nearly lie on each other. Told by a ray that hit
/// that thin edge, inside and outside came out swapped. The spline's own area under the line, 10 mm
/// deep, by its sections: 33.06589 mm³ on the left and 33.35719 on the right.
#[test]
fn the_pieces_below_a_slow_touch_are_solid_and_not_the_space_around_them() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let points = json!([
        [-10.0, -1.0],
        [-8.024505111305215, -0.6666666666666667],
        [-6.045556517492403, -0.33333333333333337],
        [-4.02621660784045, 0.0],
        [-0.026216607840450053, 0.0],
        [3.9737833921595502, 0.0],
        [5.9982885034647655, -0.33333333333333337],
        [8.019339909651952, -0.6666666666666667],
        [10.0, -1.0]
    ]);
    let knots = json!([
        -10.0,
        -10.0,
        -10.0,
        -10.0,
        -10.0,
        -10.0,
        -0.1225255565260755,
        -0.10525703093593974,
        0.09669954825976498,
        10.0,
        10.0,
        10.0,
        10.0,
        10.0,
        10.0
    ]);
    run(&mut s, "sketch.spline.control_knots", json!({"points": points, "degree": 5, "knots": knots}));
    run(&mut s, "sketch.line", json!({"points": [[-10.0, -1.0], [-10.0, 15], [10.0, 15], [10.0, -1.0]], "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Plate"}));
    let below = json!({"corner": [-11.0, -15, -1], "length": 22, "width": 15, "height": 12, "operation": "new_body", "body_name": "Box"});
    run(&mut s, "solid.box", below);
    run(&mut s, "solid.move", json!({"bodies": ["Plate", "Box"], "axis": [1, 2, 3], "angle": "37 deg"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "intersect"}));
    let mut got: Vec<f64> = s.model.state().bodies.iter().map(|b| b.measure().unwrap().volume).collect();
    got.sort_by(f64::total_cmp);
    assert!(got.len() == 2 && (got[0] - 33.06589).abs() < 1e-4 && (got[1] - 33.35719).abs() < 1e-4, "{got:?}");
}

/// #32052: `edit-spline-wall-0.72.0.sc`, saved by that release: a wall extruded 20 mm from a
/// spline through six control points, one point of its control net moved 3 mm in y by an Edit
/// Face. The edit belongs to the net it was made on, with each joint of the spline held three
/// times. The wall keeps that net when the design is rebuilt, so the edited wall is the saved one:
/// 1075.272232 mm² in 0.72.0.
#[test]
fn an_edit_face_on_a_spline_wall_saved_by_0_72_0_rebuilds_on_its_own_net() {
    let (mut s, said) = opened("edit-spline-wall-0.72.0.sc");
    assert!(!said.contains("came out differently") && !said.contains("no longer builds"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let area = measured["bodies"][0]["area_mm2"].as_f64().unwrap();
    assert!((area - 1_075.272_232_179).abs() < 1e-6, "{area}");
    let net = run(&mut s, "model.control_net", json!({"body": "Wall", "face": [0, 0, 10]}));
    let knots: Vec<f64> = net["knots"]["u"].as_array().unwrap().iter().map(|t| t.as_f64().unwrap().round()).collect();
    assert_eq!(knots, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0]);
}

/// #32052: Offset Face on a ring revolved from a closed spline of six control points, its wall
/// moved 0.4674 mm into the ring. The wall holds each joint of the spline once, and its offset is
/// fitted to a ten-thousandth of the distance: the face had moved, and was refused as unmoved. The
/// ring is the spline's own offset turned round the axis, by Pappus' theorem on a dense polygon.
#[test]
fn a_wall_revolved_from_a_spline_is_moved_by_offset_face() {
    let points = [[4.867, 0.0], [2.895, 4.102], [-2.484, 4.037], [-5.738, 0.0], [-2.399, -5.079], [2.972, -3.156]];
    let (axis, distance) = (-20.112, -0.4674);
    // The uniform cubic B-spline of the points, each sample moved along its outward normal.
    let samples = 1000;
    let mut outline = Vec::new();
    for span in 0..points.len() {
        for sample in 0..samples {
            let t = f64::from(sample) / f64::from(samples);
            let at = [
                (1.0 - t) * (1.0 - t) * (1.0 - t) / 6.0,
                (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
                (-3.0 * t * t * t + 3.0 * t * t + 3.0 * t + 1.0) / 6.0,
                t * t * t / 6.0,
            ];
            let along = [-(1.0 - t) * (1.0 - t) / 2.0, (3.0 * t * t - 4.0 * t) / 2.0, (-3.0 * t * t + 2.0 * t + 1.0) / 2.0, t * t / 2.0];
            let sum = |weights: [f64; 4], axis: usize| -> f64 { (0..4).map(|i| weights[i] * points[(span + i) % points.len()][axis]).sum() };
            let (dx, dy) = (sum(along, 0), sum(along, 1));
            let length = (dx * dx + dy * dy).sqrt();
            outline.push((sum(at, 0) + distance * dy / length - axis, sum(at, 1) - distance * dx / length));
        }
    }
    let moment: f64 = (0..outline.len())
        .map(|i| {
            let ((x, y), (u, v)) = (outline[i], outline[(i + 1) % outline.len()]);
            (x * x + x * u + u * u) * (v - y) / 6.0
        })
        .sum();
    let whole = std::f64::consts::TAU * moment;
    assert!((whole - 5422.35).abs() < 0.01, "{whole}");

    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        ("sketch.spline.control_point", json!({"points": points, "periodic": true})),
        ("sketch.finish", json!({})),
        (
            "solid.revolve",
            json!({"sketch": "S", "axis": {"origin": [axis, 0, 0], "dir": [0, 1, 0]}, "angle": "360 deg", "operation": "new", "body_name": "A"}),
        ),
        ("solid.offset_face", json!({"faces": [[-35.58483333333333, -0.17366666666666664, 0.0]], "distance": distance})),
    ] {
        run(&mut s, command, params);
    }
    let got = volume(&mut s);
    assert!((got - whole).abs() < 1e-6 * whole, "{got}, by hand {whole}");
}
