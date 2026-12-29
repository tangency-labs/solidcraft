use super::*;
use solidcraft_math::det::DetMath;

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

/// #41578: a round opening of radius 10 whose rim is two half-ellipses lying in two slightly
/// tilted planes meeting at (±10, 0, 20) and rising at y = ±10 must fill near its rim (area
/// between π·10² and the two flat half-ellipses' area, height near the rim's rise) instead of
/// blowing up into a tall dome (214 mm high for a 0.1 mm rise). One half rising 3 mm and the
/// other falling 3 mm lies in a single plane and keeps its single planar face (327.99 mm²);
/// `continuity: "g1"` on the 0.1 mm crease builds a smooth tangent dome cap on the cylinder.
#[test]
fn a_two_curve_round_opening_with_nearly_flat_tilted_halves_fills_near_its_rim() {
    let build_tube = |r1: f64, r2: f64| -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CP1"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "through": [0, 10], "end": [-10, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "CP1", "curves": ["a1"], "distance": 40, "body_name": "P1"}));
        run(&mut s, "surface.trim", json!({"body": "P1", "plane": {"origin": [0, 0, 20], "normal": [0.0, -r1 / 10.0, 1.0]}, "keep": [0, 10, 1]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CP2"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "through": [0, -10], "end": [-10, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "CP2", "curves": ["a1"], "distance": 40, "body_name": "P2"}));
        run(&mut s, "surface.trim", json!({"body": "P2", "plane": {"origin": [0, 0, 20], "normal": [0.0, r2 / 10.0, 1.0]}, "keep": [0, -10, 1]}));
        run(&mut s, "surface.stitch", json!({"bodies": ["P1", "P2"], "allow_open": true}));
        s
    };

    let circle_area = std::f64::consts::PI * 100.0;
    for (r1, r2) in [(0.1_f64, 0.1_f64), (1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (6.0, 6.0)] {
        let mut s = build_tube(r1, r2);
        run(&mut s, "surface.patch", json!({"body": "P1", "edges": [[0.0, 10.0, 20.0 + r1], [0.0, -10.0, 20.0 + r2]], "body_name": "P"}));
        let body = s.world_state().unwrap().body("P").unwrap().body.clone();
        assert_eq!(body.face_count(), 5, "{r1}/{r2}: ring of 5 faces");
        let got = solidcraft_kernel::measure(&body).unwrap();
        let bounds = body.exact_bounds().unwrap();
        let max_area = 0.5 * circle_area * ((1.0 + (r1 / 10.0).det_powi(2)).sqrt() + (1.0 + (r2 / 10.0).det_powi(2)).sqrt());
        let rise_max = r1.max(r2);
        let z_min = bounds.min.z;
        let z_max = bounds.max.z;
        assert!(got.area >= circle_area - 1e-2 && got.area <= max_area + 1e-2, "{r1}/{r2}: area {} outside [{circle_area}, {max_area}]", got.area);
        assert!(z_min >= 20.0 - 1e-2 && z_max <= 20.0 + rise_max + 2e-2, "{r1}/{r2}: z=[{z_min}, {z_max}]");
    }

    // One half rising 3 mm and the other falling 3 mm lies in a single tilted plane: 1 face,
    // exact ellipse area π·10·√(10² + 3²) ≈ 327.99 mm².
    let mut s = build_tube(3.0, -3.0);
    run(&mut s, "surface.patch", json!({"body": "P1", "edges": [[0.0, 10.0, 23.0], [0.0, -10.0, 17.0]], "body_name": "P"}));
    let flat = s.world_state().unwrap().body("P").unwrap().body.clone();
    assert_eq!(flat.face_count(), 1, "+3/-3: single planar face");
    let flat_area = solidcraft_kernel::measure(&flat).unwrap().area;
    let exact_ellipse = circle_area * (1.0 + 0.09_f64).sqrt();
    assert!((flat_area - exact_ellipse).abs() < 1e-2, "+3/-3: area {flat_area} against {exact_ellipse}");

    // With G1 continuity, a rim 0.001 mm off level matches the level rim's tangent cap height
    // (~4.77 mm) without jumping, and the 0.1 mm crease (refused on main) builds a smooth tangent
    // dome cap (~5.6 mm high).
    let g1_height = |rise: f64| -> (f64, f64) {
        let mut s = build_tube(rise, rise);
        run(
            &mut s,
            "surface.patch",
            json!({"body": "P1", "edges": [[0.0, 10.0, 20.0 + rise], [0.0, -10.0, 20.0 + rise]], "continuity": "g1", "body_name": "P"}),
        );
        let body = s.world_state().unwrap().body("P").unwrap().body.clone();
        assert_eq!(body.face_count(), 5, "g1 {rise}: ring of 5 faces");
        let area = solidcraft_kernel::measure(&body).unwrap().area;
        let bounds = body.exact_bounds().unwrap();
        assert!(bounds.min.z >= 20.0 - 1e-2, "g1 {rise}: z_min={}", bounds.min.z);
        (bounds.max.z - 20.0, area)
    };
    let (h_level, _) = g1_height(0.0);
    let (h_tiny, _) = g1_height(0.001);
    assert!((h_tiny - h_level).abs() < 0.05, "g1 0.001 mm off level jumped: {h_tiny} vs level {h_level}");
    let (h_01, g1_area) = g1_height(0.1);
    assert!(g1_area > circle_area && g1_area < 2.0 * circle_area + 50.0, "g1 0.1/0.1 area {g1_area}");
    assert!(h_01 > h_level - 0.5 && h_01 < h_level + 1.5, "g1 0.1/0.1 height {h_01} vs level {h_level}");
}
