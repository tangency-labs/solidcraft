use cad_values::Vec3;

use super::OccurrenceTree;
use crate::*;

/// `placements` as it walked before the tree: a scan of every occurrence for each component
/// visited. The tree must give exactly this, in this order, for every document.
fn scanning_placements(doc: &Document) -> Vec<(u64, Vec<u64>, Mat)> {
    let mut out = vec![(0, Vec::new(), IDENTITY)];
    let mut stack: Vec<(u64, Vec<u64>, Mat)> = vec![(0, Vec::new(), IDENTITY)];
    while let Some((comp, path, m)) = stack.pop() {
        if out.len() > MAX_PLACEMENTS {
            break;
        }
        if path.len() > MAX_PLACEMENT_DEPTH {
            continue;
        }
        for o in doc.occurrences.iter().filter(|o| o.parent == comp) {
            let mut p = path.clone();
            p.push(o.id);
            let w = mat_mul(&m, &o.transform);
            out.push((o.component, p.clone(), w));
            stack.push((o.component, p, w));
        }
    }
    out
}

/// `inside_component`'s walk as it was before the tree: is `parent` placed anywhere below `component`?
fn scanning_inside(doc: &Document, parent: u64, component: u64) -> bool {
    if doc.component_within(parent, component) {
        return true;
    }
    let mut stack = vec![component];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(c) = stack.pop() {
        if !seen.insert(c) || seen.len() > MAX_PLACEMENTS {
            continue;
        }
        for o in doc.occurrences.iter().filter(|o| o.parent == c) {
            if o.component == parent {
                return true;
            }
            stack.push(o.component);
        }
    }
    false
}

/// Every (parent, component) pair over the ids a document names, and one id it doesn't.
fn same_inside(doc: &Document) -> std::result::Result<(), String> {
    let mut ids: Vec<u64> = doc.occurrences.iter().flat_map(|o| [o.parent, o.component]).chain([0, 999]).collect();
    ids.sort_unstable();
    ids.dedup();
    for &parent in &ids {
        for &component in &ids {
            if doc.inside_component(parent, component) != scanning_inside(doc, parent, component) {
                return Err(format!("inside_component({parent}, {component})"));
            }
        }
    }
    Ok(())
}

/// An occurrence of `component` in `parent`, moved by its id so every path's transform differs.
fn occurrence(id: u64, component: u64, parent: u64) -> Occurrence {
    let t = Vec3::new(id as f64, (id % 7) as f64, 0.5 * (id % 3) as f64);
    Occurrence {
        id,
        component,
        parent,
        name: format!("C{component}:{id}"),
        transform: rigid(t, Vec3::ZERO, Vec3::Z, 0.01 * id as f64),
        base_transform: None,
        grounded: false,
        bom_type: None,
        expressed_moves: Vec::new(),
    }
}

fn with(occurrences: Vec<Occurrence>) -> Document {
    let mut doc = Document::new("tree");
    doc.occurrences = occurrences;
    doc
}

/// Component `k` placed once in component `k - 1`, `depth` levels below the root.
fn chain(depth: u64) -> Document {
    with((1..=depth).map(|k| occurrence(k, k, k - 1)).collect())
}

