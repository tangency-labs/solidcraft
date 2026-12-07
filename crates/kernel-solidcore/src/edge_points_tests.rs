//! [`super::edge_points`] evaluates each point of an edge once and splits a segment by pushing its
//! midpoint, where it used to evaluate both ends of the segment again on every step, insert the
//! midpoint in the middle of the list, and evaluate every point once more at the end (#28211).
//! The old code is kept here as the reference: the points, their order and the errors are the
//! same, bit for bit.

use std::cell::Cell;

use super::*;

thread_local! {
    /// Curve points [`super::edge_points`] evaluated on this thread.
    pub(super) static POINTS: Cell<usize> = const { Cell::new(0) };
}

/// What the old code did, counted: curve points evaluated, and list entries `insert` moved.
#[derive(Default)]
struct Before {
    evaluations: Cell<usize>,
    moved: Cell<usize>,
}

/// [`super::edge_points`] before #28211, word for word but for the two counters.
fn edge_points_before(e: &brep::Edge, chord: f64, count: &Before) -> Result<Vec<Vec3>> {
    const MAX_POINTS: usize = 4096;
    let curve = solidcraft_kernel_services::brep::eval::CurveEval::new(e.parameters()).map_err(|err| KernelError::Invalid(err.to_string()))?;
    let [t0, t1] = e.interval;
    let at = |t: f64| {
        count.evaluations.set(count.evaluations.get() + 1);
        curve.point(t).ok_or_else(|| KernelError::Invalid(format!("edge curve has no point at {t}")))
    };
    if let Curve::Line { .. } = e.curve {
        return Ok(vec![at(t0)?, at(t1)?]);
    }
    let half_turn = (DISPLAY_ANGLE * 0.5).cos();
    let mut ts = vec![t0, t1];
    let mut k = 0;
    while k + 1 < ts.len() && ts.len() < MAX_POINTS {
        let (a, b) = (ts[k], ts[k + 1]);
        let m = 0.5 * (a + b);
        let (pa, pb, pm) = (at(a)?, at(b)?, at(m)?);
        let (first, second) = (pa.dist(pm), pm.dist(pb));
        let across = pa.dist(pb);
        let turns = first.min(second) > 1e-3 && (across * across - first * first - second * second) / (2.0 * first * second) < half_turn;
        if turns || pm.dist(pa.lerp(pb, 0.5)) > chord {
            count.moved.set(count.moved.get() + ts.len() - (k + 1));
            ts.insert(k + 1, m);
        } else {
            k += 1;
        }
    }
    ts.into_iter().map(at).collect()
}

/// The points as bits, or the error as written.
type Bits = std::result::Result<Vec<[u64; 3]>, String>;

