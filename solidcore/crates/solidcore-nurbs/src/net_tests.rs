use super::*;

#[test]
fn trim_support_uses_the_complete_control_polygon_and_the_local_knot_spans() {
    use cad_values::brep::Curve2;
    // Cubics on [0, 8], eleven controls: support i is [k_i, k_{i+4}]. A trim
    // confined to (3, 4) therefore holds exactly indices 3..=6 in that direction.
    let knots = vec![0., 0., 0., 0., 1., 2., 3., 4., 5., 6., 7., 8., 8., 8., 8.];
    let curve = Curve2::Spline {
        knots: vec![0., 0., 0., 1., 1., 1.],
        points: vec![[3.25, 3.25], [3.75, 3.75], [3.25, 3.25]],
    };
    let held = trim_support(
        [3, 3],
        [&knots, &knots],
        [11, 11],
        std::iter::once(&curve),
        0.0,
    )
    .unwrap();
    for j in 0..11 {
        for i in 0..11 {
            assert_eq!(
                held[j * 11 + i],
                (3..=6).contains(&i) && (3..=6).contains(&j)
            );
        }
    }
    // Weights 1, 2, 1 pull the middle to (3.25 + 2*12.5 + 3.25) / 4 over (1 + 4 + 1) / 4 = 5.25,
    // the farthest the curve goes, while its middle control point lies at 6.25: span (5, 6) is
    // reached and (6, 7) is not.
    let bowed = Curve2::RationalSpline {
        knots: vec![0., 0., 0., 1., 1., 1.],
        homogeneous: vec![[3.25, 3.25, 1.], [12.5, 12.5, 2.], [3.25, 3.25, 1.]],
    };
    let held = trim_support(
        [3, 3],
        [&knots, &knots],
        [11, 11],
        std::iter::once(&bowed),
        0.0,
    )
    .unwrap();
    assert!(held[8 * 11 + 8]); // control 8 starts at 5
    assert!(!held[9 * 11 + 9]); // control 9 starts at 6
                                // At a fully repeated knot, the basis on its right can be non-zero exactly
                                // at the upper endpoint of the box even without an open-span overlap.
    let split = vec![0., 0., 0., 0., 1., 1., 1., 1., 2., 2., 2., 2.];
    let end = Curve2::Spline {
        knots: vec![0., 0., 1., 1.],
        points: vec![[0.5, 0.5], [1., 1.]],
    };
    let held = trim_support([3, 3], [&split, &split], [8, 8], std::iter::once(&end), 0.0).unwrap();
    assert!(held[4 * 8 + 4]);
}

#[test]
fn trim_support_keeps_natural_sides_to_their_existing_rows() {
    use cad_values::brep::Curve2;
    let knots = vec![0., 0., 0., 0., 1., 2., 3., 4., 4., 4., 4.];
    for (u, row) in [(0., 0), (4., 6)] {
        let side = Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![[u, 0.], [u, 4.]],
        };
        let held = trim_support(
            [3, 3],
            [&knots, &knots],
            [7, 7],
            std::iter::once(&side),
            0.0,
        )
        .unwrap();
        for j in 0..7 {
            for i in 0..7 {
                assert_eq!(held[j * 7 + i], i == row);
            }
        }
    }
    // A side inside the natural rectangle at u = 1.5 needs four entire rows,
    // not the single row held at u = 0.
    let side = Curve2::Spline {
        knots: vec![0., 0., 1., 1.],
        points: vec![[1.5, 0.], [1.5, 4.]],
    };
    let held = trim_support(
        [3, 3],
        [&knots, &knots],
        [7, 7],
        std::iter::once(&side),
        0.0,
    )
    .unwrap();
    for j in 0..7 {
        for i in 0..7 {
            assert_eq!(held[j * 7 + i], (1..=4).contains(&i));
        }
    }
}

