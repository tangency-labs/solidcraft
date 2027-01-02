//! `sketch.helix`: helices wound on cylinder and cone faces, checked against closed-form values.
//! The primitives stand on XY about Z; the kernel may give their axis either way along Z, so the
//! checks read the start and end as a pair where the axis's sense would swap them.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The points of the helix the reply names, `n` steps along its exact curve.
fn helix_points(s: &Session, reply: &Value, n: usize) -> Vec<Vec3> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    let wires = reply["wires"].as_array().unwrap();
    assert_eq!(wires.len(), 1, "{reply}");
    let w = &sk.wires[sk.wire_index(wires[0].as_str().unwrap()).unwrap()];
    assert_eq!(w.exact.len(), 1, "one exact helix");
    let piece = &w.exact[0];
    let e = solidcraft_kernel::record_curve(&piece.curve).unwrap();
    let [a, b] = piece.interval;
    (0..=n).map(|k| e.point(a + (b - a) * k as f64 / n as f64).unwrap()).collect()
}

fn point(v: &Value) -> Vec3 {
    Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap())
}

/// A cylinder of radius 10 from z = 0 to 40, and a sketch to draw the helix in.
fn bar(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
}

#[test]
fn turns_over_a_cylinder_face_give_its_height_over_the_turns() {
    let mut s = crate::session();
    bar(&mut s);
    let r = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": 4}));
    // 4 whole turns from 0 deg back to 0 deg over the 40 mm face: pitch 10.
    assert!((r["turns"].as_f64().unwrap() - 4.0).abs() < 1e-12, "{r}");
    assert!((r["pitch"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{r}");
    assert!((r["height"].as_f64().unwrap() - 40.0).abs() < 1e-9, "{r}");
    let (a, b) = (point(&r["start"]), point(&r["end"]));
    let (lo, hi) = if a.z < b.z { (a, b) } else { (b, a) };
    assert!(lo.dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-9 && hi.dist(Vec3::new(10.0, 0.0, 40.0)) < 1e-9, "{r}");
    let pts = helix_points(&s, &r, 400);
    assert!(pts.first().unwrap().dist(a) < 1e-6 && pts.last().unwrap().dist(b) < 1e-6);
    // The kernel's B-spline is within a millionth of the helix's largest size of the true helix
    // (`solidcore_ops::curve::helix`): max(40, 10) * 1e-6 = 4e-5 here.
    let tol = 40.0 * 1e-6;
    for p in &pts {
        assert!((p.x.det_hypot(p.y) - 10.0).abs() < tol, "{p:?}");
        assert!(p.z > -tol && p.z < 40.0 + tol, "{p:?}");
    }
}

#[test]
fn pitch_between_two_points_passes_through_both() {
    let mut s = crate::session();
    bar(&mut s);
    // From (0, 10, 5) to (0, -10, 25): half a turn and whole turns over 20 mm. 20 / 6 = 3.33
    // turns, and the nearest that ends half a turn round is 3.5: the pitch becomes 20 / 3.5.
    let r = run(
        &mut s,
        "sketch.helix",
        json!({"face": [10, 0, 20], "input": "pitch", "pitch": 6, "start": {"point": [0, 10, 5]}, "end": {"point": [0, -10, 25]}}),
    );
    assert!((r["turns"].as_f64().unwrap() - 3.5).abs() < 1e-9, "{r}");
    assert!((r["pitch"].as_f64().unwrap() - 20.0 / 3.5).abs() < 1e-9, "{r}");
    let pts = helix_points(&s, &r, 200);
    assert!(pts.first().unwrap().dist(Vec3::new(0.0, 10.0, 5.0)) < 1e-6, "{:?}", pts.first());
    assert!(pts.last().unwrap().dist(Vec3::new(0.0, -10.0, 25.0)) < 1e-6, "{:?}", pts.last());
}

#[test]
fn turns_and_pitch_set_the_height_and_need_an_end_angle() {
    let mut s = crate::session();
    bar(&mut s);
    let r = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "input": "turns_and_pitch", "turns": 2, "pitch": 7, "end": {"angle": 90}}));
    // A quarter turn about the axis from 0 deg to 90 deg one way or the other: 2.25 or 1.75 turns
    // (the axis's sense decides which), the nearest to 2 that end there.
    let turns = r["turns"].as_f64().unwrap();
    assert!((turns - 2.25).abs() < 1e-9 || (turns - 1.75).abs() < 1e-9, "{r}");
    assert!((r["height"].as_f64().unwrap() - turns * 7.0).abs() < 1e-9, "{r}");
    let e =
        s.execute("sketch.helix", &json!({"face": [10, 0, 20], "input": "turns_and_pitch", "turns": 2, "pitch": 7, "end": {"point": [10, 0, 30]}}));
    assert!(e.unwrap_err().to_string().contains("turns and pitch fix"));
}

