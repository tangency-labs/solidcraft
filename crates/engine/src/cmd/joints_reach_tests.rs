//! `joint.reach`: inverse kinematics against closed-form answers (planar arms), the nearest pose
//! out of reach, limits, and a four-bar reached through its rocker.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use super::tests::{cube_ring, four_bar, meet, occ, part, pin, place, run};
use crate::Session;

/// A planar arm about +Z on a grounded base: Shoulder at the origin, Upper 60 long, Elbow, Fore
/// 40 long, and with `hand` a Wrist and Hand 20 long, all along +X at 0°. Elbow starts at `elbow`°.
fn arm(hand: bool, elbow: f64) -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Upper", [30.0, -1.0, -1.0]);
    part(&mut s, "Fore", [80.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "revolute", "Shoulder", "Base", "Upper", Vec3::ZERO, Vec3::Z);
    pin(&mut s, "revolute", "Elbow", "Upper", "Fore", Vec3::new(60.0, 0.0, 0.0), Vec3::Z);
    if hand {
        part(&mut s, "Hand", [110.0, -1.0, -1.0]);
        pin(&mut s, "revolute", "Wrist", "Fore", "Hand", Vec3::new(100.0, 0.0, 0.0), Vec3::Z);
    }
    run(&mut s, "joint.drive", json!({"joint": "Elbow", "value": elbow}));
    s
}

/// A joint's first value as `joint.list` gives it (degrees for an angle).
fn value(s: &mut Session, joint: &str) -> f64 {
    let l = run(s, "joint.list", json!({"quiet": true}));
    l["joints"]
        .as_array()
        .and_then(|js| js.iter().find(|j| j["name"] == joint))
        .map_or(f64::NAN, |j| j["values"][0]["value"].as_f64().unwrap_or(f64::NAN))
}

/// `joint.reach` of the occurrence's point `local` (its own coordinates).
fn reach(s: &mut Session, occurrence: &str, local: Vec3, mut p: Value) -> Value {
    p["occurrence"] = json!(occurrence);
    p["at"] = pt(place(s, occurrence, local));
    run(s, "joint.reach", p)
}

fn pt(v: Vec3) -> Value {
    json!([v.x, v.y, v.z])
}

fn got(r: &Value) -> Vec3 {
    Vec3::new(r["point"][0].as_f64().unwrap_or(f64::NAN), r["point"][1].as_f64().unwrap_or(f64::NAN), r["point"][2].as_f64().unwrap_or(f64::NAN))
}

/// The two-link arm's closed-form answer for a tip at (x, y), elbow bent the positive way: the
/// shoulder and elbow angles in degrees.
fn two_link(x: f64, y: f64, l1: f64, l2: f64) -> (f64, f64) {
    let c2 = (x * x + y * y - l1 * l1 - l2 * l2) / (2.0 * l1 * l2);
    let t2 = c2.det_acos();
    let t1 = y.det_atan2(x) - (l2 * t2.det_sin()).det_atan2(l1 + l2 * t2.det_cos());
    (t1.to_degrees(), t2.to_degrees())
}

#[test]
fn a_two_link_arm_reaches_its_closed_form_pose() {
    let mut s = arm(false, 30.0);
    let tip = Vec3::new(100.0, 0.0, 0.0);
    let to = Vec3::new(50.0, 50.0, 0.0);
    let r = reach(&mut s, "Fore", tip, json!({"point": pt(to)}));
    assert_eq!(
        (&r["reached"], &r["moved"], &r["stopped_by_limit"], &r["stopped_by_loop"]),
        (&json!(true), &json!(true), &Value::Null, &Value::Null),
        "{r}"
    );
    assert!(r["error_mm"].as_f64().is_some_and(|e| e < 1e-6), "{r}");
    assert!(place(&s, "Fore", tip).dist(to) < 1e-6, "{:?}", place(&s, "Fore", tip));
    let (t1, t2) = two_link(50.0, 50.0, 60.0, 40.0);
    assert!((value(&mut s, "Shoulder") - t1).abs() < 1e-6 && (value(&mut s, "Elbow") - t2).abs() < 1e-6, "{r}");
    assert_eq!(r["values"].as_array().map(Vec::len), Some(2), "{r}");
    // Already there, a reach moves nothing and adds no undo step.
    let steps = s.undo.len();
    let r = reach(&mut s, "Fore", tip, json!({"point": pt(to)}));
    assert_eq!((&r["reached"], &r["moved"], s.undo.len()), (&json!(true), &json!(false), steps), "{r}");
    // One undo step puts it back.
    run(&mut s, "edit.undo", json!({}));
    assert!((value(&mut s, "Elbow") - 30.0).abs() < 1e-9 && value(&mut s, "Shoulder").abs() < 1e-9);
}

/// A three-link arm puts its tip on the point and its hand along the axis given: the wrist is
/// then the two-link answer, and the hand's turn makes up the rest.
#[test]
fn a_three_link_arm_reaches_a_point_and_an_axis() {
    let mut s = arm(true, 30.0);
    let tip = Vec3::new(120.0, 0.0, 0.0);
    // The hand's length, along its own X: at 30° in the world now (the elbow's turn).
    let along = place(&s, "Hand", tip) - place(&s, "Hand", Vec3::new(100.0, 0.0, 0.0));
    let r = reach(&mut s, "Hand", tip, json!({"point": [50, 50, 0], "z": [0, 1, 0], "axis": pt(along)}));
    assert_eq!(r["reached"], true, "{r}");
    assert!(r["error_deg"].as_f64().is_some_and(|e| e < 1e-6), "{r}");
    let (t1, t2) = two_link(50.0, 30.0, 60.0, 40.0);
    let t3 = 90.0 - t1 - t2;
    for (joint, want) in [("Shoulder", t1), ("Elbow", t2), ("Wrist", t3)] {
        assert!((value(&mut s, joint) - want).abs() < 1e-6, "{joint}: {} wants {want}: {r}", value(&mut s, joint));
    }
}

#[test]
fn out_of_reach_the_arm_points_at_the_target() {
    let tip = Vec3::new(100.0, 0.0, 0.0);
    // 150 mm away: the arm stretches toward it, 50 mm short.
    let mut s = arm(false, 30.0);
    let r = reach(&mut s, "Fore", tip, json!({"point": [-90, 120, 0]}));
    assert_eq!(
        (&r["reached"], &r["moved"], &r["stopped_by_limit"], &r["stopped_by_loop"]),
        (&json!(false), &json!(true), &Value::Null, &Value::Null),
        "{r}"
    );
    assert!(r["error_mm"].as_f64().is_some_and(|e| (e - 50.0).abs() < 1e-3), "{r}");
    assert!(got(&r).dist(Vec3::new(-60.0, 80.0, 0.0)) < 1e-2, "{r}");
    assert!(place(&s, "Fore", tip).dist(got(&r)) < 1e-9, "{r}");
    // Out of its plane: the nearest is the point under the target.
    let mut s = arm(false, 30.0);
    let r = reach(&mut s, "Fore", tip, json!({"point": [50, 50, 30]}));
    assert_eq!(r["reached"], false, "{r}");
    assert!(r["error_mm"].as_f64().is_some_and(|e| (e - 30.0).abs() < 1e-6), "{r}");
    assert!(got(&r).dist(Vec3::new(50.0, 50.0, 0.0)) < 1e-6, "{r}");
}

/// A drag's frames settle where the full reach does, without working out what stopped it.
#[test]
fn drag_frames_settle_where_the_reach_does_and_leave_out_the_report() {
    use solidcraft_doc::joints::{Reach, reach as full, reach_frame};
    let mut s = arm(false, 10.0);
    run(&mut s, "joint.limits", json!({"joint": "Elbow", "min": -30, "max": 30}));
    let st = s.model.state();
    let r = Reach {
        occurrence: occ(&s, "Fore"),
        point: Vec3::new(100.0, 0.0, 0.0),
        to: Vec3::new(50.0, 50.0, 0.0),
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    let told = full(&s.doc, &st, &r).unwrap();
    assert!(!told.limits.is_empty(), "{told:?}");
    let mut carry = solidcraft_doc::joints::FrameCarry::default();
    let frame = reach_frame(&s.doc, &st, &r, &mut carry).unwrap();
    assert!(frame.limits.is_empty() && frame.stopped_by_loop.is_none(), "{frame:?}");
    let mut pose = (*s.doc).clone();
    for _ in 0..30 {
        super::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
    }
    let angle =
        |doc: &solidcraft_doc::Document, joint: &str| doc.assembly.joints.iter().find(|j| j.name == joint).map_or(0.0, |j| j.values[0]).to_degrees();
    let elbow = angle(&pose, "Elbow");
    assert!((elbow - 30.0).abs() < 1e-3, "{elbow}");
    // The whole pose, not the elbow alone: the frames end where the full reach puts the arm.
    let mut full_pose = (*s.doc).clone();
    for (id, q) in &told.values {
        if let Some(j) = full_pose.assembly.joints.iter_mut().find(|j| j.id == *id) {
            j.values.clone_from(q);
        }
    }
    let (shown, reached) = (angle(&pose, "Shoulder"), angle(&full_pose, "Shoulder"));
    assert!((shown - reached).abs() < 0.05, "the frames' shoulder {shown} against the reach's {reached}");
}

/// A lone hinge on a grounded base, its part reaching along +X, and the hinge's joint id.
fn hinge() -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Upper", [30.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "revolute", "Shoulder", "Base", "Upper", Vec3::ZERO, Vec3::Z);
    s
}

