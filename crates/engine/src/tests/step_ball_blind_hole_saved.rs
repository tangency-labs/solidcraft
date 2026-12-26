use super::*;

/// The one body's volume.
fn ball(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #34324: SolidCraft 0.69.0 imported the issue's `ball.step` and saved the design as
/// `step-ball-blind-hole-0.69.0.sc`. The file writes a ball of radius 5 with a blind hole of
/// radius 3 along x, from the sphere down to x = 0, and its sphere's face has no seam: only the
/// hole's rim bounds it. 0.69.0 took the face for what the rim encloses and saved the small piece
/// cut off, 127.7581 mm3 (its CLI measured it when saving the fixture). This build reads the face
/// as the sphere less the hole (the exchange family's pending result version,
/// `exchange-closed-surface-without-a-seam.txt`), so the saved import is not this build's
/// result: opened, the design is shown as saved, the rebuild says it came out differently and
/// keeps it, and Undo shows the whole ball less its hole.
///
/// By hand: the ball, `500 pi / 3`, less the cap past x = 4, where the rim lies (`sqrt(5^2 - 3^2)`):
/// `pi (5 - 4)^2 (2 x 5 + 4) / 3 = 14 pi / 3`, and less the hole from x = 4 to 0, `pi 3^2 4 = 36 pi`:
/// `126 pi`.
#[test]
fn a_ball_with_a_blind_hole_imported_by_0_69_0_says_it_came_out_differently() {
    let whole = 500.0 * PI / 3.0 - 14.0 * PI / 3.0 - 36.0 * PI;
    assert!(rel(whole, 126.0 * PI) < 1e-12, "{whole}");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-ball-blind-hole-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ball(&mut opened);
    assert!((saved - 127.7581).abs() < 1e-4, "shown as 0.69.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = ball(&mut opened);
    assert!((kept - saved).abs() < 1e-9, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let got = ball(&mut opened);
    assert!(rel(got, whole) < 1e-6, "the whole ball less its hole: {got} against {whole}");
}

/// SolidCraft 0.70.0 imported a ball of radius 5 with three round openings of radius 1.5, along +z,
/// +x and -x, each closed by a flat disc, its sphere's own axis along y, and saved the design as
/// `step-ball-openings-0.70.0.sc`. The two openings facing each other made 0.70.0 take the
/// sphere's face for the small caps: 0.8204 mm3 (its CLI measured it when saving the fixture).
/// This build reads the face as the sphere less them
/// (`exchange-sphere-openings-facing-each-other.txt`), so the saved import is kept as saved, and
/// Undo shows the whole ball.
///
/// By hand: each disc is `sqrt(25 - 2.25)` from the centre, so each cap is `h = 5 - sqrt(22.75)`
/// high and holds `pi h^2 (15 - h) / 3`: the volume is `500 pi / 3` less three of those.
///
/// Test change (scx port, r45): the wrong saved ball is no body scx can keep, as one of its loops turns
/// the wrong way. So the message says that it came out differently and could not be kept, and the
/// whole ball is shown at once, without Undo.
#[test]
fn a_ball_with_openings_imported_by_0_70_0_says_it_came_out_differently() {
    let h = 5.0 - 22.75_f64.sqrt();
    let whole = 500.0 * PI / 3.0 - PI * h * h * (15.0 - h);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-ball-openings-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ball(&mut opened);
    assert!((saved - 0.8204).abs() < 1e-4, "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let got = ball(&mut opened);
    assert!(rel(got, whole) < 1e-6, "the whole ball less its openings: {got} against {whole}");
}

/// `step-elliptic-ring-seam-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported STEP file
/// (`tests/step-regressions/elliptic_ring_seam_opposite_spline_start.step`): a ring of an elliptic
/// tube, half-axes 1 and 0.6 mm, 3 mm from its axis, as two faces on a closed spline surface whose
/// seam they use half a turn from where the spline starts. 0.69.0 left the trims a period off and
/// measured 32.39957 mm3 when saving it.
///
/// The design is first shown as saved. The rebuild says that the ring came out differently and
/// shows it, because the part is a component linked to its STEP file. By Pappus it has
/// `2 pi 3` times the ellipse's `pi 1 0.6`: `3.6 pi^2`.
///
/// Test change (scx port, r45): scx reads the saved ring whole, with that volume at once. It cannot decide
/// whether the ring's edges are the rebuild's, so the message says that the rebuild could not be verified
/// (D97), and still that it is shown as rebuilt.
#[test]
fn an_elliptic_ring_imported_by_0_69_0_with_its_seam_half_way_round_gets_its_volume() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-elliptic-ring-seam-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ball(&mut opened);
    assert!(rel(saved, 3.6 * PI * PI) < 1e-6, "the whole ring at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    let unverified = "Ring was rebuilt by this version of SolidCraft, but the rebuild could not be verified to match the body as saved";
    assert!(said.contains(unverified) && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    let got = ball(&mut opened);
    assert!(rel(got, 3.6 * PI * PI) < 1e-6, "the whole ring: {got}");
}

/// `step-ring-flat-off-its-edge-0.70.0.sc`, saved by SolidCraft 0.70.0, is an imported STEP file
/// (#39138): a ring of radius 20 and tube radius 5 with a flat at x = 23 whose plane the file has
/// 1e-5 mm off the edge round it. 0.70.0 read the piece ground off, 131.04 mm3. The design is
/// first shown as saved; the rebuild says that the ring came out differently, and gives the ring:
/// `2 pi^2 20 5^2` less the piece, to within the 0.06 mm3 the file's edge is off the torus by.
#[test]
fn a_ring_imported_by_0_70_0_with_its_flat_a_hair_off_its_edge_says_it_came_out_differently() {
    let piece = 131.036_361_658_9;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-ring-flat-off-its-edge-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ball(&mut opened);
    assert!((saved - piece).abs() < 0.06, "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    let got = ball(&mut opened);
    assert!((got - (2.0 * PI * PI * 20.0 * 25.0 - piece)).abs() < 0.06, "the whole ring: {got}");
}
