//! Pair selection and depth checks for `collide_set`.

use super::{collide_set as collide_counted_set, *};
use solidcraft_doc::IDENTITY;
use solidcraft_kernel::box_solid;

fn cube(x: f64, y: f64, z: f64, e: f64) -> Body {
    box_solid(Vec3::new(x, y, z), Vec3::new(x + e, y + e, z + e)).unwrap()
}

/// [`collide_counted_set`] with the whole command's intersection budget.
fn collide_placed_set(tagged: &[(u64, &Body, &Mat)], work_left: &mut usize) -> Result<(Vec<(u64, u64, f64)>, Vec<(usize, NotChecked)>)> {
    let mut intersections_left = contact_sweep::MAX_INTERSECTIONS;
    collide_counted_set(tagged, work_left, &mut intersections_left)
}

fn collide_set(tagged: &[(u64, &Body)]) -> Result<(Vec<(u64, u64, f64)>, Vec<(usize, NotChecked)>)> {
    let tagged: Vec<_> = tagged.iter().map(|&(member, body)| (member, body, &IDENTITY)).collect();
    let mut work_left = CONTACT_CHECK_DEPTH_WORK;
    collide_placed_set(&tagged, &mut work_left)
}

#[test]
fn contact_set_preserves_pair_order_and_skips_bodies_of_the_same_member() {
    let a = cube(0.0, 0.0, 0.0, 10.0);
    let b = cube(8.0, 0.0, 0.0, 10.0);
    let c = cube(3.0, 0.0, 0.0, 10.0);
    let (pairs, unchecked) = collide_set(&[(7, &a), (9, &b), (7, &c)]).unwrap();
    assert!(unchecked.is_empty(), "{unchecked:?}");
    let &[(7, 9, first), (9, 7, second)] = pairs.as_slice() else { panic!("{pairs:?}") };
    let tol = 1e-4 * a.size();
    // The first pair overlaps by 2 mm. The second pair reaches the centre of either
    // cube, so its depth is the 5 mm half-width.
    assert!((first - 2.0).abs() <= tol, "{first}");
    assert!((second - 5.0).abs() <= tol, "{second}");
    for tagged in [&[][..], &[(7, &a)][..], &[(7, &a), (7, &b)][..]] {
        assert_eq!(collide_set(tagged).unwrap(), (Vec::new(), Vec::new()));
    }
}

#[test]
fn contact_set_uses_the_contact_tolerance() {
    let a = cube(0.0, 0.0, 0.0, 10.0);
    let tol = 1e-4 * a.size();
    for depth in [-1.0, 0.0, tol * 0.5, tol * 1.001, 1.0, 5.0] {
        let b = cube(10.0 - depth, 0.0, 0.0, 10.0);
        let (pairs, unchecked) = collide_set(&[(1, &a), (2, &b)]).unwrap();
        assert!(unchecked.is_empty(), "{depth}: {unchecked:?}");
        if depth <= tol {
            assert!(pairs.is_empty(), "{depth}: {pairs:?}");
        } else {
            let &[(1, 2, actual)] = pairs.as_slice() else { panic!("{depth}: {pairs:?}") };
            assert!(actual > tol && (actual - depth).abs() <= tol, "{depth}: got {actual}");
        }
    }

    // Both cubes have a diagonal below 1 mm, so the contact tolerance is 1e-4 mm.
    // Measuring from x = 0 makes the overlap exactly that tolerance in the stored coordinates.
    let a_small = cube(-0.25, 0.0, 0.0, 0.25);
    let b_small = cube(-1e-4, 0.0, 0.0, 0.25);
    let (pairs, unchecked) = collide_set(&[(1, &a_small), (2, &b_small)]).unwrap();
    assert!(pairs.is_empty(), "contact tolerance itself: {pairs:?}");
    // A bracket around a depth at the tolerance may straddle it: then the pair is named instead.
    let at_tolerance = [(0, NotChecked::Overlap), (1, NotChecked::Overlap)];
    assert!(unchecked.is_empty() || unchecked == at_tolerance, "{unchecked:?}");
    // The 10 mm cubes `tol` into each other, as main tested: the stored overlap is `tol` up to
    // the rounding of 10 - tol, and it is not a collision either.
    let (pairs, unchecked) = collide_set(&[(1, &a), (2, &cube(10.0 - tol, 0.0, 0.0, 10.0))]).unwrap();
    assert!(pairs.is_empty(), "10 mm cubes at the tolerance: {pairs:?}");
    assert!(unchecked.is_empty() || unchecked == at_tolerance, "{unchecked:?}");

    // Coincident boundaries have no point strictly inside either body.
    assert_eq!(collide_set(&[(1, &a), (2, &a)]).unwrap(), (Vec::new(), Vec::new()));
}

