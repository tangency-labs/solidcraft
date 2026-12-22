//! Tests for the models `doc.open` keeps for designs opened here (`OpenedEvaluation`).

use serde_json::{Value, json};

use super::super::Session;

fn volumes(s: &Session) -> Vec<(String, f64)> {
    s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
}

/// The bytes of `doc` saved with `saved` as its model cache, stamped as another day's build's.
fn with_stale_model(dir: &std::path::Path, name: &str, doc: &solidcraft_doc::Document, saved: &solidcraft_doc::SavedModel) -> std::path::PathBuf {
    use std::io::{Read as _, Write as _};
    let bytes = solidcraft_io::write_design_container_with_cache(doc, solidcraft_io::DesignCompression::Fast, None, Some(saved)).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let entry_name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if entry_name == "cache/model.json" {
            let mut manifest: Value = serde_json::from_slice(&data).unwrap();
            manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
            manifest["build"] = json!(format!("{}/x86_64-windows", "1".repeat(40)));
            manifest["app"] = json!("0.1.0-nightly.20200101");
            data = serde_json::to_vec(&manifest).unwrap();
        }
        zip.start_file(entry_name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    let path = dir.join(name);
    std::fs::write(&path, out.into_inner()).unwrap();
    path
}

/// A window opening a thinned file another build saved takes that build's model at once, and
/// evaluates here only the features whose state the file left out. That model is still the other
/// build's: it is never kept as this build's own. The next window's open takes the file's model
/// again and rebuilds it beside the window, and a script's open evaluates the design with this
/// build: compared with the file's model, the body that came out differently is kept as saved, as
/// for any file another build saved, and Undo shows this build's.
#[test]
fn a_thinned_model_another_build_saved_is_never_kept_as_this_builds() {
    let dir = tempfile::tempdir().unwrap();
    let windowed = || Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
    // That build made Block 40 tall from the same features, numbered its results otherwise, and
    // its file kept the final state only.
    let mut other = Session::default();
    other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
    other.execute("solid.fillet", &json!({"edges": [[10, 10, 40]], "radius": 2})).unwrap();
    let mut differs = s.model.saved(&s.doc).unwrap();
    differs.bodies = other.model.saved(&other.doc).unwrap().bodies;
    for feature in differs.records["features"].as_array_mut().unwrap() {
        if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
            for number in tag.values_mut() {
                *number = json!(number.as_u64().unwrap() + 1);
            }
        }
    }
    let pieces: Vec<_> = differs.bodies.iter().enumerate().map(|(i, _)| vec![(i, 1)]).collect();
    let (thinned, _, _) = differs.thinned(&pieces, 0).unwrap();
    assert_eq!(thinned.records["states"].as_array().unwrap().len(), 1, "the final state only");
    let path = with_stale_model(dir.path(), "thinned.sc", &s.doc, &thinned);

    let mut first = windowed();
    first.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(first.model.recomputed > 0, "the features the file left out are evaluated here");
    assert!(first.rechecking(), "that build's model is rebuilt beside the window");
    assert_eq!(volumes(&first), volumes(&other), "shown as that build saved it");
    crate::wait_for_kept_designs();

    // Not kept as this build's: the next window takes the file's model again and rebuilds it.
    let mut again = windowed();
    again.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(again.rechecking(), "the other build's model is rebuilt beside the window again");
    crate::wait_for_kept_designs();

    // A script's open evaluates the design with this build and compares it with the file's model:
    // the Block that came out differently is kept as saved, and Undo shows this build's.
    let mut scripted = Session::default();
    scripted.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(scripted.model.recomputed > 0 && !scripted.rechecking());
    let names: Vec<&str> = scripted.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Box1", "Fillet1", "Remove Block", "Block Saved Model"], "compared with the file's model, not taken as kept");
    scripted.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(volumes(&scripted), volumes(&s), "this build's model, not the other build's");
}

