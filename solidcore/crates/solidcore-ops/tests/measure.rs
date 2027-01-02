//! The measure family on closed forms: mass properties, area, box, point class, gap samples, and
//! the picks' distances and normals.
#![allow(clippy::unwrap_used)]

use std::f64::consts::PI;

use solidcore::math::det::sqrt as root;
use solidcore_ops::face_surface::FaceSurface;
use solidcore_ops::measure::AreaPart;
use solidcore_ops::session;
use solidcore_ops::surface::ruled;
use solidcore_ops::sweep::{planar_faces, Curve as SweepCurve};
use solidcore_ops::{
    make_box, make_cylinder, make_sphere, make_torus, Body, Error, Order, PointClass,
    EDGE_POINTS_MAX,
};
use solidcore_record::brep::{Brep, Curve, Surface};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * b.abs().max(1.0)
}

/// #38453: the tip a block leaves of a cone (#32208's intersect) at size 1000 and 2000 measures.
/// The cone of radius 15s and height 20s based at (30s, 20s, 0), the block 60s x 40s x 25s from
/// z = 20s - d: the tip is a cone of height d = 0.00002 and radius 15d/20, volume pi/3 r^2 d
/// (4.7e-15), its centroid a quarter of the way up from the disc. As built, turned by an exact
/// rotation and turned and moved by (100000, -200000, 50000), as #32208's poses. The disc lies
/// in the middle of the block face's plane, whose uv domain is as wide as the face: its trim
/// points, 79000 out at size 2000, were rounded to half a millionth of the disc, the integral
/// along its trim was no more exact than that, and the step control, held to 1e-9, halved its
/// pieces past their limit (status 1022) in all three poses at size 2000 (the app's own tip,
/// its cone's seam elsewhere, failed so at 1000 too). The bounds: every length was built at
/// world points up to 2.4e5, each off by a few rounding units there (about 3e-11, 1.5e-6 of
/// d), so the volume, a product of three of them, holds to 1e-5 with room, and the centroid,
/// along each axis, to a thousandth of d.
#[test]
fn a_cone_tip_a_block_leaves_far_out_on_its_face_measures() {
    all_fixes();
    let rot = [
        [1.0 / 3.0, 2.0 / 3.0, -2.0 / 3.0, 0.0],
        [2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 0.0],
        [2.0 / 3.0, -2.0 / 3.0, -1.0 / 3.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut far = rot;
    far[3] = [100_000.0, -200_000.0, 50_000.0, 1.0];
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    // a point moved as `Body::transform` moves it: the row `[x, y, z, 1]` times the matrix
    let moved = |m: &[[f64; 4]; 4], p: [f64; 3]| -> [f64; 3] {
        let mut q = [0.0; 3];
        for (j, out) in q.iter_mut().enumerate() {
            *out = p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j];
        }
        q
    };
    let d = 0.00002_f64;
    let mut failures = Vec::new();
    for scale in [1000.0_f64, 2000.0] {
        for (pose, m) in [("origin", identity), ("turned", rot), ("turned+far", far)] {
            let label = format!("scale {scale} {pose}");
            let (r0, h) = (15.0 * scale, 20.0 * scale);
            let cone =
                solidcore_ops::make_cone([30.0 * scale, 20.0 * scale, 0.0], r0, 0.0, h).unwrap();
            let block = make_box(
                [0.0, 0.0, h - d],
                [60.0 * scale, 40.0 * scale, 25.0 * scale],
            )
            .unwrap();
            cone.transform(&m).unwrap();
            block.transform(&m).unwrap();
            let tip = match solidcore_ops::boolean::boolean(
                cone,
                block,
                solidcore_ops::boolean::BooleanOp::Intersect,
            ) {
                Ok(Some(tip)) => tip,
                other => {
                    failures.push(format!("{label}: intersect {other:?}"));
                    continue;
                }
            };
            let r = r0 / h * d;
            let volume = PI / 3.0 * r * r * d;
            let centroid = moved(&m, [30.0 * scale, 20.0 * scale, h - 0.75 * d]);
            match tip.mass_properties(1e-8) {
                Ok(p) => {
                    let off = (0..3)
                        .map(|i| (p.centroid[i] - centroid[i]).abs())
                        .fold(0.0, f64::max);
                    if (p.volume - volume).abs() > 1e-5 * volume || off > 1e-3 * d {
                        failures.push(format!(
                            "{label}: volume {:e} (want {volume:e}), centroid {:?} {off:e} off",
                            p.volume, p.centroid
                        ));
                    }
                }
                Err(e) => failures.push(format!("{label}: {e:?}")),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #25627 (stress corpus S3569): the cylinder r 20 x 60, its top rim rounded 2, a notch r 2.4
/// cut down through the round, and an unequal chamfer (4 by 2) on the notch's edge, as
/// SolidCraft 0.54.0 builds it (its exact B-rep, exported with `export-snapshot --record`).
/// A translation changes no volume, area or inertia about the centroid, and moves the
/// centroid by itself, so the body measures the same wherever it is moved: at 0, 1000, 5000
/// and 10000 along x, to the integration's accuracy. Moved 10000, the mass properties
/// failed with a bare status 1001. By hand, the volume lies between 74428.2 and 75292.8: the
/// cylinder pi 20^2 60 = 75398.224, less the rim round's ring r^2 (1 - pi/4) 2 pi (20 -
/// r (10 - 3 pi) / (3 (4 - pi))) = 105.461 (Pappus), less at most the notch pi 2.4^2 20 =
/// 361.911 and the chamfer's 2 x 4 triangle all round, 4 2 pi 20 = 502.655.
#[test]
fn a_notched_rim_chamfered_body_measures_the_same_moved_far_from_the_origin() {
    use std::io::Read as _;
    all_fixes();
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/issue_25627_notched_rim_chamfer.record.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let record: Brep = serde_json::from_str(&text).unwrap();
    let (at_origin, _) = Body::from_record(&record, true).unwrap();
    let here = at_origin.mass_properties(1e-8).unwrap();
    assert!(
        here.volume > 74428.2 && here.volume < 75292.8,
        "volume {}",
        here.volume
    );
    for x in [1000.0, 5000.0, 10000.0] {
        let (b, _) = Body::from_record(&record, true).unwrap();
        b.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        let m = b
            .mass_properties(1e-8)
            .unwrap_or_else(|e| panic!("moved {x}: {e:?} ({:?})", session::take_failure_detail()));
        assert!(
            near(m.volume, here.volume, 1e-8),
            "moved {x}: volume {} at the origin {}",
            m.volume,
            here.volume
        );
        assert!(near(m.area, here.area, 1e-8), "moved {x}: area {}", m.area);
        assert!(
            near(m.centroid[0], here.centroid[0] + x, 1e-8),
            "moved {x}: centroid {:?}",
            m.centroid
        );
    }
}

/// #33013: a ring 30000 across cut out of a cone base, 0.001 and 0.00002 wide, has the same
/// volume and centroid turned off its axis as on it. Measured along z, a turned ring's face
/// volumes are its extent times its area and cancel to its volume: 5% of it was lost, and a
/// thinner ring could not be measured (a negative volume).
#[test]
fn a_thin_ring_measures_the_same_turned_off_its_axis() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_cone, BooleanOp};
    all_fixes();
    let turns: [[[f64; 3]; 3]; 3] = [
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[1.0, 0.0, 0.0], [0.0, 0.6, -0.8], [0.0, 0.8, 0.6]],
        [
            [0.6, -0.224, 0.768],
            [0.8, 0.168, -0.576],
            [0.0, 0.96, 0.28],
        ],
    ];
    for d in [0.001, 0.00002] {
        // pi times the integral of (30000 - 3z/4)^2 - r^2 for z up to 4d/3, r = 30000 - d: with
        // s = d - 3z/4 the integrand is s (2r + s), whose integral is 4 r d^2 / 3 + 4 d^3 / 9
        let r = 30000.0 - d;
        let exact = PI * (4.0 * r * d * d / 3.0 + 4.0 * d * d * d / 9.0);
        let mut on_axis = None;
        for rows in turns {
            let cone = make_cone([0.0, 0.0, 0.0], 30000.0, 0.0, 40000.0).unwrap();
            let cut = make_cylinder([0.0, 0.0, -10000.0], r, 60000.0).unwrap();
            let ring = boolean(cone, cut, BooleanOp::Subtract).unwrap().unwrap();
            let [a, b, c] = rows;
            ring.transform(&[
                [a[0], a[1], a[2], 0.0],
                [b[0], b[1], b[2], 0.0],
                [c[0], c[1], c[2], 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
            let m = ring
                .mass_properties(1e-8)
                .unwrap_or_else(|e| panic!("d {d} turned {rows:?}: {e:?}"));
            // (relative to the volume itself: `near` floors its scale at 1, which for the
            // smaller ring, 5e-5, would let a percent through)
            assert!(
                (m.volume - exact).abs() <= 1e-6 * exact,
                "d {d} turned {rows:?}: volume {} where it is {exact}",
                m.volume
            );
            // the centroid's height along the axis, z's image `c` (across the ring its place
            // is the small difference of points 30000 apart, as far off on the axis)
            let height = m.centroid[0] * c[0] + m.centroid[1] * c[1] + m.centroid[2] * c[2];
            let &mut on = on_axis.get_or_insert(height);
            assert!(
                (height - on).abs() <= 1e-3 * on,
                "d {d} turned {rows:?}: centroid {:?}, {height} up the axis where it is {on}",
                m.centroid
            );
        }
    }
}

#[test]
fn a_box_mass_properties_are_its_closed_form() {
    all_fixes();
    let b = make_box([1.0, -2.0, 3.0], [1.0, 2.0, 3.0]).unwrap();
    let m = b.mass_properties(1e-8).unwrap();
    assert_eq!(m.requested_accuracy, 1e-8);
    assert!(
        near(m.volume, 6.0, 1e-9) && near(m.area, 22.0, 1e-9),
        "{m:?}"
    );
    for (c, e) in m.centroid.iter().zip([1.5, -1.0, 4.5]) {
        assert!(near(*c, e, 1e-9), "{m:?}");
    }
    for (i, e) in m.moments.iter().zip([6.5, 5.0, 2.5]) {
        assert!(near(*i, e, 1e-8), "{m:?}");
    }
    assert!(m.products.iter().all(|p| p.abs() <= 1e-8), "{m:?}");
    assert_eq!(m.inertia_tensor()[0][0], m.moments[0]);
}

#[test]
fn a_sphere_mass_properties_and_area() {
    all_fixes();
    let s = make_sphere([1.0, 2.0, 3.0], 2.0).unwrap();
    let m = s.mass_properties(1e-8).unwrap();
    let v = 4.0 / 3.0 * PI * 8.0;
    assert!(
        near(m.volume, v, 1e-6) && near(m.area, 16.0 * PI, 1e-6),
        "{m:?}"
    );
    for i in m.moments {
        assert!(near(i, 0.4 * v * 4.0, 1e-6), "{m:?}");
    }
    let a = s.area(1e-8).unwrap();
    assert!(near(a, 16.0 * PI, 1e-6), "{a}");
    assert!(s.area(f64::NAN).is_err() && s.area(0.0).is_err() && s.mass_properties(-1.0).is_err());
}

#[test]
fn a_box_bounds_class_and_counts() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    assert_eq!(b.bounds().unwrap(), ([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]));
    assert_eq!(
        b.classify_point([0.5, 1.0, 1.5]).unwrap(),
        PointClass::Inside
    );
    assert_eq!(
        b.classify_point([5.0, 1.0, 1.5]).unwrap(),
        PointClass::Outside
    );
    assert_eq!(
        b.classify_point([1.0, 1.0, 1.5]).unwrap(),
        PointClass::OnBoundary
    );
    assert!(b.classify_point([f64::INFINITY, 0.0, 0.0]).is_err());
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.solid_count().unwrap(), 1);
}

/// #36483: a point above a turned body's flat top is outside, though the ray fired from it
/// passes a rim within tolerance. The cylinder has radius 2 and height 1 and is turned 1.1 rad
/// about the axis (2, -1, 3). In the cylinder's own frame the ray along world x has the
/// direction d, the x axis turned back; d's z is about -0.004, so it falls slowly. Each point is
/// 3.5 back along d from a point `over` above the rim where d leaves the wall radially, so it
/// is `over` + 3.5 |d.z|, about 0.014, above the top plane, and so outside. The ray meets the
/// top plane only after it has passed the rim, beyond the radius.
#[test]
#[allow(clippy::disallowed_methods)] // the ray's closed form, not ops geometry
fn a_point_above_a_turned_top_is_outside_though_its_ray_passes_the_rim() {
    all_fixes();
    let axis = [2.0, -1.0, 3.0];
    let turn = solidcore_ops::affine::rotation([0.0; 3], axis, 1.1).unwrap();
    let back = solidcore_ops::affine::rotation([0.0; 3], axis, -1.1).unwrap();
    let [dx, dy, dz] = solidcore_ops::affine::apply_point(&back, [1.0, 0.0, 0.0]);
    assert!(dz < -0.004 && dz > -0.0041, "{dz}");
    let radial = solidcore::math::det::sqrt(dx * dx + dy * dy);
    let (qx, qy) = (2.0 * dx / radial, 2.0 * dy / radial);
    let body = make_cylinder([0.0; 3], 2.0, 1.0).unwrap();
    body.transform(&turn).unwrap();
    for over in [5e-6, 1.2e-5, 1.5e-5, 1.8e-5, 5e-5, 1e-3] {
        let p = [qx - 3.5 * dx, qy - 3.5 * dy, 1.0 + over - 3.5 * dz];
        let turned = solidcore_ops::affine::apply_point(&turn, p);
        assert_eq!(
            body.classify_point(turned).unwrap(),
            PointClass::Outside,
            "{over}"
        );
    }
    // the middle of the body is still inside
    let middle = solidcore_ops::affine::apply_point(&turn, [0.0, 0.0, 0.5]);
    assert_eq!(body.classify_point(middle).unwrap(), PointClass::Inside);
}

/// A point just before a turned block is outside, though the ray fired from it along world x
/// passes an edge within tolerance. The block is 16 x 14 x 9 and turned 0.35 rad about y, which
/// makes its edge at x = 8, z = -4.5 the lowest line of the block (checked below). Every point
/// lies `under` that edge, lower than all of the block, and so outside it. The ray passes the
/// edge farther off than the edge's tolerance, but near enough for the end face to take the hit.
#[test]
fn a_point_below_a_turned_block_is_outside_though_its_ray_passes_an_edge() {
    all_fixes();
    let turn = solidcore_ops::affine::rotation([0.0; 3], [0.0, 1.0, 0.0], 0.35).unwrap();
    let [ex, ey, ez] = solidcore_ops::affine::apply_point(&turn, [8.0, 1.25, -4.5]);
    for corner in [[-8.0, 1.25, -4.5], [-8.0, 1.25, 4.5], [8.0, 1.25, 4.5]] {
        assert!(solidcore_ops::affine::apply_point(&turn, corner)[2] > ez + 1.0);
    }
    let block = make_box([-8.0, -7.0, -4.5], [16.0, 14.0, 9.0]).unwrap();
    block.transform(&turn).unwrap();
    for back in [0.7, 24.0] {
        for under in [5e-6, 1.1e-5, 1.3e-5, 1.5e-5, 1.7e-5, 5e-5, 1e-3] {
            assert_eq!(
                block.classify_point([ex - back, ey, ez - under]).unwrap(),
                PointClass::Outside,
                "{under} under the edge, {back} before it"
            );
        }
        // the same ray over the edge starts under the block's slanted bottom, or before it
        assert_eq!(
            block.classify_point([ex - back, ey, ez + 1e-3]).unwrap(),
            PointClass::Outside,
            "{back}"
        );
    }
    assert_eq!(block.classify_point([0.0; 3]).unwrap(), PointClass::Inside);
}

/// Many points at once classify as each does alone, in order, a point that is not finite
/// refused in its place; a batch of only such points is refused point by point.
#[test]
fn a_box_classifies_many_points_as_each_alone() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let points = [
        [0.5, 1.0, 1.5],
        [f64::INFINITY, 0.0, 0.0],
        [5.0, 1.0, 1.5],
        [1.0, 1.0, 1.5],
        [0.0, 0.0, 0.0],
        [0.25, 0.5, 2.5],
    ];
    let batch = b.classify_points(&points).unwrap();
    let alone: Vec<_> = points.iter().map(|&p| b.classify_point(p)).collect();
    assert_eq!(batch, alone);
    assert_eq!(
        batch
            .iter()
            .map(|c| c.as_ref().ok().copied())
            .collect::<Vec<_>>(),
        [
            Some(PointClass::Inside),
            None,
            Some(PointClass::Outside),
            Some(PointClass::OnBoundary),
            Some(PointClass::OnBoundary),
            Some(PointClass::Inside)
        ]
    );
    assert!(b.classify_points(&[]).unwrap().is_empty());
    let refused = b
        .classify_points(&[[f64::NAN, 0.0, 0.0], [0.0, f64::INFINITY, 0.0]])
        .unwrap();
    assert!(refused.len() == 2 && refused.iter().all(Result::is_err));
}

/// Located points are the classified points, each a location where the class names one; an
/// unsure region never arises on a box, whose regions the kernel knows.
#[test]
fn a_box_locates_points_as_it_classifies_them() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let points = [
        [0.5, 1.0, 1.5],
        [f64::INFINITY, 0.0, 0.0],
        [5.0, 1.0, 1.5],
        [1.0, 1.0, 1.5],
    ];
    let located = b.locate_points(&points).unwrap();
    let classified = b.classify_points(&points).unwrap();
    assert_eq!(located.len(), classified.len());
    for (l, c) in located.iter().zip(&classified) {
        let as_class = l.as_ref().ok().map(|l| match l {
            solidcore_ops::PointLocation::OnBoundary => PointClass::OnBoundary,
            solidcore_ops::PointLocation::Inside => PointClass::Inside,
            solidcore_ops::PointLocation::Outside => PointClass::Outside,
            solidcore_ops::PointLocation::Unsure { .. } => panic!("a box has no unsure region"),
        });
        assert_eq!(as_class, c.as_ref().ok().copied());
        assert_eq!(l.is_err(), c.is_err());
    }
    assert_eq!(located[1], Err(Error::Argument));
}

/// A body's own order is its lists as the kernel holds them: a box's 6 faces, 12 edges and 8
/// vertices, and an edge picked by a point is the one at that index of the own order (the
/// nearest edge to a point on it is at distance 0).
#[test]
fn a_box_own_order_names_its_picked_edges() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let order = b.own_order();
    assert_eq!(
        (order.faces.len(), order.edges.len(), order.vertices.len()),
        (6, 12, 8)
    );
    assert_eq!(order.split_edges, 0);
    let at = [0.5, 0.0, 0.0];
    let Ok(picked) = solidcore_ops::pick::edges(&b, &[at], 1e-6).unwrap() else {
        panic!("a point on an edge picks it")
    };
    let p = b
        .edge_closest_point(&order, picked[0], at)
        .unwrap()
        .unwrap();
    assert!(p.distance <= 1e-12, "{p:?}");
}

/// The largest gap sample of an edge against each face of a box is the largest of the gap
/// samples, and an edge lies on the faces it bounds: its largest gap to them is nothing.
#[test]
fn a_box_edge_largest_gap_is_its_largest_sample() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let order = b.own_order();
    let mut bounded = 0;
    for face in 0..order.faces.len() {
        let largest = b.edge_face_largest_gap(&order, 0, face).unwrap();
        let samples = b.edge_face_gap_samples(&order, 0, face).unwrap();
        let most = samples
            .iter()
            .map(|s| s.distance.value)
            .fold(0.0_f64, f64::max);
        assert!(
            (largest - most).abs() <= 1e-12,
            "face {face}: {largest} against {most}"
        );
        if largest <= 1e-12 {
            bounded += 1;
        }
    }
    assert!(bounded >= 2, "an edge lies on the two faces it bounds");
    assert!(b.edge_face_largest_gap(&order, 99, 0).is_err());
}

/// The sample of an edge furthest from a face is given where it is past the limit, with the point
/// of the edge it stands for: none for the two faces of a box the edge bounds. Its furthest point
/// from the other four is one of the box's sizes away: from the two parallel to it all along, from
/// the two at its ends at the other end.
#[test]
fn an_edges_farthest_sample_is_given_past_the_limit() {
    all_fixes();
    let size = [1.0, 2.0, 3.0];
    let b = make_box([0.0; 3], size).unwrap();
    let order = b.own_order();
    let mut off = Vec::new();
    for face in 0..order.faces.len() {
        let largest = b.edge_face_largest_gap(&order, 0, face).unwrap();
        let Some(far) = b.edge_face_farthest_sample(&order, 0, face, 0.01).unwrap() else {
            assert!(largest <= 0.01, "face {face}: {largest}");
            continue;
        };
        assert!((far.distance.value - largest).abs() <= 1e-12, "{far:?}");
        let on = |x: f64, side: f64| x.abs() <= 1e-12 || (x - side).abs() <= 1e-12;
        let on_sides = far
            .edge_point
            .iter()
            .zip(size)
            .filter(|(x, side)| on(**x, *side))
            .count();
        assert!(on_sides >= 2, "a point of the edge: {far:?}");
        let past = b.edge_face_farthest_sample(&order, 0, face, largest + 1e-9);
        assert_eq!(past.unwrap(), None);
        off.push(largest);
    }
    assert_eq!(off.len(), 4, "the edge lies on the two faces it bounds");
    for gap in off {
        assert!(size.iter().any(|s| (gap - s).abs() <= 1e-9), "{gap}");
    }
    assert_eq!(
        b.edge_face_farthest_sample(&order, 0, 0, f64::NAN),
        Err(Error::Argument)
    );
}

/// A check scoped to the whole body is the plain check; a valid box is valid in either scope.
#[test]
fn a_box_checks_the_same_in_either_scope() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let plain = b.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert_eq!(
        b.check_scoped(
            solidcore_ops::check::CheckLevel::All,
            solidcore_ops::check::ValidityScope::Body
        )
        .unwrap(),
        plain
    );
    assert!(plain.is_valid(), "{plain}");
    assert!(b
        .check_scoped(
            solidcore_ops::check::CheckLevel::All,
            solidcore_ops::check::ValidityScope::Stitched
        )
        .unwrap()
        .is_valid());
}

#[test]
fn a_torus_area_is_its_closed_form() {
    all_fixes();
    let t = make_torus([0.0, 0.0, 0.0], 4.0, 1.0).unwrap();
    let a = t.area(1e-8).unwrap();
    assert!(near(a, 16.0 * PI * PI, 1e-6), "{a}");
}

