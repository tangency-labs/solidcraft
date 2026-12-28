//! `make_wedge`: a box from its origin whose face at y = dy is narrowed to x in `top_x` and z in
//! `top_z`. The wedge is a prismatoid, so its volume is the closed form
//! `dy / 6 (A0 + 4 Am + A1)` with the end and mid sections `A0 = dx dz`, `A1 = wx wz` and
//! `Am = (dx + wx) (dz + wz) / 4`, for `wx = top_x` span and `wz = top_z` span.
#![allow(
    clippy::disallowed_methods, // the closed-form volume, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)] // test helpers

mod common;

use common::*;
use solidcore::curve::curve::Curve;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::Vec3;
use solidcore_ops::{make_tetrahedron, make_wedge, Body, CheckLevel, Error};

/// The wedge's volume by the prismatoid formula, for the box `dims` and the spans `wx`, `wz`.
fn prismatoid_volume(dims: [f64; 3], wx: f64, wz: f64) -> f64 {
    let [dx, dy, dz] = dims;
    dy / 6.0 * (dx * dz + (dx + wx) * (dz + wz) + wx * wz)
}

/// The counter-clockwise prism of the polygon `pts` in xy from z = 0 to `h`: the extrusion each
/// wedge below is compared with.
fn prism(pts: &[(f64, f64)], h: f64) -> Body {
    let pts = pts.to_vec();
    built(move |k| {
        let n = pts.len();
        let mut curves = Vec::new();
        for i in 0..n {
            let (a, c) = (pts[i], pts[(i + 1) % n]);
            curves.push(Curve::from(create_line_segment(
                Vec3::new(a.0, a.1, 0.0),
                Vec3::new(c.0, c.1, 0.0),
            )?));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, 0.0, 3, false)
    })
}

fn assert_wedge(b: &Body, dims: [f64; 3], wx: f64, wz: f64, faces: usize) {
    let want = prismatoid_volume(dims, wx, wz);
    let v = volume(b);
    assert!(rel(v, want) < 1e-9, "volume {v}, closed form {want}");
    assert_eq!(b.counts().unwrap()[0], faces);
    b.check_solid().unwrap();
}

#[test]
fn a_general_wedge_has_the_prismatoid_volume_and_six_faces() {
    // dy 20; the top 20 wide in x, 9 in z, at x 10..30 and z 3..12
    let dims = [40.0, 20.0, 15.0];
    let b = make_wedge([0.0; 3], dims, [10.0, 30.0], [3.0, 12.0]).unwrap();
    assert_wedge(&b, dims, 20.0, 9.0, 6);
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
}

#[test]
fn a_wedge_collapsed_in_x_is_five_faces_nine_edges_six_vertices() {
    let dims = [40.0, 20.0, 15.0];
    let b = make_wedge([0.0; 3], dims, [0.0, 0.0], [3.0, 12.0]).unwrap();
    assert_wedge(&b, dims, 0.0, 9.0, 5);
    assert_eq!(b.counts().unwrap(), [5, 9, 6]);
}

#[test]
fn a_wedge_collapsed_in_z_is_five_faces_nine_edges_six_vertices() {
    let dims = [40.0, 20.0, 15.0];
    let b = make_wedge([0.0; 3], dims, [10.0, 30.0], [5.0, 5.0]).unwrap();
    assert_wedge(&b, dims, 20.0, 0.0, 5);
    assert_eq!(b.counts().unwrap(), [5, 9, 6]);
}

#[test]
fn a_wedge_is_placed_from_its_origin() {
    let dims = [40.0, 20.0, 15.0];
    let at = make_wedge([0.0; 3], dims, [10.0, 30.0], [3.0, 12.0]).unwrap();
    let moved = make_wedge([5.0, -2.0, 7.0], dims, [10.0, 30.0], [3.0, 12.0]).unwrap();
    assert!(rel(volume(&at), volume(&moved)) < 1e-12);
    assert_eq!(moved.counts().unwrap(), at.counts().unwrap());
    moved.check_solid().unwrap();
}

/// The right triangle 40 by 20 extruded 15 is the wedge with its top collapsed to the edge at
/// x 0, y 20: same volume and counts.
#[test]
fn the_triangle_prism_is_the_wedge_collapsed_in_x() {
    let wedge = make_wedge([0.0; 3], [40.0, 20.0, 15.0], [0.0, 0.0], [0.0, 15.0]).unwrap();
    let old = prism(&[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0)], 15.0);
    assert!(rel(volume(&wedge), volume(&old)) < 1e-9);
    assert_eq!(wedge.counts().unwrap(), old.counts().unwrap());
    wedge.check_solid().unwrap();
}