fn bits(r: &Result<Vec<Vec3>>) -> Bits {
    match r {
        Ok(points) => Ok(points.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect()),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Both versions on `e`: (old evaluations, old moves, new evaluations, the result). Panics unless
/// they give the same points or error.
fn same(e: &brep::Edge, chord: f64, what: &str) -> (usize, usize, usize, Result<Vec<Vec3>>) {
    let before = Before::default();
    let old = edge_points_before(e, chord, &before);
    POINTS.with(|n| n.set(0));
    let new = edge_points(e, chord);
    let evaluated = POINTS.with(Cell::get);
    assert_eq!(bits(&old), bits(&new), "{what}: chord {chord}, interval {:?}", e.interval);
    (before.evaluations.get(), before.moved.get(), evaluated, new)
}

fn edge(curve: Curve, interval: [f64; 2]) -> brep::Edge {
    brep::Edge { curve, nurbs: None, interval, vertices: [0, 0], tolerance: 0.0, uses: Vec::new() }
}

fn circle(radius: f64) -> Curve {
    Curve::Circle { frame: brep::Frame { origin: [1.0, -2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius }
}

fn ellipse(radii: [f64; 2]) -> Curve {
    Curve::Ellipse { frame: brep::Frame { origin: [0.0, 0.0, 0.0], x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] }, radii }
}

/// A clamped B-spline of `degree` through `points`, knots evenly spaced on [0, 1].
fn spline(degree: usize, points: Vec<[f64; 3]>) -> Curve {
    let inner = points.len() - degree;
    let mut knots = vec![0.0; degree];
    knots.extend((0..=inner).map(|i| i as f64 / inner as f64));
    knots.extend(std::iter::repeat_n(1.0, degree));
    Curve::Spline { knots, points }
}

fn quarter_circle() -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![[20.0, 0.0, 0.0, 1.0], [20.0 * w, 20.0 * w, 0.0, w], [0.0, 20.0, 0.0, 1.0]],
    }
}

/// Fixed-seed numbers in [0, 1).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

#[test]
fn random_edges_give_the_same_points_in_the_same_order() {
    let mut rng = Lcg(28211);
    for case in 0..300 {
        let size = 10f64.powf(rng.range(-5.0, 3.0));
        let point = |rng: &mut Lcg| [rng.range(-size, size), rng.range(-size, size), rng.range(-size, size)];
        let kind = (rng.next() * 6.0) as usize;
        let (curve, interval) = match kind {
            0 => (Curve::Line { start: point(&mut rng), end: point(&mut rng) }, [rng.range(-1.0, 1.0), rng.range(0.0, 2.0)]),
            1 => (circle(size), [rng.range(-7.0, 7.0), rng.range(-7.0, 7.0)]),
            2 => (ellipse([size, size * rng.range(0.01, 1.0)]), [rng.range(-4.0, 4.0), rng.range(-4.0, 4.0)]),
            3 => {
                let degree = 1 + (rng.next() * 3.0) as usize;
                let count = degree + 1 + (rng.next() * 6.0) as usize;
                (spline(degree, (0..count).map(|_| point(&mut rng)).collect()), [rng.range(0.0, 0.5), rng.range(0.5, 1.0)])
            }
            4 => {
                let count = 2 + (rng.next() * 8.0) as usize;
                (Curve::Polyline { points: (0..count).map(|_| point(&mut rng)).collect() }, [rng.range(-1.0, 2.0), rng.range(0.0, count as f64)])
            }
            _ => (quarter_circle(), [rng.range(0.0, 0.5), rng.range(0.5, 1.0)]),
        };
        let chord = match case % 7 {
            0 => (size * 2e-3).max(1e-3),
            1 => size * 1e-4,
            _ => size * 10f64.powf(rng.range(-5.0, 0.0)),
        };
        let (old, _, new, out) = same(&edge(curve, interval), chord, &format!("case {case}, kind {kind}"));
        if let Ok(points) = out {
            // Each step evaluates one midpoint where it used to evaluate three points, and the
            // points are not evaluated again at the end.
            assert_eq!(old, 3 * (new - 2) + points.len(), "case {case}");
        }
    }
}

#[test]
fn edge_cases_give_the_same_points_or_errors() {
    let tau = std::f64::consts::TAU;
    let plane = |v_axis: [f64; 3]| Box::new(Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis });
    // A leader whose fourth piece has no length: the intersection has no point along it.
    let stalled = Curve::SurfaceIntersection {
        surfaces: [plane([0.0, 0.0, 1.0]), plane([0.0, 1.0, 0.0])],
        leader: Box::new(Curve::Polyline {
            points: vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 0.0, 0.0], [4.0, 0.0, 0.0]],
        }),
        tolerance: 1e-7,
    };
    let cases: Vec<(&str, Curve, [f64; 2], f64)> = vec![
        ("line", Curve::Line { start: [0.0; 3], end: [1.0, 2.0, 3.0] }, [0.0, 1.0], 0.01),
        ("line from NaN", Curve::Line { start: [0.0; 3], end: [1.0, 2.0, 3.0] }, [f64::NAN, 1.0], 0.01),
        ("full circle", circle(10.0), [0.0, tau], 0.01),
        ("reversed", circle(10.0), [tau, 0.0], 0.01),
        ("one parameter", circle(10.0), [1.0, 1.0], 0.01),
        ("below a micron", circle(1e-4), [0.0, tau], 1e-9),
        ("chord exactly a midpoint's", circle(1.0), [0.0, std::f64::consts::FRAC_PI_2], 1.0 - std::f64::consts::FRAC_PI_4.cos()),
        ("chord 0", circle(10.0), [0.0, tau], 0.0),
        ("chord below 0: capped", circle(10.0), [0.0, tau], -1.0),
        ("chord NaN", circle(10.0), [0.0, tau], f64::NAN),
        ("chord inf", circle(10.0), [0.0, tau], f64::INFINITY),
        ("start NaN", circle(10.0), [f64::NAN, 1.0], 0.01),
        ("end inf", circle(10.0), [0.0, f64::INFINITY], 0.01),
        ("start -inf", circle(10.0), [f64::NEG_INFINITY, 0.0], 0.01),
        ("midpoint overflows", circle(10.0), [1e308, 1.7e308], 0.01),
        ("huge interval", circle(10.0), [-1e300, 1e300], 0.01),
        ("huge radius", circle(1e300), [0.0, 1.0], 0.01),
        ("NaN radius", circle(f64::NAN), [0.0, 1.0], 0.01),
        ("flat ellipse", ellipse([5.0, 0.0]), [0.0, tau], 0.01),
        ("rational", quarter_circle(), [0.0, 1.0], 1e-4),
        ("zigzag", Curve::Polyline { points: vec![[0.0; 3], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0], [3.0, 1.0, 0.0]] }, [0.0, 3.0], 1e-3),
        ("duplicate points", Curve::Polyline { points: vec![[0.0; 3], [0.0; 3], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]] }, [0.0, 3.0], 1e-3),
        ("spline out of its knots", spline(2, vec![[0.0; 3], [5.0, 5.0, 0.0], [10.0, 0.0, 0.0]]), [-1.0, 2.0], 0.01),
        ("degree 0 spline", Curve::Spline { knots: vec![0.0, 1.0], points: vec![[0.0; 3], [1.0, 0.0, 0.0]] }, [0.0, 1.0], 0.01),
        ("intersection that stalls", stalled, [0.0, 5.0], 0.01),
    ];
    for (what, curve, interval, chord) in cases {
        let _ = same(&edge(curve, interval), chord, what);
    }
    // Errors met after the ends are evaluated, in the middle of the halving, are the old ones.
    let (.., out) = same(&edge(circle(10.0), [1e308, 1.7e308]), 0.01, "midpoint overflows");
    assert!(out.is_err_and(|e| format!("{e:?}").contains("no point at inf")));
    // The cap stops at the same point, and the old one shifted most of the list on every split.
    let (_, moved, _, out) = same(&edge(circle(10.0), [0.0, tau]), -1.0, "capped");
    assert_eq!(out.map(|p| p.len()).ok(), Some(4096));
    assert!(moved > 1_000_000, "{moved}");
}