/// `face_distances_within` answers as `face_distances` does per face, for every point the
/// caller's `reach` keeps: on a 30 x 20 x 10 box, the distance from each of several points to
/// each of the six faces. A face the reach cannot cover answers `None` instead of its distance,
/// and the nearest face within the reach is always answered, so a caller that keeps distances
/// within the reach reads the same faces.
#[test]
fn a_batch_of_face_distances_matches_one_face_at_a_time_within_its_reach() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [30.0, 20.0, 10.0]).unwrap();
    let (record, order) = b.to_record().unwrap();
    let points = [
        [15.0, 10.0, 20.0],
        [15.0, 10.0, 5.0],
        [-4.0, 10.0, 5.0],
        [30.5, 10.0, 5.0],
    ];
    let one: Vec<Vec<Option<f64>>> = (0..record.faces.len())
        .map(|f| b.face_distances(&order, f, &points).unwrap())
        .collect();
    // A reach past the box's own size keeps every pair, so the batch must match throughout,
    // entry for entry. This compares the `None`s too: a pair whose shape or solve answers with
    // a status is `None` in both, and neither fails the call.
    let all = b.face_distances_within(&order, &points, 1e3).unwrap();
    assert_eq!(all, one, "every pair kept");
    // A small reach drops the far pairs and keeps the near ones, and each kept distance is the
    // one the per-face call gives.
    let reach = 1.0;
    let near = b.face_distances_within(&order, &points, reach).unwrap();
    assert_eq!(near.len(), one.len());
    let mut kept = 0;
    for (f, (row, want)) in near.iter().zip(&one).enumerate() {
        for (j, (got, want)) in row.iter().zip(want).enumerate() {
            match got {
                Some(d) => {
                    assert_eq!(Some(*d), *want, "face {f} point {j}");
                    kept += 1;
                }
                // Dropped only where the per-face answer is further than the reach: the
                // caller's own test would have discarded it too.
                None => assert!(
                    want.is_none_or(|w| w > reach),
                    "face {f} point {j} dropped at {want:?}"
                ),
            }
        }
    }
    assert!(kept > 0, "the small reach kept nothing");
    // For each point, the nearest face within the reach survives the batch.
    for (j, _) in points.iter().enumerate() {
        let best = one
            .iter()
            .filter_map(|r| r.get(j).copied().flatten())
            .fold(f64::INFINITY, f64::min);
        if best <= reach {
            let got = near
                .iter()
                .filter_map(|r| r.get(j).copied().flatten())
                .fold(f64::INFINITY, f64::min);
            assert_eq!(got, best, "point {j}'s nearest face");
        }
    }
    assert!(b.face_distances_within(&order, &points, -1.0).is_err());
    assert!(b.face_distances_within(&order, &points, f64::NAN).is_err());
    assert!(b
        .face_distances_within(&order, &[[f64::INFINITY, 0.0, 0.0]], 1.0)
        .is_err());
    assert_eq!(
        b.face_distances_within(&order, &[], 1.0).unwrap().len(),
        record.faces.len()
    );
}

/// `surface_distances` on a cylinder of radius 6 from z = 0 to 4, at 15° steps from 7.5°: a point at radius
/// r and height z beside its wall is |r - 6| away (inside, unless an end is nearer), one over an
/// end within its disc |z| or |z - 4|, and one past both the root of the two squares. Each knows
/// its side, also those off the rim, but the points on the wall. A stop ends
/// the call as one, and an argument that is no length or point is refused.
#[test]
#[allow(clippy::disallowed_methods)] // the points' closed form, not ops geometry
fn surface_distances_to_a_cylinder_are_its_closed_form() {
    all_fixes();
    let b = make_cylinder([0.0; 3], 6.0, 4.0).unwrap();
    let (_, order) = b.to_record().unwrap();
    let mut points = Vec::new();
    let mut want = Vec::new();
    for (r, z, d) in [
        (6.0, 1.0, 0.0),
        (9.0, 2.0, 3.0),
        (5.0, 2.0, 1.0),
        (5.0, 3.5, 0.5),
        (3.0, 7.0, 3.0),
        (2.0, -5.0, 5.0),
        (9.0, 8.0, 5.0),
        (906.0, 2.0, 900.0),
    ] {
        for i in 0..24 {
            let (s, c) = ((f64::from(i) + 0.5) * PI / 12.0).sin_cos();
            points.push([r * c, r * s, z]);
            want.push(d);
        }
    }
    let got = b.surface_distances(&order, &points, 0.0).unwrap();
    assert_eq!(got.len(), points.len());
    for ((p, d), want) in points.iter().zip(&got).zip(&want) {
        let (d, material) = d.unwrap();
        assert!(
            (d - want).abs() < 1e-9 * want.max(1.0),
            "{p:?}: {d}, not {want}"
        );
        let (r, over) = (p[0].hypot(p[1]), !(0.0..=4.0).contains(&p[2]));
        let told = d > 1e-6;
        assert_eq!(material, told.then_some(r < 6.0 && !over), "{p:?}");
    }
    // off the wall's seam (y = 0, x > 0), an edge between the wall and itself
    let off_seam = [[9.0, 0.0, 2.0], [5.0, 0.0, 2.0]];
    let seam = b.surface_distances(&order, &off_seam, 0.0).unwrap();
    let sides: Vec<Option<bool>> = seam.iter().map(|n| n.unwrap().1).collect();
    assert_eq!(sides, [Some(false), Some(true)], "{seam:?}");
    // with a slack, points along a face are followed from one to the next: across the top end and
    // off it past its round edge, still over the square its plane is made on
    let mut points: Vec<[f64; 3]> = (0..12).map(|i| [f64::from(i) * 0.5, 0.0, 4.0]).collect();
    points.extend([[5.0, 5.0, 4.0], [4.0, 4.0, 4.0], [4.0, 4.0, 4.5]]);
    let got = b.surface_distances(&order, &points, 1e-6).unwrap();
    for (p, d) in points.iter().zip(&got) {
        let past = (p[0].hypot(p[1]) - 6.0).max(0.0);
        let want = past.hypot(p[2] - 4.0);
        let (d, _) = d.unwrap();
        assert!(
            (-1e-9..=1e-6).contains(&(d - want)),
            "{p:?}: {d}, not {want}"
        );
    }
    assert!(b.surface_distances(&order, &[], 0.0).unwrap().is_empty());
    let argument = |r: Result<Vec<_>, Error>| matches!(r, Err(Error::Argument));
    for slack in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            argument(b.surface_distances(&order, &points, slack)),
            "{slack}"
        );
    }
    assert!(argument(b.surface_distances(
        &order,
        &[[f64::NAN, 0.0, 0.0]],
        0.0
    )));
    let token = solidcore_ops::cancel::CancelToken::after_polls(20);
    let stopped =
        solidcore_ops::cancel::within(&token, || b.surface_distances(&order, &points, 0.0));
    assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
}

