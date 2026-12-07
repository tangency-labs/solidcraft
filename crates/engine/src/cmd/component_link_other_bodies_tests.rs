//! Reading the bodies of links saved without them builds the set of the other features' body
//! names only for a link whose stored body names it realigns (#28217): an unchanged STEP file
//! and a feature without stored names never read it. The link updates and the property cleanup
//! stay the same, compared here with the code before, which built the set for every link.

use super::*;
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

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn save_box(path: &Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path}));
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
    let dir = std::env::temp_dir().join(format!("solidcraft-other-bodies-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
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