#[test]
fn each_point_is_evaluated_once_and_each_rejected_midpoint_once() {
    let (old, _, new, out) = same(&edge(circle(50.0), [0.0, std::f64::consts::TAU]), 0.01, "circle");
    let n = out.map(|p| p.len()).unwrap_or_default();
    assert!(n > 100, "{n}");
    // Old: three points a step over 2n - 3 steps, then the n points again.
    assert_eq!(old, 7 * n - 9);
    // New: both ends, then one midpoint a step (n - 2 kept, n - 1 rejected).
    assert_eq!(new, 2 * n - 1);
    assert!(old >= 3 * new, "{old} vs {new}");
}

#[test]
#[ignore = "bench: prints the curve points evaluated before and after"]
fn bench_edge_points_counts() {
    let tau = std::f64::consts::TAU;
    let scenarios: Vec<(&str, Curve, [f64; 2], f64)> = vec![
        ("circle r50, chord 0.2 (100 mm part)", circle(50.0), [0.0, tau], 0.2),
        ("circle r50, chord 0.001", circle(50.0), [0.0, tau], 0.001),
        ("ellipse 80 x 20, chord 0.01", ellipse([80.0, 20.0]), [0.0, tau], 0.01),
        (
            "cubic spline, chord 0.001",
            spline(3, vec![[0.0; 3], [10.0, 30.0, 0.0], [40.0, -20.0, 5.0], [70.0, 10.0, 0.0], [100.0, 0.0, 0.0]]),
            [0.0, 1.0],
            0.001,
        ),
        ("capped (chord below 0)", circle(10.0), [0.0, tau], -1.0),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (what, curve, interval, chord) in scenarios {
        let (old, moved, new, out) = same(&edge(curve, interval), chord, what);
        let n = out.map(|p| p.len()).unwrap_or_default();
        println!("| {what}: curve points ({n} kept) | {old} | {new} | {:.1}x |", old as f64 / new.max(1) as f64);
        println!("| {what}: entries moved by insert | {moved} | 0 | - |");
    }
}
