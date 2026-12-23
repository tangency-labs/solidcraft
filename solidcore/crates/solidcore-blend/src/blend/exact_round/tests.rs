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

/// A wave's rim rounded wider than its crest bends, either way its wall's parameter runs and
/// at many radii: every face's box is its net's own along the rim, and every edge's interval
/// its curve's, to the last bit (a record holds them so; the offset fit's end knots are sums
/// that may round past them).
#[test]
fn a_wall_tip_round_s_faces_and_edges_keep_their_exact_ranges() {
    use super::wall_tips::{wall_round, WallRim};
    let wave: Vec<V3> = [0.0, 1.3, 9.1, 9.4, -4.2, -9.7, -9.2, 1.1, 0.0]
        .iter()
        .zip(0u32..)
        .map(|(&y, i)| [4.0 * f64::from(i), y, 0.0])
        .collect();
    let knots = vec![
        0.0, 0.0, 0.0, 0.0, 1.459_003, 2.891_662, 4.272_824, 5.579_793, 6.793_757, 7.901_54,
        7.901_54, 7.901_54, 7.901_54,
    ];
    let cap = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let end_at = |x: f64| Surface::Plane {
        origin: [x, 0.0, 0.0],
        u_axis: [0.0, 1.0, 0.0],
        v_axis: [0.0, 0.0, 1.0],
    };
    let (left, right) = (end_at(0.0), end_at(32.0));
    let mut built = 0;
    for backward in [false, true] {
        let mut points = wave.clone();
        let mut knots = knots.clone();
        if backward {
            points.reverse();
            knots = knots.iter().rev().map(|k| 7.901_54 - k).collect();
        }
        let wall = Surface::Spline {
            u_knots: knots,
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: points
                .iter()
                .map(|p| vec![*p, [p[0], p[1], -10.0]])
                .collect(),
        };
        for i in 0..40 {
            let radius = 2.5 + 0.1 * f64::from(i);
            let Some(round) = wall_round(&WallRim {
                cap: &cap,
                cap_outward: true,
                wall: &wall,
                ends: [[0.0; 3], [32.0, 0.0, 0.0]],
                // the material on the side of greater y
                cap_along: true,
                end_planes: [&left, &right],
                radius,
                tolerance: 1e-7,
            }) else {
                continue;
            };
            built += 1;
            assert_eq!(round.reversed, backward);
            for p in &round.pieces {
                let Surface::RationalSpline { v_knots, .. } = &p.net else {
                    panic!("a rational net")
                };
                let along = [v_knots[0], v_knots[v_knots.len() - 1]];
                assert_eq!(along, p.domain[1], "r {radius}");
            }
            for e in &round.edges {
                if let Curve::Spline { knots, .. } = &e.curve {
                    let own = [knots[0], knots[knots.len() - 1]];
                    assert_eq!(own, e.interval, "r {radius}");
                }
            }
        }
    }
    assert!(built >= 60, "{built} of 80 built");
}

/// Every radius a wave's rim has room for is built, also where the wave stands far from the
/// origin: two contacts that meet are held to no less than their rounding there.
#[test]
fn a_wall_tip_round_is_built_at_every_radius_far_from_the_origin() {
    use super::wall_tips::{wall_round, WallRim};
    const SPANS: u32 = 9;
    const LEFT: f64 = 170.0;
    let last = f64::from(SPANS);
    let knots: Vec<f64> = [0.0; 3]
        .into_iter()
        .chain((0..=SPANS).map(f64::from))
        .chain([last; 3])
        .collect();
    let cap = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let end_at = |x: f64| Surface::Plane {
        origin: [x, 0.0, 0.0],
        u_axis: [0.0, 1.0, 0.0],
        v_axis: [0.0, 0.0, 1.0],
    };
    let (left, right) = (end_at(LEFT), end_at(LEFT + 60.0));
    for phase in [0.6, 1.2] {
        let points: Vec<Vec<V3>> = (0..SPANS as usize + 3)
            .map(|i| {
                let x = 60.0 * (knots[i + 1] + knots[i + 2] + knots[i + 3]) / (3.0 * last);
                let y = 6.0 * det::sin(2.0 * std::f64::consts::PI * x / 30.0 + phase);
                vec![[LEFT + x, y, 0.0], [LEFT + x, y, -20.0]]
            })
            .collect();
        let ends = [points[0][0], points[points.len() - 1][0]];
        let wall = Surface::Spline {
            u_knots: knots.clone(),
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points,
        };
        let refused: Vec<f64> = (0..70)
            .map(|i| 3.0 + 0.0997 * f64::from(i))
            .filter(|&radius| {
                wall_round(&WallRim {
                    cap: &cap,
                    cap_outward: true,
                    wall: &wall,
                    ends,
                    cap_along: true,
                    end_planes: [&left, &right],
                    radius,
                    tolerance: 1e-7,
                })
                .is_none()
            })
            .collect();
        assert_eq!(refused, Vec::<f64>::new(), "phase {phase}");
    }
}
