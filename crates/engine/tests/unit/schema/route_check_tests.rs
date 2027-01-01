use super::{RouteCheckParams, RouteChecked};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};
use serde_json::json;

#[test]
fn route_check_params_list_their_keys() {
    assert_keys(
        input_schema_for::<RouteCheckParams>(),
        &[
            "against",
            "anchors",
            "budget_s",
            "current_pose",
            "cut_length",
            "from",
            "guide",
            "index",
            "installed",
            "joint",
            "lengths",
            "od",
            "radius",
            "route",
            "samples",
            "solved_against",
            "study",
            "to",
            "wall",
        ],
    );
}

#[test]
fn route_check_guide_requires_the_pick_and_corner_geometry() {
    let input = input_schema_for::<RouteCheckParams>();
    let root = input.as_value();
    let mut call = json!({
        "route": 1, "current_pose": true, "od": 4,
        "guide": {"occurrence": "A:1", "point": [0, 0, 12], "along": [1, 0, 0], "normal": [0, 1, 0], "radius": 8}
    });
    assert!(conforms(root, root, &call));
    for field in ["occurrence", "point", "along", "normal", "radius"] {
        let mut missing = call.clone();
        missing["guide"].as_object_mut().unwrap().remove(field);
        assert!(!conforms(root, root, &missing), "missing {field}");
        missing["guide"][field] = json!(null);
        assert!(!conforms(root, root, &missing), "null {field}");
    }
    for radius in [0, -1, 1_000_001] {
        let mut invalid = call.clone();
        invalid["guide"]["radius"] = json!(radius);
        assert!(!conforms(root, root, &invalid), "radius {radius}");
    }
    let mut both = call.clone();
    both["wall"] = json!({"occurrence": "A:1", "point": [0, 0, 12], "normal": [0, 1, 0]});
    assert!(!conforms(root, root, &both));
    both["guide"] = json!(null);
    assert!(conforms(root, root, &both));
    call["guide"]["extra"] = json!(true);
    assert!(!conforms(root, root, &call));
}

#[test]
fn route_check_schema_separates_current_pose_from_motion() {
    let input = input_schema_for::<RouteCheckParams>();
    let root = input.as_value();
    for (call, valid) in [
        (json!({"route": 1, "current_pose": true}), true),
        (json!({"route": 1, "current_pose": true, "installed": true}), true),
        (json!({"route": 1, "study": "Scan", "installed": true}), true),
        (json!({"route": 1, "current_pose": true, "installed": "yes"}), false),
        (json!({"route": 1, "current_pose": true, "installed": true, "od": 4}), false),
        (json!({"route": 1, "current_pose": true, "installed": true, "lengths": [30]}), false),
        (json!({"route": 1, "current_pose": true, "installed": true, "lengths": null}), true),
        (json!({"route": 1, "current_pose": true, "installed": true, "against": [2]}), false),
        (json!({"route": 1, "current_pose": true, "installed": true, "solved_against": [2]}), true),
        (json!({"route": 1, "study": "Scan"}), true),
        (json!({"route": 1, "current_pose": false, "joint": "Turn", "from": 0, "to": 90, "samples": 2}), true),
        (json!({"route": 1}), false),
        (json!({"route": 1, "current_pose": false}), false),
        (json!({"route": 1, "current_pose": true, "study": "Scan"}), false),
        (json!({"route": 1, "current_pose": true, "joint": "Turn", "from": 0, "to": 90}), false),
        (json!({"route": 1, "current_pose": true, "samples": 2}), false),
        (json!({"route": 1, "joint": "Turn", "from": 0}), false),
    ] {
        assert_eq!(conforms(root, root, &call), valid, "{call}");
    }
}

/// The anchor's own keys: what an entry of `anchors` takes, the `round` flag and a cable's
/// `direction` and `slides`, and a flat cable's `normal`, included.
#[test]
fn route_check_anchor_lists_its_keys() {
    let binding = input_schema_for::<RouteCheckParams>();
    let schema = binding.as_value();
    let item = &schema["properties"]["anchors"]["items"];
    let anchor = match item.get("properties") {
        Some(properties) => properties,
        None => &schema["$defs"]["RouteAnchorParam"]["properties"],
    };
    let mut keys: Vec<&str> = anchor.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["direction", "normal", "occurrence", "point", "radius", "round", "slides"]);
}

