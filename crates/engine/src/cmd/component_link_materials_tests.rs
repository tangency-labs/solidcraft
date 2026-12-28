//! #27260: what Update Links does for many links that share linked materials, on the paths it took
//! before they were made cheaper and on the paths it takes now.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

/// What an update does to consolidate linked materials, counted on this thread only.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Counts {
    /// Read-only checks of whether the linked materials need consolidating.
    pub(super) consolidation_reads: usize,
    /// Writes of the session's design (`doc_mut`) made to consolidate them.
    pub(super) consolidation_writes: usize,
    /// Consolidations a link started with, that the link before had settled, which changed the
    /// design.
    pub(super) settled_start_changes: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const {
        Cell::new(Counts { consolidation_reads: 0, consolidation_writes: 0, settled_start_changes: 0 })
    };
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

/// Whether this thread consolidates linked materials as an update did before #27260.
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

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn folder(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-link-materials-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn properties_part(path: &Path, material: &str, density: Option<f64>, color: [u8; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    if let Some(density) = density {
        s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
            name: material.into(),
            density,
            appearance: None,
            physical_card: None,
            origin: None,
        });
    }
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": material}));
    s.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom(color, 0.4));
    run(&mut s, "file.save", json!({"path": path}));
    s
}

/// Three linked designs in `dir`, one box each with a user material `Custom alloy` that conflicts
/// with the assembly's own, so each is inherited as a `(linked N)` copy.
fn sources(dir: &Path) -> (Vec<PathBuf>, Vec<Session>) {
    let sources: Vec<PathBuf> = (0..3).map(|i| dir.join(format!("source{i}.solidcraft"))).collect();
    let parts = sources
        .iter()
        .enumerate()
        .map(|(i, file)| properties_part(file, "Custom alloy", Some(4.0 + i as f64), [12 * (i as u8 + 1), 34, 56]))
        .collect();
    (sources, parts)
}

/// A linked design's material under a name the assembly has for another one is numbered within the
/// 128 bytes a material library carries, and a second link reuses that copy.
#[test]
fn a_linked_materials_numbered_name_is_one_a_material_library_carries() {
    let dir = folder("long-name");
    // 42 three-byte characters: 126 bytes.
    let name = "€".repeat(42);
    let file = dir.join("part.solidcraft");
    properties_part(&file, &name, Some(2.0), [1, 2, 3]);
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": name, "density_g_cm3": 3}));
    for i in 0..2 {
        run(&mut s, "component.insert_design", json!({"path": file, "translate": [20 * i, 0, 0]}));
    }
    let made: Vec<&str> = s.doc.user_materials.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(made, [name.clone(), format!("{} (linked 1)", "€".repeat(37))]);
    run(&mut s, "library.export", json!({"path": dir.join("materials.json"), "overwrite": true}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two designs change their material (one more density, one another), one changes only its colour.
fn change_sources(sources: &[PathBuf], parts: &mut [Session]) {
    parts[0].doc_mut().user_materials[0].density = 6.5;
    parts[1].doc_mut().user_materials[0].density = 2.5;
    parts[2].doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([200, 100, 50], 0.4));
    for (part, file) in parts.iter_mut().zip(sources) {
        run(part, "file.save", json!({"path": file}));
    }
}

/// `links` components over the linked designs `sources`, with every third component pinned to a
/// duplicate copy of the one its design gave it, as designs from before #21182 hold them.
fn shared_material_assembly(sources: &[PathBuf], links: usize) -> (Session, Vec<u64>) {
    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        density: 9.0,
        appearance: None,
        physical_card: None,
        origin: None,
    });
    let comps: Vec<u64> = (0..links)
        .map(|i| {
            let file = &sources[i % sources.len()];
            run(&mut s, "component.insert_design", json!({"path": file, "translate": [20 * i, 0, 0]}))["component"].as_u64().unwrap()
        })
        .collect();
    for (n, &comp) in comps.iter().enumerate().filter(|(n, _)| n % 3 == 1) {
        let feature = s.doc.links[&comp].feature;
        let body = s.model.state().bodies.iter().find(|b| b.feature == feature).unwrap().name.clone();
        let held = s.doc.links[&comp].inherited[0].material.clone();
        let mut dup = s.doc.user_material(&held).unwrap().clone();
        dup.name = format!("{} (linked {})", super::linked_stem(&held), 100 + n);
        let fingerprint = solidcraft_doc::LinkedBodyProperties::fingerprint(&dup).unwrap();
        s.doc_mut().materials.insert(body, dup.name.clone());
        let snapshot = &mut s.doc_mut().links.get_mut(&comp).unwrap().inherited[0];
        snapshot.material.clone_from(&dup.name);
        snapshot.material_fingerprint = Some(fingerprint);
        s.doc_mut().user_materials.push(dup);
    }
    (s, comps)
}

