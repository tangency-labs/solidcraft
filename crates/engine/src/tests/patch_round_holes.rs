use super::*;
use cad_geom::det::DetMath;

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
        // Filled before too, with a steep wrinkle and no message: 28 mm^2 too large (#38491).
        (11.565, 0.0, [25.993; 2], "g1"),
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
        // would not show in the distance. Its normals lean at most 0.45 degrees, 0.70.0's 9.7. The
        // fill meets the sheet's tangent planes at the rim only, so in the deepest sheet, three
        // times as curved as the others, it leans more: 1.1 degrees.
        let most = if rise > 10.0 { 1.25f64 } else { 0.5 };
        assert_eq!(mesh.normals.len(), mesh.positions.len());
        let lean = mesh.positions.iter().zip(&mesh.normals).map(|(p, n)| {
            let out = Vec3::new(p.x, 0.0, p.z - radius).normalized().unwrap();
            n.normalized().unwrap().dot(out).abs()
        });
        let least = lean.fold(1.0, f64::min);
        assert!(least > most.to_radians().det_cos(), "{name}: the fill leans, cosine {least}");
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

/// `patch-round-hole-wrinkle-0.70.0.sc`, saved by SolidCraft 0.70.0: the hole of #38491, which that
/// build filled with a wrinkle and no message. It opens as saved and says so, and Undo shows this
/// build's fill. The cylinder's piece over the circle has 2136.676717 mm^2; the fill meets the
/// sheet's tangent planes all round but isn't the cylinder, and is within a thousandth of it.
#[test]
fn a_wrinkled_fill_saved_by_0_70_0_opens_as_saved_and_is_smooth_when_rebuilt() {
    let area = |s: &mut Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Fill").unwrap().body).unwrap().area;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-round-hole-wrinkle-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = area(&mut s);
    assert!((saved - 2163.837628).abs() < 1e-5, "0.70.0's own fill: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Fill") && said.contains("came out differently"), "{said}");
    assert!((area(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = area(&mut s);
    assert!((rebuilt - 2136.676717).abs() < 2.137, "rebuilt: {rebuilt}");
}

/// `patch-round-hole-wrinkle-0.72.0.sc`, saved by SolidCraft 0.72.0: a round hole of radius
/// 30.643115695 in a sheet along a cubic curve, which that build filled with a wrinkle as large as a
/// quarter of the hole and no message. It opens as saved and says so, and Undo shows this build's
/// fill. The sheet's own piece over the circle, the integral of the curve's slope over it, has
/// 2987.3638 mm^2; the fill is within a thousandth of it.
#[test]
fn a_wrinkled_fill_saved_by_0_72_0_opens_as_saved_and_is_smooth_when_rebuilt() {
    let area = |s: &mut Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Fill").unwrap().body).unwrap().area;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-round-hole-wrinkle-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = area(&mut s);
    assert!((saved - 3776.130270).abs() < 1e-5, "0.72.0's own fill: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Fill") && said.contains("came out differently"), "{said}");
    assert!((area(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = area(&mut s);
    assert!((rebuilt - 2987.3638).abs() < 2.987, "rebuilt: {rebuilt}");
}

/// Two slots in a sheet 1 m wide, where smoothing by the usual spans alone goes wrong: at the first
/// rounding still decides that fill, which has 3.7 times the area; at the second its control points
/// double back unless it is stored on finer ones, and stitching it in is refused. Both fills are
/// as large as the piece cut out, to a thousandth, and stitch into the sheet.
#[test]
fn slots_in_a_large_curved_sheet_are_filled_and_stitch_into_it() {
    // (the sheet's rise at its ends, the slot's half circles' centres, its half width)
    let slots = [
        (91.774261054, [[-302.37828669, 201.855434755], [9.829825184, 45.342184209]]),
        (33.327868976, [[-77.393915219, -100.33063334], [-104.990400573, -150.599471473]]),
    ];
    let widths = [47.367405566, 11.404813089];
    for ((rise, [from, to]), half) in slots.into_iter().zip(widths) {
        let radius = (250_000.0 + rise * rise) / (2.0 * rise);
        let height = |x: f64| (radius * radius - x * x).sqrt() - radius;
        let area = |s: &mut Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -500, "name": "P"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-500, rise], "through": [0, 0], "end": [500, rise]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["a1"], "distance": 1000, "body_name": "Sheet"}));
        let whole = area(&mut s, "Sheet");
        // Along the slot and across it.
        let length = (to[0] - from[0]).det_hypot(to[1] - from[1]);
        let (ux, uy) = ((to[0] - from[0]) / length, (to[1] - from[1]) / length);
        let at = |c: [f64; 2], along: f64, across: f64| [c[0] + half * (along * ux - across * uy), c[1] + half * (along * uy + across * ux)];
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(&mut s, "sketch.line", json!({"points": [at(from, 0.0, -1.0), at(to, 0.0, -1.0)]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": to, "start": at(to, 0.0, -1.0), "end": at(to, 0.0, 1.0)}));
        run(&mut s, "sketch.line", json!({"points": [at(to, 0.0, 1.0), at(from, 0.0, 1.0)]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": from, "start": at(from, 0.0, 1.0), "end": at(from, 0.0, -1.0)}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "Sheet", "curves": {"sketch": "Cut"}, "keep": [-460, -460, height(460.0)]}));
        let left = area(&mut s, "Sheet");
        let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
        let edges = [at(middle, 0.0, -1.0), at(to, 1.0, 0.0), at(middle, 0.0, 1.0), at(from, -1.0, 0.0)].map(|[x, y]| [x, y, height(x)]);
        run(&mut s, "surface.patch", json!({"body": "Sheet", "edges": edges, "continuity": "g1", "body_name": "Fill"}));
        let fill = area(&mut s, "Fill");
        assert!((fill - (whole - left)).abs() < 1e-3 * (whole - left), "rise {rise}: {fill} against {}", whole - left);
        run(&mut s, "surface.stitch", json!({"bodies": ["Sheet", "Fill"], "body_name": "Whole"}));
        let stitched = area(&mut s, "Whole");
        assert!((stitched - left - fill).abs() < 1e-6 * stitched, "rise {rise}: {stitched} stitched, {left} and {fill} apart");
    }
}

/// A steep crown on a three-sided opening, almost half the opening's size high, stitches into its
/// floor (#39087). A column of the patch's control net turned back by 170.3 degrees at its top,
/// past the 170 the check takes for a fold, though the surface nowhere folds. A stitch moves
/// nothing, so the whole has the two sheets' area.
#[test]
fn a_steeply_crowned_three_sided_patch_stitches_into_its_floor() {
    let area = |s: &Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 600, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "H"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-600, 670.82039325], "end": [600, 670.82039325], "through": [0, 900]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "H", "curves": ["a1"], "distance": 1200, "body_name": "Floor"}));
    let hole = json!([[-14.733091198, 140.537201596], [-113.141484503, -84.656798268], [117.450686663, -78.569111049]]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.line", json!({"points": hole, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.trim", json!({"body": "Floor", "curves": {"sketch": "Hole"}, "keep": [[-560, -560, 704.556598152]]}));
    let edges = json!([
        [-63.937287851, 27.940201664, 897.726029044],
        [2.15460108, -81.612954659, 899.997420938],
        [51.358797733, 30.984045273, 898.533401658]
    ]);
    let crown = 0.497619857045825;
    run(&mut s, "surface.patch", json!({"edges": edges, "body": "Floor", "continuity": "g2", "body_name": "Cover", "crown": crown}));
    let sheets = area(&s, "Floor") + area(&s, "Cover");
    run(&mut s, "surface.stitch", json!({"bodies": ["Floor", "Cover"], "body_name": "Whole"}));
    let whole = area(&s, "Whole");
    assert!((whole - sheets).abs() < 1e-6 * sheets, "{whole} against {sheets}");
}

/// A round hole of radius 18.288 in a sheet along an arc, filled G2 with a crown of -0.1. The fill
/// weighed another way has an edge 0.0012 off one of its faces, more than the stitch allows, so the
/// plain fill stays, which sews to the sheet.
#[test]
fn a_crowned_fill_made_another_way_that_does_not_sew_is_not_taken() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -50, "name": "P"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-50, -2.587333848], "through": [0, 0], "end": [50, -2.587333848]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["a1"], "distance": 100, "body_name": "Sheet"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(&mut s, "sketch.circle.center", json!({"center": [-23.991631309, 1.666806271], "radius": 18.28771207}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.trim", json!({"body": "Sheet", "curves": {"sketch": "Cut"}, "keep": [[-46, -46, 2.189016987]]}));
    let edge = [-7.9426541, 10.43440248, 0.06511958];
    run(&mut s, "surface.patch", json!({"body": "Sheet", "edges": [edge], "continuity": "g2", "crown": -0.1, "body_name": "Fill"}));
    run(&mut s, "surface.stitch", json!({"bodies": ["Sheet", "Fill"], "body_name": "Whole"}));
}
