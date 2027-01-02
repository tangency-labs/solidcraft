//! Joints whose offset, angle or values are typed as expressions follow the parameters they name.

use std::sync::Arc;

use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use super::tests::{occ, place, run};
use crate::Session;

/// Two 10 mm cubes in components A (grounded) and B, a `gap` and a `turn` parameter.
fn cubes() -> Session {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    let o = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
    s
}

/// Where B's bottom corner (20, 0, 0 in B) is.
fn b_corner(s: &Session) -> Vec3 {
    place(s, "B", Vec3::new(20.0, 0.0, 0.0))
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-6
}

#[test]
fn an_offset_and_an_angle_typed_as_expressions_follow_their_parameters() {
    let mut s = cubes();
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": "gap", "angle": "turn", "name": "Seat"}),
    );
    let z = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0)).z;
    assert!((z(&s) - 15.0).abs() < 1e-6, "{}", z(&s));
    // The gap changes: B rides up with it, without touching the joint.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "12 mm"}));
    assert!((z(&s) - 22.0).abs() < 1e-6, "{}", z(&s));
    // A parameter the gap is worked out from changes too.
    run(&mut s, "parameters.add", json!({"name": "base", "expression": "2 mm"}));
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "base * 3"}));
    assert!((z(&s) - 16.0).abs() < 1e-6, "{}", z(&s));
    // The angle turns B about the seat's axis (its centre stays, its corner swings round).
    let centre = place(&s, "B", Vec3::new(25.0, 5.0, 0.0));
    let before = b_corner(&s);
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "90 deg"}));
    assert!(near(place(&s, "B", Vec3::new(25.0, 5.0, 0.0)), centre));
    let after = b_corner(&s);
    assert!((before - centre).dot(after - centre).abs() < 1e-6, "{before:?} {after:?}");
    // The design keeps the expressions, so they are there after saving and opening.
    let j = s.doc.assembly.joints.first().cloned().unwrap_or_else(|| panic!("no joint"));
    assert_eq!((j.exprs.offset.as_deref(), j.exprs.angle.as_deref()), (Some("gap"), Some("turn")));
    let saved = serde_json::to_value(&j).unwrap_or_default();
    assert_eq!((&saved["exprs"]["offset"], &saved["exprs"]["angle"]), (&json!("gap"), &json!("turn")), "{saved}");
    let listed = run(&mut s, "joint.list", json!({}));
    assert_eq!(listed["joints"][0]["expressions"]["offset"], json!("gap"), "{listed}");
    // A number typed over the expression drops it: B stays when the gap changes again.
    run(&mut s, "joint.edit", json!({"joint": "Seat", "offset": 4}));
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "30 mm"}));
    assert!((z(&s) - 14.0).abs() < 1e-6, "{}", z(&s));
    assert!(s.doc.assembly.joints.first().is_some_and(|j| j.exprs.offset.is_none() && j.exprs.angle.is_some()));
}

/// X and Y lateral offsets typed as expressions follow their parameters, survive save/open,
/// rename with parameters, block deleting parameters they use, and drop when given a plain number.
#[test]
fn lateral_joint_offset_expressions_follow_their_parameters() {
    let mut s = cubes();
    run(
        &mut s,
        "joint.create",
        json!({"type":"rigid", "name":"Seat", "a":{"face":[5,5,10]}, "b":{"face":[25,5,0]},
            "offset_x":"gap * 2", "offset_y":"-gap", "offset":"gap"}),
    );
    let pos = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0));
    assert_eq!(s.doc.assembly.joints[0].offset_xy, [10.0, -5.0]);
    // Face [5, 5, 10] has normal +Z; its frame axes are x = +Y and y = -X.
    assert!(near(pos(&s), Vec3::new(10.0, 15.0, 15.0)), "{:?}", pos(&s));

    // Parameter changes move B along X, Y and Z together.
    run(&mut s, "parameters.change", json!({"name":"gap","expression":"12 mm"}));
    assert_eq!(s.doc.assembly.joints[0].offset_xy, [24.0, -12.0]);
    assert_eq!(s.doc.assembly.joints[0].offset, 12.0);
    assert!(near(pos(&s), Vec3::new(17.0, 29.0, 22.0)), "{:?}", pos(&s));

    // Expressions are kept in the document and reported by joint.list.
    let j = &s.doc.assembly.joints[0];
    assert_eq!((j.exprs.offset_x.as_deref(), j.exprs.offset_y.as_deref(), j.exprs.offset.as_deref()), (Some("gap * 2"), Some("-gap"), Some("gap")));
    let listed = run(&mut s, "joint.list", json!({}));
    assert_eq!(listed["joints"][0]["expressions"]["offset_x"], json!("gap * 2"), "{listed}");
    assert_eq!(listed["joints"][0]["expressions"]["offset_y"], json!("-gap"), "{listed}");

    // Renaming carries into offset_x and offset_y, and deleting a referenced parameter is refused.
    run(&mut s, "parameters.rename", json!({"name": "gap", "new_name": "shift"}));
    assert_eq!(s.doc.assembly.joints[0].exprs.offset_x.as_deref(), Some("shift * 2"));
    assert_eq!(s.doc.assembly.joints[0].exprs.offset_y.as_deref(), Some("-shift"));
    let err = s.execute("parameters.delete", &json!({"name": "shift"})).unwrap_err().to_string();
    assert!(err.contains("joint Seat (offset_x)"), "{err}");

    // Editing offset_x to a new expression updates it; a plain number drops only that expression.
    run(&mut s, "joint.edit", json!({"joint":"Seat","offset_x":"shift / 2"}));
    assert_eq!(s.doc.assembly.joints[0].offset_xy, [6.0, -12.0]);
    assert_eq!(s.doc.assembly.joints[0].exprs.offset_x.as_deref(), Some("shift / 2"));
    run(&mut s, "joint.edit", json!({"joint":"Seat","offset_x": 3}));
    run(&mut s, "parameters.change", json!({"name":"shift","expression":"10 mm"}));
    assert_eq!(s.doc.assembly.joints[0].offset_xy, [3.0, -10.0]);
    assert_eq!(s.doc.assembly.joints[0].exprs.offset_x, None);
    assert_eq!(s.doc.assembly.joints[0].exprs.offset_y.as_deref(), Some("-shift"));
    assert_eq!(s.doc.assembly.joints[0].exprs.offset.as_deref(), Some("shift"));

    // An expression that stops working out (wrong unit) leaves the joint out with a reason.
    run(&mut s, "parameters.change", json!({"name": "shift", "expression": "30 deg", "unit": "deg"}));
    let solve = run(&mut s, "joint.solve", json!({}));
    let why = solve["errors"][0]["why"].as_str().unwrap_or_default().to_string();
    assert!(why.contains("Seat") && why.contains("offset_y"), "{solve}");
}

#[test]
fn a_joint_value_typed_as_an_expression_follows_it_until_it_is_driven() {
    let mut s = cubes();
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "values": ["gap"], "limits": [[0, 20]], "name": "Rail"}),
    );
    let z = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0)).z;
    assert!((z(&s) - 15.0).abs() < 1e-6, "{}", z(&s));
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "8 mm"}));
    assert!((z(&s) - 18.0).abs() < 1e-6, "{}", z(&s));
    // Past the limits it is held at them, like a typed value.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "50 mm"}));
    assert!((z(&s) - 30.0).abs() < 1e-6, "{}", z(&s));
    // Driven by hand it drops the expression (contact or a loop may stop it short of any value).
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 1}));
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "9 mm"}));
    assert!((z(&s) - 11.0).abs() < 1e-6, "{}", z(&s));
    assert!(s.doc.assembly.joints.first().is_some_and(|j| j.exprs.is_empty()));
}

