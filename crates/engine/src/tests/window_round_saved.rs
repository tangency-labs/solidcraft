use super::*;

/// What a round `r` of the outer top edge of a window takes when the window's walls, carried on
/// up, cut it off: at `x` in from the outer face its section rises `r - sqrt(r^2 - (r - x)^2)`
/// above the ceiling, over the window's `width` there, which bends at `x = bend`. Simpson's
/// rule in `x = t^2`, split there.
fn window_round_removed(r: f64, bend: f64, width: impl Fn(f64) -> f64) -> f64 {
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
    simpson(0.0, bend.sqrt()) + simpson(bend.sqrt(), r.sqrt())
}

/// [`window_round_removed`] for the saved design's window, `2 (15 + 0.2 x)` wide to x = 2.6 and
/// `2 (15.52 - 1.05 (x - 2.6))` past it.
fn round_removed(r: f64) -> f64 {
    window_round_removed(r, 2.6, |x| 2.0 * if x <= 2.6 { 15.0 + 0.2 * x } else { 15.52 - 1.05 * (x - 2.6) })
}

/// A window's outer top and bottom edges rounded 1.9 in one Fillet give the solid that a Fillet
/// for each gives, in either order: the wall, 2.2 x 60 x 60, less its window 14 tall and less
/// [`window_round_removed`] twice, 7654.1096. In one Fillet the second round undid part of the
/// first without a word (the review of solidcraft#34873).
#[test]
fn a_window_s_top_and_bottom_rounded_in_one_fillet_match_a_fillet_each() {
    let width = |x: f64| 2.0 * if x <= 0.96 { 4.2 + 0.4 * x } else { 4.584 - 1.15 * (x - 0.96) };
    // the width is linear on each piece, so its middle's times the piece's length is exact
    let window = 14.0 * (width(0.48) * 0.96 + width(1.58) * 1.24);
    let want = 2.2 * 60.0 * 60.0 - window - 2.0 * window_round_removed(1.9, 0.96, width);
    let (top, bottom) = (json!([0, 0, 29]), json!([0, 0, 15]));
    for fillets in [vec![json!([top, bottom])], vec![json!([bottom, top])], vec![json!([top]), json!([bottom])], vec![json!([bottom]), json!([top])]]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 2.2, "width": 60, "height": 60, "body_name": "B"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S", "offset": 15}));
        let outline = [[-1.0, -3.8], [0.96, -4.584], [2.7, -2.583], [2.7, 2.583], [0.96, 4.584], [-1.0, 3.8]];
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 14, "operation": "cut"}));
        for edges in &fillets {
            run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1.9}));
        }
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-6, "{fillets:?}: {got}, in closed form {want}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{fillets:?}: {:?}", s.model.results);
        let bad = s.model.state().bodies[0].body.validity();
        assert!(bad.is_empty(), "{fillets:?}: {bad:?}");
    }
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