/// A circle of radius 3.9 about (4, 4) in the net above, as four rational quarters. Control point
/// (5, 5) works on [2, 6] x [2, 6], whose corners are 2 sqrt(2) = 2.83 from the middle: inside the
/// circle, so it is free, though the circle's own box covers it. Control point (4, 4) works on
/// [1, 5] x [1, 5], whose corner is 3 sqrt(2) = 4.24 away: the circle runs through it.
#[test]
fn trim_support_leaves_the_middle_of_a_large_hole_free() {
    use cad_values::brep::Curve2;
    let knots = vec![0., 0., 0., 0., 1., 2., 3., 4., 5., 6., 7., 8., 8., 8., 8.];
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let homogeneous = [
        [1., 0.],
        [1., 1.],
        [0., 1.],
        [-1., 1.],
        [-1., 0.],
        [-1., -1.],
        [0., -1.],
        [1., -1.],
        [1., 0.],
    ]
    .iter()
    .enumerate()
    .map(|(i, [x, y])| {
        let w = if i % 2 == 0 { 1.0 } else { half };
        [(4.0 + 3.9 * x) * w, (4.0 + 3.9 * y) * w, w]
    })
    .collect();
    let circle = Curve2::RationalSpline {
        knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        homogeneous,
    };
    let held = trim_support(
        [3, 3],
        [&knots, &knots],
        [11, 11],
        std::iter::once(&circle),
        1e-7,
    )
    .unwrap();
    assert!(!held[5 * 11 + 5]);
    assert!(held[4 * 11 + 4]);
}

/// A side a rounding off the net's own, and one as far off as a trim may drift: `drift` 1e-6 on
/// spans of 1 and degree 3 is a hair of 1e-6 / 12 = 8.3e-8. Both hold their row alone. A side a
/// millionth in, more than the hair, holds the four rows that reach it.
#[test]
fn trim_support_takes_a_side_a_hair_off_its_knot_as_on_it() {
    use cad_values::brep::Curve2;
    let knots = vec![0., 0., 0., 0., 1., 2., 3., 4., 4., 4., 4.];
    for (u, rows) in [(1e-14, 1), (-1e-14, 1), (8e-8, 1), (1e-6, 4)] {
        let side = Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![[u, 0.], [u, 4.]],
        };
        let held = trim_support(
            [3, 3],
            [&knots, &knots],
            [7, 7],
            std::iter::once(&side),
            1e-6,
        )
        .unwrap();
        for j in 0..7 {
            for i in 0..7 {
                assert_eq!(
                    held[j * 7 + i],
                    i < rows,
                    "side at {u}, control point {i}, {j}"
                );
            }
        }
    }
}

/// The same net with its knots at 1e9, where neighbouring numbers are 1.2e-7 apart: a side 1e-6
/// in is 50 times the hair of 2.5e-7 / 12 = 2.1e-8 off the boundary, so it holds the four rows
/// that reach it. The side right on the boundary holds its own row.
#[test]
fn trim_support_does_not_widen_the_hair_for_large_knots() {
    use cad_values::brep::Curve2;
    let knots = [0., 0., 0., 0., 1., 2., 3., 4., 4., 4., 4.].map(|k| 1e9 + k);
    for (u, rows) in [(1e9, 1), (1e9 + 1e-6, 4)] {
        let side = Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![[u, 1e9], [u, 1e9 + 4.]],
        };
        let held = trim_support(
            [3, 3],
            [&knots, &knots],
            [7, 7],
            std::iter::once(&side),
            2.5e-7,
        )
        .unwrap();
        for (at, &held) in held.iter().enumerate() {
            assert_eq!(held, at % 7 < rows, "side at {u}, control point {at}");
        }
    }
}