#[test]
fn renaming_a_parameter_carries_into_joints_and_deleting_it_is_refused() {
    let mut s = cubes();
    run(&mut s, "joint.create", json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": "gap + 1", "name": "Seat"}));
    run(&mut s, "parameters.rename", json!({"name": "gap", "new_name": "clearance"}));
    assert_eq!(s.doc.assembly.joints.first().and_then(|j| j.exprs.offset.clone()).as_deref(), Some("clearance + 1"));
    run(&mut s, "parameters.change", json!({"name": "clearance", "expression": "9 mm"}));
    assert!((place(&s, "B", Vec3::new(25.0, 5.0, 0.0)).z - 20.0).abs() < 1e-6);
    // The joint uses it, so it can't be deleted from under the joint.
    let e = s.execute("parameters.delete", &json!({"name": "clearance"})).unwrap_err().to_string();
    assert!(e.contains("joint Seat (offset)"), "{e}");
}

#[test]
fn a_joint_whose_expression_stops_working_out_is_left_out_with_the_reason() {
    let mut s = cubes();
    run(&mut s, "joint.create", json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": "gap", "name": "Seat"}));
    let at = b_corner(&s);
    // The gap becomes an angle: the offset no longer works out as a length. B stays where it
    // was (not thrown to an old number) and the solve says why.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "30 deg", "unit": "deg"}));
    assert!(near(b_corner(&s), at), "{:?}", b_corner(&s));
    let r = run(&mut s, "joint.solve", json!({}));
    let why = r["errors"][0]["why"].as_str().unwrap_or_default().to_string();
    assert!(why.contains("Seat") && why.contains("offset"), "{r}");
    // Fixed again, the joint places B again.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "2 mm", "unit": "mm"}));
    assert!((place(&s, "B", Vec3::new(25.0, 5.0, 0.0)).z - 12.0).abs() < 1e-6);
    assert_eq!(run(&mut s, "joint.solve", json!({}))["errors"], json!([]));
}

#[test]
fn a_value_that_changes_unit_with_the_joint_type_drops_its_expression() {
    let mut s = cubes();
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "values": ["gap"], "name": "Rail"}));
    // The slide becomes a turn: `gap` (a length) can't be its angle, so the turn keeps a number
    // and the joint stays in the solve.
    let r = run(&mut s, "joint.edit", json!({"joint": "Rail", "type": "revolute"}));
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(s.doc.assembly.joints.first().is_some_and(|j| j.exprs.is_empty()));
}

/// A limit typed as a number goes with a type change that changes its value's unit, as a limit
/// typed as an expression does. A hinge held to 0..90 degrees made a slider kept 0..1.5708 as
/// millimetres, and a slide of 10 mm stopped at 1.57 mm.
#[test]
fn a_limit_that_changes_unit_with_the_joint_type_goes() {
    let mut s = cubes();
    run(&mut s, "joint.create", json!({"type": "revolute", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "name": "Hinge"}));
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": 0, "max": 90}));
    let limit = |s: &Session| s.doc.assembly.joints.first().and_then(|j| j.limits.first().copied().flatten());
    // A cylindrical joint's first value is an angle too: the limit stays.
    run(&mut s, "joint.edit", json!({"joint": "Hinge", "type": "cylindrical"}));
    assert!(limit(&s).is_some_and(|(lo, hi)| lo.abs() < 1e-12 && (hi - 90f64.to_radians()).abs() < 1e-9), "{:?}", limit(&s));
    // A slider's is a distance: the limit goes, and the slide is not held.
    run(&mut s, "joint.edit", json!({"joint": "Hinge", "type": "slider"}));
    assert_eq!(limit(&s), None);
    let r = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 10}));
    assert!(r["warnings"].is_null(), "{r}");
    assert!(r["values"][0]["value"].as_f64().is_some_and(|v| (v - 10.0).abs() < 1e-9), "{r}");
}

/// A value goes back to 0 with a type change that changes its unit, wherever the joint keeps it:
/// the current value, the captured position and the timeline's Capture Position record. A hinge
/// captured at 90 degrees, driven to 30 and made a slider slid 0.524 mm, and Revert Position then
/// slid it 1.571 mm.
#[test]
fn a_value_that_changes_unit_with_the_joint_type_starts_again_at_zero() {
    let mut s = cubes();
    run(&mut s, "joint.create", json!({"type": "revolute", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "name": "Hinge"}));
    let joint = |s: &Session| s.doc.assembly.joints.first().cloned().unwrap_or_else(|| panic!("no joint"));
    let at = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0));
    let records = |s: &Session| -> Vec<Vec<f64>> {
        s.doc
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::CapturePosition { joints, .. } => Some(joints.iter().map(|c| c.values.clone())),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let seated = at(&s);
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 30}));
    assert!(records(&s).iter().any(|v| v.first().is_some_and(|v| *v > 1.0)), "{:?}", records(&s));
    // A cylindrical joint's first value is an angle too: the turn and the capture stay.
    run(&mut s, "joint.edit", json!({"joint": "Hinge", "type": "cylindrical"}));
    assert!((joint(&s).values[0] - 30f64.to_radians()).abs() < 1e-9, "{:?}", joint(&s).values);
    assert!(joint(&s).captured.is_some_and(|c| (c[0] - 90f64.to_radians()).abs() < 1e-9));
    run(&mut s, "joint.edit", json!({"joint": "Hinge", "type": "slider"}));
    assert_eq!(joint(&s).values, vec![0.0]);
    assert!(near(at(&s), seated), "{:?} {seated:?}", at(&s));
    assert_eq!(joint(&s).captured, Some(vec![0.0]));
    assert!(records(&s).iter().all(|v| v == &[0.0]), "{:?}", records(&s));
    run(&mut s, "component.revert_position", json!({}));
    assert!(near(at(&s), seated), "{:?} {seated:?}", at(&s));
}

/// Rewriting the timeline's record is not a new capture: a value that keeps its unit stays where
/// it was driven, and its captured position stays for Revert Position.
#[test]
fn a_value_that_keeps_its_unit_stays_when_the_record_is_rewritten() {
    for keep_in_place in [false, true] {
        let mut s = cubes();
        run(&mut s, "joint.create", json!({"type": "cylindrical", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "name": "Sleeve"}));
        let joint = |s: &Session| s.doc.assembly.joints.first().cloned().unwrap_or_else(|| panic!("no joint"));
        let corner = |s: &Session| [b_corner(s), place(s, "B", Vec3::new(25.0, 5.0, 0.0))];
        run(&mut s, "joint.drive", json!({"joint": "Sleeve", "values": [90, 10]}));
        run(&mut s, "component.capture_position", json!({}));
        run(&mut s, "joint.drive", json!({"joint": "Sleeve", "values": [30, 20]}));
        let before = corner(&s);
        // A ball's first value is an angle as the sleeve's is; its second was a distance.
        run(&mut s, "joint.edit", json!({"joint": "Sleeve", "type": "ball", "keep_in_place": keep_in_place}));
        assert_eq!(joint(&s).captured.map(|c| (c[0].to_degrees().round(), c[1])), Some((90.0, 0.0)), "{keep_in_place}");
        if keep_in_place {
            let after = corner(&s);
            assert!(near(before[0], after[0]) && near(before[1], after[1]), "{before:?} {after:?}");
        } else {
            assert!((joint(&s).values[0] - 30f64.to_radians()).abs() < 1e-9, "{:?}", joint(&s).values);
            run(&mut s, "component.revert_position", json!({}));
            assert!((joint(&s).values[0] - 90f64.to_radians()).abs() < 1e-9, "{:?}", joint(&s).values);
        }
    }
}