/// With no depth work left the near pair gets no bracket. The cubes share a 1 x 10 x 10 mm slab, so
/// their shared volume reports the collision at the certified depth 0, and both stay named as not
/// measured. The far cube's box keeps it out of both tests.
#[test]
fn exhausted_depth_work_decides_the_near_pair_by_its_shared_volume() {
    let a = cube(0.0, 0.0, 0.0, 10.0);
    let b = cube(9.0, 0.0, 0.0, 10.0);
    let far = cube(100.0, 0.0, 0.0, 10.0);
    let mut work_left = 0;
    let tagged = [(1, &a, &IDENTITY), (2, &b, &IDENTITY), (3, &far, &IDENTITY)];
    let (pairs, unchecked) = collide_placed_set(&tagged, &mut work_left).unwrap();
    assert_eq!(pairs, [(1, 2, 0.0)]);
    assert_eq!(unchecked, [(0, NotChecked::Overlap), (1, NotChecked::Overlap)]);

    // With no intersection left either, the pair is only named.
    let (mut work_left, mut intersections_left) = (0, 0);
    let (pairs, unchecked) = collide_counted_set(&tagged, &mut work_left, &mut intersections_left).unwrap();
    assert!(pairs.is_empty(), "{pairs:?}");
    assert_eq!(unchecked, [(0, NotChecked::Overlap), (1, NotChecked::Overlap)]);
}

