//! A centerline through solid.loft (#20229): circles lofted along an arc make that part of a
//! torus, checked against its closed-form volume; the centerline is saved with the feature; and
//! what a centerline cannot be, or cannot yet be combined with, is refused.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use serde_json::{Value, json};
use solidcraft_doc::{FeatureKind, SweepRail};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// Circles of radius 5: `Start` about (20, 0, 0) on a plane standing on the x axis, `End` about
/// (0, 20, 0) on a plane standing on the y axis, and `Far` about (-20, 0, 0) on the plane `Start`
/// is on. In `Path` on XY: the quarter circle `quarter` of radius 20 about the origin from
/// `Start`'s middle to `End`'s, the quarter circle `rest` on from there to `Far`'s middle, the
/// line `stub` from `Start`'s middle away from `End`, and the two lines `leg` and `turn` that go
/// from `Start`'s middle to `End`'s round a corner at (20, 20). In `Side` on a plane through the
/// circles' outlines: the line `rail` from `Start`'s outermost point.
fn setup() -> Session {
    let mut s = crate::session();
    for (name, origin, x_dir) in [("Start", [20, 0, 0], [1, 0, 0]), ("End", [0, 20, 0], [0, 1, 0]), ("Far", [-20, 0, 0], [1, 0, 0])] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, 0], "end": [0, 20], "through": [h, h], "id": "quarter"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 20], "end": [-20, 0], "through": [-h, h], "id": "rest"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [30, 10]], "ids": ["stub"]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [20, 20], [0, 20]], "ids": ["leg", "turn"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Side"}));
    run(&mut s, "sketch.line", json!({"points": [[25, 0], [0, 25]], "ids": ["rail"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn volume(s: &Session, body: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap().volume
}

fn loft(s: &mut Session, sections: [&str; 2], body: &str, extra: Value) -> Result<Value, String> {
    let mut p = json!({"sections": [{"sketch": sections[0]}, {"sketch": sections[1]}], "operation": "new", "body_name": body});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("solid.loft", &p).map_err(|e| e.to_string())
}

/// Equal circles at the ends of a quarter circle of radius 20, each square to it: the loft
/// along that centerline is a quarter of a torus, `pi r^2 * (pi R / 2) = 250 pi^2` (to the
/// accuracy of its fitted circles). The centerline is saved with the feature and builds the
/// same solid when the design is opened again.
#[test]
fn circles_lofted_along_a_quarter_circle_make_a_quarter_torus() {
    let mut s = setup();
    loft(&mut s, ["Start", "End"], "Elbow", json!({"centerline": {"sketch": "Path", "curves": ["quarter"]}, "name": "Bent"})).unwrap();
    let want = 250.0 * PI * PI;
    let built = volume(&s, "Elbow");
    assert!((built - want).abs() < 1e-3 * want, "volume {built} vs {want}");
    let path = s.doc.find_feature("Path").unwrap().id;
    match &s.doc.find_feature("Bent").unwrap().kind {
        FeatureKind::Loft { centerline, rails, .. } => {
            assert_eq!(centerline, &Some(SweepRail { sketch: solidcraft_doc::SketchId(path), curves: vec!["quarter".into()] }));
            assert!(rails.is_empty());
        }
        k => panic!("{k:?}"),
    }
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&reopened, "Elbow") - built).abs() < 1e-9 * want);
}

/// A U bend: `Start` and `Far` are drawn on one plane, and the centerline is the half circle
/// of two arcs between their middles. The plain loft has no volume to build there; along the
/// centerline it is half of the torus, `pi r^2 * pi R = 500 pi^2`.
#[test]
fn circles_on_one_plane_lofted_along_a_half_circle_make_half_a_torus() {
    let mut s = setup();
    assert!(loft(&mut s, ["Start", "Far"], "Flat", json!({})).is_err());
    loft(&mut s, ["Start", "Far"], "Bend", json!({"centerline": {"sketch": "Path", "curves": ["quarter", "rest"]}})).unwrap();
    let want = 500.0 * PI * PI;
    let built = volume(&s, "Bend");
    assert!((built - want).abs() < 1e-3 * want, "volume {built} vs {want}");
    // The centerline's curves listed from the far end are the same chain: the loft still
    // runs from its first section.
    loft(&mut s, ["Start", "Far"], "Back", json!({"centerline": {"sketch": "Path", "curves": ["rest", "quarter"]}})).unwrap();
    let back = volume(&s, "Back");
    assert!((back - built).abs() < 1e-6 * want, "volume {back} vs {built}");
}

/// Refused, and the design stays as it was: a centerline that is not a chain of curves of a
/// sketch, one that stops short of the last section's plane, one with a corner, and one
/// together with guide rails.
#[test]
fn a_centerline_the_loft_cannot_follow_is_refused() {
    let mut s = setup();
    let before = s.doc.features.len();
    let said = |s: &mut Session, extra: Value| loft(s, ["Start", "End"], "Bad", extra.clone()).expect_err(&extra.to_string());
    for bad in [
        json!({"centerline": "quarter"}),
        json!({"centerline": {"curves": ["quarter"]}}),
        json!({"centerline": {"sketch": "Path", "curves": []}}),
        json!({"centerline": {"sketch": "Nowhere", "curves": ["quarter"]}}),
        json!({"centerline": {"sketch": "Path", "curves": ["nope"]}}),
    ] {
        said(&mut s, bad);
    }
    let short = said(&mut s, json!({"centerline": {"sketch": "Path", "curves": ["stub"]}}));
    assert!(short.contains("does not reach a section's plane"), "{short}");
    let cornered = said(&mut s, json!({"centerline": {"sketch": "Path", "curves": ["leg", "turn"]}}));
    assert!(cornered.contains("a centerline with a corner"), "{cornered}");
    let railed = said(&mut s, json!({"centerline": {"sketch": "Path", "curves": ["quarter"]}, "rails": [{"sketch": "Side", "curves": ["rail"]}]}));
    assert!(railed.contains("not supported yet: a loft with both a centerline and guide rails"), "{railed}");
    assert_eq!(s.doc.features.len(), before);
}

/// One guide rail through the middles of the sections, touching neither outline, is the loft's
/// centerline (T-5169): picked as a rail, the quarter circle between the circles' middles builds
/// the same quarter torus, `250 pi^2`, as picked as the centerline, and is still saved as the
/// rail it was picked as. A rail on the outlines (`Side`'s `rail`) stays a guide rail.
#[test]
fn a_single_rail_through_the_sections_middles_is_followed_as_the_centerline() {
    let mut s = setup();
    loft(&mut s, ["Start", "End"], "Elbow", json!({"rails": [{"sketch": "Path", "curves": ["quarter"]}], "name": "Railed"})).unwrap();
    let want = 250.0 * PI * PI;
    let built = volume(&s, "Elbow");
    assert!((built - want).abs() < 1e-3 * want, "volume {built} vs {want}");
    match &s.doc.find_feature("Railed").unwrap().kind {
        FeatureKind::Loft { centerline, rails, .. } => {
            assert_eq!(centerline, &None);
            assert_eq!(rails.len(), 1);
        }
        k => panic!("{k:?}"),
    }
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&reopened, "Elbow") - built).abs() < 1e-9 * want);
    // A rail that starts on Start's outline guides the loft: it is not a centerline.
    let guided = loft(&mut s, ["Start", "End"], "Guided", json!({"rails": [{"sketch": "Side", "curves": ["rail"]}]}));
    assert!(guided.is_ok(), "{guided:?}");
    let guided_volume = volume(&s, "Guided");
    assert!((guided_volume - want).abs() > 1e-2 * want, "the guide rail was followed as a centerline: {guided_volume}");
}

