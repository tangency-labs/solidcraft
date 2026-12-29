//! Cams: a revolute joint drives a follower that rides the cam's profile. Expected values are
//! analytic: an eccentric circle of radius R whose centre is e from its axis puts a knife-edge
//! follower on a line h from the axis at e·cos θ + √(R² − (h − e·sin θ)²), a roller of radius r
//! where a knife on the circle of radius R + r would be, a flat face at e·cos θ + R; an
//! oscillating follower's roller sits where its arm's circle meets the circle of radius R + r.

use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_doc::joints::Coupling;
use solidcraft_doc::joints::Size;
use solidcraft_doc::joints::cam::{CamProfile, Follower};

/// The cam's eccentricity and radius (mm).
const E: f64 = 10.0;
const R: f64 = 30.0;

fn joint_id(s: &Session, name: &str) -> u64 {
    s.doc.assembly.joints.iter().find(|j| j.name == name).map(|j| j.id).unwrap_or(0)
}

/// A joint's value as `joint.list` gives it (degrees or mm).
fn shown(s: &mut Session, joint: &str) -> f64 {
    let l = run(s, "joint.list", json!({"quiet": true}));
    let j = l["joints"].as_array().into_iter().flatten().find(|j| j["name"] == joint).cloned().unwrap_or_default();
    j["values"][0]["value"].as_f64().unwrap_or(f64::NAN)
}

/// Where a knife edge on a line `h` from the axis stands on the circle of radius `r` about the
/// cam's centre turned by `deg`.
fn knife(deg: f64, h: f64, r: f64) -> f64 {
    let t = deg.to_radians();
    E * t.det_cos() + (r * r - (h - E * t.det_sin()).det_powi(2)).sqrt()
}

/// A grounded base, and a cam: a disc of radius `rc` (a parameter, 30 mm) about (10, 0), 5 mm thick,
/// drawn in sketch `CamSketch` of its own component, on a revolute joint `Cam` about Z through the
/// origin (the cam is its b side).
fn cam_on_base() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "rc", "expression": "30 mm"}));
    run(&mut s, "parameters.add", json!({"name": "th", "expression": "5 mm"}));
    part(&mut s, "Base", [-90.0, -90.0, -20.0]);
    let g = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Cam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CamSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [E, 0], "radius": R, "id": "c1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": "rc"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "th"}));
    pin(&mut s, "revolute", "Cam", "Base", "Cam", Vec3::ZERO, Vec3::Z);
    s
}

/// A tappet (a 20 mm bar, 4 wide) sliding along +X on the line y = `h`, its end at x = `tip`, on a
/// slider `Tappet`.
fn tappet(s: &mut Session, h: f64, tip: f64) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": "Tappet"}));
    run(s, "solid.box", json!({"length": 20, "width": 4, "height": 5, "corner": [tip, h - 2.0, 0]}));
    pin(s, "slider", "Tappet", "Base", "Tappet", Vec3::new(0.0, h, 2.5), Vec3::X);
}

fn close(got: f64, want: f64, tol: f64) -> bool {
    (got - want).abs() < tol
}

/// A knife-edge tappet on the eccentric circle, its line through the axis and 6 mm past it, rises
/// and falls as e·cos θ + √(R² − (h − e·sin θ)²); the tappet's body goes with it.
#[test]
fn a_knife_edge_tappet_rides_an_eccentric_circle() {
    for h in [0.0, 6.0] {
        let mut s = cam_on_base();
        let tip = knife(0.0, h, R);
        tappet(&mut s, h, tip);
        let r = run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
        assert_eq!((r["link"].clone(), r["reverse"].clone()), (json!(0), json!(false)), "{r}");
        assert!(close(r["follower_offset"].as_f64().unwrap_or(f64::NAN), h, 1e-9), "{r}");
        // It stays where it is, and its travel over a turn is the cam's.
        assert!(close(shown(&mut s, "Tappet"), 0.0, 1e-9), "{r}");
        let over_a_turn: Vec<f64> = (0..3600).map(|k| knife(f64::from(k) / 10.0, h, R)).collect();
        let rise = over_a_turn.iter().fold(f64::MIN, |a, b| a.max(*b)) - over_a_turn.iter().fold(f64::MAX, |a, b| a.min(*b));
        assert!(close(r["lift"]["rise"].as_f64().unwrap_or(f64::NAN), rise, 2e-3), "{r} vs {rise}");
        for deg in [30.0f64, 90.0, 135.0, 200.0, 300.0, -45.0, 400.0] {
            let d = run(&mut s, "joint.drive", json!({"joint": "Cam", "value": deg}));
            assert_eq!(d["conflicts"].as_array().map(Vec::len), Some(0), "{d}");
            let want = knife(deg, h, R) - tip;
            assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "h {h} θ {deg}: {} vs {want}", shown(&mut s, "Tappet"));
            let end = place(&s, "Tappet", Vec3::new(tip, h, 2.5));
            assert!(close(end.x, tip + want, 1e-3) && close(end.y, h, 1e-9), "{end:?}");
        }
    }
}

/// The follower's line is through its tip, wherever its slider's origin is across the line; a
/// guide of its own (grounded, the slider's b side) makes the tappet the slider's a side, and it
/// rides the same way.
#[test]
fn a_tappet_on_a_guide_of_its_own_rides_its_tip_s_line() {
    let h = 6.0;
    let tip = knife(0.0, h, R);
    let mut s = cam_on_base();
    part(&mut s, "Guide", [70.0, 20.0, 0.0]);
    let g = occ(&s, "Guide");
    run(&mut s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Tappet"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 4, "height": 5, "corner": [tip, h - 2.0, 0]}));
    // The slider's origins 9 mm across from the tappet's line, a the tappet, b the guide.
    pin(&mut s, "slider", "Tappet", "Tappet", "Guide", Vec3::new(0.0, h + 9.0, 2.5), Vec3::X);
    let r = run(
        &mut s,
        "joint.cam",
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "tip": {"occurrence": "Tappet", "point": [tip, h, 2.5]}}),
    );
    assert!(close(r["follower_offset"].as_f64().unwrap_or(f64::NAN), h, 1e-9), "{r}");
    for deg in [70.0f64, 160.0, 290.0] {
        run(&mut s, "joint.drive", json!({"joint": "Cam", "value": deg}));
        let end = place(&s, "Tappet", Vec3::new(tip, h, 2.5));
        assert!(close(end.x, knife(deg, h, R), 1e-3), "θ {deg}: {end:?} vs {}", knife(deg, h, R));
    }
}

/// A roller of radius 5 rides the circle of radius R + 5; a flat face e·cos θ + R, and when the
/// cam's radius parameter grows by 2 the flat face stands 2 further out at every angle.
#[test]
fn rollers_and_flat_faces_ride_their_offset_circles() {
    let mut s = cam_on_base();
    let tip = knife(0.0, 0.0, R + 5.0);
    tappet(&mut s, 0.0, tip);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": "5 mm"}));
    for deg in [60.0f64, 150.0, 250.0] {
        run(&mut s, "joint.drive", json!({"joint": "Cam", "value": deg}));
        let want = knife(deg, 0.0, R + 5.0) - tip;
        assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "roller θ {deg}: {} vs {want}", shown(&mut s, "Tappet"));
    }
    let mut s = cam_on_base();
    tappet(&mut s, 3.0, E + R);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "flat"}));
    for deg in [60.0f64, 150.0, 250.0] {
        run(&mut s, "joint.drive", json!({"joint": "Cam", "value": deg}));
        let want = E * deg.to_radians().det_cos() - E;
        assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "flat θ {deg}: {} vs {want}", shown(&mut s, "Tappet"));
    }
    // Editing the profile: the table is worked out again.
    run(&mut s, "parameters.change", json!({"name": "rc", "expression": "32 mm"}));
    let want = E * 250f64.to_radians().det_cos() - E + 2.0;
    assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "after the edit: {} vs {want}", shown(&mut s, "Tappet"));
}

