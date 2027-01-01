use super::*;

/// #38841: `ball-less-a-ring-a-hair-off-0.71.0.sc`, a ball of radius 1875.024 less a ring of
/// 1690.161 and 184.863 whose axis is 0.1 mm off the ball's centre, saved by the 0.71.0 release CLI
/// without the 2798.581389 mm³ of the ball that the ring's far side, standing out of it, does not take. Opened, the
/// design is shown as saved, the rebuild says it came out differently, and Undo shows the right one:
/// ball less ring plus the sliver, by the integral in
/// `a_ring_a_hair_off_the_axis_of_the_ball_round_it_keeps_its_sliver`.
#[test]
fn a_ball_less_a_ring_saved_without_its_sliver_by_0_71_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-less-a-ring-a-hair-off-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let near = |s: &mut Session, want: f64| {
        let got = volume(s);
        assert!((got - want).abs() < 1.0, "{got} against {want}");
    };
    near(&mut s, 26_472_575_459.581);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    near(&mut s, 26_472_575_459.581);
    run(&mut s, "edit.undo", json!({}));
    near(&mut s, 26_472_578_258.162);
}
