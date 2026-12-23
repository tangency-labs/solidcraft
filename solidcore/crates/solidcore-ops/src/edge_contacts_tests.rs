//! Edges on faces and flush edges between boxes: a T, a lap and a butt joint, each found where it
//! is with its faces, run and gap checked by hand; a gap, an overlap and the reach; the order of
//! the bodies changing nothing but the order of the fields; a narrow face and a narrow hole on a
//! long edge; a hole with spline edges under an edge; a plate leaning on its edge; faces at two heights not flush; a pair at the edge of
//! the reach found in neither order; faces meeting at an angle on one edge not flush; each
//! contact's air direction, and a third part standing on a corner or lying over a butt joint
//! cutting its run; a run passing a body closer than the tolerance asked but clear of it kept
//! whole; an air direction of any finite size; a blocker thinner than the tolerance cutting the
//! run and one beside it leaving it whole; a thin blocker in the corner of large parts; the gap
//! at a cut end; every contact of a lap in order, and a box corner's two corners each once; two
//! bodies cutting a run in turn.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::body::{make_box, make_cylinder, make_sphere, make_torus};
use crate::boolean::{boolean, BooleanOp};
use solidcore::query::edge_contacts::FacePlane;
use solidcore::Point3;

const TOL: f64 = 1e-6;
const REACH: f64 = 5.0;

fn order(b: &Body) -> Order {
    b.to_record().unwrap().1
}

/// The length of a run along an axis (every run in these tests is): its largest coordinate change.
fn length(run: [[f64; 3]; 2]) -> f64 {
    let [a, b] = run;
    (0..3).map(|i| (b[i] - a[i]).abs()).fold(0.0, f64::max)
}

