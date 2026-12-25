use super::*;

type Side = Box<dyn Fn(f64) -> [f64; 2]>;

fn line(a: [f64; 2], b: [f64; 2]) -> Side {
    Box::new(move |t| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
}

fn arc(c: [f64; 2], r: f64, from: f64, sweep: f64) -> Side {
    Box::new(move |t| {
        let a = from + sweep * t;
        [c[0] + r * a.det_cos(), c[1] + r * a.det_sin()]
    })
}

fn cubic(p: [[f64; 2]; 4]) -> Side {
    Box::new(move |t| {
        let s = 1.0 - t;
        let w = [s * s * s, 3.0 * t * s * s, 3.0 * t * t * s, t * t * t];
        [0, 1].map(|d| w.iter().zip(&p).map(|(w, p)| w * p[d]).sum())
    })
}

fn polygon(corners: &[[f64; 2]]) -> Vec<Side> {
    (0..corners.len())
        .map(|k| line(corners[k], corners[(k + 1) % corners.len()]))
        .collect()
}

fn circle(r: f64) -> Vec<Side> {
    (0..4)
        .map(|k| arc([0.0, 0.0], r, f64::from(k) * PI / 2.0, PI / 2.0))
        .collect()
}

/// The dome over `sides` in the plane z = 0.
fn dome(sides: &[Side], tol: f64, crown: f64, contact: usize) -> SplineResult<LoopDome> {
    let mut point = |k: usize, t: f64| {
        let [x, y] = sides.get(k)?(t);
        Some(Vec3::new(x, y, 0.0))
    };
    dome_loop(sides.len(), &mut point, tol, crown, contact)
}

/// The dome's height over the plane point `q`.
fn over(d: &LoopDome, q: [f64; 2]) -> f64 {
    let p = Vec3::new(q[0], q[1], 0.0) - d.origin;
    d.surface
        .eval(p.dot(d.axes[0]), p.dot(d.axes[1]))
        .unwrap()
        .z
}

/// A loop's name, its sides and its spine.
type Shape = (&'static str, Vec<Side>, [[f64; 2]; 2]);

/// Loops of the shapes people draw, each with its spine: the ends of a level segment well inside
/// it (one point for a compact loop). A point of the loop is looked at from the spine's nearest.
fn shapes() -> Vec<Shape> {
    let h = 7.5f64.det_atan2(10.0);
    vec![
        ("circle", circle(50.0), [[0.0, 0.0]; 2]),
        (
            "egg",
            vec![
                cubic([[60.0, 0.0], [60.0, 22.0], [38.0, 35.0], [10.0, 35.0]]),
                cubic([[10.0, 35.0], [-18.0, 35.0], [-40.0, 20.0], [-40.0, 0.0]]),
                cubic([[-40.0, 0.0], [-40.0, -20.0], [-18.0, -35.0], [10.0, -35.0]]),
                cubic([[10.0, -35.0], [38.0, -35.0], [60.0, -22.0], [60.0, 0.0]]),
            ],
            [[10.0, 0.0]; 2],
        ),
        (
            "three curves",
            vec![
                cubic([[0.0, 0.0], [20.0, -15.0], [60.0, -10.0], [80.0, 0.0]]),
                cubic([[80.0, 0.0], [75.0, 30.0], [60.0, 50.0], [40.0, 60.0]]),
                cubic([[40.0, 60.0], [15.0, 50.0], [5.0, 25.0], [0.0, 0.0]]),
            ],
            [[40.0, 20.0]; 2],
        ),
        (
            "square",
            polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]),
            [[10.0, 10.0]; 2],
        ),
        (
            "rectangle",
            polygon(&[[0.0, 0.0], [80.0, 0.0], [80.0, 40.0], [0.0, 40.0]]),
            [[20.0, 20.0], [60.0, 20.0]],
        ),
        (
            "long",
            polygon(&[[0.0, 0.0], [200.0, 0.0], [200.0, 10.0], [0.0, 10.0]]),
            [[5.0, 5.0], [195.0, 5.0]],
        ),
        (
            "slanted",
            polygon(&[[0.0, 0.0], [90.0, 10.0], [70.0, 50.0], [10.0, 30.0]]),
            [[45.0, 25.0]; 2],
        ),
        (
            "slot",
            vec![
                line([-40.0, -10.0], [40.0, -10.0]),
                arc([40.0, 0.0], 10.0, -PI / 2.0, PI),
                line([40.0, 10.0], [-40.0, 10.0]),
                arc([-40.0, 0.0], 10.0, PI / 2.0, PI),
            ],
            [[-40.0, 0.0], [40.0, 0.0]],
        ),
        (
            "bowed top",
            vec![
                line([0.0, 0.0], [20.0, 0.0]),
                line([20.0, 0.0], [20.0, 20.0]),
                arc([10.0, 12.5], 12.5, h, PI - 2.0 * h),
                line([0.0, 20.0], [0.0, 0.0]),
            ],
            [[10.0, 11.0]; 2],
        ),
    ]
}

