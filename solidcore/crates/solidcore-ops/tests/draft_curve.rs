//! The curves of a draft angle on whole bodies, against closed forms.
#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used,
    clippy::float_arithmetic
)] // test helpers

mod common;

use std::f64::consts::PI;

use common::edge_at;
use solidcore_ops::curve::arc_length;
use solidcore_ops::draft_curve::{draft_curves, DraftCurves, FaceDraft, Piece};
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::{
    blend, make_box, make_cone, make_cylinder, make_sphere, make_torus, Blend, Body, Corners, Error,
};
use solidcore_record::Vec3;

const UP: [f64; 3] = [0.0, 0.0, 1.0];
const TOL: f64 = 1e-4;

fn all(body: &Body, pull: [f64; 3], degrees: f64) -> DraftCurves {
    let (record, order) = body.to_record().unwrap();
    let faces: Vec<usize> = (0..record.faces.len()).collect();
    let found = draft_curves(body, &order, &faces, pull, degrees.to_radians(), TOL).unwrap();
    assert_eq!(found.unclear, []);
    found
}

fn length(wire: &[Piece]) -> f64 {
    wire.iter()
        .map(|(c, r)| arc_length(c, Some(*r)).unwrap())
        .sum()
}

/// The points of a wire in order, `n` to a piece and both ends, each piece starting where the one
/// before it ends.
fn points(wire: &[Piece], n: u32) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for (curve, range) in wire {
        let curve = ExactCurve::read(curve).unwrap();
        for i in 0..=n {
            let p = curve.at(*range, f64::from(i) / f64::from(n)).unwrap().0;
            if let Some(last) = out.last().filter(|_| i == 0) {
                assert!(last.dist(p) < 1e-6, "a gap of {}", last.dist(p));
            }
            out.push(p);
        }
    }
    out
}

fn closes(wire: &[Piece]) -> bool {
    let p = points(wire, 1);
    p[0].dist(p[p.len() - 1]) < 1e-6
}

#[test]
fn a_balls_curve_is_a_circle() {
    let ball = make_sphere([0.0; 3], 10.0).unwrap();
    for (degrees, z, long) in [
        (0.0, 0.0, 62.832),
        (30.0, 5.0, 54.414),
        (-30.0, -5.0, 54.414),
    ] {
        let found = all(&ball, UP, degrees);
        assert_eq!(found.wires.len(), 1, "{degrees}");
        assert!((length(&found.wires[0]) - long).abs() < 1e-3, "{degrees}");
        assert!(closes(&found.wires[0]), "{degrees}");
        for p in points(&found.wires[0], 50) {
            assert!(
                (p.z - z).abs() < 1e-6 && (p.x.hypot(p.y) - (100.0 - z * z).sqrt()).abs() < 1e-6
            );
        }
    }
    // the pull's length says nothing
    assert_eq!(all(&ball, [0.0, 0.0, 7.0], 30.0), all(&ball, UP, 30.0));
}

/// A cone's wall has one angle, its ends another each.
#[test]
fn faces_that_have_it_everywhere_or_nowhere_are_told_apart() {
    let high = 10.0 * 3.0_f64.sqrt();
    let cone = make_cone([0.0; 3], 20.0, 10.0, high).unwrap();
    let found = all(&cone, UP, 30.0);
    assert_eq!(found.wires, Vec::<Vec<Piece>>::new());
    let count = |s| found.faces.iter().filter(|f| **f == s).count();
    let walls = count(FaceDraft::Everywhere);
    assert!(walls > 0);
    assert_eq!(count(FaceDraft::Nowhere) + walls, found.faces.len());
    let found = all(&cone, UP, 31.0);
    assert!(found.faces.iter().all(|f| *f == FaceDraft::Nowhere));
}

/// Lying along X, a cylinder has two lines, `r sin a` up and `r cos a` to each side.
#[test]
fn a_cylinder_pulled_across_has_two_lines() {
    let bar = make_cylinder([0.0; 3], 10.0, 40.0).unwrap();
    for degrees in [0.0_f64, 30.0] {
        let found = all(&bar, [1.0, 0.0, 0.0], degrees);
        assert_eq!(found.wires.len(), 2);
        let (s, c) = degrees.to_radians().sin_cos();
        for wire in &found.wires {
            assert!((length(wire) - 40.0).abs() < 1e-6);
            for p in points(wire, 10) {
                assert!((p.x - 10.0 * s).abs() < 1e-6 && (p.y.abs() - 10.0 * c).abs() < 1e-6);
            }
        }
    }
}

