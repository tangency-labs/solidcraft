use serde_json::Value;
use solidcraft_derive::json;

use super::{
    LibraryApplied, LibraryApplyParams, LibraryCopiesStatus, LibraryCopiesUpdated, LibraryCreateParams, LibraryEntriesListed, LibraryEntryAddParams,
    LibraryEntryCopyParams, LibraryEntryEditParams, LibraryEntryFavoriteParams, LibraryEntryFavorited, LibraryEntryListParams,
    LibraryEntryPicksParams, LibraryEntryRemoveParams, LibraryEntryStatusParams, LibraryEntryUpdateParams, LibraryExportParams, LibraryExported,
    LibraryInspectParams, LibraryInspected, LibraryPicksListed, LibraryPlaceChange, LibraryPlacesAddParams, LibraryPlacesListParams,
    LibraryPlacesListed, LibraryPlacesRefreshParams, LibraryPlacesRefreshed, LibraryPlacesRemoveParams, LibraryPlacesSetParams, LibraryWritten,
};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

/// A library file in the temporary folder, removed when dropped.
struct File(String);

impl File {
    fn new(name: &str) -> Self {
        let name = format!("solidcraft-library-schema-{}-{name}.json", std::process::id());
        File(solidcraft_io::vfs::temp_dir().join(name).to_string_lossy().into_owned())
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<LibraryInspectParams>(), &["path"]);
    assert_keys(input_schema_for::<LibraryExportParams>(), &["format", "id", "name", "overwrite", "path", "provenance"]);
    assert_keys(input_schema_for::<LibraryApplyParams>(), &["entry", "name", "path", "revision", "targets"]);
    assert_keys(input_schema_for::<LibraryPlacesListParams>(), &[]);
    assert_keys(input_schema_for::<LibraryPlacesAddParams>(), &["at", "kind", "path", "read_only"]);
    assert_keys(input_schema_for::<LibraryPlacesRemoveParams>(), &["path"]);
    assert_keys(input_schema_for::<LibraryPlacesSetParams>(), &["at", "path", "read_only"]);
    assert_keys(input_schema_for::<LibraryPlacesRefreshParams>(), &["changed_only", "path"]);
    assert_keys(input_schema_for::<LibraryCreateParams>(), &["name", "place", "provenance"]);
    assert_keys(input_schema_for::<LibraryEntryListParams>(), &["library"]);
    assert_keys(input_schema_for::<LibraryEntryAddParams>(), &["definition", "library", "provenance"]);
    assert_keys(input_schema_for::<LibraryEntryEditParams>(), &["definition", "entry", "provenance", "revision"]);
    assert_keys(input_schema_for::<LibraryEntryRemoveParams>(), &["entry", "revision"]);
    assert_keys(input_schema_for::<LibraryEntryCopyParams>(), &["entry", "to"]);
    assert_keys(input_schema_for::<LibraryEntryStatusParams>(), &["looks", "materials"]);
    assert_keys(input_schema_for::<LibraryEntryUpdateParams>(), &["all", "discard_changes", "looks", "materials"]);
    assert_keys(input_schema_for::<LibraryEntryFavoriteParams>(), &["entry", "favorite"]);
    assert_keys(input_schema_for::<LibraryEntryPicksParams>(), &[]);
}

#[test]
fn strict_keeps_todays_errors() {
    let file = File::new("strict");
    assert_strict_keeps_todays_errors(&[
        ("library.inspect", json!({"path": ""})),
        ("library.inspect", json!({"path": file.0})),
        ("library.export", json!({"path": file.0.replace(".json", ".txt")})),
        ("library.export", json!({"path": file.0, "format": "solidcraft-library/3"})),
        ("library.export", json!({"path": file.0, "id": "Not An Id"})),
        ("library.export", json!({"path": file.0, "provenance": {"license": ""}})),
        ("library.apply", json!({"path": file.0, "entry": "user.local/appearance-0", "revision": "0"})),
        ("library.apply", json!({"path": file.0, "entry": "e", "revision": "0", "targets": {"faces": [{"body": "B", "point": [1e10, 0, 0]}]}})),
        ("library.create", json!({"place": file.0, "name": "Shop"})),
        ("library.entry.list", json!({"library": "user.nobody"})),
        ("library.entry.remove", json!({"entry": "user.nobody/x", "revision": "0"})),
    ]);
}