/// A hinge dragged by a point near its axis with the pointer three times as far out follows the
/// pointer frame by frame, and the release lands where the last frame showed it. Each frame's
/// few damped tries used to start over from the least damping, which such a pose never steps
/// with: the part stood still until it trailed the pointer by a whole capped step (5 degrees),
/// then jumped.
#[test]
fn a_hinge_follows_a_pointer_far_from_its_axis_frame_by_frame() {
    use solidcraft_doc::joints::{FrameCarry, Reach, reach as full};
    let s = hinge();
    let st = s.model.state();
    let upper = occ(&s, "Upper");
    let at = |degrees: f64| Reach {
        occurrence: upper,
        point: Vec3::new(20.0, 0.0, 0.0),
        to: Vec3::new(60.0 * degrees.to_radians().det_cos(), 60.0 * degrees.to_radians().det_sin(), 0.0),
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    let angle = |doc: &solidcraft_doc::Document| doc.assembly.joints.iter().find(|j| j.name == "Shoulder").map_or(0.0, |j| j.values[0]).to_degrees();
    let mut pose = (*s.doc).clone();
    let mut carry = FrameCarry::default();
    let (mut worst, mut before) = (0.0f64, pose.clone());
    for k in 1..=45 {
        before = pose.clone();
        super::reach_preview(&mut pose, &st, &at(2.0 * f64::from(k)), &mut carry).unwrap();
        // The first frames find the damping; from then on the part is under the pointer.
        if k > 8 {
            worst = worst.max((angle(&pose) - 2.0 * f64::from(k)).abs());
        }
    }
    assert!(worst < 0.5, "the hinge trails the pointer by up to {worst} degrees");
    // The release: the full reach from where the last frame started.
    let told = full(&before, &st, &at(90.0)).unwrap();
    let released = told.values.values().next().and_then(|q| q.first()).map_or(angle(&before), |q| q.to_degrees());
    assert!((released - angle(&pose)).abs() < 0.5, "the release at {released} against the last frame at {}", angle(&pose));
}

/// Two sliders in series, the first limited to 0..300: a frame that pulls the first past its
/// limit ends with it on the limit exactly, from wherever it started, and the second slider goes
/// on following the pointer in the frames after. A value left a rounding short of its limit was
/// not held there and left no room, which cut every later step of both to nothing.
#[test]
fn a_frame_cut_at_a_limit_ends_on_it_and_the_other_values_go_on() {
    use solidcraft_doc::joints::{FrameCarry, Reach};
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Cross", [-1.0, -1.0, 2.0]);
    part(&mut s, "Table", [-1.0, -1.0, 5.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "slider", "X", "Base", "Cross", Vec3::ZERO, Vec3::X);
    pin(&mut s, "slider", "Y", "Cross", "Table", Vec3::ZERO, Vec3::Y);
    run(&mut s, "joint.limits", json!({"joint": "X", "min": 0, "max": 300}));
    let st = s.model.state();
    let table = occ(&s, "Table");
    let value = |doc: &solidcraft_doc::Document, joint: &str| doc.assembly.joints.iter().find(|j| j.name == joint).map_or(f64::NAN, |j| j.values[0]);
    // Which way along X the slider's value falls toward its limit at 0: the way a reach to +10
    // could not go.
    let probe = Reach {
        occurrence: table,
        point: Vec3::ZERO,
        to: Vec3::new(10.0, 0.0, 0.0),
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    let rose = solidcraft_doc::joints::reach(&s.doc, &st, &probe).is_ok_and(|told| told.values.values().any(|q| q.first().is_some_and(|v| *v > 5.0)));
    let toward_zero = if rose { -1.0 } else { 1.0 };
    let (mut short, mut frozen) = (Vec::new(), Vec::new());
    for k in 0..200u32 {
        // X starts somewhere in its travel, each run elsewhere.
        let start = 0.37 + 1.61 * f64::from(k);
        let mut pose = (*s.doc).clone();
        if let Some(j) = pose.assembly.joints.iter_mut().find(|j| j.name == "X") {
            j.values = vec![start];
        }
        let mut carry = FrameCarry::default();
        // Pulled past X's limit at 0 while Y goes to 40, then on to 80, a dozen frames each.
        for frame in 0..24 {
            let y = if frame < 12 { 40.0 } else { 80.0 };
            let to = Vec3::new(toward_zero * (25.0 + 0.01 * f64::from(k)), y, 0.0);
            let r = Reach { occurrence: table, point: Vec3::ZERO, to, axis: None, joints: None, path: Vec::new(), scope: Default::default() };
            super::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
        }
        if value(&pose, "X") != 0.0 {
            short.push((start, value(&pose, "X")));
        }
        if (value(&pose, "Y").abs() - 80.0).abs() > 1e-3 {
            frozen.push((start, value(&pose, "Y")));
        }
    }
    assert!(short.is_empty(), "X left off its limit (its start, where it ended): {short:?}");
    assert!(frozen.is_empty(), "Y stopped following the pointer (X's start, where Y ended): {frozen:?}");
}

/// `from` with contact sets on is refused, and the design is left as it was: the jump to `from`
/// would not be checked for parts passing into each other.
#[test]
fn a_reach_from_given_values_is_refused_with_contact_sets_on() {
    let mut s = hinge();
    let hinge = s.doc.assembly.joints.iter().find(|j| j.name == "Shoulder").map(|j| j.id).expect("the hinge");
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    let doc = s.doc.clone();
    let upper = occ(&s, "Upper");
    let r = s.execute("joint.reach", &json!({"occurrence": upper, "point": [0, 60, 0], "from": [{"joint": hinge, "values": [0.5]}]}));
    let error = r.expect_err("refused").to_string();
    assert!(error.contains("contact sets"), "{error}");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "the design is unchanged");
}

#[test]
fn a_limited_elbow_stops_the_reach_and_says_so() {
    let tip = Vec3::new(100.0, 0.0, 0.0);
    let mut s = arm(false, 10.0);
    run(&mut s, "joint.limits", json!({"joint": "Elbow", "min": -30, "max": 30}));
    let r = reach(&mut s, "Fore", tip, json!({"point": [50, 50, 0]}));
    // The target needs the elbow at 92°: it bends to its limit, and the arm points at the target.
    assert_eq!(r["reached"], false, "{r}");
    assert_eq!(r["stopped_by_limit"], json!([{"joint": "Elbow", "value": "angle", "limit": "max"}]), "{r}");
    assert!((value(&mut s, "Elbow") - 30.0).abs() < 1e-9, "{r}");
    let span = (60f64.det_powi(2) + 40f64.det_powi(2) + 2.0 * 60.0 * 40.0 * 30f64.to_radians().det_cos()).sqrt();
    let d = 50.0 * 2f64.sqrt();
    assert!(r["error_mm"].as_f64().is_some_and(|e| (e - (span - d)).abs() < 1e-4), "{r}");
    // Only the shoulder moves when only it is given: the tip swings on its circle.
    let mut s = arm(false, 30.0);
    let r = reach(&mut s, "Fore", tip, json!({"point": [0, 100, 0], "joints": ["Shoulder"]}));
    let span = (60f64.det_powi(2) + 40f64.det_powi(2) + 2.0 * 60.0 * 40.0 * 30f64.to_radians().det_cos()).sqrt();
    assert!(r["error_mm"].as_f64().is_some_and(|e| (e - (100.0 - span)).abs() < 1e-4), "{r}");
    assert!((value(&mut s, "Elbow") - 30.0).abs() < 1e-12, "{r}");
}

/// #19760: the folding cube toy (`cube_ring`) with one pin of hinge 8 taken out, a plate dragged
/// past where its pins' limits let it go. Each step pushed the pins at their limits and was cut
/// back to them, so the reach crept along a limit in steps that each gained a little, until its
/// work ran out: about half a second for every frame of a drag. Solved with those pins held at
/// their limits, it settles in a few steps where the limits leave it closest, and reaching again
/// for the same point gets no closer.
#[test]
fn a_reach_held_at_a_limit_settles_quickly() {
    let mut s = cube_ring(&[30, 31]);
    let plate = occ(&s, "H4");
    let at = Vec3::new(-36.672, -2.706, 14.855);
    for k in [1.0, 2.0] {
        let to = Vec3::new(at.x, at.y + 2.0 * k, at.z + 1.5 * k);
        let ask =
            solidcraft_doc::joints::Reach { occurrence: plate, point: at, to, axis: None, joints: None, path: Vec::new(), scope: Default::default() };
        let st = s.model.state();
        let first = solidcraft_doc::joints::reach(&s.doc, &st, &ask).unwrap_or_default();
        // A tenth of the 200 000 placements one solve may spend; the crawl spent all of them.
        assert!(first.work < 20_000, "frame {k}: {} placements", first.work);
        let r = run(&mut s, "joint.reach", json!({"occurrence": "H4", "at": pt(at), "point": pt(to)}));
        let miss = r["error_mm"].as_f64().unwrap_or(f64::NAN);
        assert_eq!(r["reached"], false, "frame {k}: {r}");
        let again = run(&mut s, "joint.reach", json!({"occurrence": "H4", "at": pt(at), "point": pt(to)}));
        let closer = miss - again["error_mm"].as_f64().unwrap_or(f64::NAN);
        assert!(closer < 1e-6, "frame {k}: a second reach got {closer} mm closer: {r} then {again}");
    }
}

/// A linked elbow (elbow = −shoulder, so the forearm keeps pointing along +X) follows the
/// shoulder: the tip moves on a circle about (40, 0), and the reach turns the shoulder only.
#[test]
fn a_linked_joint_follows_the_reach() {
    let tip = Vec3::new(100.0, 0.0, 0.0);
    let mut s = arm(false, 0.0);
    run(&mut s, "joint.motion_link", json!({"a": "Shoulder", "b": "Elbow", "ratio": -1}));
    let th = 40f64.to_radians();
    let to = json!([40.0 + 60.0 * th.det_cos(), 60.0 * th.det_sin(), 0.0]);
    let r = reach(&mut s, "Fore", tip, json!({"point": to}));
    assert_eq!(r["reached"], true, "{r}");
    assert!((value(&mut s, "Shoulder") - 40.0).abs() < 1e-6 && (value(&mut s, "Elbow") + 40.0).abs() < 1e-6, "{r}");
    // Given only the linked elbow, the reach turns it through its link's source.
    run(&mut s, "edit.undo", json!({}));
    let r = reach(&mut s, "Fore", tip, json!({"point": to, "joints": ["Elbow"]}));
    assert_eq!(r["reached"], true, "{r}");
    assert!((value(&mut s, "Shoulder") - 40.0).abs() < 1e-6, "{r}");
    // The elbow held at its own limit by the link stops the reach, and is named.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "joint.limits", json!({"joint": "Elbow", "min": -30, "max": 30}));
    let r = reach(&mut s, "Fore", tip, json!({"point": to}));
    assert_eq!(r["reached"], false, "{r}");
    assert!(r["stopped_by_limit"].as_array().is_some_and(|l| l.contains(&json!({"joint": "Elbow", "value": "angle", "limit": "min"}))), "{r}");
}

/// A target straight across the pivot from the point (where the misses don't change to first
/// order) is still reached: the arm turns half round, the way its limits leave open.
#[test]
fn a_target_across_the_pivot_is_reached() {
    let tip = Vec3::new(100.0, 0.0, 0.0);
    for (limits, want) in [(None, None), (Some([-180, 0]), Some(-180.0)), (Some([0, 180]), Some(180.0))] {
        let mut s = arm(false, 0.0);
        if let Some([min, max]) = limits {
            run(&mut s, "joint.limits", json!({"joint": "Shoulder", "min": min, "max": max}));
        }
        let r = reach(&mut s, "Fore", tip, json!({"point": [-100, 0, 0], "joints": ["Shoulder"]}));
        assert_eq!(r["reached"], true, "{limits:?}: {r}");
        let got = value(&mut s, "Shoulder");
        assert!((got.abs() - 180.0).abs() < 1e-6 && want.is_none_or(|w| (got - w).abs() < 1e-6), "{limits:?}: {got}");
    }
}

/// A loop that only closes again after a full turn of a value geared up from the arm's (a joint
/// between two grounded parts, linked 36:1 to the shoulder) holds the arm: a step of a tenth of a
/// turn would close it at both ends, but not on the way.
#[test]
fn a_loop_geared_up_from_the_chain_holds_it() {
    let tip = Vec3::new(100.0, 0.0, 0.0);
    let mut s = arm(false, 0.0);
    part(&mut s, "Lock", [-1.0, 5.0, -1.0]);
    let lock = occ(&s, "Lock");
    run(&mut s, "occurrence.ground", json!({"occurrence": lock, "grounded": true}));
    pin(&mut s, "revolute", "Lock", "Base", "Lock", Vec3::ZERO, Vec3::Z);
    run(&mut s, "joint.motion_link", json!({"a": "Shoulder", "b": "Lock", "ratio": 36}));
    let r = reach(&mut s, "Fore", tip, json!({"point": [0, 1e6, 0], "joints": ["Shoulder"]}));
    assert_eq!((&r["reached"], &r["stopped_by_loop"]), (&json!(false), &json!({"joint": "Lock"})), "{r}");
    assert!(value(&mut s, "Shoulder").abs() < 1e-6, "{r}");
    // Geared up so far that even the small kick off a target straight across the pivot would turn
    // the loop a whole turn: it holds too.
    run(&mut s, "joint.delete", json!({"link": 0}));
    run(&mut s, "joint.motion_link", json!({"a": "Shoulder", "b": "Lock", "ratio": 36000}));
    let r = reach(&mut s, "Fore", tip, json!({"point": [-100, 0, 0], "joints": ["Shoulder"]}));
    assert_eq!(r["reached"], false, "{r}");
    assert!(value(&mut s, "Shoulder").abs() < 1e-6, "{r}");
}

/// A planar joint far from the point turns it and slides the long way round, and the answer
/// gives the values as joint.list does.
#[test]
fn a_planar_joint_far_from_the_point_turns_and_slides() {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Puck", [99.0, -1.0, 2.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "planar", "Table", "Base", "Puck", Vec3::ZERO, Vec3::Z);
    let r = reach(&mut s, "Puck", Vec3::new(100.0, 0.0, 0.0), json!({"point": [100, 0, 0], "z": [0, 1, 0], "axis": [1, 0, 0]}));
    assert_eq!(r["reached"], true, "{r}");
    let l = run(&mut s, "joint.list", json!({"quiet": true}));
    let listed = l["joints"].as_array().and_then(|js| js.iter().find(|j| j["name"] == "Table")).map(|j| j["values"].clone());
    assert_eq!(Some(r["values"][0]["values"].clone()), listed, "{r}");
    assert!((r["values"][0]["values"][2]["value"].as_f64().unwrap_or(f64::NAN) - 90.0).abs() < 1e-6, "{r}");
}

/// A slider on its own (a chain with no size) still travels the whole way.
#[test]
fn a_lone_slider_travels_all_the_way() {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Ram", [-1.0, -1.0, 2.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "slider", "Rail", "Base", "Ram", Vec3::ZERO, Vec3::Z);
    let r = reach(&mut s, "Ram", Vec3::ZERO, json!({"point": [0, 0, 100]}));
    assert_eq!(r["reached"], true, "{r}");
    assert!((value(&mut s, "Rail") - 100.0).abs() < 1e-6, "{r}");
    // However far.
    let r = reach(&mut s, "Ram", Vec3::ZERO, json!({"point": [0, 0, 3e7]}));
    assert_eq!(r["reached"], true, "{r}");
    // A limit on it is named whatever the chain's size.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": -50, "max": 100}));
    let r = reach(&mut s, "Ram", Vec3::ZERO, json!({"point": [0, 0, 1e6]}));
    assert_eq!(r["stopped_by_limit"], json!([{"joint": "Rail", "value": "distance", "limit": "max"}]), "{r}");
    // And a reach of a thousandth of a millimetre still moves it.
    let r = reach(&mut s, "Ram", Vec3::ZERO, json!({"point": [0, 0, 99.999]}));
    assert_eq!((&r["reached"], &r["moved"]), (&json!(true), &json!(true)), "{r}");
}

/// A ball joint at rest tilts toward a small nudge in any direction, not only along its pitch
/// (#12873): its yaw and roll turn about the same axis at pitch 0, so a solve over those angles
/// can't tilt it the other way. It tilts the least way there, without spinning about its axis, and
/// a pitch limit still holds it, with the limit named.
#[test]
fn a_ball_joint_at_rest_tilts_every_way() {
    let tip = Vec3::new(0.0, 0.0, 21.0);
    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (0.7, -0.7)] {
        let mut s = Session::default();
        part(&mut s, "Socket", [-1.0, -1.0, -3.0]);
        part(&mut s, "Stick", [-1.0, -1.0, 20.0]);
        let socket = occ(&s, "Socket");
        run(&mut s, "occurrence.ground", json!({"occurrence": socket, "grounded": true}));
        pin(&mut s, "ball", "Ball", "Socket", "Stick", Vec3::ZERO, Vec3::Z);
        // A point 1 mm across, on the tip's sphere about the joint.
        let off = Vec3::new(dx, dy, 21.0);
        let to = off * (21.0 / off.len());
        let r = reach(&mut s, "Stick", tip, json!({"point": pt(to)}));
        assert_eq!((&r["reached"], &r["moved"]), (&json!(true), &json!(true)), "toward ({dx}, {dy}): {r}");
        assert!(place(&s, "Stick", tip).dist(to) < 1e-6, "toward ({dx}, {dy}): {:?}", place(&s, "Stick", tip));
        // The least turn: a point off the axis moves about as far as the tip, not round it.
        let side = Vec3::new(10.0, 0.0, 21.0);
        assert!(place(&s, "Stick", side).dist(side) < 1.5, "toward ({dx}, {dy}) it spun: {:?}", place(&s, "Stick", side));
    }
    // A cone of 10°: a target 30° over stops at the limit, toward it, and names it.
    let mut s = Session::default();
    part(&mut s, "Socket", [-1.0, -1.0, -3.0]);
    part(&mut s, "Stick", [-1.0, -1.0, 20.0]);
    let socket = occ(&s, "Socket");
    run(&mut s, "occurrence.ground", json!({"occurrence": socket, "grounded": true}));
    pin(&mut s, "ball", "Ball", "Socket", "Stick", Vec3::ZERO, Vec3::Z);
    run(&mut s, "joint.limits", json!({"joint": "Ball", "index": 1, "min": -10, "max": 10}));
    let a = 30f64.to_radians();
    let r = reach(&mut s, "Stick", tip, json!({"point": [21.0 * a.det_sin(), 0.0, 21.0 * a.det_cos()]}));
    assert_eq!(r["reached"], false, "{r}");
    let at = place(&s, "Stick", tip);
    assert!((at.z / 21.0).det_acos().to_degrees() - 10.0 < 1e-6 && at.x > 0.0 && at.y.abs() < 1e-6, "{at:?} {r}");
    assert_eq!(r["stopped_by_limit"][0]["joint"], "Ball", "{r}");
}

/// #25705: a ball joint dragged along its pitch cone limit must not creep with the pointer still,
/// must keep solver damping modest, must land where a full reach agrees on release, and must leave
/// the cone cleanly when the pointer pulls back inside.
#[test]
fn a_ball_held_on_its_cone_follows_the_pointer_and_stops_with_it() {
    use solidcraft_doc::joints::{FrameCarry, Reach, reach as full};

    let mut s = Session::default();
    part(&mut s, "Socket", [-1.0, -1.0, -3.0]);
    part(&mut s, "Stick", [-1.0, -1.0, 20.0]);
    let socket = occ(&s, "Socket");
    run(&mut s, "occurrence.ground", json!({"occurrence": socket, "grounded": true}));
    pin(&mut s, "ball", "Ball", "Socket", "Stick", Vec3::ZERO, Vec3::Z);
    run(&mut s, "joint.limits", json!({"joint": "Ball", "index": 1, "min": -28, "max": 28}));
    let st = s.model.state();
    let stick = occ(&s, "Stick");
    let grab = Vec3::new(-4.0, -10.0, 3.0);
    let at = |t: f64| Reach {
        occurrence: stick,
        point: grab,
        to: grab + Vec3::new(15.0, 0.0, 15.0) * t,
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    let held = |doc: &solidcraft_doc::Document| solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(doc, stick), grab);
    let pitch = |doc: &solidcraft_doc::Document| doc.assembly.joints.iter().find(|j| j.name == "Ball").map_or(f64::NAN, |j| j.values[1].to_degrees());

    let (mut pose, mut carry) = ((*s.doc).clone(), FrameCarry::default());
    let (mut crept, mut on_edge) = (Vec::new(), 0);
    for k in 1..=40 {
        let r = at(f64::from(k) / 40.0);
        for _ in 0..4 {
            super::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
        }
        let before = held(&pose);
        super::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
        let moved = held(&pose).dist(before);
        if moved > 1e-6 {
            crept.push((k, moved));
        }
        if (pitch(&pose).abs() - 28.0).abs() < 1e-9 {
            on_edge += 1;
        }
    }
    assert!(on_edge > 10, "the drag must run along the cone's edge: {on_edge} frames there");
    assert!(crept.is_empty(), "with the pointer still the part crept on (pointer step, mm): {crept:?}");
    let told = full(&pose, &st, &at(1.0)).unwrap();
    let shown = pose.assembly.joints.iter().find(|j| j.name == "Ball").map(|j| j.values.clone()).unwrap_or_default();
    let off = told.values.values().flat_map(|q| q.iter().zip(&shown).map(|(a, b)| (a - b).abs().to_degrees())).fold(0.0, f64::max);
    assert!(off < 1e-3, "the full reach moves the ball {off}° further than the frames");

    // Pulling back to the original point must release from the cone cleanly.
    let home = at(0.0);
    for _ in 0..10 {
        super::reach_preview(&mut pose, &st, &home, &mut carry).unwrap();
    }
    assert!(pitch(&pose).abs() < 20.0, "ball stayed stuck on cone after pulling back inside: {}°", pitch(&pose));
}

/// The four-bar's rocker reaches a point on its swing, the crank and coupler following with the
/// loop closed; past its toggle position it stops there, and the loop is named.
#[test]
fn a_four_bar_reaches_with_its_rocker() {
    let (mut s, _, q0) = four_bar();
    let o4 = Vec3::new(45.0, 0.0, 0.0);
    let start = q0.y.det_atan2(q0.x - 45.0);
    let swing = |deg: f64| o4 + Vec3::new((start + deg.to_radians()).det_cos(), (start + deg.to_radians()).det_sin(), 0.0) * 40.0;
    let r = run(&mut s, "joint.reach", json!({"occurrence": "Rocker", "at": pt(q0), "point": pt(swing(-10.0))}));
    assert_eq!((&r["reached"], &r["stopped_by_loop"]), (&json!(true), &Value::Null), "{r}");
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    assert!(place(&s, "Rocker", q0).dist(swing(-10.0)) < 1e-6 && place(&s, "Coupler", q0).dist(swing(-10.0)) < 1e-6, "{r}");
    // The crank turned to where the loop closes with the rocker there (its pin on the coupler's circle).
    let th = (90.0 + value(&mut s, "Crank")).to_radians();
    let crank_pin = Vec3::new(20.0 * th.det_cos(), 20.0 * th.det_sin(), 0.0);
    assert!((crank_pin.dist(swing(-10.0)) - 50.0).abs() < 1e-6 && place(&s, "Coupler", Vec3::new(0.0, 20.0, 0.0)).dist(crank_pin) < 1e-6, "{r}");
    // Past its toggle position (|Q| = 30) the loop stops it there.
    let (mut s, _, q0) = four_bar();
    let r = run(&mut s, "joint.reach", json!({"occurrence": "Rocker", "at": pt(q0), "point": pt(swing(100.0))}));
    assert_eq!((&r["reached"], &r["stopped_by_loop"]), (&json!(false), &json!({"joint": "Rocker pin"})), "{r}");
    // Its joints have no limits, so none is named.
    assert_eq!(r["stopped_by_limit"], Value::Null, "{r}");
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    let limit = ((900.0f64 - 3625.0) / 3600.0).det_acos().to_degrees() - start.to_degrees();
    let at = value(&mut s, "Rocker");
    assert!(at > limit - 0.5 && at <= limit + 1e-6, "stopped at {at}°, the toggle is at {limit}°: {r}");
    let [m1, m2] = meet(o4, 40.0, Vec3::ZERO, 30.0);
    assert!(place(&s, "Rocker", q0).dist(m1).min(place(&s, "Rocker", q0).dist(m2)) < 0.5, "{r}");
}

#[test]
fn reach_refuses_bad_params_and_says_why_nothing_moves() {
    let mut s = arm(false, 30.0);
    for bad in [
        json!({"occurrence": "Fore"}),
        json!({"occurrence": "Nope", "point": [0, 0, 0]}),
        json!({"occurrence": "Fore", "point": [1e300, 0, 0]}),
        json!({"occurrence": "Fore", "point": [0, 0, "x"]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "z": [0, 0, 0]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "axis": [1, 0, 0]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "joints": "Elbow"}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "joints": ["Nope"]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "at": [f64::MAX, 0, 0]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "from": {"joint": "Elbow", "values": [10]}}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "from": [{"joint": "Nope", "values": [10]}]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "from": [{"joint": "Elbow", "values": [10, 20]}]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "from": [{"joint": "Elbow", "values": ["x"]}]}),
        // A value that is no number beside one that is: not passed over to leave the number that fits.
        json!({"occurrence": "Fore", "point": [0, 0, 0], "from": [{"joint": "Elbow", "values": [10, "x"]}]}),
        json!({"occurrence": "Fore", "point": [0, 0, 0], "from": [{"joint": "Elbow", "values": [1e9]}]}),
    ] {
        assert!(s.execute("joint.reach", &bad).is_err(), "{bad}");
    }
    // A grounded part, a part no joint places, and joints that don't move it: nothing moves, and
    // the answer says why.
    part(&mut s, "Loose", [200.0, 0.0, 0.0]);
    for (p, why) in [
        (json!({"occurrence": "Base", "point": [5, 5, 5]}), "fixed in place"),
        (json!({"occurrence": "Loose", "point": [5, 5, 5]}), "not connected"),
        (json!({"occurrence": "Upper", "point": [5, 5, 5], "joints": ["Elbow"]}), "none of the joints given"),
    ] {
        let r = run(&mut s, "joint.reach", p.clone());
        assert_eq!((&r["reached"], &r["moved"]), (&json!(false), &json!(false)), "{p}: {r}");
        assert!(r["reason"].as_str().is_some_and(|w| w.contains(why)), "{p}: {r}");
    }
}

