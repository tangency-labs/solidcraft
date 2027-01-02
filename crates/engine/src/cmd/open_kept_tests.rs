//! Tests for the models `doc.open` keeps for designs opened here (`OpenedEvaluation`).

use cad_values::Vec3;
use serde_json::{Value, json};

use super::super::Session;

fn volumes(s: &Session) -> Vec<(String, f64)> {
    s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
}

/// The bytes of `doc` saved with `saved` as its model cache, stamped as another day's build's.
pub(super) fn with_stale_model(
    dir: &std::path::Path,
    name: &str,
    doc: &solidcraft_doc::Document,
    saved: &solidcraft_doc::SavedModel,
) -> std::path::PathBuf {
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

/// #33713: `thread-on-countersink-before-33713.sc`, written by the 0.69.0 release CLI: a 20 x 20 x
/// 12 Block "B", a Hole 5 mm across with a 10 mm 90 degree countersink at (10, 10), an M5 Thread on
/// its bore with ends chamfered 1 mm and `cone_tip`. That release left a ring ledge below the
/// countersink. CLI measurements: the file 4492.7875; each chamfered end of a Thread on a plain
/// 5 mm hole cuts 2.7157. From geometry, the Hole alone is 4498.9307, so the rebuilt body, without
/// the ledge, is 4498.9307 - 2.7157 = 4496.2150. This build's kernel result numbers are higher than
/// that release's, so the file is evaluated again whatever the salt says; the salt, for a design
/// saved by a build with the same numbers, is checked by the doc test
/// `a_thread_with_cone_tips_is_salted_and_one_without_is_not`. The window shows the file as saved,
/// says B came out differently, and Undo shows the rebuilt body (radius 2.5 at 2.55 mm depth).
#[test]
fn a_thread_on_a_countersunk_hole_saved_by_the_last_release_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thread-on-countersink-before-33713.sc");
    let mut window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    window.execute("doc.open", &json!({"path": path})).unwrap();
    let saved = volumes(&window)[0].1;
    assert!((saved - 4492.7875).abs() < 1e-3, "shown as saved, with the ledge: {saved}");
    let said = window.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((volumes(&window)[0].1 - saved).abs() < 1e-6, "kept as saved");
    window.execute("edit.undo", &json!({})).unwrap();
    let rebuilt = volumes(&window)[0].1;
    assert!((rebuilt - 4496.2150).abs() < 1e-3, "Undo shows the rebuilt body, without the ledge: {rebuilt}");
    let top = cad_values::Vec3::new(10.0, 10.0, 12.0);
    let down = cad_values::Vec3::new(0.0, 0.0, -1.0);
    for r in crate::thread_tests::end_radii(&window, top, down, 2.55, true, 9.0) {
        assert!((r - 2.5).abs() < 4e-3, "the rebuilt body has no ledge: radius {r} at 2.55 mm depth");
    }
    crate::wait_for_kept_designs();
}

/// #6307: `double-mirror-hole-before-6307.sc`, written by the 0.69.0 release CLI (a 60 x 60 x 20
/// Block, a Ø4 x 6 Hole at (10, 10), the Hole mirrored across YZ, then the Hole and that Mirror
/// mirrored across YZ again). That release drilled each copy from the floor of the other's bore:
/// two 12 mm holes, 72000 - 96 pi (CLI measurement). This build makes them 6 mm, 72000 - 48 pi
/// (geometry). This build's kernel result numbers are higher than that release's, so the file is
/// evaluated again whatever the salt says; the salt, for a design saved by a build with the same
/// numbers, is checked by the doc test
/// `a_mirror_or_pattern_that_replays_a_hole_is_salted_and_one_of_a_box_cut_is_not`. The window shows
/// the file as saved, says Block came out differently, and Undo shows the rebuilt one.
#[test]
fn a_design_saved_with_the_double_mirror_of_a_hole_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/double-mirror-hole-before-6307.sc");
    let pi = std::f64::consts::PI;
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    let saved = volumes(&opened)[0].1;
    assert!((saved - (72000.0 - 96.0 * pi)).abs() < 1e-6, "shown as saved at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((volumes(&opened)[0].1 - saved).abs() < 1e-6, "kept as saved");
    opened.execute("edit.undo", &json!({})).unwrap();
    let rebuilt = volumes(&opened)[0].1;
    assert!((rebuilt - (72000.0 - 48.0 * pi)).abs() < 1e-6, "Undo shows the 6 mm holes: {rebuilt}");
    crate::wait_for_kept_designs();
}

/// #38544: `midsurface-drafted-round-hole-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli
/// run --save`): a 100 x 6 x 80 wall drafted 1.5 degrees on both sides with a hole of radius 10
/// through it, and its Midsurface `Mid`. 0.70.0 made the sheet's hole of many short straight edges
/// inside the circle, so it left the sheet a little too large. It opens as saved, says that Mid came
/// out differently, and Undo shows this build's sheet: 100 x 80 less a true circle of radius 10,
/// with the wall's four sides and the hole's two halves for edges.
#[test]
fn a_drafted_midsurface_0_70_0_saved_with_a_straight_edged_hole_is_kept_and_told() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-drafted-round-hole-0.70.0.sc");
    let sheet = |s: &Session| {
        let state = s.model.state();
        let body = &state.body("Mid").unwrap().body;
        (solidcraft_kernel::measure(body).unwrap().area, body.edge_count())
    };
    let circle = 8000.0 - 100.0 * std::f64::consts::PI;
    let mut window = windowed();
    window.execute("doc.open", &json!({"path": path})).unwrap();
    let saved = sheet(&window);
    assert!(saved.0 > circle + 0.1 && saved.0 < circle + 1.0 && saved.1 > 50, "shown as saved, with straight edges: {saved:?}");
    let said = window.settle_recheck(true).join(" ");
    assert!(said.contains("Mid, the midsurface of Midsurface1, came out differently"), "{said}");
    assert_eq!(sheet(&window).1, saved.1, "kept as saved");
    window.execute("edit.undo", &json!({})).unwrap();
    let rebuilt = sheet(&window);
    assert!((rebuilt.0 - circle).abs() < 1e-3 && rebuilt.1 == 6, "Undo shows the true circle: {rebuilt:?}");
    crate::wait_for_kept_designs();
}

/// `midsurface-drafted-window-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run --save`):
/// a 100 x 6 x 80 wall drafted 3 degrees on one side with a 20 x 20 window straight through it, and
/// its Midsurface `Mid`. 0.76.0 cut out only what both faces show open, about 2 mm² less than the
/// window. It opens as saved, says that Mid came out differently, and Undo shows this build's sheet:
/// the plane halfway leans 1.5 degrees, and the wall and the window run straight through it, so it is
/// `(100 x 80 - 20 x 20) / cos 1.5` with the wall's four sides and the window's for edges.
#[test]
fn a_drafted_midsurface_0_76_0_saved_with_a_window_too_small_is_kept_and_told() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-drafted-window-0.76.0.sc");
    let sheet = |s: &Session| {
        let state = s.model.state();
        let body = &state.body("Mid").unwrap().body;
        (solidcraft_kernel::measure(body).unwrap().area, body.edge_count())
    };
    // 7600 / cos(1.5 degrees)
    let want = 7_602.605_223;
    let mut window = windowed();
    window.execute("doc.open", &json!({"path": path})).unwrap();
    let saved = sheet(&window);
    assert!((saved.0 - 7_604.648_768).abs() < 1e-3 && saved.1 == 8, "shown as saved: {saved:?}");
    let said = window.settle_recheck(true).join(" ");
    assert!(said.contains("Mid, the midsurface of Midsurface1, came out differently"), "{said}");
    assert!((sheet(&window).0 - saved.0).abs() < 1e-9, "kept as saved");
    window.execute("edit.undo", &json!({})).unwrap();
    let rebuilt = sheet(&window);
    assert!((rebuilt.0 - want).abs() < 1e-3 && rebuilt.1 == 8, "Undo shows the whole window: {rebuilt:?}");
    crate::wait_for_kept_designs();
}

/// `midsurface-drafted-extruded-taper-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run
/// --save`): a 100 x 6 x 80 wall drafted 3 degrees on one side, a square window cut through it by
/// an extrude whose taper widens it by 0.2 mm a side for each mm (16 mm wide 2 mm before the flat
/// side, 20 mm wide 8 mm past there), and its Midsurface `Mid`. 0.76.0 cut out only what both faces
/// show open and called the rest filled over. It opens as saved, says that Mid came out
/// differently, and Undo shows this build's sheet with the whole window and nothing filled over.
///
/// The halfway plane is `y = (6 / tan 3 - z) t` with `t = tan 1.5`, `y` measured from the flat side,
/// and the window there is the square `|x - 50|, |z - 40| <= 8 + 0.2 (y + 2)`.
/// With `c = 8.4 + 1.2 t / tan 3` its half width at height `z` is `h(z) = c - 0.2 t z`, so it runs from
/// `z0 = (40 - c) / (1 - 0.2 t)` to `z1 = (40 + c) / (1 + 0.2 t)`, and the sheet's area is
/// `(100 x 80 - (z1 - z0) (h(z0) + h(z1))) / cos 1.5`.
#[test]
fn a_drafted_midsurface_0_76_0_saved_with_an_extruded_taper_too_small_is_kept_and_told() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-drafted-extruded-taper-0.76.0.sc");
    let sheet = |s: &Session| {
        let state = s.model.state();
        let body = &state.body("Mid").unwrap().body;
        (solidcraft_kernel::measure(body).unwrap().area, body.edge_count())
    };
    let filled = |s: &Session| s.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("filled over"));
    // The formula above.
    let want = 7_693.555_918;
    let mut window = windowed();
    window.execute("doc.open", &json!({"path": path})).unwrap();
    let saved = sheet(&window);
    assert!((saved.0 - 7_720.599_057).abs() < 1e-3 && saved.1 == 8, "shown as saved: {saved:?}");
    let said = window.settle_recheck(true).join(" ");
    assert!(said.contains("Mid, the midsurface of Midsurface1, came out differently"), "{said}");
    assert!((sheet(&window).0 - saved.0).abs() < 1e-9, "kept as saved");
    window.execute("edit.undo", &json!({})).unwrap();
    let rebuilt = sheet(&window);
    assert!((rebuilt.0 - want).abs() < 1e-3 && rebuilt.1 == 8, "Undo shows the whole window: {rebuilt:?}");
    assert!(!filled(&window), "nothing of the window is left to fill: {:?}", window.model.results.iter().map(|r| &r.warning).collect::<Vec<_>>());
    crate::wait_for_kept_designs();
}

/// A 10 x 20 x 30 `Block` (`w` long) beside a 5 mm cube `Other`, saved by a build that made `Block`
/// 40 tall: an open here keeps that one. Its path.
fn block_saved_taller(dir: &std::path::Path) -> std::path::PathBuf {
    block_saved_taller_with(dir, |_| ())
}

/// [`block_saved_taller`], the records of its saved features changed by `edit`.
fn block_saved_taller_with(dir: &std::path::Path, edit: impl Fn(&mut Vec<Value>)) -> std::path::PathBuf {
    let design = |height: u32| {
        let mut s = Session::default();
        s.execute("parameters.add", &json!({"name": "w", "expression": "10 mm"})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Block", "length": "w", "width": 20, "height": height})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Other", "length": 5, "width": 5, "height": 5, "center": [100, 0, 2.5], "operation": "new"}))
            .unwrap();
        s
    };
    saved_with_bodies_of(dir, &design(30), &design(40), edit)
}

/// The design of `this_build` in a file another build saved with the bodies of `older`, the records
/// of its saved features changed by `edit`.
fn saved_with_bodies_of(dir: &std::path::Path, this_build: &Session, older: &Session, edit: impl Fn(&mut Vec<Value>)) -> std::path::PathBuf {
    let mut saved = this_build.model.saved(&this_build.doc).unwrap();
    saved.bodies = older.model.saved(&older.doc).unwrap().bodies;
    number_results_otherwise(&mut saved);
    edit(saved.records["features"].as_array_mut().unwrap());
    with_stale_model(dir, "taller.sc", &this_build.doc, &saved)
}

/// A build that makes other bodies of the same features numbers its results otherwise.
fn number_results_otherwise(saved: &mut solidcraft_doc::SavedModel) {
    for feature in saved.records["features"].as_array_mut().unwrap() {
        if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
            for number in tag.values_mut() {
                *number = json!(number.as_u64().unwrap() + 1);
            }
        }
    }
}

/// A body the rebuild makes in two pieces is told with both: the piece that has its name alone would
/// read as if half of the part were gone.
#[test]
fn a_body_rebuilt_in_two_pieces_is_told_with_both() {
    // A block of 10 x 20 x 30 with a slot of 2 mm along it, 20 mm deep or through.
    let design = |depth: u32| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30, "corner": [0, 0, 0]})).unwrap();
        s.execute(
            "solid.box",
            &json!({"length": 10, "width": 2, "height": depth, "corner": [0, 9, 30 - depth], "operation": "cut", "targets": ["Block"]}),
        )
        .unwrap();
        s
    };
    let (whole, halves) = (design(20), design(30));
    assert_eq!((whole.model.state().bodies.len(), halves.model.state().bodies.len()), (1, 2));
    // The U has 8 sides and 2 ends, so 24 edges and 16 corners, as many as two boxes with 12 faces.
    // 10 x 20 x 30 - 10 x 2 x 20 = 5600, and 2 x 10 x 9 x 30 = 5400.
    let said = "Block came out differently when this version of SolidCraft rebuilt the design \
                (1 body saved, 2 rebuilt, 10 faces saved, 12 rebuilt; volume 5600.000 mm³ saved, 5400.000 mm³ rebuilt)";
    let saved = saved_by_another_build(&halves, &whole);
    let dir = tempfile::tempdir().unwrap();
    let path = with_stale_model(dir.path(), "slot.sc", &halves.doc, &saved);
    let mut s = Session::default();
    let reply = s.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(warnings(&reply).contains(&format!("{said}. The body as it was saved is kept")), "{reply}");
    assert!((volume(&s, "Block") - 5600.0).abs() < 1e-6, "{:?}", volumes(&s));
    // The command line's `--in`, which goes on with the rebuild, tells the same.
    let lines = halves.rebuilt_differently(&saved);
    assert!(lines.contains(&format!("{said}: the rebuilt body is used")), "{lines:?}");
}

/// A new body of a step that made several is no piece of one of them: two pins of 10 x 10 x 30 that
/// come out 20 high, with a third beside them, are each told with their own volumes.
#[test]
fn a_new_body_beside_two_of_one_step_is_no_piece_of_the_first() {
    let design = |pins: u32, height: u32| {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
        for x in (0..pins).map(|i| 50 * i) {
            s.execute("sketch.rectangle.two_point", &json!({"p0": [x, 0], "p1": [x + 10, 10]})).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": height, "operation": "new", "body_name": "Pin"})).unwrap();
        s
    };
    let (two, three) = (design(2, 30), design(3, 20));
    let names: Vec<String> = two.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let state = three.model.state();
    assert_eq!((names.len(), state.bodies.len()), (2, 3));
    assert!(state.bodies.iter().all(|b| b.feature == state.bodies[0].feature) && names.iter().all(|name| state.body(name).is_some()));
    let lines = three.rebuilt_differently(&saved_by_another_build(&three, &two));
    for name in &names {
        let line = lines.iter().find(|line| line.starts_with(&format!("{name} came out differently"))).unwrap_or_else(|| panic!("{name}: {lines:?}"));
        assert!(line.contains("volume 3000.000 mm³ saved, 2000.000 mm³ rebuilt") && !line.contains("1 body saved"), "{line}");
    }
}

/// The model another build saved for the design of `this_build`, where it made what `older` has:
/// as many steps, with the results of `older`.
fn saved_by_another_build(this_build: &Session, older: &Session) -> solidcraft_doc::SavedModel {
    let mut saved = older.model.saved(&older.doc).unwrap();
    let own = this_build.model.saved(&this_build.doc).unwrap();
    let own = own.records["features"].as_array().unwrap();
    for (feature, own) in saved.records["features"].as_array_mut().unwrap().iter_mut().zip(own) {
        feature["fingerprint"] = own["fingerprint"].clone();
    }
    number_results_otherwise(&mut saved);
    saved
}

fn volume(s: &Session, body: &str) -> f64 {
    volumes(s).into_iter().find(|(name, _)| name == body).unwrap_or_else(|| panic!("no {body}")).1
}

/// Check the open's Remove, and the same definition added as a user's feature, before and after
/// saving and opening. The caller has made at least one of its listed bodies disappear.
pub(super) fn check_missing_remove_after_reopen(s: &mut Session, remove: u64, body: &str, want: f64, dir: &std::path::Path) {
    let solidcraft_doc::FeatureKind::Remove { bodies, .. } = &s.doc.feature(remove).unwrap().kind else { panic!("Remove") };
    let before = s.model.state_before(remove);
    let missing = bodies.iter().find(|b| before.body(&b.0).is_none()).unwrap().clone();
    let check = |s: &Session, id, by_open| {
        let result = s.model.result(id).unwrap();
        assert_eq!(result.error.is_none(), by_open, "{}: {:?}", result.name, result.error);
        if by_open {
            assert!(s.doc.feature(id).unwrap().added_by_open.is_some());
            assert!(result.warning.is_none(), "{:?}", result.warning);
        } else {
            assert!(result.error.as_ref().unwrap().contains(&format!("body `{missing}`")), "{:?}", result.error);
        }
        assert_eq!(volumes(s).len(), 1, "{:?}", volumes(s));
        assert!((volume(s, body) - want).abs() < 1e-6, "{:?}", volumes(s));
    };
    check(s, remove, true);
    let path = dir.join("automatic.sc");
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    let mut again = Session::default();
    again.execute("doc.open", &json!({"path": path})).unwrap();
    check(&again, remove, true);

    // Replace the automatic feature in the same place with a new ordinary Remove. It must
    // report the missing body, including when read back from a saved design.
    let mut doc = (*s.doc).clone();
    let at = doc.feature_index(remove).unwrap();
    let kind = doc.features.remove(at).kind;
    doc.marker = Some(at);
    let own = doc.add_feature(kind, Some("User Remove")).unwrap();
    doc.marker = None;
    assert!(doc.feature(own).unwrap().added_by_open.is_none());
    let mut user = Session::opened(doc, None);
    check(&user, own, false);
    let path = dir.join("user.sc");
    user.execute("file.save_as", &json!({"path": path})).unwrap();
    let mut again = Session::default();
    again.execute("doc.open", &json!({"path": path})).unwrap();
    check(&again, own, false);
}

fn warnings(reply: &Value) -> String {
    reply["warnings"].as_array().map(|w| json!(w).to_string()).unwrap_or_default()
}

/// `timeline.use_rebuilt` moves the sketches on a kept sheet to the rebuilt one: the sketch on the
/// flange saves its bend's place, and the one on the plate saves none, which 0.71.0 can't read.
#[test]
fn use_rebuilt_leaves_a_plate_sketch_as_0_71_0_reads_it() {
    let design = |height: u32| {
        let mut s = Session::default();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "P"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
            ("sketch.finish", json!({})),
            ("sheet.flange", json!({"sketch": "P", "body_name": "U"})),
            ("sheet.flange", json!({"edges": [[100, 30, 0]], "height": height})),
            ("sketch.create", json!({"plane": {"face": [100, 30, -10]}, "name": "K"})),
            ("sketch.finish", json!({})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
        }
        s
    };
    let held = |s: &Session, name: &str| {
        let Some(solidcraft_doc::FeatureKind::Sketch { plane, .. }) = s.doc.find_feature(name).map(|f| &f.kind) else { panic!("no sketch {name}") };
        solidcraft_doc::face_anchor::plane_face_anchor(plane).unwrap().held.is_some()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = saved_with_bodies_of(dir.path(), &design(20), &design(25), |_| ());
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let kept = volume(&s, "U");
    s.execute("sketch.create", &json!({"plane": {"face": [50, 30, 0]}, "name": "Q"})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    assert!(!held(&s, "Q"));
    s.execute("timeline.use_rebuilt", &json!({})).unwrap();
    assert!(volume(&s, "U") < kept - 100.0, "the 20 mm flange, not the saved one of 25 mm");
    assert!(held(&s, "K") && !held(&s, "Q"));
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

/// The same after a save and an open, with nothing to undo: the open says the body is still kept
/// (#44924). What the user put on the kept body (a new name, a material, a hole drilled in it) stays
/// with the rebuilt one.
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
    let said = warnings(&reply);
    assert!(!said.contains("came out differently") && said.contains("Plate is shown as it was saved"), "this build's own model: {reply}");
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

/// `s` saved as `file` in `dir` and opened again, and what that open says.
fn saved_and_opened(s: &mut Session, dir: &std::path::Path, file: &str) -> (Session, String) {
    let path = dir.join(file);
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    let mut again = Session::default();
    let said = warnings(&again.execute("doc.open", &json!({"path": path})).unwrap());
    (again, said)
}

/// A kept body a later step removes is not shown: opened again, the design says nothing of it.
#[test]
fn the_open_says_nothing_of_a_kept_body_a_later_step_removes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    s.execute("solid.remove", &json!({"bodies": ["Block"]})).unwrap();
    let (again, said) = saved_and_opened(&mut s, dir.path(), "removed.sc");
    assert_eq!(again.kept_as_saved().len(), 1, "still kept before the Remove");
    assert!(volumes(&again).iter().all(|(name, _)| name != "Block") && !said.contains("shown as it was saved"), "{said}");
    crate::wait_for_kept_designs();
}

/// With the box that makes it suppressed, the features before a kept body build no rebuilt one: the
/// body shown is the saved one, 10 x 20 x 40, and the open offers no rebuilt body. Use Rebuilt Body
/// shows none either.
#[test]
fn the_open_offers_no_rebuilt_body_where_the_steps_before_build_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    let block = s.doc.features.iter().find(|f| f.name == "Box1").unwrap().id;
    s.execute("timeline.suppress", &json!({"feature": block, "suppressed": true})).unwrap();
    let (mut again, said) = saved_and_opened(&mut s, dir.path(), "unbuilt.sc");
    assert!((volume(&again, "Block") - 8000.0).abs() < 1e-6 && !said.contains("Use Rebuilt Body"), "{said}");
    let used = again.execute("timeline.use_rebuilt", &json!({}));
    assert!(used.as_ref().ok().is_none_or(|reply| reply["bodies"] == json!([])), "{used:?}");
    crate::wait_for_kept_designs();
}

/// A body kept twice (as in `a_body_kept_twice_switches_with_what_is_on_it`), saved with the history
/// rolled back to the first saved body: that one is shown, 10 x 20 x 40, and the open says so, naming
/// its own base feature. The second pair is behind the marker and hides nothing.
#[test]
fn the_open_says_a_body_kept_twice_and_rolled_back_is_shown_as_first_saved() {
    let dir = tempfile::tempdir().unwrap();
    let design = |r: u32| {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
        let min = s.model.state().body("Block").unwrap().measure().unwrap().bbox.min;
        s.execute("solid.hole", &json!({"position": [min.x + 5.0, min.y + 5.0, min.z], "diameter": r, "through": true})).unwrap();
        s
    };
    let (this_build, older) = (design(2), design(4));
    let mut saved = this_build.model.saved(&this_build.doc).unwrap();
    saved.bodies = older.model.saved(&older.doc).unwrap().bodies;
    for feature in saved.records["features"].as_array_mut().unwrap() {
        if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
            for number in tag.values_mut() {
                *number = json!(number.as_u64().unwrap() + 1);
            }
        }
    }
    let path = with_stale_model(dir.path(), "twice.sc", &this_build.doc, &saved);
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let kept = s.kept_as_saved();
    assert_eq!(kept.len(), 2, "{kept:?}");
    s.execute("timeline.roll_to", &json!({"feature": kept[0].base})).unwrap();
    let first = s.doc.feature(kept[0].base).unwrap().name.clone();
    let (again, said) = saved_and_opened(&mut s, dir.path(), "rolled.sc");
    assert!((volume(&again, "Block") - 8000.0).abs() < 1e-6, "{:?}", volumes(&again));
    assert!(said.contains(&format!("Block is shown as it was saved. The body as it was saved is kept, as the base feature {first},")), "{said}");
    crate::wait_for_kept_designs();
}

fn windowed() -> Session {
    Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() }
}

/// An edit made in the window before the rebuild beside it ended stays in the model (#37013): the
/// body it changed is shown edited, which is said once, with how to see it as it was saved. A hole
/// added alone changes no feature behind the saved body: that body is kept with the hole in it, and
/// the rebuilt one is there to use. The edited design is 12 mm long and 20 x 30, and the saved body
/// 10 x 20 x 40.
#[test]
fn an_edit_before_the_rebuild_ended_stays_and_a_hole_alone_keeps_the_saved_body() {
    let dir = tempfile::tempdir().unwrap();
    let path = block_saved_taller(dir.path());
    let hole = std::f64::consts::PI * 4.0;
    // An edit of an earlier feature alone, a hole added alone, and both; a second edit while the
    // edited design is rebuilt.
    for (edits, drilled) in [(1, false), (0, true), (1, true), (2, true)] {
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(s.rechecking() && (volume(&s, "Block") - 8000.0).abs() < 1e-6, "shown as saved");
        if edits > 0 {
            s.execute("parameters.change", &json!({"name": "w", "expression": "11 mm"})).unwrap();
        }
        if drilled {
            let bottom = s.model.state().body("Block").unwrap().measure().unwrap().bbox.min;
            s.execute("solid.hole", &json!({"position": [bottom.x + 5.0, bottom.y + 10.0, bottom.z], "diameter": 4, "through": true})).unwrap();
        }
        if edits > 1 {
            s.begin_recheck();
        }
        if edits > 0 {
            s.execute("parameters.change", &json!({"name": "w", "expression": "12 mm"})).unwrap();
        }
        let said = s.settle_recheck(true).join(" ");
        assert_eq!(said.matches("Block came out differently").count(), 1, "{said}");
        assert!(said.contains("8000.000 mm³ saved, 6000.000 mm³ rebuilt") && !said.contains("fails"), "{said}");
        assert!((volume(&s, "Other") - 125.0).abs() < 1e-6 && !s.rechecking());
        let cut = |depth: f64| if drilled { hole * depth } else { 0.0 };
        if edits > 0 {
            assert!(said.contains("Block is shown as rebuilt") && said.contains("open the file again"), "{said}");
            assert!(s.kept_as_saved().is_empty());
            assert!((volume(&s, "Block") - (7200.0 - cut(30.0))).abs() < 1e-3, "edited: {edits} {drilled} {:?}", volumes(&s));
            continue;
        }
        assert!(said.contains("The body as it was saved is kept"), "{said}");
        assert!((volume(&s, "Block") - (8000.0 - cut(40.0))).abs() < 1e-3, "as saved: {:?}", volumes(&s));
        assert_eq!(s.kept_as_saved().len(), 1);
        let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert!(reply.get("failing").is_none(), "{reply}");
        assert!((volume(&s, "Block") - (6000.0 - cut(30.0))).abs() < 1e-3, "rebuilt: {:?}", volumes(&s));
    }
    crate::wait_for_kept_designs();
}

/// A new name given before the rebuild ended goes to the saved body too.
#[test]
fn a_body_renamed_before_the_rebuild_ended_is_kept_under_its_new_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = windowed();
    s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    s.execute("body.rename", &json!({"body": "Block", "name": "Plate"})).unwrap();
    s.settle_recheck(true);
    assert_eq!(volumes(&s).len(), 2, "{:?}", volumes(&s));
    assert!((volume(&s, "Plate") - 8000.0).abs() < 1e-6);
    s.execute("timeline.use_rebuilt", &json!({})).unwrap();
    assert!((volume(&s, "Plate") - 6000.0).abs() < 1e-6 && volumes(&s).len() == 2);
    crate::wait_for_kept_designs();
}

/// The designs whose saved model had bodies this version builds as part of another one: switching
/// to the rebuilt bodies shows what Undo of the open shows, with none of the saved ones left in
/// them. Naming one body takes along the saved ones that lie in it.
#[test]
fn saved_bodies_the_design_no_longer_builds_go_with_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let files: [(&str, &[u8]); 2] = [
        ("wheel.sc", include_bytes!("../tests/fixtures/spoke-pattern-split-wheel-0.69.0.sc")),
        ("text.sc", include_bytes!("../tests/fixtures/sketch-text-parameter-line-break-0.63.0.sc")),
    ];
    for (name, bytes) in files {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let kept = s.kept_as_saved();
        let unbuilt = kept.iter().filter(|k| k.remove.is_none()).count();
        assert!(unbuilt > 0 && unbuilt < kept.len(), "{name}: {kept:?}");
        s.execute("edit.undo", &json!({})).unwrap();
        let rebuilt = volumes(&s);
        s.execute("edit.redo", &json!({})).unwrap();
        let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert_eq!(volumes(&s), rebuilt, "{name}: {reply}");
        assert_eq!(reply["no_longer_built"].as_array().unwrap().len(), unbuilt, "{reply}");
        assert!(reply.get("still_saved").is_none(), "{reply}");
        // One body by name.
        s.execute("edit.undo", &json!({})).unwrap();
        let one = kept.iter().find(|k| k.remove.is_some()).unwrap();
        let reply = s.execute("timeline.use_rebuilt", &json!({"bodies": [one.body]})).unwrap();
        let count = |v: &Value| v.as_array().map_or(0, Vec::len);
        assert_eq!(1 + count(&reply["no_longer_built"]) + count(&reply["still_saved"]), kept.len(), "every kept body is accounted for: {reply}");
        if name == "wheel.sc" {
            assert_eq!(volumes(&s), rebuilt, "the spokes lie in the wheel: {reply}");
        }
    }
    crate::wait_for_kept_designs();
}

/// A design that keeps only a body it no longer builds says so, and there is nothing to switch to.
/// An edit that makes it build that body again hides the new one behind the saved one, and says so.
#[test]
fn a_saved_body_an_edit_builds_again_stays_one_body() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("parameters.add", &json!({"name": "w", "expression": "10 mm"})).unwrap();
    s.execute("solid.box", &json!({"body_name": "Block", "length": "w", "width": 20, "height": 30})).unwrap();
    let saved = s.model.saved(&s.doc).unwrap();
    let id = s.doc.features[0].id;
    s.execute("timeline.suppress", &json!({"feature": id, "suppressed": true})).unwrap();
    let path = with_stale_model(dir.path(), "unbuilt.sc", &s.doc, &saved);
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(s.kept_as_saved().iter().map(|k| k.remove).collect::<Vec<_>>(), [None], "{:?}", volumes(&s));
    let refused = s.execute("timeline.use_rebuilt", &json!({})).unwrap_err().to_string();
    assert!(refused.contains("no longer builds `Block`"), "{refused}");

    let reply = s.execute("timeline.suppress", &json!({"feature": id, "suppressed": false})).unwrap();
    assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
    assert!(warnings(&reply).contains("Block is kept as it was saved"), "{reply}");
    s.execute("parameters.change", &json!({"name": "w", "expression": "12 mm"})).unwrap();
    assert!((volume(&s, "Block") - 6000.0).abs() < 1e-6);
    s.execute("timeline.use_rebuilt", &json!({})).unwrap();
    assert!((volume(&s, "Block") - 7200.0).abs() < 1e-6 && volumes(&s).len() == 1, "{:?}", volumes(&s));
    crate::wait_for_kept_designs();
}

/// The 0.67.0 plate, opened: 40 x 40 x 10, its top at z = 0.
fn plate_067(dir: &std::path::Path) -> Session {
    let path = dir.join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/plate-chamfered-bore-0.67.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(s.kept_as_saved().len(), 1);
    s
}

