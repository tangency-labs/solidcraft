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
    let (new, unchecked) = collide_set(&tagged);
    assert!(unchecked.is_empty(), "every cube tessellates and is checked whole: {unchecked:?}");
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
    assert!(after <= n, "{after} of {n}");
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

/// #29794: a pair whose exact boxes are apart is left out before either body is tessellated.
mod exact_boxes_first {
    use super::*;
    use cad_geom::det::DetMath;

    /// Turned, filleted and tilted shapes, each within 25 mm of the origin.
    fn shapes() -> Vec<Body> {
        vec![
            solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::new(0.3, -0.4, 1.0), 3.0, 8.0).unwrap(),
            solidcraft_kernel::sphere(Vec3::new(-12.0, 4.0, 2.0), 3.5).unwrap(),
            solidcraft_kernel::torus(Vec3::new(5.0, -15.0, 1.0), 4.0, 1.0).unwrap(),
            solidcraft_kernel::fillet(&cube(0.0, 0.0, 0.0, 10.0).unwrap(), &[Vec3::new(10.0, 5.0, 10.0)], 2.0).unwrap(),
        ]
    }

    /// A translation by `t`, turned first about X then Z when `turned` (column-major).
    fn placement(t: [f64; 3], turned: bool) -> [[f64; 4]; 4] {
        let (a, b) = if turned { (0.5f64, 0.7f64) } else { (0.0, 0.0) };
        let ((sa, ca), (sb, cb)) = (a.det_sin_cos(), b.det_sin_cos());
        [[ca, sa, 0.0, 0.0], [-sa * cb, ca * cb, sb, 0.0], [sa * sb, -ca * sb, cb, 0.0], [t[0], t[1], t[2], 1.0]]
    }

    #[test]
    fn contact_depth_finds_the_deepest_point_on_a_face() {
        let outer = cube(0.0, 0.0, 0.0, 10.0).unwrap();
        let inner = cube(2.0, 3.625, 4.5, 2.75).unwrap();
        // The inner face at x = 4.75 contains (4.75, 5, 5). It is 4.75 mm from
        // the nearest outer face, and no point of the inner body can go deeper.
        let expected = 4.75;
        for turned in [false, true] {
            let frame = placement([0.0; 3], turned);
            let outer = solidcraft_kernel::transform_matrix(&outer, frame).unwrap();
            let inner = solidcraft_kernel::transform_matrix(&inner, frame).unwrap();
            for body in [&outer, &inner] {
                assert_eq!((body.face_count(), body.edge_count()), (6, 12));
            }
            let (pairs, unchecked) = collide_set(&[(7, &outer), (9, &inner)]);
            assert!(unchecked.is_empty(), "turned={turned}: {unchecked:?}");
            let &[(a, b, depth)] = pairs.as_slice() else {
                panic!("turned={turned}: expected one collision, got {pairs:?}");
            };
            assert_eq!((a, b), (7, 9));
            // The depth query resolves the depth to within the contact tolerance.
            let tolerance = 1e-4 * outer.size().max(inner.size()).max(1.0);
            assert!((depth - expected).abs() <= tolerance, "turned={turned}: expected {expected} mm, got {depth} mm");
        }
    }

    #[test]
    fn a_mesh_lies_in_its_exact_box_grown_by_a_quarter_of_the_tolerance() {
        for s in shapes() {
            for (t, turned) in [([0.0; 3], false), ([1e4, -3e3, 250.0], false), ([40.0, 7.0, -3.0], true), ([-2e4, 5e3, 1e3], true)] {
                let b = solidcraft_kernel::transform_matrix(&s, placement(t, turned)).unwrap();
                let exact = b.exact_bounds().unwrap();
                // The least margin a pair gives: this body's own tolerance (a pair takes the larger).
                let grown = exact.inflated(1e-4 * b.size().max(1.0) * 0.25);
                let mesh = b.mesh(&solidcraft_kernel::MeshTolerance::chord((b.size() * 1e-3).max(1e-3))).unwrap();
                assert!(!mesh.positions.is_empty());
                let out = mesh.positions.iter().filter(|p| !grown.contains(**p)).count();
                assert_eq!(out, 0, "{out} of {} vertices outside the grown exact box {grown:?}", mesh.positions.len());
            }
        }
    }

    #[test]
    fn a_missing_or_non_finite_box_keeps_the_pair() {
        let unit = |x: f64| Some(Aabb3 { min: Vec3::new(x, 0.0, 0.0), max: Vec3::new(x + 1.0, 1.0, 1.0) });
        let tol = 1e-4;
        assert!(apart_by_exact_boxes(unit(0.0), unit(5.0), tol));
        // Face to face: apart, as `mesh_overlap` has it; overlapping by under the tolerance: kept.
        assert!(apart_by_exact_boxes(unit(0.0), unit(1.0), tol));
        assert!(!apart_by_exact_boxes(unit(0.0), unit(1.0 - 0.6 * tol), tol));
        let (nan, inf) = (f64::NAN, f64::INFINITY);
        for bad in [
            None,
            Some(Aabb3::EMPTY),
            Some(Aabb3 { min: Vec3::new(nan, 0.0, 0.0), max: Vec3::new(1.0, 1.0, 1.0) }),
            Some(Aabb3 { min: Vec3::ZERO, max: Vec3::new(inf, 1.0, 1.0) }),
        ] {
            assert!(!apart_by_exact_boxes(bad, unit(5.0), tol));
            assert!(!apart_by_exact_boxes(unit(5.0), bad, tol));
        }
        assert!(!apart_by_exact_boxes(unit(0.0), unit(5.0), nan));
    }

    #[test]
    fn only_the_bodies_of_pairs_near_each_other_are_tessellated() {
        let shapes = shapes();
        let mut bodies: Vec<Body> = (0..24)
            .map(|k| solidcraft_kernel::transform_matrix(&shapes[k % 4], placement([100.0 * k as f64, 0.0, 0.0], k % 8 >= 4)).unwrap())
            .collect();
        // A plate under the filleted cube at x = 300, face to face: apart.
        bodies.extend(box_solid(Vec3::new(295.0, -5.0, -10.0), Vec3::new(315.0, 15.0, 0.0)).ok());
        // A second tilted cylinder through the first: the one pair that is tessellated.
        bodies.push(solidcraft_kernel::transform_matrix(&shapes[0], placement([1.0, 0.0, 0.0], false)).unwrap());
        let ids: Vec<u64> = (0..bodies.len() as u64).collect();
        let n = bodies.len();
        let (before, after) = same(&bodies, &ids);
        assert_eq!(before, n * (n - 1));
        assert_eq!(after, 2, "{after} of {n} bodies tessellated");
    }
}