/// A sheet metal body is its surfaces, so one that came out differently is shown as they build it now, in
/// a window and in a script, with the flat of the shape shown. No saved copy is put in front of it, whose
/// flat pattern, DXF and bend table were the rebuilt sheet's and not its own. The file is 0.67.1's flanged
/// plate (`sheet_surface_cut_tests.rs`), whose flange now goes on another edge.
#[test]
fn a_sheet_that_came_out_differently_is_shown_as_its_surfaces_build_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-flange-cut-across-bend-near-end-0.67.1.sc");
    let mut window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    window.execute("doc.open", &json!({"path": path})).unwrap();
    let (saved, features) = (volumes(&window), window.doc.features.len());
    let said = window.settle_recheck(true).join(" ");
    let mut script = Session::default();
    let reply = script.execute("doc.open", &json!({"path": path})).unwrap();
    for (s, said) in [(&mut window, said), (&mut script, reply["warnings"].to_string())] {
        assert!(said.contains("Plate came out differently") && said.contains("shown as its surfaces build it now"), "{said}");
        assert_eq!(s.doc.features.len(), features, "nothing is kept as saved");
        assert!(s.undo.is_empty() && !s.document_differs(), "opening changes nothing in the design");
        assert!((volumes(s)[0].1 - saved[0].1).abs() > 1.0, "shown as rebuilt");
        let state = s.model.state();
        let sheet = state.surface_sheets.iter().find(|sheet| sheet.body == "Plate").expect("still sheet metal");
        assert!(sheet.flat_matches_body().is_ok());
        assert!(s.execute("sheet.flat_pattern", &json!({"body": "Plate"})).is_ok());
    }
    // The script's rebuild is not kept as what the file holds: until the design is saved, each open says so.
    crate::wait_for_kept_designs();
    let again = Session::default().execute("doc.open", &json!({"path": path})).unwrap();
    assert!(again["warnings"].to_string().contains("Plate came out differently"), "{again}");
}

/// A sheet goes with its body: a body made under the name of a removed sheet is a plain body, so its flat
/// pattern is refused. A design an older version opened holds a sheet's saved shape so, after a Remove.
#[test]
fn a_body_under_a_removed_sheets_name_has_not_its_flat() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Base"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 20]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("sheet.flange", &json!({"sketch": "Base", "body_name": "Plate"})).unwrap();
    s.execute("sheet.flat_pattern", &json!({"body": "Plate"})).unwrap();
    s.execute("solid.remove", &json!({"bodies": ["Plate"]})).unwrap();
    s.execute("solid.box", &json!({"body_name": "Plate", "length": 10, "width": 20, "height": 30})).unwrap();
    let e = s.execute("sheet.flat_pattern", &json!({"body": "Plate"})).unwrap_err().to_string();
    assert!(e.contains("not a sheet metal body"), "{e}");
}

/// A design opened as another build's saved model and rebuilt on another kernel (Preferences'
/// Kernel) is built anew there, and its rebuild beside the window starts again on that kernel:
/// the one that ran on the kernel before never brings its model or the saved one back over it.
#[test]
fn a_rebuild_on_another_kernel_starts_the_rebuild_beside_the_window_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
    let mut other = Session::default();
    other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
    let mut differs = s.model.saved(&s.doc).unwrap();
    differs.bodies = other.model.saved(&other.doc).unwrap().bodies;
    let path = with_stale_model(dir.path(), "other.sc", &s.doc, &differs);

    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(opened.rechecking(), "that build's model is rebuilt beside the window");
    assert_eq!(volumes(&opened), volumes(&other), "shown as that build saved it");
    let before = opened.recheck.clone().unwrap();

    opened.rebuild_on_kernel();
    assert_eq!(volumes(&opened), volumes(&s), "built anew");
    let again = opened.recheck.clone().expect("the rebuild beside the window starts again");
    assert!(!std::sync::Arc::ptr_eq(&before, &again), "not the one that ran on the kernel before");
    let features = opened.doc.features.len();
    opened.settle_recheck(true);
    assert!(!opened.rechecking());
    assert_eq!(volumes(&opened), volumes(&s), "the rebuild built anew is kept");
    assert_eq!(opened.doc.features.len(), features, "no saved body is brought back over it");
    crate::wait_for_kept_designs();
}