/// Work put on the kept body, an edit, then the switch gives what the switch, then the edit gives:
/// the edit moves the plate's top off the saved face, and the round on its rim still follows. The
/// same after a save and an open, where the edit is the first thing seen, and with the history
/// rolled back over the round.
#[test]
fn an_edit_before_the_switch_loses_no_later_work() {
    let dir = tempfile::tempdir().unwrap();
    let round = json!({"edges": [[-20, 0, 0]], "radius": 1});
    let thicker = json!({"name": "d3", "expression": "14 mm"});
    let mut s = plate_067(dir.path());
    s.execute("solid.fillet", &round).unwrap();
    let again = dir.path().join("again.sc");
    s.execute("file.save_as", &json!({"path": again})).unwrap();
    s.execute("timeline.use_rebuilt", &json!({})).unwrap();
    s.execute("parameters.change", &thicker).unwrap();
    let expected = volume(&s, "Body1");
    for (opened, rolled) in [(false, false), (true, false), (true, true)] {
        let mut s = if opened {
            let mut s = Session::default();
            s.execute("doc.open", &json!({"path": again})).unwrap();
            s
        } else {
            let mut s = plate_067(dir.path());
            s.execute("solid.fillet", &round).unwrap();
            s
        };
        s.execute("parameters.change", &thicker).unwrap();
        if rolled {
            let remove = s.kept_as_saved()[0].remove.unwrap();
            let at = s.doc.feature_index(remove).unwrap() + 1;
            s.execute("timeline.rollback", &json!({"position": at})).unwrap();
        }
        let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert!(reply.get("failing").is_none(), "{reply}");
        s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
        assert!((volume(&s, "Body1") - expected).abs() < 1e-3, "opened {opened}, rolled back {rolled}: {:?}, {expected} expected", volumes(&s));
    }
    crate::wait_for_kept_designs();
}

/// A sketch on the kept body's top face moves with the boss on it when a slot across the whole top
/// splits that face, whichever of the two came first.
#[test]
fn a_sketch_on_a_face_a_later_cut_splits_moves_to_the_rebuilt_body() {
    let dir = tempfile::tempdir().unwrap();
    for sketch_first in [true, false] {
        let mut s = plate_067(dir.path());
        let slot = |s: &mut Session| {
            s.execute("solid.box", &json!({"corner": [-12, -25, -2], "length": 3, "width": 50, "height": 5, "operation": "cut"})).unwrap();
        };
        let boss = |s: &mut Session| {
            s.execute("sketch.create", &json!({"plane": {"face": [-15, 15, 0]}})).unwrap();
            s.execute("sketch.circle.center", &json!({"center": [-15, 15], "radius": 2})).unwrap();
            let sketch = s.execute("sketch.finish", &json!({})).unwrap()["sketch"].clone();
            s.execute("solid.extrude", &json!({"sketch": sketch, "distance": 5, "operation": "join"})).unwrap();
        };
        if sketch_first {
            boss(&mut s);
            slot(&mut s);
        } else {
            slot(&mut s);
            boss(&mut s);
        }
        let shown = volume(&s, "Body1");
        let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert!(reply.get("failing").is_none(), "sketch first {sketch_first}: {reply}");
        // The saved plate and the rebuilt one differ by their bore alone.
        assert!((shown - volume(&s, "Body1") - (15087.726 - 15079.545)).abs() < 1e-2, "sketch first {sketch_first}: {shown} {:?}", volumes(&s));
    }
    crate::wait_for_kept_designs();
}

/// Sketches on the kept plate's faces, then an edit that moves the face, then the switch: the boss or
/// the pocket stands where the same work on the rebuilt plate puts it, box and volume. The saved and
/// the rebuilt face count from different corners. After a save and an open too, whether the edit
/// comes after them or before: a save after an edit notes where the face was. In a file without that
/// note, the rebuilt face is no longer where the sketch was drawn, so the boss fails and is listed,
/// never put elsewhere.
#[test]
fn a_sketch_on_a_face_an_edit_moved_stays_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let work = |s: &mut Session, face: [f64; 3], distance: f64| {
        s.execute("sketch.create", &json!({"plane": {"face": face}})).unwrap();
        let center = if face[2] == 0.0 { [-15, 15] } else { [5, -5] };
        s.execute("sketch.circle.center", &json!({"center": center, "radius": 2})).unwrap();
        let sketch = s.execute("sketch.finish", &json!({})).unwrap()["sketch"].clone();
        let operation = if distance > 0.0 { "join" } else { "cut" };
        s.execute("solid.extrude", &json!({"sketch": sketch, "distance": distance, "operation": operation})).unwrap();
    };
    let slot = |s: &mut Session| {
        s.execute("solid.box", &json!({"corner": [-12, -25, -2], "length": 3, "width": 50, "height": 20, "operation": "cut"})).unwrap();
    };
    let edit = |s: &mut Session, (name, value): (&str, &str)| s.execute("parameters.change", &json!({"name": name, "expression": value})).unwrap();
    let measured = |s: &Session| {
        let state = s.model.state();
        let m = state.body("Body1").unwrap().measure().unwrap();
        [m.volume, m.bbox.min.x, m.bbox.min.y, m.bbox.min.z, m.bbox.max.x, m.bbox.max.y, m.bbox.max.z]
    };
    let same = |a: [f64; 7], b: [f64; 7]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
    let (top, side) = ([-15.0, 15.0, 0.0], [-20.0, 5.0, -5.0]);
    for (face, distance, change, slotted) in [
        (top, 5.0, ("d3", "14 mm"), false),
        (top, 5.0, ("d3", "7 mm"), false),
        (top, -3.0, ("d3", "14 mm"), false),
        (top, -3.0, ("d3", "7 mm"), false),
        (top, 5.0, ("d3", "14 mm"), true),
        (side, 5.0, ("d1", "60 mm"), false),
    ] {
        let mut s = plate_067(dir.path());
        s.execute("edit.undo", &json!({})).unwrap();
        if slotted {
            slot(&mut s);
        }
        work(&mut s, face, distance);
        edit(&mut s, change);
        let expected = measured(&s);
        for reopened in [false, true] {
            let mut s = plate_067(dir.path());
            if slotted {
                slot(&mut s);
            }
            work(&mut s, face, distance);
            if reopened {
                let path = dir.path().join("worked.sc");
                s.execute("file.save_as", &json!({"path": path})).unwrap();
                s = Session::default();
                s.execute("doc.open", &json!({"path": path})).unwrap();
            }
            edit(&mut s, change);
            let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
            assert!(reply.get("failing").is_none(), "{reply}");
            let now = measured(&s);
            assert!(same(now, expected), "{face:?} {distance} {change:?} slot {slotted} reopened {reopened}: {now:?}, {expected:?} expected");
        }
    }
    let mut rebuilt = plate_067(dir.path());
    rebuilt.execute("edit.undo", &json!({})).unwrap();
    work(&mut rebuilt, top, 5.0);
    edit(&mut rebuilt, ("d3", "14 mm"));
    let expected = measured(&rebuilt);
    let mut s = plate_067(dir.path());
    work(&mut s, top, 5.0);
    edit(&mut s, ("d3", "14 mm"));
    let path = dir.path().join("edited.sc");
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    for noted in [true, false] {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(!s.doc.kept_faces.is_empty());
        if !noted {
            // As an earlier version saved it.
            std::sync::Arc::make_mut(&mut s.doc).kept_faces.clear();
        }
        let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        let now = measured(&s);
        if noted {
            assert!(reply.get("failing").is_none(), "{reply}");
            assert!(same(now, expected), "{now:?}, {expected:?} expected");
            // The plate's top has moved from z = 0 to 4, and the boss is 5 high on it.
            assert!((now[6] - 9.0).abs() < 1e-6, "{now:?}");
        } else {
            assert!(!reply["failing"].as_array().unwrap().is_empty(), "{reply}");
            // The plate alone: 40 x 40 x 14 and its bore, with no boss beside it.
            let [_, x0, y0, _, x1, y1, _] = now;
            assert!(x0 > -20.001 && y0 > -20.001 && x1 < 20.001 && y1 < 20.001, "{now:?}");
        }
    }
    crate::wait_for_kept_designs();
}

/// The same after a save and an open, when only the file is left of the edit (issue 36930). The
/// fixture is the 40 x 40 x 10 plate with a boss of radius 3 and height 5 on its top face, saved by
/// 0.69.0, which keeps the plate as it was saved. Made 14 thick, the plate's top moves from z = 0 to
/// 4, and the boss goes with it: it reaches z = 9. The extra 4 mm of plate is the 40 x 40 square
/// less the bore of radius 5 at 30 degrees to its axis (an ellipse of area 25 pi / cos 30).
#[test]
fn a_boss_on_a_moved_face_follows_to_the_rebuilt_body_after_a_save_and_an_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/plate-boss-kept-0.69.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(s.kept_as_saved().len(), 1);
    s.execute("parameters.change", &json!({"name": "d3", "expression": "14 mm"})).unwrap();
    let edited = dir.path().join("edited.sc");
    s.execute("file.save_as", &json!({"path": edited})).unwrap();

    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": edited})).unwrap();
    let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
    assert!(reply.get("failing").is_none(), "{reply}");
    let pi = std::f64::consts::PI;
    let slab = 4.0 * (40.0 * 40.0 - 25.0 * pi / (3.0_f64.sqrt() / 2.0));
    let boss = pi * 9.0 * 5.0;
    // 15079.545: the rebuilt plate 10 thick, as above.
    assert!((volume(&s, "Body1") - (15079.545 + slab + boss)).abs() < 1e-2, "{:?}", volumes(&s));
    let top = s.model.state().body("Body1").unwrap().measure().unwrap().bbox.max;
    assert!((top.z - 9.0).abs() < 1e-6, "{top:?}");
    assert!(s.doc.kept_faces.is_empty());
    crate::wait_for_kept_designs();
}

/// A save notes the faces something is on, not each face the edges of a projected outline name, and
/// matches each once. The kept body is an 80 x 40 plate with twelve holes through it, 20 thick from
/// z = -10, where this build's is 10 thick from z = 0: both tops are at z = 10. A sketch on the top
/// names the four sides and the twelve hole walls in its outline, and is on the top alone: one note,
/// from one face matched. A sketch on the side at x = -40 is one face more.
#[test]
fn a_save_notes_only_the_faces_something_is_on_and_matches_each_once() {
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().unwrap();
    let design = |height: u32, z: u32| {
        let mut s = Session::default();
        s.execute("parameters.add", &json!({"name": "w", "expression": "80 mm"})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Block", "length": "w", "width": 40, "height": height, "center": [0, 0, z]})).unwrap();
        for x in [-30, -18, -6, 6, 18, 30] {
            for y in [-10, 10] {
                s.execute("solid.hole", &json!({"position": [x, y, 10], "diameter": 4, "through": true})).unwrap();
            }
        }
        s
    };
    let (this_build, older) = (design(10, 5), design(20, 0));
    let mut saved = this_build.model.saved(&this_build.doc).unwrap();
    saved.bodies = older.model.saved(&older.doc).unwrap().bodies;
    for feature in saved.records["features"].as_array_mut().unwrap() {
        if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
            for number in tag.values_mut() {
                *number = json!(number.as_u64().unwrap() + 1);
            }
        }
    }
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": with_stale_model(dir.path(), "holes.sc", &this_build.doc, &saved)})).unwrap();
    assert_eq!(s.kept_as_saved().len(), 1);
    let sketch_on = |s: &mut Session, face: [f64; 3]| {
        s.execute("sketch.create", &json!({"plane": {"face": face}})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
    };
    sketch_on(&mut s, [-36.0, 0.0, 10.0]);
    let outline: std::collections::BTreeSet<&str> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(sketch),
            _ => None,
        })
        .flat_map(|sketch| &sketch.links)
        .flat_map(|link| &link.curve_edges)
        .flat_map(|edge| edge.split('|'))
        .collect();
    assert!(outline.len() >= 17, "the top, its sides and its holes: {outline:?}");
    let matched = |s: &Session| s.kept_watch.matched.load(Ordering::Relaxed);
    assert!(s.design().kept_faces.is_empty(), "no edit yet");
    assert_eq!(matched(&s), 0);

    s.execute("parameters.change", &json!({"name": "w", "expression": "90 mm"})).unwrap();
    s.execute("file.save_as", &json!({"path": dir.path().join("edited.sc")})).unwrap();
    assert_eq!(matched(&s), 1);
    let notes = s.design().kept_faces.clone();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes.values().all(|face| face.frame.as_ref().is_some_and(|frame| (frame.origin.z - 10.0).abs() < 1e-9)), "{notes:?}");
    s.execute("file.save", &json!({})).unwrap();
    assert_eq!(matched(&s), 1, "nothing changed, so nothing is matched again");

    sketch_on(&mut s, [-40.0, 0.0, 5.0]);
    s.execute("file.save", &json!({})).unwrap();
    assert_eq!(matched(&s), 2, "the side alone is new");
    crate::wait_for_kept_designs();
}

/// A design kept, worked on and kept again by the next version: what is on the second saved body
/// moves through the first one to the rebuilt body, and naming the body switches both.
#[test]
fn a_body_kept_twice_switches_with_what_is_on_it() {
    let dir = tempfile::tempdir().unwrap();
    let design = |r: u32| {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
        let min = s.model.state().body("Block").unwrap().measure().unwrap().bbox.min;
        s.execute("solid.hole", &json!({"position": [min.x + 5.0, min.y + 5.0, min.z], "diameter": r, "through": true})).unwrap();
        s
    };
    let (this_build, older) = (design(2), design(4));
    let mut saved = this_build.model.saved(&this_build.doc).unwrap();
    saved.bodies = older.model.saved(&older.doc).unwrap().bodies;
    for feature in saved.records["features"].as_array_mut().unwrap() {
        if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
            for number in tag.values_mut() {
                *number = json!(number.as_u64().unwrap() + 1);
            }
        }
    }
    let path = with_stale_model(dir.path(), "twice.sc", &this_build.doc, &saved);
    let pi = std::f64::consts::PI;
    for params in [json!({}), json!({"bodies": ["Block"]})] {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(s.kept_as_saved().len(), 2, "{:?}", s.kept_as_saved());
        assert_eq!(s.rebuilt_to_use(), ["Block"], "one body is shown");
        assert!((volume(&s, "Block") - (8000.0 - pi * 4.0 * 40.0)).abs() < 1e-3);
        let min = s.model.state().body("Block").unwrap().measure().unwrap().bbox.min;
        s.execute("solid.hole", &json!({"position": [min.x + 5.0, min.y + 15.0, min.z], "diameter": 2, "through": true})).unwrap();
        s.execute("sketch.create", &json!({"plane": {"face": [min.x + 2.0, min.y + 10.0, min.z]}})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let reply = s.execute("timeline.use_rebuilt", &params).unwrap();
        assert!(reply.get("failing").is_none(), "{reply}");
        assert_eq!(reply["bodies"], json!(["Block"]));
        assert!((volume(&s, "Block") - (6000.0 - 2.0 * pi * 30.0)).abs() < 1e-3, "{:?}", volumes(&s));
        assert!(s.kept_as_saved().is_empty());
    }
    crate::wait_for_kept_designs();
}

/// An edit that changes only a piece the Remove feature takes away with the rebuilt body says so.
#[test]
fn an_edit_of_a_hidden_piece_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cavity.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/shell-cavity-0.64.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let reply = s.execute("parameters.change", &json!({"name": "d4", "expression": "1.05 mm"})).unwrap();
    assert!(warnings(&reply).contains("is kept as it was saved"), "{reply}");
    crate::wait_for_kept_designs();
}

/// An edit computed on a copy before the window ever looked behind the kept body is said once.
#[test]
fn an_edit_computed_beside_the_window_is_said_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    for looked in [false, true] {
        if looked {
            assert!(s.take_ignored_edits().is_empty());
        } else {
            s.kept_watch = Default::default();
        }
        let mut copy = s.scratch();
        copy.execute("parameters.change", &json!({"name": "w", "expression": if looked { "13 mm" } else { "12 mm" }})).unwrap();
        s.accept_computed(copy).unwrap();
        assert_eq!(s.take_ignored_edits(), ["Block"], "looked before: {looked}");
        assert!(s.take_ignored_edits().is_empty(), "once");
    }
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
    // Rolled back to before the feature, which makes no body then.
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s.execute("timeline.rollback", &json!({"position": 0})).unwrap();
    s.execute("timeline.redefine", &plate(70.0, "Plate")).unwrap();
    s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
    one(&s, "Plate");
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
    assert!(s.model.result(remove).unwrap().error.is_none() && reply["errors"] == json!([]), "{reply}");
    crate::wait_for_kept_designs();
}

/// A 30 x 10 x 10 block cut in two by a slit from x = 18 to 20: `A`, 18 long, and `A (1)`, 10 long.
/// Saved by a build that made `A` otherwise, `A` is kept as saved, and the piece goes by how much of
/// its material that `A` has (#44181):
/// - a slit 5 deep left the block whole, 3000 - 100: all of the piece, which goes with nothing said,
///   also where a Move took the block away and moves only `A` now;
/// - the block 25 long, the slit 5 deep, 2500 - 100: half of the piece, which is left out, and said;
/// - the block 12 high, all cut away from x = 18 on, 18 x 10 x 12: nothing of the piece, which is
///   shown, and said.
#[test]
fn a_piece_split_off_a_kept_body_goes_by_what_the_saved_body_has_of_it() {
    let design = |[length, height]: [i32; 2], [wide, from]: [i32; 2], moved: bool| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": length, "width": 10, "height": height, "corner": [0, 0, 0]})).unwrap();
        let slit = json!({"name": "Slit", "length": wide, "width": 12, "height": 20, "corner": [18, -1, from], "operation": "cut", "targets": ["A"]});
        s.execute("solid.box", &slit).unwrap();
        if moved {
            s.execute("solid.move", &json!({"bodies": ["A"], "translate": [0, 50, 0]})).unwrap();
        }
        s
    };
    let rounded = |s: &Session| volumes(s).into_iter().map(|(name, v)| (name, v.round() as i64)).collect::<Vec<_>>();
    let shown = "A (1) (1000.000 mm³) was not in the design when it was saved";
    let left_out = "This version also builds A (1) (from Slit), which the saved design didn't have. It is left out with A";
    let dir = tempfile::tempdir().unwrap();
    for (block, slit, moved, kept, says) in [
        ([30, 10], [2, 5], false, 2900, None),
        ([30, 10], [2, 5], true, 2900, None),
        ([25, 10], [2, 5], false, 2400, Some(left_out)),
        ([30, 12], [30, -1], false, 2160, Some(shown)),
        ([30, 12], [30, -1], true, 2160, Some(shown)),
    ] {
        let case = format!("{block:?} {slit:?} {moved}");
        let (now, older) = (design([30, 10], [2, -1], moved), design(block, slit, moved));
        assert_eq!(rounded(&now), [("A".to_string(), 1800), ("A (1)".to_string(), 1000)], "{case}");
        assert_eq!(rounded(&older), [("A".to_string(), kept)], "{case}");
        let path = with_stale_model(dir.path(), "split.sc", &now.doc, &older.model.saved(&older.doc).unwrap());
        let mut s = Session::default();
        let said = warnings(&s.execute("doc.open", &json!({"path": path})).unwrap());
        assert!(said.contains("A came out differently"), "{case}: {said}");
        for text in [shown, left_out] {
            assert_eq!(said.matches(text).count(), usize::from(says == Some(text)), "{case}: {said}");
        }
        let mut want = vec![("A (1)".to_string(), 1000), ("A".to_string(), kept)];
        want.retain(|(name, _)| name == "A" || says == Some(shown));
        let mut bodies = rounded(&s);
        bodies.sort_by_key(|(_, v)| *v);
        assert_eq!(bodies, want, "{case}: {said}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(rounded(&s), rounded(&now), "{case}: rebuilt");
    }
    crate::wait_for_kept_designs();
}

/// The piece `A (1)` of the block above, x 20 to 30 and y 0 to 10, that the saved `A` has nothing of,
/// beside a block `B` around where it is, which is then moved 50 along y. Both saved bodies come out
/// differently and are kept (`B` 13 high, 12 now). `B` never had the piece: only had its Move taken the
/// piece along would they meet. So the piece is shown, and said. Where `B` stays, its material is in
/// `B` already, which takes the piece away with nothing said.
#[test]
fn a_piece_goes_with_another_kept_body_only_where_that_one_has_it() {
    let design = |[a, b]: [i32; 2], [wide, from]: [i32; 2], moved: bool| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 30, "width": 10, "height": a, "corner": [0, 0, 0]})).unwrap();
        let slit = json!({"name": "Slit", "length": wide, "width": 12, "height": 20, "corner": [18, -1, from], "operation": "cut", "targets": ["A"]});
        s.execute("solid.box", &slit).unwrap();
        let around = json!({"body_name": "B", "length": 12, "width": 12, "height": b, "corner": [19, -1, -1], "operation": "new"});
        s.execute("solid.box", &around).unwrap();
        if moved {
            s.execute("solid.move", &json!({"bodies": ["B"], "translate": [0, 50, 0]})).unwrap();
        }
        s
    };
    let rounded = |s: &Session| {
        let mut bodies: Vec<_> = volumes(s).into_iter().map(|(name, v)| (name, v.round() as i64)).collect();
        bodies.sort();
        bodies
    };
    let dir = tempfile::tempdir().unwrap();
    for moved in [true, false] {
        let (now, older) = (design([10, 12], [2, -1], moved), design([12, 13], [30, -1], moved));
        let (a, b, piece) = (("A".to_string(), 2160), ("B".to_string(), 1872), ("A (1)".to_string(), 1000));
        assert_eq!(rounded(&older), [a.clone(), b.clone()], "{moved}");
        let path = with_stale_model(dir.path(), "beside.sc", &now.doc, &older.model.saved(&older.doc).unwrap());
        let mut s = Session::default();
        let said = warnings(&s.execute("doc.open", &json!({"path": path})).unwrap());
        assert_eq!(said.contains("A (1) (1000.000 mm³) was not in the design when it was saved"), moved, "{said}");
        assert!(!said.contains("It is left out with"), "{said}");
        assert_eq!(rounded(&s), if moved { vec![a, piece, b] } else { vec![a, b] }, "{moved}: {said}");
    }
    crate::wait_for_kept_designs();
}

/// The fixture is an upright bar of radius 5 mm with one of radius 2 mm in its side, saved by
/// 0.77.0. The inside corner has a chamfer of 4.8 mm, which that version built at another size and
/// this one refuses, so that piece (`P`) is kept as saved. A slit cuts the bar's far side off: a
/// circle's segment, 10 mm high, that stands as it is built (`P (1)`).
fn bars_cut_in_two(dir: &std::path::Path) -> (Session, std::path::PathBuf) {
    let path = dir.join("two.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/chamfered-bars-cut-in-two-0.77.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    both_pieces(&s, "as opened");
    assert_eq!(s.kept_as_saved().iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["P"]);
    (s, path)
}

fn both_pieces(s: &Session, when: &str) {
    assert_eq!(volumes(s).len(), 2, "{when}: {:?}", volumes(s));
    assert!((volume(s, "P") - 745.62).abs() < 1e-2, "{when}: {:?}", volumes(s));
    // The segment past the slit's far wall, 3.4 mm from the axis: 10 (25 acos 0.68 - 3.4 sqrt(25 - 3.4^2)).
    assert!((volume(s, "P (1)") - 81.112364).abs() < 1e-4, "{when}: {:?}", volumes(s));
}

/// The piece cut off a body kept as saved comes back when its cut does, however the cut was taken
/// away: it was a body of its own when the design was opened (#44174).
#[test]
fn a_piece_beside_a_kept_body_comes_back_with_its_cut() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = bars_cut_in_two(dir.path());
    let suppress = |s: &mut Session, suppressed: bool| {
        s.execute("timeline.suppress", &json!({"feature": "Box1", "suppressed": suppressed})).unwrap();
    };
    for round in 0..2 {
        suppress(&mut s, true);
        assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
        // An edit in between, which looks at the design once more.
        for height in ["9", "10"] {
            s.execute("timeline.edit", &json!({"feature": "Cylinder1", "set": {"height": height}})).unwrap();
        }
        suppress(&mut s, false);
        both_pieces(&s, &format!("round {round}"));
    }
    // One step back and forward again.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
    s.execute("edit.redo", &json!({})).unwrap();
    both_pieces(&s, "after redo");
    // The slit 12 mm high goes through the bar, 5 mm high it leaves the bar whole.
    let depth = |s: &mut Session, height: &str| {
        s.execute("timeline.edit", &json!({"feature": "Box1", "set": {"height": height}})).unwrap();
    };
    depth(&mut s, "5");
    assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
    depth(&mut s, "12");
    both_pieces(&s, "cut through again");
    crate::wait_for_kept_designs();
}

/// What a kept body holds already stays hidden behind it when it comes back, whether it is a body
/// a join took in or a piece a later join and Move no longer mark as split off: every feature of
/// these designs saved by 0.70.0 is suppressed and brought back, twice, and once more with the
/// design saved and opened in between.
#[test]
fn what_a_kept_body_holds_does_not_come_back_beside_it() {
    for (name, bytes) in [
        ("joined pin", &include_bytes!("../tests/fixtures/hex-pin-through-sleeve-0.70.0.sc")[..]),
        ("merged targets", &include_bytes!("../tests/fixtures/join-targets-merged-0.70.0.sc")[..]),
        ("joined piece", &include_bytes!("../tests/fixtures/notch-tip-parted-then-joined-0.70.0.sc")[..]),
        ("moved piece", &include_bytes!("../tests/fixtures/notch-tip-parted-then-joined-and-moved-0.70.0.sc")[..]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("design.sc");
        std::fs::write(&path, bytes).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(s.design().kept_pieces.is_empty(), "{name}: everything is built, so there is nothing to write down");
        let kept = s.kept_as_saved();
        let first = kept.iter().map(|k| s.doc.feature_index(k.remove.unwrap_or(k.base)).unwrap()).min().expect("a body kept as saved");
        let opened = volumes(&s);
        let steps: Vec<u64> = s.doc.features[..first].iter().map(|f| f.id).collect();
        for step in steps {
            let same = |s: &Session, when: &str| {
                let now = volumes(s);
                let same = |(a, b): (&(String, f64), &(String, f64))| a.0 == b.0 && (a.1 - b.1).abs() < 1e-6 * b.1;
                assert!(now.len() == opened.len() && now.iter().zip(&opened).all(same), "{name}, step {step}, {when}: {now:?}, opened {opened:?}");
            };
            for round in ["once", "twice"] {
                for suppressed in [true, false] {
                    s.execute("timeline.suppress", &json!({"feature": step, "suppressed": suppressed})).unwrap();
                }
                same(&s, round);
            }
            s.execute("timeline.suppress", &json!({"feature": step, "suppressed": true})).unwrap();
            let off = dir.path().join(format!("without-{step}.sc"));
            s.execute("file.save_as", &json!({"path": off})).unwrap();
            let mut again = Session::default();
            again.execute("doc.open", &json!({"path": off})).unwrap();
            for s in [&mut s, &mut again] {
                s.execute("timeline.suppress", &json!({"feature": step, "suppressed": false})).unwrap();
                same(s, "saved without it");
            }
            // Saved by a version that wrote nothing down: what lies in the kept body is hidden. The
            // Moves left the piece of the last design outside it.
            if name == "moved piece" {
                continue;
            }
            let mut older = Session::default();
            older.execute("doc.open", &json!({"path": off})).unwrap();
            older.doc_mut().kept_pieces.clear();
            older.kept_watch = Default::default();
            older.watch_kept_bodies(true);
            older.execute("timeline.suppress", &json!({"feature": step, "suppressed": false})).unwrap();
            same(&older, "saved without it by an older version");
        }
    }
    crate::wait_for_kept_designs();
}

/// Two bodies are kept as saved, and a piece is hidden behind the second. A size changed and set
/// back takes it away and brings it back: it is not taken for one that stood alone beside the first.
#[test]
fn a_piece_hidden_behind_one_kept_body_does_not_stand_beside_another() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notch.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/notch-tip-parted-and-renumbered-0.70.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(s.kept_as_saved().len(), 2);
    let opened = volumes(&s);
    let solidcraft_doc::FeatureKind::Box { length, .. } = &s.doc.features[0].kind else { panic!("Box1") };
    let length = length.to_string();
    for set in [format!("({length}) * 1.1"), length] {
        s.execute("timeline.edit", &json!({"feature": "Box1", "set": {"length": set}})).unwrap();
    }
    let now = volumes(&s);
    let same = |(a, b): (&(String, f64), &(String, f64))| a.0 == b.0 && (a.1 - b.1).abs() < 1e-6 * b.1;
    assert!(now.len() == opened.len() && now.iter().zip(&opened).all(same), "{now:?}, opened {opened:?}");
    crate::wait_for_kept_designs();
}

/// A body hidden behind a kept one is hidden again when the feature that makes it is suppressed and
/// brought back, or has a size changed and set back: the kept body contains it, so it would be in the
/// design twice (#44254). Also after Undo and Redo, and in a design saved with the feature suppressed
/// or the size changed, except where a Move of the kept body alone left the other one outside it. The
/// volumes are those the designs were saved with.
#[test]
fn a_body_in_a_kept_one_stays_hidden_when_its_feature_comes_back() {
    let suppress = |feature: &str| [true, false].map(|off| ("timeline.suppress", json!({"feature": feature, "suppressed": off})));
    let length = ["11", "10"].map(|length| ("timeline.edit", json!({"feature": "Box1", "set": {"length": length}})));
    let hex = include_bytes!("../tests/fixtures/hex-pin-through-sleeve-0.70.0.sc").as_slice();
    let tilted = include_bytes!("../tests/fixtures/tilted-pin-through-sleeve-0.70.0.sc").as_slice();
    let merged = include_bytes!("../tests/fixtures/join-targets-merged-0.70.0.sc").as_slice();
    let joined = include_bytes!("../tests/fixtures/notch-tip-parted-then-joined-0.70.0.sc").as_slice();
    let moved = include_bytes!("../tests/fixtures/notch-tip-parted-then-joined-and-moved-0.70.0.sc").as_slice();
    let beside = include_bytes!("../tests/fixtures/notch-tip-parted-beside-another-0.70.0.sc").as_slice();
    let one = |name: &'static str, volume: f64| vec![(name, volume)];
    let cases = [
        (hex, suppress("Cylinder2"), one("A", 8302.475)),
        (tilted, suppress("Cylinder1"), one("A", 8696.52)),
        (tilted, suppress("Cylinder2"), one("A", 8696.52)),
        (merged, suppress("Cylinder1"), one("A", 37819.47)),
        (joined, suppress("N1"), one("Block", 55.59)),
        (joined, suppress("Extrude1"), one("Block", 55.59)),
        (joined, suppress("Box2"), one("Block", 55.59)),
        (moved, suppress("ST2"), one("Block", 50.88)),
        (moved, suppress("E2"), one("Block", 50.88)),
        (beside, length, vec![("Block", 36.25), ("Block (1)", 7.56)]),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (file, [away, back], want) in &cases {
        let as_opened = |s: &Session, when: &str| {
            let mut now = volumes(s);
            now.sort_by(|a, b| a.0.cmp(&b.0));
            let same = now.len() == want.len() && now.iter().zip(want).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-2);
            assert!(same, "{when}, {}: {now:?}, not {want:?}", away.1);
        };
        let run = |s: &mut Session, step: &(&str, Value)| {
            s.execute(step.0, &step.1).unwrap();
        };
        let path = dir.path().join("design.sc");
        std::fs::write(&path, file).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        as_opened(&s, "opened");
        for round in 0..2 {
            run(&mut s, away);
            run(&mut s, back);
            as_opened(&s, &format!("round {round}"));
        }
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.redo", &json!({})).unwrap();
        as_opened(&s, "redone");
        s.execute("edit.undo", &json!({})).unwrap();
        run(&mut s, back);
        as_opened(&s, "back after an undo");

        if std::ptr::eq(*file, moved) {
            continue;
        }
        run(&mut s, away);
        let saved = dir.path().join("away.sc");
        s.execute("file.save_as", &json!({"path": saved})).unwrap();
        let mut again = Session::default();
        again.execute("doc.open", &json!({"path": saved})).unwrap();
        run(&mut again, back);
        as_opened(&again, "opened again");
    }
    crate::wait_for_kept_designs();
}

