use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::DesignLink;

use super::{
    BreakLinkParams, BreakLinkResult, CopiesParams, CopiesResult, ExtractParams, ExtractResult, InsertDesignParams, InsertDesignResult,
    LinkModeParams, LinksParams, LinksResult, RelinkParams, RelinkResult, ReplaceWithLinkParams, ReplaceWithLinkResult, SetLinkParametersParams,
    SetLinkParametersResult, UpdateLinksParams, UpdateLinksResult,
};
use super::{LinksCheckParams, LinksCheckResult};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<InsertDesignParams>(),
        &[
            "angle",
            "axis",
            "configuration",
            "configuration_identity",
            "document",
            "flexible",
            "format",
            "matrix",
            "name",
            "options",
            "origin",
            "parameters",
            "parent",
            "path",
            "reuse",
            "structure",
            "to_matrix",
            "tolerance",
            "translate",
        ],
    );
    assert_keys(
        input_schema_for::<UpdateLinksParams>(),
        &["allow_failing_features", "component", "components", "dry_run", "linked_bodies", "realign"],
    );
    assert_keys(
        input_schema_for::<RelinkParams>(),
        &["component", "configuration", "configuration_identity", "flexible", "names", "occurrence", "parameters", "path", "structure"],
    );
    assert_keys(input_schema_for::<LinkModeParams>(), &["component", "flexible", "occurrence", "structure"]);
    assert_keys(input_schema_for::<SetLinkParametersParams>(), &["component", "merge", "parameters"]);
    assert_keys(input_schema_for::<BreakLinkParams>(), &["component"]);
    assert_keys(input_schema_for::<LinksParams>(), &[]);
    assert_keys(input_schema_for::<ExtractParams>(), &["component", "path"]);
    assert_keys(input_schema_for::<CopiesParams>(), &["component"]);
    assert_keys(input_schema_for::<ReplaceWithLinkParams>(), &["component", "components", "path", "with"]);
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("component.insert_design", json!({})),
        ("component.insert_design", json!({"path": ""})),
        ("component.insert_design", json!({"path": "  "})),
        ("component.insert_design", json!({"path": 5})),
        ("component.insert_design", json!({"path": null})),
        ("component.insert_design", json!({"path": "x".repeat(4096)})),
        ("component.insert_design", json!({"document": 5})),
        ("component.insert_design", json!({"document": ""})),
        ("component.insert_design", json!({"path": "plate.solidcraft", "translate": [1, 2]})),
        ("component.insert_design", json!({"path": "plate.solidcraft", "translate": null})),
        ("component.insert_design", json!({"path": "plate.solidcraft", "translate": [1e9, 0, 0]})),
        ("component.insert_design", json!({"path": "plate.sc", "configuration_identity": 1})),
        ("component.insert_design", json!({"path": "plate.sc", "configuration": null, "configuration_identity": null})),
        ("component.insert_design", json!({"path": "plate.sc", "configuration": 1, "configuration_identity": true})),
        ("component.update_links", json!({"component": 0, "components": [0]})),
        ("component.update_links", json!({"component": true})),
        ("component.update_links", json!({"component": null})),
        ("component.update_links", json!({"components": "Plate"})),
        ("component.update_links", json!({"components": []})),
        ("component.update_links", json!({"components": [true]})),
        ("component.update_links", json!({"component": "Nope"})),
        ("component.relink", json!({})),
        ("component.relink", json!({"component": null, "path": "plate.solidcraft"})),
        ("component.relink", json!({"component": [1], "path": "plate.solidcraft"})),
        ("component.break_link", json!({})),
        ("component.break_link", json!({"component": [1]})),
        ("component.link_mode", json!({})),
        ("component.link_mode", json!({"component": [1]})),
        ("component.link_mode", json!({"component": "Nope", "flexible": true})),
        ("component.extract", json!({})),
        ("component.extract", json!({"component": 0})),
        ("component.extract", json!({"component": true, "path": "plate.solidcraft"})),
        ("component.copies", json!({})),
        ("component.copies", json!({"component": false})),
        ("component.replace_with_link", json!({})),
        ("component.replace_with_link", json!({"component": true})),
        ("component.replace_with_link", json!({"components": [true]})),
        ("component.replace_with_link", json!({"component": 0})),
        ("component.replace_with_link", json!({"component": 0, "with": true})),
        ("component.replace_with_link", json!({"component": 0, "path": ""})),
        ("component.replace_with_link", json!({"component": 0, "path": 7})),
    ]);
}

