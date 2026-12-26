use super::*;
use cad_geom::det;

const UNIT: [f64; 2] = [0.0, 1.0];

/// A space with `spans` equal spans on `[a, b]`.
fn space(degree: usize, spans: usize, [a, b]: [f64; 2]) -> Space {
    let at = |k: usize| a + (b - a) * k as f64 / spans as f64;
    Space::with_breaks(degree, &(0..=spans).map(at).collect::<Vec<_>>()).unwrap()
}

fn problem<'a>(spaces: [&'a Space; 2], rows: &'a [Row], data: &'a [Datum]) -> Problem<'a> {
    Problem {
        spaces,
        bending: 1.0,
        variation: 0.0,
        inside: None,
        rows,
        data,
        tolerance: 1e-9,
    }
}

/// The derivative of order `[du, dv]` of a fitted patch.
fn eval([u, v]: [&Space; 2], net: &[[f64; 3]], uv: [f64; 2], [du, dv]: [usize; 2]) -> [f64; 3] {
    let (i, along) = u.basis(uv[0], du).unwrap();
    let (j, across) = v.basis(uv[1], dv).unwrap();
    let mut sum = [0.0; 3];
    for (b, y) in across.iter().enumerate() {
        for (a, x) in along.iter().enumerate() {
            let point = net[(j + b) * u.count() + i + a];
            for (sum, p) in sum.iter_mut().zip(point) {
                *sum += x * y * p;
            }
        }
    }
    sum
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn cross([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

fn close(a: f64, b: f64, within: f64) {
    assert!((a - b).abs() <= within, "{a} is not {b} within {within:e}");
}

/// `n + 1` parameters on each side of a domain, with the way across it.
fn rim([u, v]: [&Space; 2], n: usize) -> Vec<([f64; 2], [f64; 2])> {
    let ([a, b], [c, d]) = (u.domain(), v.domain());
    let mix = |lo: f64, hi: f64, k: usize| lo + (hi - lo) * (k as f64 / n as f64);
    (0..=n)
        .flat_map(|k| {
            [
                ([mix(a, b, k), c], [0.0, 1.0]),
                ([mix(a, b, k), d], [0.0, 1.0]),
                ([a, mix(c, d, k)], [1.0, 0.0]),
                ([b, mix(c, d, k)], [1.0, 0.0]),
            ]
        })
        .collect()
}

/// `S_d·way = value`: a derivative given, not only its plane.
fn slope(uv: [f64; 2], [a, b]: [f64; 2], way: [f64; 3], value: f64) -> Row {
    let mut row = Row::tangent(uv, [a, b], way);
    row.value = value;
    row
}

/// `(u, v, u²v)` has `S_uu = 2v`, `S_uv = 2u` and `S_uuv = 2` in z, so `E₂ = ∫ 4v² + 8u² = 4` and
/// `E₃ = 3·4 = 12`, on whatever scale its parameters run.
#[test]
fn the_energies_are_the_integrals_over_the_unit_square() {
    for domains in [[UNIT, UNIT], [[-3.0, 97.0], [2.0, 2.25]]] {
        let [u, v] = domains.map(|domain| space(3, 1, domain));
        let rows: Vec<Row> = (0..16)
            .flat_map(|k| {
                let (x, y) = (f64::from(k % 4) / 3.0, f64::from(k / 4) / 3.0);
                let [[a, b], [c, d]] = domains;
                Row::position([a + (b - a) * x, c + (d - c) * y], [x, y, x * x * y])
            })
            .collect();
        let fit = fit(&problem([&u, &v], &rows, &[])).unwrap();
        assert_eq!((fit.rank, fit.dependent.len()), (48, 0));
        close(fit.bending, 4.0, 1e-11);
        close(fit.variation, 12.0, 1e-10);
    }
}

/// Four corner heights 0, 0, 0, 1: `S = xy`, as `∫ S_xy` is their alternating sum whatever the
/// surface, and `E₂ = 2`.
#[test]
fn four_corners_give_the_bilinear_patch() {
    let s = space(3, 5, UNIT);
    let corners = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    let rows: Vec<Row> = corners
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, x * y]))
        .collect();
    let fit = fit(&problem([&s, &s], &rows, &[])).unwrap();
    close(fit.bending, 2.0, 1e-11);
    for [x, y] in [[0.3, 0.4], [0.91, 0.17]] {
        let at = eval([&s, &s], &fit.net, [x, y], [0, 0]);
        for (at, exact) in at.into_iter().zip([x, y, x * y]) {
            close(at, exact, 1e-12);
        }
    }
}

/// With its values and slopes given all round, the thin plate is the biharmonic function that has
/// them: `x⁴ − 3x²y²`, whose energy is `20 + 32 + 7.2`.
#[test]
fn a_clamped_thin_plate_is_biharmonic() {
    let (u, v) = (space(4, 3, UNIT), space(4, 2, UNIT));
    let up = [0.0, 0.0, 1.0];
    let mut rows = Vec::new();
    for ([x, y], d) in rim([&u, &v], 7) {
        rows.extend(Row::position([x, y], [x, y, x * x * (x * x - 3.0 * y * y)]));
        let [dx, dy] = [4.0 * x * x * x - 6.0 * x * y * y, -6.0 * x * x * y];
        rows.push(slope([x, y], d, up, d[0] * dx + d[1] * dy));
    }
    let fit = fit(&problem([&u, &v], &rows, &[])).unwrap();
    assert!(
        fit.rank < rows.len(),
        "the rim has fewer freedoms than rows"
    );
    close(fit.bending, 59.2, 1e-10);
    let [.., z] = eval([&u, &v], &fit.net, [0.45, 0.55], [0, 0]);
    close(z, 0.45 * 0.45 * (0.45 * 0.45 - 3.0 * 0.55 * 0.55), 1e-12);
}

