use super::*;

fn even(degree: usize, spans: usize) -> Space {
    let breaks: Vec<f64> = (0..=spans).map(|i| i as f64 / spans as f64).collect();
    Space::with_breaks(degree, &breaks).unwrap()
}

/// The greatest `|r''|` over the space, on its spans' insides.
fn bend(space: &Space, values: &[f64]) -> f64 {
    (0..1000).fold(0.0, |most: f64, k| {
        most.max(
            space
                .eval(values, (k as f64 + 0.5) / 1000.0, 2)
                .unwrap()
                .abs(),
        )
    })
}

/// With contact of order one the target is two parabolas, `2t²` and `1 - 2(1 - t)²`, which a
/// quadratic space with a knot in the middle holds: the rise is the target itself. Over two sides
/// it is the same at twice the speed, up to the middle and mirrored past it.
#[test]
fn a_tangent_rise_is_the_two_parabolas() {
    let up = |t: f64| {
        if t <= 0.5 {
            2.0 * t * t
        } else {
            1.0 - 2.0 * (1.0 - t) * (1.0 - t)
        }
    };
    for spans in [2, 4, 8, 32] {
        let s = even(2, spans);
        let rise = crown_rise(&s, 2, Reach::Up).unwrap();
        for k in 0..=200 {
            let t = k as f64 / 200.0;
            let got = s.eval(&rise, t, 0).unwrap();
            assert!(
                (got - up(t)).abs() < 1e-11,
                "{spans} spans, {t}: {got} for {}",
                up(t)
            );
        }
    }
    for spans in [4, 8, 32] {
        let s = even(2, spans);
        let rise = crown_rise(&s, 2, Reach::Over).unwrap();
        for k in 0..=200 {
            let t = k as f64 / 200.0;
            let (got, want) = (
                s.eval(&rise, t, 0).unwrap(),
                up(1.0 - (2.0 * t - 1.0).abs()),
            );
            assert!(
                (got - want).abs() < 1e-11,
                "{spans} spans, {t}: {got} for {want}"
            );
        }
    }
}

/// On any knots a rise leaves the loop to the order held, reaches one and never passes it, and
/// is level at its end (a slope there would be a crease between two patches): the powers
/// `(t(2 - t))^m` it replaces, interpolated in the same space, are not level.
#[test]
fn a_rise_is_level_at_its_ends_on_uneven_knots() {
    let inside: [&[f64]; 4] = [
        &[0.5],
        &[0.25, 0.31, 0.5, 0.68, 0.7, 0.75],
        &[0.02, 0.5, 0.9],
        &[0.33, 0.5, 0.66, 0.97],
    ];
    for held in 2..=5 {
        for knots in inside {
            let breaks: Vec<f64> = [0.0].iter().chain(knots).chain(&[1.0]).copied().collect();
            let s = Space::with_breaks(held, &breaks).unwrap();
            let rise = crown_rise(&s, held, Reach::Up).unwrap();
            for der in 0..held {
                assert_eq!(
                    s.eval(&rise, 0.0, der).unwrap(),
                    0.0,
                    "order {der} at the loop"
                );
            }
            assert!((s.eval(&rise, 1.0, 0).unwrap() - 1.0).abs() < 1e-12);
            let slope = s.eval(&rise, 1.0, 1).unwrap();
            assert!(
                slope.abs() < 1e-10,
                "held {held} on {knots:?}: a slope of {slope} at the end"
            );
            for k in 0..=400 {
                let r = s.eval(&rise, k as f64 / 400.0, 0).unwrap();
                assert!(
                    (-1e-3..=1.0 + 1e-3).contains(&r),
                    "held {held} on {knots:?}: {r}"
                );
            }
        }
    }
}