/// Reach still publishes fresh full diagnostics after a lightweight refresh, including stationary
/// mouse frames, loop-limited targets and undo/redo. Full analysis runs once only when requested.
#[test]
fn reach_preserves_full_diagnostics_without_repeating_dof_analysis() {
    let (mut s, _, q0) = four_bar();
    let o4 = Vec3::new(45.0, 0.0, 0.0);
    let start = q0.y.det_atan2(q0.x - 45.0);
    for (angle, quiet) in [(-10.0_f64, false), (-5.0, true), (-5.0, true), (100.0, false)] {
        let a = start + angle.to_radians();
        let to = o4 + Vec3::new(40.0 * a.det_cos(), 40.0 * a.det_sin(), 0.0);
        super::solve_counts::take();
        let r = reach(&mut s, "Rocker", q0, json!({"point":pt(to), "continuous":true, "quiet":quiet}));
        assert_eq!(super::solve_counts::take().1, usize::from(!quiet));
        assert_eq!(r["reached"], angle != 100.0, "{r}");
        assert_eq!(r["stopped_by_loop"].is_object(), angle == 100.0, "{r}");
        let expected = super::sol_json(&solidcraft_doc::joints::solve(&s.doc, &s.model.state()), &json!({"quiet":quiet}));
        for key in ["dof", "fixed", "errors", "conflicts"] {
            assert_eq!(r.get(key), expected.get(key), "{key}: {r}");
        }
        let listed = run(&mut s, "joint.list", json!({}));
        let full = super::sol_json(&solidcraft_doc::joints::solve(&s.doc, &s.model.state()), &json!({}));
        assert_eq!(listed["dof"], full["dof"]);
    }
    for command in ["edit.undo", "edit.redo"] {
        run(&mut s, command, json!({}));
        let full = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        assert!(full.conflicts.is_empty() && full.errors.is_empty());
        for part in ["Crank", "Coupler", "Rocker"] {
            assert_eq!(full.dof.get(&occ(&s, part)), Some(&1), "{command}: {part}");
        }
    }
}