/// The cam's top edge picked on its body gives the table its sketch gives, and follows the
/// design the same way.
#[test]
fn picked_edges_give_the_sketch_s_table() {
    let table = |profile: Value| {
        let mut s = cam_on_base();
        tappet(&mut s, 0.0, E + R);
        run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": profile}));
        s.doc.assembly.links.first().map(|l| (l.lift.clone(), l.offset)).unwrap_or_default()
    };
    let (sketch, a) = table(json!({"sketch": "CamSketch"}));
    // Picked on the rim a quarter turn from where the extruded circle's seam meets it: a pick on
    // that vertex could be either edge.
    let (edges, b) = table(json!({"edges": [[E, R, 5]]}));
    assert_eq!((sketch.len(), edges.len()), (360, 360));
    assert!(sketch.iter().zip(&edges).all(|(x, y)| close(*x, *y, 1e-3)) && close(a, b, 1e-3));
    // A second disc of the cam's component touching it in the same plane is not part of its loop.
    let mut s = cam_on_base();
    run(&mut s, "component.activate", json!({"component": "Cam"}));
    run(&mut s, "solid.cylinder", json!({"base": [E + R + 20.0, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 5}));
    tappet(&mut s, 0.0, E + R);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"edges": [[E - R, 0, 5]]}}));
    let touching = s.doc.assembly.links.first().map(|l| l.lift.clone()).unwrap_or_default();
    assert!(touching.len() == 360 && touching.iter().zip(&sketch).all(|(x, y)| close(*x, *y, 1e-3)), "{touching:?}");
    let mut s = cam_on_base();
    tappet(&mut s, 0.0, E + R);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"edges": [[E, R, 5]]}}));
    assert!(matches!(
        s.doc.assembly.links.first().and_then(|l| l.coupling.clone()),
        Some(Coupling::Cam(c)) if matches!(&c.profile, CamProfile::Edges { names, .. } if names.first().is_some_and(|n| !n.is_empty()))
    ));
    run(&mut s, "parameters.change", json!({"name": "rc", "expression": "32 mm"}));
    // A thicker cam: the picked edge is found at its new height, and its loop with it.
    run(&mut s, "parameters.change", json!({"name": "th", "expression": "7 mm"}));
    let l = run(&mut s, "joint.list", json!({"quiet": true}));
    assert!(l["links"][0].get("error").is_none(), "{l}");
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 90}));
    let want = knife(90.0, 0.0, 32.0) - (E + R);
    assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "{} vs {want}", shown(&mut s, "Tappet"));
}

