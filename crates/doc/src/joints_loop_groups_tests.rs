//! `loop_groups` against the grouping it replaced (#27953): the same groups in the same order, the
//! same closing joints in each in the same order, and the same sets, on random loops and random
//! assemblies; and the work it saves, counted.

use super::*;
use std::cell::Cell;

thread_local! {
    /// Values `group_loops` looked up, and closing joints and set elements it gathered into groups.
    pub(super) static PROBES: Cell<usize> = const { Cell::new(0) };
    pub(super) static COPIES: Cell<usize> = const { Cell::new(0) };
    /// Groups the grouping before tested a loop against, and closing joints and set elements it
    /// copied from the groups a loop joined.
    static TESTS_BEFORE: Cell<usize> = const { Cell::new(0) };
    static COPIES_BEFORE: Cell<usize> = const { Cell::new(0) };
}

type Loop = (u64, BTreeSet<u64>, BTreeSet<(u64, usize)>);

/// `loop_groups` before #27953, as it was but for its counters: each loop tested against every
/// group so far, and the groups it joins copied into it.
fn loop_groups_before(tree: &Tree, closing: &[u64], asm: &Assembly, linked: &BTreeSet<(u64, usize)>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for id in closing {
        let Some((mut around, mut touches)) = one_loop(tree, *id, asm, linked) else { continue };
        let mut members = vec![*id];
        groups.retain(|(c, a, t)| {
            TESTS_BEFORE.with(|n| n.set(n.get() + 1));
            if t.is_disjoint(&touches) {
                return true;
            }
            COPIES_BEFORE.with(|n| n.set(n.get() + c.len() + a.len() + t.len()));
            members.extend(c.iter().copied());
            around.extend(a.iter().copied());
            touches.extend(t.iter().copied());
            false
        });
        groups.push((members, around, touches));
    }
    groups
}

/// The same grouping over loops already made (`one_loop` reads nothing the grouping changes).
fn group_loops_before(loops: Vec<Loop>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (id, mut around, mut touches) in loops {
        let mut members = vec![id];
        groups.retain(|(c, a, t)| {
            if t.is_disjoint(&touches) {
                return true;
            }
            members.extend(c.iter().copied());
            around.extend(a.iter().copied());
            touches.extend(t.iter().copied());
            false
        });
        groups.push((members, around, touches));
    }
    groups
}

/// SplitMix64, seeded: the same numbers on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0 to `n` - 1 (0 for 0).
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

/// `n` loops over `universe` joints: closing joints that repeat, and up to 4 values each (none for
/// some), the fewer joints the more they share.
fn random_loops(rng: &mut Rng, n: usize, universe: u64) -> Vec<Loop> {
    let mut loops = Vec::new();
    for _ in 0..n {
        let id = rng.below(n as u64 / 2 + 1);
        let mut around = BTreeSet::new();
        for _ in 0..rng.below(4) {
            around.insert(rng.below(universe));
        }
        let mut touches = BTreeSet::new();
        for _ in 0..rng.below(5) {
            touches.insert((rng.below(universe), rng.below(3) as usize));
        }
        loops.push((id, around, touches));
    }
    loops
}

/// Loops of closing joint `id` touching joint values `touches` (joint `id` + 100 around each).
fn loops_of(spec: &[(u64, &[(u64, usize)])]) -> Vec<Loop> {
    spec.iter().map(|(id, touches)| (*id, BTreeSet::from([*id + 100]), touches.iter().copied().collect())).collect()
}

type Built = (Assembly, BTreeMap<u64, (u64, u64, bool)>, Vec<u64>, Vec<u64>);

/// The tree the solver would place `built`'s occurrences along (no joint frames: grouping reads
/// only the joints and the tree's paths).
fn tree_of(built: &Built) -> Tree<'_> {
    let (asm, parent, order, _) = built;
    Tree {
        joints: asm.joints.iter().map(|j| (j.id, j)).collect(),
        frames: BTreeMap::new(),
        fixed: BTreeMap::from([(0, IDENTITY)]),
        parent: parent.clone(),
        order: order.clone(),
    }
}

/// Revolute joints: joint `k` (from 1) places occurrence `k` from occurrence `from[k - 1]`, and
/// closing joints after them join the occurrence pairs `between`. No motion links.
fn revolutes(from: &[u64], between: &[(u64, u64)]) -> Built {
    let placed = from.len() as u64;
    let mut asm = super::tests::chain(placed + between.len() as u64, 0.0);
    asm.links.clear();
    let mut parent = BTreeMap::new();
    for (j, &f) in asm.joints.iter_mut().zip(from) {
        parent.insert(j.id, (f, j.id, true));
        (j.a.occurrence, j.b.occurrence) = (f, j.id);
    }
    for (j, &(a, b)) in asm.joints.iter_mut().skip(from.len()).zip(between) {
        (j.a.occurrence, j.b.occurrence) = (a, b);
    }
    (asm, parent, (1..=placed).collect(), (placed + 1..=placed + between.len() as u64).collect())
}