/// A block with its four upright edges rounded at 5 and then its top edge all round at 3: the
/// curve runs over eight tangent faces and closes, on the top round `3 - 3 sin a` under the top and
/// `3 - 3 cos a` in from the walls.
#[test]
fn a_curve_goes_on_over_tangent_faces_and_closes() {
    let (w, d, h, upright, round) = (40.0, 30.0, 20.0, 5.0, 3.0);
    let block = make_box([0.0; 3], [w, d, h]).unwrap();
    let corners = [
        [0.0, 0.0, 10.0],
        [w, 0.0, 10.0],
        [w, d, 10.0],
        [0.0, d, 10.0],
    ];
    let edges = corners.map(|p| edge_at(&block, p));
    let kind = Blend::Round;
    let body = blend(&block, kind, &edges, &[upright; 4], &[], Corners::Rolling)
        .unwrap()
        .body;
    let e = upright * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let rim = [
        [w / 2.0, 0.0, h],
        [w / 2.0, d, h],
        [0.0, d / 2.0, h],
        [w, d / 2.0, h],
        [e, e, h],
        [w - e, e, h],
        [w - e, d - e, h],
        [e, d - e, h],
    ]
    .map(|p| edge_at(&body, p));
    let body = blend(&body, kind, &rim, &[round; 8], &[], Corners::Rolling)
        .unwrap()
        .body;
    for degrees in [30.0_f64, 3.0, 85.0] {
        let (s, c) = degrees.to_radians().sin_cos();
        let found = all(&body, UP, degrees);
        assert_eq!(found.wires.len(), 1, "{degrees}: {:?}", found.faces);
        let wire = &found.wires[0];
        assert_eq!(wire.len(), 8, "{degrees}");
        assert!(closes(wire), "{degrees}");
        let inset = round * (1.0 - c);
        let want = 2.0 * (w + d) - 8.0 * upright + 2.0 * PI * (upright - inset);
        assert!(
            (length(wire) - want).abs() < 1e-3,
            "{} {want}",
            length(wire)
        );
        for p in points(wire, 20) {
            assert!((p.z - (h - round + round * s)).abs() < 1e-4, "{p:?}");
            // how far in from the rounded outline of the walls
            let x = (p.x - w / 2.0).abs() - (w / 2.0 - upright);
            let y = (p.y - d / 2.0).abs() - (d / 2.0 - upright);
            let out = x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0);
            assert!((upright - out - inset).abs() < 1e-4, "{p:?}");
        }
        assert_eq!(
            found
                .faces
                .iter()
                .filter(|f| **f == FaceDraft::Curves)
                .count(),
            8
        );
    }
    // At 0 the walls have it all over, and the round has it where it meets them.
    let found = all(&body, UP, 0.0);
    assert_eq!(
        found
            .faces
            .iter()
            .filter(|f| **f == FaceDraft::Everywhere)
            .count(),
        8
    );
    assert_eq!(found.wires.len(), 1);
    assert!(closes(&found.wires[0]));
    assert!(points(&found.wires[0], 9)
        .iter()
        .all(|p| (p.z - 17.0).abs() < 1e-6));
}

/// A ring about Z has the angle on two circles, at `R + r cos a` and `R - r cos a`, both `r sin a` up.
#[test]
fn a_ring_has_both_circles() {
    let ring = make_torus([0.0; 3], 20.0, 5.0).unwrap();
    let found = all(&ring, UP, 20.0);
    let (s, c) = 20.0_f64.to_radians().sin_cos();
    let mut radii: Vec<f64> = (found.wires.iter())
        .map(|w| {
            assert!(closes(w));
            assert!(points(w, 30).iter().all(|p| (p.z - 5.0 * s).abs() < 1e-6));
            length(w) / (2.0 * PI)
        })
        .collect();
    radii.sort_by(f64::total_cmp);
    assert_eq!(radii.len(), 2);
    assert!((radii[0] - (20.0 - 5.0 * c)).abs() < 1e-6);
    assert!((radii[1] - (20.0 + 5.0 * c)).abs() < 1e-6);
}

#[test]
fn a_request_that_means_nothing_is_refused() {
    let ball = make_sphere([0.0; 3], 10.0).unwrap();
    let (_, order) = ball.to_record().unwrap();
    let ask = |faces: &[usize], pull, angle, tol| {
        draft_curves(&ball, &order, faces, pull, angle, tol).unwrap_err()
    };
    assert_eq!(ask(&[], UP, 0.0, TOL), Error::Argument);
    assert_eq!(ask(&[99], UP, 0.0, TOL), Error::Argument);
    for (pull, angle, tol) in [
        ([0.0; 3], 0.0, TOL),
        ([f64::NAN, 0.0, 1.0], 0.0, TOL),
        (UP, PI / 2.0, TOL),
        (UP, f64::INFINITY, TOL),
        (UP, 0.0, -1.0),
    ] {
        assert!(matches!(ask(&[0], pull, angle, tol), Error::Refused { .. }));
    }
}