/// An arm of 50 about (−50, 40) with a roller of 5: its roller's centre is where the arm's circle
/// meets the circle of radius R + 5 about the cam's centre, the meeting it turns into first from
/// pointing away from the cam's axis.
#[test]
fn an_oscillating_roller_follower_swings_to_the_offset_circle() {
    let (pivot, arm, roller) = (Vec3::new(-50.0, 40.0, 2.5), 50.0, 5.0);
    let away = pivot.y.det_atan2(pivot.x);
    let wrap = |a: f64| (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let angle = |p: Vec3| (p.y - pivot.y).det_atan2(p.x - pivot.x);
    // Where the roller's centre is at cam angle `deg`, turning the way `turn` says.
    let centre = |deg: f64, turn: f64| {
        let c = Vec3::new(E * deg.to_radians().det_cos(), E * deg.to_radians().det_sin(), 2.5);
        let [p, q] = meet(pivot, arm, c, R + roller);
        let swept = |x: Vec3| (turn * (angle(x) - away)).rem_euclid(std::f64::consts::TAU);
        if swept(p) < swept(q) { p } else { q }
    };
    let [p, q] = meet(pivot, arm, Vec3::new(E, 0.0, 2.5), R + roller);
    let start = if wrap(angle(p) - away).abs() < wrap(angle(q) - away).abs() { p } else { q };
    let turn = wrap(angle(start) - away).signum();
    let mut s = cam_on_base();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Arm"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 5, "corner": [start.x - 2.0, start.y - 2.0, 0]}));
    pin(&mut s, "revolute", "Arm", "Base", "Arm", pivot, Vec3::Z);
    // An oscillating follower needs its tip.
    assert!(s.execute("joint.cam", &json!({"a": "Cam", "b": "Arm", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": 5})).is_err());
    let r = run(
        &mut s,
        "joint.cam",
        json!({"a": "Cam", "b": "Arm", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": 5,
            "tip": {"occurrence": "Arm", "point": [start.x, start.y, 2.5]}}),
    );
    assert_eq!((r["reverse"].clone(), r["lift"]["unit"].clone()), (json!(turn < 0.0), json!("deg")), "{r}");
    for deg in [40.0f64, 120.0, 210.0, 330.0] {
        run(&mut s, "joint.drive", json!({"joint": "Cam", "value": deg}));
        let want = wrap(angle(centre(deg, turn)) - angle(start)).to_degrees();
        assert!(close(shown(&mut s, "Arm"), want, 1e-3), "θ {deg}: {} vs {want}", shown(&mut s, "Arm"));
        let at = place(&s, "Arm", start);
        assert!(at.dist(centre(deg, turn)) < 1e-3, "θ {deg}: {at:?}");
    }
    // The roller's round face picked on its arm is where it touches, and its radius: the same table.
    let table = s.doc.assembly.links.first().map(|l| l.lift.clone()).unwrap_or_default();
    let mut t = cam_on_base();
    run(&mut t, "component.activate", json!({"component": "root"}));
    run(&mut t, "component.create", json!({"name": "Arm"}));
    run(&mut t, "solid.cylinder", json!({"base": [start.x, start.y, 0], "axis": [0, 0, 1], "radius": roller, "height": 5}));
    pin(&mut t, "revolute", "Arm", "Base", "Arm", pivot, Vec3::Z);
    let face = [start.x + roller, start.y, 2.5];
    run(
        &mut t,
        "joint.cam",
        json!({"a": "Cam", "b": "Arm", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": {"occurrence": "Arm", "circle": face}}),
    );
    let picked = t.doc.assembly.links.first().map(|l| l.lift.clone()).unwrap_or_default();
    assert!(picked.len() == 360 && picked.iter().zip(&table).all(|(x, y)| close(*x, *y, 1e-6)));
}

/// A stationary cam: the profile on the grounded part, a rotor turning about it with the tappet's
/// guide on it. Turned by +θ against the cam, the tappet stands where it would on a cam turned by
/// −θ. A guide on the cam's own (grounded) side would turn with the profile: refused.
#[test]
fn a_stationary_cam_drives_a_follower_on_a_turning_rotor() {
    let h = 6.0;
    let tip = knife(0.0, h, R);
    let mut s = cam_on_base();
    // The cam is the fixed part: ground it, and take the base off its joint.
    let (cam, base) = (occ(&s, "Cam"), occ(&s, "Base"));
    run(&mut s, "joint.delete", json!({"joint": "Cam"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": cam, "grounded": true}));
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": false}));
    pin(&mut s, "revolute", "Turret", "Cam", "Base", Vec3::ZERO, Vec3::Z);
    tappet(&mut s, h, tip);
    run(&mut s, "joint.cam", json!({"a": "Turret", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    for deg in [50.0f64, 140.0, 260.0] {
        let d = run(&mut s, "joint.drive", json!({"joint": "Turret", "value": deg}));
        assert_eq!(d["conflicts"].as_array().map(Vec::len), Some(0), "{d}");
        let want = knife(-deg, h, R) - tip;
        assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "θ {deg}: {} vs {want}", shown(&mut s, "Tappet"));
    }
    let mut s = cam_on_base();
    let (cam, base) = (occ(&s, "Cam"), occ(&s, "Base"));
    run(&mut s, "joint.delete", json!({"joint": "Cam"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": cam, "grounded": true}));
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": false}));
    part(&mut s, "Rotor", [-90.0, 60.0, -20.0]);
    pin(&mut s, "revolute", "Turret", "Cam", "Rotor", Vec3::ZERO, Vec3::Z);
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    tappet(&mut s, h, tip);
    let e = s.execute("joint.cam", &json!({"a": "Turret", "b": "Tappet", "profile": {"sketch": "CamSketch"}})).map_err(|e| e.to_string()).err();
    assert!(e.as_deref().is_some_and(|e| e.contains("turns with the cam")), "{e:?}");
}

/// A motion study turning the cam plays the tappet through its analytic travel.
#[test]
fn a_cam_plays_in_a_motion_study() {
    let mut s = cam_on_base();
    let tip = knife(0.0, 0.0, R);
    tappet(&mut s, 0.0, tip);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    run(&mut s, "motion.study", json!({"name": "Turn", "steps": 10, "keys": [{"joint": "Cam", "points": [[0, 0], [10, 360]]}]}));
    for step in [0, 2, 5, 7, 10] {
        run(&mut s, "motion.play", json!({"study": "Turn", "step": step}));
        let want = knife(36.0 * f64::from(step), 0.0, R) - tip;
        assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "step {step}: {} vs {want}", shown(&mut s, "Tappet"));
    }
}

/// The tappet is the piston of a slider-crank: a 40 mm rod from its end to a 20 mm crank about
/// (95, 0). Turning the cam moves the tappet, and the loop turns the crank to where the rod's
/// circle meets the crank's, on the branch it started on. A stop in a contact set with the cam and
/// the tappet halts the cam where the tappet reaches it; the cam and the flat tappet only touch.
#[test]
fn a_cam_drives_a_closed_loop_and_stops_at_a_contact() {
    let mut s = cam_on_base();
    let tip = knife(0.0, 0.0, R);
    tappet(&mut s, 0.0, tip);
    let (q, end) = (Vec3::new(95.0, 0.0, 2.5), Vec3::new(tip + 20.0, 0.0, 2.5));
    let crank_pin = |x: f64| meet(q, 20.0, Vec3::new(x, 0.0, 2.5), 40.0).into_iter().find(|p| p.y > 0.0).unwrap_or(Vec3::ZERO);
    let pin0 = crank_pin(end.x);
    for (name, at) in [("Rod", end), ("Crank", pin0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [at.x - 1.0, at.y - 1.0, 10]}));
    }
    pin(&mut s, "revolute", "Crank", "Base", "Crank", q, Vec3::Z);
    pin(&mut s, "revolute", "Wrist", "Tappet", "Rod", end, Vec3::Z);
    pin(&mut s, "revolute", "Big end", "Rod", "Crank", pin0, Vec3::Z);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    for deg in [45.0f64, 120.0, 180.0] {
        let d = run(&mut s, "joint.drive", json!({"joint": "Cam", "value": deg}));
        assert_eq!(d["conflicts"].as_array().map(Vec::len), Some(0), "{d}");
        let x = end.x + knife(deg, 0.0, R) - tip;
        let at = place(&s, "Crank", pin0);
        assert!(at.dist(crank_pin(x)) < 1e-3, "θ {deg}: {at:?} vs {:?}", crank_pin(x));
    }
    // A flat tappet, a stop 5 mm past where its end is at the top, and contact on.
    let mut s = cam_on_base();
    tappet(&mut s, 0.0, E + R);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "flat"}));
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 180}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Stop"}));
    run(&mut s, "solid.box", json!({"length": 3, "width": 4, "height": 5, "corner": [E + R + 15.0, -2, 0]}));
    let st = occ(&s, "Stop");
    run(&mut s, "occurrence.ground", json!({"occurrence": st, "grounded": true}));
    run(&mut s, "contact.create", json!({"occurrences": ["Cam", "Tappet", "Stop"]}));
    // Touching the cam stops nothing: half a turn moves the tappet 20 mm back up, as far as the stop.
    let d = run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 90}));
    assert!(d["stopped_by_contact"].is_null(), "{d}");
    let d = run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 0}));
    assert!(d["stopped_by_contact"].is_object(), "{d}");
    let reached = shown(&mut s, "Tappet");
    assert!(reached > -5.5 && reached < -4.5, "{reached}");
}

/// The cam of [`cam_on_base`] turning on a bearing that slides along X on the base (slider
/// `Adjust`), and a knife-edge tappet guided on the base, on the line through the cam's axis.
fn cam_on_a_bearing() -> Session {
    let mut s = cam_on_base();
    run(&mut s, "joint.delete", json!({"joint": "Cam"}));
    part(&mut s, "Bearing", [-1.0, -1.0, -10.0]);
    pin(&mut s, "slider", "Adjust", "Base", "Bearing", Vec3::new(0.0, 0.0, -9.0), Vec3::X);
    pin(&mut s, "revolute", "Cam", "Bearing", "Cam", Vec3::ZERO, Vec3::Z);
    tappet(&mut s, 0.0, E + R);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    s
}

/// #41448: a drive, a reach, an edited joint and a drag's frames that move the part a cam turns on
/// take the follower along at once: it stands as far on as the bearing, plus what the cam's turn
/// gives. The next change to the design moves nothing.
#[test]
fn a_follower_goes_along_when_the_part_the_cam_turns_on_is_moved() {
    let tip = |s: &Session| place(s, "Tappet", Vec3::new(E + R, 0.0, 2.5)).x;
    let stands = |s: &mut Session, want: f64, what: &str| {
        assert!(close(tip(s), want, 1e-3), "{what}: {} vs {want}", tip(s));
        run(s, "parameters.add", json!({"name": format!("later{}", s.doc.params.len()), "expression": "1"}));
        assert!(close(tip(s), want, 1e-3), "{what}, after a change: {} vs {want}", tip(s));
    };
    let mut s = cam_on_a_bearing();
    let d = run(&mut s, "joint.drive", json!({"joint": "Adjust", "value": 12}));
    assert!(close(shown(&mut s, "Tappet"), 12.0, 1e-3), "{d}");
    stands(&mut s, knife(0.0, 0.0, R) + 12.0, "driven");
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 90}));
    stands(&mut s, knife(90.0, 0.0, R) + 12.0, "driven, then turned");
    run(&mut s, "joint.drive", json!({"joint": "Adjust", "value": -5}));
    stands(&mut s, knife(90.0, 0.0, R) - 5.0, "driven back");
    let bearing = occ(&s, "Bearing");
    let r = run(&mut s, "joint.reach", json!({"occurrence": bearing, "at": [-5, 0, -9], "point": [7, 0, -9]}));
    assert_eq!(r["reached"], true, "{r}");
    stands(&mut s, knife(90.0, 0.0, R) + 7.0, "reached");
    run(&mut s, "joint.edit", json!({"joint": "Adjust", "offset": 3}));
    let on = place(&s, "Bearing", Vec3::ZERO).x;
    assert!(close(on, 10.0, 1e-9) || close(on, 4.0, 1e-9), "{on}");
    stands(&mut s, knife(90.0, 0.0, R) + on, "edited");
    // One frame of a drag of the bearing, and one of its joint's handle.
    let s = cam_on_a_bearing();
    let st = s.model.state();
    let x =
        |doc: &solidcraft_doc::Document, name: &str| doc.occurrences.iter().find(|o| o.id == occ(&s, name)).map_or(f64::NAN, |o| o.transform[3][0]);
    let mut pose = (*s.doc).clone();
    let r = solidcraft_doc::joints::Reach {
        occurrence: occ(&s, "Bearing"),
        point: Vec3::ZERO,
        to: Vec3::new(12.0, 0.0, 0.0),
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    crate::cmd::reach_preview(&mut pose, &st, &r, &mut solidcraft_doc::joints::FrameCarry::default()).unwrap();
    assert!(close(x(&pose, "Bearing"), 12.0, 1e-3) && close(x(&pose, "Tappet"), x(&pose, "Bearing"), 1e-3), "{}", x(&pose, "Tappet"));
    let mut pose = (*s.doc).clone();
    crate::cmd::drive_preview(&mut pose, &st, joint_id(&s, "Adjust"), 0, 12.0);
    assert!(close(x(&pose, "Tappet"), 12.0, 1e-3), "{}", x(&pose, "Tappet"));
}

