use super::*;

/// What a round `r` of the outer top edge of the design's window takes when the window's walls,
/// carried on up, cut it off: at `x` in from the outer face its section rises
/// `r - sqrt(r^2 - (r - x)^2)` above the ceiling, over the window's width there,
/// `2 (15 + 0.2 x)` to x = 2.6 and `2 (15.52 - 1.05 (x - 2.6))` past it. Simpson's rule in
/// `x = t^2`, split at 2.6.
fn round_removed(r: f64) -> f64 {
    let width = |x: f64| 2.0 * if x <= 2.6 { 15.0 + 0.2 * x } else { 15.52 - 1.05 * (x - 2.6) };
    let f = |t: f64| {
        let x = t * t;
        2.0 * t * (r - (r * r - (r - x) * (r - x)).max(0.0).sqrt()) * width(x)
    };
    let simpson = |lo: f64, hi: f64| {
        let n = 2000;
        let h = (hi - lo) / f64::from(n);
        let inner: f64 = (1..n).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * f(lo + f64::from(i) * h)).sum();
        (f(lo) + f(hi) + inner) * h / 3.0
    };
    simpson(0.0, 2.6_f64.sqrt()) + simpson(2.6_f64.sqrt(), r.sqrt())
}

/// `window-round-into-square-walls-refused-0.69.0.sc`, saved by 0.69.0: a 3 mm wall with a window
/// whose inner corners are filled, its outer top edge rounded 2 and the round then set to 2.8.
/// 0.69.0 refused that as running into the material, so the wall was saved with the edge sharp:
/// 3 x 60 x 60 less the window's 30 x (2.6 x 30.52 + 0.4 x 30.62). This build makes the round, cut
/// off by the window's walls (`blend-into-square-wall-runs.txt`). Opened, the wall is shown as
/// saved, the rebuild says it came out differently and keeps it, and Undo shows it rounded.
#[test]
fn a_window_round_refused_by_0_69_0_builds_when_opened() {
    let sharp = 3.0 * 60.0 * 60.0 - 30.0 * (2.6 * 30.52 + 0.4 * 30.62);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/window-round-into-square-walls-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - sharp).abs() < 1e-7, "as 0.69.0 saved it: {} against {sharp}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Wall came out differently") && said.contains("Undo"), "{said}");
    assert!((volume(&mut opened) - sharp).abs() < 1e-7, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    let want = sharp - round_removed(2.8);
    assert!((volume(&mut opened) - want).abs() < 1e-6, "rounded: {} against {want}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
