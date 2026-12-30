use serde_json::{Value, json};

use super::{RouteAcceptParams, RouteCreateParams, RouteDeleteParams, RouteEditParams, RouteListParams, RouteListed};
use crate::schema::ports::{
    PortCreateParams, PortDeleteParams, PortEditParams, PortLibraryParams, PortListParams, PortMateParams, RouteClipBodyParams,
    RouteClipCreateParams, RouteClipDeleteParams, RouteClipEditParams, RouteClipListParams,
};
use crate::schema::route_check::RouteCheckParams;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn route_params_list_their_keys() {
    assert_keys(
        input_schema_for::<RouteCreateParams>(),
        &["anchors", "curve", "cut_length", "from", "is_dynamic", "lay", "lengths", "min_bend_factor", "name", "od", "section", "sheath", "wires"],
    );
    assert_keys(
        input_schema_for::<RouteEditParams>(),
        &[
            "anchors",
            "curve",
            "cut_length",
            "from",
            "is_dynamic",
            "lay",
            "lengths",
            "min_bend_factor",
            "name",
            "od",
            "route",
            "section",
            "sheath",
            "wires",
        ],
    );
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

#[test]
fn port_and_clip_params_list_their_keys() {
    let port = [
        "current_rating_a",
        "depth_mm",
        "exit_dir",
        "kind",
        "mate_group",
        "max_wire_od_mm",
        "name",
        "occurrence",
        "pad_normal",
        "pin_count",
        "pin_pitch_mm",
        "pin_row_dir",
        "plating",
        "point",
        "stub_length_mm",
        "voltage_rating_v",
    ];
    let clip =
        ["axis", "bore_id_mm", "catalog_c_mm", "is_strain_relief", "kind", "mount_normal", "name", "occurrence", "point", "slides", "width_mm"];
    let with = |keys: &[&'static str], more: &'static str| {
        let mut keys = [keys, &[more][..]].concat();
        keys.sort_unstable();
        keys
    };
    assert_keys(input_schema_for::<PortCreateParams>(), &with(&port, "catalog"));
    assert_keys(input_schema_for::<PortEditParams>(), &with(&port, "port"));
    assert_keys(input_schema_for::<PortDeleteParams>(), &["port"]);
    assert_keys(input_schema_for::<PortListParams>(), &[]);
    assert_keys(input_schema_for::<PortLibraryParams>(), &["kind", "search"]);
    assert_keys(input_schema_for::<PortMateParams>(), &["a", "b", "name"]);
    assert_keys(input_schema_for::<RouteClipCreateParams>(), &with(&clip, "body"));
    assert_keys(input_schema_for::<RouteClipEditParams>(), &with(&clip, "clip"));
    assert_keys(input_schema_for::<RouteClipDeleteParams>(), &["clip"]);
    assert_keys(input_schema_for::<RouteClipListParams>(), &[]);
    assert_keys(input_schema_for::<RouteClipBodyParams>(), &["body_name", "body_names", "clip", "name", "participants"]);
}

/// An anchor sits on a point of a part, on a port or in a clip, and on one of them only.
#[test]
fn a_route_anchor_names_one_place() {
    let schema = input_schema_for::<RouteCreateParams>();
    let root = schema.as_value();
    let param = &root["$defs"]["RouteAnchorParam"];
    for (anchor, valid) in [
        (json!({"occurrence": "A", "point": [0, 0, 0]}), true),
        (json!({"port": "J1"}), true),
        (json!({"clip": 4, "round": true, "radius": 10}), true),
        (json!({"occurrence": "A"}), false),
        (json!({"port": "J1", "clip": "CL_1"}), false),
        (json!({"port": "J1", "occurrence": "A", "point": [0, 0, 0]}), false),
        (json!({"port": "J1", "occurrence": "A"}), false),
        (json!({"port": "J1", "point": [0, 0, 0]}), false),
        (json!({"clip": 4, "occurrence": "A"}), false),
        (json!({"clip": 4, "point": [0, 0, 0]}), false),
        (json!({"port": null}), false),
        (json!({}), false),
    ] {
        // `conforms` does not read `oneOf`: exactly one of the places is to match.
        let places = param["oneOf"].as_array().into_iter().flatten().filter(|place| conforms(root, place, &anchor)).count();
        assert_eq!(places == 1 && conforms(root, param, &anchor), valid, "{anchor}");
    }
}