/// The documents whose walks must not move: the walk's boundaries and the hostile shapes a file
/// can hold.
fn shapes() -> Vec<(&'static str, Document)> {
    // 2 under the root, each holding 400 of component 3, each holding 150 of component 4: past
    // MAX_PLACEMENTS, so the walk stops part way.
    let mut wide = vec![occurrence(1, 1, 0), occurrence(2, 1, 0)];
    wide.extend((0..400).map(|i| occurrence(10 + i, 3, 1)));
    wide.extend((0..150).map(|i| occurrence(1000 + i, 4, 3)));
    vec![
        ("empty", with(Vec::new())),
        ("one level", with(vec![occurrence(1, 1, 0), occurrence(2, 2, 0), occurrence(3, 1, 0)])),
        ("depth 63", chain(63)),
        ("depth 64", chain(64)),
        ("depth 65", chain(65)),
        ("depth 66", chain(66)),
        ("a component twice under one parent", with(vec![occurrence(1, 1, 0), occurrence(2, 2, 1), occurrence(3, 2, 1), occurrence(4, 3, 2)])),
        ("an occurrence whose parent is missing", with(vec![occurrence(1, 1, 0), occurrence(2, 2, 99), occurrence(3, 3, 2)])),
        ("a cycle", with(vec![occurrence(1, 1, 0), occurrence(2, 2, 1), occurrence(3, 1, 2)])),
        ("a component inside itself", with(vec![occurrence(1, 1, 0), occurrence(2, 1, 1)])),
        ("duplicated occurrence ids", with(vec![occurrence(1, 1, 0), occurrence(1, 2, 0), occurrence(2, 3, 1), occurrence(2, 3, 2)])),
        ("children listed out of order", with(vec![occurrence(5, 2, 1), occurrence(1, 1, 0), occurrence(4, 3, 2), occurrence(2, 2, 1)])),
        ("past MAX_PLACEMENTS", with(wide)),
    ]
}

/// For every document of `shapes`, the tree gives the placements the scan gave, in the same
/// order, and `inside_component` answers as its scan did. That second check tries every pair of
/// ids, so a shape of a hundred occurrences or more is left out of it.
#[test]
fn the_walk_is_the_scanning_walk_for_every_shape() {
    for (name, doc) in shapes() {
        let walked = doc.placements();
        assert_eq!(walked, scanning_placements(&doc), "{name}");
        assert_eq!(OccurrenceTree::new(&doc).placements_with(|_, o| o.transform), walked, "{name}");
        if doc.occurrences.len() < 100 {
            assert_eq!(same_inside(&doc), Ok(()), "{name}");
        }
    }
}

#[test]
fn the_walk_stops_at_its_caps_as_before() {
    let deepest = |doc: &Document| doc.placements().iter().map(|(_, path, _)| path.len()).max();
    // A branch is walked to MAX_PLACEMENT_DEPTH levels and one past it (today's 65-id path), no further.
    assert_eq!(deepest(&chain(64)), Some(64));
    assert_eq!(deepest(&chain(66)), Some(MAX_PLACEMENT_DEPTH + 1));
    let (_, wide) = shapes().pop().unwrap();
    let n = wide.placements().len();
    assert!(n > MAX_PLACEMENTS && n <= MAX_PLACEMENTS + 400, "stops once past the cap: {n}");
    // A cycle ends at the depth cap, not in a loop.
    let (_, cycle) = shapes().into_iter().find(|(name, _)| *name == "a cycle").unwrap();
    assert_eq!(deepest(&cycle), Some(MAX_PLACEMENT_DEPTH + 1));
}

#[test]
fn children_are_listed_in_document_order() {
    let doc = with(vec![occurrence(5, 2, 1), occurrence(1, 1, 0), occurrence(4, 3, 1), occurrence(2, 2, 1), occurrence(3, 9, 7)]);
    let tree = OccurrenceTree::new(&doc);
    let ids = |c: u64| tree.children(c).iter().map(|o| o.id).collect::<Vec<_>>();
    assert_eq!(ids(1), [5, 4, 2]);
    assert_eq!(ids(0), [1]);
    assert_eq!(ids(7), [3], "an occurrence under a missing parent is still its child");
    assert!(ids(2).is_empty());
}

/// `placements_with` places each occurrence by the transform its caller gives for it, not by
/// the occurrence's own, and what is inside a moved occurrence moves with it.
#[test]
fn a_walk_uses_the_transform_it_is_given() {
    let doc = with(vec![occurrence(1, 1, 0), occurrence(2, 2, 1)]);
    let moved = rigid(Vec3::new(0.0, 0.0, 9.0), Vec3::ZERO, Vec3::Z, 0.0);
    let walked = OccurrenceTree::new(&doc).placements_with(|_, o| if o.id == 1 { moved } else { o.transform });
    let child = &doc.occurrences[1].transform;
    assert_eq!(walked[1], (1, vec![1], moved));
    assert_eq!(walked[2], (2, vec![1, 2], mat_mul(&moved, child)));
}

