//! Steps on a cut along a sketch spline, which leaves one edge (#37612) where it left one for each
//! piece of the spline (#38786).
use super::*;
use cad_geom::det::DetMath;

/// The three designs of the issue: two chamfers of 0.4 round a plate cut along a closed spline, and
/// a sheet extended by 1.5 at an open one.
fn designs() -> Vec<Vec<Value>> {
    serde_json::from_str(include_str!("fixtures/one-edge-spline-cuts.json")).expect("the designs")
}

/// `check` on the bodies as a design that certifies its geometry builds them, and as one that does
/// not, the default in the app.
fn both_ways(check: impl Fn()) {
    check();
    solidcraft_kernel::rigor::following_designs(&check);
}

/// The body `name` after the commands, as `inspect.measure` gives it.
fn made(commands: &[Value], name: &str) -> Value {
    let mut s = Session::default();
    for c in commands {
        run(&mut s, c["command"].as_str().expect("a command"), c["params"].clone());
    }
    let bodies = run(&mut s, "inspect.measure", json!({}));
    bodies["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == name).expect("the body").clone()
}

/// The plate has the cut's area times its thickness. The chamfer takes, at each depth `z` under 0.4,
/// the strip between the cut and its parallel curve `0.4 - z` inside the plate. Both worked out from
/// the periodic spline through the sketch's points: 1370.5527 less 7.2951, and 7428.2494 less 7.9125.
#[test]
fn a_chamfer_round_a_one_edge_spline_cut_is_built() {
    both_ways(|| {
        for (commands, volume) in designs().iter().zip([1363.2576, 7420.3368]) {
            let plate = made(commands, "P");
            let got = plate["volume_mm3"].as_f64().expect("a volume");
            assert!((got - volume).abs() < 1e-3, "{got}, not {volume}");
        }
    });
}

/// A chamfer of 0.6 along an open cut whose knots are at its dips. A ray from inside the plate, along
/// the cut, dips out and in again beside such a knot, and the chamfer must not take the plate for cut
/// in two there. The volume is worked out as above, from the natural spline through the points.
#[test]
fn a_chamfer_along_a_cut_that_dips_beside_a_knot_is_built() {
    let commands: Vec<Value> = serde_json::from_str(include_str!("fixtures/one-edge-spline-cut-dip.json")).expect("the design");
    both_ways(|| {
        let plate = made(&commands, "P");
        let got = plate["volume_mm3"].as_f64().expect("a volume");
        assert!((got - 8670.9453).abs() < 1e-3, "{got}");
    });
}

/// The cut moves 1.5 out along its normals and, where it then ends short of the sheet's side, runs
/// on straight to it. The area under that line, from the natural spline through the sketch's
/// points, is 1541.1067.
#[test]
fn a_sheet_is_extended_at_a_one_edge_spline_cut() {
    both_ways(|| {
        let sheet = made(designs().last().expect("the sheet"), "B");
        let got = sheet["area_mm2"].as_f64().expect("an area");
        assert!((got - 1541.1067).abs() < 1e-3, "{got}");
        assert_eq!(sheet["faces"], 1);
    });
}

/// Two of the issue's designs saved by 0.70.0, whose spline cuts left one edge for each piece of the
/// spline: the chamfered plate and the extended sheet, on
/// which only the picked piece moved out. They open and are built again as they were
/// saved, with nothing to say.
#[test]
fn designs_with_spline_cuts_saved_by_0_70_0_open_unchanged() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    for (file, name, what, saved) in [
        ("one-edge-spline-cut-chamfer-0.70.0.sc", "P", "volume_mm3", 7420.3368),
        ("one-edge-spline-cut-extend-0.70.0.sc", "B", "area_mm2", 1459.4751),
    ] {
        both_ways(|| {
            let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
            run(&mut s, "doc.open", json!({"path": fixtures.join(file)}));
            let read = |s: &mut Session| {
                let bodies = run(s, "inspect.measure", json!({}));
                let body = bodies["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == name).expect("the body").clone();
                (body[what].as_f64().expect("a size"), body["faces"].clone())
            };
            let opened = read(&mut s);
            assert!((opened.0 - saved).abs() < 1e-3, "{file}: {opened:?}");
            let said = s.settle_recheck(true).join(" ");
            assert!(!said.contains("came out differently"), "{file}: {said}");
            let again = read(&mut s);
            // The two bodies' edges were fitted by different versions: 2e-8 of the size apart is the same body.
            assert!((again.0 - opened.0).abs() < 2e-8 * opened.0 && again.1 == opened.1, "{file}: {again:?}, saved {opened:?}");
        });
    }
}

/// A plate cut along a closed spline and chamfered by 0.933, saved by 0.73.0, whose cuts leave one
/// edge and whose chamfer there is 0.013 mm³ too large. It opens as it was saved and says that the
/// plate came out differently; Undo shows the plate as it is built now, and Redo the saved one.
///
/// Worked out as above, from the periodic spline through the sketch's points: the cut's area
/// 592.731021 times 3.07, less L c²/2 - π c³/3 for its length L = 90.757610 and c = 0.933, the strips
/// L d - π d² between the cut and its parallel curves added up over d from 0 to c.
#[test]
fn a_chamfer_round_a_spline_cut_saved_by_0_73_0_stays_as_saved_until_undo() {
    const SAVED: f64 = 1_781.046_381;
    const EXACT: f64 = 1_781.032_981;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/one-edge-spline-cut-chamfer-0.73.0.sc");
    both_ways(|| {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let holds = |s: &mut Session, volume: f64, when: &str| {
            let bodies = run(s, "inspect.measure", json!({}));
            let plates: Vec<&Value> = bodies["bodies"].as_array().into_iter().flatten().filter(|b| b["name"] == "P").collect();
            assert_eq!(plates.len(), 1, "{when}: {bodies}");
            let got = plates[0]["volume_mm3"].as_f64().expect("a volume");
            assert!((got - volume).abs() < 1e-4, "{when}: {got}, not {volume}");
        };
        holds(&mut s, SAVED, "opened");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("P came out differently") && said.contains("The body as it was saved is kept"), "{said}");
        holds(&mut s, SAVED, "rebuilt");
        run(&mut s, "edit.undo", json!({}));
        holds(&mut s, EXACT, "undone");
        run(&mut s, "edit.redo", json!({}));
        holds(&mut s, SAVED, "redone");
    });
}

