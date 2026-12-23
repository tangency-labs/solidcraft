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

use common::{all_fixes, edge_at, kernel_copy, volume};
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

/// The three edges that meet at the corner of [`corner_rounded`], each by a point on it.
const AT_CORNER: [[f64; 3]; 3] = [
    [8.0, 0.0, 49.355_850_717_012_27],
    [0.0, 8.0, 49.355_850_717_012_27],
    [0.0, 0.0, 60.0],
];

/// The sphere r 50 at the origin and the box 20 x 20 x 75 from it along +Z, joined, the box
/// turned about X by `turn` degrees before the join (the sphere's axis stays on Z, so at 0 the
/// box's upright edge leaves the sphere at its pole, at -90 on its equator); its edges through
/// `picks` (turned with it) rounded `r`, with every fix on as the app runs.
fn corner_rounded(turn: f64, picks: &[[f64; 3]], r: f64) -> Body {
    all_fixes();
    let sphere = make_sphere([0.0; 3], 50.0).unwrap();
    let bx = make_box([0.0; 3], [20.0, 20.0, 75.0]).unwrap();
    let a = turn.to_radians();
    bx.transform(&rotation([0.0; 3], [1.0, 0.0, 0.0], a).unwrap())
        .unwrap();
    let b = boolean(sphere, bx, BooleanOp::Union).unwrap().unwrap();
    let edges: Vec<usize> = picks
        .iter()
        .map(|&[x, y, z]| {
            edge_at(
                &b,
                [x, y * a.cos() - z * a.sin(), y * a.sin() + z * a.cos()],
            )
        })
        .collect();
    let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false; picks.len()]);
    b.check_solid().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    b
}

/// The volume (within 1e-7 of it) and area (1e-6) of the rounds with the corner on the pole are
/// those with it on the equator, off the seam: a sphere is the same all round. Gives the volume.
fn same_at_pole_and_equator(picks: &[[f64; 3]], r: f64) -> f64 {
    let (pole, equator) = (
        corner_rounded(0.0, picks, r),
        corner_rounded(-90.0, picks, r),
    );
    let (v, w) = (volume(&pole), volume(&equator));
    assert!(
        (v - w).abs() <= 1e-7 * w,
        "{picks:?} r {r}: volume {v} vs {w}"
    );
    let (a, c) = (area(&pole), area(&equator));
    assert!(
        (a - c).abs() <= 1e-6 * c,
        "{picks:?} r {r}: area {a} vs {c}"
    );
    w
}

/// A corner on the sphere's pole (tangency-labs/solidcraft#36573). The seam stops short of it, at
/// the box's next corner, and every seam ends at the pole: turned off that next corner, it ran
/// into the patch the three rounds share at the pole, which came out 14.74 mm^2 of 47.82 (the
/// volume 11.64 mm^3 too large at r 4). The volumes named are 0.69.0's, which it gives with the
/// corner on the pole, on +Y, -Y and -X alike.
#[test]
fn a_corner_on_the_spheres_pole_rounds_as_one_on_its_equator() {
    for (r, want) in [(2.0, 534721.2328), (4.0, 534750.2516), (6.0, 534787.6033)] {
        let v = same_at_pole_and_equator(&AT_CORNER, r);
        assert!(
            (v - want).abs() <= 1e-7 * want,
            "r {r}: volume {v} vs {want}"
        );
    }
}

/// Fewer than three of the edges at the pole rounded: no patch there, and the seam is turned off
/// the box's next corner, without which all but the two arcs are refused, as in 0.69.0.
#[test]
fn rounds_that_only_end_at_the_spheres_pole_build_as_on_its_equator() {
    let [arc, other_arc, _] = AT_CORNER;
    let next_arc = [20.0, 8.0, (50.0_f64 * 50.0 - 464.0).sqrt()];
    let next_upright = [20.0, 0.0, 60.0];
    for r in [2.0, 4.0, 6.0] {
        for (picks, at_4) in [
            (vec![arc], Some(534772.033)),
            (vec![arc, next_arc], Some(534796.874)),
            (vec![arc, next_arc, next_upright], Some(534695.644)),
            (vec![arc, other_arc], None),
            (vec![arc, next_upright], Some(534672.991)),
        ] {
            let v = same_at_pole_and_equator(&picks, r);
            if let (Some(want), true) = (at_4, r == 4.0) {
                assert!(
                    (v - want).abs() <= 1e-7 * want,
                    "{picks:?}: volume {v} vs {want}"
                );
            }
        }
    }
}

/// As [`corner_rounded`] with the box's upright edge on the pole, the box turned about the
/// sphere's axis by `spin` degrees before the join.
fn corner_rounded_about(spin: f64, picks: &[[f64; 3]], r: f64) -> Body {
    all_fixes();
    let sphere = make_sphere([0.0; 3], 50.0).unwrap();
    let bx = make_box([0.0; 3], [20.0, 20.0, 75.0]).unwrap();
    let a = spin.to_radians();
    bx.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], a).unwrap())
        .unwrap();
    let b = boolean(sphere, bx, BooleanOp::Union).unwrap().unwrap();
    let edges: Vec<usize> = picks
        .iter()
        .map(|&[x, y, z]| {
            edge_at(
                &b,
                [x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos(), z],
            )
        })
        .collect();
    let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("spin {spin}, r {r}, {picks:?}: {e:?}"));
    assert_eq!(made.dropped, vec![false; picks.len()]);
    b.check_solid().unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    b
}

/// A corner on the sphere's pole, whichever way it points about the axis
/// (tangency-labs/solidcraft#36945 and #36944). The sphere is the same all round and the box
/// turned about its axis is the same solid turned, so each volume and area is that of the corner
/// on the equator, off the seam and the poles. Where neither of the box's sides lay on the seam,
/// the seam was one more edge at the pole: the two arcs came out 1.08 mm^3 short at r 4 and the
/// three edges were refused. One arc alone, the seam along the other side's arc, was not a closed
/// solid (the first arc turned 270 degrees, the other one as built).
#[test]
fn a_corner_on_the_spheres_pole_rounds_the_same_whichever_way_it_points() {
    let [arc, other_arc, upright] = AT_CORNER;
    for r in [2.0, 4.0, 6.0] {
        for picks in [
            vec![arc],
            vec![arc, other_arc],
            vec![arc, other_arc, upright],
            vec![other_arc],
        ] {
            let equator = corner_rounded(-90.0, &picks, r);
            let (w, c) = (volume(&equator), area(&equator));
            for spin in [0.0, 37.0, 90.0, 180.0, 270.0] {
                let turned = corner_rounded_about(spin, &picks, r);
                let (v, a) = (volume(&turned), area(&turned));
                assert!(
                    (v - w).abs() <= 1e-7 * w,
                    "{picks:?} r {r} turned {spin}: volume {v} vs {w}"
                );
                assert!(
                    (a - c).abs() <= 1e-6 * c,
                    "{picks:?} r {r} turned {spin}: area {a} vs {c}"
                );
            }
        }
    }
}