/// keep_in_place still holds the part where it is when the value restarts at 0: the offset
/// takes up the slide.
#[test]
fn a_type_change_that_keeps_the_part_in_place_restarts_the_value_too() {
    let mut s = cubes();
    run(&mut s, "joint.create", json!({"type": "revolute", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "name": "Hinge"}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let before = [b_corner(&s), place(&s, "B", Vec3::new(25.0, 5.0, 0.0))];
    run(&mut s, "joint.edit", json!({"joint": "Hinge", "type": "slider", "keep_in_place": true}));
    let after = [b_corner(&s), place(&s, "B", Vec3::new(25.0, 5.0, 0.0))];
    assert!(near(before[0], after[0]) && near(before[1], after[1]), "{before:?} {after:?}");
    assert!(s.doc.assembly.joints.first().is_some_and(|j| j.values == [0.0]));
}

#[test]
fn text_that_names_no_parameter_is_kept_as_a_number() {
    let mut s = cubes();
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": "3 mm", "angle": "0 deg", "values": ["2 * 2 mm"]}),
    );
    let j = s.doc.assembly.joints.first().cloned().unwrap_or_else(|| panic!("no joint"));
    assert!(j.exprs.is_empty(), "{:?}", j.exprs);
    assert!((j.offset - 3.0).abs() < 1e-12 && j.values.first().is_some_and(|v| (v - 4.0).abs() < 1e-12), "{j:?}");
}

/// A limit typed as an expression follows its parameter, and the value is held inside the new
/// limits (#20242).
#[test]
fn a_limit_typed_as_an_expression_follows_its_parameter() {
    let mut s = cubes();
    run(&mut s, "parameters.add", json!({"name": "stop", "expression": "15 mm"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "values": [10], "limits": [[0, "stop"]], "name": "Rail"}),
    );
    let z = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0)).z;
    let limits = |s: &Session| s.doc.assembly.joints.first().and_then(|j| j.limits.first().copied().flatten());
    assert_eq!(limits(&s), Some((0.0, 15.0)));
    assert!((z(&s) - 20.0).abs() < 1e-6, "{}", z(&s));
    // The stop comes in below the value: the limit follows and holds the slider at it.
    run(&mut s, "parameters.change", json!({"name": "stop", "expression": "6 mm"}));
    assert_eq!(limits(&s), Some((0.0, 6.0)));
    assert!((z(&s) - 16.0).abs() < 1e-6, "{}", z(&s));
    // It moves out again: the limit follows, and the value stays where the limit put it.
    run(&mut s, "parameters.change", json!({"name": "stop", "expression": "30 mm"}));
    assert_eq!(limits(&s), Some((0.0, 30.0)));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 40}));
    assert!((z(&s) - 40.0).abs() < 1e-6, "{}", z(&s));
    // The design and joint.list keep the expression; the minimum, a number, has none.
    let j = s.doc.assembly.joints.first().cloned().unwrap_or_else(|| panic!("no joint"));
    assert_eq!(j.exprs.limit(0), [None, Some("stop")]);
    let saved = serde_json::to_value(&j).unwrap_or_default();
    assert_eq!(saved["exprs"]["limits"], json!([[null, "stop"]]), "{saved}");
    let listed = run(&mut s, "joint.list", json!({}));
    assert_eq!(listed["joints"][0]["expressions"]["limits"], json!([[null, "stop"]]), "{listed}");
    // Renaming the parameter carries into the limit, and deleting it is refused.
    run(&mut s, "parameters.rename", json!({"name": "stop", "new_name": "travel"}));
    assert_eq!(s.doc.assembly.joints.first().map(|j| j.exprs.limit(0)), Some([None, Some("travel")]));
    let e = s.execute("parameters.delete", &json!({"name": "travel"})).unwrap_err().to_string();
    assert!(e.contains("joint Rail") && e.contains("maximum"), "{e}");
    // Numbers typed over the limits drop the expression: the limit stays when the parameter changes.
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": 0, "max": 25}));
    run(&mut s, "parameters.change", json!({"name": "travel", "expression": "5 mm"}));
    assert_eq!(limits(&s), Some((0.0, 25.0)));
    assert!(s.doc.assembly.joints.first().is_some_and(|j| j.exprs.is_empty()));
    // joint.limits keeps an expression too.
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": "-travel", "max": "travel"}));
    run(&mut s, "parameters.change", json!({"name": "travel", "expression": "3 mm"}));
    assert_eq!(limits(&s), Some((-3.0, 3.0)));
    assert!((z(&s) - 13.0).abs() < 1e-6, "{}", z(&s));
}

/// Limits whose expressions no longer work out (the minimum above the maximum, or a length that
/// became an angle) leave the joint out of the solve with the reason, as its other expressions do.
#[test]
fn a_limit_whose_expression_stops_working_out_is_left_out_with_the_reason() {
    let mut s = cubes();
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "values": [2], "limits": [["gap", 20]], "name": "Rail"}),
    );
    let z = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0)).z;
    assert!((z(&s) - 15.0).abs() < 1e-6, "{}", z(&s));
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "25 mm"}));
    let r = run(&mut s, "joint.solve", json!({}));
    let why = r["errors"][0]["why"].as_str().unwrap_or_default().to_string();
    assert!(why.contains("Rail") && why.contains("minimum comes out above the maximum"), "{r}");
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "30 deg", "unit": "deg"}));
    let r = run(&mut s, "joint.solve", json!({}));
    let why = r["errors"][0]["why"].as_str().unwrap_or_default().to_string();
    assert!(why.contains("Rail") && why.contains("minimum `gap`"), "{r}");
    // Fixed again, the joint is solved with the limit the parameter gives.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "4 mm", "unit": "mm"}));
    assert_eq!(run(&mut s, "joint.solve", json!({}))["errors"], json!([]));
    assert_eq!(s.doc.assembly.joints.first().and_then(|j| j.limits.first().copied().flatten()), Some((4.0, 20.0)));
}

/// A limit given only one end sets no limit, so it keeps no expression either: one kept would be
/// worked out against a missing other end and leave the joint out of the solve.
#[test]
fn a_limit_given_one_end_keeps_no_expression() {
    let mut s = cubes();
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "values": [2], "limits": [["gap"]], "name": "Rail"}),
    );
    assert_eq!(run(&mut s, "joint.solve", json!({}))["errors"], json!([]));
    let j = s.doc.assembly.joints.first().cloned().unwrap_or_else(|| panic!("no joint"));
    assert!(j.exprs.is_empty() && j.limits.first().copied().flatten().is_none(), "{j:?}");
}

