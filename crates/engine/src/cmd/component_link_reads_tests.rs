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

// #28217: the other features' body names, read for a link saved without its bodies only when
// its stored names are realigned. A block of its own, after the tests above.
mod other_bodies {
    //! Reading the bodies of links saved without them builds the set of the other features' body
    //! names only for a link whose stored body names it realigns (#28217): an unchanged STEP file
    //! and a feature without stored names never read it. The link updates and the property cleanup
    //! stay the same, compared here with the code before, which built the set for every link.

    use super::super::*;
    use super::{run, save_box, scratch};
    use solidcraft_doc::Feature;
    use std::collections::HashSet;

    /// What [`take_left_out_bodies`] takes for one link.
    #[derive(Clone)]
    struct Case {
        comp: u64,
        link: DesignLink,
        kind: FeatureKind,
        body_names: Vec<String>,
        faces: Vec<Vec<String>>,
        changed: bool,
    }

    /// The code before #28217, kept as the reference: the set of the other features' body names is
    /// built for every link, whether it is read or not.
    fn take_left_out_bodies_before(
        doc: &mut Document,
        comp: u64,
        link: &DesignLink,
        kind: FeatureKind,
        body_names: Vec<String>,
        faces: Vec<Vec<String>>,
        changed: bool,
    ) {
        let step_file = link.step_names.is_some();
        let mut realigned = None;
        let other_bodies: HashSet<String> = doc
            .features
            .iter()
            .filter(|other| other.id != link.feature)
            .flat_map(|other| other.body_names.iter().filter(|n| !n.is_empty()).cloned())
            .collect();
        let mut unpinned_inherited = if !step_file { realign_unpinned_inherited(doc, &link.inherited, &body_names) } else { None };
        let new_source_names = body_names.clone();
        let mut update_source_names = false;
        if let Some(f) = doc.feature_mut(link.feature) {
            match (&mut f.kind, kind) {
                (FeatureKind::Import { step, .. }, FeatureKind::Import { step: read, .. }) if step_file && !changed => {
                    *step = read;
                    update_source_names = link.source_names.is_empty();
                }
                (_, kind) => {
                    if f.body_names.is_empty() {
                        f.body_names = body_names;
                        if let Some(next_inherited) = unpinned_inherited.take() {
                            realigned = Some((next_inherited, Vec::new()));
                        }
                    } else {
                        let out = realign_linked_bodies(
                            &link.source_names,
                            "",
                            None,
                            "",
                            solidcraft_io::StepNames::default(),
                            false,
                            &f.body_names,
                            &link.inherited,
                            &body_names,
                            &other_bodies,
                        );
                        f.body_names = out.body_names;
                        if !f.link_threads.is_empty() {
                            let remapped: Vec<Vec<solidcraft_doc::ThreadInfo>> =
                                out.old_slots.iter().map(|slot| slot.and_then(|k| f.link_threads.get(k)).cloned().unwrap_or_default()).collect();
                            f.link_threads = if remapped.iter().all(Vec::is_empty) { Vec::new() } else { remapped };
                        }
                        realigned = Some((out.inherited, out.removed));
                    }
                    f.kind = kind;
                    f.link_faces = faces;
                    update_source_names = true;
                }
            }
        }
        if let Some((next_inherited, removed)) = realigned {
            if !step_file && let Some(kept) = doc.links.get_mut(&comp) {
                kept.inherited = next_inherited;
            }
            remove_stale_body_properties(doc, link.feature, &removed, &other_bodies);
        }
        if update_source_names && let Some(kept) = doc.links.get_mut(&comp) {
            kept.source_names = new_source_names;
        }
    }

    fn scans() -> usize {
        OTHER_BODY_SCANS.with(std::cell::Cell::get)
    }

    /// The body names the set for `feature` clones: the non-empty names of every other feature.
    fn other_names(doc: &Document, feature: u64) -> usize {
        doc.features.iter().filter(|f| f.id != feature).map(|f| f.body_names.iter().filter(|n| !n.is_empty()).count()).sum()
    }

    /// What running `cases` in order costs before and after: (sets built, body names cloned).
    #[derive(Default)]
    struct Cost {
        before: (usize, usize),
        after: (usize, usize),
    }