/// A walk inside a subassembly lists siblings together, then expands the last sibling
/// first. The same child occurrence can have a different transform in each copy.
#[test]
fn a_subtree_keeps_the_path_and_transform_of_each_sibling() {
    let doc = with(vec![occurrence(10, 2, 1), occurrence(20, 2, 1), occurrence(30, 3, 2), occurrence(40, 4, 2), occurrence(50, 5, 3)]);
    let tree = OccurrenceTree::new(&doc);
    let expected: &[&[u64]] = &[&[], &[10], &[20], &[20, 30], &[20, 40], &[20, 30, 50], &[10, 30], &[10, 40], &[10, 30, 50]];
    let next = std::cell::Cell::new(1);
    let (walked, complete) = tree.walk_from(1, |path, o| {
        let i = next.get();
        assert_eq!(path, expected[i]);
        next.set(i + 1);
        if path == [20, 30] { IDENTITY } else { o.transform }
    });
    assert!(complete);
    assert_eq!(next.get(), expected.len());
    let paths: Vec<_> = walked.iter().map(|(_, path, _)| path.as_slice()).collect();
    assert_eq!(paths, expected);
    let local = |i: usize| &doc.occurrences[i].transform;
    assert_eq!(walked[5].2, mat_mul(local(1), local(4)));
    assert_eq!(walked[8].2, mat_mul(&mat_mul(local(0), local(2)), local(4)));
}

#[test]
fn a_cycle_stops_at_the_depth_limit_and_the_other_sibling_still_expands() {
    let doc = with(vec![occurrence(10, 2, 1), occurrence(20, 3, 1), occurrence(30, 3, 3), occurrence(40, 4, 2)]);
    let (walked, complete) = OccurrenceTree::new(&doc).walk_from(1, |_, o| o.transform);
    assert!(!complete);
    // The root, two siblings, MAX_PLACEMENT_DEPTH copies inside the cycle, then the other sibling's child.
    assert_eq!(walked.len(), MAX_PLACEMENT_DEPTH + 4);
    assert_eq!(walked[walked.len() - 2].1.len(), MAX_PLACEMENT_DEPTH + 1);
    assert_eq!(walked.last().unwrap().1, [10, 40]);
}

/// splitmix64, so each run makes the same documents.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[test]
fn hostile_documents_walk_as_before() {
    // Few component ids and parents drawn from them, so repeats, missing parents, cycles and
    // duplicated ids all come up.
    let mut state = 4032;
    let docs: Vec<(usize, Document)> = (0..300)
        .map(|round| {
            let n = next(&mut state) % 40;
            let components = 1 + next(&mut state) % 12;
            let occurrences = (0..n)
                .map(|i| {
                    let id = if next(&mut state).is_multiple_of(9) { i / 2 } else { i + 1 };
                    let component = 1 + next(&mut state) % components;
                    let parent = next(&mut state) % (components + 2);
                    occurrence(id, component, parent)
                })
                .collect();
            (round, with(occurrences))
        })
        .collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(docs.len().max(1));
    let next_idx = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next_idx = &next_idx;
                let docs = &docs;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((round, doc)) = docs.get(i) else { break };
                            assert_eq!(doc.placements(), scanning_placements(doc), "round {round}");
                            assert_eq!(same_inside(doc), Ok(()), "round {round}");
                        }
                    })
                    .expect("spawn hostile walk worker")
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A generated assembly of `top` modules, each holding `parts` parts, each part holding `pins`
/// pins: the shape of a large imported board.
fn assembly(top: u64, parts: u64, pins: u64) -> Document {
    let mut occurrences = Vec::new();
    let mut id = 0;
    let mut add = |component: u64, parent: u64, n: u64| {
        for _ in 0..n {
            id += 1;
            occurrences.push(occurrence(id, component, parent));
        }
    };
    add(1, 0, top);
    for part in 0..parts {
        add(10 + part, 1, 1);
        add(5, 10 + part, pins);
    }
    with(occurrences)
}

