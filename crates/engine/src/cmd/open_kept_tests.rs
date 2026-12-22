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

/// A 10 x 20 x 30 `Block` (`w` long) beside a 5 mm cube `Other`, saved by a build that made `Block`
/// 40 tall: an open here keeps that one. Its path.
fn block_saved_taller(dir: &std::path::Path) -> std::path::PathBuf {
    let design = |height: u32| {
        let mut s = Session::default();
        s.execute("parameters.add", &json!({"name": "w", "expression": "10 mm"})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Block", "length": "w", "width": 20, "height": height})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Other", "length": 5, "width": 5, "height": 5, "center": [100, 0, 2.5], "operation": "new"}))
            .unwrap();
        s
    };
    let (this_build, older) = (design(30), design(40));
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
    with_stale_model(dir, "taller.sc", &this_build.doc, &saved)
}

fn volume(s: &Session, body: &str) -> f64 {
    volumes(s).into_iter().find(|(name, _)| name == body).unwrap_or_else(|| panic!("no {body}")).1
}

fn warnings(reply: &Value) -> String {
    reply["warnings"].as_array().map(|w| json!(w).to_string()).unwrap_or_default()
}

/// A body kept as it was saved ignores edits of the features before it, and an edit that it ignores
/// says so: in the command's reply, and to the window. An edit that does not change what is behind
/// it, an undo and a redo say nothing. `timeline.use_rebuilt` shows the rebuilt body with the edit,
/// in one undo step.
#[test]
fn an_edit_a_kept_body_ignores_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    let reply = s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    assert!(warnings(&reply).contains("edits of earlier features will not change it"), "{reply}");
    assert!((volume(&s, "Block") - 8000.0).abs() < 1e-6, "kept as saved, 40 tall");
    assert!(s.take_ignored_edits().is_empty(), "nothing edited yet");

    // Another body's feature: nothing behind Block changes.
    let other = s.doc.features.iter().find(|f| f.body_names == ["Other"]).unwrap().id;
    let reply = s.execute("timeline.suppress", &json!({"feature": other, "suppressed": true})).unwrap();
    assert!(!warnings(&reply).contains("Block") && s.take_ignored_edits().is_empty(), "{reply}");
    s.execute("edit.undo", &json!({})).unwrap();

    // `w` 10 → 12 mm: Block's features build 12 x 20 x 30, and the body shown stays.
    let reply = s.execute("parameters.change", &json!({"name": "w", "expression": "12 mm"})).unwrap();
    assert!((volume(&s, "Block") - 8000.0).abs() < 1e-6);
    let warned = reply["warnings"].as_array().unwrap().iter().find(|w| w["feature"] == "Block Saved Model").unwrap_or_else(|| panic!("{reply}"));
    assert!(warned["warning"].as_str().unwrap().contains("timeline.use_rebuilt"), "{reply}");
    assert_eq!(s.take_ignored_edits(), ["Block"]);
    assert!(s.take_ignored_edits().is_empty(), "said once");
    for back in ["edit.undo", "edit.redo"] {
        let reply = s.execute(back, &json!({})).unwrap();
        assert!(reply.get("warnings").is_none() && s.take_ignored_edits().is_empty(), "{back}: {reply}");
    }

    let undo = s.undo.len();
    let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
    assert_eq!(reply["bodies"], json!(["Block"]));
    assert!(reply.get("failing").is_none() && reply.get("warnings").is_none(), "{reply}");
    assert!((volume(&s, "Block") - 12.0 * 20.0 * 30.0).abs() < 1e-6, "the rebuilt body, with the edit");
    assert!((volume(&s, "Other") - 125.0).abs() < 1e-6);
    assert_eq!(s.doc.features.len(), 2);
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert!(s.execute("timeline.use_rebuilt", &json!({})).is_err(), "nothing is kept any more");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!((volume(&s, "Block") - 8000.0).abs() < 1e-6, "the saved body is back");
    crate::wait_for_kept_designs();
}

