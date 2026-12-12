//! [`link_ends`] and [`edge_listed_twice`] against the code they replaced (kept here as the
//! reference): the same groups, the same refusals, with far fewer tests (counted, not timed).

use super::*;
use crate::blend::foot_blend::WELD_FIT_TOLERANCE;
use core::cell::Cell;

thread_local! {
    /// Distance tests and edge comparisons the reference made.
    static OLD_PAIRS: Cell<u64> = const { Cell::new(0) };
    static OLD_COMPARES: Cell<u64> = const { Cell::new(0) };
}

/// The groups as `beads_among` found them before: every pair of ends, again and again, each
/// merge relabelling every end.
fn old_groups(points: &[Point3], tol: f64) -> Vec<usize> {
    let mut group: Vec<usize> = (0..points.len()).collect();
    loop {
        let mut changed = false;
        for (a, &p) in points.iter().enumerate() {
            for (b, &q) in points.iter().enumerate() {
                let (Some(&ga), Some(&gb)) = (group.get(a), group.get(b)) else {
                    continue;
                };
                if ga != gb {
                    OLD_PAIRS.with(|c| c.set(c.get() + 1));
                    if p.distance(q) <= tol {
                        let low = ga.min(gb);
                        for g in &mut group {
                            if *g == ga || *g == gb {
                                *g = low;
                            }
                        }
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    group
}

/// Whether joint `i` repeats an edge of an earlier joint, as it was checked before.
fn old_twice(joints: &[BeadJoint], i: usize) -> bool {
    let Some(BeadJoint::Edge { body, edge, .. }) = joints.get(i) else {
        return false;
    };
    joints.get(..i).is_some_and(|before| {
        before.iter().any(|other| {
            OLD_COMPARES.with(|c| c.set(c.get() + 1));
            matches!(other, BeadJoint::Edge { body: b, edge: e, .. } if b == body && e == edge)
        })
    })
}

/// A fixed-seed generator (64-bit LCG), the top bits as a fraction in [0, 1).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }
}

fn same(points: &[Point3]) {
    let tol = WELD_FIT_TOLERANCE;
    assert_eq!(
        link_ends(points, tol),
        old_groups(points, tol),
        "{points:?}"
    );
}

fn pt(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

#[test]
fn random_ends_group_as_before() {
    let tol = WELD_FIT_TOLERANCE;
    let mut rng = Lcg(0x5eed_27514);
    for round in 0..300 {
        let n = 1 + rng.below(60);
        // a box a few tolerances wide, so chains, clusters and lone ends all occur; some
        // rounds on a lattice of exactly the tolerance, where pairs lie right at it
        let side = tol * (1.0 + 12.0 * rng.next());
        let lattice = round % 3 == 0;
        let origin = pt(
            100.0 * (rng.next() - 0.5),
            100.0 * (rng.next() - 0.5),
            100.0 * (rng.next() - 0.5),
        );
        let points: Vec<Point3> = (0..n)
            .map(|_| {
                let mut c = |s: f64| {
                    if lattice {
                        tol * rng.below(6) as f64
                    } else {
                        side * rng.next() * s
                    }
                };
                pt(origin.x + c(1.0), origin.y + c(1.0), origin.z + c(1.0))
            })
            .collect();
        same(&points);
    }
}

#[test]
fn edge_cases_group_as_before() {
    let tol = WELD_FIT_TOLERANCE;
    let next_up = f64::from_bits(tol.to_bits() + 1);
    let next_down = f64::from_bits(tol.to_bits() - 1);
    // exactly at the tolerance, just over, just under; along each axis and a diagonal
    for d in [tol, next_up, next_down, 2.0 * tol, 0.5 * tol] {
        same(&[pt(0.0, 0.0, 0.0), pt(d, 0.0, 0.0)]);
        same(&[pt(0.0, 0.0, 0.0), pt(0.0, d, 0.0)]);
        same(&[pt(0.0, 0.0, 0.0), pt(0.0, 0.0, -d)]);
        same(&[pt(-0.3, 0.7, 5.0), pt(-0.3 + d, 0.7, 5.0)]);
    }
    // across the cell borders, where the two ends are in cells apart
    for k in -3..=3 {
        let b = 2.0 * tol * f64::from(k);
        same(&[pt(b - 1e-12, 0.0, 0.0), pt(b + tol - 1e-12, 0.0, 0.0)]);
        same(&[pt(b, b, b), pt(b + 0.0057, b + 0.0057, b + 0.0057)]);
    }
    // doubles, many ends at one point, a chain longer than the tolerance, a chain closing
    same(&[pt(1.0, 2.0, 3.0); 5]);
    let chain: Vec<Point3> = (0..20)
        .map(|i| pt(f64::from(i) * 0.9 * tol, 0.0, 0.0))
        .collect();
    same(&chain);
    let mut reversed = chain.clone();
    reversed.reverse();
    same(&reversed);
    // none, one
    same(&[]);
    same(&[pt(0.0, 0.0, 0.0)]);
    // not finite, or too far out for the cells: every pair goes to the test
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    same(&[pt(nan, 0.0, 0.0), pt(nan, 0.0, 0.0), pt(0.0, 0.0, 0.0)]);
    same(&[pt(inf, 0.0, 0.0), pt(inf, 0.0, 0.0), pt(0.0, 0.0, 0.0)]);
    same(&[pt(-inf, 0.0, 0.0), pt(inf, 0.0, 0.0), pt(0.0, 0.0, 0.0)]);
    same(&[
        pt(1e300, 0.0, 0.0),
        pt(1e300, 0.0, 0.0),
        pt(0.0, 1e300, 0.0),
    ]);
    same(&[
        pt(2e9, 0.0, 0.0),
        pt(2e9 + 0.005, 0.0, 0.0),
        pt(2e9, 0.0, 0.0),
        pt(0.0, 0.0, 0.0),
    ]);
    same(&[
        pt(1e9, 1e9, 1e9),
        pt(1e9 + 0.005, 1e9, 1e9),
        pt(0.0, 0.0, 0.0),
        pt(nan, nan, nan),
    ]);
    // the tolerance itself not usable: the full test still decides
    let points = [pt(0.0, 0.0, 0.0), pt(0.5, 0.0, 0.0), pt(1.0, 0.0, 0.0)];
    for tol in [0.0, -1.0, f64::NAN, f64::INFINITY, 0.5] {
        assert_eq!(
            link_ends(&points, tol),
            old_groups(&points, tol),
            "tol {tol}"
        );
    }
}

fn edge(body: usize, e: u32) -> BeadJoint {
    BeadJoint::Edge {
        body,
        edge: EdgeId::from_index(e),
        pair: None,
    }
}

fn faces() -> BeadJoint {
    BeadJoint::Faces {
        bodies: [0, 1],
        faces: [FaceId::from_index(0), FaceId::from_index(1)],
        joint: Box::new(Curve::from(
            create_line_segment(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    }
}

/// The index of the first joint `edge_listed_twice` reports, or `None`.
fn first_twice(joints: &[BeadJoint]) -> Option<usize> {
    let mut listed = std::collections::HashSet::new();
    joints
        .iter()
        .position(|j| edge_listed_twice(&mut listed, j))
}

/// The same, as it was checked before.
fn old_first_twice(joints: &[BeadJoint]) -> Option<usize> {
    (0..joints.len()).find(|&i| old_twice(joints, i))
}

#[test]
fn repeated_edges_found_as_before() {
    let mut rng = Lcg(0xed6e_27514);
    for _ in 0..300 {
        let n = 1 + rng.below(40);
        let joints: Vec<BeadJoint> = (0..n)
            .map(|_| {
                if rng.below(8) == 0 {
                    faces()
                } else {
                    edge(rng.below(3), rng.below(30) as u32)
                }
            })
            .collect();
        assert_eq!(first_twice(&joints), old_first_twice(&joints));
    }
    // the same edge on another part, the same index on another edge, faces never repeat
    assert_eq!(first_twice(&[edge(0, 1), edge(1, 1), edge(0, 2)]), None);
    assert_eq!(
        first_twice(&[edge(0, 1), faces(), faces(), edge(0, 1)]),
        Some(3)
    );
    assert_eq!(first_twice(&[edge(0, 1), edge(0, 1), edge(0, 1)]), Some(1));
    assert_eq!(first_twice(&[]), None);
}

/// A bead's ends on a grid of `side` by `side` blocks, each block a bead with a mate on a
/// neighbour: `4 * side * side` ends, a corner of four every block corner, ends of beads
/// further apart than the tolerance everywhere else.
fn corner_grid(side: usize) -> Vec<Point3> {
    let mut points = Vec::new();
    for i in 0..side {
        for j in 0..side {
            let (x, y) = (i as f64 * 10.0, j as f64 * 10.0);
            // two beads' ends meeting at (x, y), then two ends alone
            points.push(pt(x, y, 0.0));
            points.push(pt(x + 0.004, y, 0.0));
            points.push(pt(x + 5.0, y, 0.0));
            points.push(pt(x, y + 5.0, 0.0));
        }
    }
    points
}

/// Counts for `side * side` blocks: the reference's distance tests, the new ones.
fn pair_counts(side: usize) -> (u64, u64) {
    let points = corner_grid(side);
    OLD_PAIRS.with(|c| c.set(0));
    END_PAIRS.with(|c| c.set(0));
    let old = old_groups(&points, WELD_FIT_TOLERANCE);
    let new = link_ends(&points, WELD_FIT_TOLERANCE);
    assert_eq!(old, new);
    (OLD_PAIRS.with(Cell::get), END_PAIRS.with(Cell::get))
}

/// The edge checks on `n` distinct edges: comparisons before, lookups after.
fn edge_counts(n: usize) -> (u64, u64) {
    let joints: Vec<BeadJoint> = (0..n).map(|i| edge(0, i as u32)).collect();
    OLD_COMPARES.with(|c| c.set(0));
    EDGE_NOTES.with(|c| c.set(0));
    assert_eq!(old_first_twice(&joints), None);
    assert_eq!(first_twice(&joints), None);
    (OLD_COMPARES.with(Cell::get), EDGE_NOTES.with(Cell::get))
}

#[test]
fn counts_fall_by_a_large_factor() {
    let (old, new) = pair_counts(12);
    assert!(new * 100 < old, "pairs: {old} before, {new} after");
    let (old, new) = edge_counts(200);
    assert!(new * 50 < old, "edge checks: {old} before, {new} after");
}

#[test]
#[ignore = "prints the counts before and after on a realistic assembly"]
fn bench_counts() {
    for side in [4, 8, 16, 32] {
        let (old, new) = pair_counts(side);
        println!(
            "ends {:5}: distance tests {old:10} before, {new:6} after",
            4 * side * side
        );
    }
    for n in [50, 200, 800] {
        let (old, new) = edge_counts(n);
        println!("joints {n:4}: edge comparisons {old:8} before, {new:5} lookups after");
    }
}
