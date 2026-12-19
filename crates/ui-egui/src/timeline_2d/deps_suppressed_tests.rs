//! Parity and cost tests for the suppressed-feature lookup of the 2D timeline: pure logic, no rendering.

use super::*;
use solidcraft_engine::doc::Feature;
use std::cell::Cell;

thread_local! {
    /// Features stepped over by the reference linear search.
    static REFERENCE_STEPS: Cell<usize> = const { Cell::new(0) };
    /// A design with one box, built once per test thread: its feature is the template of `doc_of`.
    static BOX_DOC: Document = {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10})).expect("box");
        s.doc.as_ref().clone()
    };
}

/// The former `Document::feature` lookup, counting the features it steps over.
fn reference_feature(doc: &Document, id: u64) -> Option<&Feature> {
    let mut steps = 0;
    let found = doc.features.iter().find(|f| {
        steps += 1;
        f.id == id
    });
    REFERENCE_STEPS.with(|c| c.set(c.get() + steps));
    found
}

/// The former `DependencyGraph::is_suppressed`, kept as the reference.
fn reference_is_suppressed(graph: &DependencyGraph, doc: &Document, id: u64) -> bool {
    if reference_feature(doc, id).is_some_and(|f| f.suppressed) {
        return true;
    }
    if let Some(prereqs) = graph.all_prereqs.get(&id) {
        for &p in prereqs {
            if reference_feature(doc, p).is_some_and(|f| f.suppressed) {
                return true;
            }
        }
    }
    false
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A document of `(id, suppressed)` features, all copies of one box.
fn doc_of(features: &[(u64, bool)]) -> Document {
    solidcraft_engine_app::install();
    let mut doc = BOX_DOC.with(Document::clone);
    let template = doc.features[0].clone();
    doc.features = features
        .iter()
        .map(|&(id, suppressed)| {
            let mut f = template.clone();
            f.id = id;
            f.suppressed = suppressed;
            f
        })
        .collect();
    doc
}

fn graph_with(prereqs: &[(u64, Vec<u64>)]) -> DependencyGraph {
    let mut g = DependencyGraph::default();
    for (id, ps) in prereqs {
        g.all_prereqs.insert(*id, ps.iter().copied().collect());
    }
    g
}

fn assert_parity(graph: &DependencyGraph, doc: &Document, ids: impl Iterator<Item = u64>) {
    let set = DependencyGraph::suppressed_ids(doc);
    for id in ids {
        assert_eq!(graph.is_suppressed_in(&set, id), reference_is_suppressed(graph, doc, id), "id {id}");
        assert_eq!(graph.is_suppressed_in(&set, id), graph.is_suppressed(doc, id), "id {id} (live)");
    }
}

#[test]
fn random_documents_match_the_reference() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..200 {
        let n = rng.below(40) as usize;
        // Ids drawn from a small range so duplicates are common.
        let features: Vec<(u64, bool)> = (0..n).map(|_| (rng.below(30), rng.below(4) == 0)).collect();
        let doc = doc_of(&features);
        let prereqs: Vec<(u64, Vec<u64>)> = (0..40).map(|id| (id, (0..rng.below(8)).map(|_| rng.below(40)).collect())).collect();
        assert_parity(&graph_with(&prereqs), &doc, 0..45);
    }
}

#[test]
fn duplicated_id_follows_its_first_feature() {
    let g = graph_with(&[(9, vec![1])]);
    for (feats, want) in [
        (vec![(1, false), (1, true)], false),
        (vec![(1, true), (1, false)], true),
        (vec![(1, true), (1, false), (1, true)], true),
        (vec![(1, false), (1, true), (1, false)], false),
    ] {
        let doc = doc_of(&feats);
        let set = DependencyGraph::suppressed_ids(&doc);
        assert_eq!(set.contains(&1), want, "{feats:?}");
        assert_eq!(g.is_suppressed_in(&set, 9), want, "ancestor, {feats:?}");
        assert_parity(&g, &doc, 0..12);
    }
}

#[test]
fn absent_ids_and_empty_documents() {
    let g = graph_with(&[(5, vec![100, 200]), (7, vec![])]);
    for feats in [vec![], vec![(5, false)], vec![(5, true)], vec![(100, true)], vec![(200, false), (100, false)]] {
        assert_parity(&g, &doc_of(&feats), [0, 5, 7, 100, 200, u64::MAX].into_iter());
    }
    // An id nobody knows is never suppressed, even when the document has suppressed features.
    let doc = doc_of(&[(1, true)]);
    let set = DependencyGraph::suppressed_ids(&doc);
    assert!(!g.is_suppressed_in(&set, 42));
    assert!(g.is_suppressed_in(&set, 1));
}

/// Counts of feature visits for the reference and the set, over a chain where every feature
/// has `fan` ancestors and nothing is suppressed (the whole search runs).
fn counts(n: u64, fan: u64) -> (usize, usize) {
    let doc = doc_of(&(1..=n).map(|id| (id, false)).collect::<Vec<_>>());
    let prereqs: Vec<(u64, Vec<u64>)> = (1..=n).map(|id| (id, (id.saturating_sub(fan).max(1)..id).collect())).collect();
    let g = graph_with(&prereqs);

    REFERENCE_STEPS.with(|c| c.set(0));
    let before: Vec<bool> = (1..=n).map(|id| reference_is_suppressed(&g, &doc, id)).collect();
    let before_steps = REFERENCE_STEPS.with(Cell::get);

    SUPPRESSED_VISITS.with(|c| c.set(0));
    let set = DependencyGraph::suppressed_ids(&doc);
    let after: Vec<bool> = (1..=n).map(|id| g.is_suppressed_in(&set, id)).collect();
    let after_steps = SUPPRESSED_VISITS.with(Cell::get);

    assert_eq!(before, after);
    (before_steps, after_steps)
}

#[test]
fn feature_visits_drop_by_a_large_factor() {
    solidcraft_engine_app::install();
    let (before, after) = counts(300, 20);
    assert_eq!(after, 300, "one pass over the features per frame");
    assert!(before >= 50 * after, "before {before}, after {after}");
}

#[test]
#[ignore = "prints feature-visit counts before and after"]
fn bench_suppressed_lookup() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for n in [1000, 3000] {
        let (before, after) = counts(n, 20);
        println!("| {n} features, 20 ancestors each, feature visits per frame | {before} | {after} | {}x |", before / after);
    }
}
