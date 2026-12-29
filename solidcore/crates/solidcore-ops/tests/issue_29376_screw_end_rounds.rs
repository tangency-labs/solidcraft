//! #29376: rounds at the end of a screw bead on a rod. The bead's leaning wall is one face over all
//! its turns, whose edge on the start runs in the screw's angle. At the corner of the wall's round
//! and the root's, that edge and its continuation past the corner (in millimetres) bound one patch,
//! and the patch folded back on itself where they join ("Control Net doubles back on itself"): the
//! round was refused on every wall of more than about half a turn.
//!
//! The same bead with a face for each half turn is the same solid, so its rounds are the oracle.

#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test
use solidcore::math::det;

mod common;

use common::{all_fixes, kernel_copy, volume};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::Vec3;
use solidcore_ops::boolean::{boolean, BooleanOp};
use solidcore_ops::sweep::{screw_sweep_with, Curve, ScrewSweepOptions, ScrewWalls};
use solidcore_ops::{blend, make_cylinder, Blend, Body, Corners};

/// The bead's pitch radius, width and height, its pitch, and the rod's radius.
const BEAD: [f64; 5] = [10.0, 1.6, 1.4, 2.0, 10.208];
/// Where the bead starts: clear of the rod's seam.
const START: f64 = 5.0;
/// The bead's angle at the start, so that the rod's seam is not there.
const TURNED: f64 = -0.613_1;

/// The point of the start's plane at radius `x`, height `z` over the bead's middle.
fn on_start(x: f64, z: f64) -> [f64; 3] {
    [x * det::cos(TURNED), x * det::sin(TURNED), START + z]
}

/// The rod with a triangular bead of `turns` round it, its walls laid out as `walls`.
fn beaded_rod(turns: f64, walls: ScrewWalls) -> Body {
    let [r, w, h, pitch, rod] = BEAD;
    let points = [
        on_start(r - w / 2.0, -h / 2.0),
        on_start(r + w / 2.0, 0.0),
        on_start(r - w / 2.0, h / 2.0),
    ];
    let profile: Vec<Curve> = (0..3)
        .map(|i| Curve::Line {
            start: points[i],
            end: points[(i + 1) % 3],
        })
        .collect();
    let options = ScrewSweepOptions {
        law: None,
        tolerance: pitch * 1e-4,
        walls,
    };
    let bead =
        screw_sweep_with(&profile, [0.0; 3], [0.0, 0.0, 1.0], pitch, turns, &options).unwrap();
    let rod = make_cylinder([0.0; 3], rod, 2.0 * START + pitch * turns).unwrap();
    boolean(rod, bead, BooleanOp::Union).unwrap().unwrap()
}

/// What rounding the start's lower edge and its root by `radius` adds to the rod's volume.
fn rounded(body: &Body, radius: f64) -> f64 {
    let [r, w, h, _, rod] = BEAD;
    let x = (rod + r + w / 2.0) / 2.0;
    let z = h / 2.0 * (r + w / 2.0 - x) / w;
    let (k, brep) = kernel_copy(body);
    let edges = brep.edge_list();
    let nearest = |p: [f64; 3]| {
        let gap = |i: usize| {
            edge_closest_point(&k, &brep, edges[i], Vec3::new(p[0], p[1], p[2]))
                .unwrap()
                .closest
                .distance
        };
        (0..edges.len())
            .min_by(|&a, &b| gap(a).total_cmp(&gap(b)))
            .unwrap()
    };
    let picks = [nearest(on_start(x, -z)), nearest(on_start(rod, 0.0))];
    let before = volume(body);
    blend(body, Blend::Round, &picks, &[radius], &[], Corners::Filled).unwrap();
    volume(body) - before
}

#[test]
fn a_screw_walls_end_and_its_root_round_together_whatever_the_walls_faces() {
    all_fixes();
    for turns in [0.75, 3.0] {
        for radius in [0.05, 0.2] {
            let [pieces, joined] = [ScrewWalls::Pieces, ScrewWalls::Joined]
                .map(|walls| rounded(&beaded_rod(turns, walls), radius));
            // the convex edge's round takes off more than the shorter root's puts on
            assert!(pieces < 0.0, "{turns} turns, {radius}: {pieces}");
            assert!(
                (joined - pieces).abs() < 1e-3 * pieces.abs(),
                "{turns} turns, {radius}: {joined} against {pieces}"
            );
        }
    }
}
