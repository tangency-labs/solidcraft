//! `sketch.spline.rebuild`: a sketch spline replaced in place by a control spline with fewer
//! control points, within a tolerance, the bound certified and reported (#34065).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;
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

/// The issue's example: a 201-point fit spline rebuilt to a cubic within 0.01 mm takes 27
/// control points, well under the issue's 40. The search adds one span a round and stops at the
/// first fit within the tolerance, so 27 is pinned by 26 control points reaching a bound past
/// 0.01 mm (checked below). The curve keeps its id and its two end points (the same points,
/// where they were); the 199 inner fit points go.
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
    assert_eq!(points, 27, "{r}");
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
    let mut fewer = new_sketch();
    run(&mut fewer, "sketch.spline.fit_point", json!({"points": sine_points()}));
    let r = run(&mut fewer, CMD, json!({"curve": id, "points": 26}));
    assert!(r["bound"].as_f64().unwrap() > 0.01, "{r}");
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

/// The ellipse 20 by 10 through 24 points, closed.
fn ring() -> Vec<[f64; 2]> {
    (0..24)
        .map(|i| {
            let t = i as f64 / 24.0 * std::f64::consts::TAU;
            [20.0 * t.det_cos(), 10.0 * t.det_sin()]
        })
        .collect()
}

/// The volume of the bodies in `s`, meshed within 0.001 mm.
fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().measure().volume).sum()
}

/// A closed fit spline is a periodic cubic, curvature-continuous at its seam; the rebuild holds
/// only the seam's tangent, so it is refused rather than lowered, and the spline is left. A
/// closed control spline (uniform periodic, degree 3) is the same.
#[test]
fn a_closed_spline_curvature_continuous_at_its_seam_is_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": ring(), "periodic": true}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[40, 0], [50, 0], [50, 10], [40, 10]], "periodic": true}));
    let before = sketch(&s);
    let splines: Vec<String> = before.curves.iter().filter(|c| matches!(c.kind, CurveKind::Spline { .. })).map(|c| c.id.clone()).collect();
    assert_eq!(splines.len(), 2);
    for id in &splines {
        let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.001}));
        assert!(why.contains("curvature-continuous at its seam"), "{why}");
    }
    assert_eq!(sketch(&s).curves, before.curves, "a refusal leaves the splines");
}

