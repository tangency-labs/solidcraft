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

/// The unchanged full circle has no rational form. Its box must suffice to certify a
/// distant contact line, while touching even that conservative box must still refuse.
#[test]
fn plane_loops_hold_bounds_a_plain_circle_and_ellipse() {
    let top = plane([0.0, 0.0, 6.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    for radii in [[1.5, 1.5], [2.0, 1.5]] {
        let frame = Frame {
            origin: [10.0, 4.0, 6.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let curve = if radii[0] == radii[1] {
            Curve::Circle {
                frame,
                radius: radii[0],
            }
        } else {
            Curve::Ellipse { frame, radii }
        };
        assert_eq!(loops_with_opening(&top, &curve, 2.0), Some(true));
        // The circle's nearest point is y = 4 - 1.5 = 2.5. A contact at that point,
        // or through the opening (r = 3), has no room in this closed-form construction.
        assert_eq!(loops_with_opening(&top, &curve, 2.5), Some(false));
        assert_eq!(loops_with_opening(&top, &curve, 3.0), Some(false));
        // A changed circle without a followed rational arc is deliberately unsupported.
        let edge = PlaneEdge {
            curve: &curve,
            nurbs: None,
            interval: [0.0, std::f64::consts::TAU],
            vertices: [4, 4],
            points: [[10.0, 2.5, 6.0]; 2],
            changed: true,
            r#loop: 0,
        };
        assert_eq!(
            plane_loops_hold(&top, [[0.0, 40.0], [0.0, 9.0]], &[edge], 0.0),
            None
        );
    }
}

fn loops_with_opening(top: &Surface, opening: &Curve, contact: f64) -> Option<bool> {
    let points = [
        [0.0, contact, 6.0],
        [40.0, contact, 6.0],
        [40.0, 9.0, 6.0],
        [0.0, 9.0, 6.0],
    ];
    let curves: Vec<_> = (0..4)
        .map(|i| Curve::Line {
            start: points[i],
            end: points[(i + 1) % 4],
        })
        .collect();
    let mut edges: Vec<_> = curves
        .iter()
        .enumerate()
        .map(|(i, curve)| PlaneEdge {
            curve,
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [i as u32, ((i + 1) % 4) as u32],
            points: [points[i], points[(i + 1) % 4]],
            changed: i == 0,
            r#loop: 0,
        })
        .collect();
    edges.push(PlaneEdge {
        curve: opening,
        nurbs: None,
        interval: [0.0, std::f64::consts::TAU],
        vertices: [4, 4],
        points: [[0.0; 3]; 2],
        changed: false,
        r#loop: 1,
    });
    plane_loops_hold(top, [[0.0, 40.0], [contact, 9.0]], &edges, 0.0)
}

#[test]
fn plane_loops_hold_checks_full_circle_nesting() {
    let top = plane([0.0, 0.0, 6.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    for (y, expected) in [(4.0, true), (12.0, false)] {
        let circle = Curve::Circle {
            frame: Frame {
                origin: [10.0, y, 6.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 1.5,
        };
        assert_eq!(loops_with_opening(&top, &circle, 2.0), Some(expected));
    }
}

/// A face with no plain circle on it, its outer loop and its opening known in part by boxes,
/// still holds: the bounds of plain circles ask nothing more of it.
#[test]
fn plane_loops_hold_keeps_a_boxed_outline_without_a_plain_circle() {
    let top = plane([0.0, 0.0, 6.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let corners = [
        [0.0, 2.0, 6.0],
        [40.0, 2.0, 6.0],
        [40.0, 9.0, 6.0],
        [0.0, 9.0, 6.0],
    ];
    let side = |i: usize| (corners[i], corners[(i + 1) % 4]);
    let mut curves: Vec<Curve> = (0..4)
        .map(|i| {
            let (start, end) = side(i);
            if i == 1 {
                Curve::Polyline {
                    points: vec![start, [40.0, 5.0, 6.0], end],
                }
            } else {
                Curve::Line { start, end }
            }
        })
        .collect();
    curves.push(Curve::Polyline {
        points: vec![
            [8.0, 3.0, 6.0],
            [12.0, 3.0, 6.0],
            [12.0, 5.0, 6.0],
            [8.0, 5.0, 6.0],
            [8.0, 3.0, 6.0],
        ],
    });
    let edges: Vec<_> = curves
        .iter()
        .enumerate()
        .map(|(i, curve)| {
            let opening = i == 4;
            let (a, b) = if opening {
                ([8.0, 3.0, 6.0], [8.0, 3.0, 6.0])
            } else {
                side(i)
            };
            PlaneEdge {
                curve,
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: if opening {
                    [4, 4]
                } else {
                    [i as u32, ((i + 1) % 4) as u32]
                },
                points: [a, b],
                changed: i == 0,
                r#loop: usize::from(opening),
            }
        })
        .collect();
    assert_eq!(
        plane_loops_hold(&top, [[0.0, 40.0], [2.0, 9.0]], &edges, 0.0),
        Some(true)
    );
}
