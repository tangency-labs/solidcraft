use super::*;

/// The duct, solid.
fn duct(s: &mut Session) {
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
}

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
        duct(s);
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

/// The Shell window's live preview of that duct. Its quick pass refuses the wall, marked as not
/// tried in full yet, so the window starts its full pass, which builds it and lets OK be pressed.
/// The quick pass runs first: a full one leaves its result in the cache, where the quick one
/// would find it.
#[test]
fn a_ducts_quick_shell_preview_leaves_the_answer_to_the_full_one() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        assert!(!s.doc.certify_geometry);
        duct(&mut s);
        let shell = vec![("solid.shell".to_string(), json!({"thickness": 0.5, "faces": [], "body": "Duct"}))];
        let Err(quick) = s.preview_world_evaluated(&shell) else { panic!("the quick preview refuses the wall") };
        assert!(quick.is_unretried(), "{quick}");
        let mut full = s.scratch();
        full.model.set_preview_certified(true);
        if let Err(e) = full.preview_world_evaluated(&shell) {
            panic!("the full preview builds the wall: {e}");
        }
    });
}
