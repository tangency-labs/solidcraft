//! `sketch.spline.rebuild`: a sketch spline replaced in place by a control spline with fewer
//! control points, within a tolerance, the bound certified and reported (#34065).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::curves::curve_point;
use solidcraft_sketch::{ConstraintKind, CurveKind, Sketch};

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

/// The clamped control spline `id` of `sk` as a kernel curve on [0, 1]: its own knots, or the even
/// ones of a drawn control spline.
fn record(sk: &Sketch, id: &str) -> Curve {
    let CurveKind::Spline { pts, control: true, degree, nurbs, .. } = &sk.curves[sk.curve_index(id).unwrap()].kind else {
        panic!("{id} is not a control spline")
    };
    let k = usize::from(*degree);
    let spans = pts.len() - k;
    let even = || (0..=pts.len() + k).map(|i| (i.saturating_sub(k) as f64 / spans as f64).min(1.0)).collect();
    let points = pts.iter().map(|p| sk.point(*p).unwrap()).map(|q| [q.x, q.y, 0.0]).collect();
    Curve::Spline { knots: nurbs.as_ref().map_or_else(even, |n| n.knots.clone()), points }
}

/// The bound holds for the spline that is stored. A control spline ends on a point at x = `run`,
/// the length of a block's edge that another sketch measures. The block's own sketch is then
/// dragged from 30 to 28 wide, which leaves the measuring sketch and the spline as they were
/// stored, at 30, while the spline shows ending at 28. The edit's own solve uses the 28: a rebuild
/// of the stored curve, checked against the stored 30, would have its end moved 2 mm after the
/// check. The rebuilt spline ends at 28 and is within its bound of the one that showed at each of
/// 401 parameters, the solver's own 1e-6 mm aside. With the block left at 30 likewise.
#[test]
fn the_bound_holds_for_the_spline_stored_when_a_measurement_its_end_follows_changed() {
    for width in [28.0, 30.0] {
        let mut s = new_sketch();
        let block = s.active_sketch.unwrap();
        let base = json!({"points": [[0, 0], [30, 0], [30, 20], [0, 20]], "closed": true, "ids": ["b1", "b2", "b3", "b4"]});
        run(&mut s, "sketch.line", base);
        run(&mut s, "sketch.constraint.horizontal", json!({"line": "b1"}));
        run(&mut s, "sketch.constraint.vertical", json!({"line": "b2"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": block, "distance": 5}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let measuring = s.active_sketch.unwrap();
        run(&mut s, "sketch.dimension", json!({"entities": [{"edge": [15, 0, 0]}], "driven": true, "name": "run"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let outline = s.active_sketch.unwrap();
        run(&mut s, "sketch.point", json!({"point": ["run", "2"], "id": "end"}));
        let points = json!([[0, 0], [5, 8], [10, -6], [15, 9], [20, -4], [25, 7], "end"]);
        let id = run(&mut s, "sketch.spline.control_point", json!({"points": points}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        if width != 30.0 {
            run(&mut s, "sketch.edit", json!({"sketch": block}));
            run(&mut s, "sketch.move_point", json!({"point": "b2.start", "to": [width, 0]}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "sketch.edit", json!({"sketch": outline}));
        // What makes the case: the measurement stored with the design is not the model's, and the
        // spline stored is not the one that shows.
        let kept = s.doc.sketch(measuring).unwrap().driven_dimensions()[0].2.unwrap();
        let live = s.model.state().driven_params()["run"].v;
        assert!((kept - 30.0).abs() < 1e-6 && (live - width).abs() < 1e-6, "stored {kept}, live {live}");
        let shown = sketch(&s);
        let end_x = |sk: &Sketch| sk.point(*spline(sk, &id).0.last().unwrap()).unwrap().x;
        assert!((end_x(&shown) - width).abs() < 1e-6 && (end_x(s.doc.sketch(outline).unwrap()) - 30.0).abs() < 1e-6);

        let r = run(&mut s, CMD, json!({"curve": id, "degree": 5, "tolerance": 0.01}));
        let bound = r["bound"].as_f64().unwrap();
        assert!(bound <= 0.01, "{width}: {r}");
        for after in [s.doc.sketch(outline).unwrap().clone(), sketch(&s)] {
            assert!((end_x(&after) - width).abs() < 1e-6, "{width}: ends at {}", end_x(&after));
            let (was, is) = (record(&shown, &id), record(&after, &id));
            let apart = (0..=400).map(|i| i as f64 / 400.0).map(|t| {
                let (p, q) = (curve_point(&was, t).unwrap(), curve_point(&is, t).unwrap());
                ((p.x - q.x) * (p.x - q.x) + (p.y - q.y) * (p.y - q.y)).sqrt()
            });
            let apart = apart.fold(0.0, f64::max);
            assert!(apart <= bound + 1e-6, "{width}: {apart} mm from the spline that showed, reported {bound}");
        }
    }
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

/// The ten control points of the #34994 review's 5-Degree Control Point Spline.
const REVIEW_TEN: [[f64; 2]; 10] =
    [[0.0, 0.0], [2.0, 2.3], [4.0, 4.3], [6.0, 5.6], [8.0, 6.0], [10.0, 5.5], [12.0, 4.1], [14.0, 2.0], [16.0, -0.4], [18.0, -2.7]];

/// The id of the one spline in `s`'s sketch.
fn the_spline(s: &Session) -> String {
    sketch(s).curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap().id.clone()
}

/// #34994 review: a spline of degree 5 to 9 is rebuilt (the kernel evaluates no derivative past
/// its fourth; the ends' directions no longer ask for the spline's own degree). The review's
/// script, the 5-Degree Control Point Spline tool over the ten points: the search adds one
/// control point a round, and its nine are still past 0.05 mm, so within 0.05 mm the rebuild
/// needs ten, as many as the spline has, and the spline is left as it is with both counts. Allowed
/// the bound that nine reach, the same search stops at nine or before: it is rebuilt at its own
/// degree with fewer points than it had, on its own ends. The same ten points at every degree
/// from 5 to 9 are rebuilt as a cubic within 0.05 mm, and to a count of degree + 1 at their own
/// degree (one span: for degree 9, the spline's own single piece).
#[test]
fn splines_of_degree_five_to_nine_are_rebuilt() {
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.control_point_5", json!({"points": REVIEW_TEN}));
    let id = the_spline(&s);
    let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.05}));
    assert!(why.contains("the spline already has 10 control points; the rebuild needs 10 within 0.05 mm"), "{why}");
    let mut nine = new_sketch();
    run(&mut nine, "sketch.spline.control_point_5", json!({"points": REVIEW_TEN}));
    let ask = json!({"curve": the_spline(&nine), "points": 9});
    let nine = run(&mut nine, CMD, ask)["bound"].as_f64().unwrap();
    assert!(nine > 0.05, "ten are needed within 0.05 mm: nine reach {nine}");
    let r = run(&mut s, CMD, json!({"curve": id, "tolerance": nine}));
    assert_eq!(r["degree"], 5, "{r}");
    assert!(r["points"].as_u64().unwrap() <= 9, "{r}");
    assert!(r["bound"].as_f64().unwrap() <= nine, "{r}");
    let sk = sketch(&s);
    let (pts, _, _) = spline(&sk, &id);
    assert_eq!(sk.point(pts[0]).unwrap(), cad_values::Vec2::new(0.0, 0.0));
    assert_eq!(sk.point(*pts.last().unwrap()).unwrap(), cad_values::Vec2::new(18.0, -2.7));
    for degree in 5..=9 {
        for ask in [json!({"degree": 3, "tolerance": 0.05}), json!({"points": degree + 1})] {
            let mut s = new_sketch();
            run(&mut s, "sketch.spline.control_point", json!({"points": REVIEW_TEN, "degree": degree}));
            let id = the_spline(&s);
            let mut p = ask.clone();
            p["curve"] = json!(id);
            let r = run(&mut s, CMD, p);
            match ask.get("points") {
                Some(n) => assert_eq!((&r["points"], &r["degree"]), (n, &json!(degree)), "{degree} {r}"),
                None => assert!(r["bound"].as_f64().unwrap() <= 0.05 && r["degree"] == 3, "{degree} {r}"),
            }
        }
    }
}

/// #34994 review: a spline that already has few control points is not made denser. The
/// review's cubic over six control points: the search's halved knots never land on the
/// spline's own thirds, so within 0.01 mm it needs 15 control points and within 0.001 mm 19
/// (the review's counts); given only the tolerance, the spline is left as it is and the
/// refusal says so. With `points` the caller allows a count, so it is built: 15 alone, and at
/// most 20 within 0.01 mm (the same search's 15); at most 5 is past the tolerance. Another
/// degree is built, and so is a tolerance its search meets with fewer than six points (10 mm, the most allowed: the spline lies in its
/// control points' hull, -4 <= y <= 8 over 0 <= x <= 50, and a cubic of four or five points
/// through its ends along its end tangents comes well within that).
#[test]
fn a_spline_that_already_has_few_points_is_left_as_it_is() {
    let six = json!([[0, 0], [10, 8], [20, -4], [32, 6], [41, -3], [50, 2]]);
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.control_point", json!({"points": six}));
    let id = the_spline(&s);
    let before = sketch(&s);
    for (tolerance, needs) in [(0.01, 15), (0.001, 19)] {
        let why = refusal(&mut s, json!({"curve": id, "tolerance": tolerance}));
        assert!(why.contains(&format!("the spline already has 6 control points; the rebuild needs {needs} within {tolerance} mm")), "{why}");
        assert_eq!(sketch(&s).curves, before.curves, "left as it is");
    }
    let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.01, "points": 5}));
    assert!(why.contains("past the tolerance"), "{why}");
    let looser = run(&mut s, CMD, json!({"curve": id, "tolerance": 10}));
    assert!(looser["points"].as_u64().unwrap() < 6, "{looser}");
    for (ask, points) in
        [(json!({"points": 15}), Some(15)), (json!({"points": 20, "tolerance": 0.01}), Some(15)), (json!({"degree": 5, "tolerance": 0.01}), None)]
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.spline.control_point", json!({"points": six}));
        let mut ask = ask;
        ask["curve"] = json!(the_spline(&s));
        let r = run(&mut s, CMD, ask);
        if let Some(n) = points {
            assert_eq!(r["points"], n, "{r}");
        }
        assert!(r["bound"].as_f64().unwrap() <= 0.01, "{r}");
    }
}

/// #34994 kernel review: its degree 5 spline over six control points is one span, and so is the
/// search's first fit of degree 5 (6 control points), which is the spline itself: given only
/// 0.01 mm it is left as it is, with both counts, not the kernel's status 1001. As a cubic
/// within 0.01 mm and to six points it is rebuilt, on its own ends.
#[test]
fn a_degree_five_spline_of_one_span_is_left_or_rebuilt_as_asked() {
    let six = json!([[0, 0], [10, 5], [20, -5], [30, 0], [40, 8], [50, 2]]);
    for (ask, degree) in [(json!({"tolerance": 0.01}), None), (json!({"tolerance": 0.01, "degree": 3}), Some(3)), (json!({"points": 6}), Some(5))] {
        let mut s = new_sketch();
        run(&mut s, "sketch.spline.control_point", json!({"points": six, "degree": 5}));
        let id = the_spline(&s);
        let mut p = ask;
        p["curve"] = json!(id);
        let Some(degree) = degree else {
            let why = refusal(&mut s, p);
            assert!(why.contains("the spline already has 6 control points; the rebuild needs 6 within 0.01 mm"), "{why}");
            continue;
        };
        let r = run(&mut s, CMD, p);
        assert_eq!(r["degree"], degree, "{r}");
        assert!(r["bound"].as_f64().unwrap() <= 0.01, "{r}");
        let sk = sketch(&s);
        let (pts, _, _) = spline(&sk, &id);
        assert_eq!(sk.point(pts[0]).unwrap(), cad_values::Vec2::new(0.0, 0.0));
        assert_eq!(sk.point(*pts.last().unwrap()).unwrap(), cad_values::Vec2::new(50.0, 2.0));
    }
}

/// #34994 review: a closed outline (a fit spline over the top, three lines) divided by a line
/// from an inner fit point down to the base is two regions. The rebuilt spline passes beside
/// that point, so the regions would become one: the rebuild is refused, naming the divider and
/// the point, and the sketch is left. The same with the divider's own end, a fixed point (which
/// is not merged into another), held on the fit point by a coincident constraint. Lines at the
/// spline's ends, points the rebuild keeps, stay joined to the rebuilt spline. (The base's
/// corner at (0, 0) is held on the sketch's origin by a coincident constraint of its own, since
/// nothing merges into the origin, so only the constraints on the inner point are counted.)
#[test]
fn a_spline_with_a_curve_joined_inside_it_is_refused_naming_the_curve() {
    let outline = |s: &mut Session| {
        let top: Vec<[f64; 2]> = (0..=60).map(|i| [i as f64, 20.0 + 3.0 * (std::f64::consts::PI * i as f64 / 15.0).det_sin()]).collect();
        let id = run(s, "sketch.spline.fit_point", json!({"points": top}))["curves"][0].as_str().unwrap().to_string();
        let sk = sketch(s);
        let (pts, _, _) = spline(&sk, &id);
        let at = |i: usize| sk.points[pts[i]].id.clone();
        (id, at(0), at(20), at(60))
    };
    for coincident in [false, true] {
        let mut s = new_sketch();
        let (id, first, inner, last) = outline(&mut s);
        run(&mut s, "sketch.line", json!({"points": [first, [0, 0], [60, 0], last], "ids": ["left", "base", "right"]}));
        if coincident {
            run(&mut s, "sketch.line", json!({"points": [[20, 17], [20, 0]], "ids": ["divider"], "connect": false}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "divider.start", "fixed": true}));
            run(&mut s, "sketch.constraint.coincident", json!({"a": "divider.start", "b": inner}));
        } else {
            run(&mut s, "sketch.line", json!({"points": [inner, [20, 0]], "ids": ["divider"]}));
        }
        let before = sketch(&s);
        let at = before.point_index(&inner).unwrap();
        let shared = before.curves[before.curve_index("divider").unwrap()].kind.uses(at);
        let tied = before.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if p == at || q == at));
        assert_eq!((shared, tied), (!coincident, coincident), "one shared point, or two held together");
        for ask in [json!({"curve": id, "tolerance": 0.05}), json!({"curve": id, "points": 12})] {
            let why = refusal(&mut s, ask);
            assert!(why.contains(&format!("`divider` is joined to the spline at `{inner}`")), "{coincident} {why}");
            let after = sketch(&s);
            assert_eq!((after.curves, after.points, after.constraints), (before.curves.clone(), before.points.clone(), before.constraints.clone()));
        }
    }
    let mut s = new_sketch();
    let (id, first, _, last) = outline(&mut s);
    run(&mut s, "sketch.line", json!({"points": [first.as_str(), [0, 0], [60, 0], last.as_str()], "ids": ["left", "base", "right"]}));
    run(&mut s, CMD, json!({"curve": id, "tolerance": 0.05}));
    let sk = sketch(&s);
    let (pts, _, _) = spline(&sk, &id);
    let uses = |curve: &str, p: usize| sk.curves[sk.curve_index(curve).unwrap()].kind.uses(p);
    assert!(uses("left", pts[0]) && uses("right", *pts.last().unwrap()), "the outline stays closed");
}

/// What only uses a control point beside the spline is not joined to it: a line from a cubic
/// control spline's second control point does not meet the spline, so the rebuild goes ahead
/// and the line keeps its own point. A control spline of degree 1 passes through its control
/// points, so there the line is joined and the rebuild is refused.
#[test]
fn a_line_on_a_control_point_beside_the_spline_does_not_stop_the_rebuild() {
    for (degree, joined) in [(3, false), (1, true)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.spline.control_point", json!({"points": REVIEW_TEN, "degree": degree}));
        let id = the_spline(&s);
        let sk = sketch(&s);
        let second = sk.points[spline(&sk, &id).0[1]].id.clone();
        run(&mut s, "sketch.line", json!({"points": [second, [2, -10]], "ids": ["side"]}));
        let ask = json!({"curve": id, "points": 6});
        if joined {
            let why = refusal(&mut s, ask);
            assert!(why.contains("`side` is joined to the spline"), "{why}");
        } else {
            let r = run(&mut s, CMD, ask);
            assert_eq!(r["points"], 6, "{r}");
            let sk = sketch(&s);
            let CurveKind::Line { a, .. } = sk.curves[sk.curve_index("side").unwrap()].kind else { panic!("a line") };
            assert_eq!(sk.point(a).unwrap(), cad_values::Vec2::new(2.0, 2.3));
        }
    }
}

/// A control point can lie on the spline without a repeated knot. The cubic (0, 0), (3, 3), (0, 5),
/// (15, 0) of one span is at ((3 * 3 + 3 * 0 + 15) / 8, (3 * 3 + 3 * 5) / 8) = (3, 3) at the
/// parameter 1/2: its own second control point. A line from that point meets the spline there, so
/// the rebuild (to its chord, along y = 0) is refused, naming the line. With the third control
/// point at (0, 6) the spline is at (3, 27/8) there and passes 0.3 mm beside the point, so the line
/// is not joined to it and the rebuild goes ahead.
#[test]
fn a_line_on_a_control_point_the_spline_happens_to_pass_through_is_joined_to_it() {
    for (third, joined) in [(5, true), (6, false)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [3, 3], [0, third], [15, 0]]}));
        let id = the_spline(&s);
        let sk = sketch(&s);
        let second = sk.points[spline(&sk, &id).0[1]].id.clone();
        run(&mut s, "sketch.line", json!({"points": [second.as_str(), [3, 8]], "ids": ["side"]}));
        let before = sketch(&s);
        let ask = json!({"curve": id, "degree": 1, "points": 2});
        if joined {
            let why = refusal(&mut s, ask);
            assert!(why.contains(&format!("`side` is joined to the spline at `{second}`")), "{why}");
            assert_eq!(sketch(&s).curves, before.curves);
        } else {
            assert_eq!(run(&mut s, CMD, ask)["points"], 2);
        }
    }
}