/// The same after a save and an open, with nothing to undo. What the user put on the kept body
/// (a new name, a material, a hole drilled in it) stays with the rebuilt one.
#[test]
fn a_kept_body_saved_and_opened_again_says_edits_are_ignored_and_can_be_switched() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Session::default();
    first.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    first.execute("body.rename", &json!({"body": "Block", "name": "Plate"})).unwrap();
    first.execute("material.assign", &json!({"bodies": ["Plate"], "material": "Steel"})).unwrap();
    let base = first.kept_as_saved()[0].base;
    let bottom = first.model.state().body("Plate").unwrap().measure().unwrap().bbox.min;
    first.execute("solid.hole", &json!({"position": [bottom.x + 5.0, bottom.y + 10.0, bottom.z], "diameter": 4, "through": true})).unwrap();
    let on = [bottom.x + 5.0, bottom.y + 16.0, bottom.z];
    first.execute("sketch.create", &json!({"plane": {"face": on}})).unwrap();
    let under = first.execute("sketch.finish", &json!({})).unwrap()["sketch"].as_u64().unwrap();
    let path = dir.path().join("again.sc");
    first.execute("file.save_as", &json!({"path": path})).unwrap();

    let mut s = Session::default();
    let reply = s.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(warnings(&reply).is_empty(), "this build's own model: {reply}");
    assert!(s.undo.is_empty());
    let kept = s.kept_as_saved();
    assert_eq!((kept.len(), kept[0].base, kept[0].body.as_str(), kept[0].rebuilt.as_str()), (1, base, "Plate", "Block"));
    let shown = volume(&s, "Plate");
    let reply = s.execute("parameters.change", &json!({"name": "w", "expression": "12 mm"})).unwrap();
    assert!(warnings(&reply).contains("Plate is kept as it was saved"), "{reply}");
    assert!((volume(&s, "Plate") - shown).abs() < 1e-6);

    let reply = s.execute("timeline.use_rebuilt", &json!({"bodies": ["Plate"]})).unwrap();
    assert!(reply.get("failing").is_none(), "{reply}");
    let hole = std::f64::consts::PI * 4.0 * 30.0;
    let bottom = s.model.state().body("Plate").unwrap().measure().unwrap().bbox.min;
    let plane = s.model.state().sketches.iter().find(|k| k.feature == under).map(|k| k.plane.origin.z);
    assert!(plane.is_some_and(|z| (z - bottom.z).abs() < 1e-9), "the sketch is on the rebuilt body's bottom face, under its new name: {plane:?}");
    assert!((volume(&s, "Plate") - (12.0 * 20.0 * 30.0 - hole)).abs() < 1e-3, "{:?}", volumes(&s));
    assert_eq!(s.doc.materials.get("Plate").map(String::as_str), Some("Steel"));
    assert!(s.kept_as_saved().is_empty());
    crate::wait_for_kept_designs();
}

/// An edit made in the window before the rebuild beside it ended takes the rebuilt shape, as it
/// always did: when the rebuild ends, the window says that the body came out differently, once.
#[test]
fn an_edit_before_the_rebuild_ended_says_the_shape_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = block_saved_taller(dir.path());
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    s.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(s.rechecking() && (volume(&s, "Block") - 8000.0).abs() < 1e-6, "shown as saved");
    s.execute("parameters.change", &json!({"name": "w", "expression": "12 mm"})).unwrap();
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(said.matches("Block came out differently").count(), 1, "{said}");
    assert!(said.contains("8000.000 mm³ saved, 6000.000 mm³ rebuilt") && said.contains("open the file again"), "{said}");
    assert!((volume(&s, "Block") - 7200.0).abs() < 1e-6, "the rebuilt body, with the edit");
    assert!(s.kept_as_saved().is_empty() && !s.rechecking());
    crate::wait_for_kept_designs();
}

/// An edit of the feature that made a kept body sends that body's name, as its window does (Body
/// Name shows it): the edited body stays hidden behind the kept one, never beside it, and the edit
/// says so. A new name goes to the body shown.
#[test]
fn an_edit_that_names_the_body_leaves_one_body_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/plate-chamfered-bore-0.67.0.sc")).unwrap();
    let plate = |length: f64, name: &str| {
        json!({"feature": "Box1", "command": "solid.box",
            "params": {"length": length, "width": 40, "height": 10, "corner": [-20, -20, -10], "body_name": name}})
    };
    let one = |s: &Session, name: &str| {
        let state = s.model.state();
        assert_eq!(state.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), [name], "one body");
        assert!((volume(s, name) - 15087.726).abs() < 1e-2, "as saved: {:?}", volumes(s));
    };
    // Rolled back to the feature, as a script may have it, and with the whole history built.
    for marker in [None, Some(1)] {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        if let Some(position) = marker {
            s.execute("timeline.rollback", &json!({"position": position})).unwrap();
        }
        s.execute("timeline.redefine", &plate(60.0, "Body1")).unwrap();
        s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
        one(&s, "Body1");
        assert_eq!(s.take_ignored_edits(), ["Body1"], "marker {marker:?}");

        // A new name: the body shown is called so, and the one behind it is still removed.
        if marker.is_some() {
            s.execute("timeline.rollback", &json!({"position": 1})).unwrap();
        }
        s.execute("timeline.redefine", &plate(70.0, "Plate")).unwrap();
        s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
        one(&s, "Plate");
        assert_eq!(s.take_ignored_edits(), ["Plate"], "marker {marker:?}");
        s.execute("timeline.edit", &json!({"feature": "Box1", "set": {"length": "60", "body_names": ["Slab"]}})).unwrap();
        one(&s, "Slab");

        let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert!(reply.get("failing").is_none(), "{reply}");
        assert_eq!(volumes(&s).len(), 1);
        // 20 mm more of the 40 x 10 section.
        assert!((volume(&s, "Slab") - (15079.545 + 8000.0)).abs() < 1e-2, "{:?}", volumes(&s));
    }
    // The reply of the command itself says it.
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let reply = s.execute("timeline.redefine", &plate(60.0, "Body1")).unwrap();
    assert!(warnings(&reply).contains("Body1 is kept as it was saved"), "{reply}");
    crate::wait_for_kept_designs();
}