/// Between two sides held flat to first order, the thin plate rises by `3x² − 2x³` (`E₂ = 12`);
/// held flat to second order, the least variation is `10x³ − 15x⁴ + 6x⁵` (`E₃ = 720`).
#[test]
fn each_energy_has_its_own_step() {
    let (u, v) = (space(5, 4, UNIT), space(3, 2, UNIT));
    let up = [0.0, 0.0, 1.0];
    let hold = |flat: usize| -> Vec<Row> {
        let sides = (0..=5).flat_map(|k| [0.0, 1.0].map(|x| [x, f64::from(k) / 5.0]));
        let rows = sides.flat_map(|[x, y]| {
            let mut rows = Row::position([x, y], [x, y, x]).to_vec();
            rows.push(slope([x, y], [1.0, 0.0], up, 0.0));
            if flat > 1 {
                rows.push(Row::curvature([x, y], [1.0, 0.0], up, 0.0));
            }
            rows
        });
        rows.collect()
    };
    let bent = fit(&problem([&u, &v], &hold(1), &[])).unwrap();
    close(bent.bending, 12.0, 1e-10);
    // (A quadratic along x costs no variation: the middle holds x and y.)
    let mut rows = hold(2);
    for y in [0.0, 0.5, 1.0] {
        let [x, y, _] = Row::position([0.5, y], [0.5, y, 0.0]);
        rows.extend([x, y]);
    }
    let varied = Problem {
        bending: 0.0,
        variation: 1.0,
        ..problem([&u, &v], &rows, &[])
    };
    let varied = fit(&varied).unwrap();
    close(varied.variation, 720.0, 1e-8);
    for x in [0.2, 0.5, 0.7_f64] {
        let [.., z] = eval([&u, &v], &bent.net, [x, 0.3], [0, 0]);
        close(z, x * x * (3.0 - 2.0 * x), 1e-12);
        let [.., z] = eval([&u, &v], &varied.net, [x, 0.3], [0, 0]);
        close(z, x * x * x * (10.0 + x * (6.0 * x - 15.0)), 1e-12);
    }
}

/// The unit sphere at longitude `u` and latitude `v`, with its derivatives along each.
fn sphere([u, v]: [f64; 2]) -> [[f64; 3]; 3] {
    let ([su, cu], [sv, cv]) = ([det::sin(u), det::cos(u)], [det::sin(v), det::cos(v)]);
    [
        [cu * cv, su * cv, sv],
        [-su * cv, cu * cv, 0.0],
        [-cu * sv, -su * sv, cv],
    ]
}

/// A window in a sphere filled from its rim, tangent and curvature continuous: the normal
/// curvature is −1 whatever speed the patch crosses the rim at, so each fit is linear about the
/// one before it.
fn window([u, v]: [&Space; 2], stations: usize) -> Fit {
    let mut net = Vec::new();
    let mut last = None;
    for _ in 0..4 {
        let mut rows = Vec::new();
        for (k, (uv, d)) in rim([u, v], stations).into_iter().enumerate() {
            // The normal of the unit sphere is the point itself.
            let [at, su, sv] = sphere(uv);
            let way = [d[0] as usize, d[1] as usize];
            let speed = if net.is_empty() {
                [su, sv][way[1]]
            } else {
                eval([u, v], &net, uv, way)
            };
            // More stations than the net can follow: every third binds, the rest pull.
            let bind = |row: Row| if (k / 4) % 3 == 0 { row } else { row.soft(1e3) };
            rows.extend(Row::position(uv, at).map(bind));
            rows.push(bind(Row::tangent(uv, d, at)));
            rows.push(bind(Row::bend(uv, d, at, -1.0, speed)));
        }
        let fit = fit(&Problem {
            bending: 1e-6,
            variation: 1e-6,
            ..problem([u, v], &rows, &[])
        })
        .unwrap();
        net.clone_from(&fit.net);
        last = Some(fit);
    }
    last.unwrap()
}

