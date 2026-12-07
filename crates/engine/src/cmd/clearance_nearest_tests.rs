//! `nearest_lists` meeting each subject's candidates from a box tree, against the original kept
//! below, which listed and sorted every body for every subject and looked each one up in `known`
//! for every subject in every round.
//!
//! `nearest_lists_bench` (ignored; run with `--ignored --nocapture`) prints the bodies each one
//! looks at, and the entries its neighbour reads go through, on grids of bodies.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use cad_values::Vec3;
use solidcraft_geom::Aabb3;
use solidcraft_geom::mesh_distance::box_gap;

use super::nearest_lists;

thread_local! {
    /// Bodies the candidate lists look at (an `allowed` test each), and the entries the reads of
    /// a subject's measured neighbours go through, on this thread.
    pub(super) static LISTED: Cell<usize> = const { Cell::new(0) };
    pub(super) static SCANNED: Cell<usize> = const { Cell::new(0) };
    static OLD_LISTED: Cell<usize> = const { Cell::new(0) };
    static OLD_SCANNED: Cell<usize> = const { Cell::new(0) };
}

fn bump(c: &'static std::thread::LocalKey<Cell<usize>>) {
    c.with(|c| c.set(c.get() + 1));
}

/// The original, with the same counters.
fn nearest_lists_old(
    subjects: &[usize],
    n: usize,
    count: usize,
    boxes: &[Aabb3],
    allowed: &dyn Fn(usize, usize) -> bool,
    known: &mut HashMap<(usize, usize), f64>,
    mut measure: impl FnMut(&[(usize, usize)]) -> Vec<solidcraft_kernel::Result<Option<f64>>>,
) -> BTreeMap<usize, Vec<(usize, f64)>> {
    let key = |i: usize, j: usize| (i.min(j), i.max(j));
    let gap_of = |i: usize, j: usize| match (boxes.get(i), boxes.get(j)) {
        (Some(a), Some(b)) => box_gap(a, b),
        _ => f64::INFINITY,
    };
    // Each subject's candidates, by box gap.
    let mut order: BTreeMap<usize, (Vec<(f64, usize)>, usize)> = BTreeMap::new();
    for &i in subjects {
        let mut c: Vec<(f64, usize)> =
            (0..n).inspect(|_| bump(&OLD_LISTED)).filter(|&j| allowed(i, j)).map(|j| (gap_of(i, j), j)).filter(|(g, _)| g.is_finite()).collect();
        c.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        order.insert(i, (c, 0));
    }
    let mut failed: HashSet<(usize, usize)> = HashSet::new();
    let measured = |known: &HashMap<(usize, usize), f64>, i: usize, c: &[(f64, usize)]| -> Vec<(usize, f64)> {
        let mut l: Vec<(usize, f64)> =
            c.iter().inspect(|_| bump(&OLD_SCANNED)).filter_map(|&(_, j)| known.get(&key(i, j)).map(|d| (j, *d))).collect();
        l.sort_by(|x, y| x.1.total_cmp(&y.1).then(x.0.cmp(&y.0)));
        l
    };
    // Each round measures, for every subject not settled yet, the next `count` candidates.
    for _ in 0..n.max(1) {
        let mut todo: Vec<(usize, usize)> = Vec::new();
        let mut todo_set: HashSet<(usize, usize)> = HashSet::new();
        for (&i, (c, next)) in order.iter_mut() {
            let have = measured(known, i, c);
            let mut added = 0;
            while let Some(&(g, j)) = c.get(*next) {
                let bound = if have.len() >= count { have.get(count - 1).map_or(f64::INFINITY, |x| x.1) } else { f64::INFINITY };
                if g > bound || added >= count {
                    break;
                }
                *next += 1;
                let k = key(i, j);
                if !known.contains_key(&k) && !failed.contains(&k) && todo_set.insert(k) {
                    todo.push(k);
                    added += 1;
                }
            }
        }
        if todo.is_empty() {
            break;
        }
        for (k, r) in todo.iter().zip(measure(&todo)) {
            match r {
                Ok(Some(d)) => {
                    known.insert(*k, d);
                }
                _ => {
                    failed.insert(*k);
                }
            }
        }
    }
    order.iter().map(|(&i, (c, _))| (i, measured(known, i, c).into_iter().take(count).collect())).collect()
}

/// A small fixed-seed generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

