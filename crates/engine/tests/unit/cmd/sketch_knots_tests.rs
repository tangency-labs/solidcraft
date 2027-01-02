//! `sketch.spline.control_knots`: a control point spline with the degree, knot vector and weights
//! it is given, drawn and extruded exactly as given (#19524).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_sketch::{CurveKind, Sketch};

use crate::{EngineError, Session};

const KNOTS_CMD: &str = "sketch.spline.control_knots";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn new_sketch() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

/// The sketch being edited, or else the design's first feature's sketch once it is finished.
fn sketch(s: &Session) -> Sketch {
    let id = s.active_sketch.unwrap_or_else(|| s.doc.features.first().unwrap().id);
    s.model.state().sketch(id).unwrap().sketch.clone()
}

/// The 33 control points of the issue's example: a wave along X.
fn issue_points() -> Vec<[f64; 2]> {
    (0..33).map(|i| [i as f64 * 0.7, (i as f64 * 0.9).det_sin() * 3.0]).collect()
}

/// The clamped knot vector of 33 points of degree 3: 30 knot spans of 1/64 (28 of them), 1/2 and
/// 1/16, so the steps are not uniform and every value is exact in binary.
fn issue_knots() -> Vec<f64> {
    let spacings: Vec<f64> = std::iter::repeat_n(1.0 / 64.0, 28).chain([0.5, 1.0 / 16.0]).collect();
    let mut knots = vec![0.0; 4];
    let mut at = 0.0;
    for s in spacings.iter().take(29) {
        at += s;
        knots.push(at);
    }
    knots.extend([1.0; 4]);
    knots
}

fn points_json(points: &[[f64; 2]]) -> Value {
    json!(points)
}

/// The curve of the sketch's only spline.
fn spline_index(sk: &Sketch) -> usize {
    sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap()
}

/// Shoelace area of a closed loop of points.
fn area(loop_pts: &[Vec2]) -> f64 {
    let n = loop_pts.len();
    (0..n).map(|i| loop_pts[i].x * loop_pts[(i + 1) % n].y - loop_pts[(i + 1) % n].x * loop_pts[i].y).sum::<f64>() / 2.0
}

/// The curve over `[0, 1)` by the Cox–de Boor recursion, independent of the sketch's evaluation.
fn cox_de_boor(knots: &[f64], pts: &[[f64; 2]], degree: usize, u: f64) -> Vec2 {
    fn basis(knots: &[f64], i: usize, p: usize, u: f64) -> f64 {
        if p == 0 {
            return if knots[i] <= u && u < knots[i + 1] { 1.0 } else { 0.0 };
        }
        let left = if knots[i + p] > knots[i] { (u - knots[i]) / (knots[i + p] - knots[i]) * basis(knots, i, p - 1, u) } else { 0.0 };
        let right = if knots[i + p + 1] > knots[i + 1] {
            (knots[i + p + 1] - u) / (knots[i + p + 1] - knots[i + 1]) * basis(knots, i + 1, p - 1, u)
        } else {
            0.0
        };
        left + right
    }
    let (mut x, mut y) = (0.0, 0.0);
    for (i, q) in pts.iter().enumerate() {
        let w = basis(knots, i, degree, u);
        x += w * q[0];
        y += w * q[1];
    }
    Vec2::new(x, y)
}

/// The height of the closing path under the curve: below every control point, so the loop the
/// spline and the path make does not cross itself.
const FLOOR_Y: f64 = -10.0;

/// The spline drawn in a new sketch, which is still being edited.
fn drawn(points: &[[f64; 2]], degree: u64, knots: &[f64]) -> Session {
    let mut s = new_sketch();
    run(&mut s, KNOTS_CMD, json!({"points": points_json(points), "degree": degree, "knots": knots}));
    s
}