#[test]
fn a_window_in_a_sphere_closes_smoothly_and_better_on_a_finer_net() {
    let mut worst = Vec::new();
    for spans in [2, 4] {
        let (u, v) = (space(5, spans, [-0.5, 0.5]), space(5, spans, [-0.4, 0.4]));
        let fit = window([&u, &v], 3 * spans);
        assert!(fit.largest_hard < 1e-11, "{:e}", fit.largest_hard);
        // Away from the stations: off the sphere, off its tangent plane, off its curvature.
        let mut off = [0.0_f64; 3];
        for (uv, d) in rim([&u, &v], 97) {
            let [n, ..] = sphere(uv);
            let at = |order| eval([&u, &v], &fit.net, uv, order);
            let (s, normal) = (at([0, 0]), cross(at([1, 0]), at([0, 1])));
            let (first, second) = if d == [1.0, 0.0] {
                (at([1, 0]), at([2, 0]))
            } else {
                (at([0, 1]), at([0, 2]))
            };
            let tilt = cross(normal, n);
            let now = [
                (dot(s, s).sqrt() - 1.0).abs(),
                (dot(tilt, tilt) / dot(normal, normal)).sqrt(),
                (dot(second, n) / dot(first, first) + 1.0).abs(),
            ];
            for (off, now) in off.iter_mut().zip(now) {
                *off = off.max(now);
            }
        }
        worst.push(off);
    }
    for (coarse, fine) in worst[0].iter().zip(worst[1]) {
        assert!(fine < 0.2 * coarse, "{coarse:e} only came down to {fine:e}");
    }
    let [position, normal, curvature] = worst[1];
    let small = position < 2e-7 && normal < 5e-6 && curvature < 5e-5;
    assert!(small, "{:?}", worst[1]);
}

/// Asked for a normal curvature without the speed it goes with, a few Newton steps find both.
#[test]
fn bending_to_a_radius_settles_in_a_few_steps() {
    let s = space(4, 3, UNIT);
    let radius = 2.5;
    let mut last = [1.0, 0.0, 0.0];
    let up = [0.0, 0.0, 1.0];
    let mut missed = Vec::new();
    for _ in 0..5 {
        let mut rows = Vec::new();
        for k in 0..=6 {
            let y = f64::from(k) / 6.0;
            rows.extend(Row::position([0.0, y], [0.0, y, 0.0]));
            rows.extend(Row::position([1.0, y], [2.0, y, 1.0]));
            rows.push(Row::tangent([0.0, y], [1.0, 0.0], up));
            rows.push(Row::bend([0.0, y], [1.0, 0.0], up, 1.0 / radius, last));
        }
        let fit = fit(&problem([&s, &s], &rows, &[])).unwrap();
        let at = |order| eval([&s, &s], &fit.net, [0.0, 0.5], order);
        last = at([1, 0]);
        missed.push((dot(at([2, 0]), up) / dot(last, last) * radius - 1.0).abs());
    }
    assert!(missed[0] > 1e-3 && missed[4] < 1e-12, "{missed:?}");
}

/// Rows given twice, and the last of a rim's, follow from the others: they are named, the rank
/// leaves them out, and they hold.
#[test]
fn rows_that_say_nothing_new_are_named() {
    let (u, v) = (space(3, 4, UNIT), space(3, 3, UNIT));
    let on = |[x, y]: [f64; 2]| [x, y, x * x - x * y * y];
    let rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
        .iter()
        .flat_map(|&at| Row::position(at, on(at)))
        .collect();
    let four = fit(&problem([&u, &v], &rows, &[])).unwrap();
    assert_eq!((four.rank, four.dependent), (12, vec![]));

    let mut full = rows.clone();
    for ([x, y], _) in rim([&u, &v], 9) {
        full.extend(Row::position([x, y], on([x, y])));
    }
    full.extend(rows.iter().copied());
    let fit = fit(&problem([&u, &v], &full, &[])).unwrap();
    // The rim's control points: 2·7 + 2·6 − 4, three coordinates each.
    assert_eq!(fit.rank, 66);
    assert_eq!(fit.dependent.len(), full.len() - 66);
    assert!(fit.dependent.windows(2).all(|w| w[0] < w[1]));
    assert!(fit.largest_hard < 1e-12, "{:e}", fit.largest_hard);
}

/// The rank of the rows as a plain matrix: elimination on the largest entry left.
fn dense_rank([u, v]: [&Space; 2], rows: &[Row]) -> usize {
    let points = u.count() * v.count();
    let on = |row: &Row, unknown: usize| -> f64 {
        let mut net = vec![[0.0; 3]; points];
        net[unknown / 3][unknown % 3] = 1.0;
        let orders = [[0, 0], [1, 0], [0, 1], [2, 0], [1, 1], [0, 2]];
        let terms = row.on.iter().zip(orders);
        terms
            .map(|(on, order)| dot(*on, eval([u, v], &net, row.uv, order)))
            .sum()
    };
    let mut left: Vec<Vec<f64>> = rows
        .iter()
        .map(|row| {
            let row: Vec<f64> = (0..3 * points).map(|unknown| on(row, unknown)).collect();
            let length = row.iter().map(|x| x * x).sum::<f64>().sqrt();
            row.iter().map(|x| x / length).collect()
        })
        .collect();
    let mut rank = 0;
    loop {
        let entries = left.iter().enumerate();
        let entries =
            entries.flat_map(|(r, row)| row.iter().enumerate().map(move |(c, x)| (r, c, *x)));
        let (r, c, pivot) = entries.fold((0, 0, 0.0_f64), |most, at| {
            if at.2.abs() > most.2.abs() {
                at
            } else {
                most
            }
        });
        if pivot.abs() < 1e-9 {
            return rank;
        }
        rank += 1;
        let taken = left.swap_remove(r);
        for row in &mut left {
            let share = row[c] / pivot;
            for (x, t) in row.iter_mut().zip(&taken) {
                *x -= share * t;
            }
            row[c] = 0.0;
        }
    }
}

