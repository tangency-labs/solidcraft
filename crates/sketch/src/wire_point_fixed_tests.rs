//! `Sketch::wire_point_fixed` against the scan it replaced (kept below as the reference): the same
//! answer for every point, the same cut at the 4096th point reached, far fewer constraints
//! inspected on a long walk, and no more (and no index) on a short one.

use std::cell::Cell;

use cad_values::Vec3;

use super::*;
use crate::WireSpace;

thread_local! {
    /// Constraints inspected by the new version: its direct scans, then the index's one pass.
    pub(crate) static SCANS: Cell<usize> = const { Cell::new(0) };
    /// Indexes the new version built.
    pub(crate) static INDEXES: Cell<usize> = const { Cell::new(0) };
    static REF_SCANS: Cell<usize> = const { Cell::new(0) };
    static REF_DRAWN: Cell<usize> = const { Cell::new(0) };
}

/// The scan this replaced: every point reached rescans all the constraints and the curves.
fn reference(sk: &Sketch, p: &WirePoint) -> bool {
    let mut joined = vec![p.clone()];
    let mut k = 0;
    while let Some(q) = joined.get(k).cloned() {
        k += 1;
        if k > 4096 {
            break;
        }
        for c in &sk.wire_constraints {
            REF_SCANS.with(|n| n.set(n.get() + 1));
            let undrawn = |w: &WirePoint| {
                REF_DRAWN.with(|n| n.set(n.get() + 1));
                sk.drawn_wire(&w.wire).is_none()
            };
            match &c.kind {
                WireConstraintKind::Fix { p, .. } if *p == q => return true,
                WireConstraintKind::Coincident { a, b } if (*a == q && undrawn(b)) || (*b == q && undrawn(a)) => {
                    return true;
                }
                WireConstraintKind::Coincident { a, b } if *a == q && !joined.contains(b) => joined.push(b.clone()),
                WireConstraintKind::Coincident { a, b } if *b == q && !joined.contains(a) => joined.push(a.clone()),
                _ => {}
            }
        }
    }
    false
}

fn pt(wire: &str, index: usize) -> WirePoint {
    WirePoint { wire: wire.to_string(), index }
}

fn push(sk: &mut Sketch, kind: WireConstraintKind) {
    let id = format!("k{}", sk.wire_constraints.len());
    sk.wire_constraints.push(WireConstraint { id, kind, param: None, driven: false, driven_param: None });
}

fn coincident(sk: &mut Sketch, a: WirePoint, b: WirePoint) {
    push(sk, WireConstraintKind::Coincident { a, b });
}

fn fix(sk: &mut Sketch, p: WirePoint) {
    push(sk, WireConstraintKind::Fix { p, at: Vec3::new(0.0, 0.0, 0.0), exprs: None });
}

fn drawn(sk: &mut Sketch, n: usize) -> Vec<String> {
    (0..n).map(|i| sk.add_drawn_wire_in(&[Vec3::new(i as f64, 0.0, 0.0), Vec3::new(i as f64, 1.0, 0.0)], WireSpace::Component).unwrap()).collect()
}

/// Both answers for `p`, which must agree.
fn same(sk: &Sketch, p: &WirePoint) -> bool {
    let (new, old) = (sk.wire_point_fixed(p), reference(sk, p));
    assert_eq!(new, old, "{p:?}");
    new
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// A sketch of `n` drawn curves, some turned into linked or empty ones, and `m` random constraints
/// among their points and those of a curve that does not exist.
fn random_sketch(rng: &mut Rng, n: usize, m: usize) -> (Sketch, Vec<WirePoint>) {
    let mut sk = Sketch::new();
    let mut ids = drawn(&mut sk, n);
    for w in &mut sk.wires {
        match rng.below(6) {
            0 => w.link = Some("elsewhere".into()),
            1 => w.fit.clear(),
            _ => {}
        }
    }
    ids.push("ghost".into());
    let pool: Vec<WirePoint> = ids.iter().flat_map(|w| (0..2).map(|i| pt(w, i))).collect();
    for _ in 0..m {
        let (a, b) = (pool[rng.below(pool.len())].clone(), pool[rng.below(pool.len())].clone());
        match rng.below(10) {
            0 => fix(&mut sk, a),
            1 => push(&mut sk, WireConstraintKind::AlongAxis { line: a.wire, axis: Axis::X }),
            _ => coincident(&mut sk, a, b),
        }
    }
    (sk, pool)
}

#[test]
fn random_sketches_agree_with_the_scan_for_every_point() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut fixed, mut loose) = (0, 0);
    for _ in 0..400 {
        let (n, m) = (1 + rng.below(8), rng.below(14));
        let (sk, mut pool) = random_sketch(&mut rng, n, m);
        pool.push(pt("absent", 7));
        for p in &pool {
            if same(&sk, p) {
                fixed += 1;
            } else {
                loose += 1;
            }
        }
    }
    assert!(fixed > 50 && loose > 50, "{fixed} fixed, {loose} loose");
}

