//! `sketch.spline.control_point` at the degree it is given (#12323): open, and closed into a loop.

use solidcraft_math::det::DetMath;
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;
use solidcraft_sketch::{CurveKind, Sketch};

use crate::{EngineError, Session};

const CMD: &str = "sketch.spline.control_point";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn new_sketch() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

/// The sketch being edited, or else the design's first feature's sketch once it is finished.
fn sketch(s: &Session) -> Sketch {
    let id = s.active_sketch.unwrap_or_else(|| s.doc.features.first().unwrap().id);
    s.model.state().sketch(id).unwrap().sketch.clone()
}

/// The degree and closed flag of the sketch's only spline, and how many exact pieces it has.
fn spline_of(sk: &Sketch) -> (u8, bool, usize) {
    let ci = sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap();
    let CurveKind::Spline { degree, control, periodic, .. } = &sk.curves[ci].kind else { panic!() };
    assert!(*control);
    (*degree, *periodic, sk.exact_pieces(ci).len())
}

fn volume(s: &Session) -> f64 {
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    bodies[0].body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().measure().volume
}

/// The open spline over `heights` at x = 0, 10, 20, …, closed by the x axis, finished and
/// extruded 5 mm: the body's volume.
fn extruded_over_axis(heights: &[f64], degree: Option<u64>) -> (Session, f64) {
    let points: Vec<[f64; 2]> = heights.iter().enumerate().map(|(i, h)| [i as f64 * 10.0, *h]).collect();
    let mut s = new_sketch();
    let mut params = json!({"points": points});
    if let Some(d) = degree {
        params["degree"] = json!(d);
    }
    run(&mut s, CMD, params);
    let last = points[points.len() - 1];
    run(&mut s, "sketch.line", json!({"points": [last, [0.0, 0.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let v = volume(&s);
    (s, v)
}

/// A clamped uniform B-spline with as many control points as its degree + 1 is one Bézier, and
/// with the points evenly spaced in x, x runs linearly in t: the area under it is the span times
/// the mean height (∫ Bernstein = 1 / (n + 1) each).
#[test]
fn control_point_spline_takes_the_degree_it_is_drawn_at() {
    // Degree 6 over seven points: 60 × 90 / 7 mm².
    let heights = [0.0, 10.0, 20.0, 30.0, 20.0, 10.0, 0.0];
    let (s, v) = extruded_over_axis(&heights, Some(6));
    assert_eq!(spline_of(&sketch(&s)), (6, false, 1));
    let area = 60.0 * 90.0 / 7.0;
    assert!((v - 5.0 * area).abs() < 1e-3 * 5.0 * area, "degree 6: volume {v}, expected {}", 5.0 * area);

    // Degree 9 over ten points: 90 × 200 / 10 mm².
    let heights = [0.0, 10.0, 20.0, 30.0, 40.0, 30.0, 20.0, 10.0, 40.0, 0.0];
    let (s, v) = extruded_over_axis(&heights, Some(9));
    assert_eq!(spline_of(&sketch(&s)), (9, false, 1));
    assert!((v - 5.0 * 1800.0).abs() < 1e-3 * 5.0 * 1800.0, "degree 9: volume {v}");

    // Degree 1 is the control polygon itself: a triangle of 20 × 10 / 2 mm².
    let (s, v) = extruded_over_axis(&[0.0, 10.0, 0.0], Some(1));
    assert_eq!(spline_of(&sketch(&s)).0, 1);
    assert!((v - 5.0 * 100.0).abs() < 1e-6, "degree 1: volume {v}");

    // Without a degree it is the cubic it always was: four points, one cubic Bézier.
    let (s, v) = extruded_over_axis(&[0.0, 10.0, 10.0, 0.0], None);
    assert_eq!(spline_of(&sketch(&s)), (3, false, 1));
    assert!((v - 5.0 * 30.0 * 20.0 / 4.0).abs() < 1e-3 * 750.0, "default: volume {v}");
}

/// A closed degree-6 spline, measured against the uniform periodic B-spline evaluated here by the
/// Cox–de Boor recursion, independently of the sketch's own pieces.
#[test]
fn a_closed_control_point_spline_takes_its_degree() {
    let points: Vec<[f64; 2]> = (0..9)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / 9.0;
            let r = if i % 2 == 0 { 20.0 } else { 12.0 };
            [r * a.det_cos(), r * a.det_sin()]
        })
        .collect();
    let mut s = new_sketch();
    run(&mut s, CMD, json!({"points": points, "degree": 6, "periodic": true}));
    assert_eq!(spline_of(&sketch(&s)), (6, true, 9));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let v = volume(&s);

    let (n, d) = (points.len(), 6usize);
    let knots: Vec<f64> = (0..=n + 2 * d).map(|i| i as f64).collect();
    fn basis(knots: &[f64], i: usize, p: usize, u: f64) -> f64 {
        if p == 0 {
            return if knots[i] <= u && u < knots[i + 1] { 1.0 } else { 0.0 };
        }
        (u - knots[i]) / (knots[i + p] - knots[i]) * basis(knots, i, p - 1, u)
            + (knots[i + p + 1] - u) / (knots[i + p + 1] - knots[i + 1]) * basis(knots, i + 1, p - 1, u)
    }
    let samples = 4096;
    let curve: Vec<Vec2> = (0..samples)
        .map(|k| {
            let u = d as f64 + n as f64 * k as f64 / samples as f64;
            let (mut x, mut y) = (0.0, 0.0);
            for i in 0..n + d {
                let w = basis(&knots, i, d, u);
                x += w * points[i % n][0];
                y += w * points[i % n][1];
            }
            Vec2::new(x, y)
        })
        .collect();
    let area = (0..samples).map(|i| curve[i].x * curve[(i + 1) % samples].y - curve[(i + 1) % samples].x * curve[i].y).sum::<f64>() / 2.0;
    assert!((v - 5.0 * area.abs()).abs() < 1e-3 * 5.0 * area.abs(), "volume {v}, expected {}", 5.0 * area.abs());
}

#[test]
fn a_degree_that_is_not_one_to_nine_is_refused_and_draws_nothing() {
    let points = json!([[0, 0], [10, 10], [20, 0], [30, 10], [40, 0]]);
    let closed = json!([[0, 0], [10, 0], [10, 10], [0, 10]]);
    let cases: Vec<(&str, Value)> = vec![
        ("0", json!({"points": points, "degree": 0})),
        ("10", json!({"points": points, "degree": 10})),
        ("-1", json!({"points": points, "degree": -1})),
        ("2.5", json!({"points": points, "degree": 2.5})),
        ("6.0", json!({"points": points, "degree": 6.0})),
        ("a string", json!({"points": points, "degree": "6"})),
        ("true", json!({"points": points, "degree": true})),
        ("1e300", json!({"points": points, "degree": 1e300})),
        ("a list", json!({"points": points, "degree": [3]})),
        ("null", json!({"points": points, "degree": null})),
        ("closed at degree 2", json!({"points": closed, "degree": 2, "periodic": true})),
        ("closed with too few points for degree 4", json!({"points": closed, "degree": 4, "periodic": true})),
    ];
    for (what, params) in cases {
        let mut s = new_sketch();
        let before = s.doc.to_json();
        let err = s.execute(CMD, &params).expect_err(what);
        if what.starts_with("closed") {
            // The sketch's own rule for a closed control spline, as for the cubic.
            assert!(err.to_string().contains("closed control spline"), "{what}: {err}");
        } else {
            assert!(matches!(err, EngineError::BadParams { .. }), "{what}: {err:?}");
            assert!(err.to_string().contains("`degree` must be a whole number from 1 to 9"), "{what}: {err}");
        }
        assert_eq!(s.doc.to_json(), before, "{what}: a refused spline changes nothing");
    }
}