/// Positions and tangent planes at more stations than a net has freedoms, all of them from one
/// surface of that net: many follow from others, some only through rows they do not touch.
#[test]
fn the_rank_is_the_matrix_s_and_the_rows_left_out_hold() {
    let (u, v) = (space(3, 4, UNIT), space(4, 2, [0.0, 3.0]));
    let net: Vec<[f64; 3]> = (0..u.count() * v.count())
        .map(|k| {
            let (i, j) = ((k % u.count()) as f64, (k / u.count()) as f64);
            [i, j, det::sin(1.3 * i) + 0.7 * det::cos(2.1 * j + i)]
        })
        .collect();
    for stations in [3, 7, 13] {
        let mut rows = Vec::new();
        for (uv, d) in rim([&u, &v], stations) {
            let at = |order| eval([&u, &v], &net, uv, order);
            let normal = cross(at([1, 0]), at([0, 1]));
            let length = dot(normal, normal).sqrt();
            rows.push(Row::tangent(uv, d, normal.map(|x| x / length)));
            rows.extend(Row::position(uv, at([0, 0])));
        }
        let fit = fit(&problem([&u, &v], &rows, &[])).unwrap();
        assert_eq!(fit.rank, dense_rank([&u, &v], &rows), "{stations} stations");
        assert_eq!(fit.rank + fit.dependent.len(), rows.len());
        assert!(fit.largest_hard < 1e-9, "{:e}", fit.largest_hard);
    }
}

#[test]
fn rows_that_contradict_each_other_are_refused() {
    let s = space(3, 2, UNIT);
    let mut rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, 0.0]))
        .collect();
    rows.extend(Row::position([1.0, 0.0], [1.0, 0.0, 0.25]));
    match fit(&problem([&s, &s], &rows, &[])) {
        Err(Refusal::Contradiction { row: 14, residual }) => close(residual, 0.25, 1e-12),
        other => panic!("{other:?}"),
    }
    // A tolerance that allows it takes the first of the two.
    let loose = Problem {
        tolerance: 0.3,
        ..problem([&s, &s], &rows, &[])
    };
    let fit = fit(&loose).unwrap();
    assert_eq!(fit.dependent, [12, 13, 14]);
    close(fit.residuals[14], -0.25, 1e-12);
}

/// The soft rows and the data against the energies: no other patch that meets the hard rows has
/// a smaller sum, and a row that weighs more is met more closely.
#[test]
fn the_fit_is_the_least_of_all() {
    let (u, v) = (space(3, 4, UNIT), space(4, 3, [0.0, 2.0]));
    let hard: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 2.0], [1.0, 2.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, 0.0]))
        .collect();
    let data: Vec<Datum> = (0..40)
        .map(|k| {
            let uv = [
                det::sin(f64::from(k)).abs(),
                1.0 + det::cos(1.7 * f64::from(k)),
            ];
            let point = [uv[0], uv[1], det::sin(3.0 * uv[0]) * det::cos(2.0 * uv[1])];
            Datum {
                uv,
                point,
                weight: 0.5,
            }
        })
        .collect();
    let pull = Row::position([0.5, 1.0], [0.4, 1.1, 0.9]);
    let least = |weight: f64, extra: Option<[f64; 2]>| {
        let mut rows = hard.clone();
        rows.extend(pull.map(|row| row.soft(weight)));
        if let Some(uv) = extra {
            rows.extend(Row::position(uv, [0.0, 0.0, 2.0]).map(|row| row.soft(1e-3)));
        }
        let problem = Problem {
            bending: 1e-2,
            variation: 1e-4,
            ..problem([&u, &v], &rows, &data)
        };
        let fit = fit(&problem).unwrap();
        let soft: f64 = fit.residuals[12..15].iter().map(|r| weight * r * r).sum();
        let data = 0.5 * fit.data[0] * fit.data[0] * data.len() as f64;
        (
            1e-2 * fit.bending + 1e-4 * fit.variation + soft + data,
            soft / weight,
        )
    };
    let (sum, _) = least(1.0, None);
    for uv in [[0.2, 0.3], [0.7, 1.5], [0.95, 0.1]] {
        let (other, _) = least(1.0, Some(uv));
        assert!(other > sum + 1e-12, "{other} is not above {sum}");
    }
    let missed: Vec<f64> = [1.0, 1e2, 1e4, 1e8]
        .map(|weight| least(weight, None).1)
        .to_vec();
    assert!(
        missed.windows(2).all(|w| w[1] < w[0]) && missed[3] < 1e-14,
        "{missed:?}"
    );
}

#[test]
fn a_patch_free_to_move_is_refused() {
    let s = space(3, 3, UNIT);
    let at = |uv: [f64; 2]| Row::position(uv, [uv[0], uv[1], 0.0]);
    let line: Vec<Row> = [0.1, 0.5, 0.8].iter().flat_map(|&t| at([t, t])).collect();
    let tilted: Vec<Row> = rim([&s, &s], 4)
        .into_iter()
        .map(|(uv, d)| Row::tangent(uv, d, [0.0, 0.0, 1.0]))
        .collect();
    for rows in [&[][..], &line, &tilted] {
        assert_eq!(
            fit(&problem([&s, &s], rows, &[])),
            Err(Refusal::Undetermined)
        );
    }
    // Three points off a line hold a plate; its variation alone leaves the quadratics.
    let three: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.3, 1.0]]
        .into_iter()
        .flat_map(at)
        .collect();
    let plate = problem([&s, &s], &three, &[]);
    assert!(fit(&plate).unwrap().bending < 1e-20);
    let varied = Problem {
        bending: 0.0,
        variation: 1.0,
        ..plate
    };
    assert_eq!(fit(&varied), Err(Refusal::Undetermined));
}

