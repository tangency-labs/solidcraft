//! The work of a B-rep's tight box, as a count: a planar face, and a cone or cylinder face,
//! does not solve its curved edges' tight boxes again.
//!
//! A planar face's tight box is its vertices' and its edges'. The B-rep's box has taken
//! those in its vertex and edge passes before it reaches the faces, so solving the face
//! only solves its curved edges a second time. On a plate with many round holes that was
//! half of the box's edge solves.
//!
//! A cone or cylinder face's tight box is its vertices', its edges' and the cone's
//! candidate points that classify inside the face (a linear coordinate is affine along a
//! ruling, #22664). The B-rep's box tests those points against the box so far and does not
//! solve the face's edges: on a plate with holes the edge pass passes over every rim (its
//! loose box lies inside the plate's), and each hole's wall then solved both of its rims,
//! all of the box's edge solves (#23166).
//!
//! [`Kernel::work_counters`] counts each edge curve's tight box (`edge_tight_box_solves`),
//! the same on every machine.
#![allow(clippy::unwrap_used)] // test

use solidcore::boolean::api_brep::boolean_difference;
use solidcore::geom::extent3d::Extent3d;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_primitives::{
    create_box, create_cone, create_cylinder, create_partial_cylinder,
};
use solidcore::query::brep::calculate_tight_bounding_box;
use solidcore::query::edge as qe;
use solidcore::query::face::p3 as qf3;
use solidcore::topology::brep::p1 as bp1;
use solidcore::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
use solidcore::{Brep, Kernel};

/// The box as upstream builds it, with nothing passed over: every vertex, every edge's
/// tight box and every face's tight box.
fn every_entity_s_box(k: &Kernel, b: &Brep) -> Extent3d {
    let mut out = Extent3d::new();
    for v in bp1::vertices(b, None).unwrap() {
        out.add_point(b.vertex(v).unwrap().point);
    }
    for e in bp1::edges(b, None).unwrap() {
        if let Some(e_box) = qe::calculate_tight_bounding_box(k, b, e).unwrap() {
            out = out.union(&e_box);
        }
    }
    for f in bp1::faces(b, None).unwrap() {
        out = out.union(&qf3::calculate_tight_bounding_box(k, b, f).unwrap());
    }
    out
}

fn assert_box(got: &Extent3d, want: [f64; 6], tol: f64) {
    let (lo, hi) = (got.min(), got.max());
    for (g, w) in [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z].into_iter().zip(want) {
        assert!((g - w).abs() <= tol, "{g} for {w} in {got:?}");
    }
}

fn corners(e: &Extent3d) -> [f64; 6] {
    let (lo, hi) = (e.min(), e.max());
    [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
}

fn corner_bits(e: &Extent3d) -> [u64; 6] {
    corners(e).map(f64::to_bits)
}

/// The B-rep's tight box of `b` and the edge solves it made.
fn tight_box_and_solves(k: &Kernel, b: &Brep) -> (Extent3d, u64) {
    k.work_counters.reset();
    let tight = calculate_tight_bounding_box(k, b).unwrap();
    (tight, k.work_counters.edge_tight_box_solves())
}

/// A cylinder has two curved edges, its rims, each on a planar cap and on the wall. Its
/// vertices lie on the seam alone, so neither rim's loose box lies inside the box of the
/// vertices and the edge pass solves both: 2. The caps have nothing to add, and the wall
/// adds only the cone's candidate points inside it, so neither solves a rim again (the
/// wall would solve both, and each cap its own: 6 in all).
#[test]
fn a_cylinder_s_caps_and_wall_do_not_solve_its_rims_again() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::new(1.0, 2.0, 3.0), 5.0, 20.0).unwrap();

    let (tight, solves) = tight_box_and_solves(&k, &b);

    // The box is the cylinder's: radius 5 about the axis through (1, 2), 20 up from z = 3.
    assert_box(&tight, [-4.0, -3.0, 3.0, 6.0, 7.0, 23.0], 1e-9);
    assert_eq!(solves, 2);
}