/// A joint drag frame (a quiet, continuous reach) solves the joints once and does not walk every
/// feature again to pin body names: the refresh after it keeps the reach's own solve, and the
/// pinning pass finds the features and the model as it left them (#6325). A body made after the
/// frames is still pinned, and so is a renamed one.
#[test]
fn reach_frames_solve_once_and_skip_body_name_pinning() {
    let (mut s, _, q0) = four_bar();
    let o4 = Vec3::new(45.0, 0.0, 0.0);
    let start = q0.y.det_atan2(q0.x - 45.0);
    let passes = s.body_name_passes;
    for angle in [-4.0_f64, -8.0, -12.0] {
        let a = start + angle.to_radians();
        let to = o4 + Vec3::new(40.0 * a.det_cos(), 40.0 * a.det_sin(), 0.0);
        let evaluations = s.evaluations;
        super::solve_counts::take();
        let r = reach(&mut s, "Rocker", q0, json!({"point":pt(to), "continuous":true, "quiet":true}));
        assert_eq!((&r["reached"], &r["moved"]), (&json!(true), &json!(true)), "{r}");
        assert_eq!(s.evaluations, evaluations, "a placement change keeps the model");
        assert_eq!(super::solve_counts::take(), (1, 0), "the refresh keeps the reach's solve");
        assert_eq!(s.body_name_passes, passes, "nothing new to pin");
        // The kept solve is the one a fresh solve gives.
        let full = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        let mut next = (*s.doc).clone();
        next.apply_joint_solution(&full);
        for part in ["Crank", "Coupler", "Rocker"] {
            let at = |d: &solidcraft_doc::Document| solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(d, occ(&s, part)), q0);
            assert!(at(&s.doc).dist(at(&next)) < 1e-9, "{angle}°: {part} is where a new solve puts it");
        }
    }
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "name": "Late"}));
    assert_eq!(s.body_name_passes, passes + 1);
    let late = s.doc.find_feature("Late").map(|f| f.body_names.clone()).unwrap_or_default();
    assert_eq!(late.len(), 1, "the new body's name is pinned: {late:?}");
    assert!(s.doc.reserved_body_names.contains(&late[0]), "{late:?}");
    run(&mut s, "body.rename", json!({"body": late[0].clone(), "name": "Renamed"}));
    assert_eq!(s.doc.find_feature("Late").map(|f| f.body_names.clone()), Some(vec!["Renamed".to_string()]));
    assert!(s.model.state().body("Renamed").is_some());
}

/// A drag's frame that jumps past a limit on a closed loop ends on the limit, not short of it:
/// the part must show how far it goes while it is held.
#[test]
fn a_drag_frame_past_a_limit_on_a_closed_loop_ends_on_the_limit() {
    let (mut s, _, q0) = four_bar();
    run(&mut s, "joint.limits", json!({"joint": "Rocker", "min": -12, "max": 12}));
    let o4 = Vec3::new(45.0, 0.0, 0.0);
    let start = q0.y.det_atan2(q0.x - 45.0);
    let rocker = occ(&s, "Rocker");
    let local = solidcraft_doc::apply_point(&solidcraft_doc::mat_inverse(&solidcraft_doc::joints::occurrence_world(&s.doc, rocker)).unwrap(), q0);
    let st = s.model.state();
    let mut pose = (*s.doc).clone();
    let mut carry = solidcraft_doc::joints::FrameCarry::default();
    for angle in [-6.0_f64, -40.0, -40.0] {
        let a = start + angle.to_radians();
        let to = o4 + Vec3::new(40.0 * a.det_cos(), 40.0 * a.det_sin(), 0.0);
        let r = solidcraft_doc::joints::Reach {
            occurrence: rocker,
            point: local,
            to,
            axis: None,
            joints: None,
            path: Vec::new(),
            scope: Default::default(),
        };
        assert!(super::reach_preview(&mut pose, &st, &r, &mut carry).is_ok());
    }
    let value = pose.assembly.joints.iter().find(|j| j.name == "Rocker").map_or(0.0, |j| j.values[0]).to_degrees();
    assert!((value.abs() - 12.0).abs() < 1e-3, "{value}");
}

/// #6325: a joint drag's frames reach on a copy of the design (`reach_preview`), and its release
/// applies the last one as `joint.reach` from the values that frame started from: the design
/// ends where the frames showed it, closed loop and all, in one undo step.
#[test]
fn a_reach_from_the_last_frames_start_ends_where_the_frames_showed() {
    let (mut s, _, q0) = four_bar();
    let o4 = Vec3::new(45.0, 0.0, 0.0);
    let start = q0.y.det_atan2(q0.x - 45.0);
    let design = s.doc.clone();
    let rocker = occ(&s, "Rocker");
    let local = solidcraft_doc::apply_point(&solidcraft_doc::mat_inverse(&solidcraft_doc::joints::occurrence_world(&s.doc, rocker)).unwrap(), q0);
    let mut pose = (*s.doc).clone();
    let mut carry = solidcraft_doc::joints::FrameCarry::default();
    let mut last = None;
    for angle in [-6.0_f64, -12.0, -18.0] {
        let a = start + angle.to_radians();
        let to = o4 + Vec3::new(40.0 * a.det_cos(), 40.0 * a.det_sin(), 0.0);
        let before = pose.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect();
        let r = solidcraft_doc::joints::Reach {
            occurrence: rocker,
            point: local,
            to,
            axis: None,
            joints: None,
            path: Vec::new(),
            scope: Default::default(),
        };
        assert!(super::reach_preview(&mut pose, &s.model.state(), &r, &mut carry).is_ok());
        last = Some((before, to));
    }
    assert!(std::sync::Arc::ptr_eq(&design, &s.doc), "frames leave the design alone");
    let (before, to) = last.unwrap();
    let from = super::reach_from(&s.doc, &before);
    assert!(from.as_array().is_some_and(|f| !f.is_empty()), "{from}");
    let steps = s.undo.len();
    let r = reach(&mut s, "Rocker", q0, json!({"point": pt(to), "quiet": true, "continuous": true, "from": from}));
    assert_eq!((&r["reached"], &r["moved"]), (&json!(true), &json!(true)), "{r}");
    assert_eq!(s.undo.len(), steps + 1);
    for part in ["Crank", "Coupler", "Rocker"] {
        let at = |d: &solidcraft_doc::Document| solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(d, occ(&s, part)), q0);
        assert!(at(&s.doc).dist(at(&pose)) < 1e-6, "{part}: {:?} vs the frame's {:?}", at(&s.doc), at(&pose));
    }
    for j in &s.doc.assembly.joints {
        let shown = pose.assembly.joints.iter().find(|k| k.id == j.id).map(|k| k.values.clone()).unwrap_or_default();
        assert!(j.values.iter().zip(&shown).all(|(a, b)| (a - b).abs() < 1e-6), "{}: {:?} vs {shown:?}", j.name, j.values);
    }
}

/// A part kept at the mirror image of a dragged part follows it in the drag's shown frames, as it
/// does when the drag is let go: the hinge's part turns a quarter turn, and its image across YZ
/// turns with it in the frame a joint drag shows (`reach_preview`) and in the one a joint handle
/// drag shows (`drive_preview`). The frames used to leave the image where it was, and the release
/// then jumped it to the other side.
#[test]
fn a_mirror_image_follows_its_part_in_a_joint_drags_frames() {
    let mut s = hinge();
    let r = run(&mut s, "component.mirror", json!({"components": ["Upper"], "plane": "YZ"}));
    let image = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let st = s.model.state();
    let (upper, shoulder) = (occ(&s, "Upper"), s.doc.assembly.joints[0].id);
    // The image's corner, (-31, 1, 1) before the turn: the part's (31, 1, 1) reflected.
    let corner = |doc: &solidcraft_doc::Document| place_in(doc, image, Vec3::new(31.0, 1.0, 1.0));
    let start = corner(&s.doc);
    let to = Vec3::new(0.0, 20.0, 0.0);
    let mut pose = (*s.doc).clone();
    let mut carry = solidcraft_doc::joints::FrameCarry::default();
    let r = solidcraft_doc::joints::Reach {
        occurrence: upper,
        point: Vec3::new(20.0, 0.0, 0.0),
        to,
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    for _ in 0..60 {
        super::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
    }
    let mut driven = (*s.doc).clone();
    super::drive_preview(&mut driven, &st, shoulder, 0, std::f64::consts::FRAC_PI_2);
    // Let go: the design turns as each drag's frames showed it.
    let mut handle = s.scratch();
    run(&mut handle, "joint.drive", json!({"joint": shoulder, "value": 90}));
    reach(&mut s, "Upper", Vec3::new(20.0, 0.0, 0.0), json!({"point": pt(to)}));
    for (what, shown, design) in [("joint drag", corner(&pose), &s.doc), ("joint handle drag", corner(&driven), &handle.doc)] {
        let applied = corner(design);
        assert!(applied.dist(start) > 10.0, "{what}: the image moved on the design, {start:?} to {applied:?}");
        assert!(shown.dist(applied) < 1e-3, "{what}: the frame shows the image at {shown:?}, the design has it at {applied:?}");
    }
}

/// The copy a Pattern made of a part, and a part jointed to that copy, go with the part in a drag's shown
/// frames, as they do when the drag is let go: a pin on a sliding plug, its copy 30 mm along Y, and a cap
/// held by the copy. Both in a drag of the plug (`reach_preview`) and in one of the joint's handle
/// (`drive_preview`). The frames used to leave the copy and the cap where they were.
#[test]
fn a_patterned_copy_and_a_part_jointed_to_it_follow_in_a_joint_drags_frames() {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Plug", [10.0, -1.0, -1.0]);
    part(&mut s, "Pin", [10.0, -1.0, 1.0]);
    part(&mut s, "Cap", [10.0, 29.0, 3.0]);
    let (base, plug, pin_part, cap) = (occ(&s, "Base"), occ(&s, "Plug"), occ(&s, "Pin"), occ(&s, "Cap"));
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "slider", "Slide", "Base", "Plug", Vec3::ZERO, Vec3::X);
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": plug, "b": pin_part, "name": "Hold pin"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [0, 1, 0], "count1": 2, "spacing1": "30 mm"}));
    let of_pin = s.doc.find_component("Pin").unwrap();
    let copies: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == of_pin && o.id != pin_part).map(|o| o.id).collect();
    let [copy] = copies.as_slice() else { panic!("one copy of the pin: {copies:?}") };
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": copy, "b": cap, "name": "Hold cap"}));
    let slide = s.doc.assembly.joints.iter().find(|j| j.name == "Slide").unwrap().id;
    let parts = [("plug", plug), ("pin", pin_part), ("copy", *copy), ("cap", cap)];
    let local = Vec3::new(1.0, 2.0, 3.0);
    for by in [5.6, -3.0] {
        let st = s.model.state();
        let r = solidcraft_doc::joints::Reach {
            occurrence: plug,
            point: Vec3::ZERO,
            to: Vec3::new(by, 0.0, 0.0),
            axis: None,
            joints: None,
            path: Vec::new(),
            scope: Default::default(),
        };
        let mut pose = (*s.doc).clone();
        let mut carry = solidcraft_doc::joints::FrameCarry::default();
        for _ in 0..60 {
            super::reach_preview(&mut pose, &st, &r, &mut carry).unwrap();
        }
        let mut driven = (*s.doc).clone();
        super::drive_preview(&mut driven, &st, slide, 0, by);
        // Let go: the design moves as each drag's frames showed it.
        let (mut dragged, mut handle) = (s.scratch(), s.scratch());
        reach(&mut dragged, "Plug", Vec3::ZERO, json!({"point": pt(r.to)}));
        run(&mut handle, "joint.drive", json!({"joint": slide, "value": by}));
        for (what, shown, design) in [("joint drag", &pose, &dragged.doc), ("joint handle drag", &driven, &handle.doc)] {
            for (name, id) in parts {
                let (start, shown, applied) = (place_in(&s.doc, id, local), place_in(shown, id, local), place_in(design, id, local));
                assert!((applied.dist(start) - by.abs()).abs() < 1e-3, "{what} by {by}: the {name} moved on the design, {start:?} to {applied:?}");
                assert!(shown.dist(applied) < 1e-3, "{what} by {by}: the frame shows the {name} at {shown:?}, the design has it at {applied:?}");
            }
        }
    }
}

/// Where the occurrence `id` of `doc` puts its own point `local`.
fn place_in(doc: &solidcraft_doc::Document, id: u64, local: Vec3) -> Vec3 {
    solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(doc, id), local)
}