/// The spline closed by a path down from its end, across below it and up to its start, then
/// the sketch finished: a simple closed profile.
fn closed_profile(points: &[[f64; 2]], degree: u64, knots: &[f64]) -> Session {
    let mut s = drawn(points, degree, knots);
    let (first, last) = (points[0], points[points.len() - 1]);
    run(&mut s, "sketch.line", json!({"points": [last, [last[0], FLOOR_Y], [first[0], FLOOR_Y], first]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn bodies(s: &Session) -> Vec<(String, f64)> {
    s.model
        .state()
        .bodies
        .iter()
        .map(|b| (b.name.clone(), b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().measure().volume))
        .collect()
}

#[test]
fn the_issue_spline_is_drawn_with_its_knots_and_extrudes_to_a_closed_body() {
    let points = issue_points();
    let knots = issue_knots();
    let mut s = closed_profile(&points, 3, &knots);
    let sk = sketch(&s);
    let ci = spline_index(&sk);
    let CurveKind::Spline { nurbs: Some(nurbs), degree, control, periodic, .. } = &sk.curves[ci].kind else { panic!("{:?}", sk.curves[ci].kind) };
    assert_eq!((*degree, *control, *periodic), (3, true, false));
    assert_eq!(nurbs.knots, knots);
    assert!(nurbs.weights.is_empty());
    // Thirty knot spans, each a cubic Bézier piece of the spline.
    assert_eq!(sk.exact_pieces(ci).len(), 30);
    // The profile, sampled at its own parameters by the independent recursion, extrudes to a
    // closed body of the same area times the distance.
    let mut profile: Vec<Vec2> = (0..4096).map(|k| cox_de_boor(&knots, &points, 3, k as f64 / 4096.0)).collect();
    let last = points[points.len() - 1];
    let first = points[0];
    profile.push(Vec2::new(last[0], FLOOR_Y));
    profile.push(Vec2::new(first[0], FLOOR_Y));
    let profile_area = area(&profile).abs();
    run(&mut s, "solid.extrude", json!({"distance": 5, "body_name": "Knotted"}));
    let result = s.model.result(s.doc.features.last().unwrap().id).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    let found = bodies(&s);
    assert_eq!(found.len(), 1, "{found:?}");
    let volume = found[0].1;
    assert!((volume - profile_area * 5.0).abs() < 1e-2 * profile_area * 5.0, "volume {volume} area {profile_area}");
}

#[test]
fn a_quarter_circle_as_a_rational_quadratic_is_the_analytic_circle() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let mut s = new_sketch();
    run(&mut s, KNOTS_CMD, json!({"points": [[2, 0], [2, 2], [0, 2]], "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, w, 1]}));
    let sk = sketch(&s);
    let ci = spline_index(&sk);
    let poly = sk.polyline(ci);
    assert!(poly.len() > 10);
    for q in &poly {
        assert!((q.len() - 2.0).abs() < 1e-12, "{q:?} radius {}", q.len());
    }
    assert!(poly[0].dist(Vec2::new(2.0, 0.0)) < 1e-12 && poly[poly.len() - 1].dist(Vec2::new(0.0, 2.0)) < 1e-12);
    let pieces = sk.exact_pieces(ci);
    assert!(matches!(pieces[..], [solidcraft_kernel::api::record::Seg2::Conic { .. }]), "{pieces:?}");
}

#[test]
fn a_spline_with_knots_is_saved_and_read_back_bit_identically() {
    let points = issue_points();
    let knots = issue_knots();
    let s = closed_profile(&points, 3, &knots);
    let json = s.doc.to_json();
    let back = crate::session_new(solidcraft_doc::Document::from_json(&json).unwrap());
    let sk = sketch(&back);
    let ci = spline_index(&sk);
    let CurveKind::Spline { nurbs: Some(nurbs), .. } = &sk.curves[ci].kind else { panic!("{:?}", sk.curves[ci].kind) };
    assert_eq!(nurbs.knots.len(), knots.len());
    assert!(nurbs.knots.iter().zip(&knots).all(|(a, b)| a.to_bits() == b.to_bits()));
    assert_eq!(back.doc.to_json(), json);
}

#[test]
fn spline_knots_that_do_not_fit_the_points_are_refused_and_the_sketch_is_unchanged() {
    let p3 = [[0.0, 0.0], [1.0, 2.0], [2.0, 2.0], [3.0, 0.0]];
    let clamped4 = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let cases: Vec<(&str, Value)> = vec![
        ("degree 0", json!({"points": p3, "degree": 0, "knots": clamped4})),
        ("degree 10", json!({"points": p3, "degree": 10, "knots": clamped4})),
        ("a missing knot", json!({"points": p3, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1]})),
        ("an extra knot", json!({"points": p3, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1, 1]})),
        ("not clamped at the start", json!({"points": p3, "degree": 3, "knots": [0, 0, 0, 0.2, 1, 1, 1, 1]})),
        ("not clamped at the end", json!({"points": p3, "degree": 3, "knots": [0, 0, 0, 0, 0.8, 1, 1, 1]})),
        (
            "decreasing knots",
            json!({"points": [[0, 0], [1, 2], [2, 2], [3, 0], [4, 1], [5, 0]], "degree": 3, "knots": [0, 0, 0, 0, 0.7, 0.3, 1, 1, 1, 1]}),
        ),
        (
            "an interior knot repeated more than the degree",
            json!({"points": [[0, 0], [1, 2], [2, 2], [3, 0], [4, 1], [5, 0], [6, 1], [7, 0]], "degree": 3, "knots": [0, 0, 0, 0, 0.5, 0.5, 0.5, 0.5, 1, 1, 1, 1]}),
        ),
        ("a knot that is not a number", json!({"points": p3, "degree": 3, "knots": [0, 0, 0, "x", 1, 1, 1, 1]})),
        ("too few points for the degree", json!({"points": [[0, 0], [1, 1], [2, 0]], "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1]})),
        (
            "a weight that is not positive",
            json!({"points": [[2, 0], [2, 2], [0, 2]], "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, 0, 1]}),
        ),
        ("one weight too few", json!({"points": [[2, 0], [2, 2], [0, 2]], "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, 2]})),
        ("a weight that is not positive on a cubic", json!({"points": p3, "degree": 3, "knots": clamped4, "weights": [1, 2, 0, 2]})),
    ];
    for (what, params) in cases {
        let mut s = new_sketch();
        let before = s.doc.to_json();
        let err = s.execute(KNOTS_CMD, &params).expect_err(what);
        assert!(matches!(err, EngineError::BadParams { .. }), "{what}: {err:?}");
        assert_eq!(s.doc.to_json(), before, "{what}: a refused spline changes nothing");
    }
}

/// A knot or a weight past what a design file holds (1e9 either way) was taken, and the design
/// then saved but did not open again: "damaged design: the number 10000000000 is out of range".
/// It is refused, naming the list, the place in it and the number, and the sketch is unchanged.
#[test]
fn a_knot_or_a_weight_beyond_what_a_design_file_holds_is_refused() {
    let points = json!([[2, 0], [2, 2], [0, 2]]);
    let cases: Vec<(&str, Value, &str)> = vec![
        ("a knot of 1e10", json!({"points": points, "degree": 2, "knots": [0, 0, 0, 1e10, 1e10, 1e10]}), "`knots[3]` is 1e10"),
        ("a knot of -1e300", json!({"points": points, "degree": 2, "knots": [-1e300, 0, 0, 1, 1, 1]}), "`knots[0]` is -1e300"),
        ("a weight of 1e10", json!({"points": points, "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, 1e10, 1]}), "`weights[1]` is 1e10"),
    ];
    for (what, params, said) in cases {
        let mut s = new_sketch();
        let before = s.doc.to_json();
        let err = s.execute(KNOTS_CMD, &params).expect_err(what).to_string();
        assert!(err.contains(said) && err.contains("1e9"), "{what}: {err}");
        assert_eq!(s.doc.to_json(), before, "{what}: a refused spline changes nothing");
    }
    // The limit itself is a number a file holds: it is taken, and the design opens again.
    let mut s = new_sketch();
    run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 2, "knots": [0, 0, 0, 1e9, 1e9, 1e9]}));
    run(&mut s, "sketch.finish", json!({}));
    let saved = s.doc.to_json_checked().unwrap();
    assert!(solidcraft_doc::Document::from_json(&saved).is_ok(), "a knot at the limit opens again");
}

/// The refusal names the parameter that is wrong, what it holds and what the points and degree
/// need, in the command's own words: not solidcore's `invalid value: curve::fit_projection: ...`.
#[test]
fn refused_knots_and_weights_name_the_parameter_and_what_it_needs() {
    let p4 = [[0.0, 0.0], [1.0, 2.0], [2.0, 2.0], [3.0, 0.0]];
    let p3 = [[2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
    let p6 = [[0, 0], [1, 2], [2, 2], [3, 0], [4, 1], [5, 0]];
    let p8 = [[0, 0], [1, 2], [2, 2], [3, 0], [4, 1], [5, 0], [6, 1], [7, 0]];
    let max = solidcraft_sketch::MAX_SPLINE_POINTS;
    let cases: Vec<(Value, String)> = vec![
        (json!({"points": p4, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1]}), "`knots` has 7 values, but 4 points at degree 3 need 8 (points + degree + 1)".into()),
        (json!({"points": p4, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1, 1]}), "`knots` has 9 values, but 4 points at degree 3 need 8 (points + degree + 1)".into()),
        (json!({"points": p6, "degree": 3, "knots": [0, 0, 0, 0, 0.7, 0.3, 1, 1, 1, 1]}), "`knots` must not decrease, but 0.3 follows 0.7".into()),
        (
            json!({"points": p4, "degree": 3, "knots": [0, 0, 0, 0.2, 1, 1, 1, 1]}),
            "`knots` must start with 4 equal values and end with 4 equal values, the last larger than the first; it starts [0.0, 0.0, 0.0, 0.2] and ends [1.0, 1.0, 1.0, 1.0]".into(),
        ),
        (
            json!({"points": p8, "degree": 3, "knots": [0, 0, 0, 0, 0.5, 0.5, 0.5, 0.5, 1, 1, 1, 1]}),
            "`knots` has an inner value that repeats more than `degree` (3) times, or equals the first or last value".into(),
        ),
        (
            json!({"points": p3, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1]}),
            format!("`points` must hold more than `degree` (3) points and at most {max} for a spline with its own knots; 3 were given"),
        ),
        (
            json!({"points": p3, "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, 0, 1]}),
            "`weights` must all be above zero, but `weights[1]` is 0".into(),
        ),
        (
            json!({"points": p3, "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, 2]}),
            "`weights` has 2 values, but one for each of the 3 points is needed".into(),
        ),
        (
            json!({"points": p3, "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, 1e-13, 1]}),
            "`weights` differ too much: the largest (1) is more than 1e12 times the smallest (0.0000000000001)".into(),
        ),
    ];
    for (params, said) in cases {
        let mut s = new_sketch();
        let err = s.execute(KNOTS_CMD, &params).expect_err("refused");
        let EngineError::BadParams { cmd, msg } = &err else { panic!("{params}: {err:?}") };
        assert_eq!(cmd, KNOTS_CMD, "{params}");
        assert_eq!(msg, &said, "{params}");
        assert!(!err.to_string().contains("fit_projection") && !err.to_string().contains("invalid value"), "{err}");
    }
}

#[test]
fn a_spline_with_its_own_knots_keeps_them_when_a_control_point_is_dragged() {
    let points = issue_points();
    let knots = issue_knots();
    let mut s = drawn(&points, 3, &knots);
    let sk = sketch(&s);
    let ci = spline_index(&sk);
    let CurveKind::Spline { pts, .. } = &sk.curves[ci].kind else { panic!() };
    let moved = sk.points[pts[10]].id.clone();
    let before_knots = sk.curves[ci].kind.clone();
    run(&mut s, "sketch.move_point", json!({"point": moved, "to": [points[10][0] + 1.5, points[10][1] - 2.0]}));
    let after = sketch(&s);
    let CurveKind::Spline { nurbs: before, .. } = &before_knots else { panic!() };
    let CurveKind::Spline { nurbs: Some(now), pts: now_pts, .. } = &after.curves[ci].kind else { panic!() };
    assert_eq!(now, before.as_ref().unwrap());
    assert!(after.point(now_pts[10]).unwrap().dist(Vec2::new(points[10][0] + 1.5, points[10][1] - 2.0)) < 1e-9);
}

#[test]
fn a_control_point_of_a_spline_with_its_own_knots_cannot_be_removed() {
    let points = issue_points();
    let mut s = drawn(&points, 3, &issue_knots());
    let sk = sketch(&s);
    let ci = spline_index(&sk);
    let CurveKind::Spline { pts, .. } = &sk.curves[ci].kind else { panic!() };
    let inner = sk.points[pts[10]].id.clone();
    let before = s.doc.to_json();
    let err = s.execute("sketch.spline.remove_point", &json!({"curve": sk.curves[ci].id, "point": inner})).expect_err("refused");
    assert!(matches!(err, EngineError::BadParams { .. }), "{err:?}");
    assert_eq!(s.doc.to_json(), before);
}

/// The issue's rational cubic (#34064): control points (0, 0), (10, 10), (20, 10), (30, 0) with
/// weights 1, 2, 2, 1 on one clamped span. Its profile is one rational piece whose middle is
/// `Σ C(3, i) w_i p_i / Σ C(3, i) w_i = ((0, 0) + 6 (10, 10) + 6 (20, 10) + (30, 0)) / 14 =
/// (15, 60/7)`; extruded 10 along z it is a rational spline face of degree 3 along the curve and
/// 1 across, its weights along the curve 1, 2, 2, 1 as given and its control points the curve's
/// at z = 0 and z = 10.
#[test]
fn a_weighted_cubic_extrudes_to_a_rational_face_with_its_weights() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let points = [[0.0, 0.0], [10.0, 10.0], [20.0, 10.0], [30.0, 0.0]];
    run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1], "weights": [1, 2, 2, 1]}));
    let sk = sketch(&s);
    let ci = spline_index(&sk);
    let pieces = sk.exact_pieces(ci);
    let [piece @ solidcraft_kernel::api::record::Seg2::Rational { n: 3, .. }] = pieces[..] else { panic!("one rational cubic: {pieces:?}") };
    assert!(piece.point_at(0.5).dist(Vec2::new(15.0, 60.0 / 7.0)) < 1e-12, "{:?}", piece.point_at(0.5));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["s1"], "distance": 10, "body_name": "W"}));
    let net = run(&mut s, "model.control_net", json!({"face": {"index": 0}, "body": "W"}));
    assert_eq!(net["surface"], "rational_spline", "{net}");
    let (du, dv) = (net["degree"]["u"].as_u64().unwrap(), net["degree"]["v"].as_u64().unwrap());
    let along_u = du == 3;
    assert!((du, dv) == (3, 1) || (du, dv) == (1, 3), "degrees {du}, {dv}");
    let grid = |key: &str| -> Vec<Vec<Value>> { net[key].as_array().unwrap().iter().map(|r| r.as_array().unwrap().clone()).collect() };
    let (cps, ws) = (grid("control_points"), grid("weights"));
    // The curve's run of points and weights at each of the two ends across it, one at z = 0 and
    // the other at z = 10.
    let mut heights = Vec::new();
    for side in 0..2 {
        let run_of = |g: &Vec<Vec<Value>>| -> Vec<Value> { if along_u { g.iter().map(|r| r[side].clone()).collect() } else { g[side].clone() } };
        let (pts, wts) = (run_of(&cps), run_of(&ws));
        assert_eq!(pts.len(), 4);
        let w: Vec<f64> = wts.iter().map(|v| v.as_f64().unwrap()).collect();
        assert_eq!(w.len(), 4, "weights {w:?}");
        for (got, want) in w.iter().zip([1.0, 2.0, 2.0, 1.0]) {
            assert!((got - want).abs() < 1e-12, "weights {w:?}");
        }
        let xyz: Vec<[f64; 3]> = pts.iter().map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap()]).collect();
        let forward = xyz[0][0] < xyz[3][0];
        for (i, q) in xyz.iter().enumerate() {
            let want = points[if forward { i } else { 3 - i }];
            assert!((q[0] - want[0]).abs() < 1e-9 && (q[1] - want[1]).abs() < 1e-9, "{xyz:?}");
            assert!((q[2] - xyz[0][2]).abs() < 1e-9 && (q[2].abs() < 1e-9 || (q[2] - 10.0).abs() < 1e-9), "{xyz:?}");
        }
        heights.push(xyz[0][2]);
    }
    heights.sort_by(f64::total_cmp);
    assert!(heights[0].abs() < 1e-9 && (heights[1] - 10.0).abs() < 1e-9, "rows at z {heights:?}");
}

/// The issue's rational cubic closed by its chord along y = 0 and extruded 10 is a solid of
/// volume `10 · 900 I`. Homogeneously `X = 60t − 30t³`, `Y = 60t − 60t²`, `k = 1 + 3t − 3t²`, so
/// `x y' − y x' = −1800 t² (t² − 2t + 2) / k²` and the chord adds nothing (y = 0 on it): the area
/// is `900 I`, `I = ∫_0^1 t² (t² − 2t + 2) / (3t² − 3t − 1)² dt = 8/21 + (2/7) J`, `J = (2/√21)
/// ln((5 − √21)/2)` (by partial fractions, as in solidcore's `rational_area` tests).
#[test]
fn a_closed_weighted_cubic_extrudes_to_its_closed_form_volume() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(
        &mut s,
        KNOTS_CMD,
        json!({"points": [[0, 0], [10, 10], [20, 10], [30, 0]], "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1], "weights": [1, 2, 2, 1]}),
    );
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Rational"}));
    let result = s.model.result(s.doc.features.last().unwrap().id).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let volume = solidcraft_kernel::measure(&st.bodies[0].body).unwrap().volume;
    let r = 21f64.sqrt();
    let want = 9000.0 * (8.0 / 21.0 + 2.0 / 7.0 * (2.0 / r * ((5.0 - r) / 2.0).det_ln()));
    assert!((volume - want).abs() < 1e-6 * want, "volume {volume}, closed form {want}");
}

/// #34064: trimming a weighted cubic whose first span is a rational cubic and whose second is a
/// raised conic (T-4688's half ellipse of semi-axes 5 and 2 about (9, 1), one weight moved by
/// 1%) keeps the rest as one spline: the kept part of the first span and the whole conic, raised
/// to the cubic it was, not refused for mixing degrees. The line x = 13 cuts the first span; the
/// pick at (13.8, 1.56) takes the short end away.
#[test]
fn trimming_a_weighted_cubic_keeps_its_rational_and_conic_spans() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let (c, a, b) = (Vec2::new(9.0, 1.0), Vec2::new(5.0, 0.0), Vec2::new(0.0, 2.0));
    let blend = |(p, wp): (Vec2, f64), (q, wq): (Vec2, f64), t: f64| {
        let wt = wp * (1.0 - t) + wq * t;
        ((p * (wp * (1.0 - t)) + q * (wq * t)) * (1.0 / wt), wt)
    };
    let (mut points, mut weights) = (Vec::new(), Vec::new());
    for (k, [p0, p1, p2]) in [[c + a, c + a + b, c + b], [c + b, c + b - a, c - a]].into_iter().enumerate() {
        let h = [(p0, 1.0), (p1, w), (p2, 1.0)];
        for (i, (p, wt)) in [h[0], blend(h[0], h[1], 2.0 / 3.0), blend(h[1], h[2], 1.0 / 3.0), h[2]].into_iter().enumerate() {
            if k == 0 || i > 0 {
                points.push([p.x, p.y]);
                weights.push(wt);
            }
        }
    }
    weights[1] *= 1.01;
    let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
    let mut s = new_sketch();
    run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": knots, "weights": weights}));
    let before = sketch(&s);
    let ci = spline_index(&before);
    let id = before.curves[ci].id.clone();
    let source = before.exact_pieces(ci);
    assert!(
        matches!(source[..], [solidcraft_kernel::api::record::Seg2::Rational { .. }, solidcraft_kernel::api::record::Seg2::Conic { .. }]),
        "{source:?}"
    );
    run(&mut s, "sketch.line", json!({"points": [[13, 0], [13, 5]]}));
    run(&mut s, "sketch.trim", json!({"curve": id, "at": [13.8, 1.56]}));
    let after = sketch(&s);
    let kept = spline_index(&after);
    let pieces = after.exact_pieces(kept);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    // The kept spline runs from the cut on x = 13 to the ellipse's end (4, 1), on the source.
    let (start, end) = (pieces[0].start(), pieces[1].end());
    assert!((start.x - 13.0).abs() < 1e-9 && end.dist(Vec2::new(4.0, 1.0)) < 1e-12, "{start:?} {end:?}");
    let on_source = |q: Vec2| (0..=20_000).map(|i| source[0].point_at(f64::from(i) / 20_000.0).dist(q)).fold(f64::INFINITY, f64::min);
    for i in 0..=8 {
        let q = pieces[0].point_at(f64::from(i) / 8.0);
        assert!(on_source(q) < 1e-3, "{q:?}");
        let r = pieces[1].point_at(f64::from(i) / 8.0) - c;
        assert!(((r.x / 5.0).det_powi(2) + (r.y / 2.0).det_powi(2) - 1.0).abs() < 1e-12, "{r:?}");
    }
}

/// The spline curves of the sketch, in order: their exact pieces.
fn spline_pieces(sk: &Sketch) -> Vec<Vec<solidcraft_kernel::api::record::Seg2>> {
    (0..sk.curves.len()).filter(|i| matches!(sk.curves[*i].kind, CurveKind::Spline { .. })).map(|i| sk.exact_pieces(i)).collect()
}

/// #34064 (review): breaking a weighted cubic of 170 points (simple knots, so 167 spans, each a
/// rational cubic) inside its first span keeps two splines on the source's own knots and
/// weights. Joined span by span, at knots three times over, the longer one took 1 + 167 · 3 =
/// 502 control points, past the 500 a spline may have, and the break was refused.
#[test]
fn breaking_a_long_weighted_cubic_near_its_start_keeps_both_pieces() {
    let points: Vec<[f64; 2]> = (0..170).map(|i| [f64::from(i), if i % 2 == 0 { 0.0 } else { 3.0 }]).collect();
    let weights: Vec<f64> = (0..170).map(|i| 1.0 + f64::from(i % 3)).collect();
    let mut knots = vec![0.0; 4];
    knots.extend((1..=166).map(f64::from));
    knots.extend([167.0; 4]);
    let mut s = new_sketch();
    run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": knots, "weights": weights}));
    let before = sketch(&s);
    let ci = spline_index(&before);
    let id = before.curves[ci].id.clone();
    let source = before.exact_pieces(ci);
    assert_eq!(source.len(), 167);
    let at = source[0].point_at(0.5);
    run(&mut s, "sketch.break", json!({"curve": id, "points": [[at.x, at.y]]}));
    let pieces = spline_pieces(&sketch(&s));
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let (first, rest) = (&pieces[0], &pieces[1]);
    let (start, end) = (source[0].start(), source[166].end());
    let ends = |p: &[solidcraft_kernel::api::record::Seg2]| (p[0].start(), p[p.len() - 1].end());
    let (a, b) = (ends(first), ends(rest));
    // The break point is placed on the spline's record to its 1e-9 projection tolerance.
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-8;
    assert!(
        (near(a.0, start) && near(a.1, at) && near(b.0, at) && near(b.1, end))
            || (near(b.0, start) && near(b.1, at) && near(a.0, at) && near(a.1, end)),
        "{a:?} {b:?}"
    );
}

/// #34064 (review): a weighted cubic of three spans, a rational cubic (weights 1, M, 1, 1), a
/// conic raised to a cubic (its weights 1, 1, M raised: 1, 1, (2 + M)/3, M) and a rational cubic
/// (M, 1, 1, 1), M = 10⁷, broken half way along its first span keeps the rest on the source's
/// own weights, their ratio M. Joined span by span, the conic came with its end weights made 1,
/// so the last span was scaled by 1/M, a ratio past M²/4, beyond the 10¹² a spline may have,
/// and the break was refused.
#[test]
fn breaking_a_weighted_cubic_beside_a_conic_keeps_its_weight_ratio() {
    let m = 1e7;
    let (a, apex, b) = (Vec2::new(15.0, 0.0), Vec2::new(20.0, -8.0), Vec2::new(25.0, 0.0));
    let h1 = (a + apex * 2.0) * (1.0 / 3.0);
    let h2 = (apex * 2.0 + b * m) * (1.0 / (2.0 + m));
    let points = [[0.0, 0.0], [5.0, 8.0], [10.0, 8.0], [a.x, a.y], [h1.x, h1.y], [h2.x, h2.y], [b.x, b.y], [30.0, 8.0], [35.0, 8.0], [40.0, 0.0]];
    let weights = [1.0, m, 1.0, 1.0, 1.0, (2.0 + m) / 3.0, m, 1.0, 1.0, 1.0];
    let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0];
    let mut s = new_sketch();
    run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": knots, "weights": weights}));
    let before = sketch(&s);
    let ci = spline_index(&before);
    let id = before.curves[ci].id.clone();
    let source = before.exact_pieces(ci);
    assert!(
        matches!(
            source[..],
            [
                solidcraft_kernel::api::record::Seg2::Rational { .. },
                solidcraft_kernel::api::record::Seg2::Conic { .. },
                solidcraft_kernel::api::record::Seg2::Rational { .. }
            ]
        ),
        "{source:?}"
    );
    let at = source[0].point_at(0.5);
    run(&mut s, "sketch.break", json!({"curve": id, "points": [[at.x, at.y]]}));
    let after = sketch(&s);
    let kept: Vec<usize> = (0..after.curves.len()).filter(|i| matches!(after.curves[*i].kind, CurveKind::Spline { .. })).collect();
    assert_eq!(kept.len(), 2);
    for i in kept {
        let CurveKind::Spline { nurbs, .. } = &after.curves[i].kind else { unreachable!() };
        let w = nurbs.as_ref().map(|n| n.weights.clone()).unwrap_or_default();
        let (top, low) = w.iter().fold((0.0_f64, f64::INFINITY), |(t, l), x| (t.max(*x), l.min(*x)));
        assert!(w.is_empty() || top / low <= m * (1.0 + 1e-9), "weights {w:?}");
        // The break point is placed on the spline's record to its 1e-9 projection tolerance.
        let pieces = after.exact_pieces(i);
        let (start, end) = (pieces[0].start(), pieces[pieces.len() - 1].end());
        assert!(
            (start.dist(Vec2::ZERO) < 1e-8 && end.dist(at) < 1e-8) || (start.dist(at) < 1e-8 && end.dist(Vec2::new(40.0, 0.0)) < 1e-8),
            "{start:?} {end:?}"
        );
    }
}

/// A closed drop as a DXF SPLINE of degree 3 on XY, in the finished sketch "S": from (0, 0) back to
/// it over `knots`, with `weights` (none: a plain spline).
fn insert_drop(s: &mut Session, knots: &[f64], points: &[[f64; 2]], weights: &[f64]) {
    insert_drop_on(s, "XY", knots, points, weights);
}

/// [`insert_drop`] on another plane.
fn insert_drop_on(s: &mut Session, plane: &str, knots: &[f64], points: &[[f64; 2]], weights: &[f64]) {
    let flags = if weights.is_empty() { 0 } else { 4 };
    let mut dxf = format!("0\nSECTION\n2\nENTITIES\n0\nSPLINE\n70\n{flags}\n71\n3\n72\n{}\n73\n{}\n", knots.len(), points.len());
    for knot in knots {
        dxf += &format!("40\n{knot}\n");
    }
    for weight in weights {
        dxf += &format!("41\n{weight}\n");
    }
    for [x, y] in points {
        dxf += &format!("10\n{x}\n20\n{y}\n30\n0\n");
    }
    dxf += "0\nENDSEC\n0\nEOF\n";
    run(s, "sketch.create", json!({"plane": plane, "name": "S"}));
    run(s, "sketch.insert_dxf", json!({"text": dxf}));
    run(s, "sketch.finish", json!({}));
}

/// The weighted drop of one knot span: controls (0, 0), (20, 20), (−20, 20), (0, 0), weights 1, 2, 2, 1.
fn insert_weighted_drop(s: &mut Session) {
    let points = [[0.0, 0.0], [20.0, 20.0], [-20.0, 20.0], [0.0, 0.0]];
    insert_drop(s, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], &points, &[1.0, 2.0, 2.0, 1.0]);
}

/// The weighted drop's area, `(4800/7)(3 − 4J)`, `J = (2/√21) ln((5 + √21)/2)`, derived at the
/// sketch's `a_closed_weighted_span_is_two_pieces`.
fn weighted_drop_area() -> f64 {
    let r = 21f64.sqrt();
    4800.0 / 7.0 * (3.0 - 8.0 / r * ((5.0 + r) / 2.0).det_ln())
}

/// The drop of the same controls without weights. With `u = t(1 − t)` it is `x = 60 u u'`, `y = 60 u`,
/// so `x dy − y dx = 7200 u² dt`, and its area is `3600 ∫ t²(1 − t)² dt = 3600/30 = 120`.
fn insert_plain_drop(s: &mut Session) {
    let points = [[0.0, 0.0], [20.0, 20.0], [-20.0, 20.0], [0.0, 0.0]];
    insert_drop(s, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], &points, &[]);
}

/// #34064 (review): a closed spline of one knot span cuts a sheet, weighted or plain: 2 mm deep
/// into a 60 × 60 one. The cut's floor is bounded by one closed edge, read back as two pieces of a
/// profile, no segment of which ends where it starts. As 24 chords the weighted one cut too; the
/// plain one was refused. A converted body takes the default rule's 2.5 mm, from z = 2 down, so the
/// cut from z = 0 to 2 is a pocket with a floor: 9 faces with the two walls.
#[test]
fn a_closed_weighted_span_cuts_a_sheet() {
    let drops: [(fn(&mut Session), f64); 2] = [(insert_weighted_drop, weighted_drop_area()), (insert_plain_drop, 120.0)];
    for (insert, area) in drops {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 2, "body_name": "Plate"}));
        run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [0, -15, 2]}));
        insert(&mut s);
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 2, "operation": "cut"}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0].body;
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        let want = 2.5 * 3600.0 - 2.0 * area;
        assert!((volume - want).abs() < 1e-6 * want, "volume {volume}, closed form {want}");
        assert_eq!(body.face_count(), 9);
    }
}