/// Four quarter arcs of radius 50 (#37200). The solution of Δφ = −1 that is zero on r = R is
/// (R² − r²)/4, so the dome is H·(1 − r²/R²)^(k+1), a surface of revolution: the surface agrees
/// with it as closely as the inside is fitted (10⁻⁴ of H, where a grid allows it, and the peak's own share),
/// closest for k = 1, a polynomial the biquintic grid holds. H is the crown
/// times 1.02 times the diagonal of the circle's 100 × 100 box.
#[test]
fn a_dome_over_a_circle_of_arcs_is_a_surface_of_revolution() {
    for (contact, close) in [(1, 1e-4), (2, 4e-4), (3, 4e-4)] {
        for crown in [0.001, 0.12, 0.25, 3.0, -0.9] {
            let d = dome(&circle(50.0), 1e-4, crown, contact).unwrap();
            let h = crown * 1.02 * 100.0 * 2.0f64.sqrt();
            assert!(
                (d.height - h).abs() < 1e-9 * h.abs(),
                "{} against {h}",
                d.height
            );
            let mut worst = 0.0f64;
            for i in 0..=50 {
                for j in 0..72 {
                    let (r, a) = (f64::from(i), f64::from(j) * PI / 36.0);
                    let want = h * crate::powi(1.0 - r * r / 2500.0, contact as i32 + 1);
                    worst = worst.max((over(&d, [r * a.det_cos(), r * a.det_sin()]) - want).abs());
                }
            }
            assert!(
                worst < close * h.abs(),
                "k {contact}, crown {crown}: {:e} of H off",
                worst / h.abs()
            );
        }
    }
}

/// On every shape the dome stays on the loop, touches the plane along it, rises to exactly the
/// crown's height and no higher, and has no waves: along any straight line from the inside to the
/// loop it bends down first and then, once, up into the plane (its second derivative changes sign
/// once). The bound on that derivative leaves out rounding about its zeros.
#[test]
fn a_dome_follows_its_loop_and_has_no_waves() {
    for (name, sides, [start, end]) in shapes() {
        for crown in [-0.5, 1.0] {
            let d = dome(&sides, 1e-4, crown, 1).unwrap();
            let h = d.height;
            assert!(
                d.deviation <= 1e-4,
                "{name}: {:e} off the loop",
                d.deviation
            );
            assert_eq!(crown.signum(), h.signum());
            let mut highest = 0.0f64;
            for side in &sides {
                for i in 0..24 {
                    let rim = side((f64::from(i) + 0.37) / 24.0);
                    let middle = [rim[0].clamp(start[0], end[0]), start[1]];
                    let off = over(&d, rim).abs();
                    assert!(
                        off <= 2e-4,
                        "{name}, crown {crown}: {off:e} off the loop at {rim:?}"
                    );
                    let at = |s: f64| [0, 1].map(|k| middle[k] + (rim[k] - middle[k]) * s);
                    let n = 200;
                    let heights: Vec<f64> = (0..=n)
                        .map(|s| over(&d, at(f64::from(s) / f64::from(n))) / h)
                        .collect();
                    highest = heights.iter().copied().fold(highest, f64::max);
                    // Tangent to the plane: the last two hundredths rise with the square of the
                    // distance from the loop.
                    assert!(
                        heights[196] < 0.02,
                        "{name}: {} close to the loop",
                        heights[196]
                    );
                    let bend: Vec<f64> = heights
                        .windows(3)
                        .map(|w| w[0] - 2.0 * w[1] + w[2])
                        .collect();
                    let most = bend.iter().fold(0.0f64, |m, b| m.max(b.abs()));
                    let signs: Vec<bool> = bend
                        .iter()
                        .filter(|b| b.abs() > 5e-3 * most)
                        .map(|b| *b > 0.0)
                        .collect();
                    let turns = signs.windows(2).filter(|w| w[0] != w[1]).count();
                    assert!(
                        turns == 1,
                        "{name}, crown {crown}: bends {turns} times to {rim:?}"
                    );
                }
            }
            assert!(
                highest <= 1.0 + 1e-9,
                "{name}: rises to {highest} of its height"
            );
            // Past the loop, over the rest of its box, the surface does not run away (unheld, it
            // reached 5000 times the dome's height in the slanted box's corners).
            let rim: Vec<[f64; 2]> = sides
                .iter()
                .flat_map(|side| (0..48).map(|i| side(f64::from(i) / 48.0)))
                .collect();
            let [us, vs] = d.surface.domain();
            let mut past: Option<f64> = None;
            for i in 0..=60 {
                for j in 0..=60 {
                    let u = us[0] + (us[1] - us[0]) * f64::from(i) / 60.0;
                    let v = vs[0] + (vs[1] - vs[0]) * f64::from(j) / 60.0;
                    let p = d.surface.eval(u.min(us[1]), v.min(vs[1])).unwrap();
                    if inside_loop([p.x, p.y], &rim) {
                        continue;
                    }
                    past = Some(past.unwrap_or(0.0).max((p.z / h).abs()));
                }
            }
            let past = past.expect("a point past the loop");
            eprintln!("{name}, crown {crown}: up to {past} high past the loop");
            assert!(
                past < 0.5,
                "{name}, crown {crown}: up to {past} high past the loop"
            );
        }
    }
}