/// The issue's command sequence, including the two planes normal to a fit-point spline.
fn fit_point_centerline(end_radius: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let curve = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 4], [40, 0]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    for (name, t, radius) in [("Start", 0.0, 1.0), ("End", 1.0, end_radius)] {
        let plane = format!("{name}Plane");
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Path", "curve": curve}, "t": t, "name": plane}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    loft(&mut s, ["Start", "End"], "Bent", json!({"centerline": {"sketch": "Path", "curves": [curve]}})).unwrap();
    s
}

/// Equal chord lengths give equal natural-cubic parameter intervals. On the first half,
/// x=20t, y=6t-2t^3; the second half is its reflection. Thus L is twice the integral of
/// sqrt(400+(6-6t^2)^2), 0<=t<=1. This independent quadrature is only a test oracle.
/// Curvature is at most |y''|/20^2 = 12/400, so the radius is >=100/3, above both radii.
fn fit_point_centerline_length() -> f64 {
    let n = 4096;
    let speed = |i: usize| {
        let t = i as f64 / n as f64;
        let dy = 6.0 - 6.0 * t * t;
        (400.0 + dy * dy).sqrt()
    };
    let sum: f64 = (1..n).map(|i| speed(i) * if i % 2 == 0 { 2.0 } else { 4.0 }).sum();
    2.0 * (speed(0) + sum + speed(n)) / (3.0 * n as f64)
}

#[test]
fn equal_circles_loft_along_a_fit_point_spline() {
    let s = fit_point_centerline(1.0);
    let want = PI * fit_point_centerline_length();
    let got = volume(&s, "Bent");
    // Same relative fit allowance as the existing circular-centerline cases.
    assert!((got - want).abs() < 1e-3 * want, "{got} vs {want}");
    let world = s.world_state().unwrap();
    let check = solidcraft_kernel::validity(&world.body("Bent").unwrap().body);
    assert!(check.ok(), "{check:?}");
    assert!(world.body("Bent").unwrap().body.is_manifold_solid().unwrap());
    assert_eq!(s.model.state().bodies.len(), 1);
    assert_eq!(solidcraft_kernel::measure(&world.body("Bent").unwrap().body).unwrap().shells, 1);
}