/// #41448 in a design with a named joint value: a drive, a reach and a drag's frames that move the
/// part a cam turns on take the follower along at once there too.
#[test]
fn joint_value_design_takes_a_cam_follower_along() {
    let mut s = cam_on_a_bearing();
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Adjust", "name": "adjust"}));
    let x = |doc: &solidcraft_doc::Document, id: u64| doc.occurrences.iter().find(|o| o.id == id).map_or(f64::NAN, |o| o.transform[3][0]);
    let (bearing, tappet) = (occ(&s, "Bearing"), occ(&s, "Tappet"));
    let st = s.model.state();
    let mut pose = (*s.doc).clone();
    crate::cmd::drive_preview(&mut pose, &st, joint_id(&s, "Adjust"), 0, 12.0);
    assert!(close(x(&pose, bearing), 12.0, 1e-3) && close(x(&pose, tappet), 12.0, 1e-3), "handle: {}", x(&pose, tappet));
    let mut pose = (*s.doc).clone();
    let r = solidcraft_doc::joints::Reach {
        occurrence: bearing,
        point: Vec3::ZERO,
        to: Vec3::new(12.0, 0.0, 0.0),
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    crate::cmd::reach_preview(&mut pose, &st, &r, &mut solidcraft_doc::joints::FrameCarry::default()).unwrap();
    assert!(close(x(&pose, bearing), 12.0, 1e-3) && close(x(&pose, tappet), x(&pose, bearing), 1e-3), "drag: {}", x(&pose, tappet));
    drop(st);
    run(&mut s, "joint.drive", json!({"joint": "Adjust", "value": 12}));
    assert!(close(x(&s.doc, tappet), 12.0, 1e-3), "driven: {}", x(&s.doc, tappet));
    run(&mut s, "joint.reach", json!({"occurrence": bearing, "at": [12, 0, -9], "point": [7, 0, -9]}));
    assert!(close(x(&s.doc, tappet), 7.0, 1e-3), "reached: {}", x(&s.doc, tappet));
}

/// #41448 beside #40323: a drive that moves the bearing works out one table, and one that turns the
/// cam none. The bearing moved back where the drive before found it takes the follower back too, though
/// the parts then stand where an earlier table was worked out.
#[test]
fn a_moved_bearing_costs_one_table_and_the_way_back_another() {
    use crate::cmd::joints::solve_counts::take_cam_couplings;
    let mut s = cam_on_a_bearing();
    run(&mut s, "joint.drive", json!({"joint": "Adjust", "value": 0}));
    take_cam_couplings();
    for (joint, value, tables) in [("Adjust", 12.0, 1), ("Cam", 90.0, 0), ("Adjust", 0.0, 1), ("Adjust", 12.0, 1)] {
        run(&mut s, "joint.drive", json!({"joint": joint, "value": value, "quiet": true}));
        assert_eq!(take_cam_couplings(), tables, "{joint} to {value}");
    }
    let bearing = occ(&s, "Bearing");
    for (from, to) in [(12, 0), (0, 12), (12, 0)] {
        run(&mut s, "joint.reach", json!({"occurrence": bearing, "at": [from, 0, -9], "point": [to, 0, -9]}));
        let tip = place(&s, "Tappet", Vec3::new(E + R, 0.0, 2.5)).x;
        assert!(close(tip, knife(90.0, 0.0, R) + f64::from(to), 1e-3), "{from} to {to}: {tip}");
    }
}

/// #41448: with contact on, a drive of the bearing stops where the follower it takes along meets a
/// stop, 5 mm on.
#[test]
fn a_follower_taken_along_stops_the_bearing_at_a_contact() {
    let mut s = cam_on_a_bearing();
    part(&mut s, "Stop", [E + R + 25.0, -1.0, 1.0]);
    let stop = occ(&s, "Stop");
    run(&mut s, "occurrence.ground", json!({"occurrence": stop, "grounded": true}));
    run(&mut s, "contact.create", json!({"occurrences": ["Tappet", "Stop"]}));
    let d = run(&mut s, "joint.drive", json!({"joint": "Adjust", "value": 12}));
    assert!(d["stopped_by_contact"].is_object(), "{d}");
    let (on, up) = (shown(&mut s, "Adjust"), shown(&mut s, "Tappet"));
    assert!(close(on, 5.0, 0.1) && close(up, on, 1e-3), "bearing {on}, tappet {up}");
    let d = run(&mut s, "joint.drive", json!({"joint": "Adjust", "value": 2}));
    assert!(d["stopped_by_contact"].is_null() && close(shown(&mut s, "Tappet"), 2.0, 1e-3), "{d}");
}

/// #41448: where the bearing stays, a drive is solved as often as before, and the cam's table is
/// the one it had, to the last bit.
#[test]
fn a_cam_on_a_bearing_that_stays_is_solved_once() {
    use crate::cmd::joints::solve_counts;
    let mut s = cam_on_a_bearing();
    run(&mut s, "joint.drive", json!({"joint": "Adjust", "value": 12}));
    let table = |s: &Session| s.doc.assembly.links.iter().map(|l| l.lift.clone()).collect::<Vec<_>>();
    let was = table(&s);
    for deg in [30.0, 200.0] {
        solve_counts::take();
        run(&mut s, "joint.drive", json!({"joint": "Cam", "value": deg, "quiet": true}));
        let plain = solve_counts::take();
        assert_eq!(table(&s), was, "{deg}");
        // The same drive with the link's cam out of the way.
        let mut bare = cam_on_base();
        solve_counts::take();
        run(&mut bare, "joint.drive", json!({"joint": "Cam", "value": deg, "quiet": true}));
        assert_eq!(plain, solve_counts::take(), "{deg}");
    }
}

/// What a cam can't be made from is refused, and a table edited by hand never puts a NaN into a
/// joint's value.
#[test]
fn hostile_cams_are_refused() {
    let mut s = cam_on_base();
    tappet(&mut s, 0.0, E + R);
    let refused = |s: &mut Session, p: Value| s.execute("joint.cam", &p).map_err(|e| e.to_string()).err().unwrap_or_else(|| panic!("accepted {p}"));
    // An open curve makes no closed profile.
    run(&mut s, "component.activate", json!({"component": "Cam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Open"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 5], [10, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = refused(&mut s, json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "Open"}}));
    assert!(e.contains("closed profile"), "{e}");
    // Two closed edges are not one loop; a line past the cam misses it.
    let e = refused(&mut s, json!({"a": "Cam", "b": "Tappet", "profile": {"edges": [[E + R, 0, 5], [E + R, 0, 0]]}}));
    assert!(e.contains("closed loop"), "{e}");
    let mut far = cam_on_base();
    tappet(&mut far, 50.0, 0.0);
    let e = refused(&mut far, json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    assert!(e.contains("misses"), "{e}");
    for p in [
        json!({"a": "Tappet", "b": "Cam", "profile": {"sketch": "CamSketch"}}),
        json!({"a": "Cam", "b": "Cam", "profile": {"sketch": "CamSketch"}}),
        json!({"a": "Cam", "b": "Tappet"}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch", "index": 7}}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"edges": []}}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"edges": [[1, "x", 0]]}}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"edges": vec![[E + R, 0.0, 5.0]; 65]}}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller"}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": -1}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": "nope"}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": 1e300}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "spring"}),
        json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "link": 3}),
    ] {
        refused(&mut s, p);
    }
    assert!(s.doc.assembly.links.is_empty());
    // A table edited by hand: NaN leaves the follower where it is, any length reads.
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    let before = solidcraft_doc::joints::joint_values(&s.doc.assembly);
    for lift in [vec![f64::NAN; 360], vec![1.0, 2.0, 3.0], vec![f64::INFINITY]] {
        let mut d = (*s.doc).clone();
        if let Some(l) = d.assembly.links.first_mut() {
            l.lift = lift;
        }
        let vals = solidcraft_doc::joints::joint_values(&d.assembly);
        assert!(vals.values().flatten().all(|v| v.is_finite()), "{vals:?}");
        // The follower keeps where it is.
        assert_eq!(vals.get(&joint_id(&s, "Tappet")), d.assembly.joints.iter().find(|j| j.name == "Tappet").map(|j| &j.values), "{before:?}");
    }
    // A table on a plain link is not read.
    let mut d = (*s.doc).clone();
    if let Some(l) = d.assembly.links.first_mut() {
        (l.coupling, l.ratio, l.offset) = (None, 0.0, 3.0);
    }
    assert_eq!(solidcraft_doc::joints::joint_values(&d.assembly).get(&joint_id(&s, "Tappet")).and_then(|q| q.first()).copied(), Some(3.0));
    // A roller's picked face must turn about an axis parallel to the cam's, a tip given or not.
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"base": [60, 30, 0], "axis": [1, 0, 0], "radius": 3, "height": 10}));
    run(&mut s, "joint.delete", json!({"link": 0}));
    let tilted = json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller",
        "radius": {"occurrence": "Pin", "circle": [65, 33, 0]}, "tip": {"occurrence": "Tappet", "point": [E + R, 0, 2.5]}});
    let e = refused(&mut s, tilted);
    assert!(e.contains("roller's axis"), "{e}");
}

