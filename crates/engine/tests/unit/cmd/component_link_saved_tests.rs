//! A part another build saved, linked when this build's rebuild of it fails a feature: the link
//! takes the bodies as that build saved them and says which feature fails here, instead of
//! refusing the part after rebuilding it in full.

use std::io::{Read as _, Write as _};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volumes(s: &Session) -> Vec<f64> {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect()
}

/// The container bytes of `doc` with `saved` as its model cache, stamped as another build's.
fn with_another_builds_model(doc: &solidcraft_doc::Document, saved: &solidcraft_doc::SavedModel) -> Vec<u8> {
    let bytes = crate::io::write_design_container_with_cache(doc, crate::io::DesignCompression::Fast, None, Some(saved)).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            // Another day's build: another source digest, commit and version.
            let mut manifest: Value = serde_json::from_slice(&data).unwrap();
            manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
            manifest["build"] = json!(format!("{}/x86_64-windows", "1".repeat(40)));
            manifest["app"] = json!("0.1.0-nightly.20200101");
            data = serde_json::to_vec(&manifest).unwrap();
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

/// A part another build saved without a failure, whose rebuild here fails a feature (a fillet
/// whose edge is gone), is linked as that build saved it, and the link says which feature fails
/// here. A part whose saved model has the failure too is still refused.
#[test]
fn a_part_another_build_saved_is_linked_as_saved_when_its_rebuild_here_fails() {
    let dir = tempfile::tempdir().unwrap();
    let mut part = crate::session();
    run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"}));
    run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 15], "operation": "cut", "name": "Pocket"}));
    run(&mut part, "solid.fillet", json!({"edges": [[2.5, 5, 15]], "radius": 1, "name": "Round"}));
    // As the build that saved it built it: no feature fails.
    let as_saved = part.model.saved(&part.doc).expect("the model is kept");
    let saved_volumes = volumes(&part);
    // The same design as this build rebuilds it: Round's edge is gone.
    run(&mut part, "timeline.suppress", json!({"feature": "Pocket", "suppressed": true}));
    let feature_err = part.model.results.iter().find_map(|r| r.error.clone()).expect("Round fails here");
    let rebuilt_volumes = volumes(&part);
    assert_eq!(saved_volumes.len(), 1);
    assert!((saved_volumes[0] - rebuilt_volumes[0]).abs() > 1.0, "{saved_volumes:?} {rebuilt_volumes:?}");

    let bytes = with_another_builds_model(&part.doc, &as_saved);
    let path = dir.path().join("part.sc");
    std::fs::write(&path, &bytes).unwrap();
    assert!(crate::io::read_design_with_model(&bytes).unwrap().1.is_none(), "not this build's model");
    let file = crate::io::read_design_file_once(&path.to_string_lossy(), None::<fn(crate::io::DesignPreview)>, false).unwrap();
    assert!(file.stale.is_some(), "another build's model");

    let mut top = crate::session();
    let inserted = top
        .execute("component.insert_design", &json!({"path": &path, "name": "Part", "structure": false}))
        .unwrap_or_else(|e| panic!("linked as saved, not refused: {e}"));
    let warnings = inserted["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
    assert!(warnings.contains(&feature_err) && warnings.contains("linked as the version that saved it built them"), "{inserted}");
    let linked = volumes(&top);
    assert_eq!(linked.len(), 1, "{inserted}");
    assert!((linked[0] - saved_volumes[0]).abs() < 1e-6, "the bodies as saved: {linked:?} {saved_volumes:?}");

    // Saved with the failure too: refused, as before.
    let failing = part.model.saved(&part.doc).expect("the model is kept");
    let path = dir.path().join("failing.sc");
    std::fs::write(&path, with_another_builds_model(&part.doc, &failing)).unwrap();
    let err = crate::session().execute("component.insert_design", &json!({"path": &path, "name": "Part"})).unwrap_err().to_string();
    assert!(err.contains(&format!("the design has a feature that fails ({feature_err}); fix it before linking it")), "{err}");
}

/// A stale sheet result cannot be used for editing or DXF export. An assembly still
/// needs the saved solids when a later feature in the linked file fails to rebuild.
#[test]
fn linked_design_keeps_older_sheet_bodies_after_a_failed_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let mut part = crate::session();
    for (name, p0, p1) in [("First", [100, 0], [200, 60]), ("Pad", [110, 10], [120, 20]), ("Other", [250, 0], [350, 60])] {
        run(&mut part, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut part, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut part, "sketch.finish", json!({}));
        if name == "Pad" {
            run(&mut part, "solid.extrude", json!({"sketch": name, "distance": 10, "operation": "join", "targets": ["Body1"]}));
        } else {
            run(&mut part, "sheet.flange", json!({"sketch": name}));
        }
    }
    let second = part.doc.features.len() - 1;
    run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"}));
    run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 15], "operation": "cut", "name": "Pocket"}));
    run(&mut part, "solid.fillet", json!({"edges": [[2.5, 5, 15]], "radius": 1, "name": "Round"}));
    let expected = volumes(&part);
    let mut saved = part.model.saved(&part.doc).unwrap();
    saved.records["features"][second]["fingerprint"] = json!("0000000000000000");
    assert!(solidcraft_doc::Model::adopt_from_another_build(&part.doc, &saved).is_err());
    run(&mut part, "timeline.suppress", json!({"feature": "Pocket", "suppressed": true}));
    let failure = part.model.results.iter().find_map(|r| r.error.clone()).expect("Round fails here");

    let path = dir.path().join("sheets.sc");
    std::fs::write(&path, with_another_builds_model(&part.doc, &saved)).unwrap();
    let mut top = crate::session();
    let inserted = run(&mut top, "component.insert_design", json!({"path": &path, "name": "Part", "structure": false}));
    let warnings = inserted["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
    assert!(warnings.contains(&failure) && warnings.contains("linked as the version that saved it built them"), "{inserted}");
    let linked = volumes(&top);
    assert_eq!(linked.len(), 3);
    assert!(linked.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6));
    assert!(top.model.state().surface_sheets.is_empty());
}
