//! Pieces of curves held between arcs, against points taken densely along them.
use super::*;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// A repeatable run of numbers in 0..1.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn point(&mut self, size: f64) -> Vec2 {
        v(size * (self.next() - 0.5), size * (self.next() - 0.5))
    }
}

/// The curvature of the Bézier piece over `c` at `t`, and its derivative there, by differences.
fn curvature(c: &[Vec2], t: f64) -> f64 {
    let (d1, d2) = (point(&hodograph(c), t), point(&hodograph(&hodograph(c)), t));
    d1.cross(d2) / d1.len().det_powi(3)
}

/// The pieces `hold` cuts the piece over `c` into, each with its control points.
fn cut(
    c: &[Vec2],
    band: f64,
    rounding: f64,
    depth: u32,
    out: &mut Vec<(Vec<Vec2>, ArcBand)>,
) -> Option<()> {
    if let Some(bounds) = ArcBand::of(c, rounding)
        && bounds.band() <= band
    {
        out.push((c.to_vec(), bounds));
        return Some(());
    }
    if depth >= MAX_DEPTH {
        return None;
    }
    let (left, right) = split(c, 0.5);
    cut(&left, band, rounding, depth + 1, out)?;
    cut(&right, band, rounding, depth + 1, out)
}

/// How far to the right of a chord `long` the arc of `sweep` over it is, at `u` along it (0 to `long`):
/// from the circle through its ends, written out apart from the arcs' own maths.
fn arc_offset(long: f64, sweep: f64, u: f64) -> f64 {
    if sweep < 0.0 {
        return -arc_offset(long, -sweep, u);
    }
    if sweep == 0.0 {
        return 0.0;
    }
    let half = 0.5 * long;
    let (s, c) = (0.5 * sweep).det_sin_cos();
    // The centre is to the right by `h`; the arc meets the line square to the chord at `u` once.
    let (h, r, w) = (-half * c / s, half / s, u - half);
    let root = (r * r - w * w).max(0.0).sqrt();
    if h <= 0.0 {
        (half * half - w * w) / (root - h)
    } else {
        h + root
    }
}

/// Whether every point taken along the piece over `c` lies between the arcs of `bounds`, or within
/// `near` of them: square to its chord, no further right than the outer, no further left than the inner.
fn between_bounds(c: &[Vec2], bounds: &ArcBand, near: f64) -> Result<(), String> {
    let (a, b) = (bounds.a, bounds.b);
    let long = a.dist(b);
    let along = (b - a) * (1.0 / long);
    let right = Vec2::new(along.y, -along.x);
    for i in 1..400 {
        let q = point(c, f64::from(i) / 400.0);
        let (u, y) = ((q - a).dot(along), (q - a).dot(right));
        let (outer, inner) = (
            arc_offset(long, bounds.outer, u),
            arc_offset(long, bounds.inner, u),
        );
        if !(-near <= u && u <= long + near && inner - near <= y && y <= outer + near) {
            return Err(format!(
                "{q:?} at {i}/400, {u} along and {y} right, is not between {inner} and {outer}: {bounds:?}"
            ));
        }
    }
    Ok(())
}

/// A cubic piece of a spiral, its curvature rising from end to end; a cubic with an inflection; and
/// one bending most in its middle.
const SPIRAL: [Vec2; 4] = [
    Vec2::new(0.0, 0.0),
    Vec2::new(1.0, 0.0),
    Vec2::new(1.9, 0.15),
    Vec2::new(2.6, 0.6),
];
const INFLECTED: [Vec2; 4] = [
    Vec2::new(0.0, 0.0),
    Vec2::new(1.0, 1.0),
    Vec2::new(2.0, -1.0),
    Vec2::new(3.0, 0.0),
];
const ARCH: [Vec2; 4] = [
    Vec2::new(0.0, 0.0),
    Vec2::new(1.0, 1.0),
    Vec2::new(2.0, 1.0),
    Vec2::new(3.0, 0.0),
];

