use serde_json::{Value, json};

use super::{RouteAcceptParams, RouteCreateParams, RouteDeleteParams, RouteEditParams, RouteListParams, RouteListed};
use crate::schema::route_check::RouteCheckParams;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn route_params_list_their_keys() {
    assert_keys(input_schema_for::<RouteCreateParams>(), &["anchors", "cut_length", "from", "guide", "lengths", "name", "od", "section"]);
    assert_keys(input_schema_for::<RouteEditParams>(), &["anchors", "cut_length", "from", "guide", "lengths", "name", "od", "route", "section"]);
    let list = input_schema_for::<RouteListParams>();
    assert_eq!(list.as_value()["type"], "object");
    assert_keys(list, &[]);
    assert_keys(input_schema_for::<RouteDeleteParams>(), &["route"]);
    assert_keys(input_schema_for::<RouteAcceptParams>(), &["route"]);
}

#[test]
fn route_branch_schema_accepts_parent_route_and_anchor_and_edit_null() {
    let create = input_schema_for::<RouteCreateParams>();
    let root = create.as_value();
    let valid = json!({"from": {"route": "Trunk", "anchor": 1}, "anchors": [{"occurrence": "root", "point": [200, 0, 0]}]});
    assert!(conforms(root, root, &valid), "{valid}");
    let missing_anchor = json!({"from": {"route": "Trunk"}, "anchors": [{"occurrence": "root", "point": [200, 0, 0]}]});
    assert!(!conforms(root, root, &missing_anchor));
    let null_anchor = json!({"from": {"route": "Trunk", "anchor": null}, "anchors": [{"occurrence": "root", "point": [200, 0, 0]}]});
    assert!(!conforms(root, root, &null_anchor));

    let edit = input_schema_for::<RouteEditParams>();
    let edit_root = edit.as_value();
    for (example, expected_present, expected_some) in [
        (json!({"route": 3}), false, false),
        (json!({"route": 3, "from": null}), true, false),
        (json!({"route": 3, "from": {"route": 1, "anchor": 2}}), true, true),
    ] {
        assert!(conforms(edit_root, edit_root, &example), "{example}");
        let parsed = serde_json::from_value::<RouteEditParams>(example).unwrap();
        assert_eq!(parsed.from.is_some(), expected_present);
        assert_eq!(parsed.from.and_then(|v| v).is_some(), expected_some);
    }
}

#[test]
fn route_check_schema_requires_exactly_one_route_source() {
    let input = input_schema_for::<RouteCheckParams>();
    let root = input.as_value();
    let branches = root["oneOf"].as_array().unwrap();
    let anchors = json!([{"occurrence": [], "point": [0, 0, 0]}, {"occurrence": "root", "point": [1, 0, 0]}]);
    for (example, expected) in [
        (json!({"anchors": anchors}), 1),
        (json!({"route": 3}), 1),
        (json!({"route": 3, "anchors": null}), 1),
        (json!({"route": 3, "anchors": anchors}), 2),
        (json!({}), 0),
    ] {
        assert_eq!(branches.iter().filter(|b| conforms(root, b, &example)).count(), expected, "{example}");
    }
}

#[test]
fn route_edit_schema_distinguishes_absent_null_and_numeric_od() {
    let schema = input_schema_for::<RouteEditParams>();
    let root = schema.as_value();
    for (example, expected) in
        [(json!({"route": 3}), None), (json!({"route": 3, "od": null}), Some(None)), (json!({"route": 3, "od": 6.5}), Some(Some(6.5)))]
    {
        assert!(conforms(root, root, &example), "{example}");
        assert_eq!(serde_json::from_value::<RouteEditParams>(example).unwrap().od, expected);
    }
    let invalid = json!({"route": 3, "od": "6.5"});
    assert!(!conforms(root, root, &invalid));
    assert!(serde_json::from_value::<RouteEditParams>(invalid).is_err());
}

#[test]
fn route_list_schema_publishes_exact_paths_and_bend_inputs() {
    let schema = output_schema_for::<RouteListed>();
    let root = schema.as_value();
    let at = root["$defs"]["RouteAnchorShown"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|variant| variant["properties"]["state"]["const"] == "at")
        .unwrap();
    let required = at["required"].as_array().unwrap();
    for key in ["anchor", "occurrence", "path", "at", "radius", "round", "direction", "slides", "normal"] {
        assert!(required.contains(&Value::from(key)), "{at}");
    }
    assert!(conforms(
        root,
        at,
        &json!({"state": "at", "anchor": 0, "occurrence": "root", "path": [], "at": [0, 0, 0], "radius": null, "round": false, "direction": null, "slides": false, "normal": null})
    ));
}