/// Over a rectangle the dome is centred: 1.02 times the diagonal of the box seen along the
/// rectangle's own diagonal gives its size. For the square of side 20 that box is 20√2 each way,
/// so the size is 40.8; the highest point is over the centre, and the dome has the square's
/// symmetries.
#[test]
fn a_dome_over_a_square_is_centred_and_symmetric() {
    let square = polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    let d = dome(&square, 1e-4, 0.5, 1).unwrap();
    assert!((d.height - 20.4).abs() < 1e-9);
    assert!((over(&d, [10.0, 10.0]) - 20.4).abs() < 1e-9);
    for (x, y) in [(3.0, 1.0), (7.0, 4.0), (1.0, 9.0)] {
        let here = over(&d, [10.0 + x, 10.0 + y]);
        for [a, b] in [[-x, y], [x, -y], [y, x], [-y, -x]] {
            assert!((over(&d, [10.0 + a, 10.0 + b]) - here).abs() < 1e-6 * 20.4);
        }
    }
}

/// A large triangle is a dome whichever way it is turned (#37200): at some turns no grid that can
/// be solved is within the closeness asked inside, and the finest that keeps the loop is taken.
/// The equilateral triangle's `φ` is the product of the distances to its sides, over twice its
/// height, so the dome is (27 d₁d₂d₃/t³)² of its height, t the triangle's height, 1.5 R.
#[test]
fn a_large_triangle_is_a_dome_at_every_turn() {
    let r = 300.0;
    for (degrees, crown) in [
        (0.0, 0.12),
        (7.0, 0.12),
        (30.0, 0.12),
        (60.0, 0.12),
        (90.0, 0.12),
        (0.0, 0.5),
        (30.0, 0.5),
        (60.0, 0.5),
    ] {
        let out = |k: usize| PI * (degrees / 180.0 + 2.0 * k as f64 / 3.0);
        let corner = |k: usize| [r * out(k).det_cos(), r * out(k).det_sin()];
        let d = dome(&polygon(&[corner(0), corner(1), corner(2)]), 6e-4, crown, 1).unwrap();
        for i in 0..12 {
            for rho in [0.0, 40.0, 90.0, 140.0] {
                let a = PI * f64::from(i) / 6.0;
                let q = [rho * a.det_cos(), rho * a.det_sin()];
                // The side opposite corner k is r/2 from the centre, on the corner's far side.
                let share: f64 = (0..3)
                    .map(|k| {
                        (r / 2.0 + (q[0] * out(k).det_cos() + q[1] * out(k).det_sin())) / (r / 2.0)
                    })
                    .product();
                let off = (over(&d, q) / d.height - share * share).abs();
                assert!(
                    off < 1e-3,
                    "turned {degrees}, crown {crown}: {off:e} of the height off at {q:?}"
                );
            }
        }
    }
}

