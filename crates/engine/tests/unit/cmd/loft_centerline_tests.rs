//! A centerline through solid.loft (#20229): circles lofted along an arc make that part of a
//! torus, checked against its closed-form volume; the centerline is saved with the feature; and
//! what a centerline cannot be, or cannot yet be combined with, is refused. surface.loft takes a
//! centerline too (#7754): the walls of the same loft, checked against the torus's area.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use serde_json::{Value, json};
use solidcraft_doc::{FeatureKind, SweepRail};
use solidcraft_geom::Vec3Geom;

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

/// The solid loft follows a spline of a 3D sketch itself, not the lines between its display points,
/// whose corners it refuses (#43383). The spline meets both circles of radius 2 square to them, so
/// the volume is their area times its length, 35.52428264 (as in `a_surface_loft_follows_a_3d_spline`),
/// by Pappus. Picked as the only guide rail it runs through the circles' middles and does the same.
/// The design builds the same loft when it is opened again.
#[test]
fn a_loft_follows_a_3d_spline() {
    let mut s = setup();
    for (name, origin, x_dir, y_dir) in [("Low", [0, 0, 0], [1, 0, 0], [0, 1, 0]), ("High", [20, 5, 20], [0, 1, 0], [0, 0, 1])] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": y_dir}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create3d", json!({"name": "Space"}));
    let spline = run(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 0], [0, 0, 10], [10, 5, 20], [20, 5, 20]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let line = json!({"sketch": "Space", "curves": [spline]});
    let want = 4.0 * PI * 35.52428264;
    for (body, along) in [("Duct", json!({"centerline": line})), ("Railed", json!({"rails": [line]}))] {
        loft(&mut s, ["Low", "High"], body, along).unwrap();
        let built = volume(&s, body);
        assert!((built - want).abs() < 1e-3 * want, "{body}: volume {built} vs {want}");
    }
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&reopened, "Duct") - volume(&s, "Duct")).abs() < 1e-9 * want);
}