/// A 40 x 30 x 10 plate less six holes of radius 2, each cut by a cylinder from z = -1 to
/// 11. Every rim's loose box lies inside the plate's box, so the edge pass solves none.
/// Each hole's wall has a loose box from z = -1 to 11, past the plate, so the face pass
/// reaches it: it used to solve the wall, and with it both rims (12 edge solves). Its ends
/// at z = -1 and 11 classify outside the wall, so it adds nothing and solves nothing.
#[test]
fn a_plate_s_hole_walls_do_not_solve_their_rims() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    for i in 0..3 {
        for j in 0..2 {
            let centre = Point3::new(8.0 + 12.0 * f64::from(i), 8.0 + 14.0 * f64::from(j), -1.0);
            let tool = create_cylinder(&mut k, centre, 2.0, 12.0).unwrap();
            b = boolean_difference(&mut k, b, tool).unwrap();
        }
    }

    let (tight, solves) = tight_box_and_solves(&k, &b);

    assert_box(&tight, [0.0, 0.0, 0.0, 40.0, 30.0, 10.0], 1e-12);
    assert_box(&tight, corners(&every_entity_s_box(&k, &b)), 1e-12);
    assert_eq!(solves, 0);
}

/// A cone from a base of radius 5 at z = 0 to its apex at z = 10: its box reaches the apex.
/// A half cylinder (its face bounded in u, so the wall's u ends are candidates too) and a
/// cylinder turned 30 degrees off Z (its rims' loose boxes are larger than their tight
/// ones, and its wall's levels along the axis are read from them) get the box of every
/// entity, as upstream builds it.
#[test]
fn cone_and_cylinder_faces_keep_the_box_of_every_entity() {
    let mut k = Kernel::default();

    let cone = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 0.0, 10.0).unwrap();
    let (tight, _) = tight_box_and_solves(&k, &cone);
    assert_box(&tight, [-5.0, -5.0, 0.0, 5.0, 5.0, 10.0], 1e-9);
    assert_box(&tight, corners(&every_entity_s_box(&k, &cone)), 1e-12);

    let frustum = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 2.0, 10.0).unwrap();
    let (tight, _) = tight_box_and_solves(&k, &frustum);
    assert_box(&tight, [-5.0, -5.0, 0.0, 5.0, 5.0, 10.0], 1e-9);
    assert_box(&tight, corners(&every_entity_s_box(&k, &frustum)), 1e-12);

    let half =
        create_partial_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 10.0, 0.0, 180.0).unwrap();
    let (tight, _) = tight_box_and_solves(&k, &half);
    assert_box(&tight, corners(&every_entity_s_box(&k, &half)), 1e-12);

    let mut tilted = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 20.0).unwrap();
    api_rotate(
        &mut k,
        Some(TransformObject::Brep(&mut tilted)),
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        30.0,
    )
    .unwrap();
    let (tight, _) = tight_box_and_solves(&k, &tilted);
    assert_box(&tight, corners(&every_entity_s_box(&k, &tilted)), 1e-12);
}

/// #24861: a whole sphere (axis-aligned or tilted 18°/25°/89°), a partial sphere sector, and
/// a sphere cut by a box keep the box of every entity, without solving their edges a second
/// time or calling `face_directed_max`.
#[test]
fn sphere_faces_keep_the_box_of_every_entity_without_re_solving_edges() {
    use solidcore::primitive::api_primitives::{create_partial_sphere, create_sphere};
    let mut k = Kernel::default();

    for deg in [0.0_f64, 18.0, 25.0, 89.0] {
        let mut ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0).unwrap();
        if deg != 0.0 {
            api_rotate(
                &mut k,
                Some(TransformObject::Brep(&mut ball)),
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                -deg,
            )
            .unwrap();
        }
        let (tight, solves) = tight_box_and_solves(&k, &ball);
        assert_box(&tight, [-5.0, -5.0, -5.0, 5.0, 5.0, 5.0], 1e-9);
        assert_box(&tight, corners(&every_entity_s_box(&k, &ball)), 1e-12);
        // One seam edge solved once in the edge pass, never solved again in the face pass.
        assert_eq!(solves, 1, "deg={deg}: expected 1 edge solve, got {solves}");
        assert_eq!(k.work_counters.face_extreme_control_points(), 0);
    }

    let partial =
        create_partial_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 0.0, 150.0).unwrap();
    let (tight, _) = tight_box_and_solves(&k, &partial);
    assert_box(&tight, corners(&every_entity_s_box(&k, &partial)), 1e-12);
    assert_eq!(k.work_counters.face_extreme_control_points(), 0);

    // Sphere with its top clipped at z = 3: the cut removes the +z cardinal point (0, 0, 5),
    // which must classify outside the face so z max stays 3.0.
    let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0).unwrap();
    let cap = create_box(&mut k, Point3::new(-6.0, -6.0, 3.0), 12.0, 12.0, 4.0).unwrap();
    let clipped = boolean_difference(&mut k, ball, cap).unwrap();
    let (tight, _) = tight_box_and_solves(&k, &clipped);
    assert_box(&tight, [-5.0, -5.0, -5.0, 5.0, 5.0, 3.0], 1e-6);
    assert_box(&tight, corners(&every_entity_s_box(&k, &clipped)), 1e-12);
    assert_eq!(k.work_counters.face_extreme_control_points(), 0);
}