/// Twice the signed area between the origin and the cubic with the control points `p`. The
/// integrand `x y' - y x'` has degree 4, which Simpson's rule over 200 steps takes to 1e-9 here.
fn swept_by_cubic(p: &[[f64; 2]]) -> f64 {
    let at = |t: f64| {
        let u = 1.0 - t;
        let on = |i: usize| u * u * u * p[0][i] + 3.0 * u * u * t * p[1][i] + 3.0 * u * t * t * p[2][i] + t * t * t * p[3][i];
        let speed = |i: usize| 3.0 * (u * u * (p[1][i] - p[0][i]) + 2.0 * u * t * (p[2][i] - p[1][i]) + t * t * (p[3][i] - p[2][i]));
        on(0) * speed(1) - on(1) * speed(0)
    };
    let step = 1.0 / 200.0;
    (0..100).map(|i| f64::from(i) * 2.0 * step).map(|t| step / 3.0 * (at(t) + 4.0 * at(t + step) + at(t + 2.0 * step))).sum()
}

/// A block of 100 x 100 x `height` centred over the origin, extruded with an outline of one cubic
/// control point spline (`points[..4]`) and lines on through the rest of `points`: the outline's
/// area and the answer of the last command.
fn block_with_outline(height: f64, points: &[[f64; 2]], extrude: Value) -> (Session, f64, Result<Value>) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
    run(&mut s, "sketch.line", json!({"points": [[-50, -50], [50, -50], [50, 50], [-50, 50]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "B", "operation": "new_body", "distance": height}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C", "project_edges": false}));
    run(&mut s, "sketch.spline.control_point", json!({"points": points[..4], "degree": 3}));
    let rest: Vec<[f64; 2]> = points[3..].iter().chain(&points[..1]).copied().collect();
    let mut twice = swept_by_cubic(points);
    for w in rest.windows(2) {
        run(&mut s, "sketch.line", json!({"points": w}));
        twice += w[0][0] * w[1][1] - w[0][1] * w[1][0];
    }
    run(&mut s, "sketch.finish", json!({}));
    let made = s.execute("solid.extrude", &extrude);
    (s, twice.abs() / 2.0, made)
}

/// #42494: a cut as deep as the block along a curve with a turn too sharp for the check of a body
/// by itself. The walls it leaves in the block pass, so the cut takes the outline as it is and has
/// one wall along the curve: 8 faces, not one more for each piece.
#[test]
fn a_cut_along_a_sharp_turn_keeps_one_wall_where_that_builds() {
    let points = [[20.0, 0.0], [32.04, 4.81], [32.45, 4.84], [20.0, 0.24]];
    both_ways(|| {
        let (mut s, area, made) = block_with_outline(12.0, &points, json!({"sketch": "C", "operation": "cut", "distance": 12}));
        made.expect("the cut");
        let body = &run(&mut s, "inspect.measure", json!({}))["bodies"][0];
        let (got, want) = (body["volume_mm3"].as_f64().expect("a volume"), 12.0 * (1e4 - area));
        assert!((got - want).abs() < 1e-3, "{got}, not {want}");
        assert_eq!(body["faces"], 8);
    });
}

/// #42494: a boss on an outline with such a turn is refused as it is, and is made with the curve
/// cut round the turn. It stands on the block's underside and comes out 5 above the block.
#[test]
fn a_boss_with_a_sharp_turn_is_joined_with_the_curve_cut() {
    let points = [[0.0, 0.0], [6.5887, 2.3187], [19.2516, 4.3698], [18.7399, 4.2759], [18.7399, -36.0], [0.0, -36.0]];
    both_ways(|| {
        let (mut s, area, made) = block_with_outline(12.0, &points, json!({"sketch": "C", "operation": "join", "distance": 17}));
        let boss = made.expect("the boss")["name"].clone();
        let (got, want) = (volume(&mut s), 12e4 + 5.0 * area);
        assert!((got - want).abs() < 1e-2, "{got}, not {want}");
        // A copy of it 25 to the side, clear of the first, is made the same way.
        run(&mut s, "solid.pattern.rectangular", json!({"features": [boss], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25}));
        let (got, want) = (volume(&mut s), 12e4 + 10.0 * area);
        assert!((got - want).abs() < 1e-2, "{got}, not {want}");
    });
}

/// #42492: the smallest radius the check of a body takes grows with the curve's box along the
/// world's axes. The radius at the top of this arch is 1/600: more than 1/10000 of its box standing
/// upright, and less turned a little on a slanted plane. It is built either way, with two walls
/// where the arch passes as it is and four where it is cut round its top.
#[test]
fn an_arch_with_a_sharp_top_is_extruded_whatever_way_it_faces() {
    let (a, b) = (0.5_f64.sqrt(), 1.0 / 6.0_f64.sqrt());
    let slanted = json!({"origin": [0, 0, 0], "x_dir": [a, -a, 0.0], "y_dir": [b, b, -2.0 * b]});
    let arch = [[0.0, 0.0], [584.0 / 60.0, 16.0], [16.0 / 60.0, 16.0], [10.0, 0.0]];
    for (plane, angles) in [(json!("XY"), [0.0_f64, 45.0, 90.0]), (slanted, [0.0, 20.0, 90.0])] {
        for angle in angles {
            let (sin, cos) = angle.to_radians().det_sin_cos();
            let points = arch.map(|[x, y]| [x * cos - y * sin, x * sin + y * cos]);
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": plane, "project_edges": false}));
            run(&mut s, "sketch.spline.control_point", json!({"points": points, "degree": 3}));
            run(&mut s, "sketch.line", json!({"points": [points[3], points[0]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "new_body"}));
            let body = &run(&mut s, "inspect.measure", json!({}))["bodies"][0];
            // 1/2 of the integral of x dy - y dx: the arch's two feet are on a line through the origin
            let (got, want) = (body["volume_mm3"].as_f64().expect("a volume"), 1.5 * swept_by_cubic(&arch).abs());
            assert!((got - want).abs() < 1e-3, "{angle} on {plane}: {got}, not {want}");
            let upright = plane == json!("XY") && angle != 45.0;
            assert!(!upright || body["faces"] == 4, "{angle} on {plane}: {body}");
        }
    }
}

/// #42494: a tool that is not a valid solid with the curve cut round its turn either. A boolean
/// that did not notice gave the tool for the part, 39,789 of a block of 400,000. The cut is made
/// right or not at all.
#[test]
fn a_cut_never_leaves_the_tool_for_the_part() {
    let points = [[30.8349, -3.3019], [30.85, -3.3029], [16.425, -1.1576], [2.0, 0.0], [2.0, -36.0], [30.8349, -36.0]];
    both_ways(|| {
        let (mut s, area, made) = block_with_outline(40.0, &points, json!({"sketch": "C", "operation": "cut", "distance": 40}));
        let want = if made.is_ok() { 40.0 * (1e4 - area) } else { 4e5 };
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-2, "{got}, not {want}: {made:?}");
    });
}
