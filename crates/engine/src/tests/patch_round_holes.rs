use super::*;
use cad_geom::det::DetMath;

/// A square 200 wide with the middle of one side `out` out and `up` up, times `size`, about `at`.
fn pulled_loop(up: f64, out: f64, size: f64, at: [f64; 3]) -> Vec<[f64; 3]> {
    [[-100.0, -100.0, 0.0], [0.0, -100.0 - out, up], [100.0, -100.0, 0.0], [100.0, 100.0, 0.0], [-100.0, 100.0, 0.0]]
        .map(|p| [0, 1, 2].map(|d| p[d] * size + at[d]))
        .to_vec()
}

/// `loop_` and its copy `up` higher drawn, walls `W` lofted between them, and a patch `E` over the
/// lower loop and `T` over the upper one, with `extra` parameters. What the first patch answered.
fn walls_and_patches(s: &mut Session, loop_: &[[f64; 3]], up: f64, extra: &Value) -> Value {
    let n = loop_.len();
    let raised = |z: f64| -> Vec<[f64; 3]> { loop_.iter().map(|p| [p[0], p[1], p[2] + z]).collect() };
    let curves: Vec<String> = (1..=n).map(|k| format!("w{k}")).collect();
    let middles = |l: &[[f64; 3]]| -> Vec<[f64; 3]> { (0..n).map(|k| [0, 1, 2].map(|d| 0.5 * (l[k][d] + l[(k + 1) % n][d]))).collect() };
    for (name, l) in [("P", raised(0.0)), ("Q", raised(up))] {
        run(s, "sketch.create3d", json!({"name": name}));
        for k in 0..n {
            run(s, "sketch.line3d", json!({"points": [l[k], l[(k + 1) % n]]}));
        }
        run(s, "sketch.finish", json!({}));
    }
    run(s, "surface.loft", json!({"sections": [{"sketch": "P", "curves": curves}, {"sketch": "Q", "curves": curves}], "body_name": "W"}));
    let mut said = Value::Null;
    for (name, l) in [("T", raised(up)), ("E", raised(0.0))] {
        let mut p = json!({"body": "W", "edges": middles(&l), "body_name": name});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        said = run(s, "surface.patch", p);
    }
    said
}

/// The faces of `name` and its lowest and highest z.
fn faces_and_heights(s: &mut Session, name: &str) -> (usize, [f64; 2]) {
    let body = s.world_state().unwrap().body(name).unwrap().body.clone();
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let z = mesh.positions.iter().fold([f64::MAX, f64::MIN], |[l, h], p| [l.min(p.z), h.max(p.z)]);
    (body.face_count(), z)
}

/// A corner nearly straight from above and bent in height forced a steep slope on the one smooth
/// sheet of a patch, which 0.75.0 carried to z = -98.3 under a loop from 0 to 20 (#42569). The
/// patch is five patches about a centre now, within the loop's heights, at a hundredth and a
/// hundred times the size and far from the origin too. Its copy 30 higher closes the walls to the plan
/// area times 30: `(200^2 + 200 * 2 / 2) * 30` = 1206000.
#[test]
fn a_patch_over_a_corner_nearly_straight_from_above_stays_in_its_loops_heights() {
    for (size, at) in [(1.0, [0.0; 3]), (0.01, [0.0; 3]), (100.0, [0.0; 3]), (1.0, [5000.0, -7000.0, 3000.0])] {
        let mut s = Session::default();
        let said = walls_and_patches(&mut s, &pulled_loop(20.0, 2.0, size, at), 30.0 * size, &json!({}));
        assert!(!said.to_string().contains("past its loop"), "{said}");
        let (faces, [low, high]) = faces_and_heights(&mut s, "E");
        assert_eq!(faces, 5, "times {size} at {at:?}");
        let share = [(low - at[2]) / size, (high - at[2]) / size];
        assert!(share[0] > -0.02 && share[1] < 20.02, "times {size} at {at:?}: {share:?}");
        run(&mut s, "surface.stitch", json!({"bodies": ["W", "E", "T"]}));
        let want = 1_206_000.0 * size * size * size;
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-6, "times {size} at {at:?}: {got} against {want}");
    }
}

