//! #27260: what Update Links reads for many links, on the paths it took before they were made
//! cheaper and on the paths it takes now: an evaluation shared by several links is handed to the
//! last of them instead of copied, and the design's occurrences are read once for each link that
//! changed instead of once for each joint.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

/// What an update reads, counted on this thread only.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Counts {
    /// Evaluated links copied for a link that shares their source.
    pub(super) eval_clones: usize,
    /// Passes over the design's occurrences made to find which joints sit on a link.
    pub(super) occurrence_scans: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { eval_clones: 0, occurrence_scans: 0 }) };
    static OLD: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn count(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut counts = c.get();
        f(&mut counts);
        c.set(counts);
    });
}

/// The counts since the last call.
fn take() -> Counts {
    COUNTS.with(|c| c.replace(Counts::default()))
}

/// Whether this thread reads as an update did before #27260.
pub(super) fn old_paths() -> bool {
    OLD.with(Cell::get)
}

/// Runs `f` taking the old paths when `old`.
fn with_paths<R>(old: bool, f: impl FnOnce() -> R) -> R {
    let before = OLD.with(|o| o.replace(old));
    let out = f();
    OLD.with(|o| o.set(before));
    out
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn scratch(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-link-reads-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn save_box(path: &Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path}));
}

/// #3330's part: a plate 60 × 40 × 5 with a Ø 6 hole at x = `hx` (10 mm), saved at `path`. The
/// session stays open to edit the part as a user would.
fn plate(path: &Path) -> Session {
    let mut part = Session::default();
    run(&mut part, "parameters.add", json!({"name": "hx", "expression": "10 mm"}));
    run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [-30, -20, 0], "body_name": "Plate"}));
    run(&mut part, "solid.cylinder", json!({"diameter": 6, "height": 7, "base": ["hx", 0, -1], "operation": "cut", "name": "Hole"}));
    run(&mut part, "file.save", json!({"path": path}));
    part
}

/// Another Ø 6 hole through the plate at `x`.
fn hole(part: &mut Session, x: f64, name: &str) {
    run(part, "solid.cylinder", json!({"diameter": 6, "height": 7, "base": [x, 0, -1], "operation": "cut", "name": name}));
}

/// The plate at `file` linked in as `Plate<i>`, 200 mm × `i` along x, and grounded, with a pin
/// `Pin<i>` jointed to the edge of its hole at height `z`.
fn pin_plate(s: &mut Session, file: &Path, i: usize, z: f64) {
    let dx = 200.0 * i as f64;
    let name = format!("Plate{i}");
    run(s, "component.insert_design", json!({"path": file, "name": name, "translate": [dx, 0, 0]}));
    run(s, "occurrence.ground", json!({"occurrence": format!("{name}:1"), "grounded": true}));
    run(s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [dx, 50, 0], "operation": "new", "body_name": format!("PinBody{i}")}));
    run(s, "component.create", json!({"name": format!("Pin{i}"), "parent": "root", "activate": false}));
    run(s, "component.move_bodies", json!({"bodies": [format!("PinBody{i}")], "component": format!("Pin{i}")}));
    let joint = json!({"type": "rigid", "name": format!("PinInHole{i}"), "flip": true,
        "a": {"occurrence": format!("{name}:1"), "circle": [13.0 + dx, 0, z]},
        "b": {"occurrence": format!("Pin{i}:1"), "circle": [3.0 + dx, 50, 0]}});
    run(s, "joint.create", joint);
}

/// `links` plates, each its own file, each pinned, with a sketch attached to the top face of every
/// third one.
fn many_plates(dir: &Path, links: usize) -> (Session, Vec<Session>, Vec<PathBuf>) {
    let mut s = Session::default();
    let (mut parts, mut files) = (Vec::new(), Vec::new());
    for i in 0..links {
        let path = dir.join(format!("plate{i}.solidcraft"));
        parts.push(plate(&path));
        files.push(path.clone());
        pin_plate(&mut s, &path, i, 5.0);
        if i % 3 == 0 {
            let dx = 200.0 * i as f64;
            run(&mut s, "sketch.create", json!({"plane": {"face": [dx + 25.0, 10, 5]}}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [dx + 20.0, 5], "p1": [dx + 24.0, 9]}));
            run(&mut s, "sketch.finish", json!({}));
        }
    }
    (s, parts, files)
}

/// What an update did: the reply or its error, the whole design, the joints as they solved, and
/// the counts.
fn update_result(s: &mut Session, old: bool) -> (String, String, Value, Counts, usize) {
    take();
    crate::tests::doc_copies::take();
    let reply = with_paths(old, || s.execute("component.update_links", &json!({})));
    let (counts, copies) = (take(), crate::tests::doc_copies::take());
    let reply = match reply {
        Ok(reply) => reply.to_string(),
        Err(e) => format!("error: {e}"),
    };
    (reply, s.doc.to_json(), run(s, "joint.list", json!({})), counts, copies)
}

fn reply_field(reply: &str, field: &str) -> Value {
    serde_json::from_str::<Value>(reply).unwrap_or_else(|e| panic!("{reply}: {e}"))[field].clone()
}

/// Many links, a few of them changed, with joints on their faces and sketches attached to them:
/// the same design, joints and notes come of the old paths and the new ones, with the occurrences
/// read once for each link that changed.
#[test]
fn many_plates_give_the_same_design_with_fewer_occurrence_reads() {
    // The counts and the "nothing changed" verdict below rest on the process-global READS
    // cache keeping this test's entries (#29786).
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("many-plates");
    let links = 9;
    let (mut old_session, mut parts, files) = many_plates(&dir, links);
    let (mut new_session, ..) = many_plates(&dir, links);
    assert_eq!(old_session.doc.to_json(), new_session.doc.to_json(), "the two assemblies start alike");
    // Three of them gain a hole that takes the first one's place in the file; one of those has a sketch.
    let changed = [0usize, 4, 5];
    for &i in &changed {
        hole(&mut parts[i], -10.0, "Hole2");
        run(&mut parts[i], "file.save", json!({"path": files[i], "overwrite": true}));
    }
    let (old_reply, old_doc, old_joints, old, old_copies) = update_result(&mut old_session, true);
    let (new_reply, new_doc, new_joints, new, new_copies) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&old_reply, "updated").as_array().map(Vec::len), Some(changed.len()), "{old_reply}");
    assert_eq!(old_reply, new_reply);
    assert_eq!(old_doc, new_doc, "the design differs");
    assert_eq!(old_joints, new_joints);
    println!("many plates, {links} links, {} changed: old {old:?} copies {old_copies}; new {new:?} copies {new_copies}", changed.len());
    assert_eq!(new.occurrence_scans, changed.len(), "the occurrences are read once for each link that changed: {new:?}");
    assert!(old.occurrence_scans >= 10 * new.occurrence_scans, "one read for each side of each of the {links} joints before: {old:?} {new:?}");
    assert_eq!((old.eval_clones, new.eval_clones), (changed.len(), 0), "each design is its own source: {old:?} {new:?}");
    assert_eq!(new_copies, old_copies);
    // Nothing changed since: nothing is read, copied or written.
    let (again, _, _, counts, copies) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&again, "updated"), json!([]), "{again}");
    assert_eq!((counts, copies), (Counts::default(), 0), "{counts:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Five links to two designs, in turn: each design is read once, each link but the last of its
/// design takes a copy of what was read, and the last takes it: the same design as when each took
/// a copy.
#[test]
fn a_shared_source_goes_to_its_last_link() {
    // The clone counts below rest on the process-global READS cache keeping this test's
    // entries (#29786).
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("shared-source");
    let (plate_file, block_file) = (dir.join("plate.solidcraft"), dir.join("block.solidcraft"));
    save_box(&plate_file, 30.0);
    save_box(&block_file, 10.0);
    let assemble = || {
        let mut s = Session::default();
        for (i, file) in [&plate_file, &plate_file, &block_file, &plate_file, &block_file].into_iter().enumerate() {
            run(&mut s, "component.insert_design", json!({"path": file, "name": format!("Link{i}"), "translate": [50 * i, 0, 0]}));
        }
        s
    };
    let (mut old_session, mut new_session) = (assemble(), assemble());
    assert_eq!(old_session.doc.to_json(), new_session.doc.to_json());
    save_box(&plate_file, 45.0);
    save_box(&block_file, 12.0);
    let (old_reply, old_doc, old_joints, old, _) = update_result(&mut old_session, true);
    let (new_reply, new_doc, new_joints, new, _) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&old_reply, "updated").as_array().map(Vec::len), Some(5), "{old_reply}");
    assert_eq!(old_reply, new_reply);
    assert_eq!(old_doc, new_doc);
    assert_eq!(old_joints, new_joints);
    assert_eq!((old.eval_clones, new.eval_clones), (5, 3), "two designs shared by 3 and 2 links: {old:?} {new:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design shared by three links that can no longer be read, beside one that changed: the three
/// keep their bodies and are named in `failed` with the same error, in the same order, on both
/// paths; the one that changed comes in.
#[test]
fn a_shared_source_that_fails_fails_every_link_alike() {
    let dir = scratch("shared-failure");
    let (plate_file, block_file) = (dir.join("plate.solidcraft"), dir.join("block.solidcraft"));
    save_box(&plate_file, 30.0);
    save_box(&block_file, 10.0);
    let assemble = || {
        let mut s = Session::default();
        for (i, file) in [&plate_file, &block_file, &plate_file, &plate_file].into_iter().enumerate() {
            run(&mut s, "component.insert_design", json!({"path": file, "name": format!("Link{i}"), "translate": [50 * i, 0, 0]}));
        }
        s
    };
    let (mut old_session, mut new_session) = (assemble(), assemble());
    std::fs::write(&plate_file, b"not a design").unwrap();
    save_box(&block_file, 12.0);
    let (old_reply, old_doc, old_joints, ..) = update_result(&mut old_session, true);
    let (new_reply, new_doc, new_joints, ..) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&old_reply, "failed").as_array().map(Vec::len), Some(3), "{old_reply}");
    assert_eq!(reply_field(&old_reply, "updated"), json!(["Link1"]), "{old_reply}");
    assert_eq!(old_reply, new_reply);
    assert_eq!(old_doc, new_doc);
    assert_eq!(old_joints, new_joints);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bench B of #27260, in the dev profile (the counts are the same in any profile):