/// A rectangle on XY, a block, and on XZ the sketch `Side`: a spline through 31 points about 20 mm
/// up and a point beside it. With the sketch closed: its id, the spline's, and the spline's points.
fn side_spline() -> (Session, u64, String, Vec<String>) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner": [30, 0, 0], "length": 80, "width": 10, "height": 40, "name": "Block", "body_name": "Block"}));
    let side = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [110, -5], "id": "mark"}));
    let (id, points) = wave(&mut s);
    (s, side, id, points)
}

/// The points of the spline in `Side`: one sine period, 60 mm long, 20 mm up (y is down on XZ).
fn wave_points() -> Vec<[f64; 2]> {
    (0..=30).map(|i| [40.0 + 2.0 * i as f64, -20.0 - 3.0 * (std::f64::consts::PI * i as f64 / 15.0).det_sin()]).collect()
}

/// That spline drawn in the open sketch, which is then closed: its id and those of its points.
fn wave(s: &mut Session) -> (String, Vec<String>) {
    let id = run(s, "sketch.spline.fit_point", json!({"points": wave_points()}))["curves"][0].as_str().unwrap().to_string();
    let sk = sketch(s);
    let points = spline(&sk, &id).0.iter().map(|&p| sk.points[p].id.clone()).collect();
    run(s, "sketch.finish", json!({}));
    (id, points)
}