/// The trapezoid with its top 20 wide at x 10..30, extruded 15: the wedge with its z range whole.
#[test]
fn the_trapezoid_prism_is_the_wedge_whole_in_z() {
    let wedge = make_wedge([0.0; 3], [40.0, 20.0, 15.0], [10.0, 30.0], [0.0, 15.0]).unwrap();
    let old = prism(&[(0.0, 0.0), (40.0, 0.0), (30.0, 20.0), (10.0, 20.0)], 15.0);
    assert!(rel(volume(&wedge), volume(&old)) < 1e-9);
    assert_eq!(wedge.counts().unwrap(), old.counts().unwrap());
    wedge.check_solid().unwrap();
}

/// The trapezoid (0, 0), (200, 0), (100, 100), (0, 100) extruded 100: the wedge 200 by 100 by 100
/// with its top at x 0..100.
#[test]
fn the_slanted_block_is_the_wedge_with_its_top_at_x_0_to_100() {
    let wedge = make_wedge([0.0; 3], [200.0, 100.0, 100.0], [0.0, 100.0], [0.0, 100.0]).unwrap();
    let old = prism(
        &[(0.0, 0.0), (200.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
        100.0,
    );
    assert!(rel(volume(&wedge), volume(&old)) < 1e-9);
    assert_eq!(wedge.counts().unwrap(), old.counts().unwrap());
    wedge.check_solid().unwrap();
}

#[test]
fn a_degenerate_wedge_is_refused() {
    let ok = [40.0, 20.0, 15.0];
    let cases: [([f64; 3], [f64; 2], [f64; 2]); 8] = [
        ([0.0, 20.0, 15.0], [10.0, 30.0], [3.0, 12.0]),
        ([40.0, -1.0, 15.0], [10.0, 30.0], [3.0, 12.0]),
        ([40.0, 20.0, 0.0], [10.0, 30.0], [3.0, 12.0]),
        ([40.0, 20.0, 15.0], [30.0, 10.0], [3.0, 12.0]),
        ([40.0, 20.0, 15.0], [10.0, 30.0], [12.0, 3.0]),
        ([40.0, 20.0, 15.0], [5.0, 5.0], [5.0, 5.0]),
        ([f64::NAN, 20.0, 15.0], [10.0, 30.0], [3.0, 12.0]),
        ([40.0, 20.0, 15.0], [10.0, f64::INFINITY], [3.0, 12.0]),
    ];
    for (i, (dims, top_x, top_z)) in cases.into_iter().enumerate() {
        let r = make_wedge([0.0; 3], dims, top_x, top_z);
        assert!(
            matches!(r, Err(Error::Refused { .. })),
            "case {i}: {:?}",
            r.err()
        );
    }
    assert!(make_wedge([0.0; 3], ok, [10.0, 30.0], [3.0, 12.0]).is_ok());
}

/// A wedge passes the full validity check, not only the solid check.
#[test]
fn a_wedge_passes_the_full_check() {
    let b = make_wedge([0.0; 3], [40.0, 20.0, 15.0], [10.0, 30.0], [3.0, 12.0]).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// Legs 2, 3 and 4 square to each other: `2 * 3 * 4 / 6 = 4`, whichever way round its corners
/// are given. Corners in one plane and a corner that is not finite are refused.
#[test]
fn a_tetrahedron_is_solid_whichever_way_round_its_corners_are() {
    let (o, x, y, z) = (
        [1.0, 1.0, 1.0],
        [3.0, 1.0, 1.0],
        [1.0, 4.0, 1.0],
        [1.0, 1.0, 5.0],
    );
    for corners in [[o, x, y, z], [o, y, x, z]] {
        let b = make_tetrahedron(corners).unwrap();
        let v = b.volume(1e-12).unwrap();
        assert!((v - 4.0).abs() < 1e-9, "{corners:?}: {v}");
        assert_eq!(b.counts().unwrap(), [4, 6, 4]);
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        b.check_solid().unwrap();
    }
    assert!(matches!(
        make_tetrahedron([o, x, y, [3.0, 4.0, 1.0]]),
        Err(Error::Refused { .. })
    ));
    assert!(matches!(
        make_tetrahedron([o, x, y, [f64::NAN, 0.0, 0.0]]),
        Err(Error::Argument)
    ));
}