/// `path` is not read when `with` is given, so a bad one is no problem for the check either.
#[test]
fn replace_with_link_ignores_path_when_with_is_given() {
    let issues = |p: Value| crate::schema::issues("component.replace_with_link", &p).len();
    assert_eq!(issues(json!({"component": 1, "with": "Plate", "path": ""})), 0);
    assert_eq!(issues(json!({"component": 1, "path": ""})), 1);
}

/// The contracts say what the handlers need: the keys a handler refuses without are required in
/// the schemas, though the types leave them to the handlers' messages, and a component is an id
/// or a name.
#[test]
fn the_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    takes(
        input_schema_for::<InsertDesignParams>(),
        &[
            (json!({"path": "plate.solidcraft"}), true),
            (json!({"document": "{\"format\":65}"}), true),
            (json!({"document": ""}), false),
            (json!({"path": "plate.solidcraft", "name": "P", "parent": "Arm", "translate": [1, 2, 3], "reuse": true}), true),
            (json!({"path": "plate.solidcraft", "parent": 4, "translate": {"x": 1, "y": 2, "z": 3}}), true),
            (json!({"path": "plate.solidcraft", "axis": [0, 0, 1], "angle": "90 deg"}), true),
            (json!({"path": "plate.solidcraft", "to_matrix": [1, 0, 0, 10, 0, 1, 0, 20, 0, 0, 1, 30]}), true),
            (json!({"path": "plate.solidcraft", "matrix": [1, 0, 0, "10 mm", 0, 1, 0, 0, 0, 0, 1, 0]}), true),
            (json!({}), false),
            (json!({"path": "plate.solidcraft", "parent": true}), false),
            (json!({"path": "plate.solidcraft", "translate": [1, 2]}), false),
        ],
    );
    takes(
        input_schema_for::<UpdateLinksParams>(),
        &[
            (json!({}), true),
            (json!({"component": "Plate"}), true),
            (json!({"components": ["Plate", 3]}), true),
            (json!({"allow_failing_features": true}), true),
            (json!({"allow_failing_features": false}), true),
            (json!({"allow_failing_features": "yes"}), false),
            (json!({"component": 1, "components": [1]}), false),
            (json!({"components": []}), false),
            (json!({"components": [true]}), false),
        ],
    );
    takes(
        input_schema_for::<RelinkParams>(),
        &[
            (json!({"component": "Plate", "path": "b.solidcraft"}), true),
            (json!({"component": "Plate", "path": "b.solidcraft", "occurrence": 4}), true),
            (json!({"component": "Plate", "path": "b.solidcraft", "names": "sync"}), true),
            (json!({"component": "Plate", "path": "b.solidcraft", "names": "keep"}), true),
            (json!({"component": "Plate", "path": "b.solidcraft", "configuration": "Short", "configuration_identity": 17}), true),
            (json!({"component": "Plate", "path": "b.solidcraft", "configuration": 1, "configuration_identity": null}), true),
            (json!({"component": "Plate", "path": "b.solidcraft", "configuration_identity": 17}), false),
            (json!({"component": "Plate", "path": "b.solidcraft", "configuration": null, "configuration_identity": 17}), false),
            (json!({"component": "Plate", "path": "b.solidcraft", "names": "both"}), false),
            (json!({"component": "Plate", "path": "b.solidcraft", "occurrence": "Plate:2"}), false),
            (json!({"component": "Plate"}), false),
            (json!({"path": "b.solidcraft"}), false),
        ],
    );
    takes(input_schema_for::<BreakLinkParams>(), &[(json!({"component": 2}), true), (json!({}), false), (json!({"component": null}), false)]);
    takes(
        input_schema_for::<ExtractParams>(),
        &[(json!({"component": "Plate", "path": "plate.solidcraft"}), true), (json!({"component": "Plate"}), false), (json!({"path": "p"}), false)],
    );
    takes(input_schema_for::<CopiesParams>(), &[(json!({"component": 2}), true), (json!({}), false)]);
    takes(
        input_schema_for::<ReplaceWithLinkParams>(),
        &[
            (json!({"component": "Copy", "with": "Plate"}), true),
            (json!({"components": ["A", 2], "path": "plate.solidcraft"}), true),
            (json!({"with": "Plate"}), false),
            (json!({"component": "Copy"}), false),
            (json!({"component": "Copy", "with": true}), false),
        ],
    );
}

