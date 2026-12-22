//! A centerline through solid.loft (#20229): circles lofted along an arc make that part of a
//! torus, checked against its closed-form volume; the centerline is saved with the feature; and
//! what a centerline cannot be, or cannot yet be combined with, is refused.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use cad_geom::det::DetMath;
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

/// A centerline drawn in a 3D sketch is followed as its curves are, not as the lines between
/// their display points. A line is the same loft as the same line drawn in 2D. An arc through the
/// middles of the sections is the quarter torus of the first test, `250 pi^2` (the chords between
/// its display points are corners, which the loft refuses).
#[test]
fn a_loft_along_a_3d_line_or_arc_centerline_builds_as_along_the_same_curve_in_2d() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line2"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [0, 20]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    loft(&mut s, ["Start", "End"], "Flat", json!({"centerline": {"sketch": "Line2", "curves": ["l"]}})).unwrap();
    run(&mut s, "sketch.create3d", json!({"name": "Line3"}));
    let line = run(&mut s, "sketch.line3d", json!({"points": [[20, 0, 0], [0, 20, 0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    loft(&mut s, ["Start", "End"], "Flat3", json!({"centerline": {"sketch": "Line3", "curves": [line]}})).unwrap();
    let (flat, flat3) = (volume(&s, "Flat"), volume(&s, "Flat3"));
    assert!((flat3 - flat).abs() < 1e-9 * flat, "volume {flat3} vs {flat}");

    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.create3d", json!({"name": "Arc3"}));
    let arc =
        run(&mut s, "sketch.arc3d", json!({"start": [20, 0, 0], "through": [h, h, 0], "end": [0, 20, 0]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    loft(&mut s, ["Start", "End"], "Elbow3", json!({"centerline": {"sketch": "Arc3", "curves": [arc]}})).unwrap();
    let want = 250.0 * PI * PI;
    let built = volume(&s, "Elbow3");
    assert!((built - want).abs() < 1e-3 * want, "volume {built} vs {want}");
}

/// A spline of a 3D sketch as the centerline is refused as it was, for the corners between the
/// lines of its display points. The loft takes lines and arcs only, and the exact spline reached
/// it as a spline, which it refused with another message.
#[test]
fn a_loft_along_a_3d_spline_centerline_is_refused_for_its_corners_as_before() {
    let mut s = setup();
    let points: Vec<[f64; 3]> = (0..=8).map(|i| f64::from(i) * PI / 16.0).map(|a| [20.0 * a.det_cos(), 20.0 * a.det_sin(), 0.0]).collect();
    run(&mut s, "sketch.create3d", json!({"name": "Spline3"}));
    let spline = run(&mut s, "sketch.spline3d", json!({"points": points}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let e = loft(&mut s, ["Start", "End"], "Elbow", json!({"centerline": {"sketch": "Spline3", "curves": [spline]}})).unwrap_err();
    assert!(e.contains("a centerline with a corner"), "{e}");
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