/// What comes next works on the five patches. A sheet of area `A` thickened by `t` to one side and
/// to the other has the volumes `t A +- t^2 M + t^3 K / 3` (Steiner; `M` and `K` its whole mean and
/// Gauss curvature), so their mean is `t A` but for the last term, 9 K for 3 mm: `K` is minus what
/// the sheet's normals sweep of the unit sphere, under 0.5 here, so within 5 mm^3 of 121311. An offset
/// keeps the five faces, and a round of the closed solid's rims takes a little off.
#[test]
fn a_patch_about_a_centre_thickens_offsets_and_takes_a_round() {
    let sheet = |then: &str, p: Value| {
        let mut s = Session::default();
        walls_and_patches(&mut s, &pulled_loop(20.0, 2.0, 1.0, [0.0; 3]), 30.0, &json!({}));
        let area = solidcraft_kernel::measure(&s.world_state().unwrap().body("E").unwrap().body).unwrap().area;
        run(&mut s, then, p);
        (s, area)
    };
    let thick = [3, -3].map(|t| {
        let (s, area) = sheet("surface.thicken", json!({"bodies": ["E"], "thickness": t, "body_name": "P"}));
        (solidcraft_kernel::measure(&s.world_state().unwrap().body("P").unwrap().body).unwrap().volume, area)
    });
    let mean = 0.5 * (thick[0].0 + thick[1].0);
    assert!((mean - 3.0 * thick[0].1).abs() < 5.0, "{thick:?}");
    // A point a little in from each corner of the loop is on its own patch.
    let corners = pulled_loop(20.0, 2.0, 1.0, [0.0; 3]);
    let faces: Vec<[f64; 3]> = corners.iter().map(|p| [0.97 * p[0], 0.97 * p[1] - 0.012, 0.97 * p[2] + 0.12]).collect();
    let (mut s, _) = sheet("surface.offset", json!({"body": "E", "faces": faces, "distance": 1, "body_name": "O"}));
    assert_eq!(faces_and_heights(&mut s, "O").0, 5);
    let (mut s, _) = sheet("surface.stitch", json!({"bodies": ["W", "E", "T"]}));
    let along = |k: usize, f: f64| [0, 1, 2].map(|d| corners[k][d] + (corners[(k + 1) % 5][d] - corners[k][d]) * f);
    let rim: Vec<[f64; 3]> = (0..5).flat_map(|k| [along(k, 0.25), along(k, 0.75)]).collect();
    run(&mut s, "solid.fillet", json!({"edges": rim, "radius": 0.5}));
    // At most r^2 off each of the rim's 5 edges, 801 mm long together.
    let left = volume(&mut s);
    assert!(left < 1_206_000.0 && left > 1_206_000.0 - 0.25 * 820.0, "{left}");
}

/// A crown is taken by one smooth sheet only, so there the patch still runs out, and says how far;
/// a middle pulled 80 out forces a slope of 0.25 only, and keeps its one face without a word.
#[test]
fn a_patch_that_still_leaves_its_loop_says_so() {
    let mut s = Session::default();
    walls_and_patches(&mut s, &pulled_loop(20.0, 2.0, 1.0, [0.0; 3]), 30.0, &json!({"crown": 0.1}));
    let (faces, [low, _]) = faces_and_heights(&mut s, "E");
    assert!(faces == 1 && low < -20.0, "{faces} faces, lowest {low}");
    let told = |s: &Session| s.model.results.iter().any(|r| r.warning.as_deref().is_some_and(|w| w.contains("mm past its loop")));
    assert!(told(&s));
    let mut s = Session::default();
    walls_and_patches(&mut s, &pulled_loop(20.0, 80.0, 1.0, [0.0; 3]), 30.0, &json!({}));
    assert_eq!(faces_and_heights(&mut s, "E").0, 1);
    assert!(!told(&s));
}

/// `patch-steep-corner-0.75.0.sc`, saved by SolidCraft 0.75.0: walls on the loop above and the patch
/// `E`, one face down to z = -98.3. It opens as saved and says that it came out differently; Undo shows
/// this build's five patches.
#[test]
fn a_steep_patch_saved_by_0_75_0_opens_as_saved_and_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-steep-corner-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let as_saved = |s: &mut Session| {
        let (faces, [low, _]) = faces_and_heights(s, "E");
        assert!(faces == 1 && (low + 98.3).abs() < 0.1, "{faces} faces, lowest {low}");
    };
    as_saved(&mut s);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains('E') && said.contains("came out differently"), "{said}");
    as_saved(&mut s);
    run(&mut s, "edit.undo", json!({}));
    let (faces, [low, _]) = faces_and_heights(&mut s, "E");
    assert!(faces == 5 && low > -0.02, "{faces} faces, lowest {low}");
}