#[test]
fn configuration_selectors_accept_names_ids_and_null() {
    for (command, schema, base) in [
        ("component.insert_design", input_schema_for::<InsertDesignParams>(), json!({"path": "bolt.sc"})),
        ("component.relink", input_schema_for::<RelinkParams>(), json!({"component": 1, "path": "bolt.sc"})),
    ] {
        for (selection, accepted) in [
            (json!("M6x20"), true),
            (json!("17"), true),
            (json!(17), true),
            (Value::Null, true),
            (json!(-1), false),
            (json!(1.5), false),
            (json!(true), false),
            (json!([]), false),
            (json!({}), false),
        ] {
            let mut params = base.clone();
            params["configuration"] = selection;
            let schema = schema.as_value();
            assert_eq!(conforms(schema, schema, &params), accepted, "{command}: {params}");
            let issues = crate::schema::issues(command, &params);
            assert_eq!(issues.is_empty(), accepted, "{command}: {params}");
            if !accepted {
                assert_eq!(issues[0].message, "`configuration` must be a row name, id, or null");
            }
        }
    }
    let name: InsertDesignParams = serde_json::from_value(json!({"path": "bolt.sc", "configuration": "17"})).unwrap();
    let id: RelinkParams = serde_json::from_value(json!({"component": 1, "path": "bolt.sc", "configuration": 17})).unwrap();
    assert_eq!(name.configuration, Some(super::RowRef::Name("17".into())));
    assert_eq!(id.configuration, Some(super::RowRef::Id(17)));
}

#[test]
fn insert_configuration_identity_distinguishes_absent_legacy_and_fixed_identities() {
    let schema = input_schema_for::<InsertDesignParams>();
    let schema = schema.as_value();
    for (identity, expected) in [(None, None), (Some(Value::Null), Some(None)), (Some(json!(u64::MAX)), Some(Some(u64::MAX)))] {
        let mut params = json!({"path": "bolt.sc", "configuration": 17});
        if let Some(identity) = identity {
            params["configuration_identity"] = identity;
        }
        assert!(conforms(schema, schema, &params), "{params}");
        assert!(crate::schema::issues("component.insert_design", &params).is_empty(), "{params}");
        let parsed: InsertDesignParams = serde_json::from_value(params).unwrap();
        assert_eq!(parsed.configuration_identity, expected);
    }
    for identity in [json!(-1), json!(1.5), json!(true), json!("17"), json!([]), json!({})] {
        let params = json!({"path": "bolt.sc", "configuration": 17, "configuration_identity": identity});
        assert!(!conforms(schema, schema, &params), "{params}");
        let issues = crate::schema::issues("component.insert_design", &params);
        assert_eq!(issues.len(), 1, "{params}");
        assert_eq!(issues[0].message, "`configuration_identity` must be an unsigned integer or null");
    }
    for configuration in [None, Some(Value::Null)] {
        for identity in [Value::Null, json!(17)] {
            let mut params = json!({"path": "bolt.sc", "configuration_identity": identity});
            if let Some(configuration) = &configuration {
                params["configuration"] = configuration.clone();
            }
            assert!(!conforms(schema, schema, &params), "{params}");
            let issues = crate::schema::issues("component.insert_design", &params);
            assert_eq!(issues.len(), 1, "{params}");
            assert_eq!(issues[0].message, "`configuration_identity` requires an explicit, non-null `configuration`");
        }
    }
}

