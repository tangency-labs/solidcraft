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
    use super::wall_tips::{wall_round, WallRim, Watch};
    let kernel = Kernel::new(&crate::kernel::KernelOptions::default());
    let watch = Watch::new(&kernel);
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
            let Some(round) = wall_round(
                &watch,
                &WallRim {
                    cap: &cap,
                    cap_outward: true,
                    wall: &wall,
                    ends: [[0.0; 3], [32.0, 0.0, 0.0]],
                    // the material on the side of greater y
                    cap_along: true,
                    end_planes: [&left, &right],
                    radius,
                    tolerance: 1e-7,
                },
            ) else {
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
    use super::wall_tips::{wall_round, WallRim, Watch};
    const SPANS: u32 = 9;
    const LEFT: f64 = 170.0;
    let kernel = Kernel::new(&crate::kernel::KernelOptions::default());
    let watch = Watch::new(&kernel);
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
                wall_round(
                    &watch,
                    &WallRim {
                        cap: &cap,
                        cap_outward: true,
                        wall: &wall,
                        ends,
                        cap_along: true,
                        end_planes: [&left, &right],
                        radius,
                        tolerance: 1e-7,
                    },
                )
                .is_none()
            })
            .collect();
        assert_eq!(refused, Vec::<f64>::new(), "phase {phase}");
    }
}

/// A clamped spline's point at `t`, by de Boor.
fn spline_at(knots: &[f64], row: &[[f64; 4]], t: f64) -> [f64; 4] {
    let p = knots.len() - row.len() - 1;
    let k = (p..row.len()).rev().find(|&k| knots[k] <= t).unwrap_or(p);
    let mut d: Vec<[f64; 4]> = row[k - p..=k].to_vec();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let (lo, hi) = (knots[j + k - p], knots[j + 1 + k - r]);
            let a = (t - lo) / (hi - lo);
            d[j] = std::array::from_fn(|i| (1.0 - a) * d[j - 1][i] + a * d[j][i]);
        }
    }
    d[p]
}

