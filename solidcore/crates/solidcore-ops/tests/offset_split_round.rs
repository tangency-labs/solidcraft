//! The end of a part moved where a variable round runs into it, the round split at a slight
//! corner of its radius law (tangency-labs/solidcraft#39536).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::blend::fillet_variable;
use solidcore_ops::boolean::{boolean, BooleanOp};
use solidcore_ops::{make_box, offset_faces, pick, Body, CheckLevel};

mod common;

/// What is left of `body` between `x = from` and `x = to`.
fn between(body: Body, from: f64, to: f64) -> Body {
    let keep = make_box([from, -100.0, -100.0], [to - from, 300.0, 300.0]).unwrap();
    boolean(body, keep, BooleanOp::Intersect).unwrap().unwrap()
}

/// Four boxes with a variable round along one top edge, its middle radius a little over the
/// straight line between its ends' (8 faces: one more, each side of the corner a face) or a
/// little under it (9: the corner's ball between them too). Each end of each part is moved in
/// and out. Moved in, the part is what a cut with a box leaves of it. Moved out, it has the
/// part as it was between its old ends: the round's own faces are not touched.
///
/// Before, every one was refused: the round's pieces carry the ball they roll as their
/// definition, and the reach of the move took no such face, though the move extends its net.
/// The reach there also has to be bounded along the arc where the round ends, which took too many
/// pieces for the thin end of the first box moved in by 2 and of the last moved out by 2.
/// Built smoothly across the corner, as 0.71.0 did, the round is a bare net.
#[test]
fn an_end_beside_a_variable_round_split_at_its_law_s_corner_moves() {
    common::all_fixes();
    let cases = [
        ([55.48, 48.71, 22.73], [6.61, 4.19, 1.74], 8),
        ([38.2, 22.15, 25.14], [5.24, 3.49, 1.66], 8),
        ([61.74, 44.31, 11.06], [1.86, 1.19, 0.56], 9),
        ([39.92, 45.11, 21.9], [3.21, 2.057, 0.8], 8),
    ];
    let mut failures = Vec::new();
    for (size, radii, faces) in cases {
        let [length, width, height] = size;
        let rounded = || {
            let b = make_box([0.0; 3], size).unwrap();
            let e = common::edge_at(&b, [length / 2.0, 0.0, height]);
            let v = common::vertex_at(&b, [0.0, 0.0, height]);
            fillet_variable(&b, e, v, 1, &[0.0, 0.0, 0.5, 1.0, 1.0], &radii).unwrap();
            assert_eq!(b.counts().unwrap()[0], faces);
            b
        };
        let before = common::volume(&rounded());
        for (far, d) in [false, true]
            .into_iter()
            .flat_map(|far| [-2.0, -0.5, 0.5, 2.0].map(|d| (far, d)))
        {
            let case = format!("{size:?}, {radii:?}, far end {far}, by {d}");
            let b = rounded();
            let order = b.own_order();
            let x = if far { length } else { 0.0 };
            let end = pick::faces(&b, &[[x, 0.8 * width, 0.4 * height]], 1e-3)
                .unwrap()
                .unwrap()[0];
            if let Err(e) = offset_faces(&b, &order, &[end], d) {
                failures.push(format!("{case}: {e}"));
                continue;
            }
            let report = b.check(CheckLevel::All).unwrap();
            let (made, count) = (common::volume(&b), b.counts().unwrap()[0]);
            let (got, want) = if d < 0.0 {
                let [from, to] = if far { [0.0, length + d] } else { [-d, length] };
                (made, common::volume(&between(rounded(), from, to)))
            } else {
                (common::volume(&between(b, 0.0, length)), before)
            };
            let sound = report.is_valid() && count == faces;
            if !sound || common::rel(got, want) > 1e-8 {
                failures.push(format!(
                    "{case}: {got}, want {want}, {count} faces\n{}",
                    report.text
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The two arcs of the corner ball, indexed by which end of the box the adjoining
/// round reaches. The endpoints alone cannot tell them apart. Compare the entire
/// curves on their own intervals, even if the move renumbers the faces and edges.
fn corner_arcs(
    body: &Body,
    x: f64,
    height: f64,
    radius: f64,
) -> Vec<(
    solidcore::nurbs::b_spline_curve::p2::CurveCanonical,
    solidcore::geom::extent1d::Extent1d,
)> {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::{edge, face::p4::vertices, topology_traverser::face_edges};

    let (_, b) = common::kernel_copy(body);
    let mut arcs = Vec::new();
    for &f in b.face_list() {
        let s = b.face(f).unwrap().surface.as_ref().unwrap();
        let SurfaceKind::BallPatch(ball) = s.kind() else {
            continue;
        };
        let c = ball.centre();
        assert!((c.x - x).abs() < 1e-6 && (c.y - radius).abs() < 1e-6);
        assert!((c.z - (height - radius)).abs() < 1e-6 && (ball.radius() - radius).abs() < 1e-6);
        let edges = face_edges(&b, f).unwrap();
        assert_eq!(edges.len(), 2);
        let ends = |e| {
            let mut ends = edge::vertices(&b, e, None).unwrap();
            assert_eq!(ends.len(), 2);
            ends.sort_unstable();
            ends
        };
        assert_eq!(ends(edges[0]), ends(edges[1]));
        for e in edges {
            let faces = edge::faces(&b, e, None).unwrap();
            assert_eq!(faces.len(), 2);
            let side = faces.into_iter().find(|&g| g != f).unwrap();
            let round = b.face(side).unwrap().surface.as_ref().unwrap();
            assert!(round.procedural_blend().is_some());
            let left = vertices(&b, side, None, false, None)
                .unwrap()
                .iter()
                .any(|&v| b.vertex(v).unwrap().point.x.abs() < 1e-9);
            let curve = edge::curve(&b, e).unwrap().unwrap();
            let form = curve.b_spline_base().unwrap().canonical().unwrap();
            arcs.push((left, form, edge::interval(&b, e).unwrap()));
        }
    }
    arcs.sort_by_key(|a| a.0);
    assert_eq!(arcs.len(), 2);
    assert_ne!(arcs[0].0, arcs[1].0);
    assert_ne!(arcs[0].1, arcs[1].1);
    arcs.into_iter()
        .map(|(_, form, range)| (form, range))
        .collect()
}

/// A constant round at the rear translates with the wall. Its axis is parallel to
/// x and one radius in from both the wall and the top.
fn check_rear_round(body: &Body, width: f64, height: f64, radius: f64) {
    use solidcore::surface::surface::SurfaceKind;

    let (_, b) = common::kernel_copy(body);
    let mut cylinders = 0;
    for &f in b.face_list() {
        let s = b.face(f).unwrap().surface.as_ref().unwrap();
        if let SurfaceKind::Cone(c) = s.kind() {
            if c.is_cylinder() {
                let place = c.rev().position();
                let o = place.origin();
                let axis = solidcore::Transform::of_placement(place).z_axis();
                assert!((c.bot_radius() - radius).abs() < 1e-9);
                assert!((o.y - (width - radius)).abs() < 1e-9);
                assert!((o.z - (height - radius)).abs() < 1e-9);
                assert!(axis.y.abs() < 1e-9 && axis.z.abs() < 1e-9);
                cylinders += 1;
            }
        }
    }
    assert_eq!(cylinders, 1);
}

#[derive(Clone, Copy)]
struct RearMove {
    size: [f64; 3],
    at: f64,
    radii: [f64; 3],
    rear: Option<f64>,
    pick: [f64; 3],
}

const A: RearMove = RearMove {
    size: [27.87, 29.02, 21.36],
    at: 0.5,
    radii: [3.78, 4.641, 5.55],
    rear: None,
    pick: [16.722, 29.02, 8.544],
};

const B: RearMove = RearMove {
    size: [48.62, 36.44, 27.38],
    at: 0.14,
    radii: [6.69, 6.062, 2.21],
    rear: Some(6.69),
    pick: [29.171999999999997, 36.44, 10.952],
};

fn front_round(case: RearMove) -> Body {
    common::all_fixes();
    let [length, _, height] = case.size;
    let b = make_box([0.0; 3], case.size).unwrap();
    let edge = common::edge_at(&b, [length / 2.0, 0.0, height]);
    let start = common::vertex_at(&b, [0.0, 0.0, height]);
    let knots = [0.0, 0.0, case.at, 1.0, 1.0];
    fillet_variable(&b, edge, start, 1, &knots, &case.radii).unwrap();
    b
}

/// Before a pick or a second round can build any missing trims, each piece must
/// follow its own arc at the arc's parameter. Checking only the ends misses both
/// a swapped pair and a straight UV line run at the wrong speed.
#[test]
fn the_front_round_keeps_both_section_trims_before_a_pick() {
    use solidcore::query::api_queries::point_distance;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::{edge, edgeuse::p1::uv_trim_curve, topology_traverser::face_edges};
    use solidcore_nurbs::tspline::atlas_layout::interval_at;
    use solidcore_ops::session::with_body;

    // Observe the live uses. Reading an SMB copy checks trims and can raise tolerances.
    let body = front_round(B);
    let mut before = Vec::new();
    with_body("section trims before pick", &body, |k, b| {
        let zone = b
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                    SurfaceKind::BallPatch(_)
                )
            })
            .unwrap();
        let arcs = face_edges(b, zone)?;
        assert_eq!(arcs.len(), 2);
        for e in arcs {
            let faces = edge::faces(b, e, None)?;
            assert_eq!(faces.len(), 2);
            let piece = faces.into_iter().find(|&f| f != zone).unwrap();
            let round = b.face(piece)?.surface.as_ref().unwrap();
            let eu = edge::edgeuse_of_face(b, e, Some(piece))?.unwrap();
            let (trim, holder) = uv_trim_curve(b, eu)?;
            let trim = trim.unwrap();
            assert_eq!(holder, Some(eu));
            let arc = b.edge(e)?;
            before.push((e, arc.tolerance));
            let range = [arc.interval.min(), arc.interval.max()];
            // At 7/16 the cubic Hermite fit on [3/8, 1/2] misses by about 0.000129 mm.
            // At 7/8 the two arcs themselves are more than 0.00032 mm apart.
            for s in [7.0 / 16.0, 7.0 / 8.0] {
                let t = interval_at(range, s, true);
                let p = arc.curve.as_ref().unwrap().evaluate_point(k, t)?;
                let uv = trim.evaluate_point(k, t)?;
                let q = round.evaluate_point(k, solidcore::Point2::new(uv.x, uv.y))?;
                // The same budget as attaching the trim, which doubles its distance.
                assert!(
                    2.0 * point_distance(p, q)?.value <= arc.tolerance,
                    "{e:?} at {t}: {p:?} vs {q:?}"
                );
            }
        }
        Ok(())
    })
    .unwrap();

    let picked = pick::faces(&body, &[B.pick], 1e-3).unwrap().unwrap();
    assert_eq!(picked.len(), 1);
    with_body("section tolerances after pick", &body, |_, b| {
        for (e, tolerance) in before {
            assert_eq!(b.edge(e)?.tolerance, tolerance, "{e:?}");
        }
        Ok(())
    })
    .unwrap();
}

/// A single round adds one face, three edges and two vertices to the box. A peak
/// splits both rails and adds a crease. At a dip two arcs take the crease's place,
/// with the corner ball between them. The rear round, if present, adds another
/// face, three edges and two vertices.
fn move_rear(case: RearMove, distance: f64, front_counts: [usize; 3]) {
    use solidcore_ops::{blend, Blend, Corners};

    let [length, width, height] = case.size;
    let b = front_round(case);
    assert_eq!(b.counts().unwrap(), front_counts, "front round");
    let [faces, edges, vertices] = front_counts;
    let expected = if let Some(r) = case.rear {
        let rear = common::edge_at(&b, [length / 2.0, width, height]);
        blend(&b, Blend::Round, &[rear], &[r], &[], Corners::Filled).unwrap();
        [faces + 1, edges + 3, vertices + 2]
    } else {
        front_counts
    };
    let check = |rear_y: f64| {
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);
        assert!(b.is_manifold_solid().unwrap());
        assert_eq!(b.counts().unwrap(), expected);
        if let Some(r) = case.rear {
            check_rear_round(&b, rear_y, height, r);
        }
    };
    check(width);
    let arcs = || (faces == 9).then(|| corner_arcs(&b, length * case.at, height, case.radii[1]));
    let before = arcs();
    // The front cut stays put and the back cut translates intact. Only the box
    // changes volume: +119.06064 mm³ in A and -1331.21560 mm³ in B (#40434).
    let want = common::volume(&b) + length * height * distance;
    let rear = pick::faces(&b, &[case.pick], 1e-3).unwrap().unwrap()[0];
    offset_faces(&b, &b.own_order(), &[rear], distance).unwrap();

    check(width + distance);
    assert_eq!(arcs(), before);
    let got = common::volume(&b);
    assert!(common::rel(got, want) <= 1e-8, "volume {got}, want {want}");
    let order = b.own_order();
    let [x, _, z] = case.pick;
    let at = [x, width + distance, z];
    let moved = b.face_at(&order, at, 1e-8).unwrap().unwrap();
    let normal = b.face_plane_normal(&order, moved).unwrap().unwrap();
    assert!((normal.value[1] - 1.0).abs() < 1e-9);
}

#[test]
fn moving_the_back_out_keeps_the_front_round() {
    move_rear(A, 0.2, [9, 19, 12]);
}

#[test]
fn moving_the_rounded_back_in_keeps_the_front_round() {
    move_rear(B, -1.0, [9, 19, 12]);
}

/// This move could succeed with just one arc and no corner face.
#[test]
fn moving_the_back_keeps_even_a_thin_ball_patch() {
    let mut a = A;
    a.radii[1] = 4.64685;
    move_rear(a, 0.2, [9, 19, 12]);
}

#[test]
fn moving_the_back_in_without_the_rear_round() {
    move_rear(RearMove { rear: None, ..B }, -1.0, [9, 19, 12]);
}

#[test]
fn moving_the_rounded_back_out_keeps_the_front_round() {
    move_rear(B, 1.0, [9, 19, 12]);
}

#[test]
fn moving_the_rounded_back_in_beside_a_shallower_dip() {
    let mut b = B;
    b.radii[1] = 6.0621;
    move_rear(b, -1.0, [9, 19, 12]);
}

#[test]
fn moving_the_back_in_keeps_the_front_round() {
    move_rear(A, -0.2, [9, 19, 12]);
}

#[test]
fn moving_the_back_out_beside_a_slightly_wider_ball_patch() {
    let mut a = A;
    a.radii[1] = 4.64680;
    move_rear(a, 0.2, [9, 19, 12]);
}

#[test]
fn moving_the_back_in_opposite_a_straight_law() {
    let mut a = A;
    a.radii[1] = 4.665;
    move_rear(a, -0.2, [7, 15, 10]);
}

#[test]
fn moving_the_back_in_opposite_a_peak() {
    let mut a = A;
    a.radii[1] = 4.69;
    move_rear(a, -0.2, [8, 18, 12]);
}
