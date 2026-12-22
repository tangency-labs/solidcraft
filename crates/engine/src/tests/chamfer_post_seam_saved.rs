use super::*;

/// The design of `chamfer-post-seam-second-combine-0.69.0.sc` (#36264): a `50 × 20 × 10` box from
/// `(-25, -10, 0)` (Part) joined in one Combine to R10 cylinders 10 high at `(±25, 0, 0)`, a R10
/// post 20 high at `(25, 0, 0)` turned 90 degrees about its own axis and joined in a second
/// Combine, and a 1 mm chamfer of the two top rims, the left end arc and the post's foot
/// without their tangent chain.
fn post_turned_and_chamfered(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [-25, -10, 0], "length": 50, "width": 20, "height": 10, "body_name": "Part"}));
    run(s, "solid.cylinder", json!({"base": [-25, 0, 0], "radius": 10, "height": 10, "body_name": "CL"}));
    run(s, "solid.cylinder", json!({"base": [25, 0, 0], "radius": 10, "height": 10, "body_name": "CR"}));
    run(s, "solid.combine", json!({"target": "Part", "tools": ["CL", "CR"]}));
    run(s, "solid.cylinder", json!({"base": [25, 0, 0], "radius": 10, "height": 20, "body_name": "Post"}));
    run(s, "solid.move", json!({"bodies": ["Post"], "axis": [0, 0, 1], "origin": [25, 0, 0], "angle": 90}));
    run(s, "solid.combine", json!({"target": "Part", "tools": ["Post"]}));
    let edges = [[0, -10, 10], [0, 10, 10], [-35, 0, 10], [15, 0, 10]];
    run(s, "solid.chamfer", json!({"edges": edges, "distance": 1, "tangent_chain": false, "body": "Part"}));
}

/// Part's volume and face count.
fn part(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({"bodies": ["Part"]}));
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().expect("a volume"), b["faces"].as_u64().expect("a face count"))
}

/// #36264: SolidCraft 0.69.0 saved `chamfer-post-seam-second-combine-0.69.0.sc` from the design
/// above, when the post's seam, ending on its foot inside the corner where the `y = 10` rim runs
/// tangentially into the foot, had the foot chamfered in two pieces: 16234.145561 mm³ with 15
/// faces (its CLI measured both when saving the fixture). This build takes the seam off the
/// whole chain first (the blend family's pending result version,
/// `blend-seam-off-unpicked-run-on-piece.txt`) and builds the unturned post's chamfer, 16230.653924
/// mm³ with 11 faces, so the saved chamfer is not this build's result: opened, it is shown as
/// saved, the rebuild says Part came out differently and keeps it, and Undo shows it rebuilt,
/// as the design built fresh here.
#[test]
fn a_chamfer_beside_a_post_seam_saved_by_0_69_0_says_it_came_out_differently() {
    let near = |(v, faces): (f64, u64), want: (f64, u64), what: &str| {
        assert!((v - want.0).abs() < 1e-4 && faces == want.1, "{what}: {v} with {faces} faces, expected {want:?}");
    };
    let (saved, now) = ((16234.145561, 15), (16230.653924, 11));
    let mut fresh = Session::default();
    post_turned_and_chamfered(&mut fresh);
    near(part(&mut fresh), now, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-post-seam-second-combine-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(part(&mut opened), saved, "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    near(part(&mut opened), saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(part(&mut opened), now, "rebuilt");
}