/// A cam saves and opens with its definition and table; a link saved before cams reads as a
/// plain link.
#[test]
fn cams_save_and_open_with_their_table() {
    let mut s = cam_on_base();
    tappet(&mut s, 0.0, E + R);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": 2}));
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 30}));
    let text = s.doc.to_json();
    let back = solidcraft_doc::format::read(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back.assembly.links, s.doc.assembly.links);
    assert_eq!(back.assembly.links.first().map(|l| l.lift.len()), Some(360));
    let l = run(&mut s, "joint.list", json!({}));
    let link = &l["links"][0];
    assert!(link.get("ratio").is_none() && link["lift"]["unit"] == "mm" && link["coupling"]["type"] == "cam", "{link}");
    assert!(link["coupling"].get("lift").is_none(), "{link}");
    let mut v: Value = serde_json::from_str(&text).unwrap_or_default();
    for l in v["assembly"]["links"].as_array_mut().into_iter().flatten() {
        l.as_object_mut().map(|o| (o.remove("coupling"), o.remove("lift")));
    }
    let old = solidcraft_doc::format::read(&v.to_string()).unwrap_or_else(|e| panic!("{e}"));
    assert!(old.assembly.links.iter().all(|l| l.coupling.is_none() && l.lift.is_empty()));
}

/// A cam redefined in place keeps what the call leaves out, like the other couplings: an edit
/// dialog can't re-offer the profile sketch, so the profile, the follower and its radius, the
/// tip and the side the follower rides from all carry over from the cam being replaced.
#[test]
fn an_edited_cam_keeps_the_definition_it_is_not_given() {
    let mut s = cam_on_base();
    let tip = knife(0.0, 0.0, R + 5.0);
    tappet(&mut s, 0.0, tip);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": "5 mm"}));
    // The cam as defined drives the roller where a knife on the circle of radius R + 5 rides.
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 60}));
    let want = knife(60.0, 0.0, R + 5.0) - tip;
    assert!(close(shown(&mut s, "Tappet"), want, 1e-3), "{} vs {want}", shown(&mut s, "Tappet"));
    let first = s.doc.assembly.links[0].coupling.clone();
    let rides = |c: &Option<Coupling>| matches!(c, Some(Coupling::Cam(c)) if c.reverse);
    // Flip the ride side in place: the profile and the roller (with its radius) carry over.
    let r = run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "link": 0, "flip": true}));
    assert_eq!(r["link"], 0, "{r}");
    let flipped = s.doc.assembly.links[0].coupling.clone();
    let kept = match (&first, &flipped) {
        (Some(Coupling::Cam(a)), Some(Coupling::Cam(b))) => {
            a.profile == b.profile && matches!(&b.follower, Follower::Roller { radius } if *radius == Size::Expr("5 mm".into()))
        }
        _ => false,
    };
    assert!(kept, "{first:?} -> {flipped:?}");
    assert_ne!(rides(&first), rides(&flipped), "{flipped:?}");
    // And redefining with nothing else now keeps that flipped definition, its side included; the
    // follower stays on the side it was flipped to at 60 degrees.
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 60}));
    let rides_this_side = shown(&mut s, "Tappet");
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "link": 0}));
    assert_eq!(s.doc.assembly.links[0].coupling, flipped);
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 60}));
    assert!(close(shown(&mut s, "Tappet"), rides_this_side, 1e-3), "{} vs {rides_this_side}", shown(&mut s, "Tappet"));
}

#[test]
fn a_cam_writes_no_mimic_in_urdf_and_warns_naming_it() {
    let mut s = cam_on_base();
    let tip = knife(0.0, 0.0, R);
    tappet(&mut s, 0.0, tip);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    let options = solidcraft_io::UrdfOptions { mimic: true, ..Default::default() };
    let p = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &options).unwrap_or_else(|e| panic!("{e}"));
    assert!(!p.xml.contains("<mimic"), "{}", p.xml);
    assert!(p.warnings.iter().any(|w| w.contains("cam") && w.contains("Tappet")), "{:?}", p.warnings);
}

#[test]
fn cam_capture_position_and_suppress_preserve_cam_and_follower_baselines() {
    let mut s = cam_on_base();
    let tip = knife(0.0, 0.0, R);
    run(&mut s, "parameters.add", json!({"name": "tappet_gap", "expression": "0 mm"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Tappet"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 4, "height": 5, "corner": [tip, -2.0, 0.0]}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "slider",
            "name": "Tappet",
            "a": {"occurrence": "Base", "point": [0, 0, 2.5], "z": [1, 0, 0]},
            "b": {"occurrence": "Tappet", "point": [0, 0, 2.5], "z": [1, 0, 0]},
            "flip": true,
            "values": ["tappet_gap"]
        }),
    );
    let tappet_occ = occ(&s, "Tappet");
    let tappet_jid = joint_id(&s, "Tappet");
    // Prior CapturePosition on Tappet + pre-existing expression on follower DOF before cam link.
    run(&mut s, "occurrence.move", json!({"occurrence": tappet_occ, "translate": [0, 0, 1], "capture": false}));
    let cp1 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();

    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    let base_before = s.doc.occurrences.iter().find(|o| o.id == tappet_occ).unwrap().base_transform;
    assert!(base_before.is_some());

    // Drive cam to 90 deg and trigger recouple via rc parameter change; Tappet.base_transform must stay unchanged.
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 90}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == tappet_occ).unwrap().base_transform, base_before);
    run(&mut s, "parameters.change", json!({"name": "rc", "expression": "32 mm"}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == tappet_occ).unwrap().base_transform, base_before);

    let want_90 = knife(90.0, 0.0, 32.0) - tip;
    assert!(close(shown(&mut s, "Tappet"), want_90, 1e-3), "{} vs {want_90}", shown(&mut s, "Tappet"));

    // CapturePosition omits contradictory follower exprs on linked DOF so Tappet.captured stays at cam lift.
    let cp2 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    let tappet_joint = s.doc.assembly.joints.iter().find(|j| j.id == tappet_jid).unwrap();
    assert!(close(tappet_joint.captured.as_ref().unwrap()[0], want_90, 1e-3), "{:?}", tappet_joint.captured);

    // Driving away and calling revert_position restores CP2 cam & follower pose cleanly.
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 30}));
    run(&mut s, "component.revert_position", json!({}));
    assert!(close(shown(&mut s, "Cam"), 90.0, 1e-3));
    assert!(close(shown(&mut s, "Tappet"), want_90, 1e-3));

    // Suppressing CP2 restores Cam to 0 deg and Tappet to pre-capture baseline.
    run(&mut s, "timeline.suppress", json!({"feature": cp2, "suppressed": true}));
    assert!(close(shown(&mut s, "Cam"), 0.0, 1e-3));
    let tappet_joint = s.doc.assembly.joints.iter().find(|j| j.id == tappet_jid).unwrap();
    assert_eq!(tappet_joint.exprs.value(0), Some("tappet_gap"));
    run(&mut s, "timeline.delete", json!({"feature": cp2}));
    run(&mut s, "timeline.delete", json!({"feature": cp1}));
}

