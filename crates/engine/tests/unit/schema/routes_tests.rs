use serde_json::{Value, json};

use super::{
    RouteAcceptParams, RouteCreateParams, RouteDeleteParams, RouteEditParams, RouteListParams, RouteListed, RoutePreviewParams, RoutePreviewed,
};
use crate::schema::route_check::RouteCheckParams;
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn route_params_list_their_keys() {
    assert_keys(
        input_schema_for::<RouteCreateParams>(),
        &["anchors", "cut_length", "from", "guide", "lengths", "min_bend_radius", "name", "od", "section"],
    );
    assert_keys(
        input_schema_for::<RouteEditParams>(),
        &["anchors", "cut_length", "from", "guide", "lengths", "min_bend_radius", "name", "od", "route", "section"],
    );
    let list = input_schema_for::<RouteListParams>();
    assert_eq!(list.as_value()["type"], "object");
    assert_keys(list, &[]);
    assert_keys(input_schema_for::<RouteDeleteParams>(), &["route"]);
    assert_keys(input_schema_for::<RouteAcceptParams>(), &["pull", "route"]);
    assert_keys(input_schema_for::<RoutePreviewParams>(), &["pull", "route"]);
}

#[test]
fn a_cable_pull_takes_only_an_interior_material_point_and_target() {
    let grip = json!({"span": 0, "fraction": 0.5, "point": [5, 2, 0]});
    for schema in [input_schema_for::<RouteAcceptParams>(), input_schema_for::<RoutePreviewParams>()] {
        let root = schema.as_value();
        assert!(conforms(root, root, &json!({"route": "Cable"})));
        assert!(conforms(root, root, &json!({"route": 3, "pull": grip})));
        assert!(!conforms(root, root, &json!({"pull": grip})));
        for pull in [
            json!(null),
            json!({"span": 0, "fraction": 0.5}),
            json!({"span": 0, "fraction": 0.5, "point": [1, 2]}),
            json!({"span": 0, "fraction": 0, "point": [1, 2, 3]}),
            json!({"span": 0, "fraction": 1, "point": [1, 2, 3]}),
            json!({"span": 0, "fraction": 0.5, "point": [5, 2, 0], "points": [[5, 2, 0]]}),
        ] {
            assert!(!conforms(root, root, &json!({"route": 3, "pull": pull})), "{pull}");
        }
    }
    // Even with checking off, a misspelled pull or client-supplied seed must not silently
    // fall back to a cold acceptance and overwrite a previously accepted installation.
    for params in [json!({"route": 3, "pull": null}), json!({"route": 3, "pul": grip}), json!({"route": 3, "pull": grip, "points": []})] {
        assert!(serde_json::from_value::<RouteAcceptParams>(params.clone()).is_err());
        assert!(serde_json::from_value::<RoutePreviewParams>(params).is_err());
    }
}

#[test]
fn a_laid_preview_reports_arc_length_and_the_bend_limit_is_optional() {
    let mut s = session_at(ParamCheck::Strict);
    let anchors = json!([
        {"occurrence": [], "point": [0, 0, 0]},
        {"occurrence": [], "point": [10, 0, 0], "round": true, "radius": 4},
        {"occurrence": [], "point": [10, 10, 0]}
    ]);
    let create = input_schema_for::<RouteCreateParams>();
    let edit = input_schema_for::<RouteEditParams>();
    for value in [json!(0), json!(-2), json!(1e7), json!("4")] {
        let params = json!({"anchors": anchors, "min_bend_radius": value});
        assert!(!conforms(create.as_value(), create.as_value(), &params));
        assert!(s.execute("route.create", &params).is_err());
        assert!(!conforms(edit.as_value(), edit.as_value(), &json!({"route": 3, "min_bend_radius": value})));
    }
    // Null only makes sense on an edit, to clear a saved limit.
    let null = json!({"anchors": anchors, "min_bend_radius": null});
    assert!(!conforms(create.as_value(), create.as_value(), &null));
    assert!(s.execute("route.create", &null).is_err());
    let make = json!({"anchors": anchors, "min_bend_radius": 6});
    assert!(conforms(create.as_value(), create.as_value(), &make));
    let route = s.execute("route.create", &make).unwrap()["route"].clone();
    let query = json!({"route": route});
    let output = output_schema_for::<RoutePreviewed>();
    let line = s.execute("route.preview", &query).unwrap();
    assert!(conforms(output.as_value(), output.as_value(), &line), "{line}");
    assert_eq!(line["held"], false);
    assert_eq!(line["spans"].as_array().map(Vec::len), Some(1));
    assert_eq!(line["spans"][0]["length_mm"], line["length_mm"]);
    // Two 6 mm straights and one R4 quarter circle, not chords across the arc.
    assert!((line["length_mm"].as_f64().unwrap() - (12.0 + 2.0 * std::f64::consts::PI)).abs() < 1e-9);
    let list = output_schema_for::<RouteListed>();
    let read = |s: &mut crate::Session| {
        let listed = s.execute("route.list", &json!({})).unwrap();
        assert!(conforms(list.as_value(), list.as_value(), &listed), "{listed}");
        listed["routes"][0].get("min_bend_radius").cloned()
    };
    assert_eq!(read(&mut s), Some(json!(6.0)));
    s.execute("route.edit", &json!({"route": route, "min_bend_radius": 8})).unwrap();
    assert!(s.execute("route.edit", &json!({"route": route, "min_bend_radius": 0})).is_err());
    s.execute("route.edit", &query).unwrap();
    assert_eq!(read(&mut s), Some(json!(8.0)));
    let clear = json!({"route": route, "min_bend_radius": null});
    assert!(conforms(edit.as_value(), edit.as_value(), &clear));
    s.execute("route.edit", &clear).unwrap();
    assert_eq!(read(&mut s), None);
    assert_eq!(s.execute("route.preview", &query).unwrap(), line);
}

