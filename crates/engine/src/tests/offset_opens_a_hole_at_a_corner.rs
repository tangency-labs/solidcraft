use super::*;

/// Plates whose corners at the right are rounded (the fillet's default, keeping edges), with a
/// round or a rectangular hole near one of them. The right side moves in, and the hole then opens
/// over the side and the corner's round. The round was put back rolling on the hole's edge, as if
/// that were an edge to keep: up to 16 mm³ off its corner, without a message. 0.73.0 built all of
/// these right.
///
/// The volumes by hand: the thickness times the area of the moved plate's outline, the straight
/// lines and the two quarter circles, less the hole's part inside it, integrated piece by piece
/// between the corners of the two outlines and the points where they cross.
#[test]
fn a_side_moved_over_a_hole_at_its_corner_keeps_the_corner_round() {
    let round = |x: f64, y: f64, r: f64| json!({"center": [x, y], "radius": r});
    let turned = |x: f64, y: f64, p: f64, q: f64, turn: f64| {
        let (sin, cos) = turn.det_sin_cos();
        let corners = [(p, q), (-p, q), (-p, -q), (p, -q)].map(|(u, v)| [x + u * cos - v * sin, y + u * sin + v * cos]);
        json!({"points": corners, "closed": true})
    };
    let plates = [
        ([57.35, 42.75, 8.99, 9.25], round(55.178, 9.085, 2.13), -1.365, 21_093.633_186),
        ([48.43, 46.49, 9.21, 5.42], round(45.127, 5.7, 2.72), -1.481, 19_797.165_577),
        ([35.81, 40.71, 9.8, 6.86], round(33.055, 6.299, 2.53), -0.847, 13_571.260_028),
        ([66.14, 35.54, 4.43, 4.59], turned(63.366, 4.839, 2.49, 1.98, 1.699_564_637_076_659_5), -1.125, 10_117.180_502),
        ([42.28, 43.23, 6.68, 9.32], turned(41.18, 9.57, 1.22, 0.64, 1.760_366_658_925_258_2), -0.495, 11_797.858_115),
    ];
    for ([l, w, t, c], hole, by, want) in plates {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": c, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
        let shape = if hole.get("radius").is_some() { "sketch.circle" } else { "sketch.line" };
        run(&mut s, shape, hole.clone());
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": t, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[l, w / 2.0, t / 2.0]], "distance": by}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "{l} x {w}, the side moved by {by}, hole {hole}: {got}, not {want}");
    }
}

/// A fillet of one edge keeps the far edge of a side it is bigger than, one of several edges rolls
/// past it. Two corners rounded together therefore go on rolling past where Offset Face makes the
/// side beside them shorter than the round, on a narrow plate and beside a notch. They were put
/// back keeping the edges, as no fillet of both corners makes them.
///
/// By hand, with `q(u) = ∫₀^u sqrt(r² - v²) dv`: a corner of radius `r` whose centre is `a` to the
/// right of a line takes `r (r - |a|) - q(r) + q(|a|)` on the far side of that line.
/// - The 7 x 30 x 8 plate, r 6.2, moved in to 6.1: the centres are 0.1 past its left side.
/// - The 40 x 40 x 4 plate, r 4.7, moved in to 39, its notch from x = 33 to 35.3 and 3.8 deep: the
///   round begins at 34.3, so the notch and the round share `r - q(1)`.
#[test]
fn two_corners_rounded_together_go_on_rolling_past_a_side_made_short() {
    let q = |r: f64, u: f64| (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin()) / 2.0;
    let plate = |s: &mut Session, [l, w, t, r]: [f64; 4]| {
        run(s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": t, "body_name": "P"}));
        run(s, "solid.fillet", json!({"body": "P", "radius": r, "edges": [[l, 0, t / 2.0], [l, w, t / 2.0]]}));
    };
    let mut s = Session::default();
    plate(&mut s, [7.0, 30.0, 8.0, 6.2]);
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[7, 15, 4]], "distance": -0.9}));
    let r = 6.2;
    let want = 8.0 * (6.1 * 30.0 - 2.0 * (r * 6.1 - q(r, r) + q(r, 0.1)));
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-4, "the narrow plate: {got}, not {want}");

    let mut s = Session::default();
    plate(&mut s, [40.0, 40.0, 4.0, 4.7]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "N"}));
    run(&mut s, "sketch.line", json!({"points": [[33, -3], [35.3, -3], [35.3, 3.8], [33, 3.8]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "N", "distance": 4, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[40, 20, 2]], "distance": -1}));
    let r = 4.7;
    let want = 4.0 * (39.0 * 40.0 - 2.0 * (r * r - q(r, r)) - (2.3 * 3.8 - (r - q(r, 1.0))));
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-4, "beside the notch: {got}, not {want}");
}