#[test]
fn cam_oscillating_roller_and_flat_follower_capture_position_and_suppress() {
    // 1. Oscillating roller follower.
    let (pivot, arm, roller) = (Vec3::new(-50.0, 40.0, 2.5), 50.0, 5.0);
    let away = pivot.y.det_atan2(pivot.x);
    let wrap = |a: f64| (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let angle = |p: Vec3| (p.y - pivot.y).det_atan2(p.x - pivot.x);
    let [p, q] = meet(pivot, arm, Vec3::new(E, 0.0, 2.5), R + roller);
    let start = if wrap(angle(p) - away).abs() < wrap(angle(q) - away).abs() { p } else { q };

    let mut s = cam_on_base();
    run(&mut s, "parameters.add", json!({"name": "arm_ang", "expression": "0 deg"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Arm"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 5, "corner": [start.x - 2.0, start.y - 2.0, 0]}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "revolute",
            "name": "Arm",
            "a": {"occurrence": "Base", "point": [pivot.x, pivot.y, pivot.z], "z": [0, 0, 1]},
            "b": {"occurrence": "Arm", "point": [pivot.x, pivot.y, pivot.z], "z": [0, 0, 1]},
            "flip": true,
            "values": ["arm_ang"]
        }),
    );
    let arm_occ = occ(&s, "Arm");
    let arm_jid = joint_id(&s, "Arm");
    run(&mut s, "occurrence.move", json!({"occurrence": arm_occ, "translate": [0, 0, 1], "capture": false}));
    let cp1 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    let arm_base = s.doc.occurrences.iter().find(|o| o.id == arm_occ).unwrap().base_transform;
    assert!(arm_base.is_some());

    run(
        &mut s,
        "joint.cam",
        json!({
            "a": "Cam",
            "b": "Arm",
            "profile": {"sketch": "CamSketch"},
            "follower": "roller",
            "radius": roller,
            "tip": {"occurrence": "Arm", "point": [start.x, start.y, 2.5]}
        }),
    );
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 90}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == arm_occ).unwrap().base_transform, arm_base);
    let arm_at_90 = shown(&mut s, "Arm");

    let cp2 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    let arm_joint = s.doc.assembly.joints.iter().find(|j| j.id == arm_jid).unwrap();
    assert!(close(arm_joint.captured.as_ref().unwrap()[0], arm_at_90.to_radians(), 1e-5), "{:?}", arm_joint.captured);
    assert_eq!(arm_joint.exprs.value(0), None);

    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 30}));
    run(&mut s, "component.revert_position", json!({}));
    assert!(close(shown(&mut s, "Cam"), 90.0, 1e-3));
    assert!(close(shown(&mut s, "Arm"), arm_at_90, 1e-3));

    run(&mut s, "timeline.suppress", json!({"feature": cp2, "suppressed": true}));
    assert!(close(shown(&mut s, "Cam"), 0.0, 1e-3));
    assert_eq!(s.doc.assembly.joints.iter().find(|j| j.id == arm_jid).unwrap().exprs.value(0), Some("arm_ang"));

    run(&mut s, "timeline.suppress", json!({"feature": cp2, "suppressed": false}));
    assert!(close(shown(&mut s, "Cam"), 90.0, 1e-3));
    assert!(close(shown(&mut s, "Arm"), arm_at_90, 1e-3));
    assert_eq!(s.doc.assembly.joints.iter().find(|j| j.id == arm_jid).unwrap().exprs.value(0), None);

    run(&mut s, "timeline.delete", json!({"feature": cp2}));
    assert_eq!(s.doc.assembly.joints.iter().find(|j| j.id == arm_jid).unwrap().exprs.value(0), Some("arm_ang"));
    run(&mut s, "timeline.delete", json!({"feature": cp1}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == arm_occ).unwrap().base_transform, None);

    // 2. Flat slider follower.
    let mut s_flat = cam_on_base();
    run(&mut s_flat, "parameters.add", json!({"name": "tappet_gap", "expression": "0 mm"}));
    run(&mut s_flat, "component.activate", json!({"component": "root"}));
    run(&mut s_flat, "component.create", json!({"name": "Tappet"}));
    run(&mut s_flat, "solid.box", json!({"length": 20, "width": 4, "height": 5, "corner": [E + R, -2.0, 0.0]}));
    run(
        &mut s_flat,
        "joint.create",
        json!({
            "type": "slider",
            "name": "Tappet",
            "a": {"occurrence": "Base", "point": [0, 0, 2.5], "z": [1, 0, 0]},
            "b": {"occurrence": "Tappet", "point": [0, 0, 2.5], "z": [1, 0, 0]},
            "flip": true,
            "values": ["tappet_gap"]
        }),
    );
    let tappet_occ = occ(&s_flat, "Tappet");
    let tappet_jid = joint_id(&s_flat, "Tappet");
    run(&mut s_flat, "occurrence.move", json!({"occurrence": tappet_occ, "translate": [0, 0, 1], "capture": false}));
    let flat_cp1 = run(&mut s_flat, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    let flat_base = s_flat.doc.occurrences.iter().find(|o| o.id == tappet_occ).unwrap().base_transform;
    assert!(flat_base.is_some());

    run(&mut s_flat, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "flat"}));
    run(&mut s_flat, "joint.drive", json!({"joint": "Cam", "value": 90}));
    assert_eq!(s_flat.doc.occurrences.iter().find(|o| o.id == tappet_occ).unwrap().base_transform, flat_base);
    let want_90 = E * 90.0_f64.to_radians().det_cos() - E;
    assert!(close(shown(&mut s_flat, "Tappet"), want_90, 1e-3), "{} vs {want_90}", shown(&mut s_flat, "Tappet"));

    let flat_cp2 = run(&mut s_flat, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    let tappet_joint = s_flat.doc.assembly.joints.iter().find(|j| j.id == tappet_jid).unwrap();
    assert!(close(tappet_joint.captured.as_ref().unwrap()[0], want_90, 1e-3), "{:?}", tappet_joint.captured);
    assert_eq!(tappet_joint.exprs.value(0), None);

    run(&mut s_flat, "joint.drive", json!({"joint": "Cam", "value": 30}));
    run(&mut s_flat, "component.revert_position", json!({}));
    assert!(close(shown(&mut s_flat, "Cam"), 90.0, 1e-3));
    assert!(close(shown(&mut s_flat, "Tappet"), want_90, 1e-3));

    run(&mut s_flat, "timeline.suppress", json!({"feature": flat_cp2, "suppressed": true}));
    assert!(close(shown(&mut s_flat, "Cam"), 0.0, 1e-3));
    assert_eq!(s_flat.doc.assembly.joints.iter().find(|j| j.id == tappet_jid).unwrap().exprs.value(0), Some("tappet_gap"));

    run(&mut s_flat, "timeline.suppress", json!({"feature": flat_cp2, "suppressed": false}));
    assert!(close(shown(&mut s_flat, "Cam"), 90.0, 1e-3));
    assert!(close(shown(&mut s_flat, "Tappet"), want_90, 1e-3));
    assert_eq!(s_flat.doc.assembly.joints.iter().find(|j| j.id == tappet_jid).unwrap().exprs.value(0), None);

    run(&mut s_flat, "timeline.delete", json!({"feature": flat_cp2}));
    assert_eq!(s_flat.doc.assembly.joints.iter().find(|j| j.id == tappet_jid).unwrap().exprs.value(0), Some("tappet_gap"));
    run(&mut s_flat, "timeline.delete", json!({"feature": flat_cp1}));
    assert_eq!(s_flat.doc.occurrences.iter().find(|o| o.id == tappet_occ).unwrap().base_transform, None);
}