/// #25037: cutting successive holes into a plate reuses earlier holes' memoized face boxes
/// across bodies and across kernels sharing `SharedMemos`, with zero edge solves on the
/// plate's rims and bit-for-bit agreement with an uncached kernel (`memoize_curve_caches = false`).
#[test]
fn incremental_hole_bounds_reuses_face_memo_and_matches_uncached() {
    let mut k = Kernel {
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    let mut k_off = Kernel {
        memoize_curve_caches: false,
        ..Kernel::default()
    };

    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 30.0, 10.0).unwrap();
    let mut prev_hits = 0u64;
    for i in 0..4 {
        let centre = Point3::new(10.0 + 12.0 * f64::from(i), 15.0, -1.0);
        let tool = create_cylinder(&mut k, centre, 2.5, 12.0).unwrap();
        b = boolean_difference(&mut k, b, tool).unwrap();

        let (tight, solves) = tight_box_and_solves(&k, &b);
        let uncached = calculate_tight_bounding_box(&k_off, &b).unwrap();
        assert_eq!(corner_bits(&tight), corner_bits(&uncached), "hole {i}");
        assert_box(&tight, [0.0, 0.0, 0.0, 60.0, 30.0, 10.0], 1e-12);
        assert_eq!(solves, 0, "hole {i}");

        let (_, hits, _) = k.face_box_memo_stats();
        if i > 0 {
            assert!(
                hits > prev_hits,
                "hole {i}: expected face box memo hits to grow past {prev_hits}, got {hits}"
            );
        }
        prev_hits = hits;
    }

    // A second kernel sharing `SharedMemos` hits every cached hole wall on the first call.
    let mut k2 = Kernel {
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    k2.share_memos(&k.shared_memos());
    let (_, hits_before, _) = k2.face_box_memo_stats();
    let tight2 = calculate_tight_bounding_box(&k2, &b).unwrap();
    let (_, hits_after, _) = k2.face_box_memo_stats();
    assert_eq!(
        corner_bits(&tight2),
        corner_bits(&calculate_tight_bounding_box(&k_off, &b).unwrap())
    );
    assert!(
        hits_after >= hits_before + 4,
        "expected >= 4 shared face memo hits, got {hits_before} -> {hits_after}"
    );

    // Querying a standalone face upgrades a `Contained` entry to `Exact`, and matches uncached.
    for f in bp1::faces(&b, None).unwrap() {
        let exact = qf3::calculate_tight_bounding_box(&k, &b, f).unwrap();
        let exact_off = qf3::calculate_tight_bounding_box(&k_off, &b, f).unwrap();
        assert_eq!(corner_bits(&exact), corner_bits(&exact_off));
    }
    // Keep `k_off` strictly uncached (no memo entries populated).
    k_off.memoize_curve_caches = false;
    assert_eq!(k_off.face_box_memo_stats(), (0, 0, 0));
    assert_eq!(k_off.curve_box_memo_stats(), (0, 0, 0));
}

/// #25037: curved edges (e.g. cylinder rims and tilted/general B-splines) and curved faces
/// (e.g. a torus) reuse the shared curve/face tight-box memos across kernels and match the
/// uncached tight box bit-for-bit, including when a planar curve skips perpendicular solves
/// along its constant axis.
#[test]
fn curve_and_curved_face_tight_box_memos_hit_and_match_uncached() {
    use solidcore::primitive::api_primitives::create_torus;

    let mut k = Kernel {
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    let k_off = Kernel {
        memoize_curve_caches: false,
        ..Kernel::default()
    };

    // Cylinder has two planar rim circles in z = 3 and z = 23 (exercising both curve memo
    // and the certified-loose-box constant-axis skip).
    let cyl = create_cylinder(&mut k, Point3::new(1.0, 2.0, 3.0), 5.0, 20.0).unwrap();
    let cyl_box_1 = calculate_tight_bounding_box(&k, &cyl).unwrap();
    let cyl_box_off = calculate_tight_bounding_box(&k_off, &cyl).unwrap();
    assert_eq!(corner_bits(&cyl_box_1), corner_bits(&cyl_box_off));
    assert_box(&cyl_box_1, [-4.0, -3.0, 3.0, 6.0, 7.0, 23.0], 1e-9);

    let (entries, _, misses) = k.curve_box_memo_stats();
    assert!(
        entries >= 2 && misses >= 2,
        "entries={entries}, misses={misses}"
    );

    // A second kernel sharing `SharedMemos` hits the cached rim curves on a fresh body copy.
    let mut k2 = Kernel {
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    k2.share_memos(&k.shared_memos());
    let cyl_copy = create_cylinder(&mut k2, Point3::new(1.0, 2.0, 3.0), 5.0, 20.0).unwrap();
    let (_, hits_before, _) = k2.curve_box_memo_stats();
    let cyl_box_2 = calculate_tight_bounding_box(&k2, &cyl_copy).unwrap();
    let (_, hits_after, _) = k2.curve_box_memo_stats();
    assert_eq!(corner_bits(&cyl_box_2), corner_bits(&cyl_box_off));
    assert!(
        hits_after >= hits_before + 2,
        "expected >= 2 shared curve memo hits, got {hits_before} -> {hits_after}"
    );

    // Torus exercises general `FaceBox::Exact` memoization in `brep::calculate_tight_bounding_box`.
    let torus = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 3.0).unwrap();
    let t_box_1 = calculate_tight_bounding_box(&k, &torus).unwrap();
    let t_box_off = calculate_tight_bounding_box(&k_off, &torus).unwrap();
    assert_eq!(corner_bits(&t_box_1), corner_bits(&t_box_off));
    assert_box(&t_box_1, [-13.0, -13.0, -3.0, 13.0, 13.0, 3.0], 1e-9);

    let (_, face_hits_before, _) = k2.face_box_memo_stats();
    let torus_copy = create_torus(&mut k2, Point3::new(0.0, 0.0, 0.0), 10.0, 3.0).unwrap();
    let t_box_2 = calculate_tight_bounding_box(&k2, &torus_copy).unwrap();
    let (_, face_hits_after, _) = k2.face_box_memo_stats();
    assert_eq!(corner_bits(&t_box_2), corner_bits(&t_box_off));
    assert!(
        face_hits_after > face_hits_before,
        "expected shared face Exact memo hit on torus, got {face_hits_before} -> {face_hits_after}"
    );
}

/// #25037: warming the face tight-box memo with a `Shared` query never hides
/// `SolidError::PreparationRequired` (missing UV trims or trim-cache trees) from a later
/// `LazyBrep::Prepared` query on the unprepared body.
#[test]
fn prepared_tight_box_matches_cold_and_warm_memo() {
    use solidcore::error::SolidError;
    use solidcore::primitive::api_primitives::create_torus;
    use solidcore::query::brep::LazyBrep;

    let mut k = Kernel {
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    let torus = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 3.0).unwrap();
    let mut plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    let hole = create_cylinder(&mut k, Point3::new(20.0, 15.0, -1.0), 3.0, 12.0).unwrap();
    plate = boolean_difference(&mut k, plate, hole).unwrap();

    for body in [&torus, &plate] {
        let cold_brep = calculate_tight_bounding_box(&k, LazyBrep::Prepared(body));
        let cold_faces: Vec<_> = bp1::faces(body, None)
            .unwrap()
            .into_iter()
            .map(|f| {
                (
                    f,
                    qf3::calculate_tight_bounding_box(&k, LazyBrep::Prepared(body), f),
                )
            })
            .collect();

        // Warm the memo via Shared queries (which lazily prepare on a private copy).
        let _ = calculate_tight_bounding_box(&k, body).unwrap();
        for &(f, _) in &cold_faces {
            let _ = qf3::calculate_tight_bounding_box(&k, body, f).unwrap();
        }

        let warm_brep = calculate_tight_bounding_box(&k, LazyBrep::Prepared(body));
        match (&cold_brep, &warm_brep) {
            (Ok(a), Ok(b)) => assert_eq!(corner_bits(a), corner_bits(b)),
            (
                Err(SolidError::PreparationRequired { .. }),
                Err(SolidError::PreparationRequired { .. }),
            ) => {}
            _ => panic!("brep Prepared mismatch: cold={cold_brep:?}, warm={warm_brep:?}"),
        }

        for (f, cold_face) in cold_faces {
            let warm_face = qf3::calculate_tight_bounding_box(&k, LazyBrep::Prepared(body), f);
            match (&cold_face, &warm_face) {
                (Ok(a), Ok(b)) => assert_eq!(corner_bits(a), corner_bits(b)),
                (
                    Err(SolidError::PreparationRequired { .. }),
                    Err(SolidError::PreparationRequired { .. }),
                ) => {}
                _ => panic!("face {f:?} Prepared mismatch: cold={cold_face:?}, warm={warm_face:?}"),
            }
        }
    }
}