/// #10938: exporting, reading and applying a library reply as their output schemas say, in Warn
/// without warnings; an appearance entry and a physical material entry each take their own
/// branch of the `result` schema. Like the handlers, warn and strict refuse an unknown key.
#[test]
fn library_commands_reply_with_their_schemas() {
    let file = File::new("replies");
    let (inspected, exported, applied) =
        (output_schema_for::<LibraryInspected>(), output_schema_for::<LibraryExported>(), output_schema_for::<LibraryApplied>());
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let matches = |schema: &schemars::Schema, r: &Value| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
    };
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Body1"], "color": [180, 120, 70], "opacity": 0.8}));
    run(&mut s, "material.create", json!({"name": "Timber", "density_g_cm3": 0.7, "color": "#b47846"}));
    run(&mut s, "material.assign", json!({"bodies": ["Body1"], "material": "Timber"}));
    let provenance = json!({"license": "CC0-1.0", "author": "A tester", "source_url": "https://example.com/library"});
    let r = run(&mut s, "library.export", json!({"path": file.0, "id": "user.test", "name": "Test", "provenance": provenance}));
    matches(&exported, &r);
    assert!(r["entries"].as_u64() >= Some(2), "{r}");
    let v1 = File::new("replies-v1");
    matches(&exported, &run(&mut s, "library.export", json!({"path": v1.0, "format": "solidcraft-library/1", "overwrite": true})));
    let r = run(&mut s, "library.inspect", json!({"path": file.0}));
    matches(&inspected, &r);
    let entries = r["catalog"]["entries"].as_array().cloned().unwrap_or_default();
    let entry = |kind: &str| {
        entries
            .iter()
            .find(|e| e["definition"]["kind"] == kind)
            .map(|e| (e["id"].clone(), e["revision"].clone()))
            .unwrap_or_else(|| panic!("no {kind} in {r}"))
    };
    let (look, look_revision) = entry("appearance");
    let targets = json!({"bodies": ["Body1"], "faces": [{"body": "Body1", "point": [10, 5, 5]}], "components": []});
    let r = run(&mut s, "library.apply", json!({"path": file.0, "entry": look, "revision": look_revision, "targets": targets}));
    matches(&applied, &r);
    assert!(r["result"]["appearance"].is_object(), "{r}");
    let targets = json!({"features": [s.doc.features[0].id]});
    let r = run(&mut s, "library.apply", json!({"path": file.0, "entry": look, "revision": look_revision, "targets": targets}));
    matches(&applied, &r);
    assert_eq!(s.doc.appearances.features.len(), 1, "a feature takes the entry's look: {r}");
    // By name too, as `appearance.assign` takes it; one that is not there or no feature changes nothing.
    let name = s.doc.features[0].name.clone();
    s.doc_mut().appearances.features.clear();
    let apply = |s: &mut Session, features: Value| {
        s.execute("library.apply", &json!({"path": file.0, "entry": look, "revision": look_revision, "targets": {"features": features}}))
    };
    let first = s.doc.features[0].id;
    let r = apply(&mut s, json!([name, first])).unwrap();
    matches(&applied, &r);
    assert_eq!(r["result"]["features"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(s.doc.appearances.features.len(), 1);
    for (wrong, why) in [
        (json!(["Nothing"]), "Nothing"),
        (json!([99]), "99"),
        (json!([true]), "feature id or name"),
        (json!([-1]), "feature id or name"),
        (json!([1.5]), "feature id or name"),
        (Value::Array(vec![json!(name); 1025]), "1024"),
    ] {
        let before = s.doc.clone();
        let e = apply(&mut s, wrong).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
    }
    let (material, material_revision) = entry("material");
    let r = run(
        &mut s,
        "library.apply",
        json!({"path": file.0, "entry": material, "revision": material_revision, "targets": {"bodies": ["Body1"]}, "name": null}),
    );
    matches(&applied, &r);
    assert_eq!((r["result"]["material"].as_str(), r["result"]["reused"].as_bool()), (Some("Timber"), Some(true)), "{r}");
    for level in [ParamCheck::Warn, ParamCheck::Strict] {
        let mut s = crate::schema::tests::session_at(level);
        let error = s.execute("library.inspect", &json!({"path": file.0, "pth": 1})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains("pth"), "{level:?}: {error}");
    }
}

/// The place commands reply as their output schemas say, in Warn without warnings.
#[test]
fn library_place_commands_reply_with_their_schemas() {
    let (listed, change, refreshed) =
        (output_schema_for::<LibraryPlacesListed>(), output_schema_for::<LibraryPlaceChange>(), output_schema_for::<LibraryPlacesRefreshed>());
    // Set field by field: a struct literal can't fill the session's private fields from this test crate.
    let mut s = Session::default();
    s.param_check = ParamCheck::Warn;
    let path = solidcraft_io::vfs::temp_dir().join("sc-places-schema").to_string_lossy().into_owned();
    for (id, p, schema) in [
        ("library.places.list", json!({}), &listed),
        ("library.places.add", json!({"path": path, "kind": "folder"}), &change),
        ("library.places.refresh", json!({}), &refreshed),
        ("library.places.refresh", json!({"changed_only": true}), &refreshed),
    ] {
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{id}: {r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{id}: {r}");
    }
}

/// The write commands reply as their output schemas say, in Warn without warnings: a library made,
/// an entry added, listed, changed, copied and removed.
#[test]
fn library_write_commands_reply_with_their_schemas() {
    use solidcraft_io::library::{Libraries, Place, PlaceRow, scan};
    let (written, listed) = (output_schema_for::<LibraryWritten>(), output_schema_for::<LibraryEntriesListed>());
    let folder = solidcraft_io::vfs::temp_dir().join(format!("sc-library-write-schema-{}", std::process::id())).to_string_lossy().into_owned();
    let _ = std::fs::remove_dir_all(&folder);
    let row = PlaceRow { place: Place::Library(folder.clone()), read_only: false };
    let scans = [std::sync::Arc::new(scan(&row.place))];
    let libraries = Libraries::new(std::sync::Arc::new(scan(&Place::BuiltIn)), None, vec![row], &scans, &[]);
    let mut s = Session::default();
    s.param_check = ParamCheck::Warn;
    s.libraries = std::sync::Arc::new(libraries);
    let mut check = |id: &str, p: Value, schema: &schemars::Schema| {
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{id}: {r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{id}: {r}");
        r
    };
    check("library.create", json!({"place": folder, "name": "Shop", "provenance": {"license": "CC0-1.0"}}), &written);
    let steel = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.85}});
    let added = check("library.entry.add", json!({"library": "user.shop", "definition": steel}), &written);
    check("library.entry.list", json!({"library": "user.shop"}), &listed);
    let look = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.9, "appearance": {"name": "Grey", "color": [90, 90, 90], "opacity": 1.0}}});
    let edited = check(
        "library.entry.edit",
        json!({"entry": added["entry"], "revision": added["revision"], "definition": look, "provenance": null}),
        &written,
    );
    check("library.entry.copy", json!({"entry": added["entry"], "to": "user.shop"}), &written);
    check("library.entry.remove", json!({"entry": edited["entry"], "revision": edited["revision"]}), &written);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The copy commands reply as their output schemas say, in Warn without warnings: a library material