/// The dome moves and scales with its loop, and runs of the loop the other way round give the
/// same dome.
#[test]
fn a_dome_moves_and_scales_with_its_loop() {
    let (_, sides, _) = shapes().remove(1);
    let base = dome(&sides, 1e-4, 0.25, 1).unwrap();
    let axis = Vec3::new(1.0, -2.0, 0.5).normalized().unwrap();
    let (c, s) = (0.9f64.det_cos(), 0.9f64.det_sin());
    for scale in [100.0, 0.01] {
        let turn = |p: Vec3| p * c + axis.cross(p) * s + axis * (axis.dot(p) * (1.0 - c));
        let place = |p: Vec3| turn(p) * scale + Vec3::new(30.0, -12.0, 7.0) * scale;
        let mut point = |k: usize, t: f64| {
            let [x, y] = sides.get(3 - k)?(1.0 - t);
            Some(place(Vec3::new(x, y, 0.0)))
        };
        let moved = dome_loop(4, &mut point, 1e-4 * scale, 0.25, 1).unwrap();
        let up = turn(Vec3::new(0.0, 0.0, 1.0)).dot(moved.normal).signum();
        // Run the other way, and seen from the other side where the normal turned over.
        assert_eq!(
            moved.counter_clockwise,
            base.counter_clockwise != (up > 0.0)
        );
        for q in [[10.0, 0.0], [40.0, 10.0], [-25.0, -8.0], [15.0, 30.0]] {
            let p = place(Vec3::new(q[0], q[1], 0.0)) - moved.origin;
            let at = moved
                .surface
                .eval(p.dot(moved.axes[0]), p.dot(moved.axes[1]))
                .unwrap();
            let want = place(Vec3::new(q[0], q[1], up * over(&base, q)));
            let gap = at.dist(want) / scale;
            assert!(
                gap < 1e-3 * base.height,
                "scale {scale}, {q:?}: {gap:e} apart"
            );
        }
    }
}