/// #34064: a half pipe (radii 20 and 22, 60 long) with a closed spline cut through it square to its
/// axis keeps the hole when it is converted to sheet metal, weighted or plain. The hole's edge on
/// the pipe is one closed edge that no plane holds, read as a curve through its points; for a
/// closed edge that was no curve at all, and the plain hole was lost without a word (0.72.0: 9778.207
/// mm³, the pipe without it). The weighted one kept its hole as 24 chords (9731.034).
///
/// By hand: converted, the pipe is 2.5 thick inward from 22, `(π/2)(22² − 19.5²) 60`. The hole goes
/// through square to the pipe, so it takes `(22² − 19.5²)/2` times its area in angle and length,
/// `|∮ asin(y/22) dz|` over the drawn curve (a third of the drop, at y = X/3, z = 20 + Y/3), summed
/// here in 20000 steps: 47.645 and 31.468 mm³. The hole is a cubic spline through points of its edge
/// 6 µm of sag apart; through as few as 16 of them it would hold 0.08 mm³ less.
#[test]
fn a_closed_spline_hole_in_a_roll_is_kept_when_it_converts() {
    let controls = [[0.0, 0.0], [20.0, 20.0], [-20.0, 20.0], [0.0, 0.0]].map(|[x, y]: [f64; 2]| [x / 3.0, y / 3.0 + 20.0]);
    for given in [&[1.0, 2.0, 2.0, 1.0][..], &[]] {
        let weights: [f64; 4] = given.try_into().unwrap_or([1.0; 4]);
        let at = |t: f64| {
            let u = 1.0 - t;
            let b = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let sum = |f: &dyn Fn(usize) -> f64| (0..4).map(|i| b[i] * weights[i] * f(i)).sum::<f64>();
            let w = sum(&|_| 1.0);
            ((sum(&|i| controls[i][0]) / w / 22.0).det_asin(), sum(&|i| controls[i][1]) / w)
        };
        let n = 20000;
        let hole: f64 = (0..n)
            .map(|k| (at(f64::from(k) / f64::from(n)), at(f64::from(k + 1) / f64::from(n))))
            .map(|((a, z), (b, y))| 0.5 * (a + b) * (y - z))
            .sum();
        let ring = 22.0 * 22.0 - 19.5 * 19.5;
        let want = 30.0 * std::f64::consts::PI * ring - 0.5 * ring * hole.abs();

        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
        for r in [22, 20] {
            run(&mut s, "sketch.arc.three_point", json!({"start": [0, -r], "through": [r, 0], "end": [0, r]}));
        }
        for e in [-1, 1] {
            run(&mut s, "sketch.line", json!({"points": [[0, 22 * e], [0, 20 * e]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": 60, "body_name": "Pipe"}));
        insert_drop_on(&mut s, "YZ", &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], &controls, given);
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "operation": "cut"}));
        run(&mut s, "sheet.convert", json!({"body": "Pipe", "face": [22, 0, 5]}));
        let body = &s.model.state().bodies[0].body;
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - want).abs() < 0.1, "weights {given:?}: volume {volume}, by hand {want}");
    }
}