/// `cargo test -p solidcraft-engine --lib bench_update_links_of_many_links -- --ignored --nocapture`
/// Update Links of `L` links over five plate files that all changed, the first ten of them pinned,
/// on the old paths and the new ones. The counts are what it measures; the times are only
/// indicative.
#[test]
#[ignore = "bench: prints the counts before and after"]
fn bench_update_links_of_many_links() {
    for links in [10usize, 50, 200] {
        let dir = scratch(&format!("bench-{links}"));
        let files: Vec<PathBuf> = (0..5).map(|i| dir.join(format!("plate{i}.solidcraft"))).collect();
        let mut parts: Vec<Session> = files.iter().map(|f| plate(f)).collect();
        let assemble = || {
            let mut s = Session::default();
            for i in 0..links {
                let path = &files[i % files.len()];
                if i < 10 {
                    pin_plate(&mut s, path, i, 5.0);
                } else {
                    let dx = 200.0 * i as f64;
                    run(&mut s, "component.insert_design", json!({"path": path, "name": format!("Plate{i}"), "translate": [dx, 0, 0]}));
                }
            }
            s
        };
        let (mut old_session, mut new_session) = (assemble(), assemble());
        for (part, file) in parts.iter_mut().zip(&files) {
            hole(part, -10.0, "Hole2");
            run(part, "file.save", json!({"path": file}));
        }
        let time = |s: &mut Session, old: bool| {
            take();
            crate::tests::doc_copies::take();
            let start = std::time::Instant::now();
            let reply = with_paths(old, || run(s, "component.update_links", json!({})));
            (reply, start.elapsed().as_secs_f64() * 1e3, take(), crate::tests::doc_copies::take())
        };
        let (old_reply, old_ms, old, old_copies) = time(&mut old_session, true);
        let (new_reply, new_ms, new, new_copies) = time(&mut new_session, false);
        assert_eq!(old_reply, new_reply);
        assert_eq!(old_session.doc.to_json(), new_session.doc.to_json());
        println!(
            "B update_links L={links:<3} evaluated-link copies {}->{}  occurrence scans {}->{}  design copies by doc_mut {old_copies}->{new_copies}  time {old_ms:.1} ms -> {new_ms:.1} ms",
            old.eval_clones, new.eval_clones, old.occurrence_scans, new.occurrence_scans
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

fn measure(s: &mut Session) -> (f64, f64) {
    let m = run(s, "inspect.measure", json!({}));
    (m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["area_mm2"].as_f64().unwrap())
}

fn build_synthetic_multi_feature_assembly(extra_pockets: usize) -> Session {
    let mut source = Session::default();
    run(&mut source, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut source, "solid.box", json!({"length": 80, "width": 40, "height": 16, "body_name": "BasePlate"}));
    run(&mut source, "solid.fillet", json!({"edges": [[40, 0, 16]], "radius": 2, "body": "BasePlate"}));
    run(&mut source, "solid.fillet", json!({"edges": [[40, 40, 16]], "radius": 2, "body": "BasePlate"}));
    run(&mut source, "solid.box", json!({"corner": [12, 10, 16], "length": 16, "width": 20, "height": 8, "body_name": "Boss"}));
    run(&mut source, "solid.combine", json!({"target": "BasePlate", "tools": ["Boss"], "operation": "join"}));
    run(&mut source, "solid.fillet", json!({"edges": [[20, 10, 24]], "radius": 1.5, "body": "BasePlate"}));
    run(&mut source, "solid.fillet", json!({"edges": [[20, 30, 24]], "radius": 1.5, "body": "BasePlate"}));
    for k in 0..extra_pockets {
        let x = 36.0 + (k as f64) * 10.0;
        let name = format!("PocketTool{k}");
        run(&mut source, "solid.box", json!({"corner": [x, 12, 10], "length": 6, "width": 16, "height": 10, "body_name": name}));
        run(&mut source, "solid.combine", json!({"target": "BasePlate", "tools": [name], "operation": "cut"}));
        run(&mut source, "solid.fillet", json!({"edges": [[x + 3.0, 12.0, 16.0]], "radius": 0.6, "body": "BasePlate"}));
    }

    run(&mut source, "component.create", json!({"name": "Cap", "grounded": false}));
    run(&mut source, "solid.box", json!({"corner": [0, 0, 30], "length": 36, "width": 24, "height": 12, "body_name": "CapBlock"}));
    run(&mut source, "solid.box", json!({"corner": [8, 6, 36], "length": 20, "width": 12, "height": 10, "body_name": "CapCut"}));
    run(&mut source, "solid.combine", json!({"target": "CapBlock", "tools": ["CapCut"], "operation": "cut"}));
    run(&mut source, "solid.fillet", json!({"edges": [[18, 0, 42]], "radius": 1.5, "body": "CapBlock"}));
    run(&mut source, "solid.fillet", json!({"edges": [[18, 24, 42]], "radius": 1.5, "body": "CapBlock"}));

    run(&mut source, "material.assign", json!({"bodies": ["BasePlate"], "material": "Copper"}));
    run(&mut source, "material.assign", json!({"bodies": ["CapBlock"], "material": "Brass"}));
    source
}

fn thinned_sc_bytes(source: &Session) -> Vec<u8> {
    let saved = source.model.saved(&source.doc).expect("saved model");
    let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
    let (thinned, _, _) = saved.thinned_without(&pieces, 0, &[]).expect("thin intermediate states");
    assert_eq!(thinned.records["states"].as_array().unwrap().len(), 1, "only the final state is kept");
    solidcraft_io::write_design_container_with_cache(&source.doc, solidcraft_io::DesignCompression::Fast, None, Some(&thinned))
        .expect("write thinned .sc")
}

#[test]
fn thinned_cache_linked_design_load_matches_full_and_skips_reevaluation() {
    let dir = std::env::temp_dir().join(format!("solidcraft-thinned-link-adopt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let source = build_synthetic_multi_feature_assembly(1);
    let thinned_bytes = thinned_sc_bytes(&source);
    let uncached_bytes = solidcraft_io::write_design_container(&source.doc).expect("write uncached .sc");

    let thinned_path = dir.join("thinned_part.sc");
    let uncached_path = dir.join("uncached_part.sc");
    std::fs::write(&thinned_path, &thinned_bytes).unwrap();
    std::fs::write(&uncached_path, &uncached_bytes).unwrap();

    let shown = thinned_path.display().to_string();
    let validation = solidcraft_kernel::Validation::default();
    let (parsed_doc, parsed_saved) = solidcraft_io::read_design_with_model(&thinned_bytes).expect("read thinned .sc");
    let parsed_saved = parsed_saved.expect("thinned cache must be Current");

    let (full_part, full_repairs) = Session::opened_at_validating_with_repairs(parsed_doc.clone(), Some(&parsed_saved), Some(&shown), validation);
    assert!(full_part.model.last_recomputed > 0, "full adopt re-evaluates thinned intermediate states");

    let (fast_part, fast_repairs) = Session::opened_at_validating_with_repairs_final_only(parsed_doc, Some(&parsed_saved), Some(&shown), validation);
    assert_eq!(fast_part.model.last_recomputed, 0, "final-only adopt must execute 0 feature re-evaluations");
    assert!(fast_part.design_token_is_current(), "final-only adopt must arm the design revision token");
    assert_eq!(fast_repairs, full_repairs);

    let ((full_name, full_feat, full_faces, full_meta, full_props, full_meshes, _), full_tree) =
        super::session_bodies(&full_part, &shown, true, false).expect("full session_bodies");
    let ((fast_name, fast_feat, fast_faces, fast_meta, fast_props, fast_meshes, _), fast_tree) =
        super::session_bodies(&fast_part, &shown, true, false).expect("fast session_bodies");

    assert_eq!(fast_name, full_name);
    assert_eq!(fast_feat.body_names, full_feat.body_names);
    assert_eq!(fast_feat.kind, full_feat.kind, "imported B-rep records must be bit-for-bit identical");
    assert_eq!(fast_faces, full_faces);
    assert_eq!(fast_meta, full_meta);
    assert_eq!(fast_meshes.len(), full_meshes.len());
    assert_eq!(fast_tree, full_tree);
    assert_eq!(fast_props.len(), full_props.len());
    for (a, b) in fast_props.iter().zip(&full_props) {
        assert_eq!(a.material, b.material);
        assert_eq!(a.definition, b.definition);
        assert_eq!(a.appearance, b.appearance);
        assert_eq!(a.faces, b.faces);
        assert_eq!(a.threads.len(), b.threads.len());
        assert_eq!(a.hidden, b.hidden);
        assert_eq!(a.folder, b.folder);
    }

    // End-to-end `component.insert_design` and `component.update_links` produce identical
    // geometry, materials, names, and source tree whether loaded from thinned cache or uncached.
    let mut top_fast = Session::default();
    let ins_fast = run(&mut top_fast, "component.insert_design", json!({"path": &thinned_path, "name": "AssemblyPart", "structure": true}));
    let mut top_ref = Session::default();
    let ins_ref = run(&mut top_ref, "component.insert_design", json!({"path": &uncached_path, "name": "AssemblyPart", "structure": true}));

    assert_eq!(ins_fast["bodies"], ins_ref["bodies"]);
    assert_eq!(ins_fast["subcomponents"], ins_ref["subcomponents"]);
    let (vol_fast, area_fast) = measure(&mut top_fast);
    let (vol_ref, area_ref) = measure(&mut top_ref);
    assert!((vol_fast - vol_ref).abs() < 1e-6, "volume mismatch: {vol_fast} vs {vol_ref}");
    assert!((area_fast - area_ref).abs() < 1e-6, "area mismatch: {area_fast} vs {area_ref}");
    assert_eq!(top_fast.doc.materials, top_ref.doc.materials);

    // Touching the thinned `.sc` with a second edition and running `component.update_links`
    // adopts the new thinned final state cleanly as well.
    let source_v2 = build_synthetic_multi_feature_assembly(2);
    std::fs::write(&thinned_path, thinned_sc_bytes(&source_v2)).unwrap();
    let updated = run(&mut top_fast, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    let mut top_ref_v2 = Session::default();
    let uncached_v2_path = dir.join("uncached_part_v2.sc");
    std::fs::write(&uncached_v2_path, solidcraft_io::write_design_container(&source_v2.doc).unwrap()).unwrap();
    run(&mut top_ref_v2, "component.insert_design", json!({"path": &uncached_v2_path, "name": "AssemblyPart", "structure": true}));
    let (vol_fast_v2, area_fast_v2) = measure(&mut top_fast);
    let (vol_ref_v2, area_ref_v2) = measure(&mut top_ref_v2);
    assert!((vol_fast_v2 - vol_ref_v2).abs() < 1e-6, "v2 volume mismatch: {vol_fast_v2} vs {vol_ref_v2}");
    assert!((area_fast_v2 - area_ref_v2).abs() < 1e-6, "v2 area mismatch: {area_fast_v2} vs {area_ref_v2}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn thinned_cache_final_only_restores_configuration_body_names() {
    use solidcraft_doc::config::{Column, ConfigRow};

    let mut source = build_synthetic_multi_feature_assembly(1);
    run(&mut source, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Nut"}));
    let alt1 = source.doc.features.last().unwrap().id;
    run(&mut source, "solid.box", json!({"corner": [120, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "BodyTemp"}));
    let alt2 = source.doc.features.last().unwrap().id;

    {
        let doc = source.doc_mut();
        if let Some(f1) = doc.feature_mut(alt1) {
            f1.suppressed = true;
            f1.body_names = vec!["Nut".to_string()];
        }
        if let Some(f2) = doc.feature_mut(alt2) {
            f2.body_names = vec!["BodyTemp".to_string()];
            f2.requested_body_names = vec!["Nut".to_string()];
        }
        doc.configs.columns = vec![Column::Suppress(alt1), Column::Suppress(alt2)];
        doc.configs.rows = vec![
            std::sync::Arc::new(ConfigRow { id: 9001, name: "Alt1".to_string(), cells: vec!["false".to_string(), "true".to_string()] }),
            std::sync::Arc::new(ConfigRow { id: 9002, name: "Alt2".to_string(), cells: vec!["true".to_string(), "false".to_string()] }),
        ];
    }
    source.refresh();

    let thinned_bytes = thinned_sc_bytes(&source);
    let (parsed_doc, parsed_saved) = solidcraft_io::read_design_with_model(&thinned_bytes).expect("read thinned .sc");
    let parsed_saved = parsed_saved.expect("thinned cache must be Current");
    assert!(Session::doc_needs_configuration_body_name_restoration(&parsed_doc));

    let shown = "config_restore_thinned.sc";
    let validation = solidcraft_kernel::Validation::default();
    let (full_part, full_repairs) = Session::opened_at_validating_with_repairs(parsed_doc.clone(), Some(&parsed_saved), Some(shown), validation);
    let (fast_part, fast_repairs) = Session::opened_at_validating_with_repairs_final_only(parsed_doc, Some(&parsed_saved), Some(shown), validation);

    assert_eq!(fast_repairs, full_repairs);
    assert!(!fast_part.model.has_unkept());
    assert_eq!(full_part.doc.feature(alt2).unwrap().body_names, vec!["Nut".to_string()]);
    assert_eq!(fast_part.doc.feature(alt2).unwrap().body_names, vec!["Nut".to_string()]);
    let ((_, full_feat, full_faces, ..), full_tree) = super::session_bodies(&full_part, shown, true, false).expect("full");
    let ((_, fast_feat, fast_faces, ..), fast_tree) = super::session_bodies(&fast_part, shown, true, false).expect("fast");
    assert_eq!(fast_feat.body_names, full_feat.body_names);
    assert_eq!(fast_feat.kind, full_feat.kind);
    assert_eq!(fast_faces, full_faces);
    assert_eq!(fast_tree, full_tree);
}

#[test]
fn thinned_cache_final_only_pins_dropped_link_names_like_full_path() {
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut source, "sketch.create", json!({"plane": "XY"}));
    let sk_id = source.doc.features.last().unwrap().id;
    run(&mut source, "sketch.project", json!({"refs": [{"edge": [10, 0, 0], "body": "Body1"}]}));
    run(&mut source, "sketch.finish", json!({}));
    run(&mut source, "solid.box", json!({"corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body"}));

    {
        let sk = source.doc_mut().sketch_mut(sk_id).expect("sketch");
        assert!(!sk.links.is_empty(), "projected edge creates sketch link");
        for l in &mut sk.links {
            l.vertex_name = None;
            l.edge_name = None;
            l.name_dropped = true;
        }
    }
    source.refresh();

    let thinned_bytes = thinned_sc_bytes(&source);
    let (parsed_doc, parsed_saved) = solidcraft_io::read_design_with_model(&thinned_bytes).expect("read thinned .sc");
    let parsed_saved = parsed_saved.expect("thinned cache must be Current");
    assert!(Session::doc_has_dropped_link_names(&parsed_doc));

    let shown = "dropped_link_thinned.sc";
    let validation = solidcraft_kernel::Validation::default();
    let (full_part, full_repairs) = Session::opened_at_validating_with_repairs(parsed_doc.clone(), Some(&parsed_saved), Some(shown), validation);
    let (fast_part, fast_repairs) = Session::opened_at_validating_with_repairs_final_only(parsed_doc, Some(&parsed_saved), Some(shown), validation);

    assert_eq!(fast_repairs, full_repairs);
    assert!(!fast_part.model.has_unkept());
    assert!(fast_part.design_token_is_current());
    let full_links = &full_part.doc.sketch(sk_id).unwrap().links;
    let fast_links = &fast_part.doc.sketch(sk_id).unwrap().links;
    assert_eq!(fast_links, full_links);
    assert!(fast_links.iter().all(|l| !l.name_dropped && (l.vertex_name.is_some() || l.edge_name.is_some())));
}

#[test]
fn thinned_cache_final_only_pins_legacy_unpinned_body_names_like_full_path() {
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut source, "solid.box", json!({"corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body"}));
    {
        let doc = source.doc_mut();
        doc.reserved_body_names.clear();
        for f in &mut doc.features {
            f.body_names.clear();
        }
    }
    source.refresh();

    let thinned_bytes = thinned_sc_bytes(&source);
    let (parsed_doc, parsed_saved) = solidcraft_io::read_design_with_model(&thinned_bytes).expect("read thinned .sc");
    let parsed_saved = parsed_saved.expect("thinned cache must be Current");
    assert!(Session::doc_needs_body_name_pinning(&parsed_doc));

    let shown = "legacy_unpinned_thinned.sc";
    let validation = solidcraft_kernel::Validation::default();
    let (full_part, full_repairs) = Session::opened_at_validating_with_repairs(parsed_doc.clone(), Some(&parsed_saved), Some(shown), validation);
    let (fast_part, fast_repairs) = Session::opened_at_validating_with_repairs_final_only(parsed_doc, Some(&parsed_saved), Some(shown), validation);

    assert_eq!(fast_repairs, full_repairs);
    assert!(!fast_part.model.has_unkept());
    assert!(fast_part.design_token_is_current());
    assert_eq!(fast_part.doc.reserved_body_names, full_part.doc.reserved_body_names);
    let full_names: Vec<_> = full_part.doc.features.iter().map(|f| f.body_names.clone()).collect();
    let fast_names: Vec<_> = fast_part.doc.features.iter().map(|f| f.body_names.clone()).collect();
    assert_eq!(fast_names, full_names);
}

#[test]
#[ignore]
fn bench_thinned_cache_linked_load_ab() {
    let source = build_synthetic_multi_feature_assembly(4);
    let thinned_bytes = thinned_sc_bytes(&source);
    let (doc, saved) = solidcraft_io::read_design_with_model(&thinned_bytes).expect("read thinned .sc");
    let saved = saved.expect("thinned cache must be Current");
    let validation = solidcraft_kernel::Validation::default();
    let shown = "synthetic_thinned_part.sc";

    // Warmup + correctness check
    let (warm_a, _) = Session::opened_at_validating_with_repairs(doc.clone(), Some(&saved), Some(shown), validation);
    let (warm_b, _) = Session::opened_at_validating_with_repairs_final_only(doc.clone(), Some(&saved), Some(shown), validation);
    assert!(warm_a.model.last_recomputed > 0);
    assert_eq!(warm_b.model.last_recomputed, 0);
    let ((_, feat_a, faces_a, _, _, _, _), tree_a) = super::session_bodies(&warm_a, shown, true, false).expect("warm A");
    let ((_, feat_b, faces_b, _, _, _, _), tree_b) = super::session_bodies(&warm_b, shown, true, false).expect("warm B");
    assert_eq!(feat_a.kind, feat_b.kind);
    assert_eq!(faces_a, faces_b);
    assert_eq!(tree_a, tree_b);

    let iters = 10usize;
    let mut elapsed_a = std::time::Duration::ZERO;
    let mut elapsed_b = std::time::Duration::ZERO;
    let mut recomputed_a = 0usize;
    let mut recomputed_b = 0usize;
    let mut samples = Vec::with_capacity(iters);

    let run_a = |recomputed: &mut usize| -> std::time::Duration {
        let t = std::time::Instant::now();
        let (part, _) = Session::opened_at_validating_with_repairs(doc.clone(), Some(&saved), Some(shown), validation);
        *recomputed += part.model.last_recomputed;
        let _ = std::hint::black_box(super::session_bodies(&part, shown, true, false).expect("A"));
        t.elapsed()
    };
    let run_b = |recomputed: &mut usize| -> std::time::Duration {
        let t = std::time::Instant::now();
        let (part, _) = Session::opened_at_validating_with_repairs_final_only(doc.clone(), Some(&saved), Some(shown), validation);
        *recomputed += part.model.last_recomputed;
        let _ = std::hint::black_box(super::session_bodies(&part, shown, true, false).expect("B"));
        t.elapsed()
    };

    for i in 0..iters {
        let (order, a_dt, b_dt) = if i % 2 == 0 {
            let a_dt = run_a(&mut recomputed_a);
            let b_dt = run_b(&mut recomputed_b);
            ("AB", a_dt, b_dt)
        } else {
            let b_dt = run_b(&mut recomputed_b);
            let a_dt = run_a(&mut recomputed_a);
            ("BA", a_dt, b_dt)
        };
        elapsed_a += a_dt;
        elapsed_b += b_dt;
        samples.push((i, order, a_dt.as_secs_f64() * 1000.0, b_dt.as_secs_f64() * 1000.0));
    }

    let ms_a = elapsed_a.as_secs_f64() * 1000.0 / (iters as f64);
    let ms_b = elapsed_b.as_secs_f64() * 1000.0 / (iters as f64);
    let speedup = ms_a / ms_b.max(1e-9);
    for (i, order, a_ms, b_ms) in &samples {
        eprintln!("  sample {i} ({order}): A={a_ms:.2} ms, B={b_ms:.2} ms");
    }
    eprintln!(
        "bench_thinned_cache_linked_load_ab (features={}, iters={}): A_full_adopt={:.2} ms/iter (recomputed={}) vs B_final_only={:.2} ms/iter (recomputed={}) -> {:.2}x speedup",
        doc.features.len(),
        iters,
        ms_a,
        recomputed_a / iters,
        ms_b,
        recomputed_b / iters,
        speedup,
    );
    assert_eq!(recomputed_b, 0);
    assert!(recomputed_a > 0);
}

/// #28206: a save forgets only the cached linked-file digests it could have made wrong (the files
/// it wrote, under any name they have), where it used to forget them all. The old forget is kept
/// here as the reference: after either one, every lookup gives the digests of the bytes on disk.
mod digests_keep {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, UNIX_EPOCH};

    use serde_json::Value;
    use solidcraft_derive::json;

    use super::super::{
        DIGESTS_SIZE, DigestCache, DigestEntry, FILE_DIGEST_TEST_LOCK, FILE_HASH_COMPUTED, FileDigests, LruCache, absolute, clear_file_digests,
        digests_cache, file_digests, forget_written_digests,
    };
    use super::{run, save_box};
    use crate::Session;

    /// The forget a save did before #28206, as it was: a new generation, and every entry goes.
    fn old_forget(cache: &mut DigestCache) {
        cache.generation = cache.generation.wrapping_add(1);
        cache.entries.clear();
    }

    fn new_cache() -> DigestCache {
        DigestCache { generation: 0, entries: LruCache::new(DIGESTS_SIZE) }
    }

    fn hashed() -> usize {
        FILE_HASH_COMPUTED.with(std::cell::Cell::get)
    }

    fn reset_hashed() {
        FILE_HASH_COMPUTED.with(|n| n.set(0));
    }

    /// A small xorshift: the same inputs on every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    /// A file on the model's disk: what it holds, when it was last written (in ticks of the file
    /// system's clock, so two writes can share one) and its length.
    #[derive(Clone, Copy)]
    struct Disk {
        content: u64,
        tick: u64,
        len: u64,
    }

    /// Names of files on the model's disk. A name is a file of its own, a hard link (another name of
    /// the same file: the same index in `names`) or a symbolic link to another name (`follows`).
    struct World {
        files: Vec<Disk>,
        names: Vec<usize>,
        follows: Vec<Option<usize>>,
    }

    impl World {
        /// The name a symbolic link at `name` leads to, else `name`.
        fn target(&self, name: usize) -> usize {
            self.follows[name].unwrap_or(name)
        }

        fn file(&self, name: usize) -> Disk {
            self.files[self.names[self.target(name)]]
        }

        fn add(&mut self, disk: Disk) -> usize {
            self.files.push(disk);
            self.files.len() - 1
        }
    }

    fn path_of(name: usize) -> PathBuf {
        absolute(Path::new(&format!("model-28206/name-{name}.sc")))
    }

    fn stamp(disk: Disk) -> (std::time::SystemTime, u64) {
        (UNIX_EPOCH + Duration::from_millis(disk.tick), disk.len)
    }

    fn digests(content: u64, any: bool) -> FileDigests {
        if any {
            FileDigests { content: None, whole: Some(format!("{content:016x}")) }
        } else {
            FileDigests { content: Some(format!("content-v1:{content:016x}")), whole: None }
        }
    }

    fn entry(disk: Disk, any: bool) -> DigestEntry {
        DigestEntry { stamp: stamp(disk), bytes_hash: disk.content, digests: digests(disk.content, any), link_paths: None }
    }

    /// What a lookup of `name` gives, as [`super::super::lookup_cached_sha256`] decides: the entry
    /// while the file has the time and length it was stored with, else the file read again
    /// (`reads`).
    fn look(cache: &mut DigestCache, world: &World, name: usize, any: bool, reads: &mut usize) -> FileDigests {
        let now = world.file(name);
        if let Some(entry) = cache.entries.get(&(path_of(name), any))
            && entry.stamp == stamp(now)
        {
            return entry.digests.clone();
        }
        *reads += 1;
        digests(now.content, any)
    }

    fn fresh(next: &mut u64) -> u64 {
        *next += 1;
        *next
    }

    /// `count` names over few files, with hard and symbolic links, few lengths and few ticks, so a
    /// rewrite often keeps the time and length the file had.
    fn world(rng: &mut Rng, count: usize, next: &mut u64) -> World {
        let mut w = World { files: Vec::new(), names: Vec::new(), follows: Vec::new() };
        for name in 0..count {
            let pick = rng.below(4);
            let other = if name > 0 { w.target(rng.below(name as u64) as usize) } else { 0 };
            if name > 0 && pick == 0 {
                let file = w.names[other];
                w.names.push(file);
                w.follows.push(None);
            } else if name > 0 && pick == 1 {
                let file = w.names[other];
                w.names.push(file);
                w.follows.push(Some(other));
            } else {
                let file = w.add(Disk { content: fresh(next), tick: rng.below(3), len: 1 + rng.below(4) });
                w.names.push(file);
                w.follows.push(None);
            }
        }
        w
    }

    /// Write new bytes through `name`: in place (every name of the file sees them, as on the document
    /// portal), or as a new file that the name, or where its link leads, then names (an atomic save).
    /// The time and the length stay as they were half of the time. Returns the file replaced.
    fn write(w: &mut World, rng: &mut Rng, name: usize, in_place: bool, next: &mut u64) -> usize {
        let target = w.target(name);
        let old = w.names[target];
        let was = w.files[old];
        let disk = Disk { content: fresh(next), tick: was.tick + rng.below(2), len: if rng.below(2) == 0 { was.len } else { 1 + rng.below(4) } };
        if in_place {
            w.files[old] = disk;
        } else {
            let file = w.add(disk);
            w.names[target] = file;
        }
        old
    }

    /// One save as `write_bytes` makes it: the drawings kept in files of their own, then the design,
    /// atomically with its `.bak` (the old file under that name, or a copy of it), or everything in
    /// place on the document portal. The files written are told apart, as a real save's are; the
    /// `.bak` may be the name of a symbolic link a drawing is written through. Returns what
    /// [`crate::cmd::file::files_to_write`] lists (each name and, before the save, where it leads) and
    /// [`crate::cmd::file::measure_written`] measures afterwards.
    fn save(w: &mut World, rng: &mut Rng, next: &mut u64) -> Vec<(PathBuf, u64)> {
        let count = w.names.len();
        let mut order: Vec<usize> = (0..count).collect();
        for i in (1..count).rev() {
            order.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let want = 1 + rng.below(3) as usize;
        let mut targets: Vec<usize> = Vec::new();
        let mut chosen: Vec<usize> = Vec::new();
        for &name in &order {
            if chosen.len() == want {
                break;
            }
            if !targets.contains(&w.target(name)) {
                targets.push(w.target(name));
                chosen.push(name);
            }
        }
        let Some((&design, drawings)) = chosen.split_last() else { return Vec::new() };
        let Some(&backup) = order.iter().find(|&&name| !targets.contains(&name) && name != design) else { return Vec::new() };
        let mut written: Vec<usize> = Vec::new();
        for &name in &chosen {
            written.extend([name, w.target(name)]);
        }
        written.push(backup);
        let portal = rng.below(4) == 0;
        for &drawing in drawings {
            write(w, rng, drawing, portal, next);
        }
        let old = write(w, rng, design, portal, next);
        if !portal {
            // The `.bak` replaces whatever had that name, a symbolic link included.
            let file = if rng.below(2) == 0 {
                old
            } else {
                let was = w.files[old];
                w.add(Disk { tick: was.tick + rng.below(2), ..was })
            };
            w.follows[backup] = None;
            w.names[backup] = file;
        }
        written.into_iter().map(|name| (path_of(name), w.file(name).len)).collect()
    }

    /// Random designs, links and saves (fixed seed): after the new forget every lookup gives what it
    /// gives after the old one, which reads every file again.
    #[test]
    fn every_lookup_after_a_save_gives_what_forgetting_everything_gives() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut next = 0;
        let (mut old_reads, mut new_reads, mut paths_only_wrong) = (0, 0, 0);
        for _ in 0..3000 {
            let count = 2 + rng.below(15) as usize;
            let mut w = world(&mut rng, count, &mut next);
            let mut stored: Vec<((PathBuf, bool), DigestEntry)> = Vec::new();
            for name in 0..count {
                for any in [false, true] {
                    if rng.below(3) != 0 {
                        stored.push(((path_of(name), any), entry(w.file(name), any)));
                    }
                }
            }
            let filled = |generation: u64| {
                let mut cache = new_cache();
                cache.generation = generation;
                for (key, entry) in &stored {
                    cache.entries.insert(key.clone(), entry.clone());
                }
                cache
            };
            let generation = rng.below(4).wrapping_sub(2);
            let (mut old, mut new, mut paths_only) = (filled(generation), filled(generation), filled(generation));
            let written = save(&mut w, &mut rng, &mut next);
            old_forget(&mut old);
            new.forget_written(&written);
            // A forget by path alone misses the other names of a file written.
            let paths: Vec<PathBuf> = written.iter().map(|(path, _)| path.clone()).collect();
            paths_only.entries.retain(|(file, _), _| !paths.contains(file));
            assert_eq!(new.generation, old.generation, "an overlapping read still publishes nothing");
            for name in 0..count {
                for any in [false, true] {
                    let before = look(&mut old, &w, name, any, &mut old_reads);
                    assert_eq!(look(&mut new, &w, name, any, &mut new_reads), before, "name {name} any {any} written {written:?}");
                    if look(&mut paths_only, &w, name, any, &mut 0) != before {
                        paths_only_wrong += 1;
                    }
                }
            }
        }
        assert!(paths_only_wrong > 0, "the inputs reach a written file under another name with the same time and length");
        assert!(new_reads < old_reads, "files no save wrote are not read again: {new_reads} of {old_reads}");
    }

    /// The cases the forget is for, one at a time, and the files it leaves alone.
    #[test]
    fn a_written_file_goes_under_every_name_and_other_files_stay() {
        let at = |tick: u64, len: u64| (UNIX_EPOCH + Duration::from_millis(tick), len);
        let written = absolute(Path::new("edge-28206/design.sc"));
        let names =
            ["design.sc", "hard-link.sc", "same-length.sc", "other-length.sc", "other-time.sc"].map(|n| absolute(&Path::new("edge-28206").join(n)));
        let stamps = [at(5, 40), at(5, 40), at(1, 40), at(5, 41), at(9, 7)];
        let mut cache = new_cache();
        for (name, stamp) in names.iter().zip(stamps) {
            for any in [false, true] {
                let digests = FileDigests { content: None, whole: Some(name.to_string_lossy().into_owned()) };
                cache.entries.insert((name.clone(), any), DigestEntry { stamp, bytes_hash: 0, digests, link_paths: None });
            }
        }
        // The design written again with the time and length it had: its entry, the one of its hard
        // link, and (to be safe) the one of another file of that length go.
        cache.forget_written(&[(written.clone(), 40)]);
        let kept: Vec<&PathBuf> = names.iter().filter(|name| cache.entries.peek(&(name.to_path_buf(), false)).is_some()).collect();
        assert_eq!(kept, [&names[3], &names[4]]);
        assert_eq!(cache.entries.len(), 4, "both kinds of entry (`any`) alike");
        assert_eq!(cache.generation, 1);
        // An entry under the written path goes whatever its length.
        cache.forget_written(&[(names[3].clone(), 1)]);
        assert!(cache.entries.peek(&(names[3].clone(), true)).is_none());
        assert!(cache.entries.peek(&(names[4].clone(), true)).is_some());
        // Nothing written: every entry stays, and the generation still moves on, past the last one.
        cache.generation = u64::MAX;
        cache.forget_written(&[]);
        assert_eq!((cache.generation, cache.entries.len()), (0, 2));
        let mut old = new_cache();
        old.generation = u64::MAX;
        old_forget(&mut old);
        assert_eq!(old.generation, 0);
    }

    fn order<V>(cache: &LruCache<u32, V>) -> Vec<u32> {
        let mut out = Vec::new();
        let mut at = cache.head;
        while let Some(idx) = at {
            let node = cache.nodes[idx].as_ref().unwrap();
            out.push(node.key);
            at = node.next;
        }
        out
    }

    /// What `retain` keeps stays in its use order, and the slots it frees are used again.
    #[test]
    fn retain_keeps_the_use_order_and_frees_the_slots() {
        let mut cache = LruCache::new(5);
        for key in 1..=5u32 {
            cache.insert(key, key * 10);
        }
        cache.get(&2);
        assert_eq!(order(&cache), [2, 5, 4, 3, 1]);
        cache.retain(|key, value| key.is_multiple_of(2) && *value == key * 10);
        assert_eq!(order(&cache), [2, 4]);
        assert_eq!((cache.len(), cache.tail), (2, cache.map.get(&4).copied()));
        for key in 6..=9u32 {
            cache.insert(key, key * 10);
        }
        // Room for three more, then the oldest kept one goes first.
        assert_eq!(order(&cache), [9, 8, 7, 6, 2]);
        assert_eq!(cache.nodes.len(), 5, "freed slots are used again");
        cache.retain(|_, _| false);
        assert_eq!((cache.len(), cache.head, cache.tail), (0, None, None));
        cache.insert(1, 1);
        assert_eq!(order(&cache), [1]);
        let mut empty: LruCache<u32, u32> = LruCache::new(0);
        empty.retain(|_, _| true);
        assert_eq!(empty.len(), 0);
    }

    /// On disk: a file written in place with the time and length it had (the document portal, or a
    /// quick save) is read again under its own name and its hard link's, while a file of another
    /// length is not read at all. The old forget read all four again, to the same digests.
    #[test]
    fn a_rewrite_keeping_time_and_length_is_read_again_and_other_files_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        let (x, link, other, same) = (file("x.step"), file("link.step"), file("other.step"), file("same.step"));
        std::fs::write(&x, b"first-x!").unwrap();
        std::fs::hard_link(&x, &link).unwrap();
        std::fs::write(&other, b"another length").unwrap();
        std::fs::write(&same, b"8 bytes!").unwrap();
        let all = [&x, &link, &other, &same];
        let stamp_of = |path: &Path| solidcraft_io::vfs::stamp(&path.to_string_lossy()).unwrap();

        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();
        reset_hashed();
        for path in all {
            assert!(file_digests(path, None, true, false).is_some());
        }
        assert_eq!(hashed(), 4);

        let before = stamp_of(&x);
        std::fs::write(&x, b"second-x").unwrap();
        std::fs::File::options().write(true).open(&x).unwrap().set_modified(before.0).unwrap();
        assert_eq!((stamp_of(&x), stamp_of(&link)), (before, before), "the rewrite keeps the time and the length");
        let now = FileDigests::of(b"second-x", true);
        // The time-and-length check alone still takes the old digest: what forgetting is for.
        assert_ne!(file_digests(&x, None, true, false), Some(now.clone()));

        forget_written_digests(Some(&[(x.clone(), 8)][..]));
        reset_hashed();
        let new: Vec<Option<FileDigests>> = all.iter().map(|path| file_digests(path, None, true, false)).collect();
        assert_eq!(hashed(), 3, "the file, its hard link and the file of its length are read again; the other is not");
        assert_eq!(new[0], Some(now.clone()));
        assert_eq!(new[1], Some(now));

        old_forget(&mut digests_cache().lock().unwrap());
        reset_hashed();
        let old: Vec<Option<FileDigests>> = all.iter().map(|path| file_digests(path, None, true, false)).collect();
        assert_eq!(hashed(), 4);
        assert_eq!(new, old);
        drop(_digest_guard);
    }

    /// An unmeasured save (a written file that couldn't be measured) forgets every entry, as before.
    #[test]
    fn a_save_that_could_not_be_measured_forgets_everything() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept.step");
        std::fs::write(&path, b"kept").unwrap();
        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(file_digests(&path, None, true, false).is_some());
        let generation = digests_cache().lock().unwrap().generation;
        forget_written_digests(None);
        let cache = digests_cache().lock().unwrap();
        assert_eq!(cache.generation, generation.wrapping_add(1));
        // Other tests may store entries of their own meanwhile; this one is gone.
        assert!(cache.entries.peek(&(absolute(&path), true)).is_none());
    }

    /// An assembly of `parts` linked parts, saved twice (so its `.bak` is there), and the files the
    /// last save wrote.
    fn assembly(dir: &Path, parts: usize) -> (Session, Vec<(PathBuf, u64)>) {
        let asm = dir.join("asm.sc");
        let mut s = Session::default();
        for i in 0..parts {
            let part = dir.join(format!("part-{i}.sc"));
            save_box(&part, 5.0 + i as f64);
            run(&mut s, "component.insert_design", json!({"path": part, "name": format!("P{i}"), "translate": [30 * i, 0, 0]}));
        }
        let written = |s: &Session| crate::cmd::file::measure_written(crate::cmd::file::files_to_write(s, &asm.to_string_lossy()));
        run(&mut s, "file.save", json!({"path": asm}));
        assert!(written(&s).is_none(), "the first save has no `.bak` yet");
        run(&mut s, "file.save", json!({}));
        let written = written(&s).unwrap();
        let asm_len = std::fs::metadata(&asm).unwrap().len();
        assert!(written.contains(&(asm.clone(), asm_len)), "{written:?}");
        (s, written)
    }

    /// The links listed once the cache is cold, then after a save with the new forget and with the
    /// old one: the re-hashes of each (cold, old forget, new forget). The three listings agree.
    fn links_after_a_save(s: &mut Session, written: &[(PathBuf, u64)]) -> (usize, usize, usize) {
        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();
        reset_hashed();
        let listed = run(s, "component.links", json!({}));
        let cold = hashed();
        forget_written_digests(Some(written));
        reset_hashed();
        let kept = run(s, "component.links", json!({}));
        let after = hashed();
        old_forget(&mut digests_cache().lock().unwrap());
        reset_hashed();
        let all = run(s, "component.links", json!({}));
        let before = hashed();
        assert_eq!(kept, listed);
        assert_eq!(all, listed);
        (cold, before, after)
    }

    /// Saving an assembly reads none of its linked parts again; the old forget read every one.
    #[test]
    fn saving_an_assembly_keeps_the_digests_of_its_parts() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, written) = assembly(dir.path(), 3);
        let (cold, before, after) = links_after_a_save(&mut s, &written);
        assert!(cold >= 3, "each part is hashed once the cache is cold: {cold}");
        assert_eq!((before, after), (cold, 0), "re-hashes after the save, old forget then new");
    }

    /// Through the real save: a part saved again with a change shows as changed, the other part not.
    #[test]
    fn a_part_saved_again_shows_as_changed_and_the_other_part_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.sc"), dir.path().join("b.sc"));
        save_box(&a, 5.0);
        save_box(&b, 6.0);
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": a, "name": "A"}));
        run(&mut s, "component.insert_design", json!({"path": b, "name": "B", "translate": [40, 0, 0]}));
        let changed = |s: &mut Session| -> Vec<(String, Value)> {
            let listed = run(s, "component.links", json!({}));
            listed["links"].as_array().unwrap().iter().map(|row| (row["name"].as_str().unwrap().to_string(), row["changed"].clone())).collect()
        };
        assert_eq!(changed(&mut s), [("A".to_string(), json!(false)), ("B".to_string(), json!(false))]);
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": b}));
        run(&mut part, "solid.sphere", json!({"diameter": 4}));
        run(&mut part, "file.save", json!({}));
        assert_eq!(changed(&mut s), [("A".to_string(), json!(false)), ("B".to_string(), json!(true))]);
    }

    /// The model's lookups after a save writing a design (with its `.bak`) and a drawing, out of a
    /// full cache of 2048 linked files of their own lengths: (old forget, new forget).
    fn full_cache_reads() -> (usize, usize) {
        let mut rng = Rng(0x2820_6282_0628_2062);
        let mut next = 0;
        let mut w = World { files: Vec::new(), names: Vec::new(), follows: Vec::new() };
        for _ in 0..DIGESTS_SIZE {
            let file = w.add(Disk { content: fresh(&mut next), tick: rng.below(1 << 20), len: 1 + rng.below(1 << 20) });
            w.names.push(file);
            w.follows.push(None);
        }
        let (mut old, mut new) = (new_cache(), new_cache());
        for name in 0..DIGESTS_SIZE {
            old.entries.insert((path_of(name), false), entry(w.file(name), false));
            new.entries.insert((path_of(name), false), entry(w.file(name), false));
        }
        write(&mut w, &mut rng, 2, false, &mut next);
        let replaced = write(&mut w, &mut rng, 0, false, &mut next);
        w.names[1] = replaced;
        let written: Vec<(PathBuf, u64)> = [0, 0, 1, 2].into_iter().map(|name| (path_of(name), w.file(name).len)).collect();
        old_forget(&mut old);
        new.forget_written(&written);
        let (mut before, mut after) = (0, 0);
        for name in 0..DIGESTS_SIZE {
            let was = look(&mut old, &w, name, false, &mut before);
            assert_eq!(look(&mut new, &w, name, false, &mut after), was);
        }
        (before, after)
    }

    #[test]
    fn a_save_reads_again_only_the_files_it_wrote_out_of_a_full_cache() {
        let (before, after) = full_cache_reads();
        assert_eq!(before, DIGESTS_SIZE);
        assert!(after >= 3 && before >= 100 * after, "{before} -> {after}");
    }

    /// `cargo test -p solidcraft-engine --lib cmd::component_link::reads_tests::digests_keep::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "prints the counts; run by hand"]
    fn bench() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, written) = assembly(dir.path(), 12);
        let (_, links_before, links_after) = links_after_a_save(&mut s, &written);
        let (cache_before, cache_after) = full_cache_reads();
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for (scenario, before, after) in [
            ("component.links after saving an assembly of 12 linked parts (file re-hashes)", links_before, links_after),
            ("lookups after a save, 2048 cached files (files read again)", cache_before, cache_after),
        ] {
            println!("| {scenario} | {before} | {after} | {}x |", before / after.max(1));
        }
    }
}