/// Flat, inverted and non-finite boxes, and a cube 1e300 mm wide, among ordinary cubes: whatever the
/// kernel builds is checked without a panic, and each pair is clear, a collision with a finite depth,
/// or named as not measured.
#[test]
fn degenerate_and_non_finite_bodies_are_checked_or_named() {
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    let mut bodies: Vec<Body> = (0..4).map(|k| cube(8.0 * k as f64, 0.0, 0.0, 10.0)).collect();
    for (lo, hi) in [
        ([0.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
        ([5.0, 5.0, 5.0], [0.0, 0.0, 0.0]),
        ([nan, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([0.0, 0.0, 0.0], [inf, 1.0, 1.0]),
        ([0.0, 0.0, 0.0], [1e300, 1e300, 1e300]),
    ] {
        bodies.extend(box_solid(Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2])).ok());
    }
    let tagged: Vec<_> = (0..).zip(&bodies).collect();
    let (pairs, unchecked) = collide_set(&tagged).unwrap();
    for &(a, b, depth) in &pairs {
        assert!(a < b && (b as usize) < bodies.len() && depth.is_finite() && depth >= 0.0, "{pairs:?}");
    }
    assert!(unchecked.iter().all(|&(i, why)| i < bodies.len() && why == NotChecked::Overlap), "{unchecked:?}");
    // The ordinary cubes overlap their neighbours by 2 mm, and those pairs are measured.
    for k in 0..3 {
        assert!(pairs.iter().any(|&(a, b, depth)| (a, b) == (k, k + 1) && (depth - 2.0).abs() <= 1e-4 * bodies[0].size()), "{pairs:?}");
    }
}

/// #29794: exact boxes keep distant pairs out of the depth query.
mod exact_boxes_first {
    use super::*;
    use cad_geom::det::DetMath;

    /// Turned, filleted and tilted shapes, each within 25 mm of the origin.
    fn shapes() -> Vec<Body> {
        vec![
            solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::new(0.3, -0.4, 1.0), 3.0, 8.0).unwrap(),
            solidcraft_kernel::sphere(Vec3::new(-12.0, 4.0, 2.0), 3.5).unwrap(),
            solidcraft_kernel::torus(Vec3::new(5.0, -15.0, 1.0), 4.0, 1.0).unwrap(),
            solidcraft_kernel::fillet(&cube(0.0, 0.0, 0.0, 10.0), &[Vec3::new(10.0, 5.0, 10.0)], 2.0).unwrap(),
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
        let outer = cube(0.0, 0.0, 0.0, 10.0);
        let inner = cube(2.0, 3.625, 4.5, 2.75);
        // The inner face at x = 4.75 contains (4.75, 5, 5). It is 4.75 mm from
        // the nearest outer face, and no point of the inner body can go deeper.
        let expected = 4.75;
        for turned in [false, true] {
            let frame = placement([0.0; 3], turned);
            let outer = solidcraft_kernel::transform_matrix(&outer, frame).unwrap();
            let inner = solidcraft_kernel::transform_matrix(&inner, frame).unwrap();
            for body in [&outer, &inner] {
                assert_eq!((body.face_count(), body.edge_count(), body.vertex_count(), body.shell_count()), (6, 12, 8, 1));
            }
            let (pairs, unchecked) = collide_set(&[(7, &outer), (9, &inner)]).unwrap();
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
    fn distant_shapes_spend_no_depth_work_at_different_placements() {
        let cube = cube(0.0, 0.0, 0.0, 10.0);
        for s in shapes() {
            for (t, turned) in [([0.0; 3], false), ([1e4, -3e3, 250.0], false), ([40.0, 7.0, -3.0], true), ([-2e4, 5e3, 1e3], true)] {
                let fa = placement(t, turned);
                let fb = placement([t[0], t[1], t[2] + 100.0], false);
                DEPTH_QUERIES.with(|count| count.set(0));
                let mut work_left = CONTACT_CHECK_DEPTH_WORK;
                assert_eq!(collide_placed_set(&[(1, &s, &fa), (2, &cube, &fb)], &mut work_left).unwrap(), (Vec::new(), Vec::new()));
                assert_eq!(DEPTH_QUERIES.with(Cell::get), 0);
            }
        }
    }

    #[test]
    fn a_non_finite_frame_leaves_the_pair_unchecked() {
        let a = cube(0.0, 0.0, 0.0, 10.0);
        let b = cube(9.0, 0.0, 0.0, 10.0);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let frame = placement([bad, 0.0, 0.0], false);
            let mut work_left = CONTACT_CHECK_DEPTH_WORK;
            let (pairs, unchecked) = collide_placed_set(&[(1, &a, &IDENTITY), (2, &b, &frame)], &mut work_left).unwrap();
            assert!(pairs.is_empty(), "{pairs:?}");
            assert_eq!(unchecked, [(0, NotChecked::Overlap), (1, NotChecked::Overlap)]);
        }
    }

    #[test]
    fn only_the_near_pair_needs_a_depth_query() {
        let shapes = shapes();
        let mut bodies: Vec<Body> = (0..24)
            .map(|k| solidcraft_kernel::transform_matrix(&shapes[k % 4], placement([100.0 * k as f64, 0.0, 0.0], k % 8 >= 4)).unwrap())
            .collect();
        // A plate under the filleted cube at x = 300, face to face: apart.
        bodies.push(box_solid(Vec3::new(295.0, -5.0, -10.0), Vec3::new(315.0, 15.0, 0.0)).unwrap());
        let tagged: Vec<_> = (0..).zip(&bodies).collect();
        DEPTH_QUERIES.with(|count| count.set(0));
        assert_eq!(collide_set(&tagged).unwrap(), (Vec::new(), Vec::new()));
        assert_eq!(DEPTH_QUERIES.with(Cell::get), 0);

        // A second tilted cylinder through the first must pass the same filter.
        bodies.push(solidcraft_kernel::transform_matrix(&shapes[0], placement([1.0, 0.0, 0.0], false)).unwrap());
        let tagged: Vec<_> = (0..).zip(&bodies).collect();
        collide_set(&tagged).unwrap();
        assert_eq!(DEPTH_QUERIES.with(Cell::get), 1);

        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let cancelled = solidcraft_doc::progress::watch(progress, || collide_set(&tagged));
        assert!(matches!(cancelled, Err(crate::EngineError::Cancelled(cmd)) if cmd == "contact.check"));
        assert_eq!(DEPTH_QUERIES.with(Cell::get), 1);

        // A stopped kernel token cancels the command even without a progress watch.
        let stop = solidcraft_kernel::Stop::new();
        stop.stop();
        let stopped = stop.within(|| collide_set(&[(0, &bodies[0]), (1, bodies.last().unwrap())]));
        assert!(matches!(stopped, Err(crate::EngineError::Cancelled(ref cmd)) if cmd == "contact.check"), "{stopped:?}");
    }
}