#[test]
fn a_spiral_is_certified_and_an_inflection_or_a_peak_of_curvature_is_not() {
    let sampled = |c: &[Vec2]| {
        (0..=1000)
            .map(|i| curvature(c, f64::from(i) / 1000.0))
            .collect::<Vec<_>>()
    };
    // Sampled, the spiral's curvature is of one sign and only rises.
    let k = sampled(&SPIRAL);
    assert!(k.iter().all(|x| *x > 0.0) && k.windows(2).all(|w| w[1] > w[0]));
    assert_eq!(spiral(&SPIRAL), Some((1.0, 1.0)));
    // Run the other way, it bends the other way and less and less.
    let back: Vec<Vec2> = SPIRAL.iter().rev().copied().collect();
    assert_eq!(spiral(&back), Some((-1.0, 1.0)));
    // A piece with an inflection, or with its curvature at its most inside it, is never one.
    assert_eq!(spiral(&INFLECTED), None);
    assert_eq!(spiral(&ARCH), None);
    // Cut into pieces, the arch is certified on all but those next to its middle, where its curvature
    // peaks (by symmetry, at one half); those are held by their control points' hull.
    let mut pieces = Vec::new();
    cut(&ARCH, 1e-6, 0.0, 0, &mut pieces).unwrap();
    let middle =
        |c: &[Vec2]| (c[0].x - 1.5).abs() < 1e-12 || (c[c.len() - 1].x - 1.5).abs() < 1e-12;
    for (c, _) in &pieces {
        assert_eq!(spiral(c).is_some(), !middle(c), "{c:?}");
    }
    assert_eq!(pieces.iter().filter(|(c, _)| middle(c)).count(), 2);
    // The inflected one is certified nowhere near its inflection, at one half.
    let mut pieces = Vec::new();
    cut(&INFLECTED, 1e-6, 0.0, 0, &mut pieces).unwrap();
    for (c, _) in &pieces {
        let (lo, hi) = (c[0].x.min(c[3].x), c[0].x.max(c[3].x));
        assert!(
            !(spiral(c).is_some() && lo < 1.5 + 1e-9 && hi > 1.5 - 1e-9),
            "{c:?}"
        );
    }
}

/// Wherever the certificate passes, the curvature sampled densely has the signs it gives: sixteenths
/// of random cubics and quintics.
#[test]
fn the_certificate_holds_of_the_sampled_curvature() {
    let mut numbers = Numbers(0x2545_F491_4F6C_DD1D);
    let (mut passed, mut failed) = (0, 0);
    for n in 0..4000 {
        let degree = if n % 4 == 0 { 5 } else { 3 };
        let whole: Vec<Vec2> = (0..=degree).map(|_| numbers.point(10.0)).collect();
        let k = f64::from(n % 16);
        let c = part(&whole, k / 16.0, (k + 1.0) / 16.0);
        let Some((sk, sm)) = spiral(&c) else {
            failed += 1;
            continue;
        };
        passed += 1;
        let k: Vec<f64> = (0..=2000)
            .map(|i| curvature(&c, f64::from(i) / 2000.0))
            .collect();
        assert!(k.iter().all(|x| x * sk > 0.0), "{c:?}");
        // Rising (or falling) along the parameter: its absolute value too where the signs agree.
        assert!(
            k.windows(2)
                .all(|w| (w[1] - w[0]) * sm > -1e-12 * w[0].abs()),
            "{c:?}"
        );
    }
    assert!(passed > 1000 && failed > 100, "{passed} {failed}");
}