/// A frame of `n` profiles: each placed from the base and held to it by a joint of its own, so
/// every loop is a group of its own.
fn frame(n: u64) -> Built {
    revolutes(&vec![0; n as usize], &(1..=n).map(|k| (k, 0)).collect::<Vec<_>>())
}

/// A chain of hinged parts, each part also joined to the one two along it: each loop shares a
/// hinge with the next, so they all make one group, joined one loop at a time.
fn ring(n: u64) -> Built {
    revolutes(&(0..n + 2).collect::<Vec<_>>(), &(1..=n).map(|k| (k, k + 2)).collect::<Vec<_>>())
}

/// `placed` occurrences, each placed from an earlier one (or the fixed base, 0) by a joint of a
/// random kind (rigid ones have no values), `closing` more joints between random occurrences
/// (some between an occurrence and itself, some to one that isn't placed), `links` random motion
/// links (some from or to values a joint doesn't have, or joints that don't exist), and the
/// closing joints in a random order, some twice, with one that doesn't exist.
fn random_assembly(rng: &mut Rng, placed: u64, closing: u64, links: usize) -> Built {
    const KINDS: [JointKind; 7] =
        [JointKind::Rigid, JointKind::Revolute, JointKind::Slider, JointKind::Cylindrical, JointKind::Planar, JointKind::Ball, JointKind::Revolute];
    let mut asm = super::tests::chain(placed + closing, 0.0);
    let template = asm.links.first().cloned();
    let mut parent = BTreeMap::new();
    for j in asm.joints.iter_mut() {
        j.kind = KINDS[rng.below(KINDS.len() as u64) as usize];
        if j.id <= placed {
            let from = rng.below(j.id);
            parent.insert(j.id, (from, j.id, rng.below(2) == 0));
            (j.a.occurrence, j.b.occurrence) = (from, j.id);
        } else {
            (j.a.occurrence, j.b.occurrence) = (rng.below(placed + 2), rng.below(placed + 2));
        }
    }
    asm.links.clear();
    if let Some(t) = template {
        let joints = placed + closing + 2;
        for _ in 0..links {
            let (a, ia, b, ib) = (rng.below(joints), rng.below(4) as usize, rng.below(joints), rng.below(4) as usize);
            asm.links.push(MotionLink { a, ia, b, ib, ..t.clone() });
        }
    }
    let mut ids: Vec<u64> = (placed + 1..=placed + closing).collect();
    for _ in 0..closing / 8 {
        ids.push(placed + 1 + rng.below(closing.max(1)));
    }
    ids.push(placed + closing + 50);
    for k in (1..ids.len()).rev() {
        ids.swap(k, rng.below(k as u64 + 1) as usize);
    }
    (asm, parent, (1..=placed).collect(), ids)
}

/// The grouping of `built`'s loops before and after, checked to be the same: the work before
/// (groups tested, values copied) and after (values looked up, values gathered).
fn work(built: &Built) -> ((usize, usize), (usize, usize)) {
    let tree = tree_of(built);
    let (asm, _, _, closing) = built;
    let linked = set_values(asm);
    for counter in [&TESTS_BEFORE, &COPIES_BEFORE, &PROBES, &COPIES] {
        counter.with(|n| n.set(0));
    }
    let before = loop_groups_before(&tree, closing, asm, &linked);
    let after = loop_groups(&tree, closing, asm, &linked);
    assert_eq!(after, before);
    let count = |c: &'static std::thread::LocalKey<Cell<usize>>| c.with(Cell::get);
    ((count(&TESTS_BEFORE), count(&COPIES_BEFORE)), (count(&PROBES), count(&COPIES)))
}

/// Random loops, few to many and sharing few to many values, group as before: same groups in the
/// same order, same closing joints in each in the same order, same sets.
#[test]
fn random_loops_group_as_before() {
    let mut rng = Rng(27953);
    for trial in 0..600 {
        let n = rng.below(if trial % 20 == 0 { 400 } else { 40 }) as usize;
        let universe = 1 + rng.below(3 * n as u64 + 1);
        let loops = random_loops(&mut rng, n, universe);
        assert_eq!(group_loops(loops.clone()), group_loops_before(loops), "trial {trial}");
    }
}