#[test]
fn cells_outside_do_not_count() {
    let s = space(3, 4, UNIT);
    let mut rows: Vec<Row> = [[0.0, 0.0], [0.5, 0.0], [0.0, 1.0], [0.5, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, 0.0]))
        .collect();
    rows.extend(Row::position([1.0, 0.5], [1.0, 0.5, 1.0]));
    let whole = problem([&s, &s], &rows, &[]);
    let left: Vec<bool> = (0..16).map(|cell| cell % 4 < 2).collect();
    let half = Problem {
        inside: Some(&left),
        ..whole
    };
    let (whole_fit, half_fit) = (fit(&whole).unwrap(), fit(&half).unwrap());
    // The left half can stay flat; only the cells right of it bend, at next to no cost.
    assert!(
        half_fit.bending < 1e-6 * whole_fit.bending,
        "{:e}",
        half_fit.bending
    );
    let short = Problem {
        inside: Some(&left[1..]),
        ..whole
    };
    assert!(matches!(fit(&short), Err(Refusal::Invalid(_))));
}

/// At a double knot of a cubic the second derivative jumps: a row sees the side it asks for.
#[test]
fn a_row_can_look_from_below_a_knot() {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
    let (u, v) = (Space::new(3, knots).unwrap(), space(3, 1, UNIT));
    let up = [0.0, 0.0, 1.0];
    let mut rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, 0.0]))
        .collect();
    for y in [0.0, 0.3, 0.6, 1.0] {
        let above = Row::curvature([0.5, y], [1.0, 0.0], up, 3.0);
        let below = Row {
            below: [true, false],
            value: -2.0,
            ..above
        };
        rows.extend([above, below]);
    }
    let fit = fit(&problem([&u, &v], &rows, &[])).unwrap();
    assert_eq!(fit.dependent, []);
    let bend = |x: f64| eval([&u, &v], &fit.net, [x, 0.45], [2, 0])[2];
    close(bend(0.5), 3.0, 1e-10);
    close(bend(0.5 - 1e-9), -2.0, 1e-6);
}

/// The same surface whichever way round its parameters are, wherever it lies, and to the last
/// bit every time.
#[test]
fn the_patch_does_not_depend_on_how_it_is_written_down() {
    let (u, v) = (space(3, 6, UNIT), space(4, 3, UNIT));
    let shift = [4e4, -7e4, 9e4];
    let rows = |swap: bool, shift: [f64; 3]| -> Vec<Row> {
        let mut rows = Vec::new();
        for ([x, y], [a, b]) in rim([&u, &v], 4) {
            let [px, py, pz] = [x, y, det::sin(4.0 * x) * y];
            let point = [px + shift[0], py + shift[1], pz + shift[2]];
            let (uv, d) = if swap {
                ([y, x], [b, a])
            } else {
                ([x, y], [a, b])
            };
            rows.extend(Row::position(uv, point));
            rows.push(Row::tangent(uv, d, [0.1, 0.2, 1.0]).soft(3.0));
        }
        rows
    };
    let here = rows(false, [0.0; 3]);
    let first = fit(&problem([&u, &v], &here, &[])).unwrap();
    assert_eq!(fit(&problem([&u, &v], &here, &[])).unwrap(), first);

    let there = rows(false, shift);
    let far = fit(&problem([&u, &v], &there, &[])).unwrap();
    for (p, q) in first.net.iter().zip(&far.net) {
        for ((p, q), shift) in p.iter().zip(q).zip(shift) {
            close(p + shift, *q, 1e-9);
        }
    }
    close(far.bending, first.bending, 1e-7);

    let turned = rows(true, [0.0; 3]);
    let turned = fit(&problem([&v, &u], &turned, &[])).unwrap();
    for (k, p) in first.net.iter().enumerate() {
        let (i, j) = (k % u.count(), k / u.count());
        for (p, q) in p.iter().zip(turned.net[i * v.count() + j]) {
            close(*p, q, 1e-12);
        }
    }
}

/// The energies' nodes lie between the knots even where numbers an eighth apart are neighbours.
#[test]
fn a_domain_far_from_nought_gives_the_same_patch() {
    let on = |start: f64| {
        let s = space(3, 2, [start, start + 1.0]);
        let rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0], [0.5, 0.25]]
            .iter()
            .flat_map(|&[x, y]| {
                let z = if x == 0.5 { 1.0 } else { 0.0 };
                Row::position([start + x, start + y], [x, y, z])
            })
            .collect();
        fit(&problem([&s, &s], &rows, &[])).unwrap()
    };
    let (near, far) = (on(0.0), on(1e15));
    close(far.bending / near.bending, 1.0, 1e-12);
    close(far.variation / near.variation, 1.0, 1e-12);
    for (near, far) in near.net.iter().flatten().zip(far.net.iter().flatten()) {
        close(*near, *far, 1e-12);
    }
}