#[test]
fn the_next_command_pins_dropped_link_names_and_leaves_other_sketches_alone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let plain = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let linked = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [10, 0, 0], "body": "Body1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let named = s.doc.sketch(linked).unwrap().links.clone();
    assert!(!named.is_empty() && named.iter().all(|l| l.vertex_name.is_some() || l.edge_name.is_some()));
    for l in &mut s.doc_mut().sketch_mut(linked).expect("sketch").links {
        l.vertex_name = None;
        l.edge_name = None;
        l.name_dropped = true;
    }
    s.refresh();
    assert!(s.has_dropped_link_names());
    let plain_before = s.doc.sketch(plain).unwrap().clone();

    run(&mut s, "solid.box", json!({"corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body"}));

    assert!(!s.has_dropped_link_names());
    let links = &s.doc.sketch(linked).unwrap().links;
    assert!(links.iter().all(|l| !l.name_dropped && (l.vertex_name.is_some() || l.edge_name.is_some())));
    assert_eq!(&s.doc.sketch(plain).unwrap().clone(), &plain_before);
}

/// The design of #31862 saved at `path`: with `broken`, its `Pocket` is suppressed and its
/// fillet `Round` fails, whose error is returned. `extra_height` is the height of its `Extra`.
fn save_part(path: &Path, extra_height: f64, broken: bool, cache: bool) -> Option<String> {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"}));
    run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 15], "operation": "cut", "name": "Pocket"}));
    run(&mut part, "solid.fillet", json!({"edges": [[2.5, 5, 15]], "radius": 1, "name": "Round"}));
    run(
        &mut part,
        "solid.box",
        json!({"length": 10, "width": 10, "height": extra_height, "corner": [40, 0, 0], "operation": "new", "name": "Extra"}),
    );
    if broken {
        run(&mut part, "timeline.suppress", json!({"feature": "Pocket", "suppressed": true}));
    }
    let err = part.model.results.iter().find_map(|r| r.error.clone());
    assert_eq!(err.is_some(), broken, "expected broken={broken}, got {err:?}");
    run(&mut part, "file.save", json!({"path": path, "cache": cache}));
    err
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn warnings_of(reply: &Value) -> Vec<String> {
    reply["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
}

#[test]
fn update_links_allows_failing_features_only_when_requested() {
    let _failed_guard = super::FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("allow-failing-features");
    let part_path = dir.join("part.sc");

    save_part(&part_path, 10.0, false, true);
    let mut top = Session::default();
    let inserted = run(&mut top, "component.insert_design", json!({"path": &part_path, "name": "Part", "structure": false}));
    let comp = inserted["component"].as_u64().unwrap();
    let vol_initial = total_volume(&mut top);
    assert!(vol_initial > 8800.0 && vol_initial < 9000.0, "unexpected initial volume {vol_initial}");

    // Update the linked design with a modified surviving body while `Round` fails.
    let feature_err = save_part(&part_path, 15.0, true, true).expect("broken feature error");
    super::clear_failed_design_reads();

    // Default `component.update_links` refuses the broken part (single-component and whole-doc).
    let err = top.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
    assert!(err.contains("fix it before linking it"), "{err}");
    let batch_err = top.execute("component.update_links", &json!({})).unwrap_err().to_string();
    assert!(batch_err.contains("fix it before linking it"), "{batch_err}");

    // Opting in via `allow_failing_features: true` bypasses refusal caches, updates the
    // surviving solid bodies (`Block` 8000 + `Extra` 1500), and reports `Round` in warnings.
    let updated = run(&mut top, "component.update_links", json!({"component": comp, "allow_failing_features": true}));
    assert_eq!(updated["updated"], json!(["Part"]), "{updated}");
    assert_eq!(updated["failed"], json!([]), "{updated}");
    let warnings = warnings_of(&updated);
    assert!(warnings.iter().any(|w| w.contains("Round") && w.contains(&feature_err)), "{warnings:?}");
    assert!((total_volume(&mut top) - 9500.0).abs() < 1e-6, "expected 9500.0 surviving volume, got {}", total_volume(&mut top));

    // Even after a successful opt-in update on those bytes, default `update_links` must NOT hit
    // `READS` (`unchanged_read`) and must still refuse until the design is fixed.
    let still_refused = top.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
    assert!(still_refused.contains("fix it before linking it"), "{still_refused}");

    // Unchanged re-run with `allow_failing_features: true` succeeds as `unchanged` and keeps
    // reporting the failing feature warning.
    let reread = run(&mut top, "component.update_links", json!({"component": comp, "allow_failing_features": true}));
    assert_eq!(reread["unchanged"], json!(["Part"]), "{reread}");
    let reread_warnings = warnings_of(&reread);
    assert!(reread_warnings.iter().any(|w| w.contains("Round")), "{reread_warnings:?}");

    // Nested left-out sub-assembly linking a broken leaf also updates when requested.
    let leaf_path = dir.join("leaf.sc");
    let sub_path = dir.join("sub.sc");
    save_part(&leaf_path, 10.0, false, true);
    {
        let mut sub = Session::default();
        run(&mut sub, "component.insert_design", json!({"path": &leaf_path, "name": "Leaf"}));
        run(&mut sub, "file.save", json!({"path": &sub_path, "linked_bodies": false}));
    }
    let mut parent = Session::default();
    let sub_comp = run(&mut parent, "component.insert_design", json!({"path": &sub_path, "name": "Sub"}))["component"].as_u64().unwrap();
    save_part(&leaf_path, 20.0, true, false).expect("broken nested leaf");
    let sub_err = parent.execute("component.update_links", &json!({"component": sub_comp})).unwrap_err().to_string();
    assert!(sub_err.contains("fix it before linking it"), "{sub_err}");
    let sub_ok = run(&mut parent, "component.update_links", json!({"allow_failing_features": true}));
    assert_eq!(sub_ok["updated"], json!(["Sub"]), "{sub_ok}");
    assert!((total_volume(&mut parent) - 10000.0).abs() < 1e-6, "expected 10000.0 surviving volume, got {}", total_volume(&mut parent));
    // `Sub` has no failing feature of its own, but the leaf it reads as it opens has one: a
    // digest of `Sub` would let a save without linked bodies leave out what it gave.
    assert_eq!(parent.doc.links[&sub_comp].file_sha256, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native link updated with `allow_failing_features` keeps no digest of its file, so a save
/// without linked bodies keeps the surviving bodies in the file: a default read of the file
/// refuses it and would not give them back. With the digest, the reopened component had none.
#[test]
fn a_save_without_linked_bodies_keeps_bodies_taken_with_a_failing_feature() {
    let _failed_guard = super::FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("allow-failing-features-save");
    let part_path = dir.join("part.sc");
    let top_path = dir.join("top.sc");
    save_part(&part_path, 10.0, false, true);
    let mut top = Session::default();
    let insert = json!({"path": &part_path, "name": "Part", "structure": false});
    let comp = run(&mut top, "component.insert_design", insert)["component"].as_u64().unwrap();
    save_part(&part_path, 15.0, true, true).expect("broken feature error");
    super::clear_failed_design_reads();

    let opt_in = json!({"component": comp, "allow_failing_features": true});
    let updated = run(&mut top, "component.update_links", opt_in);
    assert_eq!(updated["updated"], json!(["Part"]), "{updated}");
    let volume = total_volume(&mut top);
    assert!((volume - 9500.0).abs() < 1e-6, "expected 9500.0, got {volume}");

    let saved = run(&mut top, "file.save", json!({"path": &top_path, "linked_bodies": false}));
    let mut reopened = Session::default();
    let opened = run(&mut reopened, "doc.open", json!({"path": &top_path}));
    let volume = total_volume(&mut reopened);
    assert!((volume - 9500.0).abs() < 1e-6, "the reopened component measures {volume}: {opened}");
    let kept = warnings_of(&saved);
    assert!(kept.iter().any(|w| w.starts_with("Part keeps its bodies in the file")), "{saved}");
    assert_eq!(top.doc.links[&comp].file_sha256, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two links updated with `allow_failing_features` in one update (read by parallel workers when
/// there are cores for them): the one with a failing feature warns and keeps no digest, the
/// healthy one keeps its file's digest.
#[test]
fn update_links_allows_failing_features_for_several_links() {
    let _failed_guard = super::FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("allow-failing-features-two");
    let broken_path = dir.join("broken.sc");
    let healthy_path = dir.join("healthy.sc");
    save_part(&broken_path, 10.0, false, true);
    save_part(&healthy_path, 10.0, false, true);
    let mut top = Session::default();
    let mut insert = |path: &Path, name: &str| {
        let params = json!({"path": path, "name": name, "structure": false});
        run(&mut top, "component.insert_design", params)["component"].as_u64().unwrap()
    };
    let broken = insert(&broken_path, "Broken");
    let healthy = insert(&healthy_path, "Healthy");
    let each = total_volume(&mut top) / 2.0;
    save_part(&broken_path, 15.0, true, true).expect("broken feature error");
    save_part(&healthy_path, 15.0, false, true);
    super::clear_failed_design_reads();

    let only_broken = json!({"component": broken});
    let err = top.execute("component.update_links", &only_broken).unwrap_err().to_string();
    assert!(err.contains("fix it before linking it"), "{err}");
    let updated = run(&mut top, "component.update_links", json!({"allow_failing_features": true}));
    let updated_names = updated["updated"].as_array().unwrap();
    let mut names: Vec<&str> = updated_names.iter().filter_map(Value::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["Broken", "Healthy"], "{updated}");
    assert_eq!(updated["failed"], json!([]), "{updated}");
    let warnings = warnings_of(&updated);
    let round = |file: &str| warnings.iter().any(|w| w.contains(file) && w.contains("`Round`"));
    assert!(round("broken.sc") && !round("healthy.sc"), "{warnings:?}");
    let expected = 9500.0 + each + 500.0;
    let volume = total_volume(&mut top);
    assert!((volume - expected).abs() < 1e-6, "expected {expected}, got {volume}");
    assert_eq!(top.doc.links[&broken].file_sha256, None);
    assert!(top.doc.links[&healthy].file_sha256.is_some());

    // A default update still refuses the broken one: the opt-in left nothing it could take.
    let again = top.execute("component.update_links", &only_broken).unwrap_err().to_string();
    assert!(again.contains("fix it before linking it"), "{again}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A joint on a linked part's hole (a hashed `F<fid>:link:<digest>` face) whose face Update Links
/// brings back with another radius is named in the reply: the linked design may have given the
/// hole's name to another round face, and the joint would move the assembly onto it unsaid.
#[test]
fn update_links_warns_when_a_jointed_linked_hole_comes_back_with_another_radius() {
    let dir = scratch("round-radius");
    let path = dir.join("plate.solidcraft");
    let mut part = Session::default();
    run(&mut part, "parameters.add", json!({"name": "D", "expression": "6 mm"}));
    run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [-30, -20, 0], "body_name": "Plate"}));
    run(&mut part, "solid.cylinder", json!({"diameter": "D", "height": 7, "base": [10, 0, -1], "operation": "cut", "name": "Hole"}));
    run(&mut part, "file.save", json!({"path": path}));
    let mut s = Session::default();
    pin_plate(&mut s, &path, 0, 5.0);

    run(&mut part, "parameters.change", json!({"name": "D", "expression": "8 mm"}));
    run(&mut part, "file.save", json!({}));
    let update = run(&mut s, "component.update_links", json!({}));
    assert_eq!(update["updated"], json!(["Plate0"]), "{update}");
    let warnings: Vec<&str> = update["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(
        warnings.iter().any(|w| w.contains("joint PinInHole0") && w.contains("radius 4.00 mm instead of 3.00 mm")),
        "the hole's new size is not named: {update}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A joint on the top edge of a linked hole through a boss, when the linked design drops the
/// boss: the face across that edge is gone and the joint takes the hole's top edge on the plate,
/// 20 mm lower. Update Links names the joint; the joint is resolved as before.
#[test]
fn update_links_warns_when_a_jointed_linked_hole_loses_the_face_across_its_edge() {
    let dir = scratch("lost-end");
    let path = dir.join("plate.solidcraft");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 15, "corner": [-30, -20, 0], "body_name": "Plate"}));
    let boss = json!({"length": 20, "width": 20, "height": 20, "corner": [0, -10, 15], "operation": "join", "targets": ["Plate"], "name": "Boss"});
    run(&mut part, "solid.box", boss);
    run(&mut part, "solid.cylinder", json!({"diameter": 6, "height": 37, "base": [10, 0, -1], "operation": "cut", "name": "Hole"}));
    run(&mut part, "file.save", json!({"path": path}));
    let mut s = Session::default();
    pin_plate(&mut s, &path, 0, 35.0);

    run(&mut part, "timeline.delete", json!({"feature": "Boss"}));
    run(&mut part, "file.save", json!({}));
    let update = run(&mut s, "component.update_links", json!({}));
    let warnings: Vec<&str> = update["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.contains("joint PinInHole0 moved by 20.00 mm to another rim")), "the joint moved unsaid: {update}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A circle origin that names the plate's face round a hole instead of the hole's wall (as
/// builds before origins were found by their round face saved a pick on the rim) still takes the
/// hole there: a named face that is not round is not refused.
#[test]
fn a_circle_origin_named_after_the_face_round_its_hole_still_takes_the_hole() {
    let dir = scratch("rim-face");
    let path = dir.join("plate.solidcraft");
    let _part = plate(&path);
    let mut s = Session::default();
    pin_plate(&mut s, &path, 0, 5.0);
    let comp = *s.doc.links.keys().next().unwrap();
    let top = {
        let st = s.model.state();
        solidcraft_doc::joints::face_name_at(&s.doc, &st, comp, cad_values::Vec3::new(-20.0, 10.0, 5.0), false).unwrap()
    };
    let solidcraft_doc::joints::Snap::CircleCenter { face, .. } = &mut s.doc_mut().assembly.joints[0].a.snap else {
        panic!("the pin's joint is on a circle of the plate")
    };
    *face = Some(top);
    s.refresh();

    let list = run(&mut s, "joint.list", json!({}));
    assert_eq!(list["errors"], json!([]), "{list}");
    let o = &list["joints"][0]["frame_a"]["origin"];
    let at = [0, 1, 2].map(|i| o[i].as_f64().unwrap_or(f64::NAN));
    assert!((at[0] - 10.0).abs() < 1e-6 && at[1].abs() < 1e-6 && (at[2] - 5.0).abs() < 1e-6, "the joint is at {at:?}, not on the hole");
    let _ = std::fs::remove_dir_all(&dir);
}

/// On a cold open (empty in-memory `READS` cache, warm on-disk `READS`), `component.update_links`
/// hits disk `READS` without evaluating unchanged native leaf `.sc` links (flat, shared, and
/// structured) or linked `.step` files, and evaluates only the one leaf edited on disk.
#[test]
fn cold_open_update_links_skips_unchanged_native_leaf_and_step_links() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("cold-open-leaf-skip");
    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(dir.join("disk-reads-cache"));
    let leaves: Vec<PathBuf> = (0..6)
        .map(|i| {
            let p = dir.join(format!("leaf_{i}.sc"));
            save_box(&p, 10.0 + i as f64);
            p
        })
        .collect();
    let struct_leaf = dir.join("struct_leaf.sc");
    {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "PartA", "grounded": true}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "PartABox"}));
        run(&mut s, "file.save", json!({"path": &struct_leaf}));
    }
    let step_path = dir.join("bracket.step");
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bracket"}));
        run(&mut s, "file.export", json!({"path": &step_path}));
    }

    let master_path = dir.join("master.sc");
    {
        let mut asm = Session::default();
        for (i, path) in leaves.iter().enumerate() {
            run(&mut asm, "component.insert_design", json!({"path": path, "name": format!("Leaf{i}"), "translate": [i * 30, 0, 0]}));
        }
        run(&mut asm, "component.insert_design", json!({"path": &leaves[0], "name": "Leaf0Shared", "translate": [0, 40, 0]}));
        run(&mut asm, "component.insert_design", json!({"path": &struct_leaf, "name": "StructLeaf", "structure": true, "translate": [0, 80, 0]}));
        run(&mut asm, "file.insert_step", json!({"path": &step_path, "name": "Bracket"}));
        let _ = run(&mut asm, "component.update_links", json!({}));
        run(&mut asm, "file.save", json!({"path": &master_path}));
    }

    // Simulate a cold open in a fresh process: empty in-memory `READS` & `DIGESTS`, warm disk `READS`.
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::clear_file_digests();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &master_path}));
    let vol_before = total_volume(&mut opened);
    let evals_before = opened.evaluation_count();
    let rev_before = opened.revision;

    super::EVALUATED.with(|n| n.replace(0));
    super::STEP_READS.with(|n| n.replace(0));
    super::UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
    let noop = run(&mut opened, "component.update_links", json!({}));
    assert_eq!(noop["updated"], json!([]), "{noop}");
    assert_eq!(noop["failed"], json!([]), "{noop}");
    assert_eq!(noop["unchanged"].as_array().map(Vec::len), Some(9), "{noop}");
    assert_eq!(super::EVALUATED.with(Cell::get), 0, "cold open hitting disk READS must evaluate 0 designs");
    assert_eq!(super::STEP_READS.with(Cell::get), 0, "cold open hitting disk READS must parse 0 STEP files");
    assert_eq!(super::UPDATE_LINKS_REFRESHES.with(Cell::get), 0, "unchanged cold update must refresh 0 times");
    assert_eq!(opened.evaluation_count(), evals_before);
    assert_eq!(opened.revision, rev_before);

    // Edit one shared leaf on disk (`height: 10 -> 25`, +3000 mm^3 per instance = +6000 mm^3)
    // and clear in-memory `READS` again: only that one leaf is evaluated and both its links update.
    save_box(&leaves[0], 25.0);
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::EVALUATED.with(|n| n.replace(0));
    super::STEP_READS.with(|n| n.replace(0));
    super::UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
    let one = run(&mut opened, "component.update_links", json!({}));
    assert_eq!(one["updated"], json!(["Leaf0", "Leaf0Shared"]), "{one}");
    assert_eq!(one["failed"], json!([]), "{one}");
    assert_eq!(one["unchanged"].as_array().map(Vec::len), Some(7), "{one}");
    assert_eq!(super::EVALUATED.with(Cell::get), 1, "only the 1 edited shared leaf must be evaluated");
    assert_eq!(super::STEP_READS.with(Cell::get), 0);
    assert_eq!(super::UPDATE_LINKS_REFRESHES.with(Cell::get), 1);
    let vol_after = total_volume(&mut opened);
    assert!((vol_after - (vol_before + 6000.0)).abs() < 1e-5, "vol_before={vol_before} vol_after={vol_after}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Cold-open disk `READS` has zero false negatives: a same-length direct edit (parameter/material),
/// a transitive grandchild edit under an untouched subassembly, and `component.set_link_parameters`
/// on an untouched leaf all invalidate and update properly.
#[test]
fn cold_open_update_links_detects_direct_transitive_and_parameter_changes() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("cold-open-invalidation");
    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(dir.join("disk-reads-cache"));
    let direct_path = dir.join("direct.sc");
    let grandchild_path = dir.join("grandchild.sc");
    let sub_path = dir.join("sub.sc");
    let param_path = dir.join("param.sc");
    let master_path = dir.join("master.sc");

    {
        let mut p = Session::default();
        run(&mut p, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
        run(&mut p, "solid.box", json!({"length": 10, "width": 20, "height": "H", "body_name": "DirectBody"}));
        run(&mut p, "material.assign", json!({"bodies": ["DirectBody"], "material": "Steel"}));
        run(&mut p, "file.save", json!({"path": &direct_path}));
    }
    save_box(&grandchild_path, 10.0);
    {
        let mut sub = Session::default();
        run(&mut sub, "component.insert_design", json!({"path": &grandchild_path, "name": "Grandchild"}));
        run(&mut sub, "file.save", json!({"path": &sub_path, "linked_bodies": false}));
    }
    {
        let mut p = Session::default();
        run(&mut p, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": "H", "body_name": "ParamBody"}));
        run(&mut p, "file.save", json!({"path": &param_path}));
    }

    {
        let mut asm = Session::default();
        run(&mut asm, "component.insert_design", json!({"path": &direct_path, "name": "Direct"}));
        run(&mut asm, "component.insert_design", json!({"path": &sub_path, "name": "Sub", "translate": [40, 0, 0]}));
        run(
            &mut asm,
            "component.insert_design",
            json!({"path": &param_path, "name": "Param", "parameters": {"H": "12 mm"}, "translate": [80, 0, 0]}),
        );
        run(&mut asm, "file.save", json!({"path": &master_path}));
    }

    // 1. Direct leaf edit with identical string lengths ("10 mm" -> "20 mm", "Steel" -> "Brass").
    {
        let mut p = Session::default();
        run(&mut p, "doc.open", json!({"path": &direct_path}));
        run(&mut p, "parameters.change", json!({"name": "H", "expression": "20 mm"}));
        run(&mut p, "material.assign", json!({"bodies": ["DirectBody"], "material": "Brass"}));
        run(&mut p, "file.save", json!({"path": &direct_path}));
    }
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &master_path}));
    let vol0 = total_volume(&mut opened);
    let r1 = run(&mut opened, "component.update_links", json!({}));
    assert_eq!(r1["updated"], json!(["Direct"]), "{r1}");
    let vol1 = total_volume(&mut opened);
    assert!((vol1 - (vol0 + 2000.0)).abs() < 1e-5, "direct edit volume mismatch: {vol0} -> {vol1}");
    assert_eq!(opened.doc.body_material("DirectBody"), "Brass");

    // 2. Transitive grandchild edit while `sub.sc` stays byte-for-byte identical on disk.
    let sub_bytes_before = std::fs::read(&sub_path).unwrap();
    save_box(&grandchild_path, 30.0);
    assert_eq!(std::fs::read(&sub_path).unwrap(), sub_bytes_before, "sub.sc bytes must remain unchanged");
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    let r2 = run(&mut opened, "component.update_links", json!({}));
    assert_eq!(r2["updated"], json!(["Sub"]), "{r2}");
    let vol2 = total_volume(&mut opened);
    assert!((vol2 - (vol1 + 4000.0)).abs() < 1e-5, "transitive edit volume mismatch: {vol1} -> {vol2}");

    // 3. `component.set_link_parameters` on an untouched leaf after cold open must rebuild it.
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    let r3 = run(&mut opened, "component.set_link_parameters", json!({"component": "Param", "parameters": {"H": "25 mm"}}));
    assert_eq!(r3["updated"], json!(["Param"]), "{r3}");
    let vol3 = total_volume(&mut opened);
    assert!((vol3 - (vol2 + 1300.0)).abs() < 1e-5, "link parameter edit volume mismatch: {vol2} -> {vol3}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A bar `span` long, 15 wide and `height` high, saved at `path`.
fn save_bar(path: &Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "parameters.add", json!({"name": "span", "expression": "24 mm"}));
    run(&mut part, "solid.box", json!({"length": "span", "width": 15, "height": height, "body_name": "Bar"}));
    run(&mut part, "file.save", json!({"path": path}));
}

