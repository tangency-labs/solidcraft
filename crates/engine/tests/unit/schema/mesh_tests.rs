use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_derive::json;

use super::{
    MeshConvertParams, MeshFillHolesParams, MeshFillHolesResult, MeshReduceParams, MeshReduceResult, MeshRemoveRegionParams, MeshRemoveRegionResult,
    MeshSectionStackParams, MeshSectionStackResult,
};
use crate::Sel;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};
use crate::tests::mesh_convert::imported_box;

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<MeshConvertParams>(), &["body", "method", "name", "participants", "repair", "replace_source", "tolerance"]);
    assert_keys(input_schema_for::<MeshSectionStackParams>(), &["body", "extrude", "from", "max_sections", "name", "plane", "spacing", "to"]);
}

/// The handler finds the body before it reads the tolerance, so on a design with no mesh body
/// each of these fails on the body, the same way in strict. A blank or `null` body means the
/// selected one, and nothing is selected.
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("mesh.convert", json!({})),
        ("mesh.convert", json!({"body": null})),
        ("mesh.convert", json!({"body": " "})),
        ("mesh.convert", json!({"body": "Nope"})),
        ("mesh.convert", json!({"body": "Nope", "tolerance": "nonsense"})),
        ("mesh.convert", json!({"body": "Nope", "tolerance": 0.01, "name": "Rebuilt", "participants": ["*"]})),
        ("mesh.convert", json!({"body": "Nope", "method": "reconstruct"})),
        ("mesh.section_stack", json!({"plane": "XY", "spacing": 5})),
        ("mesh.section_stack", json!({"body": "Nope", "plane": "XY", "spacing": 5})),
        ("mesh.section_stack", json!({"body": " ", "plane": "XY", "spacing": 5, "extrude": true})),
        ("mesh.section_stack", json!({"body": "Nope", "plane": "XY", "spacing": "2 mm", "from": 0, "to": 10, "max_sections": 50, "name": "Cut"})),
    ]);
}