#[test]
fn a_cone_face_gives_a_helix_whose_radius_follows_the_cone() {
    let mut s = crate::session();
    // A frustum from radius 15 at z = 0 to 5 at z = 20: the radius at height z is 15 - z / 2.
    run(&mut s, "solid.cone", json!({"radius": 15, "top_radius": 5, "height": 20, "body_name": "Cone"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let r = run(&mut s, "sketch.helix", json!({"face": [10, 0, 10], "turns": 3}));
    assert!((r["height"].as_f64().unwrap() - 20.0).abs() < 1e-6, "{r}");
    for p in helix_points(&s, &r, 300) {
        assert!((p.x.det_hypot(p.y) - (15.0 - p.z / 2.0)).abs() < 1e-4, "{p:?}");
    }
}

#[test]
fn the_direction_turns_the_helix_the_other_way() {
    let mut s = crate::session();
    bar(&mut s);
    let cw = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": 2}));
    let ccw = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": 2, "direction": "counterclockwise"}));
    // Both start at (10, 0, z0) and climb the same way; a little way along they are mirror
    // images in y.
    let (a, b) = (helix_points(&s, &cw, 100)[3], helix_points(&s, &ccw, 100)[3]);
    assert!((a.x - b.x).abs() < 1e-6 && (a.y + b.y).abs() < 1e-6 && (a.z - b.z).abs() < 1e-6, "{a:?} {b:?}");
    // Clockwise is right-handed: climbing +z from (10, 0, z0) it goes to +y first (anticlockwise
    // seen from above), and counter-clockwise to -y. Where the axis's sense makes the helix run
    // down, a right-handed one goes to -y first. 3 steps of 100 over 2 turns are 21.6 deg round.
    let climb = (a.z - point(&cw["start"]).z).signum();
    let y = 10.0 * 21.6_f64.to_radians().det_sin_cos().0;
    assert!((a.y * climb - y).abs() < 1e-2, "clockwise is right-handed: {a:?}, climb {climb}");
    assert!((b.y * climb + y).abs() < 1e-2, "counter-clockwise is left-handed: {b:?}, climb {climb}");
}

#[test]
fn editing_a_helix_keeps_its_link_and_changes_its_turns() {
    let mut s = crate::session();
    bar(&mut s);
    let r = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": 4}));
    let link = r["link"].as_str().unwrap().to_string();
    let e = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": 8, "link": link}));
    assert_eq!(e["link"], r["link"], "{e}");
    assert_eq!(e["wires"], r["wires"], "{e}");
    assert!((e["pitch"].as_f64().unwrap() - 5.0).abs() < 1e-9, "{e}");
    // An undo takes the edit back: 4 turns again.
    run(&mut s, "edit.undo", json!({}));
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    let solidcraft_sketch::LinkSource::Helix { helix, .. } = &sk.link(&link).unwrap().source else { panic!("a helix link") };
    assert_eq!(helix.turns, 4.0);
}

#[test]
fn hostile_helix_parameters_are_refused() {
    let mut s = crate::session();
    bar(&mut s);
    for p in [
        json!({"face": [3, 0, 40], "turns": 2}),
        json!({"face": [10, 0, 20], "turns": 0}),
        json!({"face": [10, 0, 20], "turns": -1}),
        json!({"face": [10, 0, 20], "turns": 1000}),
        json!({"face": [10, 0, 20], "input": "pitch"}),
        json!({"face": [10, 0, 20], "input": "pitch", "pitch": 0}),
        json!({"face": [10, 0, 20], "input": "spiral", "turns": 2}),
        json!({"face": [10, 0, 20], "turns": 2, "start": {"angle": 0, "point": [10, 0, 0]}}),
        json!({"face": [10, 0, 20], "turns": 2, "start": {"point": [0, 0, 5]}}),
        json!({"face": [10, 0, 20], "turns": 2, "direction": "up"}),
        json!({"turns": 2}),
        // An angle past what a design file holds (1e9 either way) was saved in the link, and the
        // design then did not open again: "damaged design: the number 10000000000 is out of range".
        json!({"face": [10, 0, 20], "turns": 2, "end": {"angle": 1e10}}),
        json!({"face": [10, 0, 20], "turns": 2, "start": {"angle": -1e10}}),
        json!({"face": [10, 0, 20], "turns": 2, "end": {"angle": 1e300}}),
    ] {
        let saved = s.doc.to_json();
        assert!(s.execute("sketch.helix", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), saved, "{p}: a refused helix changed the design");
    }
}

/// Plane Along Path places its plane by arc length, which the kernel must know to the model's
/// tolerance, 1e-5: a helix of 10 turns was refused, its length bracket stuck near 1e-4 at the
/// kernel's piece cap. Halfway along the 10 turns rising 40 it is at (10, 0, 20), after 5 whole
/// turns, facing along the helix's tangent there, `(0, ±2π 10, 4)` per turn.
#[test]
fn a_plane_along_a_helix_of_many_turns_is_placed_halfway_along_it() {
    let mut s = crate::session();
    bar(&mut s);
    let r = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": 10}));
    let wire = r["wires"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Path", "curve": wire}, "t": 0.5, "name": "Half"}));
    let p = crate::view::construction_planes(&s).into_iter().find(|p| p.1 == "Half").map(|p| p.2).unwrap();
    let n = p.normal();
    assert!((p.origin - Vec3::new(10.0, 0.0, 20.0)).len() < 1e-3, "{p:?}");
    let rise = 4.0 / (2.0 * std::f64::consts::PI * 10.0).det_hypot(4.0);
    assert!(n.x.abs() < 1e-3 && (n.z.abs() - rise).abs() < 1e-3, "{p:?}");
}

/// The same at other points of 10 turns, its ends included, and on 124 turns (one point: the
/// length's proof takes seconds there). The helix climbs evenly, so a fraction `t` of its length
/// is `t` of its turns and of its rise; clockwise looking along its climb is right-handed about it.
#[test]
fn a_plane_anywhere_along_a_long_helix_stands_square_to_it() {
    let tau = 2.0 * std::f64::consts::PI;
    for (turns, ts) in [(10.0, &[0.0, 0.13, 0.5, 0.77, 1.0][..]), (124.0, &[0.13])] {
        let mut s = crate::session();
        bar(&mut s);
        let r = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": turns}));
        let (from, to) = (point(&r["start"]), point(&r["end"]));
        let up = (to.z - from.z).signum();
        let wire = r["wires"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        for (k, &t) in ts.iter().enumerate() {
            let name = format!("At{k}");
            run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Path", "curve": wire}, "t": t, "name": name}));
            let p = crate::view::construction_planes(&s).into_iter().find(|p| p.1 == name).map(|p| p.2).unwrap();
            let (sin, cos) = (tau * turns * t).det_sin_cos();
            let at = Vec3::new(10.0 * cos, 10.0 * sin * up, from.z + 40.0 * t * up);
            assert!((p.origin - at).len() < 1e-3, "{turns} turns, t {t}: {p:?}, not {at:?}");
            let along = Vec3::new(-10.0 * sin, 10.0 * cos * up, 40.0 * up / (tau * turns));
            let square = p.normal().dot(along).abs() / along.len();
            assert!((square - 1.0).abs() < 1e-6, "{turns} turns, t {t}: {p:?}");
        }
    }
}

/// A lead screw (#46230): 700 mm at a 5 mm pitch is 140 turns, by the pitch or by the turns.
#[test]
fn a_long_lead_screw_winds_its_whole_length() {
    for p in [json!({"face": [8, 0, 350], "input": "pitch", "pitch": 5}), json!({"face": [8, 0, 350], "turns": 140})] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 700, "name": "Screw"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        let r = run(&mut s, "sketch.helix", p);
        for (key, want) in [("turns", 140.0), ("pitch", 5.0), ("height", 700.0)] {
            assert!((r[key].as_f64().unwrap() - want).abs() < 1e-9, "{key}: {r}");
        }
        // Within a millionth of the helix's largest size, 700 mm.
        for (k, p) in helix_points(&s, &r, 3001).iter().enumerate() {
            assert!((p.x.det_hypot(p.y) - 8.0).abs() < 7e-4, "{k}: {p:?}");
        }
        let past = json!({"face": [8, 0, 350], "turns": 251});
        let e = s.execute("sketch.helix", &past).unwrap_err().to_string();
        assert!(e.contains("at most 250"), "{e}");
    }
}

/// The helix follows its face: the bar made wider and taller winds the same 4 turns on the new
/// face, radius 12 and 60 mm high.
#[test]
fn a_helix_follows_its_face_when_the_body_changes() {
    let mut s = crate::session();
    bar(&mut s);
    let r = run(&mut s, "sketch.helix", json!({"face": [10, 0, 20], "turns": 4}));
    let sketch = s.active_sketch;
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"radius": "12", "height": "60"}}));
    s.active_sketch = sketch;
    let pts = helix_points(&s, &r, 400);
    let tol = 60.0 * 1e-6;
    for (k, p) in pts.iter().enumerate() {
        assert!((p.x.det_hypot(p.y) - 12.0).abs() < tol, "{k}: {p:?}");
    }
    let (a, b) = (pts[0], pts[400]);
    let (lo, hi) = if a.z < b.z { (a, b) } else { (b, a) };
    assert!(lo.dist(Vec3::new(12.0, 0.0, 0.0)) < 1e-6 && hi.dist(Vec3::new(12.0, 0.0, 60.0)) < 1e-6, "{lo:?} {hi:?}");
    // Each turn brings it back to the x axis, a quarter of the height further on.
    let up = (b.z - a.z).signum();
    for turn in 1..4 {
        let want = Vec3::new(12.0, 0.0, a.z + 15.0 * f64::from(turn) * up);
        assert!(pts.iter().any(|p| p.dist(want) < 0.5), "turn {turn}");
    }
}
