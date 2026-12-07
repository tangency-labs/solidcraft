//! `occurrence_worlds` against `occurrence_world` called once for each occurrence, which is what
//! it replaces: the same matrices to the bit, and far fewer steps for them.
use std::cell::Cell;

use super::*;

thread_local! {
    /// How many times `occurrence_worlds` built its lookups.
    pub(super) static PASSES: Cell<usize> = const { Cell::new(0) };
    /// How many lookups the walks of `occurrence_worlds` made in them, without poses.
    pub(super) static PROBES: Cell<usize> = const { Cell::new(0) };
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
        self.next() % n.max(1)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64 * 4.0 - 2.0
    }
}

fn occurrence(id: u64, component: u64, parent: u64, transform: Mat) -> Occurrence {
    Occurrence {
        id,
        component,
        parent,
        name: format!("c{component}:{id}"),
        transform,
        base_transform: None,
        grounded: false,
        bom_type: None,
        expressed_moves: Vec::new(),
    }
}

fn random_transform(rng: &mut Rng) -> Mat {
    let mut m = IDENTITY;
    for row in &mut m {
        for x in row.iter_mut() {
            *x = rng.unit();
        }
    }
    m
}

/// A random design. Ids and components are drawn from small ranges, so some come twice, and
/// parents are components that may not exist; `acyclic` keeps every parent below its occurrence's
/// component, so that no chain loops.
fn random_design(rng: &mut Rng, acyclic: bool, with_poses: bool) -> Document {
    let n = 1 + rng.below(40);
    let mut occurrences = Vec::new();
    for k in 0..n {
        let id = if rng.below(8) == 0 { 1 + rng.below(n) } else { k + 1 };
        let component = 1 + rng.below(n / 2 + 1);
        let parent = match rng.below(4) {
            0 => 0,
            1 => 100 + rng.below(3),
            _ if acyclic => rng.below(component),
            _ => rng.below(n / 2 + 2),
        };
        occurrences.push(occurrence(id, component, parent, random_transform(rng)));
    }
    let mut doc = Document { occurrences, ..Document::default() };
    if with_poses {
        let ids: Vec<u64> = doc.occurrences.iter().map(|o| o.id).collect();
        let pick = |rng: &mut Rng| ids[rng.below(ids.len() as u64) as usize];
        for _ in 0..1 + rng.below(6) {
            let (top, inner) = (pick(rng), pick(rng));
            let through = if rng.below(3) == 0 { vec![pick(rng)] } else { Vec::new() };
            doc.assembly.poses.push(PlacedPose { occurrence: top, through, inner, transform: random_transform(rng) });
        }
        doc.assembly.order_poses();
    }
    doc
}

fn bits(m: &Mat) -> Vec<u64> {
    m.iter().flatten().map(|x| x.to_bits()).collect()
}

fn same_as_old(doc: &Document) {
    let new = occurrence_worlds(doc);
    assert_eq!(new.len(), doc.occurrences.len());
    for (o, got) in doc.occurrences.iter().zip(&new) {
        assert_eq!(bits(got), bits(&crate::joints::occurrence_world(doc, o.id)), "occurrence {} (component {})", o.id, o.component);
    }
}

#[test]
fn the_worlds_are_those_of_one_search_for_each() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..600 {
        same_as_old(&random_design(&mut rng, round % 2 == 0, round % 3 == 0));
    }
}

#[test]
fn a_long_chain_stops_where_the_old_walk_stopped() {
    // Deeper than either walk goes: 70 nested components, and one that is its own parent.
    let mut rng = Rng(7);
    let mut occurrences: Vec<Occurrence> = (1..=70).map(|k| occurrence(k, k, k - 1, random_transform(&mut rng))).collect();
    occurrences.push(occurrence(71, 71, 71, random_transform(&mut rng)));
    let mut doc = Document { occurrences, ..Document::default() };
    same_as_old(&doc);
    doc.assembly.poses = vec![PlacedPose { occurrence: 3, through: Vec::new(), inner: 70, transform: random_transform(&mut rng) }];
    same_as_old(&doc);
}