/// What an update did, read from the design every byte of it and from the reply.
fn update_outcome(s: &mut Session, old: bool) -> (Value, String, Counts, usize) {
    take();
    crate::tests::doc_copies::take();
    let reply = with_paths(old, || run(s, "component.update_links", json!({})));
    (reply, s.doc.to_json(), take(), crate::tests::doc_copies::take())
}

#[test]
fn update_links_takes_the_same_design_from_linked_materials_on_the_old_and_the_new_paths() {
    let dir = folder("parity");
    let (sources, mut parts) = sources(&dir);
    let (mut old_session, comps) = shared_material_assembly(&sources, 9);
    let (mut new_session, _) = shared_material_assembly(&sources, 9);
    assert_eq!(old_session.doc.to_json(), new_session.doc.to_json(), "the two assemblies start alike");
    assert!(old_session.doc.user_materials.len() > 3);
    change_sources(&sources, &mut parts);

    let (old_reply, old_doc, old, _) = update_outcome(&mut old_session, true);
    let (new_reply, new_doc, new, _) = update_outcome(&mut new_session, false);
    assert_eq!(old_reply, new_reply);
    assert_eq!(old_doc, new_doc, "the design differs");
    assert!(old_reply["updated"].as_array().is_some_and(|updated| !updated.is_empty()), "{old_reply}");
    assert_eq!(old.settled_start_changes, 0, "the consolidation a settled link starts with finds nothing to do: {old:?}");
    // The old paths wrote the design to consolidate at the start and at the end of every link.
    assert_eq!((old.consolidation_reads, old.consolidation_writes), (0, 2 * comps.len()), "{old:?}");
    // The new ones check once per link (and at the first link's start), and write only where the
    // design changes.
    assert_eq!(new.consolidation_reads, comps.len() + 1, "{new:?}");
    assert!(new.consolidation_writes > 0 && new.consolidation_writes * 3 <= old.consolidation_writes, "{old:?} {new:?}");
    assert!(new.consolidation_reads + new.consolidation_writes < old.consolidation_writes, "{old:?} {new:?}");
    // A second update has nothing to take, and writes nothing.
    let (_, _, again, again_copies) = update_outcome(&mut new_session, false);
    assert_eq!((again.consolidation_writes, again_copies), (0, 0), "{again:?}");
    let _ = std::fs::remove_dir_all(dir);
}