/// The warning for what a key gets wrong, and the check that a list of components takes only
/// what the handlers read.
#[test]
fn the_check_names_what_is_wrong_with_a_key() {
    let issues = |id: &str, p: Value| crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert_eq!(issues("component.insert_design", json!({"path": "p.solidcraft", "translate": [1]})), ["`translate` must be [x, y, z] in mm"]);
    assert_eq!(issues("component.insert_design", json!({"path": "p.solidcraft", "parent": true})), ["`parent` must be a component id or name"]);
    assert_eq!(
        issues("component.insert_design", json!({"path": "p.solidcraft", "to_matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0], "translate": [1, 0, 0]})),
        ["give either to_matrix or translate, not both"]
    );
    assert_eq!(
        issues(
            "component.insert_design",
            json!({"path": "p.solidcraft", "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0], "to_matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]})
        ),
        ["give either to_matrix or matrix, not both"]
    );
    assert_eq!(issues("component.update_links", json!({"component": 1, "components": [1]})), ["give `component` or `components`, not both"]);
    assert_eq!(issues("component.update_links", json!({"components": [true]})), ["`component` must be a component id or name"]);
    assert_eq!(issues("component.replace_with_link", json!({"component": 1})), Vec::<String>::new());
    assert_eq!(issues("component.replace_with_link", json!({"component": 1, "path": 3})), ["`with` or `path` is required"]);
    assert_eq!(issues("component.relink", json!({"component": 1, "path": "b.solidcraft", "paths": 1})).len(), 1);
    assert_eq!(
        issues("component.relink", json!({"component": 1, "path": "b.solidcraft", "occurrence": -1})),
        ["`occurrence` must be a placement id"]
    );
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-link-schema-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn save_box(path: &Path, height: u32) {
    let mut part = Session::default();
    for (id, p) in [("solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"})), ("file.save", json!({"path": path}))] {
        part.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

fn matches(schema: schemars::Schema, id: &str, reply: &Value) {
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none(), "{id}: {reply}");
}

#[test]
fn insert_design_refuses_unknown_keys_in_every_check_mode() {
    use crate::schema::{Contract, TypedContract};
    let dir = folder("insert-unknown-keys");
    let path = dir.join("plate.solidcraft");
    save_box(&path, 10);
    let allowed = TypedContract::<InsertDesignParams>::new().allowed_keys();
    for mode in ParamCheck::ALL {
        let mut s = Session { param_check: mode, ..Session::default() };
        let before = s.doc.to_json();
        let undo = s.undo.len();
        for (key, value) in [("bogus_key", json!(1)), ("parameters", json!({"L": "40 mm"})), ("parametres", json!({}))] {
            // A later contract may implement parameters; only unsupported keys must be refused.
            if allowed.contains(key) {
                continue;
            }
            let mut p = json!({"path": path, "name": "Plate"});
            p[key] = value;
            let error = s.execute("component.insert_design", &p).unwrap_err().to_string();
            assert!(error.contains(key), "{mode:?}: {error}");
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), undo);
        }
        let inserted = s.execute("component.insert_design", &json!({"path": path, "name": "Plate"})).unwrap();
        assert!(inserted["component"].is_number());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Insert (new, reused, in a parent, placed), list, update (with a design that can't be read
/// named in `failed`), relink (one placement, then all) and break, in Warn: each real reply matches its output schema and
/// carries no warning. A list the network or a device refuses has the other shapes of an entry.
#[test]
fn link_replies_match_the_output_schema() {
    let dir = folder("links");
    let (a, b, c) = (dir.join("a.solidcraft"), dir.join("b.solidcraft"), dir.join("c.solidcraft"));
    for (file, height) in [(&a, 10), (&b, 20), (&c, 30)] {
        save_box(file, height);
    }
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let first = run("component.insert_design", json!({"path": a, "name": "A"}));
    matches(output_schema_for::<InsertDesignResult>(), "component.insert_design", &first);
    assert!(first["created_bodies"] == first["bodies"] && first["bodies"] == json!(["Plate"]), "{first}");
    let reused = run("component.insert_design", json!({"path": a, "reuse": true, "translate": [50, 0, 0]}));
    assert!(reused.get("name").is_none() && reused["component"] == first["component"], "{reused}");
    matches(output_schema_for::<InsertDesignResult>(), "component.insert_design", &reused);
    let second = run("component.insert_design", json!({"path": b, "name": "B", "parent": first["component"], "translate": {"x": 1, "y": 2, "z": 3}}));
    matches(output_schema_for::<InsertDesignResult>(), "component.insert_design", &second);
    let third = run("component.insert_design", json!({"path": c, "name": "C"}));
    matches(output_schema_for::<InsertDesignResult>(), "component.insert_design", &third);

    let parameters = run("component.set_link_parameters", json!({"component": first["component"], "parameters": null}));
    matches(output_schema_for::<SetLinkParametersResult>(), "component.set_link_parameters", &parameters);

    let listed = run("component.links", json!({}));
    assert_eq!(listed["links"].as_array().map(Vec::len), Some(3), "{listed}");
    assert!(listed["links"][0]["found"] == true && listed["links"][0]["changed"] == false, "{listed}");
    matches(output_schema_for::<LinksResult>(), "component.links", &listed);

    // The design B links changed, and C's file is gone: B updates, C is named in `failed`.
    save_box(&b, 25);
    std::fs::remove_file(&c).unwrap_or_else(|e| panic!("{e}"));
    // A file that is gone says why: its state and reason, in a reply that matches.
    let gone = run("component.links", json!({}));
    let missing = gone["links"].as_array().and_then(|l| l.iter().find(|e| e["component"] == third["component"])).cloned().unwrap_or_default();
    assert!(missing["found"] == false && missing["state"] == "missing" && missing["reason"].is_string(), "{gone}");
    matches(output_schema_for::<LinksResult>(), "component.links", &gone);
    let update = run("component.update_links", json!({"components": ["B", "C", "A"]}));
    assert!(update["updated"] == json!(["B"]) && update["unchanged"] == json!(["A"]), "{update}");
    assert!(update["failed"][0]["name"] == "C" && update["failed"][0]["component"] == third["component"], "{update}");
    matches(output_schema_for::<UpdateLinksResult>(), "component.update_links", &update);
    save_box(&b, 30);
    let all = run("component.update_links", json!({"component": "B"}));
    assert_eq!(all["updated"], json!(["B"]), "{all}");
    assert_eq!(all["failed"], json!([]), "{all}");
    matches(output_schema_for::<UpdateLinksResult>(), "component.update_links", &all);
    let nothing = run("component.update_links", json!({"component": "A"}));
    assert_eq!(nothing["unchanged"], json!(["A"]), "{nothing}");
    matches(output_schema_for::<UpdateLinksResult>(), "component.update_links", &nothing);

    // One of A's two placements comes to show B's design, as a placement of B.
    let one = run("component.relink", json!({"component": "A", "occurrence": reused["occurrence"], "path": b}));
    assert!(
        one["component"] == second["component"] && one["previous_component"] == first["component"] && one["occurrence"] == reused["occurrence"],
        "{one}"
    );
    matches(output_schema_for::<RelinkResult>(), "component.relink", &one);
    let moved = run("component.relink", json!({"component": "A", "path": b}));
    assert!(moved["geometry_changed"] == true && moved["joint_errors"] == json!([]), "{moved}");
    matches(output_schema_for::<RelinkResult>(), "component.relink", &moved);
    let broken = run("component.break_link", json!({"component": "A"}));
    assert_eq!(broken["component"], first["component"], "{broken}");
    matches(output_schema_for::<BreakLinkResult>(), "component.break_link", &broken);

    // A misspelt key still runs in Warn, and says so, with a reply that matches.
    let warned = run("component.links", json!({"lnks": true}));
    assert!(warned["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{warned}");
    let schema = output_schema_for::<LinksResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &warned), "{warned}");

    // Links the network or a device refuses are not looked for, and say why.
    let (feature, component) =
        (s.doc.links[&third["component"].as_u64().unwrap_or_default()].feature, third["component"].as_u64().unwrap_or_default());
    for (link, host) in [(r"\\evil.example\share\c.solidcraft", true), (r"\\.\COM1", false)] {
        s.doc_mut().links.insert(component, DesignLink { path: link.to_string(), feature, ..Default::default() });
        let listed = s.execute("component.links", &json!({})).unwrap_or_else(|e| panic!("{e}"));
        let entry = listed["links"].as_array().and_then(|l| l.iter().find(|e| e["component"] == third["component"])).cloned().unwrap_or_default();
        assert!(entry["found"].is_null() && entry["reason"].is_string() && entry.get("changed").is_none(), "{listed}");
        assert_eq!(entry.get("host").is_some(), host, "{listed}");
        matches(output_schema_for::<LinksResult>(), "component.links", &listed);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Extract a component to a file, find its identical copy, and replace the copy with a
/// placement of the link, in Warn: each real reply matches its output schema without warnings.
#[test]
fn extract_copies_and_replace_replies_match_the_output_schema() {
    let dir = folder("extract");
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let made = run("component.create", json!({"name": "Plate", "grounded": false}));
    let (plate, occurrence) = (made["component"].clone(), made["occurrence"].clone());
    run("solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "PlateBody"}));
    run("component.activate", json!({"component": 0}));
    let copy = run("component.paste_new", json!({"component": plate, "occurrence": occurrence, "translate": [0, 80, 0]}));
    let file = dir.join("plate.solidcraft");
    let extracted = run("component.extract", json!({"component": "Plate", "path": file}));
    assert_eq!(extracted["bodies"], json!(["PlateBody"]), "{extracted}");
    assert_eq!(extracted["copies"].as_array().map(Vec::len), Some(1), "{extracted}");
    assert_eq!(extracted["copies"][0]["component"], copy["component"], "{extracted}");
    matches(output_schema_for::<ExtractResult>(), "component.extract", &extracted);
    let found = run("component.copies", json!({"component": plate}));
    assert_eq!(found["copies"], extracted["copies"], "{found}");
    matches(output_schema_for::<CopiesResult>(), "component.copies", &found);
    let replaced = run("component.replace_with_link", json!({"components": [copy["component"]], "with": plate}));
    assert!(replaced["component"] == plate && replaced["replaced"].as_array().is_some_and(|r| r.len() == 1), "{replaced}");
    matches(output_schema_for::<ReplaceWithLinkResult>(), "component.replace_with_link", &replaced);
    assert_eq!(run("component.copies", json!({"component": plate}))["copies"], json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `component.links_check` and the `realign` and `dry_run` of `component.update_links` (#24249):
/// their keys, and real replies that match their output schemas, carrying no warning.
#[test]
fn links_check_and_realign_replies_match_their_schemas() {
    assert_keys(input_schema_for::<LinksCheckParams>(), &["component"]);
    let dir = folder("links-check");
    let file = dir.join("a.solidcraft");
    save_box(&file, 10);
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("component.insert_design", json!({"path": file, "name": "A"}));
    let clean = run("component.links_check", json!({}));
    assert_eq!(clean["links"][0]["status"], "clean", "{clean}");
    matches(output_schema_for::<LinksCheckResult>(), "component.links_check", &clean);
    save_box(&file, 25);
    let stale = run("component.links_check", json!({"component": "A"}));
    assert_eq!(stale["links"][0]["status"], "stale", "{stale}");
    assert_eq!(stale["links"][0]["diverged"], json!(["geometry"]), "{stale}");
    matches(output_schema_for::<LinksCheckResult>(), "component.links_check", &stale);
    let dry = run("component.update_links", json!({"realign": "all", "dry_run": true}));
    assert_eq!(dry["dry_run"], true, "{dry}");
    assert_eq!(dry["updated"], json!(["A"]), "{dry}");
    matches(output_schema_for::<UpdateLinksResult>(), "component.update_links", &dry);
    let done = run("component.update_links", json!({"realign": "all"}));
    assert_eq!(done["updated"], json!(["A"]), "{done}");
    assert!(done.get("dry_run").is_none(), "{done}");
    matches(output_schema_for::<UpdateLinksResult>(), "component.update_links", &done);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn links_check_strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("component.links_check", json!({"component": true})),
        ("component.links_check", json!({"component": null})),
        ("component.links_check", json!({"component": "Nope"})),
        ("component.update_links", json!({"realign": "everything"})),
        ("component.update_links", json!({"realign": 3})),
        ("component.update_links", json!({"dry_run": "yes"})),
    ]);
}