/// Successive large pointer goals must use the new joint values at every perturbation and
/// solve, keep all loop pins together and preserve mobility reports through undo/redo.
#[test]
fn quarter_turn_reaches_keep_the_four_bar_closed_and_diagnostics_current() {
    let (mut s, p0, q0) = four_bar();
    let ground = place(&s, "Ground", Vec3::ZERO);
    for (i, point) in
        [Vec3::new(-20.0, 0.0, 0.0), Vec3::new(0.0, -20.0, 0.0), Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, 20.0, 0.0)].into_iter().enumerate()
    {
        let r = reach(&mut s, "Crank", p0, json!({"point":pt(point), "continuous":true, "quiet":i % 2 == 0}));
        assert_eq!((&r["reached"], &r["stopped_by_loop"], &r["stopped_by_limit"]), (&json!(true), &Value::Null, &Value::Null), "{r}");
        assert!(place(&s, "Crank", p0).dist(point) < 1e-5, "{r}");
        let rocker = place(&s, "Rocker", q0);
        let [a, b] = meet(point, 50.0, Vec3::new(45.0, 0.0, 0.0), 40.0);
        assert!(rocker.dist(a).min(rocker.dist(b)) < 1e-5, "{r}");
        assert!(place(&s, "Coupler", q0).dist(rocker) < 1e-6, "{r}");
        assert!(place(&s, "Coupler", p0).dist(point) < 1e-5, "{r}");
        assert_eq!(place(&s, "Ground", Vec3::ZERO), ground);
        let full = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        assert!(full.errors.is_empty() && full.conflicts.is_empty(), "{full:?}");
        for part in ["Crank", "Coupler", "Rocker"] {
            assert_eq!(full.dof.get(&occ(&s, part)), Some(&1));
        }
        let steps = s.undo.len();
        let again = reach(&mut s, "Crank", p0, json!({"point":pt(point), "continuous":true, "quiet":true}));
        assert_eq!((&again["reached"], &again["moved"], s.undo.len()), (&json!(true), &json!(false), steps), "{again}");
    }
    for (command, point) in [("edit.undo", Vec3::new(20.0, 0.0, 0.0)), ("edit.redo", p0)] {
        run(&mut s, command, json!({}));
        assert!(place(&s, "Crank", p0).dist(point) < 1e-5, "{command}");
        let full = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        assert!(full.errors.is_empty() && full.conflicts.is_empty(), "{command}: {full:?}");
        for part in ["Crank", "Coupler", "Rocker"] {
            assert_eq!(full.dof.get(&occ(&s, part)), Some(&1));
        }
    }
}

/// A grounded block A and a block B on a slider toward it, 10 mm clear, in one contact set:
/// `contact` turns contact sets on or off. The slider stops 10 mm past the touch.
fn blocks_on_a_rail(contact: bool) -> Session {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    run(&mut s, "joint.limits", json!({"joint": "Rail", "index": 0, "min": -10, "max": 100}));
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    run(&mut s, "contact.enable_sets", json!({"enabled": contact}));
    s
}

/// A drag (joint.reach) stops where a contact set says two parts touch, as joint.drive does, and
/// says so, not the limit further on; with contact sets off it goes on to that limit (#14682).
#[test]
fn a_reach_stops_where_a_contact_set_touches() {
    // B's near face, in its own coordinates; the drag pulls its centre 25 mm toward A, 15 mm past
    // where B touches A.
    let near_face = Vec3::new(20.0, 5.0, 5.0);
    let pull = |s: &mut Session| {
        let from = place(s, "B", Vec3::new(25.0, 5.0, 5.0));
        let to = from - Vec3::new(25.0, 0.0, 0.0);
        reach(s, "B", Vec3::new(25.0, 5.0, 5.0), json!({"point": pt(to)}))
    };
    let mut s = blocks_on_a_rail(true);
    let start = place(&s, "B", near_face).x;
    assert!((start - 20.0).abs() < 1e-6, "B starts 10 mm clear of A: {start}");
    let r = pull(&mut s);
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    assert!(r["stopped_by_limit"].is_null(), "the contact stopped it, not the limit: {r}");
    assert_eq!(r["reached"], false, "{r}");
    let x = place(&s, "B", near_face).x;
    assert!((10.0 - 1e-6..10.0 + 1e-3).contains(&x), "B stops touching A, not through it: its face at x = {x}");
    let collisions = run(&mut s, "contact.check", json!({}));
    assert!(collisions["collisions"].as_array().is_some_and(Vec::is_empty), "{collisions}");
    // Contact sets off: the same drag goes through A, to the slider's limit.
    let mut s = blocks_on_a_rail(false);
    let r = pull(&mut s);
    assert!(r["stopped_by_contact"].is_null(), "{r}");
    assert!(r["stopped_by_limit"].is_array(), "{r}");
    let x = place(&s, "B", near_face).x;
    assert!(x.abs() < 1e-6, "B's face at x = {x}, not at the limit, 0");
}

/// [`blocks_on_a_rail`] with contact sets on and a block C on B: a second slider, "Cross", square
/// to the rail, with C 10 mm off B. C is in no contact set.
fn blocks_on_a_rail_with_a_cross_slide() -> Session {
    let mut s = blocks_on_a_rail(true);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "C"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 20, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [25, 10, 5]}, "b": {"face": [25, 20, 5]}, "name": "Cross"}));
    run(&mut s, "joint.drive", json!({"joint": "Cross", "value": 10}));
    s
}

/// A reach moves every joint of the chain along one path, and a contact stops them all where two
/// parts meet. C is dragged 25 mm toward A and 30 mm along the cross slide: A stops B after
/// 10 mm, as before, and the cross slide, which moves neither A nor B, goes on until C is level
/// with the point. It used to stay where the rail was stopped, half way along, on that reach and
/// on every one after it (#26340).
#[test]
fn a_reach_a_contact_stops_goes_on_with_the_joints_that_move_neither_part() {
    let centre = Vec3::new(25.0, 25.0, 5.0);
    let near_face = Vec3::new(20.0, 5.0, 5.0);
    let mut s = blocks_on_a_rail_with_a_cross_slide();
    let from = place(&s, "C", centre);
    let b = place(&s, "B", near_face).x;
    assert!(
        (from.x - 25.0).abs() < 1e-6 && (from.y - 25.0).abs() < 1e-6 && (b - 20.0).abs() < 1e-6,
        "C starts 10 mm off B, and B 10 mm clear of A: {from:?}, {b}"
    );
    let to = from + Vec3::new(-25.0, 30.0, 0.0);
    for frame in 1..=2 {
        let r = reach(&mut s, "C", centre, json!({"point": pt(to), "continuous": frame > 1}));
        assert!(r["stopped_by_contact"].is_object(), "frame {frame}: A still holds B: {r}");
        let x = place(&s, "B", near_face).x;
        assert!((10.0 - 1e-6..10.0 + 1e-3).contains(&x), "frame {frame}: B stops touching A, not through it: its face at x = {x}");
        let c = place(&s, "C", centre);
        assert!((c.y - to.y).abs() < 1e-3, "frame {frame}: C is level with the point along the cross slide: {c:?}");
        assert!((c.x - 15.0).abs() < 1e-3, "frame {frame}: and 10 mm along the rail, where A stopped B: {c:?}");
        assert!(
            r["error_mm"].as_f64().is_some_and(|e| (e - 15.0).abs() < 1e-3),
            "frame {frame}: 15 mm short of the point, all of it along the rail: {r}"
        );
    }
    let collisions = run(&mut s, "contact.check", json!({}));
    assert!(collisions["collisions"].as_array().is_some_and(Vec::is_empty), "{collisions}");
    // A reach of B itself stops as it did: the rail is its only joint, and it moves B.
    let mut s = blocks_on_a_rail_with_a_cross_slide();
    let at = place(&s, "B", Vec3::new(25.0, 5.0, 5.0));
    let r = reach(&mut s, "B", Vec3::new(25.0, 5.0, 5.0), json!({"point": pt(at - Vec3::new(25.0, 0.0, 0.0))}));
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    let x = place(&s, "B", near_face).x;
    assert!((10.0 - 1e-6..10.0 + 1e-3).contains(&x), "B's face at x = {x}");
    assert!((place(&s, "C", centre).y - 25.0).abs() < 1e-6, "and C rides along with B, no further along the cross slide");
}

/// A quiet frame of a drag that a contact stops, with no joint free to go on (the rail moves B):
/// the step past the contact solves the design the drive left and changes nothing, so the reach
/// ends on that solve rather than solving the same design again. Its reply is a solve's of the
/// design it ends on.
#[test]
fn a_quiet_frame_a_contact_stops_with_no_joint_free_solves_where_it_ends_once() {
    let (centre, near_face) = (Vec3::new(25.0, 5.0, 5.0), Vec3::new(20.0, 5.0, 5.0));
    let mut s = blocks_on_a_rail(true);
    for frame in 1..=2 {
        let from = place(&s, "B", centre);
        let p = json!({"occurrence": "B", "at": pt(from), "point": pt(from - Vec3::new(25.0, 0.0, 0.0)), "continuous": true, "quiet": true});
        super::solve_counts::take();
        super::solve_counts::take_laid();
        let r = run(&mut s, "joint.reach", p);
        let (solves, (_, on_layout)) = (super::solve_counts::take().0, super::solve_counts::take_laid());
        assert!(r["stopped_by_contact"].is_object(), "frame {frame}: {r}");
        let x = place(&s, "B", near_face).x;
        assert!((10.0 - 1e-6..10.0 + 1e-3).contains(&x), "frame {frame}: B stops touching A: its face at x = {x}");
        // Off the drive's layout: the design as the drive left it, and where the rail alone would
        // take B. Not the same design a third time.
        assert_eq!(solves - on_layout, 2, "frame {frame}: {r}");
        let expected = super::sol_json(&solidcraft_doc::joints::solve(&s.doc, &s.model.state()), &json!({"quiet": true}));
        for key in ["fixed", "errors", "conflicts"] {
            assert_eq!(r.get(key), expected.get(key), "frame {frame}, {key}: {r}");
        }
    }
}

/// The same quiet frames try the rail alone on one copy of the design, which they place and read:
/// not on a copy of the session, which copied its design to store the rail's value and again to
/// place it.
#[test]
fn a_quiet_frame_a_contact_stops_tries_a_joint_alone_on_one_copy_of_the_design() {
    let centre = Vec3::new(25.0, 5.0, 5.0);
    let mut s = blocks_on_a_rail(true);
    for frame in 1..=2 {
        let from = place(&s, "B", centre);
        let p = json!({"occurrence": "B", "at": pt(from), "point": pt(from - Vec3::new(25.0, 0.0, 0.0)), "continuous": true, "quiet": true});
        crate::tests::doc_copies::take();
        super::solve_counts::take_copies();
        let r = run(&mut s, "joint.reach", p);
        let copies = crate::tests::doc_copies::take() + super::solve_counts::take_copies();
        assert!(r["stopped_by_contact"].is_object(), "frame {frame}: {r}");
        assert_eq!(copies, COPIES_IN_A_QUIET_FRAME, "frame {frame}: {r}");
    }
}

/// The copies of the design a quiet frame of [`blocks_on_a_rail`] stopped by the contact makes:
/// the reach's own, and one to try the rail alone.
const COPIES_IN_A_QUIET_FRAME: usize = 3;

/// Where a joint tried alone puts the parts, worked out on a copy of the design alone, is where a
/// copy of the session with those values stored and solved has them, to the last bit, and the
/// values the solve leaves are the same: on a rail with a cross slide, the same with the rail's
/// offset an expression, then with limits on the rail that a value tried past them is held to, then
/// with the cross slide's value an expression that a value tried for it goes back to, with the cross slide
/// linked to the rail by an offset that is an expression, and a four-bar, whose loop the solve
/// closes again.
#[test]
fn a_joint_tried_alone_places_the_design_as_a_copy_of_the_session_does() {
    use std::collections::BTreeMap;
    let on_a_copy_of_the_session = |s: &Session, values: &BTreeMap<u64, Vec<f64>>| {
        let mut there = s.scratch();
        for j in &mut there.doc_mut().assembly.joints {
            if let Some(q) = values.get(&j.id) {
                j.values.clone_from(q);
            }
        }
        super::resolve_uncaptured(&mut there, solidcraft_doc::joints::Analysis::Placement);
        there.doc.as_ref().clone()
    };
    let bits = |doc: &solidcraft_doc::Document| {
        let placed: Vec<(Vec<u64>, Vec<u64>)> =
            doc.placements().into_iter().map(|(_, path, at)| (path, at.iter().flatten().map(|x| x.to_bits()).collect())).collect();
        let values: Vec<(u64, Vec<u64>)> = doc.assembly.joints.iter().map(|j| (j.id, j.values.iter().map(|x| x.to_bits()).collect())).collect();
        (placed, values)
    };
    let id = |s: &Session, name: &str| s.doc.assembly.joints.iter().find(|j| j.name == name).map(|j| j.id).unwrap_or_default();
    let check = |s: &Session, tries: &[&[(&str, Vec<f64>)]]| {
        // One layout for all the tries, as a step past a contact shares one.
        let st = s.model.state();
        let mut layout = solidcraft_doc::joints::SharedLayout::new(&st);
        for values in tries {
            let values: BTreeMap<u64, Vec<f64>> = values.iter().map(|(name, q)| (id(s, name), q.clone())).collect();
            let (mine, theirs) = (super::placed_with_values(s, &values, &mut layout), on_a_copy_of_the_session(s, &values));
            assert_eq!(bits(&mine), bits(&theirs), "{values:?}");
        }
    };
    let mut s = blocks_on_a_rail_with_a_cross_slide();
    let slides: [&[(&str, Vec<f64>)]; 4] =
        [&[("Rail", vec![0.0])], &[("Rail", vec![-3.25])], &[("Cross", vec![17.5])], &[("Rail", vec![4.0]), ("Cross", vec![-2.0])]];
    check(&s, &slides);
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "1.5 mm"}));
    run(&mut s, "joint.edit", json!({"joint": "Rail", "offset": "gap"}));
    check(&s, &slides);
    // Limits on the rail, which has an expression: a value tried past them is held to them.
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": -2, "max": 2}));
    check(&s, &slides);
    // The cross slide's value set by an expression (as a captured position sets one): a value tried
    // for it goes back to the expression's.
    for j in s.doc_mut().assembly.joints.iter_mut().filter(|j| j.name == "Cross") {
        j.exprs.set_value(0, Some("gap * 4".into()));
    }
    super::resolve_uncaptured(&mut s, solidcraft_doc::joints::Analysis::Placement);
    check(&s, &slides);
    // The cross slide linked to the rail by an offset given as an expression, the offset stored
    // another than the expression's: both work it out again before they solve.
    let mut s = blocks_on_a_rail_with_a_cross_slide();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "1.5 mm"}));
    run(&mut s, "joint.motion_link", json!({"a": "Rail", "b": "Cross", "ratio": 1, "offset": "gap"}));
    for l in &mut s.doc_mut().assembly.links {
        l.offset = 40.0;
    }
    check(&s, &slides);
    let (s, _, _) = four_bar();
    let turns: [&[(&str, Vec<f64>)]; 3] = [&[("Crank", vec![0.3])], &[("Crank", vec![-1.1])], &[("Rocker", vec![0.2])]];
    check(&s, &turns);
}