/// A flexible occurrence of a linked design has that design's cam (#5526): the follower rides
/// the travel the linked design worked out, in each occurrence at its own cam angle, and Update
/// Links reads the travel again when the cam changes there.
#[test]
fn a_flexible_occurrence_of_a_linked_design_has_its_cam() {
    let h = 6.0;
    let tip = knife(0.0, h, R);
    let mut made = cam_on_base();
    tappet(&mut made, h, tip);
    run(&mut made, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));
    let dir = std::env::temp_dir().join(format!("solidcraft-linked-cam-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("press.sc");
    run(&mut made, "file.save", json!({"path": file}));

    let mut s = Session::default();
    let first = run(&mut s, "component.insert_design", json!({"path": file, "flexible": true}));
    assert_eq!(first["joints"], 2, "{first}");
    assert!(!first.to_string().contains("not carried"), "{first}");
    let second = run(&mut s, "component.insert_design", json!({"path": file, "reuse": true, "translate": [0, 0, 100], "flexible": true}));
    run(&mut s, "occurrence.ground", json!({"occurrence": second["occurrence"], "grounded": true}));
    // Each occurrence has the cam as a link of its own, with the travel and no definition here.
    let listed = run(&mut s, "joint.list", json!({"quiet": true}));
    let links = listed["links"].as_array().cloned().unwrap_or_default();
    assert_eq!(links.len(), 2, "{listed}");
    let over_a_turn: Vec<f64> = (0..3600).map(|k| knife(f64::from(k) / 10.0, h, R)).collect();
    let rise = over_a_turn.iter().fold(f64::MIN, |a, b| a.max(*b)) - over_a_turn.iter().fold(f64::MAX, |a, b| a.min(*b));
    for link in &links {
        assert!(link["carried_cam"] == true && link.get("coupling").is_none() && link.get("ratio").is_none(), "{link}");
        assert!(close(link["lift"]["rise"].as_f64().unwrap_or(f64::NAN), rise, 2e-3), "{link} vs {rise}");
    }
    // Each follower rides its own cam.
    for (cam, follower, deg) in [("Cam", "Tappet", 90.0f64), ("press:2: Cam", "press:2: Tappet", 200.0)] {
        let d = run(&mut s, "joint.drive", json!({"joint": cam, "value": deg}));
        assert_eq!(d["conflicts"].as_array().map(Vec::len), Some(0), "{d}");
        let want = knife(deg, h, R) - tip;
        assert!(close(shown(&mut s, follower), want, 1e-3), "{follower} at {deg}: {} vs {want}", shown(&mut s, follower));
    }
    assert!(close(shown(&mut s, "Tappet"), knife(90.0, h, R) - tip, 1e-3), "the first follower stays with its own cam");
    // The cam can't be changed here: it is the linked design's.
    let refused = s.execute("joint.motion_link", &json!({"a": "Cam", "b": "Tappet", "ratio": 1})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("linked subassembly"), "{refused}");

    // Saved and opened again, the travel is in the file.
    let top = dir.join("line.sc");
    run(&mut s, "file.save", json!({"path": top}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": top}));
    run(&mut back, "joint.drive", json!({"joint": "Cam", "value": 300}));
    assert!(close(shown(&mut back, "Tappet"), knife(300.0, h, R) - tip, 1e-3), "{}", shown(&mut back, "Tappet"));

    // A larger cam in the linked design: Update Links reads its travel.
    run(&mut made, "parameters.change", json!({"name": "rc", "expression": "32 mm"}));
    run(&mut made, "file.save", json!({"path": file}));
    run(&mut back, "component.update_links", json!({}));
    let larger = |deg: f64| knife(deg, h, 32.0);
    let at_rest = shown(&mut made, "Tappet");
    run(&mut back, "joint.drive", json!({"joint": "Cam", "value": 0}));
    run(&mut back, "joint.drive", json!({"joint": "Cam", "value": 120}));
    run(&mut made, "joint.drive", json!({"joint": "Cam", "value": 120}));
    let there = shown(&mut made, "Tappet");
    assert!(close(there - at_rest, larger(120.0) - larger(0.0), 1e-3), "the linked design itself: {there} from {at_rest}");
    assert!(close(shown(&mut back, "Tappet"), there, 1e-3), "{} vs {there}", shown(&mut back, "Tappet"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A roller whose radius reads the named value of a joint outside the cam: when a reach moves that
/// joint, no part of the cam moves, and the follower stands where the new radius puts it.
#[test]
fn joint_value_cam_roller_radius_follows_a_reach() {
    let mut s = cam_on_base();
    part(&mut s, "Carriage", [-60.0, 60.0, 0.0]);
    pin(&mut s, "slider", "Rail", "Base", "Carriage", Vec3::new(-60.0, 60.0, 0.0), Vec3::X);
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 5}));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rail", "name": "slide"}));
    let tip = knife(0.0, 0.0, R + 5.0);
    tappet(&mut s, 0.0, tip);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}, "follower": "roller", "radius": "slide"}));
    run(&mut s, "joint.drive", json!({"joint": "Cam", "value": 60}));
    let want = |r: f64| knife(60.0, 0.0, R + r) - tip;
    assert!(close(shown(&mut s, "Tappet"), want(5.0), 1e-3), "{} vs {}", shown(&mut s, "Tappet"), want(5.0));
    let carriage = occ(&s, "Carriage");
    run(&mut s, "joint.reach", json!({"occurrence": carriage, "at": [-55, 60, 0], "point": [-52, 60, 0]}));
    assert!(close(shown(&mut s, "Rail"), 8.0, 1e-6), "the reach moved the slider: {}", shown(&mut s, "Rail"));
    assert!(close(shown(&mut s, "Cam"), 60.0, 1e-6), "and not the cam: {}", shown(&mut s, "Cam"));
    assert!(close(shown(&mut s, "Tappet"), want(8.0), 1e-3), "{} vs {}", shown(&mut s, "Tappet"), want(8.0));
}

#[test]
fn driving_or_reaching_one_cam_does_not_recouple_unrelated_cams() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "rc", "expression": "40 mm"}));
    for i in 0..5 {
        let x = 1000.0 * f64::from(i);
        let side = format!("Side {i}");
        let door = format!("Door {i}");
        let carrier = format!("Carrier {i}");
        for (name, len, cx) in [(&side, 100.0, x - 120.0), (&door, 100.0, x), (&carrier, 20.0, x - 60.0)] {
            run(
                &mut s,
                "solid.box",
                json!({"length": len, "width": 100, "height": 100, "corner": [cx, -50, 0], "operation": "new", "body_name": name}),
            );
            run(&mut s, "component.create", json!({"name": name, "parent": "root", "activate": false}));
            run(&mut s, "component.move_bodies", json!({"bodies": [name], "component": name}));
        }
        run(&mut s, "occurrence.ground", json!({"occurrence": format!("{side}:1"), "grounded": true}));
        let pts: Vec<[f64; 2]> = (0..36)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::PI / 18.0;
                let r = 40.0 + 10.0 * a.det_cos();
                [x + r * a.det_cos(), r * a.det_sin()]
            })
            .collect();
        run(&mut s, "component.activate", json!({"component": door}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": format!("Cam {i}"), "offset": "50"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": pts, "periodic": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "slider",
                "name": format!("Slide {i}"),
                "a": {"occurrence": format!("{side}:1"), "point": [x, 0, 50], "z": [1, 0, 0]},
                "b": {"occurrence": format!("{carrier}:1"), "point": [x, 0, 50], "z": [1, 0, 0]},
            }),
        );
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "revolute",
                "name": format!("Hinge {i}"),
                "a": {"occurrence": format!("{carrier}:1"), "point": [x, 0, 50], "z": [0, 0, 1]},
                "b": {"occurrence": format!("{door}:1"), "point": [x, 0, 50], "z": [0, 0, 1]},
            }),
        );
        run(&mut s, "joint.cam", json!({"a": format!("Hinge {i}"), "b": format!("Slide {i}"), "profile": {"sketch": format!("Cam {i}")}}));
    }

    // Settle initial placements, then clear the counter.
    run(&mut s, "joint.drive", json!({"joint": "Hinge 0", "value": 0}));
    let _ = crate::cmd::joints::solve_counts::take_cam_couplings();

    // Driving Hinge 0 must not re-evaluate any cam table.
    let slide0_before = shown(&mut s, "Slide 0");
    run(&mut s, "joint.drive", json!({"joint": "Hinge 0", "value": 90}));
    assert_eq!(crate::cmd::joints::solve_counts::take_cam_couplings(), 0, "joint.drive should not re-sample cam tables");
    assert!(close(shown(&mut s, "Hinge 0"), 90.0, 1e-3));
    assert!((shown(&mut s, "Slide 0") - slide0_before).abs() > 1.0, "Slide 0 should follow Hinge 0");
    assert!(close(shown(&mut s, "Hinge 1"), 0.0, 1e-6), "unrelated Hinge 1 should stay at 0");

    // Reaching Door 0:1 may refresh at most the 1 moved cam (from the prior drive), never the 4 unrelated cams.
    run(&mut s, "joint.reach", json!({"occurrence": "Door 0:1", "point": [50, 50, 50]}));
    let reach_evals = crate::cmd::joints::solve_counts::take_cam_couplings();
    assert!(reach_evals <= 2, "expected only the moved cam to be re-evaluated (pre/post reach), got {reach_evals}");
    assert!(close(shown(&mut s, "Hinge 1"), 0.0, 1e-6), "unrelated Hinge 1 should still stay at 0");

    // Changing a parameter triggers a model/design refresh, which still re-evaluates cam tables.
    run(&mut s, "parameters.change", json!({"name": "rc", "expression": "45 mm"}));
    assert!(crate::cmd::joints::solve_counts::take_cam_couplings() > 0, "parameter change should re-evaluate cam tables");
}

