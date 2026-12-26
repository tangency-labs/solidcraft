//! The #33661 review (`CodeRabbit` 4942179381): with "Certify geometry" off, a tangent-edge decision
//! samples the face normals first, and a spline face can bend between the samples. A ruled
//! sheet over y in [0, 1] from the x axis to a cubic bump at y = 1 (z 0 at every x =
//! k/8, 1 at x = 1/16) is `(x, y, y g(x))`: along its edge y = 0 its normal is `(0, -g, 1)`, so
//! it meets the plane z = 0 beyond the edge tangentially at every k/8 and at 45 degrees at
//! x = 1/16. The edge's pcurves are one piece, whose samples land on the k/8. Fast must not
//! call it tangent: a sampled `Tangent` is taken only between analytic faces, and this one is
//! proved, `NotTangent` as with the setting on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore_ops::session::certifying;
use solidcore_ops::stitch::sew;
use solidcore_ops::sweep::{loft, planar_faces, Curve};
use solidcore_ops::tangent::edges_smooth_ordered;

#[test]
fn a_spline_face_bent_between_the_samples_is_not_tangent_with_certify_off() {
    let axis = Curve::Line {
        start: [0.0, 0.0, 0.0],
        end: [1.0, 0.0, 0.0],
    };
    // a cubic bump over x in [0, 1/8]: the uniform cubic B-spline basis function on the knots
    // 0, 1/32, .., 4/32 (2/3 at its middle) scaled by 3/2, so g(1/16) = 1, and 0 at every k/8;
    // knots every 1/32, the control points' x at their Greville abscissae so x(u) = u, and the
    // curve C2 throughout (the sheet one face, with no knot line of its own to split at)
    let knots: Vec<f64> = [0.0; 3]
        .into_iter()
        .chain((0..=32).map(|j| f64::from(j) / 32.0))
        .chain([1.0; 3])
        .collect();
    let hat = Curve::Nurbs {
        degree: 3,
        points: (0..35)
            .map(|i| {
                let x = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                [x, 1.0, if i == 3 { 1.5 } else { 0.0 }, 1.0]
            })
            .collect(),
        knots,
    };
    let wall = loft(&[vec![axis], vec![hat]], 1, false).unwrap();
    let floor = planar_faces(&[
        Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [1.0, 0.0, 0.0],
        },
        Curve::Line {
            start: [1.0, 0.0, 0.0],
            end: [1.0, -1.0, 0.0],
        },
        Curve::Line {
            start: [1.0, -1.0, 0.0],
            end: [0.0, -1.0, 0.0],
        },
        Curve::Line {
            start: [0.0, -1.0, 0.0],
            end: [0.0, 0.0, 0.0],
        },
    ])
    .unwrap();
    // (the two sheets sewn along y = 0: their one shared edge is the one edge left closed)
    let sewn = sew(&[&wall, &floor], 1e-6).unwrap();
    let (record, order) = sewn.body.to_record().unwrap();
    let shared: Vec<usize> = (0..record.edges.len())
        .filter(|e| !sewn.open_edges.contains(e))
        .collect();
    let [seam] = shared[..] else {
        panic!("one shared edge: {shared:?}");
    };
    let [a, z] = record.edges[seam]
        .vertices
        .map(|v| record.vertices[v as usize].point);
    assert!(
        a[1].abs() < 1e-9 && z[1].abs() < 1e-9 && (a[0] - z[0]).abs() > 0.99,
        "{a:?} {z:?}"
    );
    let sewn = sewn.body;
    let half = std::f64::consts::PI / 360.0;
    for certify in [true, false] {
        let smooth = certifying(certify, || {
            edges_smooth_ordered(&sewn, &order, &[seam], half)
        })
        .unwrap();
        assert_eq!(
            smooth,
            vec![Some(false)],
            "certify {certify}: a 45 degree crease at x = 1/16"
        );
    }
}