/// #28999: a fillet weld round a 36 mm branch tube on a 40 mm main, which builds that bead round
/// the whole saddle before #28999, opens from a file another build saved with the bead built by
/// this build, stopped where the faces open past 135°, and weld.status says so. Beads are built on
/// the world as it is (`Session::with_weld_beads`), not taken from the saved model,
/// so the tubes come out as saved (nothing is kept as saved) and the bead's stop is told. The bead
/// is display only (#29046), so it is read from `Session::weld_beads`, after the bodies.
#[test]
fn a_tube_weld_another_build_saved_is_built_here_and_told_where_it_stops() {
    let with_beads = |s: &Session| {
        let beads = s.weld_beads().iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect::<Vec<_>>();
        [volumes(s), beads].concat()
    };
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"radius": 20, "height": 120, "base": [0, 0, -60], "axis": "Z", "body_name": "Tubes"})).unwrap();
    s.execute("solid.cylinder", &json!({"radius": 18, "height": 60, "base": [0, 0, 0], "axis": "X", "operation": "join"})).unwrap();
    let state = s.model.state();
    let [tubes] = state.bodies.as_slice() else { panic!("one part: {:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>()) };
    let (name, tubes) = (tubes.name.clone(), &tubes.body);
    let branch = tubes.face_hits_by_ray([40.0, 50.0, 0.0], [0.0, -1.0, 0.0]).unwrap().into_iter().find(|h| (h.point[1] - 18.0).abs() < 1e-6).unwrap();
    let main = tubes.face_hits_by_ray([-50.0, 0.0, -30.0], [1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] + 20.0).abs() < 1e-6).unwrap();
    let weld = json!({"weld_type": "fillet", "size": {"a": 1.5}, "face": "flat", "picks": {"line": [
        {"face": branch.point, "body": name, "index": branch.face},
        {"face": main.point, "body": name, "index": main.face}
    ]}});
    let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
    let stop = |s: &mut Session| -> Option<f64> {
        let reply = s.execute("weld.status", &json!({"id": id})).unwrap();
        assert_eq!(reply["welds"][0]["status"], "built", "{reply}");
        let notes = reply["welds"][0]["notes"].as_array().cloned().unwrap_or_default();
        let note = notes.iter().find(|n| n["code"] == "stops_past_fillet_angle")?;
        assert!(note["words"]["source"].as_str().is_some_and(|w| w.contains("135")), "{reply}");
        note["values"]["degrees"].as_f64()
    };
    assert_eq!(stop(&mut s), Some(135.0), "told where it stops when made");
    let saved = s.model.saved(&s.doc).unwrap();
    let path = with_stale_model(dir.path(), "tubes.sc", &s.doc, &saved);
    let made = with_beads(&s);
    assert_eq!(made.len(), 2, "the tubes and the bead: {made:?}");

    // a script's open, as a design another build saved opens: the bead is built here and told
    let mut opened = Session::default();
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(stop(&mut opened), Some(135.0), "told where it stops on open");
    let names: Vec<&str> = opened.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names.len(), 2, "the tubes came out the same: nothing kept as saved, {names:?}");
    let reopened = with_beads(&opened);
    assert_eq!(reopened.len(), 2, "{reopened:?}");
    for ((n, v), (m, w)) in reopened.iter().zip(&made) {
        assert!(n == m && (v - w).abs() <= 1e-6 * w, "{reopened:?} opened, {made:?} made");
    }
    crate::wait_for_kept_designs();
}

/// A design saved before Hole To Object ended level with a To point 2 mm above a face (it ended
/// on the face, so the hole was 20 mm) holds that 20 mm hole in its saved model. This build makes
/// it 18 mm. Opening it keeps the saved body and says what came out differently, and Undo shows
/// the 18 mm hole.
#[test]
fn a_design_saved_with_a_hole_to_a_point_near_a_face_keeps_its_saved_hole_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let hole = |to: Value| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("solid.hole", &json!({"position": [20, 15, 20], "diameter": 4, "to": to})).unwrap();
        s
    };
    let this_build = hole(json!([20, 15, 2]));
    // The older build ended that hole on the floor: through the block.
    let older = hole(json!([20, 15, 0]));
    let block = 40.0 * 30.0 * 20.0;
    let (kept, made) = (volumes(&older)[0].1, volumes(&this_build)[0].1);
    assert!((block - kept - std::f64::consts::PI * 4.0 * 20.0).abs() < 1e-6, "the saved hole is 20 mm: {kept}");
    assert!((block - made - std::f64::consts::PI * 4.0 * 18.0).abs() < 1e-6, "this build's hole is 18 mm: {made}");

    let mut saved = this_build.model.saved(&this_build.doc).unwrap();
    saved.bodies = older.model.saved(&older.doc).unwrap().bodies;
    // A build that makes other bodies of the same features numbers its results otherwise.
    for feature in saved.records["features"].as_array_mut().unwrap() {
        if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
            for number in tag.values_mut() {
                *number = json!(number.as_u64().unwrap() + 1);
            }
        }
    }
    let path = with_stale_model(dir.path(), "hole-to-point.sc", &this_build.doc, &saved);

    // A script's open rebuilds with this build and compares with the file's model.
    let mut opened = Session::default();
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(opened.model.recomputed > 0, "the design is rebuilt here");
    let names: Vec<&str> = opened.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names.last().copied(), Some("Block Saved Model"), "the saved body is kept: {names:?}");
    assert!((volumes(&opened)[0].1 - kept).abs() < 1e-6, "open shows the saved 20 mm hole");
    opened.execute("edit.undo", &json!({})).unwrap();
    assert!((volumes(&opened)[0].1 - made).abs() < 1e-6, "Undo shows the 18 mm hole");

    // A window shows the saved model at once and says what came out differently when the rebuild ends.
    let mut window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    window.execute("doc.open", &json!({"path": path})).unwrap();
    assert!((volumes(&window)[0].1 - kept).abs() < 1e-6, "shown as saved");
    let said = window.settle_recheck(true).join(" ");
    assert!(said.contains("Block") && said.contains("Block Saved Model"), "{said}");
    assert!((volumes(&window)[0].1 - kept).abs() < 1e-6, "kept as saved");
    crate::wait_for_kept_designs();
}