/// A row says the same when all of it is scaled, even to where its squares are nought or no
/// longer numbers.
#[test]
fn a_scaled_row_is_the_same_row() {
    let s = space(3, 3, UNIT);
    let on = |scale: f64| {
        let rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.6, 0.7]]
            .iter()
            .flat_map(|&[x, y]| Row::position([x, y], [x, y, x * x + y]))
            .map(|row| Row {
                on: row.on.map(|on| on.map(|c| c * scale)),
                value: row.value * scale,
                ..row
            })
            .collect();
        fit(&Problem {
            tolerance: 1e-9 * scale,
            ..problem([&s, &s], &rows, &[])
        })
        .unwrap()
    };
    let one = on(1.0);
    assert_eq!(one.rank, 12);
    for scale in [1e-170, 1e-9, 1e170] {
        let other = on(scale);
        assert_eq!(other.rank, 12, "{scale:e}");
        for (one, other) in one.net.iter().flatten().zip(other.net.iter().flatten()) {
            close(*one, *other, 1e-12);
        }
    }
}

/// A net of 43 × 43, where a dense solver stops at 24 × 24, and one past the limit, which is
/// refused from its counts.
#[test]
fn large_nets_are_solved_and_larger_ones_refused() {
    let s = space(3, 40, UNIT);
    let rows: Vec<Row> = rim([&s, &s], 20)
        .into_iter()
        .flat_map(|([x, y], _)| {
            Row::position([x, y], [x, y, det::sin(5.0 * x) * det::cos(4.0 * y)])
        })
        .collect();
    let fit_ = fit(&problem([&s, &s], &rows, &[])).unwrap();
    assert_eq!(fit_.net.len(), 43 * 43);
    assert_eq!(
        fit_.dependent.len(),
        12,
        "the corners, given by both their sides"
    );
    assert!(fit_.largest_hard < 1e-11, "{:e}", fit_.largest_hard);

    let s = space(3, 75, UNIT);
    let refused = fit(&problem([&s, &s], &rows, &[]));
    assert!(matches!(
        refused,
        Err(Refusal::TooLarge {
            given: 18252,
            limit: 18000,
            ..
        })
    ));
    let s = space(7, 68, UNIT);
    let refused = fit(&problem([&s, &s], &rows, &[]));
    assert!(matches!(
        refused,
        Err(Refusal::TooLarge {
            what: "multiplications to factor its band",
            ..
        })
    ));
}

/// The narrower of the two bands is taken, which with other degrees is not always the one along
/// the direction with fewer points: the wider of these two would be past the limit.
#[test]
fn a_net_of_two_degrees_takes_its_narrower_band() {
    let (u, v) = (space(7, 54, UNIT), space(2, 58, UNIT));
    let rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, x * y]))
        .collect();
    let [one, other] = [[&u, &v], [&v, &u]].map(|spaces| {
        let fit = fit(&problem(spaces, &rows, &[])).unwrap();
        close(fit.bending, 2.0, 1e-9);
        eval(spaces, &fit.net, [0.3, 0.3], [0, 0])
    });
    for (one, other) in one.iter().zip(other) {
        close(*one, other, 1e-9);
    }
}

/// Far more stations than the net has freedoms, as many samples of one edge give.
#[test]
fn thousands_of_rows_that_follow_from_others_are_left_out() {
    let s = space(3, 13, UNIT);
    let rows: Vec<Row> = rim([&s, &s], 400)
        .into_iter()
        .flat_map(|([x, y], _)| Row::position([x, y], [x, y, x * x * y]))
        .collect();
    let fit = fit(&problem([&s, &s], &rows, &[])).unwrap();
    // Every point of the rim is held, and no other.
    assert_eq!(fit.rank, 3 * (4 * 16 - 4));
    assert_eq!(fit.dependent.len(), 3 * 4 * 401 - fit.rank);
    assert!(fit.largest_hard < 1e-12, "{:e}", fit.largest_hard);
}

#[test]
fn problems_that_make_no_sense_are_refused() {
    let s = space(3, 3, UNIT);
    let rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, 0.0]))
        .collect();
    let good = problem([&s, &s], &rows, &[]);
    fit(&good).unwrap();
    let invalid = |problem: Problem<'_>| {
        let refused = fit(&problem);
        assert!(matches!(refused, Err(Refusal::Invalid(_))), "{refused:?}");
    };
    for bad in [f64::NAN, f64::INFINITY, -1.0] {
        invalid(Problem {
            bending: bad,
            ..good
        });
        invalid(Problem {
            variation: bad,
            ..good
        });
        invalid(Problem {
            tolerance: bad,
            ..good
        });
    }
    invalid(Problem {
        bending: 0.0,
        ..good
    });
    invalid(Problem {
        tolerance: 0.0,
        ..good
    });
    let first = rows[0];
    for row in [
        Row {
            uv: [f64::NAN, 0.0],
            ..first
        },
        Row {
            uv: [0.0, 1.1],
            ..first
        },
        Row {
            value: f64::INFINITY,
            ..first
        },
        Row {
            on: [[f64::NAN; 3]; 6],
            ..first
        },
        Row {
            on: [[f64::MAX; 3]; 6],
            ..first
        },
        first.soft(0.0),
        first.soft(f64::NAN),
    ] {
        let rows: Vec<Row> = rows.iter().copied().chain([row]).collect();
        invalid(Problem {
            rows: &rows,
            ..good
        });
    }
    let datum = Datum {
        uv: [0.5, 0.5],
        point: [0.0; 3],
        weight: 1.0,
    };
    for datum in [
        Datum {
            uv: [2.0, 0.0],
            ..datum
        },
        Datum {
            point: [f64::NAN; 3],
            ..datum
        },
        Datum {
            weight: -1.0,
            ..datum
        },
    ] {
        invalid(Problem {
            data: &[datum],
            ..good
        });
    }
    // Too low a degree, and knots that leave a crease the energy does not see.
    let (line, high) = (space(1, 3, UNIT), space(8, 1, UNIT));
    let crease = Space::new(3, vec![0., 0., 0., 0., 0.5, 0.5, 0.5, 1., 1., 1., 1.]).unwrap();
    for bad in [&line, &high, &crease] {
        invalid(Problem {
            spaces: [&s, bad],
            ..good
        });
    }
    let smooth = Space::new(3, vec![0., 0., 0., 0., 0.5, 0.5, 1., 1., 1., 1.]).unwrap();
    let double = Problem {
        spaces: [&smooth, &s],
        ..good
    };
    fit(&double).unwrap();
    invalid(Problem {
        bending: 0.0,
        variation: 1.0,
        ..double
    });
}