/// Of two pieces that come back beside a kept body, the one that stood on its own stands again
/// (#44174) and the one cut off the hidden body is hidden again, also where another cut makes it. A
/// 30 x 10 x 10 block cut in two by a slit from x = 18 to 20: `A` with a notch, and `A (1)`, 1000 mm³.
/// The design was saved by a build that cut the notch, 5 long, 3 deep instead of 2: `A` is kept with
/// 1800 - 150 = 1650 mm³.
#[test]
fn a_piece_comes_back_as_it_was_beside_a_kept_body() {
    let design = |depth: i32| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 30, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        for (name, x, length, z) in [("Slit", 18, 2, -1), ("Notch", 0, 5, 10 - depth)] {
            let cut = json!({"name": name, "corner": [x, -1, z], "length": length, "width": 12, "height": 20, "operation": "cut", "targets": ["A"]});
            s.execute("solid.box", &cut).unwrap();
        }
        s
    };
    let dir = tempfile::tempdir().unwrap();
    let (now, older) = (design(2), design(3));
    let path = with_stale_model(dir.path(), "notched.sc", &now.doc, &older.model.saved(&older.doc).unwrap());
    let both = |s: &Session, when: &str| {
        assert!(
            volumes(s).len() == 2 && (volume(s, "A") - 1650.0).abs() < 1e-6 && (volume(s, "A (1)") - 1000.0).abs() < 1e-6,
            "{when}: {:?}",
            volumes(s)
        );
    };
    let suppress = |s: &mut Session, feature: &str, suppressed: bool| {
        s.execute("timeline.suppress", &json!({"feature": feature, "suppressed": suppressed})).unwrap();
    };
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    both(&s, "opened");
    for _ in 0..2 {
        suppress(&mut s, "Slit", true);
        assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
        suppress(&mut s, "Slit", false);
        both(&s, "the slit is back");
    }
    suppress(&mut s, "Slit", true);
    let saved = dir.path().join("whole.sc");
    s.execute("file.save_as", &json!({"path": saved})).unwrap();
    let mut again = Session::default();
    again.execute("doc.open", &json!({"path": saved})).unwrap();
    suppress(&mut again, "Slit", false);
    both(&again, "the slit is back in the design opened again");
    suppress(&mut s, "Slit", false);

    // The notch right through at x = 5 to 10 cuts the hidden body in two.
    s.execute("timeline.edit", &json!({"feature": "Notch", "set": {"corner": [5, -1, -1]}})).unwrap();
    let remove = s.kept_as_saved()[0].remove.unwrap();
    for _ in 0..2 {
        assert_eq!(s.model.state_before(remove).bodies.len(), 3);
        both(&s, "the notch cut through");
        suppress(&mut s, "Notch", true);
        suppress(&mut s, "Notch", false);
    }
    both(&s, "the notch is back");

    // The same cut by a new feature, in place of the notch.
    s.execute("timeline.rollback", &json!({"position": s.doc.feature_index(remove).unwrap()})).unwrap();
    s.execute("timeline.delete", &json!({"features": ["Notch"]})).unwrap();
    let groove = json!({"name": "Groove", "corner": [5, -1, -1], "length": 5, "width": 12, "height": 20, "operation": "cut", "targets": ["A"]});
    s.execute("solid.box", &groove).unwrap();
    s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
    assert_eq!(s.model.state_before(remove).bodies.len(), 3);
    both(&s, "another cut in its place");
    crate::wait_for_kept_designs();
}

/// The hidden pin `B` stays known while the Remove feature that hides it is suppressed, and where
/// another feature makes it in between: a size changed with the last cut of the pin off.
#[test]
fn a_hidden_body_stays_known_while_its_remove_feature_is_suppressed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pin.sc");
    let open = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let opened = volumes(&s);
        assert_eq!(opened.len(), 1, "{opened:?}");
        (s, opened)
    };
    let suppress = |s: &mut Session, feature: Value, suppressed: bool| {
        s.execute("timeline.suppress", &json!({"feature": feature, "suppressed": suppressed})).unwrap();
    };
    let same = |s: &Session, opened: &[(String, f64)], when: &str| {
        let now = volumes(s);
        // Beside the rebuilt body, with its Remove feature suppressed, the kept one takes another name.
        assert!(now.len() == 1 && (now[0].1 - opened[0].1).abs() < 1e-3, "{when}: {now:?}, opened {opened:?}");
    };

    let (mut s, opened) = open(include_bytes!("../tests/fixtures/hex-pin-through-sleeve-0.70.0.sc"));
    let remove = s.kept_as_saved()[0].remove.unwrap();
    suppress(&mut s, json!(remove), true);
    for suppressed in [true, false] {
        suppress(&mut s, json!("Cylinder2"), suppressed);
    }
    suppress(&mut s, json!(remove), false);
    same(&s, &opened, "the Remove feature is back");
    for suppressed in [true, false] {
        suppress(&mut s, json!("Cylinder2"), suppressed);
    }
    same(&s, &opened, "the pin is back");

    let (mut s, opened) = open(include_bytes!("../tests/fixtures/tilted-pin-through-sleeve-0.70.0.sc"));
    let radius = |s: &mut Session, radius: &str| {
        s.execute("timeline.edit", &json!({"feature": "Cylinder3", "set": {"radius": radius}})).unwrap();
    };
    radius(&mut s, "5.5");
    suppress(&mut s, json!("Box1"), true);
    radius(&mut s, "5");
    suppress(&mut s, json!("Box1"), false);
    same(&s, &opened, "a size changed in between");
    crate::wait_for_kept_designs();
}

/// Another cut takes the name of the piece while its own cut is suppressed. The piece still comes
/// back once that one is suppressed too.
#[test]
fn a_piece_comes_back_after_another_cut_had_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = bars_cut_in_two(dir.path());
    s.execute("timeline.suppress", &json!({"feature": "Box1", "suppressed": true})).unwrap();
    s.execute("timeline.rollback", &json!({"position": 4})).unwrap();
    let slit = json!({"corner": [-3.4, -6, -1], "length": 0.4, "width": 12, "height": 12, "operation": "cut", "targets": ["P"], "name": "Slit"});
    s.execute("solid.box", &slit).unwrap();
    s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
    s.execute("timeline.suppress", &json!({"feature": "Slit", "suppressed": true})).unwrap();
    s.execute("timeline.suppress", &json!({"feature": "Box1", "suppressed": false})).unwrap();
    both_pieces(&s, "after another cut");
    crate::wait_for_kept_designs();
}

/// A design saved and opened again with the cut, or the body it cuts, suppressed: the piece beside
/// the kept body comes back with it, and one that lies in the kept body stays hidden.
#[test]
fn a_piece_comes_back_in_a_design_opened_with_its_cut_suppressed() {
    let dir = tempfile::tempdir().unwrap();
    let reopened = |s: &mut Session, path: &std::path::Path, cut: &str| {
        s.execute("timeline.suppress", &json!({"feature": cut, "suppressed": true})).unwrap();
        let path = path.with_file_name(format!("without-{cut}.sc"));
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        let mut again = Session::default();
        again.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(again.model.state().body("P (1)").is_none(), "{:?}", volumes(&again));
        again.execute("timeline.suppress", &json!({"feature": cut, "suppressed": false})).unwrap();
        again
    };
    for off in ["Box1", "Cylinder1"] {
        let (mut s, path) = bars_cut_in_two(dir.path());
        let mut again = reopened(&mut s, &path, off);
        both_pieces(&again, off);
        // And once more in the design opened again.
        for suppressed in [true, false] {
            again.execute("timeline.suppress", &json!({"feature": off, "suppressed": suppressed})).unwrap();
        }
        both_pieces(&again, off);
    }

    // The whole plate is kept as saved here, and a cut added before it splits only the one behind.
    let path = dir.path().join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/plate-chamfered-bore-0.67.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s.execute("timeline.rollback", &json!({"position": 3})).unwrap();
    let slit = json!({"corner": [12, -21, -11], "length": 2, "width": 42, "height": 12, "operation": "cut", "targets": ["Body1"]});
    s.execute("solid.box", &slit).unwrap();
    s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
    let whole = |s: &Session, when: &str| {
        let remove = s.kept_as_saved()[0].remove.unwrap();
        assert_eq!(s.model.state_before(remove).bodies.len(), 2, "{when}: the cut splits the hidden body");
        assert!(volumes(s).len() == 1 && (volume(s, "Body1") - 15087.726).abs() < 1e-2, "{when}: {:?}", volumes(s));
    };
    whole(&s, "cut");
    let again = reopened(&mut s, &path, "Box2");
    whole(&again, "opened again");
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

/// 0.69.0 saved a 40 x 30 x 5 plate with a chamfered blind hole of radius 10 (`d4`) and a Delete
/// Face on its wall and floor, and ran the chamfer's 45 degree cone to its apex: the plate
/// 6000 - pi 11^3 / 3. This build trims the cone by the underside. The radius set to 8 before the
/// rebuild ends stays in the model and in the saved file: the cone then has radius 9 at the top
/// and 4 at the underside, 5 below, so the plate is 6000 - pi 5 (9^2 + 9 x 4 + 4^2) / 3 =
/// 6000 - 5 pi 133 / 3, and Undo gives radius 10 back as rebuilt, 6000 - 5 pi 223 / 3. A block
/// added elsewhere instead leaves the plate alone, which is kept as saved.
#[test]
fn an_edit_made_before_the_rebuild_ends_stays_in_the_model_and_the_file() {
    use std::f64::consts::PI;
    let saved = 6000.0 - PI * 1331.0 / 3.0;
    let edited = 6000.0 - 5.0 * PI * 133.0 / 3.0;
    let undone = 6000.0 - 5.0 * PI * 223.0 / 3.0;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/delete-face-cone-past-floor-0.69.0.sc")).unwrap();
    let open = |path: &std::path::Path| {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s
    };
    let radius = json!({"name": "d4", "expression": "8 mm"});
    let near = |s: &Session, want: f64| (volume(s, "Plate") - want).abs() < 1e-6 * want;

    let mut s = open(&path);
    assert!(s.rechecking() && near(&s, saved), "{:?}", volumes(&s));
    s.execute("parameters.change", &radius).unwrap();
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("edited before that was known"), "{said}");
    assert!(near(&s, edited) && s.kept_as_saved().is_empty(), "{:?}", volumes(&s));
    let again = dir.path().join("again.sc");
    s.execute("file.save_as", &json!({"path": again})).unwrap();
    let reread = open(&again);
    assert!(near(&reread, edited) && reread.kept_as_saved().is_empty(), "{:?}", volumes(&reread));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(near(&s, undone), "{:?}", volumes(&s));

    // Saved while the rebuild still runs.
    let mut s = open(&path);
    s.execute("parameters.change", &radius).unwrap();
    let early = dir.path().join("early.sc");
    s.execute("file.save_as", &json!({"path": early})).unwrap();
    let reread = open(&early);
    assert!(near(&reread, edited) && reread.kept_as_saved().is_empty(), "{:?}", volumes(&reread));

    // An edit that leaves the plate as it was.
    let mut s = open(&path);
    s.execute("solid.box", &json!({"body_name": "Beside", "length": 1, "width": 1, "height": 1, "corner": [100, 0, 0], "operation": "new"})).unwrap();
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("The body as it was saved is kept"), "{said}");
    assert!(near(&s, saved) && (volume(&s, "Beside") - 1.0).abs() < 1e-9, "{:?}", volumes(&s));
    assert_eq!(s.kept_as_saved().len(), 1);
    crate::wait_for_kept_designs();
}

/// The Remove step an open added for a Combine's tool, while the Combine did not build (here:
/// suppressed), has nothing to do once the Combine builds again and uses the tool up: no error,
/// also in the design saved and opened again (#38071). With another body in its list that is
/// there, it takes that one away. The same step made by the user is an error, and so is the
/// open's own once the user changed its bodies. A is a 10 mm cube, and the tool B covers its half
/// from x = 5: 1000 mm3 before the cut and 500 after it.
#[test]
fn a_remove_the_open_added_does_nothing_once_its_body_is_used_up() {
    let dir = tempfile::tempdir().unwrap();
    let cube = |s: &mut Session, name: &str, x: f64| {
        s.execute("solid.box", &json!({"body_name": name, "length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new"}))
            .unwrap();
    };
    let only_a = |s: &Session, volume: f64| {
        let now = volumes(s);
        assert!(now.len() == 1 && now[0].0 == "A" && (now[0].1 - volume).abs() < 1e-6, "{now:?}");
    };
    for by_open in [true, false] {
        let path = dir.path().join(format!("combine-{by_open}.sc"));
        let mut s = Session::default();
        cube(&mut s, "A", 0.0);
        cube(&mut s, "B", 5.0);
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "cut"})).unwrap();
        let combine = s.doc.features.last().unwrap().id;
        s.doc_mut().feature_mut(combine).unwrap().suppressed = true;
        let bodies = vec![solidcraft_doc::BodyName("B".into())];
        let remove = if by_open {
            s.doc_mut().add_remove_for_open(bodies, "Remove B").unwrap()
        } else {
            s.doc_mut().add_feature(solidcraft_doc::FeatureKind::Remove { bodies, body_features: Vec::new() }, Some("Remove B")).unwrap()
        };
        s.refresh();
        assert!(s.model.result(remove).unwrap().error.is_none());
        only_a(&s, 1000.0);

        s.doc_mut().feature_mut(combine).unwrap().suppressed = false;
        s.refresh();
        only_a(&s, 500.0);
        let error = s.model.result(remove).unwrap().error.clone();
        assert_eq!(error.is_none(), by_open, "{error:?}");
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        let mut again = Session::default();
        again.execute("doc.open", &json!({"path": path})).unwrap();
        only_a(&again, 500.0);
        assert_eq!(again.model.result(remove).unwrap().error.is_none(), by_open);
        if !by_open {
            continue;
        }

        // D is there beside the used-up B: D goes.
        s.doc_mut().marker = s.doc.feature_index(remove);
        s.refresh();
        cube(&mut s, "D", 80.0);
        s.doc_mut().marker = None;
        if let Some(solidcraft_doc::FeatureKind::Remove { bodies, .. }) = s.doc_mut().feature_mut(remove).map(|f| &mut f.kind) {
            bodies.push(solidcraft_doc::BodyName("D".into()));
        }
        s.refresh();
        assert!(s.model.result(remove).unwrap().error.is_none());
        only_a(&s, 500.0);

        // The user's own list from here on.
        s.execute("timeline.edit", &json!({"feature": "Remove B", "set": {"bodies": ["D"]}})).unwrap();
        assert!(s.doc.feature(remove).unwrap().added_by_open.is_none());
        only_a(&s, 500.0);
    }
    crate::wait_for_kept_designs();
}

/// The Remove step the open adds for a rebuilt body carries the mark, and one that lists a piece
/// this version does not split off still takes the rebuilt body away: only the saved one is shown.
#[test]
fn the_remove_of_a_kept_body_takes_what_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/plate-chamfered-bore-0.67.0.sc")).unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let remove = s.kept_as_saved()[0].remove.unwrap();
    assert!(s.doc.feature(remove).unwrap().added_by_open.is_some());
    if let Some(solidcraft_doc::FeatureKind::Remove { bodies, .. }) = s.doc_mut().feature_mut(remove).map(|f| &mut f.kind) {
        bodies.push(solidcraft_doc::BodyName("Body1 (2)".into()));
    }
    s.refresh();
    assert!(s.model.result(remove).unwrap().error.is_none());
    assert!(volumes(&s).len() == 1 && (volume(&s, "Body1") - 15087.726).abs() < 1e-2, "{:?}", volumes(&s));
    crate::wait_for_kept_designs();
}

/// A piece cut off a body kept as it was saved stays when it takes another name, by Rename Body or by
/// an edit of the cut (#44280). A 30 x 10 x 10 block cut in two by a slit from x = 18 to 20, the longer
/// part with a notch 5 wide and 2 deep: `A`, 1800 - 100, and `A (1)`, 1000. Saved by a build that cut
/// the notch 3 deep: `A` is kept with 1800 - 150. The piece stays through Undo and Redo, a second new
/// name and later edits, and in the saved file. One that an edit then splits off the hidden body,
/// called `A (1)` as that name is free again, is still hidden.
#[test]
fn a_piece_beside_a_kept_body_stays_under_a_new_name() {
    let design = |depth: i32| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 30, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        for (name, x, length, z) in [("Slit", 18, 2, -1), ("Notch", 0, 5, 10 - depth)] {
            let (corner, size) = ([x, -1, z], [length, 12, 20]);
            let cut =
                json!({"name": name, "corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "cut", "targets": ["A"]});
            s.execute("solid.box", &cut).unwrap();
        }
        s
    };
    let dir = tempfile::tempdir().unwrap();
    let (now, older) = (design(2), design(3));
    let path = with_stale_model(dir.path(), "notched.sc", &now.doc, &older.model.saved(&older.doc).unwrap());
    let both = |s: &Session, piece: &str, when: &str| {
        let mut bodies: Vec<_> = volumes(s).into_iter().map(|(name, v)| (name, v.round() as i64)).collect();
        bodies.sort_by_key(|(_, v)| *v);
        assert_eq!(bodies, [(piece.to_string(), 1000), ("A".to_string(), 1650)], "{when}");
    };
    let ways: [(&str, fn(&str, &str) -> Value); 2] = [
        ("body.rename", |from, to| json!({"body": from, "name": to})),
        ("timeline.edit", |_, to| json!({"feature": "Slit", "set": {"body_names": [to]}})),
    ];
    for (command, renamed) in ways {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        both(&s, "A (1)", command);
        let reply = s.execute(command, &renamed("A (1)", "Offcut")).unwrap();
        both(&s, "Offcut", command);
        assert!(!warnings(&reply).contains("kept as it was saved"), "nothing of the kept body changed: {reply}");
        s.execute("edit.undo", &json!({})).unwrap();
        both(&s, "A (1)", "undone");
        s.execute("edit.redo", &json!({})).unwrap();
        both(&s, "Offcut", "redone");
        s.execute(command, &renamed("Offcut", "End")).unwrap();
        both(&s, "End", "named once more");

        let saved = dir.path().join("renamed.sc");
        s.execute("file.save_as", &json!({"path": saved})).unwrap();
        let mut again = Session::default();
        again.execute("doc.open", &json!({"path": saved})).unwrap();
        both(&again, "End", "opened again");

        // The notch right through the block leaves nothing at x = 0 to 5; from x = 5 on it cuts the
        // hidden body in two.
        for (x, pieces) in [(0, 2), (5, 3)] {
            s.execute("timeline.edit", &json!({"feature": "Notch", "set": {"corner": [x, -1, -1]}})).unwrap();
            let remove = s.kept_as_saved()[0].remove.unwrap();
            assert_eq!(s.model.state_before(remove).bodies.len(), pieces, "{command}: {x}");
            both(&s, "End", "the notch cut through");
        }
        let notch = s.doc.features.iter().find(|f| f.name == "Notch").unwrap().id;
        let remove = s.kept_as_saved()[0].remove.unwrap();
        let before = s.model.state_before(remove);
        let new = &before.bodies.iter().find(|b| b.feature == notch).unwrap().name;
        let Some(solidcraft_doc::FeatureKind::Remove { bodies, .. }) = s.doc.feature(remove).map(|f| &f.kind) else { panic!("Remove") };
        assert!(new == "A (1)" && bodies.iter().any(|b| b.0 == *new), "{command}: {new}, {bodies:?}");
    }
    crate::wait_for_kept_designs();
}

/// Two pieces of one cut, one given a new name and the other its old one in one edit, both stay
/// (#44280). A 30 x 10 x 10 block with a slot from x = 10 to 12 above z = 4, cut level from z = 4 to 5:
/// the plate `A`, 1200, and on it `A (1)`, 18 x 10 x 5, and `A (2)`, 10 x 10 x 5. A notch 5 wide takes
/// 100 of `A` from below, 50 when it was saved.
#[test]
fn two_pieces_beside_a_kept_body_stay_when_one_takes_the_others_name() {
    let design = |depth: i32| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 30, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        for (name, [x, z], [length, height]) in [("Slot", [10, 4], [2, 7]), ("Level", [-1, 4], [32, 1]), ("Notch", [0, -1], [5, 1 + depth])] {
            let cut =
                json!({"name": name, "corner": [x, -1, z], "length": length, "width": 12, "height": height, "operation": "cut", "targets": ["A"]});
            s.execute("solid.box", &cut).unwrap();
        }
        s
    };
    let dir = tempfile::tempdir().unwrap();
    let (now, older) = (design(2), design(1));
    let path = with_stale_model(dir.path(), "posts.sc", &now.doc, &older.model.saved(&older.doc).unwrap());
    let three = |s: &Session, [longer, shorter]: [&str; 2], when: &str| {
        let mut bodies: Vec<_> = volumes(s).into_iter().map(|(name, v)| (name, v.round() as i64)).collect();
        bodies.sort_by_key(|(_, v)| *v);
        assert_eq!(bodies, [(shorter.to_string(), 500), (longer.to_string(), 900), ("A".to_string(), 1150)], "{when}");
    };
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    three(&s, ["A (1)", "A (2)"], "opened");
    s.execute("timeline.edit", &json!({"feature": "Level", "set": {"body_names": ["Long", "A (1)"]}})).unwrap();
    three(&s, ["Long", "A (1)"], "renamed");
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

/// A 10 x 20 x 30 `Block` with 5 mm `cubes` on its side, saved as a Join made one `Block` of them.
/// The design has the Join suppressed, and the `Block` step too unless `block`. Its path.
fn joined_when_saved(dir: &std::path::Path, cubes: &[&str], block: bool) -> std::path::PathBuf {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30, "corner": [0, 0, 0]})).unwrap();
    for (i, cube) in cubes.iter().enumerate() {
        let corner = [10, 2 + 10 * i, 5];
        s.execute("solid.box", &json!({"body_name": cube, "length": 5, "width": 5, "height": 5, "corner": corner, "operation": "new"})).unwrap();
    }
    s.execute("solid.combine", &json!({"target": "Block", "tools": cubes, "operation": "join"})).unwrap();
    assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
    let saved = s.model.saved(&s.doc).unwrap();
    let (first, join) = (s.doc.features[0].id, s.doc.features.last().unwrap().id);
    for id in [Some(join), (!block).then_some(first)].into_iter().flatten() {
        s.execute("timeline.suppress", &json!({"feature": id, "suppressed": true})).unwrap();
    }
    with_stale_model(dir, "joined.sc", &s.doc, &saved)
}

/// A body the saved one contains, taken away before the rebuild ended, does not come back inside
/// it: the saved body is shown as edited too (#35653).
#[test]
fn a_body_taken_away_before_the_rebuild_ended_is_not_back_in_the_kept_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = joined_when_saved(dir.path(), &["Other"], true);
    let mut s = windowed();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s.settle_recheck(true);
    assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
    assert!((volume(&s, "Block") - 6125.0).abs() < 1e-6, "not edited, it is kept as saved");
    for command in ["timeline.suppress", "timeline.delete"] {
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let other = s.doc.features.iter().find(|f| f.body_names == ["Other"]).unwrap().id;
        s.execute(command, &json!({"feature": other})).unwrap();
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Block came out differently") && said.contains("edited before that was known"), "{command}: {said}");
        assert_eq!(volumes(&s).len(), 1, "{command}: {:?}", volumes(&s));
        assert!((volume(&s, "Block") - 6000.0).abs() < 1e-6, "{command}: {:?}", volumes(&s));
    }
    crate::wait_for_kept_designs();
}

/// Bodies the saved one contains are not taken for its rebuilt one when it no longer builds: the
/// switch brings them back under their own names, and an edit that builds it again hides it with
/// them (#35653).
#[test]
fn a_body_in_a_kept_one_that_no_longer_builds_keeps_its_own_name() {
    let dir = tempfile::tempdir().unwrap();
    for cubes in [&["Other"][..], &["Other", "Peg"]] {
        let path = joined_when_saved(dir.path(), cubes, false);
        let whole = 6000.0 + 125.0 * cubes.len() as f64;
        let open = || {
            let mut s = Session::default();
            s.execute("doc.open", &json!({"path": path})).unwrap();
            assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
            assert!((volume(&s, "Block") - whole).abs() < 1e-6, "kept as saved: {:?}", volumes(&s));
            s
        };
        let mut s = open();
        let reply = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert_eq!(volumes(&s).len(), cubes.len(), "{:?}", volumes(&s));
        assert!(cubes.iter().all(|cube| (volume(&s, cube) - 125.0).abs() < 1e-6), "{:?}", volumes(&s));
        assert_eq!((&reply["bodies"], &reply["no_longer_built"]), (&json!([]), &json!(["Block"])), "{reply}");

        let mut s = open();
        let first = s.doc.features[0].id;
        s.execute("timeline.suppress", &json!({"feature": first, "suppressed": false})).unwrap();
        assert_eq!(volumes(&s).len(), 1, "{:?}", volumes(&s));
        assert!((volume(&s, "Block") - whole).abs() < 1e-6, "{:?}", volumes(&s));
        s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert_eq!(volumes(&s).len(), 1 + cubes.len(), "{:?}", volumes(&s));
        assert!((volume(&s, "Block") - 6000.0).abs() < 1e-6, "{:?}", volumes(&s));
    }
    crate::wait_for_kept_designs();
}

/// A 10 x 20 x 30 `Block` and a 5 mm cube `Tool` at `corner`, saved when a Combine still made one
/// `Block` of them by `operation`. The Combine is refused now. Its path.
fn refused_combine(dir: &std::path::Path, corner: [i32; 3], operation: &str) -> (std::path::PathBuf, Session) {
    refused_step(dir, corner, |s| {
        s.execute("solid.combine", &json!({"target": "Block", "tools": ["Tool"], "operation": operation})).unwrap();
    })
}

/// [`refused_combine`] with the step `add` makes instead: a Combine, or an Extrude with targets.
fn refused_step(dir: &std::path::Path, corner: [i32; 3], add: impl Fn(&mut Session)) -> (std::path::PathBuf, Session) {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30, "corner": [0, 0, 0]})).unwrap();
    s.execute("solid.box", &json!({"body_name": "Tool", "length": 5, "width": 5, "height": 5, "corner": corner, "operation": "new"})).unwrap();
    add(&mut s);
    let saved = s.model.saved(&s.doc).unwrap();
    // The step refused: here, for the target listed as its own tool too, or a target that is not there.
    let mut doc = (*s.doc).clone();
    match doc.feature_mut(s.doc.features.last().unwrap().id).map(|f| &mut f.kind) {
        Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) => tools.push(solidcraft_doc::BodyName("Block".into())),
        Some(solidcraft_doc::FeatureKind::Extrude { targets, .. }) => targets.push(solidcraft_doc::BodyName("Gone".into())),
        other => panic!("{other:?}"),
    }
    (with_stale_model(dir, "combined.sc", &doc, &saved), s)
}

/// A `Tool` cut out of `Block` leaves its faces there, but the saved `Block` does not contain it.
/// With the Combine refused now, the `Tool` is left out and named; edited before the rebuild ended,
/// it is as the edit left it, and the `Block` is still kept as saved (#35653). With the Combine
/// deleted, the `Block` is there without the cut. The block is 10 x 20 x 30 mm and the tool a 5 mm
/// cube inside it, 6 mm long once edited.
#[test]
fn an_edit_of_a_tool_a_refused_cut_used_up_is_no_edit_of_the_kept_body() {
    let dir = tempfile::tempdir().unwrap();
    let (path, s) = refused_combine(dir.path(), [2, 5, 5], "cut");
    let (tool, combine) = (s.doc.features[1].id, s.doc.features[2].id);
    let length = s.doc.features[1].param_names[0].clone();
    for (command, params, block, left) in [
        ("", json!({}), 5875.0, None),
        ("parameters.change", json!({"name": length, "expression": "6 mm"}), 5875.0, Some(150.0)),
        ("timeline.suppress", json!({"feature": tool, "suppressed": true}), 5875.0, None),
        ("timeline.delete", json!({"feature": combine}), 6000.0, Some(125.0)),
    ] {
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(s.rechecking());
        if !command.is_empty() {
            s.execute(command, &params).unwrap();
        }
        let said = s.settle_recheck(true).join(" ");
        assert_eq!(said.contains("Tool is left out: Combine1 had used it up"), command.is_empty(), "{command}: {said}");
        let now = volumes(&s);
        assert_eq!(now.len(), 1 + usize::from(left.is_some()), "{command}: {now:?} {said}");
        assert!((volume(&s, "Block") - block).abs() < 1e-6, "{command}: {now:?} {said}");
        assert!(left.is_none_or(|left| (volume(&s, "Tool") - left).abs() < 1e-6), "{command}: {now:?} {said}");
        assert_eq!(s.kept_as_saved().len(), usize::from(block < 6000.0), "{command}: {said}");
    }
    crate::wait_for_kept_designs();
}

/// A refused join leaves two automatic Removes: one for the rebuilt Block, one for the used-up
/// Tool. Suppressing both boxes leaves neither Remove any work, but keeps the saved body.
/// The boxes touch at x = 10: 10 x 20 x 30 + 5 x 5 x 5 = 6125 mm³, with no overlap.
#[test]
fn the_removes_of_a_refused_join_allow_both_original_bodies_to_disappear() {
    let dir = tempfile::tempdir().unwrap();
    let (path, original) = refused_combine(dir.path(), [10, 5, 5], "join");
    let (block, tool) = (original.doc.features[0].id, original.doc.features[1].id);
    for (mut s, said) in opened_both_ways(&path) {
        let kept = s.kept_as_saved();
        assert_eq!(kept.len(), 1, "{said}");
        let kept_remove = kept[0].remove.unwrap();
        let spent_remove = s.doc.features.iter().find(|f| f.name == "Remove Tool").unwrap().id;
        assert_ne!(kept_remove, spent_remove);
        for remove in [kept_remove, spent_remove] {
            assert!(s.doc.feature(remove).unwrap().added_by_open.is_some());
            assert!(s.model.result(remove).unwrap().error.is_none());
        }
        assert_eq!(volumes(&s).len(), 1, "{said}");
        assert!((volume(&s, "Block") - 6125.0).abs() < 1e-6, "{said}");
        for feature in [block, tool] {
            s.execute("timeline.suppress", &json!({"feature": feature, "suppressed": true})).unwrap();
        }
        for remove in [kept_remove, spent_remove] {
            check_missing_remove_after_reopen(&mut s, remove, "Block", 6125.0, dir.path());
        }
    }
    crate::wait_for_kept_designs();
}