/// New values for a linked part whose file changed since the link read it: they used to build
/// whatever the file held by then, also another design saved under that name, and say nothing.
/// They are refused and change nothing, until Update Links has read the file. A file saved again
/// with the same design in it has not changed, for a link with either kind of digest.
#[test]
fn link_parameters_are_refused_while_the_linked_file_has_other_changes() {
    let dir = scratch("parameters-changed-file");
    let path = dir.join("bar.sc");
    let close = |got: f64, want: f64| assert!((got - want).abs() < 1e-6 * want, "{got}, expected {want}");
    save_bar(&path, 6.0);
    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": &path, "name": "Rail"}))["component"].as_u64().unwrap();
    let span = |mm: f64| json!({"component": comp, "parameters": {"span": format!("{mm} mm")}});
    run(&mut s, "component.set_link_parameters", span(30.0));
    close(total_volume(&mut s), 30.0 * 15.0 * 6.0);

    let save_again = |path: &Path| {
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": path}));
        run(&mut part, "file.save", json!({"path": path}));
    };
    save_again(&path);
    run(&mut s, "component.set_link_parameters", span(32.0));
    close(total_volume(&mut s), 32.0 * 15.0 * 6.0);
    // A link of an older version keeps the digest of the whole file.
    let whole = super::DesignLink::file_digest(&std::fs::read(&path).unwrap());
    s.doc_mut().links.get_mut(&comp).unwrap().file_sha256 = Some(whole);
    run(&mut s, "component.set_link_parameters", span(36.0));
    close(total_volume(&mut s), 36.0 * 15.0 * 6.0);

    let save_pin = |path: &Path| {
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "span", "expression": "12 mm"}));
        run(&mut part, "solid.cylinder", json!({"base": [0, 0, 0], "radius": "span", "height": 10, "body_name": "Pin"}));
        run(&mut part, "file.save", json!({"path": path}));
    };
    let (edited, other): (&dyn Fn(&Path), &dyn Fn(&Path)) = (&|path| save_bar(path, 9.0), &save_pin);
    for change in [edited, other] {
        change(&path);
        let kept = s.doc.links[&comp].clone();
        let before = total_volume(&mut s);
        let said = s.execute("component.set_link_parameters", &span(40.0)).unwrap_err().to_string();
        assert!(said.contains("Rail") && said.contains("Update Links"), "{said}");
        assert_eq!(s.doc.links[&comp], kept);
        close(total_volume(&mut s), before);
    }

    save_bar(&path, 9.0);
    run(&mut s, "component.update_links", json!({"component": comp}));
    close(total_volume(&mut s), 36.0 * 15.0 * 9.0);
    run(&mut s, "component.set_link_parameters", span(40.0));
    close(total_volume(&mut s), 40.0 * 15.0 * 9.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Persistent `READS` must re-evaluate when either app/kernel build versions change or a linked
/// file is re-saved cleanly without model changes (preserving existing re-save semantics).
#[test]
fn disk_reads_re_evaluates_on_version_mismatch_and_resaved_file() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("disk-version-and-resave");
    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(dir.join("disk-reads-cache"));
    let part_path = dir.join("part.sc");
    let master_path = dir.join("master.sc");
    save_box(&part_path, 10.0);
    {
        let mut asm = Session::default();
        run(&mut asm, "component.insert_design", json!({"path": &part_path, "name": "Part"}));
        run(&mut asm, "file.save", json!({"path": &master_path}));
    }

    // Warm hit with matching build identity.
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &master_path}));
    super::EVALUATED.with(|n| n.replace(0));
    assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
    assert_eq!(super::EVALUATED.with(Cell::get), 0);

    // 1. App version mismatch invalidates disk `READS` and forces re-evaluation.
    {
        let _ver = super::link_reads_cache::TestVersionOverrideGuard::app_version("0.0.0-next");
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        super::EVALUATED.with(|n| n.replace(0));
        assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
        assert_eq!(super::EVALUATED.with(Cell::get), 1, "app version change must re-evaluate");
    }

    // 2. Evaluation source identity (`import_store_identity()`) mismatch invalidates disk `READS`.
    {
        let _store = super::link_reads_cache::TestVersionOverrideGuard::store_identity(Some("other-eval-source"));
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        super::EVALUATED.with(|n| n.replace(0));
        assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
        assert_eq!(super::EVALUATED.with(Cell::get), 1, "evaluation identity change must re-evaluate");
    }

    // 3. Engine source commit mismatch invalidates disk `READS`.
    {
        let _commit = super::link_reads_cache::TestVersionOverrideGuard::commit("other-commit");
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        super::EVALUATED.with(|n| n.replace(0));
        assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
        assert_eq!(super::EVALUATED.with(Cell::get), 1, "source commit change must re-evaluate");
    }

    // The other build's read took the place of this one's: read once, and this build's is kept again.
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::EVALUATED.with(|n| n.replace(0));
    assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
    assert_eq!(super::EVALUATED.with(Cell::get), 1, "another build's entry must not be used");

    // 4. Missing `import_store_identity()` (untrusted source / no persistent kernel cache) and
    //    `NO_MODEL_CACHE` neither read nor write on disk.
    let none_cache_dir = dir.join("none-identity-cache");
    {
        let _disk = super::link_reads_cache::DiskCacheTestGuard::new(none_cache_dir.clone());
        let _store = super::link_reads_cache::TestVersionOverrideGuard::store_identity(None);
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        super::EVALUATED.with(|n| n.replace(0));
        assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
        assert_eq!(super::EVALUATED.with(Cell::get), 1, "None store identity must skip disk cache");
    }
    assert!(super::link_reads_cache::test_cache_file_paths(&none_cache_dir).is_empty(), "None store identity must write nothing on disk");

    let nomc_cache_dir = dir.join("no-model-cache-dir");
    {
        let _disk = super::link_reads_cache::DiskCacheTestGuard::new(nomc_cache_dir.clone());
        let _nomc = super::link_reads_cache::TestVersionOverrideGuard::no_model_cache();
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        super::EVALUATED.with(|n| n.replace(0));
        assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
        assert_eq!(super::EVALUATED.with(Cell::get), 1, "NO_MODEL_CACHE must skip disk cache");
    }
    assert!(super::link_reads_cache::test_cache_file_paths(&nomc_cache_dir).is_empty(), "NO_MODEL_CACHE must write nothing on disk");

    // Nested guards must restore the outer disk cache so the unchanged file still hits disk before re-saving.
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::EVALUATED.with(|n| n.replace(0));
    assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
    assert_eq!(super::EVALUATED.with(Cell::get), 0, "outer disk cache must remain active after nested guards drop");

    // 5. Re-saving the linked file without its model changes its raw bytes and re-evaluates once.
    {
        let mut p = Session::default();
        run(&mut p, "doc.open", json!({"path": &part_path}));
        run(&mut p, "file.save", json!({"cache": false}));
    }
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::EVALUATED.with(|n| n.replace(0));
    assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
    assert_eq!(super::EVALUATED.with(Cell::get), 1, "re-saved part must re-evaluate");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn disk_reads_tightens_cache_dir_permissions_to_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("disk-unix-perms");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cache_dir = dir.join("disk-reads-cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::set_permissions(&cache_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(cache_dir.clone());
    let part_path = dir.join("part.sc");
    let master_path = dir.join("master.sc");
    save_box(&part_path, 10.0);
    {
        let mut asm = Session::default();
        run(&mut asm, "component.insert_design", json!({"path": &part_path, "name": "Part"}));
        run(&mut asm, "file.save", json!({"path": &master_path}));
    }

    let mode = std::fs::metadata(&cache_dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "disk READS cache folder must be owner-only (0700), got {mode:o}");
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o755, "parent cache folder permissions must remain untouched");
    let entries = super::link_reads_cache::test_cache_file_paths(&cache_dir);
    assert!(!entries.is_empty(), "expected cache entry inside tightened dir");
    for entry in &entries {
        let mode = std::fs::metadata(entry).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "disk READS cache entry {} must be owner-only (0600), got {mode:o}", entry.display());
    }

    // Entry written into the tightened cache directory is still read back on cold open.
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &master_path}));
    super::EVALUATED.with(|n| n.replace(0));
    assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
    assert_eq!(super::EVALUATED.with(Cell::get), 0, "persisted entry in 0700 cache dir must be read back");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A design reached through a symlinked folder: the link typed through the symlink and the one the
