//! SolidCraft's raked wedge (#1617 there): `data/raked_wedge_noisy_cylinders.json` is the body it
//! hands the last round of `box_intersect_splits_the_end_off_a_raked_wedge_after_its_end_rounds`,
//! its earlier rounds read back as cylinders with rounding in their frames (radius
//! 1.500000000000035, an axis 1.3e-13 off square to the end plane). The exact class is read within
//! the body's tolerance and the certificate to rounding, so a round of those is the class's
//! surface but not provably: it keeps no definition, and builds. It failed with status 1001.
//!
//! The same wedge built here has exact cylinders and takes the same volume.
//!
//! And a wall that is a cylinder only to its spline's fit, rounded by a ball almost its size.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test
use solidcore::math::det;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use common::{kernel_copy, rel, volume};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::Vec3;
use solidcore_ops::blend::{blend, tangent_chain, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, session, Body, BooleanOp, CheckLevel};
use solidcore_record::brep::{Brep as Record, Curve as RecordCurve};

const TANGENT: f64 = 0.5 * std::f64::consts::PI / 180.0;

fn lean() -> f64 {
    det::tan(10f64.to_radians())
}

/// The edge nearest `p`.
fn pick(b: &Body, p: [f64; 3]) -> usize {
    let (k, brep) = kernel_copy(b);
    let q = Vec3::new(p[0], p[1], p[2]);
    let distance = |i: usize| {
        edge_closest_point(&k, &brep, brep.edge_list()[i], q)
            .unwrap()
            .closest
            .distance
    };
    (0..brep.edge_list().len())
        .min_by(|&x, &y| distance(x).total_cmp(&distance(y)))
        .unwrap()
}

fn round(b: &Body, points: &[[f64; 3]], r: f64, chain: bool) {
    let seeds: Vec<usize> = points.iter().map(|&p| pick(b, p)).collect();
    let edges = if chain {
        let chain = tangent_chain(b, None, &seeds, &[], TANGENT).unwrap();
        assert!(chain.undecided.is_empty(), "{chain:?}");
        chain.members
    } else {
        seeds
    };
    blend(b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
}

/// The last round: the outline of both ends.
fn round_the_ends(b: &Body) {
    let top = 60.0 - 60.0 * lean();
    let mut ends = Vec::new();
    for x in [-69.0, 69.0] {
        ends.extend([
            [x, -41.0, 22.0],
            [x, 8.0, 41.0],
            [x, (38.0 + top) / 2.0, 60.0],
        ]);
    }
    round(b, &ends, 0.854, true);
}

/// The wedge with its first four rounds, its cylinders exact.
fn exact_wedge() -> Body {
    let top = 60.0 - 60.0 * lean();
    let profile = [
        [-60.0, 0.0],
        [60.0, 0.0],
        [top, 60.0],
        [38.0, 60.0],
        [-22.0, 22.0],
        [-60.0, 22.0],
    ];
    let at = |p: [f64; 2]| [-69.0, p[0], p[1]];
    let curves: Vec<Curve> = (0..6)
        .map(|i| Curve::Line {
            start: at(profile[i]),
            end: at(profile[(i + 1) % 6]),
        })
        .collect();
    let dir = [1.0, 0.0, 0.0];
    let b = extrude(&curves, dir, 138.0, 0.0, DraftCorner::Curvature, true).unwrap();
    round(&b, &[[0.0, -60.0, 22.0]], 1.2, true);
    round(&b, &[[0.0, -22.0, 22.0]], 1.5, true);
    round(&b, &[[0.0, 38.0, 60.0]], 1.5, true);
    let back = (60.0 + top) / 2.0;
    let four = [
        [-69.0, -60.0, 12.0],
        [69.0, -60.0, 12.0],
        [-69.0, back, 30.0],
        [69.0, back, 30.0],
    ];
    round(&b, &four, 4.0, false);
    b
}

#[test]
fn rounds_as_the_exact_wedge_does() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let record: Record =
        serde_json::from_str(include_str!("data/raked_wedge_noisy_cylinders.json")).unwrap();
    let (noisy, _) = Body::from_record(&record, true).unwrap();
    round_the_ends(&noisy);
    let report = noisy.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(noisy.counts().unwrap()[0], 32);

    let exact = exact_wedge();
    round_the_ends(&exact);
    assert!(
        rel(volume(&noisy), volume(&exact)) < 1e-7,
        "{} {}",
        volume(&noisy),
        volume(&exact)
    );
}