/// A `Tool` joined to `Block` is in the saved `Block`, whether a Combine joined them or an Extrude
/// with both as its targets. With that step refused now, the `Tool` is left out; with the step
/// deleted before the rebuild ended, both are there as rebuilt, not the `Tool` beside a `Block` that
/// still has it (#35653). The Extrude adds a 2 x 3 x 7 mm bridge, 12 mm³ of it in the `Tool`. After
/// a Combine that kept the part they share, both are there as rebuilt too.
#[test]
fn a_refused_join_deleted_before_the_rebuild_ended_leaves_its_tool_there_once() {
    let dir = tempfile::tempdir().unwrap();
    let extrude = |s: &mut Session| {
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [8, 6], "p1": [12, 9]})).unwrap();
        let sketch = s.execute("sketch.finish", &json!({})).unwrap()["sketch"].clone();
        s.execute("solid.extrude", &json!({"sketch": sketch, "distance": 7, "operation": "join", "targets": ["Block", "Tool"]})).unwrap();
    };
    for (case, whole) in [("combine", 6125.0), ("extrude", 6155.0), ("intersect", 75.0)] {
        let (path, s) = match case {
            "combine" => refused_combine(dir.path(), [10, 5, 5], "join"),
            "extrude" => refused_step(dir.path(), [10, 5, 5], extrude),
            _ => refused_combine(dir.path(), [7, 5, 5], "intersect"),
        };
        assert!((volume(&s, "Block") - whole).abs() < 1e-6, "{case}: {:?}", volumes(&s));
        let step = s.doc.features.last().unwrap().id;
        for delete in [false, true] {
            let mut s = windowed();
            s.execute("doc.open", &json!({"path": path})).unwrap();
            assert!(s.rechecking());
            if delete {
                s.execute("timeline.delete", &json!({"feature": step})).unwrap();
            }
            let said = s.settle_recheck(true).join(" ");
            let now = volumes(&s);
            assert_eq!(now.len(), 1 + usize::from(delete), "{case} {delete}: {now:?} {said}");
            let block = if delete { 6000.0 } else { whole };
            assert!((volume(&s, "Block") - block).abs() < 1e-6, "{case} {delete}: {now:?} {said}");
            assert!(!delete || (volume(&s, "Tool") - 125.0).abs() < 1e-6, "{case} {delete}: {now:?} {said}");
            assert_eq!(said.contains("Tool is left out"), !delete, "{case} {delete}: {said}");
            assert_eq!(s.kept_as_saved().len(), usize::from(!delete), "{case} {delete}: {said}");
        }
    }
    crate::wait_for_kept_designs();
}

/// A body the saved model lacks because its feature failed there, and that builds now, stays beside
/// the body kept as saved: only one the kept body already contains goes with it (#35653).
#[test]
fn a_body_that_failed_when_saved_stays_beside_the_kept_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = block_saved_taller_with(dir.path(), |features| {
        let other = features.last_mut().unwrap().as_object_mut().unwrap();
        other.insert("errored".into(), json!(true));
        other.remove("state");
    });
    let mut s = windowed();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    assert!(said.contains("Other (125.000 mm³) was not in the design when it was saved"), "{said}");
    assert_eq!(volumes(&s).len(), 2, "{:?}", volumes(&s));
    assert!((volume(&s, "Block") - 8000.0).abs() < 1e-6, "kept as saved, 40 tall");
    assert!((volume(&s, "Other") - 125.0).abs() < 1e-6);
    crate::wait_for_kept_designs();
}

/// A painted face is said to have lost its look only when the body no longer has that face: not on
/// the same body, and not on one with the face at the same place under another name, but on one
/// that lies somewhere else.
#[test]
fn a_look_is_lost_only_with_its_face() {
    let boxed = |x: f64, before: u32| {
        let mut s = Session::default();
        // Features before it give the box, and so its faces, another number.
        for k in 0..before {
            s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "corner": [900, 50 * k, 0]})).unwrap();
        }
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "name": "Made", "body_name": "Part"})).unwrap();
        s
    };
    let mut painted = boxed(0., 0);
    painted.execute("appearance.assign", &json!({"body": "Part", "faces": [[5, 5, 10], [5, 5, 0]], "color": "#cc3300"})).unwrap();
    let was = painted.model.state();
    let said = |other: &Session| {
        // The looks as they are carried over: found by their place, their names are not known here.
        let mut doc = (*other.doc).clone();
        doc.appearances.faces.clone_from(&painted.doc.appearances.faces);
        for face in &mut doc.appearances.faces {
            face.name = None;
        }
        super::remove_history::lost_looks((&painted.doc, was.body("Part").unwrap()), (&doc, other.model.state().body("Part").unwrap()))
    };
    assert_eq!(super::remove_history::lost_looks((&painted.doc, was.body("Part").unwrap()), (&painted.doc, was.body("Part").unwrap())), None);
    assert_eq!(said(&boxed(0., 1)), None, "the same faces, found by their place");
    assert_eq!(said(&boxed(500., 1)).as_deref(), Some("the appearance of 2 faces could not be kept"));
}

/// Opens `rib-symmetric-open-side-0.64.0.sc` as another build's design, with `attach` done to it
/// first, and returns the faces of the body shown and what the open said. 0.64.0 saved the wall's
/// free side as 152 slivers (162 faces), and the rebuild makes it one face (11 faces).
fn open_rib_with(dir: &std::path::Path, name: &str, attach: impl FnOnce(&mut solidcraft_doc::Document, &str)) -> (usize, String) {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-symmetric-open-side-0.64.0.sc");
    let mut reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(std::fs::read(fixture).unwrap())).unwrap();
    let (saved, _) = reader.geometry_any_build().unwrap();
    let mut doc = reader.read_document().unwrap();
    let state = saved.final_state().unwrap();
    let body = &state.bodies[0];
    let names = solidcraft_doc::naming::face_names(body);
    for small in ["F5:face:9", "F5:face:11"] {
        assert!(names.iter().any(|n| n == small), "{small} is one of the saved slivers: {names:?}");
    }
    attach(&mut doc, body.definition_name());
    let path = with_stale_model(dir, name, &doc, &saved);
    let mut s = Session::default();
    let reply = s.execute("doc.open", &json!({"path": path})).unwrap();
    (s.model.state().bodies[0].body.face_count(), warnings(&reply))
}

/// #37506: a joint on a sliver the rebuild merges into its neighbours keeps the saved body. On
/// `F5:face:11` the joint would be left with no face, on `F5:face:9` it would move to the middle
/// of the whole side.
#[test]
fn a_joint_on_a_merged_face_keeps_the_saved_body() {
    use solidcraft_doc::joints::{Joint, JointOrigin, Snap};
    let dir = tempfile::tempdir().unwrap();
    let (faces, said) = open_rib_with(dir.path(), "plain.sc", |_, _| {});
    assert_eq!(faces, 11, "{said}");
    assert!(!said.contains("came out differently"), "{said}");

    for (face, at) in [("F5:face:11", [32.25, 20.0, 3.2]), ("F5:face:9", [32.42, 20.0, 3.06])] {
        let snap = Snap::FaceCenter { pick: Vec3::new(at[0], at[1], at[2]), face: Some(face.into()), x: None, mesh_centre: false };
        let other = Snap::Point { point: Vec3::new(0.0, 0.0, 0.0), z: None, x: None, slot_faces: None };
        let (a, b) = (JointOrigin::new(0, snap), JointOrigin::new(0, other));
        let (faces, said) = open_rib_with(dir.path(), "joint.sc", |doc, _| {
            let joint: Joint = serde_json::from_value(json!({"id": doc.next_id, "name": "Hold", "kind": "rigid", "a": a, "b": b})).unwrap();
            doc.next_id += 1;
            doc.assembly.joints.push(joint);
        });
        assert_eq!(faces, 162, "{face}: {said}");
        assert!(said.contains("came out differently"), "{face}: {said}");
    }
}

/// #37506: a colour on a sliver the rebuild merges would spread over the whole side.
#[test]
fn a_colour_on_a_merged_face_keeps_the_saved_body() {
    let dir = tempfile::tempdir().unwrap();
    for (face, at) in [("F5:face:11", [32.25, 20.0, 3.2]), ("F5:face:9", [32.42, 20.0, 3.06])] {
        let (faces, said) = open_rib_with(dir.path(), "colour.sc", |doc, body| {
            doc.appearances.faces.push(solidcraft_doc::appearance::FaceLook {
                body: body.into(),
                point: Vec3::new(at[0], at[1], at[2]),
                look: solidcraft_doc::appearance::Look::imported([204, 51, 0], 1.0, None),
                name: Some(face.into()),
                strict_name: false,
                certificate: None,
            });
        });
        assert_eq!(faces, 162, "{face}: {said}");
        assert!(said.contains("came out differently"), "{face}: {said}");
    }
}

/// #37506: a joint on an edge that was divided keeps the saved body. A 30 x 20 x 8 block whose
/// top face was cut at x = 12, rebuilt with no cut: the front top edge is two edges as saved
/// (0 to 12 and 12 to 30) and one as rebuilt. The joint is picked on the front face, which is the
/// same in both, at the middle of the left piece (6, 0, 8) or at either of its ends. The bottom
/// front edge is not divided, so a joint on it keeps its place on the rebuilt body.
#[test]
fn a_joint_on_a_divided_edge_keeps_the_saved_body() {
    use solidcraft_doc::joints::{Joint, JointOrigin, Snap, edge_snap, resolve_origin};
    let design = |cut: bool| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 30, "width": 20, "height": 8, "corner": [0, 0, 0]})).unwrap();
        if cut {
            s.execute("solid.split_face", &json!({"faces": [[5, 10, 8]], "body": "Block", "plane": {"origin": [12, 0, 0], "normal": [1, 0, 0]}}))
                .unwrap();
        }
        s
    };
    let (whole, cut) = (design(false), design(true));
    // Saved by a build whose box came out cut: the box's record holds the cut state, and a build
    // that makes another body of the same feature numbers its results otherwise.
    let mut saved = cut.model.saved(&cut.doc).unwrap();
    let features = saved.records["features"].as_array_mut().unwrap();
    let split = features.pop().unwrap();
    assert_eq!(features.len(), 1, "the box alone is left");
    features[0]["state"] = split["state"].clone();
    for number in features[0]["results"].as_object_mut().unwrap().values_mut() {
        *number = json!(number.as_u64().unwrap() + 1);
    }
    assert_eq!(saved.final_state().unwrap().bodies[0].body.face_count(), 7, "the cut block is saved");
    let dir = tempfile::tempdir().unwrap();
    let front = Vec3::new(15.0, 0.0, 4.0);
    let at = |x: f64, z: f64| Vec3::new(x, 0.0, z);
    for (pick, corner, expected, faces) in [
        (at(6.0, 8.0), None, at(6.0, 8.0), 7),
        (at(6.0, 8.0), Some(at(12.0, 8.0)), at(12.0, 8.0), 7),
        (at(6.0, 8.0), Some(at(0.0, 8.0)), at(0.0, 8.0), 7),
        (at(15.0, 0.0), None, at(15.0, 0.0), 6),
    ] {
        let snap = edge_snap(&cut.doc, &cut.model.state(), 0, pick, Some(front), corner).unwrap();
        let other = Snap::Point { point: Vec3::new(0.0, 0.0, 0.0), z: None, x: None, slot_faces: None };
        let (a, b) = (JointOrigin::new(0, snap), JointOrigin::new(0, other));
        let mut doc = (*whole.doc).clone();
        let joint: Joint = serde_json::from_value(json!({"id": doc.next_id, "name": "Hold", "kind": "rigid", "a": a, "b": b})).unwrap();
        doc.next_id += 1;
        doc.assembly.joints.push(joint);
        let path = with_stale_model(dir.path(), "edge.sc", &doc, &saved);
        let mut s = Session::default();
        let said = warnings(&s.execute("doc.open", &json!({"path": path})).unwrap());
        assert_eq!(s.model.state().bodies[0].body.face_count(), faces, "{expected:?}: {said}");
        assert_eq!(said.contains("came out differently"), faces == 7, "{expected:?}: {said}");
        let frame = resolve_origin(&s.doc, &s.model.state(), &s.doc.assembly.joints[0].a).unwrap_or_else(|e| panic!("{expected:?}: {e}"));
        let origin = Vec3::new(frame[3][0], frame[3][1], frame[3][2]);
        assert!((origin.x - expected.x).abs() + (origin.y - expected.y).abs() + (origin.z - expected.z).abs() < 1e-6, "{expected:?}: {origin:?}");
    }
}

/// The sheet `U` and the solid `V` of [`split_faces_kept_as_saved_keep_their_pieces_apart`] on the
/// outline whose bottom side is at `y = bottom`, each split along a spline across its left arm.
fn split_outlines(bottom: i32) -> Session {
    let plane = |z: i32| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let outline = json!({"points": [[0, bottom], [40, bottom], [40, 30], [30, 30], [30, 0], [10, 0], [10, 30], [0, 30]], "closed": true});
    let wave = json!({"points": [[0, 15], [10.0 / 3.0, 16], [20.0 / 3.0, 14], [10, 15]], "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1]});
    let mut s = Session::default();
    for (id, p) in [
        ("sketch.create", json!({"name": "Outline", "plane": plane(0)})),
        ("sketch.line", outline.clone()),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch": "Outline", "body_name": "U"})),
        ("sketch.create", json!({"name": "Wave", "plane": plane(0)})),
        ("sketch.spline.control_knots", wave.clone()),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch": "Wave", "curves": ["s1"], "distance": 10, "direction": "symmetric", "body_name": "W"})),
        ("solid.split_face", json!({"body": "U", "faces": [[20, -5, 0]], "tool": {"body": "W", "point": [5, 15, 0]}})),
        ("sketch.create", json!({"name": "Outline2", "plane": plane(20)})),
        ("sketch.line", outline),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Outline2", "distance": 5, "body_name": "V"})),
        ("sketch.create", json!({"name": "Wave2", "plane": plane(25)})),
        ("sketch.spline.control_knots", wave),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch": "Wave2", "curves": ["s1"], "distance": 4, "direction": "symmetric", "body_name": "X"})),
        ("solid.split_face", json!({"body": "V", "faces": [[20, -5, 25]], "tool": {"body": "X", "point": [5, 15, 25]}})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

/// #42898: two bodies on the outline (0, -10) (40, -10) (40, 30) (30, 30) (30, 0) (10, 0) (10, 30)
/// (0, 30), of 40 x 40 - 20 x 30 = 1000 mm² ([`split_outlines`]): the sheet `U`, and `V`, the
/// outline extruded 5 mm. Split Face cuts the face of `U` and the top of `V` along a spline across
/// the left arm, from (0, 15) to (10, 15), whose control points' heights 15, 16, 14, 15 average 15:
/// 10 x 15 = 150 mm² of the arm lies under it, so the pieces are 10 x 30 - 150 = 150 mm² and
/// 1000 - 150 = 850 mm². The file's saved model holds these bodies, but its design draws the
/// outline's bottom side at y = -11 ([`saved_with_bodies_of`]), so both bodies come out differently
/// when it opens and are kept as saved.
///
/// The kept bodies have the saved ones' faces, edges, vertices and face areas, counted as the
/// kernel counts them and as Measure does, which counts the pieces of one plane as one face where
/// nothing split it on purpose. `U`: 2 faces; the 8 sides, the 2 the spline ends on cut in two,
/// and the spline: 8 + 2 + 1 = 11 edges; 8 + 2 = 10 vertices. Measured: the spline and each
/// piece's rim, 3 edges, between the spline's 2 ends. `V`: the extrusion's 10 faces, 24 edges and
/// 16 vertices, and 1, 3 and 2 more: 11, 27 and 18, counted either way.
#[test]
fn split_faces_kept_as_saved_keep_their_pieces_apart() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_with_bodies_of(dir.path(), &split_outlines(-11), &split_outlines(-10), |_| ());
    let (_, saved) = solidcraft_io::read_design_with_stale_model(&std::fs::read(&path).unwrap()).unwrap();
    let saved = saved.final_state().unwrap();
    let mut s = Session::default();
    let said = warnings(&s.execute("doc.open", &json!({"path": path})).unwrap());
    let measured = s.execute("inspect.measure", &json!({})).unwrap();
    let now = s.model.state();
    let areas = |b: &solidcraft_kernel::Body| {
        let mut areas: Vec<f64> = (0..b.face_count()).map(|f| b.face_area(f).unwrap().unwrap()).collect();
        areas.sort_by(f64::total_cmp);
        areas
    };
    for (name, kernel, merged) in [("U", [2, 11, 10], [2, 3, 2]), ("V", [11, 27, 18], [11, 27, 18])] {
        assert!(
            said.contains(&format!("{name} came out differently")) && said.contains(&format!("the base feature {name} Saved Model")),
            "{name}: {said}"
        );
        let was = &saved.body(name).unwrap().body;
        let m = solidcraft_kernel::measure(was).unwrap();
        assert_eq!(([m.faces, m.edges, m.vertices], [m.merged.faces, m.merged.edges, m.merged.vertices]), (kernel, merged), "{name}: as saved");
        let shown = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap();
        let count = |of: &Value| ["faces", "edges", "vertices"].map(|k| of[k].as_u64().unwrap() as usize);
        assert_eq!((count(&shown["kernel"]), count(shown)), (kernel, merged), "{name}: kept");
        let (was, is) = (areas(was), areas(&now.body(name).unwrap().body));
        assert!(was.len() == is.len() && was.iter().zip(&is).all(|(a, b)| (a - b).abs() <= 1e-9 * a.max(1.0)), "{name}: {was:?} saved, {is:?} kept");
        for piece in [150.0, 850.0] {
            assert!(is.iter().any(|a| (a - piece).abs() < 1e-6 * piece), "{name}: a piece of {piece} mm² in {is:?}");
        }
    }
    crate::wait_for_kept_designs();
}

/// Block 10 x 20 x 30 with a round of `r` along an upright edge, Other a cube of `side`.
fn rounded_block(r: &str, side: &str) -> Session {
    let mut s = Session::default();
    for (name, value) in [("r", "2 mm"), ("side", "5 mm")] {
        s.execute("parameters.add", &json!({"name": name, "expression": value})).unwrap();
    }
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[10, 20, 15]], "radius": "r", "name": "Round"})).unwrap();
    s.execute("solid.box", &json!({"body_name": "Other", "corner": [50, 0, 0], "length": "side", "width": "side", "height": "side"})).unwrap();
    for (name, value) in [("r", r), ("side", side)] {
        s.execute("parameters.change", &json!({"name": name, "expression": value})).unwrap();
    }
    s
}

/// The design [`rounded_block`] makes with a round of `r` now, saved by another build in which
/// Round failed and Other came out 6 mm wide instead of 5.
fn saved_with_a_failed_round(dir: &std::path::Path, r: &str) -> std::path::PathBuf {
    let (this_build, other) = (rounded_block(r, "5 mm"), rounded_block("50 mm", "6 mm"));
    assert!(other.model.results.iter().any(|r| r.name == "Round" && r.error.is_some()));
    // The other build's model under this design's inputs.
    let mut saved = other.model.saved(&other.doc).unwrap();
    let ours: Vec<Value> = this_build
        .model
        .saved(&this_build.doc)
        .map(|own| own.records["features"].as_array().unwrap().iter().map(|f| f["fingerprint"].clone()).collect())
        .unwrap();
    for (feature, fingerprint) in saved.records["features"].as_array_mut().unwrap().iter_mut().zip(ours) {
        feature["fingerprint"] = fingerprint;
        if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
            for number in tag.values_mut() {
                *number = json!(number.as_u64().unwrap() + 1);
            }
        }
    }
    with_stale_model(dir, "failed-round.sc", &this_build.doc, &saved)
}

/// Block without its round (10 x 20 x 30), and with it: a corner of (1 - pi / 4) r^2 less, 30 tall.
const SHARP: f64 = 6000.0;
const ROUND: f64 = SHARP - (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 30.0;

/// The volumes of Block and Other.
#[track_caller]
fn holds(s: &Session, block: f64, other: f64, when: &str) {
    let got = (volume(s, "Block"), volume(s, "Other"));
    assert!((got.0 - block).abs() < 1e-6 && (got.1 - other).abs() < 1e-6, "{when}: {got:?}, not {:?}", (block, other));
    assert_eq!(s.model.state().bodies.len(), 2, "{when}");
}

/// A body the saved model has without a step that failed then and builds now is shown as rebuilt,
/// which is said, and Undo gives the saved body. A body that came out differently for another
/// reason is kept as saved all the same (#37848). So for a script's open and for a window's.
#[test]
fn a_body_saved_without_a_step_that_builds_now_is_shown_as_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_with_a_failed_round(dir.path(), "2 mm");
    for window in [false, true] {
        let mut s = Session { open_stale: window.then(|| Box::new(|_: _| ()) as _), ..Session::default() };
        let reply = s.execute("doc.open", &json!({"path": path})).unwrap();
        let said = if window {
            assert!(s.rechecking(), "{reply}");
            holds(&s, SHARP, 216.0, "as saved at first");
            s.settle_recheck(true).join(" ")
        } else {
            warnings(&reply)
        };
        assert!(said.contains("Round failed when this design was saved") && said.contains("so Block is shown as rebuilt"), "{said}");
        assert!(said.contains("Undo shows it as it was saved"), "{said}");
        assert!(said.contains("Other came out differently") && !said.contains("Block came out differently"), "{said}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        holds(&s, ROUND, 216.0, "Block rebuilt, Other as saved");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, SHARP, 216.0, "Undo: both as saved");
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, ROUND, 216.0, "Redo: Block rebuilt again");
        // An edit of the step shows at once.
        s.execute("parameters.change", &json!({"name": "r", "expression": "4 mm"})).unwrap();
        holds(&s, SHARP - 4.0 * (SHARP - ROUND), 216.0, "a round of 4");
    }
    crate::wait_for_kept_designs();
}

/// The same design edited before its rebuild ended: the edit stays, Block is shown with its round,
/// and Undo gives the saved body with the edit.
#[test]
fn a_step_that_builds_now_shows_in_a_design_edited_before_the_rebuild_ended() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_with_a_failed_round(dir.path(), "2 mm");
    let mut s = Session { open_stale: Some(Box::new(|_| ())), ..Session::default() };
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s.execute("parameters.add", &json!({"name": "later", "expression": "7 mm"})).unwrap();
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("so Block is shown as rebuilt") && said.contains("Undo shows it as it was saved"), "{said}");
    holds(&s, ROUND, 216.0, "Block rebuilt, Other as saved");
    s.execute("edit.undo", &json!({})).unwrap();
    holds(&s, SHARP, 216.0, "Undo: both as saved");
    assert!(s.doc.params.iter().any(|p| p.name == "later"), "the edit stays");
    crate::wait_for_kept_designs();
}

/// Boxes made before that rebuild ended, one of them undone again: the features that keep the saved
/// bodies, in the design shown and in the one Undo gives, take no number either box was given.
#[test]
fn undo_to_a_body_saved_without_a_step_that_builds_now_reuses_no_feature_number() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_with_a_failed_round(dir.path(), "2 mm");
    for stays in [false, true] {
        let mut s = Session { open_stale: Some(Box::new(|_| ())), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let opened = s.doc.clone();
        let mut boxed = |name: &str, x: i32| {
            let made =
                s.execute("solid.box", &json!({"body_name": name, "corner": [x, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}));
            made.unwrap()["feature"].as_u64().unwrap()
        };
        let mut given = vec![boxed("First", 300)];
        if stays {
            given.push(boxed("Second", 400));
        }
        s.execute("edit.undo", &json!({})).unwrap();
        s.settle_recheck(true);
        let keeping = |s: &Session, what: &str| {
            let own = |id: &u64| opened.feature(*id).is_none() && !(stays && *id == given[0]);
            let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).filter(own).collect();
            assert!(!ids.is_empty(), "{what}, {stays}: no body is kept as saved");
            assert!(
                ids.iter().all(|id| !given.contains(id) && *id < s.issued_ids),
                "{what}, {stays}: {ids:?}, given {given:?}, next {}",
                s.issued_ids
            );
            let first = s.model.state().bodies.iter().any(|b| b.name == "First");
            assert_eq!(first, stays, "{what}");
        };
        keeping(&s, "Block rebuilt, Other as saved");
        s.execute("edit.undo", &json!({})).unwrap();
        keeping(&s, "Undo: both as saved");
    }
    crate::wait_for_kept_designs();
}

/// While a step still fails, every body that came out differently is kept as saved, as before.
#[test]
fn a_step_that_still_fails_keeps_every_saved_body() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_with_a_failed_round(dir.path(), "50 mm");
    let mut s = Session::default();
    let reply = s.execute("doc.open", &json!({"path": path})).unwrap();
    let said = warnings(&reply);
    assert!(said.contains("Other came out differently") && !said.contains("shown as rebuilt"), "{said}");
    holds(&s, SHARP, 216.0, "as saved");
    s.execute("edit.undo", &json!({})).unwrap();
    holds(&s, SHARP, 125.0, "Undo: as rebuilt");
    crate::wait_for_kept_designs();
}

/// A box with all 12 edges rounded by `r`, whose flat faces leave a core of `core`:
/// the core, a slab of `r` on each face, a quarter cylinder on each edge, an eighth of a ball
/// at each corner.
fn rounded_box(core: [f64; 3], r: f64) -> f64 {
    let [a, b, c] = core;
    let pi = std::f64::consts::PI;
    a * b * c + 2.0 * r * (a * b + b * c + c * a) + pi * r * r * (a + b + c) + 4.0 / 3.0 * pi * r * r * r
}

/// Two designs with a shell the release that saved them refused and this build makes, so the file
/// holds the solid body and an error (#37848).
///
/// `failed-shell-far-out-0.69.0.sc`: a 20 mm cube rounded by 3 with a 1 mm wall, at
/// (20000, -30000, 5000). `failed-shell-large-0.70.0.sc`: a 60 x 40 x 25 m block rounded by 5 m
/// with a 3 m wall. The wall's inner side is the same core rounded by the radius less the wall.
#[test]
fn a_shell_older_releases_failed_to_build_shows_when_the_design_opens() {
    let far = ("failed-shell-far-out-0.69.0.sc", [14.0; 3], 3.0, 1.0);
    let large = ("failed-shell-large-0.70.0.sc", [50000.0, 30000.0, 15000.0], 5000.0, 3000.0);
    for (file, core, r, wall) in [far, large] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let solid = rounded_box(core, r);
        let hollow = solid - rounded_box(core, r - wall);
        let is = |s: &Session, want: f64, when: &str| {
            let got = volumes(s);
            assert!(got.len() == 1 && (got[0].1 - want).abs() < 1e-8 * want, "{file}, {when}: {got:?}, not {want}");
        };
        // Twice each way: what an open keeps on this machine does not hide it from the next.
        for window in [false, false, true, true] {
            let mut s = Session { open_stale: window.then(|| Box::new(|_: _| ()) as _), ..Session::default() };
            let reply = s.execute("doc.open", &json!({"path": path})).unwrap();
            // A window may show it rebuilt at once, where the file holds no result for the failed step.
            let said = if window { s.settle_recheck(true).join(" ") } else { warnings(&reply) };
            assert!(said.contains("Hollow failed when this design was saved") && said.contains("so B is shown as rebuilt"), "{said}");
            is(&s, hollow, "rebuilt");
            assert!(said.contains("Undo shows it as it was saved"), "{file}: {said}");
            s.execute("edit.undo", &json!({})).unwrap();
            is(&s, solid, "Undo");
            crate::wait_for_kept_designs();
        }
    }
    crate::wait_for_kept_designs();
}

/// A 10 x 20 x 30 Block a newer version made with a feature the version before can't read, opened
/// there, worked on (`later`), saved, and brought back: the file, with that feature built again as
/// a box `height` tall (#38762). The older version kept the body as `Block Saved Model`.
fn saved_by_a_version_that_cant_read_it(dir: &std::path::Path, height: f64, later: impl Fn(&mut Session)) -> std::path::PathBuf {
    let boxed = |height: f64| {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": height})).unwrap();
        s
    };
    let later = |s: &mut Session| {
        let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Box1", "Block Saved Model"], "kept, with no rebuilt body to take away");
        later(s);
    };
    saved_without_reading_the_last_feature(dir, &boxed(30.0), boxed(height).doc.features[0].kind.clone(), later)
}

/// [`saved_by_a_version_that_cant_read_it`] for the last feature of `first`, which this build then
/// reads as `again`.
fn saved_without_reading_the_last_feature(
    dir: &std::path::Path,
    first: &Session,
    again: solidcraft_doc::FeatureKind,
    later: impl Fn(&mut Session),
) -> std::path::PathBuf {
    use solidcraft_doc::{FeatureKind, newer_file::RawFeature};
    let mut unread = (*first.doc).clone();
    let at = unread.features.len() - 1;
    unread.features[at].kind = FeatureKind::NewerFileFeature { raw: RawFeature(Box::new(json!({"type": "gyroid_lattice"}))) };
    let mut older = Session::opened(unread, None);
    crate::cmd::open_saved_model::keep_saved_model(&mut older, &first.model.saved(&first.doc).unwrap());
    later(&mut older);
    let saved = older.model.saved(&older.doc).unwrap();
    let mut back = (*older.doc).clone();
    back.features[at].kind = again;
    with_stale_model(dir, "back.sc", &back, &saved)
}

/// The design opened by a script, and by a window once its rebuild ended, with what each says.
pub(super) fn opened_both_ways(path: &std::path::Path) -> [(Session, String); 2] {
    let mut script = Session::default();
    let said = warnings(&script.execute("doc.open", &json!({"path": path})).unwrap());
    let mut window = windowed();
    window.execute("doc.open", &json!({"path": path})).unwrap();
    let told = window.settle_recheck(true).join("\n");
    [(script, said), (window, told)]
}

/// #38762: the body a newer feature makes is there once when the design comes back from a version
/// that can't read that feature, and what that version put on its copy is on the body.
#[test]
fn a_body_an_older_version_kept_is_there_once_when_its_feature_builds_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |s| {
        s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
    });
    let rounded = 6000.0 - (4.0 - std::f64::consts::PI) * 20.0;
    for (s, said) in opened_both_ways(&path) {
        let now = volumes(&s);
        assert!(now.len() == 1 && now[0].0 == "Block" && (now[0].1 - rounded).abs() < 1e-6, "{now:?}: {said}");
        let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Box1", "Fillet1"], "{said}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert!(said.contains("Box1 builds Block again") && said.contains("Block Saved Model, is left out"), "{said}");
        assert!(s.undo.is_empty(), "part of opening the design: nothing to undo");
    }
    crate::wait_for_kept_designs();
}

/// The clean-up is part of opening the design: with another body kept as saved because it came out
/// differently, Undo shows that one as rebuilt, and Block is there once still. In a window, so does
/// undoing a Hide made while the design was still rebuilding.
#[test]
fn undo_after_opening_never_brings_a_doubled_body_back() {
    use solidcraft_doc::{FeatureKind, newer_file::RawFeature};
    let dir = tempfile::tempdir().unwrap();
    let boxes = |other: f64| {
        let mut s = Session::default();
        let far = json!({"body_name": "Other", "corner": [100, 0, 0], "length": 10, "width": 10, "height": other});
        s.execute("solid.box", &far).unwrap();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30, "operation": "new"})).unwrap();
        s
    };
    let (first, taller) = (boxes(10.0), boxes(20.0));
    // An older version that can't read the second box saves its body as a copy; this build reads that
    // box again, and builds the first one taller.
    let mut unread = (*first.doc).clone();
    unread.features[1].kind = FeatureKind::NewerFileFeature { raw: RawFeature(Box::new(json!({"type": "gyroid_lattice"}))) };
    let mut older = Session::opened(unread, None);
    crate::cmd::open_saved_model::keep_saved_model(&mut older, &first.model.saved(&first.doc).unwrap());
    let mut back = (*older.doc).clone();
    for i in [0, 1] {
        back.features[i].kind = taller.doc.features[i].kind.clone();
    }
    let path = with_stale_model(dir.path(), "both.sc", &back, &older.model.saved(&older.doc).unwrap());
    let holds = |s: &Session, other: f64, said: &str| {
        let mut now = volumes(s);
        now.sort_by(|a, b| a.0.cmp(&b.0));
        let want = [("Block", 6000.0), ("Other", other)];
        assert!(now.len() == 2 && now.iter().zip(want).all(|(n, w)| n.0 == w.0 && (n.1 - w.1).abs() < 1e-6), "{now:?}: {said}");
    };
    for (mut s, said) in opened_both_ways(&path) {
        holds(&s, 1000.0, &said);
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, 2000.0, &said);
        assert!(s.undo.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, 1000.0, &said);
    }

    let mut window = windowed();
    window.execute("doc.open", &json!({"path": path})).unwrap();
    window.execute("browser.visibility", &json!({"items": ["Other"], "visible": false})).unwrap();
    let said = window.settle_recheck(true).join("\n");
    holds(&window, 1000.0, &said);
    while !window.undo.is_empty() {
        window.execute("edit.undo", &json!({})).unwrap();
        holds(&window, 2000.0, &said);
    }
    crate::wait_for_kept_designs();
}

