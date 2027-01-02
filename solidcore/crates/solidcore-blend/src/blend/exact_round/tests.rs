//! The closed forms of a round between planes, a corner's ball and their curves.
use super::*;

fn plane(origin: V3, u: V3, v: V3) -> Surface {
    Surface::Plane {
        origin,
        u_axis: u,
        v_axis: v,
    }
}

/// The front (y = 0, normal -y) and the top (z = 1, normal +z) of a block meet along x: a
/// convex edge, the round's axis r in from both and its contacts r back along each face.
#[test]
fn a_square_convex_edge_takes_its_axis_r_in_from_both_faces() {
    let front = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let top = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let (a, b) = ([0.0, 0.0, 1.0], [10.0, 0.0, 1.0]);
    // the front's loop runs -x along its top edge, the top's +x along its front edge
    let sides = [
        Side {
            plane: &front,
            outward: true,
            forward: false,
        },
        Side {
            plane: &top,
            outward: true,
            forward: true,
        },
    ];
    let r = Round::new(a, b, sides, 2.0).unwrap();
    assert!(r.convex());
    let end = plane([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    let e = r.open_end(a, &end, true).unwrap();
    assert_eq!(e.centre, [0.0, 2.0, -1.0]);
    assert_eq!(e.contacts, [[0.0, 0.0, -1.0], [0.0, 2.0, 1.0]]);
    // a plane not square to the edge is no open end
    let tilted = plane([0.0; 3], [0.0, 0.0, 1.0], [0.1, 1.0, 0.0]);
    assert!(r.open_end(a, &tilted, true).is_none());
}

/// A quarter arc's rational quadratic has the corner of its tangents as its middle control
/// point and weight cos 45 degrees, and lies on the circle.
#[test]
fn a_quarter_arc_is_its_rational_quadratic() {
    let (_, form) = arc([0.0; 3], 2.0, [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]).unwrap();
    let Curve::RationalSpline { homogeneous, .. } = &form else {
        panic!("{form:?}")
    };
    let w = std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!(homogeneous[1], [2.0 * w, 2.0 * w, 0.0, w]);
    for t in [0.1, 0.5, 0.9] {
        let p = bezier(homogeneous, t).unwrap();
        assert!((norm(p) - 2.0).abs() < 1e-14, "{p:?}");
    }
}

/// The ball at a box's corner touches the three faces at r from each.
#[test]
fn a_box_corner_s_ball_is_r_in_from_each_face() {
    let x0 = plane([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    let y0 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let z0 = plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let c = ball_centre([0.0; 3], [(&x0, true), (&y0, true), (&z0, true)], true, 3.0).unwrap();
    assert_eq!(c, [3.0, 3.0, 3.0]);
    let c = ball_centre(
        [0.0; 3],
        [(&x0, true), (&y0, true), (&z0, true)],
        false,
        3.0,
    )
    .unwrap();
    assert_eq!(c, [-3.0, -3.0, -3.0]);
}

/// Whether the loops `rings` of the plane z = 0 hold: each its corners in walking order and
/// whether the rounds changed it. Every second edge is stored against its loop's direction.
fn rings_hold(rings: &[(&[[f64; 2]], bool)]) -> Option<bool> {
    let mut sides = Vec::new();
    for (li, (ring, changed)) in rings.iter().enumerate() {
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            let forward = i % 2 == 0;
            let (s, t) = if forward { (i, j) } else { (j, i) };
            let points = [s, t].map(|n| [ring[n][0], ring[n][1], 0.0]);
            let vertices = [s, t].map(|n| (100 * li + n) as u32);
            let [start, end] = points;
            let line = Curve::Line { start, end };
            sides.push((line, vertices, points, *changed, forward, li));
        }
    }
    let edges: Vec<PlaneEdge<'_>> = sides
        .iter()
        .map(
            |(curve, vertices, points, changed, forward, li)| PlaneEdge {
                curve,
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: *vertices,
                points: *points,
                changed: *changed,
                forward: *forward,
                r#loop: *li,
            },
        )
        .collect();
    let face = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    plane_loops_hold(&face, [[0.0, 20.0], [0.0, 20.0]], &edges, 1e-6)
}

/// A face whose one edge is a closed polyline, which the check does not follow: it is never said
/// to hold once the rounds changed it, though no other edge comes near it.
#[test]
fn a_changed_closed_polyline_is_not_followed() {
    let ring = [[2.0, 2.0, 0.0], [8.0, 2.0, 0.0], [5.0, 8.0, 0.0]];
    let curve = Curve::Polyline {
        points: [&ring[..], &ring[..1]].concat(),
    };
    let face = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let holds = |changed: bool| {
        let edge = PlaneEdge {
            curve: &curve,
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [0, 0],
            points: [ring[0]; 2],
            changed,
            forward: true,
            r#loop: 0,
        };
        plane_loops_hold(&face, [[0.0, 20.0], [0.0, 20.0]], &[edge], 1e-6)
    };
    assert_eq!(holds(true), None);
    assert_eq!(holds(false), Some(true));
}

/// Pairs are walked, not kept, and two that did not change are never looked at.
#[test]
fn only_near_pairs_with_a_changed_box_are_asked_about() {
    let boxes = [0.0, 0.5, 5.0, 0.8].map(|x| [[x, 0.0], [x + 1.0, 1.0]]);
    let mut seen = Vec::new();
    let held = near_pairs_hold(&boxes, &[false, false, true, true], 0.0, |i, j| {
        seen.push([i.min(j), i.max(j)]);
        Some(true)
    });
    seen.sort_unstable();
    assert_eq!((held, seen), (Some(true), vec![[0, 3], [1, 3]]));
    let mut asked = 0;
    let held = near_pairs_hold(&boxes, &[true; 4], 0.0, |_, _| {
        asked += 1;
        None
    });
    assert_eq!((held, asked), (None, 1));
}

/// The corners of the square from (`a`, `a`) to (`b`, `b`).
fn square(a: f64, b: f64) -> [[f64; 2]; 4] {
    [[a, a], [b, a], [b, b], [a, b]]
}

/// A face with holes holds whichever way its edges are stored, as long as its loops keep
/// apart and nested.
#[test]
fn a_plane_face_with_holes_holds_only_while_its_loops_stay_nested() {
    let outer = square(0.0, 20.0);
    let (left, right) = (square(2.0, 5.0), square(8.0, 12.0));
    let holds = |rings: &[(&[[f64; 2]], bool)]| rings_hold(rings);
    assert_eq!(holds(&[(&outer, false), (&left, true)]), Some(true));
    assert_eq!(
        holds(&[(&outer, true), (&left, true), (&right, false)]),
        Some(true)
    );
    // a hole that grew across the other, across the outer loop, and round the whole of the other
    for grown in [square(2.0, 9.0), square(2.0, 21.0), square(7.0, 13.0)] {
        assert_eq!(
            holds(&[(&outer, false), (&grown, true), (&right, false)]),
            Some(false),
            "{grown:?}"
        );
    }
    // the outer loop drawn in past a hole
    assert_eq!(
        holds(&[(&square(6.0, 20.0), true), (&left, false), (&right, false)]),
        Some(false)
    );
}