/// Section Stack's contract takes what its input schema allows; what the handler alone can say
/// (the body, the numbers' ranges) is left to it.
#[test]
fn the_section_stack_check_takes_what_the_schema_allows() {
    let schema = input_schema_for::<MeshSectionStackParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({"plane": "XY", "spacing": 1}), true),
        (
            json!({"body": "Mesh", "plane": "XZ", "spacing": "0.5 mm", "from": -3, "to": "w / 2", "max_sections": 40, "extrude": true, "name": "Cut"}),
            true,
        ),
        (json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "spacing": 2}), true),
        (json!({"plane": "XY", "spacing": 1, "from": null, "to": null, "extrude": null, "max_sections": null, "name": null, "body": null}), true),
        (json!({"spacing": 1}), false),
        (json!({"plane": "XY"}), false),
        (json!({"plane": "XY", "spacing": true}), false),
        (json!({"plane": "XY", "spacing": ""}), false),
        (json!({"plane": "XY", "spacing": 1, "extrude": "yes"}), false),
        (json!({"plane": "XY", "spacing": 1, "max_sections": -1}), false),
        (json!({"plane": "XY", "spacing": 1, "max_sections": 2.5}), false),
        (json!({"plane": "XY", "spacing": 1, "body": 5}), false),
        (json!({"plane": "XY", "spacing": 1, "offset": 3}), false),
        (json!({"plane": 5.5, "spacing": 1}), false),
    ] {
        let issues = crate::schema::issues("mesh.section_stack", &p);
        assert_eq!(issues.is_empty(), takes, "{p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// Section Stack replies with `MeshSectionStackResult`, with and without slabs, naming the body or
/// taking the selected one; in Warn, without warnings, so its contract takes each call. A
/// misspelt key in Warn still runs and its reply, warnings and all, still matches.
#[test]
fn section_stack_replies_with_its_result() {
    let schema = output_schema_for::<MeshSectionStackResult>();
    let schema = schema.as_value();
    for p in [
        json!({"body": "Mesh", "plane": "XY", "spacing": 10}),
        json!({"plane": "XY", "spacing": "10 mm", "from": 5, "to": 25}),
        json!({"body": "Mesh", "plane": "YZ", "spacing": 4, "from": 1, "to": 9, "extrude": true, "name": "Slice", "max_sections": 10}),
    ] {
        let mut s = imported_box();
        s.param_check = ParamCheck::Warn;
        s.selection = vec![Sel::Body { name: "Mesh".into() }];
        let r = s.execute("mesh.section_stack", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        assert!(!r["sketches"].as_array().unwrap().is_empty(), "{r}");
    }
    let mut s = imported_box();
    s.param_check = ParamCheck::Warn;
    let r = s.execute("mesh.section_stack", &json!({"body": "Mesh", "plane": "XY", "spacing": 10, "extrud": true})).unwrap();
    assert!(r["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
}

/// The error a call gets on the imported box with a solid box `Solid` beside it, at `level`.
fn conversion_error(level: ParamCheck, p: &Value) -> Option<String> {
    let mut s = imported_box();
    s.param_check = level;
    let solid = json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Solid"});
    s.execute("solid.box", &solid).unwrap_or_else(|e| panic!("{e}"));
    s.execute("mesh.convert", p).err().map(|e| e.to_string())
}

/// On a design with a mesh body, what the contract leaves to the handler and the kernel fails the
/// same way in strict: a body that isn't a mesh, a tolerance that doesn't evaluate or isn't a
/// length, and one the kernel refuses (outside 0.000001 mm to 1 mm).
#[test]
fn strict_keeps_the_conversions_own_errors() {
    for p in [
        json!({"body": "Solid"}),
        json!({"body": "Mesh", "tolerance": "nonsense"}),
        json!({"body": "Mesh", "tolerance": "30 deg"}),
        json!({"body": "Mesh", "tolerance": 5}),
        json!({"body": "Mesh", "tolerance": "0 mm"}),
        json!({"body": "Mesh", "tolerance": "-1"}),
    ] {
        let off = conversion_error(ParamCheck::Off, &p);
        assert!(off.is_some(), "{p} should fail today");
        assert_eq!(conversion_error(ParamCheck::Strict, &p), off, "{p}");
    }
}

/// #13006: Convert Mesh's contract takes what its input schema allows: each call's check finds no
/// issue exactly when the call matches the schema.
#[test]
fn the_check_takes_what_the_schema_allows() {
    let schema = input_schema_for::<MeshConvertParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({}), true),
        (json!({"body": "Mesh"}), true),
        (json!({"legacy_names": true}), false),
        (json!({"legacy_names": false}), false),
        (json!({"legacy_names": null}), false),
        (json!({"legacy_names": "true"}), false),
        (json!({"legacy_names": 1}), false),
        (json!({"body": "Mesh", "tolerance": "0.01 mm", "name": "Rebuilt", "participants": ["Mesh"]}), true),
        (json!({"body": "", "tolerance": 0.02, "participants": "*"}), true),
        (json!({"body": null, "tolerance": null, "name": null, "participants": null}), true),
        (json!({"body": 5}), false),
        (json!({"body": ["Mesh"]}), false),
        (json!({"tolerance": ""}), false),
        (json!({"tolerance": true}), false),
        (json!({"tolerance": 2e9}), false),
        (json!({"name": 5}), false),
        (json!({"participants": [1]}), false),
        (json!({"body_name": "Solid"}), false),
        (json!({"bodies": ["Mesh"]}), false),
    ] {
        let issues = crate::schema::issues("mesh.convert", &p);
        assert_eq!(issues.is_empty(), takes, "{p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// #13006: Convert Mesh replies with `FeatureResult`, with the keys it gave before, when it names
/// the body and when it converts the selected one (no `body`, or a blank one). The solid takes the
/// mesh body's place under its name, as a body the new feature makes, so the reply lists it as
/// created (and not as changed or removed). In Warn, without warnings, so its contract takes each
/// call.
#[test]
fn convert_mesh_replies_with_feature_result() {
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let before = BTreeSet::from(["feature", "name", "bodies", "created_bodies", "changed_bodies", "removed_bodies", "warning", "ms"]);
    for p in [
        json!({"body": "Mesh"}),
        json!({}),
        json!({"body": "", "tolerance": "0.01 mm", "name": "Rebuilt"}),
        json!({"body": "Mesh", "tolerance": 0.02, "participants": ["Mesh"]}),
    ] {
        let mut s = imported_box();
        s.param_check = ParamCheck::Warn;
        s.selection = vec![Sel::Body { name: "Mesh".into() }];
        let r = s.execute("mesh.convert", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        let keys: BTreeSet<&str> = r.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, before, "{p}: {r}");
        let lists = (&r["created_bodies"], &r["changed_bodies"], &r["removed_bodies"]);
        assert_eq!(lists, (&json!(["Mesh"]), &json!([]), &json!([])), "{p}: {r}");
        assert!(s.model.state().body("Mesh").is_some_and(|b| !b.body.is_mesh()), "{p}: still a mesh");
    }
}

#[test]
fn reduction_schema_and_reply() {
    assert_keys(input_schema_for::<MeshReduceParams>(), &["body", "name", "participants", "percentage", "replace_source", "triangle_count"]);
    let mut s = crate::tests::mesh_convert::subdivided_box();
    s.param_check = ParamCheck::Warn;
    let reply = s.execute("mesh.reduce", &json!({"body":"Mesh", "triangle_count":1})).unwrap();
    let schema = output_schema_for::<MeshReduceResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none());
    assert!(reply["achieved_triangles"].as_u64().unwrap() < reply["original_triangles"].as_u64().unwrap());
    assert!(!crate::schema::issues("mesh.reduce", &json!({"body":"Mesh","percentage":50,"unknown":1})).is_empty());
}

#[test]
fn fill_holes_schema_and_reply() {
    assert_keys(input_schema_for::<MeshFillHolesParams>(), &["body", "holes", "max_edges", "name", "participants", "tolerance"]);
    let mut s = crate::tests::mesh_convert::subdivided_box();
    s.param_check = ParamCheck::Warn;
    // A box with one facet missing: a hole of three edges.
    let doc = s.doc_mut();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &mut doc.features[0].kind else { panic!("the box is imported") };
    let whole = meshes[0].triangles.to_vec();
    meshes[0].triangles = whole[3..].to_vec().into();
    s.refresh();
    let reply = s.execute("mesh.fill_holes", &json!({"body": "Mesh", "tolerance": "0.05 mm", "max_edges": 10})).unwrap();
    let schema = output_schema_for::<MeshFillHolesResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none());
    assert_eq!((&reply["filled_count"], &reply["closed"]), (&json!(1), &json!(true)));
    assert!(crate::schema::issues("mesh.fill_holes", &json!({"body": "Mesh", "holes": [{"at": [1, 2.5, 3]}]})).is_empty());
    for wrong in
        [json!({"body": "Mesh", "unknown": 1}), json!({"body": "Mesh", "holes": [{"at": [1, 2]}]}), json!({"body": "Mesh", "holes": [{"edge": 1}]})]
    {
        assert!(!crate::schema::issues("mesh.fill_holes", &wrong).is_empty(), "{wrong}");
    }
}

#[test]
fn remove_region_schema_and_reply() {
    assert_keys(input_schema_for::<MeshRemoveRegionParams>(), &["body", "inside", "name", "participants", "tolerance"]);
    let mut s = crate::tests::mesh_convert::subdivided_box();
    s.param_check = ParamCheck::Warn;
    // Inside one facet of the top.
    s.execute("solid.box", &json!({"corner": [5, 4, 11.9], "length": 0.2, "width": 0.2, "height": 1, "body_name": "Region"})).unwrap();
    let reply = s.execute("mesh.remove_region", &json!({"body": "Mesh", "inside": "Region", "tolerance": "0.05 mm"})).unwrap();
    let schema = output_schema_for::<MeshRemoveRegionResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none());
    assert_eq!((&reply["triangles_removed"], &reply["filled_count"], &reply["closed"]), (&json!(1), &json!(1), &json!(true)));
    for wrong in [json!({"body": "Mesh"}), json!({"body": "Mesh", "inside": "Region", "unknown": 1}), json!({"inside": 5})] {
        assert!(!crate::schema::issues("mesh.remove_region", &wrong).is_empty(), "{wrong}");
    }
}
