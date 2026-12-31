//! `sketch.spline.fit_tolerance`: one spline through as few of a contour's many points as keep
//! every point within a tolerance (#20048).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;
use solidcraft_sketch::{CurveKind, Sketch};

use crate::Session;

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

fn bodies(s: &Session) -> Vec<(String, f64)> {
    s.model
        .state()
        .bodies
        .iter()
        .map(|b| (b.name.clone(), b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().measure().volume))
        .collect()
}

/// The issue's contour: 800 samples of a sine, past the 500 a fit point spline takes.
fn sine_points() -> Vec<[f64; 2]> {
    (0..800)
        .map(|i| {
            let x = 80.0 * i as f64 / 799.0;
            [x, 10.0 * (x / 10.0).det_sin()]
        })
        .collect()
}

/// The issue's 800-point contour becomes one spline within the tolerance, solved, as a cubic fit
/// spline through the points it chose.
#[test]
fn the_issue_s_800_point_contour_becomes_one_spline_within_the_tolerance() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.spline.fit_tolerance", json!({"points": sine_points()}));
    assert_eq!(r["curves"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["closed"], false);
    let points = r["points"].as_u64().unwrap();
    assert!((10..=150).contains(&points), "chose {points} points");
    assert!(r["deviation"].as_f64().unwrap() <= 0.01, "{r}");
    assert_eq!(r["sketch"]["solved"], true, "{r}");
    let sk = sketch(&s);
    assert!(
        matches!(&sk.curves[..], [c] if matches!(c.kind, CurveKind::Spline { control: false, periodic: false, degree: 3, nurbs: None, .. })),
        "{:?}",
        sk.curves
    );
}

/// A closed 800-point contour extrudes to its body: the spline stays within the tolerance of the
/// circle, so the volume lies in a band around π·r²·h.
#[test]
fn a_closed_contour_extrudes_to_its_body_within_the_tolerance() {
    // 800 points around a circle of radius 10, the last repeating the first.
    let pts: Vec<[f64; 2]> = (0..800)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 799.0;
            [10.0 * a.det_cos(), 10.0 * a.det_sin()]
        })
        .collect();
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.spline.fit_tolerance", json!({"points": pts, "periodic": true}));
    assert_eq!(r["closed"], true, "{r}");
    assert!(r["points"].as_u64().unwrap() < 800, "{r}");
    assert!(r["deviation"].as_f64().unwrap() <= 0.01, "{r}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let found = bodies(&s);
    assert_eq!(found.len(), 1, "{found:?}");
    let want = std::f64::consts::PI * 100.0 * 5.0;
    assert!((found[0].1 - want).abs() < 5.0, "volume {} want {want}", found[0].1);
}

/// Points too rough for a smooth spline refuse, naming that even the most points cannot reach
/// the tolerance (#20048).
#[test]
fn rough_points_refuse_naming_that_even_500_points_cannot_reach_it() {
    let mut s = new_sketch();
    let pts: Vec<[f64; 2]> = (0..1000).map(|i| [0.1 * i as f64, 0.5 * (i % 2) as f64]).collect();
    let err = match s.execute("sketch.spline.fit_tolerance", &json!({"points": pts, "tolerance": 0.0001})) {
        Err(e) => e.to_string(),
        Ok(v) => panic!("refused nothing: {v}"),
    };
    assert!(err.contains("do not reach the tolerance"), "{err}");
    assert!(sketch(&s).curves.is_empty(), "a refused call adds nothing");
}

/// Hostile parameters are refused and leave the sketch unchanged.
#[test]
fn hostile_parameters_are_refused() {
    let mut s = new_sketch();
    let too_many: Vec<[f64; 2]> = (0..10001).map(|i| [i as f64, 0.0]).collect();
    for p in [
        json!({}),
        json!({"points": [[0, 0]]}),
        json!({"points": too_many}),
        json!({"points": [[0, 0], [1, 1]], "tolerance": 11.0}),
        json!({"points": [[0, 0], [1, 1]], "tolerance": 0}),
        json!({"points": [[0, 0], [1, 1]], "periodic": "yes"}),
    ] {
        assert!(s.execute("sketch.spline.fit_tolerance", &p).is_err(), "refused nothing: {p}");
    }
    assert!(sketch(&s).curves.is_empty());
}

/// A wobbly stroke, as a hand draws it: 300 samples along a gentle wave with a small jitter.
fn stroke_points() -> Vec<[f64; 2]> {
    (0..300)
        .map(|i| {
            let x = 60.0 * i as f64 / 299.0;
            [x, 8.0 * (x / 12.0).det_sin() + 0.1 * ((i * 7) % 5) as f64 - 0.2]
        })
        .collect()
}