/// The same patch wherever it stands, though its numbers have lost five digits there.
#[test]
fn a_patch_far_from_the_origin_is_the_same_patch() {
    let (u, v) = (space(3, 4, UNIT), space(3, 3, UNIT));
    let near = |far: [f64; 3]| {
        let at = |[x, y]: [f64; 2]| {
            [
                far[0] + x,
                far[1] + y,
                far[2] + 0.3 * det::sin(5.0 * x + 3.0 * y),
            ]
        };
        let mut rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
            .iter()
            .flat_map(|&uv| Row::position(uv, at(uv)))
            .collect();
        rows.extend(Row::position([0.6, 0.7], at([0.6, 0.7])).map(|row| row.soft(1e6)));
        rows.push(Row::tangent([1.0, 0.0], [1.0, 0.0], [0.0, 0.0, 1.0]).soft(1e4));
        let data: Vec<Datum> = (0..25)
            .map(|k| [f64::from(k % 5) / 4.0, f64::from(k / 5) / 4.0])
            .map(|uv| Datum {
                uv,
                point: at(uv),
                weight: 1e-2,
            })
            .collect();
        let fit = fit(&Problem {
            bending: 1e-6,
            tolerance: 1e-8,
            ..problem([&u, &v], &rows, &data)
        })
        .unwrap();
        let from = |p: &[f64; 3]| [p[0] - far[0], p[1] - far[1], p[2] - far[2]];
        fit.net.iter().map(from).collect::<Vec<_>>()
    };
    let (here, there) = (near([0.0; 3]), near([3e5, -2e5, 7e5]));
    for (here, there) in here.iter().flatten().zip(there.iter().flatten()) {
        close(*here, *there, 1e-7);
    }
}

/// A soft row that asks for a point ten thousand kilometres away and hardly pulls does not cost
/// the hard rows their digits.
#[test]
fn a_light_row_far_away_does_no_harm() {
    let s = space(3, 1, UNIT);
    let mut rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, 0.1 + 0.1 * x + 0.2 * y]))
        .collect();
    rows.push(Row::position([0.5, 0.5], [0.0, 0.0, 1e10])[2].soft(1e-6));
    let fit = fit(&problem([&s, &s], &rows, &[])).unwrap();
    assert!(fit.largest_hard < 1e-13, "{:e}", fit.largest_hard);
    for row in rows.iter().take(9) {
        let there = eval([&s, &s], &fit.net, row.uv, [0, 0]);
        close(dot(there, row.on[0]), row.value, 1e-13);
    }
}

/// Hard rows at as many stations as there are control points leave nothing to choose: the patch is
/// the surface they come from.
#[test]
fn a_net_held_everywhere_is_the_surface_it_is_held_to() {
    let s = space(3, 12, UNIT);
    let greville = |k: usize| s.knots()[k + 1..k + 4].iter().sum::<f64>() / 3.0;
    let mut rows = Vec::new();
    for (x, y) in (0..225).map(|k| (greville(k % 15), greville(k / 15))) {
        rows.extend(Row::position([x, y], [x, y, x * x * y - y * y]));
    }
    let fit = fit(&problem([&s, &s], &rows, &[])).unwrap();
    assert_eq!((fit.rank, fit.dependent.len()), (675, 0));
    // z_xx = 2y, z_xy = 2x, z_yy = −2 and z_xxy = 2.
    close(fit.bending, 8.0, 1e-9);
    close(fit.variation, 12.0, 1e-9);
}

/// Two points that pull one place apart are missed by as much each, a third is met.
#[test]
fn the_data_s_distances_are_measured() {
    let s = space(3, 2, UNIT);
    let rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x, y, 0.0]))
        .collect();
    let datum = |uv: [f64; 2], z: f64| Datum {
        uv,
        point: [uv[0], uv[1], z],
        weight: 3.0,
    };
    let data = [
        datum([0.5, 0.5], 2.0),
        datum([0.5, 0.5], -2.0),
        datum([0.25, 0.75], 0.0),
    ];
    let fit = fit(&problem([&s, &s], &rows, &data)).unwrap();
    close(fit.data[0], (8.0_f64 / 3.0).sqrt(), 1e-12);
    close(fit.data[1], 2.0, 1e-12);
}