/// reopened design leads back to (the folder's real path) are one file, so a cold open evaluates
/// nothing again (macOS's temporary folder is itself behind a symlink).
#[cfg(unix)]
#[test]
fn disk_reads_hit_for_a_design_under_a_symlinked_folder() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("disk-symlinked-folder");
    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(dir.join("disk-reads-cache"));
    std::fs::create_dir_all(dir.join("real")).unwrap();
    let linked = dir.join("linked");
    std::os::unix::fs::symlink(dir.join("real"), &linked).unwrap();
    let part_path = linked.join("part.sc");
    let master_path = linked.join("master.sc");
    save_box(&part_path, 10.0);

    let mut asm = Session::default();
    run(&mut asm, "component.insert_design", json!({"path": &part_path, "name": "Part"}));
    run(&mut asm, "file.save", json!({"path": &master_path}));
    super::EVALUATED.with(|n| n.replace(0));
    assert_eq!(run(&mut asm, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
    assert_eq!(super::EVALUATED.with(Cell::get), 0, "the session that inserted the link has read it");

    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::clear_file_digests();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &master_path}));
    super::EVALUATED.with(|n| n.replace(0));
    assert_eq!(run(&mut opened, "component.update_links", json!({}))["unchanged"], json!(["Part"]));
    assert_eq!(super::EVALUATED.with(Cell::get), 0, "a cold open finds the read kept on disk");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Corrupted/truncated cache files and unwritable cache folders are ignored cleanly without errors,