/// `surface_distances` off the edges of an L: a 10 mm cube less its quarter x > 5, y > 5. In the
/// material, (4.7, 4.6) is 0.5 from the reentrant edge at (5, 5) and nearer to nothing else;
/// outside, (10.3, -0.4) is 0.5 from the edge at (10, 0). Both know their side, by the two faces
/// there; a point 0.6 off the corner (0, 0, 10) alone does not.
#[test]
fn surface_distances_tell_the_side_off_an_edge() {
    all_fixes();
    let cube = make_box([0.0; 3], [10.0; 3]).unwrap();
    let quarter = make_box([5.0, 5.0, -1.0], [6.0, 6.0, 12.0]).unwrap();
    let l =
        solidcore_ops::boolean::boolean(cube, quarter, solidcore_ops::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    let (_, order) = l.to_record().unwrap();
    let points = [[4.7, 4.6, 5.0], [10.3, -0.4, 5.0], [-0.2, -0.4, 10.4]];
    let got = l.surface_distances(&order, &points, 1e-6).unwrap();
    for (n, (d, side)) in got
        .iter()
        .zip([(0.5, Some(true)), (0.5, Some(false)), (0.6, None)])
    {
        let (distance, material) = n.unwrap();
        assert!(
            (distance - d).abs() < 1e-9 && material == side,
            "{n:?}, not {d} and {side:?}"
        );
    }
}

/// `surface_distances` along the top of a 40 x 30 x 10 plate across its bore of radius 5 at
/// (20, 15): 0 on the plate, and over the bore the way back to its rim, 5 - |x - 20|. Most of the
/// way each point follows the last inside the face without its trims being walked, which must
/// end at the rim, an edge of an inner loop.
#[test]
fn surface_distances_across_a_bore_end_at_its_rim() {
    all_fixes();
    let plate = make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap();
    let bore = make_cylinder([20.0, 15.0, -1.0], 5.0, 12.0).unwrap();
    let bored =
        solidcore_ops::boolean::boolean(plate, bore, solidcore_ops::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    let (_, order) = bored.to_record().unwrap();
    let points: Vec<[f64; 3]> = (0..=144)
        .map(|i| [2.0 + 0.25 * f64::from(i), 15.0, 10.0])
        .collect();
    let got = bored.surface_distances(&order, &points, 1e-6).unwrap();
    for (p, n) in points.iter().zip(&got) {
        let want = (5.0 - (p[0] - 20.0).abs()).max(0.0);
        let (d, _) = n.unwrap();
        assert!((d - want).abs() < 2e-6, "{p:?}: {d}, not {want}");
    }
}

/// A body read from a record does not say which of its faces are rectangles; `area_samples` finds
/// that out, and gives the points it gives on the body the record was made from: a cylinder's of
/// radius 6 and height 4, whose wall's areas add up to 48 pi by the midpoint rule, whose error on
/// strips of 0.5 is far below a thousandth.
#[test]
fn area_samples_of_a_read_body_are_those_of_the_made_one() {
    all_fixes();
    let made = make_cylinder([0.0; 3], 6.0, 4.0).unwrap();
    let (record, order) = made.to_record().unwrap();
    let (read, read_order) = Body::from_record(&record, true).unwrap();
    let of_made = made
        .area_samples(&order, 0.5, 100_000, AreaPart::ALL)
        .unwrap()
        .points;
    let of_read = read
        .area_samples(&read_order, 0.5, 100_000, AreaPart::ALL)
        .unwrap()
        .points;
    assert_eq!(of_made.len(), of_read.len());
    for (x, y) in of_made.iter().zip(&of_read) {
        let same = (0..3).all(|i| (x.point[i] - y.point[i]).abs() < 1e-9);
        assert!(
            same && x.face == y.face && (x.area - y.area).abs() < 1e-9,
            "{x:?}, {y:?}"
        );
    }
    let wall: f64 = of_read
        .iter()
        .filter(|p| (p.point[0] * p.point[0] + p.point[1] * p.point[1] - 36.0).abs() < 1e-9)
        .map(|p| p.area)
        .sum();
    assert!((wall / (48.0 * PI) - 1.0).abs() < 1e-3, "{wall}");
}

/// `surface_distances` to a cone from radius 6 at z = 0 to 2 at z = 4: in the half plane through a
/// point and the axis, the distance to the nearest of the section's three sides, near it, inside
/// it, off its rims and 100 away, all round the axis.
#[test]
#[allow(clippy::disallowed_methods)] // the points' closed form, not ops geometry
fn surface_distances_to_a_cone_are_those_to_its_section() {
    all_fixes();
    let b = solidcore_ops::make_cone([0.0; 3], 6.0, 2.0, 4.0).unwrap();
    let (_, order) = b.to_record().unwrap();
    let side = |p: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        let (d, q) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
        let t = ((q[0] * d[0] + q[1] * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
        (q[0] - t * d[0]).hypot(q[1] - t * d[1])
    };
    let mut points = Vec::new();
    let mut want = Vec::new();
    for (r, z) in [
        (5.0, 3.0),
        (4.5, 1.0),
        (3.0, 2.0),
        (1.0, 3.5),
        (7.0, -1.0),
        (3.0, 5.0),
        (100.0, 2.0),
        (4.0, 60.0),
    ] {
        for i in 0..16 {
            let (s, c) = ((f64::from(i) + 0.5) * PI / 8.0).sin_cos();
            points.push([r * c, r * s, z]);
            let at = [r, z];
            want.push(
                side(at, [0.0, 0.0], [6.0, 0.0])
                    .min(side(at, [6.0, 0.0], [2.0, 4.0]))
                    .min(side(at, [2.0, 4.0], [0.0, 4.0])),
            );
        }
    }
    let got = b.surface_distances(&order, &points, 0.0).unwrap();
    for ((p, n), want) in points.iter().zip(&got).zip(&want) {
        let (d, _) = n.unwrap();
        assert!(
            (d - want).abs() < 1e-8 * want.max(1.0),
            "{p:?}: {d}, not {want}"
        );
    }
}

/// The side a point past a cone's apex is on, whose nearest point is the apex, the end of the
/// wall's seam: above it and beside it outside, and never told to be in the material.
#[test]
#[allow(clippy::disallowed_methods)] // the points' closed form, not ops geometry
fn surface_distances_past_an_apex_do_not_read_the_end_of_an_edge() {
    all_fixes();
    let b = solidcore_ops::make_cone([0.0; 3], 6.0, 0.0, 4.0).unwrap();
    let (_, order) = b.to_record().unwrap();
    let mut points = vec![[0.0, 0.0, 9.0]];
    for (x, y) in [(0.3, 0.0), (0.0, 0.3), (-0.3, 0.0), (0.2, -0.2)] {
        points.push([x, y, 5.0]);
    }
    let got = b.surface_distances(&order, &points, 1e-6).unwrap();
    for (p, n) in points.iter().zip(&got) {
        let (d, material) = n.unwrap();
        let up = p[2] - 4.0;
        let want = (p[0] * p[0] + p[1] * p[1] + up * up).sqrt();
        assert!(
            (d - want).abs() < 1e-6 && material != Some(true),
            "{p:?}: {n:?}, not {want}"
        );
    }
}

/// `material_at_points` along a line at mid height through a cylinder of radius 6 from z = 0 to 4,
/// in steps of 0.25: inside where |x| < 6, untold on the wall. The same with each point's own
/// distance to the surface given as clear of faces, where most take their neighbour's side. That
/// the side is taken and not measured shows where the clear distance is not true: with 100 for a
/// point outside, the one on the axis after it is on its side. A stop ends the call, and a missing or negative
/// distance is refused.
#[test]
fn material_at_points_shares_a_side_within_the_clear_distance() {
    all_fixes();
    let b = make_cylinder([0.0; 3], 6.0, 4.0).unwrap();
    let points: Vec<[f64; 3]> = (-32..=32)
        .map(|i| [f64::from(i) * 0.25, 0.0, 2.0])
        .collect();
    let want: Vec<Option<bool>> = points
        .iter()
        .map(|p| (p[0].abs() != 6.0).then_some(p[0].abs() < 6.0))
        .collect();
    let none = vec![0.0; points.len()];
    assert_eq!(b.material_at_points(&points, &none).unwrap(), want);
    let own: Vec<f64> = points
        .iter()
        .map(|p| {
            let wall = (p[0].abs() - 6.0).abs();
            if p[0].abs() < 6.0 {
                wall.min(2.0)
            } else {
                wall
            }
        })
        .collect();
    assert_eq!(b.material_at_points(&points, &own).unwrap(), want);
    let through = [points[0], [0.0, 0.0, 2.0]];
    let told = b.material_at_points(&through, &[100.0, 0.0]).unwrap();
    assert_eq!(told, [Some(false); 2]);
    assert!(b.material_at_points(&[], &[]).unwrap().is_empty());
    let argument = |r: Result<Vec<Option<bool>>, Error>| matches!(r, Err(Error::Argument));
    assert!(argument(b.material_at_points(&points, &none[1..])));
    assert!(argument(b.material_at_points(&through, &[0.0, -1.0])));
    assert!(argument(
        b.material_at_points(&[[f64::NAN, 0.0, 0.0]], &[0.0])
    ));
    let token = solidcore_ops::cancel::CancelToken::after_polls(5);
    let stopped = solidcore_ops::cancel::within(&token, || b.material_at_points(&points, &none));
    assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
}

/// A ray down the line x = 5, y = -3 from z = 4, beside a 10 mm box at the origin: of the box's
/// edges, the one along x at y = 0, z = 0 is nearest, at (5, 0, 0), 3 from the ray's (5, -3, 0).
#[test]
fn a_ray_beside_a_box_is_nearest_the_edge_it_passes() {
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, order) = b.to_record().unwrap();
    let nearest = (0..order.edges.len())
        .filter_map(|i| {
            b.edge_closest_to_ray(&order, i, [5.0, -3.0, 4.0], [0.0, 0.0, -1.0])
                .unwrap()
        })
        .min_by(|a, c| a.distance.total_cmp(&c.distance))
        .unwrap();
    let close = |p: [f64; 3], q: [f64; 3]| p.iter().zip(q).all(|(a, b)| (a - b).abs() <= 1e-6);
    assert!(near(nearest.distance, 3.0, 1e-6), "{nearest:?}");
    assert!(close(nearest.point, [5.0, 0.0, 0.0]), "{nearest:?}");
    assert!(close(nearest.on_ray, [5.0, -3.0, 0.0]), "{nearest:?}");
    assert_eq!(
        b.edge_closest_to_ray(&order, order.edges.len(), [0.0; 3], [0.0, 0.0, 1.0]),
        Err(Error::Argument)
    );
}

/// A tube: the ruled sheet between the radius-5 circles about z at z = 0 and z = 10, one face.
/// Each circle is the exact rational quadratic on the square around it (Piegl and Tiller, The
/// NURBS Book, 7.5): corners weighted sqrt(2) / 2, the circle's seam at (5, 0).
fn tube() -> (Body, Brep, Order) {
    let r = 5.0;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ring = |z: f64| Curve::RationalSpline {
        knots: vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ],
        homogeneous: [
            (r, 0.0, 1.0),
            (r, r, w),
            (0.0, r, 1.0),
            (-r, r, w),
            (-r, 0.0, 1.0),
            (-r, -r, w),
            (0.0, -r, 1.0),
            (r, -r, w),
            (r, 0.0, 1.0),
        ]
        .map(|(x, y, w)| [x * w, y * w, z * w, w])
        .to_vec(),
    };
    let sheet = ruled(&ring(0.0), &ring(10.0), false).unwrap();
    let (body, _) = Body::from_record(&sheet, false).unwrap();
    let (record, order) = body.to_record().unwrap();
    (body, record, order)
}

/// Whether two points are within 1e-6 of each other in every coordinate.
fn close(p: [f64; 3], q: [f64; 3]) -> bool {
    p.iter().zip(q).all(|(a, b)| (a - b).abs() <= 1e-6)
}

/// A ray along +x at y = 3, z = 4 crosses the radius-5 tube twice, at x = -4 and x = 4 (a 3-4-5
/// triangle in the plane z = 4). From x = -20 the first hit is (-4, 3, 4), 16 along the ray,
/// whatever the direction's length; its (u, v) is on the face it names, the face's own surface
/// evaluating back to the point. From inside the tube only the far side is ahead. The same ray
/// from x = 20 points away from the tube and meets nothing, as does one at y = 6, past the
/// radius; a direction of no length and a coordinate that is not finite are refused.
#[test]
fn a_ray_through_a_tube_hits_its_nearer_side_with_the_face_and_uv() {
    all_fixes();
    let (b, record, order) = tube();
    for direction in [[1.0, 0.0, 0.0], [2.5, 0.0, 0.0], [1e200, 0.0, 0.0]] {
        let hit = b
            .face_hit_by_ray(&order, [-20.0, 3.0, 4.0], direction)
            .unwrap()
            .unwrap();
        assert!(close(hit.point, [-4.0, 3.0, 4.0]), "{hit:?}");
        assert!(near(hit.distance, 16.0, 1e-6), "{hit:?}");
        let on = FaceSurface::of(&record, hit.face)
            .unwrap()
            .point(hit.uv)
            .unwrap();
        assert!(close(on, hit.point), "{hit:?} evaluates to {on:?}");
    }
    let inside = b
        .face_hit_by_ray(&order, [0.0, 3.0, 4.0], [1.0, 0.0, 0.0])
        .unwrap()
        .unwrap();
    assert!(close(inside.point, [4.0, 3.0, 4.0]), "{inside:?}");
    assert!(near(inside.distance, 4.0, 1e-6), "{inside:?}");
    assert_eq!(
        b.face_hit_by_ray(&order, [20.0, 3.0, 4.0], [1.0, 0.0, 0.0]),
        Ok(None)
    );
    assert_eq!(
        b.face_hit_by_ray(&order, [-20.0, 6.0, 4.0], [1.0, 0.0, 0.0]),
        Ok(None)
    );
    for (origin, direction) in [
        ([-20.0, 3.0, 4.0], [0.0, 0.0, 0.0]),
        ([f64::NAN, 3.0, 4.0], [1.0, 0.0, 0.0]),
        ([-20.0, 3.0, 4.0], [f64::INFINITY, 0.0, 0.0]),
    ] {
        assert_eq!(
            b.face_hit_by_ray(&order, origin, direction),
            Err(Error::Argument),
            "{origin:?} {direction:?}"
        );
    }
}

/// Every point where the ray meets a face, nearest first: along +x at y = 3, z = 4 the tube's
/// one face gives (-4, 3, 4) at 16 and (4, 3, 4) at 24, the first where `face_hit_by_ray` lands;
/// at y = 0 the far crossing, (5, 0, 4), is on the seam and still one hit; from inside, only the
/// far side; facing away, none.
/// What is no ray is refused as `face_hit_by_ray` refuses it.
#[test]
fn a_ray_through_a_tube_hits_both_sides_nearest_first() {
    all_fixes();
    let (b, _, order) = tube();
    let hits = b
        .face_hits_by_ray(&order, [-20.0, 3.0, 4.0], [1.0, 0.0, 0.0])
        .unwrap();
    assert_eq!(hits.len(), 2, "{hits:?}");
    for (hit, (at, distance)) in hits
        .iter()
        .zip([([-4.0, 3.0, 4.0], 16.0), ([4.0, 3.0, 4.0], 24.0)])
    {
        assert!(close(hit.point, at), "{hits:?}");
        assert!(near(hit.distance, distance, 1e-6), "{hits:?}");
    }
    let first = b
        .face_hit_by_ray(&order, [-20.0, 3.0, 4.0], [1.0, 0.0, 0.0])
        .unwrap()
        .unwrap();
    assert_eq!(first.face, hits[0].face);
    assert!(close(first.point, hits[0].point), "{first:?} {hits:?}");
    // through the seam: the tube's rings start at (5, 0), so x = 5 is one hit, not two
    let seam = b
        .face_hits_by_ray(&order, [-20.0, 0.0, 4.0], [1.0, 0.0, 0.0])
        .unwrap();
    assert_eq!(seam.len(), 2, "{seam:?}");
    assert!(close(seam[0].point, [-5.0, 0.0, 4.0]), "{seam:?}");
    assert!(close(seam[1].point, [5.0, 0.0, 4.0]), "{seam:?}");
    let inside = b
        .face_hits_by_ray(&order, [0.0, 3.0, 4.0], [1.0, 0.0, 0.0])
        .unwrap();
    assert_eq!(inside.len(), 1, "{inside:?}");
    assert!(close(inside[0].point, [4.0, 3.0, 4.0]), "{inside:?}");
    assert_eq!(
        b.face_hits_by_ray(&order, [20.0, 3.0, 4.0], [1.0, 0.0, 0.0]),
        Ok(vec![])
    );
    assert_eq!(
        b.face_hits_by_ray(&order, [-20.0, 3.0, 4.0], [0.0, 0.0, 0.0]),
        Err(Error::Argument)
    );
}

/// What, the body, the line's point and direction, and the parameters it meets faces at.
type LineCase = (&'static str, Body, [f64; 3], [f64; 3], Vec<f64>);

/// Where a whole line meets a body's faces, both ways from its point, on each face's exact
/// surface, in closed form:
/// - the 10 mm cube at the origin, slanted along (0.6, 0, 0.8) through its centre (5, 5, 5): its
///   top z = 10 at x = 8.75 and its bottom z = 0 at x = 1.25, parameters -6.25 and 6.25; the
///   planes x = 0 and x = 10 it meets at z = -1.67 and 11.67, outside their trims;
/// - the radius-5 cylinder about +Z (z 0..20), along x through (0, 3, 10): its side at x = -4 and
///   4 (a 3-4-5 triangle), parameters -4 and 4, and neither end;
/// - the cone of base radius 6 and top radius 2 over height 8, radius 6 - z/2, along x through
///   (0, 0, 4): its side where the radius is 4, parameters -4 and 4;
/// - the radius-2 sphere about (1, 2, 3), along z through (1.72, 2.96, 3): 1.2 off its axis
///   (0.24 times a 3-4-5 triangle), at z = 3 -+ 1.6, parameters -1.6 and 1.6;
/// - the torus of radii 10 and 2 about +Z, along x through (0, 0, 0): x = -12, -8, 8 and 12;
/// - the rational B-spline tube of radius 5 (z 0..10), along x through (-20, 3, 4): x = -4 and 4,
///   parameters 16 and 24.
///
/// The cone meets the line on its seam (+x) once. Each point is the line's at its parameter. A
/// face index past the faces and a direction of no length are refused.
#[test]
fn a_line_meets_each_kind_of_face_on_its_exact_surface_both_ways() {
    all_fixes();
    let (tube_body, _, _) = tube();
    let cases: Vec<LineCase> = vec![
        (
            "cube",
            make_box([0.0; 3], [10.0; 3]).unwrap(),
            [5.0; 3],
            [0.6, 0.0, 0.8],
            vec![-6.25, 6.25],
        ),
        (
            "cylinder",
            make_cylinder([0.0; 3], 5.0, 20.0).unwrap(),
            [0.0, 3.0, 10.0],
            [1.0, 0.0, 0.0],
            vec![-4.0, 4.0],
        ),
        (
            "cone",
            solidcore_ops::make_cone([0.0; 3], 6.0, 2.0, 8.0).unwrap(),
            [0.0, 0.0, 4.0],
            [1.0, 0.0, 0.0],
            vec![-4.0, 4.0],
        ),
        (
            "sphere",
            make_sphere([1.0, 2.0, 3.0], 2.0).unwrap(),
            [1.72, 2.96, 3.0],
            [0.0, 0.0, 1.0],
            vec![-1.6, 1.6],
        ),
        (
            "torus",
            make_torus([0.0; 3], 10.0, 2.0).unwrap(),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            vec![-12.0, -8.0, 8.0, 12.0],
        ),
        (
            "B-spline tube",
            tube_body,
            [-20.0, 3.0, 4.0],
            [1.0, 0.0, 0.0],
            vec![16.0, 24.0],
        ),
    ];
    for (what, b, through, direction, expected) in cases {
        let (record, order) = b.to_record().unwrap();
        let mut hits = Vec::new();
        for f in 0..record.faces.len() {
            hits.extend(b.face_line_hits(&order, f, through, direction).unwrap());
        }
        hits.sort_by(|x, y| x.parameter.total_cmp(&y.parameter));
        let got: Vec<f64> = hits.iter().map(|h| h.parameter).collect();
        assert_eq!(got.len(), expected.len(), "{what}: {got:?}");
        for (h, t) in hits.iter().zip(&expected) {
            assert!(near(h.parameter, *t, 1e-9), "{what}: {got:?}");
            let on_line = [0, 1, 2].map(|i| through[i] + direction[i] * t);
            assert!(close(h.point, on_line), "{what}: {h:?}");
        }
        assert_eq!(
            b.face_line_hits(&order, record.faces.len(), through, direction),
            Err(Error::Argument),
            "{what}"
        );
        assert_eq!(
            b.face_line_hits(&order, 0, through, [0.0; 3]),
            Err(Error::Argument),
            "{what}"
        );
    }
}

/// A line lying on a face is no single place on it: the face leaves it out and answers, it does
/// not fail (a hole on a cylinder's side drilled along its axis). The radius-5 cylinder about +Z
/// (z 0..20), along z through its side at (3, 4) and on its seam (+x), at z = 10: its side
/// holds the whole line, which meets the body only where it leaves through its ends, z = 0 and
/// z = 20, parameters -10 and 10 (each end face once, on its rim). The 10 mm cube, along x through
/// (5, 5, 10) on its top: the top holds the line, which meets the body where it crosses x = 0 and
/// x = 10, parameters -5 and 5. Every face answers; no face fails.
#[test]
fn a_line_lying_on_a_face_is_left_out_of_its_hits() {
    all_fixes();
    let cases: Vec<LineCase> = vec![
        (
            "cylinder side at (3, 4)",
            make_cylinder([0.0; 3], 5.0, 20.0).unwrap(),
            [3.0, 4.0, 10.0],
            [0.0, 0.0, -1.0],
            vec![-10.0, 10.0],
        ),
        (
            "cylinder seam",
            make_cylinder([0.0; 3], 5.0, 20.0).unwrap(),
            [5.0, 0.0, 10.0],
            [0.0, 0.0, 1.0],
            vec![-10.0, 10.0],
        ),
        (
            "cube top",
            make_box([0.0; 3], [10.0; 3]).unwrap(),
            [5.0, 5.0, 10.0],
            [1.0, 0.0, 0.0],
            vec![-5.0, 5.0],
        ),
    ];
    for (what, b, through, direction, expected) in cases {
        let (record, order) = b.to_record().unwrap();
        let mut hits = Vec::new();
        for f in 0..record.faces.len() {
            let found = b.face_line_hits(&order, f, through, direction);
            let Ok(found) = found else {
                panic!("{what}: face {f}: {found:?}")
            };
            hits.extend(found);
        }
        hits.sort_by(|x, y| x.parameter.total_cmp(&y.parameter));
        let got: Vec<f64> = hits.iter().map(|h| h.parameter).collect();
        assert_eq!(got.len(), expected.len(), "{what}: {got:?}");
        for (h, t) in hits.iter().zip(&expected) {
            assert!(near(h.parameter, *t, 1e-9), "{what}: {got:?}");
            let on_line = [0, 1, 2].map(|i| through[i] + direction[i] * t);
            assert!(close(h.point, on_line), "{what}: {h:?}");
        }
    }
}

/// The one cylindrical side: a cylinder, or a cone of no half angle (a cylinder, as
/// `Cone::is_cylinder` reads a vanishing semi-angle).
fn cylindrical_side(record: &Brep) -> usize {
    let sides: Vec<usize> = record
        .faces
        .iter()
        .enumerate()
        .filter(|(_, face)| match &face.surface {
            Surface::Cylinder { .. } => true,
            Surface::Cone { half_angle, .. } => half_angle.abs() <= 1e-12,
            _ => false,
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(sides.len(), 1, "one cylindrical side, got {sides:?}");
    sides.first().copied().unwrap()
}

/// A near-axial line through a cylinder's seam meets the side once, at the point it is given.
///
/// Radius 20, height 40, axis +Z, base at the origin (`make_cylinder([0.0; 3], 20.0, 40.0)`),
/// seam on +X. Closed form: on x^2 + y^2 = 400 the line (20 + t sin phi, 0, 20 + t cos phi)
/// meets the infinite cylinder at t = 0 and at t = -40/sin phi. t = 0 is on the side (z = 20).
/// The other root has |t| = 40/|sin phi|, which for phi <= 1e-3 is at least about 40000, so z
/// is far outside [0, 40]. The finite side therefore meets the line once, at t = 0. The same
/// line rotated 33 degrees off the seam, through (20 cos 33 degrees, 20 sin 33 degrees, 20) in
/// direction (sin phi cos 33 degrees, sin phi sin 33 degrees, cos phi), is that same one
/// meeting. Exactly along the axis (phi = 0) the line lies on the face and is left out on
/// purpose ([`a_line_lying_on_a_face_is_left_out_of_its_hits`]); it is not a case here. A range
/// is not a meeting: the side must answer one single hit, within 1e-6 of t = 0, whose point is
/// that parameter on the line.
#[test]
fn a_near_axial_line_through_a_cylinders_seam_meets_the_side() {
    all_fixes();
    let body = make_cylinder([0.0; 3], 20.0, 40.0).unwrap();
    let (record, order) = body.to_record().unwrap();
    let side = cylindrical_side(&record);
    // (place, azimuth off the +X seam in degrees, tilt phi off +Z in radians).
    let cases: [(&str, f64, f64); 9] = [
        ("seam", 0.0, 1e-6),
        ("seam", 0.0, 5e-6),
        ("seam", 0.0, 1e-4),
        ("seam", 0.0, 1e-3),
        ("off seam", 33.0, 1e-7),
        ("off seam", 33.0, 1e-6),
        ("off seam", 33.0, 5e-6),
        ("off seam", 33.0, 1e-4),
        ("off seam", 33.0, 1e-3),
    ];
    let mut report = Vec::new();
    let mut failed = false;
    for (place, azimuth_deg, phi) in cases {
        // The azimuth's sine and cosine (33 degrees, written out: this crate computes no geometry),
        // and the tilt's: sin phi = phi to 1e-9 for phi <= 1e-3, cos phi = 1 - phi^2/2 to 5e-14 (the next term is phi^4/24).
        let (sin_a, cos_a) = if azimuth_deg == 0.0 {
            (0.0, 1.0)
        } else {
            (0.544_639_035_015_027, 0.838_670_567_945_424)
        };
        let (sin_p, cos_p) = (phi, 1.0 - phi * phi / 2.0);
        let through = [20.0 * cos_a, 20.0 * sin_a, 20.0];
        let direction = [sin_p * cos_a, sin_p * sin_a, cos_p];
        let line = match body.face_line_hits(&order, side, through, direction) {
            Err(error) => {
                failed = true;
                format!("FAIL {place} phi={phi:.1e}: error {error:?}")
            }
            Ok(hits) => {
                let parameters: Vec<f64> = hits.iter().map(|hit| hit.parameter).collect();
                let one = match hits.as_slice() {
                    [hit] => {
                        let on_line = [0, 1, 2].map(|i| through[i] + direction[i] * hit.parameter);
                        hit.parameter.abs() <= 1e-6 && close(hit.point, on_line)
                    }
                    _ => false,
                };
                if !one {
                    failed = true;
                }
                format!(
                    "{} {place} phi={phi:.1e}: parameters {parameters:?}",
                    if one { "PASS" } else { "FAIL" }
                )
            }
        };
        report.push(line);
    }
    assert!(
        !failed,
        "a near-axial line through a cylinder seam:\n{}",
        report.join("\n")
    );
}

/// A doubly curved face: a ray along +z through (1.72, 2.96) runs (0.72, 0.96) off the axis of
/// the radius-2 sphere about (1, 2, 3), 1.2 from it (a 3-4-5 triangle scaled by 0.24), which
/// leaves sqrt(4 - 1.44) = 1.6 in z: the ray meets the sphere first at z = 3 - 1.6 = 1.4, 11.4
/// along it from z = -10, the face's (u, v) evaluating back to the point.
#[test]
fn a_ray_through_a_sphere_hits_its_near_side() {
    all_fixes();
    let s = make_sphere([1.0, 2.0, 3.0], 2.0).unwrap();
    let (record, order) = s.to_record().unwrap();
    let hit = s
        .face_hit_by_ray(&order, [1.72, 2.96, -10.0], [0.0, 0.0, 1.0])
        .unwrap()
        .unwrap();
    assert!(close(hit.point, [1.72, 2.96, 1.4]), "{hit:?}");
    assert!(near(hit.distance, 11.4, 1e-6), "{hit:?}");
    let on = FaceSurface::of(&record, hit.face)
        .unwrap()
        .point(hit.uv)
        .unwrap();
    assert!(close(on, hit.point), "{hit:?} evaluates to {on:?}");
}

/// The unit vectors along x, y and z.
const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn dot(p: [f64; 3], q: [f64; 3]) -> f64 {
    p.iter().zip(q).map(|(a, b)| a * b).sum()
}

/// The record face of a box that lies in the plane `dot(axis, p) = at`, found from the faces' own
/// surfaces (the point and normal in the middle of each face's domain), apart from any ray.
fn box_face(record: &Brep, order: &Order, axis: [f64; 3], at: f64) -> usize {
    let in_plane: Vec<usize> = (0..order.faces.len())
        .filter(|&f| {
            let surface = FaceSurface::of(record, f).unwrap();
            let [[u0, u1], [v0, v1]] = surface.domain();
            let middle = [(u0 + u1) / 2.0, (v0 + v1) / 2.0];
            let p = surface.point(middle).unwrap();
            let n = surface.normal(middle).unwrap();
            near(dot(axis, p), at, 1e-9) && near(dot(axis, n).abs(), 1.0, 1e-9)
        })
        .collect();
    match in_plane.as_slice() {
        &[face] => face,
        other => unreachable!("faces in {axis:?} . p = {at}: {other:?}"),
    }
}

/// A box [0, 30] x [0, 20] x [0, 10] has six faces, and a ray meets the one whose plane it
/// crosses first: from x = -7 along +x the face x = 0 at 7; from y = 26 along -y the face y = 20
/// at 6; from z = 16 along -z the face z = 10 at 6. From inside, at x = 12, a ray along +x meets
/// the face ahead, x = 30 at 18, not x = 0 behind it; along -y from y = 5 it meets y = 0 at 5.
/// Each face is named by its plane, and its (u, v) evaluates back to the point.
#[test]
fn a_ray_at_a_box_hits_the_face_whose_plane_it_crosses_first() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let (record, order) = b.to_record().unwrap();
    assert_eq!(order.faces.len(), 6);
    for (origin, direction, (axis, at), point, distance) in [
        (
            [-7.0, 5.0, 4.0],
            [1.0, 0.0, 0.0],
            (X, 0.0),
            [0.0, 5.0, 4.0],
            7.0,
        ),
        (
            [10.0, 26.0, 4.0],
            [0.0, -1.0, 0.0],
            (Y, 20.0),
            [10.0, 20.0, 4.0],
            6.0,
        ),
        (
            [12.0, 5.0, 16.0],
            [0.0, 0.0, -1.0],
            (Z, 10.0),
            [12.0, 5.0, 10.0],
            6.0,
        ),
        (
            [12.0, 5.0, 4.0],
            [1.0, 0.0, 0.0],
            (X, 30.0),
            [30.0, 5.0, 4.0],
            18.0,
        ),
        (
            [12.0, 5.0, 4.0],
            [0.0, -1.0, 0.0],
            (Y, 0.0),
            [12.0, 0.0, 4.0],
            5.0,
        ),
    ] {
        let hit = b
            .face_hit_by_ray(&order, origin, direction)
            .unwrap()
            .unwrap();
        assert_eq!(
            hit.face,
            box_face(&record, &order, axis, at),
            "{origin:?} {direction:?}: {hit:?}"
        );
        assert!(close(hit.point, point), "{hit:?}");
        assert!(near(hit.distance, distance, 1e-6), "{hit:?}");
        let on = FaceSurface::of(&record, hit.face)
            .unwrap()
            .point(hit.uv)
            .unwrap();
        assert!(close(on, point), "{hit:?} evaluates to {on:?}");
    }
}

/// A ray crossing a face's plane outside its trim does not hit it. On the box [0, 2]^3 the ray
/// from (-1.5, 6, 1) along (3, -4, 0) (unit (0.6, -0.8, 0)) crosses the plane x = 0 at (0, 4, 1),
/// above the face there, and then meets the face y = 2 at (1.5, 2, 1), 5 along it (a 3-4-5
/// triangle). A disk of radius 5 in z = 0 is hit at (2, 1, 0) from either side, 10 from z = 10
/// or z = -10; a ray down through (4, 4), sqrt(32) from the centre, crosses the disk's plane
/// outside the disk and meets nothing.
#[test]
fn a_ray_through_a_faces_plane_outside_its_trim_misses_that_face() {
    all_fixes();
    let b = make_box([0.0; 3], [2.0; 3]).unwrap();
    let (record, order) = b.to_record().unwrap();
    let hit = b
        .face_hit_by_ray(&order, [-1.5, 6.0, 1.0], [3.0, -4.0, 0.0])
        .unwrap()
        .unwrap();
    assert_eq!(hit.face, box_face(&record, &order, Y, 2.0), "{hit:?}");
    assert!(close(hit.point, [1.5, 2.0, 1.0]), "{hit:?}");
    assert!(near(hit.distance, 5.0, 1e-6), "{hit:?}");

    let disk = planar_faces(&[SweepCurve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: 0.0,
        end: 2.0 * PI,
    }])
    .unwrap();
    let (_, order) = disk.to_record().unwrap();
    assert_eq!(order.faces.len(), 1);
    for (z, direction) in [(10.0, [0.0, 0.0, -1.0]), (-10.0, [0.0, 0.0, 1.0])] {
        let hit = disk
            .face_hit_by_ray(&order, [2.0, 1.0, z], direction)
            .unwrap()
            .unwrap();
        assert_eq!(hit.face, 0, "{hit:?}");
        assert!(close(hit.point, [2.0, 1.0, 0.0]), "{hit:?}");
        assert!(near(hit.distance, 10.0, 1e-6), "{hit:?}");
    }
    assert_eq!(
        disk.face_hit_by_ray(&order, [4.0, 4.0, 10.0], [0.0, 0.0, -1.0]),
        Ok(None)
    );
}

/// A ray through an edge meets both of its faces at the same distance and returns one of them:
/// on the box [0, 2]^3 the ray from (-3, -4, 1) along (3, 4, 0) passes the edge x = 0, y = 0 at
/// (0, 0, 1), 5 along it; the face is x = 0 or y = 0, whichever, and its (u, v) evaluates to the
/// point on the edge.
#[test]
fn a_ray_through_a_box_edge_hits_one_of_its_two_faces_on_the_edge() {
    all_fixes();
    let b = make_box([0.0; 3], [2.0; 3]).unwrap();
    let (record, order) = b.to_record().unwrap();
    let hit = b
        .face_hit_by_ray(&order, [-3.0, -4.0, 1.0], [3.0, 4.0, 0.0])
        .unwrap()
        .unwrap();
    let faces = [
        box_face(&record, &order, X, 0.0),
        box_face(&record, &order, Y, 0.0),
    ];
    assert!(
        faces.contains(&hit.face),
        "{hit:?} is on neither of {faces:?}"
    );
    assert!(close(hit.point, [0.0, 0.0, 1.0]), "{hit:?}");
    assert!(near(hit.distance, 5.0, 1e-6), "{hit:?}");
    let on = FaceSurface::of(&record, hit.face)
        .unwrap()
        .point(hit.uv)
        .unwrap();
    assert!(close(on, [0.0, 0.0, 1.0]), "{hit:?} evaluates to {on:?}");
}

/// Every face at an edge or a corner, once, at one point and distance, in the record's face order:
/// on the box [0, 2]^3 the ray from (-3, -4, 1) along (3, 4, 0) meets the faces x = 0 and y = 0
/// on their edge at (0, 0, 1), 5 along it, then leaves through y = 2 at 7.5; the ray from
/// (-1, -1, -1) along (1, 1, 1) meets the three faces x = 0, y = 0, z = 0 at the corner (0, 0, 0),
/// sqrt 3 along it, and x = 2, y = 2, z = 2 at (2, 2, 2), 3 sqrt 3 along it (compared squared:
/// ops takes no square roots). `face_hit_by_ray` names one of the first.
#[test]
fn a_ray_through_a_box_edge_or_corner_hits_every_face_there_once() {
    all_fixes();
    let b = make_box([0.0; 3], [2.0; 3]).unwrap();
    let (record, order) = b.to_record().unwrap();
    // each group: its distance squared and its faces
    let cases = [
        (
            [-3.0, -4.0, 1.0],
            [3.0, 4.0, 0.0],
            vec![(25.0, vec![(X, 0.0), (Y, 0.0)]), (56.25, vec![(Y, 2.0)])],
        ),
        (
            [-1.0; 3],
            [1.0; 3],
            vec![
                (3.0, vec![(X, 0.0), (Y, 0.0), (Z, 0.0)]),
                (27.0, vec![(X, 2.0), (Y, 2.0), (Z, 2.0)]),
            ],
        ),
    ];
    for (origin, direction, groups) in cases {
        let hits = b.face_hits_by_ray(&order, origin, direction).unwrap();
        let mut rest = hits.as_slice();
        for (squared, planes) in &groups {
            let mut faces: Vec<usize> = planes
                .iter()
                .map(|&(axis, at)| box_face(&record, &order, axis, at))
                .collect();
            faces.sort_unstable();
            assert!(rest.len() >= faces.len(), "{hits:?}");
            let (here, after) = rest.split_at(faces.len());
            assert_eq!(
                here.iter().map(|h| h.face).collect::<Vec<_>>(),
                faces,
                "{hits:?}"
            );
            for hit in here {
                assert_eq!((hit.point, hit.distance), (here[0].point, here[0].distance));
                assert!(
                    near(hit.distance * hit.distance, *squared, 1e-9),
                    "{hits:?}"
                );
            }
            rest = after;
        }
        assert!(rest.is_empty(), "{hits:?}");
        let first = b
            .face_hit_by_ray(&order, origin, direction)
            .unwrap()
            .unwrap();
        assert!(
            hits.iter()
                .take_while(|h| h.distance == hits[0].distance)
                .any(|h| h.face == first.face),
            "{first:?} {hits:?}"
        );
    }
}

#[test]
fn a_box_face_holds_the_points_on_it_and_no_others() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [30.0, 20.0, 10.0]).unwrap();
    let (record, order) = b.to_record().unwrap();
    let top = (0..record.faces.len())
        .find(|&f| {
            b.point_on_face(&order, f, [15.0, 10.0, 10.0], 1e-6)
                .unwrap()
                .is_some()
        })
        .unwrap();
    let on = b
        .point_on_face(&order, top, [15.0, 10.0, 10.0], 1e-6)
        .unwrap()
        .unwrap();
    assert!(
        on.iter()
            .zip([15.0, 10.0, 10.0])
            .all(|(a, e)| (a - e).abs() < 1e-6),
        "{on:?}"
    );
    // in the face's plane but off its trim, and off its plane
    assert_eq!(
        b.point_on_face(&order, top, [45.0, 10.0, 10.0], 1e-6)
            .unwrap(),
        None
    );
    assert_eq!(
        b.point_on_face(&order, top, [15.0, 10.0, 12.0], 1e-6)
            .unwrap(),
        None
    );
    assert!(b
        .point_on_face(&order, record.faces.len(), [15.0, 10.0, 10.0], 1e-6)
        .is_err());
}

