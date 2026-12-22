//! T-7759: a box set into a sphere, turned about the sphere's axis so that one of its bottom
//! corners lies on the sphere's seam (the meridian its seam edge runs on), all twelve of the
//! box's edges rounded r 5. A seam is only the sphere's parameterisation, and the sphere is
//! symmetric about Z, so the same box turned 15 degrees further, no corner on the seam, is the
//! same solid turned: its rounded volume and area are the same. On the seam the corner was built
//! lopsided (its patch 31.18 mm^2 against 77.49 at the other three, the rounds beside it larger):
//! the volumes differed by 3.27 mm^3 (5.5e-6 of it) and the areas by 0.82 mm^2 (2.2e-5). The
//! sphere is turned about its axis so its seam leaves the corner before the round is built; the
//! two then agree to 1.6e-7 (volume) and 4.2e-7 (area), the corners' fill patches being fitted on
//! each sphere's own parameterisation. The bound, 1e-6 of each, sits between the two.
#![allow(
    clippy::disallowed_methods, // closed-form placements, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)] // test helpers

mod common;

use common::{kernel_copy, volume};
use solidcore::topology::edge;
use solidcore_ops::affine::rotation;
use solidcore_ops::boolean::boolean;
use solidcore_ops::{blend, make_box, make_sphere, Blend, Body, BooleanOp, CheckLevel, Corners};

/// The angle in degrees about +Z of the middle of `b`'s seam edge (both its sides on one face).
fn seam_angle(b: &Body) -> f64 {
    let (k, mut brep) = kernel_copy(b);
    let seams: Vec<_> = brep
        .edge_list()
        .to_vec()
        .into_iter()
        .filter(|&e| {
            edge::faces(&brep, e, None).unwrap().len() == 1
                && edge::is_seam(&k, &mut brep, e).unwrap()
        })
        .collect();
    assert_eq!(seams.len(), 1, "one seam edge");
    let e = seams[0];
    let interval = brep.edge(e).unwrap().interval;
    let mid = edge::curve(&brep, e)
        .unwrap()
        .unwrap()
        .evaluate_point(&k, 0.5 * (interval.min() + interval.max()))
        .unwrap();
    mid.y.atan2(mid.x).to_degrees()
}

/// The sphere r 50 at the origin and the box 50 x 50 x 75 standing on z 0, centred on Z and
/// turned about it so that its corner (25, 25) lies `off` degrees past the sphere's seam, joined;
/// the box's twelve edges rounded r 5.
fn rounded(off: f64) -> Body {
    let sphere = make_sphere([0.0; 3], 50.0).unwrap();
    let bx = make_box([-25.0, -25.0, 0.0], [50.0, 50.0, 75.0]).unwrap();
    let a = (seam_angle(&sphere) - 45.0 + off).to_radians();
    bx.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], a).unwrap())
        .unwrap();
    let b = boolean(sphere, bx, BooleanOp::Union).unwrap().unwrap();
    // every edge between two faces: the box's twelve (the boolean may leave a side's foot in two
    // pieces), not the sphere's seam
    let edges: Vec<usize> = {
        let (_, brep) = kernel_copy(&b);
        brep.edge_list()
            .iter()
            .enumerate()
            .filter(|&(_, &e)| edge::faces(&brep, e, None).unwrap().len() == 2)
            .map(|(i, _)| i)
            .collect()
    };
    blend(&b, Blend::Round, &edges, &[5.0], &[], Corners::Filled).unwrap();
    b.check_solid().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    b
}

/// The sum of `b`'s faces' areas.
fn area(b: &Body) -> f64 {
    let (rec, order) = b.to_record().unwrap();
    (0..rec.faces.len())
        .map(|i| b.face_area(&order, i, 1e-10).unwrap())
        .sum()
}

#[test]
fn a_corner_on_the_spheres_seam_rounds_as_one_off_it() {
    let (on, off) = (rounded(0.0), rounded(15.0));
    let (v_on, v_off) = (volume(&on), volume(&off));
    let (a_on, a_off) = (area(&on), area(&off));
    assert!(
        (v_on - v_off).abs() <= 1e-6 * v_on,
        "volume {v_on} vs {v_off}"
    );
    assert!(
        (a_on - a_off).abs() <= 1e-6 * a_on,
        "area {a_on} vs {a_off}"
    );
}