/// and pruning keeps disk `READS` bounded to `READS_SIZE`.
#[test]
fn disk_reads_ignores_corrupt_entries_and_bounds_cache_size() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("disk-corrupt-and-bounds");
    let cache_dir = dir.join("disk-reads-cache");
    let part_path = dir.join("part.sc");
    let master_path = dir.join("master.sc");
    save_box(&part_path, 10.0);
    {
        let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(cache_dir.clone());
        let mut asm = Session::default();
        run(&mut asm, "component.insert_design", json!({"path": &part_path, "name": "Part"}));
        run(&mut asm, "file.save", json!({"path": &master_path}));
    }

    // Truncate every cached JSON entry on disk and verify cold open recovers cleanly.
    let files = super::link_reads_cache::test_cache_file_paths(&cache_dir);
    assert!(!files.is_empty(), "expected persisted READS file on disk");
    for f in &files {
        std::fs::write(f, b"{\"truncated\":").unwrap();
    }
    {
        let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(cache_dir.clone());
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": &master_path}));
        super::EVALUATED.with(|n| n.replace(0));
        let reply = run(&mut opened, "component.update_links", json!({}));
        assert_eq!(reply["failed"], json!([]), "{reply}");
        assert_eq!(reply["unchanged"], json!(["Part"]), "{reply}");
        assert_eq!(super::EVALUATED.with(Cell::get), 1, "truncated cache entry must fall back to evaluation");
    }

    // Unwritable cache folder (a regular file masquerading as parent directory) must never fail.
    let blocker = dir.join("not-a-dir");
    std::fs::write(&blocker, b"blocker").unwrap();
    {
        let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(blocker.join("cache"));
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": &master_path}));
        let reply = run(&mut opened, "component.update_links", json!({}));
        assert_eq!(reply["failed"], json!([]), "{reply}");
        assert_eq!(reply["unchanged"], json!(["Part"]), "{reply}");
    }

    // Pruning respects entry count and total byte bounds.
    let prune_dir = dir.join("prune");
    std::fs::create_dir_all(&prune_dir).unwrap();
    for i in 0..10 {
        std::fs::write(prune_dir.join(format!("e_{i:02}.json")), vec![b'x'; 64]).unwrap();
    }
    super::link_reads_cache::prune_dir(&prune_dir, 4, u64::MAX);
    assert_eq!(super::link_reads_cache::test_cache_file_paths(&prune_dir).len(), 4);
    super::link_reads_cache::prune_dir(&prune_dir, 10, 128);
    assert_eq!(super::link_reads_cache::test_cache_file_paths(&prune_dir).len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

/// On a cold open hitting disk `READS`, inherited properties and consolidated linked materials are
/// still repaired without re-evaluating the source design.
#[test]
fn disk_reads_repairs_inherited_shifted_materials_and_metadata_cold() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("disk-cold-repair-materials");
    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(dir.join("disk-reads-cache"));
    let part_path = dir.join("part.sc");
    let master_path = dir.join("master.sc");
    {
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
        p.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
            name: "Custom alloy".into(),
            density: 4.2,
            origin: None,
            appearance: None,
            physical_card: None,
        });
        run(&mut p, "material.assign", json!({"bodies": ["Plate"], "material": "Custom alloy"}));
        run(&mut p, "document.metadata.set", json!({"values": {"part_number": "PN-42", "description": "Cached Bracket"}}));
        run(&mut p, "file.save", json!({"path": &part_path}));
    }

    let canonical_material;
    {
        let mut asm = Session::default();
        // Conflicting assembly-local material shifts the inherited link copy name on insert.
        asm.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
            name: "Custom alloy".into(),
            density: 7.9,
            origin: None,
            appearance: None,
            physical_card: None,
        });
        let _c1 = run(&mut asm, "component.insert_design", json!({"path": &part_path, "name": "BracketA"}))["component"].as_u64().unwrap();
        let c2 = run(&mut asm, "component.insert_design", json!({"path": &part_path, "name": "BracketB", "translate": [30, 0, 0]}))["component"]
            .as_u64()
            .unwrap();
        canonical_material = asm.doc.body_material("Plate").to_string();
        assert_ne!(canonical_material, "Custom alloy", "conflict must initially shift inherited material name");
        // Simulate a shifted duplicate `(linked N)` material copy and missing metadata on BracketB:
        // a cold `update_links` hitting disk `READS` must still consolidate the shifted copy and
        // restore missing inherited metadata without re-evaluating the source design.
        let body_b = asm.model.state().bodies.iter().find(|b| b.feature == asm.doc.links[&c2].feature).unwrap().name.clone();
        let mut dup = asm.doc.user_material(&canonical_material).unwrap().clone();
        dup.name = "Custom alloy (linked 101)".into();
        let dup_fp = solidcraft_doc::LinkedBodyProperties::fingerprint(&dup).unwrap();
        {
            let doc = asm.doc_mut();
            doc.materials.insert(body_b, dup.name.clone());
            let link_b = doc.links.get_mut(&c2).unwrap();
            link_b.inherited[0].material.clone_from(&dup.name);
            link_b.inherited[0].material_fingerprint = Some(dup_fp);
            link_b.inherited_metadata = Default::default();
            doc.user_materials.push(dup);
            if let Some(comp) = doc.components.iter_mut().find(|c| c.id == c2) {
                comp.metadata = Default::default();
            }
        }
        run(&mut asm, "file.save", json!({"path": &master_path}));
    }

    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::clear_file_digests();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &master_path}));
    super::EVALUATED.with(|n| n.replace(0));
    let reply = run(&mut opened, "component.update_links", json!({}));
    assert_eq!(reply["failed"], json!([]), "{reply}");
    assert_eq!(super::EVALUATED.with(Cell::get), 0, "cold repair must still skip re-evaluating part");
    let comp_b = opened.doc.components.iter().find(|c| c.name == "BracketB").unwrap();
    let body_b = opened.model.state().bodies.iter().find(|b| b.feature == opened.doc.links[&comp_b.id].feature).unwrap().name.clone();
    assert_eq!(opened.doc.body_material(&body_b), canonical_material);
    assert!(
        !opened.doc.user_materials.iter().any(|m| m.name == "Custom alloy (linked 101)"),
        "shifted duplicate linked material copy must be consolidated and pruned"
    );
    assert_eq!(comp_b.metadata.part_number(), Some("PN-42"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// The images a design gains or changes on the same bodies are taken by Update Links after a
/// restart too: the read kept on disk, made when another design read the file, says which pictures
/// the design has. With the same pictures it still spares the design's evaluation.
#[test]
fn disk_reads_tell_a_gained_or_changed_picture_on_the_same_bodies() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("disk-pictures");
    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(dir.join("disk-reads-cache"));
    let png = |w: u32, h: u32| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        crate::tests::image_file(&b)
    };
    let file = dir.join("board.sc");
    let save_board = |picture: Option<String>| {
        let mut board = Session::default();
        run(&mut board, "solid.box", json!({"length": 40, "width": 20, "height": 5, "name": "Board"}));
        if let Some(picture) = picture {
            run(&mut board, "canvas.decal", json!({"path": picture, "face": [20, 10, 5], "width": 10, "name": "Top"}));
        }
        run(&mut board, "file.save", json!({"path": file}));
    };
    let restart = || {
        super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
        super::clear_file_digests();
    };
    save_board(None);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file}));
    assert!(s.doc.canvases.is_empty());
    for (case, w) in [("gained", 20), ("changed", 30)] {
        save_board(Some(png(w, 10)));
        // Another design reads the file, so this one finds a read of the same bodies on disk.
        run(&mut Session::default(), "component.insert_design", json!({"path": file}));
        restart();
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{case}: {updated}");
        assert_eq!(s.doc.canvases.iter().map(|c| c.pixels).collect::<Vec<_>>(), [[w, 10]], "{case}");
    }
    restart();
    super::EVALUATED.with(|n| n.replace(0));
    let again = run(&mut s, "component.update_links", json!({}));
    assert_eq!(again["updated"], json!([]), "{again}");
    assert_eq!(super::EVALUATED.with(Cell::get), 0, "the read kept on disk is used for a link with an image");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Named cold-open benchmark: 300 unique filleted leaf `.sc` parts (> old `READS_SIZE = 256`)
