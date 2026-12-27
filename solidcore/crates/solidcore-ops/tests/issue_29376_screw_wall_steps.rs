//! #29376: the next step on a wall of a screw sweep that is one face over all its turns.
//!
//! A round along a whole wall: the cylinders beside the wall come in half turns, so its edges meet
//! at their seams. The seams are taken out first, and the cylinder pieces joined; a joined piece's
//! own seam then cut an edge in two, and one of the two was dropped from the round. The round ended
//! in the middle of a smooth edge and was refused, or the ladder of attempts after it took minutes.
//!
//! A wall moved along its normal: where the turns are no multiple of a half, the last part of a turn
//! had narrower spans than the half turns, and the two met at a small kink. A wall with a crease in
//! its middle has no offset that is one surface, so the move was refused.

#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test
use solidcore::math::det;
use std::f64::consts::{PI, TAU};

mod common;

use common::{all_fixes, kernel_copy, volume};
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::topology_traverser::face_edges;
use solidcore_ops::offset::offset_faces;
use solidcore_ops::sweep::{screw_sweep_faces_with, Curve, ScrewSweepOptions, ScrewWalls};
use solidcore_ops::{blend, Blend, Body, Corners};

const PITCH: f64 = 5.0;

/// A bead 2 mm square at radius 15, `turns` of [`PITCH`], its profile at the angle `turned`, each
/// flank one face; and its two flanks' places among its faces.
fn bead(turns: f64, turned: f64) -> (Body, Vec<usize>) {
    let points = [[14.0, 0.0], [16.0, 0.0], [16.0, 2.0], [14.0, 2.0]]
        .map(|[r, z]| [r * det::cos(turned), r * det::sin(turned), z]);
    let profile: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: points[i],
            end: points[(i + 1) % 4],
        })
        .collect();
    let options = ScrewSweepOptions {
        law: None,
        tolerance: PITCH * 1e-4,
        walls: ScrewWalls::JoinedEvenly,
    };
    let axis = [0.0, 0.0, 1.0];
    let (body, curves) =
        screw_sweep_faces_with(&profile, [0.0; 3], axis, PITCH, turns, &options).unwrap();
    let flanks = (0..curves.len())
        .filter(|&f| matches!(curves[f], Some(0 | 2)))
        .collect();
    (body, flanks)
}

/// How long a helix of [`PITCH`] at radius `r` is, over a radian of turn.
fn slant(r: f64) -> f64 {
    det::hypot(r, PITCH / TAU)
}

#[test]
fn a_whole_wall_of_a_screw_rounds_wherever_the_sweep_starts() {
    all_fixes();
    let (turns, radius) = (1.5, 0.1);
    let length = TAU * turns * (slant(14.0) + slant(16.0)) + 2.0 * 2.0;
    let takes = (1.0 - PI / 4.0) * radius * radius * length;
    // a joined cylinder's seam cut the wall's edge at 0.3 rad; at -0.6131 it built before too
    for turned in [0.3, -0.613_1] {
        let (body, _) = bead(turns, turned);
        let (_, brep) = kernel_copy(&body);
        let edges = brep.edge_list();
        let is_wall = |f| {
            let surface = brep.face(f).unwrap().surface.clone().unwrap();
            matches!(surface.kind(), SurfaceKind::BSpline(_))
        };
        let wall = *brep.face_list().iter().find(|&&f| is_wall(f)).unwrap();
        let picks: Vec<usize> = face_edges(&brep, wall)
            .unwrap()
            .iter()
            .map(|e| edges.iter().position(|x| x == e).unwrap())
            .collect();
        let before = volume(&body);
        blend(&body, Blend::Round, &picks, &[radius], &[], Corners::Filled).unwrap();
        let took = before - volume(&body);
        assert!(
            (took - takes).abs() < 1e-3,
            "at {turned} rad: takes off {took}, want {takes}"
        );
    }
}

#[test]
fn a_flank_of_a_screw_of_part_turns_moves() {
    all_fixes();
    let distance = 0.1;
    // three turns are the same half turns throughout; the rest end in narrower spans
    for turns in [1.3, 2.6, 3.0] {
        let area = TAU * turns * 2.0 / 6.0 * (slant(14.0) + 4.0 * slant(15.0) + slant(16.0));
        let (body, flanks) = bead(turns, 0.0);
        assert_eq!(flanks.len(), 2, "{turns} turns: each flank is one face");
        let before = volume(&body);
        let (body, order) = Body::from_record(&body.to_record().unwrap().0, true).unwrap();
        offset_faces(&body, &order, &flanks[..1], distance).unwrap();
        let adds = volume(&body) - before;
        assert!(
            (adds - distance * area).abs() < 1e-6 * area,
            "{turns} turns: adds {adds}, want {}",
            distance * area
        );
    }
}