/// How far a tip's patch is from the ball that touches both sides of the tip
/// (`docs/generic-blend.md` §3.3): the largest distance over the patch is `h - (r - sqrt(r^2 -
/// w^2))`, `2 w` between the ball's two contacts on the profile and `h` the crest's height over
/// the line through them. The wave of `solidcore-ops/tests/blend.rs`, its crest at x = 22.5
/// symmetric.
#[test]
fn a_tip_s_patch_is_as_far_from_the_ball_as_the_docs_say() {
    use super::wall_tips::{wall_round, WallRim, Watch};
    let kernel = Kernel::new(&crate::kernel::KernelOptions::default());
    let watch = Watch::new(&kernel);
    let knots: Vec<f64> = [0.0; 3]
        .into_iter()
        .chain((0..=24).map(f64::from))
        .chain([24.0; 3])
        .collect();
    let points: Vec<Vec<V3>> = (0..27)
        .map(|i| {
            let x = 60.0 * (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 72.0;
            let y = 8.0 * det::sin(2.0 * std::f64::consts::PI * x / 30.0);
            vec![[x, y, 0.0], [x, y, -10.0]]
        })
        .collect();
    let ends = [points[0][0], points[26][0]];
    let wall = Surface::Spline {
        u_knots: knots,
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points,
    };
    let plane = |origin: V3, u_axis: V3, v_axis: V3| Surface::Plane {
        origin,
        u_axis,
        v_axis,
    };
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let cap = plane([0.0; 3], x, y);
    let (left, right) = (plane([0.0; 3], y, z), plane([60.0, 0.0, 0.0], y, z));
    for radius in [3.0, 5.0, 8.5] {
        let round = wall_round(
            &watch,
            &WallRim {
                cap: &cap,
                cap_outward: true,
                wall: &wall,
                ends,
                cap_along: true,
                end_planes: [&left, &right],
                radius,
                tolerance: 1e-7,
            },
        )
        .unwrap();
        // the crest at x = 22.5 is at t = 9
        let tip = round
            .pieces
            .iter()
            .find(|p| p.tip() && p.domain[1][0] < 9.0 && p.domain[1][1] > 9.0)
            .unwrap();
        let Surface::RationalSpline {
            v_knots,
            homogeneous,
            ..
        } = &tip.net
        else {
            panic!("a rational net")
        };
        // the net's point at (u, t): its three rows' at t, a quadratic across
        let at = |u: f64, t: f64| -> V3 {
            let [a, b, c] = [0, 1, 2].map(|i| spline_at(v_knots, &homogeneous[i], t));
            let h: [f64; 4] = std::array::from_fn(|i| {
                (1.0 - u) * (1.0 - u) * a[i] + 2.0 * u * (1.0 - u) * b[i] + u * u * c[i]
            });
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        };
        let [from, to] = tip.domain[1];
        let top = at(0.0, 9.0);
        let centre = [top[0], top[1], top[2] - radius];
        let mut furthest = 0.0_f64;
        for i in 0..=32 {
            for j in 0..=64 {
                let t = from + (to - from) * f64::from(j) / 64.0;
                let p = at(f64::from(i) / 32.0, t);
                furthest = furthest.max((norm(sub(p, centre)) - radius).abs());
            }
        }
        let (p, q, crest) = (at(1.0, from), at(1.0, to), at(1.0, 9.0));
        let w = 0.5 * norm(sub(q, p));
        let h = 0.5 * (p[1] + q[1]) - crest[1];
        let far = h - (radius - (radius * radius - w * w).sqrt());
        assert!(far > 0.0 && far < h, "r {radius}: {far} of {h}");
        assert!(
            (furthest - far).abs() < 1e-6,
            "r {radius}: {furthest}, not {far}"
        );
    }
}

/// A hole's spline edge that dips under the outer edge between its evenly spaced points crosses
/// it: `y = (t - 1/16)^2 - 1/1024` over `x = t` is above 0 at every eighth and below it between.
/// Lifted clear of the edge it holds.
#[test]
fn a_spline_that_crosses_between_its_samples_is_found() {
    let plane = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    // one and the same dip at every spacing of samples a power of two down to 1/64
    for n in [8.0, 32.0, 64.0] {
        for (lift, holds) in [(0.0, false), (1.0 / (n * n), true)] {
            let (at, deep) = (0.5 / n, 0.0625 / (n * n));
            let points = vec![
                [0.0, at * at - deep + lift, 0.0],
                [0.5, at * at - at - deep + lift, 0.0],
                [1.0, (1.0 - at) * (1.0 - at) - deep + lift, 0.0],
            ];
            let (first, last) = (points[0], points[2]);
            let dip = Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                points,
            };
            let line = |start: V3, end: V3| Curve::Line { start, end };
            let top = [0.5, 3.0, 0.0];
            let square = [
                [-1.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [2.0, 4.0, 0.0],
                [-1.0, 4.0, 0.0],
            ];
            let mut curves: Vec<(Curve, [V3; 2], [u32; 2], usize)> = (0..4)
                .map(|i| {
                    let (a, b) = (square[i], square[(i + 1) % 4]);
                    let v = [i as u32, (i as u32 + 1) % 4];
                    (line(a, b), [a, b], v, 0)
                })
                .collect();
            curves.push((dip, [first, last], [4, 5], 1));
            curves.push((line(last, top), [last, top], [5, 6], 1));
            curves.push((line(top, first), [top, first], [6, 4], 1));
            let edges: Vec<PlaneEdge<'_>> = curves
                .iter()
                .map(|(curve, points, vertices, l)| PlaneEdge {
                    curve,
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: *vertices,
                    points: *points,
                    changed: true,
                    r#loop: *l,
                    follow: matches!(curve, Curve::Spline { .. }).then_some(true),
                })
                .collect();
            let held = plane_loops_hold(&plane, [[-1.0, 2.0], [0.0, 4.0]], &edges, 1e-9);
            assert_eq!(held, Some(holds), "samples 1/{n} apart, lifted {lift}");
        }
    }
}

/// A stop ends the construction, and is told from a round that is not built.
#[test]
fn a_wall_tip_round_stops_when_its_kernel_does() {
    use super::wall_tips::Watch;
    let mut kernel = Kernel::new(&crate::kernel::KernelOptions::default());
    let watch = Watch::new(&kernel);
    assert!(watch.go_on().is_some());
    assert_eq!(watch.finish(None::<u32>).unwrap(), None);
    kernel.set_cancel_token(crate::kernel::CancelToken::after_polls(2));
    let watch = Watch::new(&kernel);
    let polls = (0..10).filter(|_| watch.go_on().is_some()).count();
    assert!(polls < 10);
    assert!(watch.finish(Some(1)).is_err());
}

/// A wall that leans from its cap's normal by more than the tolerance is refused, however far
/// from the origin it stands: the round's definition has it upright.
#[test]
fn a_leaning_wall_far_from_the_origin_has_no_wall_tip_round() {
    use super::wall_tips::{wall_round, WallRim, Watch};
    let kernel = Kernel::new(&crate::kernel::KernelOptions::default());
    let watch = Watch::new(&kernel);
    let far = 1700.0;
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0];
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
    let (left, right) = (end_at(far), end_at(far + 30.0));
    let top = [
        [0.0, 0.0],
        [5.0, 0.0],
        [10.0, 0.0],
        [20.0, 0.0],
        [25.0, 0.0],
        [30.0, 0.0],
    ];
    for (lean, built) in [(0.0, true), (2.0e-8, true), (1.0e-6, false)] {
        let points: Vec<Vec<V3>> = top
            .iter()
            .map(|p| vec![[far + p[0], p[1], 0.0], [far + p[0], p[1] + lean, -20.0]])
            .collect();
        let wall = Surface::Spline {
            u_knots: knots.clone(),
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points,
        };
        let made = wall_round(
            &watch,
            &WallRim {
                cap: &cap,
                cap_outward: true,
                wall: &wall,
                ends: [[far, 0.0, 0.0], [far + 30.0, 0.0, 0.0]],
                cap_along: true,
                end_planes: [&left, &right],
                radius: 3.0,
                tolerance: 1e-7,
            },
        );
        assert_eq!(made.is_some(), built, "leaning {lean}");
    }
}

/// A stop ends a long comparison of curves part way.
#[test]
fn a_comparison_of_two_curves_stops_when_asked() {
    use super::chain::{contacts_apart, EdgeShape};
    let line = |y: f64| Curve::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.0, y, 0.0], [100.0, y, 0.0]],
    };
    let (a, b) = (line(0.0), line(50.0));
    let shape = |curve| {
        [(); 3].map(|()| EdgeShape {
            curve,
            form: None,
            interval: [0.0, 1.0],
            vertices: [0, 0],
        })
    };
    let looks = std::cell::Cell::new(0);
    let look = |most: u32| {
        looks.set(looks.get() + 1);
        looks.get() <= most
    };
    assert!(contacts_apart(
        &shape(&a),
        &shape(&b),
        5.0,
        1e-7,
        &|_| look(u32::MAX)
    ));
    assert!(looks.get() > 4);
    looks.set(0);
    assert!(!contacts_apart(&shape(&a), &shape(&b), 5.0, 1e-7, &|_| {
        look(2)
    }));
    assert_eq!(looks.get(), 3);
}