/// The same quiet frames with a joint free to go on (the cross slide moves neither A nor B): the
/// second drive still runs and C still ends level with the point, 10 mm along the rail. On the
/// next frame the cross slide is already there: only the reach's own drive runs.
#[test]
fn a_quiet_frame_a_contact_stops_still_drives_the_joint_free_to_go_on() {
    let centre = Vec3::new(25.0, 25.0, 5.0);
    let mut s = blocks_on_a_rail_with_a_cross_slide();
    let to = place(&s, "C", centre) + Vec3::new(-25.0, 30.0, 0.0);
    for frame in 1..=2 {
        let drives = crate::cmd::motion::drives_solved();
        let r = reach(&mut s, "C", centre, json!({"point": pt(to), "continuous": true, "quiet": true}));
        assert!(r["stopped_by_contact"].is_object(), "frame {frame}: {r}");
        assert_eq!(crate::cmd::motion::drives_solved() - drives, 3 - frame, "frame {frame}: the reach's drive, then the cross slide's: {r}");
        let c = place(&s, "C", centre);
        assert!((c.y - to.y).abs() < 1e-3 && (c.x - 15.0).abs() < 1e-3, "frame {frame}: {c:?} {r}");
        let expected = super::sol_json(&solidcraft_doc::joints::solve(&s.doc, &s.model.state()), &json!({"quiet": true}));
        for key in ["fixed", "errors", "conflicts"] {
            assert_eq!(r.get(key), expected.get(key), "frame {frame}, {key}: {r}");
        }
    }
}