#[test]
fn edge_cases_agree() {
    let mut sk = Sketch::new();
    let ids = drawn(&mut sk, 3);
    let (a, b, c) = (&ids[0], &ids[1], &ids[2]);
    // No constraints: nothing is fixed, even a point of a curve that does not exist.
    assert!(!same(&sk, &pt(a, 0)) && !same(&sk, &pt("absent", 0)));
    // A point fixed itself, one joined to it, one joined twice (duplicates), one joined to itself.
    fix(&mut sk, pt(a, 0));
    coincident(&mut sk, pt(a, 0), pt(b, 0));
    coincident(&mut sk, pt(b, 0), pt(a, 0));
    coincident(&mut sk, pt(b, 0), pt(b, 0));
    coincident(&mut sk, pt(c, 1), pt(c, 1));
    assert!(same(&sk, &pt(a, 0)) && same(&sk, &pt(b, 0)));
    assert!(!same(&sk, &pt(c, 1)) && !same(&sk, &pt(c, 0)));
    // Joined to geometry that is not a drawn curve: a missing one, a linked one, an empty one.
    coincident(&mut sk, pt(c, 0), pt("absent", 0));
    assert!(same(&sk, &pt(c, 0)) && same(&sk, &pt("absent", 0)));
    for (i, how) in [0, 1].into_iter().enumerate() {
        let mut sk = Sketch::new();
        let ids = drawn(&mut sk, 2);
        coincident(&mut sk, pt(&ids[0], 1), pt(&ids[1], 0));
        assert!(!same(&sk, &pt(&ids[0], 1)), "{i}");
        match how {
            0 => sk.wires[1].link = Some(ids[0].clone()),
            _ => sk.wires[1].fit.clear(),
        }
        assert!(same(&sk, &pt(&ids[0], 1)) && same(&sk, &pt(&ids[1], 0)), "{i}");
    }
}

/// A chain of `n` points on one drawn curve, joined in order, fixed at `at` when given.
fn chain(n: usize, at: Option<usize>) -> Sketch {
    let mut sk = Sketch::new();
    let ids = drawn(&mut sk, 1);
    for i in 1..n {
        coincident(&mut sk, pt(&ids[0], i - 1), pt(&ids[0], i));
    }
    if let Some(i) = at {
        fix(&mut sk, pt(&ids[0], i));
    }
    sk
}