/// saved with embedded bodies in a master assembly, opened cold with empty in-memory `READS` and
/// `DIGESTS` (warm disk `READS`), followed by `component.update_links {}`.
///
/// Run in `--release` on a quiet machine:
/// `cargo test --release -p solidcraft-engine --lib -- cmd::component_link::reads_tests::bench_cold_open_update_links_unchanged_assembly --exact --ignored --nocapture`
#[test]
#[ignore = "bench: cold-open component.update_links on 300 unchanged native leaf links"]
fn bench_cold_open_update_links_unchanged_assembly() {
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let links = 300usize;
    let persistent = std::env::var_os("SC_BENCH_UPDATE_LINKS_DIR").map(PathBuf::from);
    let dir = persistent.clone().unwrap_or_else(|| scratch("bench-cold-update-links"));
    std::fs::create_dir_all(&dir).unwrap();
    let cache_dir = dir.join("disk-reads-cache");
    let _disk_guard = super::link_reads_cache::DiskCacheTestGuard::new(cache_dir.clone());
    let master_path = dir.join("master.sc");
    if !master_path.is_file() {
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
        run(&mut part, "solid.box", json!({"length": 30, "width": 20, "height": "H", "body_name": "Plate"}));
        run(&mut part, "solid.cylinder", json!({"diameter": 6, "height": 40, "base": [15, 10, -1], "operation": "cut", "name": "Hole"}));
        run(&mut part, "solid.fillet", json!({"edges": [[15, 0, 0]], "radius": 1.0, "body": "Plate"}));
        let mut asm = Session::default();
        for i in 0..links {
            let h = format!("{:.1} mm", 10.0 + (i as f64) * 0.1);
            run(&mut part, "parameters.change", json!({"name": "H", "expression": h}));
            let part_path = dir.join(format!("part_{i:03}.sc"));
            run(&mut part, "file.save", json!({"path": &part_path}));
            run(&mut asm, "component.insert_design", json!({"path": &part_path, "name": format!("Part{i:03}"), "translate": [i * 35, 0, 0]}));
        }
        run(&mut asm, "file.save", json!({"path": &master_path}));
    }

    // Case A: cold process with EMPTY disk READS cache (first update after install/upgrade: must
    // evaluate 300 parts and persist 300 disk READS entries).
    let _ = std::fs::remove_dir_all(&cache_dir);
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::clear_file_digests();
    let mut empty_opened = Session::default();
    run(&mut empty_opened, "doc.open", json!({"path": &master_path}));

    super::EVALUATED.with(|n| n.replace(0));
    let empty_start = std::time::Instant::now();
    let empty_reply = run(&mut empty_opened, "component.update_links", json!({}));
    let empty_ms = empty_start.elapsed().as_secs_f64() * 1e3;
    let empty_evaluated = super::EVALUATED.with(Cell::get);
    assert_eq!(empty_reply["updated"], json!([]), "{empty_reply}");
    assert_eq!(empty_reply["failed"], json!([]), "{empty_reply}");
    assert_eq!(empty_reply["unchanged"].as_array().map(Vec::len), Some(links), "{empty_reply}");
    println!("BENCH_COLD_UPDATE_LINKS_EMPTY links={links} ms={empty_ms:.2} evaluated={empty_evaluated}");

    // Case B: cold process with WARM disk READS cache (in-memory READS and DIGESTS cleared again).
    super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    super::clear_file_digests();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &master_path}));

    super::EVALUATED.with(|n| n.replace(0));
    let start = std::time::Instant::now();
    let reply = run(&mut opened, "component.update_links", json!({}));
    let ms = start.elapsed().as_secs_f64() * 1e3;
    let evaluated = super::EVALUATED.with(Cell::get);
    assert_eq!(reply["updated"], json!([]), "{reply}");
    assert_eq!(reply["failed"], json!([]), "{reply}");
    assert_eq!(reply["unchanged"].as_array().map(Vec::len), Some(links), "{reply}");
    println!("BENCH_COLD_UPDATE_LINKS links={links} ms={ms:.2} evaluated={evaluated}");
    if persistent.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// #41598: the copies a pattern or mirror of two bodies' features made have the materials of their own