/// So it is in a design whose step has an older version's name for the top of a block, as a piece of the
/// round beside it (#36528): undoing a box added while the design was still rebuilding brings neither
/// the second Block nor the old name back.
#[test]
fn undo_with_a_face_named_by_an_older_version_never_brings_a_doubled_body_back() {
    use solidcraft_doc::{FeatureKind, newer_file::RawFeature};
    let dir = tempfile::tempdir().unwrap();
    let boxes = |other: f64| {
        let mut s = Session::default();
        for (name, corner, size) in [("Other", 100, [10.0, 10.0, other]), ("Block", 0, [10.0, 20.0, 30.0]), ("Long", 200, [40.0, 30.0, 10.0])] {
            let [length, width, height] = size;
            let made = json!({"body_name": name, "corner": [corner, 0, 0], "length": length, "width": width, "height": height, "operation": "new"});
            s.execute("solid.box", &made).unwrap();
        }
        s.execute("solid.fillet", &json!({"edges": [[240, 15, 10]], "radius": 2})).unwrap();
        let copy = json!({"faces": [[220, 15, 10]], "distance": 0, "body": "Long", "body_name": "Copy", "name": "Copied"});
        s.execute("surface.offset", &copy).unwrap();
        s
    };
    let (first, taller) = (boxes(10.0), boxes(20.0));
    let mut unread = (*first.doc).clone();
    unread.features[1].kind = FeatureKind::NewerFileFeature { raw: RawFeature(Box::new(json!({"type": "gyroid_lattice"}))) };
    let mut older = Session::opened(unread, None);
    crate::cmd::open_saved_model::keep_saved_model(&mut older, &first.model.saved(&first.doc).unwrap());
    let mut back = (*older.doc).clone();
    for i in [0, 1] {
        back.features[i].kind = taller.doc.features[i].kind.clone();
    }
    let names = |s: &Session| s.doc.find_feature("Copied").unwrap().face_names.clone();
    assert_eq!(names(&first), ["F3:+z"]);
    back.features.iter_mut().find(|f| f.name == "Copied").unwrap().face_names = vec!["F4:blend(F3:+x|F3:+z)#3".into()];
    back.rounds_named_before = true;
    let path = with_stale_model(dir.path(), "named.sc", &back, &older.model.saved(&older.doc).unwrap());
    let holds = |s: &Session, want: &[&str], other: f64, said: &str| {
        let state = s.model.state();
        let mut bodies: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
        bodies.sort_unstable();
        assert_eq!(bodies, want, "{said}");
        assert!((volume(s, "Block") - 6000.0).abs() < 1e-6 && (volume(s, "Other") - other).abs() < 1e-6, "{:?}: {said}", volumes(s));
        assert_eq!(names(s), ["F3:+z"], "{said}");
        // The top without the 2 mm of the round: 38 x 30 mm^2.
        let area = solidcraft_kernel::measure(&state.body("Copy").unwrap().body).unwrap().area;
        assert!((area - 1140.0).abs() < 1e-6, "{area}: {said}");
    };
    let mut window = windowed();
    window.execute("doc.open", &json!({"path": path})).unwrap();
    let added = json!({"body_name": "Added", "corner": [300, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"});
    window.execute("solid.box", &added).unwrap();
    let said = window.settle_recheck(true).join("\n");
    holds(&window, &["Added", "Block", "Copy", "Long", "Other"], 1000.0, &said);
    // The rebuilt Other first, then without the box.
    window.execute("edit.undo", &json!({})).unwrap();
    holds(&window, &["Added", "Block", "Copy", "Long", "Other"], 2000.0, &said);
    window.execute("edit.undo", &json!({})).unwrap();
    holds(&window, &["Block", "Copy", "Long", "Other"], 2000.0, &said);
    assert!(window.undo.is_empty());
    crate::wait_for_kept_designs();
}

/// Where the feature now builds another shape, the body as it was saved stays, and hides it.
#[test]
fn a_body_an_older_version_kept_hides_one_that_came_out_differently() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 40.0, |_| {});
    for (mut s, said) in opened_both_ways(&path) {
        let now = volumes(&s);
        assert!(now.len() == 1 && (now[0].1 - 6000.0).abs() < 1e-6, "{now:?}: {said}");
        let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Box1", "Remove Block", "Block Saved Model"], "{said}");
        assert!(said.contains("hides the rebuilt one") && said.contains("timeline.use_rebuilt"), "{said}");
        assert!(s.undo.is_empty(), "part of opening the design: nothing to undo");
        s.execute("timeline.use_rebuilt", &json!({})).unwrap();
        assert!((volume(&s, "Block") - 8000.0).abs() < 1e-6 && volumes(&s).len() == 1);
    }
    crate::wait_for_kept_designs();
}

/// An older version kept a 10 x 20 x 30 mm Block (6000 mm³) without a Remove because it could
/// not read the box feature. Opening here builds it 40 mm tall, so adds the Remove to hide it.
/// Suppressing that box again must leave the saved 6000 mm³ body and no error on the Remove.
#[test]
fn a_remove_added_when_an_unread_body_builds_again_allows_it_to_disappear() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 40.0, |_| {});
    for (mut s, said) in opened_both_ways(&path) {
        let remove = s.kept_as_saved()[0].remove.unwrap();
        assert!(s.doc.feature(remove).unwrap().added_by_open.is_some(), "{said}");
        assert!(s.model.result(remove).unwrap().error.is_none(), "{said}");
        assert_eq!(volumes(&s).len(), 1, "{said}");
        assert!((volume(&s, "Block") - 6000.0).abs() < 1e-6, "{said}");
        let feature = s.doc.features[0].id;
        s.execute("timeline.suppress", &json!({"feature": feature, "suppressed": true})).unwrap();
        check_missing_remove_after_reopen(&mut s, remove, "Block", 6000.0, dir.path());
    }
    crate::wait_for_kept_designs();
}

/// The body an older version kept can contain others, which it took away (`Remove Bodies in Block`,
/// #35653). Built again, it is there once too: as saved where a block and its cube stay apart now, as
/// rebuilt where they are joined again. The copies that version made of it keep their names, and a
/// design it is linked into gets each body once.
#[test]
fn a_kept_body_that_contains_others_is_there_once_when_it_builds_again() {
    use solidcraft_doc::{FeatureKind, newer_file::RawFeature};
    for (pairs, joined, copies) in [(1, false, 0), (1, true, 0), (2, false, 0), (2, true, 0), (1, false, 1), (1, true, 1)] {
        let what = format!("{pairs} blocks, joined again: {joined}, {copies} copies");
        let dir = tempfile::tempdir().unwrap();
        let mut first = Session::default();
        for (i, (block, cube)) in [("Block", "Other"), ("Slab", "Peg")].into_iter().take(pairs).enumerate() {
            let (x, side) = (100 * i, 100 * i + 10);
            let whole = json!({"body_name": block, "length": 10, "width": 20, "height": 30, "corner": [x, 0, 0], "operation": "new"});
            first.execute("solid.box", &whole).unwrap();
            let small = json!({"body_name": cube, "length": 5, "width": 5, "height": 5, "corner": [side, 2, 5], "operation": "new"});
            first.execute("solid.box", &small).unwrap();
            first.execute("solid.combine", &json!({"target": block, "tools": [cube], "operation": "join"})).unwrap();
        }
        // Three features for each block: itself, its cube and the join.
        let mut unread = (*first.doc).clone();
        for of_block in unread.features.chunks_mut(3) {
            of_block[0].kind = FeatureKind::NewerFileFeature { raw: RawFeature(Box::new(json!({"type": "gyroid_lattice"}))) };
            of_block[2].suppressed = true;
        }
        let mut older = Session::opened(unread, None);
        crate::cmd::open_saved_model::keep_saved_model(&mut older, &first.model.saved(&first.doc).unwrap());
        assert_eq!(older.doc.features.iter().filter(|f| f.name.starts_with("Remove Bodies in ")).count(), pairs, "the case this is about");
        if copies > 0 {
            let row = json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 1 + copies, "spacing1": 40});
            older.execute("solid.pattern.rectangular", &row).unwrap();
        }
        let shown = placed(&mut older);
        assert!(shown.len() == pairs + copies && shown.iter().all(|(_, volume, _)| *volume == 6_125_000), "{what}: {shown:?}");
        let mut back = (*older.doc).clone();
        for (of_block, read) in back.features.chunks_mut(3).zip(first.doc.features.chunks(3)) {
            of_block[0].kind = read[0].kind.clone();
            of_block[2].suppressed = !joined;
        }
        let path = with_stale_model(dir.path(), "back.sc", &back, &older.model.saved(&older.doc).unwrap());
        for (mut s, said) in opened_both_ways(&path) {
            assert_eq!(placed(&mut s), shown, "{what}: {said}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {said}");
            assert_eq!(said.matches("again, which").count(), pairs, "{what}, each is said: {said}");
            assert!(s.undo.is_empty(), "{what}, part of opening the design: nothing to undo");
            if !joined && copies == 0 {
                s.execute("timeline.use_rebuilt", &json!({})).unwrap();
                assert_eq!(volumes(&s).len(), 2 * pairs, "{what}: {:?}", volumes(&s));
                assert!((volume(&s, "Block") - 6000.0).abs() < 1e-6 && (volume(&s, "Other") - 125.0).abs() < 1e-6, "{what}");
            }
        }
        let mut linked = Session::default();
        let reply = linked.execute("component.insert_design", &json!({"path": path})).unwrap();
        let places = |bodies: Vec<(String, i64, [i64; 3])>| {
            bodies.into_iter().map(|(_, volume, low)| (volume, low)).collect::<std::collections::BTreeSet<_>>()
        };
        let now = placed(&mut linked);
        assert!(now.len() == shown.len() && places(now) == places(shown), "{what}, linked: {reply}");
    }
    crate::wait_for_kept_designs();
}

/// Two bodies that were both there when the design was saved, the Remove feature deleted by hand,
/// are both meant: nothing is left out and nothing is said, and both stay after Undo.
#[test]
fn a_kept_body_and_its_rebuilt_one_both_shown_when_saved_stay_two() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    let remove = s.kept_as_saved()[0].remove.unwrap();
    s.execute("timeline.delete", &json!({"feature": remove})).unwrap();
    let two = volumes(&s);
    assert_eq!(two.len(), 3, "the two Blocks and Other: {two:?}");
    let path = with_stale_model(dir.path(), "two.sc", &s.doc, &s.model.saved(&s.doc).unwrap());
    for (mut s, said) in opened_both_ways(&path) {
        assert_eq!(volumes(&s), two, "{said}");
        assert!(!said.contains("again"), "{said}");
        // Undo takes neither away: not right after opening, and not after a change.
        assert!(s.execute("edit.undo", &json!({})).is_err(), "nothing to undo: {said}");
        assert_eq!(volumes(&s), two, "{said}");
        s.execute("browser.visibility", &json!({"items": ["Other"], "visible": false})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(volumes(&s), two, "{said}");
    }
    crate::wait_for_kept_designs();
}

/// An edit made in the window before the rebuild ended leaves one body too.
#[test]
fn an_edit_before_the_rebuild_ended_leaves_one_body_of_the_two() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |_| {});
    let mut s = windowed();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s.execute("solid.box", &json!({"body_name": "Other", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
    let said = s.settle_recheck(true).join("\n");
    let mut names: Vec<String> = volumes(&s).into_iter().map(|(name, _)| name).collect();
    names.sort();
    assert_eq!(names, ["Block", "Other"], "{said}");
    s.execute("edit.undo", &json!({})).unwrap();
    let now = volumes(&s);
    assert!(now.len() == 1 && now[0].0 == "Block" && (now[0].1 - 6000.0).abs() < 1e-6, "the edit undone, Block there once: {now:?}");
    assert!(s.undo.is_empty());
    crate::wait_for_kept_designs();
}

/// #40493: two edits made in the window before the rebuild ends leave one copy of Block at the
/// step between them too, and saving after Undo writes only that one copy.
#[test]
fn undo_between_two_edits_made_before_the_rebuild_ended_leaves_one_body() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |_| {});
    let mut s = windowed();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s.execute("solid.box", &json!({"body_name": "First", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
    s.execute("solid.box", &json!({"body_name": "Second", "corner": [200, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new"})).unwrap();
    let said = s.settle_recheck(true).join("\n");
    let bodies = |s: &Session| {
        let mut now = volumes(s);
        now.sort_by(|a, b| a.0.cmp(&b.0));
        now
    };
    let holds = |s: &Session, want: &[(&str, f64)], what: &str| {
        let now = bodies(s);
        assert!(
            now.len() == want.len() && now.iter().zip(want).all(|(n, w)| n.0 == w.0 && (n.1 - w.1).abs() < 1e-6),
            "{what}: got {now:?}, want {want:?}: {said}"
        );
    };
    holds(&s, &[("Block", 6000.0), ("First", 125.0), ("Second", 216.0)], "after settle");
    s.execute("edit.undo", &json!({})).unwrap();
    holds(&s, &[("Block", 6000.0), ("First", 125.0)], "after first undo");
    let saved = dir.path().join("after-undo.sc");
    s.execute("file.save", &json!({"path": saved})).unwrap();
    let mut reopened = Session::default();
    reopened.execute("doc.open", &json!({"path": saved})).unwrap();
    holds(&reopened, &[("Block", 6000.0), ("First", 125.0)], "saved after undo and reopened");
    s.execute("edit.undo", &json!({})).unwrap();
    holds(&s, &[("Block", 6000.0)], "after second undo");
    assert!(s.undo.is_empty());
    s.execute("edit.redo", &json!({})).unwrap();
    holds(&s, &[("Block", 6000.0), ("First", 125.0)], "after first redo");
    s.execute("edit.redo", &json!({})).unwrap();
    holds(&s, &[("Block", 6000.0), ("First", 125.0), ("Second", 216.0)], "after second redo");
    crate::wait_for_kept_designs();
}

/// #40493 edge cases: differing rebuilt shape (Remove inserted), a feature on the kept body in an
/// intermediate undo step, edits undone into the redo stack before the rebuild ends, and an
/// intentional two-body file whose copies must stay two.
#[test]
fn undo_and_redo_steps_during_rebuild_never_bring_a_doubled_body_back() {
    use solidcraft_doc::{FeatureKind, newer_file::RawFeature};
    let holds = |s: &Session, want: &[(&str, f64)], what: &str| {
        let mut now = volumes(s);
        now.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(
            now.len() == want.len() && now.iter().zip(want).all(|(n, w)| n.0 == w.0 && (n.1 - w.1).abs() < 1e-4),
            "{what}: got {now:?}, want {want:?}"
        );
    };

    // 1. Rebuilt body differs (height 40 vs saved 30): the saved copy stays and hides the rebuilt
    //    one at the intermediate undo step too (Remove Block is inserted there as well), and no
    //    synthetic Remove feature reuses an id already issued to First or Second (#28014).
    {
        let dir = tempfile::tempdir().unwrap();
        let path = saved_by_a_version_that_cant_read_it(dir.path(), 40.0, |_| {});
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let first_id = s
            .execute("solid.box", &json!({"body_name": "First", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let second_id = s
            .execute("solid.box", &json!({"body_name": "Second", "corner": [200, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        s.settle_recheck(true);
        let check_remove_ids = |s: &Session, what: &str| {
            let remove_ids: Vec<u64> = s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Remove { .. })).map(|f| f.id).collect();
            assert!(!remove_ids.is_empty(), "{what}: expected Remove feature in {:?}", s.doc.features);
            for id in remove_ids {
                assert!(
                    id != first_id && id != second_id && id < s.issued_ids,
                    "{what}: synthetic Remove id {id} must not reuse First ({first_id}) or Second ({second_id}) and must stay below issued_ids ({})",
                    s.issued_ids
                );
            }
        };
        holds(&s, &[("Block", 6000.0), ("First", 125.0), ("Second", 216.0)], "differing: after settle");
        check_remove_ids(&s, "differing: after settle");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0), ("First", 125.0)], "differing: after first undo");
        check_remove_ids(&s, "differing: after first undo");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0)], "differing: after second undo");
        check_remove_ids(&s, "differing: after second undo");
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0), ("First", 125.0)], "differing: after first redo");
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0), ("First", 125.0), ("Second", 216.0)], "differing: after second redo");
    }

    // 2. First edit during rebuild is a fillet on Block's face, second is a box: undoing the box
    //    leaves one rounded Block whose fillet still succeeds on Box1.
    {
        let dir = tempfile::tempdir().unwrap();
        let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |_| {});
        let rounded = 6000.0 - (4.0 - std::f64::consts::PI) * 20.0;
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Second", "corner": [200, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new"}))
            .unwrap();
        s.settle_recheck(true);
        holds(&s, &[("Block", rounded), ("Second", 216.0)], "fillet: after settle");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", rounded)], "fillet: after first undo");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "fillet rebound cleanly: {:?}", s.model.results);
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0)], "fillet: after second undo");
    }

    // 3. Edit made and undone before the first rebuild ends (so doc matches opened and redo holds
    //    the edited design): Redo after settle shows Block once (same height and differing height,
    //    with no synthetic Remove reusing First's id).
    for height in [30.0, 40.0] {
        let dir = tempfile::tempdir().unwrap();
        let path = saved_by_a_version_that_cant_read_it(dir.path(), height, |_| {});
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let first_id = s
            .execute("solid.box", &json!({"body_name": "First", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        s.settle_recheck(true);
        holds(&s, &[("Block", 6000.0)], "redo-only: after settle");
        for f in &s.doc.features {
            if matches!(f.kind, FeatureKind::Remove { .. }) {
                assert_ne!(f.id, first_id, "redo-only h={height}: Remove on opened must not reuse First ({first_id})");
            }
        }
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0), ("First", 125.0)], "redo-only: after redo");
        for f in &s.doc.features {
            if matches!(f.kind, FeatureKind::Remove { .. }) {
                assert_ne!(f.id, first_id, "redo-only h={height}: Remove on redo step must not reuse First ({first_id})");
            }
        }
    }

    // 4. Two edits and one undo before the rebuild ends (both undo and redo hold pre-settle docs),
    //    plus an unchanged intermediate step where Box1 is suppressed while Block Saved Model stays active.
    {
        let dir = tempfile::tempdir().unwrap();
        let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |_| {});
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s.execute("solid.box", &json!({"body_name": "First", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}))
            .unwrap();
        s.execute("solid.box", &json!({"body_name": "Second", "corner": [200, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new"}))
            .unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        s.settle_recheck(true);
        holds(&s, &[("Block", 6000.0), ("First", 125.0)], "mixed: after settle");
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0), ("First", 125.0), ("Second", 216.0)], "mixed: after redo");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0), ("First", 125.0)], "mixed: after undo to First");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0)], "mixed: after undo to opened");
    }
    {
        let dir = tempfile::tempdir().unwrap();
        let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |_| {});
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let box_id = s.doc.features.iter().find(|f| f.name == "Box1").unwrap().id;
        s.execute("timeline.suppress", &json!({"feature": box_id, "suppressed": true})).unwrap();
        s.execute("timeline.suppress", &json!({"feature": box_id, "suppressed": false})).unwrap();
        s.settle_recheck(true);
        holds(&s, &[("Block", 6000.0)], "suppressed-step: after settle");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0)], "suppressed-step: after undo to suppressed Box1");
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6000.0)], "suppressed-step: after undo to opened");
    }

    // 5. Control: a file intentionally saved with both the kept body and its rebuilt one keeps
    //    both across two edits during rebuild and Undo.
    {
        let dir = tempfile::tempdir().unwrap();
        let mut orig = Session::default();
        orig.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
        let remove = orig.kept_as_saved()[0].remove.unwrap();
        orig.execute("timeline.delete", &json!({"feature": remove})).unwrap();
        let mut two = volumes(&orig);
        two.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(two.len(), 3, "the two Blocks and Other: {two:?}");
        let path = with_stale_model(dir.path(), "two-edits.sc", &orig.doc, &orig.model.saved(&orig.doc).unwrap());
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s.execute("solid.box", &json!({"body_name": "First", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}))
            .unwrap();
        s.execute("solid.box", &json!({"body_name": "Second", "corner": [200, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new"}))
            .unwrap();
        s.settle_recheck(true);
        assert_eq!(volumes(&s).len(), 5, "control: two Blocks, Other, First, Second");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(volumes(&s).len(), 4, "control: two Blocks, Other, First after undo");
        s.execute("edit.undo", &json!({})).unwrap();
        let mut now = volumes(&s);
        now.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(now, two, "control: intentional two bodies stay after second undo");
    }

    // 6. #35653: a kept body with a `Remove Bodies in ...` feature (so `k.remove` is Some even
    //    though the rebuilt body itself is not removed) still settles at intermediate undo steps
    //    between two edits made during rebuild, both when its join stays suppressed and when it
    //    joins again.
    for joined in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Session::default();
        first.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30, "operation": "new"})).unwrap();
        first
            .execute("solid.box", &json!({"body_name": "Other", "corner": [10, 2, 5], "length": 5, "width": 5, "height": 5, "operation": "new"}))
            .unwrap();
        first.execute("solid.combine", &json!({"target": "Block", "tools": ["Other"], "operation": "join"})).unwrap();
        let mut unread = (*first.doc).clone();
        unread.features[0].kind = FeatureKind::NewerFileFeature { raw: RawFeature(Box::new(json!({"type": "gyroid_lattice"}))) };
        unread.features[2].suppressed = true;
        let mut older = Session::opened(unread, None);
        crate::cmd::open_saved_model::keep_saved_model(&mut older, &first.model.saved(&first.doc).unwrap());
        assert_eq!(older.doc.features.iter().filter(|f| f.name.starts_with("Remove Bodies in ")).count(), 1);
        let mut back = (*older.doc).clone();
        back.features[0].kind = first.doc.features[0].kind.clone();
        back.features[2].suppressed = !joined;
        let path = with_stale_model(dir.path(), "remove-others.sc", &back, &older.model.saved(&older.doc).unwrap());
        let mut s = windowed();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s.execute("solid.box", &json!({"body_name": "First", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}))
            .unwrap();
        s.execute("solid.box", &json!({"body_name": "Second", "corner": [200, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new"}))
            .unwrap();
        s.settle_recheck(true);
        let tag = format!("remove-others joined={joined}");
        holds(&s, &[("Block", 6125.0), ("First", 125.0), ("Second", 216.0)], &format!("{tag}: after settle"));
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6125.0), ("First", 125.0)], &format!("{tag}: after first undo"));
        s.execute("edit.undo", &json!({})).unwrap();
        holds(&s, &[("Block", 6125.0)], &format!("{tag}: after second undo"));
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, &[("Block", 6125.0), ("First", 125.0)], &format!("{tag}: after first redo"));
        s.execute("edit.redo", &json!({})).unwrap();
        holds(&s, &[("Block", 6125.0), ("First", 125.0), ("Second", 216.0)], &format!("{tag}: after second redo"));
    }

    // 7. Two edits during rebuild on a file with an older round face name (`rounds_named_before`):
    //    every undo step keeps the updated face name, clears `rounds_named_before`, and never
    //    brings a doubled Block back.
    {
        let dir = tempfile::tempdir().unwrap();
        let boxes = |other: f64| {
            let mut s = Session::default();
            for (name, corner, size) in [("Other", 100, [10.0, 10.0, other]), ("Block", 0, [10.0, 20.0, 30.0]), ("Long", 200, [40.0, 30.0, 10.0])] {
                let [length, width, height] = size;
                let made =
                    json!({"body_name": name, "corner": [corner, 0, 0], "length": length, "width": width, "height": height, "operation": "new"});
                s.execute("solid.box", &made).unwrap();
            }
            s.execute("solid.fillet", &json!({"edges": [[240, 15, 10]], "radius": 2})).unwrap();
            let copy = json!({"faces": [[220, 15, 10]], "distance": 0, "body": "Long", "body_name": "Copy", "name": "Copied"});
            s.execute("surface.offset", &copy).unwrap();
            s
        };
        let (first, taller) = (boxes(10.0), boxes(20.0));
        let mut unread = (*first.doc).clone();
        unread.features[1].kind = FeatureKind::NewerFileFeature { raw: RawFeature(Box::new(json!({"type": "gyroid_lattice"}))) };
        let mut older = Session::opened(unread, None);
        crate::cmd::open_saved_model::keep_saved_model(&mut older, &first.model.saved(&first.doc).unwrap());
        let mut back = (*older.doc).clone();
        for i in [0, 1] {
            back.features[i].kind = taller.doc.features[i].kind.clone();
        }
        let names = |s: &Session| s.doc.find_feature("Copied").unwrap().face_names.clone();
        back.features.iter_mut().find(|f| f.name == "Copied").unwrap().face_names = vec!["F4:blend(F3:+x|F3:+z)#3".into()];
        back.rounds_named_before = true;
        let path = with_stale_model(dir.path(), "named-two-edits.sc", &back, &older.model.saved(&older.doc).unwrap());
        let check = |s: &Session, want: &[&str], other: f64, what: &str| {
            let state = s.model.state();
            let mut bodies: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
            bodies.sort_unstable();
            assert_eq!(bodies, want, "{what}");
            assert!((volume(s, "Block") - 6000.0).abs() < 1e-6 && (volume(s, "Other") - other).abs() < 1e-6, "{what}: {:?}", volumes(s));
            assert_eq!(names(s), ["F3:+z"], "{what}");
            assert!(!s.doc.rounds_named_before, "{what}: rounds_named_before cleared");
        };
        let mut window = windowed();
        window.execute("doc.open", &json!({"path": path})).unwrap();
        window
            .execute("solid.box", &json!({"body_name": "First", "corner": [300, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}))
            .unwrap();
        window
            .execute("solid.box", &json!({"body_name": "Second", "corner": [400, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new"}))
            .unwrap();
        window.settle_recheck(true);
        check(&window, &["Block", "Copy", "First", "Long", "Other", "Second"], 1000.0, "rounds-two-edits: after settle");
        window.execute("edit.undo", &json!({})).unwrap();
        check(&window, &["Block", "Copy", "First", "Long", "Other", "Second"], 2000.0, "rounds-two-edits: after first undo (rebuilt Other)");
        window.execute("edit.undo", &json!({})).unwrap();
        check(&window, &["Block", "Copy", "First", "Long", "Other"], 2000.0, "rounds-two-edits: after second undo (intermediate First)");
        window.execute("edit.undo", &json!({})).unwrap();
        check(&window, &["Block", "Copy", "Long", "Other"], 2000.0, "rounds-two-edits: after third undo (opened)");
        assert!(window.undo.is_empty());
    }
    crate::wait_for_kept_designs();
}

/// A hole made in the window before the rebuild ended, in a body then kept as it was saved: Undo shows
/// the body as rebuilt with the hole still in it, and the timeline is not rolled back to before it.
/// The hole is 4 mm wide, through 40 mm as saved and 30 mm as rebuilt.
#[test]
fn undo_of_a_kept_body_leaves_a_hole_made_before_the_rebuild_ended() {
    let dir = tempfile::tempdir().unwrap();
    let hole = std::f64::consts::PI * 4.0;
    let mut s = windowed();
    s.execute("doc.open", &json!({"path": block_saved_taller(dir.path())})).unwrap();
    let bottom = s.model.state().body("Block").unwrap().measure().unwrap().bbox.min;
    s.execute("solid.hole", &json!({"position": [bottom.x + 5.0, bottom.y + 10.0, bottom.z], "diameter": 4, "through": true})).unwrap();
    let said = s.settle_recheck(true).join("\n");
    assert!((volume(&s, "Block") - (8000.0 - hole * 40.0)).abs() < 1e-3, "as saved: {:?}: {said}", volumes(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.marker, None, "the timeline stays at its end");
    assert!((volume(&s, "Block") - (6000.0 - hole * 30.0)).abs() < 1e-3, "as rebuilt: {:?}", volumes(&s));
    s.execute("edit.redo", &json!({})).unwrap();
    assert!((volume(&s, "Block") - (8000.0 - hole * 40.0)).abs() < 1e-3, "as saved again: {:?}", volumes(&s));
    crate::wait_for_kept_designs();
}

/// The command line's `--in` goes on with one body too, with nothing to undo.
#[test]
fn a_design_read_for_the_command_line_has_the_body_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |_| {});
    let file = solidcraft_io::read_design_file_to_open(path.to_str().unwrap(), None::<fn(solidcraft_io::DesignPreview)>, false, false).unwrap();
    let saved = file.0.stale.or_else(|| file.1.and_then(|unread| unread.read())).unwrap();
    let mut s = Session::opened(file.0.doc, None);
    assert_eq!(volumes(&s).len(), 2);
    let said = s.leave_out_doubled(&saved);
    assert!(said.len() == 1 && said[0].contains("Box1 builds Block again"), "{said:?}");
    assert_eq!(volumes(&s).len(), 1);
    assert!(s.undo.is_empty() && s.rebuilt_differently(&saved).is_empty());
}

/// What the older version did to its copy stays: moved and renamed, and joined into another body.
#[test]
fn what_an_older_version_did_to_its_copy_stays() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |s| {
        s.execute("solid.move", &json!({"bodies": ["Block"], "translate": [0, 0, 5]})).unwrap();
        s.execute("body.rename", &json!({"bodies": ["Block"], "name": "Post"})).unwrap();
    });
    for (mut s, said) in opened_both_ways(&path) {
        let now = volumes(&s);
        assert!(now.len() == 1 && now[0].0 == "Post" && (now[0].1 - 6000.0).abs() < 1e-6, "{now:?}: {said}");
        let low = s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["bbox"]["min"][2].as_f64().unwrap();
        assert!((low - 5.0).abs() < 1e-6, "moved: {low}");
    }
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |s| {
        let other = json!({"body_name": "Other", "corner": [10, 0, 0], "length": 10, "width": 20, "height": 30, "operation": "new"});
        s.execute("solid.box", &other).unwrap();
        s.execute("solid.combine", &json!({"operation": "join", "target": "Other", "tools": ["Block"]})).unwrap();
    });
    for (s, said) in opened_both_ways(&path) {
        let now = volumes(&s);
        assert!(now.len() == 1 && now[0].0 == "Other" && (now[0].1 - 12000.0).abs() < 1e-6, "{now:?}: {said}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }
    crate::wait_for_kept_designs();
}

/// The bodies of a design by name, with the volume and lowest corner of each.
fn placed(s: &mut Session) -> Vec<(String, i64, [i64; 3])> {
    let bodies = s.execute("inspect.measure", &json!({})).unwrap()["bodies"].as_array().unwrap().clone();
    let round = |v: &serde_json::Value| (v.as_f64().unwrap() * 1e3).round() as i64;
    let mut out: Vec<_> = bodies
        .iter()
        .map(|b| {
            (b["name"].as_str().or(b["body"].as_str()).unwrap().to_string(), round(&b["volume_mm3"]), [0, 1, 2].map(|i| round(&b["bbox"]["min"][i])))
        })
        .collect();
    out.sort();
    out
}

/// What an older version did, how it is called in a failure, and what it does.
type Work = (&'static str, fn(&mut Session));

/// The copies the older version patterned or mirrored from its kept body are there once each, under
/// the names it gave them, and what it did to the copy called `Block (2)` still works: with the body
/// there twice, that name was taken.
#[test]
fn the_copies_an_older_version_made_of_its_body_keep_their_names() {
    fn row(s: &mut Session) {
        s.execute("solid.pattern.rectangular", &json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 40})).unwrap();
    }
    fn mirror(s: &mut Session) {
        s.execute("solid.move", &json!({"bodies": ["Block"], "translate": [40, 0, 0]})).unwrap();
        s.execute("solid.mirror", &json!({"bodies": ["Block"], "plane": "YZ"})).unwrap();
    }
    let work: [Work; 9] = [
        ("pattern", row),
        ("circular pattern", |s| {
            s.execute("solid.move", &json!({"bodies": ["Block"], "translate": [40, 0, 0]})).unwrap();
            s.execute("solid.pattern.circular", &json!({"bodies": ["Block"], "axis": "Z", "count": 4})).unwrap();
        }),
        ("mirror", mirror),
        ("move of the second copy", |s| {
            row(s);
            s.execute("solid.move", &json!({"bodies": ["Block (2)"], "translate": [0, 0, 7]})).unwrap();
        }),
        ("cut of the second copy", |s| {
            row(s);
            let tool = json!({"corner": [0, 40, 10], "length": 10, "width": 20, "height": 50, "operation": "cut", "targets": ["Block (2)"]});
            s.execute("solid.box", &tool).unwrap();
        }),
        ("second copy deleted", |s| {
            row(s);
            s.execute("solid.remove", &json!({"bodies": ["Block (2)"]})).unwrap();
        }),
        ("second copy renamed", |s| {
            row(s);
            s.execute("body.rename", &json!({"bodies": ["Block (2)"], "name": "Middle"})).unwrap();
        }),
        ("component of the mirrored body", |s| {
            mirror(s);
            s.execute("component.from_bodies", &json!({"bodies": ["Block (2)"]})).unwrap();
        }),
        ("body renamed, then a pattern", |s| {
            s.execute("body.rename", &json!({"bodies": ["Block"], "name": "Post"})).unwrap();
            s.execute("solid.pattern.rectangular", &json!({"bodies": ["Post"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 40})).unwrap();
        }),
    ];
    for (what, later) in work {
        // The same shape again, and another one, which the saved body then hides.
        for height in [30.0, 40.0] {
            let dir = tempfile::tempdir().unwrap();
            let shown = std::cell::RefCell::new(Vec::new());
            let path = saved_by_a_version_that_cant_read_it(dir.path(), height, |s| {
                later(s);
                *shown.borrow_mut() = placed(s);
            });
            for (mut s, said) in opened_both_ways(&path) {
                assert_eq!(placed(&mut s), *shown.borrow(), "{what}, {height}: {said}");
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}, {height}: {said}");
                assert!(!said.contains("no longer built"), "{what}, {height}: {said}");
                let again = dir.path().join("again.sc");
                s.execute("file.save", &json!({"path": again})).unwrap();
                let mut reopened = Session::default();
                reopened.execute("doc.open", &json!({"path": again})).unwrap();
                assert_eq!(placed(&mut reopened), *shown.borrow(), "{what}, {height}: saved and opened again");
            }
        }
    }
    crate::wait_for_kept_designs();
}

/// A name given in the window before the rebuild ended stays, for the body and for a copy of it, and
/// so does a move of it by that name. Nothing is called new.
#[test]
fn a_body_renamed_before_the_rebuild_ended_is_there_once_under_its_new_name() {
    let row = |s: &mut Session| {
        s.execute("solid.pattern.rectangular", &json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 40})).unwrap();
    };
    let nothing = |_: &mut Session| {};
    let cases: [(&str, &dyn Fn(&mut Session), &str); 3] = [("alone", &nothing, "Block"), ("in a row", &row, "Block"), ("a copy", &row, "Block (2)")];
    for (what, later, old) in cases {
        for height in [30.0, 40.0] {
            let dir = tempfile::tempdir().unwrap();
            let shown = std::cell::RefCell::new(Vec::new());
            let path = saved_by_a_version_that_cant_read_it(dir.path(), height, |s| {
                later(s);
                *shown.borrow_mut() = placed(s);
            });
            let mut expected = shown.borrow().clone();
            for body in expected.iter_mut().filter(|body| body.0 == old) {
                body.0 = "Post".into();
                body.2[2] += 5000;
            }
            expected.sort();
            let mut s = windowed();
            s.execute("doc.open", &json!({"path": path})).unwrap();
            assert!(s.rechecking());
            s.execute("body.rename", &json!({"body": old, "name": "Post"})).unwrap();
            s.execute("solid.move", &json!({"bodies": ["Post"], "translate": [0, 0, 5]})).unwrap();
            let said = s.settle_recheck(true).join("\n");
            assert_eq!(placed(&mut s), expected, "{what}, {height}: {said}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}, {height}: {said}");
            assert!(said.contains("again, which") && !said.contains("was not in the design"), "{what}, {height}: {said}");
        }
    }
    crate::wait_for_kept_designs();
}