/// The loops of #38384, and two with a corner that points further in.
fn inward_loops() -> [(&'static str, [[f64; 2]; 4]); 4] {
    [
        (
            "shallow",
            [[0.0, 0.0], [40.0, 0.0], [15.94, 17.202], [0.0, 40.0]],
        ),
        (
            "narrow",
            [[0.0, 0.0], [47.17, -13.63], [8.04, 5.15], [-8.92, 33.42]],
        ),
        (
            "arrow",
            [[0.0, 0.0], [60.0, 10.0], [15.0, 12.0], [20.0, 50.0]],
        ),
        ("deep", [[0.0, 0.0], [40.0, 0.0], [6.0, 6.0], [0.0, 40.0]]),
    ]
}

/// The angle at the inward corner, and the power of φ it asks for: `3·ω/π`, rounded up, for a dome
/// that touches the plane. With `a` and `b` the steps to the corner's neighbours, `ω` is 360° less
/// the angle between them, `atan2(|a × b|, a · b)`:
/// - shallow: a = (24.06, -17.202), b = (-15.94, 22.798): 199.5°, 3.32, so 4;
/// - narrow: a = (39.13, -18.78), b = (-16.96, 28.27): 213.4°, 3.56, so 4;
/// - arrow: a = (45, -2), b = (5, 38): 275.0°, 4.58, so 5;
/// - deep: a = (34, -6), b = (-6, 34): 250.0°, 4.17, so 5.
///
/// It is the same angle whichever way the loop runs, and loops that point nowhere inward have none.
#[test]
fn an_inward_corner_is_found_with_the_power_it_needs() {
    let widest = |sides: &[Side]| {
        let mut point = |k: usize, t: f64| {
            let [x, y] = sides.get(k)?(t);
            Some(Vec3::new(x, y, 0.0))
        };
        let seats = sample(&vec![FRAME_POINTS; sides.len()], &mut point).unwrap();
        let plan = Plan::new(&seats).unwrap();
        let found = inward_corner(&plan, sides.len(), &mut point);
        assert_eq!(opens_inward(sides.len(), &mut point), found.is_some());
        found
    };
    for ((name, corners), (degrees, power)) in
        inward_loops()
            .into_iter()
            .zip([(199.5, 4), (213.4, 4), (275.0, 5), (250.0, 5)])
    {
        let mut back = corners;
        back.reverse();
        for corners in [corners, back] {
            let found = widest(&polygon(&corners)).expect("an inward corner");
            assert!(
                (found * 180.0 / PI - degrees).abs() < 0.1,
                "{name}: {}",
                found * 180.0 / PI
            );
            assert_eq!(corner_power(1, found), power, "{name}");
        }
    }
    for (name, sides, _) in shapes() {
        assert_eq!(widest(&sides), None, "{name}");
    }
    assert_eq!(
        [1, 2, 3].map(|contact| corner_power(contact, PI)),
        [3, 4, 5]
    );
    assert_eq!(corner_power(3, 2.0 * PI), 10);
}

/// A crown on a loop with an inward corner is one smooth dome (#38384).
///
/// The dome is `H ψ^p`, `ψ = φ/max φ`. Multiplying `Δφ = -1` by `ψ^(2p-1)` and integrating gives
/// `∫|∇h|² = H² p²/(2p-1) · ∫ψ^(2p-1) / max φ`. The part of the loop where `φ > t` has an area
/// `a(t)` with `-a'(t) ≥ 4π` (the isoperimetric inequality, its flux being `a(t)`), so
/// `a(t) ≥ 4π (max φ - t)`, and `∫ψ^(2p-1) ≥ 4π max φ/(2p)`. A low dome's area is
/// `∫√(1 + |∇h|²) = A + ½∫|∇h|²` less a small part, so it gains at least about `G = π H² p/(2p-1)`,
/// and exactly that over a circle. These loops gain more, by how far they are from round: at most
/// half as much again for the first two, which is what is held here. `H` is 3.30 and 3.88 at crown
/// 0.05 and `p` is 2 or 4, so the area is 662.8 + 18.9 to 34.2 and 333.6 + 26.2 to 47.3; the lumpy
/// ones were 662.8 + 125 and 333.6 + 48.9.
///
/// From the highest point to the loop, wherever the straight line stays inside, the dome bends
/// down and then up: its second derivative changes sign once. A line that passes close by the inward
/// corner, or runs down a narrow arm, bends once more each way, and rounding may add as much again:
/// 5 in all. The narrow loop's lumpy dome bent up to 25 times.
#[test]
fn a_dome_with_an_inward_corner_has_no_lumps() {
    for (name, corners) in inward_loops() {
        let sides = polygon(&corners);
        let d = dome(&sides, 5e-5, 0.05, 1).unwrap();
        assert!(d.deviation <= 5e-5, "{name}: {:e}", d.deviation);
        let h = d.height;
        let (mut gain, mut flat, mut top) = (0.0, 0.0, (0.0, [0.0; 2]));
        let step = 0.125;
        let low = |k: usize| corners.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min);
        for i in 0..480 {
            for j in 0..480 {
                let q = [
                    low(0) + (f64::from(i) + 0.5) * step,
                    low(1) + (f64::from(j) + 0.5) * step,
                ];
                if !inside_loop(q, &corners) {
                    continue;
                }
                let p = Vec3::new(q[0], q[1], 0.0) - d.origin;
                let (at, u, v) = d
                    .surface
                    .derivs([p.dot(d.axes[0]), p.dot(d.axes[1])])
                    .unwrap();
                let normal = u.cross(v);
                // The axes are unit and square, so this is the area over a unit of the plane, and
                // the surface never turns over.
                assert!(normal.dot(d.normal) > 0.0, "{name}: turned over at {q:?}");
                gain += (normal.len() - 1.0) * step * step;
                flat += step * step;
                if at.z > top.0 {
                    top = (at.z, q);
                }
            }
        }
        let shoelace: f64 = (0..4)
            .map(|k| {
                0.5 * (corners[k][0] * corners[(k + 1) % 4][1]
                    - corners[k][1] * corners[(k + 1) % 4][0])
            })
            .sum();
        assert!(
            (flat - shoelace).abs() < 0.01 * shoelace,
            "{name}: {flat} of {shoelace}"
        );
        let least = |p: f64| PI * h * h * p / (2.0 * p - 1.0);
        eprintln!("{name}: height {h}, area {shoelace} + {gain}");
        if name == "shallow" || name == "narrow" {
            assert!(
                gain > 0.97 * least(4.0) && gain < 1.5 * least(2.0),
                "{name}: gains {gain} at height {h}"
            );
        }
        let mut most_bends = 0;
        for side in &sides {
            for i in 0..24 {
                let rim = side((f64::from(i) + 0.37) / 24.0);
                let at = |s: f64| [0, 1].map(|k| top.1[k] + (rim[k] - top.1[k]) * s);
                if !(1..100).all(|s| inside_loop(at(f64::from(s) / 100.0), &corners)) {
                    continue;
                }
                let heights: Vec<f64> = (0..=200)
                    .map(|s| over(&d, at(f64::from(s) / 200.0)) / h)
                    .collect();
                let bend: Vec<f64> = heights
                    .windows(3)
                    .map(|w| w[0] - 2.0 * w[1] + w[2])
                    .collect();
                let most = bend.iter().fold(0.0f64, |m, b| m.max(b.abs()));
                let signs: Vec<bool> = bend
                    .iter()
                    .filter(|b| b.abs() > 5e-3 * most)
                    .map(|b| *b > 0.0)
                    .collect();
                most_bends = signs
                    .windows(2)
                    .filter(|w| w[0] != w[1])
                    .count()
                    .max(most_bends);
            }
        }
        assert!(most_bends <= 5, "{name}: bends {most_bends} times");
    }
}