/// The record face of `b` that holds `p`.
fn face_holding(b: &Body, order: &Order, p: [f64; 3]) -> usize {
    (0..order.faces.len())
        .find(|&f| b.point_on_face(order, f, p, 1e-6).unwrap().is_some())
        .unwrap()
}

/// A cut across a sheet's edge runs past it: points 3 mm above the square sheet [0, 20]^2 at
/// z = 0, from over its middle to 200 mm past its edge at x = 20, are 3 mm off the sheet's
/// plane all along, where the trimmed face reads the overshoot past the edge, hypot(d, 3) at
/// d past it (compared squared, d^2 + 9).
#[test]
fn points_above_a_sheet_and_past_its_edge_read_their_height_off_its_surface() {
    all_fixes();
    let corners = [
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [20.0, 20.0, 0.0],
        [0.0, 20.0, 0.0],
    ];
    let sides: Vec<SweepCurve> = (0..4)
        .map(|i| SweepCurve::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect();
    let b = planar_faces(&sides).unwrap();
    let (_, order) = b.to_record().unwrap();
    let points: Vec<[f64; 3]> = (0..=21)
        .map(|i| [10.0 + 10.0 * f64::from(i), 10.0, 3.0])
        .collect();
    let gaps = b.face_surface_gaps(&order, 0, &points).unwrap();
    let trimmed = b.face_distances(&order, 0, &points).unwrap();
    for ((p, gap), trimmed) in points.iter().zip(&gaps).zip(&trimmed) {
        assert!(gap.is_some_and(|g| near(g, 3.0, 1e-9)), "{p:?}: {gap:?}");
        let past = (p[0] - 20.0).max(0.0);
        assert!(
            trimmed.is_some_and(|t| near(t * t, past * past + 9.0, 1e-6)),
            "{p:?}: {trimmed:?}"
        );
    }
}

/// The unit directions in the plane whose coordinates are rational, from the Pythagorean
/// triples 3-4-5, 5-12-13, 8-15-17 and 20-99-101, both ways round and in all four quadrants,
/// with the axes: 36 directions round the turn, two of them (99/101, ±20/101) about 0.2 rad
/// either side of +x.
fn rational_directions() -> Vec<[f64; 2]> {
    let mut d = vec![[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];
    for (a, b, c) in [
        (3.0, 4.0, 5.0),
        (5.0, 12.0, 13.0),
        (8.0, 15.0, 17.0),
        (20.0, 99.0, 101.0),
    ] {
        for (x, y) in [(a / c, b / c), (b / c, a / c)] {
            for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
                d.push([sx * x, sy * y]);
            }
        }
    }
    d
}

/// Points round a closed surface, across its seam wherever it lies, read their true distance
/// off it: on the side of a cylinder of radius 5 and height 10 about +z, points at radius 8 and
/// at radius 2 in 36 directions round the axis ([`rational_directions`]) read 3, and a point of
/// its axis reads 5 (a whole circle of the side nearest it); on a sphere of radius 2, points at
/// radius 7 read 5: its poles and the axes' points, and the 48 points (±2, ±3, ±6) with their
/// coordinates in every order (2^2 + 3^2 + 6^2 = 7^2).
#[test]
fn points_round_a_closed_surface_read_their_distance_across_its_seam() {
    all_fixes();
    let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let (_, order) = c.to_record().unwrap();
    let side = face_holding(&c, &order, [5.0, 0.0, 5.0]);
    let ring = |r: f64, z: f64| -> Vec<[f64; 3]> {
        rational_directions()
            .iter()
            .map(|[x, y]| [r * x, r * y, z])
            .collect()
    };
    for (r, z) in [(8.0, 5.0), (2.0, 5.0), (8.0, 0.5), (8.0, 9.5)] {
        let gaps = c.face_surface_gaps(&order, side, &ring(r, z)).unwrap();
        for (i, gap) in gaps.iter().enumerate() {
            assert!(
                gap.is_some_and(|g| near(g, 3.0, 1e-9)),
                "radius {r} height {z} step {i}: {gap:?}"
            );
        }
    }
    let axis = c
        .face_surface_gaps(&order, side, &[[0.0, 0.0, 5.0]])
        .unwrap();
    assert!(axis[0].is_some_and(|g| near(g, 5.0, 1e-9)), "{axis:?}");

    let s = make_sphere([0.0; 3], 2.0).unwrap();
    let (_, order) = s.to_record().unwrap();
    let mut points = vec![
        [0.0, 0.0, 7.0],
        [0.0, 0.0, -7.0],
        [7.0, 0.0, 0.0],
        [-7.0, 0.0, 0.0],
        [0.0, 7.0, 0.0],
        [0.0, -7.0, 0.0],
    ];
    for [a, b, c] in [
        [2.0, 3.0, 6.0],
        [2.0, 6.0, 3.0],
        [3.0, 2.0, 6.0],
        [3.0, 6.0, 2.0],
        [6.0, 2.0, 3.0],
        [6.0, 3.0, 2.0],
    ] {
        for [sx, sy, sz] in [
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [1.0, -1.0, 1.0],
            [-1.0, -1.0, 1.0],
            [1.0, 1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, -1.0, -1.0],
            [-1.0, -1.0, -1.0],
        ] {
            points.push([sx * a, sy * b, sz * c]);
        }
    }
    let gaps = s.face_surface_gaps(&order, 0, &points).unwrap();
    for (p, gap) in points.iter().zip(&gaps) {
        assert!(gap.is_some_and(|g| near(g, 5.0, 1e-9)), "{p:?}: {gap:?}");
    }
}

/// Points beside a surface read `None`. The ruled sheet between the lines (0, 0, 0)-(10, 0, 0)
/// and (0, 10, 0)-(10, 10, 5) is the bilinear patch S(s, t) = (10 s, 10 t, 5 s t), no analytic
/// surface, bounded by its domain [0, 1]^2. Off its sides the nearest point of it is on a side,
/// held there and not square to the patch: (20, 5, 0) past s = 1, (5, -8, 3) past t = 0 (its
/// nearest point (5, 0, 0), where `(0, -8, 3) . S_t = -72.5`), (-6, 5, -2) past s = 0. Over its
/// middle (5, 5, 1.25), 3 along the unit normal `(-1, -1, 4) / sqrt(18)`, that is
/// `(-1, -1, 4) / sqrt(2)`, the point reads 3.
///
/// The tube of radius 5 from z = 0 to z = 10 ([`tube`]) reads 3 at points 3 off it across its
/// seam at (5, 0) (1e-9 either side, and at (99/101, ±20/101) times 8) and square over its end
/// circle; the analytic cylinder of the same size is its definition, unbounded along its axis,
/// so the points off its ends, 8 or 2 from its axis, read 3.
#[test]
fn points_beside_a_surface_read_none() {
    all_fixes();
    let rule = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let sheet = ruled(
        &rule([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
        &rule([0.0, 10.0, 0.0], [10.0, 10.0, 5.0]),
        false,
    )
    .unwrap();
    let (patch, _) = Body::from_record(&sheet, false).unwrap();
    let (_, order) = patch.to_record().unwrap();
    let beside = [[20.0, 5.0, 0.0], [5.0, -8.0, 3.0], [-6.0, 5.0, -2.0]];
    let gaps = patch.face_surface_gaps(&order, 0, &beside).unwrap();
    assert_eq!(gaps, vec![None; beside.len()]);
    let unit = std::f64::consts::FRAC_1_SQRT_2;
    let over = [5.0 - unit, 5.0 - unit, 1.25 + 4.0 * unit];
    let gap = patch.face_surface_gaps(&order, 0, &[over]).unwrap();
    assert!(gap[0].is_some_and(|g| near(g, 3.0, 1e-9)), "{gap:?}");

    let (t, _, order) = tube();
    let seam = [
        [8.0, 0.0, 10.0],
        [8.0, 1e-9, 5.0],
        [8.0, -1e-9, 5.0],
        [8.0 * 99.0 / 101.0, 8.0 * 20.0 / 101.0, 2.0],
        [8.0 * 99.0 / 101.0, -8.0 * 20.0 / 101.0, 2.0],
    ];
    let over = t.face_surface_gaps(&order, 0, &seam).unwrap();
    for (p, gap) in seam.iter().zip(&over) {
        assert!(gap.is_some_and(|g| near(g, 3.0, 1e-9)), "{p:?}: {gap:?}");
    }

    let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let (_, order) = c.to_record().unwrap();
    let side = face_holding(&c, &order, [5.0, 0.0, 5.0]);
    let off_the_ends = [
        [8.0, 0.0, 13.0],
        [0.0, 8.0, 10.5],
        [-2.0, 0.0, 12.0],
        [0.0, -8.0, -4.0],
    ];
    let gaps = c.face_surface_gaps(&order, side, &off_the_ends).unwrap();
    for (p, gap) in off_the_ends.iter().zip(&gaps) {
        assert!(gap.is_some_and(|g| near(g, 3.0, 1e-9)), "{p:?}: {gap:?}");
    }
}

/// The quarter ring between radii 10 and 12 about (40, 0, 0) in the plane y = 0, on the side of
/// +x and +z: the section of the bends below.
fn quarter_ring() -> Vec<SweepCurve> {
    let center = [40.0, 0.0, 0.0];
    let quarter = 0.5 * PI;
    vec![
        // (40 + 12, 0, 0) to (40, 0, 12)
        SweepCurve::Arc {
            center,
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 12.0,
            start: 0.0,
            end: quarter,
        },
        SweepCurve::Line {
            start: [40.0, 0.0, 12.0],
            end: [40.0, 0.0, 10.0],
        },
        // (40, 0, 10) to (40 + 10, 0, 0)
        SweepCurve::Arc {
            center,
            axis: [0.0, 1.0, 0.0],
            reference: [0.0, 0.0, 1.0],
            radius: 10.0,
            start: 0.0,
            end: quarter,
        },
        SweepCurve::Line {
            start: [50.0, 0.0, 0.0],
            end: [52.0, 0.0, 0.0],
        },
    ]
}

/// [`quarter_ring`] turned a ninth of a half turn (20 degrees) about z: a bend whose two round
/// faces are quarter rounds of the tori of ring radius 40 and tube radii 12 and 10.
fn quarter_ring_bend() -> Body {
    solidcore_ops::sweep::revolve(&quarter_ring(), [0.0; 3], [0.0, 0.0, 1.0], PI / 9.0, true)
        .unwrap()
}

/// The point of the tube of radius `r` of [`quarter_ring_bend`]'s tori at 3-4-5 round the tube,
/// `(40 + 0.6 r, 0.8 r)` in (distance from the axis, height), turned atan(20/99), 11.4 degrees,
/// about the axis: inside the bend's 20 degrees.
fn on_the_bend(r: f64) -> [f64; 3] {
    let from_axis = 40.0 + 0.6 * r;
    [from_axis * 99.0 / 101.0, from_axis * 20.0 / 101.0, 0.8 * r]
}

/// A small round's torus is read whole, however far the points lie: a torus of ring radius 40 and
/// tube radius r about z is |hypot(d - 40, z) - r| from a point d from the axis at height z. The
/// points are at tube distances 100, 50, 15 and 5 (6-8-10, 3-4-5 and 9-12-15 triangles), all
/// round the axis and the tube, most of them over no part of the quarter round itself. The
/// surface used to be continued past the quarter round by the distance to the farthest point,
/// which it can be by no more than 3 pi / 4 r (28.3 and 23.6), and the whole reading was refused.
#[test]
fn points_far_from_a_small_round_read_their_distance_off_its_whole_torus() {
    all_fixes();
    let b = quarter_ring_bend();
    let (_, order) = b.to_record().unwrap();
    let points = [
        ([100.0, 0.0, 80.0], 100.0),
        ([-70.0, 0.0, -40.0], 50.0),
        ([0.0, 31.0, -12.0], 15.0),
        ([0.0, -43.0, 4.0], 5.0),
        ([24.0, -32.0, 5.0], 5.0),
    ];
    let at: Vec<[f64; 3]> = points.iter().map(|(p, _)| *p).collect();
    for r in [12.0, 10.0] {
        let face = face_holding(&b, &order, on_the_bend(r));
        let gaps = b.face_surface_gaps(&order, face, &at).unwrap();
        assert_eq!(gaps.len(), points.len());
        for ((p, from_tube), gap) in points.iter().zip(&gaps) {
            let want = (from_tube - r).abs();
            assert!(
                gap.is_some_and(|g| near(g, want, 1e-9)),
                "tube {r}, {p:?}: {gap:?}, not {want}"
            );
        }
    }
}

/// The bend's wall, 2 thick, holds the point halfway through it and none far from it: on the far
/// side of the ring, and 60 along the straight run a bend goes on into (over no part of the bend).
#[test]
fn a_small_rounds_wall_holds_no_point_far_from_it() {
    all_fixes();
    let b = quarter_ring_bend();
    let (_, order) = b.to_record().unwrap();
    let faces = [12.0, 10.0].map(|r| face_holding(&b, &order, on_the_bend(r)));
    let holds = |p: [f64; 3]| {
        solidcore_ops::offset_wall::offset_wall_holds(&b, &order, faces, 2.0, &[p], 1e-6).unwrap()
    };
    assert!(holds(on_the_bend(11.0)));
    assert!(!holds([-51.0, 0.0, 0.0]));
    assert!(!holds([51.0, -60.0, 0.0]));
}

/// A bend that goes on into a straight run is one wall, 2 thick with nothing inside it, however
/// long the run is. The run's flat side at x = 40 shares no edge with the bend's round faces, so
/// its middle is tried against their wall; from a run about 28 long on, that point was too far
/// for the round's continuation, and the pair was refused.
#[test]
fn a_bend_is_read_as_a_wall_beside_a_run_of_any_length() {
    all_fixes();
    let limits = solidcore_ops::offset_wall::WallLimits {
        min_thickness: 0.1,
        max_thickness: 3.5,
        max_draft_degrees: 10.0,
        slack: 1e-6,
        tolerance: 0.05,
        tolerance_share: 0.01,
    };
    for length in [20.0, 60.0] {
        let run = solidcore_ops::sweep::extrude(
            &quarter_ring(),
            [0.0, -1.0, 0.0],
            length,
            0.0,
            solidcore_ops::sweep::DraftCorner::default(),
            true,
        )
        .unwrap();
        let b = solidcore_ops::boolean::union_all(vec![quarter_ring_bend(), run]).unwrap();
        let (_, order) = b.to_record().unwrap();
        let mut faces = [12.0, 10.0].map(|r| face_holding(&b, &order, on_the_bend(r)));
        faces.sort_unstable();
        let walls =
            solidcore_ops::offset_wall::offset_walls(&b, &order, &faces, &[], &limits).unwrap();
        assert_eq!(walls.len(), 1, "run {length}: {walls:?}");
        let wall = &walls[0];
        assert_eq!(wall.faces, faces);
        assert_eq!(wall.refused, None, "run {length}");
        assert_eq!(wall.blocked, None, "run {length}");
        let thickness = wall.thickness.unwrap();
        assert!(
            thickness.iter().all(|&t| near(t, 2.0, 1e-6)),
            "run {length}: {thickness:?}"
        );
    }
}

/// A point that is not finite, or a face past the faces, is refused.
#[test]
fn face_surface_gaps_refuse_hostile_input() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, order) = b.to_record().unwrap();
    for p in [
        [f64::NAN, 0.0, 0.0],
        [0.0, f64::INFINITY, 0.0],
        [0.0, 0.0, f64::NEG_INFINITY],
    ] {
        assert_eq!(
            b.face_surface_gaps(&order, 0, &[[1.0; 3], p]),
            Err(Error::Argument)
        );
    }
    assert_eq!(
        b.face_surface_gaps(&order, order.faces.len(), &[[1.0; 3]]),
        Err(Error::Argument)
    );
    assert_eq!(
        b.face_surface_gaps(&order, 0, &[]).unwrap(),
        Vec::<Option<f64>>::new()
    );
}

/// A ray fired at a body meets its exact faces: straight down onto a 10 mm box, the top face at
/// distance 10; down beside a sphere of radius 2 about (1, 2, 3) at 1 from its axis, the sphere
/// at z = 3 + √3, a point of the surface, not of a facet; through an edge of the box, that edge;
/// past the box, nothing; a coordinate that is not finite or a direction of no length is refused.
#[test]
fn a_fired_ray_meets_the_exact_face_edge_or_nothing() {
    use solidcore_ops::RayEntity;
    all_fixes();
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, order) = b.to_record().unwrap();
    let top = b
        .fire_ray(&order, [3.0, 4.0, 20.0], [0.0, 0.0, -2.0])
        .unwrap()
        .unwrap();
    assert!(near(top.distance, 10.0, 1e-12), "{top:?}");
    let RayEntity::Face(f) = top.entity else {
        panic!("{top:?}")
    };
    let n = b.face_plane_normal(&order, f).unwrap().unwrap().value;
    assert!(near(n[2], 1.0, 1e-12), "the top face's normal {n:?}");
    let edge = b
        .fire_ray(&order, [10.0, 5.0, 20.0], [0.0, 0.0, -1.0])
        .unwrap()
        .unwrap();
    assert!(
        matches!(edge.entity, RayEntity::Edge(_)) && near(edge.distance, 10.0, 1e-9),
        "{edge:?}"
    );
    assert_eq!(
        b.fire_ray(&order, [30.0, 5.0, 20.0], [0.0, 0.0, -1.0])
            .unwrap(),
        None
    );
    assert_eq!(
        b.fire_ray(&order, [3.0, 4.0, 20.0], [0.0, 0.0, 1.0])
            .unwrap(),
        None
    );
    assert_eq!(
        b.fire_ray(&order, [f64::NAN, 4.0, 20.0], [0.0, 0.0, -1.0]),
        Err(Error::Argument)
    );
    assert_eq!(
        b.fire_ray(&order, [3.0, 4.0, 20.0], [0.0; 3]),
        Err(Error::Argument)
    );

    let s = make_sphere([1.0, 2.0, 3.0], 2.0).unwrap();
    let (_, order) = s.to_record().unwrap();
    let hit = s
        .fire_ray(&order, [1.0, 3.0, 20.0], [0.0, 0.0, -1.0])
        .unwrap()
        .unwrap();
    assert!(matches!(hit.entity, RayEntity::Face(_)), "{hit:?}");
    assert!(
        near(20.0 - hit.distance, 3.0 + 1.732_050_807_568_877_2, 1e-9),
        "{hit:?}"
    );
}

/// #44192: a ray that starts on a flat face and runs along it meets the edge where the face ends,
/// not the face at its start, and the edge, which does not tell which side the ray comes from, is
/// the answer all the same. On the top of a 10 mm box, from its middle: the edge x = 10
/// at 5, and along (0.6, 0.8) the edge y = 10 at 5 / 0.8 = 6.25, before x = 10 at 5 / 0.6. On the
/// top of a cylinder of radius 5: its rim at 5 from the middle, and from (1, 2) along +y at
/// sqrt(25 - 1) - 2.
#[test]
fn a_ray_along_a_flat_face_meets_the_edge_where_the_face_ends() {
    use solidcore_ops::RayEntity;
    all_fixes();
    let bx = make_box([0.0; 3], [10.0; 3]).unwrap();
    let rod = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    for (body, origin, direction, distance) in [
        (&bx, [5.0, 5.0, 10.0], [1.0, 0.0, 0.0], 5.0),
        (&bx, [5.0, 4.0, 10.0], [-1.0, 0.0, 0.0], 5.0),
        (&bx, [5.0, 5.0, 10.0], [0.6, 0.8, 0.0], 6.25),
        // from the edge where the face begins, across it
        (&bx, [0.0, 5.0, 10.0], [1.0, 0.0, 0.0], 10.0),
        (&rod, [0.0, 0.0, 10.0], [-1.0, 0.0, 0.0], 5.0),
        (&rod, [1.0, 2.0, 10.0], [0.0, 1.0, 0.0], root(24.0) - 2.0),
    ] {
        let hit = body
            .fire_ray(&body.own_order(), origin, direction)
            .unwrap()
            .unwrap();
        assert!(
            matches!(hit.entity, RayEntity::Edge(_)) && near(hit.distance, distance, 1e-9),
            "{origin:?} {direction:?}: {hit:?}, not an edge at {distance}"
        );
    }
    // the rim begins and ends at the vertex (5, 0, 10), which is named rather than the rim
    let hit = rod
        .fire_ray(&rod.own_order(), [0.0, 0.0, 10.0], [1.0, 0.0, 0.0])
        .unwrap()
        .unwrap();
    assert!(
        matches!(hit.entity, RayEntity::Vertex(_)) && near(hit.distance, 5.0, 1e-6),
        "{hit:?}"
    );
}

/// The flat sheet at z = 0 bounded by the lines through `corners`.
fn flat_sheet(corners: &[[f64; 2]]) -> Body {
    let ends = corners.iter().cycle().skip(1);
    let sides: Vec<SweepCurve> = corners
        .iter()
        .zip(ends)
        .map(|(&[x0, y0], &[x1, y1])| SweepCurve::Line {
            start: [x0, y0, 0.0],
            end: [x1, y1, 0.0],
        })
        .collect();
    planar_faces(&sides).unwrap()
}