    /// Run `cases` in order on two copies of `doc`, through the code before and through
    /// [`take_left_out_bodies`], checking after each one that both copies are the same.
    fn run_both(doc: &Document, cases: &[Case], cost: &mut Cost) -> Document {
        let mut before = doc.clone();
        let mut after = doc.clone();
        for (k, case) in cases.iter().enumerate() {
            let names = other_names(&after, case.link.feature);
            cost.before.0 += 1;
            cost.before.1 += names;
            let c = case.clone();
            take_left_out_bodies_before(&mut before, c.comp, &c.link, c.kind, c.body_names, c.faces, c.changed);
            let built = scans();
            let c = case.clone();
            take_left_out_bodies(&mut after, c.comp, &c.link, c.kind, c.body_names, c.faces, c.changed);
            let built = scans() - built;
            cost.after.0 += built;
            cost.after.1 += built * names;
            assert!(before == after, "case {k}: the documents differ\nbefore: {:?}\nafter: {:?}", before.features, after.features);
        }
        after
    }

    fn import(step: &str) -> FeatureKind {
        FeatureKind::Import { file: "part.step".into(), step: step.into(), components: Vec::new(), skip: Vec::new(), records: None, body_index: None }
    }

    fn mesh_import() -> FeatureKind {
        FeatureKind::MeshImport { file: "part.stl".into(), meshes: Vec::new() }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_string()).collect()
    }

    fn feature(id: u64, body_names: &[&str], kind: FeatureKind) -> Feature {
        let mut f: Feature =
            serde_json::from_value(json!({"id": id, "name": format!("Feature{id}"), "type": "import", "file": "part.step", "step": ""})).unwrap();
        f.body_names = names(body_names);
        f.kind = kind;
        f
    }

    fn inherited(materials: &[&str]) -> Vec<LinkedBodyProperties> {
        materials.iter().map(|m| LinkedBodyProperties { material: (*m).to_string(), ..LinkedBodyProperties::default() }).collect()
    }

    fn look(name: &str) -> solidcraft_doc::appearance::Look {
        serde_json::from_value(json!({"name": name, "color": [200, 40, 40]})).unwrap()
    }

    fn link(feature: u64, step: bool, source_names: &[&str]) -> DesignLink {
        DesignLink {
            path: "part.step".into(),
            feature,
            step_names: step.then(|| "auto".to_string()),
            source_names: names(source_names),
            ..DesignLink::default()
        }
    }

    fn case(comp: u64, link: DesignLink, kind: FeatureKind, body_names: &[&str], changed: bool) -> Case {
        let faces = body_names.iter().map(|n| vec![format!("{n}-top")]).collect();
        Case { comp, link, kind, body_names: names(body_names), faces, changed }
    }

    /// `features` and every pool name given a material, with `cases`' links in the document.
    fn document(features: Vec<Feature>, cases: &[Case]) -> Document {
        let mut doc = Document::new("Links");
        doc.features = features;
        for name in ["A", "B", "C", "Gone", "Bolt"] {
            doc.materials.insert(name.to_string(), "Steel".to_string());
            doc.appearances.bodies.insert(name.to_string(), look(name));
        }
        for c in cases {
            doc.links.insert(c.comp, c.link.clone());
        }
        doc
    }

    /// A small xorshift generator: the inputs are the same on every run.
    struct Rng(u64);

    impl Rng {
        fn bits(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: usize) -> usize {
            (self.bits() % n as u64) as usize
        }

        fn chance(&mut self, percent: u64) -> bool {
            self.bits() % 100 < percent
        }

        fn names(&mut self, pool: &[&str], most: usize) -> Vec<String> {
            (0..self.below(most + 1)).map(|_| pool[self.below(pool.len())].to_string()).collect()
        }
    }

    /// Names that collide with each other and with numbered names, and an empty one.
    const POOL: [&str; 7] = ["A", "B", "C", "Bolt", "A (2)", "Gone", ""];

    fn random_document(rng: &mut Rng) -> (Document, Vec<Case>) {
        let mut doc = Document::new("Links");
        // Ids 1 to 5, with repeats: a repeated id has its first feature found, every one left out.
        for _ in 0..1 + rng.below(6) {
            let id = 1 + rng.below(5) as u64;
            let kind = if rng.chance(80) { import(if rng.chance(50) { "" } else { "SAVED" }) } else { mesh_import() };
            let mut f = feature(id, &[], kind);
            f.body_names = rng.names(&POOL, 4);
            doc.features.push(f);
        }
        for name in POOL {
            if rng.chance(50) {
                doc.materials.insert(name.to_string(), if rng.chance(50) { "Steel" } else { "Brass" }.to_string());
            }
            if rng.chance(30) {
                doc.appearances.bodies.insert(name.to_string(), look(name));
            }
            if rng.chance(20) {
                doc.body_components.insert(name.to_string(), 7);
            }
        }
        let mut cases = Vec::new();
        for _ in 0..1 + rng.below(3) {
            let comp = 10 + rng.below(3) as u64;
            // Id 6 is no feature's.
            let mut design_link = link(1 + rng.below(6) as u64, rng.chance(50), &[]);
            design_link.source_names = rng.names(&POOL, 4);
            design_link.inherited = rng
                .names(&["Steel", "Brass", ""], 4)
                .into_iter()
                .map(|material| LinkedBodyProperties { material, ..LinkedBodyProperties::default() })
                .collect();
            if rng.chance(80) {
                doc.links.insert(comp, design_link.clone());
            }
            let kind = if rng.chance(85) { import("READ") } else { mesh_import() };
            let body_names = rng.names(&POOL, 4);
            let faces = body_names.iter().map(|n| vec![format!("{n}-side")]).collect();
            cases.push(Case { comp, link: design_link, kind, body_names, faces, changed: rng.chance(50) });
        }
        (doc, cases)
    }

    #[test]
    fn random_links_give_the_same_documents_as_before() {
        let mut rng = Rng(0x2821_7000_5EED_0001);
        let mut cost = Cost::default();
        for _ in 0..3000 {
            let (doc, cases) = random_document(&mut rng);
            run_both(&doc, &cases, &mut cost);
        }
        // Both kinds of links come up: some realign, and more than a few skip the set.
        assert!(cost.after.0 > 0, "no link realigned");
        assert!(cost.after.0 * 2 < cost.before.0, "sets built: before {}, after {}", cost.before.0, cost.after.0);
    }

    #[test]
    fn an_unchanged_step_file_keeps_its_names_without_the_other_bodies() {
        let cases = [case(10, link(1, true, &["A", "B"]), import("READ"), &["X"], false)];
        let doc = document(vec![feature(1, &["A", "B"], import("")), feature(2, &["A", "C"], import("SAVED"))], &cases);
        let mut cost = Cost::default();
        let after = run_both(&doc, &cases, &mut cost);
        assert_eq!((cost.before.0, cost.after.0), (1, 0));
        let f = after.feature(1).unwrap();
        assert_eq!(f.body_names, names(&["A", "B"]));
        assert!(matches!(&f.kind, FeatureKind::Import { step, .. } if &**step == "READ"));
        // Recorded source names stay; none recorded take the file's.
        assert_eq!(after.links[&10].source_names, names(&["A", "B"]));
        let cases = [case(10, link(1, true, &[]), import("READ"), &["X"], false)];
        let after = run_both(&document(doc.features.clone(), &cases), &cases, &mut cost);
        assert_eq!(after.links[&10].source_names, names(&["X"]));
        assert_eq!(cost.after.0, 0);
    }

    #[test]
    fn a_feature_without_stored_names_takes_the_new_ones_without_the_other_bodies() {
        // A design link whose baselines no longer match the body count: they are realigned, with no
        // body removed, so no property is either.
        let mut design = link(1, false, &[]);
        design.inherited = inherited(&["Steel"]);
        let cases = [case(10, design, import("READ"), &["A", "Bolt"], true)];
        let doc = document(vec![feature(1, &[], import("")), feature(2, &["A"], import("SAVED"))], &cases);
        let mut cost = Cost::default();
        let after = run_both(&doc, &cases, &mut cost);
        assert_eq!((cost.before.0, cost.after.0), (1, 0));
        // Taken as they are, though `A` is another feature's too.
        assert_eq!(after.feature(1).unwrap().body_names, names(&["A", "Bolt"]));
        assert_eq!(after.links[&10].inherited.len(), 2);
        assert_eq!(after.materials.len(), doc.materials.len());
        // The same from a STEP file.
        let cases = [case(10, link(1, true, &[]), import("READ"), &["A", "Bolt"], true)];
        run_both(&document(doc.features.clone(), &cases), &cases, &mut cost);
        assert_eq!(cost.after.0, 0);
    }

    #[test]
    fn a_link_whose_feature_is_gone_changes_nothing() {
        let cases = [case(10, link(9, false, &["A"]), import("READ"), &["A"], true), case(11, link(9, true, &["A"]), import("READ"), &["B"], false)];
        let doc = document(vec![feature(1, &["A"], import("")), feature(2, &["B"], import(""))], &cases);
        let mut cost = Cost::default();
        let after = run_both(&doc, &cases, &mut cost);
        assert!(after == doc);
        assert_eq!((cost.before.0, cost.after.0), (2, 0));
    }

    #[test]
    fn a_changed_step_file_realigns_against_the_other_bodies() {
        let cases = [case(10, link(1, true, &["A", "Gone"]), import("READ"), &["A", "B"], true)];
        let mut doc = document(vec![feature(1, &["A", "Gone"], import("")), feature(2, &["B"], import("SAVED"))], &cases);
        doc.features[0].link_faces = vec![vec!["old".to_string()]];
        let mut cost = Cost::default();
        let after = run_both(&doc, &cases, &mut cost);
        assert_eq!((cost.before.0, cost.after.0), (1, 1));
        let f = after.feature(1).unwrap();
        // `B` is the other feature's: the new body is numbered past it.
        assert_eq!(f.body_names, names(&["A", "B (2)"]));
        assert_eq!(f.link_faces, vec![vec!["A-top".to_string()], vec!["B-top".to_string()]]);
        // `Gone` is no body's now, and loses its properties; the others keep theirs.
        assert!(!after.materials.contains_key("Gone") && !after.appearances.bodies.contains_key("Gone"));
        assert!(after.materials.contains_key("A") && after.materials.contains_key("B"));
        assert_eq!(after.links[&10].source_names, names(&["A", "B"]));
    }

    #[test]
    fn a_removed_body_another_feature_or_component_holds_keeps_its_properties() {
        for held_by_component in [false, true] {
            let cases = [case(10, link(1, false, &["A", "Gone"]), import("READ"), &["A"], false)];
            let other = if held_by_component { feature(2, &["C"], import("")) } else { feature(2, &["Gone"], import("")) };
            let mut doc = document(vec![feature(1, &["A", "Gone"], import("")), other], &cases);
            if held_by_component {
                doc.body_components.insert("Gone".to_string(), 3);
            }
            let mut cost = Cost::default();
            let after = run_both(&doc, &cases, &mut cost);
            assert_eq!(cost.after.0, 1);
            assert_eq!(after.feature(1).unwrap().body_names, names(&["A"]));
            assert!(after.materials.contains_key("Gone"));
        }
    }

    #[test]
    fn a_kind_other_than_an_import_realigns_even_from_an_unchanged_step_file() {
        // The stored feature is no Import, then the file gives none: both realign as before.
        for (stored, read) in [(mesh_import(), import("READ")), (import(""), mesh_import())] {
            let cases = [case(10, link(1, true, &["A"]), read, &["A", "C"], false)];
            let doc = document(vec![feature(1, &["A"], stored), feature(2, &["C"], import(""))], &cases);
            let mut cost = Cost::default();
            let after = run_both(&doc, &cases, &mut cost);
            assert_eq!(cost.after.0, 1);
            assert_eq!(after.feature(1).unwrap().body_names, names(&["A", "C (2)"]));
        }
    }

    #[test]
    fn a_repeated_feature_id_leaves_out_every_feature_of_that_id() {
        // The first feature of id 1 is the link's; the second's `C` is left out of the other bodies.
        let cases = [case(10, link(1, false, &["A"]), import("READ"), &["A", "C", "B"], true)];
        let doc = document(vec![feature(1, &["A"], import("")), feature(1, &["C"], import("")), feature(2, &["B"], import(""))], &cases);
        let mut cost = Cost::default();
        let after = run_both(&doc, &cases, &mut cost);
        assert_eq!(cost.after.0, 1);
        assert_eq!(after.features[0].body_names, names(&["A", "C", "B (2)"]));
        assert_eq!(after.features[1].body_names, names(&["C"]));
    }

    /// An assembly of `parts` linked parts of three bodies each: three in five are unchanged STEP
    /// files, one in five a design saved with no body names, one in five a design whose bodies are
    /// realigned.
    fn assembly(parts: usize) -> (Document, Vec<Case>) {
        let mut features = Vec::new();
        let mut cases = Vec::new();
        for i in 0..parts {
            let id = i as u64 + 1;
            let bodies = [format!("P{i}-a"), format!("P{i}-b"), format!("P{i}-c")];
            let bodies: Vec<&str> = bodies.iter().map(String::as_str).collect();
            let stored = if i % 5 == 3 { &bodies[..0] } else { &bodies[..] };
            features.push(feature(id, stored, import("")));
            cases.push(case(1000 + id, link(id, i % 5 < 3, &bodies), import("READ"), &bodies, i % 5 == 4));
        }
        (document(features, &cases), cases)
    }

    #[test]
    fn an_assembly_builds_far_fewer_sets_of_other_bodies() {
        let (doc, cases) = assembly(50);
        let mut cost = Cost::default();
        run_both(&doc, &cases, &mut cost);
        assert_eq!(cost.before.0, 50);
        assert_eq!(cost.after.0, 10);
        assert!(cost.before.1 >= 4 * cost.after.1, "names cloned: before {}, after {}", cost.before.1, cost.after.1);
    }

    fn save_step_box(path: &Path, height: f64, corner: [f64; 3]) {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": corner, "body_name": "StepBox"}));
        run(&mut part, "file.export", json!({"path": path}));
    }

    /// The links of `s` with stored body names, from STEP files (`step`) or designs.
    fn stored_names(s: &Session, step: bool) -> usize {
        s.doc.links.values().filter(|l| l.step_names.is_some() == step && s.doc.feature(l.feature).is_some_and(|f| !f.body_names.is_empty())).count()
    }

    #[test]
    fn opening_a_design_saved_without_linked_bodies_reads_other_bodies_only_to_realign() {
        let dir = scratch("other-bodies");
        let part = dir.join("part.sc");
        let step = dir.join("gear.step");
        let asm = dir.join("assembly.sc");
        save_box(&part, 30.0);
        save_step_box(&step, 10.0, [200.0, 0.0, 0.0]);

        let mut s = Session::default();
        for (idx, x) in [0, 50].into_iter().enumerate() {
            run(&mut s, "component.insert_design", json!({"path": part, "name": format!("Part{idx}"), "translate": [x, 0, 0]}));
        }
        for idx in 0..3 {
            run(&mut s, "file.insert_step", json!({"path": step, "name": format!("Gear{idx}")}));
        }
        run(&mut s, "file.save", json!({"path": asm, "linked_bodies": false}));
        let links = s.doc.links.len();
        assert!(s.doc.links.values().any(|l| l.step_names.is_some()), "no STEP link");
        let (designs, steps) = (stored_names(&s, false), stored_names(&s, true));
        let saved: Vec<(u64, Vec<String>)> =
            s.doc.links.values().map(|l| (l.feature, s.doc.feature(l.feature).map(|f| f.body_names.clone()).unwrap_or_default())).collect();

        // Unchanged files: only the design links realign; the code before built a set for every link.
        let built = scans();
        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": asm}));
        assert_eq!(reply["errors"], 0, "{reply}");
        let built = scans() - built;
        assert_eq!(built, designs);
        assert!(built < links, "sets built: {built} for {links} links");
        for (id, body_names) in &saved {
            assert_eq!(&opened.doc.feature(*id).unwrap().body_names, body_names, "feature {id}");
        }

        // A changed STEP file realigns its links' names too.
        save_step_box(&step, 20.0, [200.0, 0.0, 0.0]);
        let built = scans();
        let mut reopened = Session::default();
        let reply = run(&mut reopened, "doc.open", json!({"path": asm}));
        assert_eq!(reply["errors"], 0, "{reply}");
        assert_eq!(scans() - built, designs + steps);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "bench: prints the counts before and after"]
    fn bench_other_bodies_sets() {
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for parts in [100, 500] {
            let (doc, cases) = assembly(parts);
            let mut cost = Cost::default();
            run_both(&doc, &cases, &mut cost);
            let speedup = |before: usize, after: usize| before as f64 / after.max(1) as f64;
            println!("| {parts} links, sets built | {} | {} | {:.1}x |", cost.before.0, cost.after.0, speedup(cost.before.0, cost.after.0));
            println!("| {parts} links, body names cloned | {} | {} | {:.1}x |", cost.before.1, cost.after.1, speedup(cost.before.1, cost.after.1));
        }
    }
}