/// The joints that go on are checked for contact as well: C meets a block D in its way, in a set of
/// its own, after 18 mm of the 30. A stops B when C has gone 15 mm, so only the cross slide going on
/// brings C to D. The whole reach is one undo step.
#[test]
fn a_joint_that_goes_on_past_a_contact_stops_at_the_next() {
    let centre = Vec3::new(25.0, 25.0, 5.0);
    let mut s = blocks_on_a_rail_with_a_cross_slide();
    run(&mut s, "component.create", json!({"name": "D"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 48, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let d = occ(&s, "D");
    run(&mut s, "occurrence.ground", json!({"occurrence": d, "grounded": true}));
    run(&mut s, "contact.create", json!({"occurrences": ["C", "D"]}));
    let from = place(&s, "C", centre);
    let steps = s.undo.len();
    for frame in 1..=3 {
        let r = reach(&mut s, "C", centre, json!({"point": pt(from + Vec3::new(-25.0, 30.0, 0.0)), "continuous": true}));
        let c = place(&s, "C", centre);
        assert!(c.y > 43.0 - 1e-2 && c.y <= 43.0 + 1e-6 && (c.x - 15.0).abs() < 1e-2, "frame {frame}: C rests on D, with B on A: {c:?} {r}");
    }
    let collisions = run(&mut s, "contact.check", json!({}));
    assert!(collisions["collisions"].as_array().is_some_and(Vec::is_empty), "{collisions}");
    while s.undo.len() > steps {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(place(&s, "C", centre).dist(from) < 1e-6, "undone, both slides are back: {:?}", place(&s, "C", centre));
}

/// A subassembly in a set is one of the two parts that touch, with all that is inside it: a slide
/// within it stays where the contact stopped it, as the subassembly does.
#[test]
fn a_joint_inside_a_touching_subassembly_stays_where_the_contact_stopped_it() {
    let mut s = Session::default();
    let block = |s: &mut Session, name: &str, corner: [f64; 3]| {
        run(s, "component.create", json!({"name": name}));
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    };
    block(&mut s, "A", [0.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": 0}));
    // Slide is made while Unit is active, so inside it.
    block(&mut s, "Unit", [20.0, 0.0, 0.0]);
    block(&mut s, "Slide", [20.0, 20.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": 0}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    for (from, to, name) in [([10, 5, 5], [20, 5, 5], "Rail"), ([25, 10, 5], [25, 20, 5], "Inner")] {
        run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": from}, "b": {"face": to}, "name": name}));
        run(&mut s, "joint.drive", json!({"joint": name, "value": 10}));
    }
    run(&mut s, "contact.create", json!({"occurrences": ["A", "Unit"]}));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    let centre = Vec3::new(25.0, 25.0, 5.0);
    let to = place(&s, "Slide", centre) + Vec3::new(-25.0, 30.0, 0.0);
    for frame in 1..=2 {
        // Stopped 10 mm along the rail, 10/25 of the way, and so 12 of the 30 mm along the slide.
        let r = reach(&mut s, "Slide", centre, json!({"point": pt(to), "continuous": true}));
        let c = place(&s, "Slide", centre);
        assert!(r["stopped_by_contact"].is_object() && c.dist(Vec3::new(15.0, 37.0, 5.0)) < 1e-2, "frame {frame}: {c:?} {r}");
    }
}

#[test]
fn body_centre_uses_exact_body_bounds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    let c = super::body_centre(&s, 0);
    assert!((c.x - 5.0).abs() < 1e-6 && (c.y - 10.0).abs() < 1e-6 && (c.z - 15.0).abs() < 1e-6, "got {c:?}");
}

#[test]
fn reach_with_from_and_joint_exprs_preserves_baselines_across_capture_position_and_suppress() {
    // 1. Fully-expressed single-DOF joint snaps back via reexpress and adds no pending_joint_bases entry.
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Upper", [30.0, -1.0, -1.0]);
    part(&mut s, "Fore", [80.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "a0", "expression": "10 deg"}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "revolute",
            "name": "Shoulder",
            "a": {"occurrence": "Base", "point": [0, 0, 0], "z": [0, 0, 1]},
            "b": {"occurrence": "Upper", "point": [0, 0, 0], "z": [0, 0, 1]},
            "flip": true,
            "values": ["a0"]
        }),
    );
    pin(&mut s, "revolute", "Elbow", "Upper", "Fore", Vec3::new(60.0, 0.0, 0.0), Vec3::Z);
    let shoulder_id = s.doc.assembly.joints.iter().find(|j| j.name == "Shoulder").unwrap().id;
    let tip = Vec3::new(100.0, 0.0, 0.0);
    let _ = reach(&mut s, "Fore", tip, json!({"point": [50, 50, 0], "from": [{"joint": "Shoulder", "values": [40]}]}));
    assert!(close(value(&mut s, "Shoulder"), 10.0), "got {}", value(&mut s, "Shoulder"));
    assert!(!s.pending_joint_bases.contains_key(&shoulder_id));

    // 2. Multi-DOF cylindrical joint with DOF 0 expressed ("ang0") and DOF 1 unexpressed:
    //    joint.reach(from:) moves DOF 1 while preserving "ang0" and recording pre-reach baseline.
    let mut s2 = Session::default();
    part(&mut s2, "A", [0.0, 0.0, 0.0]);
    part(&mut s2, "B", [20.0, 0.0, 0.0]);
    let a = occ(&s2, "A");
    run(&mut s2, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s2, "parameters.add", json!({"name": "ang0", "expression": "15 deg"}));
    run(
        &mut s2,
        "joint.create",
        json!({
            "type": "cylindrical",
            "a": {"occurrence": "A", "point": [10, 5, 5], "z": [1, 0, 0]},
            "b": {"occurrence": "B", "point": [20, 5, 5], "z": [1, 0, 0]},
            "flip": true,
            "values": ["ang0", 0],
            "name": "Cyl"
        }),
    );
    let p0 = place(&s2, "B", Vec3::new(20.0, 5.0, 5.0));
    let r =
        reach(&mut s2, "B", Vec3::new(20.0, 5.0, 5.0), json!({"point": [p0.x + 12.0, p0.y, p0.z], "from": [{"joint": "Cyl", "values": [15, 5]}]}));
    assert_eq!(r["reached"], true, "{r}");
    assert!((s2.doc.assembly.joints[0].values[0] - 15.0_f64.to_radians()).abs() < 1e-6);
    assert!((s2.doc.assembly.joints[0].values[1] - 12.0).abs() < 1e-6);
    assert_eq!(s2.doc.assembly.joints[0].exprs.value(0), Some("ang0"));

    let cp_id = run(&mut s2, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s2.doc.assembly.joints[0].base_exprs, vec![Some("ang0".to_string())]);
    assert!(s2.doc.assembly.joints[0].base_values.as_ref().unwrap()[1].abs() < 1e-9);

    run(&mut s2, "timeline.suppress", json!({"feature": cp_id, "suppressed": true}));
    assert!((s2.doc.assembly.joints[0].values[0] - 15.0_f64.to_radians()).abs() < 1e-6);
    assert!(s2.doc.assembly.joints[0].values[1].abs() < 1e-9);
    assert_eq!(s2.doc.assembly.joints[0].exprs.value(0), Some("ang0"));
}

fn close(got: f64, want: f64) -> bool {
    (got - want).abs() < 1e-6
}

/// An assembly with >100 total loop-closing joints split into small unrelated groups (such as a
/// large machine with many multi-jointed parts) must still let `joint.reach` move an arm whose own
/// chain and loops stay within the per-reach cap.
#[test]
fn reach_works_when_design_has_more_than_max_loops_in_unrelated_groups() {
    let mut s = arm(false, 30.0);
    // Add 105 closing joints on an unrelated fixed pair (Base <-> Anchor), exceeding MAX_LOOPS=100
    // across the whole design while the arm's own chain has 0 loops.
    part(&mut s, "Anchor", [-20.0, -20.0, -1.0]);
    for k in 0..106 {
        pin(&mut s, "rigid", &format!("Tie_{k}"), "Base", "Anchor", Vec3::new(-10.0, -10.0, 0.0), Vec3::Z);
    }
    let tip = Vec3::new(100.0, 0.0, 0.0);
    let to = Vec3::new(50.0, 50.0, 0.0);
    let r = reach(&mut s, "Fore", tip, json!({"point": pt(to)}));
    assert_eq!(r["reached"], true, "{r}");
    assert!(place(&s, "Fore", tip).dist(to) < 1e-6, "{:?}", place(&s, "Fore", tip));
}

/// A two-link arm about +Z (Shoulder at the origin, Elbow at x 60) whose fore link is a plate 0.2
/// thick (x 60..100, z 4..8), in a contact set with a grounded post out of its reach. Spaced evenly at a
/// quarter of the thinnest part, a reach across half a turn would take some 12000 positions; spaced by
/// how far the plate really comes to the post, some 24. `contact` turns contact sets on or off.
fn thin_arm(contact: bool) -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    for (name, corner, size) in [
        ("Upper", [2.0, -2.0, 0.0], [58.0, 4.0, 4.0]),
        ("Fore", [60.0, -0.1, 4.0], [40.0, 0.2, 4.0]),
        ("Post", [-5.0, -135.0, 0.0], [10.0, 10.0, 8.0]),
    ] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
    }
    let post = occ(&s, "Post");
    run(&mut s, "occurrence.ground", json!({"occurrence": post, "grounded": true}));
    pin(&mut s, "revolute", "Shoulder", "Base", "Upper", Vec3::ZERO, Vec3::Z);
    pin(&mut s, "revolute", "Elbow", "Upper", "Fore", Vec3::new(60.0, 0.0, 0.0), Vec3::Z);
    run(&mut s, "contact.create", json!({"occurrences": ["Fore", "Post"]}));
    run(&mut s, "contact.enable_sets", json!({"enabled": contact}));
    s
}

/// A reach whose drive needs more contact checks than one drive may make goes as far as they allow,
/// says so, and the next reach goes on from there: the same reach a few times over gets there. It
/// used to fail whole, leaving the arm where it was, at every step of a drag to a far point. The test
/// lets a drive check 8 positions (the arm's reach needs some 24), out of samples as the budget says.
#[test]
fn a_reach_past_the_contact_check_budget_goes_as_far_as_it_allows_and_on_from_there() {
    use crate::cmd::motion::contact_sweep::counts;
    counts::checks(Some(8));
    let tip = Vec3::new(100.0, 0.0, 6.0);
    let to = Vec3::new(-80.0, 20.0, 6.0);
    let mut s = thin_arm(true);
    let mut miss = place(&s, "Fore", tip).dist(to);
    let mut steps = 0;
    loop {
        let r = reach(&mut s, "Fore", tip, json!({"point": pt(to)}));
        steps += 1;
        let now = place(&s, "Fore", tip).dist(to);
        let collisions = run(&mut s, "contact.check", json!({}));
        assert!(collisions["collisions"].as_array().is_some_and(Vec::is_empty), "{collisions}");
        assert!(r["stopped_by_contact"].is_null() && r["stopped_by_limit"].is_null() && r["stopped_by_loop"].is_null(), "{r}");
        if r["reached"] == true {
            assert!(r.get("stopped_by_budget").is_none(), "{r}");
            break;
        }
        let b = &r["stopped_by_budget"];
        assert!(b["budget"] == "samples" && b["fraction"].as_f64().is_some_and(|f| f > 0.0 && f < 1.0), "step {steps}: {r}");
        assert!(r["moved"] == true && now < miss - 1.0, "step {steps}: {miss} to {now}: {r}");
        assert!(steps < 8, "step {steps}: {r}");
        miss = now;
    }
    counts::checks(None);
    assert!(steps >= 2, "one drive took it all the way");
    assert!(place(&s, "Fore", tip).dist(to) < 1e-6);
    // With contact sets off, nothing is checked: one step.
    let mut s = thin_arm(false);
    let r = reach(&mut s, "Fore", tip, json!({"point": pt(to)}));
    assert!(r["reached"] == true && r.get("stopped_by_budget").is_none(), "{r}");
}

/// A frame of a drag (`frame_checks`) checks no more positions for contact than it says: a reach far
/// ahead goes part of the way, clear, and says the frame stopped it; the same reach again goes on from
/// there and in a few steps ends where one reach without the limit does. A limit the reach does not
/// come to changes nothing.
#[test]
fn a_frame_with_few_contact_checks_goes_part_of_the_way_and_its_steps_end_where_one_reach_does() {
    use crate::cmd::motion::contact_sweep::counts;
    let tip = Vec3::new(100.0, 0.0, 6.0);
    let to = Vec3::new(-80.0, 20.0, 6.0);
    let mut whole = thin_arm(true);
    counts::take_checked();
    let one = reach(&mut whole, "Fore", tip, json!({"point": pt(to)}));
    let needed = counts::take_checked();
    assert!(one["reached"] == true && one.get("stopped_by_budget").is_none() && needed > 8, "{needed} checks: {one}");
    let end = place(&whole, "Fore", tip);
    let mut s = thin_arm(true);
    let r = reach(&mut s, "Fore", tip, json!({"point": pt(to), "frame_checks": needed}));
    assert_eq!(r, one);
    assert_eq!(place(&s, "Fore", tip), end);
    let mut s = thin_arm(true);
    let mut miss = place(&s, "Fore", tip).dist(to);
    let mut steps = 0;
    assert_eq!(counts::take_checked(), needed, "the reach limited to what it needs checks as many");
    loop {
        let r = reach(&mut s, "Fore", tip, json!({"point": pt(to), "frame_checks": 4}));
        steps += 1;
        let checked = counts::take_checked();
        assert!(checked <= 4, "step {steps}: {checked} checks: {r}");
        let collisions = run(&mut s, "contact.check", json!({}));
        assert!(collisions["collisions"].as_array().is_some_and(Vec::is_empty), "{collisions}");
        assert!(r["stopped_by_contact"].is_null() && r["stopped_by_limit"].is_null() && r["stopped_by_loop"].is_null(), "{r}");
        if r["reached"] == true {
            assert!(r.get("stopped_by_budget").is_none(), "{r}");
            break;
        }
        let b = &r["stopped_by_budget"];
        assert!(b["budget"] == "frame" && b["fraction"].as_f64().is_some_and(|f| f > 0.0 && f < 1.0), "step {steps}: {r}");
        let now = place(&s, "Fore", tip).dist(to);
        assert!(r["moved"] == true && now < miss - 1.0, "step {steps}: {miss} to {now}: {r}");
        assert!(steps < 20, "step {steps}: {r}");
        miss = now;
    }
    assert!(steps >= 3, "{steps} steps of 4 checks for {needed}");
    assert!(place(&s, "Fore", tip).dist(end) < 1e-6, "{:?} {end:?}", place(&s, "Fore", tip));
}

/// A frame whose checks are enough for the reach to come to a contact says the contact stopped it, not
/// the frame; frames of one check each come to the same contact over more steps.
#[test]
fn a_frame_a_contact_stops_within_its_checks_says_so_and_fewer_checks_come_to_the_same_contact() {
    use crate::cmd::motion::contact_sweep::counts;
    let (grab, near_face) = (Vec3::new(25.0, 5.0, 5.0), Vec3::new(20.0, 5.0, 5.0));
    let mut whole = blocks_on_a_rail(true);
    let to = place(&whole, "B", grab) - Vec3::new(25.0, 0.0, 0.0);
    counts::take_checked();
    let one = reach(&mut whole, "B", grab, json!({"point": pt(to)}));
    let needed = counts::take_checked();
    assert!(one["stopped_by_contact"].is_object() && needed >= 2, "{needed} checks: {one}");
    let x = place(&whole, "B", near_face).x;
    let mut s = blocks_on_a_rail(true);
    let r = reach(&mut s, "B", grab, json!({"point": pt(to), "frame_checks": needed}));
    assert!(r["stopped_by_contact"].is_object() && r.get("stopped_by_budget").is_none(), "{r}");
    assert_eq!(place(&s, "B", near_face).x, x);
    let mut s = blocks_on_a_rail(true);
    let mut steps = 0;
    let r = loop {
        let r = reach(&mut s, "B", grab, json!({"point": pt(to), "frame_checks": 1}));
        steps += 1;
        let collisions = run(&mut s, "contact.check", json!({}));
        assert!(collisions["collisions"].as_array().is_some_and(Vec::is_empty), "{collisions}");
        if r["stopped_by_budget"]["budget"] != "frame" {
            break r;
        }
        assert!(r["moved"] == true && steps < 50, "step {steps}: {r}");
    };
    let at = place(&s, "B", near_face).x;
    assert!(steps >= 2 && r["stopped_by_contact"].is_object(), "{steps} steps: {r}");
    assert!((10.0 - 1e-6..10.0 + 1e-3).contains(&at) && (at - x).abs() < 1e-3, "B's face at x = {at}, one reach's at {x}");
}

/// The arm of [`arm`] with a hand, its Fore and Hand inside a `Forearm` sub-assembly: the Wrist
/// joins two parts inside it, the Elbow joins it to the Upper arm outside.
fn arm_with_forearm_subassembly() -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Upper", [30.0, -1.0, -1.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Forearm", "grounded": false}));
    for (name, corner) in [("Fore", [80.0, -1.0, -1.0]), ("Hand", [110.0, -1.0, -1.0])] {
        run(&mut s, "component.activate", json!({"component": "Forearm"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": corner}));
    }
    let forearm = s.doc.find_component("Forearm").unwrap_or(0);
    assert!(
        ["Fore", "Hand"].iter().all(|name| s.doc.occurrence_of(s.doc.find_component(name).unwrap_or(0)).is_some_and(|o| o.parent == forearm)),
        "Fore and Hand sit in Forearm"
    );
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "revolute", "Shoulder", "Base", "Upper", Vec3::ZERO, Vec3::Z);
    pin(&mut s, "revolute", "Elbow", "Upper", "Fore", Vec3::new(60.0, 0.0, 0.0), Vec3::Z);
    pin(&mut s, "revolute", "Wrist", "Fore", "Hand", Vec3::new(100.0, 0.0, 0.0), Vec3::Z);
    run(&mut s, "joint.drive", json!({"joint": "Elbow", "value": 30}));
    s
}

/// The joints' values, by name.
fn values_of(s: &mut Session, names: &[&str]) -> Vec<f64> {
    names.iter().map(|name| value(s, name)).collect()
}

/// `scope: joint` moves only the part's own joint: the hand turns about the wrist, the rest of
/// the arm stays; the default moves the whole chain.
#[test]
fn a_reach_scoped_to_its_joint_moves_only_that_joint() {
    let tip = Vec3::new(120.0, 0.0, 0.0);
    let to = Vec3::new(70.0, 60.0, 0.0);
    let mut s = arm(true, 30.0);
    let before = values_of(&mut s, &["Shoulder", "Elbow", "Wrist"]);
    let r = reach(&mut s, "Hand", tip, json!({"point": pt(to), "scope": "joint"}));
    assert_eq!(r["moved"], true, "{r}");
    let after = values_of(&mut s, &["Shoulder", "Elbow", "Wrist"]);
    assert_eq!(after[..2], before[..2], "the shoulder and elbow stay: {r}");
    assert!((after[2] - before[2]).abs() > 1.0, "the wrist turns: {r}");
    assert_eq!(r["values"].as_array().map(Vec::len), Some(1), "{r}");
    // The same reach without a scope moves the whole chain onto the point.
    let mut s = arm(true, 30.0);
    let r = reach(&mut s, "Hand", tip, json!({"point": pt(to)}));
    assert_eq!(r["reached"], true, "{r}");
    let whole = values_of(&mut s, &["Shoulder", "Elbow", "Wrist"]);
    assert!((whole[0] - before[0]).abs() > 1e-3, "the shoulder moves too: {r}");
}

/// `scope: subassembly` moves only the joints inside the sub-assembly the part sits in: dragging
/// the hand turns the wrist and leaves the elbow, which places the sub-assembly, where it is. The
/// forearm itself has no joint of its chain inside it, so it can't move; at the top of the
/// assembly the whole chain moves.
#[test]
fn a_reach_scoped_to_its_subassembly_keeps_the_joints_outside_it() {
    let tip = Vec3::new(120.0, 0.0, 0.0);
    let to = Vec3::new(70.0, 60.0, 0.0);
    let mut s = arm_with_forearm_subassembly();
    let before = values_of(&mut s, &["Shoulder", "Elbow", "Wrist"]);
    let r = reach(&mut s, "Hand", tip, json!({"point": pt(to), "scope": "subassembly"}));
    assert_eq!(r["moved"], true, "{r}");
    let after = values_of(&mut s, &["Shoulder", "Elbow", "Wrist"]);
    assert_eq!(after[..2], before[..2], "the shoulder and elbow stay: {r}");
    assert!((after[2] - before[2]).abs() > 1.0, "the wrist turns: {r}");
    let r = reach(&mut s, "Fore", Vec3::new(100.0, 0.0, 0.0), json!({"point": pt(to), "scope": "subassembly"}));
    assert_eq!(r["moved"], false, "{r}");
    assert!(r["reason"].as_str().is_some_and(|why| why.contains("subassembly")), "{r}");
    // The upper arm sits at the top of the assembly: its whole chain (the shoulder) moves.
    let r = reach(&mut s, "Upper", Vec3::new(60.0, 0.0, 0.0), json!({"point": [0, 60, 0], "scope": "subassembly"}));
    assert_eq!((&r["reached"], &r["moved"]), (&json!(true), &json!(true)), "{r}");
}

#[test]
fn a_reach_refuses_an_unknown_scope() {
    let mut s = arm(false, 30.0);
    let p = json!({"occurrence": "Fore", "point": [50, 50, 0], "scope": "everything"});
    let e = s.execute("joint.reach", &p).expect_err("refused");
    assert!(e.to_string().contains("`scope` must be chain, subassembly or joint"), "{e}");
}

/// A motion link that carries a value in from a joint outside the subassembly does not move that
/// joint under `scope: subassembly`: with the Wrist driven by the Shoulder, a drag on the Hand
/// leaves the Shoulder where it is (and so the Wrist, whose value is the link's), and says why.
#[test]
fn a_subassembly_reach_keeps_a_linked_joint_outside_it_still() {
    let tip = Vec3::new(120.0, 0.0, 0.0);
    let mut s = arm_with_forearm_subassembly();
    run(&mut s, "joint.motion_link", json!({"a": "Shoulder", "b": "Wrist", "ratio": 1}));
    let before = values_of(&mut s, &["Shoulder", "Elbow", "Wrist"]);
    let r = reach(&mut s, "Hand", tip, json!({"point": [70, 60, 0], "scope": "subassembly"}));
    assert_eq!(r["moved"], false, "{r}");
    assert!(r["reason"].as_str().is_some_and(|why| why.contains("subassembly")), "{r}");
    assert_eq!(values_of(&mut s, &["Shoulder", "Elbow", "Wrist"]), before, "nothing outside the subassembly moved: {r}");
    // The whole chain still reaches through the link.
    let r = reach(&mut s, "Hand", tip, json!({"point": [70, 60, 0]}));
    assert_eq!(r["moved"], true, "{r}");
}

/// A scope whose joints the `joints` list leaves out says so, rather than that its joint can't
/// move.
#[test]
fn a_scope_the_joints_given_leave_out_says_so() {
    let mut s = arm(true, 30.0);
    let r = reach(&mut s, "Hand", Vec3::new(120.0, 0.0, 0.0), json!({"point": [70, 60, 0], "scope": "joint", "joints": ["Shoulder"]}));
    assert_eq!(r["moved"], false, "{r}");
    assert_eq!(r["reason"], "none of the joints given is in the scope asked for", "{r}");
}

/// A grounded Base, a Carriage on a slider `Rail` whose value is the parameter `slide`, and a
/// 4 x 4 box in its own part as tall as `slide`.
fn rail_and_reader() -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    part(&mut s, "Carriage", [30.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    pin(&mut s, "slider", "Rail", "Base", "Carriage", Vec3::ZERO, Vec3::X);
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rail", "name": "slide"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Reader"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "slide + 1 mm", "corner": [100, 0, 0], "body_name": "Reader"}));
    s
}