/// The corner (2, 2) leaves arms 2 wide and 40 long, under five cells of the finest grid across:
/// no dome follows that loop, and the crown says so.
#[test]
fn a_loop_no_dome_follows_says_so() {
    let slit = polygon(&[[0.0, 0.0], [40.0, 0.0], [2.0, 2.0], [0.0, 40.0]]);
    let refused = dome(&slit, 5e-5, 0.25, 1).unwrap_err().to_string();
    assert!(refused.contains("a smooth crown on this loop"), "{refused}");
}

/// The power an inward corner needs is for loops with one. The equilateral triangle of side 20 has
/// none, so where the grids miss its tolerance it is left to the caller, as it always was, and no
/// other dome is made (one dipped 2.7e-6 under the plane at crown 1). Its `φ` is a cubic, the
/// product of the distances to its sides, whose square has the sixth degree and is no biquintic: a
/// grid follows it closely, but not to the 1e-12 asked here.
#[test]
fn a_convex_loop_takes_no_other_dome() {
    let triangle = polygon(&[[40.0, 0.0], [60.0, 0.0], [50.0, 10.0 * 3.0f64.sqrt()]]);
    let refused = dome(&triangle, 1e-12, 1.0, 1).unwrap_err().to_string();
    assert!(refused.contains("a dome over this loop"), "{refused}");
}

#[test]
fn hostile_domes_are_refused() {
    let five = || {
        polygon(&[
            [10.0, 0.0],
            [3.0, 9.5],
            [-8.0, 5.9],
            [-8.0, -5.9],
            [3.0, -9.5],
        ])
    };
    for crown in [f64::NAN, f64::INFINITY, 3.01, -0.91] {
        assert!(dome(&five(), 1e-4, crown, 1).is_err());
    }
    for tol in [0.0, -1.0, f64::NAN] {
        assert!(dome(&five(), tol, 0.5, 1).is_err());
    }
    assert!(dome(&[], 1e-4, 0.5, 1).is_err());
    assert!(dome_loop(5, &mut |_, _| None, 1e-4, 0.5, 1).is_err());
    assert!(dome_loop(5, &mut |_, _| Some(Vec3::X), 1e-4, 0.5, 1).is_err());
    assert!(dome_loop(1_000_000, &mut |_, _| Some(Vec3::X), 1e-4, 0.5, 1).is_err());
    let eight = polygon(&[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 6.0]]);
    assert!(dome(&eight, 1e-4, 0.5, 1).is_err());
    for scale in [1e-300, 1e300] {
        let mut point = |k: usize, t: f64| {
            let [x, y] = five().get(k)?(t);
            Some(Vec3::new(x * scale, y * scale, 0.0))
        };
        let _ = dome_loop(5, &mut point, 1e-4, 0.5, 9);
    }
}

