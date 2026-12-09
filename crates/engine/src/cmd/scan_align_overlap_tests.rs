//! Parity and count tests for `reject_shared_definition_overlap` against the original linear-scan version.

use std::cell::Cell;

use solidcraft_doc::{Document, IDENTITY, Occurrence};

use super::{OVERLAP_VISITS, reject_shared_definition_overlap};
use crate::{Result, params::bad};

thread_local! {
    static OLD_SCANS: Cell<usize> = const { Cell::new(0) };
}

/// The original implementation, kept verbatim as the reference (plus a counter of records scanned).
fn reject_old(doc: &Document, paths: &[Vec<u64>], cmd: &str) -> Result<()> {
    use std::collections::HashSet;
    let terminals: Vec<u64> = paths.iter().filter_map(|p| p.last().copied()).collect();
    for (i, &root_occ_id) in terminals.iter().enumerate() {
        let Some(root_occ) = doc.occurrences.iter().find(|o| {
            OLD_SCANS.with(|c| c.set(c.get() + 1));
            o.id == root_occ_id
        }) else {
            continue;
        };
        let mut stack = vec![root_occ.component];
        let mut visited_comps = HashSet::new();
        let mut descendant_occs = HashSet::new();
        while let Some(comp_id) = stack.pop() {
            if !visited_comps.insert(comp_id) {
                continue;
            }
            for o in &doc.occurrences {
                OLD_SCANS.with(|c| c.set(c.get() + 1));
                if o.parent == comp_id {
                    descendant_occs.insert(o.id);
                    stack.push(o.component);
                }
            }
        }
        for (j, &other_occ_id) in terminals.iter().enumerate() {
            if i != j && descendant_occs.contains(&other_occ_id) {
                return Err(bad(
                    cmd,
                    "cannot align an occurrence together with a nested occurrence inside a shared component definition; align the parent occurrences instead",
                ));
            }
        }
    }
    Ok(())
}

fn occ(id: u64, component: u64, parent: u64) -> Occurrence {
    Occurrence {
        id,
        component,
        parent,
        name: format!("o{id}"),
        transform: IDENTITY,
        base_transform: None,
        grounded: false,
        bom_type: None,
        expressed_moves: Vec::new(),
        metadata: solidcraft_doc::MetadataMap::default(),
    }
}

fn doc_of(occs: Vec<Occurrence>) -> Document {
    let mut d = Document::new("t");
    d.occurrences = occs;
    d
}

fn paths_of(ids: &[u64]) -> Vec<Vec<u64>> {
    ids.iter().map(|&i| vec![0, i]).collect()
}