/// #44192: a ray along an open sheet meets the free edge where the sheet ends, though no other face
/// is there to cross; it was answered with nothing. On the square [0, 10]^2 from its middle: the
/// edge x = 10 at 10 - 5 = 5, along (0.6, 0.8) the edge y = 10 at 5 / 0.8 = 6.25, and along the
/// diagonal the corner (10, 10) at 5 sqrt(2). On a sheet with a notch from x = 10 to 20 above
/// y = 5, along y = 8 from x = 4: the notch's near side at 10 - 4 = 6, not its far side at 16 nor
/// the sheet's end at 26. From the middle of the edge x = 10 away from the sheet there is nothing.
#[test]
fn a_ray_along_an_open_sheet_meets_the_free_edge_where_it_ends() {
    use solidcore_ops::RayEntity;
    all_fixes();
    let square = flat_sheet(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    let notched = flat_sheet(&[
        [0.0, 0.0],
        [30.0, 0.0],
        [30.0, 10.0],
        [20.0, 10.0],
        [20.0, 5.0],
        [10.0, 5.0],
        [10.0, 10.0],
        [0.0, 10.0],
    ]);
    for (body, origin, direction, distance) in [
        (&square, [5.0, 5.0, 0.0], [1.0, 0.0, 0.0], 5.0),
        (&square, [5.0, 5.0, 0.0], [0.6, 0.8, 0.0], 6.25),
        (&notched, [4.0, 8.0, 0.0], [1.0, 0.0, 0.0], 6.0),
    ] {
        let hit = body
            .fire_ray(&body.own_order(), origin, direction)
            .unwrap()
            .unwrap_or_else(|| panic!("{origin:?} {direction:?}: nothing"));
        assert!(
            matches!(hit.entity, RayEntity::Edge(_)) && near(hit.distance, distance, 1e-9),
            "{origin:?} {direction:?}: {hit:?}, not an edge at {distance}"
        );
    }
    let hit = square
        .fire_ray(&square.own_order(), [5.0, 5.0, 0.0], [1.0, 1.0, 0.0])
        .unwrap()
        .unwrap();
    assert!(
        matches!(hit.entity, RayEntity::Vertex(_)) && near(hit.distance, 5.0 * root(2.0), 1e-6),
        "{hit:?}"
    );
    let hit = square.fire_ray(&square.own_order(), [10.0, 5.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(matches!(hit, Ok(None)), "{hit:?}");
}

/// #44192: a ray along a box's top towards its rounded edge meets the edge where the flat top ends.
/// The round touches the ray there and does not cross it. A 10 mm box with the edge x = 10, z = 10
/// rounded at 2: the round's axis lies at x = 8, z = 8, so the top ends at x = 8, 8 - 5 = 3 from
/// its middle line. The round falls from the ray by `d^2 / (2 r)` at `d` past that edge, so a
/// touch found to the default tolerance 1e-5 lies within `sqrt(2 * 1e-5 * 2)`, under 0.01, of it.
#[test]
fn a_ray_along_a_flat_face_meets_the_edge_of_a_round_that_touches_it() {
    use solidcore_ops::RayEntity;
    all_fixes();
    let bx = make_box([0.0; 3], [10.0; 3]).unwrap();
    let edge = solidcore_ops::pick::edges(&bx, &[[10.0, 5.0, 10.0]], 1e-3)
        .unwrap()
        .unwrap();
    solidcore_ops::blend(
        &bx,
        solidcore_ops::Blend::Round,
        &edge,
        &[2.0],
        &[],
        solidcore_ops::Corners::Filled,
    )
    .unwrap();
    for y in [2.0, 5.0] {
        let hit = bx
            .fire_ray(&bx.own_order(), [5.0, y, 10.0], [1.0, 0.0, 0.0])
            .unwrap()
            .unwrap();
        assert!(
            matches!(hit.entity, RayEntity::Edge(_)) && (hit.distance - 3.0).abs() <= 0.01,
            "y {y}: {hit:?}"
        );
    }
}

/// #44192: only a ray that runs along the face it starts on is answered with what comes next. From the
/// middle of a box's top, a ray into the box and one away from it are refused as before, also at a
/// shallow slope of 1 in 1000. A ray that leaves a cylinder's wall along its tangent meets nothing.
#[test]
fn a_ray_that_leaves_the_face_it_starts_on_is_refused() {
    all_fixes();
    let bx = make_box([0.0; 3], [10.0; 3]).unwrap();
    for direction in [
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, -1e-3],
        [1.0, 0.0, 1e-3],
    ] {
        let hit = bx.fire_ray(&bx.own_order(), [5.0, 5.0, 10.0], direction);
        assert!(hit.is_err(), "{direction:?}: {hit:?}");
    }
    let rod = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let hit = rod.fire_ray(&rod.own_order(), [5.0, 0.0, 5.0], [0.0, 1.0, 0.0]);
    assert!(matches!(hit, Ok(None)), "{hit:?}");
}

/// #44192: the case it was found in. A box joined to a cylinder of radius 12 whose top is level with
/// the box's bottom: along that bottom, from its far edge y = 20 and from just past it, the ray
/// meets the cylinder's rim, at y = sqrt(144 - x^2).
#[test]
fn a_ray_along_a_flat_face_meets_the_round_it_ends_at() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::RayEntity;
    all_fixes();
    let body = boolean(
        make_box([-10.0, 10.0, 0.0], [20.0, 10.0, 5.0]).unwrap(),
        make_cylinder([0.0, 0.0, -5.0], 12.0, 5.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    for x in [-4.0, 0.0, 1.3, 4.0] {
        for y in [20.0, 20.0 - 1e-3, 15.0] {
            let hit = body
                .fire_ray(&body.own_order(), [x, y, 0.0], [0.0, -1.0, 0.0])
                .unwrap()
                .unwrap();
            assert!(
                matches!(hit.entity, RayEntity::Edge(_))
                    && near(hit.distance, y - root(144.0 - x * x), 1e-6),
                "x {x}, y {y}: {hit:?}"
            );
        }
    }
}

/// #44192: a ray tangent to a cylinder's rim meets the rim where it touches it: at (0, -5, 10), 20 from
/// the start. The touch is found to the ray's tolerance `t` across the rim, so along the ray to
/// `sqrt(2 t r)`: for r = 5 and t up to the default 1e-5, 0.01.
#[test]
fn a_ray_tangent_to_a_round_edge_meets_the_edge() {
    use solidcore_ops::RayEntity;
    all_fixes();
    let rod = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let hit = rod
        .fire_ray(&rod.own_order(), [-20.0, -5.0, 10.0], [1.0, 0.0, 0.0])
        .unwrap()
        .unwrap();
    assert!(
        matches!(hit.entity, RayEntity::Edge(_)) && (hit.distance - 20.0).abs() <= 0.01,
        "{hit:?}"
    );
}

/// Rays fired together, over the search structure the body keeps, answer each as `fire_ray`
/// answers it alone, in order: a face, an edge, misses, a ray that is no ray (its own error,
/// the others still answered), on a box and on a sphere; no rays, no answers.
#[test]
fn rays_fired_together_answer_each_as_fired_alone() {
    all_fixes();
    let rays = [
        ([3.0, 4.0, 20.0], [0.0, 0.0, -2.0]),
        ([10.0, 5.0, 20.0], [0.0, 0.0, -1.0]),
        ([30.0, 5.0, 20.0], [0.0, 0.0, -1.0]),
        ([f64::NAN, 4.0, 20.0], [0.0, 0.0, -1.0]),
        ([3.0, 4.0, 20.0], [0.0, 0.0, 1.0]),
        ([3.0, 4.0, 20.0], [0.0; 3]),
        ([1.0, 3.0, 20.0], [0.0, 0.0, -1.0]),
        ([5.0, -20.0, 5.0], [0.0, 1.0, 0.0]),
        ([1.0, 2.0, -20.0], [0.0, 0.0, 1.0]),
    ];
    for b in [
        make_box([0.0; 3], [10.0; 3]).unwrap(),
        make_sphere([1.0, 2.0, 3.0], 2.0).unwrap(),
    ] {
        let (_, order) = b.to_record().unwrap();
        let together = b.fire_rays(&order, &rays).unwrap();
        let alone: Vec<_> = rays
            .iter()
            .map(|&(o, d)| b.fire_ray(&order, o, d))
            .collect();
        assert_eq!(together, alone);
        assert_eq!(together[3], Err(Error::Argument));
        assert_eq!(together[5], Err(Error::Argument));
        assert!(together.iter().any(|r| matches!(r, Ok(Some(_)))));
        assert_eq!(b.fire_rays(&order, &[]).unwrap(), Vec::new());
    }
}

/// #24499: a body built from a record has no UV trims yet (each ray's solve prepares the ones
/// it reaches) and its first ray makes the search structure the body then keeps. Rays fired at
/// it one after another, over that kept structure, answer as each ray fired at a body of its
/// own, fresh from the record (no trims, no kept structure): also after a ray that fails part
/// way (one starting on the box's top face, whose call puts the body back), and again on a
/// second pass over the same body.
#[test]
fn rays_over_a_kept_structure_answer_as_on_a_fresh_body() {
    all_fixes();
    let rays = [
        ([3.0, 4.0, 20.0], [0.0, 0.0, -1.0]),
        ([3.0, 4.0, 10.0], [0.0, 0.0, -1.0]),
        ([10.0, 5.0, 20.0], [0.0, 0.0, -1.0]),
        ([5.0, -20.0, 5.0], [0.0, 1.0, 0.0]),
        ([1.0, 3.0, 20.0], [0.0, 0.0, -1.0]),
        ([1.0, 2.0, -20.0], [0.0, 0.0, 1.0]),
        ([30.0, 5.0, 20.0], [0.0, 0.0, -1.0]),
    ];
    for made in [
        make_box([0.0; 3], [10.0; 3]).unwrap(),
        make_sphere([1.0, 2.0, 3.0], 2.0).unwrap(),
    ] {
        let (record, _) = made.to_record().unwrap();
        let (b, order) = Body::from_record(&record, true).unwrap();
        let kept = b.fire_rays(&order, &rays).unwrap();
        let fresh: Vec<_> = rays
            .iter()
            .map(|&(o, d)| {
                let (f, f_order) = Body::from_record(&record, true).unwrap();
                f.fire_ray(&f_order, o, d)
            })
            .collect();
        assert_eq!(kept, fresh);
        assert!(kept.iter().any(|r| matches!(r, Ok(Some(_)))));
        let again: Vec<_> = rays
            .iter()
            .map(|&(o, d)| b.fire_ray(&order, o, d))
            .collect();
        assert_eq!(again, kept);
    }
}

/// Along each straight edge of a 1 x 2 x 3 box, `edge_points` gives `n` points evenly inside
/// the edge: one point is `edge_middle`'s, and of three points the middle one is at the edge's
/// middle and each is a quarter of the edge's length from its neighbours, so none is at an end.
/// `EDGE_POINTS_MAX` points all lie inside the edge. A count of 0 or past `EDGE_POINTS_MAX`,
/// and an edge the body does not have, are refused.
#[test]
fn edge_points_spread_evenly_inside_an_edge_and_refuse_a_bad_count() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let (_, order) = b.to_record().unwrap();
    // Squared distances: each check below compares them with a squared length.
    let dist2 =
        |p: [f64; 3], q: [f64; 3]| p.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f64>();
    let most = EDGE_POINTS_MAX as usize;
    for edge in 0..12 {
        let middle = b.edge_middle(&order, edge).unwrap();
        let length = b.edge_length(&order, edge, 1e-9).unwrap();
        let one = b.edge_points(&order, edge, 1).unwrap();
        assert_eq!(one.len(), 1);
        assert!(close(one[0], middle), "{one:?} vs {middle:?}");
        let three = b.edge_points(&order, edge, 3).unwrap();
        assert_eq!(three.len(), 3);
        assert!(close(three[1], middle), "{three:?} vs {middle:?}");
        for w in three.windows(2) {
            assert!(
                near(dist2(w[0], w[1]), length * length / 16.0, 1e-9),
                "{three:?}"
            );
        }
        let many = b.edge_points(&order, edge, most).unwrap();
        assert_eq!(many.len(), most);
        for p in &many {
            // Inside the edge: nearer the middle than half its length, never at an end.
            let reach = length / 2.0 - length / 200.0;
            assert!(
                dist2(*p, middle) < reach * reach,
                "{p:?} is at or past an end"
            );
        }
        for bad in [0, most + 1, usize::MAX] {
            assert!(
                matches!(b.edge_points(&order, edge, bad), Err(Error::Argument)),
                "a count of {bad}"
            );
        }
    }
    assert!(matches!(b.edge_points(&order, 12, 3), Err(Error::Argument)));
}

/// On a cylinder of radius 5 and height 10 about the z axis, every edge lies on its side: each
/// point `edge_points` gives is 5 from the axis and between z 0 and 10. On each rim circle (an
/// edge whose points share one z) the points are all different, none is at the rim's ends, and
/// the one point of a count of 1, and the middle one of 3, are `edge_middle`'s.
#[test]
fn edge_points_lie_on_the_circles_of_a_cylinder() {
    all_fixes();
    let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let (record, order) = c.to_record().unwrap();
    let mut rims = 0;
    for edge in 0..record.edges.len() {
        let points = c.edge_points(&order, edge, 9).unwrap();
        assert_eq!(points.len(), 9);
        for p in &points {
            assert!(near(p[0] * p[0] + p[1] * p[1], 25.0, 1e-9), "{p:?}");
            assert!(p[2] > -1e-9 && p[2] < 10.0 + 1e-9, "{p:?}");
        }
        if !points.iter().all(|p| (p[2] - points[0][2]).abs() <= 1e-9) {
            continue;
        }
        rims += 1;
        for (i, p) in points.iter().enumerate() {
            for q in points.iter().skip(i + 1) {
                assert!(!close(*p, *q), "{points:?}");
            }
        }
        let middle = c.edge_middle(&order, edge).unwrap();
        assert!(close(c.edge_points(&order, edge, 1).unwrap()[0], middle));
        assert!(close(c.edge_points(&order, edge, 3).unwrap()[1], middle));
    }
    assert_eq!(rims, 2, "the cylinder's two rims");
}

/// The line helpers the app's hole start uses: a direction made unit (and refused when it has no
/// length or a bad coordinate), the nearer of two meetings with ties going ahead, a point along a
/// line, and a distance measured across a surface.
#[test]
fn line_helpers_make_unit_choose_the_nearer_meeting_and_measure_across() {
    assert_eq!(
        solidcore_ops::unit_direction([0.0, 0.0, 5.0]),
        Some([0.0, 0.0, 1.0])
    );
    assert_eq!(solidcore_ops::unit_direction([0.0; 3]), None);
    assert_eq!(solidcore_ops::unit_direction([f64::NAN, 0.0, 1.0]), None);
    assert_eq!(
        solidcore_ops::nearer_line_meeting(Some(3.0), Some(2.0)),
        Some(-2.0)
    );
    assert_eq!(
        solidcore_ops::nearer_line_meeting(Some(2.0), Some(2.0)),
        Some(2.0)
    );
    assert_eq!(
        solidcore_ops::nearer_line_meeting(None, Some(4.0)),
        Some(-4.0)
    );
    assert_eq!(solidcore_ops::nearer_line_meeting(None, None), None);
    assert_eq!(
        solidcore_ops::point_along_line([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], -2.0),
        Some([1.0, 2.0, 1.0])
    );
    // Off a surface along its normal (z): only the z gap counts across it; on it, plain distance.
    let across =
        solidcore_ops::distance_across_surface([0.0, 0.0, 1.0], [0.0, 0.0, 0.0], [3.0, 0.0, 3.0])
            .unwrap();
    assert!((across - 2.0).abs() < 1e-12, "{across}");
    let plain =
        solidcore_ops::distance_across_surface([0.0; 3], [0.0; 3], [3.0, 4.0, 0.0]).unwrap();
    assert!((plain - 5.0).abs() < 1e-12, "{plain}");
}

/// A body that names its geometry owners by keys the check cannot know (its naming scheme
/// `Unknown`) is refused by the check, scoped or not: the check runs on a copy, named afresh,
/// and the refusal reads the body's own scheme. A body named by its maker is checked.
#[test]
fn a_body_of_unknown_naming_is_refused_by_the_check() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    b.kernel()
        .set_naming(solidcore::topology::NamingScheme::Unknown);
    assert!(matches!(
        b.check(solidcore_ops::check::CheckLevel::All),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        b.check_scoped(
            solidcore_ops::check::CheckLevel::All,
            solidcore_ops::check::ValidityScope::Stitched
        ),
        Err(Error::Unsupported(_))
    ));
    b.kernel()
        .set_naming(solidcore::topology::NamingScheme::Caller);
    assert!(b.check(solidcore_ops::check::CheckLevel::All).is_ok());
}

/// The proved normal angle interval, each against its closed form:
/// - a box's top: `[0, 0]` from `+z`, `pi / 2` from `+x`, `pi` from `-z`;
/// - the convex side of a strip of a radius-40 cylinder across `y` in `[-10, 10]`: from
///   `+x` its normals turn up to `asin(10 / 40)`, so the interval starts at 0 and ends at or
///   past that, within 0.03 (whole or split at the seam);
/// - the concave side of the same strip (the box less the cylinder), whose outward normals
///   point back at the axis: from `+x` the interval ends at pi and starts at or below
///   `pi - asin(10 / 40)`, within 0.03;
/// - a cap of a radius-5 sphere (`|y|, |z| <= 1`): from `+x` its normals turn up to
///   `acos(sqrt(23) / 5)` at its corners, the end within 0.06 of it (whole, or split in two
///   at the sphere's seam, each half bounded over its own wider ball);
/// - a whole tube and a whole sphere prove nothing across the axis; along it, a whole
///   cylinder, frustum or pointed tip's side proves its one angle; a bad index or direction is refused.
#[test]
fn a_face_normal_angle_interval_holds_every_normal_s_angle() {
    use solidcore_ops::sweep::{revolve, Curve};
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let (_, order) = b.to_record().unwrap();
    let top = (0..order.faces.len())
        .find(|&f| b.face_plane_normal(&order, f).unwrap().unwrap().value[2] > 0.99)
        .unwrap();
    let at = |d: [f64; 3]| {
        b.face_normal_angle_interval(&order, top, d)
            .unwrap()
            .unwrap()
    };
    let [lo, hi] = at([0.0, 0.0, 2.0]);
    assert!(lo <= 0.0 && (0.0..=1e-9).contains(&hi), "{lo} {hi}");
    let [lo, hi] = at([1.0, 0.0, 0.0]);
    assert!(lo <= PI / 2.0 && near(lo, PI / 2.0, 1e-9), "{lo}");
    assert!(hi >= PI / 2.0 && near(hi, PI / 2.0, 1e-9), "{hi}");
    let [lo, hi] = at([0.0, 0.0, -1.0]);
    assert!(near(lo, PI, 1e-9) && hi >= PI, "{lo} {hi}");
    assert_eq!(
        b.face_normal_angle_interval(&order, top, [0.0; 3]).unwrap(),
        None
    );
    assert!(matches!(
        b.face_normal_angle_interval(&order, top, [f64::NAN, 0.0, 1.0]),
        Err(Error::Argument)
    ));
    assert!(matches!(
        b.face_normal_angle_interval(&order, order.faces.len(), [0.0, 0.0, 1.0]),
        Err(Error::Argument)
    ));

    // asin(10 / 40) and acos(sqrt(23) / 5), written out: ops tests compute no geometry
    let strip_turn = 0.252_680_255_142_078_65;
    let cap_turn = 0.286_756_552_211_548_67;
    let curved = |body: &Body| -> Vec<[f64; 2]> {
        let (_, order) = body.to_record().unwrap();
        (0..order.faces.len())
            .filter(|&f| body.face_plane_normal(&order, f).unwrap().is_none())
            .map(|f| {
                body.face_normal_angle_interval(&order, f, [1.0, 0.0, 0.0])
                    .unwrap()
                    .unwrap()
            })
            .collect()
    };
    let block = || make_box([30.0, -10.0, -1.0], [20.0, 20.0, 4.0]).unwrap();
    let tube = || make_cylinder([0.0; 3], 40.0, 2.0).unwrap();
    let convex = solidcore_ops::boolean::boolean(
        tube(),
        block(),
        solidcore_ops::boolean::BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    let got = curved(&convex);
    assert!(!got.is_empty());
    let hi = got.iter().fold(0.0_f64, |m, i| m.max(i[1]));
    assert!(got.iter().all(|i| i[0] <= 0.0), "{got:?}");
    assert!(
        (strip_turn..strip_turn + 0.03).contains(&hi),
        "{hi} against {strip_turn}"
    );
    let concave = solidcore_ops::boolean::boolean(
        block(),
        tube(),
        solidcore_ops::boolean::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let got = curved(&concave);
    assert!(!got.is_empty());
    let lo = got.iter().fold(PI, |m, i| m.min(i[0]));
    assert!(got.iter().all(|i| i[1] >= PI), "{got:?}");
    assert!(
        (PI - strip_turn - 0.03..=PI - strip_turn).contains(&lo),
        "{lo} against {}",
        PI - strip_turn
    );
    let cap = solidcore_ops::boolean::boolean(
        make_sphere([0.0; 3], 5.0).unwrap(),
        make_box([3.0, -1.0, -1.0], [5.0, 2.0, 2.0]).unwrap(),
        solidcore_ops::boolean::BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    // the sphere's seam may split the cap in two, each half in a wider ball
    let got = curved(&cap);
    assert!((1..=2).contains(&got.len()), "{got:?}");
    let hi = got.iter().fold(0.0_f64, |m, i| m.max(i[1]));
    assert!(got.iter().all(|i| i[0] <= 0.0), "{got:?}");
    assert!(
        (cap_turn..cap_turn + 0.06).contains(&hi),
        "{hi} against {cap_turn}"
    );

    for whole in [
        make_cylinder([0.0; 3], 5.0, 20.0).unwrap(),
        make_sphere([0.0; 3], 5.0).unwrap(),
    ] {
        let (_, order) = whole.to_record().unwrap();
        for f in 0..order.faces.len() {
            if whole.face_plane_normal(&order, f).unwrap().is_none() {
                let got = whole
                    .face_normal_angle_interval(&order, f, [1.0, 0.0, 0.0])
                    .unwrap();
                assert_eq!(got, None, "face {f}");
            }
        }
    }
    // Along the axis a whole turn's normals all make one angle with it: a quarter turn on a
    // cylinder; on a frustum of radius 10 at z = 0 to 5 at z = 10, atan(1 / 2) from square
    // to the axis, up, so a quarter turn less that from up and a quarter turn more from down.
    let tilt = 0.463_647_609_000_806_1;
    for (whole, want) in [
        (make_cylinder([0.0; 3], 5.0, 20.0).unwrap(), PI / 2.0),
        (
            solidcore_ops::make_cone([0.0; 3], 10.0, 5.0, 10.0).unwrap(),
            PI / 2.0 - tilt,
        ),
    ] {
        let (_, order) = whole.to_record().unwrap();
        let side = (0..order.faces.len())
            .find(|&f| whole.face_plane_normal(&order, f).unwrap().is_none())
            .unwrap();
        for (d, want) in [([0.0, 0.0, 1.0], want), ([0.0, 0.0, -1.0], PI - want)] {
            let [lo, hi] = whole
                .face_normal_angle_interval(&order, side, d)
                .unwrap()
                .unwrap();
            assert!(
                lo <= want && want <= hi && hi - lo < 1e-9,
                "{lo} {hi} {want}"
            );
        }
    }
    // A pointed tip, (r, z) from (10, 10) to the apex (0, 20): from down its normals are
    // all three eighths of a turn.
    let pts = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 0.0, 10.0],
        [0.0, 0.0, 20.0],
    ];
    let lines: Vec<Curve> = (0..pts.len())
        .map(|i| Curve::Line {
            start: pts[i],
            end: pts[(i + 1) % pts.len()],
        })
        .collect();
    let tip = revolve(&lines, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();
    let (_, order) = tip.to_record().unwrap();
    let got: Vec<_> = (0..order.faces.len())
        .filter_map(|f| {
            tip.face_normal_angle_interval(&order, f, [0.0, 0.0, -1.0])
                .unwrap()
        })
        .collect();
    let want = 0.75 * PI;
    assert!(
        got.iter()
            .any(|&[lo, hi]| lo <= want && want <= hi && hi - lo < 1e-9),
        "{got:?}"
    );
}

/// #41983: the wall of a half-round notch in an extruded outline is read in as few steps as the
/// wall of the same arc bulging outward, and either way the interval holds the closed form. The
/// arc is of radius 1 about (10, 5), in the side at x = 10 of a 10 mm square: from `+z` every
/// normal is a quarter turn away, and from `+x` they turn from 0, at the arc's middle, to a
/// quarter turn at its ends. The notch's wall has its arc along its second parameter: its
/// pieces were halved along the wall's straight lines too, so there were as many as the square
/// of the bulge's.
#[test]
fn a_notch_s_wall_is_read_in_as_few_steps_as_a_bulge_s() {
    use solidcore_ops::cancel::{self, CancelToken};
    use solidcore_ops::sweep::{extrude, DraftCorner};
    all_fixes();
    let corners = [
        [10.0, 6.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 4.0, 0.0],
    ];
    let mut steps = Vec::new();
    // from (10, 4) to (10, 6): the bulge anticlockwise by (11, 5), the notch clockwise by (9, 5)
    for axis in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
        let mut outline = vec![SweepCurve::Arc {
            center: [10.0, 5.0, 0.0],
            axis,
            reference: [0.0, -1.0, 0.0],
            radius: 1.0,
            start: 0.0,
            end: PI,
        }];
        outline.extend(corners.windows(2).map(|w| SweepCurve::Line {
            start: w[0],
            end: w[1],
        }));
        let up = [0.0, 0.0, 1.0];
        let body = extrude(&outline, up, 10.0, 0.0, DraftCorner::Curvature, true).unwrap();
        let (_, order) = body.to_record().unwrap();
        let walls: Vec<usize> = (0..order.faces.len())
            .filter(|&f| body.face_plane_normal(&order, f).unwrap().is_none())
            .collect();
        assert_eq!(walls.len(), 1, "{walls:?}");
        for (d, want) in [
            (up, [PI / 2.0, PI / 2.0]),
            ([1.0, 0.0, 0.0], [0.0, PI / 2.0]),
        ] {
            let token = CancelToken::after_polls(u64::MAX);
            let got = cancel::within(&token, || {
                body.face_normal_angle_interval(&order, walls[0], d)
            });
            let [lo, hi] = got.unwrap().unwrap();
            assert!(
                lo <= want[0] && want[0] - lo < 0.021,
                "{lo} against {want:?}"
            );
            assert!(
                hi >= want[1] && hi - want[1] < 0.021,
                "{hi} against {want:?}"
            );
            steps.push(token.polls().unwrap());
        }
    }
    let (bulge, notch) = (steps[0] + steps[1], steps[2] + steps[3]);
    assert!(notch <= 2 * bulge, "{notch} against {bulge}: {steps:?}");
}

/// `Body::curve_face_gap_bound` bounds a spline and a conic on a face near 0, bounds a lifted
/// spline at its shift, rejects out-of-range face indices, returns `None` for invalid interval
/// or floor, and honours cancellation.
#[test]
fn curve_face_gap_bound_bounds_splines_and_conics_and_honours_cancel() {
    use solidcore_ops::cancel::{self, CancelToken};
    use solidcore_ops::curve_gap::GapCurve;
    use solidcore_record::brep::Frame;

    all_fixes();
    let b = make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    let order = b.own_order();
    assert_eq!(order.faces.len(), 6);

    let on_top = GapCurve::new(&Curve::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[2.0, 0.0, 33.0], [10.0, 16.0, 33.0]],
    })
    .unwrap();
    let bounds_all: Vec<f64> = (0..6)
        .map(|f| {
            b.curve_face_gap_bound(&order, f, &on_top, [0.0, 1.0], 1e-9)
                .unwrap()
                .unwrap()
        })
        .collect();
    let zero_faces: Vec<usize> = bounds_all
        .iter()
        .enumerate()
        .filter_map(|(f, &d)| (d < 1e-9).then_some(f))
        .collect();
    assert_eq!(zero_faces.len(), 1, "exactly the top face: {bounds_all:?}");
    let top = zero_faces[0];

    let lifted = GapCurve::new(&Curve::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[2.0, 0.0, 35.5], [10.0, 16.0, 35.5]],
    })
    .unwrap();
    let gap = b
        .curve_face_gap_bound(&order, top, &lifted, [0.0, 1.0], 1e-9)
        .unwrap()
        .unwrap();
    assert!((2.5..=2.5 + 1e-6).contains(&gap), "lifted gap {gap}");

    // Bisection stops once a piece's remainder is at most `floor`, so `floor = 1e-10` proves a
    // zero-gap quarter circle within 1e-9 (remainder <= 1e-10 plus evaluation rounding).
    let circle = Curve::Circle {
        frame: Frame {
            origin: [6.0, 8.0, 33.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 2.0,
    };
    let (arc, arc_ivl) = GapCurve::of_conic(&circle, [0.0, std::f64::consts::FRAC_PI_2])
        .unwrap()
        .unwrap();
    let arc_gap = b
        .curve_face_gap_bound(&order, top, &arc, arc_ivl, 1e-10)
        .unwrap()
        .unwrap();
    assert!(arc_gap < 1e-9, "quarter circle on top face: {arc_gap}");

    // A quarter circle rising off the top face to z = 35 at theta = pi/2 proves the full
    // converted spline interval is measured (not truncated to `[0, pi/2]` in degree domain,
    // which would give ~0.055 mm). Pieces close at `CLOSE_RELATIVE = 1e-3` of end distance,
    // so the proved upper bound lies in `[2.0, 2.0 * (1 + 2e-3)]`.
    let vertical_circle = Curve::Circle {
        frame: Frame {
            origin: [6.0, 8.0, 33.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        },
        radius: 2.0,
    };
    let (v_arc, v_arc_ivl) =
        GapCurve::of_conic(&vertical_circle, [0.0, std::f64::consts::FRAC_PI_2])
            .unwrap()
            .unwrap();
    let v_gap = b
        .curve_face_gap_bound(&order, top, &v_arc, v_arc_ivl, 1e-9)
        .unwrap()
        .unwrap();
    assert!(
        (2.0..=2.0 * (1.0 + 2.0e-3)).contains(&v_gap),
        "vertical arc {v_gap}"
    );

    assert_eq!(
        b.curve_face_gap_bound(&order, 6, &on_top, [0.0, 1.0], 1e-9),
        Err(Error::Argument)
    );
    assert_eq!(
        b.curve_face_gap_bound(&order, usize::MAX, &on_top, [0.0, 1.0], 1e-9),
        Err(Error::Argument)
    );
    for bad_ivl in [
        [1.0, 0.0],
        [1.0, 1.0],
        [f64::NAN, 1.0],
        [f64::NEG_INFINITY, 1.0],
    ] {
        assert_eq!(
            b.curve_face_gap_bound(&order, top, &on_top, bad_ivl, 1e-9),
            Err(Error::Argument),
            "interval {bad_ivl:?}"
        );
    }
    for bad_floor in [-1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            b.curve_face_gap_bound(&order, top, &on_top, [0.0, 1.0], bad_floor),
            Err(Error::Argument),
            "floor {bad_floor}"
        );
    }

    let token = CancelToken::new();
    token.cancel();
    assert_eq!(
        cancel::within(&token, || {
            b.curve_face_gap_bound(&order, top, &on_top, [0.0, 1.0], 1e-9)
        }),
        Err(Error::Cancelled)
    );
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
}

/// `GapFace::same_parameter_gap` bounds a record pcurve's gap from its edge at equal parameters
/// on a plane whose u axis is 2 mm long, so the record's (u, v) are not the kernel's: the line
/// from (0, 0, 0) to (4, 2, 0) is the pcurve (2t, 2t), here a quadratic spline. Its middle point
/// moved 0.1 along u puts the pcurve at u = 2t + 0.2 t (1 - t), whose image is 0.4 t (1 - t) mm
/// from the line's point at t along x: 0.1 at t = 1/2. An analytic label (a cylinder, whose
/// trims the kernel builds itself) has no `GapFace`; bad numbers are refused.
#[test]
fn same_parameter_gap_bounds_a_record_pcurve_on_its_face() {
    use solidcore_ops::curve_gap::GapFace;
    use solidcore_record::brep::{Curve2, Frame};

    let plane = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [2.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let face = GapFace::new(&plane, [[-1.0, 3.0], [-1.0, 3.0]])
        .unwrap()
        .unwrap();
    let line = Curve::Line {
        start: [0.0; 3],
        end: [4.0, 2.0, 0.0],
    };
    let pcurve = |middle: [f64; 2]| Curve2::Spline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![[0.0, 0.0], middle, [2.0, 2.0]],
    };
    let gap =
        |pc: &Curve2, over: f64| face.same_parameter_gap(&line, [0.0, 1.0], pc, 1e-9, [0.0, over]);
    let exact = gap(&pcurve([1.0, 1.0]), f64::INFINITY).unwrap().unwrap();
    // (no gap: what the bound carries is the enclosure's slack, the rounding it counts, far below
    // the micrometre a file's tolerance starts at)
    assert!(exact < 1e-6, "the exact pcurve: {exact}");
    let moved = gap(&pcurve([1.1, 1.0]), f64::INFINITY).unwrap().unwrap();
    // (pieces close at a thousandth of their end values, as in the test above)
    assert!(
        (0.1..=0.1 * (1.0 + 2e-3)).contains(&moved),
        "the moved pcurve: {moved}"
    );
    assert_eq!(
        gap(&pcurve([1.1, 1.0]), 0.05).unwrap(),
        Some(f64::INFINITY),
        "past over"
    );

    let cylinder = Surface::Cylinder {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 1.0,
    };
    assert!(GapFace::new(&cylinder, [[0.0, 1.0], [0.0, 1.0]])
        .unwrap()
        .is_none());
    assert_eq!(
        GapFace::new(&plane, [[f64::NAN, 1.0], [0.0, 1.0]]).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        gap(&pcurve([1.0, 1.0]), f64::NAN).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        face.same_parameter_gap(&line, [1.0, 0.0], &pcurve([1.0, 1.0]), 1e-9, [0.0, 1.0])
            .err(),
        Some(Error::Argument)
    );
    assert_eq!(
        face.same_parameter_gap(&line, [0.0, 1.0], &pcurve([1.0, 1.0]), -1.0, [0.0, 1.0])
            .err(),
        Some(Error::Argument)
    );
    assert_eq!(
        face.same_parameter_gap(
            &line,
            [0.0, 1.0],
            &pcurve([1.0, 1.0]),
            1e-9,
            [f64::NAN, 1.0]
        )
        .err(),
        Some(Error::Argument)
    );
    let no_curve = Curve::Spline {
        knots: vec![0.0, 1.0],
        points: vec![[0.0; 3], [1.0, 0.0, 0.0]],
    };
    assert_eq!(
        face.same_parameter_gap(&no_curve, [0.0, 1.0], &pcurve([1.0, 1.0]), 1e-9, [0.0, 1.0])
            .err(),
        Some(Error::Argument)
    );
    // A plane's box of no area is the kernel's refusal: no face to bound on.
    assert!(GapFace::new(&plane, [[0.0, 0.0], [0.0, 1.0]])
        .unwrap()
        .is_none());
    // A cancelled call stops: the face is not made, and no bound is proved.
    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    assert_eq!(
        solidcore_ops::cancel::within(&token, || GapFace::new(&plane, [[-1.0, 3.0], [-1.0, 3.0]]))
            .err(),
        Some(Error::Cancelled)
    );
    assert_eq!(
        solidcore_ops::cancel::within(&token, || gap(&pcurve([1.1, 1.0]), f64::INFINITY)),
        Err(Error::Cancelled)
    );

    // The same plane, line and pcurves 1e4 mm from the origin: the bound of the exact pcurve
    // stays far below a tolerance, and the moved one's is its gap.
    let far = Surface::Plane {
        origin: [1e4, 1e4, 0.0],
        u_axis: [2.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let far_face = GapFace::new(&far, [[-1.0, 3.0], [-1.0, 3.0]])
        .unwrap()
        .unwrap();
    let far_line = Curve::Line {
        start: [1e4, 1e4, 0.0],
        end: [1e4 + 4.0, 1e4 + 2.0, 0.0],
    };
    let far_gap = |pc: &Curve2| {
        far_face
            .same_parameter_gap(&far_line, [0.0, 1.0], pc, 1e-9, [0.0, f64::INFINITY])
            .unwrap()
            .unwrap()
    };
    let far_exact = far_gap(&pcurve([1.0, 1.0]));
    assert!(far_exact < 1e-6, "the exact pcurve far out: {far_exact}");
    let far_moved = far_gap(&pcurve([1.1, 1.0]));
    assert!(
        (0.1..=0.1 * (1.0 + 2e-3) + 1e-6).contains(&far_moved),
        "the moved pcurve far out: {far_moved}"
    );
}

/// #17740: a STEP cylinder written as its rational spline, the radius-5 circle about z at z = 0
/// and z = 10 ruled along v (the rows of [`tube`]'s rings), and its rim circle at z = 0 with the
/// pcurve from (0, 0) to (1, 0) along that row: the circle is the row, so the gap at equal
/// parameters is rounding only. The kernel takes such a surface for its cylinder, whose evaluation
/// snaps an angle just short of the seam onto it (up to about 1.05e-7 mm off the spline at the
/// default zone tolerance), but the record's face is the spline the file wrote, and the bound is
/// the spline's: within the 5e-8 mm it is asked for, half a 1e-7 mm tolerance, so an exact rim
/// keeps the file's tolerance. So does its seam, also on a radius-10 cylinder 30 mm tall (below).
#[test]
fn same_parameter_gap_of_a_rim_on_a_rational_cylinder_is_the_splines() {
    use solidcore_ops::curve_gap::GapFace;
    use solidcore_record::brep::Curve2;

    for (r, h) in [(5.0, 10.0), (10.0, 30.0)] {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let knots = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let square = [
            (r, 0.0, 1.0),
            (r, r, w),
            (0.0, r, 1.0),
            (-r, r, w),
            (-r, 0.0, 1.0),
            (-r, -r, w),
            (0.0, -r, 1.0),
            (r, -r, w),
            (r, 0.0, 1.0),
        ];
        let at = |z: f64| square.map(|(x, y, w)| [x * w, y * w, z * w, w]);
        let (bottom, top) = (at(0.0), at(h));
        let cylinder = Surface::RationalSpline {
            u_knots: knots.clone(),
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: bottom.iter().zip(top).map(|(b, t)| vec![*b, t]).collect(),
        };
        let rim = Curve::RationalSpline {
            knots,
            homogeneous: bottom.to_vec(),
        };
        let row = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, 0.0]],
        };
        let face = GapFace::new(&cylinder, [[0.0, 1.0], [0.0, 1.0]])
            .unwrap()
            .unwrap();
        let bound = face
            .same_parameter_gap(&rim, [0.0, 1.0], &row, 1e-9, [5e-8, f64::INFINITY])
            .unwrap()
            .unwrap();
        assert!(bound <= 5e-8, "the rim on its row (r = {r}): {bound}");

        // The seam, a line on the column at u = 0: the bound is the segment's, with its ends'
        // rounding, not the kernel's line data, whose slack (about 4.3e-8 mm on the 30 mm seam, as
        // the conformance parts' NURBS cylinder's) kept it at about 1.02e-7 mm (#17740).
        let seam = Curve::Line {
            start: [r, 0.0, 0.0],
            end: [r, 0.0, h],
        };
        let column = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [0.0, 1.0]],
        };
        let bound = face
            .same_parameter_gap(&seam, [0.0, 1.0], &column, 1e-9, [5e-8, f64::INFINITY])
            .unwrap()
            .unwrap();
        assert!(bound <= 5e-8, "the seam on its column (r = {r}): {bound}");
        // A seam 1 mm off the column is bounded past its gap, as before.
        let off = Curve::Line {
            start: [r + 1.0, 0.0, 0.0],
            end: [r + 1.0, 0.0, h],
        };
        let bound = face
            .same_parameter_gap(&off, [0.0, 1.0], &column, 1e-9, [5e-8, f64::INFINITY])
            .unwrap()
            .unwrap();
        assert!(
            (1.0..1.01).contains(&bound),
            "a seam 1 mm off (r = {r}): {bound}"
        );
    }
}