fn sorted_lengths(runs: impl Iterator<Item = [[f64; 3]; 2]>) -> Vec<f64> {
    let mut l: Vec<f64> = runs.map(length).collect();
    l.sort_by(f64::total_cmp);
    l
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// The edges of `edges` lying on faces of `faces`.
fn on_faces(edges: &Body, faces: &Body, reach: f64) -> Vec<EdgeOnFace> {
    let sides = edges.side_edges(&order(edges), TOL).unwrap();
    faces
        .edges_on_faces(&order(faces), &sides, reach, TOL)
        .unwrap()
}

fn flush(a: &Body, b: &Body, reach: f64) -> Vec<FlushEdges> {
    let (sa, sb) = (
        a.side_edges(&order(a), TOL).unwrap(),
        b.side_edges(&order(b), TOL).unwrap(),
    );
    flush_edges(&sa, &sb, reach, TOL)
}

/// A 60 x 60 x 5 base and an 8 mm plate standing on it, its foot at `z`.
fn t_joint(z: f64) -> (Body, Body) {
    let base = make_box([-30.0, -30.0, -5.0], [60.0, 60.0, 5.0]).unwrap();
    let plate = make_box([-4.0, -20.0, z], [8.0, 40.0, 40.0]).unwrap();
    (base, plate)
}

#[test]
fn a_standing_plate_s_foot_edges_lie_on_the_base_in_four_inside_corners() {
    let (base, plate) = t_joint(0.0);
    let found = on_faces(&plate, &base, REACH);
    assert_eq!(found.len(), 4, "{found:?}");
    for (got, want) in sorted_lengths(found.iter().map(|j| j.run))
        .into_iter()
        .zip([8.0, 8.0, 40.0, 40.0])
    {
        close(got, want);
    }
    assert!(
        found.iter().all(|j| j.face == found[0].face),
        "all on the base's top face"
    );
    found.iter().flat_map(|j| j.gap).for_each(|g| close(g, 0.0));
    assert!(
        on_faces(&base, &plate, REACH).is_empty(),
        "the base's edges lie on no face of the plate"
    );
    assert!(flush(&base, &plate, REACH).is_empty());
}

#[test]
fn a_tube_coped_to_a_saddle_is_read_beside_a_plate_on_the_same_base() {
    // A tube coped by an off-axis ball (its end a saddle curve, as a frame member's) standing on
    // the base beside the plate: its curved edges are read, not refused, and are no contact.
    let (base, plate) = t_joint(0.0);
    let tube = make_cylinder([18.0, 0.0, 0.0], 8.0, 30.0).unwrap();
    let ball = make_sphere([18.0, 9.0, 34.0], 10.0).unwrap();
    let tube = boolean(tube, ball, BooleanOp::Subtract).unwrap().unwrap();
    assert!(
        on_faces(&tube, &base, REACH).is_empty(),
        "a round tube has no straight foot"
    );
    assert_eq!(on_faces(&plate, &base, REACH).len(), 4);
}

#[test]
fn a_gap_and_an_overlap_are_measured_and_the_reach_is_kept() {
    for (z, want) in [(1.0, 1.0), (-0.3, -0.3)] {
        let (base, plate) = t_joint(z);
        let found = on_faces(&plate, &base, REACH);
        assert_eq!(found.len(), 4, "foot at {z}: {found:?}");
        found
            .iter()
            .flat_map(|j| j.gap)
            .for_each(|g| close(g, want));
    }
    let (base, plate) = t_joint(1.0);
    assert!(on_faces(&plate, &base, 0.5).is_empty());
    let (base, plate) = t_joint(10.0);
    assert!(on_faces(&plate, &base, REACH).is_empty());
}

#[test]
fn a_lap_has_an_inside_corner_each_way_and_two_flush_sides() {
    let lower = make_box([0.0, 0.0, 0.0], [60.0, 40.0, 3.0]).unwrap();
    let upper = make_box([40.0, 0.0, 3.0], [60.0, 40.0, 3.0]).unwrap();
    let down = on_faces(&upper, &lower, REACH);
    let up = on_faces(&lower, &upper, REACH);
    assert_eq!((down.len(), up.len()), (1, 1), "{down:?} {up:?}");
    close(length(down[0].run), 40.0);
    close(length(up[0].run), 40.0);
    let sides = flush(&lower, &upper, REACH);
    assert_eq!(sides.len(), 2, "{sides:?}");
    for j in &sides {
        close(length(j.run), 20.0);
    }
    let swapped = flush(&upper, &lower, REACH);
    assert_eq!(swapped.len(), 2);
    for j in &sides {
        assert!(swapped
            .iter()
            .any(|k| k.edges == [j.edges[1], j.edges[0]] && k.flush == [j.flush[1], j.flush[0]]));
    }
}

#[test]
fn a_butt_joint_is_flush_on_both_faces_across_its_gap() {
    let left = make_box([0.0, 0.0, 0.0], [50.0, 40.0, 5.0]).unwrap();
    let right = make_box([52.0, 0.0, 0.0], [48.0, 40.0, 5.0]).unwrap();
    let found = flush(&left, &right, REACH);
    for (got, want) in sorted_lengths(found.iter().map(|j| j.run))
        .into_iter()
        .zip([5.0, 5.0, 40.0, 40.0])
    {
        close(got, want);
    }
    assert_eq!(found.len(), 4, "{found:?}");
    found.iter().flat_map(|j| j.gap).for_each(|g| close(g, 2.0));
    assert!(flush(&left, &right, 1.5).is_empty());
    assert!(on_faces(&left, &right, REACH).is_empty() && on_faces(&right, &left, REACH).is_empty());
}

#[test]
fn a_reach_or_tolerance_that_is_not_usable_is_refused() {
    let (base, plate) = t_joint(0.0);
    assert!(matches!(
        plate.side_edges(&order(&plate), 0.0),
        Err(Error::Argument)
    ));
    let sides = plate.side_edges(&order(&plate), TOL).unwrap();
    assert!(matches!(
        base.edges_on_faces(&order(&base), &sides, f64::NAN, TOL),
        Err(Error::Argument)
    ));
    assert!(flush_edges(&sides, &sides, f64::NAN, TOL).is_empty());
}

#[test]
fn a_face_narrower_than_a_long_edge_s_tenth_is_found_under_it() {
    // A 320 mm plate standing across a 2 mm bar: its two long foot edges lie on the bar's top
    // over x 4..6 only, between where even tests every 10 mm would look.
    let bar = make_box([4.0, -20.0, 0.0], [2.0, 40.0, 1.0]).unwrap();
    let plate = make_box([0.0, -1.0, 1.0], [320.0, 2.0, 40.0]).unwrap();
    let found = on_faces(&plate, &bar, REACH);
    assert_eq!(found.len(), 2, "{found:?}");
    for j in &found {
        close(length(j.run), 2.0);
        close(j.run[0][0].min(j.run[1][0]), 4.0);
        j.gap.iter().for_each(|&g| close(g, 0.0));
    }
}

#[test]
fn a_narrow_hole_under_an_edge_splits_its_run_in_two() {
    // A 0.6 mm slot through the base at x 0.3..0.9, across the plate's foot.
    let base = make_box([-30.0, -30.0, -5.0], [60.0, 60.0, 5.0]).unwrap();
    let plate = make_box([-20.0, -4.0, 0.0], [40.0, 8.0, 40.0]).unwrap();
    let slot = make_box([0.3, -10.0, -6.0], [0.6, 20.0, 7.0]).unwrap();
    let base = boolean(base, slot, BooleanOp::Subtract).unwrap().unwrap();
    let found = on_faces(&plate, &base, REACH);
    let long: Vec<f64> = sorted_lengths(found.iter().map(|j| j.run))
        .into_iter()
        .filter(|&l| l > 9.0)
        .collect();
    assert_eq!(long.len(), 4, "{found:?}");
    for (got, want) in long.into_iter().zip([19.1, 19.1, 20.3, 20.3]) {
        close(got, want);
    }
}

#[test]
fn a_hole_with_spline_edges_under_an_edge_splits_its_run() {
    // A torus about the x axis, radii 10 and 4, cut out of a base whose top is z 2: the plane
    // parallel to the torus's axis cuts it in curves no circle or ellipse is, which the kernel
    // holds as splines (a coped tube's edges are such). The plate's foot edges at x ±1 cross the
    // hole where (√(y² + 4) − 10)² + 1 ≤ 16: |y| from 5.791402 to 13.728062. Crossing the
    // spline edges with the plane reads their tolerance: they are found, cut there.
    let base = make_box([-15.0, -20.0, -10.0], [30.0, 40.0, 12.0]).unwrap();
    let torus = make_torus([0.0, 0.0, 0.0], 10.0, 4.0).unwrap();
    torus
        .transform(&[
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    let base = boolean(base, torus, BooleanOp::Subtract).unwrap().unwrap();
    let plate = make_box([-1.0, -18.0, 2.0], [2.0, 36.0, 30.0]).unwrap();
    let found = on_faces(&plate, &base, REACH);
    let lengths = sorted_lengths(found.iter().map(|j| j.run));
    let (inner, outer) = (5.791_402, 13.728_062);
    let want = [
        2.0,
        2.0,
        18.0 - outer,
        18.0 - outer,
        18.0 - outer,
        18.0 - outer,
        2.0 * inner,
        2.0 * inner,
    ];
    assert_eq!(lengths.len(), want.len(), "{found:?}");
    for (got, want) in lengths.into_iter().zip(want) {
        assert!((got - want).abs() < 1e-3, "{got} against {want}");
    }
}

#[test]
fn a_plate_leaning_on_its_edge_is_found_like_a_square_one() {
    // The plate turned 30 degrees about its foot edge on the x axis: only that edge touches.
    let base = make_box([-30.0, -30.0, -5.0], [60.0, 60.0, 5.0]).unwrap();
    let plate = make_box([-20.0, 0.0, 0.0], [40.0, 8.0, 40.0]).unwrap();
    let (c, s) = (0.866_025_403_784_438_6, 0.5);
    plate
        .transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, c, s, 0.0],
            [0.0, -s, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    let found = on_faces(&plate, &base, 1.0);
    assert_eq!(found.len(), 1, "{found:?}");
    close(length(found[0].run), 40.0);
    found[0].gap.iter().for_each(|&g| close(g, 0.0));
}

#[test]
fn faces_at_two_heights_are_not_flush() {
    // The butt joint's right plate raised 1 mm: only the side faces stay flush, over z 1..5.
    let left = make_box([0.0, 0.0, 0.0], [50.0, 40.0, 5.0]).unwrap();
    let right = make_box([52.0, 0.0, 1.0], [48.0, 40.0, 5.0]).unwrap();
    let found = flush(&left, &right, REACH);
    assert_eq!(found.len(), 2, "{found:?}");
    for j in &found {
        close(length(j.run), 4.0);
    }
}

/// A side edge from `ends[0]` to `ends[1]`, its facing face's normal `facing`, its other face's
/// `flush` (only `flush_edges` reads these).
fn side(id: u32, ends: [[f64; 3]; 2], facing: [f64; 3], flush: [f64; 3]) -> SideEdge {
    let p = |[x, y, z]: [f64; 3]| Point3::new(x, y, z);
    let plane = |normal: [f64; 3]| FacePlane {
        point: p(ends[0]),
        normal: p(normal),
    };
    SideEdge {
        edge: EdgeId::from_index(id),
        ends: ends.map(p),
        faces: [
            (FaceId::from_index(2 * id), plane(facing)),
            (FaceId::from_index(2 * id + 1), plane(flush)),
        ],
        inward: [Vec3::new(0.0, 0.0, 0.0); 2],
    }
}

fn one(s: SideEdge) -> SideEdges {
    SideEdges {
        list: vec![s],
        index: vec![(0, [0, 1])],
    }
}

#[test]
fn a_pair_at_the_edge_of_the_reach_is_kept_in_both_orders_or_in_neither() {
    // CodeRabbit's pair: measured from a, the far ends are 2.000 apart; from b, 1.990.
    let a = one(side(
        1,
        [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    ));
    let b = one(side(
        2,
        [[0.0, 1.0, 0.0], [10.0, 2.0, 0.0]],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
    ));
    for (reach, want) in [(1.995, 0), (2.5, 1)] {
        let (ab, ba) = (
            flush_edges(&a, &b, reach, TOL),
            flush_edges(&b, &a, reach, TOL),
        );
        assert_eq!(
            (ab.len(), ba.len()),
            (want, want),
            "reach {reach}: {ab:?} {ba:?}"
        );
    }
}

#[test]
fn faces_meeting_at_an_angle_on_one_edge_are_not_flush() {
    // Two edges on one line, the faces beside them both through it: flush when both face +z,
    // not when one is turned 10 degrees about the edge.
    let edge = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
    let a = one(side(1, edge, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
    let level = one(side(2, edge, [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]));
    let turned = one(side(
        2,
        edge,
        [0.0, -1.0, 0.0],
        [0.0, 0.173_648_177_666_930_3, 0.984_807_753_012_208],
    ));
    assert_eq!(flush_edges(&a, &level, REACH, TOL).len(), 1);
    assert!(flush_edges(&a, &turned, REACH, TOL).is_empty());
    assert!(flush_edges(&turned, &a, REACH, TOL).is_empty());
}

/// A wall 120 x 10 x 80 standing on a base, and a plate 10 x 40 x 80 standing on the base
/// against the wall's front face, its foot across the wall's front corner at x -5..5.
fn wall_and_plate() -> (Body, Body, Body) {
    let base = make_box([-60.0, -60.0, -10.0], [120.0, 120.0, 10.0]).unwrap();
    let wall = make_box([-60.0, 0.0, 0.0], [120.0, 10.0, 80.0]).unwrap();
    let plate = make_box([-5.0, 10.0, 0.0], [10.0, 40.0, 80.0]).unwrap();
    (base, wall, plate)
}

#[test]
fn a_corner_s_air_points_halfway_between_the_face_and_the_rising_face() {
    let (base, wall, _) = wall_and_plate();
    let found = on_faces(&wall, &base, REACH);
    let front = found
        .iter()
        .find(|j| j.run.iter().all(|p| (p[1] - 10.0).abs() < 1e-6))
        .unwrap();
    let h = std::f64::consts::FRAC_1_SQRT_2;
    for (got, want) in front.air.iter().zip([0.0, h, h]) {
        close(*got, want);
    }
}

#[test]
fn a_third_part_standing_on_a_corner_cuts_its_run_and_one_clear_of_it_does_not() {
    let (base, wall, plate) = wall_and_plate();
    let found = on_faces(&wall, &base, REACH);
    let at_y = |y: f64| {
        *found
            .iter()
            .find(|j| j.run.iter().all(|p| (p[1] - y).abs() < 1e-6))
            .unwrap()
    };
    let front = at_y(10.0);
    let open = plate
        .open_stretches(front.run, front.gap, front.air, TOL)
        .unwrap();
    assert_eq!(open.len(), 2, "{open:?}");
    for (got, want) in sorted_lengths(open.iter().map(|o| o.run))
        .into_iter()
        .zip([55.0, 55.0])
    {
        close(got, want);
    }
    for o in &open {
        close((o.t[1] - o.t[0]) * 120.0, 55.0);
        assert!(o
            .run
            .iter()
            .all(|p| p[0] <= -5.0 + 1e-6 || p[0] >= 5.0 - 1e-6));
    }
    let back = at_y(0.0);
    let open = plate
        .open_stretches(back.run, back.gap, back.air, TOL)
        .unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    close(open[0].t[0], 0.0);
    close(open[0].t[1], 1.0);
}

#[test]
fn a_part_lying_over_a_butt_joint_cuts_it_from_above() {
    let left = make_box([0.0, 0.0, 0.0], [50.0, 40.0, 5.0]).unwrap();
    let right = make_box([52.0, 0.0, 0.0], [48.0, 40.0, 5.0]).unwrap();
    let cover = make_box([40.0, 10.0, 5.0], [20.0, 10.0, 3.0]).unwrap();
    let found = flush(&left, &right, REACH);
    let top = found
        .iter()
        .find(|j| j.run.iter().all(|p| (p[2] - 5.0).abs() < 1e-6) && length(j.run) > 39.0)
        .unwrap();
    for (got, want) in top.air.iter().zip([0.0, 0.0, 1.0]) {
        close(*got, want);
    }
    let open = cover
        .open_stretches(top.run, top.gap, top.air, TOL)
        .unwrap();
    for (got, want) in sorted_lengths(open.iter().map(|o| o.run))
        .into_iter()
        .zip([10.0, 20.0])
    {
        close(got, want);
    }
    assert_eq!(open.len(), 2, "{open:?}");
    assert!(matches!(
        cover.open_stretches(top.run, top.gap, top.air, 0.0),
        Err(Error::Argument)
    ));
}

#[test]
fn a_run_passing_a_body_clear_of_it_is_open_however_close_the_tolerance_asked() {
    // CodeRabbit's case on #24184: a unit sphere, tol 0.01, the run moved 0.1 along +z passes
    // it 0.005 off at x = 0, closer than tol but clear of the sphere: open all along.
    let sphere = make_sphere([0.0, 0.0, 0.0], 1.0).unwrap();
    let run = [[-10.0, 1.005, -0.1], [10.0, 1.005, -0.1]];
    let open = sphere
        .open_stretches(run, [0.0, 0.0], [0.0, 0.0, 1.0], 0.01)
        .unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    close(open[0].t[0], 0.0);
    close(open[0].t[1], 1.0);
}

#[test]
fn an_air_direction_counts_for_its_way_only_whatever_its_size() {
    let (_, _, plate) = wall_and_plate();
    let run = [[-60.0, 10.0, 0.0], [60.0, 10.0, 0.0]];
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let unit = plate
        .open_stretches(run, [0.0, 0.0], [0.0, h, h], TOL)
        .unwrap();
    let huge = plate
        .open_stretches(run, [0.0, 0.0], [0.0, 1e200, 1e200], TOL)
        .unwrap();
    assert_eq!((unit.len(), huge.len()), (2, 2), "{unit:?} {huge:?}");
    for (u, v) in unit.iter().zip(&huge) {
        close(u.t[0], v.t[0]);
        close(u.t[1], v.t[1]);
    }
}

/// The front corner of the wall on the base (`wall_and_plate`): the wall's foot edge at y 10.
fn front_corner() -> EdgeOnFace {
    let (base, wall, _) = wall_and_plate();
    *on_faces(&wall, &base, REACH)
        .iter()
        .find(|j| j.run.iter().all(|p| (p[1] - 10.0).abs() < 1e-6))
        .unwrap()
}

/// The stretches' extents along x, in order.
fn xs(open: &[OpenStretch]) -> Vec<[f64; 2]> {
    let mut v: Vec<[f64; 2]> = open
        .iter()
        .map(|o| {
            let [a, b] = o.run;
            [a[0].min(b[0]), a[0].max(b[0])]
        })
        .collect();
    v.sort_by(|a, b| a[0].total_cmp(&b[0]));
    v
}

#[test]
fn a_blocker_thinner_than_the_tolerance_cuts_the_run_and_one_beside_it_does_not() {
    // CodeRabbit on #24184: a body thinner than tol in the corner must not be passed over as a
    // short piece; the same sliver standing 0.01 off the wall leaves the run whole.
    let front = front_corner();
    let tol = 1e-3;
    let sliver = make_box([0.0, 10.0, 0.0], [1e-4, 10.0, 10.0]).unwrap();
    let open = sliver
        .open_stretches(front.run, front.gap, front.air, tol)
        .unwrap();
    let x = xs(&open);
    assert_eq!(x.len(), 2, "{open:?}");
    close(x[0][0], -60.0);
    close(x[0][1], 0.0);
    close(x[1][0], 1e-4);
    close(x[1][1], 60.0);
    let beside = make_box([0.0, 10.01, 0.0], [1e-4, 10.0, 10.0]).unwrap();
    let open = beside
        .open_stretches(front.run, front.gap, front.air, tol)
        .unwrap();
    let x = xs(&open);
    assert_eq!(x.len(), 1, "{open:?}");
    close(x[0][0], -60.0);
    close(x[0][1], 60.0);
}

#[test]
fn a_thin_blocker_in_the_corner_of_large_parts_cuts_the_run() {
    // CodeRabbit on #24198: parts a million across take a tolerance near 1, and a blocker 1 wide
    // and 3 high standing in their corner sits inside any standoff of 10 tol off the run.
    let base = make_box([-1e6, -1e6, -1e4], [2e6, 2e6, 1e4]).unwrap();
    let wall = make_box([-1e6, 0.0, 0.0], [2e6, 1e4, 1e5]).unwrap();
    let blocker = make_box([-0.5, 1e4, 0.0], [1.0, 3.0, 3.0]).unwrap();
    let front = *on_faces(&wall, &base, REACH)
        .iter()
        .find(|j| j.run.iter().all(|p| (p[1] - 1e4).abs() < 1e-6))
        .unwrap();
    let open = blocker
        .open_stretches(front.run, front.gap, front.air, 1.0)
        .unwrap();
    let x = xs(&open);
    assert_eq!(x.len(), 2, "{open:?}");
    close(x[0][1], -0.5);
    close(x[1][0], 0.5);
}

#[test]
fn a_cut_end_takes_the_run_s_gap_along_it() {
    // The gap is linear along a straight contact: 1 at the run's start, 3 at its end; the plate
    // cuts the 120 long run at x -5 and 5.
    let (_, _, plate) = wall_and_plate();
    let front = front_corner();
    let [a, b] = front.run;
    let gap = if a[0] < b[0] { [1.0, 3.0] } else { [3.0, 1.0] };
    let open = plate
        .open_stretches(front.run, gap, front.air, TOL)
        .unwrap();
    assert_eq!(open.len(), 2, "{open:?}");
    for o in &open {
        for (p, g) in o.run.iter().zip(o.gap) {
            close(g, 1.0 + 2.0 * (p[0] + 60.0) / 120.0);
        }
    }
}

fn contacts_of(a: &Body, b: &Body) -> Vec<Contact> {
    contacts((a, &order(a)), (b, &order(b)), REACH, TOL).unwrap()
}

#[test]
fn a_lap_s_contacts_are_its_corners_each_way_then_its_flush_sides() {
    use ContactKind::{Flush, InsideCorner};
    let lower = make_box([0.0, 0.0, 0.0], [60.0, 40.0, 3.0]).unwrap();
    let upper = make_box([40.0, 0.0, 3.0], [60.0, 40.0, 3.0]).unwrap();
    let found = contacts_of(&lower, &upper);
    let kinds: Vec<ContactKind> = found.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        [InsideCorner, InsideCorner, Flush, Flush],
        "{found:?}"
    );
    // The lower plate's edge under the upper one first, then the upper plate's edge on it.
    let (up, down) = (
        on_faces(&lower, &upper, REACH),
        on_faces(&upper, &lower, REACH),
    );
    assert_eq!(found[0].faces, [(1, up[0].face), (0, up[0].rising)]);
    assert_eq!((found[0].edge, found[0].run), ((0, up[0].edge), up[0].run));
    assert_eq!(found[1].faces, [(0, down[0].face), (1, down[0].rising)]);
    assert_eq!(
        (found[1].edge, found[1].run),
        ((1, down[0].edge), down[0].run)
    );
    for (c, j) in found[2..].iter().zip(flush(&lower, &upper, REACH)) {
        assert_eq!(c.faces, [(0, j.flush[0]), (1, j.flush[1])]);
        assert_eq!((c.edge, c.run, c.gap), ((0, j.edges[0]), j.run, j.gap));
    }
}

#[test]
fn opposite_edges_cover_only_shared_stretches_of_a_corner() {
    let p = |x| Point3::new(x, 0.0, 0.0);
    let run = [p(10.0), p(0.0)];
    let gap = [1.0, 0.0];
    let edges = [
        [p(2.0), p(4.0)],
        [p(5.0), p(3.0)],
        [p(7.0), p(8.0)],
        [p(10.0), p(11.0)],
        [Point3::new(0.0, 0.5, 0.0), Point3::new(10.0, 0.5, 0.0)],
    ];
    let pieces = q::unshared_stretches(run, gap, edges.into_iter(), TOL);
    assert_eq!(pieces.len(), 3);
    for (piece, ends) in pieces.iter().zip([[10.0, 8.0], [7.0, 5.0], [2.0, 0.0]]) {
        for (i, x) in ends.into_iter().enumerate() {
            close(piece.run[i].x, x);
            close(piece.gap[i], x / 10.0);
        }
    }
}

#[test]
fn a_wall_across_a_slot_keeps_the_lip_and_both_feet_in_either_order() {
    // The left wall face and the top of the base meet on the two 37 mm feet. The slot
    // also offers a 26 mm edge half a millimetre away on that same pair of faces.
    let slab = make_box([-35.0, -65.0, -16.0], [70.0, 130.0, 16.0]).unwrap();
    let hole = make_box([-4.5, -13.0, -18.0], [9.0, 26.0, 19.0]).unwrap();
    let base = boolean(slab, hole, BooleanOp::Subtract).unwrap().unwrap();
    let wall = make_box([-4.0, -50.0, 0.0], [8.0, 100.0, 33.0]).unwrap();
    for (a, b, plate) in [(&base, &wall, 0), (&wall, &base, 1)] {
        let mut runs: Vec<_> = contacts_of(a, b)
            .into_iter()
            .filter(|c| c.kind == ContactKind::InsideCorner && c.air[0] < 0.0 && c.air[2] > 0.0)
            .collect();
        runs.sort_by(|a, b| {
            a.run[0][1]
                .min(a.run[1][1])
                .total_cmp(&b.run[0][1].min(b.run[1][1]))
        });
        assert_eq!(runs.len(), 3, "{runs:?}");
        for (c, (lo, hi, gap, owner)) in runs.iter().zip([
            (-50.0, -13.0, 0.0, 1 - plate),
            (-13.0, 13.0, 0.5, plate),
            (13.0, 50.0, 0.0, 1 - plate),
        ]) {
            assert_eq!(c.edge.0, owner);
            let [p, q] = c.run;
            close(p[1].min(q[1]), lo);
            close(p[1].max(q[1]), hi);
            for (end, g) in c.run.iter().zip(c.gap) {
                close(end[0], -4.0 - gap);
                close(g, gap);
            }
        }
    }
}

#[test]
fn plates_edge_to_edge_give_each_corner_once() {
    // A box corner's bottom and a wall on its edge: the inside and the outside corner lie along
    // the one line, each found from an edge of each plate, and each is given once.
    let bottom = make_box([0.0, 0.0, -10.0], [100.0, 100.0, 10.0]).unwrap();
    let wall = make_box([-10.0, 0.0, 0.0], [10.0, 100.0, 100.0]).unwrap();
    let found = contacts_of(&bottom, &wall);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|c| c.kind == ContactKind::InsideCorner));
    let pair = |c: &Contact| {
        let mut f = c.faces;
        f.sort_unstable();
        f
    };
    assert_ne!(pair(&found[0]), pair(&found[1]));
    for c in &found {
        close(length(c.run), 100.0);
    }
}

#[test]
fn each_body_among_several_cuts_what_the_ones_before_left_open() {
    // The wall's front corner, 120 long, cut by the plate at x -5..5 and a block at x 20..30.
    let (_, _, plate) = wall_and_plate();
    let block = make_box([20.0, 10.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    let front = front_corner();
    let others = [&plate, &block];
    let open = open_stretches_among(&others, front.run, front.gap, front.air, TOL).unwrap();
    let x = xs(&open);
    assert_eq!(x.len(), 3, "{open:?}");
    for (got, want) in x.iter().zip([[-60.0, -5.0], [5.0, 20.0], [30.0, 60.0]]) {
        close(got[0], want[0]);
        close(got[1], want[1]);
    }
    // Each stretch's t is along the whole run, not the piece it was cut from.
    let [a, b] = front.run;
    for o in &open {
        for (p, t) in o.run.iter().zip(o.t) {
            for ((&q, s), e) in p.iter().zip(a).zip(b) {
                close(q, s + t * (e - s));
            }
        }
    }
    let whole = open_stretches_among(&[], front.run, front.gap, front.air, TOL).unwrap();
    assert_eq!(whole.len(), 1);
    assert_eq!((whole[0].t, whole[0].run), ([0.0, 1.0], front.run));
}

#[test]
fn open_stretches_among_no_bodies_refuses_what_is_not_finite() {
    let front = front_corner();
    let (run, gap, air) = (front.run, front.gap, front.air);
    let bad_point = [[f64::NAN, run[0][1], run[0][2]], run[1]];
    let far_point = [run[0], [f64::INFINITY, run[1][1], run[1][2]]];
    for (run, tol) in [(run, f64::NAN), (bad_point, TOL), (far_point, TOL)] {
        assert!(matches!(
            open_stretches_among(&[], run, gap, air, tol),
            Err(Error::Argument)
        ));
    }
}

/// A quarter of a ring about the z axis, radii `inner` to `outer`, z 0 to 20, in x, y >= 0: a
/// flange's bend seen from above.
fn quarter_ring(inner: f64, outer: f64) -> Body {
    let ring = boolean(
        make_cylinder([0.0, 0.0, 0.0], outer, 20.0).unwrap(),
        make_cylinder([0.0, 0.0, -1.0], inner, 22.0).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let quarter = make_box([0.0, 0.0, -1.0], [30.0, 30.0, 22.0]).unwrap();
    boolean(ring, quarter, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

#[test]
fn bends_side_by_side_meet_flush_round_their_arcs_top_and_bottom() {
    // Radii 10 to 13 inside 14 to 17: a 1 mm gap between the bends, flush at z 20 and z 0.
    let inside = quarter_ring(10.0, 13.0);
    let outside = quarter_ring(14.0, 17.0);
    for (a, b, radius) in [(&inside, &outside, 13.0), (&outside, &inside, 14.0)] {
        let arcs: Vec<Contact> = contacts_of(a, b)
            .into_iter()
            .filter(|c| c.arc.is_some())
            .collect();
        assert_eq!(arcs.len(), 2, "{arcs:?}");
        let mut heights = Vec::new();
        for c in &arcs {
            assert_eq!(c.kind, ContactKind::Flush);
            let arc = c.arc.unwrap();
            close(arc.radius, radius);
            close(arc.sweep, std::f64::consts::FRAC_PI_2);
            for (got, want) in arc.centre.iter().zip([0.0, 0.0]) {
                close(*got, want);
            }
            close(c.gap[0], 1.0);
            close(c.gap[1], 1.0);
            // Both ends on the circle, at the flush faces' height, the air straight out of them.
            for p in c.run {
                // Squared (ops takes no roots): within 1e-6 of the radius is within 2r·1e-6 here.
                let off = p[0] * p[0] + p[1] * p[1] - radius * radius;
                assert!(
                    off.abs() < 2.0 * radius * 1e-6,
                    "{p:?} off the circle of radius {radius}"
                );
                close(p[2], arc.centre[2]);
            }
            close(c.air[2].abs(), 1.0);
            close(arc.axis[2].abs(), 1.0);
            // The run turns from its start to its end about the axis by the right-hand rule: a
            // quarter turn from +x to +y about +z, or from +y to +x about -z.
            let [p, q] = c.run.map(|p| [p[0] - arc.centre[0], p[1] - arc.centre[1]]);
            let turn = (p[0] * q[1] - p[1] * q[0]) * arc.axis[2];
            assert!(
                (turn - radius * radius).abs() < 1e-4 * radius * radius,
                "{:?} turns {turn} about {:?}",
                c.run,
                arc.axis
            );
            heights.push(arc.centre[2]);
        }
        heights.sort_by(f64::total_cmp);
        close(heights[0], 0.0);
        close(heights[1], 20.0);
    }
}

#[test]
fn bends_farther_apart_than_the_reach_are_not_flush() {
    // 13 to 20: 7 mm across, past the 5 mm reach; 10 inside 23 faces no inside of the other.
    let a = quarter_ring(10.0, 13.0);
    let far = quarter_ring(20.0, 23.0);
    assert!(contacts_of(&a, &far).iter().all(|c| c.arc.is_none()));
}