/// A configuration in which the older version suppressed its copy, by its own column or a folder's,
/// still leaves the body out: the copy stays, and hides the rebuilt body in every configuration.
#[test]
fn a_configuration_that_leaves_an_older_versions_copy_out_still_does() {
    for folder in [false, true] {
        for height in [30.0, 40.0] {
            let dir = tempfile::tempdir().unwrap();
            let first = std::cell::RefCell::new(Value::Null);
            let path = saved_by_a_version_that_cant_read_it(dir.path(), height, |s| {
                let other = json!({"body_name": "Other", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"});
                s.execute("solid.box", &other).unwrap();
                let columns = if folder {
                    s.execute("timeline.group", &json!({"name": "Copy", "features": ["Block Saved Model"]})).unwrap();
                    json!({"folders": ["Copy"]})
                } else {
                    json!({"features": ["Block Saved Model"]})
                };
                let table = s.execute("config.configure", &columns).unwrap();
                let column = table["columns"][0].as_str().unwrap().to_string();
                s.execute("config.row", &json!({"name": "Bare", "values": {column: true}})).unwrap();
                let full = table["rows"][0]["name"].clone();
                s.execute("config.activate", &json!({"row": full})).unwrap();
                *first.borrow_mut() = full;
            });
            let names = |s: &Session| {
                let mut names: Vec<String> = volumes(s).into_iter().map(|(name, _)| name).collect();
                names.sort();
                names
            };
            let check = |s: &mut Session, what: &str| {
                assert_eq!(names(s), ["Block", "Other"], "{what}");
                s.execute("config.activate", &json!({"row": "Bare"})).unwrap();
                assert_eq!(names(s), ["Other"], "{what}");
                s.execute("config.activate", &json!({"row": *first.borrow()})).unwrap();
                assert_eq!(names(s), ["Block", "Other"], "{what}");
                assert!((volume(s, "Block") - 6000.0).abs() < 1e-6 && s.model.results.iter().all(|r| r.error.is_none()), "{what}");
            };
            for (mut s, said) in opened_both_ways(&path) {
                assert!(said.contains("hides the rebuilt one"), "{said}");
                check(&mut s, &format!("folder {folder}, {height}: {said}"));
                let again = dir.path().join("again.sc");
                s.execute("file.save", &json!({"path": again})).unwrap();
                let mut reopened = Session::default();
                reopened.execute("doc.open", &json!({"path": again})).unwrap();
                check(&mut reopened, &format!("folder {folder}, {height}: saved and opened again"));
            }
        }
    }
    crate::wait_for_kept_designs();
}

/// Add a row `Bare` that suppresses what `columns` gives, and leave it or the first row active.
/// Returns the first row's name.
fn with_a_bare_row(s: &mut Session, columns: &Value, bare_active: bool) -> Value {
    let table = s.execute("config.configure", columns).unwrap();
    let column = table["columns"][0].as_str().unwrap().to_string();
    s.execute("config.row", &json!({"name": "Bare", "values": {column: true}})).unwrap();
    let full = table["rows"][0]["name"].clone();
    let active = if bare_active { json!("Bare") } else { full.clone() };
    s.execute("config.activate", &json!({"row": active})).unwrap();
    full
}

/// The names of the bodies shown, in order.
fn shown(s: &Session) -> Vec<String> {
    let mut names: Vec<String> = volumes(s).into_iter().map(|(name, _)| name).collect();
    names.sort();
    names
}

/// #39352: each row of the older version's configurations shows the bodies it showed there, with
/// the copy or a folder that holds it with other features suppressed, whichever row was active when
/// the design was saved. `Stays` is in every row: a version saves no model with no body in it, and
/// without the older version's model there is nothing to tell the copy by.
#[test]
fn a_configuration_shows_the_same_bodies_whichever_row_an_older_version_saved() {
    // What the column suppresses, the bodies of the row that suppresses it, and of the other row.
    let cases: [(&str, &[&str], &[&str]); 4] = [
        ("the copy", &["Other", "Stays", "Third"], &["Block", "Other", "Stays", "Third"]),
        ("a folder that starts with the copy", &["Stays", "Third"], &["Block", "Other", "Stays", "Third"]),
        ("a folder with the copy after a box", &["Stays", "Third"], &["Block", "Other", "Stays", "Third"]),
        ("a folder with the copy in a folder inside it", &["Stays"], &["Block", "Other", "Stays", "Third"]),
    ];
    for (what, bare, full) in cases {
        for bare_active in [false, true] {
            for height in [30.0, 40.0] {
                let dir = tempfile::tempdir().unwrap();
                let first = std::cell::RefCell::new(Value::Null);
                let path = saved_by_a_version_that_cant_read_it(dir.path(), height, |s| {
                    let mut boxed = |name: &str, x: i32| {
                        let other = json!({"body_name": name, "corner": [x, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"});
                        s.execute("solid.box", &other).unwrap();
                        s.doc.features.last().unwrap().id
                    };
                    let (other, third) = (boxed("Other", 100), boxed("Third", 200));
                    boxed("Stays", 300);
                    let copy = "Block Saved Model";
                    let columns = match what {
                        "the copy" => json!({"features": [copy]}),
                        "a folder that starts with the copy" => {
                            s.execute("timeline.group", &json!({"name": "Copy", "features": [copy, other]})).unwrap();
                            json!({"folders": ["Copy"]})
                        }
                        "a folder with the copy after a box" => {
                            s.execute("timeline.reorder", &json!({"feature": other, "before": copy})).unwrap();
                            s.execute("timeline.group", &json!({"name": "Copy", "features": [other, copy]})).unwrap();
                            json!({"folders": ["Copy"]})
                        }
                        _ => {
                            s.execute("timeline.reorder", &json!({"feature": other, "before": copy})).unwrap();
                            let inner = s.execute("timeline.group", &json!({"name": "Inner", "features": [copy, third]})).unwrap();
                            let outer = json!({"name": "Copy", "features": [other], "groups": [inner["group"]]});
                            s.execute("timeline.group", &outer).unwrap();
                            json!({"folders": ["Copy"]})
                        }
                    };
                    *first.borrow_mut() = with_a_bare_row(s, &columns, bare_active);
                });
                let check = |s: &mut Session, what: &str| {
                    assert_eq!(shown(s), if bare_active { bare } else { full }, "as saved, {what}");
                    for _ in 0..2 {
                        s.execute("config.activate", &json!({"row": *first.borrow()})).unwrap();
                        assert_eq!(shown(s), full, "{what}");
                        assert!((volume(s, "Block") - 6000.0).abs() < 1e-6 && s.model.results.iter().all(|r| r.error.is_none()), "{what}");
                        s.execute("config.activate", &json!({"row": "Bare"})).unwrap();
                        assert_eq!(shown(s), bare, "{what}");
                    }
                };
                for (mut s, said) in opened_both_ways(&path) {
                    let what = format!("{what}, Bare active {bare_active}, {height}: {said}");
                    assert!(said.contains("Box1 builds Block again"), "{what}");
                    assert_eq!(said.contains("is suppressed, so the rebuilt body is left out too"), bare_active, "{what}");
                    let again = dir.path().join("again.sc");
                    s.execute("file.save", &json!({"path": again})).unwrap();
                    check(&mut s, &what);
                    let mut reopened = Session::default();
                    reopened.execute("doc.open", &json!({"path": again})).unwrap();
                    check(&mut reopened, &format!("saved and opened again, {what}"));
                }
            }
        }
    }
    crate::wait_for_kept_designs();
}

/// Two copies in one folder: the folder's row leaves both out, and both can still be switched to
/// the rebuilt bodies.
#[test]
fn a_folder_with_two_copies_of_an_older_version_leaves_both_out() {
    for bare_active in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut made = Session::default();
        made.execute("sketch.create", &json!({"plane": "XY", "name": "Two"})).unwrap();
        for x in [0, 60] {
            made.execute("sketch.circle.center", &json!({"center": [x, 0], "radius": 10})).unwrap();
        }
        made.execute("sketch.finish", &json!({})).unwrap();
        made.execute("solid.extrude", &json!({"sketch": "Two", "distance": 20, "operation": "new_body"})).unwrap();
        let again = made.doc.features.last().unwrap().kind.clone();
        let mut all = shown(&made);
        assert_eq!(all.len(), 2, "one feature, two bodies");
        // A body the folder does not hold, so that the older version saves a model in either row.
        all.push("Stays".into());
        let first = std::cell::RefCell::new(Value::Null);
        let path = saved_without_reading_the_last_feature(dir.path(), &made, again, |s| {
            let copies: Vec<u64> = s.doc.features.iter().filter(|f| f.name.ends_with(" Saved Model")).map(|f| f.id).collect();
            assert_eq!(copies.len(), 2, "a copy of each");
            s.execute("timeline.group", &json!({"name": "Copies", "features": copies})).unwrap();
            let stays = json!({"body_name": "Stays", "corner": [200, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"});
            s.execute("solid.box", &stays).unwrap();
            *first.borrow_mut() = with_a_bare_row(s, &json!({"folders": ["Copies"]}), bare_active);
        });
        for (mut s, said) in opened_both_ways(&path) {
            assert_eq!(said.matches("again, which").count(), 2, "each is said: {said}");
            s.execute("config.activate", &json!({"row": "Bare"})).unwrap();
            assert_eq!(shown(&s), ["Stays"], "{said}");
            s.execute("config.activate", &json!({"row": *first.borrow()})).unwrap();
            assert_eq!(shown(&s), all, "{said}");
            let kept = s.kept_as_saved();
            assert!(kept.len() == 2 && kept.iter().all(|k| k.remove.is_some() && k.rebuilt == k.body), "{kept:?}");
            // With the base feature between the Remove features and the other one deleted, the Remove
            // feature left beside that one is not taken for its own.
            s.execute("timeline.delete", &json!({"feature": kept[0].base})).unwrap();
            let left = s.kept_as_saved();
            assert!(left.len() == 1 && left[0].base == kept[1].base && left[0].remove.is_none(), "{left:?}");
            assert_eq!(shown(&s), [kept[1].body.clone(), "Stays".into()]);
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("timeline.use_rebuilt", &json!({})).unwrap();
            assert_eq!(shown(&s), all, "switched: {said}");
            let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
            assert!(names.len() == 3 && s.kept_as_saved().is_empty(), "the sketch, the extrude and the box: {names:?}");
        }
    }
    crate::wait_for_kept_designs();
}

/// Two copies in one folder, the second in a folder inside it with a box after it: moved to the start
/// of the outer one, the inner folder would put its box between the first copy and that copy's Remove
/// feature, and switching to the rebuilt bodies would take the first body away for good.
#[test]
fn a_copy_in_an_inner_folder_does_not_part_another_copy_from_its_remove_feature() {
    for bare_active in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut made = Session::default();
        made.execute("sketch.create", &json!({"plane": "XY", "name": "Two"})).unwrap();
        for x in [0, 60] {
            made.execute("sketch.circle.center", &json!({"center": [x, 0], "radius": 10})).unwrap();
        }
        made.execute("sketch.finish", &json!({})).unwrap();
        made.execute("solid.extrude", &json!({"sketch": "Two", "distance": 20, "operation": "new_body"})).unwrap();
        let again = made.doc.features.last().unwrap().kind.clone();
        let mut all = shown(&made);
        all.extend(["Other".into(), "Stays".into()]);
        let first = std::cell::RefCell::new(Value::Null);
        let path = saved_without_reading_the_last_feature(dir.path(), &made, again, |s| {
            let copies: Vec<u64> = s.doc.features.iter().filter(|f| f.name.ends_with(" Saved Model")).map(|f| f.id).collect();
            assert_eq!(copies.len(), 2, "a copy of each");
            let mut boxed = |name: &str, x: i32| {
                let new = json!({"body_name": name, "corner": [x, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"});
                s.execute("solid.box", &new).unwrap();
                s.doc.features.last().unwrap().id
            };
            let other = boxed("Other", 200);
            boxed("Stays", 300);
            let inner = s.execute("timeline.group", &json!({"name": "Inner", "features": [copies[1], other]})).unwrap();
            s.execute("timeline.group", &json!({"name": "Outer", "features": [copies[0]], "groups": [inner["group"]]})).unwrap();
            *first.borrow_mut() = with_a_bare_row(s, &json!({"folders": ["Outer"]}), bare_active);
        });
        for (mut s, said) in opened_both_ways(&path) {
            s.execute("config.activate", &json!({"row": *first.borrow()})).unwrap();
            assert_eq!(shown(&s), all, "{said}");
            let kept = s.kept_as_saved();
            assert!(kept.len() == 2 && kept.iter().all(|k| k.remove.is_some() && k.rebuilt == k.body), "{kept:?}: {said}");
            let used = s.execute("timeline.use_rebuilt", &json!({})).unwrap();
            assert!(used.get("no_longer_built").is_none_or(Value::is_null), "{used}");
            assert_eq!(shown(&s), all, "switched: {said}");
            assert!(s.kept_as_saved().is_empty(), "{said}");
        }
    }
    crate::wait_for_kept_designs();
}

/// The copy's folder does not move ahead of a feature that something in it uses: a pattern beside the
/// copy stays after the box it repeats, which is in the folder around the two.
#[test]
fn a_folder_with_a_copy_stays_after_what_its_features_use() {
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::RefCell::new((0, 0));
    let bodies = std::cell::RefCell::new(Vec::new());
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 40.0, |s| {
        let copy = "Block Saved Model";
        let other = json!({"body_name": "Other", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"});
        s.execute("solid.box", &other).unwrap();
        let (other, called) = s.doc.features.last().map(|f| (f.id, f.name.clone())).unwrap();
        s.execute("timeline.reorder", &json!({"feature": other, "before": copy})).unwrap();
        s.execute("solid.pattern.rectangular", &json!({"features": [called], "dir1": [0, 1, 0], "count1": 2, "spacing1": 40})).unwrap();
        let row = s.doc.features.last().unwrap().id;
        let inner = s.execute("timeline.group", &json!({"name": "Inner", "features": [copy, row]})).unwrap();
        s.execute("timeline.group", &json!({"name": "Outer", "features": [other], "groups": [inner["group"]]})).unwrap();
        *ids.borrow_mut() = (other, row);
        *bodies.borrow_mut() = shown(s);
    });
    let (other, row) = *ids.borrow();
    for (s, said) in opened_both_ways(&path) {
        assert_eq!(shown(&s), *bodies.borrow(), "{said}");
        assert!(s.doc.feature_index(other) < s.doc.feature_index(row), "{said}");
        let kept = s.kept_as_saved();
        assert!(kept.len() == 1 && kept[0].remove.is_some(), "{kept:?}: {said}");
    }
    crate::wait_for_kept_designs();
}

/// A model kept here by a build that showed the rebuilt body beside a suppressed copy is not taken.
#[test]
fn a_kept_model_with_the_body_of_a_suppressed_copy_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |s| {
        // A version saves no model with no body in it.
        let stays = json!({"body_name": "Stays", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"});
        s.execute("solid.box", &stays).unwrap();
        with_a_bare_row(s, &json!({"features": ["Block Saved Model"]}), true);
    });
    let file = solidcraft_io::read_design_file_to_open(path.to_str().unwrap(), None::<fn(solidcraft_io::DesignPreview)>, false, false).unwrap().0;
    let wrong = Session::opened(file.doc.clone(), None);
    assert_eq!(shown(&wrong), ["Block", "Stays"], "the rebuilt body, with nothing to hide it yet");
    assert!(super::kept_body::holds_both(&wrong.doc, &wrong.model.saved(&wrong.doc).unwrap()));
    let mut right = Session::default();
    right.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(shown(&right), ["Stays"]);
    assert!(!super::kept_body::holds_both(&right.doc, &right.model.saved(&right.doc).unwrap()));
    crate::wait_for_kept_designs();
}

/// Two designs made in 0.70.0 with a Form feature, which 0.69.2 can't read, opened, changed (the
/// body moved up 5 mm; the body renamed) and saved in 0.69.2.
#[test]
fn a_design_that_went_through_0_69_2_has_its_form_body_once() {
    let dir = tempfile::tempdir().unwrap();
    let designs: [(&str, &[u8], &str, f64); 2] = [
        ("moved.sc", include_bytes!("../tests/fixtures/form-body-kept-by-0.69.2-then-moved.sc"), "Body1", 5.0),
        ("renamed.sc", include_bytes!("../tests/fixtures/form-body-kept-by-0.69.2-then-renamed.sc"), "Post", 0.0),
    ];
    for (file, bytes, name, bottom) in designs {
        let path = dir.path().join(file);
        std::fs::write(&path, bytes).unwrap();
        for (mut s, said) in opened_both_ways(&path) {
            let now = volumes(&s);
            assert!(now.len() == 1 && now[0].0 == name && (now[0].1 - 6282.547).abs() < 0.01, "{now:?}: {said}");
            let low = s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["bbox"]["min"][2].as_f64().unwrap();
            assert!((low - bottom).abs() < 1e-6, "{file}: {low}");
            assert!(s.doc.find_feature("Body1 Saved Model").is_none() && said.contains(&format!("Form1 builds {name} again")), "{said}");
            // Saved and opened again: still one, with nothing more to say.
            let again = dir.path().join(format!("again-{file}"));
            s.execute("file.save", &json!({"path": again})).unwrap();
            for (other, said) in opened_both_ways(&again) {
                assert!(volumes(&other).len() == 1 && !said.contains("again, which"), "{said}");
            }
        }
    }
    crate::wait_for_kept_designs();
}

/// A model kept here by a build that showed both bodies is not taken for the design: the two are
/// still found.
#[test]
fn a_kept_model_with_the_body_twice_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |s| {
        s.execute("body.rename", &json!({"bodies": ["Block"], "name": "Post"})).unwrap();
    });
    let file = solidcraft_io::read_design_file_to_open(path.to_str().unwrap(), None::<fn(solidcraft_io::DesignPreview)>, false, false).unwrap().0;
    let both = Session::opened(file.doc.clone(), None);
    assert_eq!(volumes(&both).len(), 2);
    assert!(super::kept_body::holds_both(&both.doc, &both.model.saved(&both.doc).unwrap()));
    let mut one = Session::default();
    one.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(!super::kept_body::holds_both(&one.doc, &one.model.saved(&one.doc).unwrap()));
}

/// A drawing the older version made of its copy keeps its dimensions: the copy stays, and hides the
/// rebuilt body.
#[test]
fn a_drawing_of_an_older_versions_copy_keeps_its_dimension() {
    let dir = tempfile::tempdir().unwrap();
    let id = std::cell::RefCell::new(Value::Null);
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |s| {
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1"})).unwrap()["view"].clone();
        let kind = json!({"linear": {"a": [0, 0, 0], "b": [10, 0, 0], "direction": "horizontal"}});
        *id.borrow_mut() = s.execute("drawing.dimension.add", &json!({"view": view, "kind": kind})).unwrap()["dimension"].clone();
    });
    let dimension = json!({"dimension": *id.borrow()});
    for (mut s, said) in opened_both_ways(&path) {
        let now = volumes(&s);
        assert!(now.len() == 1 && now[0].0 == "Block" && (now[0].1 - 6000.0).abs() < 1e-6, "{now:?}: {said}");
        assert!(s.doc.find_feature("Block Saved Model").is_some() && said.contains("hides the rebuilt one"), "{said}");
        let drawing = s.doc.drawings[0].name.clone();
        s.execute("drawing.open", &json!({"drawing": drawing})).unwrap();
        let read = s.execute("drawing.dimension.inspect", &dimension).unwrap();
        assert!(read["text"].as_str().is_some_and(|text| text.starts_with("10")), "{read}");
    }
    crate::wait_for_kept_designs();
}

/// One feature the older version couldn't read makes two bodies, and each has its copy: both are
/// there once, one of them where the older version moved it.
#[test]
fn two_bodies_of_one_feature_an_older_version_kept_are_there_once_each() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Session::default();
    first.execute("sketch.create", &json!({"plane": "XY", "name": "Two"})).unwrap();
    for x in [0, 60] {
        first.execute("sketch.circle.center", &json!({"center": [x, 0], "radius": 10})).unwrap();
    }
    first.execute("sketch.finish", &json!({})).unwrap();
    first.execute("solid.extrude", &json!({"sketch": "Two", "distance": 20, "operation": "new_body"})).unwrap();
    let cylinder = std::f64::consts::PI * 2000.0;
    let made = volumes(&first);
    assert!(made.len() == 2 && made.iter().all(|(_, volume)| (volume - cylinder).abs() < 1e-6), "one feature, two bodies: {made:?}");
    let moved = made[1].0.clone();
    let again = first.doc.features.last().unwrap().kind.clone();
    let path = saved_without_reading_the_last_feature(dir.path(), &first, again, |s| {
        let kept = s.doc.features.iter().filter(|f| f.name.ends_with(" Saved Model")).count();
        assert_eq!(kept, 2, "a copy of each");
        s.execute("solid.move", &json!({"bodies": [moved], "translate": [0, 0, 5]})).unwrap();
    });
    for (mut s, said) in opened_both_ways(&path) {
        let mut now = volumes(&s);
        now.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(now.len() == 2 && now.iter().all(|(_, volume)| (volume - cylinder).abs() < 1e-6), "{now:?}: {said}");
        assert_eq!(said.matches("again, which").count(), 2, "each is said: {said}");
        let measured = s.execute("inspect.measure", &json!({})).unwrap();
        let mut bottoms: Vec<f64> = measured["bodies"].as_array().unwrap().iter().map(|b| b["bbox"]["min"][2].as_f64().unwrap()).collect();
        bottoms.sort_by(f64::total_cmp);
        assert!(bottoms[0].abs() < 1e-6 && (bottoms[1] - 5.0).abs() < 1e-6, "{bottoms:?}");
    }
    crate::wait_for_kept_designs();
}

/// #38875: an assembly gets the body of such a design once: inserted, opened from a file without the
/// linked bodies, taken in by Update Links, and with the link broken.
#[test]
fn a_linked_design_that_went_through_0_69_2_comes_in_with_its_body_once() {
    let dir = tempfile::tempdir().unwrap();
    let (part, whole, thin) = (dir.path().join("part.sc"), dir.path().join("whole.sc"), dir.path().join("thin.sc"));
    let one = |s: &mut Session, bottom: f64, said: &str| {
        let now = volumes(s);
        assert!(now.len() == 1 && (now[0].1 - 6282.547).abs() < 0.01, "{now:?}: {said}");
        let low = s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["bbox"]["min"][2].as_f64().unwrap();
        assert!((low - bottom).abs() < 1e-6, "{low}: {said}");
    };
    std::fs::write(&part, include_bytes!("../tests/fixtures/form-body-kept-by-0.69.2-then-renamed.sc")).unwrap();
    let mut s = Session::default();
    let said = s.execute("component.insert_design", &json!({"path": part})).unwrap();
    one(&mut s, 0.0, &said.to_string());
    assert!(said.to_string().contains("Body1 Saved Model, is left out"), "{said}");
    s.execute("file.save", &json!({"path": whole})).unwrap();
    s.execute("file.save", &json!({"path": thin, "linked_bodies": false})).unwrap();

    // The same part again, moved up 5 mm in the older version.
    std::fs::write(&part, include_bytes!("../tests/fixtures/form-body-kept-by-0.69.2-then-moved.sc")).unwrap();
    let mut updated = Session::default();
    updated.execute("doc.open", &json!({"path": whole})).unwrap();
    let said = updated.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(said["updated"].as_array().unwrap().len(), 1, "{said}");
    one(&mut updated, 5.0, &said.to_string());
    let mut opened = Session::default();
    let said = opened.execute("doc.open", &json!({"path": thin})).unwrap();
    one(&mut opened, 5.0, &said.to_string());
    let component = *updated.doc.links.keys().next().unwrap();
    let said = updated.execute("component.break_link", &json!({"component": component})).unwrap();
    assert_eq!(said["history"], true, "{said}");
    one(&mut updated, 5.0, &said.to_string());
    crate::wait_for_kept_designs();
}

/// The copies the older version patterned from its kept body come into an assembly once each too,
/// the second where that version moved it.
#[test]
fn a_linked_design_with_copies_of_the_kept_body_has_each_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_by_a_version_that_cant_read_it(dir.path(), 30.0, |s| {
        s.execute("solid.pattern.rectangular", &json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 40})).unwrap();
        s.execute("solid.move", &json!({"bodies": ["Block (2)"], "translate": [0, 0, 7]})).unwrap();
    });
    let mut s = Session::default();
    let reply = s.execute("component.insert_design", &json!({"path": path})).unwrap();
    let mut at: Vec<_> = placed(&mut s).into_iter().map(|(_, volume, low)| (volume, low)).collect();
    at.sort();
    assert_eq!(at, [(6_000_000, [0, 0, 0]), (6_000_000, [0, 40_000, 7_000]), (6_000_000, [0, 80_000, 0])], "{reply}");
    crate::wait_for_kept_designs();
}

/// A linked design with two bodies of one shape in one place, made on purpose, keeps both.
#[test]
fn a_linked_design_with_two_equal_bodies_keeps_both() {
    let dir = tempfile::tempdir().unwrap();
    let mut two = Session::default();
    for name in ["A", "B"] {
        let block = json!({"body_name": name, "length": 10, "width": 10, "height": 10, "operation": "new"});
        two.execute("solid.box", &block).unwrap();
    }
    let part = with_stale_model(dir.path(), "two.sc", &two.doc, &two.model.saved(&two.doc).unwrap());
    let mut s = Session::default();
    s.execute("component.insert_design", &json!({"path": part})).unwrap();
    assert_eq!(volumes(&s).len(), 2);
}

/// #39228: three cylinders whose whole rim has a smooth variable round, as 0.71.0 saved them, with a
/// gap of a few thousandths of a millimetre at the round's edge that the reader of stored bodies
/// refuses. Kept as they were saved, they read back with their four faces and the volume 0.71.0
/// saved. The rounds build again now, so opening the designs does not need this; it is asked for the
/// saved bodies here.
#[test]
fn a_saved_round_with_a_gap_at_its_edge_can_be_kept() {
    for (file, volume) in [
        ("smooth-rim-round-issue-0.71.0.sc", 40_488.575_231_447_65),
        ("smooth-rim-round-573-0.71.0.sc", 4_186.086_178_648_481),
        ("smooth-rim-round-589-0.71.0.sc", 4_674.375_405_075_381),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(s.model.recomputed, 0, "{file}: shown as it was saved");
        let saved = s.model.state().bodies[0].clone();
        let frozen = super::remove_history::freeze_as_saved(&s, &saved).unwrap();
        let super::remove_history::FrozenPayload::Records(records) = &frozen.payload else { panic!("{file}: kept as text") };
        let read = solidcraft_kernel::records_import(records).unwrap();
        let [body] = read.bodies.as_slice() else { panic!("{file}: {} bodies", read.bodies.len()) };
        let now = solidcraft_kernel::measure(&body.body).unwrap().volume;
        assert!(body.body.face_count() == 4 && (now - volume).abs() < 1e-6 * volume, "{file}: {now}, want {volume}");
    }
}

/// #41275: a design 0.73.0 saved with a Combine it refused. The Combine cuts a ball out of a block
/// inserted from a STEP file, and this build makes it. The linked block opens cut, and the ball is used up.
#[test]
fn a_combine_0_73_0_refused_on_a_linked_block_opens_cut_without_its_tool() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("design.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/linked-block-combine-refused-0.73.0.sc")).unwrap();
    let mut s = Session::default();
    let said = s.execute("doc.open", &json!({"path": path})).unwrap().to_string();
    assert!(!s.doc.links.is_empty(), "the block is linked");
    let now = volumes(&s);
    // The block (83963.502 mm³) less what the ball (28220.438 mm³) shares with it, 12746.247 mm³.
    assert!(now.len() == 1 && now[0].0 == "A" && (now[0].1 - (83963.502 - 12746.247)).abs() < 0.01, "{now:?}: {said}");
    assert!(
        said.contains("Combine1 failed when this design was saved and builds in this version") && said.contains("not kept as saved: B"),
        "{said}"
    );
    crate::wait_for_kept_designs();
}

fn block_to_split(dir: &std::path::Path, linked: bool) -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "B", "corner": [0, 0, 0], "length": 50, "width": 10, "height": 10})).unwrap();
    if linked {
        let path = dir.join("part.sc");
        s.execute("file.save", &json!({"path": path})).unwrap();
        s = Session::default();
        s.execute("component.insert_design", &json!({"path": path})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
    }
    s
}