/// `Body::face_internal_point` and `Body::face_internal_points` return a point strictly inside
/// each face of a box and of a holed plate, match per-face calls bit for bit, reject bad indices,
/// handle empty orders, and stop mid-loop when cancelled.
#[test]
fn face_internal_points_lie_inside_each_face_and_honour_cancel() {
    use solidcore_ops::cancel::{self, CancelToken};

    all_fixes();
    let b = make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    let order = b.own_order();
    let pts = b.face_internal_points(&order).unwrap();
    assert_eq!(pts.len(), 6);

    let lo = [1.0, -2.0, 3.0];
    let hi = [11.0, 18.0, 33.0];
    let mut sides = std::collections::BTreeSet::new();
    for (f, &p) in pts.iter().enumerate() {
        assert_eq!(b.face_internal_point(&order, f).unwrap(), p, "face {f}");
        // The same one when it is asked for among others, in the order they are asked.
        assert_eq!(
            b.internal_points_of_faces(&order, &[f, 0]).unwrap(),
            [Some(p), Some(pts[0])],
            "face {f}"
        );
        assert!(p.iter().all(|x| x.is_finite()), "{p:?}");
        assert_eq!(
            b.classify_point(p).unwrap(),
            PointClass::OnBoundary,
            "{p:?}"
        );
        assert!(
            b.point_on_face(&order, f, p, 1e-9).unwrap().is_some(),
            "face {f} point {p:?}"
        );
        let mut on = None;
        for axis in 0..3 {
            assert!(
                (lo[axis] - 1e-9..=hi[axis] + 1e-9).contains(&p[axis]),
                "{p:?}"
            );
            if (p[axis] - lo[axis]).abs() < 1e-9 {
                assert!(on.replace((axis, false)).is_none(), "edge/corner {p:?}");
            } else if (p[axis] - hi[axis]).abs() < 1e-9 {
                assert!(on.replace((axis, true)).is_none(), "edge/corner {p:?}");
            } else {
                assert!(
                    p[axis] > lo[axis] + 1e-6 && p[axis] < hi[axis] - 1e-6,
                    "too close to edge: {p:?}"
                );
            }
        }
        assert!(
            sides.insert(on.expect("point on a box face")),
            "duplicate face"
        );
    }
    assert_eq!(sides.len(), 6);

    assert_eq!(b.face_internal_point(&order, 6), Err(Error::Argument));
    assert_eq!(
        b.internal_points_of_faces(&order, &[0, 6]),
        Err(Error::Argument)
    );
    assert_eq!(
        b.face_internal_point(&order, usize::MAX),
        Err(Error::Argument)
    );
    let mut empty = order.clone();
    empty.faces.clear();
    assert_eq!(
        b.face_internal_points(&empty).unwrap(),
        Vec::<[f64; 3]>::new()
    );

    // Pre-cancelled token refuses both single and batch queries.
    let token = CancelToken::new();
    token.cancel();
    assert_eq!(
        cancel::within(&token, || b.face_internal_point(&order, 0)),
        Err(Error::Cancelled)
    );
    assert_eq!(
        cancel::within(&token, || b.internal_points_of_faces(&order, &[0])),
        Err(Error::Cancelled)
    );
    assert_eq!(
        cancel::within(&token, || b.face_internal_points(&order)),
        Err(Error::Cancelled)
    );
    // Mid-loop cancellation: count exact polls on the warmed box to prove `face_internal_points`
    // polls once per face inside its loop (beyond `run_with` entry and `kept` exit) and stops
    // before face 1 when cancelled at that poll.
    let mut single_kernel_polls = 0u64;
    let mut first_face_polls = 0u64;
    for f in 0..6 {
        let p = CancelToken::after_polls(u64::MAX);
        cancel::within(&p, || b.face_internal_point(&order, f)).unwrap();
        let k_polls = p.polls().unwrap().saturating_sub(2);
        if f == 0 {
            first_face_polls = k_polls;
        }
        single_kernel_polls += k_polls;
    }
    let probe = CancelToken::after_polls(u64::MAX);
    cancel::within(&probe, || b.face_internal_points(&order)).unwrap();
    let whole = probe.polls().unwrap();
    assert_eq!(whole, 8 + single_kernel_polls, "batch polls {whole}");
    let cut = 3 + first_face_polls;
    assert!(cut + 1 < whole, "cut {cut} vs whole {whole}");
    let limited = CancelToken::after_polls(cut);
    assert_eq!(
        cancel::within(&limited, || b.face_internal_points(&order)),
        Err(Error::Cancelled)
    );
    assert_eq!(limited.polls(), Some(cut + 1));
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);

    // Holed plate (20 x 20 x 5 box minus radius-3 cylinder): 7 faces, 15 edges, 10 vertices.
    let block = make_box([0.0; 3], [20.0, 20.0, 5.0]).unwrap();
    let pin = make_cylinder([10.0, 10.0, -1.0], 3.0, 7.0).unwrap();
    let plate = solidcore_ops::boolean::boolean(block, pin, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert_eq!(plate.counts().unwrap(), [7, 15, 10]);
    let plate_order = plate.own_order();
    let plate_pts = plate.face_internal_points(&plate_order).unwrap();
    assert_eq!(plate_pts.len(), 7);
    let mut plate_faces = std::collections::BTreeSet::new();
    for (f, &p) in plate_pts.iter().enumerate() {
        assert_eq!(plate.face_internal_point(&plate_order, f).unwrap(), p);
        assert!(p.iter().all(|x| x.is_finite()), "{p:?}");
        assert_eq!(
            plate.classify_point(p).unwrap(),
            PointClass::OnBoundary,
            "{p:?}"
        );
        // Strictly inside face `f` alone: not on any edge or vertex shared with another face.
        let matching: Vec<usize> = (0..7)
            .filter(|&other| {
                plate
                    .point_on_face(&plate_order, other, p, 1e-6)
                    .unwrap()
                    .is_some()
            })
            .collect();
        assert_eq!(matching, vec![f], "face {f} point {p:?}");
        let [x, y, z] = p;
        let dx = x - 10.0;
        let dy = y - 10.0;
        let r2 = dx * dx + dy * dy;
        let hole_lo = (3.0 - 1e-6) * (3.0 - 1e-6);
        let hole_hi = (3.0 + 1e-6) * (3.0 + 1e-6);
        let in_x = x > 1e-6 && x < 20.0 - 1e-6;
        let in_y = y > 1e-6 && y < 20.0 - 1e-6;
        let in_z = z > 1e-6 && z < 5.0 - 1e-6;
        let tag = if x.abs() < 1e-6 && in_y && in_z {
            0
        } else if (x - 20.0).abs() < 1e-6 && in_y && in_z {
            1
        } else if y.abs() < 1e-6 && in_x && in_z {
            2
        } else if (y - 20.0).abs() < 1e-6 && in_x && in_z {
            3
        } else if z.abs() < 1e-6 && in_x && in_y && r2 > hole_hi {
            4
        } else if (z - 5.0).abs() < 1e-6 && in_x && in_y && r2 > hole_hi {
            5
        } else if (hole_lo..=hole_hi).contains(&r2) && in_z {
            6
        } else {
            panic!("point {p:?} not strictly inside any face of the holed plate");
        };
        assert!(plate_faces.insert(tag), "duplicate plate face {tag}: {p:?}");
    }
    assert_eq!(plate_faces.len(), 7);
}

