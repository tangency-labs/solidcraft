//! A ball joined to a slightly tilted tube, which 0.70.0 saved without the tube (#35904).
use super::*;

/// `ball-on-tilted-tube-0.70.0.sc`, saved by SolidCraft 0.70.0, is #35904's part: a circle of
/// radius 1, set 1° off square to a 20 mm path, swept along it, and a ball of radius 1 joined on
/// the far end. 0.70.0 reported the join as done and kept only the ball, 4π/3 = 4.188790.
///
/// Opened, the ball is shown as saved, the rebuild says it came out differently, and Undo shows
/// the tube and the ball as one body. With s = sin 1° and c = cos 1°, the tube is 20π·c =
/// 62.822283, and the part of the ball inside it is c·∫₀^{2π} (1−|s·sin θ|³)/(3(1−s²·sin²θ)) dθ,
/// which up to terms in s⁴ (under 1e-6) is c·(2π + π·s² − 8s³/3)/3 = 2.094390. So the union is
/// 62.822283 + 4.188790 − 2.094390 = 64.916683.
#[test]
fn a_tube_lost_by_0_70_0_at_a_ball_join_comes_back_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-on-tilted-tube-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-4;
    let saved = volume(&mut opened);
    assert!(near(saved, 4.188_790), "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&mut opened);
    assert!(near(kept, 4.188_790), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let m = run(&mut opened, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "rebuilt: {m}");
    let rebuilt = volume(&mut opened);
    assert!(near(rebuilt, 64.916_683), "rebuilt: {rebuilt}");
}