fn median(times: &[f64]) -> f64 {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

/// Bench B (of #27260), in the dev profile the tests use:
/// `cargo test -p solidcraft-engine --lib bench_update_links_with_linked_materials -- --ignored --nocapture`
/// Update Links of `L` links that share linked materials, on the old paths and the new ones. The
/// counts are what the change saves. The times are only indicative: each round updates fresh
/// assemblies after an unmeasured update of the same sources has filled the global caches
/// (digests, evaluations), takes the old and the new paths in alternating order, and the median
/// of the rounds is printed with how many rounds the new paths were faster in.
#[test]
#[ignore = "bench, run on its own with --ignored --nocapture"]
fn bench_update_links_with_linked_materials() {
    const ROUNDS: usize = 5;
    let timed = |s: &mut Session, old: bool| {
        let start = std::time::Instant::now();
        let outcome = update_outcome(s, old);
        (outcome, start.elapsed().as_secs_f64() * 1e3)
    };
    for links in [10usize, 50, 200] {
        let mut counts: Option<(Counts, Counts)> = None;
        let (mut old_times, mut new_times) = (Vec::new(), Vec::new());
        for round in 0..ROUNDS {
            let dir = folder(&format!("bench-{links}-{round}"));
            let (sources, mut parts) = sources(&dir);
            let (mut warm, _) = shared_material_assembly(&sources, links);
            let (mut old_session, _) = shared_material_assembly(&sources, links);
            let (mut new_session, _) = shared_material_assembly(&sources, links);
            change_sources(&sources, &mut parts);
            update_outcome(&mut warm, false);
            let (old, new) = if round % 2 == 0 {
                let old = timed(&mut old_session, true);
                (old, timed(&mut new_session, false))
            } else {
                let new = timed(&mut new_session, false);
                (timed(&mut old_session, true), new)
            };
            let ((old_reply, old_doc, old_counts, _), old_ms) = old;
            let ((new_reply, new_doc, new_counts, _), new_ms) = new;
            assert_eq!((old_reply, old_doc), (new_reply, new_doc));
            if let Some(first) = counts {
                assert_eq!(first, (old_counts, new_counts), "the counts do not depend on the round");
            }
            counts = Some((old_counts, new_counts));
            old_times.push(old_ms);
            new_times.push(new_ms);
            let _ = std::fs::remove_dir_all(dir);
        }
        let (old, new) = counts.unwrap();
        let faster = old_times.iter().zip(&new_times).filter(|(old, new)| new < old).count();
        println!(
            "B materials L={links:<3} consolidation writes (doc_mut) {}->{}  read-only checks {}->{}  passes over the linked materials (checks + writes) {}->{}  time median of {ROUNDS} {:.1} ms -> {:.1} ms, new faster in {faster}/{ROUNDS} rounds",
            old.consolidation_writes,
            new.consolidation_writes,
            old.consolidation_reads,
            new.consolidation_reads,
            old.consolidation_reads + old.consolidation_writes,
            new.consolidation_reads + new.consolidation_writes,
            median(&old_times),
            median(&new_times),
        );
    }
}

#[test]
fn inserting_a_design_with_a_weld_says_the_weld_is_left_out() {
    let dir = folder("welds-left-out");
    let path = dir.join("welded.scprt");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 80, "width": 50, "height": 8, "body_name": "Base"}));
    run(&mut part, "solid.cylinder", json!({"base": [40, 25, 8], "radius": 10, "height": 20, "operation": "new", "body_name": "Pin"}));
    run(
        &mut part,
        "weld.create",
        json!({"weld_type": "fillet", "all_around": true, "size_by_leg": true, "size": {"z": 4},
               "picks": {"line": [{"body": "Pin", "index": 1, "edge": [30, 25, 8]}]}}),
    );
    run(&mut part, "file.save", json!({"path": path}));
    let mut asm = Session::default();
    let reply = run(&mut asm, "component.insert_design", json!({"path": path}));
    assert!(reply.to_string().contains("W1 left out"), "{reply}");
    run(&mut part, "weld.to_bodies", json!({}));
    run(&mut part, "file.save", json!({"path": path}));
    let reply = run(&mut Session::default(), "component.insert_design", json!({"path": path}));
    assert!(!reply.to_string().contains("left out"), "{reply}");
}

/// A linked copy only a frame's step names is in use: it is not pruned, and the step takes the
/// name of the copy it is merged onto.
#[test]
fn pruning_a_linked_material_keeps_one_a_frame_names() {
    let steel = |name: &str| solidcraft_doc::UserMaterial { name: name.into(), density: 7.8, origin: None, appearance: None, physical_card: None };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let doc = s.doc_mut();
    doc.user_materials.push(steel("S355 (linked 1)"));
    let id = doc.features[0].id;
    let names = |doc: &solidcraft_doc::Document| doc.user_materials.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    let named = |name: &str| Some(solidcraft_doc::FeatureMaterial::Named(name.into()));
    let candidates: std::collections::HashSet<String> = ["s355 (linked 1)".to_string(), "s355 (linked 2)".to_string()].into();
    doc.feature_mut(id).unwrap().material = named("S355 (LINKED 1)");
    assert!(!super::prune_unused_linked_materials(doc, &candidates));
    assert_eq!(names(doc), ["S355 (linked 1)"]);
    // Two copies of one source, the second a link's own: the step follows the one that is kept.
    doc.user_materials.push(steel("S355 (linked 2)"));
    doc.feature_mut(id).unwrap().material = named("S355 (linked 2)");
    let snapshot = solidcraft_doc::LinkedBodyProperties { material: "S355 (linked 1)".into(), ..Default::default() };
    let other = solidcraft_doc::LinkedBodyProperties { material: "S355 (linked 2)".into(), ..Default::default() };
    doc.links.insert(7, solidcraft_doc::DesignLink { inherited: vec![snapshot, other], ..Default::default() });
    assert!(super::consolidate_and_prune_linked_materials(doc, &candidates).unwrap());
    let kept = names(doc);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(doc.feature(id).unwrap().material, named(&kept[0]));
}