/// The pieces a split makes of a face keep that face's domain. The 20 lines each way across the
/// 200 square top of a plate lie 200 / 21 = 9.524 apart, the nearest 4.762 off the middle, so
/// they pass a piece 4 square in the middle by, which left the whole body without points; its
/// point now comes from lines across its own outline. The other 8 pieces reach the top's sides
/// and are met. Every step that asks for a point of the face finds it (#36950), so the points in
/// the material are one under each of the 14 faces: the 8 pieces round the middle one, that one,
/// and the plate's other 5.
#[test]
fn a_small_piece_split_off_a_large_face_has_an_internal_point() {
    all_fixes();
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let plane = |origin: [f64; 3], u_axis: [f64; 3], v_axis: [f64; 3]| solidcore_ops::split::Tool {
        surface: Surface::Plane {
            origin,
            u_axis,
            v_axis,
        },
        domain: [[-150.0, 150.0], [-150.0, 150.0]],
    };
    let plate = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 10.0]).unwrap();
    let order = plate.own_order();
    let top = plate.face_at(&order, [50.0, 50.0, 10.0], 1e-6);
    let top = top.unwrap().unwrap();
    let tools = [
        plane([-2.0, 0.0, 0.0], y, z),
        plane([2.0, 0.0, 0.0], y, z),
        plane([0.0, -2.0, 0.0], z, x),
        plane([0.0, 2.0, 0.0], z, x),
    ];
    let (split, made) = solidcore_ops::split::split_faces(&plate, &order, &[top], &tools)
        .unwrap()
        .unwrap();
    assert_eq!(made, [8]);
    let order = split.own_order();
    assert_eq!(order.faces.len(), 14);
    assert_eq!(split.material_points(64).unwrap().len(), 14);

    let points = split.face_internal_points(&order).unwrap();
    for (f, &p) in points.iter().enumerate() {
        let on = split.point_on_face(&order, f, p, 1e-6).unwrap();
        assert!(on.is_some(), "face {f} point {p:?}");
    }
    let middle = points
        .iter()
        .filter(|p| p[0].abs() < 2.0 && p[1].abs() < 2.0 && near(p[2], 10.0, 1e-6));
    assert_eq!(middle.count(), 1, "{points:?}");
}

