//! Joints whose offset, angle or values are typed as expressions follow the parameters they name.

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

/// In an inch design a slider's value and limit typed as `w + 0.1` and `w + 0.3` read the bare
/// numbers in inches, as a feature's distance and a plane's offset do (#31221): with `w` at
/// 0.2 in the slider stands 0.3 in (7.62 mm) out, held at 0.5 in (12.7 mm), and both follow `w`.
#[test]
fn in_an_inch_design_a_slider_value_and_limit_read_bare_numbers_in_inches() {
    let mut s = cubes();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "values": ["w + 0.1"], "limits": [[0, "w + 0.3"]], "name": "Rail"}),
    );
    let z = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0)).z;
    let limits = |s: &Session| s.doc.assembly.joints.first().and_then(|j| j.limits.first().copied().flatten());
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    assert!(close(z(&s), 10.0 + 7.62), "{}", z(&s));
    assert!(limits(&s).is_some_and(|(lo, hi)| close(lo, 0.0) && close(hi, 12.7)), "{:?}", limits(&s));
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "0.5"}));
    assert!(close(z(&s), 10.0 + 15.24), "{}", z(&s));
    assert!(limits(&s).is_some_and(|(_, hi)| close(hi, 20.32)), "{:?}", limits(&s));
}

/// The commands read a joint length as the refresh after them does. In an inch design with `w` at
/// 0.2 in, limits of `1 - w` to `2 - w` are 20.32 to 45.72 mm, so a slider at 30 mm stays there:
/// read in millimetres (-4.08 to -3.08 mm), the command held it at -3.08 mm and the refresh then
/// at 20.32 mm. Driven to `1 - w`, it goes to 20.32 mm.
#[test]
fn in_an_inch_design_joint_commands_read_a_length_beside_a_parameter_as_the_refresh_does() {
    let mut s = cubes();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "values": [30], "name": "Rail"}));
    let z = |s: &Session| place(s, "B", Vec3::new(25.0, 5.0, 0.0)).z;
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    assert!(close(z(&s), 40.0), "{}", z(&s));
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": "1 - w", "max": "2 - w"}));
    let limits = s.doc.assembly.joints.first().and_then(|j| j.limits.first().copied().flatten());
    assert!(limits.is_some_and(|(lo, hi)| close(lo, 20.32) && close(hi, 45.72)), "{limits:?}");
    assert!(close(z(&s), 40.0), "the slider stays at 30 mm: {}", z(&s));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": "1 - w"}));
    assert!(close(z(&s), 10.0 + 20.32), "{}", z(&s));
    // Read this way, a number with a thousands separator is still refused, as wherever a value is
    // given (#37974): a joint's limit and drive, and a move's translation.
    let b = occ(&s, "B");
    for (cmd, p) in [
        ("joint.limits", json!({"joint": "Rail", "min": 0, "max": "1 000 - w"})),
        ("joint.drive", json!({"joint": "Rail", "value": "1 000"})),
        ("occurrence.move", json!({"occurrence": b, "translate": ["1 000 - w", 0, 0]})),
    ] {
        let why = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(why.contains("write the digits without a space"), "{cmd}: {why}");
    }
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
