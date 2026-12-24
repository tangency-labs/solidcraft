use super::*;

/// A 27 x 58 mm block 10 mm long, lofted on 18.377 mm to a circle of radius 13.5 as wide as the
/// block, hollowed with a closed wall of 0.5 mm: a duct from a rectangle to a circle.
///
/// The quick try, with "Certify geometry" off, measures a gap between two of the moved faces at a
/// corner. The full try after it draws the faces' extensions its own way and closes it. #38609 made
/// the quick try's gap a final refusal, so these ducts no longer built; SolidCraft 0.70.0 and 0.71.0
/// both make 3125.383667 mm³ with 20 faces, and so does the full try alone.
#[test]
fn a_duct_whose_quick_shell_leaves_a_gap_is_hollowed_by_the_full_try() {
    let hollowed = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [-10, 0, 0], "length": 10, "width": 27, "height": 58, "body_name": "Duct"}));
        for (name, x) in [("Rectangle", 0.0), ("Circle", 18.377)] {
            run(s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": name}));
            if x == 0.0 {
                run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [27, 58]}));
            } else {
                run(s, "sketch.circle.center", json!({"center": [13.5, 29], "radius": 13.5}));
            }
            run(s, "sketch.finish", json!({}));
        }
        run(s, "solid.loft", json!({"sections": [{"sketch": "Rectangle"}, {"sketch": "Circle"}], "operation": "join", "targets": ["Duct"]}));
        run(s, "solid.shell", json!({"thickness": 0.5, "faces": [], "body": "Duct"}));
        let m = run(s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        let (volume, faces) = (body["volume_mm3"].as_f64().unwrap(), body["faces"].as_u64().unwrap());
        assert!(m["body_count"] == 1 && rel(volume, 3_125.383_667) < 1e-7 && faces == 20, "{volume} with {faces} faces");
    };
    solidcraft_kernel::rigor::following_designs(|| {
        let mut quick = Session::default();
        assert!(!quick.doc.certify_geometry);
        hollowed(&mut quick);
    });
    hollowed(&mut Session::default());
}