/// A closed fit spline whose seam handle has been turned is only tangent-continuous at its seam
/// (both pieces there take the handle's one derivative, each its own curvature): it is rebuilt
/// closed on its closing point, its two end legs parallel and the same way (the seam stays
/// tangent). Extruded 5 mm, it bounds the same region as the spline it replaces
/// up to the bound along its length: the two volumes differ by at most h L (bound + 2 c), L the
/// length (under 100 mm: an ellipse 20 by 10 is 96.9 mm round, Ramanujan) and c = 0.001 mm
/// each mesh's chord sag.
#[test]
fn a_closed_spline_tangent_at_its_seam_is_rebuilt_closed_and_extrudes_the_same() {
    let draw = |s: &mut Session| {
        let id = run(s, "sketch.spline.fit_point", json!({"points": ring(), "periodic": true}))["curves"][0].as_str().unwrap().to_string();
        let handles = run(s, "sketch.spline.handles", json!({"curve": id}));
        let seam = handles["handles"][0].as_str().unwrap().to_string();
        let sk = sketch(s);
        let at = sk.point(sk.points.iter().position(|p| p.id == seam).unwrap()).unwrap();
        run(s, "sketch.move_point", json!({"point": seam, "to": [at.x + 0.5, at.y + 0.3]}));
        id
    };
    let mut plain = new_sketch();
    draw(&mut plain);
    run(&mut plain, "sketch.finish", json!({}));
    run(&mut plain, "solid.extrude", json!({"distance": 5}));

    let mut s = new_sketch();
    let id = draw(&mut s);
    let before = sketch(&s);
    let seam = before.points[spline(&before, &id).0[0]].id.clone();
    let r = run(&mut s, CMD, json!({"curve": id, "tolerance": 0.001}));
    assert_eq!(r["closed"], true, "{r}");
    let bound = r["bound"].as_f64().unwrap();
    assert!(bound <= 0.001, "{r}");
    let after = sketch(&s);
    let (pts, _, _) = spline(&after, &id);
    assert_eq!(pts.first(), pts.last());
    assert_eq!(after.points[pts[0]].id, seam);
    let at = |i: usize| after.point(pts[i]).unwrap();
    let n = pts.len();
    let (first, last) = (at(1) - at(0), at(n - 1) - at(n - 2));
    let cross = first.x * last.y - first.y * last.x;
    let square = |v: cad_values::Vec2| v.x * v.x + v.y * v.y;
    assert!(cross * cross <= 1e-18 * square(first) * square(last), "end legs {first:?} {last:?}");
    assert!(first.x * last.x + first.y * last.y > 0.0, "end legs {first:?} {last:?}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    assert_eq!(s.model.state().bodies.len(), 1, "one profile, one body");
    let (v, w) = (volume(&s), volume(&plain));
    assert!((v - w).abs() <= 5.0 * 100.0 * (bound + 0.002), "{v} {w}");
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

/// A spline held curvature-continuous (Smooth) to a line is refused: the rebuild holds its end
/// tangents, not its curvature, and the solve would then move it off the certified fit. An
/// equation curve follows its formulas and is refused too. Both are left as they were.
#[test]
fn a_smooth_held_spline_and_an_equation_curve_are_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [0, 0]], "ids": ["l1"]}));
    let sp = run(&mut s, "sketch.spline.control_point", json!({"points": ["l1.end", [5, 0], [10, 5], [15, 5]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.curvature", json!({"a": "l1", "b": sp}));
    let eq = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t * t", "start": -2, "end": 2}))["curve"].as_str().unwrap().to_string();
    let before = sketch(&s);
    let why = refusal(&mut s, json!({"curve": sp, "tolerance": 0.01}));
    assert!(why.contains("Smooth"), "{why}");
    let why = refusal(&mut s, json!({"curve": eq, "tolerance": 0.01}));
    assert!(why.contains("equation curve"), "{why}");
    assert_eq!(sketch(&s).curves, before.curves);
}

/// A fixed point held on the spline (at the fit point (6.25, 5), a crest of the sine) would
/// make the solve move the rebuilt control points onto it, away from the certified fit, which
/// is within 0.01 mm but does not pass through the point: refused, the spline left.
#[test]
fn a_rebuild_the_solve_would_move_is_refused() {
    let mut s = new_sketch();
    let id = run(&mut s, "sketch.spline.fit_point", json!({"points": sine_points()}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.point", json!({"point": [6.25, 5], "id": "pin", "connect": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "pin", "fixed": true}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "pin", "b": id}));
    let before = sketch(&s);
    let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.01}));
    assert!(why.contains("would move the rebuilt control points"), "{why}");
    assert_eq!(sketch(&s).curves, before.curves);
}

/// A 3D sketch spline is named as one that is not rebuilt yet, not as an unknown curve.
#[test]
fn a_3d_sketch_spline_is_not_rebuilt_yet() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let id =
        run(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 0], [10, 5, 2], [20, 0, 4], [30, 5, 6]]}))["curves"][0].as_str().unwrap().to_string();
    let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.01}));
    assert!(why.contains("3D sketch splines are not rebuilt yet"), "{why}");
}

/// A tangent join stays tangent: a cubic control spline leaving a slanted line (direction
/// (3, 4)) along it, held Tangent to it, is rebuilt to a quartic within 0.01 mm; the rebuild
/// leaves along the old spline's own end tangent, so the solve has nothing to move and the
/// first leg still runs along (3, 4).
#[test]
fn a_tangent_join_stays_tangent() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[-6, -8], [0, 0]], "ids": ["l1"]}));
    let sp = run(&mut s, "sketch.spline.control_point", json!({"points": ["l1.end", [3, 4], [10, 5], [15, 0], [20, 3]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": sp}));
    let r = run(&mut s, CMD, json!({"curve": sp, "degree": 4, "tolerance": 0.01}));
    assert_eq!(r["sketch"]["solved"], true, "{r}");
    let sk = sketch(&s);
    let (pts, _, degree) = spline(&sk, &sp);
    assert_eq!(degree, 4);
    let leg = sk.point(pts[1]).unwrap() - sk.point(pts[0]).unwrap();
    let cross = leg.x * 4.0 - leg.y * 3.0;
    assert!(cross * cross <= 1e-18 * (leg.x * leg.x + leg.y * leg.y) * 25.0, "first leg {leg:?}");
    assert!(leg.x > 0.0 && leg.y > 0.0, "{leg:?}");
}