/// #41946. At h = 3 the notches stop short of the split plane. At h = 5
/// each divides the lower half into one more piece.
fn notch_and_split(s: &mut Session, notches: &[u32], keep_z: u32) {
    s.execute("parameters.add", &json!({"name": "h", "expression": "3 mm"})).unwrap();
    for x in notches {
        let cut = json!({"operation": "cut", "targets": ["B"], "corner": [x, 0, 0], "length": 10, "width": 10, "height": "h"});
        s.execute("solid.box", &cut).unwrap();
    }
    let plane = json!({"origin": [0, 0, 5], "normal": [0, 0, 1]});
    s.execute("solid.split_body", &json!({"name": "Parting", "body": "B", "plane": plane, "keep_name_at": [5, 5, keep_z]})).unwrap();
}

fn notch_height(s: &mut Session, h: u32) {
    s.execute("parameters.change", &json!({"name": "h", "expression": format!("{h} mm")})).unwrap();
}

/// Save the h = 5 timeline with the h = 3 model, including the intermediate
/// states before the box or Combine.
fn split_with_one_more_piece(dir: &std::path::Path, linked: bool, operation: Option<&str>) -> std::path::PathBuf {
    let (s, saved) = split_assembly(dir, linked, operation, |_| {});
    with_stale_model(dir, "assembly.sc", &s.doc, &saved)
}

fn split_assembly(
    dir: &std::path::Path,
    linked: bool,
    operation: Option<&str>,
    later: impl FnOnce(&mut Session),
) -> (Session, solidcraft_doc::SavedModel) {
    let mut s = block_to_split(dir, linked);
    notch_and_split(&mut s, &[20], 2);
    let (name, x) = match operation {
        None => ("B (2)", 100),
        Some("join") => ("C", 50),
        Some(_) => ("C", 45),
    };
    s.execute("solid.box", &json!({"body_name": name, "operation": "new", "corner": [x, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    if let Some(op) = operation {
        notch_height(&mut s, 5);
        s.execute("solid.combine", &json!({"name": "Combine", "target": "C", "tools": ["B (2)"], "operation": op})).unwrap();
        notch_height(&mut s, 3);
        assert!(s.model.results.last().unwrap().error.is_some());
    }
    assert_eq!(s.model.state().bodies.len(), 3);
    assert!((volume(&s, "B") - 2200.0).abs() < 1e-6);
    later(&mut s);
    let mut saved = s.model.saved(&s.doc).unwrap();
    notch_height(&mut s, 5);
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    // No kernel result tags from this build can be reused for the other model.
    for feature in saved.records["features"].as_array_mut().unwrap() {
        feature.as_object_mut().unwrap().remove("results");
    }
    (s, saved)
}

#[test]
fn open_saved_model_keeps_a_new_linked_piece_and_the_box_that_had_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = split_with_one_more_piece(dir.path(), true, None);
    for (mut s, said) in opened_both_ways(&path) {
        // The fallback BodyN depends on which import state the opener reused.
        let maker = s.doc.features.last().unwrap().id;
        let state = s.model.state();
        let name = &state.bodies.iter().find(|b| b.feature == maker).unwrap().name;
        assert!(name.starts_with("Body"), "{name}: {said}");
        assert_eq!(
            placed(&mut s),
            [
                ("B".into(), 1_000_000, [0, 0, 0]),
                ("B (1)".into(), 2_500_000, [0, 0, 5_000]),
                ("B (2)".into(), 1_000_000, [30_000, 0, 0]),
                (name.clone(), 1_000_000, [100_000, 0, 0]),
            ],
            "{said}"
        );
        assert!(said.contains("B (2)") && said.contains(name) && !said.contains("Parting failed"), "{said}");
        // The box is one body of 1000 mm³, saved and now.
        assert!(!said.contains("1 body saved, 2 rebuilt") && !said.contains("2000.000 mm³"), "{said}");
        assert!(s.undo.is_empty(), "{said}");
    }
}

#[test]
fn open_saved_model_shows_a_combine_that_uses_a_new_linked_piece() {
    for (op, size, x) in [("join", 2_000_000, 30_000), ("cut", 750_000, 45_000), ("intersect", 250_000, 45_000)] {
        let dir = tempfile::tempdir().unwrap();
        let path = split_with_one_more_piece(dir.path(), true, Some(op));
        for (mut s, said) in opened_both_ways(&path) {
            assert_eq!(
                placed(&mut s),
                [("B".into(), 1_000_000, [0, 0, 0]), ("B (1)".into(), 2_500_000, [0, 0, 5_000]), ("C".into(), size, [x, 0, 0])],
                "{op}: {said}"
            );
            assert!(said.contains("Combine failed") && said.contains("B (2)") && said.contains("C (") && !said.contains("Parting failed"), "{said}");
            assert!(s.undo.is_empty(), "{said}");
        }
    }
}

#[test]
fn open_saved_model_keeps_a_local_split_as_saved_until_undo() {
    let dir = tempfile::tempdir().unwrap();
    let path = split_with_one_more_piece(dir.path(), false, Some("join"));
    for (mut s, said) in opened_both_ways(&path) {
        assert_eq!(
            placed(&mut s),
            [("B".into(), 2_200_000, [0, 0, 0]), ("B (1)".into(), 2_500_000, [0, 0, 5_000]), ("C".into(), 1_000_000, [50_000, 0, 0])],
            "{said}"
        );
        assert_eq!(s.undo.len(), 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(
            placed(&mut s),
            [("B".into(), 1_000_000, [0, 0, 0]), ("B (1)".into(), 2_500_000, [0, 0, 5_000]), ("C".into(), 2_000_000, [30_000, 0, 0])]
        );
    }
}

/// The unchanged upper half keeps the link's name. Two new pieces belong to the
/// lower half, and an independent body still needs Keep Saved Model.
#[test]
fn open_saved_model_undo_keeps_both_new_linked_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let mut nested = block_to_split(dir.path(), true);
    let path = dir.path().join("nested.sc");
    nested.execute("file.save", &json!({"path": path})).unwrap();
    let mut s = Session::default();
    s.execute("component.insert_design", &json!({"path": path, "structure": true})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    let mut other = Session::default();
    other.execute("solid.box", &json!({"body_name": "Other", "corner": [80, 0, 0], "length": 1, "width": 1, "height": 1})).unwrap();
    let second = dir.path().join("other.sc");
    other.execute("file.save", &json!({"path": second})).unwrap();
    s.execute("component.insert_design", &json!({"path": second})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    notch_and_split(&mut s, &[10, 30], 8);
    let local = json!({"body_name": "Local", "operation": "new", "corner": [100, 0, 0], "length": 10, "width": 10, "height": "h"});
    s.execute("solid.box", &local).unwrap();
    let saved = s.model.saved(&s.doc).unwrap();
    notch_height(&mut s, 5);
    let rebuilt = placed(&mut s);
    assert_eq!(rebuilt.len(), 6);
    let steps = s.undo.len();
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    assert!(said.contains("B (2)") && said.contains("B (3)") && said.contains("Local Saved Model"), "{said}");
    assert_eq!(s.undo.len(), steps + 1);
    let mut kept = rebuilt.clone();
    kept.iter_mut().find(|(name, ..)| name == "Local").unwrap().1 = 300_000;
    assert_eq!(placed(&mut s), kept);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(placed(&mut s), rebuilt);
}

#[test]
fn open_saved_model_does_not_report_extra_pieces_for_fewer_or_skipped_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let mut split = block_to_split(dir.path(), true);
    notch_and_split(&mut split, &[20], 2);
    notch_height(&mut split, 5);
    let saved = split.model.saved(&split.doc).unwrap();
    for action in ["fewer", "suppressed", "rolled back"] {
        let mut s = Session::default();
        s.set_doc((*split.doc).clone());
        s.refresh();
        match action {
            "fewer" => notch_height(&mut s, 3),
            "suppressed" => {
                s.execute("timeline.suppress", &json!({"feature": "Parting", "suppressed": true})).unwrap();
            }
            _ => {
                s.execute("timeline.rollback", &json!({"position": s.doc.features.len() - 1})).unwrap();
            }
        }
        let rebuilt = placed(&mut s);
        assert_eq!(rebuilt.len(), if action == "fewer" { 2 } else { 1 });
        let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
        assert!(!said.contains("Parting makes more") && !said.contains("Parting failed"), "{action}: {said}");
        assert!(said.contains("B (2)"), "{action}: {said}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(placed(&mut s), rebuilt);
    }
}

fn final_state_only(saved: &solidcraft_doc::SavedModel) -> solidcraft_doc::SavedModel {
    let pieces: Vec<_> = saved.bodies.iter().enumerate().map(|(i, _)| vec![(i, 1)]).collect();
    let (thinned, _, _) = saved.thinned(&pieces, 0).unwrap();
    assert_eq!(thinned.states_after().unwrap().iter().flatten().count(), 1);
    thinned
}

/// #41946. The writer can retain just the last successful state. In one file
/// another box owns the piece's name there, in the other the Join had failed.
fn open_thinned_split(operation: Option<&str>) {
    for local in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut rebuilt, saved) = split_assembly(dir.path(), true, operation, |s| {
            if local {
                let body = json!({"body_name": "Local", "operation": "new", "corner": [150, 0, 0], "length": 10, "width": 10, "height": "h"});
                s.execute("solid.box", &body).unwrap();
            }
        });
        let saved = final_state_only(&saved);
        let path = with_stale_model(dir.path(), "thinned.sc", &rebuilt.doc, &saved);
        let expected = placed(&mut rebuilt);
        for (mut s, said) in opened_both_ways(&path) {
            let shown = placed(&mut s);
            let mut exact = expected.clone();
            if operation.is_none() {
                // Reusing the import can change the fallback number of the independent box.
                let name = &shown.iter().find(|(_, _, p)| p[0] == 100_000).unwrap().0;
                exact.iter_mut().find(|(_, _, p)| p[0] == 100_000).unwrap().0.clone_from(name);
                assert!(shown.contains(&("B (2)".into(), 1_000_000, [30_000, 0, 0])), "{said}");
                assert!(said.contains(&format!("{name} was saved as B (2)")) && !said.contains("remove it"), "{said}");
            } else {
                assert!(shown.contains(&("C".into(), 2_000_000, [30_000, 0, 0])), "{said}");
                assert!(said.contains("Combine failed") && said.contains("C ("), "{said}");
            }
            assert!(said.contains("Parting makes more") && said.contains("B (2)") && !said.contains("later steps had worked"), "{said}");
            assert_eq!(s.undo.len(), usize::from(local), "{said}");
            if local {
                let mut kept = exact.clone();
                kept.iter_mut().find(|(name, ..)| name == "Local").unwrap().1 = 300_000;
                assert_eq!(shown, kept, "{said}");
                s.execute("edit.undo", &json!({})).unwrap();
            }
            assert_eq!(placed(&mut s), exact, "{said}");
        }
    }
}

#[test]
fn open_saved_model_thinned_split_keeps_the_piece_and_the_independent_box() {
    open_thinned_split(None);
}

#[test]
fn open_saved_model_thinned_split_keeps_the_piece_in_the_join() {
    open_thinned_split(Some("join"));
}

#[test]
fn open_saved_model_a_missing_state_on_an_unrelated_box_does_not_hide_the_join() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rebuilt, mut saved) = split_assembly(dir.path(), true, Some("join"), |s| {
        let body = json!({"body_name": "Other", "operation": "new", "corner": [150, 0, 0], "length": 10, "width": 10, "height": 10});
        s.execute("solid.box", &body).unwrap();
        s.execute("solid.move", &json!({"bodies": ["Other"], "translate": [10, 0, 0]})).unwrap();
    });
    let records = saved.records["features"].as_array_mut().unwrap();
    let other = records.len() - 2;
    assert!(records[other].as_object_mut().unwrap().remove("state").is_some());
    let path = with_stale_model(dir.path(), "partial.sc", &rebuilt.doc, &saved);
    for (mut s, said) in opened_both_ways(&path) {
        assert!(placed(&mut s).contains(&("C".into(), 2_000_000, [30_000, 0, 0])), "{said}");
        assert_eq!(placed(&mut s), placed(&mut rebuilt), "{said}");
        assert!(said.contains("B (2)") && said.contains("Combine failed") && !said.contains("later steps had worked"), "{said}");
        assert!(s.undo.is_empty(), "{said}");
    }
}

#[test]
fn open_saved_model_thinned_split_does_not_count_a_piece_already_joined_when_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = split_assembly(dir.path(), true, Some("join"), |_| {});
    let saved = final_state_only(&s.model.saved(&s.doc).unwrap());
    // The notch now cuts 1 mm into the upper half. Both builds joined the same lower piece to C.
    notch_height(&mut s, 6);
    let rebuilt = placed(&mut s);
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    assert!(!said.contains("Parting makes more") && !said.contains("Combine failed"), "{said}");
    assert!((volume(&s, "B (1)") - 2500.0).abs() < 1e-6, "{said}");
    assert!((volume(&s, "C") - 2000.0).abs() < 1e-6, "{said}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(placed(&mut s), rebuilt);
}

/// Make one Combine fail by listing its target among its tools too.
fn refuse_combine(s: &mut Session, name: &str) {
    let mut doc = (*s.doc).clone();
    let step = doc.features.iter_mut().find(|f| f.name == name).unwrap();
    let id = step.id;
    if let solidcraft_doc::FeatureKind::Combine { target, tools, .. } = &mut step.kind {
        tools.push(target.clone());
    }
    s.set_doc(doc);
    s.refresh();
    assert!(s.model.result(id).unwrap().error.is_some());
}

/// #41946. Intersect used up the lower right piece. D joined the upper half,
/// which the deeper notch now cuts by another 10 x 10 x 1 mm.
#[test]
fn open_saved_model_thinned_split_keeps_the_other_join_when_intersect_fails_now() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = split_assembly(dir.path(), true, Some("intersect"), |_| {});
    let d = json!({"body_name": "D", "operation": "new", "corner": [-10, 0, 5], "length": 10, "width": 10, "height": 10});
    s.execute("solid.box", &d).unwrap();
    s.execute("solid.combine", &json!({"target": "D", "tools": ["B (1)"], "operation": "join"})).unwrap();
    let saved = final_state_only(&s.model.saved(&s.doc).unwrap());
    notch_height(&mut s, 6);
    refuse_combine(&mut s, "Combine");
    let rebuilt = placed(&mut s);
    assert!((volume(&s, "D") - 3400.0).abs() < 1e-6);
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    // C is just the 5 x 10 x 5 intersection, without B (2) over it.
    assert_eq!(
        placed(&mut s),
        [("B".into(), 1_000_000, [0, 0, 0]), ("C".into(), 250_000, [45_000, 0, 0]), ("D".into(), 3_500_000, [-10_000, 0, 5_000])],
        "{said}"
    );
    assert!(!said.contains("makes more bodies") && said.contains("B (2) is left out"), "{said}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(placed(&mut s), rebuilt);
}

#[test]
fn open_saved_model_thinned_split_still_reports_a_new_piece_when_a_different_piece_was_used_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = block_to_split(dir.path(), true);
    notch_and_split(&mut s, &[20], 2);
    let c = json!({"body_name": "C", "operation": "new", "corner": [45, 0, 5], "length": 10, "width": 10, "height": 10});
    s.execute("solid.box", &c).unwrap();
    s.execute("solid.combine", &json!({"name": "Overlap", "target": "C", "tools": ["B (1)"], "operation": "intersect"})).unwrap();
    let saved = final_state_only(&s.model.saved(&s.doc).unwrap());
    notch_height(&mut s, 5);
    refuse_combine(&mut s, "Overlap");
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    assert!(said.contains("Parting makes more bodies than when this design was saved, including B (2)"), "{said}");
    assert!(placed(&mut s).contains(&("B (2)".into(), 1_000_000, [30_000, 0, 0])), "{said}");
}

#[test]
fn open_saved_model_thinned_box_used_up_by_a_now_failing_combine_is_not_new() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = block_to_split(dir.path(), true);
    for (body, x) in [("C", 45), ("D", 50)] {
        s.execute("solid.box", &json!({"body_name": body, "operation": "new", "corner": [x, 0, 0], "length": 10, "width": 10, "height": 10}))
            .unwrap();
    }
    s.execute("solid.combine", &json!({"target": "B", "tools": ["C"], "operation": "cut", "keep_tools": true})).unwrap();
    s.execute("solid.combine", &json!({"name": "Overlap", "target": "D", "tools": ["C"], "operation": "intersect"})).unwrap();
    let saved = final_state_only(&s.model.saved(&s.doc).unwrap());
    refuse_combine(&mut s, "Overlap");
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    assert!(!said.contains("makes more bodies") && said.contains("C is left out"), "{said}");
    assert!(s.model.state().body("C").is_none(), "{said}");
}

/// #41946. The saved Combine failed, leaving L for the next step. Only an
/// older file lacks both the intermediate states and the list of modified bodies.
#[test]
fn open_saved_model_thinned_untargeted_cut_keeps_the_local_body_in_an_older_file() {
    for (operation, x, older, keep) in [("new", 80, true, false), ("cut", 63, false, false), ("cut", 54, false, true), ("cut", 54, true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = block_to_split(dir.path(), true);
        let local = json!({"body_name": "L", "operation": "new", "corner": [45, 0, 0], "length": 10, "width": 10, "height": 10});
        s.execute("solid.box", &local).unwrap();
        s.execute("solid.combine", &json!({"name": "Join", "target": "B", "tools": ["L"], "operation": "join"})).unwrap();
        // The cut still works on E after L disappears. At x = 63 it only ever cut E.
        let e = json!({"body_name": "E", "operation": "new", "corner": [54, 15, 0], "length": 10, "width": 10, "height": 10});
        s.execute("solid.box", &e).unwrap();
        let later = json!({"operation": operation, "corner": [x, 0, 0], "length": 1, "width": 25, "height": 10});
        s.execute("solid.box", &later).unwrap();
        assert!(s.doc.features.last().unwrap().participants.is_empty());
        s.execute("solid.move", &json!({"bodies": ["E"], "translate": [0, 10, 0]})).unwrap();
        let rebuilt = placed(&mut s);
        let mut then = Session::new((*s.doc).clone());
        refuse_combine(&mut then, "Join");
        assert!(then.model.results.iter().all(|r| r.name == "Join" || r.error.is_none()));
        if keep {
            assert!((volume(&then, "L") - 900.0).abs() < 1e-6);
        }
        let mut saved = final_state_only(&then.model.saved(&then.doc).unwrap());
        if older {
            for state in saved.records["states"].as_array_mut().unwrap() {
                state.as_object_mut().unwrap().remove("feature_bodies");
            }
        }
        let steps = s.undo.len();
        let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
        assert_eq!(s.undo.len(), steps + usize::from(keep), "{operation} at {x}, older {older}: {said}");
        if keep {
            // The last millimetre was cut from a 10 mm cube.
            assert!((volume(&s, "L") - 900.0).abs() < 1e-6, "{said}");
            assert!(said.contains("intermediate states") && !said.contains("not kept as saved: L"), "{said}");
            s.execute("edit.undo", &json!({})).unwrap();
        } else {
            assert!(!said.contains("later steps had worked") && !said.contains("intermediate states"), "{said}");
        }
        assert_eq!(placed(&mut s), rebuilt, "{said}");
    }
}

/// #41946. In an older file without `feature_bodies` or intermediate states, a
/// part-scoped cut or a pattern/mirror repeating a cut still keeps the cut
/// local body with Undo when Combine absorbs it on rebuild.
#[test]
fn open_saved_model_thinned_pattern_mirror_and_part_scoped_cut_keep_local_body_in_older_file() {
    #[derive(Copy, Clone, Debug)]
    enum Mode {
        PartScoped,
        Pattern,
        Mirror,
    }
    for mode in [Mode::PartScoped, Mode::Pattern, Mode::Mirror] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = block_to_split(dir.path(), true);
        let local = json!({"body_name": "L", "operation": "new", "corner": [45, 0, 0], "length": 10, "width": 10, "height": 10});
        s.execute("solid.box", &local).unwrap();
        s.execute("solid.combine", &json!({"name": "Join", "target": "B", "tools": ["L"], "operation": "join"})).unwrap();
        let e = json!({"body_name": "E", "operation": "new", "corner": [54, 15, 0], "length": 10, "width": 10, "height": 10});
        s.execute("solid.box", &e).unwrap();
        match mode {
            Mode::PartScoped => {
                let cut = json!({"operation": "cut", "corner": [54, 0, 0], "length": 1, "width": 25, "height": 10});
                s.execute("solid.box", &cut).unwrap();
                let mut doc = (*s.doc).clone();
                doc.features.last_mut().unwrap().participants = vec![format!("{}0", solidcraft_doc::PART_SCOPE)];
                s.set_doc(doc);
                s.refresh();
            }
            Mode::Pattern => {
                let cut = json!({"name": "NotchCut", "operation": "cut", "corner": [63, 0, 0], "length": 1, "width": 25, "height": 10});
                s.execute("solid.box", &cut).unwrap();
                s.execute("solid.pattern.rectangular", &json!({"features": ["NotchCut"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 9})).unwrap();
            }
            Mode::Mirror => {
                let cut = json!({"name": "NotchCut", "operation": "cut", "corner": [63, 0, 0], "length": 1, "width": 25, "height": 10});
                s.execute("solid.box", &cut).unwrap();
                s.execute("solid.mirror", &json!({"features": ["NotchCut"], "plane": {"origin": [59, 0, 0], "normal": [1, 0, 0]}})).unwrap();
            }
        }
        s.execute("solid.move", &json!({"bodies": ["E"], "translate": [0, 10, 0]})).unwrap();
        let rebuilt = placed(&mut s);
        let mut then = Session::new((*s.doc).clone());
        refuse_combine(&mut then, "Join");
        assert!(then.model.results.iter().all(|r| r.name == "Join" || r.error.is_none()), "{mode:?}: {:?}", then.model.results);
        assert!((volume(&then, "L") - 900.0).abs() < 1e-6, "{mode:?}");
        let mut saved = final_state_only(&then.model.saved(&then.doc).unwrap());
        for state in saved.records["states"].as_array_mut().unwrap() {
            state.as_object_mut().unwrap().remove("feature_bodies");
        }
        let steps = s.undo.len();
        let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
        assert_eq!(s.undo.len(), steps + 1, "{mode:?}: {said}");
        assert!((volume(&s, "L") - 900.0).abs() < 1e-6, "{mode:?}: {said}");
        assert!(said.contains("intermediate states") && !said.contains("not kept as saved: L"), "{mode:?}: {said}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(placed(&mut s), rebuilt, "{mode:?}: {said}");
    }
}

/// #41946 review: an unscoped Fillet (`body: None`) in an older thinned file
/// without `feature_bodies` still preserves the filleted tool body with Undo
/// when a previously failing Combine consumes it on rebuild.
#[test]
fn open_saved_model_thinned_unscoped_fillet_keeps_local_body_in_older_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = block_to_split(dir.path(), true);
    let local = json!({"body_name": "L", "operation": "new", "corner": [45, 0, 0], "length": 10, "width": 10, "height": 10});
    s.execute("solid.box", &local).unwrap();
    s.execute("solid.combine", &json!({"name": "Join", "target": "B", "tools": ["L"], "operation": "join"})).unwrap();
    // Add an unscoped Fillet (body: None, point-picked edge on L) with no named target body.
    s.execute("solid.fillet", &json!({"edges": [[55, 5, 10]], "radius": 1})).unwrap();
    let mut doc = (*s.doc).clone();
    let fillet = doc.features.last_mut().unwrap();
    if let solidcraft_doc::FeatureKind::Fillet { body, .. } = &mut fillet.kind {
        *body = None;
    }
    fillet.participants.clear();
    fillet.edge_names.clear();
    fillet.edge_refs.clear();
    s.set_doc(doc);
    s.refresh();
    let rebuilt = placed(&mut s);
    let mut then = Session::new((*s.doc).clone());
    refuse_combine(&mut then, "Join");
    let saved_l = volume(&then, "L");
    assert!(saved_l < 1000.0 - 0.1, "fillet removed volume: {saved_l}");
    let mut saved = final_state_only(&then.model.saved(&then.doc).unwrap());
    for state in saved.records["states"].as_array_mut().unwrap() {
        state.as_object_mut().unwrap().remove("feature_bodies");
    }
    let steps = s.undo.len();
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    assert_eq!(s.undo.len(), steps + 1, "{said}");
    assert!((volume(&s, "L") - saved_l).abs() < 1e-6, "{said}");
    assert!(said.contains("intermediate states") && !said.contains("not kept as saved: L"), "{said}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(placed(&mut s), rebuilt, "{said}");
}

/// #41946 review: in a thinned file, if Combine consumed split piece `B (2)`
/// and a later independent box reused that name, a now-failing Combine must
/// still treat `B (2)` as consumed rather than reporting a new split piece.
#[test]
fn open_saved_model_thinned_consumed_piece_with_reused_box_name_is_not_new() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = split_assembly(dir.path(), true, Some("intersect"), |_| {});
    let reused = json!({"body_name": "B (2)", "operation": "new", "corner": [120, 0, 0], "length": 10, "width": 10, "height": 10});
    s.execute("solid.box", &reused).unwrap();
    let saved = final_state_only(&s.model.saved(&s.doc).unwrap());
    notch_height(&mut s, 6);
    refuse_combine(&mut s, "Combine");
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    assert!(!said.contains("makes more bodies"), "{said}");
    assert!(placed(&mut s).contains(&("B (2)".into(), 1_000_000, [120_000, 0, 0])), "{said}");
    assert!(placed(&mut s).contains(&("C".into(), 250_000, [45_000, 0, 0])), "{said}");
}

/// #41946 review: in a thinned file, if a later cut removed an entire split
/// piece when saved and now leaves a partial piece on rebuild, the Split must
/// not falsely report making more bodies than when saved.
#[test]
fn open_saved_model_thinned_cut_leaving_partial_piece_is_not_reported_as_extra_split_body() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = block_to_split(dir.path(), true);
    notch_and_split(&mut s, &[20], 2);
    notch_height(&mut s, 5);
    s.execute("parameters.add", &json!({"name": "cut_len", "expression": "25 mm"})).unwrap();
    let cut = json!({"operation": "cut", "targets": ["B (2)"], "corner": [28, -2, -2], "length": "cut_len", "width": 14, "height": 10});
    s.execute("solid.box", &cut).unwrap();
    assert!(s.model.state().body("B (2)").is_none(), "cut removed the entire B (2) piece when saved");
    let saved = final_state_only(&s.model.saved(&s.doc).unwrap());
    // Now shorten the cut so a partial B (2) piece survives on rebuild.
    s.execute("parameters.change", &json!({"name": "cut_len", "expression": "10 mm"})).unwrap();
    assert!(s.model.state().body("B (2)").is_some(), "partial B (2) survives now");
    let said = super::open_saved_model::keep_saved_model(&mut s, &saved).join(" ");
    assert!(!said.contains("makes more bodies"), "{said}");
}

/// #41946. The saved box and a new piece of the link both want B (2).
/// A later step on that name now reaches the piece instead of the box.
fn check_displaced_box(command: &str, args: Value, expected: &[(i64, [i64; 3])]) {
    let dir = tempfile::tempdir().unwrap();
    let mut s = block_to_split(dir.path(), true);
    notch_and_split(&mut s, &[20], 2);
    let cube = json!({"body_name": "B (2)", "operation": "new", "corner": [100, 0, 0], "length": 10, "width": 10, "height": 10});
    s.execute("solid.box", &cube).unwrap();
    s.execute(command, &args).unwrap();
    let mut saved = s.model.saved(&s.doc).unwrap();
    for feature in saved.records["features"].as_array_mut().unwrap() {
        feature.as_object_mut().unwrap().remove("results");
    }
    notch_height(&mut s, 5);
    let mut linked = placed(&mut s);
    linked.retain(|(_, _, p)| p[0] < 100_000);
    assert_eq!(linked.len(), 3);
    assert!(linked.iter().any(|(name, _, p)| name == "B (2)" && p[0] == 30_000));
    let thinned = final_state_only(&saved);
    let mut older = final_state_only(&saved);
    for state in older.records["states"].as_array_mut().unwrap() {
        state.as_object_mut().unwrap().remove("feature_bodies");
    }
    for (format, model) in [("all", saved), ("thinned", thinned), ("older", older)] {
        let path = with_stale_model(dir.path(), "assembly.sc", &s.doc, &model);
        for (mut opened, said) in opened_both_ways(&path) {
            let shown = placed(&mut opened);
            let mut exact = linked.clone();
            if args["targets"] == json!(["B", "B (2)"]) {
                // Depending on the import reused, named_target refuses the
                // ambiguous cut or it leaves both 20 × 5 mm pieces 9 mm wide.
                let size = if said.contains("is ambiguous") { 1_000_000 } else { 900_000 };
                exact = vec![("B".into(), size, [0, 0, 0]), ("B (1)".into(), 2_500_000, [0, 0, 5_000]), ("B (2)".into(), size, [30_000, 0, 0])];
            }
            assert!(exact.iter().all(|body| shown.contains(body)), "{format}: {shown:?} {said}");
            assert_eq!(shown.len(), exact.len() + expected.len(), "{format}: {shown:?} {said}");
            let mut boxes: Vec<_> = shown.iter().filter(|(_, _, p)| p[0] >= 100_000).map(|(_, v, p)| (*v, *p)).collect();
            boxes.sort();
            assert_eq!(boxes, expected, "{format}: {said}");
            // Reusing the import can change the number of the fallback BodyN.
            let name = &shown.iter().find(|(name, ..)| name.starts_with("Body")).unwrap().0;
            if command == "solid.move" {
                let bounds = solidcraft_kernel::measure(&opened.model.state().body(name).unwrap().body).unwrap().bbox;
                assert!((bounds.min.y - 30.0).abs() < 1e-6 && (bounds.max.y - 40.0).abs() < 1e-6, "{format}: {bounds:?}");
            }
            assert!(said.contains(&format!("{name} was saved as B (2)")) && said.contains(&format!("{name} Saved Model")), "{format}: {said}");
            assert!(said.contains("Parting makes more bodies than when this design was saved, including B (2)"), "{format}: {said}");
            assert_eq!(opened.undo.len(), 1, "{format}: {said}");
            opened.execute("edit.undo", &json!({})).unwrap();
            exact.push((name.clone(), 1_000_000, [100_000, 0, 0]));
            assert_eq!(placed(&mut opened), exact, "{format}: {said}");
        }
    }
}