/// #40578: a round hole of radius 3 drilled square through the half pipe of
/// [`a_closed_spline_hole_in_a_roll_is_kept_when_it_converts`] is kept when it converts; 0.72.0 filled
/// it in without a word. By hand as there, with `y = 3 cos a`, `z = 24 + 3 sin a`: it takes
/// `(22² − 19.5²)/2 ∮ asin(y/22) dz`, 66.826 mm³. Its wall is two faces, as any closed edge's is, so
/// the sheet has the pipe's six and those.
#[test]
fn a_round_hole_in_a_roll_is_kept_when_it_converts() {
    let ring = 22.0 * 22.0 - 19.5 * 19.5;
    let n = 20000;
    let step = 2.0 * std::f64::consts::PI / f64::from(n);
    let hole: f64 = (0..n).map(|k| f64::from(k) * step).map(|a| (3.0 * a.det_cos() / 22.0).det_asin() * 3.0 * a.det_cos() * step).sum();
    let want = 30.0 * std::f64::consts::PI * ring - 0.5 * ring * hole;

    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    for r in [22, 20] {
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, -r], "through": [r, 0], "end": [0, r]}));
    }
    for e in [-1, 1] {
        run(&mut s, "sketch.line", json!({"points": [[0, 22 * e], [0, 20 * e]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": 60, "body_name": "Pipe"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 24], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "operation": "cut"}));
    run(&mut s, "sheet.convert", json!({"body": "Pipe", "face": [22, 0, 5]}));
    let body = &s.model.state().bodies[0].body;
    let volume = solidcraft_kernel::measure(body).unwrap().volume;
    assert!((volume - want).abs() < 0.1, "volume {volume}, by hand {want}");
    assert_eq!(body.face_count(), 8);
}

/// #34064: a plate whose outline is one closed spline with a corner where it closes converts to
/// sheet metal, weighted or plain. The conversion folds each smooth run of an outline as one edge,
/// and here that run is the whole outline: one wall and two caps, one face fewer than a sewn solid
/// needs, so 0.72.0 refused the plain one (it had the weighted one as 24 chords). That wall is two
/// now. A converted body takes the default rule's 2.5 mm. The drops of one knot span are
/// [`a_closed_weighted_span_cuts_a_sheet`]'s; the plain one of two spans has the area 390, half the
/// integral of x dy - y dx over its two cubic pieces.
#[test]
fn a_plate_of_one_closed_spline_converts_weighted_or_plain() {
    let converted = |insert: &dyn Fn(&mut Session), area: f64| {
        let mut s = crate::session();
        insert(&mut s);
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 2, "body_name": "Plate"}));
        run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [0, 8, 2]}));
        let body = &s.model.state().bodies[0].body;
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - 2.5 * area).abs() < 1e-6 * area, "volume {volume}, by hand {}", 2.5 * area);
        assert_eq!(body.face_count(), 4);
    };
    converted(&insert_weighted_drop, weighted_drop_area());
    converted(&insert_plain_drop, 120.0);
    let plain = |s: &mut Session| {
        let points = [[0.0, 0.0], [20.0, 20.0], [0.0, 30.0], [-20.0, 20.0], [0.0, 0.0]];
        insert_drop(s, &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0], &points, &[]);
    };
    converted(&plain, 390.0);
}