/// What double precision cannot do is said, with the row it fails for.
#[test]
fn precision_that_is_not_there_is_refused() {
    let s = space(3, 3, UNIT);
    let far = 1e9;
    let rows: Vec<Row> = [[0.1, 0.0], [0.9, 0.2], [0.3, 0.7]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], [x + far, y - far, x * y]))
        .collect();
    let close_by = fit(&Problem {
        tolerance: 1e-5,
        ..problem([&s, &s], &rows, &[])
    });
    assert!(close_by.is_ok(), "{close_by:?}");
    let refused = fit(&Problem {
        tolerance: 1e-12,
        ..problem([&s, &s], &rows, &[])
    });
    assert!(
        matches!(refused, Err(Refusal::Missed { row, .. }) if row % 3 != 2),
        "{refused:?}"
    );

    let soft: Vec<Row> = rows.iter().map(|row| row.soft(1e14)).collect();
    let refused = fit(&Problem {
        bending: 1e-14,
        ..problem([&s, &s], &soft, &[])
    });
    assert!(matches!(refused, Err(Refusal::Unsolved)), "{refused:?}");
}

/// Soft rows that outweigh the energies by fourteen powers of ten give the hard rows' patch.
#[test]
fn heavy_soft_rows_are_as_good_as_hard_ones() {
    let s = space(4, 4, UNIT);
    let rows: Vec<Row> = rim([&s, &s], 3)
        .into_iter()
        .flat_map(|([x, y], _)| Row::position([x, y], [x, y, det::cos(4.0 * x) * y]))
        .collect();
    let soft: Vec<Row> = rows.iter().map(|row| row.soft(1e8)).collect();
    let [hard, soft] = [rows, soft].map(|rows| {
        fit(&Problem {
            bending: 1e-6,
            ..problem([&s, &s], &rows, &[])
        })
        .unwrap()
    });
    for (hard, soft) in hard.net.iter().flatten().zip(soft.net.iter().flatten()) {
        close(*hard, *soft, 1e-9);
    }
    close(hard.bending / soft.bending, 1.0, 1e-9);
}

/// Three hundred stations in a fiftieth of the patch, all on one surface of the space: what they
/// say of its higher derivatives is a millionth of the rest, and holds.
#[test]
fn stations_crowded_together_hold() {
    let s = space(3, 12, UNIT);
    let on = |x: f64, y: f64| [x, y, x * x * y - y * y];
    let mut rows: Vec<Row> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
        .iter()
        .flat_map(|&[x, y]| Row::position([x, y], on(x, y)))
        .collect();
    for k in 0..300 {
        let (x, y) = (
            0.5 + 0.01 * det::sin(f64::from(k)),
            0.5 + 0.01 * det::cos(1.7 * f64::from(k)),
        );
        rows.extend(Row::position([x, y], on(x, y)));
    }
    let fit = fit(&problem([&s, &s], &rows, &[])).unwrap();
    assert_eq!(fit.rank + fit.dependent.len(), rows.len());
    // Four cells meet there; the patches of all four are held to one cubic.
    assert!(fit.rank > 12 + 3 * 16, "{}", fit.rank);
    assert!(fit.largest_hard < 1e-9, "{:e}", fit.largest_hard);
    let at = |order| eval([&s, &s], &fit.net, [0.5, 0.5], order);
    for (order, expected) in [
        ([1, 0], [1.0, 0.0, 0.5]),
        ([0, 1], [0.0, 1.0, -0.75]),
        ([2, 0], [0.0, 0.0, 1.0]),
        ([1, 1], [0.0, 0.0, 1.0]),
        ([0, 2], [0.0, 0.0, -2.0]),
    ] {
        for (found, expected) in at(order).iter().zip(expected) {
            close(*found, expected, 1e-4);
        }
    }
}

/// Numbers that overflow on the way are refused, not returned: in the solve, in the energies, in
/// the distances of the data.
#[test]
fn an_overflow_is_no_fit() {
    let s = space(3, 3, UNIT);
    let corners = |size: f64| -> Vec<Row> {
        [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
            .iter()
            .flat_map(|&[x, y]| Row::position([x, y], [x * size, y * size, x * y * size]))
            .collect()
    };
    let within = |rows: &[Row], data: &[Datum], tolerance: f64| {
        fit(&Problem {
            tolerance,
            ..problem([&s, &s], rows, data)
        })
    };
    // Its energy is twice the square of the size.
    let fitted = within(&corners(1e140), &[], 1e130).unwrap();
    close(fitted.bending / 1e280, 2.0, 1e-9);
    for size in [1e160, 1e200, 1e300] {
        let refused = within(&corners(size), &[], 0.1 * size);
        assert!(refused.is_err(), "{size:e}: {refused:?}");
        let data: Vec<Datum> = (0..16)
            .map(|k| Datum {
                uv: [f64::from(k % 4) / 3.0, f64::from(k / 4) / 3.0],
                point: [0.0, 0.0, if k % 2 == 0 { size } else { -size }],
                weight: 1.0,
            })
            .collect();
        let refused = within(&[], &data, 1.0);
        assert!(refused.is_err(), "{size:e}: {refused:?}");
    }
}