/// Round holes in a gently curved sheet are filled G1 and G2 (#38015): the edge has many uneven
/// knots, rounding decided the control points only the fairing holds, and the fill was refused
/// because it folded. The sheet is the cylinder through `(-50, -rise)`, `(0, 0)` and `(50, -rise)`
/// of the XZ sketch, of radius `R = (50^2 + rise^2) / (2 rise)`, so the piece cut out of it has
/// the area `∫∫ R / sqrt(R^2 - x^2)` over the hole and the fill, tangent to the sheet all round,
/// lies close to it.
#[test]
fn round_holes_in_a_curved_sheet_are_filled_tangent_to_it() {
    // (rise, the hole's centre along x, its half axes, continuity)
    let holes = [
        (3.555, -3.769, [16.581; 2], "g1"),
        (2.421, 0.0, [8.757, 3.027], "g1"),
        (2.084, 0.0, [9.323; 2], "g2"),
        (3.745, 4.601, [31.448; 2], "g1"),
        (1.886, 0.0, [17.885; 2], "g1"),
        (1.725, 0.0, [25.519, 10.991], "g1"),
        (1.935, -9.196, [14.496; 2], "g1"),
    ];
    for (rise, centre, [a, b], continuity) in holes {
        let name = format!("rise {rise}, half axes {a} and {b}, {continuity}");
        let radius = (2500.0 + rise * rise) / (2.0 * rise);
        // The sketch's plane has its y axis down Z, so the sheet rises to either side.
        let height = |x: f64| radius - (radius * radius - x * x).sqrt();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -50, "name": "P"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-50, -rise], "through": [0, 0], "end": [50, -rise]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["a1"], "distance": 100, "body_name": "Sheet"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        if a == b {
            run(&mut s, "sketch.circle.center", json!({"center": [centre, 0], "radius": a}));
        } else {
            run(&mut s, "sketch.ellipse", json!({"center": [centre, 0], "major": [centre + a, 0], "minor_radius": b}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "Sheet", "curves": {"sketch": "Cut"}, "keep": [45, 45, height(45.0)]}));
        // A circle leaves one edge, an ellipse four.
        let (c, d) = (a * 0.5f64.sqrt(), b * 0.5f64.sqrt());
        let edges: Vec<[f64; 3]> = if a == b {
            vec![[centre - a, 0.0, height(centre - a)]]
        } else {
            [[c, d], [c, -d], [-c, d], [-c, -d]].map(|[x, y]| [centre + x, y, height(centre + x)]).to_vec()
        };
        run(&mut s, "surface.patch", json!({"body": "Sheet", "edges": edges, "continuity": continuity, "body_name": "Fill"}));
        let body = s.world_state().unwrap().body("Fill").unwrap().body.clone();
        // x = centre + a sin t makes the integrand smooth, so the midpoint rule is exact to rounding.
        let steps = 2000;
        let area: f64 = (0..steps)
            .map(|i| {
                let t = std::f64::consts::PI * ((f64::from(i) + 0.5) / f64::from(steps) - 0.5);
                let x = centre + a * t.det_sin();
                2.0 * a * b * t.det_cos().det_powi(2) * radius / (radius * radius - x * x).sqrt()
            })
            .sum::<f64>()
            * std::f64::consts::PI
            / f64::from(steps);
        let got = solidcraft_kernel::measure(&body).unwrap().area;
        assert!((got - area).abs() < 1e-3 * area, "{name}: area {got} against {area}");
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        let off = mesh.positions.iter().map(|p| (p.x.det_hypot(p.z - radius) - radius).abs()).fold(0.0, f64::max);
        assert!(off < 0.2, "{name}: {off} mm from the sheet");
        // The fill faces along the sheet's normal at every point of the mesh: a small steep spot
        // would not show in the distance. Its normals lean at most 0.45 degrees, 0.70.0's 9.7.
        assert_eq!(mesh.normals.len(), mesh.positions.len());
        let lean = mesh.positions.iter().zip(&mesh.normals).map(|(p, n)| {
            let out = Vec3::new(p.x, 0.0, p.z - radius).normalized().unwrap();
            n.normalized().unwrap().dot(out).abs()
        });
        let least = lean.fold(1.0, f64::min);
        assert!(least > 0.5f64.to_radians().det_cos(), "{name}: the fill leans, cosine {least}");
    }
}

/// `patch-round-hole-0.70.0.sc`, saved by SolidCraft 0.70.0: the last hole above, its sheet `d` =
/// 100 mm long. 0.70.0's fill is another surface than this build's, so the design opens as saved
/// and says so; Undo shows this build's, and so does an edit of `d`, which the hole doesn't
/// depend on. The area is the calculated one, 660.264463 mm^2: a cylinder's piece over a circle.
#[test]
fn a_round_hole_filled_by_0_70_0_opens_as_saved_and_says_it_came_out_differently() {
    let area = |s: &mut Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Fill").unwrap().body).unwrap().area;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-round-hole-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = area(&mut s);
    assert!((saved - 660.272716).abs() < 1e-5, "0.70.0's own fill: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Fill") && said.contains("came out differently"), "{said}");
    assert!((area(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = area(&mut s);
    assert!((rebuilt - 660.264463).abs() < 0.005, "rebuilt: {rebuilt}");
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "102 mm"}));
    let longer = area(&mut s);
    assert!((longer - 660.264463).abs() < 0.005, "on a longer sheet: {longer}");
}