/// #28018: a dialog sends an emptied Offset field as `""`. That is the field's default, like
/// leaving it out, not an expression to refuse.
#[test]
fn an_empty_offset_or_angle_is_read_as_left_out() {
    let z = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0)).z;
    let first = |s: &Session| s.doc.assembly.joints.first().cloned().unwrap_or_else(|| panic!("no joint"));
    // The joint the same picks give with those fields left out.
    let mut plain = cubes();
    run(&mut plain, "joint.create", json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}}));
    let plain_joint = first(&plain);
    for blank in ["", "  "] {
        let mut s = cubes();
        run(
            &mut s,
            "joint.create",
            json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": blank, "offset_x": blank, "offset_y": blank, "angle": blank}),
        );
        let j = first(&s);
        assert_eq!((j.offset, j.offset_xy, j.angle), (plain_joint.offset, plain_joint.offset_xy, plain_joint.angle));
        assert_eq!((j.offset, j.offset_xy), (0.0, [0.0, 0.0]));
        assert_eq!((j.exprs.offset, j.exprs.offset_x, j.exprs.offset_y, j.exprs.angle), (None, None, None, None));
        assert!(near(b_corner(&s), b_corner(&plain)), "{:?} {:?}", b_corner(&s), b_corner(&plain));
        assert!((z(&s) - 10.0).abs() < 1e-6, "{}", z(&s));
    }
    // Text that is not blank and not an expression is still refused.
    let mut s = cubes();
    let e = s.execute("joint.create", &json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": "5 +"}));
    assert!(e.is_err(), "{e:?}");
}

fn failure(s: &mut Session, id: &str, p: serde_json::Value) -> String {
    match s.execute(id, &p) {
        Ok(v) => panic!("{id} {p} should fail, gave {v}"),
        Err(e) => e.to_string(),
    }
}

/// The volume of every body in the design, in mm3.
fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

/// A slider along +X between occurrences `a` and `b` at the origin, starting at `values`.
fn slider(s: &mut Session, name: &str, a: &str, b: &str, values: serde_json::Value) {
    let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(s, "joint.create", json!({"type": "slider", "a": at(a), "b": at(b), "flip": true, "name": name, "values": values}));
}

/// A grounded part and a part on a slider at 3 mm, its value named `slide`; the root is active.
fn named_slider() -> Session {
    let mut s = Session::default();
    super::tests::part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    super::tests::part(&mut s, "Carriage", [30.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    slider(&mut s, "Rail", "Base", "Carriage", json!([3]));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rail", "name": "slide"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// [`named_slider`] and a reader: a 4 x 4 box in its own component, as tall as `reads`.
fn slider_and_reader(reads: &str) -> Session {
    let mut s = named_slider();
    run(&mut s, "component.create", json!({"name": "Reader"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": reads, "corner": [100, 0, 0]}));
    s
}

/// The slider to `to` in two frames of a drag, which leave `still` as it is, and its release, by the
/// next command or as the window does it.
fn drag_rail(s: &mut Session, to: f64, by_command: bool, still: impl Fn(&Session)) {
    for v in [to - 0.5, to] {
        run(s, "joint.drive", json!({"joint": "Rail", "value": v, "continuous": true, "frame": true, "quiet": true}));
        assert!(s.joint_value_hold.is_some(), "the drag holds the value");
        still(s);
    }
    // Any command without `frame` is the release.
    if by_command {
        run(s, "joint.list", json!({"quiet": true}));
    } else {
        s.end_joint_value_hold().unwrap();
    }
    assert!(s.joint_value_hold.is_none(), "the release ended the hold");
    assert!(s.issued_ids >= s.doc.next_id, "no id is given twice after an undo");
}

/// A plate and a stem welded on it, patterned by their features, `slide` times 200 apart. One more by a
/// drive, and one more by the release of a drag, each has its weld, and one undo takes each back.
#[test]
fn joint_value_that_counts_a_pattern_of_features_takes_the_weld_along() {
    let mut s = named_slider();
    let boxes = [("Plate", [-50, 470, -8], [100, 60, 8]), ("Stem", [-50, 496, 0], [100, 8, 40])];
    for (name, corner, [length, width, height]) in boxes {
        let p = json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new", "body_name": name});
        run(&mut s, "solid.box", p);
    }
    let world = s.world_state().unwrap();
    let face = |name: &str, p: [f64; 3]| {
        let index = world.body(name).unwrap().body.face_within(p.into(), 1e-6).unwrap().unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let line = [face("Plate", [0.0, 480.0, 0.0]), face("Stem", [0.0, 496.0, 20.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}}));
    let features: Vec<String> = s.doc.features.iter().filter(|f| f.component == 0).map(|f| f.name.clone()).collect();
    assert_eq!(features.len(), 2, "{features:?}");
    let count = "round(slide / 1 mm)";
    run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": count, "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 3);
    let undo = s.undo.len();
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 4}));
    assert_eq!((s.doc.welds.len(), s.undo.len()), (4, undo + 1), "a drive");
    drag_rail(&mut s, 5.0, false, |s| assert_eq!(s.doc.welds.len(), 4, "a frame makes no copy"));
    assert_eq!((s.doc.welds.len(), s.undo.len()), (5, undo + 2), "a drag");
    for left in [4, 3] {
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.welds.len(), left);
    }
}

/// A stud welded on a plate `slide` + 5 mm high, its foot at z = -8: on top of it at 8 - 8 = 0, after the release of
/// a drag to 8 at 13 - 8 = 5, and after an undo at 0 again.
#[test]
fn joint_value_that_raises_a_plate_takes_its_stud_along_at_the_release() {
    let mut s = named_slider();
    let plate = json!({"length": 200, "width": 60, "height": "slide + 5 mm", "corner": [-100, 470, -8], "operation": "new", "body_name": "Plate"});
    run(&mut s, "solid.box", plate);
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-80, 500, 0]]}));
    let stud = made["component"].as_u64().unwrap();
    let foot = |s: &Session| {
        let world = s.world_state().unwrap();
        let frames = s.placed_document().body_frames_with_source(&s.model.state());
        let name = frames.iter().find(|(_, _, owner, ..)| *owner == stud).map(|(name, ..)| name.clone()).unwrap();
        world.body(&name).unwrap().body.exact_bounds().unwrap().min.z
    };
    assert!(foot(&s).abs() < 1e-6, "{}", foot(&s));
    let undo = s.undo.len();
    drag_rail(&mut s, 8.0, true, |s| assert!(foot(s).abs() < 1e-6, "a frame leaves the plate: {}", foot(s)));
    assert!((foot(&s) - 5.0).abs() < 1e-6, "{}", foot(&s));
    assert_eq!(s.undo.len(), undo + 1, "one undo step for the drag");
    run(&mut s, "edit.undo", json!({}));
    assert!(foot(&s).abs() < 1e-6, "{}", foot(&s));
}

fn joint_value_of(s: &mut Session, joint: &str) -> f64 {
    let l = run(s, "joint.list", json!({"quiet": true}));
    l["joints"]
        .as_array()
        .and_then(|js| js.iter().find(|j| j["name"] == joint))
        .map_or(f64::NAN, |j| j["values"][0]["value"].as_f64().unwrap_or(f64::NAN))
}