#[test]
fn cam_on_sliding_bearing_follows_in_reach_preview_and_skips_unrelated_cam() {
    let mut s = Session::default();
    let tip = knife(0.0, 0.0, R);
    part(&mut s, "Base", [-90.0, -90.0, -20.0]);
    let base_occ = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base_occ, "grounded": true}));

    // Mechanism 1: a bearing slides along +X on Base, a cam turns on the bearing, and a tappet slides on Base.
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bearing"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-5, -5, -5]}));
    pin(&mut s, "slider", "Slide", "Base", "Bearing", Vec3::new(0.0, 0.0, 2.5), Vec3::X);

    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Cam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CamSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [E, 0], "radius": R, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    pin(&mut s, "revolute", "Cam", "Bearing", "Cam", Vec3::ZERO, Vec3::Z);

    tappet(&mut s, 0.0, tip);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Tappet", "profile": {"sketch": "CamSketch"}}));

    // Mechanism 2: an unrelated cam on Base at x = 1000.
    let ox = 1000.0;
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "OtherCam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "OtherCamSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [ox + E, 0], "radius": R, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    pin(&mut s, "revolute", "OtherCam", "Base", "OtherCam", Vec3::new(ox, 0.0, 0.0), Vec3::Z);

    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "OtherTappet"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 4, "height": 5, "corner": [ox + tip, -2.0, 0]}));
    pin(&mut s, "slider", "OtherTappet", "Base", "OtherTappet", Vec3::new(ox, 0.0, 2.5), Vec3::X);
    run(&mut s, "joint.cam", json!({"a": "OtherCam", "b": "OtherTappet", "profile": {"sketch": "OtherCamSketch"}}));

    let bearing_occ = occ(&s, "Bearing");
    let cam_occ = occ(&s, "Cam");
    let tappet_occ = occ(&s, "Tappet");
    let tappet_end = |doc: &solidcraft_doc::Document| -> f64 {
        let world = solidcraft_doc::joints::occurrence_world(doc, tappet_occ);
        solidcraft_doc::apply_point(&world, Vec3::new(tip, 0.0, 2.5)).x
    };

    // Case 1: drag the bearing 12 mm across 5 frames; the tappet goes along in the same frame (44 -> 48 -> 52).
    let st = s.model.state();
    let mut pose = (*s.doc).clone();
    let mut carry = solidcraft_doc::joints::FrameCarry::default();
    let _ = crate::cmd::joints::solve_counts::take_cam_couplings();
    let mut ends = Vec::new();
    for x in [4.0, 8.0, 12.0, 12.0, 12.0] {
        let r = solidcraft_doc::joints::Reach {
            occurrence: bearing_occ,
            point: Vec3::ZERO,
            to: Vec3::new(x, 0.0, 0.0),
            axis: None,
            joints: None,
            path: Vec::new(),
            scope: solidcraft_doc::joints::ReachScope::Chain,
        };
        crate::cmd::joints::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
        ends.push(tappet_end(&pose));
    }
    let evals_case1 = crate::cmd::joints::solve_counts::take_cam_couplings();
    let want_case1 = [44.0, 48.0, 52.0, 52.0, 52.0];
    for (got, want) in ends.iter().zip(want_case1) {
        assert!(close(*got, want, 1e-2), "case 1 tappet ends {ends:?}, expected {want_case1:?}");
    }
    assert_eq!(evals_case1, 3, "one table for each frame that moves the bearing, none for OtherCam, got {evals_case1}");

    // Steady frame where nothing moves evaluates no cam tables.
    let steady = solidcraft_doc::joints::Reach {
        occurrence: bearing_occ,
        point: Vec3::ZERO,
        to: Vec3::new(12.0, 0.0, 0.0),
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: solidcraft_doc::joints::ReachScope::Chain,
    };
    crate::cmd::joints::reach_preview(&mut pose, &st, &steady, &mut carry).unwrap();
    assert_eq!(crate::cmd::joints::solve_counts::take_cam_couplings(), 0, "steady preview frame should not re-evaluate cams");

    // Case 2: drive the bearing 12 mm first, then drag the cam to 20 deg and release; last preview frame matches release.
    run(&mut s, "joint.drive", json!({"joint": "Slide", "value": 12}));
    let cam_jid = joint_id(&s, "Cam");
    let st = s.model.state();
    let mut pose = (*s.doc).clone();
    let mut carry = solidcraft_doc::joints::FrameCarry::default();
    let _ = crate::cmd::joints::solve_counts::take_cam_couplings();
    for deg in [5.0_f64, 10.0, 15.0, 20.0, 20.0] {
        let a = deg.to_radians();
        let target = Vec3::new(12.0 + 20.0 * a.det_cos(), 20.0 * a.det_sin(), 0.0);
        let r = solidcraft_doc::joints::Reach {
            occurrence: cam_occ,
            point: Vec3::new(20.0, 0.0, 0.0),
            to: target,
            axis: None,
            joints: Some(std::collections::BTreeSet::from([cam_jid])),
            path: Vec::new(),
            scope: solidcraft_doc::joints::ReachScope::Joint,
        };
        crate::cmd::joints::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
    }
    let evals_case2 = crate::cmd::joints::solve_counts::take_cam_couplings();
    let last_frame_end = tappet_end(&pose);
    let want_end = 12.0 + knife(20.0, 0.0, R);
    assert!(close(last_frame_end, want_end, 1e-2), "case 2 last preview frame {last_frame_end} vs {want_end}");
    assert_eq!(evals_case2, 0, "the cam turns where it stands, so its table stays, got {evals_case2}");

    let a = 20.0_f64.to_radians();
    run(
        &mut s,
        "joint.reach",
        json!({
            "occurrence": cam_occ,
            "at": [12.0 + 20.0, 0.0, 0.0],
            "point": [12.0 + 20.0 * a.det_cos(), 20.0 * a.det_sin(), 0.0],
            "joints": ["Cam"],
            "scope": "joint"
        }),
    );
    let release_end = tappet_end(&s.doc);
    assert!(close(release_end, want_end, 1e-2), "case 2 release {release_end} vs {want_end}");
    assert!(close(last_frame_end, release_end, 1e-2), "case 2 preview {last_frame_end} should match release {release_end}");
}
