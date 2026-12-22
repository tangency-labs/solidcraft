use super::*;

/// The design of `mutual-trim-shelf-in-pipe-0.69.0.sc`: the bottom half of a pipe of radius 5
/// along y = 2…8 (Pipe, the arc from (−5, 0) through (0, −5) to (5, 0) in x and z), a shelf
/// across it at z = −1 from x = −3 to 3 (Shelf), and the shelf trimmed with the pipe, keeping the
/// shelf and the pipe's bottom, extended and stitched.
fn shelf_in_pipe(s: &mut Session) {
    let plane = json!({"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(s, "sketch.create", json!({"name": "SP", "plane": plane}));
    run(s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [-5, 0], "sweep": 180, "id": "p1"}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "SP", "curves": ["p1"], "distance": 6, "body_name": "Pipe"}));
    run(s, "sketch.create", json!({"name": "SS", "plane": plane}));
    run(s, "sketch.line", json!({"points": [[-3, -1], [3, -1]], "ids": ["s1"]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "SS", "curves": ["s1"], "distance": 6, "body_name": "Shelf"}));
    let trim = json!({"body": "Shelf", "with": "Pipe", "keep": [0, 5, -1], "keep_with": [0, 5, -5], "extend": true, "stitch": true});
    run(s, "surface.trim", trim);
}

/// Each body's area, smallest first.
fn areas(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut a: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["area_mm2"].as_f64().unwrap()).collect();
    a.sort_by(f64::total_cmp);
    a
}

/// #36215: SolidCraft 0.69.0 saved `mutual-trim-shelf-in-pipe-0.69.0.sc` from the design above.
/// The plane z = −1 cuts the pipe at x = ±√24, so the pipe keeps its bottom between them:
/// 5 (π − 2 asin(1/5)) × 6. Both ends of the shelf stop short of the pipe, and 0.69.0 grew one of
/// them only, x = −3 out to −√24, so the shelf was (3 + √24) × 6 and the two sewed along one seam:
/// one sheet of `30 (π − 2 asin(1/5)) + 6 (3 + √24)`. This build grows both ends (the split
/// family's pending result version, `split-mutual-trim-every-short-side.txt`), the shelf
/// 2√24 × 6 and sewn along both: `30 (π − 2 asin(1/5)) + 12 √24`. So the saved sheet is not this
/// build's result: opened, the design is shown as saved, the rebuild says it came out
/// differently and keeps it, and Undo shows it rebuilt as built fresh here.
#[test]
fn a_mutual_trim_of_a_shelf_in_a_pipe_saved_by_0_69_0_says_it_came_out_differently() {
    let (pipe, root) = (30.0 * (PI - 2.0 * 0.2_f64.det_asin()), 24.0_f64.sqrt());
    let saved = [pipe + 6.0 * (3.0 + root)];
    let rebuilt = [pipe + 12.0 * root];
    let near = |got: Vec<f64>, want: &[f64], what: &str| {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-6), "{what}: {got:?} against {want:?}");
    };

    let mut fresh = Session::default();
    shelf_in_pipe(&mut fresh);
    near(areas(&mut fresh), &rebuilt, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mutual-trim-shelf-in-pipe-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(areas(&mut opened), &saved, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(areas(&mut opened), &saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(areas(&mut opened), &rebuilt, "rebuilt as built here");
}