/// Dense points of random curves lie between the bounds of the pieces they are cut into, for curves
/// near and far from the origin, nearly straight ones, tight curls and pieces of higher degree; the
/// pieces chain from end to end, and their bounds are no further apart than asked.
#[test]
fn curves_lie_between_their_bounds() {
    let mut numbers = Numbers(0x9E37_79B9_7F4A_7C15);
    let mut checked = 0;
    for n in 0..600 {
        let far = if n % 3 == 0 {
            v(1e4, -3e4)
        } else {
            v(0.0, 0.0)
        };
        let c: Vec<Vec2> = match n % 5 {
            // Nearly straight: the control points a hair off a line.
            0 => (0..4)
                .map(|i| far + v(f64::from(i) * 3.0, 1e-9 * (numbers.next() - 0.5)))
                .collect(),
            // A tight curl.
            1 => [v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)]
                .iter()
                .map(|p| far + *p * (0.01 + numbers.next()))
                .collect(),
            // A quintic.
            2 => (0..6).map(|_| far + numbers.point(20.0)).collect(),
            _ => (0..4).map(|_| far + numbers.point(20.0)).collect(),
        };
        // (A curve that comes back to its start, or stops, is no wall.)
        if (1..20).any(|i| point(&hodograph(&c), f64::from(i) / 20.0).len() < 1e-3) {
            continue;
        }
        let rounding = 64.0 * ROUND * (far.len() + 20.0 + WIDEST);
        let band = 1e-5;
        let mut pieces = Vec::new();
        if cut(&c, band, rounding, 0, &mut pieces).is_none() {
            continue;
        }
        checked += 1;
        assert_eq!(pieces[0].1.a, c[0]);
        assert_eq!(pieces[pieces.len() - 1].1.b, c[c.len() - 1]);
        for (k, (piece, bounds)) in pieces.iter().enumerate() {
            assert!(bounds.band() <= band);
            if let Some((next, _)) = pieces.get(k + 1) {
                assert_eq!(piece[piece.len() - 1], next[0]);
            }
            let near = 1e-12 * (1.0 + far.len());
            between_bounds(piece, bounds, near)
                .unwrap_or_else(|e| panic!("curve {n} piece {k}: {e}"));
        }
    }
    assert!(checked > 400, "{checked}");
}

/// Both arcs of a band pass through its two ends, so it holds each.
#[test]
fn a_band_holds_its_own_ends() {
    let bounds = ArcBand::of(&SPIRAL, 0.0).unwrap();
    assert!(
        bounds.holds(bounds.a) && bounds.holds(bounds.b),
        "{bounds:?}"
    );
    let flat = ArcBand {
        a: v(0.0, 0.0),
        b: v(1.0, 0.0),
        outer: 0.1,
        inner: -0.1,
    };
    assert!(flat.holds(flat.a) && flat.holds(flat.b));
    assert!(flat.holds(v(0.5, 0.0)) && !flat.holds(v(0.5, 1.0)));
}

/// A piece so short that the margin for rounding would turn its arcs a whole turn or more is not held
/// at all: no arc turns that far, and the width worked out for such sweeps is no bound.
#[test]
fn a_piece_too_short_for_its_margin_is_refused() {
    let long = 1.930_007_7e-8;
    let c = [v(0.0, 0.0), v(0.5 * long, 0.0), v(long, 0.0)];
    let rounding = 64.0 * ROUND * WIDEST;
    let mut out = Vec::new();
    let held = hold(&c, 1e-3, rounding, 0, MAX_PIECES, &mut out);
    assert!(held.is_none(), "{out:?}");
}

/// The second derivative's coefficients are within their rounding of the exact ones where the first
/// derivative's are rounded and nearly cancel: here the exact first is 6 units of 2^-50 (the points'
/// second difference of one unit, times 3 and 2), worked out as 4.
#[test]
fn the_second_derivative_carries_the_rounding_of_the_first() {
    let u = 1.0 / (1u64 << 50) as f64;
    let c = [
        v(-(4.0 + u), 0.0),
        v(0.0, 0.0),
        v(4.0 + 2.0 * u, 0.0),
        v(8.0 + 4.0 * u, 0.0),
    ];
    let [_, _, x2, _] = derivatives(&c);
    assert_eq!(x2.c, [4.0 * u, 0.0]);
    for ((x, e), exact) in x2.c.iter().zip(&x2.e).zip([6.0 * u, 0.0]) {
        assert!((x - exact).abs() <= *e, "{x} for {exact}, within {e}");
    }
}