#[test]
fn open_saved_model_keeps_displaced_box_move() {
    check_displaced_box("solid.move", json!({"bodies": ["B (2)"], "translate": [0, 30, 0]}), &[(1_000_000, [100_000, 30_000, 0])]);
}

#[test]
fn open_saved_model_keeps_displaced_box_fillet() {
    // One 10 mm edge loses 10 × (1 - π/4) mm³.
    check_displaced_box("solid.fillet", json!({"body": "B (2)", "edges": [[110, 5, 10]], "radius": 1}), &[(997_854, [100_000, 0, 0])]);
}

#[test]
fn open_saved_model_keeps_displaced_box_slot() {
    let slot = json!({"operation": "cut", "targets": ["B (2)"], "corner": [104, 0, 0], "length": 1, "width": 10, "height": 10});
    check_displaced_box("solid.box", slot, &[(400_000, [100_000, 0, 0]), (500_000, [105_000, 0, 0])]);
}

#[test]
fn open_saved_model_keeps_displaced_box_cut_across_both_bodies() {
    let cut = json!({"operation": "cut", "targets": ["B", "B (2)"], "corner": [0, 9, 0], "length": 110, "width": 1, "height": 10});
    check_displaced_box("solid.box", cut, &[(900_000, [100_000, 0, 0])]);
}

/// #41291: a file without room for every state leaves some out, and opening evaluates their features again.
/// Where that takes long, a window is given the design as saved at once, view-only, then the design
/// itself, ready to edit; this build's file and another build's alike. Not where it is quick.
#[test]
fn a_window_shows_a_design_as_saved_while_left_out_features_are_evaluated() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
    for (took, waits) in [(5000.0, true), (20.0, false)] {
        let mut saved = s.model.saved(&s.doc).unwrap();
        saved.records["features"][0]["ms"] = json!(took);
        let pieces: Vec<_> = (0..saved.bodies.len()).map(|i| vec![(i, 1)]).collect();
        let (thinned, _, _) = saved.thinned(&pieces, 0).unwrap();
        assert!(thinned.records["features"][0].get("state").is_none() && (thinned.left_out_ms() - took).abs() < 1e-9, "the box's state is left out");
        let own = dir.path().join(format!("own-{waits}.sc"));
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&thinned)).unwrap();
        std::fs::write(&own, bytes).unwrap();
        let others = with_stale_model(dir.path(), &format!("other-{waits}.sc"), &s.doc, &thinned);
        for (path, another) in [(own, false), (others, true)] {
            let what = format!("took {took} ms, another build's: {another}");
            let shown = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = shown.clone();
            let mut opened = Session { open_stale: Some(Box::new(move |design: Session| seen.lock().unwrap().push(design))), ..Session::default() };
            opened.execute("doc.open", &json!({"path": path})).unwrap();
            let mut shown = std::mem::take(&mut *shown.lock().unwrap());
            assert_eq!(shown.len(), usize::from(waits), "{what}: shown once, or not at all");
            if let Some(design) = shown.first_mut() {
                assert!(design.provisional && design.read_only && design.model.is_shown_only(), "{what}");
                assert_eq!((volumes(design), design.model.recomputed), (volumes(&s), 0), "{what}: as saved, nothing evaluated for it");
                assert!(design.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).is_err(), "{what}: view-only");
            }
            assert!(!opened.provisional && !opened.read_only && opened.model.recomputed > 0, "{what}: the design itself");
            assert_eq!((volumes(&opened), opened.rechecking()), (volumes(&s), another), "{what}");
            opened.settle_recheck(true);
            assert!(!opened.is_dirty() && opened.undo.is_empty(), "{what}");
            opened.execute("solid.box", &json!({"corner": [50, 0, 0], "length": 1, "width": 1, "height": 1})).unwrap();
        }
    }
}

/// #40742: when a rebuild makes an extra body in a feature and shifts later bodies on by one name,
/// the matching bodies keep their saved names on their parametric feature instead of being frozen
/// as static `Saved Model` copies, so edits to earlier features still update them, the new piece is
/// left out so the design opens as saved, and Undo right after opening restores the raw rebuild.
#[test]
fn a_rebuilt_body_that_only_shifted_by_name_stays_parametric() {
    let dir = tempfile::tempdir().unwrap();
    // 1. Extrude of two plates (40x40x1 = 1600 mm³, 30x40x1 = 1200 mm³) where the rebuild inserts
    //    a 5x5x1 = 25 mm³ middle piece, shifting `A (2)` to `A (3)`.
    let mut old = Session::default();
    old.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    old.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    old.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [90, 40]})).unwrap();
    old.execute("sketch.finish", &json!({})).unwrap();
    old.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    let saved = old.model.saved(&old.doc).unwrap();
    assert_eq!(volumes(&old), [("A".to_string(), 1600.0), ("A (2)".to_string(), 1200.0)]);

    let mut rebuilt_doc_s = Session::default();
    rebuilt_doc_s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    rebuilt_doc_s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    rebuilt_doc_s.execute("sketch.rectangle.two_point", &json!({"p0": [45, 0], "p1": [50, 5]})).unwrap();
    rebuilt_doc_s.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [90, 40]})).unwrap();
    rebuilt_doc_s.execute("sketch.finish", &json!({})).unwrap();
    rebuilt_doc_s.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    let mut doc = (*rebuilt_doc_s.doc).clone();
    doc.features[1].body_names = old.doc.features[1].body_names.clone();
    let path = with_stale_model(dir.path(), "shifted.sc", &doc, &saved);

    for (mut s, said) in opened_both_ways(&path) {
        assert!(!said.contains("Saved Model"), "A (2) must not be frozen as a fixed copy: {said}");
        assert!(said.contains("This version also builds A (3)") && said.contains("The design opens as saved"), "{said}");
        assert!(s.kept_as_saved().is_empty(), "no body kept as fixed copy: {:?}", s.kept_as_saved());
        assert_eq!(volumes(&s).len(), 2, "opens with saved bodies only: {:?}", volumes(&s));
        assert!((volume(&s, "A") - 1600.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 1200.0).abs() < 1e-6);

        // Editing the Extrude from 1 mm to 2 mm must update BOTH A and A (2).
        let extrude = s.doc.features[1].name.clone();
        s.execute("timeline.edit", &json!({"feature": extrude, "set": {"extent.distance": 2}})).unwrap();
        assert_eq!(volumes(&s).len(), 2, "new piece stays left out after edit: {:?}", volumes(&s));
        assert!((volume(&s, "A") - 3200.0).abs() < 1e-6, "A after edit: {}", volume(&s, "A"));
        assert!((volume(&s, "A (2)") - 2400.0).abs() < 1e-6, "A (2) after edit: {}", volume(&s, "A (2)"));

        // Save and reopen: still parametric, no warnings, same volumes.
        let again = dir.path().join("shifted_again.sc");
        s.execute("file.save", &json!({"path": again})).unwrap();
        for (reopened, resaid) in opened_both_ways(&again) {
            assert!(resaid.is_empty(), "no warnings on reopen: {resaid}");
            assert!((volume(&reopened, "A") - 3200.0).abs() < 1e-6);
            assert!((volume(&reopened, "A (2)") - 2400.0).abs() < 1e-6);
        }

        // Undo the edit, then Undo the open adjustment -> raw rebuilt design (A (2) = 25, A (3) = 1200).
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(volumes(&s).len(), 3, "raw rebuild after undo: {:?}", volumes(&s));
        assert!((volume(&s, "A") - 1600.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 25.0).abs() < 1e-6);
        assert!((volume(&s, "A (3)") - 1200.0).abs() < 1e-6);
    }

    // 2. Three plates where the extra piece shifts two saved plates (`A (2)` -> `A (3)`, `A (3)` -> `A (4)`).
    let mut old3 = Session::default();
    old3.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    old3.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    old3.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [90, 40]})).unwrap();
    old3.execute("sketch.rectangle.two_point", &json!({"p0": [100, 0], "p1": [120, 40]})).unwrap();
    old3.execute("sketch.finish", &json!({})).unwrap();
    old3.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    let saved3 = old3.model.saved(&old3.doc).unwrap();
    assert_eq!(volumes(&old3), [("A".to_string(), 1600.0), ("A (2)".to_string(), 1200.0), ("A (3)".to_string(), 800.0)]);

    let mut new3 = Session::default();
    new3.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    new3.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    new3.execute("sketch.rectangle.two_point", &json!({"p0": [45, 0], "p1": [50, 5]})).unwrap();
    new3.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [90, 40]})).unwrap();
    new3.execute("sketch.rectangle.two_point", &json!({"p0": [100, 0], "p1": [120, 40]})).unwrap();
    new3.execute("sketch.finish", &json!({})).unwrap();
    new3.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    let mut doc3 = (*new3.doc).clone();
    doc3.features[1].body_names = old3.doc.features[1].body_names.clone();
    let path3 = with_stale_model(dir.path(), "shifted_three.sc", &doc3, &saved3);

    for (mut s, said) in opened_both_ways(&path3) {
        assert!(!said.contains("Saved Model"), "{said}");
        assert!(said.contains("This version also builds A (4)") && said.contains("The design opens as saved"), "{said}");
        assert_eq!(volumes(&s).len(), 3, "{:?}", volumes(&s));
        assert!((volume(&s, "A") - 1600.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 1200.0).abs() < 1e-6);
        assert!((volume(&s, "A (3)") - 800.0).abs() < 1e-6);
        let extrude = s.doc.features[1].name.clone();
        s.execute("timeline.edit", &json!({"feature": extrude, "set": {"extent.distance": 2}})).unwrap();
        assert!((volume(&s, "A") - 3200.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 2400.0).abs() < 1e-6);
        assert!((volume(&s, "A (3)") - 1600.0).abs() < 1e-6);
    }

    // 3. Mirrored, patterned, and moved copies whose saved name (`A (2)`) was taken by an extra
    //    piece from Extrude, with a downstream in-place Move on `A (2)`.
    let copy_cases: [(&str, &str, serde_json::Value); 3] = [
        ("shifted_mirror.sc", "solid.mirror", json!({"bodies": ["A"], "plane": "YZ"})),
        ("shifted_pattern.sc", "solid.pattern.rectangular", json!({"bodies": ["A"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 80})),
        ("shifted_move.sc", "solid.move", json!({"bodies": ["A"], "translate": [80, 0, 0], "copy": true})),
    ];
    for (file, cmd, params) in copy_cases {
        let mut old_c = Session::default();
        old_c.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
        old_c.execute("sketch.rectangle.two_point", &json!({"p0": [10, 0], "p1": [50, 40]})).unwrap();
        old_c.execute("sketch.finish", &json!({})).unwrap();
        old_c.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
        old_c.execute(cmd, &params).unwrap();
        old_c.execute("solid.move", &json!({"bodies": ["A (2)"], "translate": [0, 0, 5]})).unwrap();
        let saved_c = old_c.model.saved(&old_c.doc).unwrap();
        assert_eq!(volumes(&old_c), [("A".to_string(), 1600.0), ("A (2)".to_string(), 1600.0)], "{file}");

        let mut new_c = Session::default();
        new_c.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
        new_c.execute("sketch.rectangle.two_point", &json!({"p0": [10, 0], "p1": [50, 40]})).unwrap();
        new_c.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [65, 5]})).unwrap();
        new_c.execute("sketch.finish", &json!({})).unwrap();
        new_c.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
        new_c.execute(cmd, &params).unwrap();
        new_c.execute("solid.move", &json!({"bodies": ["A (2)"], "translate": [0, 0, 5]})).unwrap();
        let mut doc_c = (*new_c.doc).clone();
        doc_c.features[1].body_names = old_c.doc.features[1].body_names.clone();
        doc_c.features[2].body_names = old_c.doc.features[2].body_names.clone();
        let path_c = with_stale_model(dir.path(), file, &doc_c, &saved_c);

        for (mut s, said) in opened_both_ways(&path_c) {
            assert!(!said.contains("Saved Model"), "{file}: copy must not be frozen: {said}");
            assert!(said.contains("This version also builds A (3)") && said.contains("The design opens as saved"), "{file}: {said}");
            assert_eq!(volumes(&s).len(), 2, "{file}: {:?}", volumes(&s));
            assert!((volume(&s, "A") - 1600.0).abs() < 1e-6, "{file}");
            assert!((volume(&s, "A (2)") - 1600.0).abs() < 1e-6, "{file}");
            let extrude = s.doc.features[1].name.clone();
            s.execute("timeline.edit", &json!({"feature": extrude, "set": {"extent.distance": 2}})).unwrap();
            assert!((volume(&s, "A") - 3200.0).abs() < 1e-6, "{file}");
            assert!((volume(&s, "A (2)") - 3200.0).abs() < 1e-6, "{file}");
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(volumes(&s).len(), 3, "{file}: raw rebuild after undo: {:?}", volumes(&s));
        }
    }

    // 4. Mixed case: `A` genuinely changed shape (1600 -> 1520 mm³) while `A (2)` (1200 mm³) only
    //    shifted because of a 25 mm³ extra piece. `A` is kept as saved, `A (2)` stays parametric,
    //    and the new 25 mm³ `A (3)` is left out.
    let mut mixed_new = Session::default();
    mixed_new.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    mixed_new.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [38, 40]})).unwrap();
    mixed_new.execute("sketch.rectangle.two_point", &json!({"p0": [45, 0], "p1": [50, 5]})).unwrap();
    mixed_new.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [90, 40]})).unwrap();
    mixed_new.execute("sketch.finish", &json!({})).unwrap();
    mixed_new.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    let mut doc_mixed = (*mixed_new.doc).clone();
    doc_mixed.features[1].body_names = old.doc.features[1].body_names.clone();
    let path_mixed = with_stale_model(dir.path(), "shifted_mixed.sc", &doc_mixed, &saved);

    for (mut s, said) in opened_both_ways(&path_mixed) {
        assert!(said.contains("A Saved Model") && !said.contains("A (2) Saved Model"), "{said}");
        assert!(said.contains("This version also builds A (3)") && said.contains("left out with A"), "{said}");
        assert_eq!(volumes(&s).len(), 2, "{:?}", volumes(&s));
        assert!((volume(&s, "A") - 1600.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 1200.0).abs() < 1e-6);
        let extrude = s.doc.features[1].name.clone();
        s.execute("timeline.edit", &json!({"feature": extrude, "set": {"extent.distance": 2}})).unwrap();
        // `A` stays frozen at 1600 mm³, while `A (2)` updates parametrically to 2400 mm³.
        assert!((volume(&s, "A") - 1600.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 2400.0).abs() < 1e-6);
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(volumes(&s).len(), 3, "raw rebuild after undo: {:?}", volumes(&s));
        assert!((volume(&s, "A") - 1520.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 25.0).abs() < 1e-6);
        assert!((volume(&s, "A (3)") - 1200.0).abs() < 1e-6);
    }

    // 5. Non-conflicting extra output (`A (3)`) keeps its own free name when a displaced sibling
    //    (`A (2)` that stole a mirrored copy's name) gets a fresh name (`A (4)`), both new pieces
    //    are left out so the design opens as saved (#37589), and reordered outputs move
    //    `requested_body_names` without duplicating requests across slots.
    let mut old_m2 = Session::default();
    old_m2.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    old_m2.execute("sketch.rectangle.two_point", &json!({"p0": [10, 0], "p1": [50, 40]})).unwrap();
    old_m2.execute("sketch.finish", &json!({})).unwrap();
    old_m2.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    old_m2.execute("solid.mirror", &json!({"bodies": ["A"], "plane": "YZ"})).unwrap();
    let saved_m2 = old_m2.model.saved(&old_m2.doc).unwrap();

    let mut new_m2 = Session::default();
    new_m2.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    new_m2.execute("sketch.rectangle.two_point", &json!({"p0": [10, 0], "p1": [50, 40]})).unwrap();
    new_m2.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [65, 5]})).unwrap();
    new_m2.execute("sketch.rectangle.two_point", &json!({"p0": [70, 0], "p1": [76, 6]})).unwrap();
    new_m2.execute("sketch.finish", &json!({})).unwrap();
    new_m2.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    new_m2.execute("solid.mirror", &json!({"bodies": ["A"], "plane": "YZ"})).unwrap();
    let mut doc_m2 = (*new_m2.doc).clone();
    doc_m2.features[1].body_names = old_m2.doc.features[1].body_names.clone();
    doc_m2.features[2].body_names = old_m2.doc.features[2].body_names.clone();
    let path_m2 = with_stale_model(dir.path(), "shifted_two_extra.sc", &doc_m2, &saved_m2);
    for (mut s, said) in opened_both_ways(&path_m2) {
        assert!(!said.contains("Saved Model"), "{said}");
        assert_eq!(s.doc.features[1].body_names, vec!["A", "A (4)", "A (3)"]);
        assert!(said.contains("This version also builds A (4)") && said.contains("This version also builds A (3)"), "{said}");
        assert_eq!(volumes(&s).len(), 2, "{:?}", volumes(&s));
        assert!((volume(&s, "A") - 1600.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 1600.0).abs() < 1e-6);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(volumes(&s).len(), 4, "raw rebuild after undo: {:?}", volumes(&s));
    }

    let mut swapped = Session::default();
    swapped.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    swapped.execute("sketch.rectangle.two_point", &json!({"p0": [60, 0], "p1": [90, 40]})).unwrap();
    swapped.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    swapped.execute("sketch.finish", &json!({})).unwrap();
    swapped.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1, "operation": "new", "body_name": "A"})).unwrap();
    let mut doc_swapped = (*swapped.doc).clone();
    doc_swapped.features[1].body_names = vec!["A".into(), "A (2)".into()];
    doc_swapped.features[1].requested_body_names = vec!["A".into()];
    let path_swapped = with_stale_model(dir.path(), "swapped_requests.sc", &doc_swapped, &saved);
    for (s, said) in opened_both_ways(&path_swapped) {
        assert!(!said.contains("Saved Model"), "{said}");
        assert!((volume(&s, "A") - 1600.0).abs() < 1e-6);
        assert!((volume(&s, "A (2)") - 1200.0).abs() < 1e-6);
        assert_eq!(s.doc.features[1].requested_body_names, vec!["", "A"]);
    }
    crate::wait_for_kept_designs();
}

/// #41547: a design holds a linked block A (40 mm cube, 64,000 mm³) and a body B (20 mm cube,
/// 8,000 mm³, overlapping A by 10 × 20 × 20 = 4,000 mm³). Saved with C1 (A cut by B) failing and
/// a later C2 (B joined with or cut by a 10 mm cube D/K, 1,000 mm³) building, opening in a build
/// where C1 succeeds cuts A to 60,000 mm³ and leaves C2 failing: B is kept as saved (9,000 or
/// 7,000 mm³) and D/K must be left out even though linked A is shown as rebuilt. Conversely, if
/// the failing Join targeted linked A itself, its tool stays so nothing is lost.
#[test]
fn a_body_used_up_by_a_later_combine_is_left_out_beside_a_linked_part() {
    let dir = tempfile::tempdir().unwrap();
    let linked_part = {
        let mut part = Session::default();
        part.execute("solid.box", &json!({"body_name": "A", "length": 40, "width": 40, "height": 40, "corner": [0, 0, 0]})).unwrap();
        let path = dir.path().join("linked_a.sc");
        part.execute("file.save", &json!({"path": path})).unwrap();
        path
    };

    // Cases 1 & 2: C1 (A cut by B) failed when saved and succeeds now; C2 (Join D or Cut K on B)
    // built when saved and fails now. Linked A is shown as rebuilt (60,000), B is kept as saved
    // (9,000 or 7,000), and D/K is left out.
    for (op, tool_name, corner, want_b) in [("join", "D", [50, 15, 15], 9_000.0), ("cut", "K", [40, 15, 15], 7_000.0)] {
        let mut s = Session::default();
        s.execute("component.insert_design", &json!({"path": linked_part})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": 20, "width": 20, "height": 20, "corner": [30, 10, 10], "operation": "new"}))
            .unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "cut"})).unwrap();
        let c1 = s.doc.features.last().unwrap().id;
        // Make C1 fail while saving so B survives for C2.
        let mut failing_c1 = (*s.doc).clone();
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = failing_c1.feature_mut(c1).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("Missing".into()));
        }
        s.set_doc(failing_c1);
        s.refresh();
        assert_eq!(volumes(&s).len(), 2, "{op}: C1 failed as saved: {:?}", volumes(&s));
        s.execute("solid.box", &json!({"body_name": tool_name, "length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new"}))
            .unwrap();
        s.execute("solid.combine", &json!({"target": "B", "tools": [tool_name], "operation": op})).unwrap();
        assert_eq!(volumes(&s).len(), 2, "{op}: C2 built as saved: {:?}", volumes(&s));
        assert!((volume(&s, "B") - want_b).abs() < 1e-6, "{op}: {:?}", volumes(&s));
        let saved = s.model.saved(&s.doc).unwrap();
        // Now let C1 build on rebuild (remove the missing tool), so C1 consumes B and C2 fails.
        let mut working_c1 = (*s.doc).clone();
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = working_c1.feature_mut(c1).map(|f| &mut f.kind) {
            tools.retain(|t| t.0 != "Missing");
        }
        let path = with_stale_model(dir.path(), &format!("linked_{op}.sc"), &working_c1, &saved);
        for (mut opened, said) in opened_both_ways(&path) {
            let now = volumes(&opened);
            assert_eq!(now.len(), 2, "{op}: {now:?}\n{said}");
            assert!((volume(&opened, "A") - 60_000.0).abs() < 1e-6, "{op}: {now:?}\n{said}");
            assert!((volume(&opened, "B") - want_b).abs() < 1e-6, "{op}: {now:?}\n{said}");
            assert!(opened.model.state().body(tool_name).is_none(), "{op}: {tool_name} should be left out: {now:?}\n{said}");
            assert!(said.contains(&format!("{tool_name} is left out")), "{op}: {said}");
            // Undo restores the rebuilt state: A cut (60,000), B consumed, D/K back (1,000).
            opened.execute("edit.undo", &json!({})).unwrap();
            let undone = volumes(&opened);
            assert_eq!(undone.len(), 2, "{op} undo: {undone:?}");
            assert!((volume(&opened, "A") - 60_000.0).abs() < 1e-6, "{op} undo: {undone:?}");
            assert!((volume(&opened, tool_name) - 1_000.0).abs() < 1e-6, "{op} undo: {undone:?}");
        }
    }

    // Case 3: a failing Join whose own target IS linked A (which is shown as rebuilt, not kept
    // as saved) must keep its tool D so D is not lost from the design.
    {
        let mut s = Session::default();
        s.execute("component.insert_design", &json!({"path": linked_part})).unwrap();
        s.execute("solid.box", &json!({"body_name": "D", "length": 10, "width": 10, "height": 10, "corner": [40, 15, 15], "operation": "new"}))
            .unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["D"], "operation": "join"})).unwrap();
        assert!((volume(&s, "A") - 65_000.0).abs() < 1e-6, "{:?}", volumes(&s));
        let saved = s.model.saved(&s.doc).unwrap();
        let join = s.doc.features.last().unwrap().id;
        let mut failing_join = (*s.doc).clone();
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = failing_join.feature_mut(join).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        let path = with_stale_model(dir.path(), "linked_target_fails.sc", &failing_join, &saved);
        for (opened, said) in opened_both_ways(&path) {
            let now = volumes(&opened);
            assert_eq!(now.len(), 2, "linked target: {now:?}\n{said}");
            assert!((volume(&opened, "A") - 64_000.0).abs() < 1e-6, "linked target: {now:?}\n{said}");
            assert!((volume(&opened, "D") - 1_000.0).abs() < 1e-6, "linked target: {now:?}\n{said}");
            assert!(!said.contains("D is left out"), "linked target: {said}");
        }
    }

    // Case 4: linked A differs (not kept, so no kept candidates at all), while an unrelated
    // failing Intersect(X, Y) leaves X matching saved: Y must still be left out.
    {
        let mut s = Session::default();
        s.execute("component.insert_design", &json!({"path": linked_part})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": 20, "width": 20, "height": 20, "corner": [30, 10, 10], "operation": "new"}))
            .unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "cut"})).unwrap();
        let c1 = s.doc.features.last().unwrap().id;
        // Make C1 fail when saved, and remove B so only A differs on rebuild.
        let mut doc = (*s.doc).clone();
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(c1).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("Missing".into()));
        }
        s.set_doc(doc);
        s.refresh();
        s.execute("solid.remove", &json!({"bodies": ["B"]})).unwrap();
        // Unrelated X (10 mm cube) inside Y (20 mm cube): Intersect(X, Y) leaves X unchanged at 1,000.
        s.execute("solid.box", &json!({"body_name": "X", "length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new"}))
            .unwrap();
        s.execute("solid.box", &json!({"body_name": "Y", "length": 20, "width": 20, "height": 20, "corner": [95, -5, -5], "operation": "new"}))
            .unwrap();
        s.execute("solid.combine", &json!({"target": "X", "tools": ["Y"], "operation": "intersect"})).unwrap();
        let saved = s.model.saved(&s.doc).unwrap();
        let intersect = s.doc.features.last().unwrap().id;
        let mut rebuilt_doc = (*s.doc).clone();
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = rebuilt_doc.feature_mut(c1).map(|f| &mut f.kind) {
            tools.retain(|t| t.0 != "Missing");
        }
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = rebuilt_doc.feature_mut(intersect).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("X".into()));
        }
        let path = with_stale_model(dir.path(), "linked_plus_unchanged_target.sc", &rebuilt_doc, &saved);
        for (opened, said) in opened_both_ways(&path) {
            let now = volumes(&opened);
            assert_eq!(now.len(), 2, "unchanged target: {now:?}\n{said}");
            assert!((volume(&opened, "A") - 60_000.0).abs() < 1e-6, "unchanged target: {now:?}\n{said}");
            assert!((volume(&opened, "X") - 1_000.0).abs() < 1e-6, "unchanged target: {now:?}\n{said}");
            assert!(opened.model.state().body("Y").is_none(), "Y should be left out: {now:?}\n{said}");
            assert!(said.contains("Y is left out"), "unchanged target: {said}");
        }
    }
    crate::wait_for_kept_designs();
}

/// What the features of `s` say on their timeline rows, beside warnings: each feature's name with it.
fn said_by_features(s: &mut Session) -> Vec<(String, String)> {
    let reply = s.execute("document.inspect", &json!({"bodies": false, "timeline": "summary"})).unwrap();
    let rows = reply["timeline"].as_array().or_else(|| reply["timeline"]["features"].as_array()).unwrap_or_else(|| panic!("{reply}"));
    let texts = |f: &Value| {
        [&f["note"], &f["notice"]["message"], &f["notice"]["action"]["label"]].map(|v| v.as_str().unwrap_or_default().to_string()).join("|")
    };
    rows.iter().map(|f| (f["name"].as_str().unwrap_or_default().to_string(), texts(f))).filter(|(_, said)| said != "||").collect()
}

/// The design of #44107: a Plate the Slot cuts in two, a Block the Second only touches along an edge, and a
/// Pad with a Hole that starts 10 mm above it.
fn design_that_says_three_things() -> Session {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.box", json!({"length": 60, "width": 40, "height": 20, "operation": "new", "body_name": "Plate", "name": "Plate"})),
        (
            "solid.box",
            json!({"length": 5, "width": 60, "height": 40, "corner": [20, -5, -5], "operation": "cut", "targets": ["Plate"], "name": "Slot"}),
        ),
        (
            "solid.box",
            json!({"length": 20, "width": 20, "height": 20, "corner": [100, 0, 0], "operation": "new", "body_name": "Block", "name": "Block"}),
        ),
        (
            "solid.box",
            json!({"length": 20, "width": 20, "height": 20, "corner": [120, 20, 0], "operation": "join", "targets": ["Block"], "name": "Second"}),
        ),
        ("solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [200, 0, 0], "operation": "new", "body_name": "Pad", "name": "Pad"})),
        ("solid.hole", json!({"position": [215, 15, 30], "direction": [0, 0, -1], "diameter": 5, "depth": 4, "name": "Hole"})),
    ] {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    s
}

/// #44107: a design opened with its saved model says what it said before it was saved: that a cut split a
/// body, that a join kept bodies apart with the action that joins them, and that a hole's start moved. So
/// does one whose file kept the final state only; Compute All changes none of it. A model saved without the
/// list opens as before, and one with a damaged list is refused.
#[test]
fn an_opened_design_says_what_its_features_said_when_it_was_saved() {
    let mut s = design_that_says_three_things();
    let said = said_by_features(&mut s);
    assert_eq!(said.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Slot", "Second", "Hole"], "{said:?}");
    assert!(said[0].1.contains("split `Plate` into 2 bodies") && said[1].1.ends_with("|Make one body") && said[2].1.contains("10 mm"), "{said:?}");

    let saved = s.model.saved(&s.doc).unwrap();
    let mut opened = Session::opened((*s.doc).clone(), Some(&saved));
    assert_eq!(opened.model.last_recomputed, 0, "taken from the file");
    assert_eq!(said_by_features(&mut opened), said);
    // Saved again without a rebuild between, it is the same model.
    assert_eq!(opened.model.saved(&opened.doc).unwrap().records["feature_notes"], saved.records["feature_notes"]);
    opened.execute("timeline.compute_all", &json!({})).unwrap();
    assert_eq!(said_by_features(&mut opened), said);
    let mut thinned = Session::opened((*s.doc).clone(), Some(&final_state_only(&saved)));
    assert_eq!(said_by_features(&mut thinned), said);

    // As a model saved before.
    let mut older = s.model.saved(&s.doc).unwrap();
    older.records.as_object_mut().unwrap().remove("feature_notes");
    for state in older.records["states"].as_array_mut().unwrap() {
        state.as_object_mut().unwrap().remove("feature_notes");
    }
    let mut opened = Session::opened((*s.doc).clone(), Some(&older));
    assert_eq!((opened.model.last_recomputed, said_by_features(&mut opened)), (0, Vec::new()));
    // Notes of a list that isn't there, and one feature's twice.
    let mut lost = s.model.saved(&s.doc).unwrap();
    lost.records.as_object_mut().unwrap().remove("feature_notes");
    assert!(solidcraft_doc::Model::adopt(&s.doc, &lost).is_err());
    let mut twice = s.model.saved(&s.doc).unwrap();
    let first = twice.records["feature_notes"][0].clone();
    twice.records["feature_notes"][1] = first;
    assert!(solidcraft_doc::Model::adopt(&s.doc, &twice).is_err());
}

/// #44107: a piece of a cut that was renamed stays one in the cut's note, by its new name and with its
/// volume: at once, in the design opened with its saved model, and after a rebuild, which finds it by the
/// body it was split off and not by its name.
#[test]
fn a_cuts_note_names_a_renamed_piece_now_opened_and_rebuilt() {
    let mut s = design_that_says_three_things();
    let piece = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|name| name.starts_with("Plate (")).unwrap();
    s.execute("body.rename", &json!({"body": piece, "name": "Offcut"})).unwrap();
    let renamed = said_by_features(&mut s);
    assert!(renamed[0].1.contains("`Offcut` (") && !renamed[0].1.contains('?') && !renamed[0].1.contains(&piece), "{renamed:?}");
    let mut opened = Session::opened((*s.doc).clone(), Some(&s.model.saved(&s.doc).unwrap()));
    assert_eq!(said_by_features(&mut opened), renamed);
    opened.execute("timeline.compute_all", &json!({})).unwrap();
    assert_eq!(said_by_features(&mut opened), renamed);
}
