use super::*;

/// The points and arcs of a `w` by `h` rectangle with corner radii `r`, from its lower left corner
/// round to the left.
fn rounded(s: &mut Session, w: f64, h: f64, r: [f64; 4]) {
    let corners = [[-w / 2.0, -h / 2.0], [w / 2.0, -h / 2.0], [w / 2.0, h / 2.0], [-w / 2.0, h / 2.0]];
    let along = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    for i in 0..4 {
        let next = (i + 1) % 4;
        let (d, e, b) = (along[i], along[next], r[next]);
        let from = |p: [f64; 2], x: f64, y: f64| [p[0] + d[0] * x + e[0] * y, p[1] + d[1] * x + e[1] * y];
        let (start, end) = (from(corners[next], -b, 0.0), from(corners[next], 0.0, b));
        let slack = b * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        run(s, "sketch.line", json!({"points": [from(corners[i], r[i], 0.0), start]}));
        run(s, "sketch.arc.three_point", json!({"start": start, "through": from(corners[next], -slack, slack), "end": end}));
    }
}

/// (#36147) A duct lofted from a rounded rectangle over another, one corner of which has a radius of
/// its own, to a circle thickens. Two of its neighbouring sides are nearly tangent along their seam:
/// they meet outward along one part of it and inward along the rest. Where they change over, the
/// place where their offsets cross is certain only to some hundred thousandths of a millimetre, and
/// the wall was refused for that.
///
/// The duct leaves both its end planes squarely, so each end is a geodesic, and by Gauss-Bonnet the
/// integral of its Gaussian curvature is zero, that of its seams included. With `H` that of its mean
/// curvature and `A` its area, the wall's other side has the area `A + 2 t H` and the wall the volume
/// `A t + t^2 H`: `t` times the mean of its two curved areas. (At a seam the offsets run on to where
/// they meet, which adds only the cube of its angle.)
#[test]
fn a_duct_whose_sides_change_over_along_a_seam_thickens() {
    for (corner, center, thickness) in [(8.0, [169.0, 149.0], 1.5), (7.0, [167.0, 148.0], 1.2)] {
        let mut s = Session::default();
        let (lean, leant) = (0.498475_f64, (1.0 - 0.498475_f64 * 0.498475).sqrt());
        run(
            &mut s,
            "sketch.create",
            json!({"plane": {"origin": [64.01656, 0, 110.87994], "x_dir": [0, 1, 0], "y_dir": [-0.5, 0, 0.75_f64.sqrt()]}, "name": "A"}),
        );
        rounded(&mut s, 54.4, 220.6, [4.5; 4]);
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "sketch.create",
            json!({"plane": {"origin": [101.17966, 39.44745, 145.013955], "x_dir": [0, 1, 0], "y_dir": [-lean, 0, leant]}, "name": "B"}),
        );
        rounded(&mut s, 60.0, 140.0, [5.0, 5.0, corner, 5.0]);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [center[0], 100, center[1]], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "name": "C"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 61}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"sketch": "A"}, {"sketch": "B"}, {"sketch": "C"}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "continuity": ["g1", "g1"], "body_name": "Duct"}));
        run(&mut s, "surface.thicken", json!({"bodies": ["Duct"], "thickness": thickness, "operation": "new", "body_name": "Wall"}));
        let volume = solidcraft_kernel::measure(&s.world_state().unwrap().body("Wall").unwrap().body).unwrap().volume;
        let faces = run(&mut s, "model.faces", json!({"body": "Wall"}));
        let faces = faces["faces"].as_array().unwrap();
        let curved: Vec<f64> = faces.iter().filter(|f| f["surface_type"] != "plane").map(|f| f["area"].as_f64().unwrap()).collect();
        assert_eq!((faces.len(), curved.len()), (18, 16), "the duct's 8 sides, their 8 offsets and a ring at each end");
        let want = curved.iter().sum::<f64>() * thickness / 2.0;
        assert!((volume - want).abs() < 2e-5 * want, "{corner}: {volume}, not {want}");
    }
}