/// A flexible copy moves only its own inner part. The view and check follow that copy,
/// but the Cable feature and its placement digest read the part as designed.
#[test]
fn a_posed_anchor_or_guide_refuses_preview_and_pull_only_on_its_copy() {
    let mut s = session_at(ParamCheck::Strict);
    let frame = s.execute("component.create", &json!({"name": "Frame", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = s.execute("component.create", &json!({"name": "Pin", "parent": "Frame", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    let copy = s.execute("occurrence.copy", &json!({"occurrence": frame, "translate": [100, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let anchors = |top| json!([{"occurrence": [], "point": [-50, 0, 0]}, {"occurrence": [top, inner], "point": [50, 0, 0]}]);
    s.execute("route.create", &json!({"name": "Path", "anchors": anchors(copy)})).unwrap();
    s.execute("route.create", &json!({"name": "Sibling", "anchors": anchors(frame)})).unwrap();
    s.execute("route.create", &json!({"name": "Cable", "anchors": anchors(copy), "lengths": [110]})).unwrap();
    s.execute(
        "route.create",
        &json!({"name": "Wrap", "od": 4, "lengths": [56],
            "anchors": [{"occurrence": [], "point": [120, -2, 10]}, {"occurrence": [], "point": [160, 25, 10]}],
            "guide": {"occurrence": [copy, inner], "point": [140, 0, 0], "along": [1, 0, 0], "normal": [0, -1, 0], "radius": 8}}),
    )
    .unwrap();
    // Keep an existing installation and warm both previews before the pose changes.
    s.execute("route.accept", &json!({"route": "Cable"})).unwrap();
    for name in ["Cable", "Wrap"] {
        s.execute("route.preview", &json!({"route": name})).unwrap();
    }
    let mut transform = solidcraft_doc::IDENTITY;
    transform[3][0] = 5.0;
    s.doc_mut().assembly.poses = vec![solidcraft_doc::joints::PlacedPose { occurrence: copy, through: vec![], inner, transform }];
    // Only the second copy moves: its pin now stands 105 mm from the root tie.
    let check = s.execute("route.check", &json!({"route": "Path", "current_pose": true})).unwrap();
    assert_eq!(check["lengths_mm"], json!([105.0]));
    let listed = s.execute("route.list", &json!({})).unwrap();
    assert_eq!(listed["routes"][3]["support"]["at"], json!([145.0, 0.0, 0.0]));
    assert_eq!(s.execute("route.preview", &json!({"route": "Sibling"})).unwrap()["length_mm"], 100.0);
    let (before, undo, redo) = (s.doc.clone(), s.undo.len(), s.redo.len());
    let mut refused = |cmd: &str, params: &Value, what: &str| {
        let error = s.execute(cmd, params).unwrap_err().to_string();
        assert!(error.contains(what) && error.contains("component.link_mode"), "{cmd}: {error}");
        assert_eq!((&*s.doc, s.undo.len(), s.redo.len()), (&*before, undo, redo));
    };
    refused("route.preview", &json!({"route": "Path"}), "anchor 1");
    for (name, what) in [("Cable", "anchor 1"), ("Wrap", "rounded guide")] {
        let pull = json!({"route": name, "pull": {"span": 0, "fraction": 0.5, "point": [0, 0, -18]}});
        refused("route.preview", &json!({"route": name}), what);
        refused("route.preview", &pull, what);
        refused("route.accept", &pull, what);
    }
    // A saved pose identical to the component's own transform is not a mismatch.
    s.doc_mut().assembly.poses[0].transform = solidcraft_doc::IDENTITY;
    assert_eq!(s.execute("route.preview", &json!({"route": "Path"})).unwrap()["length_mm"], 100.0);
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
