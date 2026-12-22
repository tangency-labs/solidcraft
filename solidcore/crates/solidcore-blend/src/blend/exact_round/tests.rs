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

/// The pcurve of each end of a linear variable round's cone, on the cone's net, is that end's
/// arc at the same parameter, all along it: in a wedge of 170 to 45 degrees the round turns
/// about 10 to 135 degrees, one of the kernel's circle spans under 91 and two past it, where the
/// pcurve is two pieces. Whichever end is the larger, and for radii growing slowly or fast.
#[test]
fn a_cone_round_s_end_pcurves_are_its_end_arcs() {
    let piece = |knots: &[f64], t: f64| {
        // the Bezier piece of `t` between the distinct knots, and the parameter in it
        let mut ends = knots.to_vec();
        ends.dedup();
        let i = ends
            .windows(2)
            .position(|w| t <= w[1])
            .unwrap_or(ends.len() - 2);
        (i, (t - ends[i]) / (ends[i + 1] - ends[i]), ends.len() - 1)
    };
    let length = 20.0;
    let mut two_spans = 0;
    for wedge in [45.0_f64, 60.0, 80.0, 89.0, 90.0, 91.0, 120.0, 150.0, 170.0] {
        let w = wedge.to_radians();
        let (sin, cos) = (det::sin(w), det::cos(w));
        // the material lies between the half planes at 0 and at `w` about z
        let near = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let far = plane([0.0; 3], [0.0, 0.0, 1.0], [cos, sin, 0.0]);
        let sides = [
            Side {
                plane: &near,
                outward: true,
                forward: false,
            },
            Side {
                plane: &far,
                outward: true,
                forward: true,
            },
        ];
        let (a, b) = ([0.0; 3], [0.0, 0.0, length]);
        let bottom = plane(a, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        let top = plane(b, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        for radii in [[2.0, 5.0], [5.0, 2.0], [1.0, 8.0], [3.0, 3.1]] {
            let round = Round::linear(a, b, sides, radii).unwrap();
            let ends = [
                round.open_end(a, &bottom, true).unwrap(),
                round.open_end(b, &top, true).unwrap(),
            ];
            let face = round_face(&round, [&ends[0], &ends[1]], [true, true]).unwrap();
            let Surface::RationalSpline {
                u_knots,
                homogeneous: net,
                ..
            } = &face.net
            else {
                panic!("{:?}", face.net)
            };
            for (end, (arc, from)) in ends
                .iter()
                .zip(face.arcs.iter().zip([face.u0_side, 1 - face.u0_side]))
            {
                let (_, form) = round
                    .section(end, end.contacts[from], end.contacts[1 - from])
                    .unwrap();
                let Curve::RationalSpline { homogeneous, .. } = &form else {
                    panic!("{form:?}")
                };
                let Curve2::RationalSpline {
                    knots,
                    homogeneous: flat,
                } = arc
                else {
                    panic!("{arc:?}")
                };
                for i in 0..=64 {
                    let t = f64::from(i) / 64.0;
                    let (k, s, pieces) = piece(knots, t);
                    two_spans += usize::from(pieces == 2);
                    let cubic: Vec<[f64; 4]> = flat[3 * k..3 * k + 4]
                        .iter()
                        .map(|h| [h[0], h[1], 0.0, h[2]])
                        .collect();
                    let [u, v, _] = bezier(&cubic, s).unwrap();
                    let (k, s, _) = piece(u_knots, u);
                    let row = |j: usize| -> V3 {
                        let row: Vec<[f64; 4]> =
                            net[2 * k..2 * k + 3].iter().map(|c| c[j]).collect();
                        bezier(&row, s).unwrap()
                    };
                    let on_cone = add(row(0), scale(sub(row(1), row(0)), v));
                    let on_arc = bezier(homogeneous, t).unwrap();
                    let gap = norm(sub(on_cone, on_arc));
                    // rounding goes with the apex's distance and is under 1e-10 at the farthest
                    // here; the limit is a thousandth of the kernel's tolerance
                    assert!(gap < 1e-9, "{wedge} {radii:?} at {t}: {gap:e}");
                }
            }
        }
    }
    assert!(two_spans > 0, "no round here turns past one span");
}
