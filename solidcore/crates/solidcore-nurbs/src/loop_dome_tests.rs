use super::*;
use crate::fill::inside_loop;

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

/// The loops of #38384, two with a corner that points further in, one that a coarse grid follows
/// with ripples inside, and one that only the finest grid follows.
fn inward_loops() -> [(&'static str, [[f64; 2]; 4]); 6] {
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
        (
            "rippled",
            [[34.0, -4.0], [-22.0, 8.0], [-7.0, -15.0], [7.0, -1.0]],
        ),
        (
            "thin",
            [[-19.0, 16.0], [-15.0, -12.0], [-15.5, 13.0], [12.0, 19.5]],
        ),
    ]
}

/// The angle at the inward corner, and the power of φ it asks for: `3·ω/π`, rounded up, for a dome
/// that touches the plane. With `a` and `b` the steps to the corner's neighbours, `ω` is 360° less
/// the angle between them, `atan2(|a × b|, a · b)`:
/// - shallow: a = (24.06, -17.202), b = (-15.94, 22.798): 199.5°, 3.32, so 4;
/// - narrow: a = (39.13, -18.78), b = (-16.96, 28.27): 213.4°, 3.56, so 4;
/// - arrow: a = (45, -2), b = (5, 38): 275.0°, 4.58, so 5;
/// - deep: a = (34, -6), b = (-6, 34): 250.0°, 4.17, so 5;
/// - rippled: a = (27, -3), b = (-14, -14): 231.3°, 3.86, so 4;
/// - thin: a = (27.5, 6.5), b = (0.5, -25): 257.9°, 4.30, so 5.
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
    for ((name, corners), (degrees, power)) in inward_loops().into_iter().zip([
        (199.5, 4),
        (213.4, 4),
        (275.0, 5),
        (250.0, 5),
        (231.3, 4),
        (257.9, 5),
    ]) {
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
///
/// `φ` is above zero all over the inside, so what of a dome lies below its loop is what the fit is
/// off by. That is at most 4.8e-5 of the height here. It is 9.8e-5 on the arrow when a dome is taken
/// for keeping to the loop, without asking how close it is inside.
#[test]
fn a_dome_with_an_inward_corner_has_no_lumps() {
    for (name, corners) in inward_loops() {
        let sides = polygon(&corners);
        let d = dome(&sides, 5e-5, 0.05, 1).unwrap();
        assert!(d.deviation <= 5e-5, "{name}: {:e}", d.deviation);
        let h = d.height;
        let (mut gain, mut flat, mut top) = (0.0, 0.0, (0.0, [0.0; 2]));
        let mut lowest = 0.0f64;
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
                lowest = lowest.min(at.z);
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
        assert!(
            lowest > -7e-5 * h,
            "{name}: goes {:e} of its height below the loop",
            -lowest / h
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

/// #44258: a loop is given from the line that was drawn first on, and has one dome all the same.
/// The outline of the first loop, without its inward corner, is a triangle with no obtuse angle: the
/// boxes along its three sides are as small as each other, and the dome was made in another of them
/// from (-10, -25) on, its height over (0, 5) 0.56 for 1.40. On the second it was left to rounding
/// which grids' equations for `φ` could be solved. On the third, 40 by 47.5, rounding chose between
/// 9 and 10 spans along the longer side for 8 across. On the last, points of the grid lie on the
/// loop, and rounding put them inside or past it: 0.05 of the dome's height apart.
#[test]
fn a_loop_has_one_dome_wherever_it_starts_and_whichever_way_it_runs() {
    let loops = [
        [[-15.0, 15.0], [10.0, 10.0], [-10.0, -25.0], [-30.0, 30.0]],
        [
            [35.44, -39.89],
            [-21.02, 29.1],
            [-33.97, -18.53],
            [0.25, -23.99],
        ],
        [[-17.1, -21.3], [22.9, -21.3], [22.9, 26.2], [-17.1, 26.2]],
        [[-7.1, 3.3], [32.9, 23.3], [-7.1, 43.3], [12.9, 23.3]],
    ];
    for (corners, crown) in loops.into_iter().zip([0.05, 0.1, 0.5, 0.05]) {
        let first = dome(&polygon(&corners), 1e-4, crown, 1).unwrap();
        for start in 0..4 {
            for back in [false, true] {
                let mut given = corners;
                given.rotate_left(start);
                if back {
                    given.reverse();
                }
                let this = dome(&polygon(&given), 1e-4, crown, 1).unwrap();
                let mut seen = 0;
                for (i, j) in (0..1600).map(|k| (k % 40, k / 40)) {
                    let q = [-39.5 + 2.0 * f64::from(i), -39.5 + 2.0 * f64::from(j)];
                    if inside_loop(q, &corners) {
                        let gap = (over(&this, q) - over(&first, q)).abs();
                        assert!(
                            gap < 1e-6 * first.height,
                            "from {given:?} on: {gap:e} apart over {q:?}"
                        );
                        seen += 1;
                    }
                }
                assert!(seen > 90, "{seen} points inside {corners:?}");
            }
        }
    }
}

/// What is counted for the dome, given the loop from each of its lines and both ways round (#44258):
/// the grid's spans, the points fitted along the lines, the points inside, and the power a square
/// inward corner needs for a dome that keeps the plane's curvature, `4·270°/180°`, just 6. In the
/// first loop points of the grid lie on two of the lines, in the second one line takes a whole
/// number of points, in the next two the corner is a square one, and in the last it opens to 181°,
/// just where a corner counts as an inward one: rounding changed the number.
#[test]
fn what_a_dome_is_counted_from_is_the_same_from_every_start() {
    let loops: [&[[f64; 2]]; 5] = [
        &[[-7.1, 3.3], [32.9, 23.3], [-7.1, 43.3], [12.9, 23.3]],
        &[
            [-17.5, -26.9],
            [-5.5, -26.9],
            [-5.5, -8.9],
            [-6.5, -8.9],
            [-6.5, -7.9],
            [-17.5, -7.9],
        ],
        &[[-31.6, -15.4], [-0.1, 16.1], [31.4, -15.4], [-0.1, 37.4]],
        &[
            [22.6, 1.3],
            [62.6, 1.3],
            [62.6, 17.3],
            [29.6, 17.3],
            [29.6, 49.3],
            [22.6, 49.3],
        ],
        &[
            [-37.1, 3.3],
            [-7.1, 3.3],
            [22.895_430_854_691_74, 2.776_427_806_881_494_5],
            [-4.1, 53.3],
        ],
    ];
    for corners in loops {
        let counted = |given: &[[f64; 2]]| {
            let sides = polygon(given);
            let mut point = |k: usize, t: f64| {
                let [x, y] = sides.get(k)?(t);
                Some(Vec3::new(x, y, 0.0))
            };
            let seats = sample(&vec![FRAME_POINTS; sides.len()], &mut point).unwrap();
            let plan = Plan::new(&seats).unwrap();
            let grids = [8, 16, 32].map(|spans| {
                let ground = Ground::new(&plan, &seats, &mut point, 1, spans).unwrap();
                let ground = ground.unwrap_or_else(|| panic!("{spans} spans: no φ"));
                let mut fitted = ground.grid.loop_counts(&plan, &seats);
                fitted.sort_unstable();
                (ground.grid.v.spans, fitted, ground.inside.len())
            });
            let corner = inward_corner(&plan, sides.len(), &mut point);
            (corner.map(|corner| corner_power(2, corner)), grids)
        };
        let first = counted(corners);
        for start in 0..corners.len() {
            let mut given = corners.to_vec();
            given.rotate_left(start);
            assert_eq!(counted(&given), first, "{given:?}");
            given.reverse();
            assert_eq!(counted(&given), first, "{given:?}");
        }
    }
}

/// The grids a loop is tried on, all of them, over the loop of #39248, which no dome follows, and
/// one with an obtuse triangle for its outline. Half of the box and more is past such a loop, and
/// `φ`'s equations can be solved there on every grid. On each, the points inside are those
/// [`inside_loop`] finds, and a cell with all its points on one side of the loop, held by its sums,
/// asks what those points ask one by one: `φ` is the same.
#[test]
fn every_grid_has_its_phi_and_whole_cells_ask_what_their_points_do() {
    for corners in [
        [
            [0.0, 0.0],
            [12.61774, 20.52694],
            [-0.32067, 2.81261],
            [-39.51017, 5.81145],
        ],
        [[-32.0, 5.0], [-6.0, -6.0], [29.0, -35.0], [30.0, -36.0]],
    ] {
        let sides = polygon(&corners);
        let mut point = |k: usize, t: f64| {
            let [x, y] = sides.get(k)?(t);
            Some(Vec3::new(x, y, 0.0))
        };
        let seats = sample(&[FRAME_POINTS; 4], &mut point).unwrap();
        let plan = Plan::new(&seats).unwrap();
        for spans in [8, 16, 32, 48, 64, 96] {
            let ground = Ground::new(&plan, &seats, &mut point, 1, spans).unwrap();
            let mut ground = ground.unwrap_or_else(|| panic!("{spans} spans: no φ"));
            if spans > 32 {
                continue;
            }
            let rim: Vec<[f64; 2]> = ground.checked.iter().step_by(2).map(|(q, _)| *q).collect();
            let mut points = [Vec::new(), Vec::new()];
            for (j, (v, _)) in ground.lattice[1].iter().enumerate() {
                for (i, (u, _)) in ground.lattice[0].iter().enumerate() {
                    points[usize::from(!inside_loop([*u, *v], &rim))].push([i, j]);
                }
            }
            assert_eq!(ground.inside, points[0], "{spans} spans");
            let whole = ground.whole.each_ref().map(Vec::len);
            assert!(whole[0] > 0 || spans < 32, "{spans} spans: {whole:?}");
            let by_sums = std::mem::take(&mut ground.depth);
            ground.whole = [Vec::new(), Vec::new()];
            ground.cut = points;
            for (a, b) in by_sums.iter().zip(ground.phi().unwrap()) {
                assert!((a - b).abs() < 1e-9, "{spans} spans: {a} for {b}");
            }
        }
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