/// A weld sized by the value of a joint that follows another has the size of the value the solve
/// ends with, not of the one before the command.
#[test]
fn joint_value_weld_size_follows_the_solve_and_undo_restores_it() {
    let mut s = Session::default();
    for (n, x) in [("P0", -1.0), ("P1", 30.0), ("P2", 60.0)] {
        super::tests::part(&mut s, n, [x, 199.0, -1.0]);
    }
    let base = occ(&s, "P0");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    slider(&mut s, "J1", "P0", "P1", json!([1.5]));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "J1", "name": "j1_p"}));
    slider(&mut s, "J2", "P1", "P2", json!(["2 * j1_p"]));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "J2", "name": "j2_p"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let weld = crate::tests::tee_weld(&mut s, 0, json!({"size": {"a": "j2_p"}}));
    run(&mut s, "weld.create", weld);
    let throat = |s: &Session| s.doc.welds[0].settings.size["a"];
    assert!((throat(&s) - 3.0).abs() < 1e-6, "{}", throat(&s));
    run(&mut s, "joint.drive", json!({"joint": "J1", "value": 2}));
    assert!((joint_value_of(&mut s, "J2") - 4.0).abs() < 1e-6);
    assert!((throat(&s) - 4.0).abs() < 1e-6, "{}", throat(&s));
    run(&mut s, "edit.undo", json!({}));
    assert!((throat(&s) - 3.0).abs() < 1e-6, "{}", throat(&s));
}

#[test]
fn joint_value_extrude_follows_the_drive_and_undo_restores_it() {
    let mut s = slider_and_reader("slide + 2 mm");
    let base = total_volume(&mut s);
    assert!(base > 0.0, "{base}");
    let at = |s: &mut Session, v: f64| {
        run(s, "joint.drive", json!({"joint": "Rail", "value": v}));
        total_volume(s)
    };
    let (three, nine) = (base, at(&mut s, 9.0));
    assert!((nine - three - 16.0 * 6.0).abs() < 1e-6, "{three} -> {nine}");
    run(&mut s, "edit.undo", json!({}));
    assert!((total_volume(&mut s) - three).abs() < 1e-6);
    assert!((joint_value_of(&mut s, "Rail") - 3.0).abs() < 1e-9);
    // The list shows the name.
    let l = run(&mut s, "joint.list", json!({}));
    assert_eq!(l["joints"][0]["params"], json!(["slide"]), "{l}");
    let p = run(&mut s, "parameters.list", json!({}));
    let row = p["parameters"].as_array().and_then(|a| a.iter().find(|r| r["name"] == "slide")).cloned().unwrap_or_default();
    assert_eq!(
        (&row["source"], &row["read_only"], &row["feature"], &row["input"]),
        (&json!("joint"), &json!(true), &json!("Rail"), &json!("distance")),
        "{row}"
    );
}

#[test]
fn joint_value_param_follower_expression_and_a_three_joint_chain_settle_in_one_command() {
    let mut s = Session::default();
    for (n, x) in [("P0", -1.0), ("P1", 30.0), ("P2", 60.0), ("P3", 90.0)] {
        super::tests::part(&mut s, n, [x, -1.0, -1.0]);
    }
    let base = occ(&s, "P0");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    slider(&mut s, "J1", "P0", "P1", json!([1]));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "J1", "name": "j1_p"}));
    slider(&mut s, "J2", "P1", "P2", json!(["2 * j1_p"]));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "J2", "name": "j2_p"}));
    slider(&mut s, "J3", "P2", "P3", json!(["j2_p + 1 mm"]));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "J3", "name": "j3_p"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Reader"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "j3_p", "corner": [200, 0, 0]}));
    assert!((joint_value_of(&mut s, "J3") - 3.0).abs() < 1e-6);
    let v0 = total_volume(&mut s);
    run(&mut s, "joint.drive", json!({"joint": "J1", "value": 4}));
    let (j2, j3) = (joint_value_of(&mut s, "J2"), joint_value_of(&mut s, "J3"));
    assert!((j2 - 8.0).abs() < 1e-6 && (j3 - 9.0).abs() < 1e-6, "{j2} {j3}");
    // The reader is as tall as the end of the chain: 9, not 3.
    assert!((total_volume(&mut s) - v0 - 16.0 * 6.0).abs() < 1e-6);
}

#[test]
fn joint_value_own_value_in_own_expression_is_refused() {
    let mut s = Session::default();
    super::tests::part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    super::tests::part(&mut s, "Carriage", [30.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "2 mm"}));
    // The joint's value comes from `gap`; the joint's value is then named.
    slider(&mut s, "Rail", "Base", "Carriage", json!(["gap"]));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rail", "name": "own"}));
    let before = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    // `gap` reading the joint's own value would close the circle.
    let e = failure(&mut s, "parameters.change", json!({"name": "gap", "expression": "own + 1 mm"}));
    assert!(e.contains("circular") && e.contains("own"), "{e}");
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), before);
    assert_eq!(s.doc.params.iter().find(|p| p.name == "gap").map(|p| p.expr.as_str()), Some("2 mm"));
}

#[test]
fn joint_value_four_bar_follower_updates_a_part() {
    let (mut s, _, _) = super::tests::four_bar();
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rocker", "name": "rk"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Reader"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "10 mm * (2 + cos(rk))", "corner": [200, 0, 0]}));
    let height = |s: &mut Session| 10.0 * (2.0 + joint_value_of(s, "Rocker").to_radians().det_cos());
    let v0 = total_volume(&mut s);
    run(&mut s, "joint.drive", json!({"joint": "Crank", "value": 60}));
    let v1 = total_volume(&mut s);
    assert!((v1 - v0).abs() > 1e-3, "the reader changed with the rocker: {v0} {v1}");
    let h = height(&mut s);
    let reader_volume = 16.0 * h;
    assert!(reader_volume > 0.0 && v1 > reader_volume, "{v1} {reader_volume}");
}

/// A loop whose origin sits on the face of a feature that reads a joint's value: the feature
/// moves the origin, which moves the value it reads. A joint value may change the model once and
/// the model may not change it again, so the command is refused, naming the parameter, the
/// feature and the joints, and the design is as it was.
#[test]
fn joint_value_loop_origin_on_the_readers_moved_face_is_refused() {
    let (mut s, _, _) = super::tests::four_bar();
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rocker", "name": "rk"}));
    run(&mut s, "component.activate", json!({"component": "Ground"}));
    run(&mut s, "solid.box", json!({"length": "20 mm + 12 mm * cos(rk)", "width": 10, "height": 5, "corner": [35, -5, -5], "body_name": "Pier"}));
    let before = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    let features = s.doc.features.len();
    let e = failure(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    assert!(e.contains("`rk` is circular") && e.contains("Rocker") && e.contains("uses it"), "{e}");
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), before, "the design is as it was");
    assert_eq!(s.doc.features.len(), features);
    // And it still rebuilds: the rocker's value reads as before.
    assert!(joint_value_of(&mut s, "Rocker").is_finite());
}