/// A hash of a pair and a seed, for pair rules that do not depend on call order.
fn mix(a: usize, b: usize, seed: u64) -> u64 {
    let mut r = Rng((a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ seed ^ 1);
    r.next_u64();
    r.next_u64()
}

fn bx(min: [f64; 3], max: [f64; 3]) -> Aabb3 {
    Aabb3 { min: Vec3::new(min[0], min[1], min[2]), max: Vec3::new(max[0], max[1], max[2]) }
}

/// One call's inputs: the pairs' rules come from the seeds.
struct Case {
    subjects: Vec<usize>,
    n: usize,
    count: usize,
    boxes: Vec<Aabb3>,
    known: HashMap<(usize, usize), f64>,
    /// `allowed` refuses one pair in this many (0: none), and pairs a body with itself or not.
    refuse_one_in: u64,
    self_pairs: bool,
    /// Measurements fail (`Err` or `Ok(None)`) one in this many times (0: never), give NaN one in
    /// this many times (0: never), else the box gap plus a quarter-step offset (ties).
    fail_one_in: u64,
    nan_one_in: u64,
    seed: u64,
}

/// What one call gave: the lists, every `measure` batch and the final `known`, floats as bits.
type Seen = (Vec<(usize, Vec<(usize, u64)>)>, Vec<Vec<(usize, usize)>>, Vec<((usize, usize), u64)>);

fn call(case: &Case, new: bool) -> Seen {
    let seed = case.seed;
    let allowed = |i: usize, j: usize| {
        if i == j && !case.self_pairs {
            return false;
        }
        case.refuse_one_in == 0 || !mix(i.min(j), i.max(j), seed).is_multiple_of(case.refuse_one_in)
    };
    let batches = RefCell::new(Vec::<Vec<(usize, usize)>>::new());
    let measure = |pairs: &[(usize, usize)]| -> Vec<solidcraft_kernel::Result<Option<f64>>> {
        batches.borrow_mut().push(pairs.to_vec());
        pairs
            .iter()
            .map(|&(a, b)| {
                let h = mix(a, b, seed ^ 0xA5A5);
                if case.fail_one_in > 0 && h.is_multiple_of(case.fail_one_in) {
                    return if h.is_multiple_of(2) { Err(solidcraft_kernel::KernelError::Failed("no distance".into())) } else { Ok(None) };
                }
                if case.nan_one_in > 0 && (h >> 8).is_multiple_of(case.nan_one_in) {
                    return Ok(Some(f64::NAN));
                }
                let gap = match (case.boxes.get(a), case.boxes.get(b)) {
                    (Some(x), Some(y)) => box_gap(x, y),
                    _ => f64::INFINITY,
                };
                Ok(Some(gap + ((h >> 16) % 4) as f64 * 0.25))
            })
            .collect()
    };
    let mut known = case.known.clone();
    let lists = if new {
        nearest_lists(&case.subjects, case.n, case.count, &case.boxes, &allowed, &mut known, measure)
    } else {
        nearest_lists_old(&case.subjects, case.n, case.count, &case.boxes, &allowed, &mut known, measure)
    };
    let lists: Vec<(usize, Vec<(usize, u64)>)> =
        lists.into_iter().map(|(i, l)| (i, l.into_iter().map(|(j, d)| (j, d.to_bits())).collect())).collect();
    let mut known: Vec<((usize, usize), u64)> = known.into_iter().map(|(k, d)| (k, d.to_bits())).collect();
    known.sort_unstable();
    (lists, batches.into_inner(), known)
}

/// The counters `f` moved: (new listed, new scanned, old listed, old scanned).
fn counted(f: impl FnOnce()) -> [usize; 4] {
    let all = [&LISTED, &SCANNED, &OLD_LISTED, &OLD_SCANNED];
    all.iter().for_each(|c| c.with(|c| c.set(0)));
    f();
    all.map(|c| c.with(Cell::get))
}

fn check(case: &Case, what: &str) -> [usize; 4] {
    counted(|| assert_eq!(call(case, true), call(case, false), "{what}"))
}

/// A random case: boxes on a coarse grid (duplicates, touching boxes, points), some empty, NaN or
/// missing, subjects repeated or out of range, distances already known (some keyed the wrong way
/// round, on a body itself, or out of range).
fn random_case(rng: &mut Rng, wild: bool) -> Case {
    let n = rng.below(40);
    let len = match rng.below(4) {
        0 => n.saturating_sub(rng.below(4)),
        1 => n + rng.below(3),
        _ => n,
    };
    let coord = |rng: &mut Rng| rng.below(24) as f64 * 0.5;
    let mut boxes: Vec<Aabb3> = Vec::new();
    for k in 0..len {
        let b = match rng.below(12) {
            0 => Aabb3::EMPTY,
            1 => bx([f64::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]),
            2 if k > 0 => boxes.get(rng.below(k)).copied().unwrap_or(Aabb3::EMPTY),
            _ => {
                let lo = [coord(rng), coord(rng), coord(rng)];
                let hi = lo.map(|v| v + rng.below(5) as f64 * 0.5);
                bx(lo, hi)
            }
        };
        boxes.push(b);
    }
    if wild && len > 0 {
        let at = rng.below(len);
        let far = [1e300, f64::INFINITY, -1e200, 2e150][rng.below(4)];
        if let Some(b) = boxes.get_mut(at) {
            *b = if rng.chance(2) { bx([far, 0.0, 0.0], [far, 1.0, 1.0]) } else { bx([-1.0, -1.0, -1.0], [far.abs(), 1.0, 1.0]) };
        }
    }
    let mut subjects: Vec<usize> = (0..n + 2).filter(|_| rng.chance(2)).collect();
    if let Some(&first) = subjects.first() {
        subjects.push(first);
    }
    let mut known = HashMap::new();
    for _ in 0..rng.below(2 * n + 1) {
        let (a, b) = (rng.below(n + 2), rng.below(n + 2));
        let k = if rng.chance(8) { (a.max(b), a.min(b)) } else { (a.min(b), a.max(b)) };
        known.insert(k, rng.below(16) as f64 * 0.5);
    }
    Case {
        subjects,
        n,
        count: 1 + rng.below(4),
        boxes,
        known,
        refuse_one_in: [0, 3, 7][rng.below(3)],
        self_pairs: rng.chance(6),
        fail_one_in: [0, 4, 9][rng.below(3)],
        nan_one_in: if rng.chance(5) { 5 } else { 0 },
        seed: rng.next_u64(),
    }
}

#[test]
fn random_calls_match_the_original() {
    let mut rng = Rng(0x5EED_2812_5000_0001);
    for k in 0..600 {
        let case = random_case(&mut rng, false);
        check(&case, &format!("case {k}"));
    }
}

#[test]
fn boxes_too_large_or_not_finite_match_the_original_through_one_leaf() {
    let mut rng = Rng(0x5EED_2812_5000_0002);
    for k in 0..300 {
        let case = random_case(&mut rng, true);
        check(&case, &format!("wild case {k}"));
    }
    // A box past the limit: every subject's single leaf lists every body, as the original did.
    let mut boxes: Vec<Aabb3> = (0..6).map(|k| bx([k as f64 * 2.0, 0.0, 0.0], [k as f64 * 2.0 + 1.0, 1.0, 1.0])).collect();
    boxes.push(bx([1e300, 0.0, 0.0], [1e300, 1.0, 1.0]));
    let case = Case {
        subjects: (0..7).collect(),
        n: 7,
        count: 2,
        boxes,
        known: HashMap::new(),
        refuse_one_in: 0,
        self_pairs: false,
        fail_one_in: 0,
        nan_one_in: 0,
        seed: 1,
    };
    let [listed, _, old_listed, _] = check(&case, "a box at 1e300");
    assert_eq!(listed, old_listed);
}

#[test]
fn edge_cases_match_the_original() {
    let unit = |x: f64| bx([x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]);
    let base = |boxes: Vec<Aabb3>, count: usize| Case {
        subjects: (0..boxes.len()).collect(),
        n: boxes.len(),
        count,
        boxes,
        known: HashMap::new(),
        refuse_one_in: 0,
        self_pairs: false,
        fail_one_in: 0,
        nan_one_in: 0,
        seed: 7,
    };
    // Nothing at all, no subjects, one body.
    check(&base(Vec::new(), 2), "no bodies");
    check(&Case { subjects: Vec::new(), ..base(vec![unit(0.0), unit(2.0)], 1) }, "no subjects");
    check(&base(vec![unit(0.0)], 3), "one body");
    // Every box the same (every gap 0, ties by body), and boxes touching (gap exactly 0).
    check(&base(vec![unit(0.0); 30], 3), "identical boxes");
    check(&base((0..30).map(|k| unit(k as f64)).collect(), 2), "touching boxes");
    check(&base((0..30).map(|k| unit((k % 3) as f64 * 1.5)).collect(), 4), "three stacks");
    // Points, and more neighbours asked for than there are bodies.
    let points: Vec<Aabb3> = (0..20).map(|k| bx([k as f64, 0.0, 0.0], [k as f64, 0.0, 0.0])).collect();
    check(&base(points.clone(), 25), "points, count above n");
    // Every measurement failing, or NaN, or bodies paired with themselves.
    check(&Case { fail_one_in: 1, ..base(points.clone(), 2) }, "every measurement fails");
    check(&Case { nan_one_in: 1, ..base(points.clone(), 2) }, "every distance NaN");
    check(&Case { self_pairs: true, ..base(points, 2) }, "self pairs");
    // Empty, NaN and missing boxes, subjects beyond `n`, and `known` keyed both ways.
    let mut odd = vec![unit(0.0), Aabb3::EMPTY, unit(3.0), bx([f64::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]), unit(6.0)];
    let mut known = HashMap::new();
    known.insert((0, 2), 2.0);
    known.insert((4, 2), 0.5);
    known.insert((2, 2), 0.0);
    known.insert((0, 9), 0.0);
    let case = Case { subjects: vec![4, 0, 2, 1, 3, 9, 0], n: 5, known: known.clone(), ..base(odd.clone(), 2) };
    check(&case, "odd boxes");
    odd.truncate(3);
    check(&Case { n: 5, known, ..base(odd, 2) }, "fewer boxes than bodies");
    // Infinite and huge boxes.
    let wild = vec![unit(0.0), bx([f64::NEG_INFINITY, 0.0, 0.0], [f64::INFINITY, 1.0, 1.0]), unit(4.0), bx([1e200, 0.0, 0.0], [1e200, 1.0, 1.0])];
    check(&base(wild, 2), "infinite and huge boxes");
}

/// The four-body example of `nearest_lists_deduplicates_shared_candidates_in_each_round`.
#[test]
fn four_bodies_in_a_row_give_the_same_lists_and_batches() {
    let boxes: Vec<Aabb3> = [0.0, 2.0, 5.0, 9.0].iter().map(|&x| bx([x, 0.0, 0.0], [x + 1.0, 1.0, 1.0])).collect();
    let case = Case {
        subjects: vec![0, 1, 2, 3],
        n: 4,
        count: 2,
        boxes,
        known: HashMap::new(),
        refuse_one_in: 0,
        self_pairs: false,
        fail_one_in: 0,
        nan_one_in: 0,
        seed: 3,
    };
    check(&case, "four in a row");
}

/// A grid of `side.0 × side.1 × side.2` unit cubes two apart, every body a subject, with the
/// distances already known that `inspect.clearance` would have measured for a clearance of
/// `clearance` (pairs whose boxes, grown by half of it each, meet).
fn grid(side: [usize; 3], count: usize, clearance: f64) -> Case {
    let mut boxes = Vec::new();
    for x in 0..side[0] {
        for y in 0..side[1] {
            for z in 0..side[2] {
                let lo = [x as f64 * 2.0, y as f64 * 2.0, z as f64 * 2.0];
                boxes.push(bx(lo, lo.map(|v| v + 1.0)));
            }
        }
    }
    let n = boxes.len();
    let mut known = HashMap::new();
    for i in 0..n {
        for j in i + 1..n {
            if let (Some(a), Some(b)) = (boxes.get(i), boxes.get(j))
                && box_gap(a, b) <= clearance
            {
                known.insert((i, j), box_gap(a, b));
            }
        }
    }
    Case { subjects: (0..n).collect(), n, count, boxes, known, refuse_one_in: 0, self_pairs: false, fail_one_in: 0, nan_one_in: 0, seed: 11 }
}

/// The bodies looked at and the neighbour reads fall by a large factor on a 1000-body grid.
#[test]
fn a_grid_of_bodies_looks_at_far_fewer_bodies() {
    let [listed, scanned, old_listed, old_scanned] = check(&grid([10, 10, 10], 3, 0.0), "grid");
    assert_eq!(old_listed, 1000 * 1000);
    assert!(listed * 5 <= old_listed, "listed {listed} of {old_listed}");
    assert!(scanned * 20 <= old_scanned, "scanned {scanned} of {old_scanned}");
}

#[test]
#[ignore = "bench: prints the counts before and after"]
fn nearest_lists_bench() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let scenarios = [
        ("grid 10x10x10, 3 nearest", grid([10, 10, 10], 3, 0.0)),
        ("grid 20x10x10, 1 nearest", grid([20, 10, 10], 1, 0.0)),
        ("grid 20x10x10, 5 nearest, clearance 1", grid([20, 10, 10], 5, 1.0)),
        ("grid 20x15x10, 3 nearest", grid([20, 15, 10], 3, 0.0)),
    ];
    for (name, case) in &scenarios {
        let [listed, scanned, old_listed, old_scanned] = check(case, name);
        for (what, before, after) in [("bodies listed", old_listed, listed), ("neighbour reads", old_scanned, scanned)] {
            println!("| {name}: {what} | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
        }
    }
}