fn joint_value_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

#[test]
fn joint_value_preview_frames_leave_evaluations_unchanged_and_the_release_evaluates_once() {
    let mut s = rail_and_reader();
    let st = s.model.state();
    let rail = s.doc.assembly.joints.iter().find(|j| j.name == "Rail").map_or(0, |j| j.id);
    let (evaluations, volume) = (s.evaluations, joint_value_volume(&mut s));
    let mut frame = (*s.doc).clone();
    for wanted in [2.0, 5.0, 9.0] {
        super::drive_preview(&mut frame, &st, rail, 0, wanted);
        assert!((frame.param_values().0["slide"].v - wanted).abs() < 1e-6, "the frame's copy reads its value");
    }
    assert_eq!(s.evaluations, evaluations, "preview frames do not build the model");
    assert!((joint_value_volume(&mut s) - volume).abs() < 1e-9);
    let evaluations = s.evaluations;
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 9}));
    assert_eq!(s.evaluations, evaluations + 1, "the release builds the readers once");
    assert!((joint_value_volume(&mut s) - volume - 16.0 * 9.0).abs() < 1e-6);
}

/// A motion link's offset can be an expression, so it can read a named joint value: the linked
/// joint, and what reads its own named value, follows in every frame of either kind of drag and on
/// the release, and an offset that reads the value it sets is refused.
#[test]
fn joint_value_in_a_motion_link_offset_moves_the_linked_joint_in_each_frame() {
    let mut s = rail_and_reader();
    run(&mut s, "component.activate", json!({"component": "root"}));
    for (name, x) in [("LeadPart", 200.0), ("TrailPart", 250.0)] {
        part(&mut s, name, [x, -1.0, -1.0]);
    }
    pin(&mut s, "slider", "Lead", "Base", "LeadPart", Vec3::ZERO, Vec3::X);
    pin(&mut s, "slider", "Trail", "Base", "TrailPart", Vec3::ZERO, Vec3::X);
    run(&mut s, "joint.motion_link", json!({"a": "Lead", "b": "Trail", "ratio": 1, "offset": "slide"}));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Trail", "name": "trail"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "TrailReader"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "trail + 5 mm", "corner": [100, 50, 0], "body_name": "TrailReader"}));
    // What the joint is at, after its link: the design stores a linked joint's value as it was.
    let value = |doc: &solidcraft_doc::Document, name: &str| {
        let id = doc.assembly.joints.iter().find(|j| j.name == name).map_or(0, |j| j.id);
        solidcraft_doc::joints::joint_values(&doc.assembly).get(&id).and_then(|q| q.first().copied()).unwrap_or(f64::NAN)
    };
    let st = s.model.state();
    let rail = s.doc.assembly.joints.iter().find(|j| j.name == "Rail").map_or(0, |j| j.id);
    let mut frame = (*s.doc).clone();
    for wanted in [2.0, 7.0] {
        super::drive_preview(&mut frame, &st, rail, 0, wanted);
        assert!((value(&frame, "Trail") - value(&frame, "Lead") - wanted).abs() < 1e-6, "at {wanted}: {}", value(&frame, "Trail"));
        assert!((frame.param_values().0["trail"].v - value(&frame, "Trail")).abs() < 1e-6, "its named value goes with it");
    }
    // The part itself dragged: each frame is a reach.
    let carriage = occ(&s, "Carriage");
    let mut frame = (*s.doc).clone();
    let mut carry = solidcraft_doc::joints::FrameCarry::default();
    let start = solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&frame, carriage), Vec3::ZERO);
    for d in [3.0, 6.0] {
        let r = solidcraft_doc::joints::Reach {
            occurrence: carriage,
            point: Vec3::ZERO,
            to: start + Vec3::X * d,
            axis: None,
            joints: None,
            path: Vec::new(),
            scope: Default::default(),
        };
        super::reach_preview(&mut frame, &st, &r, &mut carry).unwrap();
        let rail = value(&frame, "Rail");
        assert!((rail.abs() - d).abs() < 1e-3, "the part follows the pointer: {rail}");
        assert!((value(&frame, "Trail") - value(&frame, "Lead") - rail).abs() < 1e-6, "at {rail}: {}", value(&frame, "Trail"));
        assert!((frame.param_values().0["trail"].v - value(&frame, "Trail")).abs() < 1e-6, "its named value goes with it");
    }
    let volume = joint_value_volume(&mut s);
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 9}));
    assert!((joint_value_volume(&mut s) - volume - 2.0 * 16.0 * 9.0).abs() < 1e-6, "both readers are built for the release");
    assert!((value(&s.doc, "Trail") - value(&s.doc, "Lead") - 9.0).abs() < 1e-6, "{}", value(&s.doc, "Trail"));

    let before = s.doc.to_json();
    let e = s.execute("joint.motion_link", &json!({"a": "Lead", "b": "Rail", "ratio": 1, "offset": "slide + 1 mm"})).unwrap_err().to_string();
    assert!(e.contains("circular") && e.contains("slide"), "{e}");
    assert_eq!(s.doc.to_json(), before, "the design is as it was");
}

#[test]
fn joint_value_frames_on_the_design_do_not_rebuild_readers_and_the_ui_release_does() {
    let mut s = rail_and_reader();
    // Placed and built once for where the drag starts.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 1}));
    let rail = s.doc.assembly.joints.iter().find(|j| j.name == "Rail").map_or(0, |j| j.id);
    let reader = |s: &Session| s.model.state().body("Reader").and_then(|b| b.volume()).unwrap_or(f64::NAN);
    let volume = reader(&s);
    assert!((volume - 16.0 * 2.0).abs() < 1e-6, "{volume}");
    // `continuous` alone is no hold: the reader follows each such frame.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 3, "continuous": true, "quiet": true}));
    assert!((reader(&s) - 16.0 * 4.0).abs() < 1e-6, "{}", reader(&s));
    let volume = reader(&s);
    // The frames of a drag: `frame`, and no other command between them.
    for v in [4.0, 5.0, 8.0] {
        run(&mut s, "joint.drive", json!({"joint": "Rail", "value": v, "continuous": true, "frame": true, "quiet": true}));
        let moved = solidcraft_doc::joints::joint_values(&s.doc.assembly).get(&rail).and_then(|q| q.first().copied()).unwrap_or(f64::NAN);
        assert!((moved - v).abs() < 1e-9, "the joint itself moves: {moved}");
        assert!((reader(&s) - volume).abs() < 1e-9, "the reader stays as it was while the drag runs");
    }
    // The release as the app sends it today: `continuous`, no `frame`. It builds the readers.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 8, "continuous": true, "quiet": true}));
    assert!((reader(&s) - 16.0 * 9.0).abs() < 1e-6, "{}", reader(&s));
    // A later drive follows as usual: the hold is over.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 2}));
    assert!((reader(&s) - 16.0 * 3.0).abs() < 1e-6, "{}", reader(&s));
}

/// Copies a Pattern gains when a drag is let go look like their source, as after any command: its
/// count reads the slider's value, which the drag's frames held.
#[test]
fn joint_value_copies_added_at_the_release_look_like_their_source() {
    for by_command in [true, false] {
        let mut s = rail_and_reader();
        run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 1}));
        run(&mut s, "appearance.assign", json!({"bodies": ["Reader"], "color": "#ff8000"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Reader"], "dir1": [0, 1, 0], "count1": "round(slide / 1 mm) + 1", "spacing1": "10 mm", "body_name_template": "peg_{i}", "body_name_start": 2}),
        );
        let orange = s.doc.appearances.bodies.get("Reader").cloned().expect("the source is orange");
        let pegs = |s: &Session| s.model.state().bodies.iter().filter(|b| b.name.starts_with("peg_")).map(|b| b.name.to_string()).collect::<Vec<_>>();
        assert_eq!(pegs(&s).len(), 1, "{:?}", pegs(&s));
        for v in [2.0, 3.0] {
            run(&mut s, "joint.drive", json!({"joint": "Rail", "value": v, "continuous": true, "frame": true, "quiet": true}));
            assert_eq!(pegs(&s).len(), 1, "a frame builds no copy");
        }
        if by_command {
            run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 3, "continuous": true, "quiet": true}));
        } else {
            s.hold_joint_values("", &Value::Null).unwrap();
        }
        assert_eq!(pegs(&s).len(), 3, "{:?}", pegs(&s));
        for name in pegs(&s) {
            assert_eq!(s.doc.appearances.bodies.get(&name), Some(&orange), "{name} looks like its source (release by a command: {by_command})");
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(pegs(&s).len(), 1, "one undo step takes the drag back");
    }
}

/// Six plates in a joined Pattern, 100 apart less the slider's value, copies 3 and 5 skipped and
/// each plate moved up by its own height. A drag brings them 40 apart and adds a seventh: copy 4 is
/// a piece of its own as before and copies 6 and 7 are one, each piece with its own move.
#[test]
fn joint_value_pattern_pieces_keep_their_names_at_the_release() {
    for by_command in [true, false] {
        let mut s = rail_and_reader();
        let row = |skip: Value| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": "6 + round(slide / 60 mm)", "spacing1": "100 mm - slide", "join": true, "skip": skip, "name": "Row"});
        run(
            &mut s,
            "solid.box",
            json!({"length": 40, "width": 40, "height": 5, "corner": [0, 500, 0], "operation": "new_body", "name": "PlateBox", "body_name": "Plate"}),
        );
        run(&mut s, "solid.pattern.rectangular", row(json!([2, 5])));
        // Every body's ends along x and its height.
        let places = |s: &mut Session| -> Vec<(String, i64, i64, i64)> {
            let m = run(s, "inspect.measure", json!({}));
            let at = |b: &Value, end: &str, axis: usize| b["bbox"][end][axis].as_f64().unwrap().round() as i64;
            let mut all: Vec<_> = m["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|b| at(b, "min", 1) == 500)
                .map(|b| (b["name"].as_str().unwrap().to_string(), at(b, "min", 0), at(b, "max", 0), at(b, "min", 2)))
                .collect();
            all.sort_by_key(|b| b.1);
            all
        };
        for (name, x, ..) in places(&mut s).into_iter().skip(1) {
            run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, (x / 100 + 1) * 10], "name": format!("Lift {}", x / 100 + 1)}));
        }
        run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(json!([3, 5]))}));
        let lifted = |s: &mut Session| places(s).into_iter().map(|b| (b.1, b.2, b.3)).filter(|b| b.2 != 0).collect::<Vec<_>>();
        assert_eq!(lifted(&mut s), [(300, 340, 40), (500, 540, 60)], "apart");
        // As in a design just opened: no piece has been worked out yet.
        s.renote_patterns();
        for v in [30.0, 60.0] {
            run(&mut s, "joint.drive", json!({"joint": "Rail", "value": v, "continuous": true, "frame": true, "quiet": true}));
        }
        if by_command {
            run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 60, "continuous": true, "quiet": true}));
        } else {
            s.hold_joint_values("", &Value::Null).unwrap();
        }
        assert_eq!(lifted(&mut s), [(120, 160, 40), (200, 280, 60)], "together (release by a command: {by_command})");
    }
}

/// The check that refuses a conflicting parameter edit before the rebuild leaves out what reads a
/// named joint value, straight or through a parameter: the joints are not solved yet, so the
/// value it would read may be the old one.
#[test]
fn joint_value_readers_are_not_checked_before_the_joints_are_solved() {
    let mut s = rail_and_reader();
    run(&mut s, "parameters.add", json!({"name": "twice", "expression": "slide * 2"}));
    run(&mut s, "parameters.add", json!({"name": "plain", "expression": "7 mm"}));
    let affected = crate::driven_affected_params(&s.doc);
    assert!(affected.contains("slide") && affected.contains("twice"), "{affected:?}");
    assert!(!affected.contains("plain"), "{affected:?}");
}
