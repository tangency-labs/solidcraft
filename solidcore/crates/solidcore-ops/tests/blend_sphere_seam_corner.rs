//! T-7759: a box set into a sphere, turned about the sphere's axis so that one of its bottom
//! corners lies on the sphere's seam (the meridian its seam edge runs on), all twelve of the
//! box's edges rounded r 5. The solid has the box's four-fold symmetry about Z, and a seam is
//! only the sphere's parameterisation, so the round's faces come in fours of one area each (the
//! sphere's face and the box's top, on the axis, are one each). On the seam the corner was built
//! lopsided: its patch 30.74 mm^2 against 77.49 at the other three, the rounds beside it 223.50
//! against 195.41. The sphere is placed again with its seam clear of the face's edges before the
//! round is built, and the corner is the others' again.
//!
//! The same box turned 15 degrees further is the same solid turned about Z (the sphere is
//! symmetric about it), with no corner on the seam, so its rounded volume is the same.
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

/// The areas of `b`'s faces, smallest first.
fn areas(b: &Body) -> Vec<f64> {
    let (rec, order) = b.to_record().unwrap();
    let mut out: Vec<f64> = (0..rec.faces.len())
        .map(|i| b.face_area(&order, i, 1e-10).unwrap())
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

#[test]
fn dbg_t7759_areas() {
    for deg in [0.0] {
        let b = rounded(deg);
        eprintln!("DBG deg {deg} vol {} areas {:?}", volume(&b), areas(&b));
    }
}

#[test]
fn a_corner_on_the_spheres_seam_is_rounded_as_the_others() {
    let b = rounded(0.0);
    let a = areas(&b);
    // the sphere's face and the box's top are the two largest, one each; the rest in fours
    let (fours, ones) = a.split_at(a.len() - 2);
    assert!(ones[0] > 1000.0, "{a:?}");
    assert_eq!(fours.len() % 4, 0, "{a:?}");
    for group in fours.chunks(4) {
        let (lo, hi) = (group[0], group[3]);
        assert!(
            hi - lo <= 1e-6 * hi,
            "faces of one kind differ: {group:?} in {a:?}"
        );
    }
}

#[test]
fn the_box_turned_off_the_seam_rounds_to_the_same_volume() {
    let on = volume(&rounded(0.0));
    let off = volume(&rounded(15.0));
    assert!((on - off).abs() <= 1e-6 * on, "{on} vs {off}");
}