/// and look copied into the design, their status, and an update.
#[test]
fn library_copy_commands_reply_with_their_schemas() {
    use solidcraft_io::library::{Libraries, Place, PlaceRow, scan};
    let (status, updated) = (output_schema_for::<LibraryCopiesStatus>(), output_schema_for::<LibraryCopiesUpdated>());
    let (favorited, picks) = (output_schema_for::<LibraryEntryFavorited>(), output_schema_for::<LibraryPicksListed>());
    let folder = solidcraft_io::vfs::temp_dir().join(format!("sc-library-copy-schema-{}", std::process::id())).to_string_lossy().into_owned();
    let _ = std::fs::remove_dir_all(&folder);
    let row = PlaceRow { place: Place::Library(folder.clone()), read_only: false };
    let scans = [std::sync::Arc::new(scan(&row.place))];
    let libraries = Libraries::new(std::sync::Arc::new(scan(&Place::BuiltIn)), None, vec![row], &scans, &[]);
    let mut s = Session::default();
    s.param_check = ParamCheck::Warn;
    s.libraries = std::sync::Arc::new(libraries);
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(&mut s, "library.create", json!({"place": folder, "name": "Shop"}));
    let steel = json!({"kind": "material", "value": {"name": "Shop steel", "density_g_cm3": 7.85}});
    let material = run(&mut s, "library.entry.add", json!({"library": "user.shop", "definition": steel}));
    let blue = json!({"kind": "appearance", "value": {"name": "Shop blue", "color": [20, 40, 200], "opacity": 1.0}});
    let look = run(&mut s, "library.entry.add", json!({"library": "user.shop", "definition": blue}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "material.assign", json!({"bodies": ["Body1"], "entry": material["entry"]}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Body1"], "entry": look["entry"]}));
    for (id, p, schema) in [
        ("library.entry.status", json!({}), &status),
        ("library.entry.status", json!({"materials": ["Shop steel"], "looks": true}), &status),
        ("library.entry.update", json!({"all": true}), &updated),
        ("library.entry.update", json!({"materials": ["Shop steel"], "looks": [look["entry"]], "discard_changes": false}), &updated),
        ("library.entry.favorite", json!({"entry": material["entry"], "favorite": true}), &favorited),
        ("library.entry.favorite", json!({"entry": look["entry"], "favorite": true}), &favorited),
        ("library.entry.favorite", json!({"entry": "user.gone/material-x", "favorite": false}), &favorited),
        ("library.entry.picks", json!({}), &picks),
    ] {
        let r = run(&mut s, id, p);
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{id}: {r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{id}: {r}");
    }
    let _ = std::fs::remove_dir_all(&folder);
}