/// A loop that joins several groups lists its own closing joint, then theirs, oldest group first
/// and each as it was; the groups come in the order of their newest loop. Loops with no values
/// join nothing; a closing joint twice is two loops; one value shared by all makes one group,
/// newest loop first. No loops, no groups.
#[test]
fn groups_keep_their_order_at_the_edges() {
    let (a, b, c, z) = ((1, 0), (2, 0), (3, 1), (9, 2));
    let spec: [(u64, &[(u64, usize)]); 7] = [(10, &[a]), (11, &[b]), (12, &[c]), (13, &[c, a]), (14, &[b, a]), (15, &[]), (10, &[z])];
    let loops = loops_of(&spec);
    let groups = group_loops(loops.clone());
    let members: Vec<Vec<u64>> = groups.iter().map(|g| g.0.clone()).collect();
    assert_eq!(members, [vec![14, 11, 13, 10, 12], vec![15], vec![10]]);
    assert_eq!(groups[0].1, BTreeSet::from([110, 111, 112, 113, 114]));
    assert_eq!(groups[0].2, BTreeSet::from([a, b, c]));
    assert_eq!(groups, group_loops_before(loops));

    let one = [a];
    let shared: Vec<(u64, &[(u64, usize)])> = (0..5).map(|id| (id, &one[..])).collect();
    let groups = group_loops(loops_of(&shared));
    assert_eq!(groups.iter().map(|g| g.0.clone()).collect::<Vec<_>>(), [vec![4, 3, 2, 1, 0]]);
    assert_eq!(groups, group_loops_before(loops_of(&shared)));

    let alone: Vec<(u64, &[(u64, usize)])> = (0..5).map(|id| (id, &[][..])).collect();
    assert_eq!(group_loops(loops_of(&alone)), group_loops_before(loops_of(&alone)));
    assert_eq!(group_loops(loops_of(&alone)).len(), 5);
    assert!(group_loops(Vec::new()).is_empty());

    // The callers drop groups of more than `MAX_LOOPS` loops: a group at the cap and one just over
    // it are the same size as before.
    for n in [MAX_LOOPS, MAX_LOOPS + 1] {
        let built = ring(n as u64);
        let tree = tree_of(&built);
        let linked = set_values(&built.0);
        let groups = loop_groups(&tree, &built.3, &built.0, &linked);
        assert_eq!(groups.iter().map(|g| g.0.len()).collect::<Vec<_>>(), [n]);
        assert_eq!(groups, loop_groups_before(&tree, &built.3, &built.0, &linked));
    }
}

/// Random assemblies group their loops as before: joints of every kind (rigid ones touch no
/// value), loops through motion links (some broken), closing joints repeated, missing, between an
/// occurrence and itself or to one that isn't placed.
#[test]
fn random_assemblies_group_as_before() {
    let mut rng = Rng(0x2795_3000);
    for trial in 0..120 {
        let placed = 1 + rng.below(if trial % 10 == 0 { 200 } else { 25 });
        let closing = 1 + rng.below(placed * 2);
        let links = rng.below(placed + 1) as usize;
        work(&random_assembly(&mut rng, placed, closing, links));
    }
    work(&frame(1));
    work(&ring(1));
}

/// Grouping a frame of independent profiles no longer tests each loop against every group so far,
/// and grouping a chain of loops no longer copies the growing group into each new loop.
#[test]
fn grouping_work_drops() {
    for (name, built) in [("frame", frame(600)), ("ring", ring(300))] {
        let ((tests, copies), (probes, gathered)) = work(&built);
        let (before, after) = (tests + copies, probes + gathered);
        assert!(before >= 20 * after, "{name}: {before} before, {after} after");
    }
}

/// The grouping's work before and after on large inputs (counts, not times):
/// `cargo test -p solidcraft-doc --lib loop_groups_bench -- --ignored --nocapture`.
#[test]
#[ignore]
fn loop_groups_bench() {
    let mut rng = Rng(27953);
    let scenarios = [
        ("frame of 2000 profiles", frame(2000)),
        ("chain of 1000 loops", ring(1000)),
        ("random, 3000 loops", random_assembly(&mut rng, 3000, 3000, 750)),
    ];
    println!("Work: groups tested + values copied (before), values looked up + values gathered (after).");
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---:|---:|---:|");
    for (name, built) in &scenarios {
        let ((tests, copies), (probes, gathered)) = work(built);
        let (before, after) = (tests + copies, probes + gathered);
        println!("| {name} | {before} ({tests} + {copies}) | {after} ({probes} + {gathered}) | {:.1}x |", before as f64 / after.max(1) as f64);
    }
}
