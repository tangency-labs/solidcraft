//! `sketch.spline.rebuild`: a sketch spline replaced in place by a control spline with fewer
//! control points, within a tolerance, the bound certified and reported (#34065).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_sketch::{CurveKind, Sketch};

use crate::Session;

const CMD: &str = "sketch.spline.rebuild";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refusal(s: &mut Session, p: Value) -> String {
    match s.execute(CMD, &p) {
        Ok(v) => panic!("{p} was rebuilt: {v}"),
        Err(e) => e.to_string(),
    }
}

fn new_sketch() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

fn sketch(s: &Session) -> Sketch {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
}

/// The issue's 201 points: two sine periods, 50 mm long, amplitude 5.
fn sine_points() -> Vec<[f64; 2]> {
    (0..=200).map(|i| [50.0 * i as f64 / 200.0, 5.0 * (4.0 * std::f64::consts::PI * i as f64 / 200.0).det_sin()]).collect()
}

/// The spline `id`'s points, whether it is a control spline on its own knots, and its degree.
fn spline(sk: &Sketch, id: &str) -> (Vec<usize>, bool, u8) {
    let c = sk.curve_index(id).unwrap();
    let CurveKind::Spline { pts, control, nurbs, degree, .. } = &sk.curves[c].kind else { panic!("{id} is not a spline") };
    (pts.clone(), *control && nurbs.is_some(), *degree)
}

/// The issue's example: a 201-point fit spline rebuilt to a cubic within 0.01 mm takes well under
/// 40 control points (a cubic on spans of 3.72 mm follows 5 sin(4πx/50) within 0.01 mm, de
/// Boor's h^4 max|f''''| / 384 with max|f''''| = 0.01995: 14 spans; the halving search at most
/// doubles them, 31 control points). The curve keeps its id and its two end points (the same
/// points, where they were); the 199 inner fit points go.
#[test]
fn the_issue_s_201_point_spline_is_rebuilt_in_place_within_the_tolerance() {
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": sine_points()}));
    let before = sketch(&s);
    let id = before.curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap().id.clone();
    let (old, _, _) = spline(&before, &id);
    let (first, last) = (before.points[old[0]].id.clone(), before.points[*old.last().unwrap()].id.clone());
    let r = run(&mut s, CMD, json!({"curve": id, "tolerance": 0.01}));
    assert_eq!(r["curve"], id.as_str());
    let points = r["points"].as_u64().unwrap();
    assert!((4..=31).contains(&points), "{r}");
    assert!(r["bound"].as_f64().unwrap() <= 0.01, "{r}");
    assert_eq!(r["closed"], false);
    assert_eq!(r["degree"], 3);
    let after = sketch(&s);
    let (new, own_knots, degree) = spline(&after, &id);
    assert!(own_knots && degree == 3);
    assert_eq!(new.len() as u64, points);
    assert_eq!(after.points[new[0]].id, first);
    assert_eq!(after.points[*new.last().unwrap()].id, last);
    assert_eq!(after.point(new[0]).unwrap(), cad_values::Vec2::new(0.0, 0.0));
    let end = after.point(*new.last().unwrap()).unwrap();
    assert!((end.x - 50.0).abs() < 1e-9 && end.y.abs() < 1e-9, "{end:?}");
    // the 199 inner fit points; a fit spline drawn by command has no tangent handles
    assert_eq!(r["removed_points"].as_array().unwrap().len(), 199, "{r}");
}

/// A count alone gives that many control points and reports the bound; a count too small for
/// the tolerance is refused with the bound reached, and the spline is left as it was.
#[test]
fn a_count_gives_its_points_and_one_too_small_for_the_tolerance_is_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": sine_points()}));
    let id = sketch(&s).curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap().id.clone();
    let before = sketch(&s);
    let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.01, "points": 8}));
    assert!(why.contains("past the tolerance"), "{why}");
    assert_eq!(sketch(&s).curves, before.curves, "a refusal leaves the spline");
    let r = run(&mut s, CMD, json!({"curve": id, "points": 8}));
    assert_eq!(r["points"], 8);
    assert!(r["bound"].as_f64().unwrap() > 0.01, "{r}");
}

/// A closed fit spline (an ellipse 20 by 10 through 24 points) is rebuilt closed on its closing
/// point: the rebuilt control spline starts and ends on the same point.
#[test]
fn a_closed_spline_is_rebuilt_closed_on_its_closing_point() {
    let mut s = new_sketch();
    let ring: Vec<[f64; 2]> = (0..24)
        .map(|i| {
            let t = i as f64 / 24.0 * std::f64::consts::TAU;
            [20.0 * t.det_cos(), 10.0 * t.det_sin()]
        })
        .collect();
    run(&mut s, "sketch.spline.fit_point", json!({"points": ring, "periodic": true}));
    let id = sketch(&s).curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap().id.clone();
    let before = sketch(&s);
    let seam = before.points[spline(&before, &id).0[0]].id.clone();
    let r = run(&mut s, CMD, json!({"curve": id, "tolerance": 0.001}));
    assert_eq!(r["closed"], true, "{r}");
    assert!(r["bound"].as_f64().unwrap() <= 0.001, "{r}");
    let after = sketch(&s);
    let (pts, _, _) = spline(&after, &id);
    assert_eq!(pts.first(), pts.last());
    assert_eq!(after.points[pts[0]].id, seam);
}

/// A degree change: a cubic control spline rebuilt as a quintic.
#[test]
fn a_control_spline_is_rebuilt_to_another_degree() {
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 10], [40, -10], [50, 0]]}));
    let id = sketch(&s).curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap().id.clone();
    let r = run(&mut s, CMD, json!({"curve": id, "degree": 5, "tolerance": 0.01}));
    assert_eq!(r["degree"], 5);
    assert!(r["bound"].as_f64().unwrap() <= 0.01, "{r}");
    assert_eq!(spline(&sketch(&s), &id).2, 5);
}

/// What it cannot rebuild is refused with the reason: a weighted (rational) spline, a line, an
/// unknown curve, neither a tolerance nor a count, and numbers out of range.
#[test]
fn what_cannot_be_rebuilt_is_refused_with_the_reason() {
    let mut s = new_sketch();
    let w = std::f64::consts::FRAC_1_SQRT_2;
    run(
        &mut s,
        "sketch.spline.control_knots",
        json!({"points": [[2, 0], [2, 2], [0, 2]], "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "weights": [1, w, 1]}),
    );
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0]]}));
    let sk = sketch(&s);
    let arc = sk.curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap().id.clone();
    let line = sk.curves.iter().find(|c| matches!(c.kind, CurveKind::Line { .. })).unwrap().id.clone();
    assert!(refusal(&mut s, json!({"curve": arc, "tolerance": 0.01})).contains("rational"));
    assert!(refusal(&mut s, json!({"curve": line, "tolerance": 0.01})).contains("only a spline"));
    assert!(refusal(&mut s, json!({"curve": "nope", "tolerance": 0.01})).contains("unknown curve"));
    assert!(refusal(&mut s, json!({"curve": arc})).contains("tolerance"));
    for bad in [
        json!({"curve": arc, "tolerance": 0}),
        json!({"curve": arc, "points": 1}),
        json!({"curve": arc, "points": 2.5, "tolerance": 0.1}),
        json!({"curve": arc, "degree": 10, "tolerance": 0.1}),
    ] {
        refusal(&mut s, bad);
    }
}