#[test]
#[ignore = "manual optimized walk microbenchmark; no timing assertion"]
fn benchmark_placements_walk() {
    // About 10,000 and 97,500 placements, under MAX_PLACEMENTS.
    for (top, parts, pins) in [(10, 100, 9), (39, 250, 9)] {
        let doc = assembly(top, parts, pins);
        let time = |walk: &dyn Fn() -> Vec<(u64, Vec<u64>, Mat)>| {
            let start = std::time::Instant::now();
            let walked = walk();
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            std::hint::black_box(walked);
            elapsed
        };
        let median = |mut ms: Vec<f64>| {
            ms.sort_by(f64::total_cmp);
            ms[ms.len() / 2]
        };
        let walked = doc.placements();
        assert_eq!(walked, scanning_placements(&doc));
        let (scan, tree) = (|| scanning_placements(&doc), || doc.placements());
        // Each order in turn, so neither walk always runs on a cache the other warmed.
        for scanning_first in [true, false] {
            let (mut old, mut new) = (Vec::new(), Vec::new());
            for _ in 0..9 {
                if scanning_first {
                    old.push(time(&scan));
                    new.push(time(&tree));
                } else {
                    new.push(time(&tree));
                    old.push(time(&scan));
                }
            }
            eprintln!(
                "{} occurrences, {} placements, {} first: scanning={:.3}ms tree={:.3}ms (median of 9, tree includes building it)",
                doc.occurrences.len(),
                walked.len(),
                if scanning_first { "scanning" } else { "tree" },
                median(old),
                median(new)
            );
        }
    }
}

#[test]
fn completeness_matches_the_children_of_every_reached_placement() {
    for (name, doc) in shapes() {
        let tree = OccurrenceTree::new(&doc);
        let walked = doc.placements();
        let children: usize = walked.iter().map(|(component, ..)| tree.children(*component).len()).sum();
        assert_eq!(doc.placements_complete(), walked.len() == 1 + children, "{name}");
    }
}

#[test]
fn completeness_depends_on_which_parents_still_have_children() {
    assert!(assembly(369, 270, 0).placements_complete()); // 100,000 including the root.
    let mut doc = assembly(250, 399, 0);
    assert!(doc.placements_complete()); // 100,001, but only leaves are pending.
    assert!(!assembly(251, 399, 0).placements_complete());

    // There are exactly 100,000 placements before the final parent expands its 399 leaves.
    let mut exact = assembly(250, 399, 0);
    exact.occurrences.extend((0..398).map(|i| occurrence(1000 + i, 500, 0)));
    assert!(exact.placements_complete());
    exact.occurrences.push(occurrence(1398, 500, 0));
    assert!(!exact.placements_complete());

    // Visit a small branch first, so the last big group still fits into the walk.
    let small = doc.occurrences.len();
    doc.occurrences.push(occurrence(1000, 500, 0));
    doc.occurrences.push(occurrence(1001, 501, 500));
    assert!(doc.placements_complete());
    // The same occurrences in a different order leave the small branch unexpanded.
    doc.occurrences.swap(0, small);
    assert!(!doc.placements_complete());
}

#[test]
fn the_walk_says_when_it_stopped_short() {
    let complete = |doc: &Document| OccurrenceTree::new(doc).walk_from(0, |_, o| o.transform).1;
    assert!(complete(&chain(64)) && complete(&chain(65)), "the deepest walked level has no children");
    assert!(!complete(&chain(66)), "a branch left past the depth cap");
    let (_, wide) = shapes().pop().unwrap();
    assert!(!complete(&wide), "stopped at MAX_PLACEMENTS");
    assert!(wide.all_placements_within(0).is_none());
    // Below the root the same walk is complete when the subtree is.
    assert_eq!(chain(66).all_placements_within(10).map(|p| p.len()), Some(57));
}