/// A straight spline of a 3D sketch was built before the loft followed splines, as the line through
/// its points, and still is: the same solid, with the same faces, as along a 3D line.
#[test]
fn a_loft_along_a_straight_3d_spline_is_the_loft_along_the_line() {
    let mut s = setup();
    run(&mut s, "sketch.create3d", json!({"name": "Space"}));
    let line = run(&mut s, "sketch.line3d", json!({"points": [[20, 0, 0], [0, 20, 0]]}))["curves"][0].clone();
    let spline = run(&mut s, "sketch.spline3d", json!({"points": [[20, 0, 0], [15, 5, 0], [0, 20, 0]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let mut built = |body: &str, curve: Value| {
        loft(&mut s, ["Start", "End"], body, json!({"centerline": {"sketch": "Space", "curves": [curve]}})).unwrap();
        (volume(&s, body), s.world_state().unwrap().body(body).unwrap().body.face_count())
    };
    let ((v, faces), (straight, straight_faces)) = (built("Line", line), built("Spline", spline));
    assert!((straight - v).abs() < 1e-9 * v, "volume {straight} vs {v}");
    assert_eq!(straight_faces, faces);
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

/// The volume of the circle of radius `radius` lofted along the spline through `points`, valid, or
/// why the loft is refused.
fn along_a_spline(points: Value, radius: f64) -> Result<f64, String> {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let curve = run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    for (name, t) in [("Start", 0.0), ("End", 1.0)] {
        let plane = format!("{name}Plane");
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Path", "curve": curve}, "t": t, "name": plane}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    loft(&mut s, ["Start", "End"], "Snake", json!({"centerline": {"sketch": "Path", "curves": [curve]}}))?;
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body("Snake").unwrap().body);
    assert!(check.ok(), "{check:?}");
    Ok(volume(&s, "Snake"))
}

/// A spline through eight points that bends the other way five times, sharply: the tube's volume
/// is still its circle times the spline's length. The length, 287.175277837, is Simpson's rule
/// with 400 steps a piece over the natural cubic through the points (chord-length parameters),
/// computed outside the kernel; the circle's radius is 0.3 of the sharpest bend's.
#[test]
fn circles_loft_along_a_spline_with_five_sharp_turns_back() {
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
    let radius = 0.5922;
    let want = PI * radius * radius * 287.175_277_837;
    let got = along_a_spline(points, radius).unwrap();
    assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
}

/// Hairpins of radius 0.0067 and 0.0079 mm in splines of 110 and 50 mm, far shorter than the
/// loft's even steps: a tube that fits in them turns round with the spline, and its volume is the
/// circle times the length (as above, with 20000 steps a piece). One too thick for them would cross
/// itself there and is refused; it used to come out partly inside out (10.757 mm³ and 42 mm³).
#[test]
fn circles_lofted_round_a_hairpin_turn_with_it() {
    for (points, thick, length) in [
        (json!([[0, 0], [34.8661, 3.3404], [0, 2.2175], [37.7619, 5.4543]]), 0.3, 110.194_703_096),
        (json!([[2.6716, 0], [26.481, 1.0182], [0.5225, 1.5043]]), 2.5, 49.836_707_163),
    ] {
        let want = PI * 0.005 * 0.005 * length;
        let got = along_a_spline(points.clone(), 0.005).unwrap();
        assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
        let refused = along_a_spline(points, thick).unwrap_err();
        assert!(refused.contains("SMLib's check refuses the result"), "{refused}");
    }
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

fn area(s: &Session, body: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap().area
}

fn surface_loft(s: &mut Session, sections: [&str; 2], body: &str, extra: Value) -> Result<Value, String> {
    let mut p = json!({"sections": [{"sketch": sections[0]}, {"sketch": sections[1]}], "body_name": body});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("surface.loft", &p).map_err(|e| e.to_string())
}

/// A surface loft along the quarter circle of radius 20 between the circles of radius 5: the
/// walls of a quarter torus, without ends. By Pappus their area is the circle's length times the
/// length of the path its middle runs, `2 pi 5 * (pi 20 / 2) = 100 pi^2` (to the accuracy of the
/// loft's fitted circles): no end faces, which would add `2 * 25 pi`. The centerline is saved with the feature and
/// builds the same walls when the design is opened again.
#[test]
fn a_surface_loft_along_a_quarter_circle_makes_the_walls_of_a_quarter_torus() {
    let mut s = setup();
    surface_loft(&mut s, ["Start", "End"], "Duct", json!({"centerline": {"sketch": "Path", "curves": ["quarter"]}, "name": "Bent"})).unwrap();
    let want = 100.0 * PI * PI;
    let built = area(&s, "Duct");
    assert!((built - want).abs() < 1e-3 * want, "area {built} vs {want}");
    let path = s.doc.find_feature("Path").unwrap().id;
    match &s.doc.find_feature("Bent").unwrap().kind {
        FeatureKind::SurfaceLoft { centerline, rails, .. } => {
            assert_eq!(centerline, &Some(SweepRail { sketch: solidcraft_doc::SketchId(path), curves: vec!["quarter".into()] }));
            assert!(rails.is_empty());
        }
        k => panic!("{k:?}"),
    }
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((area(&reopened, "Duct") - built).abs() < 1e-9 * want);
}

/// `Start` and `Far` on one plane: along the half circle between their middles the surface loft is
/// the walls of half the torus, `2 pi 5 * pi 20 = 200 pi^2`.
#[test]
fn a_surface_loft_between_sections_on_one_plane_follows_a_half_circle() {
    let mut s = setup();
    surface_loft(&mut s, ["Start", "Far"], "Bend", json!({"centerline": {"sketch": "Path", "curves": ["quarter", "rest"]}})).unwrap();
    let want = 200.0 * PI * PI;
    let built = area(&s, "Bend");
    assert!((built - want).abs() < 1e-3 * want, "area {built} vs {want}");
}

/// Fractions 0 and 1 are the same seam of each circle. Pinning them across
/// the bend gives the walls of the same quarter torus.
#[test]
fn a_surface_loft_can_connect_the_seams_along_a_centerline() {
    let mut s = setup();
    let line = json!({"sketch": "Path", "curves": ["quarter"]});
    let joined = json!({"centerline": line, "connectors": [[{"curve": "c", "at": 0}, {"curve": "c", "at": 1}]]});
    surface_loft(&mut s, ["Start", "End"], "Duct", joined).unwrap();
    let want = 100.0 * PI * PI;
    let built = area(&s, "Duct");
    assert!((built - want).abs() < 1e-3 * want, "area {built} vs {want}");
}

/// What a surface loft's centerline cannot yet be combined with is refused, saying so, and the
/// design stays as it was: guide rails, an end above g0, and a non-default end control.
#[test]
fn a_surface_loft_centerline_with_what_it_cannot_take_is_refused() {
    let mut s = setup();
    let before = s.doc.features.len();
    let line = json!({"sketch": "Path", "curves": ["quarter"]});
    let said = |s: &mut Session, extra: Value| surface_loft(s, ["Start", "End"], "Bad", extra.clone()).expect_err(&extra.to_string());
    let railed = said(&mut s, json!({"centerline": line, "rails": [{"sketch": "Side", "curves": ["rail"]}]}));
    assert!(railed.contains("both a centerline and guide rails"), "{railed}");
    let smooth = said(&mut s, json!({"centerline": line, "continuity": ["g1", "g0"]}));
    assert!(smooth.contains("whose ends are above g0"), "{smooth}");
    let leaving = said(&mut s, json!({"centerline": line, "leave": [{"strength": 1.5}, null]}));
    assert!(leaving.contains("no end angle or strength"), "{leaving}");
    assert_eq!(s.doc.features.len(), before);
}

/// Along the half circle through three circles, 200 pi^2 of walls: keeping the part between two of
/// the sections (#36116) is refused, saying so, never built whole or without the centerline. The
/// first and the last section name the whole loft, which builds.
#[test]
fn a_surface_loft_along_a_centerline_is_not_kept_between_two_sections() {
    let mut s = setup();
    let before = s.doc.features.len();
    let loft = |keep: [usize; 2]| {
        json!({"sections": [{"sketch": "Start"}, {"sketch": "End"}, {"sketch": "Far"}], "body_name": "Bend",
            "centerline": {"sketch": "Path", "curves": ["quarter", "rest"]}, "keep_between": keep})
    };
    for keep in [[0, 1], [1, 2]] {
        let said = s.execute("surface.loft", &loft(keep)).expect_err("refused").to_string();
        assert!(said.contains("between two sections of a surface loft along a centerline"), "{said}");
    }
    assert_eq!(s.doc.features.len(), before);
    run(&mut s, "surface.loft", loft([0, 2]));
    let want = 200.0 * PI * PI;
    let built = area(&s, "Bend");
    assert!((built - want).abs() < 1e-3 * want, "area {built} vs {want}");
}

/// A connector in a saved design must still shape a loft with a centerline. A lost
/// reference is refused on reopen rather than silently reverting to automatic matching.
#[test]
fn a_saved_surface_loft_along_a_centerline_resolves_its_connector_on_reopen() {
    fn add_centerline(v: &mut Value, line: &Value) -> usize {
        match v {
            Value::Object(o) => {
                let here = usize::from(o.contains_key("connectors"));
                if here == 1 {
                    o.insert("centerline".into(), line.clone());
                }
                here + o.values_mut().map(|v| add_centerline(v, line)).sum::<usize>()
            }
            Value::Array(a) => a.iter_mut().map(|v| add_centerline(v, line)).sum(),
            _ => 0,
        }
    }
    let mut s = setup();
    surface_loft(&mut s, ["Start", "End"], "Duct", json!({"connectors": [[{"curve": "c", "at": 0.25}, {"curve": "c", "at": 0.25}]]})).unwrap();
    let path = s.doc.find_feature("Path").unwrap().id;
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(add_centerline(&mut saved, &json!({"sketch": path, "curves": ["quarter"]})), 1);
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let want = 100.0 * PI * PI;
    assert!((area(&reopened, "Duct") - want).abs() < 1e-3 * want);
    let mut broken = (*reopened.doc).clone();
    let FeatureKind::SurfaceLoft { connectors, .. } = &mut broken.features.last_mut().unwrap().kind else { panic!("surface loft") };
    assert_eq!(connectors.len(), 1);
    connectors[0].points[1].curve = "gone".into();
    let failed = crate::session_new(solidcraft_doc::Document::from_json(&broken.to_json()).unwrap());
    assert!(failed.world_state().unwrap().body("Duct").is_none());
    let errors: Vec<_> = failed.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(errors.iter().any(|e| e.contains("connector 1") && e.contains("section 2") && e.contains("gone")), "{errors:?}");
}

/// The same for a loft between two open lines in 3D sketches, which take a connector too (#34055).
#[test]
fn a_saved_surface_loft_of_3d_lines_with_a_centerline_and_a_connector_is_not_built_without_the_connector() {
    fn add_centerline(v: &mut Value, line: &Value) -> usize {
        match v {
            Value::Object(o) if o.contains_key("connectors") => {
                o.insert("centerline".into(), line.clone());
                1
            }
            Value::Object(o) => o.values_mut().map(|v| add_centerline(v, line)).sum(),
            Value::Array(a) => a.iter_mut().map(|v| add_centerline(v, line)).sum(),
            _ => 0,
        }
    }
    let mut s = setup();
    let mut lines = vec![];
    for (name, x) in [("Low", 0), ("High", 10)] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        lines.push(run(&mut s, "sketch.line3d", json!({"points": [[x, 0, 0], [x, 5, 3]]}))["curves"][0].clone());
        run(&mut s, "sketch.finish", json!({}));
    }
    let (low, high) = (&lines[0], &lines[1]);
    let sections = json!([{"sketch": "Low", "curves": [low]}, {"sketch": "High", "curves": [high]}]);
    let connectors = json!([[{"curve": low, "at": 0.5}, {"curve": high, "at": 0.5}]]);
    run(&mut s, "surface.loft", json!({"sections": sections, "connectors": connectors, "body_name": "Duct"}));
    assert!(s.world_state().unwrap().body("Duct").is_some(), "built with the connector alone");
    let path = s.doc.find_feature("Path").unwrap().id;
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(add_centerline(&mut saved, &json!({"sketch": path, "curves": ["quarter"]})), 1);
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert!(reopened.world_state().unwrap().body("Duct").is_none(), "nothing is built in its place");
    let said: Vec<&str> = reopened.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    let said = said.join("; ");
    assert!(said.contains("centerline on a surface loft through 3D sketch curves"), "{said}");
}

/// The quarter circle drawn instead as a 3D arc in a 3D sketch (`Space`), through the same three
/// points: the surface loft follows the arc itself, as it follows the planar `quarter`, so its
/// walls are the same quarter torus walls, `100 pi^2`, and agree with the planar centerline's to
/// 1e-9 (a polyline through the arc's display points would be shorter, its walls off by more).
#[test]
fn a_surface_loft_follows_a_3d_sketch_arc_as_the_arc() {
    let mut s = setup();
    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.create3d", json!({"name": "Space"}));
    let arc =
        run(&mut s, "sketch.arc3d", json!({"start": [20, 0, 0], "through": [h, h, 0], "end": [0, 20, 0]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    surface_loft(&mut s, ["Start", "End"], "Planar", json!({"centerline": {"sketch": "Path", "curves": ["quarter"]}})).unwrap();
    surface_loft(&mut s, ["Start", "End"], "Spatial", json!({"centerline": {"sketch": "Space", "curves": [arc]}})).unwrap();
    let want = 100.0 * PI * PI;
    let (planar, spatial) = (area(&s, "Planar"), area(&s, "Spatial"));
    assert!((spatial - want).abs() < 1e-3 * want, "area {spatial} vs {want}");
    assert!((spatial - planar).abs() < 1e-9 * want, "3D arc {spatial} vs planar arc {planar}");
}

/// The surface loft between equal circles along a planar fit-point spline square to both: the
/// circle's length `2 pi` times the spline's (Pappus; the circles stay square to the spline,
/// whose radius of curvature is above theirs).
#[test]
fn a_surface_loft_follows_a_planar_spline() {
    let mut s = fit_point_centerline(1.0);
    let of_the_solid = |f: &solidcraft_doc::Feature| match &f.kind {
        FeatureKind::Loft { centerline: Some(line), .. } => Some(line.curves.clone()),
        _ => None,
    };
    let curves = s.doc.features.iter().find_map(of_the_solid).unwrap();
    surface_loft(&mut s, ["Start", "End"], "Duct", json!({"centerline": {"sketch": "Path", "curves": curves}})).unwrap();
    let want = 2.0 * PI * fit_point_centerline_length();
    let built = area(&s, "Duct");
    assert!((built - want).abs() < 1e-3 * want, "area {built} vs {want}");
}

/// A 3D spline leaves one circle of radius 2 along z and meets the other along x, 5 to the side:
/// the surface loft follows the spline itself, so its walls are `2 pi 2` times the spline's
/// length (Pappus; its radius of curvature is above 6). The length is Simpson's rule on the
/// spline's cubics. Then one whose curvature falls to zero on the way and rises again, which used
/// to stop the loft, through circles it is not square to.
#[test]
fn a_surface_loft_follows_a_3d_spline() {
    let mut s = setup();
    for (name, origin, x_dir, y_dir) in [("Low", [0, 0, 0], [1, 0, 0], [0, 1, 0]), ("High", [20, 5, 20], [0, 1, 0], [0, 0, 1])] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": y_dir}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let points = [[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 5.0, 20.0], [20.0, 5.0, 20.0]];
    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.create3d", json!({"name": "Space"}));
    let mut spline = |points: Value| run(&mut s, "sketch.spline3d", json!({"points": points}))["curves"][0].as_str().unwrap().to_string();
    let square = spline(json!(points));
    let bent_back = spline(json!([[20, 0, 0], [h, h, 0.5], [0, 20, 0]]));
    run(&mut s, "sketch.finish", json!({}));
    let fit = points.map(|[x, y, z]| solidcraft_kernel::api::record::Vec3::new(x, y, z));
    let n = 1000;
    let length: f64 = solidcraft_geom::catmull_rom::beziers(&fit)
        .unwrap()
        .iter()
        .map(|c| {
            let speed = |i: usize| {
                let (t, r) = (i as f64 / n as f64, 1.0 - i as f64 / n as f64);
                let v = (c[1] - c[0]) * (3.0 * r * r) + (c[2] - c[1]) * (6.0 * r * t) + (c[3] - c[2]) * (3.0 * t * t);
                v.dot(v).sqrt()
            };
            let inner: f64 = (1..n).map(|i| speed(i) * if i % 2 == 0 { 2.0 } else { 4.0 }).sum();
            (speed(0) + inner + speed(n)) / (3.0 * n as f64)
        })
        .sum();
    assert!((length - 35.52428264).abs() < 1e-7, "{length}");
    surface_loft(&mut s, ["Low", "High"], "Duct", json!({"centerline": {"sketch": "Space", "curves": [square]}})).unwrap();
    let want = 4.0 * PI * length;
    let built = area(&s, "Duct");
    assert!((built - want).abs() < 1e-3 * want, "area {built} vs {want}");
    surface_loft(&mut s, ["Start", "End"], "Back", json!({"centerline": {"sketch": "Space", "curves": [bent_back]}})).unwrap();
}

/// `loft-hairpins-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: a tube of radius
/// 0.038592 mm lofted along five straights of 66.217 mm joined by four half circles of radius
/// 0.12864 mm. It fits in the bends, so its volume is its section times the centerline's length,
/// 1.5567 mm3. That release turned it inside out at each bend and made 0.30982 mm3. Opened now, the
/// user is told that the loft came out differently and the saved body is kept; Undo shows the loft
/// as it is made now.
#[test]
fn a_loft_along_hairpins_saved_by_0_70_0_says_it_came_out_differently_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-hairpins-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    let only = |s: &Session| {
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let [name] = names.as_slice() else { panic!("one body: {names:?}") };
        volume(s, name)
    };
    let kept = only(&opened);
    assert!((kept - 0.30982).abs() < 1e-4, "as 0.70.0 made it: {kept}");
    opened.execute("edit.undo", &json!({})).unwrap();
    let want = PI * 0.038592 * 0.038592 * (5.0 * 66.217 + 4.0 * PI * 0.12864);
    let made = only(&opened);
    assert!((made - want).abs() < 1e-4 * want, "{made} vs {want}");
}

fn duct() -> Session {
    let mut s = crate::session();
    for (name, origin, x, w, h) in [("A", [20, 0, 0], [1, 0, 0], 4, 2), ("B", [0, 20, 0], [0, 1, 0], 3, 3)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x, "y_dir": [0,0,1]}}));
        run(&mut s, "sketch.line", json!({"points":[[-w,-h],[w,-h],[w,h],[-w,h],[-w,-h]],"ids":["a","b","c","d"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.create", json!({"name":"Path","plane":"XY"}));
    run(&mut s, "sketch.arc.three_point", json!({"start":[20,0],"end":[0,20],"through":[h,h],"id":"arc"}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn duct_params(command: &str) -> Value {
    let mut p = json!({"name":"Turn","body_name":"Duct","sections":[{"sketch":"A"},{"sketch":"B"}],
        "centerline":{"sketch":"Path","curves":["arc"]},"connectors":[[{"curve":"a","at":0},{"curve":"b","at":0}]]});
    if command == "solid.loft" {
        p["operation"] = json!("new");
    }
    p
}

#[test]
fn the_duct_preview_build_and_reopened_feature_agree_on_the_turned_corner() {
    for command in ["solid.loft", "surface.loft"] {
        let mut s = duct();
        let p = duct_params(command);
        let before = s.doc.to_json();
        let handles = format!("{command}.handles");
        let preview = run(&mut s, &handles, json!({"params":p,"at":{"section":0,"curve":"a","fraction":0}}));
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(preview["problems"], json!([]));
        assert_eq!(preview["proposed"]["points"][1]["at"], json!([0.0, 23.0, -3.0]));
        run(&mut s, command, p);
        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for session in [&mut s, &mut reopened] {
            let shown = run(session, &handles, json!({"feature":"Turn"}));
            assert_eq!(shown["connectors"], preview["connectors"]);
            let stored = shown["connectors"].as_array().unwrap().iter().find(|c| c["stored"] == 0).unwrap();
            assert_eq!(stored["points"][0]["at"], json!([16.0, 0.0, -2.0]));
            assert_eq!(stored["points"][1]["at"], json!([0.0, 23.0, -3.0]));
            let world = session.world_state().unwrap();
            let body = &world.body("Duct").unwrap().body;
            // The chosen corners interpolate in the turning frame, not along their chord.
            let r = 19.5 * std::f64::consts::FRAC_1_SQRT_2;
            assert!(!body.edges_within(solidcraft_kernel::api::record::Vec3::new(r, r, -2.5), 1e-4).unwrap().is_empty());
        }
        // Editing just the outlet pin on the reopened feature must rebuild the
        // skin, including its middle, while leaving the path and sketches alone.
        let mut edited = duct_params(command);
        edited.as_object_mut().unwrap().remove("name");
        edited["connectors"][0][1]["curve"] = json!("a");
        run(&mut reopened, "timeline.redefine", json!({"feature":"Turn","command":command,"params":edited}));
        let world = reopened.world_state().unwrap();
        let body = &world.body("Duct").unwrap().body;
        let edge_at = |radius: f64| {
            let r = radius * std::f64::consts::FRAC_1_SQRT_2;
            !body.edges_within(solidcraft_kernel::api::record::Vec3::new(r, r, -2.5), 1e-4).unwrap().is_empty()
        };
        assert!(edge_at(16.5));
        assert!(!edge_at(19.5));
    }
}

#[test]
fn invalid_centerline_connections_never_fall_back_to_an_automatic_duct() {
    for command in ["solid.loft", "surface.loft"] {
        let mut s = duct();
        let before = s.doc.to_json();
        for (extra, why) in [
            (json!({"connectors":[[{"curve":"a","at":0},{"curve":"missing","at":0}]]}), "missing"),
            (json!({"connectors":[[{"curve":"a","at":0},{"curve":"b","at":0},{"curve":"c","at":0}]]}), "one on each"),
            (json!({"connectors":[[{"curve":"a","at":0},{"curve":"b","at":0}],[{"curve":"a","at":0},{"curve":"c","at":0}]]}), "meet on section"),
            (json!({"leave":[{"angle":10},null]}), "end angle"),
        ] {
            let mut params = duct_params(command);
            params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let err = s.execute(command, &params).unwrap_err().to_string();
            assert!(err.contains(why), "{command}: {err}");
            assert_eq!(s.doc.to_json(), before);
        }
    }
}