/// A crowned fill of a loop that is not planar (#37458): over a circle of radius 25 lifted to
/// x²/100 the crown adds the dome of the flat circle, H·(1 − r²/R²)² with H the crown times 1.02
/// times the diagonal of the circle's 50 × 50 box, and leaves the loop within the tolerance.
#[test]
fn a_crown_on_a_lifted_circle_adds_a_surface_of_revolution() {
    let flat = circle(25.0);
    let mut point = |k: usize, t: f64| {
        let [x, y] = flat.get(k)?(t);
        Some(Vec3::new(x, y, x * x / 100.0))
    };
    let fill = crate::fill::fill_loop(4, &mut point, 1e-4, 0.0).unwrap();
    for crown in [0.12, -0.25] {
        let made = dome_on_fill(&fill, 4, &mut point, 1e-4, crown, 1).unwrap();
        let h = crown * 1.02 * 50.0 * 2.0f64.sqrt();
        for i in 0..=25 {
            for j in 0..36 {
                let (r, a) = (f64::from(i), f64::from(j) * PI / 18.0);
                let q = [r * a.det_cos(), r * a.det_sin()];
                let p = Vec3::new(q[0], q[1], 0.0) - fill.origin;
                let (u, v) = (p.dot(fill.axes[0]), p.dot(fill.axes[1]));
                let plain = fill.surface.eval(u, v).unwrap();
                let rise = made.surface.eval(p.dot(made.axes[0]), p.dot(made.axes[1]));
                let rise = rise.unwrap() - plain;
                let want = h * crate::powi(1.0 - r * r / 625.0, 2);
                assert!((rise.dot(fill.normal) - want).abs() < 2e-4 * h.abs());
                assert!(rise.dist(fill.normal * rise.dot(fill.normal)) < 1e-9);
            }
        }
        for k in 0..4 {
            for i in 0..50 {
                let on = point(k, f64::from(i) / 50.0).unwrap();
                let p = on - fill.origin;
                let at = made.surface.eval(p.dot(made.axes[0]), p.dot(made.axes[1]));
                let at = at.unwrap();
                assert!(at.dist(on) <= 2e-4);
            }
        }
    }
}

/// A long loop's fill has its longer side along its own `u`, where the dome's runs across: the
/// rise is still the dome's, highest over the rectangle's centre by its symmetry, with its
/// symmetries, and the loop stays put.
#[test]
fn a_crown_on_a_long_lifted_loop_is_centred() {
    let sides = polygon(&[[-40.0, -10.0], [40.0, -10.0], [40.0, 10.0], [-40.0, 10.0]]);
    let mut point = |k: usize, t: f64| {
        let [x, y] = sides.get(k)?(t);
        Some(Vec3::new(x, y, x * x / 400.0))
    };
    let fill = crate::fill::fill_loop(4, &mut point, 1e-3, 0.0).unwrap();
    let [u, v] = fill.surface.domain();
    assert!(
        u[1] - u[0] > v[1] - v[0],
        "the case with the axes the other way"
    );
    let made = dome_on_fill(&fill, 4, &mut point, 1e-3, 0.1, 1).unwrap();
    let h = 0.1 * (u[1] - u[0]).det_hypot(v[1] - v[0]);
    let rise = |x: f64, y: f64| {
        let p = Vec3::new(x, y, 0.0) - fill.origin;
        let (u, v) = (p.dot(fill.axes[0]), p.dot(fill.axes[1]));
        let raised = made.surface.eval(p.dot(made.axes[0]), p.dot(made.axes[1]));
        (raised.unwrap() - fill.surface.eval(u, v).unwrap()).dot(fill.normal)
    };
    assert!(
        (rise(0.0, 0.0) - h).abs() < 1e-3 * h,
        "{} {h}",
        rise(0.0, 0.0)
    );
    for (x, y) in [(10.0, 3.0), (30.0, 6.0), (36.0, 1.0)] {
        for (a, b) in [(-x, y), (x, -y), (-x, -y)] {
            assert!((rise(a, b) - rise(x, y)).abs() < 1e-3 * h);
        }
    }
    for side in &sides {
        for i in 0..40 {
            let on = side(f64::from(i) / 40.0);
            assert!(rise(on[0], on[1]).abs() < 2e-3);
        }
    }
}
