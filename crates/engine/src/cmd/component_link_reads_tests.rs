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
/// `Pin<i>` jointed into its hole.
fn pin_plate(s: &mut Session, file: &Path, i: usize) {
    let dx = 200.0 * i as f64;
    let name = format!("Plate{i}");
    run(s, "component.insert_design", json!({"path": file, "name": name, "translate": [dx, 0, 0]}));
    run(s, "occurrence.ground", json!({"occurrence": format!("{name}:1"), "grounded": true}));
    run(s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [dx, 50, 0], "operation": "new", "body_name": format!("PinBody{i}")}));
    run(s, "component.create", json!({"name": format!("Pin{i}"), "parent": "root", "activate": false}));
    run(s, "component.move_bodies", json!({"bodies": [format!("PinBody{i}")], "component": format!("Pin{i}")}));
    let joint = json!({"type": "rigid", "name": format!("PinInHole{i}"), "flip": true,
        "a": {"occurrence": format!("{name}:1"), "circle": [13.0 + dx, 0, 5]},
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
        pin_plate(&mut s, &path, i);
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
                    pin_plate(&mut s, path, i);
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