fn check(doc: &Document, paths: &[Vec<u64>]) -> bool {
    let a = reject_old(doc, paths, "scan.align");
    let b = reject_shared_definition_overlap(doc, paths, "scan.align");
    assert_eq!(a.is_ok(), b.is_ok(), "ok mismatch for {paths:?}");
    if let (Err(x), Err(y)) = (&a, &b) {
        assert_eq!(x.to_string(), y.to_string());
    }
    a.is_err()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

#[test]
fn shared_definition_is_rejected() {
    // A and B (ids 1, 2) both place component 10; component 10 holds child 3.
    let doc = doc_of(vec![occ(1, 10, 0), occ(2, 10, 0), occ(3, 11, 10)]);
    assert!(check(&doc, &paths_of(&[1, 3])));
    assert!(check(&doc, &paths_of(&[3, 2])));
    assert!(!check(&doc, &paths_of(&[1, 2])));
    assert!(!check(&doc, &paths_of(&[3])));
}

#[test]
fn edge_cases() {
    // Duplicate terminals (same id twice) with no nesting: not an overlap.
    let doc = doc_of(vec![occ(1, 10, 0), occ(3, 11, 10)]);
    assert!(!check(&doc, &paths_of(&[3, 3])));
    // Duplicate terminal inside its own subtree through a cycle: component 10 contains an occurrence of itself.
    let cyc = doc_of(vec![occ(1, 10, 0), occ(2, 10, 10)]);
    assert!(check(&cyc, &paths_of(&[2, 2])));
    assert!(check(&cyc, &paths_of(&[1, 2])));
    assert!(!check(&cyc, &paths_of(&[1])));
    assert!(check(&cyc, &paths_of(&[2, 1, 2])));
    // Two-component cycle: 10 holds 2 (placing 20), 20 holds 3 (placing 10).
    let cyc2 = doc_of(vec![occ(1, 10, 0), occ(2, 20, 10), occ(3, 10, 20)]);
    assert!(check(&cyc2, &paths_of(&[2, 3])));
    assert!(check(&cyc2, &paths_of(&[3, 3])));
    assert!(check(&cyc2, &paths_of(&[1, 3])));
    assert!(!check(&cyc2, &paths_of(&[3])));
    // Duplicate occurrence ids: the first record decides the component. Id 1 places 10 first, then 20.
    let first = doc_of(vec![occ(1, 10, 0), occ(1, 20, 0), occ(5, 30, 10), occ(6, 30, 20)]);
    assert!(check(&first, &paths_of(&[1, 5]))); // 5 sits in component 10, the first record's
    assert!(!check(&first, &paths_of(&[1, 6]))); // 6 sits in component 20, the second record's: not reached
    assert!(!check(&first, &paths_of(&[6, 1])));
    // Same duplicates, but 5 and 6 place the root component 0, which holds both records of id 1: everything reaches everything.
    let dup = doc_of(vec![occ(1, 10, 0), occ(1, 20, 0), occ(5, 0, 10), occ(6, 0, 20)]);
    assert!(check(&dup, &paths_of(&[1, 5])));
    assert!(check(&dup, &paths_of(&[1, 6]))); // 1 -> 10 -> 5 -> 0 -> (1 as 20) -> 6
    assert!(check(&dup, &paths_of(&[5, 6]))); // 5 -> 0 reaches 10 and 20, so 6 is inside
    // Unknown terminals, empty paths, empty document.
    assert!(!check(&dup, &paths_of(&[99, 5])));
    assert!(!check(&dup, &[vec![], vec![]]));
    assert!(!check(&doc_of(vec![]), &paths_of(&[1, 2])));
    // Root component 0 and extreme ids.
    let big = doc_of(vec![occ(u64::MAX, 0, 0), occ(7, 0, 0)]);
    assert!(check(&big, &paths_of(&[u64::MAX, 7])));
    assert!(check(&big, &paths_of(&[7, u64::MAX])));
}

#[test]
fn random_parity() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut rejected = 0;
    for _ in 0..3000 {
        let n_comp = 1 + rng.next(8);
        let n_occ = rng.next(14);
        let occs: Vec<Occurrence> = (0..n_occ)
            .map(|k| {
                let id = if rng.next(6) == 0 { 1 + rng.next(n_occ + 1) } else { k + 1 };
                occ(id, rng.next(n_comp + 1), rng.next(n_comp + 1))
            })
            .collect();
        let doc = doc_of(occs);
        let n_term = rng.next(5);
        let ids: Vec<u64> = (0..n_term).map(|_| 1 + rng.next(n_occ + 2)).collect();
        rejected += usize::from(check(&doc, &paths_of(&ids)));
    }
    assert!(rejected > 100 && rejected < 2900, "random inputs should hit both outcomes, rejected={rejected}");
}

/// A realistic assembly: 40 sub-assemblies, each placed once at the top and holding 50 part placements; the targets are the 40 top placements.
fn big_doc() -> (Document, Vec<Vec<u64>>) {
    let mut occs = Vec::new();
    let mut tops = Vec::new();
    let mut id = 1;
    for c in 1..=40u64 {
        occs.push(occ(id, c, 0));
        tops.push(id);
        id += 1;
    }
    for c in 1..=40u64 {
        for k in 0..50u64 {
            occs.push(occ(id, 1000 + c * 50 + k, c));
            id += 1;
        }
    }
    (doc_of(occs), paths_of(&tops))
}

fn counts(doc: &Document, paths: &[Vec<u64>]) -> (usize, usize) {
    OLD_SCANS.with(|c| c.set(0));
    OVERLAP_VISITS.with(|c| c.set(0));
    let a = reject_old(doc, paths, "scan.align");
    let b = reject_shared_definition_overlap(doc, paths, "scan.align");
    assert_eq!(a.is_ok(), b.is_ok());
    (OLD_SCANS.with(Cell::get), OVERLAP_VISITS.with(Cell::get) + doc.occurrences.len())
}

#[test]
fn counts_drop_by_a_large_factor() {
    // Many terminals sharing few root components: the memo and the child index pay off.
    let mut occs = Vec::new();
    for k in 0..400u64 {
        occs.push(occ(1 + k, 1 + k % 4, 0)); // 400 placements of 4 root components
    }
    for k in 0..400u64 {
        occs.push(occ(1000 + k, 100 + k % 20, 1 + k % 4)); // children inside the 4 components
    }
    let doc = doc_of(occs);
    let ids: Vec<u64> = (1..=400).collect();
    let paths = paths_of(&ids);
    let (old, new) = counts(&doc, &paths);
    assert!(old > 50 * new, "old={old} new={new}");
}

#[test]
#[ignore = "bench: prints counts"]
fn bench_counts() {
    let (doc, paths) = big_doc();
    let (old, new) = counts(&doc, &paths);
    let (n_occ, n_term, ratio) = (doc.occurrences.len(), paths.len(), old as f64 / new as f64);
    println!("occurrences={n_occ} terminals={n_term} old_records_scanned={old} new_records_examined={new} ratio={ratio:.1}");
}