#[test]
fn doubles_and_degenerate_transforms_keep_the_first() {
    let mut rng = Rng(11);
    let mut nan = IDENTITY;
    nan[0][0] = f64::NAN;
    let mut inf = IDENTITY;
    inf[1][3] = f64::INFINITY;
    let mut huge = IDENTITY;
    huge[2][2] = 1e300;
    let doc = Document {
        occurrences: vec![
            occurrence(1, 1, 0, random_transform(&mut rng)),
            // The same id and the same component again, placed elsewhere: neither is the first.
            occurrence(1, 1, 5, random_transform(&mut rng)),
            occurrence(2, 2, 1, nan),
            occurrence(3, 3, 2, inf),
            occurrence(4, 4, 3, huge),
            occurrence(5, 4, 1, huge),
            occurrence(6, 6, 9, IDENTITY),
        ],
        ..Document::default()
    };
    same_as_old(&doc);
    same_as_old(&Document::default());
}

/// The occurrences the old walk compared with for every occurrence of `doc`: a search of the
/// design for its id, then one for each parent's component on the way up, as
/// `occurrence_world_as_designed` walks (a search that finds nothing goes through the design).
fn old_comparisons(doc: &Document) -> usize {
    let found = |hit: Option<usize>| hit.map_or(doc.occurrences.len(), |at| at + 1);
    let mut old = 0;
    for o in &doc.occurrences {
        let mut cur = doc.occurrences.iter().position(|x| x.id == o.id);
        old += found(cur);
        for _ in 0..1000 {
            let Some(x) = cur.and_then(|at| doc.occurrences.get(at)) else { break };
            if x.parent == 0 {
                break;
            }
            cur = doc.occurrences.iter().position(|y| y.component == x.parent);
            old += found(cur);
        }
    }
    old
}

/// The steps `occurrence_worlds` takes for `doc`, counted as it runs: one for each occurrence it
/// puts in its lookups, then one for each lookup its walks make.
fn new_steps(doc: &Document) -> usize {
    PASSES.with(|passes| passes.set(0));
    PROBES.with(|probes| probes.set(0));
    occurrence_worlds(doc);
    assert_eq!(PASSES.with(Cell::get), 1, "one set of lookups for the whole design");
    doc.occurrences.len() + PROBES.with(Cell::get)
}

/// `n` occurrences in 3 levels: 20 at the root, 100 in them, the rest in those.
fn three_levels(n: u64) -> Document {
    let mut rng = Rng(5);
    let mut occurrences = Vec::new();
    for id in 1..=n {
        let parent = match id {
            1..=20 => 0,
            21..=120 => 1 + id % 20,
            _ => 21 + id % 100,
        };
        occurrences.push(occurrence(id, id, parent, random_transform(&mut rng)));
    }
    Document { occurrences, ..Document::default() }
}

#[test]
fn the_design_is_searched_once_and_the_steps_drop_by_a_large_factor() {
    let doc = three_levels(1000);
    same_as_old(&doc);
    let (old, new) = (old_comparisons(&doc), new_steps(&doc));
    // One step for each occurrence put in the lookups, then one lookup for each of its 1, 2 or 3
    // levels.
    assert_eq!(new, 1000 + 20 + 2 * 100 + 3 * 880);
    assert!(old > 100 * new, "{old} steps before, {new} after");
}

#[test]
#[ignore = "prints the step counts of the 5000-occurrence design"]
fn bench_three_levels() {
    let doc = three_levels(5000);
    let (old, new) = (old_comparisons(&doc), new_steps(&doc));
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, calls) in [("positions, one call (5000 occurrences, 3 levels)", 1), ("joint.reach, one frame (2 calls)", 2)] {
        let (before, after) = (old * calls, new * calls);
        println!("| {name} | {before} | {after} | {:.0}x |", before as f64 / after as f64);
    }
}