/// With contact of order two the bend stays near the target's 4, less than the 6 that the cube
/// `(t(2 - t))³` it replaces bends by at its end: `f'' = 6m·m'² + 3m²·m''` with `m = 1`, `m' = 0`
/// and `m'' = -2` there.
#[test]
fn a_curvature_rise_bends_less_than_the_cube() {
    for spans in [8, 16, 32] {
        let s = even(3, spans);
        let most = bend(&s, &crown_rise(&s, 3, Reach::Up).unwrap());
        assert!((4.0..6.0).contains(&most), "{spans} spans bend by {most}");
    }
}

/// A side made of pieces has knots where the space may turn a corner (a circle's quarters). Three
/// of them left the fit undetermined, a tent between them having no bend; the rise is smooth
/// across them, and in the quadratic space with them at the target's own breaks it is the target.
#[test]
fn a_rise_turns_no_corner_where_the_space_may() {
    for degree in 2..=4 {
        for (held, reach) in [
            (2, Reach::Up),
            (2, Reach::Over),
            (3, Reach::Up),
            (3, Reach::Over),
        ] {
            for at in [[0.25, 0.5, 0.75], [0.2, 0.45, 0.9]] {
                let mut knots = vec![0.0; degree + 1];
                for x in at {
                    knots.extend(vec![x; degree]);
                }
                knots.extend(vec![1.0; degree + 1]);
                let s = Space::new(degree, knots)
                    .unwrap()
                    .refined(&[0.1, 0.35, 0.6, 0.95])
                    .unwrap();
                let rise = crown_rise(&s, held, reach).unwrap();
                for x in at {
                    let slope = |basis: (usize, Vec<f64>)| {
                        basis
                            .1
                            .iter()
                            .enumerate()
                            .map(|(i, d)| d * rise[basis.0 + i])
                            .sum::<f64>()
                    };
                    let turn = slope(s.basis(x, 1).unwrap()) - slope(s.basis_left(x, 1).unwrap());
                    assert!(
                        turn.abs() < 2e-3,
                        "degree {degree}, held {held}, {reach:?}, {at:?}: turns by {turn} at {x}"
                    );
                }
                assert!(rise.iter().all(|v| (-0.2..=1.5).contains(v)), "{rise:?}");
            }
        }
    }
}

/// A rise needs a control value clear of the held ones; without it there is nothing to raise.
#[test]
fn a_space_with_no_room_does_not_rise() {
    assert!(crown_rise(&even(3, 1), 3, Reach::Over)
        .unwrap()
        .iter()
        .all(|v| *v == 0.0));
    assert_eq!(crown_rise(&even(2, 1), 1, Reach::Up), Err(Refusal::Input));
}

/// Three controls on a unit circular section, with normals along their
/// radii. At unit inward travel they meet at the centre. Beyond it the
/// controls exchange sides. The rise must keep their transverse order
/// and move the summit the full distance, in either parameter direction.
#[test]
fn converging_normals_keep_the_crown_open() {
    let arc = [Vec3::new(-0.6, 0.0, 0.8), Vec3::Z, Vec3::new(0.6, 0.0, 0.8)];
    let full = [1.0; 3];
    let across = [0.0, 0.0, 0.5, 1.0, 0.5, 0.0, 0.0];
    for transpose in [false, true] {
        let factors: [&[f64]; 2] = if transpose {
            [&across, &full]
        } else {
            [&full, &across]
        };
        let indices = |i: usize, j: usize| if transpose { (j, i) } else { (i, j) };
        let points = Grid::from_fn(factors.map(<[f64]>::len), |i, j| {
            let (k, l) = indices(i, j);
            arc[k] + Vec3::Y * l as f64
        })
        .unwrap();
        for height in [-3.0, -1.5, -1.0, -0.5, -0.25, 1.0] {
            let offsets = crown_offsets(points.cells(), factors, height, Some(Vec3::Z), |i, j| {
                Some(arc[indices(i, j).0])
            })
            .unwrap();
            for (k, n) in arc.iter().enumerate() {
                for (l, &rise) in across.iter().enumerate() {
                    let (i, j) = indices(k, l);
                    let d = offsets.get(i, j).copied().flatten().unwrap();
                    if height < -0.5 {
                        let safe = -0.5 * rise;
                        let extra = (height + 0.5) * rise;
                        let expected = *n * safe + Vec3::Z * extra;
                        assert!(
                            (d - expected).len() < 1e-12,
                            "{height}: {d:?} vs {expected:?}"
                        );
                    } else {
                        assert_eq!(d, *n * (height * rise));
                    }
                }
            }
            // Transverse separation stays strictly at least half the original span.
            let moved = |k: usize| {
                let (i, j) = indices(k, 3);
                points.get(i, j).copied().unwrap() + offsets.get(i, j).copied().flatten().unwrap()
            };
            assert!(moved(1).x - moved(0).x >= 0.3 - 1e-12);
            assert!(moved(2).x - moved(1).x >= 0.3 - 1e-12);
        }
    }
}

