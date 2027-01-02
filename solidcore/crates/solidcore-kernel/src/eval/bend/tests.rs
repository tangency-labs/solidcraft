//! Bounds against closed forms and against the partials at many points of the box.

use super::Bend;
use crate::eval::{Curve, Frame, Surface, SurfaceEval};
use crate::math::det;
use crate::math::Vec3;

const FRAME: Frame = Frame {
    origin: [3., -2., 7.],
    x_axis: [0.6, 0.8, 0.],
    y_axis: [-0.8, 0.6, 0.],
};

fn eval(s: &Surface) -> SurfaceEval {
    SurfaceEval::new(s).unwrap()
}

/// Each bound of `got` is the one given, and no more than rounding above it.
fn assert_bounds(got: Option<Bend>, first: [f64; 2], second: [f64; 3]) {
    assert_near(got, first, second, 1e-9);
}

/// Each bound of `got` is the one given or above it, by `off` and as large a part of it at most.
fn assert_near(got: Option<Bend>, first: [f64; 2], second: [f64; 3], off: f64) {
    let got = got.unwrap();
    let pairs = got.first.iter().chain(&got.second);
    for (g, w) in pairs.zip(first.iter().chain(&second)) {
        assert!(
            g >= w && g - w <= off * (1.0 + w),
            "{got:?} is not {first:?} {second:?}"
        );
    }
}

/// The largest partials of `s` at 33 × 33 points of the box, and `got` no less than any.
fn assert_holds(s: &SurfaceEval, [u, v]: [[f64; 2]; 2]) -> (Bend, Bend) {
    let got = s.bend([u, v]).unwrap();
    let mut most = Bend {
        first: [0.0; 2],
        second: [0.0; 3],
    };
    let on = |[a, b]: [f64; 2], i: i32| a + (b - a) * (f64::from(i) / 32.0);
    for (i, j) in (0..=32).flat_map(|i| (0..=32).map(move |j| (i, j))) {
        let (x, y) = (on(u, i), on(v, j));
        let (_, su, sv) = s.derivs(x, y).unwrap();
        let (uu, uv, vv) = s.second(x, y).unwrap();
        most = most.with(Bend {
            first: [su, sv].map(Vec3::length),
            second: [uu, uv, vv].map(Vec3::length),
        });
    }
    let pairs = got.first.iter().chain(&got.second);
    for (g, m) in pairs.zip(most.first.iter().chain(&most.second)) {
        assert!(
            g * (1.0 + 1e-9) + 1e-9 >= *m,
            "{got:?} is below {most:?} on {u:?} {v:?}"
        );
    }
    (got, most)
}

/// `z = h(u)` over the unit square, as the spline with these knots and heights along u.
fn sheet(knots: &[f64], heights: &[f64]) -> SurfaceEval {
    let degree = knots.len() - heights.len() - 1;
    // Where u itself is u: at the mean of the knots inside each control point's.
    #[allow(clippy::cast_precision_loss)]
    let mean = |i: usize| knots[i + 1..=i + degree].iter().sum::<f64>() / degree as f64;
    let points = heights
        .iter()
        .enumerate()
        .map(|(i, z)| vec![[mean(i), 0., *z], [mean(i), 1., *z]])
        .collect();
    eval(&Surface::Spline {
        u_knots: knots.to_vec(),
        v_knots: vec![0., 0., 1., 1.],
        points,
    })
}

/// The partials of the surfaces in angle and height, largest in the box where the formulas say.
#[test]
fn the_analytic_surfaces_have_their_own_partials() {
    let v = [0.5, 1.0];
    let round = [[0.3, 2.0], v];
    let plane = eval(&Surface::Plane {
        origin: [1., 2., 3.],
        u_axis: [3., 4., 0.],
        v_axis: [0., 0., 2.],
    });
    assert_bounds(plane.bend(round), [5., 2.], [0.; 3]);
    let cylinder = eval(&Surface::Cylinder {
        frame: FRAME,
        radius: 2.,
    });
    assert_bounds(cylinder.bend(round), [2., 1.], [2., 0., 0.]);
    // r(v) = 1 + v tan 45°: 2 at v = 1, and its lines rise by one as they go out by one.
    let cone = eval(&Surface::Cone {
        frame: FRAME,
        radius_at_origin: 1.,
        half_angle: std::f64::consts::FRAC_PI_4,
    });
    let got = cone.bend(round).unwrap();
    assert!((got.second[0] - 2.).abs() < 1e-12 && (got.second[1] - 1.).abs() < 1e-12);
    assert_holds(&cone, round);
    let sphere = eval(&Surface::Sphere {
        frame: FRAME,
        radius: 2.,
    });
    assert_holds(&sphere, round);
    // The sine and cosine of a range are bounded from its middle, with a slope of 1: here by
    // 0.0005 at most.
    let narrow = [[0.3, 2.0], [0.5, 0.501]];
    let (cos, sin) = (2. * det::cos(0.5), 2. * det::sin(0.501));
    assert_near(sphere.bend(narrow), [cos, 2.], [cos, sin, 2.], 5e-4);
    // The tube's own angle is v + 0.25.
    let torus = eval(&Surface::Torus {
        frame: FRAME,
        major_radius: 3.,
        minor_radius: 1.,
        tube_start: 0.25,
    });
    assert_holds(&torus, round);
    let (ring, twist) = (3. + det::cos(0.75), det::sin(0.751));
    assert_near(torus.bend(narrow), [ring, 1.], [ring, twist, 1.], 5e-4);
}