/// A block with a pocket 10 deep whose one corner is the spline that a curvature-continuous round
/// along a plate's top leaves of a corner of radius 8 - 6: 63 cubic pieces, within 2e-7 of the
/// arc of radius 2 about (22, 22), with a radius of curvature of 1.9955 at least.
fn pocket_with_a_spline_corner() -> Body {
    let plate = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 24.0]).unwrap();
    let uprights = [[30.0, 30.0], [30.0, -30.0], [-30.0, 30.0], [-30.0, -30.0]];
    let uprights = uprights.map(|[x, y]| [x, y, 12.0]);
    round(&plate, &uprights, 8.0, false);
    let seed = pick(&plate, [0.0, -30.0, 24.0]);
    let top = tangent_chain(&plate, None, &[seed], &[], TANGENT).unwrap();
    blend(
        &plate,
        Blend::Curvature,
        &top.members,
        &[6.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let (record, _) = plate.to_record().unwrap();
    let corner = record.edges.iter().find_map(|e| {
        let RecordCurve::Spline { knots, points } = &e.curve else {
            return None;
        };
        let (a, b) = (points.first()?, points.last()?);
        let at = |p: &[f64; 3]| p[0] > 20.0 && p[1] > 20.0 && (p[2] - 24.0).abs() < 1e-9;
        (at(a) && at(b)).then(|| {
            let spline = Curve::Nurbs {
                degree: knots.len() - points.len() - 1,
                points: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
                knots: knots.clone(),
            };
            (spline, *a, *b)
        })
    });
    let (corner, a, b) = corner.unwrap();
    // from the corner's ends straight out of the block
    let out = |p: [f64; 3]| {
        if p[0] > p[1] {
            [p[0], 0.0, p[2]]
        } else {
            [0.0, p[1], p[2]]
        }
    };
    let line = |start, end| Curve::Line { start, end };
    let origin = [0.0, 0.0, 24.0];
    let section = [
        corner,
        line(b, out(b)),
        line(out(b), origin),
        line(origin, out(a)),
        line(out(a), a),
    ];
    let down = [0.0, 0.0, -1.0];
    let tool = extrude(&section, down, 10.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let block = make_box([10.0, 10.0, 0.0], [20.0, 20.0, 24.0]).unwrap();
    boolean(block, tool, BooleanOp::Subtract).unwrap().unwrap()
}

/// tangency-labs/solidcraft#40086: a pocket's floor rounded by a ball almost as large as the
/// pocket's spline corner. The ball's centre runs close to the corner's focal curve, where the
/// foot on the wall takes up the rounding of the spline's slope a hundred times over, so that the
/// solve of a station never met its stop: the round was refused (1.98), or built as a face that
/// did not evaluate again (1.94 and 1.96: no volume). 1.994 built before, as a skin, and still
/// does.
///
/// The volume is worked out from the arc: the section `r^2 (1 - pi / 4)` along both walls, 12
/// long each, and round the quarter turn of its centroid.
#[test]
fn a_ball_almost_as_large_as_a_spline_corner_rounds_the_pocket_floor() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let pi = std::f64::consts::PI;
    let part = pocket_with_a_spline_corner();
    let before = part.volume(1e-10).unwrap();
    for (r, within) in [(1.94, 1e-7), (1.96, 1e-7), (1.98, 1e-7), (1.994, 1e-5)] {
        let b = part.copy().unwrap();
        round(&b, &[[24.0, 15.0, 14.0]], r, true);
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{r}: {}", report.text);
        let section = r * r * (1.0 - pi / 4.0);
        let centroid = r * (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi);
        let want = before + section * (24.0 + (2.0 - centroid) * pi / 2.0);
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < within, "{r}: {got} for {want}");
    }
}