#[test]
fn route_check_covers_each_solved_target_by_its_body_paths() {
    let mut s = session_at(ParamCheck::Warn);
    let schema = output_schema_for::<RouteChecked>();
    let schema = schema.as_value();
    s.execute("component.create", &json!({"name": "Frame"})).unwrap();
    s.execute("component.create", &json!({"name": "Block", "parent": "Frame"})).unwrap();
    s.execute("solid.box", &json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    // A straight 30 mm cable is clear of the box. The frame and its child select
    // that same placement, so a single body verdict covers both occurrences.
    let mut call = json!({
        "anchors": [{"occurrence": "root", "point": [0, 0, 0]}, {"occurrence": "root", "point": [30, 0, 0]}],
        "lengths": [30], "od": 2, "current_pose": true, "solved_against": ["Frame:1", "Block:1"]
    });
    let covered = s.execute("route.check", &call).unwrap();
    assert!(conforms(schema, schema, &covered) && covered.get("warnings").is_none(), "{covered}");
    assert_eq!(covered["solved_interference"]["decided"], 1);
    assert_eq!(covered["solved_interference"]["samples"][0]["parts"][0]["result"], "no_overlap");

    // A second body on Block cannot stand in for an empty occurrence. Keep both
    // real verdicts and report the missing target independently of their count.
    s.execute("solid.box", &json!({"corner": [120, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    s.execute("component.create", &json!({"name": "Empty", "parent": "root"})).unwrap();
    call["solved_against"] = json!(["Empty:1", "Block:1"]);
    let partial = s.execute("route.check", &call).unwrap();
    assert!(conforms(schema, schema, &partial) && partial.get("param_warnings").is_none(), "{partial}");
    assert_eq!(partial["solved_interference"]["decided"], 2);
    assert_eq!(partial["solved_interference"]["undecided"], 0);
    assert_eq!(partial["warnings"].as_array().unwrap().len(), 1);
    assert!(partial["warnings"][0].as_str().unwrap().contains("Empty:1"), "{partial}");
    call["solved_against"] = json!(["Empty:1"]);
    assert!(s.execute("route.check", &call).unwrap_err().to_string().contains("`solved_against` lists no parts with bodies"));
}

#[test]
fn a_saved_minimum_checks_the_defined_path_without_rounding_or_resizing_it() {
    let mut s = session_at(ParamCheck::Warn);
    let schema = output_schema_for::<RouteChecked>();
    let schema = schema.as_value();
    let mut anchors = json!([
        {"occurrence": "root", "point": [0, 0, 2]},
        {"occurrence": "root", "point": [10, 0, 2], "round": true, "radius": 5},
        {"occurrence": "root", "point": [10, 10, 2]}
    ]);
    s.execute("route.create", &json!({"name": "Path", "anchors": anchors, "min_bend_radius": 6})).unwrap();
    let check = json!({"route": "Path", "current_pose": true});
    let rounded = s.execute("route.check", &check).unwrap();
    assert!(conforms(schema, schema, &rounded) && rounded.get("param_warnings").is_none(), "{rounded}");
    let risk = &rounded["path_bend_risk"];
    assert_eq!(risk["sample"], 0);
    assert_eq!(risk["anchor"], 1);
    assert_eq!(risk["radius_mm"], 5.0);
    assert_eq!(risk["min_bend_radius_mm"], 6.0);
    assert_eq!(risk["at"][2], 2.0);
    // An R5 quarter circle leaves 5 mm on each straight. The design target is not R6 geometry.
    let expected = 10.0 + 5.0 * std::f64::consts::FRAC_PI_2;
    assert!((rounded["routed_mm"][0].as_f64().unwrap() - expected).abs() < 1e-9);
    let equal = s.execute("route.check", &json!({"route": "Path", "current_pose": true, "radius": 5})).unwrap();
    assert!(equal.get("path_bend_risk").is_none());
    assert_eq!(equal["rounded"], rounded["rounded"]);
    assert_eq!(equal["routed_mm"], rounded["routed_mm"]);

    anchors[1] = json!({"occurrence": "root", "point": [10, 0, 2]});
    s.execute("route.edit", &json!({"route": "Path", "anchors": anchors})).unwrap();
    let sharp = s.execute("route.check", &check).unwrap();
    assert_eq!(sharp["path_bend_risk"]["radius_mm"], 0.0);
    assert_eq!(sharp["path_bend_risk"]["at"], json!([10.0, 0.0, 2.0]));
    assert_eq!(sharp["routed_mm"], json!([20.0]));
    assert!(sharp["turns"][0].get("radius_mm").is_none());
    assert!(sharp.get("rounded").is_none());
    anchors[1]["round"] = json!(true);
    assert!(s.execute("route.edit", &json!({"route": "Path", "anchors": anchors})).is_err());
    s.execute("route.edit", &json!({"route": "Path", "min_bend_radius": null})).unwrap();
    let old = s.execute("route.check", &json!({"route": "Path", "current_pose": true, "radius": 7})).unwrap();
    assert!(old.get("path_bend_risk").is_none());
    assert_eq!(old["turns"][0]["radius_mm"], 7.0);
}

#[test]
fn installed_cable_turn_warns_without_inventing_a_sweep_radius_or_location() {
    let mut s = session_at(ParamCheck::Warn);
    // 160 equal steps turning uniformly from +0.0159 to -0.0159 rad. The chord is
    // (10/160) sin(160a/2) / sin(a/2), where a = 0.0318/159 is the turn per step.
    let anchors = json!([
        {"occurrence":"root", "point":[0,0,0], "direction":[0.9998735976630149,0.01589933006196841,0]},
        {"occurrence":"root", "point":[9.999573355460589,0,0], "direction":[0.9998735976630149,-0.01589933006196841,0]}
    ]);
    s.execute("route.create", &json!({"name":"Cable", "anchors":anchors, "cut_length":10, "od":0.5, "min_bend_radius":400})).unwrap();
    s.execute("route.accept", &json!({"route":"Cable"})).unwrap();
    let mut check = json!({"route":"Cable", "current_pose":true, "installed":true});
    let report = s.execute("route.check", &check).unwrap();
    let schema = output_schema_for::<RouteChecked>();
    assert!(conforms(schema.as_value(), schema.as_value(), &report) && report.get("param_warnings").is_none(), "{report}");
    let shape = &report["shape"];
    assert_eq!(shape["samples"], json!([{"sample":0, "result":"solved", "tightest_mm":null}]));
    assert!(shape["tightest"].is_null());
    // R400 needs at least 400 × 0.0318 = 12.72 mm, but the fitted sweep is a line.
    assert_eq!(shape["poses_below_radius"], 1, "{report}");
    assert_eq!(shape["turn_below_radius"], json!({"sample":0, "span":0}));
    check["radius"] = json!(10.0 / 0.0318);
    let equal = s.execute("route.check", &check).unwrap();
    assert_eq!(equal["shape"]["poses_below_radius"], 0, "{equal}");
    assert!(equal["shape"].get("turn_below_radius").is_none());
    let discrete = s.execute("route.check", &json!({"route":"Cable", "current_pose":true})).unwrap();
    assert!(discrete["shape"]["tightest"]["radius_mm"].as_f64().is_some_and(|r| r < 400.0));
    assert!(discrete["shape"].get("turn_below_radius").is_none());
}

#[test]
fn a_bend_target_does_not_clear_a_cable_that_did_not_solve() {
    let mut s = session_at(ParamCheck::Warn);
    // A taut 50 mm cable cannot leave the first anchor perpendicular to its span.
    let anchors = json!([{"occurrence": "root", "point": [0, 0, 0], "direction": [0, 1, 0]}, {"occurrence": "root", "point": [50, 0, 0]}]);
    s.execute("route.create", &json!({"name": "Cable", "anchors": anchors, "lengths": [50], "min_bend_radius": 10})).unwrap();
    let check = json!({"route": "Cable", "current_pose": true});
    let report = s.execute("route.check", &check).unwrap();
    let schema = output_schema_for::<RouteChecked>();
    assert!(conforms(schema.as_value(), schema.as_value(), &report) && report.get("param_warnings").is_none(), "{report}");
    assert_eq!(report["shape"]["min_bend_radius_mm"], 10.0);
    assert_eq!(report["shape"]["samples"][0]["result"], "straightened");
    assert_eq!(report["routed_mm"], json!([null]));
    assert!(report["shape"]["tightest"].is_null());
    assert!(report["shape"].get("poses_below_radius").is_none());
    assert!(report.get("path_bend_risk").is_none());
    // A bad target in a design is not silently dropped. A one-off override still takes priority.
    s.doc_mut().cable_routes[0].min_bend_radius = Some(-1.0);
    assert!(s.execute("route.check", &check).unwrap_err().to_string().contains("min_bend_radius"));
    let once = s.execute("route.check", &json!({"route": "Cable", "current_pose": true, "radius": 8})).unwrap();
    assert_eq!(once["shape"]["min_bend_radius_mm"], 8.0);
}