/// The end a plane cuts on a part has its own outline's domain, not the plane's: the imprint
/// shrinks it (`update_faces`), so every face of both parts of a bar 4 square cut by a plane 200
/// wide is met by the plain lines too (`material_points`: 6 of 6). The same for the ring a plane
/// 4800 wide cuts on a tube 48.3 x 3.2: its point lies in the wall, between 20.95 and 24.15.
#[test]
fn an_end_cut_by_a_large_plane_has_an_internal_point() {
    all_fixes();
    let cut_at = |b: &Body, at: f64, half: f64| -> [Body; 2] {
        let tool = solidcore_ops::split::Tool {
            surface: Surface::Plane {
                origin: [0.0, 0.0, at],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            domain: [[-half, half], [-half, half]],
        };
        solidcore_ops::split::split_body(b, &tool)
            .unwrap()
            .unwrap()
            .into()
    };
    let bar = make_box([-2.0, -2.0, 0.0], [4.0, 4.0, 60.0]).unwrap();
    for part in cut_at(&bar, 20.0, 100.0) {
        assert_eq!(part.counts().unwrap()[0], 6);
        assert_eq!(part.material_points(64).unwrap().len(), 6);
    }

    let rod = make_cylinder([0.0; 3], 24.15, 1200.0).unwrap();
    let bore = make_cylinder([0.0, 0.0, -1.0], 20.95, 1202.0).unwrap();
    let tube = solidcore_ops::boolean::boolean(rod, bore, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for part in cut_at(&tube, 600.0, 2400.0) {
        let points = part.face_internal_points(&part.own_order()).unwrap();
        let cut: Vec<_> = points.iter().filter(|p| near(p[2], 600.0, 1e-6)).collect();
        assert_eq!(cut.len(), 1, "{points:?}");
        let r2 = cut[0][0] * cut[0][0] + cut[0][1] * cut[0][1];
        assert!(r2 > 20.95 * 20.95 && r2 < 24.15 * 24.15, "{r2}");
    }
}

/// A tolerant imported-style rim need not lie on either of the surfaces it joins. The exact
/// cylinder still fits the record: its radius-r, height-h faces and pcurves are unchanged,
/// while the closed rim is moved radially and axially by g. Its tube covers sqrt(2) g and
/// its end vertex's ball covers the same gap. Thus `V = integral_0^h pi r^2 dz = pi r^2 h`,
/// independent of g. Interior face points and picks must use those trimmed surfaces.
#[test]
fn tolerant_closed_rims_keep_exact_face_points_and_picks() {
    all_fixes();
    for (radius, height) in [(3.0, 8.0), (6.0, 11.0)] {
        // Millimetres: 0.002 mm is two micrometres.
        for gap in [0.0, 2e-3] {
            for turned in [false, true] {
                let case = format!("r={radius}, h={height}, gap={gap}, turned={turned}");
                let primitive = make_cylinder([0.0; 3], radius, height).unwrap();
                let (mut record, _) = primitive.to_record().unwrap();
                let rim = record
                    .edges
                    .iter()
                    .position(|edge| {
                        edge.vertices[0] == edge.vertices[1]
                            && matches!(&edge.curve, Curve::Circle { frame, .. }
                                if (frame.origin[2] - height).abs() < 1e-9)
                    })
                    .unwrap();
                let incident: std::collections::BTreeSet<usize> = record.edges[rim]
                    .uses
                    .iter()
                    .map(|u| u.face as usize)
                    .collect();
                assert_eq!(incident.len(), 2, "{case}");

                // Keep the rim's own spline parameterisation, which the existing pcurves use.
                // Drop only its circle label: imported closed splines need no analytic label.
                let mut curve = Curve::clone(&record.edges[rim].nurbs.take().unwrap());
                let scale = (radius + gap) / radius;
                match &mut curve {
                    Curve::Spline { points, .. } => {
                        for p in points {
                            p[0] *= scale;
                            p[1] *= scale;
                            p[2] += gap;
                        }
                    }
                    Curve::RationalSpline { homogeneous, .. } => {
                        for h in homogeneous {
                            h[0] *= scale;
                            h[1] *= scale;
                            h[2] += gap * h[3];
                        }
                    }
                    other => panic!("a cylinder rim needs its spline form: {other:?}"),
                }
                record.edges[rim].curve = curve;
                if gap > 0.0 {
                    // Record tolerances are intersection tolerances; the kernel's zones are
                    // half of them. The edge's 0.004 mm zone covers sqrt(2) g. The vertex's
                    // 0.006 mm zone covers twice that endpoint gap, as the vertex check needs.
                    record.edges[rim].tolerance = 8e-3;
                    for vertex in record.edges[rim].vertices {
                        record.vertices[vertex as usize].tolerance = 12e-3;
                    }
                    assert!(12e-3 < 1000.0 * record.tolerance);
                }
                // The supports' exact cylinder is a witness for these stated zones; preserve
                // the data rather than healing its displaced curve back onto the supports.
                let (body, order) = Body::from_record(&record, true).unwrap();
                let pose = |[x, y, z]: [f64; 3]| if turned { [z, y, -x] } else { [x, y, z] };
                if turned {
                    body.transform(&[
                        [0.0, 0.0, -1.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ])
                    .unwrap();
                }
                let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{case}: {report}");
                for &face in &incident {
                    let distance = body.edge_face_largest_gap(&order, rim, face).unwrap();
                    assert!(distance + 1e-9 >= gap, "{case}: gap {distance}");
                    assert!(
                        distance <= std::f64::consts::SQRT_2 * gap + 1e-9,
                        "{case}: gap {distance}"
                    );
                }
                let volume = body.mass_properties(1e-8).unwrap().volume;
                assert!(
                    near(volume, PI * radius * radius * height, 1e-8),
                    "{case}: {volume}"
                );

                let known = [pose([0.0, 0.0, height]), pose([0.0, radius, height / 2.0])];
                let picked: std::collections::BTreeSet<usize> = known
                    .into_iter()
                    .map(|p| body.face_at(&order, p, 1e-8).unwrap().unwrap())
                    .collect();
                assert_eq!(picked, incident, "{case}: fixed interior picks");
                for face in incident {
                    let point = body.face_internal_point(&order, face).unwrap();
                    assert!(point.iter().all(|x| x.is_finite()), "{case}: {point:?}");
                    assert_eq!(
                        body.face_at(&order, point, 1e-8).unwrap(),
                        Some(face),
                        "{case}"
                    );
                    let distances = body.face_distances_within(&order, &[point], 1e-8).unwrap();
                    assert!(
                        distances[face][0].is_some_and(|d| d <= 1e-8),
                        "{case}: {distances:?}"
                    );
                    assert!(
                        distances.iter().enumerate().all(|(other, row)| {
                            other == face || row[0].is_none_or(|d| d > 1e-8)
                        }),
                        "{case}: the point must be inside one face: {point:?}"
                    );
                }
            }
        }
    }
}

/// A face's support is not its trimmed region: the axis crosses both planes of this annulus
/// through their holes, where there is no face. The remaining ring has V = pi (R^2-r^2) h.
#[test]
fn exact_face_picks_leave_annular_cap_holes_empty() {
    all_fixes();
    let outer = make_cylinder([0.0; 3], 5.0, 3.0).unwrap();
    let bore = make_cylinder([0.0, 0.0, -1.0], 2.0, 5.0).unwrap();
    let ring = solidcore_ops::boolean::boolean(outer, bore, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let order = ring.own_order();
    let holes = [[0.0; 3], [0.0, 0.0, 3.0]];
    let distances = ring.face_distances_within(&order, &holes, 1e-8).unwrap();
    assert!(
        distances
            .iter()
            .flatten()
            .all(|d| d.is_none_or(|d| d > 1e-8)),
        "{distances:?}"
    );
    for p in holes {
        assert_eq!(ring.face_at(&order, p, 1e-8).unwrap(), None);
    }
    for face in 0..order.faces.len() {
        let p = ring.face_internal_point(&order, face).unwrap();
        assert!(p[0] * p[0] + p[1] * p[1] >= 4.0 - 1e-8, "{p:?}");
        assert_eq!(ring.face_at(&order, p, 1e-8).unwrap(), Some(face));
    }
    assert!(near(
        ring.mass_properties(1e-8).unwrap().volume,
        PI * (25.0 - 4.0) * 3.0,
        1e-8
    ));
}

/// Each record face of `b` as the pull-side facts take it: planes and cylinders as their
/// analytic surfaces, anything else as none.
fn analytic_surfaces(
    b: &Body,
    record: &Brep,
    order: &Order,
) -> Vec<Option<solidcore_ops::face_surface::Analytic>> {
    use solidcore_ops::face_surface::Analytic as A;
    (0..order.faces.len())
        .map(|i| match record.faces.get(i).map(|f| &f.surface) {
            Some(Surface::Plane { origin, .. } | Surface::PlaneThrough { origin, .. }) => {
                b.face_plane_normal(order, i).unwrap().map(|n| A::Plane {
                    point: *origin,
                    normal: n.value,
                })
            }
            Some(Surface::Cylinder { frame, radius }) => {
                let [x, y] = [frame.x_axis, frame.y_axis];
                let axis = [
                    x[1] * y[2] - x[2] * y[1],
                    x[2] * y[0] - x[0] * y[2],
                    x[0] * y[1] - x[1] * y[0],
                ];
                Some(A::Cylinder {
                    origin: frame.origin,
                    axis,
                    radius: *radius,
                })
            }
            _ => None,
        })
        .collect()
}

/// The pull-side facts of a 40 × 30 × 20 block about the origin, pulled along x from YZ: the
/// four sides lie along the pull with every normal square to it, the two ends across it, and
/// nothing catches. A Ø6 hole along z at x = 5 lies across the pull, off the plane, and is a
/// hole; through the plane (x = 0) the same hole is cut through its axis. A slot through the
/// block between x = 3 and 7 leaves its far face (x = 7, facing back at the plane) over
/// material: an overhang. A groove across the top splits its plane in two pieces that share the
/// plane's id. A pull with no direction is refused.
#[test]
fn pull_side_finds_each_face_s_facts_on_a_block() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::pull_side::{Catch, Lie, Pull, Shape};
    all_fixes();
    let pull = Pull {
        origin: [0.0; 3],
        direction: [1.0, 0.0, 0.0],
        on_plane: 1e-9,
        size: 54.0,
    };
    let block = || make_box([-20.0, -15.0, -10.0], [40.0, 30.0, 20.0]).unwrap();
    let facts = |b: &Body| {
        let (record, order) = b.to_record().unwrap();
        let surfaces = analytic_surfaces(b, &record, &order);
        b.pull_side(&order, &surfaces, &pull).unwrap().faces
    };
    let count = |faces: &[solidcore_ops::pull_side::FaceFacts], lie: Lie| {
        faces.iter().filter(|f| f.lie == lie).count()
    };

    let faces = facts(&block());
    assert_eq!(
        (count(&faces, Lie::Along), count(&faces, Lie::Across)),
        (4, 2),
        "{faces:?}"
    );
    assert!(
        faces
            .iter()
            .all(|f| f.catch == Catch::Free && f.shape == Shape::Plane),
        "{faces:?}"
    );
    for f in faces.iter().filter(|f| f.lie == Lie::Along) {
        let [lo, hi] = f.normals.unwrap();
        assert!(
            (lo - PI / 2.0).abs() < 1e-9 && (hi - PI / 2.0).abs() < 1e-9,
            "{f:?}"
        );
    }
    // the four sides are four planes, and the two ends two more
    let mut planes: Vec<usize> = faces.iter().filter_map(|f| f.plane).collect();
    planes.dedup();
    assert_eq!(planes.len(), 6, "{faces:?}");

    let hole_at = |x: f64| {
        let hole = make_cylinder([x, 0.0, -15.0], 3.0, 30.0).unwrap();
        boolean(block(), hole, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let faces = facts(&hole_at(5.0));
    let holes: Vec<_> = faces
        .iter()
        .filter(|f| f.shape == Shape::Cylinder)
        .collect();
    assert!(
        !holes.is_empty()
            && holes
                .iter()
                .all(|f| f.lie == Lie::RoundAcross && f.catch == Catch::Hole),
        "{holes:?}"
    );
    let faces = facts(&hole_at(0.0));
    assert!(
        faces
            .iter()
            .any(|f| f.shape == Shape::Cylinder && f.lie == Lie::CutThroughAxis),
        "{faces:?}"
    );

    let slot = make_box([3.0, -20.0, -5.0], [4.0, 40.0, 10.0]).unwrap();
    let b = boolean(block(), slot, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let faces = facts(&b);
    let far = surfaces.iter().position(|s| {
        matches!(s, Some(solidcore_ops::face_surface::Analytic::Plane { normal, point }) if normal[0] < -0.99 && (point[0] - 7.0).abs() < 1e-9)
    });
    assert!(
        far.is_some_and(|f| faces.get(f).is_some_and(|x| x.catch == Catch::Overhang)),
        "{far:?} {faces:?}"
    );

    // A groove across the top (x = 3 to 7, 5 deep) splits the top plane in two: both pieces
    // are one plane, so they share its id.
    let groove = make_box([3.0, -20.0, 5.0], [4.0, 40.0, 10.0]).unwrap();
    let b = boolean(block(), groove, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let faces = facts(&b);
    let tops: Vec<usize> = (0..surfaces.len())
        .filter(|&i| {
            matches!(surfaces.get(i), Some(Some(solidcore_ops::face_surface::Analytic::Plane { normal, point })) if normal[2] > 0.99 && (point[2] - 10.0).abs() < 1e-9)
        })
        .collect();
    let ids: Vec<Option<usize>> = tops
        .iter()
        .map(|&i| faces.get(i).and_then(|f| f.plane))
        .collect();
    assert!(
        tops.len() == 2 && ids.iter().all(|id| id.is_some() && *id == ids[0]),
        "{tops:?} {ids:?}"
    );

    // A window 0.02 mm high through a block 10 m across: the ray from the ceiling (x = 7) meets
    // the floor (x = 6.98) 0.02 mm on, which counts.
    let big = || make_box([-20.0, -5000.0, -5000.0], [40.0, 10000.0, 10000.0]).unwrap();
    let narrow = make_box([6.98, -6000.0, -5.0], [0.02, 12000.0, 10.0]).unwrap();
    let b = boolean(big(), narrow, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let wide = Pull {
        size: 14200.0,
        ..pull
    };
    let faces = b.pull_side(&order, &surfaces, &wide).unwrap().faces;
    let ceiling = surfaces.iter().position(|s| {
        matches!(s, Some(solidcore_ops::face_surface::Analytic::Plane { normal, point }) if normal[0] < -0.99 && (point[0] - 7.0).abs() < 1e-9)
    });
    assert!(
        ceiling.is_some_and(|f| faces.get(f).is_some_and(|x| x.catch == Catch::Overhang)),
        "{ceiling:?} {faces:?}"
    );
    // A window from behind the plane (x = -3) to x = 7: the ray from its ceiling meets nothing
    // before the plane, as the window opens onto it.
    let across = make_box([-3.0, -20.0, -5.0], [10.0, 40.0, 10.0]).unwrap();
    let b = boolean(block(), across, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let faces = facts(&b);
    assert!(
        faces.iter().all(|f| f.catch != Catch::Overhang),
        "{faces:?}"
    );
    // A window 0.01 mm high, narrower than the 0.014 mm a ray offset under the ceiling would
    // have skipped: its floor still holds the ceiling up as an overhang.
    let slit = make_box([6.99, -6000.0, -5.0], [0.01, 12000.0, 10.0]).unwrap();
    let b = boolean(big(), slit, BooleanOp::Subtract).unwrap().unwrap();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let faces = b.pull_side(&order, &surfaces, &wide).unwrap().faces;
    let ceiling = surfaces.iter().position(|s| {
        matches!(s, Some(solidcore_ops::face_surface::Analytic::Plane { normal, point }) if normal[0] < -0.99 && (point[0] - 7.0).abs() < 1e-9)
    });
    assert!(
        ceiling.is_some_and(|f| faces.get(f).is_some_and(|x| x.catch == Catch::Overhang)),
        "{ceiling:?} {faces:?}"
    );
    // A window whose floor lies just behind the plane (x = -0.005): the ray meets the floor, but
    // behind the plane, so the window still opens onto it.
    let behind = make_box([-0.005, -6000.0, -5.0], [7.005, 12000.0, 10.0]).unwrap();
    let b = boolean(big(), behind, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let faces = b.pull_side(&order, &surfaces, &wide).unwrap().faces;
    assert!(
        faces.iter().all(|f| f.catch != Catch::Overhang),
        "{faces:?}"
    );

    // The grooved block a million millimetres from the origin, beside the plane: the two
    // pieces of its top are still one plane, and no two other faces share one.
    let off = 1e6;
    let far_block = make_box([-20.0, off - 15.0, off - 10.0], [40.0, 30.0, 20.0]).unwrap();
    let far_groove = make_box([3.0, off - 20.0, off + 5.0], [4.0, 40.0, 10.0]).unwrap();
    let b = boolean(far_block, far_groove, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let faces = facts(&b);
    let tops: Vec<usize> = (0..surfaces.len())
        .filter(|&i| {
            matches!(surfaces.get(i), Some(Some(solidcore_ops::face_surface::Analytic::Plane { normal, point })) if normal[2] > 0.99 && (point[2] - (off + 10.0)).abs() < 1e-6)
        })
        .collect();
    let ids: Vec<Option<usize>> = tops
        .iter()
        .map(|&i| faces.get(i).and_then(|f| f.plane))
        .collect();
    assert!(
        tops.len() == 2 && ids.iter().all(|id| id.is_some() && *id == ids[0]),
        "{tops:?} {ids:?}"
    );
    let mut planes: Vec<Option<usize>> = faces.iter().map(|f| f.plane).collect();
    planes.sort_unstable();
    planes.dedup();
    // bottom, top, the groove's floor and two walls, two ends and two sides
    assert!(
        planes.len() == 9 && planes.iter().all(Option::is_some),
        "{planes:?} {faces:?}"
    );

    let b = block();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let none = Pull {
        direction: [0.0; 3],
        ..pull
    };
    assert!(b.pull_side(&order, &surfaces, &none).is_err());
    {
        // A wedge whose underside (y = 1) faces back at the plane y = 0 over nothing, with sides
        // leaning in toward its top: given by a point beyond its +X edge, the underside's ray
        // starts on that edge, where the leaning side (looking a little up) is met at once. That
        // side is no floor under it: the underside is free.
        let wedge =
            solidcore_ops::make_wedge([-2.0, 1.0, -2.0], [4.0, 4.0, 4.0], [1.0, 3.0], [0.0, 4.0])
                .unwrap();
        let (record, order) = wedge.to_record().unwrap();
        let mut surfaces = analytic_surfaces(&wedge, &record, &order);
        let under = surfaces.iter().position(|s| {
            matches!(s, Some(solidcore_ops::face_surface::Analytic::Plane { normal, point }) if normal[1] < -0.99 && (point[1] - 1.0).abs() < 1e-9)
        });
        if let Some(Some(solidcore_ops::face_surface::Analytic::Plane { point, .. })) =
            under.and_then(|u| surfaces.get_mut(u))
        {
            *point = [100.0, 1.0, 0.0];
        }
        let up = Pull {
            origin: [0.0; 3],
            direction: [0.0, 1.0, 0.0],
            on_plane: 1e-9,
            size: 8.0,
        };
        let faces = wedge.pull_side(&order, &surfaces, &up).unwrap().faces;
        assert!(
            under.is_some_and(|u| faces.get(u).is_some_and(|f| f.catch == Catch::Free)),
            "{under:?} {faces:?}"
        );

        // The same at a curved edge: a cylinder about Z cut flat at x = 1, its flat side facing back
        // at x = 0 over nothing. Given by a point past its rim, the ray starts on the rim, where the
        // cylinder (looking out and up the pull) is met at once: no floor, the flat side is free.
        let cut = boolean(
            make_cylinder([0.0, 0.0, 0.0], 2.0, 4.0).unwrap(),
            make_box([-3.0, -3.0, -1.0], [4.0, 6.0, 6.0]).unwrap(),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let (record, order) = cut.to_record().unwrap();
        let mut surfaces = analytic_surfaces(&cut, &record, &order);
        let flat = surfaces.iter().position(|s| {
            matches!(s, Some(solidcore_ops::face_surface::Analytic::Plane { normal, point }) if normal[0] < -0.99 && (point[0] - 1.0).abs() < 1e-9)
        });
        if let Some(Some(solidcore_ops::face_surface::Analytic::Plane { point, .. })) =
            flat.and_then(|u| surfaces.get_mut(u))
        {
            *point = [1.0, 100.0, 2.0];
        }
        let faces = cut.pull_side(&order, &surfaces, &pull).unwrap().faces;
        assert!(
            flat.is_some_and(|u| faces
                .get(u)
                .is_some_and(|f| f.lie == Lie::Across && f.catch == Catch::Free)),
            "{flat:?} {faces:?}"
        );
    }

    // a surface for each face, no fewer and no more
    let short = surfaces.get(..5).unwrap();
    assert!(b.pull_side(&order, short, &pull).is_err());
    assert!(b.faces_on_plane(&order, short, &pull).is_err());

    // The faces in the plane the pull starts from, over the body: the block's end at x = 0 when
    // it starts there, none when it is moved off
    let at_zero = make_box([0.0, -15.0, -10.0], [20.0, 30.0, 20.0]).unwrap();
    let (record, order) = at_zero.to_record().unwrap();
    let surfaces = analytic_surfaces(&at_zero, &record, &order);
    // its end at x = 0 faces back against the pull (its outward normal is -X)
    let on = at_zero.faces_on_plane(&order, &surfaces, &pull).unwrap();
    assert_eq!(
        on.faces,
        Some(solidcore_ops::pull_side::InPlane {
            along: 0,
            against: 1,
            unread: 0
        })
    );
    // the block on the other side of the plane: its end at x = 0 faces along the pull
    let behind = make_box([-20.0, -15.0, -10.0], [20.0, 30.0, 20.0]).unwrap();
    let (record, order) = behind.to_record().unwrap();
    let surfaces = analytic_surfaces(&behind, &record, &order);
    let on = behind.faces_on_plane(&order, &surfaces, &pull).unwrap();
    assert_eq!(on.faces.map(|f| (f.along, f.against)), Some((1, 0)));
    let off = make_box([0.001, -15.0, -10.0], [20.0, 30.0, 20.0]).unwrap();
    let (record, order) = off.to_record().unwrap();
    let surfaces = analytic_surfaces(&off, &record, &order);
    assert_eq!(
        off.faces_on_plane(&order, &surfaces, &pull)
            .unwrap()
            .faces
            .map(|f| f.count()),
        Some(0)
    );
    assert_eq!(
        off.faces_on_plane(&order, &surfaces, &none).unwrap().faces,
        None
    );
}

/// #30901: the closest points of a circle of radius `r` about the z axis (a cylinder's rim)
/// and a square planar sheet in the plane x = -r - 1, centred on (-r - 1, 0, 0), with sides of
/// `2 * half`. The circle's point (-r, 0, 0) is 1 mm in front of the sheet's middle and every
/// other point of the circle is farther from the plane, so the distance is 1 for every `r` and
/// `half`, from (-r, 0, 0) to (-r - 1, 0, 0). A 10 m circle and a 40 m sheet together gave a
/// point of the sheet's far edge, 12.37 m away.
#[test]
fn closest_points_of_a_large_circle_and_a_large_sheet_are_the_closest() {
    all_fixes();
    for (r, half) in [
        (10_000.0, 100.0),
        (10_000.0, 16_010.0),
        (10_000.0, 17_000.0),
        (10_000.0, 18_000.0),
        (10_000.0, 20_010.0),
        (8_000.0, 20_010.0),
        (100_000.0, 200_010.0),
    ] {
        let cylinder = make_cylinder([0.0, 0.0, 0.0], r, 1_000.0).unwrap();
        let (record, order) = cylinder.to_record().unwrap();
        let rim = record
            .edges
            .iter()
            .position(|e| matches!(e.curve, Curve::Circle { .. }))
            .unwrap();
        let rim_curve = cylinder.edge_curve(&order, rim).unwrap();
        let x = -r - 1.0;
        let corners = [
            [x, -half, -half],
            [x, half, -half],
            [x, half, half],
            [x, -half, half],
        ];
        let sides: Vec<SweepCurve> = (0..4)
            .map(|i| SweepCurve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        let sheet = planar_faces(&sides).unwrap();
        let closest = sheet
            .closest_to_curve(&sheet.own_order(), &[0], &[], &rim_curve)
            .unwrap()
            .unwrap();
        let at = format!("r {r}, half side {half}: {closest:?}");
        assert!(near(closest.distance, 1.0, 1e-9), "{at}");
        for (got, want) in closest.from.iter().zip([-r, 0.0, 0.0]) {
            assert!((got - want).abs() < 1e-6, "{at}");
        }
        for (got, want) in closest.to.iter().zip([x, 0.0, 0.0]) {
            assert!((got - want).abs() < 1e-6, "{at}");
        }
    }
}

/// `Body::face_point_clear_of_edges` on a slab 40 by 30 by 0.5: the face's point nearest the
/// pick when that is clear of its edges; a pick past the top face's edge comes back square
/// across from it, `reach` in from that edge; one past a corner comes back at the clear region's
/// corner, also when the pick is already partly in from one of its edges; on the narrow end face
/// (0.5 across) the margin is half the room its middle has, a quarter of the thickness. Each
/// answer to a double's precision, as the straight edges allow (the clearance runs straight
/// along each stretch). Bad input is refused.
#[test]
fn a_face_point_clear_of_edges_keeps_the_margin_from_the_exact_edges() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 0.5]).unwrap();
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    let order = b.own_order();
    let face_at = |p: [f64; 3]| {
        (0..6)
            .find(|&f| b.point_on_face(&order, f, p, 1e-9).unwrap().is_some())
            .unwrap()
    };
    let top = face_at([20.0, 15.0, 0.5]);
    let end = face_at([40.0, 15.0, 0.25]);
    let reach = 1.0;
    let clear = |f: usize, near: [f64; 3]| {
        b.face_point_clear_of_edges(&order, f, near, reach)
            .unwrap()
            .unwrap()
    };

    // Clear already: the point itself.
    let q = clear(top, [20.0, 15.0, 0.5]);
    assert!(
        q.iter()
            .zip([20.0, 15.0, 0.5])
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{q:?}"
    );
    // Above the face, clear of its edges: dropped straight onto it.
    let q = clear(top, [12.0, 7.0, 9.0]);
    assert!(
        q.iter()
            .zip([12.0, 7.0, 0.5])
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{q:?}"
    );

    let at = |q: [f64; 3], want: [f64; 3]| {
        assert!(
            q.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
            "{q:?}, want {want:?}"
        );
    };

    // 5 past the edge x = 40: back to x = 40 - reach, square across from the pick.
    at(clear(top, [45.0, 15.0, 0.5]), [40.0 - reach, 15.0, 0.5]);
    // Past the corner (40, 30): the corner of the clear region (39, 29).
    at(clear(top, [45.0, 35.0, 0.5]), [39.0, 29.0, 0.5]);
    // Past the edge x = 40 but already half of `reach` in from the edge y = 30: the nearest clear
    // point is still (39, 29), a full `reach` in from the first edge and only half of it further
    // from the second, not a full `reach` further along that one too.
    at(clear(top, [45.0, 29.5, 0.5]), [39.0, 29.0, 0.5]);

    // The end face x = 40 is 0.5 across: its margin is a quarter of that, 0.125, from z = 0.5.
    at(clear(end, [40.0, 15.0, 3.0]), [40.0, 15.0, 0.375]);

    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            b.face_point_clear_of_edges(&order, top, [0.0; 3], bad),
            Err(Error::Argument)
        );
    }
    assert_eq!(
        b.face_point_clear_of_edges(&order, 6, [0.0; 3], reach),
        Err(Error::Argument)
    );
    assert_eq!(
        b.face_point_clear_of_edges(&order, top, [f64::NAN, 0.0, 0.0], reach),
        Err(Error::Argument)
    );
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
}

/// `Body::face_point_clear_of_edges` on the wall of a cylinder (radius 5, height 10, its seam
/// at +x): the seam runs between two sides of the wall itself, so a pick on it is clear and
/// stays, and a pick near the top rim on the seam comes back `reach` below the rim, still on the
/// seam line. Picks every 1/64 turn round the wall's middle stay where they are.
#[test]
#[allow(clippy::disallowed_methods)] // the picks' closed form, not ops geometry
fn a_face_point_clear_of_edges_keeps_no_margin_from_a_seam() {
    all_fixes();
    let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    assert_eq!(c.counts().unwrap(), [3, 3, 2]);
    let order = c.own_order();
    let wall = (0..3)
        .find(|&f| {
            c.point_on_face(&order, f, [0.0, 5.0, 5.0], 1e-9)
                .unwrap()
                .is_some()
        })
        .unwrap();
    let reach = 1.0;
    let clear = |near: [f64; 3]| {
        c.face_point_clear_of_edges(&order, wall, near, reach)
            .unwrap()
            .unwrap()
    };
    for k in 0..64 {
        let (s, co) = (f64::from(k) * std::f64::consts::TAU / 64.0).sin_cos();
        let near = [5.0 * co, 5.0 * s, 5.0];
        let q = clear(near);
        assert!(
            q.iter().zip(near).all(|(a, b)| (a - b).abs() < 1e-9),
            "{k}: {q:?}"
        );
    }
    let q = clear([5.0, 0.0, 9.5]);
    assert!(
        (10.0 - reach - reach / 8.0..=10.0 - reach).contains(&q[2]),
        "{q:?}"
    );
    assert!((q[0] - 5.0).abs() < 1e-6 && q[1].abs() < 1e-6, "{q:?}");
    assert_eq!(c.counts().unwrap(), [3, 3, 2]);
}

/// Whether each face's normals turn past an angle from a pull (`Body::normals_past`, #35612) on
/// a 40 × 30 × 20 block with a Ø6 hole through its middle along z, pulled along +z, past a
/// quarter turn and 0.01°: the bottom faces back against the pull everywhere, so a point of it is
/// found, off the hole (its box's centre is in the hole); the top, the sides and the hole's wall
/// are nowhere past it. A direction stored as small as 1e-160 is the same direction. A face the
/// body doesn't have, a direction of no length or not finite, and an angle past a half turn are
/// refused.
#[test]
fn normals_past_an_angle_on_a_holed_block() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::face_surface::Analytic;
    use solidcore_ops::pull_side::NormalPast;
    all_fixes();
    let block = make_box([-20.0, -15.0, -10.0], [40.0, 30.0, 20.0]).unwrap();
    let hole = make_cylinder([0.0, 0.0, -15.0], 3.0, 30.0).unwrap();
    let b = boolean(block, hole, BooleanOp::Subtract).unwrap().unwrap();
    let (record, order) = b.to_record().unwrap();
    let surfaces = analytic_surfaces(&b, &record, &order);
    let faces: Vec<usize> = (0..surfaces.len()).collect();
    let angle = PI / 2.0 + 0.01 * PI / 180.0;
    let past = b
        .normals_past(&order, &faces, [0.0, 0.0, 1.0], angle)
        .unwrap()
        .faces;
    assert_eq!(past.len(), faces.len());
    let mut bottoms = 0;
    for (s, p) in surfaces.iter().zip(&past) {
        match s {
            Some(Analytic::Plane { normal, .. }) if normal[2] < -0.99 => {
                bottoms += 1;
                let Some(NormalPast::Somewhere { point }) = p else {
                    panic!("the bottom: {p:?}")
                };
                let off_axis = point[0] * point[0] + point[1] * point[1];
                assert!(
                    (point[2] + 10.0).abs() < 1e-9 && off_axis > 9.0,
                    "{point:?}"
                );
            }
            Some(Analytic::Plane { .. } | Analytic::Cylinder { .. }) => {
                assert_eq!(*p, Some(NormalPast::Nowhere), "{s:?}");
            }
            other => panic!("a face neither plane nor cylinder: {other:?}"),
        }
    }
    assert_eq!(bottoms, 1, "{surfaces:?}");
    let tiny = b
        .normals_past(&order, &faces, [0.0, 0.0, 1e-160], angle)
        .unwrap()
        .faces;
    let kind = |p: &Option<NormalPast>| p.map(|p| matches!(p, NormalPast::Somewhere { .. }));
    assert_eq!(
        tiny.iter().map(kind).collect::<Vec<_>>(),
        past.iter().map(kind).collect::<Vec<_>>()
    );
    assert!(b
        .normals_past(&order, &[faces.len()], [0.0, 0.0, 1.0], angle)
        .is_err());
    assert!(b.normals_past(&order, &faces, [0.0; 3], angle).is_err());
    assert!(b
        .normals_past(&order, &faces, [f64::NAN, 0.0, 1.0], angle)
        .is_err());
    assert!(b
        .normals_past(&order, &faces, [0.0, 0.0, 1.0], 4.0)
        .is_err());
}

/// Turns and moves for [`farthest_as`]: as built; turned by an exact rotation; turned and moved
/// far out; and the turned one at a hundredth and at a thousand times the size.
fn farthest_poses() -> Vec<(&'static str, f64, [[f64; 4]; 4])> {
    let posed = |s: f64, t: [f64; 3]| {
        let c = s / 3.0;
        [
            [c, 2.0 * c, -2.0 * c, 0.0],
            [2.0 * c, c, 2.0 * c, 0.0],
            [2.0 * c, -2.0 * c, -c, 0.0],
            [t[0], t[1], t[2], 1.0],
        ]
    };
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    vec![
        ("as built", 1.0, identity),
        ("turned", 1.0, posed(1.0, [0.0; 3])),
        (
            "far out",
            1.0,
            posed(1.0, [100_000.0, -200_000.0, 50_000.0]),
        ),
        ("small", 0.01, posed(0.01, [3.0, -7.0, 2.0])),
        ("large", 1000.0, posed(1000.0, [3.0, -7.0, 2.0])),
    ]
}

/// The body `make` builds is farthest from each point at the distance beside it, in every pose
/// ([`farthest_poses`]), and the point named is that far away.
fn farthest_as(name: &str, make: &dyn Fn() -> Body, cases: &[([f64; 3], f64)]) {
    for (pose, scale, m) in farthest_poses() {
        let body = make();
        body.transform(&m).unwrap();
        for &(p, want) in cases {
            let mut at = [0.0; 3];
            let [x, y, z, t] = m;
            for ((((out, x), y), z), t) in at.iter_mut().zip(x).zip(y).zip(z).zip(t) {
                *out = p[0] * x + p[1] * y + p[2] * z + t;
            }
            let found = body.farthest_from_point(at).unwrap().unwrap();
            // relative rounding, and that of coordinates of 200000 (3e-11 each)
            let tol = 1e-11 * want * scale + if pose == "far out" { 1e-9 } else { 0.0 };
            let off = (found.distance - want * scale).abs();
            assert!(
                off <= tol,
                "{name}, {pose}, from {p:?}: {} and not {}",
                found.distance / scale,
                want
            );
            let [x, y, z] = found.to;
            let (dx, dy, dz) = (x - at[0], y - at[1], z - at[2]);
            let away = root(dx * dx + dy * dy + dz * dz);
            assert!((away - found.distance).abs() <= tol, "{name}, {pose}");
            assert_eq!(found.from, at);
        }
    }
}

/// #34560: the farthest point of a whole primitive, by hand. A ball: the distance to its centre
/// and its radius. A cylinder or a cone: the far side of one of its rims. A ring: the distance
/// from the far side of its core circle and the tube's radius, also from its axis, where a whole
/// circle is equally far. A box: a corner.
#[test]
fn farthest_from_point_of_primitives_is_the_closed_form() {
    all_fixes();
    farthest_as(
        "ball",
        &|| make_sphere([0.0; 3], 10.0).unwrap(),
        &[
            ([20.0, 10.0, 20.0], 40.0),
            ([0.0; 3], 10.0),
            ([0.0, 0.0, 7.0], 17.0),
            ([3.0, 4.0, 0.0], 15.0),
            ([1e-7, 0.0, 0.0], 10.000_000_1),
            ([0.0, 0.0, -1000.0], 1010.0),
        ],
    );
    farthest_as(
        "cylinder",
        &|| make_cylinder([0.0; 3], 5.0, 20.0).unwrap(),
        &[
            ([3.0, 4.0, 10.0], root(200.0)),
            ([0.0, 0.0, 10.0], root(125.0)),
            ([30.0, 40.0, -5.0], root(55.0 * 55.0 + 625.0)),
        ],
    );
    farthest_as(
        "cone",
        &|| solidcore_ops::make_cone([0.0; 3], 10.0, 4.0, 12.0).unwrap(),
        &[
            ([0.0, 0.0, 100.0], root(10_100.0)),
            ([30.0, 0.0, 6.0], root(1636.0)),
            ([0.0, 0.0, -20.0], root(32.0 * 32.0 + 16.0)),
        ],
    );
    farthest_as(
        "ring",
        &|| make_torus([0.0; 3], 20.0, 5.0).unwrap(),
        &[
            ([0.0, 0.0, 15.0], 30.0),
            ([0.0; 3], 25.0),
            ([40.0, 0.0, 0.0], 65.0),
            ([30.0, 40.0, 15.0], root(5125.0) + 5.0),
            ([1e-6, 0.0, 0.0], 25.000_001),
        ],
    );
    farthest_as(
        "box",
        &|| make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap(),
        &[([1.0, 2.0, 3.0], root(81.0 + 324.0 + 729.0))],
    );
}

/// #34560: a spline body, the ball of radius 1 stretched to half-axes 20, 10 and 10 (its faces
/// are rational splines). From its centre the longest half-axis. From (0, 0, 6) the squared
/// distance along the ellipse x^2/400 + z^2/100 = 1 is 400 - 4 z^2 + (z - 6)^2, greatest at
/// z = -2: 384 + 64.
#[test]
fn farthest_from_point_of_a_spline_body_is_the_closed_form() {
    all_fixes();
    let stretched = || {
        let b = make_sphere([0.0; 3], 1.0).unwrap();
        b.transform(&[
            [20.0, 0.0, 0.0, 0.0],
            [0.0, 10.0, 0.0, 0.0],
            [0.0, 0.0, 10.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        b
    };
    farthest_as(
        "stretched ball",
        &stretched,
        &[
            ([0.0; 3], 20.0),
            ([0.0, 0.0, 6.0], root(448.0)),
            ([0.0, -6.0, 0.0], root(448.0)),
            ([50.0, 0.0, 0.0], 70.0),
        ],
    );
}

/// #34560: the farthest place on a round is that of the rolling ball, not of the net the round is
/// drawn with, which may be 4e-6 off. A cylinder of radius 8 about z cut by a ball of radius 12
/// about (3, 0, 0), both rims rounded at 1. The rolling ball's centre c is 7 from the axis and 11
/// from (3, 0, 0), so |c|^2 = 112 + 6 c.x. From p = (x, y, 0) its squared distance is
/// 112 + 6 c.x - 2 p.c + |p|^2, greatest where c lies away from (x - 3, y): with h the length of
/// that, 112 + |p|^2 + 14 h. The round reaches 1 further, straight on, as p, the ball's centre and
/// the ball's far side are in one line that leaves between the round's two rails.
#[test]
fn farthest_from_point_of_a_round_is_the_rolling_balls() {
    use solidcore_ops::blend::{blend, Blend, Corners};
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let rounded = || {
        let rod = make_cylinder([0.0, 0.0, -20.0], 8.0, 40.0).unwrap();
        let ball = make_sphere([3.0, 0.0, 0.0], 12.0).unwrap();
        let b = boolean(rod, ball, BooleanOp::Intersect).unwrap().unwrap();
        // every edge but the seams, which the blend names as smooth
        let mut rims: Vec<usize> = (0..b.counts().unwrap()[1]).collect();
        loop {
            let sizes = vec![1.0; rims.len()];
            match blend(&b, Blend::Round, &rims, &sizes, &[], Corners::Filled) {
                Err(Error::EdgeNotBlendable { edge, .. }) => rims.retain(|&e| e != edge),
                done => {
                    done.unwrap();
                    break;
                }
            }
        }
        assert!(!rims.is_empty());
        b
    };
    let far = |x: f64, y: f64, h: f64| ([x, y, 0.0], 1.0 + root(112.0 + x * x + y * y + 14.0 * h));
    farthest_as(
        "rounded rod",
        &rounded,
        &[
            far(-9.0, 5.0, 13.0),
            far(6.0, 4.0, 5.0),
            far(11.0, -15.0, 17.0),
            far(3.3, 0.4, 0.5),
        ],
    );
}

/// #34560: a place cut away from a face is not on the body, however far it is. A ball of radius
/// 10 cut flat at z = -6, its new rim of radius 8 there: from (0, 0, 20) the rim, 26 below and 8
/// out, not the ball's far end at 30. A ball drilled along z with radius 6: the hole's far rim, 8
/// below the centre. A ring kept inside its core circle's cylinder: the cut's edges, 5 above and
/// below the core circle, though the ring's outer half is farther all round.
#[test]
fn farthest_from_point_leaves_out_what_is_cut_away() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    farthest_as(
        "cut ball",
        &|| {
            let ball = make_sphere([0.0; 3], 10.0).unwrap();
            let block = make_box([-20.0, -20.0, -6.0], [40.0, 40.0, 40.0]).unwrap();
            boolean(ball, block, BooleanOp::Intersect).unwrap().unwrap()
        },
        &[
            ([0.0, 0.0, 20.0], root(740.0)),
            ([5.0, 0.0, 20.0], root(845.0)),
            ([0.0, 0.0, -20.0], 30.0),
            ([30.0, 0.0, 0.0], 40.0),
        ],
    );
    farthest_as(
        "drilled ball",
        &|| {
            let ball = make_sphere([0.0; 3], 10.0).unwrap();
            let drill = make_cylinder([0.0, 0.0, -20.0], 6.0, 40.0).unwrap();
            boolean(ball, drill, BooleanOp::Subtract).unwrap().unwrap()
        },
        &[
            ([0.0, 0.0, 20.0], root(820.0)),
            ([0.0; 3], 10.0),
            ([20.0, 0.0, 0.0], 30.0),
        ],
    );
    farthest_as(
        "inner half of a ring",
        &|| {
            let ring = make_torus([0.0; 3], 20.0, 5.0).unwrap();
            let core = make_cylinder([0.0, 0.0, -10.0], 20.0, 20.0).unwrap();
            boolean(ring, core, BooleanOp::Intersect).unwrap().unwrap()
        },
        &[([0.0; 3], root(425.0)), ([0.0, 0.0, 15.0], root(800.0))],
    );
}

/// #34560: one edge may have corners: a square sheet of side 20 bounded by one closed spline of
/// degree 1 through its corners. Its only vertex is (0, 0, 0), and the corner (20, 20, 0) is the
/// farthest from there, the corner (0, 20, 0) from (20, 0, 0).
#[test]
fn farthest_from_point_finds_a_corner_inside_an_edge() {
    all_fixes();
    let sheet = || {
        let corner = |x: f64, y: f64| [x, y, 0.0, 1.0];
        let outline = SweepCurve::Nurbs {
            degree: 1,
            points: vec![
                corner(0.0, 0.0),
                corner(20.0, 0.0),
                corner(20.0, 20.0),
                corner(0.0, 20.0),
                corner(0.0, 0.0),
            ],
            knots: vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
        };
        planar_faces(&[outline]).unwrap()
    };
    assert_eq!(sheet().counts().unwrap(), [1, 1, 1]);
    let diagonal = root(800.0);
    farthest_as(
        "square of one edge",
        &sheet,
        &[
            ([0.0; 3], diagonal),
            ([20.0, 0.0, 0.0], diagonal),
            ([10.0, 10.0, 0.0], root(200.0)),
        ],
    );
}