#[test]
fn trim_support_refuses_hostile_bounds_and_dimensions() {
    use cad_values::brep::Curve2;
    let knots = [0., 0., 1., 1.];
    for w in [0., -1., f64::NAN, f64::INFINITY] {
        let curve = Curve2::RationalSpline {
            knots: knots.to_vec(),
            homogeneous: vec![[1., 1., w]; 2],
        };
        assert!(trim_support(
            [1, 1],
            [&knots, &knots],
            [2, 2],
            std::iter::once(&curve),
            0.0
        )
        .is_err());
    }
    assert!(trim_support(
        [1, 1],
        [&knots, &knots],
        [usize::MAX, 0],
        std::iter::empty(),
        0.0
    )
    .is_err());
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// A polynomial net on clamped knots goes into the record as it is given: every knot and every
/// coordinate the same bits.
#[test]
fn a_clamped_polynomial_net_is_the_record_bit_for_bit() {
    let points: Vec<Vec<[f64; 3]>> = (0..4)
        .map(|i| {
            (0..3)
                .map(|j| {
                    [
                        0.1 * f64::from(i),
                        0.3 * f64::from(j),
                        0.7 / (1.0 + f64::from(i + j)),
                    ]
                })
                .collect()
        })
        .collect();
    let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let v = vec![0.0, 0.0, 0.3, 1.0, 1.0];
    let s = tensor_net([3, 1], [u.clone(), v.clone()], &points, None).unwrap();
    let Surface::Spline {
        u_knots,
        v_knots,
        points: got,
    } = s
    else {
        panic!("a polynomial net is a Spline");
    };
    assert_eq!(bits(&u_knots), bits(&u));
    assert_eq!(bits(&v_knots), bits(&v));
    for (row, want) in got.iter().zip(&points) {
        for (p, q) in row.iter().zip(want) {
            assert_eq!(bits(p), bits(q));
        }
    }
}

/// A rational net's record is `[x·w, y·w, z·w, w]`, each product one IEEE multiplication.
#[test]
fn a_rational_net_is_its_weighted_products() {
    let points = vec![
        vec![[10.0, 0.0, 0.0], [10.0, 0.0, 20.0]],
        vec![[10.0, 10.0, 0.0], [10.0, 10.0, 20.0]],
        vec![[0.0, 10.0, 0.0], [0.0, 10.0, 20.0]],
    ];
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let weights = vec![vec![1.0, 1.0], vec![h, h], vec![1.0, 1.0]];
    let u = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let v = vec![0.0, 0.0, 1.0, 1.0];
    let s = tensor_net([2, 1], [u, v], &points, Some(&weights)).unwrap();
    let Surface::RationalSpline { homogeneous, .. } = s else {
        panic!("a weighted net is a RationalSpline");
    };
    for (i, row) in homogeneous.iter().enumerate() {
        for (j, c) in row.iter().enumerate() {
            let (p, w) = (points[i][j], weights[i][j]);
            let want = [p[0] * w, p[1] * w, p[2] * w, w];
            assert_eq!(bits(c), bits(&want), "({i}, {j})");
        }
    }
}

/// A quadratic on uniform (unclamped) knots is clamped exactly to its domain: inserting each
/// domain end once halves the first and last control legs (each insertion's ratio is 1/2 or 0, so
/// every product is exact), and the interior points stay. Rational: the halving is of the
/// homogeneous points.
#[test]
fn a_uniform_quadratic_is_clamped_to_its_domain_exactly() {
    let p = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 4.0],
        [20.0, 0.0, 4.0],
        [30.0, 0.0, 0.0],
    ];
    let points: Vec<Vec<[f64; 3]>> = p.iter().map(|q| vec![*q, [q[0], 10.0, q[2]]]).collect();
    let weights: Vec<Vec<f64>> = [1.0, 2.0, 4.0, 1.0].iter().map(|w| vec![*w, *w]).collect();
    let u: Vec<f64> = (0..7).map(f64::from).collect();
    let v = vec![0.0, 0.0, 1.0, 1.0];
    let s = tensor_net([2, 1], [u, v.clone()], &points, Some(&weights)).unwrap();
    let Surface::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = s
    else {
        panic!("rational");
    };
    assert_eq!(u_knots, vec![2.0, 2.0, 2.0, 3.0, 4.0, 4.0, 4.0]);
    assert_eq!(v_knots, v);
    let h = |i: usize, j: usize| {
        let (q, w) = (points[i][j], weights[i][j]);
        [q[0] * w, q[1] * w, q[2] * w, w]
    };
    let mid = |a: [f64; 4], b: [f64; 4]| {
        [
            0.5 * (a[0] + b[0]),
            0.5 * (a[1] + b[1]),
            0.5 * (a[2] + b[2]),
            0.5 * (a[3] + b[3]),
        ]
    };
    for j in 0..2 {
        let want = [
            mid(h(0, j), h(1, j)),
            h(1, j),
            h(2, j),
            mid(h(2, j), h(3, j)),
        ];
        let got: Vec<[f64; 4]> = homogeneous.iter().map(|r| r[j]).collect();
        assert_eq!(got, want.to_vec(), "column {j}");
    }
}