#[test]
fn different_circles_loft_along_a_fit_point_spline() {
    let s = fit_point_centerline(2.0);
    let got = volume(&s, "Bent");
    let lower = PI * fit_point_centerline_length();
    assert!(got > lower && got < 4.0 * lower, "{got} outside ({lower}, {})", 4.0 * lower);
}

/// A spline that bends one way and then the other: the tube's volume is its circle times the
/// spline's length, and its walls the circle's length times it.
///
/// The fit points are 25 apart, so the natural cubic has x = 20 t on each piece, and its y has the
/// second derivatives 0, -48, 12, 0 at the points (4 a + b = -180, a + 4 b = 0): the length is
/// the sum over the pieces of the integral of sqrt(400 + y'^2). The curvature is at most
/// 48 / 400, far below the circle's 1.
#[test]
fn circles_loft_along_a_spline_that_bends_both_ways() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let curve = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 15], [40, 0], [60, -15]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    for (name, t) in [("Start", 0.0), ("End", 1.0)] {
        let plane = format!("{name}Plane");
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Path", "curve": curve}, "t": t, "name": plane}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
    }
    loft(&mut s, ["Start", "End"], "Swan", json!({"centerline": {"sketch": "Path", "curves": [curve]}})).unwrap();
    let (y, bend) = ([0.0, 15.0, 0.0, -15.0], [0.0, -48.0, 12.0, 0.0]);
    let n = 4096;
    let mut length = 0.0;
    for (y, bend) in y.windows(2).zip(bend.windows(2)) {
        let speed = |i: usize| {
            let t = i as f64 / n as f64;
            let dy = y[1] - y[0] - (2.0 * bend[0] + bend[1]) / 6.0 + bend[0] * t + (bend[1] - bend[0]) * t * t / 2.0;
            (400.0 + dy * dy).sqrt()
        };
        let sum: f64 = (1..n).map(|i| speed(i) * if i % 2 == 0 { 2.0 } else { 4.0 }).sum();
        length += (speed(0) + sum + speed(n)) / (3.0 * n as f64);
    }
    let world = s.world_state().unwrap();
    let body = &world.body("Swan").unwrap().body;
    let built = solidcraft_kernel::measure(body).unwrap();
    let (volume, area) = (PI * length, 2.0 * PI * length + 2.0 * PI);
    assert!((built.volume - volume).abs() < 1e-5 * volume, "volume {} vs {volume}", built.volume);
    assert!((built.area - area).abs() < 1e-5 * area, "area {} vs {area}", built.area);
    let check = solidcraft_kernel::validity(body);
    assert!(check.ok(), "{check:?}");
}

/// A spline through eight points that bends the other way five times, sharply: the tube's volume
/// is still its circle times the spline's length. The length, 287.175277837, is Simpson's rule
/// with 400 steps a piece over the natural cubic through the points (chord-length parameters),
/// computed outside the kernel; the circle's radius is 0.3 of the sharpest bend's.
#[test]
fn circles_loft_along_a_spline_with_five_sharp_turns_back() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let points = json!([
        [0, 0],
        [31.1728, -13.025],
        [47.8445, 20.8353],
        [80.8704, -21.7718],
        [102.7454, 16.9063],
        [119.3102, -7.326],
        [142.7284, 14.8866],
        [170.8974, -17.6658]
    ]);
    let curve = run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let radius = 0.5922;
    for (name, t) in [("Start", 0.0), ("End", 1.0)] {
        let plane = format!("{name}Plane");
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Path", "curve": curve}, "t": t, "name": plane}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    loft(&mut s, ["Start", "End"], "Snake", json!({"centerline": {"sketch": "Path", "curves": [curve]}})).unwrap();
    let want = PI * radius * radius * 287.175_277_837;
    let got = volume(&s, "Snake");
    assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body("Snake").unwrap().body);
    assert!(check.ok(), "{check:?}");
}

/// Breaking the centerline's curve keeps the loft along the whole of it.
#[test]
fn a_broken_centerline_curve_is_still_followed_whole() {
    let mut s = setup();
    loft(&mut s, ["Start", "End"], "Elbow", json!({"centerline": {"sketch": "Path", "curves": ["quarter"]}, "name": "Bent"})).unwrap();
    let want = 250.0 * PI * PI;
    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
    run(&mut s, "sketch.break", json!({"curve": "quarter", "points": [[h, h]]}));
    run(&mut s, "sketch.finish", json!({}));
    match &s.doc.find_feature("Bent").unwrap().kind {
        FeatureKind::Loft { centerline: Some(line), .. } => assert_eq!(line.curves.len(), 2),
        k => panic!("{k:?}"),
    }
    let built = volume(&s, "Elbow");
    assert!((built - want).abs() < 1e-3 * want, "volume {built} vs {want}");
}
