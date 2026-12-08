//! Parity of `collide_set` (one tessellation per body) with the former per-pair version.

use super::*;
use solidcraft_kernel::box_solid;
use std::cell::Cell;

thread_local! {
    /// Tessellations done by the reference version (two per pair it examined).
    static OLD_MESHED: Cell<usize> = const { Cell::new(0) };
}

/// The former `overlap`: both bodies tessellated again for every pair.
fn old_overlap(a: &Body, b: &Body) -> Option<f64> {
    OLD_MESHED.with(|c| c.set(c.get() + 2));
    let (ma, mb) = (
        a.mesh(&solidcraft_kernel::MeshTolerance::chord((a.size() * 1e-3).max(1e-3))).ok()?,
        b.mesh(&solidcraft_kernel::MeshTolerance::chord((b.size() * 1e-3).max(1e-3))).ok()?,
    );
    mesh_overlap(&ma, &mb, 1e-4 * a.size().max(b.size()).max(1.0))
}

/// The former pair loop of `collisions`, on occurrence ids.
fn old_collide(tagged: &[(u64, &Body)]) -> Vec<(u64, u64, f64)> {
    let mut out = Vec::new();
    for (i, (oa, ba)) in tagged.iter().enumerate() {
        for (ob, bb) in tagged.iter().skip(i + 1) {
            if oa == ob {
                continue;
            }
            if let Some(v) = old_overlap(ba, bb) {
                out.push((*oa, *ob, v));
            }
        }
    }
    out
}

fn cube(x: f64, y: f64, z: f64, e: f64) -> Option<Body> {
    box_solid(Vec3::new(x, y, z), Vec3::new(x + e, y + e, z + e)).ok()
}

/// Both versions on one input; returns (meshes before, meshes after). Bit-identical results.
fn same(bodies: &[Body], ids: &[u64]) -> (usize, usize) {
    let tagged: Vec<(u64, &Body)> = ids.iter().copied().zip(bodies).collect();
    OLD_MESHED.with(|c| c.set(0));
    MESHED.with(|c| c.set(0));
    let old = old_collide(&tagged);
    let new = collide_set(&tagged);
    assert_eq!(old.len(), new.len());
    for (o, n) in old.iter().zip(&new) {
        assert_eq!((o.0, o.1, o.2.to_bits()), (n.0, n.1, n.2.to_bits()));
    }
    (OLD_MESHED.with(Cell::get), MESHED.with(Cell::get))
}

fn rng(state: &mut u64) -> f64 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*state >> 11) as f64 / (1u64 << 53) as f64
}

/// `n` cubes scattered in a box of `span` mm.
fn scatter(seed: u64, n: usize, span: f64) -> Vec<Body> {
    let mut st = seed;
    (0..n).filter_map(|_| cube(rng(&mut st) * span, rng(&mut st) * span, rng(&mut st) * span, 2.0 + rng(&mut st) * 8.0)).collect()
}

#[test]
fn random_scenes_match_the_former_pair_loop() {
    for seed in 1..=12u64 {
        let bodies = scatter(seed, 14, 40.0);
        // Ids repeat in places: bodies of one member are never tested against each other.
        let ids: Vec<u64> = (0..bodies.len() as u64).map(|i| i / 2 + seed % 3).collect();
        same(&bodies, &ids);
    }
}

#[test]
fn touching_overlap_at_the_tolerance_duplicates_and_empty_sets_match() {
    let tol = 1e-4 * cube(0.0, 0.0, 0.0, 10.0).unwrap().size().max(1.0);
    let mut bodies = Vec::new();
    // Flush, a hair under the tolerance, exactly at it, a hair over it, clearly in.
    for (k, depth) in [0.0, tol * 0.5, tol, tol * 1.001, 1.0, 5.0].into_iter().enumerate() {
        bodies.extend(cube(0.0, 100.0 * k as f64, 0.0, 10.0));
        bodies.extend(cube(10.0 - depth, 100.0 * k as f64, 0.0, 10.0));
    }
    // Two identical bodies under different members, a third under the same member as the first.
    bodies.extend(cube(500.0, 0.0, 0.0, 10.0));
    bodies.extend(cube(500.0, 0.0, 0.0, 10.0));
    bodies.extend(cube(500.0, 0.0, 0.0, 10.0));
    let mut ids: Vec<u64> = (0..bodies.len() as u64).collect();
    let n = ids.len();
    ids[n - 1] = ids[n - 3];
    same(&bodies, &ids);
    same(&[], &[]);
    same(&bodies[..1], &[7]);
    // Every body under one member: nothing is tested, nothing is tessellated.
    assert_eq!(same(&bodies, &vec![1; bodies.len()]), (0, 0));
}

#[test]
fn degenerate_and_non_finite_bodies_are_refused_alike() {
    let mut bodies = scatter(99, 6, 20.0);
    // Flat, inverted and non-finite boxes: whatever the kernel builds is handled identically.
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    for (lo, hi) in [
        ([0.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
        ([5.0, 5.0, 5.0], [0.0, 0.0, 0.0]),
        ([nan, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([0.0, 0.0, 0.0], [inf, 1.0, 1.0]),
    ] {
        bodies.extend(box_solid(Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2])).ok());
    }
    bodies.extend(cube(0.0, 0.0, 0.0, 1e300));
    let ids: Vec<u64> = (0..bodies.len() as u64).collect();
    same(&bodies, &ids);
}

#[test]
fn each_body_is_tessellated_once_not_once_per_pair() {
    let bodies = scatter(5, 30, 60.0);
    let ids: Vec<u64> = (0..bodies.len() as u64).collect();
    let (before, after) = same(&bodies, &ids);
    let n = bodies.len();
    assert_eq!(before, n * (n - 1));
    assert_eq!(after, n);
    assert!(before >= 20 * after, "{before} -> {after}");
}

/// `cargo test -p solidcraft-engine --lib --profile goldens -- --ignored --nocapture collide_counts`
#[test]
#[ignore]
fn collide_counts() {
    let bodies = scatter(7, 60, 120.0);
    let ids: Vec<u64> = (0..bodies.len() as u64).collect();
    let (before, after) = same(&bodies, &ids);
    println!("bodies {} pairs {}: tessellations before {before}, after {after}", bodies.len(), bodies.len() * (bodies.len() - 1) / 2);
}