/// bodies in a design that links one whose model keeps only its last state, as in one opened in full.
#[test]
fn thinned_cache_final_only_keeps_the_materials_of_copied_features() {
    let copiers = [
        ("solid.pattern.rectangular", json!({"features": ["Bar", "Rod"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 50})),
        ("solid.mirror", json!({"features": ["Bar", "Rod"], "plane": {"origin": [0, 40, 0], "normal": [0, 1, 0]}})),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (k, (command, params)) in copiers.into_iter().enumerate() {
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 20, "width": 10, "height": 10, "name": "Bar", "body_name": "Bar body"}));
        run(
            &mut source,
            "solid.box",
            json!({"corner": [60, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body", "name": "Rod", "body_name": "Rod body"}),
        );
        run(&mut source, "material.assign", json!({"bodies": ["Rod body"], "material": "Steel"}));
        run(&mut source, command, params);
        let thinned_bytes = thinned_sc_bytes(&source);
        let (parsed_doc, parsed_saved) = solidcraft_io::read_design_with_model(&thinned_bytes).expect("read thinned .sc");
        let parsed_saved = parsed_saved.expect("thinned cache must be Current");
        let validation = solidcraft_kernel::Validation::default();
        let (fast_part, _) = Session::opened_at_validating_with_repairs_final_only(parsed_doc, Some(&parsed_saved), Some("copies.sc"), validation);
        assert!(fast_part.model.has_unkept(), "{command}: only the last state is there");
        assert_eq!(fast_part.model.last_recomputed, 0, "{command}");
        assert!(fast_part.design_token_is_current(), "{command}");
        assert_eq!(fast_part.doc.copied_bodies, source.doc.copied_bodies, "{command}");
        assert!(!fast_part.document_differs(), "{command}");

        let path = dir.path().join(format!("copies{k}.sc"));
        std::fs::write(&path, &thinned_bytes).unwrap();
        let mut host = Session::default();
        run(&mut host, "component.insert_design", json!({"path": &path, "name": "Part"}));
        let bodies = run(&mut host, "inspect.measure", json!({}))["bodies"].clone();
        let bodies = bodies.as_array().unwrap();
        assert_eq!(bodies.len(), source.model.state().bodies.len(), "{command}");
        for b in bodies {
            let small = b["volume_mm3"].as_f64().unwrap() < 126.0;
            assert_eq!(b["material"] == json!("Steel"), small, "{command}: {b}");
        }
    }
}
