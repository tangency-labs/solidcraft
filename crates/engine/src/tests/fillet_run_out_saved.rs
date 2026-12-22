use super::*;

/// The design of `fillet-run-out-boss-at-rim-0.69.0.sc` (#18571): a block with a round-topped
/// upright, a 0.8 mm hole across the upright, a rib on its side with tapered ends, and a boss of
/// radius 0.258 whose side comes within 6e-8 of the round top's rim. One radius 1.5 fillet rounds
/// the rib's top edge and the 25.8 long concave edge on the far side at z = 29, which is filled
/// by moving the faces beside it back.
///
/// 0.69.0 could not bound how far the round top and the boss reach on the moved face, so it left
/// that face out and saved the fill made from the other one. That section is now bounded, both
/// faces are moved, and each edge's fill is whole. Per unit length a fill at 90 degrees adds
/// r^2 (1 - pi/4), and one at 135 degrees r^2 (sqrt 2 - 1 - pi/8).
#[test]
fn a_run_out_fill_beside_a_boss_at_a_rim_saved_by_0_69_0_says_it_came_out_differently() {
    let saved = 31683.16633376895;
    let (before, length, r) = (31669.602449124784, 25.8, 1.5_f64);
    let square = r * r * (1.0 - std::f64::consts::FRAC_PI_4);
    let open = r * r * (std::f64::consts::SQRT_2 - 1.0 - std::f64::consts::FRAC_PI_8);
    let rebuilt = before + length * (square + open);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-run-out-boss-at-rim-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-5, "both faces moved: {} vs {rebuilt}", volume(&mut opened));
}