#[test]
fn crown_offsets_rejects_non_finite_inputs() {
    let ok = [Vec3::ZERO];
    let nan_pt = [Vec3::new(f64::NAN, 0.0, 0.0)];
    let one = [1.0];
    let nan_f = [f64::NAN];
    assert_eq!(
        crown_offsets(&nan_pt, [&one, &one], 1.0, None, |_, _| Some(Vec3::Z)),
        Err(Refusal::Numerical)
    );
    assert_eq!(
        crown_offsets(
            &ok,
            [&one, &one],
            1.0,
            Some(Vec3::new(0.0, f64::INFINITY, 1.0)),
            |_, _| Some(Vec3::Z)
        ),
        Err(Refusal::Numerical)
    );
    assert_eq!(
        crown_offsets(&ok, [&nan_f, &one], 1.0, None, |_, _| Some(Vec3::Z)),
        Err(Refusal::Numerical)
    );
    assert_eq!(
        crown_offsets(&ok, [&one, &one], f64::NAN, None, |_, _| Some(Vec3::Z)),
        Err(Refusal::Numerical)
    );
}

#[test]
fn crown_offsets_are_continuous_and_monotone_across_switch_threshold() {
    // Parabolic cap S(u,v) = (u - 0.5, v - 0.5, 2.5 - 6 (u - 0.5)^2) over [0, 1]^2
    // with 16 uniform cubic spans and two held rows on each side.
    let space = even(3, 16);
    let rise = crown_rise(&space, 2, Reach::Over).unwrap();
    let knots = space.knots();
    let n = rise.len();
    let avg = |i: usize| (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
    let pts = Grid::from_fn([n, n], |i, j| {
        let u = avg(i) - 0.5;
        let v = avg(j) - 0.5;
        Vec3::new(u, v, 2.5 - 6.0 * u * u)
    })
    .unwrap();
    let normal = |i: usize, j: usize| {
        if rise[i] == 0.0 || rise[j] == 0.0 {
            return None;
        }
        let u = avg(i) - 0.5;
        // Surface normal proportional to (12 u, 0, 1).
        let raw = Vec3::new(12.0 * u, 0.0, 1.0);
        Some(raw * (1.0 / raw.len()))
    };
    let mean_z = |h: f64| {
        let off = crown_offsets(pts.cells(), [&rise, &rise], h, Some(Vec3::Z), normal).unwrap();
        let sum: f64 = pts
            .cells()
            .iter()
            .zip(off.cells())
            .map(|(p, d)| p.z + d.map_or(0.0, |v| v.z))
            .sum();
        sum / (pts.cells().len() as f64)
    };
    // Sweep tightly across both squeeze = 0.5 and squeeze = 1.0 thresholds; mean z must
    // decrease strictly and continuously with no upward jump.
    let mut prev = mean_z(0.0);
    for step in 1..=200 {
        let h = -0.001 * (step as f64);
        let z = mean_z(h);
        assert!(z < prev, "non-monotone at h={h}: {z} >= {prev}");
        assert!(prev - z < 1e-3, "discontinuous jump at h={h}: {}", prev - z);
        prev = z;
    }
}