/// Every refusal says what STEP import said for it, word for word.
#[test]
fn the_refusals_keep_step_import_s_words() {
    let grid = vec![
        vec![[0.0; 3], [1.0, 0.0, 0.0]],
        vec![[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
    ];
    let k = || vec![0.0, 0.0, 1.0, 1.0];
    let say = |r: Result<Surface, NetFault>| r.unwrap_err().to_string();
    assert_eq!(
        say(tensor_net([0, 1], [vec![0.0, 1.0], k()], &grid, None)),
        "not supported yet: a B-spline of degree 0"
    );
    assert_eq!(
        say(tensor_net([17, 1], [k(), k()], &grid, None)),
        "not supported yet: a B-spline of degree 17"
    );
    let one = vec![vec![[0.0; 3], [1.0, 0.0, 0.0]]];
    assert_eq!(
        say(tensor_net([1, 1], [vec![0.0, 0.0, 1.0], k()], &one, None)),
        "not supported yet: a B-spline with 1 control points"
    );
    assert_eq!(
        say(tensor_net([1, 1], [vec![0.0, 1.0], k()], &grid, None)),
        "B-spline with 2 knots for 2 points of degree 1"
    );
    assert_eq!(
        say(tensor_net(
            [1, 1],
            [vec![0.0, 1.0, 0.5, 1.0], k()],
            &grid,
            None
        )),
        "a B-spline whose knots are not finite and increasing"
    );
    assert_eq!(
        say(tensor_net([1, 1], [vec![0.0; 4], k()], &grid, None)),
        "a B-spline whose parameter domain is empty"
    );
    let mut bad = grid.clone();
    bad[1][1][2] = f64::NAN;
    assert_eq!(
        say(tensor_net([1, 1], [k(), k()], &bad, None)),
        "a B-spline control point that is not a finite number"
    );
    let w = vec![vec![1.0, 1.0], vec![1.0, -1.0]];
    assert_eq!(
        say(tensor_net([1, 1], [k(), k()], &grid, Some(&w))),
        "a B-spline weight that is not a positive number"
    );
    let ragged = vec![vec![[0.0; 3], [1.0, 0.0, 0.0]], vec![[0.0, 1.0, 0.0]]];
    assert_eq!(
        say(tensor_net([1, 1], [k(), k()], &ragged, None)),
        "ragged B-spline surface"
    );
    let short = vec![vec![1.0, 1.0]];
    assert_eq!(
        say(tensor_net([1, 1], [k(), k()], &grid, Some(&short))),
        "B-spline surface weights and points differ in number"
    );
    let huge = vec![
        vec![[f64::MAX, 0.0, 0.0], [1.0, 0.0, 0.0]],
        vec![[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
    ];
    let w2 = vec![vec![2.0, 1.0], vec![1.0, 1.0]];
    assert_eq!(
        say(tensor_net([1, 1], [k(), k()], &huge, Some(&w2))),
        "a B-spline whose weighted control points are not finite numbers"
    );
    assert_eq!(
        curve_net(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            &[[0.0; 3], [1.0, 0.0, 0.0]],
            Some(&[1.0])
        )
        .unwrap_err()
        .to_string(),
        "B-spline weights and points differ in number"
    );
    let cut = ClampFault::TooManyPoints(131_073);
    assert_eq!(
        NetFault::Clamp {
            surface: true,
            why: cut
        }
        .to_string(),
        "an unclamped B-spline surface: not supported yet: a B-spline with 131073 control points"
    );
}

/// An interior knot that splits the surface is refused; clamped ends and an interior knot of
/// full multiplicity `degree` (a crease) pass. (Knots too close to keep apart are the kernel's
/// rule, `knots_fixup_would_move`, tested there and in solidcore-ops' net_sheet tests.)
#[test]
fn an_interior_knot_splitting_the_surface_is_refused() {
    assert_eq!(
        split_knots(&[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], 2),
        Ok(())
    );
    assert_eq!(
        split_knots(&[0.0, 0.0, 0.5, 0.5, 1.0, 1.0], 1),
        Err(SpacingFault::Split {
            value: 0.5,
            multiplicity: 2
        })
    );
    assert!(SpacingFault::Split {
        value: 0.5,
        multiplicity: 2
    }
    .to_string()
    .contains("0.5"));
}

/// solidcraft#32924's exactness claim, the case its proof leaves open. A rational coefficient
/// `h = fl(x·w)` read back divides by the weight (`y = fl(h/w)`, the kernel's Euclidean net) and
/// a net given again multiplies (`fl(y·w)`): that is `h` again whenever `|h|` is not a power of
/// two (the nearest float to `h/w` lands within half a step of `h`, and the steps on both sides
/// of `h` are one size). On a power of two the step below is half the step above, so a product
/// rounded down onto it can come back one step lower: here 128 comes back as the float just
/// below it. That value is no power of two, so a second round trip changes nothing.
#[test]
fn a_rational_coefficient_on_a_power_of_two_can_come_back_one_step_lower_once() {
    let (x, w) = (13.620532604247336_f64, 9.397576711507254_f64);
    let net = |x: f64| {
        vec![
            vec![[x, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        ]
    };
    let weights = vec![vec![w, 1.0], vec![1.0, 1.0]];
    let k = || vec![0.0, 0.0, 1.0, 1.0];
    let first = |x: f64| match tensor_net([1, 1], [k(), k()], &net(x), Some(&weights)) {
        Ok(Surface::RationalSpline { homogeneous, .. }) => homogeneous[0][0][0],
        other => panic!("{other:?}"),
    };
    let h = first(x);
    assert_eq!(h, 128.0, "the product rounds onto a power of two");
    let y = h / w;
    let h2 = first(y);
    assert_eq!(h2.to_bits(), 128.0_f64.to_bits() - 1, "one step below 128");
    let y2 = h2 / w;
    assert_eq!(
        first(y2).to_bits(),
        h2.to_bits(),
        "a fixed point after one round trip"
    );
    // off a power of two the first round trip is exact
    let x3 = 13.0_f64;
    let h3 = first(x3);
    assert_eq!(first(h3 / w).to_bits(), h3.to_bits());
}

/// Knots whose span overflows a float (here ±1e308) would make an insertion factor 0 and
/// clamp to a wrong surface with finite points: the clamp refuses them instead (CodeRabbit on
/// solidcraft#32946), and a span that fits (±1e100) still clamps.
#[test]
fn knots_spanning_past_a_float_are_refused_not_clamped_wrong() {
    let rows = vec![
        vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        vec![[2.0, 0.0, 0.0], [2.0, 1.0, 0.0]],
        vec![[4.0, 0.0, 0.0], [4.0, 1.0, 0.0]],
    ];
    let v = vec![0.0, 0.0, 1.0, 1.0];
    let wide = vec![-1e308, -1e308, 0.0, 1e308, 1e308, 1e308];
    assert!(matches!(
        tensor_net([2, 1], [wide, v.clone()], &rows, None),
        Err(NetFault::Clamp { surface: true, .. })
    ));
    let fits = vec![-1e100, -1e100, 0.0, 1e100, 1e100, 1e100];
    let Ok(Surface::Spline { points, .. }) = tensor_net([2, 1], [fits, v], &rows, None) else {
        panic!("a span a float holds clamps")
    };
    // the start is the midpoint of the first two points: the insertion factor is ½
    assert_eq!(points[0][0], [1.0, 0.0, 0.0]);
}
