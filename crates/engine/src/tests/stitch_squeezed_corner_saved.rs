//! A Stitch refused at a trimmed corner by 0.70.0 builds when its design is opened (#37170).
use super::*;

/// `stitch-squeezed-corner-0.70.0.sc`, saved by SolidCraft 0.70.0, is #37170's part: two curved
/// upright sheets, both extended by 40 mm, trimmed against each other, and stitched. It was built
/// with `h` = 120 mm, where the Stitch works, and `h` was then changed to 90 mm. There the trim
/// leaves an edge of about 0.0001 mm at the corner, and 0.70.0 refused the Stitch ("Bad Gap"), so
/// the design holds the two loose sheets.
///
/// Opened, both are shown as saved, then the one sheet of two faces, the note naming the step that
/// builds now, and Undo shows the two as saved. A stitch only joins them, so its area is that of the two loose sheets,
/// less at most the sliver along the edge squeezed out (under 0.02 mm² of 22260).
#[test]
fn two_trimmed_sheets_left_loose_by_0_70_0_are_stitched() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-squeezed-corner-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let loose = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!((m["body_count"].as_u64(), m["total"]["faces"].as_u64()), (Some(2), Some(2)), "{when}: {m}");
        m["total"]["area_mm2"].as_f64().unwrap()
    };
    let area = loose(&mut opened, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Fin A");
    loose(&mut opened, "kept as saved");

    run(&mut opened, "edit.redo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let m = run(&mut opened, "inspect.measure", json!({}));
    let kernel = &m["bodies"][0]["kernel"];
    assert_eq!((m["body_count"].as_u64(), kernel["faces"].as_u64(), kernel["shells"].as_u64()), (Some(1), Some(2), Some(1)), "rebuilt: {m}");
    let stitched = m["total"]["area_mm2"].as_f64().unwrap();
    assert!((stitched - area).abs() < 0.02, "{stitched} against {area}");
}

/// (#37170) A box of six flat sheets, 20 × 6 × 100, its bottom and its side x = 20 each with an
/// extra edge 0.01 long from the corner (20, 0, 0). Squeezing both out leaves the long edge they
/// share ending 0.01 from the front's edges, so the corner needs a tolerance of twice that, 0.02.
/// Stitched, then cut off from x = 19.975 on, 0.025 from that corner: what is left is
/// 19.975 × 6 × 100 = 11985. The 0.02 stays inside the 0.025 the cut leaves; a third length
/// would reach past it.
#[test]
fn a_box_stitched_over_a_tiny_edge_takes_a_cut_close_to_that_corner() {
    let mut s = Session::default();
    let mut sheet = |name: &str, origin: [f64; 3], x: [f64; 3], y: [f64; 3], points: &[[f64; 2]]| {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x, "y_dir": y}}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": name, "body_name": name}));
    };
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let level = [[0.0, 0.0], [20.0, 0.0], [20.0, 6.0], [0.0, 6.0]];
    let bottom = [[0.0, 0.0], [20.0, 0.0], [20.0, 0.01], [20.0, 6.0], [0.0, 6.0]];
    let front = [[0.0, 0.0], [20.0, 0.0], [20.0, 100.0], [0.0, 100.0]];
    let left = [[0.0, 0.0], [6.0, 0.0], [6.0, 100.0], [0.0, 100.0]];
    let right = [[0.0, 0.0], [0.01, 0.0], [6.0, 0.0], [6.0, 100.0], [0.0, 100.0]];
    sheet("Bottom", [0.0, 0.0, 0.0], x, y, &bottom);
    sheet("Top", [0.0, 0.0, 100.0], x, y, &level);
    sheet("Front", [0.0, 0.0, 0.0], x, z, &front);
    sheet("Back", [0.0, 6.0, 0.0], x, z, &front);
    sheet("Left", [0.0, 0.0, 0.0], y, z, &left);
    sheet("Right", [20.0, 0.0, 0.0], y, z, &right);
    let sheets = ["Bottom", "Right", "Front", "Back", "Left", "Top"];
    run(&mut s, "surface.stitch", json!({"bodies": sheets, "name": "Stitch", "body_name": "Box", "tolerance": 0.1}));

    run(&mut s, "sketch.create", json!({"name": "Slab", "plane": {"origin": [19.975, -1.0, -1.0], "x_dir": x, "y_dir": y}}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [2.0, 0.0], [2.0, 8.0], [0.0, 8.0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slab", "distance": 102.0, "operation": "new", "body_name": "Tool"}));
    run(&mut s, "solid.combine", json!({"target": "Box", "tools": ["Tool"], "operation": "cut"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let left_over = volume(&mut s);
    assert!(rel(left_over, 11_985.0) < 1e-9, "{left_over}");
}