/// What holds one of the spline's points by its id from outside the sketch stops a rebuild that
/// takes the point away, and is named: a To Object, a hole, a loft that ends at it, a construction
/// point, a projection into another sketch, a joint origin, an Align and an image that follows the
/// sketch. The design stays as it was. Held at the spline's end, which the rebuild keeps, they do
/// not stop it, and nothing fails after it.
#[test]
fn a_spline_point_used_outside_the_sketch_stops_the_rebuild_unless_it_stays() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(40u32.to_be_bytes());
    png.extend(20u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let image = crate::tests::image_file(&png);
    let hold = |s: &mut Session, user: &str, side: u64, point: &str| {
        let at = json!({"sketch": side, "point": point});
        match user {
            "Post" => {
                let f = run(s, "solid.extrude", json!({"sketch": "Base", "to": at, "body_name": "Post"}))["feature"].as_u64().unwrap();
                return s.doc.feature(f).unwrap().name.clone();
            }
            "Hole" => run(s, "solid.hole", json!({"sketch": side, "points": [point], "diameter": 3, "depth": 4, "name": user})),
            "Loft" => run(s, "solid.loft", json!({"sections": [{"sketch": "Base"}, at], "name": user})),
            "Pin" => run(s, "construct.point.vertex", json!({"point": at, "name": user})),
            "Copy" => {
                run(s, "sketch.create", json!({"plane": "XZ", "name": user}));
                run(s, "sketch.project", json!({"refs": [at]}));
                run(s, "sketch.finish", json!({}))
            }
            "On" => run(s, "joint.origin", json!({"name": user, "sketch": side, "point": point})),
            "Put" => run(s, "solid.align", json!({"bodies": ["Block"], "from_frame": {"face": [70, 5, 40]}, "to_frame": at, "name": user})),
            _ => {
                let id = run(s, "canvas.insert", json!({"path": image, "plane": "XZ", "width": 10, "name": user}))["canvas"].clone();
                run(s, "canvas.edit", json!({"canvas": id, "anchor": {"sketch": side, "bottom_left": point, "bottom_right": "mark"}}))
            }
        };
        user.to_string()
    };
    for user in ["Post", "Hole", "Loft", "Pin", "Copy", "On", "Put", "Picture"] {
        let (mut s, side, id, points) = side_spline();
        let name = hold(&mut s, user, side, &points[20]);
        run(&mut s, "sketch.edit", json!({"sketch": side}));
        let before = s.doc.to_json();
        let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.05}));
        assert!(why.contains(&format!("used by `{name}`")), "{user}: {why}");
        assert_eq!(s.doc.to_json(), before, "{user}: a refusal leaves the design");

        let (mut s, side, id, points) = side_spline();
        hold(&mut s, user, side, points.last().unwrap());
        run(&mut s, "sketch.edit", json!({"sketch": side}));
        let r = run(&mut s, CMD, json!({"curve": id, "tolerance": 0.05}));
        assert!(r["removed_points"].as_array().unwrap().contains(&json!(points[20])), "{user}: {r}");
        run(&mut s, "sketch.finish", json!({}));
        for r in &s.model.results {
            assert!(r.error.is_none() && r.warning.is_none(), "{user}: {}: {:?} {:?}", r.name, r.error, r.warning);
        }
    }
}