/// `z = u²`: `S_uu` is 2 long everywhere and `S_u` √(1 + 4u²), and halfway along a step of a half
/// the surface is a sixteenth below its chord: `(a² + b²) / 2 − ((a + b) / 2)² = (b − a)² / 4`.
#[test]
fn a_parabola_lies_as_far_from_its_chord_as_the_bound() {
    for (knots, heights) in [
        (vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 1.]),
        // The same with a knot at 0.4: its heights are the products of the knots inside.
        (vec![0., 0., 0., 0.4, 1., 1., 1.], vec![0., 0., 0.4, 1.]),
    ] {
        let s = sheet(&knots, &heights);
        let got = s.bend([[0.25, 0.75], [0., 1.]]);
        assert_bounds(got, [(1. + 4. * 0.75 * 0.75_f64).sqrt(), 1.], [2., 0., 0.]);
        let bow = got.unwrap().bow([0.5, 0.]);
        assert!((bow - 0.0625).abs() < 1e-12, "{bow}");
        // A box with no width, and one with none at all, are bounded as those round them.
        let line = s.bend([[0.25, 0.75], [0.3, 0.3]]).unwrap();
        assert!((line.second[0] - 2.).abs() < 1e-6, "{line:?}");
        let point = s.bend([[0.5, 0.5], [0.3, 0.3]]).unwrap();
        assert!((point.second[0] - 2.).abs() < 1e-3, "{point:?}");
    }
}

/// Across a crease the step's chord can be missed by half of what is moved, and no second
/// partial says so; beside it the two flat halves do not bend at all.
#[test]
fn a_crease_is_bounded_by_how_far_the_surface_moves() {
    let s = sheet(&[0., 0., 0.5, 1., 1.], &[0., 1., 0.]);
    let long = 5f64.sqrt();
    let across = s.bend([[0.25, 0.75], [0., 1.]]).unwrap();
    assert!(across.second[0] == f64::INFINITY, "{across:?}");
    assert!(
        across.second[1] < 1e-9 && across.second[2] < 1e-9,
        "{across:?}"
    );
    // From (0.25, 0.5) up to (0.5, 1) and down again: its top is half as high over the chord as the
    // way moved is long at most.
    let bow = across.bow([0.5, 0.]);
    assert!((bow - 0.25 * long).abs() < 1e-9 && bow >= 0.5, "{bow}");
    // Along the crease the surface is straight.
    assert!(across.bow([0., 1.]) < 1e-12);
    let beside = s.bend([[0.25, 0.5], [0., 1.]]).unwrap();
    assert!(beside.bow([0.25, 0.]) < 1e-12, "{beside:?}");
}

/// A net with weights and knots along both, on boxes across its knots and inside them: no partial
/// anywhere is above its bound. On a small box the first partials' bounds are close. The second
/// ones' add up what the quotient rule takes away from each other, with weights from 0.6 to 1.4.
#[test]
fn a_rational_spline_never_bends_more_than_its_bound() {
    // A coordinate or weight off the even net, by its place in it.
    let some = |i: usize, j: usize, k: usize| {
        let x = [0.62, 0.17, 0.93, 0.41, 0.78, 0.05, 0.36][(3 * i + 5 * j + 2 * k) % 7];
        2.0 * x - 1.0
    };
    #[allow(clippy::cast_precision_loss)]
    let homogeneous = (0..6)
        .map(|i| {
            (0..5)
                .map(|j| {
                    let w = 1.0 + 0.4 * some(i, j, 3);
                    let (x, y) = (
                        i as f64 + 0.3 * some(i, j, 0),
                        j as f64 + 0.3 * some(i, j, 1),
                    );
                    [(100. + x) * w, (y - 40.) * w, some(i, j, 2) * w, w]
                })
                .collect()
        })
        .collect();
    let s = eval(&Surface::RationalSpline {
        u_knots: vec![0., 0., 0., 0., 0.3, 0.7, 1., 1., 1., 1.],
        v_knots: vec![0., 0., 0., 0.5, 0.6, 1., 1., 1.],
        homogeneous,
    });
    for u in [[0., 1.], [0.2, 0.4], [0.3, 0.7], [0.31, 0.35], [0.99, 1.]] {
        for v in [[0., 1.], [0.45, 0.65], [0.5, 0.6], [0.7, 0.72]] {
            assert_holds(&s, [u, v]);
        }
    }
    let (got, most) = assert_holds(&s, [[0.4, 0.42], [0.8, 0.82]]);
    let near = |got: &[f64], most: &[f64], by: f64| got.iter().zip(most).all(|(g, m)| *g <= by * m);
    assert!(
        near(&got.first, &most.first, 1.1) && near(&got.second, &most.second, 4.0),
        "{got:?} is far above {most:?}"
    );
}