/// A four-bar whose pivot sits on the face of a pier that reads the rocker's value (the loop
/// of `joint_value_loop_origin_on_the_readers_moved_face_is_refused`), before the pivot moves.
fn pier_on_the_rocker() -> Session {
    let (mut s, _, _) = super::tests::four_bar();
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rocker", "name": "rk"}));
    run(&mut s, "component.activate", json!({"component": "Ground"}));
    run(&mut s, "solid.box", json!({"length": "20 mm + 12 mm * cos(rk)", "width": 10, "height": 5, "corner": [35, -5, -5], "body_name": "Pier"}));
    s
}

/// An edit that makes a loop is refused in a batch too, which leaves a run of edits to be evaluated
/// later: the step that reads the design fails with the reason, and after the way back to the
/// run's checkpoint the edit alone is refused.
#[test]
fn joint_value_loop_made_by_an_edit_left_for_later_is_refused() {
    let mut s = pier_on_the_rocker();
    let pier = s.doc.features.iter().find(|f| f.body_names.iter().any(|b| b == "Pier")).map(|f| f.id).expect("the pier");
    // 20 mm long, its middle is where the pivot is.
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "20 mm"}));
    run(&mut s, "timeline.edit", json!({"feature": pier, "set": {"length": "long"}}));
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    assert!(!s.joint_unsettled_now);
    let joints = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    let reads_rk = "20 mm + 12 mm * cos(rk)";
    let edit = json!({"feature": pier, "set": {"length": reads_rk}});
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    s.set_defer_edit_refreshes(true);
    run(&mut s, "timeline.edit", edit.clone());
    s.set_defer_edit_refreshes(false);
    assert!(s.deferred_dirty(), "the edit is left for later");
    let e = failure(&mut s, "select.clear", json!({}));
    assert!(e.contains("`rk` is circular"), "{e}");
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    assert!(!s.joint_unsettled_now, "the design of the checkpoint settles");
    let e = failure(&mut s, "timeline.edit", edit);
    assert!(e.contains("`rk` is circular"), "{e}");
    // A parameter's change is not left for later: what it gives hangs on the joint's value.
    s.set_defer_edit_refreshes(true);
    let e = failure(&mut s, "parameters.change", json!({"name": "long", "expression": reads_rk}));
    s.set_defer_edit_refreshes(false);
    assert!(e.contains("`rk` is circular"), "{e}");
    assert!(!s.deferred_dirty() && !s.joint_unsettled_now);
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), joints, "the design is as it was");
}

/// A refused loop leaves the undo and redo steps as they were.
#[test]
fn joint_value_refused_loop_keeps_the_undo_and_redo_steps() {
    let mut s = pier_on_the_rocker();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [300, 0, 0]}));
    run(&mut s, "edit.undo", json!({}));
    let steps = (s.undo.len(), s.redo.len());
    assert_eq!(steps.1, 1, "something to redo");
    failure(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    assert_eq!((s.undo.len(), s.redo.len()), steps);
}

/// At the undo cap a refused loop keeps the design, the oldest step and the newest.
#[test]
fn joint_value_refused_loop_at_the_undo_cap_keeps_the_design_and_history() {
    let mut s = pier_on_the_rocker();
    while s.undo.len() < crate::MAX_UNDO {
        let step = crate::Snapshot::of(&s, "filler");
        s.undo.push(step);
    }
    s.trim_undo_history();
    assert_eq!(s.undo.len(), crate::MAX_UNDO);
    let (oldest, newest) = (s.undo.first().map(|x| x.doc.clone()), s.undo.last().map(|x| x.doc.clone()));
    let joints = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    failure(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), joints, "the design is as it was");
    assert_eq!(s.undo.len(), crate::MAX_UNDO);
    assert!(s.undo.first().map(|x| &x.doc).zip(oldest.as_ref()).is_some_and(|(a, b)| Arc::ptr_eq(a, b)), "the oldest step is kept");
    assert!(s.undo.last().map(|x| &x.doc).zip(newest.as_ref()).is_some_and(|(a, b)| Arc::ptr_eq(a, b)), "and no step of the refused command");
}

/// Deleting the component being worked in goes to the root. When the delete is refused for a loop,
/// the session is still in that component, so what is drawn next goes where it would have gone.
#[test]
fn joint_value_refused_delete_of_the_active_component_stays_in_it() {
    let mut s = pier_on_the_rocker();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Extra"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [300, 0, 0]}));
    // The pivot goes onto the pier's face as in a design opened so; the next command is judged
    // as in a settled one, so its refresh finds the loop and refuses it.
    s.joint_unsettled_now = true;
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    s.joint_unsettled_now = false;
    let working_in = (s.active_component, s.active_occurrence_path.clone());
    assert_eq!(Some(working_in.0), s.doc.find_component("Extra"));
    let e = failure(&mut s, "component.delete", json!({"component": "Extra"}));
    assert!(e.contains("`rk` is circular"), "{e}");
    assert!(s.doc.find_component("Extra").is_some(), "the component is back");
    assert_eq!((s.active_component, s.active_occurrence_path.clone()), working_in);
}

/// A design that is unsettled already (opened so) edits: unrelated edits succeed, the joint
/// values stay as the model read them, and the reader shows the reason as its error.
#[test]
fn joint_value_unsettled_design_still_edits_and_the_reader_shows_the_reason() {
    let mut s = pier_on_the_rocker();
    // As if the design were opened with the pivot on the pier's face.
    s.joint_unsettled_now = true;
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    assert!(s.joint_unsettled_now, "the design is unsettled");
    let circular = |s: &Session| {
        s.doc.features.iter().filter_map(|f| s.model.result(f.id)).any(|r| r.error.as_deref().is_some_and(|e| e.contains("`rk` is circular")))
    };
    assert!(circular(&s), "the reader fails with the reason");
    let values = joint_value_of(&mut s, "Rocker");
    for (n, x) in [("Extra", 300), ("Extra 2", 320)] {
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [x, 0, 0], "body_name": n}));
        assert!(s.doc.features.iter().any(|f| f.body_names.iter().any(|b| b == n)), "the unrelated edit went through");
        assert!((joint_value_of(&mut s, "Rocker") - values).abs() < 1e-9, "the values do not creep with each refresh");
        assert!(circular(&s), "the reader still shows the reason");
    }
}

/// A count that changes in an unsettled design leaves the Component Pattern and its copies in
/// step: the way back to the placements of before keeps the copies the Pattern now lists.
#[test]
fn joint_value_unsettled_design_keeps_component_pattern_copies_in_step() {
    let mut s = pier_on_the_rocker();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "5", "unit": ""}));
    let seed = run(&mut s, "component.create", json!({"name": "Peg"}))["occurrence"].as_u64().expect("the seed's id");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [300, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Peg"], "dir1": [0, 0, 1], "count1": "n", "spacing1": 20}));
    s.joint_unsettled_now = true;
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    for n in [3, 5, 2] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": n.to_string()}));
        assert!(s.joint_unsettled_now, "the design is still unsettled");
        let peg = s.doc.components.iter().find(|c| c.name == "Peg").map(|c| c.id).expect("the Peg component");
        let mut placed: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == peg && o.id != seed).map(|o| o.id).collect();
        let mut listed: Vec<u64> = s
            .doc
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Pattern { occurrences, .. } => Some(occurrences.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        placed.sort_unstable();
        listed.sort_unstable();
        assert_eq!(placed.len(), n - 1, "count {n}: the seed and its copies");
        assert_eq!(placed, listed, "count {n}: every copy is one the Pattern lists");
    }
}

