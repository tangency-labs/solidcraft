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