/// A motion trace kept of a point of the spline holds that point by its id: the same as the uses above,
/// on a part that turns, since what a trace follows has to move.
#[test]
fn a_motion_trace_of_a_spline_point_stops_the_rebuild_unless_it_stays() {
    for at in [20, 30] {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [20, 40, 0], "length": 10, "width": 10, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
        let (id, points) = wave(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let up = |of: Value| json!({"occurrence": of, "point": [0, 0, 0], "z": [0, 0, 1]});
        run(&mut s, "joint.create", json!({"type": "revolute", "name": "Turn", "flip": true, "a": up(json!(0)), "b": up(json!("Arm"))}));
        let [x, y] = wave_points()[at];
        run(
            &mut s,
            "motion.trace.keep",
            json!({"occurrence": "Arm", "point": [x, 0.0, -y], "point_ref": {"occurrence": "Arm", "sketch": "Side", "point": points[at]},
            "joint": "Turn", "from": 0, "to": 90, "samples": 5, "name": "Trace"}),
        );
        run(&mut s, "sketch.edit", json!({"sketch": "Side"}));
        let rebuild = json!({"curve": id, "tolerance": 0.05});
        if at == 20 {
            let before = s.doc.to_json();
            let why = refusal(&mut s, rebuild);
            assert!(why.contains("used by `Trace`"), "{why}");
            assert_eq!(s.doc.to_json(), before, "a refusal leaves the design");
        } else {
            run(&mut s, CMD, rebuild);
            run(&mut s, "sketch.finish", json!({}));
            for r in &s.model.results {
                assert!(r.error.is_none() && r.warning.is_none(), "{}: {:?} {:?}", r.name, r.error, r.warning);
            }
        }
    }
}

/// A circular pattern about a point the rebuild takes away is released, as when the point is
/// deleted: its copies stay as ordinary geometry, and the reply names it. One about the spline's
/// end stays a pattern, and the reply says nothing of patterns.
#[test]
fn a_pattern_about_a_removed_point_is_released_and_named() {
    for at in [20, 30] {
        let (mut s, side, id, points) = side_spline();
        run(&mut s, "sketch.edit", json!({"sketch": side}));
        let seed = run(&mut s, "sketch.circle.center", json!({"center": [70, -10], "radius": 1}))["curves"][0].clone();
        let made = run(&mut s, "sketch.pattern.circular", json!({"entities": [seed], "center": points[at], "count": 3}));
        let r = run(&mut s, CMD, json!({"curve": id, "tolerance": 0.05}));
        let sk = sketch(&s);
        assert_eq!(sk.curves.iter().filter(|c| matches!(c.kind, CurveKind::Circle { .. })).count(), 3, "{at}: {r}");
        let gone = r["removed_constraints"].as_array().unwrap();
        if at == 20 {
            assert_eq!(r["released_patterns"], json!([made["pattern"]]), "{r}");
            assert!(sk.patterns.is_empty() && made["constraints"].as_array().unwrap().iter().all(|k| gone.contains(k)), "{r}");
        } else {
            assert!(r.get("released_patterns").is_none() && gone.is_empty() && sk.patterns.len() == 1, "{r}");
        }
    }
}

/// A point of the same sketch placed by an expression that reads the coordinate of a point the
/// rebuild takes away (`p21.x`) stops it and is named; one that reads the spline's end does not.
#[test]
fn a_point_placed_from_a_removed_points_coordinate_stops_the_rebuild() {
    let (mut s, side, id, points) = side_spline();
    run(&mut s, "sketch.edit", json!({"sketch": side}));
    run(&mut s, "sketch.point", json!({"point": [format!("{}.x", points[30]), -5], "id": "above"}));
    run(&mut s, CMD, json!({"curve": id, "tolerance": 0.05}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sketch.point", json!({"point": [format!("{}.x", points[20]), -5], "id": "over"}));
    let why = refusal(&mut s, json!({"curve": id, "tolerance": 0.05}));
    assert!(why.contains("whose coordinates place `over`"), "{why}");
}

/// A point the user named (#34665) that the rebuild takes away stops it while an expression outside
/// the sketch reads its coordinate, and what reads it is named. A name nothing reads does not, nor
/// does one on the spline's end, which stays with its name.
#[test]
fn a_named_point_the_rebuild_takes_away_stops_it_while_its_coordinate_is_read() {
    for (at, read) in [(20, true), (20, false), (30, true)] {
        let (mut s, side, id, points) = side_spline();
        run(&mut s, "parameters.name_point", json!({"sketch": side, "point": points[at], "name": "mount"}));
        run(&mut s, "sketch.edit", json!({"sketch": side}));
        if read {
            bar(&mut s, "100 mm + mount.x");
        }
        let before = s.doc.to_json();
        if at == 20 && read {
            let why = refusal(&mut s, json!({"curve": id, "points": 12}));
            assert!(why.contains("takes away the point `mount`, whose coordinate `mount.x` is used by Bar ("), "{why}");
            assert_eq!(s.doc.to_json(), before, "a refusal leaves the design");
            continue;
        }
        run(&mut s, CMD, json!({"curve": id, "points": 12}));
        let kept: Vec<String> = sketch(&s).named_points().map(|(_, name)| name.to_string()).collect();
        assert_eq!(kept, if at == 30 { vec!["mount"] } else { vec![] }, "{at} {read}");
    }
}

/// `Side` open for editing, the distance of the spline's point `at` from the origin measured as
/// `reach`.
fn side_spline_measured(at: usize) -> (Session, String, Vec<String>) {
    let (mut s, side, id, points) = side_spline();
    run(&mut s, "sketch.edit", json!({"sketch": side}));
    run(&mut s, "sketch.dimension", json!({"entities": [points[at], "origin"], "driven": true, "name": "reach"}));
    (s, id, points)
}

/// A dimension between two points of the open sketch, of the value `value`: the name of the
/// parameter that holds it.
fn sized(s: &mut Session, a: &str, b: &str, value: &str) -> String {
    run(s, "sketch.dimension", json!({"entities": [a, b], "value": value}))["param"].as_str().unwrap().to_string()
}

/// The box `Bar` of the length `length`, made with the sketch `Side` closed and open again after.
fn bar(s: &mut Session, length: &str) {
    run(s, "sketch.finish", json!({}));
    run(s, "solid.box", json!({"corner": [0, -50, 0], "length": length, "width": 5, "height": 5, "name": "Bar"}));
    run(s, "sketch.edit", json!({"sketch": "Side"}));
}

/// A named measurement of a point the rebuild takes away goes with it, so an expression that uses
/// it stops the rebuild and is named by what holds it, not by the parameter (`d4`) made for its
/// value: a box's length, a dimension of the same sketch that stays, a parameter of the design, and
/// a box's length that uses it through a dimension that goes too.
#[test]
fn a_measurement_the_rebuild_takes_away_stops_it_while_it_is_used() {
    for user in ["Bar (", "Side dimension ", "parameter half", "through"] {
        let (mut s, id, points) = side_spline_measured(20);
        match user {
            "Bar (" => bar(&mut s, "reach"),
            "Side dimension " => drop(sized(&mut s, "mark", "origin", "reach * 2")),
            "parameter half" => drop(run(&mut s, "parameters.add", json!({"name": "half", "expression": "reach / 2"}))),
            _ => {
                let inner = sized(&mut s, &points[10], "mark", "reach * 0.65");
                bar(&mut s, &inner);
            }
        }
        let before = s.doc.to_json();
        let why = refusal(&mut s, json!({"curve": id, "points": 12}));
        let named = if user == "through" { "Bar (" } else { user };
        assert!(why.contains(&format!("takes away the measurement `reach`, used by {named}")), "{user}: {why}");
        assert_eq!(s.doc.to_json(), before, "{user}: a refusal leaves the design");
    }
}

/// A measurement nothing uses does not stop the rebuild, nor does a dimension that uses it and
/// goes with it, nor a use of one at the spline's end, which stays. The parameters made for the
/// dimensions that went go with them, so none is left without the measurement it reads.
#[test]
fn a_measurement_nothing_left_uses_does_not_stop_the_rebuild() {
    for (at, value) in [(20, None), (20, Some("50")), (20, Some("reach * 0.65")), (30, None)] {
        let (mut s, id, points) = side_spline_measured(at);
        let inner = value.map(|value| sized(&mut s, &points[10], "mark", value));
        if at == 30 {
            bar(&mut s, "reach");
        }
        let r = run(&mut s, CMD, json!({"curve": id, "points": 12}));
        let gone = usize::from(at == 20) + usize::from(inner.is_some());
        assert_eq!(r["removed_constraints"].as_array().unwrap().len(), gone, "{at} {value:?}: {r}");
        assert_eq!(s.doc.is_driven_param("reach"), at == 30, "{at} {value:?}");
        assert!(inner.is_none_or(|p| s.doc.param(&p).is_none()), "{at} {value:?}: its parameter stays");
        let errors = s.doc.param_values().1;
        assert!(errors.is_empty(), "{at} {value:?}: {errors:?}");
    }
}

/// A 3D constraint held to a point the rebuild takes away goes with it and is reported, as when
/// the point is deleted; one held to another point of the sketch stays.
#[test]
fn a_3d_constraint_on_a_removed_point_goes_with_it() {
    let (mut s, side, id, points) = side_spline();
    run(&mut s, "sketch.edit", json!({"sketch": side}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let line = run(&mut s, "sketch.line3d", json!({"points": [[80, 5, -18], [110, 30, -5]]}))["curves"][0].as_str().unwrap().to_string();
    let mut hold =
        |end: &str, b: &str| run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.{end}"), "b": b}))["constraint"].clone();
    let (inner, other) = (hold("start", &points[20]), hold("end", "mark"));
    let r = run(&mut s, CMD, json!({"curve": id, "tolerance": 0.05}));
    assert_eq!(r["removed_constraints"], json!([inner]), "{r}");
    let left: Vec<String> = s.doc.sketch(side).unwrap().wire_constraints.iter().map(|c| c.id.clone()).collect();
    assert_eq!(json!(left), json!([other]));
    run(&mut s, "sketch.finish", json!({}));
    for r in &s.model.results {
        assert!(r.error.is_none() && r.warning.is_none(), "{}: {:?} {:?}", r.name, r.error, r.warning);
    }
}

/// One Undo after a rebuild gives the sketch back as it was: the spline on its own points, and the
/// inner point's fix and dimension that went with it.
#[test]
fn undo_after_a_rebuild_restores_the_points_and_what_was_tied_to_them() {
    let (mut s, side, id, points) = side_spline();
    run(&mut s, "sketch.edit", json!({"sketch": side}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": points[10], "fixed": true}));
    run(&mut s, "sketch.dimension", json!({"entities": [points[20], "origin"], "driven": true, "name": "reach"}));
    let (stored, shown) = (s.doc.sketch(side).unwrap().clone(), sketch(&s));
    let r = run(&mut s, CMD, json!({"curve": id, "tolerance": 0.05}));
    assert!(!r["removed_constraints"].as_array().unwrap().is_empty(), "{r}");
    assert_ne!(s.doc.sketch(side).unwrap().curves, stored.curves);
    run(&mut s, "edit.undo", json!({}));
    let (back, live) = (s.doc.sketch(side).unwrap(), sketch(&s));
    assert_eq!((&back.curves, &back.points, &back.constraints), (&stored.curves, &stored.points, &stored.constraints));
    assert_eq!((live.curves, live.points, live.constraints), (shown.curves, shown.points, shown.constraints));
}