/// A release that finds the design unsettled fails, and the history, the ids and the design go
/// back to where the drag started.
#[test]
fn joint_value_release_that_finds_a_cycle_restores_the_history() {
    let mut s = pier_on_the_rocker();
    s.joint_unsettled_now = true;
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    // The drag starts from a design not known to be unsettled.
    s.joint_unsettled_now = false;
    let (undo, revision) = (s.undo.len(), s.design_revision.clone());
    let joints = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    run(&mut s, "joint.drive", json!({"joint": "Crank", "value": 10, "continuous": true, "frame": true, "quiet": true}));
    let e = failure(&mut s, "joint.drive", json!({"joint": "Crank", "value": 10, "continuous": true, "quiet": true}));
    assert!(e.contains("`rk` is circular"), "{e}");
    assert_eq!((s.undo.len(), &s.design_revision), (undo, &revision), "the history is as the drag found it");
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), joints, "and the design");
}

/// A failed release puts back the redo steps the drag's first frame superseded.
#[test]
fn joint_value_failed_release_keeps_the_redo_steps() {
    let mut s = pier_on_the_rocker();
    s.joint_unsettled_now = true;
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    // An unrelated edit and its undo, on a design known to be unsettled, leave a step to redo.
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [300, 0, 0], "body_name": "Extra"}));
    run(&mut s, "edit.undo", json!({}));
    // The drag starts from a design not known to be unsettled.
    s.joint_unsettled_now = false;
    let steps = (s.undo.len(), s.redo.len());
    assert_eq!(steps.1, 1, "something to redo");
    let joints = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    for v in [10, 20] {
        run(&mut s, "joint.drive", json!({"joint": "Crank", "value": v, "continuous": true, "frame": true, "quiet": true}));
    }
    failure(&mut s, "joint.drive", json!({"joint": "Crank", "value": 20, "continuous": true, "quiet": true}));
    assert_eq!((s.undo.len(), s.redo.len()), steps, "the history is as the drag found it");
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), joints, "and the design");
    s.joint_unsettled_now = true;
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.features.iter().any(|f| f.body_names.iter().any(|b| b == "Extra")), "redo brings the edit back");
}

/// At the undo cap the frames of a drag do not evict the oldest steps, and a failed release
/// leaves the history as the drag found it.
#[test]
fn joint_value_failed_release_at_the_undo_cap_keeps_the_history() {
    let mut s = pier_on_the_rocker();
    s.joint_unsettled_now = true;
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    s.joint_unsettled_now = false;
    while s.undo.len() < crate::MAX_UNDO {
        let step = crate::Snapshot::of(&s, "filler");
        s.undo.push(step);
    }
    s.trim_undo_history();
    let (oldest, newest) = (s.undo.first().map(|x| x.doc.clone()), s.undo.last().map(|x| x.doc.clone()));
    for v in [10, 20] {
        run(&mut s, "joint.drive", json!({"joint": "Crank", "value": v, "continuous": true, "frame": true, "quiet": true}));
    }
    failure(&mut s, "joint.drive", json!({"joint": "Crank", "value": 20, "continuous": true, "quiet": true}));
    assert_eq!(s.undo.len(), crate::MAX_UNDO);
    assert!(s.undo.first().map(|x| &x.doc).zip(oldest.as_ref()).is_some_and(|(a, b)| Arc::ptr_eq(a, b)), "the oldest step is kept");
    assert!(s.undo.last().map(|x| &x.doc).zip(newest.as_ref()).is_some_and(|(a, b)| Arc::ptr_eq(a, b)), "and no step of the drag");
}

/// The frames of one drag are one undo step: the design the drag began with.
#[test]
fn joint_value_frames_of_one_drag_are_one_undo_step() {
    let mut s = pier_on_the_rocker();
    let undo = s.undo.len();
    let joints = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    let volume_before = total_volume(&mut s);
    for i in 0..50 {
        run(&mut s, "joint.drive", json!({"joint": "Crank", "value": 5 + i, "continuous": true, "frame": true, "quiet": true}));
    }
    assert_eq!(s.undo.len(), undo + 1, "one step for the whole drag");
    // Any command without `frame` is the release.
    let volume_after = total_volume(&mut s);
    assert!(s.joint_value_hold.is_none(), "the release ended the hold");
    assert!((volume_after - volume_before).abs() > 1e-6, "the reader rebuilt to the dragged value: {volume_before} -> {volume_after}");
    assert_eq!(s.undo.len(), undo + 1, "the release adds no step");
    assert_ne!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), joints, "the drag moved the joint");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), joints, "one undo is the design before the drag");
    assert_eq!(s.undo.len(), undo);
}

/// A refused circular command evaluates for its own refresh and for the restore, and not again
/// for the design it built before it was refused.
#[test]
fn joint_value_refused_loop_evaluates_once_for_the_restore() {
    let mut s = pier_on_the_rocker();
    let before = s.evaluations;
    failure(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    // The command's refresh evaluates twice (the build, and the settle round that finds the
    // cycle) and the restore once; the start design is not evaluated a second time by the
    // failing refresh as well (that would make four).
    assert_eq!(
        s.evaluations,
        before + 3,
        "the command's refresh and the restore, no more: this guards the skip in `fail_unsettled_readers` when `joint_cycle_refused && depth > 0` (without it the count would be 4)"
    );
}

/// A grounded part and `n` parts, each on a slider `S1`, `S2`, ... to the grounded one.
fn sliders(n: usize) -> Session {
    let mut s = Session::default();
    super::tests::part(&mut s, "Base", [-1.0, -1.0, -1.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    for i in 1..=n {
        let part = format!("P{i}");
        super::tests::part(&mut s, &part, [30.0 * i as f64, -1.0, -1.0]);
        slider(&mut s, &format!("S{i}"), "Base", &part, json!([0]));
    }
    s
}

/// Puts part `Pn` of [`sliders`] on its slider `Sn` again, with an expression for its value.
fn slide_by(s: &mut Session, n: usize, expression: &str) {
    run(s, "joint.delete", json!({"joint": format!("S{n}")}));
    slider(s, &format!("S{n}"), "Base", &format!("P{n}"), json!([expression]));
}

/// A value that comes back to itself through joints without a name is a circle too: S1 reads S2's
/// value, and links carry S1 on to S2, directly or by way of S3.
#[test]
fn joint_value_circle_through_an_unnamed_joint_is_refused() {
    for by_way_of_a_third in [false, true] {
        let mut s = sliders(3);
        run(&mut s, "parameters.name_joint_value", json!({"joint": "S2", "name": "q"}));
        slide_by(&mut s, 1, "q + 1 mm");
        let last = if by_way_of_a_third {
            run(&mut s, "joint.motion_link", json!({"a": "S1", "b": "S3", "ratio": 1}));
            "S3"
        } else {
            "S1"
        };
        let before = serde_json::to_value(&s.doc.assembly).unwrap_or_default();
        let e = failure(&mut s, "joint.motion_link", json!({"a": last, "b": "S2", "ratio": 1}));
        assert!(e.contains("circular") && e.contains("`q`"), "{e}");
        assert_eq!(serde_json::to_value(&s.doc.assembly).unwrap_or_default(), before, "the design is as it was");
    }
    // A chain through an unnamed joint that does not close is fine: S1 drives S3, S3 drives S2.
    let mut s = sliders(4);
    run(&mut s, "joint.motion_link", json!({"a": "S1", "b": "S3", "ratio": 1}));
    run(&mut s, "joint.motion_link", json!({"a": "S3", "b": "S2", "ratio": 1}));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "S2", "name": "q"}));
    slide_by(&mut s, 4, "q + 1 mm");
    run(&mut s, "joint.drive", json!({"joint": "S1", "value": 5}));
    assert!((joint_value_of(&mut s, "S4") - 6.0).abs() < 1e-6);
}