/// An edit that cuts the hidden body in two hides both pieces: none stands in the kept body. Cut
/// back, the piece that is gone does not fail the Remove feature.
#[test]
fn a_piece_an_edit_splits_off_a_hidden_body_stays_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/plate-chamfered-bore-0.67.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let remove = s.kept_as_saved()[0].remove.unwrap();
    let removed = |s: &Session| {
        let Some(solidcraft_doc::FeatureKind::Remove { bodies, .. }) = s.doc.feature(remove).map(|f| &f.kind) else { panic!("Remove") };
        bodies.iter().map(|b| b.0.clone()).collect::<Vec<_>>()
    };
    let saved = |s: &Session| volumes(s).len() == 1 && (volume(s, "Body1") - 15087.726).abs() < 1e-2;
    assert_eq!(removed(&s), ["Body1"]);
    // The bore's radius, 5 to 21 mm: wider than the 40 mm plate, it leaves a piece on each side.
    let reply = s.execute("parameters.change", &json!({"name": "d4", "expression": "21 mm"})).unwrap();
    assert!(s.model.state_before(remove).bodies.len() > 1, "the edit splits the hidden body");
    assert!(removed(&s).len() > 1 && saved(&s), "{:?} {:?}", removed(&s), volumes(&s));
    assert!(warnings(&reply).contains("Body1 is kept as it was saved"), "{reply}");
    // One step back and forward again.
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(removed(&s) == ["Body1"] && saved(&s), "{:?} {:?}", removed(&s), volumes(&s));
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(removed(&s).len() > 1 && saved(&s), "{:?} {:?}", removed(&s), volumes(&s));
    // Whole again.
    let reply = s.execute("parameters.change", &json!({"name": "d4", "expression": "6 mm"})).unwrap();
    assert!(removed(&s) == ["Body1"] && saved(&s), "{:?} {:?}", removed(&s), volumes(&s));
    assert!(s.model.result(remove).unwrap().error.is_none() && !reply.to_string().contains("no body"), "{reply}");
    crate::wait_for_kept_designs();
}

/// What was put on the faces of a kept body follows to the rebuilt one: a sketch on its top face
/// with a boss, and that face's colour, though an edit made the face longer since. The fixture is a
/// 40 x 40 x 10 plate saved by 0.67.0 whose chamfered bore this version rebuilds differently.
#[test]
fn what_is_on_a_kept_bodys_faces_moves_to_the_rebuilt_body() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/plate-chamfered-bore-0.67.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(s.kept_as_saved().len(), 1);
    s.execute("appearance.assign", &json!({"body": "Body1", "faces": [[-15, 15, 0]], "color": "#00ff00"})).unwrap();
    s.execute("sketch.create", &json!({"plane": {"face": [-15, 15, 0]}})).unwrap();
    s.execute("sketch.circle.center", &json!({"center": [-14, 14], "radius": 3})).unwrap();
    let sketch = s.execute("sketch.finish", &json!({})).unwrap()["sketch"].clone();
    let before = volume(&s, "Body1");
    s.execute("solid.extrude", &json!({"sketch": sketch, "distance": 5, "operation": "join"})).unwrap();
    let boss = volume(&s, "Body1") - before;
    assert!((boss - std::f64::consts::PI * 9.0 * 5.0).abs() < 1e-6, "{boss}");
    s.execute("parameters.change", &json!({"name": "d1", "expression": "60 mm"})).unwrap();

    let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
    assert!(reply.get("failing").is_none(), "{reply}");
    // 20 mm more of the 40 x 10 section on the rebuilt plate, and the boss.
    assert!((volume(&s, "Body1") - (15079.545 + 20.0 * 40.0 * 10.0 + boss)).abs() < 1e-2, "{:?}", volumes(&s));
    // The boss stands where it was drawn: from z = 0 to 5.
    let top = s.model.state().body("Body1").unwrap().measure().unwrap().bbox.max;
    assert!((top.z - 5.0).abs() < 1e-6 && (top.x - 40.0).abs() < 1e-6, "{top:?}");
    let face = &s.doc.appearances.faces[0];
    let body = s.model.state().body("Body1").unwrap().clone();
    assert!(
        solidcraft_doc::naming::face_names(&body).iter().any(|n| Some(n) == face.name.as_ref()),
        "the colour names a face of the plate: {face:?}"
    );
    crate::wait_for_kept_designs();
}

/// The base feature Remove History leaves is no body kept as saved, though it is built the same way.
#[test]
fn a_base_body_from_remove_history_is_not_a_kept_one() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
    s.execute("body.remove_history", &json!({"body": "Block"})).unwrap();
    assert!(s.kept_as_saved().is_empty());
}
