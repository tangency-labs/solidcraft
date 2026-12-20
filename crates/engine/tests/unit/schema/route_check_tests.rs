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
            "from",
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
    assert_eq!(keys, ["direction", "normal", "occurrence", "point", "radius", "round", "slides"]);
}