/// Values that change with every solve are not taken for settled: the command is refused, and a
/// design opened so stays where it was.
#[test]
fn joint_value_that_never_settles_is_refused_and_does_not_creep() {
    let mut s = sliders(2);
    run(&mut s, "parameters.name_joint_value", json!({"joint": "S1", "name": "own"}));
    // No command makes this circle: it is put into the design as a file could have it.
    s.doc_mut().assembly.joints[0].exprs.values = vec![Some("own + 1 mm".into())];
    let before = serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default();
    let e = failure(&mut s, "joint.drive", json!({"joint": "S2", "value": 5}));
    assert!(e.contains("circular") && e.contains("`own`") && e.contains("`S1`"), "{e}");
    assert_eq!(serde_json::to_value(&s.doc.assembly.joints).unwrap_or_default(), before, "the design is as it was");
    // Known to be so now, other edits are made and S1 stays.
    run(&mut s, "joint.drive", json!({"joint": "S2", "value": 5}));
    assert!((joint_value_of(&mut s, "S2") - 5.0).abs() < 1e-6);
    assert!(joint_value_of(&mut s, "S1").abs() < 1e-6, "{}", joint_value_of(&mut s, "S1"));
}

/// A joint value that moves by less than a solve's rounding still reaches what multiplies it.
#[test]
fn joint_value_small_change_reaches_the_expression_that_multiplies_it() {
    let mut s = sliders(3);
    run(&mut s, "parameters.name_joint_value", json!({"joint": "S1", "name": "p"}));
    slide_by(&mut s, 2, "p * 0.000001");
    run(&mut s, "parameters.name_joint_value", json!({"joint": "S2", "name": "q"}));
    slide_by(&mut s, 3, "q * 1000000");
    let id = |n: &str| s.doc.assembly.joints.iter().find(|j| j.name == n).map_or(0, |j| j.id);
    let (first, third) = (id("S1"), id("S3"));
    let st = s.model.state();
    let mut frame = (*s.doc).clone();
    super::drive_preview(&mut frame, &st, first, 0, 1.0);
    let third_now = solidcraft_doc::joints::joint_values(&frame.assembly)[&third][0];
    assert!((third_now - 1.0).abs() < 1e-6, "in a drag's frame: {third_now}");
    run(&mut s, "joint.drive", json!({"joint": "S1", "value": 1}));
    assert!((joint_value_of(&mut s, "S3") - 1.0).abs() < 1e-6);
}

/// A feature before a captured position reads the joint's value as it is now, also in a design
/// with a named driven dimension.
#[test]
fn joint_value_before_a_captured_position_is_read_as_it_is_now() {
    let volume = |driven: bool| {
        let mut s = slider_and_reader("slide + 2 mm");
        if driven {
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [230, 40]}));
            run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 9}));
        run(&mut s, "component.capture_position", json!({}));
        assert_eq!(s.doc.assembly.joints[0].base_values, Some(vec![3.0]), "captured, with the value from before");
        total_volume(&mut s)
    };
    // Two 2 mm cubes and the 4 x 4 reader, 9 + 2 mm tall.
    assert!((volume(false) - 192.0).abs() < 1e-6, "{}", volume(false));
    assert!((volume(true) - 192.0).abs() < 1e-6, "{}", volume(true));
}

/// A name stored while a drag holds the joint's value leaves what reads the value to be built when
/// the drag ends, also in a design with a named driven dimension.
#[test]
fn joint_value_name_stored_in_a_drag_leaves_the_reader_to_be_built_at_its_end() {
    for driven in [false, true] {
        let mut s = slider_and_reader("slide + 2 mm");
        if driven {
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [230, 40]}));
            run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 9, "continuous": true, "frame": true, "quiet": true}));
        assert!(s.joint_value_hold.is_some(), "driven {driven}: the drag holds the value");
        // The last frame finds a name to store.
        let named = s.doc.features.iter().find(|f| !f.body_names.is_empty()).map(|f| f.id).expect("a feature with a body");
        s.doc_mut().feature_mut(named).expect("the feature").body_names.clear();
        s.pin_body_names();
        assert!(s.doc.feature(named).is_some_and(|f| !f.body_names.is_empty()), "driven {driven}: the name is stored");
        // Any command without `frame` is the release. Two 2 mm cubes and the 4 x 4 reader, 9 + 2 mm tall.
        let volume = total_volume(&mut s);
        assert!(s.joint_value_hold.is_none(), "driven {driven}: the release ended the hold");
        assert!((volume - 192.0).abs() < 1e-6, "driven {driven}: {volume}");
    }
}

/// A failed release also puts back which joints were moved since the last captured position.
#[test]
fn joint_value_failed_release_restores_the_uncaptured_joints() {
    let mut s = pier_on_the_rocker();
    s.joint_unsettled_now = true;
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "a": {"occurrence": "Ground", "face": [40, 0, 0]}}));
    s.joint_unsettled_now = false;
    let bases = s.pending_joint_bases.clone();
    run(&mut s, "joint.drive", json!({"joint": "Crank", "value": 10, "continuous": true, "frame": true, "quiet": true}));
    assert_ne!(s.pending_joint_bases, bases, "the frame moved a joint");
    failure(&mut s, "joint.drive", json!({"joint": "Crank", "value": 10, "continuous": true, "quiet": true}));
    assert_eq!(s.pending_joint_bases, bases);
}

/// #38737: a reach leaves a value that an expression sets where it is, and names the expression. A
/// slider at a plain number moves, and names none.
#[test]
fn a_reach_that_an_expression_stops_names_it() {
    let mut s = cubes();
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"occurrence": "A", "point": [10, 5, 5], "z": [1, 0, 0], "x": [0, 1, 0]},
            "b": {"occurrence": "B", "point": [20, 5, 5], "z": [1, 0, 0], "x": [0, 1, 0]}, "flip": true, "name": "Slide", "values": ["gap"]}),
    );
    let at = b_corner(&s);
    let ask = json!({"occurrence": "B", "at": [at.x, at.y, at.z], "point": [at.x + 15.0, at.y, at.z]});
    let r = run(&mut s, "joint.reach", ask.clone());
    assert_eq!((&r["moved"], &r["reached"]), (&json!(false), &json!(false)), "{r}");
    assert_eq!(r["stopped_by_expression"], json!([{"joint": "Slide", "value": "distance", "expression": "gap"}]), "{r}");
    assert!(near(b_corner(&s), at));
    // Driven, it drops the expression, and the same reach gets there.
    run(&mut s, "joint.drive", json!({"joint": "Slide", "value": 5}));
    let r = run(&mut s, "joint.reach", ask);
    assert_eq!((&r["reached"], r.get("stopped_by_expression")), (&json!(true), None), "{r}");
}