/// Free Draw (`sketch.spline.freehand`): a hand's stroke becomes one smooth open spline through
/// far fewer points than it was drawn with, within the default tolerance for a hand.
#[test]
fn a_stroke_drawn_by_hand_becomes_one_smooth_spline() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.spline.freehand", json!({"points": stroke_points()}));
    assert_eq!(r["curves"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["closed"], false);
    let points = r["points"].as_u64().unwrap();
    assert!((3..=60).contains(&points), "chose {points} points");
    assert!(r["deviation"].as_f64().unwrap() <= 0.5, "{r}");
    let sk = sketch(&s);
    assert!(
        matches!(&sk.curves[..], [c] if matches!(c.kind, CurveKind::Spline { control: false, periodic: false, degree: 3, .. })),
        "{:?}",
        sk.curves
    );
    // A tighter tolerance follows the stroke more closely, through more points.
    let mut tight = new_sketch();
    let t = run(&mut tight, "sketch.spline.freehand", json!({"points": stroke_points(), "tolerance": 0.05}));
    assert!(t["points"].as_u64().unwrap() > points, "{t}");
}

/// A stroke that closes on its start is a profile: it extrudes to one body.
#[test]
fn a_closed_stroke_is_a_profile() {
    let pts: Vec<[f64; 2]> = (0..200)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 200.0;
            let r = 10.0 + 0.15 * ((i * 3) % 4) as f64;
            [r * a.det_cos(), r * a.det_sin()]
        })
        .collect();
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.spline.freehand", json!({"points": pts, "periodic": true}));
    assert_eq!(r["closed"], true, "{r}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let found = bodies(&s);
    assert_eq!(found.len(), 1, "{found:?}");
    let want = std::f64::consts::PI * 100.0 * 5.0;
    assert!((found[0].1 - want).abs() < 0.1 * want, "volume {} want {want}", found[0].1);
}

/// A stroke that starts exactly on an existing point is joined to it, as a drawn line is;
/// `connect: false` leaves it free.
#[test]
fn a_stroke_s_end_joins_the_point_it_lands_on() {
    for connect in [true, false] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-20, 0], [0, 0]], "connect": false}));
        let (before, tied_before) = (sketch(&s).points.len(), sketch(&s).constraints.len());
        let mut pts = stroke_points();
        pts[0] = [0.0, 0.0];
        let r = run(&mut s, "sketch.spline.freehand", json!({"points": pts, "connect": connect}));
        let chosen = r["points"].as_u64().unwrap() as usize;
        let added = sketch(&s).points.len() - before;
        let sk = sketch(&s);
        let tied = added < chosen || sk.constraints.len() > tied_before;
        assert_eq!(tied, connect, "connect {connect}: {added} points for {chosen} chosen, {:?}", sk.constraints);
    }
}

/// What Free Draw leaves is an ordinary fit point spline: a point can be added to it, its
/// tangent handles shown, and the distance between its ends dimensioned, and the solved sketch
/// then holds that distance.
#[test]
fn a_drawn_spline_is_edited_and_dimensioned_like_any_other() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.spline.freehand", json!({"points": stroke_points()}));
    let curve = r["curves"][0].as_str().unwrap().to_string();
    let ends = |s: &Session| {
        let sk = sketch(s);
        let CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index(&curve).unwrap()].kind else { panic!("a spline") };
        (pts.len(), sk.points[pts[0]].id.clone(), sk.points[pts[pts.len() - 1]].id.clone(), sk.points[pts[0]].pos, sk.points[pts[pts.len() - 1]].pos)
    };
    let (count, first, last, a, b) = ends(&s);
    assert!((a.x - 0.0).abs() < 0.5 && (b.x - 60.0).abs() < 0.5, "ends at {a:?} and {b:?}");
    // Reshape: one more fit point on the curve, then the tangent handles.
    run(&mut s, "sketch.spline.insert_point", json!({"curve": curve.as_str(), "at": [30.0, 8.0 * (30.0f64 / 12.0).det_sin()]}));
    assert_eq!(ends(&s).0, count + 1);
    run(&mut s, "sketch.spline.handles", json!({"curve": curve.as_str()}));
    // Dimension: the stroke was drawn about 60 mm long; make its ends exactly 50 mm apart.
    run(&mut s, "sketch.dimension", json!({"entities": [first.as_str(), last.as_str()], "type": "horizontal", "value": "50 mm"}));
    let (_, _, _, a, b) = ends(&s);
    assert!(((b.x - a.x).abs() - 50.0).abs() < 1e-6, "ends {} apart", (b.x - a.x).abs());
}

/// Free Draw refuses hostile parameters and leaves the sketch unchanged.
#[test]
fn free_draw_refuses_hostile_parameters() {
    let mut s = new_sketch();
    let too_many: Vec<[f64; 2]> = (0..10001).map(|i| [i as f64, 0.0]).collect();
    for p in [
        json!({}),
        json!({"points": [[0, 0]]}),
        json!({"points": too_many}),
        json!({"points": [[0, 0], [f64::MAX, "x"]]}),
        json!({"points": [[0, 0], [1, 1]], "tolerance": 11.0}),
        json!({"points": [[0, 0], [1, 1]], "periodic": "yes"}),
    ] {
        assert!(s.execute("sketch.spline.freehand", &p).is_err(), "refused nothing: {p}");
    }
    assert!(sketch(&s).curves.is_empty());
}