#[test]
fn the_cap_cuts_at_the_same_point_of_the_walk() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // Point `i` of a chain is popped as the (i + 1)th: found up to the 4096th pop, not after.
    // Walked from the middle the two ends alternate, so the cap cuts both sides together.
    let sk9000 = chain(9000, Some(0));
    let start9000 = sk9000.wires[0].id.clone();
    let indices = [4200_usize, 4097, 4096, 4095, 4094, 1, 0];
    let total_tasks = indices.len() + 2;
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(total_tasks);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let indices = &indices;
            let sk9000 = &sk9000;
            let start9000 = &start9000;
            handles.push(scope.spawn(move || {
                loop {
                    let task = next.fetch_add(1, Ordering::Relaxed);
                    if task >= total_tasks {
                        break;
                    }
                    if task == 0 {
                        assert!(!same(sk9000, &pt(start9000, 4500)));
                    } else if task == 1 {
                        assert!(same(sk9000, &pt(start9000, 2000)));
                    } else {
                        let i = indices[task - 2];
                        let sk = chain(4300, Some(i));
                        let start = sk.wires[0].id.clone();
                        assert_eq!(same(&sk, &pt(&start, 0)), i <= 4095, "fixed at {i}");
                    }
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn random_graphs_larger_than_the_cap_agree() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let mut graphs: Vec<(Sketch, String, [usize; 3])> = Vec::with_capacity(4);
    for round in 0..4 {
        let mut sk = Sketch::new();
        let ids = drawn(&mut sk, 1);
        let n = 5000;
        for i in 1..n {
            let j = if round % 2 == 0 { i - 1 - rng.below(i.min(3)) } else { rng.below(i) };
            coincident(&mut sk, pt(&ids[0], i), pt(&ids[0], j));
        }
        fix(&mut sk, pt(&ids[0], rng.below(n)));
        let probes = [rng.below(n), rng.below(n), rng.below(n)];
        graphs.push((sk, ids[0].clone(), probes));
    }
    let total_tasks = graphs.len() * 3;
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(total_tasks);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let graphs = &graphs;
            handles.push(scope.spawn(move || {
                loop {
                    let task = next.fetch_add(1, Ordering::Relaxed);
                    if task >= total_tasks {
                        break;
                    }
                    let (sk, id, probes) = &graphs[task / 3];
                    same(sk, &pt(id, probes[task % 3]));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// What one call took both ways.
#[derive(Debug)]
struct Counts {
    fixed: bool,
    /// Constraints inspected by the old scan, and its curve lookups.
    old: usize,
    old_drawn: usize,
    /// Constraints inspected by the new version, and the indexes it built.
    new: usize,
    indexes: usize,
}

fn counted(sk: &Sketch, p: &WirePoint) -> Counts {
    for key in [&SCANS, &INDEXES, &REF_SCANS, &REF_DRAWN] {
        key.with(|n| n.set(0));
    }
    let fixed = same(sk, p);
    let get = |key: &'static std::thread::LocalKey<Cell<usize>>| key.with(Cell::get);
    Counts { fixed, old: get(&REF_SCANS), old_drawn: get(&REF_DRAWN), new: get(&SCANS), indexes: get(&INDEXES) }
}

#[test]
fn short_walks_build_no_index_and_inspect_what_the_scan_did() {
    // A chain of forty points first, so that every scan has constraints to go through.
    let mut sk = chain(40, None);
    let ids = drawn(&mut sk, 4);
    let (a, b, c, d) = (&ids[0], &ids[1], &ids[2], &ids[3]);
    fix(&mut sk, pt(a, 1));
    coincident(&mut sk, pt(b, 0), pt(c, 1));
    coincident(&mut sk, pt(d, 0), pt(a, 1));
    for _ in 0..5 {
        push(&mut sk, WireConstraintKind::AlongAxis { line: a.clone(), axis: Axis::X });
    }
    let cases = [
        ("fixed directly", pt(a, 1), true),
        ("joined to nothing", pt(a, 0), false),
        ("on no curve", pt("absent", 0), false),
        ("joined to one loose point", pt(b, 0), false),
        ("joined to a fixed point", pt(d, 0), true),
    ];
    for (what, p, want) in cases {
        let n = counted(&sk, &p);
        assert_eq!(n.fixed, want, "{what}");
        assert_eq!((n.new, n.indexes), (n.old, 0), "{what}");
    }
    // A walk longer than the direct scans indexes the constraints once.
    let n = counted(&sk, &pt(&sk.wires[0].id, 0));
    assert!(!n.fixed && n.indexes == 1 && n.new < n.old, "{n:?}");
}

#[test]
fn a_curve_id_given_twice_is_drawn_when_either_copy_is() {
    // Which copy is linked; the point joined to the twin reached directly or through the index;
    // the twin on either side of the coincidence.
    for (first, second) in [(true, false), (false, true), (true, true)] {
        for long in [false, true] {
            for swap in [false, true] {
                let len = if long { 40 } else { 1 };
                let mut sk = chain(len, None);
                let id = sk.wires[0].id.clone();
                let twin = drawn(&mut sk, 1).remove(0);
                sk.wires.push(sk.wires[1].clone());
                for (w, linked) in sk.wires[1..].iter_mut().zip([first, second]) {
                    if linked {
                        w.link = Some(id.clone());
                    }
                }
                let (end, other) = (pt(&id, len - 1), pt(&twin, 0));
                if swap {
                    coincident(&mut sk, other, end);
                } else {
                    coincident(&mut sk, end, other);
                }
                let what = format!("linked {first} {second}, long {long}, swapped {swap}");
                let n = counted(&sk, &pt(&id, 0));
                assert_eq!(n.fixed, first && second, "{what}");
                assert_eq!(n.indexes, usize::from(long), "{what}");
                assert_eq!(same(&sk, &pt(&twin, 0)), first && second, "{what}");
            }
        }
    }
}

/// `n` points joined in a chain on its first curve, fixed at the far end, beside `n` more curves.
fn bench_sketch(n: usize) -> Sketch {
    let mut sk = chain(n, Some(n - 1));
    drawn(&mut sk, n);
    sk
}

#[test]
fn far_fewer_constraints_are_inspected() {
    let n = 2000;
    let sk = bench_sketch(n);
    let c = counted(&sk, &pt(&sk.wires[0].id, 0));
    assert!(c.fixed);
    // The direct scans, then the index's one pass.
    assert_eq!((c.new, c.indexes), ((Sketch::WIRE_WALK_DIRECT + 1) * n, 1));
    assert!(c.old >= 100 * c.new, "{c:?}");
}

#[test]
#[ignore = "prints the counts before and after"]
fn bench_counts() {
    for n in [100, 400, 1600, 4000] {
        let sk = bench_sketch(n);
        let (wire, lone) = (&sk.wires[0].id, &sk.wires[1].id);
        for (what, p) in [("far end fixed", pt(wire, 0)), ("fixed directly", pt(wire, n - 1)), ("joined to nothing", pt(lone, 0))] {
            let Counts { old, old_drawn, new, indexes, .. } = counted(&sk, &p);
            println!("{n} points and {n} curves, {what}: constraints inspected {old} -> {new}, curve lookups {old_drawn} -> {indexes} index");
        }
    }
}
