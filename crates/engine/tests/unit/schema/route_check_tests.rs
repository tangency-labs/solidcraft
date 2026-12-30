use super::RouteCheckParams;
use crate::schema::input_schema_for;
use crate::schema::tests::{assert_keys, conforms};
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
            "drc",
            "from",
            "guide",
            "index",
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
    assert_eq!(keys, ["clip", "direction", "normal", "occurrence", "point", "port", "radius", "round", "slides"]);
}