/// A sketch `Prof` on XY of the cubic (0, 0), (0, 10), (10, 10), (10, 0), moved `dx` along x, with
/// these weights, closed by a line.
fn weighted_dome(weights: [f64; 4], dx: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Prof"}));
    let points = [[dx, 0.0], [dx, 10.0], [dx + 10.0, 10.0], [dx + 10.0, 0.0]];
    run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1], "weights": weights}));
    run(&mut s, "sketch.line", json!({"points": [[dx + 10.0, 0.0], [dx, 0.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The volume of the one body named `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #34064 (review): a weighted profile tapers to its true walls. The taper is 1 mm over the 10 mm
/// height; each volume is the integral of the section's area (the profile's exact offset, closed
/// by the moved line) over the height, by Simpson's rule. Two sides with opposite tapers are one
/// leaning wall through the sketch, the same volume either way up. In 24 chords a span, as 0.75.0
/// draws such a curve from a projection, the volumes are 2.3 to 5.2 lower.
#[test]
fn a_weighted_profile_tapers_to_its_volume() {
    let lean = (0.1f64).det_atan().to_degrees();
    for (weights, shrunk, grown, straight) in [([1.0, 2.0, 2.0, 1.0], 558.950, 880.953, 708.035), ([1.0, 1.0, 8.0, 1.0], 495.717, 828.142, 649.904)] {
        let cases = [
            (json!({"distance": 10, "taper": -lean}), shrunk),
            (json!({"distance": 10, "taper": lean}), grown),
            (json!({"distance": 10, "distance2": 10, "taper": -lean, "taper2": lean}), shrunk + grown),
            (json!({"distance": 10, "distance2": 10, "taper": lean, "taper2": -lean}), shrunk + grown),
            (json!({"distance": 10, "distance2": 10, "taper": -lean, "taper2": 0}), shrunk + straight),
        ];
        for (mut params, want) in cases {
            let mut s = weighted_dome(weights, 0.0);
            params["sketch"] = json!("Prof");
            params["body_name"] = json!("T");
            run(&mut s, "solid.extrude", params.clone());
            let got = volume_of(&mut s, "T");
            assert!((got - want).abs() < 0.7, "{weights:?} {params}: {got} for {want}");
        }
    }
}

/// #23836 with #34064: two weighted quarters of a circle of radius 5 about (5, 0), the second
/// starting 5e-6 mm beside the first one's end, which the sketch takes for one corner and the
/// kernel's draft does not. Closed by the lines y = -5, x = 0 and y = 5 they taper on every route:
/// one side, two with opposite tapers, two with one of them straight, and as a cut.
///
/// By hand: `d` inside the profile lies the rectangle 5 - d by 2 (5 - d) and half a circle of radius
/// 5 - d, so its area is `(2 + π/2) (5 - d)²`, also for `d` below 0, where the corners at x = 0 are
/// closed by the lines run on. With d = 0 to ∓1 over the height 10 the volume is that factor times
/// 10 (5³ - 4³) / 3 or 10 (6³ - 5³) / 3, and times 250 without a taper: 726.062, 1083.142 and
/// 892.699. The chords stay within 0.0071 mm (a thousandth of a quarter's size) of 5π mm of curve
/// over each 10 mm of height, 1.12 mm³ a side.
#[test]
fn weighted_splines_a_hair_apart_taper_on_every_route() {
    let lean = (0.1f64).det_atan().to_degrees();
    let (shrunk, grown, straight) = (726.062, 1083.142, 892.699);
    let k = std::f64::consts::SQRT_2;
    let (side, w) = (5.0 * k / (1.0 + k), (1.0 + k) / 3.0);
    let gap = 5e-6;
    let lower = [[5.0, -5.0], [5.0 + side, -5.0], [10.0, -side], [10.0, 0.0]];
    let upper = [[10.0 + gap, 0.0], [10.0, side], [5.0 + side, 5.0], [5.0, 5.0]];
    let cases = [
        (json!({"distance": 10, "taper": -lean}), shrunk, 1.12),
        (json!({"distance": 10, "taper": lean}), grown, 1.12),
        (json!({"distance": 10, "distance2": 10, "taper": -lean, "taper2": lean}), shrunk + grown, 2.24),
        (json!({"distance": 10, "distance2": 10, "taper": -lean, "taper2": 0}), shrunk + straight, 2.24),
        (json!({"distance": 10, "distance2": 10, "taper": 0, "taper2": lean}), grown + straight, 2.24),
    ];
    for (params, want, near) in cases {
        for cut in [false, true] {
            let mut s = crate::session();
            if cut {
                run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 40, "center": [0, 0, 0], "body_name": "T"}));
            }
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Prof"}));
            for points in [lower, upper] {
                run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1], "weights": [1.0, w, w, 1.0]}));
            }
            run(&mut s, "sketch.line", json!({"points": [[5, 5], [0, 5], [0, -5], [5, -5]]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = params.clone();
            params["sketch"] = json!("Prof");
            if cut {
                params["operation"] = json!("cut");
            } else {
                params["body_name"] = json!("T");
            }
            run(&mut s, "solid.extrude", params.clone());
            let got = volume_of(&mut s, "T");
            let want = if cut { 64000.0 - want } else { want };
            assert!((got - want).abs() < near, "{params}: {got} for {want}");
        }
    }
}

/// #23836 with #34064: a circle of radius 5 drawn as two weighted halves that miss each other by a
/// hair at both joints, as an outline and as a hole in a plate. A half circle as one cubic has
/// the weights 1, 1/3, 1/3, 1: no conic of a profile holds it (its middle weight would be 0), so it
/// is tapered in chords. They meet at a small angle, and the kernel takes ends up to 1e-6 mm
/// apart as they are: over a height of 2 the walls of such chords were refused, and with two such
/// gaps the profile was open.
///
/// By hand: `d` inside the circle lies one of radius 5 - d, and `d` inside the plate of 45 by 30
/// one of 45 - 2 d by 30 - 2 d. With the slope 0.1, d goes to 0.2 inward or outward, and the
/// circle's volume is 2 pi (5^3 - 4.8^3) / 0.6 = 150.880 or 2 pi (5.2^3 - 5^3) / 0.6 = 163.447;
/// the plate's is 2670.107 inward and 2730.107 outward (Simpson's rule, exact for a square in d),
/// and its hole leans the other way. The chords stay within 0.01 mm of 10 pi mm of curve: 0.63 mm^3.
#[test]
fn weighted_halves_of_a_circle_a_hair_apart_taper() {
    let lean = (0.1f64).det_atan().to_degrees();
    let (inward, outward) = (150.880, 163.447);
    let mut wrong = Vec::new();
    for gap in [0.0, 5e-7, 5e-6] {
        for hole in [false, true] {
            for (taper, want) in [(-lean, if hole { 2670.107 - outward } else { inward }), (lean, if hole { 2730.107 - inward } else { outward })] {
                let (x, y) = (5.0 - 0.6 * gap, 0.8 * gap);
                let right = [[5.0, -5.0], [15.0, -5.0], [15.0, 5.0], [5.0, 5.0]];
                let left = [[x, y + 5.0], [x - 10.0, y + 5.0], [x - 10.0, y - 5.0], [x, y - 5.0]];
                let mut s = crate::session();
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Prof"}));
                if hole {
                    run(&mut s, "sketch.line", json!({"points": [[-10, -15], [35, -15], [35, 15], [-10, 15]], "closed": true}));
                }
                for points in [right, left] {
                    let weights = [1.0, 1.0 / 3.0, 1.0 / 3.0, 1.0];
                    run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1], "weights": weights}));
                }
                run(&mut s, "sketch.finish", json!({}));
                match s.execute("solid.extrude", &json!({"sketch": "Prof", "distance": 2, "taper": taper, "body_name": "T"})) {
                    Ok(_) => {
                        let got = volume_of(&mut s, "T");
                        if (got - want).abs() >= 0.63 {
                            wrong.push(format!("gap {gap:e}, hole {hole}, taper {taper}: {got} for {want}"));
                        }
                    }
                    Err(e) => wrong.push(format!("gap {gap:e}, hole {hole}, taper {taper}: {e}")),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A taper that closes most of a weighted profile (5 mm in over 10 mm, past its tightest bend of
/// 4.13 mm) still builds, as it does in 0.75.0's chords (204.55; the exact walls give 205.68).
#[test]
fn a_weighted_profile_tapers_past_its_bend() {
    let mut s = weighted_dome([1.0, 2.0, 2.0, 1.0], 0.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Prof", "distance": 10, "taper": -(0.5f64).det_atan().to_degrees(), "body_name": "T"}));
    let got = volume_of(&mut s, "T");
    assert!((got - 205.68).abs() < 1.5, "{got}");
}

/// A thin wall 5 mm inside a weighted curve whose tightest bend is 4.13 mm has no inner side of its
/// own there, and builds along 24 chords, whichever way the curve is drawn, with the volume 0.75.0
/// gives for those chords. By hand the wall fills the dome: every point under the curve is within
/// 5 mm of a side, so 708.03; the chords at the two ends lean and let it out by a little over 1%.
/// Outside the same curve the wall has its exact side. An arc of that radius builds as well.
#[test]
fn a_thin_wall_thicker_than_a_weighted_curves_bend_builds() {
    let points = [[0, 0], [0, 10], [10, 10], [10, 0]];
    let back = [[10, 0], [10, 10], [0, 10], [0, 0]];
    for points in [points, back] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Open"}));
        run(&mut s, KNOTS_CMD, json!({"points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1], "weights": [1, 2, 2, 1]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Open", "distance": 10, "thin": true, "thickness": 5, "side": "inside", "body_name": "T"}));
        let got = volume_of(&mut s, "T");
        assert!((got - 716.0397).abs() < 1e-2, "{points:?}: {got}");
        assert!(got > 708.03 && got < 708.03 * 1.012, "{points:?}: {got} by hand");
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Open", "distance": 10, "thin": true, "thickness": 5, "side": "outside", "operation": "new", "body_name": "O"}),
        );
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["O"]}));
        let faces = m["bodies"][0]["faces"].as_u64().unwrap();
        assert_eq!(faces, 6, "{points:?}: the exact side is kept: {m}");
    }
}

/// A member with a weighted profile coped onto another keeps the weld gap: V runs up from the
/// middle of H, 100 mm, and ends 2 mm clear of H's curved side. The volume is the sum over V's
/// section of the length above the profile's exact offset, 6618.86 (6596.5 in 24 chords, where the
/// gap comes out short of the curve).
#[test]
fn a_weighted_profiles_coped_member_keeps_its_gap() {
    let mut s = weighted_dome([1.0, 2.0, 2.0, 1.0], -5.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tee"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[200, 0], [200, 100]], "ids": ["v"]}));
    run(&mut s, "sketch.finish", json!({}));
    let names = json!({"h": "H", "v": "V"});
    run(&mut s, "frame.member", json!({"sketch": "Tee", "profile_sketch": "Prof", "corner": "butt", "coped": true, "gap": 2, "names": names}));
    let got = volume_of(&mut s, "V");
    assert!((got - 6618.86).abs() < 3.0, "{got}");
}

/// #34064 (review): a two-sided extrusion with one side of no length is the other side alone, and
/// straight it is exact whatever taper the empty side is given: one wall for the weighted curve, so
/// 4 faces, and ten times the area under it, 70.8034364 by the trapezium rule taken to its limit
/// (in 24 even chords it is 0.25 less).
#[test]
fn a_weighted_profiles_straight_side_alone_is_exact() {
    for params in [json!({"distance": 10, "distance2": 0, "taper": 0, "taper2": 3}), json!({"distance": 0, "distance2": 10, "taper": 3, "taper2": 0})]
    {
        let mut s = weighted_dome([1.0, 2.0, 2.0, 1.0], 0.0);
        let mut all = params.clone();
        all["sketch"] = json!("Prof");
        all["body_name"] = json!("T");
        run(&mut s, "solid.extrude", all);
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["T"]}));
        assert_eq!(m["bodies"][0]["faces"], 4, "{params}: {m}");
        let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - 708.034364).abs() < 1e-4, "{params}: {got}");
    }
}
