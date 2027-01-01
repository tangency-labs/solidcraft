use super::*;

/// The design of `shelled-bent-rod-0.69.0.sc`: a disc of radius 5 swept along a 3D path of three
/// straight legs, 30 down, 25 along x and 20 along y, hollowed to a wall of 1 and open at its
/// start.
fn shelled_bent_rod(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Bent"}));
    run(s, "sketch.options", json!({"sketch": "Bent", "sketch_3d": true}));
    for leg in [[[0, 0, 0], [0, 0, -30]], [[0, 0, -30], [25, 0, -30]], [[25, 0, -30], [25, 20, -30]]] {
        run(s, "sketch.line3d", json!({"points": leg}));
    }
    run(s, "sketch.finish", json!({}));
    let path = json!(["w1", "w2", "w3"]);
    run(s, "solid.sweep", json!({"sketch": "Round", "path_sketch": "Bent", "path": path, "operation": "new", "body_name": "Rod"}));
    run(s, "solid.shell", json!({"faces": [[0, 0, 0]], "thickness": 1}));
}

/// #37302: SolidCraft 0.70.0 saved `loft-shell-thick-at-a-seam-0.70.0.sc`: the issue's loft of an
/// ellipse, a circle and a slot, shelled 0.772 with its top open. The inner edge between two sides
/// ran on along another curve there, and the wall beside it came out too thick, 0.26 mm³ in all.
/// Opened now, the design is shown as saved at first, the rebuild says the body came out
/// differently, and Undo shows it with the right wall.
///
/// The volume runs smoothly with the wall. At 0.77 and 0.774 that release had the right walls,
/// 1299.708 and 1306.056 mm³, so the right volume at 0.772 lies halfway between them.
#[test]
fn a_loft_shell_saved_by_0_70_0_with_a_thick_wall_at_a_seam_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-thick-at-a-seam-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - 1_303.146_19).abs() < 1e-4, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    let halfway = 0.5 * (1_299.708_29 + 1_306.055_9);
    assert!((rebuilt - halfway).abs() < 0.01, "rebuilt: {rebuilt} against {halfway}");
}

/// #33642: SolidCraft 0.69.0 saved `shelled-bent-rod-0.69.0.sc` from the design above. The sweep
/// meets curves that coincide up to the second curve's end, where 0.69.0 trimmed the first curve's
/// interval instead of the second's. No crossing was missed here, so 0.69.0's rod is right, and
/// the rebuild on open (the pending result versions `*-curve-coincidence-trim.txt`) gives the same
/// rod: nothing is said and nothing is left unsaved.
///
/// By hand: the section is symmetric about the path, so a mitred corner adds outside the wedge it
/// removes inside, and a round of radius r along a path of length l holds `pi r^2 l`. The rod is
/// 75 long and the cavity, of radius 4, stops 1 short of its end: `pi (25 75 - 16 74) = 691 pi`.
#[test]
fn a_shelled_bent_rod_saved_by_0_69_0_reopens_as_saved() {
    let near = |s: &mut Session, what: &str| {
        let got = volume(s);
        assert!(rel(got, 691.0 * PI) < 1e-9, "{what}: {got} against {}", 691.0 * PI);
    };
    let mut fresh = Session::default();
    shelled_bent_rod(&mut fresh);
    near(&mut fresh, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-bent-rod-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(&mut opened, "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same rod: {said:?}");
    near(&mut opened, "rebuilt");
}