/// A ring of round section turned from its circle, given with either parameter first and moved to
/// twice its size: twice the torus' own bounds hold on a piece of it.
#[test]
fn a_revolution_bends_as_its_profile_and_its_radius() {
    // A quarter of the circle of radius 1 about (3, 0, 0), from (4, 0, 0) to (3, 0, 1).
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let profile = Curve::RationalSpline {
        knots: vec![0., 0., 0., 1., 1., 1.],
        homogeneous: vec![[4., 0., 0., 1.], [4. * w, 0., w, w], [3., 0., 1., 1.]],
    };
    for forward in [true, false] {
        let s = eval(&Surface::PlacedRevolution {
            profile: Box::new(profile.clone()),
            origin: [0.; 3],
            axis: [0., 0., 1.],
            matrix: [
                [2., 0., 0., 0.],
                [0., 2., 0., 0.],
                [0., 0., 2., 0.],
                [5., 6., 7., 1.],
            ],
            forward,
        });
        let on = |t: [f64; 2], angle: [f64; 2]| if forward { [t, angle] } else { [angle, t] };
        for (t, angle) in [([0., 1.], [0., 6.]), ([0.2, 0.3], [2., 2.5])] {
            assert_holds(&s, on(t, angle));
        }
        // The farthest from the axis is 4 there, at t = 0.
        let got = s.bend(on([0., 0.05], [1., 2.])).unwrap();
        let round = got.second[if forward { 2 } else { 0 }];
        assert!((8.0..8.0 + 1e-9).contains(&round), "{got:?}");
    }
}

/// Round a tube that closes on itself a box may run past the end of the knots: it is read on both
/// sides of the seam, which counts as a crease.
#[test]
fn a_box_past_the_seam_of_a_closed_spline_goes_round_it() {
    let square = [[0., 0.], [2., 0.], [2., 1.], [0., 1.], [0., 0.]];
    let tube = eval(&Surface::Spline {
        u_knots: vec![0., 0., 1., 2., 3., 4., 4.],
        v_knots: vec![0., 0., 1., 1.],
        points: square
            .iter()
            .map(|[x, y]| vec![[*x, *y, 0.], [*x, *y, 3.]])
            .collect(),
    });
    // The side before the seam is 1 long and the one after it 2.
    for u in [[3.5, 4.5], [-0.5, 0.5], [7.5, 8.5]] {
        let got = tube.bend([u, [0., 1.]]).unwrap();
        assert!((got.first[0] - 2.).abs() < 1e-9, "{got:?}");
        assert_eq!(got.second[0], f64::INFINITY);
    }
    let before = tube.bend([[7.25, 7.75], [0., 1.]]).unwrap();
    assert!(
        (before.first[0] - 1.).abs() < 1e-9 && before.second[0] < 1e-9,
        "{before:?}"
    );
}

/// No bound is made up: for a box that is none, a spline that jumps, and weights that are not all
/// above 0.
#[test]
fn what_has_no_bound_has_none() {
    let flat = sheet(&[0., 0., 1., 1.], &[0., 0.]);
    for bad in [[1., 0.], [0., f64::NAN], [f64::NEG_INFINITY, 0.]] {
        assert_eq!(flat.bend([bad, [0., 1.]]), None);
        assert_eq!(flat.bend([[0., 1.], bad]), None);
    }
    let jumps = eval(&Surface::Spline {
        u_knots: vec![0., 0., 0.5, 0.5, 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: [0., 0.4, 0.6, 1.]
            .iter()
            .map(|x| vec![[*x, 0., 0.], [*x, 1., 0.]])
            .collect(),
    });
    assert_eq!(jumps.bend([[0.4, 0.6], [0., 1.]]), None);
    assert!(jumps.bend([[0.1, 0.4], [0., 1.]]).is_some());
    let weights = |w: f64| {
        let row = |x: f64, w: f64| vec![[x * w, 0., 0., w], [x * w, w, 0., w]];
        eval(&Surface::RationalSpline {
            u_knots: vec![0., 0., 0., 1., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            homogeneous: vec![row(0., 1.), row(0.5, w), row(1., 1.)],
        })
    };
    assert!(weights(0.1).bend([[0., 1.], [0., 1.]]).is_some());
    assert_eq!(weights(-0.1).bend([[0., 1.], [0., 1.]]), None);
}
