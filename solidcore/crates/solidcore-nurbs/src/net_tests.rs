use super::*;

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

/// Knots the kernel reads as one are refused, as is an interior knot that splits the surface;
/// clamped ends, an interior knot of full multiplicity `degree` (a crease), and knots exactly
/// `resolution` and more apart pass.
#[test]
fn knots_too_close_or_splitting_the_surface_are_refused() {
    let r = 1e-12;
    assert_eq!(
        knot_spacing(&[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], 2, r),
        Ok(())
    );
    assert_eq!(
        knot_spacing(&[0.0, 0.0, 0.5, 0.5, 1.0, 1.0], 1, r),
        Err(SpacingFault::Split {
            value: 0.5,
            multiplicity: 2
        })
    );
    assert_eq!(
        knot_spacing(&[0.0, 0.0, 0.5, 0.5 + 1e-13, 1.0, 1.0], 1, r),
        Err(SpacingFault::TooClose {
            values: [0.5, 0.5 + 1e-13]
        })
    );
    assert_eq!(
        knot_spacing(&[0.0, 0.0, 0.5, 0.5 + 1e-9, 1.0, 1.0], 1, r),
        Ok(())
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
