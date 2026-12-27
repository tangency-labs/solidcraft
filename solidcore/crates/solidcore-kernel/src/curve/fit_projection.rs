//! Exact planar fit-spline conversion and certified line-image extents.
//!
//! Upstream: none; SolidCraft's natural and cyclic interpolation and projection construction.
//! References: Piegl & Tiller, *The NURBS Book*, §§1.4, 5.2 (convex hulls and knot insertion).
//! Deviations: compact chord-knot controls are accepted only after a whole-Bézier coefficient
//! certificate; ill-conditioned joins retain the defining Bézier spans. Extent subdivision has
//! an explicit depth bound of 48 and a caller work budget; no input-dependent recursion.

use crate::math::det;
use crate::math::Vec2;
use crate::prism::read::PlanarSpline;
use crate::{Result, SolidError};

const OP: &str = "curve::fit_projection";
const MAX_DEGREE: usize = 9;
const MAX_CONTROLS: usize = 16_384;
const MAX_WEIGHT_RATIO: f64 = 1e12;

fn bad<T>(reason: &'static str) -> Result<T> {
    Err(SolidError::invalid_input(OP, reason))
}
fn at<T: Copy>(v: &[T], i: usize) -> Result<T> {
    v.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP, "inconsistent spline arrays"))
}
fn put<T>(v: &mut [T], i: usize, value: T) -> Result<()> {
    *v.get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(OP, "inconsistent spline arrays"))? = value;
    Ok(())
}
fn finite(p: &Vec2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}
fn bounded(p: &Vec2) -> bool {
    finite(p) && p.x.abs() < 1e9 && p.y.abs() < 1e9
}
// The legacy kernel Vec2 division intentionally suppresses small divisors. Interpolation
// needs component division, and hypot preserves the defining app curve at extreme scales.
fn divided(p: Vec2, d: f64) -> Vec2 {
    Vec2::new(p.x / d, p.y / d)
}
fn distance(a: Vec2, b: Vec2) -> f64 {
    let d = a - b;
    det::hypot(d.x, d.y)
}
fn lerp(a: Vec2, b: Vec2, t: f64) -> Vec2 {
    a + (b - a) * t
}

/// Check a clamped polynomial or positive-weight rational spline's explicit metadata.
/// The degree is at most nine and no more than `limit` controls are accepted.
pub fn check_control(
    n: usize,
    degree: usize,
    knots: &[f64],
    weights: &[f64],
    limit: usize,
) -> Result<()> {
    if !(1..=MAX_DEGREE).contains(&degree) || n <= degree || n > limit || limit > MAX_CONTROLS {
        return bad(
            "a clamped spline needs more controls than its degree and a bounded control count",
        );
    }
    if knots.len() != n + degree + 1
        || knots.iter().any(|v| !v.is_finite())
        || knots.windows(2).any(|w| matches!(w,[a,b] if b<a))
    {
        return bad("invalid clamped knot count or order");
    }
    let (lo, hi) = (at(knots, degree)?, at(knots, n)?);
    let span = hi - lo;
    if span <= 0.0
        || !span.is_finite()
        || knots.iter().take(degree + 1).any(|k| *k != lo)
        || knots.iter().skip(n).any(|k| *k != hi)
    {
        return bad("the spline knots must clamp a finite nonempty domain");
    }
    let mut run = 0;
    for (i, x) in knots.iter().enumerate().take(n).skip(degree + 1) {
        run = if knots.get(i - 1) == Some(x) {
            run + 1
        } else {
            1
        };
        if *x == lo || *x == hi || run > degree {
            return bad("an interior knot repeats too often");
        }
    }
    if !weights.is_empty() {
        if weights.len() != n || weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
            return bad("one finite positive weight is needed per control");
        }
        let (min, max) = weights
            .iter()
            .fold((f64::INFINITY, 0.0_f64), |(a, b), w| (a.min(*w), b.max(*w)));
        if max / min > MAX_WEIGHT_RATIO {
            return bad("the control weights differ too much");
        }
    }
    Ok(())
}

/// The effective degree and clamped uniform knots of an implicit control spline.
/// A requested degree above the number of controls uses the largest available degree.
pub fn uniform_knots(n: usize, degree: usize) -> Result<(usize, Vec<f64>)> {
    if !(2..=MAX_CONTROLS).contains(&n) || !(1..=MAX_DEGREE).contains(&degree) {
        return bad("invalid control count or requested degree");
    }
    let d = degree.min(n - 1);
    let spans = n - d;
    let mut knots = vec![0.0; d + 1];
    knots.extend((1..spans).map(|i| i as f64 / spans as f64));
    knots.extend(std::iter::repeat_n(1.0, d + 1));
    Ok((d, knots))
}

/// Natural cubic interpolation's Hermite spans, with chord-length parameters.
/// This preserves the original interpolation's operation order and natural end conditions.
pub fn natural_spans(p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>> {
    let n = p.len();
    if n < 2 {
        return Ok(Vec::new());
    }
    if n > MAX_CONTROLS || p.iter().any(|p| !finite(p)) {
        return bad("invalid fit points");
    }
    let h: Vec<f64> = p
        .windows(2)
        .map(|w| match w {
            [a, b] => distance(*a, *b).max(1e-9),
            _ => 0.0,
        })
        .collect();
    if h.iter().any(|v| !v.is_finite()) {
        return bad("fit chord lengths are not finite");
    }
    if n == 2 {
        let a = at(p, 0)?;
        let b = at(p, 1)?;
        let d = b - a;
        return Ok(vec![(a, b, d, d)]);
    }
    let m = n - 2;
    let mut diag: Vec<f64> = (0..m).map(|_| 0.0).collect();
    let mut up = diag.clone();
    let mut low = diag.clone();
    let mut rhs: Vec<Vec2> = (0..m).map(|_| Vec2::ZERO).collect();
    for i in 0..m {
        let (h0, h1) = (at(&h, i)?, at(&h, i + 1)?);
        put(&mut diag, i, 2.0 * (h0 + h1))?;
        put(&mut low, i, h0)?;
        put(&mut up, i, h1)?;
        put(
            &mut rhs,
            i,
            (divided(at(p, i + 2)? - at(p, i + 1)?, h1) - divided(at(p, i + 1)? - at(p, i)?, h0))
                * 6.0,
        )?;
    }
    for i in 1..m {
        let w = at(&low, i)? / at(&diag, i - 1)?;
        let d = at(&diag, i)? - w * at(&up, i - 1)?;
        put(&mut diag, i, d)?;
        let r = at(&rhs, i)? - at(&rhs, i - 1)? * w;
        put(&mut rhs, i, r)?;
    }
    let mut sol: Vec<Vec2> = (0..m).map(|_| Vec2::ZERO).collect();
    for i in (0..m).rev() {
        let next = if i + 1 < m {
            at(&sol, i + 1)? * at(&up, i)?
        } else {
            Vec2::ZERO
        };
        put(&mut sol, i, divided(at(&rhs, i)? - next, at(&diag, i)?))?;
    }
    let mm = |i: usize| {
        if i == 0 || i == n - 1 {
            Ok(Vec2::ZERO)
        } else {
            at(&sol, i - 1)
        }
    };
    (0..n - 1)
        .map(|i| {
            let hi = at(&h, i)?;
            let a = at(p, i)?;
            let b = at(p, i + 1)?;
            let slope = divided(b - a, hi);
            let d0 = slope - (mm(i)? * 2.0 + mm(i + 1)?) * (hi / 6.0);
            let d1 = slope + (mm(i)? + mm(i + 1)? * 2.0) * (hi / 6.0);
            Ok((a, b, d0 * hi, d1 * hi))
        })
        .collect()
}

/// Check cyclic interpolation's exact closing sample and regular bounded chords.
pub fn check_periodic(points: &[Vec2]) -> Result<()> {
    if points.len() < 4
        || points.len() > MAX_CONTROLS
        || points.first() != points.last()
        || points.iter().any(|p| !bounded(p))
        || points.windows(2).any(|p| match p {
            [a, b] => {
                let h = distance(*a, *b);
                !h.is_finite() || h <= 1e-9
            }
            _ => true,
        })
    {
        return bad(
            "periodic fit needs three distinct cyclic samples, exact closure, and regular bounded chords",
        );
    }
    let mut distinct = Vec::new();
    for p in points {
        if !distinct.contains(p) {
            distinct.push(*p);
        }
        if distinct.len() == 3 {
            return Ok(());
        }
    }
    bad("periodic fit needs three distinct samples")
}

/// Interpolate a closed C2 curve using the source chord-length parameter.
fn cyclic_beziers(points: &[Vec2]) -> Result<Vec<[Vec2; 4]>> {
    check_periodic(points)?;
    let n = points.len() - 1;
    let h: Vec<f64> = points
        .windows(2)
        .map(|p| match p {
            [a, b] => distance(*a, *b),
            _ => 0.0,
        })
        .collect();
    let previous = |i: usize| if i == 0 { n - 1 } else { i - 1 };
    let mut diagonal = Vec::new();
    let mut rhs = Vec::new();
    for i in 0..n {
        let j = previous(i);
        let a = at(&h, j)?;
        let b = at(&h, i)?;
        diagonal.push(2.0 * (a + b));
        rhs.push(
            (divided(at(points, i + 1)? - at(points, i)?, b)
                - divided(at(points, i)? - at(points, j)?, a))
                * 6.0,
        );
    }
    let corner = at(&h, n - 1)?;
    let gamma = -at(&diagonal, 0)?;
    let d0 = at(&diagonal, 0)? - gamma;
    put(&mut diagonal, 0, d0)?;
    let dn = at(&diagonal, n - 1)? - corner * corner / gamma;
    put(&mut diagonal, n - 1, dn)?;
    let solve = |mut rhs: Vec<Vec2>| -> Result<Vec<Vec2>> {
        let mut diagonal = diagonal.clone();
        for i in 1..n {
            let j = previous(i - 1);
            let d = at(&diagonal, i - 1)?;
            if !d.is_finite() || d.abs() < 1e-12 * (at(&h, i - 1)? + at(&h, j)?) {
                return bad("cyclic interpolation has an ill-conditioned pivot");
            }
            let factor = at(&h, i - 1)? / d;
            let d = at(&diagonal, i)? - factor * at(&h, i - 1)?;
            put(&mut diagonal, i, d)?;
            let r = at(&rhs, i)? - at(&rhs, i - 1)? * factor;
            put(&mut rhs, i, r)?;
        }
        for i in (0..n).rev() {
            let d = at(&diagonal, i)?;
            if !d.is_finite() || d.abs() < 1e-12 * (at(&h, i)? + at(&h, previous(i))?) {
                return bad("cyclic interpolation has an ill-conditioned pivot");
            }
            let next = rhs.get(i + 1).copied().unwrap_or_default() * at(&h, i)?;
            let r = divided(at(&rhs, i)? - next, d);
            if !finite(&r) {
                return bad("cyclic interpolation overflow");
            }
            put(&mut rhs, i, r)?;
        }
        Ok(rhs)
    };
    let mut second = solve(rhs)?;
    let mut correction_rhs: Vec<Vec2> = (0..n).map(|_| Vec2::ZERO).collect();
    put(&mut correction_rhs, 0, Vec2::new(gamma, 0.0))?;
    put(&mut correction_rhs, n - 1, Vec2::new(corner, 0.0))?;
    let correction = solve(correction_rhs)?;
    let denominator = 1.0 + at(&correction, 0)?.x + corner * at(&correction, n - 1)?.x / gamma;
    if !denominator.is_finite() || denominator.abs() <= 1e-12 {
        return bad("cyclic interpolation correction is singular");
    }
    let factor = divided(
        at(&second, 0)? + at(&second, n - 1)? * (corner / gamma),
        denominator,
    );
    for (value, correction) in second.iter_mut().zip(&correction) {
        *value -= factor * correction.x;
    }
    (0..n)
        .map(|i| {
            let next = if i + 1 == n { 0 } else { i + 1 };
            let a = at(points, i)?;
            let b = at(points, i + 1)?;
            let chord = b - a;
            let hi = at(&h, i)?;
            let t0 = chord - (at(&second, i)? * 2.0 + at(&second, next)?) * (hi * hi / 6.0);
            let t1 = chord + (at(&second, i)? + at(&second, next)? * 2.0) * (hi * hi / 6.0);
            let cubic = [a, a + divided(t0, 3.0), b - divided(t1, 3.0), b];
            if cubic.iter().any(|p| !bounded(p)) {
                return bad("cyclic interpolation controls are out of range");
            }
            Ok(cubic)
        })
        .collect()
}

/// The exact cubic Bézier pieces of natural or cyclic chord-length interpolation.
pub fn fit_beziers(points: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>> {
    if periodic {
        cyclic_beziers(points)
    } else {
        Ok(natural_spans(points)?
            .into_iter()
            .map(|(a, b, t0, t1)| [a, a + divided(t0, 3.0), b - divided(t1, 3.0), b])
            .collect())
    }
}

/// Exact control splines of a fit curve, split to `limit` controls per entity.
/// Compact open curves use cumulative chord parameters; the geometric locus is unchanged.
pub fn fit_splines(points: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<PlanarSpline>> {
    if !(2..=MAX_CONTROLS).contains(&points.len())
        || points.iter().any(|p| !finite(p))
        || !(4..=MAX_CONTROLS).contains(&limit)
    {
        return bad("fit points and the control budget must be finite and bounded");
    }
    let h: Vec<f64> = points
        .windows(2)
        .map(|p| match p {
            [a, b] => distance(*a, *b).max(1e-9),
            _ => 0.0,
        })
        .collect();
    if h.iter().any(|h| !h.is_finite()) {
        return bad("fit chord lengths are not finite");
    }
    let spans = fit_beziers(points, periodic)?;
    if spans.len() != h.len() || spans.iter().flatten().any(|p| !finite(p)) {
        return bad("fit spans cannot be represented accurately");
    }
    let mut out = Vec::new();
    for (spans, h) in spans.chunks(limit - 3).zip(h.chunks(limit - 3)) {
        if let Some(compact) = compact_fit(spans, h)? {
            out.push(compact);
            continue;
        }
        for spans in spans.chunks((limit - 1) / 3) {
            let mut controls = Vec::new();
            let mut knots = vec![0.0; 4];
            for (i, [a, b, c, d]) in spans.iter().enumerate() {
                if i == 0 {
                    controls.push(*a);
                }
                controls.extend([*b, *c, *d]);
                knots.extend(std::iter::repeat_n(
                    (i + 1) as f64,
                    if i + 1 == spans.len() { 4 } else { 3 },
                ));
            }
            check_control(controls.len(), 3, &knots, &[], limit)?;
            out.push(PlanarSpline {
                degree: 3,
                knots,
                points: controls,
                weights: Vec::new(),
            });
        }
    }
    Ok(out)
}

/// Compact C2 spans on chord knots only when their reconstructed coefficients certify the roundoff bound.
fn compact_fit(spans: &[[Vec2; 4]], h: &[f64]) -> Result<Option<PlanarSpline>> {
    let (Some(first), Some(last)) = (spans.first(), spans.last()) else {
        return Ok(None);
    };
    let [first_a, first_b, _, _] = *first;
    let [_, _, last_c, last_d] = *last;
    let mut knots = vec![0.0; 4];
    let mut widths = Vec::new();
    let mut t = 0.0;
    for (i, length) in h.iter().enumerate() {
        let next = t + length;
        if next <= t || !next.is_finite() {
            return Ok(None);
        }
        widths.push(next - t);
        t = next;
        knots.extend(std::iter::repeat_n(t, if i + 1 == h.len() { 4 } else { 1 }));
    }
    let mut controls = vec![first_a, first_b];
    for (pair, h) in spans.windows(2).zip(widths.windows(2)) {
        let ([left, right], [h0, h1]) = (pair, h) else {
            return bad("inconsistent compact fit spans");
        };
        let ([_, lb, lc, _], [_, rb, rc, _]) = (*left, *right);
        // Extrapolate the cubic blossom from the longer span: its coefficient is at most one.
        let (b, c, ratio) = if h1 >= h0 {
            (rb, rc, h0 / h1)
        } else {
            (lc, lb, h1 / h0)
        };
        controls.push(b + (b - c) * ratio);
    }
    controls.extend([last_c, last_d]);
    if check_control(controls.len(), 3, &knots, &[], MAX_CONTROLS).is_err() {
        return Ok(None);
    }
    // Bézier coefficient differences bound the entire curve by the convex-hull property.
    let inner: Vec<[Vec2; 2]> = widths
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let a = i
                .checked_sub(1)
                .and_then(|j| widths.get(j))
                .copied()
                .unwrap_or(0.0);
            let c = widths.get(i + 1).copied().unwrap_or(0.0);
            let sum = a + b + c;
            Ok([
                lerp(at(&controls, i + 1)?, at(&controls, i + 2)?, a / sum),
                lerp(at(&controls, i + 2)?, at(&controls, i + 1)?, c / sum),
            ])
        })
        .collect::<Result<_>>()?;
    let scale = spans
        .iter()
        .flatten()
        .fold(1.0_f64, |s, p| s.max(p.x.abs()).max(p.y.abs()));
    let tolerance = scale * f64::EPSILON * 128.0;
    for (i, expected) in spans.iter().enumerate() {
        let [b, c] = at(&inner, i)?;
        let a = if i == 0 {
            first_a
        } else {
            let [_, previous_c] = at(&inner, i - 1)?;
            lerp(
                previous_c,
                b,
                at(&widths, i - 1)? / (at(&widths, i - 1)? + at(&widths, i)?),
            )
        };
        let d = if i + 1 == spans.len() {
            last_d
        } else {
            let [next_b, _] = at(&inner, i + 1)?;
            lerp(
                c,
                next_b,
                at(&widths, i)? / (at(&widths, i)? + at(&widths, i + 1)?),
            )
        };
        if [a, b, c, d]
            .iter()
            .zip(expected)
            .any(|(a, b)| distance(*a, *b) > tolerance || !finite(a))
        {
            return Ok(None);
        }
    }
    Ok(Some(PlanarSpline {
        degree: 3,
        knots,
        points: controls,
        weights: Vec::new(),
    }))
}

/// Homogeneous controls with a shared weight normalization, avoiding meaningless weight scale
/// overflow while preserving the represented curve. The caller validates metadata first.
pub fn homogeneous_controls(points: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>> {
    if (!weights.is_empty() && weights.len() != points.len())
        || points.iter().any(|p| !finite(p))
        || weights.iter().any(|w| !w.is_finite() || *w <= 0.0)
    {
        return bad("invalid points or weights");
    }
    let max = weights.iter().copied().reduce(f64::max).unwrap_or(1.0);
    Ok(points
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let w = weights.get(i).copied().unwrap_or(1.0) / max;
            [q.x * w, q.y * w, 0.0, w]
        })
        .collect())
}

/// A point or the complete line interval when every positive-weight control lies on one line
/// within the affine-map roundoff budget. `None` retains a genuinely planar curve.
pub fn linear_image(
    p: &[Vec2],
    degree: usize,
    knots: &[f64],
    weights: &[f64],
    roundoff: f64,
) -> Result<Option<[Vec2; 2]>> {
    check_control(p.len(), degree, knots, weights, MAX_CONTROLS)?;
    if !roundoff.is_finite() || roundoff < 0.0 || p.iter().any(|p| !finite(p)) {
        return bad("invalid projected controls or roundoff budget");
    }
    let origin = at(p, 0)?;
    let far = p
        .iter()
        .copied()
        .max_by(|a, b| distance(*a, origin).total_cmp(&distance(*b, origin)))
        .unwrap_or(origin);
    if distance(far, origin) <= roundoff {
        return Ok(Some([origin; 2]));
    }
    let length = distance(far, origin);
    if !length.is_finite() || length <= 0.0 {
        return bad("invalid projected direction");
    }
    let axis = divided(far - origin, length);
    if p.iter().any(|p| {
        let d = *p - origin;
        (axis.x * d.y - axis.y * d.x).abs() > roundoff
    }) {
        return Ok(None);
    }
    let scalar: Vec<_> = p
        .iter()
        .map(|p| Vec2::new((*p - origin).dot(axis), 0.0))
        .collect();
    let scale = scalar.iter().fold(1.0_f64, |s, p| s.max(p.x.abs()));
    let accuracy = (scale * f64::EPSILON * 8192.0).max(1e-10);
    let controls = homogeneous_controls(&scalar, weights)?;
    let spans = crate::curve::spline_projection::bezier_spans(degree, knots, &controls)?;
    let mut work = (64 * spans.len() + 4096) * (degree + 1).pow(2);
    let mut range = [f64::INFINITY, f64::NEG_INFINITY];
    for span in spans {
        let r = bezier_scalar_range(&span, accuracy, &mut work)?;
        let [lo, hi] = r;
        let [oldlo, oldhi] = range;
        range = [oldlo.min(lo), oldhi.max(hi)];
    }
    let [lo, hi] = range;
    // One additional accuracy allowance covers scalar mapping and positive-weight extraction.
    Ok(Some([
        origin + axis * (lo - accuracy),
        origin + axis * (hi + accuracy),
    ]))
}

// Adjacent binary64 values, including signed zero, subnormals and infinities.
// These bit operations retain the kernel's Rust 1.85 minimum supported version.
fn next_up(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY {
        x
    } else if x == 0.0 {
        f64::from_bits(1)
    } else if x > 0.0 {
        f64::from_bits(x.to_bits() + 1)
    } else {
        f64::from_bits(x.to_bits() - 1)
    }
}

fn next_down(x: f64) -> f64 {
    -next_up(-x)
}

/// Directed outer bounds for x/w on a positive-weight rational Bézier span. Each bound is
/// within `tolerance` of an attained value. Exhausting depth or work returns a refusal.
pub fn bezier_scalar_range(
    ctrl: &[[f64; 4]],
    tolerance: f64,
    work: &mut usize,
) -> Result<[f64; 2]> {
    type Bound = [[f64; 2]; 2];
    if !(2..=MAX_DEGREE + 1).contains(&ctrl.len())
        || !tolerance.is_finite()
        || tolerance <= 0.0
        || ctrl.iter().any(|p| {
            let [x, y, z, w] = *p;
            !x.is_finite()
                || !y.is_finite()
                || !z.is_finite()
                || !w.is_finite()
                || w <= 0.0
                || !(x / w).is_finite()
        })
    {
        return bad("scalar range needs finite controls, positive weights and tolerance");
    }
    let value = |p: &Bound| -> Result<[f64; 2]> {
        let [[x0, x1], [w0, w1]] = *p;
        if w0 <= 0.0 {
            return bad("scalar range weight lost numerical precision");
        }
        let values = [x0 / w0, x0 / w1, x1 / w0, x1 / w1];
        let lo = next_down(values.iter().copied().fold(f64::INFINITY, f64::min));
        let hi = next_up(values.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        if !(lo.is_finite() && hi.is_finite()) {
            return bad("scalar range overflow");
        }
        Ok([lo, hi])
    };
    let initial: Vec<Bound> = ctrl
        .iter()
        .map(|p| {
            let [x, _, _, w] = *p;
            [[x, x], [w, w]]
        })
        .collect();
    let mut stack = vec![(initial, 0usize)];
    let mut inner = [f64::INFINITY, f64::NEG_INFINITY];
    let mut outer = inner;
    while let Some((points, depth)) = stack.pop() {
        let ranges = points.iter().map(&value).collect::<Result<Vec<_>>>()?;
        let [f0, f1] = ranges
            .first()
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "empty scalar span"))?;
        let [l0, l1] = ranges
            .last()
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "empty scalar span"))?;
        let [i0, i1] = inner;
        inner = [i0.min(f1).min(l1), i1.max(f0).max(l0)];
        let hull = ranges
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[r0, r1], [q0, q1]| {
                [r0.min(*q0), r1.max(*q1)]
            });
        let [h0, h1] = hull;
        let [i0, i1] = inner;
        if h0 >= i0 - tolerance && h1 <= i1 + tolerance {
            let [o0, o1] = outer;
            outer = [o0.min(h0), o1.max(h1)];
            continue;
        }
        let cost = points.len() * points.len();
        if depth >= 48 || *work < cost {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason:
                    "could not certify the projected spline extent within the precision/work limit",
            });
        }
        *work -= cost;
        let mut level = points;
        let mut left = Vec::new();
        let mut right = Vec::new();
        while let (Some(a), Some(b)) = (level.first(), level.last()) {
            left.push(*a);
            right.push(*b);
            level = level
                .windows(2)
                .map(|p| match p {
                    [a, b] => {
                        let [[a00, a01], [a10, a11]] = *a;
                        let [[b00, b01], [b10, b11]] = *b;
                        let midpoint = |lo0: f64, hi0: f64, lo1: f64, hi1: f64| {
                            [
                                next_down(next_down(lo0 * 0.5) + next_down(lo1 * 0.5)),
                                next_up(next_up(hi0 * 0.5) + next_up(hi1 * 0.5)),
                            ]
                        };
                        [midpoint(a00, a01, b00, b01), midpoint(a10, a11, b10, b11)]
                    }
                    _ => [[0.0; 2]; 2],
                })
                .collect();
        }
        right.reverse();
        stack.push((right, depth + 1));
        stack.push((left, depth + 1));
    }
    Ok(outer)
}

/// Reverse explicit spline metadata by reflecting the knot domain about zero (the neutral
/// `solidcore-nurbs`', moved there unchanged).
pub use solidcore_nurbs::reversed_metadata;

/// Maximum number of active control points per planar B-spline span (`MAX_DEGREE + 1`).
pub const MAX_BSPLINE_COLS: usize = MAX_DEGREE + 1;

/// Exact closest-point result on a non-rational planar B-spline, including the active control
/// point indices, basis weights, and unit left normal for envelope-theorem derivatives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BsplineClosest {
    /// Signed distance to the curve (positive on the left of its tangent).
    pub signed_dist: f64,
    /// Unit left normal at the closest point, or zero when the tangent is degenerate.
    pub normal: Vec2,
    /// Effective spline degree (`1..=MAX_DEGREE`).
    pub degree: usize,
    /// Control-point indices active on the winning knot span (`0..=degree` are populated).
    pub cp_indices: [usize; MAX_BSPLINE_COLS],
    /// Cox–de Boor basis weights for `cp_indices` at the closest parameter (`0..=degree`).
    pub basis: [f64; MAX_BSPLINE_COLS],
    /// Whether the closest point is interior, C1-smooth, orthogonal, non-degenerate, and
    /// unambiguous so the envelope-theorem gradient applies directly.
    pub analytic_grad_ok: bool,
}

/// Exact squared distance from `q` to the axis-aligned bounding box of `pts` (a guaranteed lower
/// bound on `min_t |q - C(t)|^2` for any curve lying in the convex hull of `pts`).
#[must_use]
pub fn points_aabb_dist2(pts: &[Vec2], q: Vec2) -> f64 {
    let Some(first) = pts.first().copied() else {
        return 0.0;
    };
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for &p in pts.iter().skip(1) {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let dx = if q.x < min_x {
        min_x - q.x
    } else if q.x > max_x {
        q.x - max_x
    } else {
        0.0
    };
    let dy = if q.y < min_y {
        min_y - q.y
    } else if q.y > max_y {
        q.y - max_y
    } else {
        0.0
    };
    dx * dx + dy * dy
}

fn dot2(a: Vec2, b: Vec2) -> f64 {
    a.x * b.x + a.y * b.y
}

fn cross2(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Basis functions `N[0..=k]`, first derivatives `dN[0..=k]`, and second derivatives `ddN[0..=k]`
/// at parameter `u` inside knot span `[knot(s), knot(s + 1)]` (Piegl & Tiller, Algorithm A2.3).
fn bspline_basis_ders2(
    s: usize,
    k: usize,
    u: f64,
    knot: &dyn Fn(usize) -> f64,
) -> Option<(
    [f64; MAX_BSPLINE_COLS],
    [f64; MAX_BSPLINE_COLS],
    [f64; MAX_BSPLINE_COLS],
)> {
    if k == 0 || k > MAX_DEGREE || !u.is_finite() {
        return None;
    }
    let mut ndu = [[0.0_f64; MAX_BSPLINE_COLS]; MAX_BSPLINE_COLS];
    let mut left = [0.0_f64; MAX_BSPLINE_COLS];
    let mut right = [0.0_f64; MAX_BSPLINE_COLS];
    *ndu.get_mut(0)?.get_mut(0)? = 1.0;
    for j in 1..=k {
        let ku_l = knot(s.checked_add(1)?.checked_sub(j)?);
        let ku_r = knot(s.checked_add(j)?);
        *left.get_mut(j)? = u - ku_l;
        *right.get_mut(j)? = ku_r - u;
        let mut saved = 0.0;
        for r in 0..j {
            let denom = *right.get(r + 1)? + *left.get(j - r)?;
            if denom == 0.0 || !denom.is_finite() {
                return None;
            }
            *ndu.get_mut(j)?.get_mut(r)? = denom;
            let temp = *ndu.get(r)?.get(j - 1)? / denom;
            if !temp.is_finite() {
                return None;
            }
            *ndu.get_mut(r)?.get_mut(j)? = saved + *right.get(r + 1)? * temp;
            saved = *left.get(j - r)? * temp;
        }
        *ndu.get_mut(j)?.get_mut(j)? = saved;
    }
    let mut ders = [[0.0_f64; MAX_BSPLINE_COLS]; 3];
    for j in 0..=k {
        *ders.get_mut(0)?.get_mut(j)? = *ndu.get(j)?.get(k)?;
    }
    let max_d = k.min(2);
    let mut a = [[0.0_f64; MAX_BSPLINE_COLS]; 2];
    for r in 0..=k {
        let (mut s1, mut s2) = (0usize, 1usize);
        *a.get_mut(0)?.get_mut(0)? = 1.0;
        for d in 1..=max_d {
            let mut sum = 0.0;
            let rk = isize::try_from(r).ok()? - isize::try_from(d).ok()?;
            let pk = k - d;
            if r >= d {
                let idx = r - d;
                let denom = *ndu.get(pk + 1)?.get(idx)?;
                if denom == 0.0 || !denom.is_finite() {
                    return None;
                }
                let val = *a.get(s1)?.first()? / denom;
                if !val.is_finite() {
                    return None;
                }
                *a.get_mut(s2)?.first_mut()? = val;
                sum = val * *ndu.get(idx)?.get(pk)?;
            }
            let j1: usize = if rk >= -1 {
                1
            } else {
                usize::try_from(-rk).ok()?
            };
            let j2: usize = if isize::try_from(r).ok()? - 1 <= isize::try_from(pk).ok()? {
                d - 1
            } else {
                k - r
            };
            for j in j1..=j2 {
                let idx = usize::try_from(rk + isize::try_from(j).ok()?).ok()?;
                let denom = *ndu.get(pk + 1)?.get(idx)?;
                if denom == 0.0 || !denom.is_finite() {
                    return None;
                }
                let val = (*a.get(s1)?.get(j)? - *a.get(s1)?.get(j - 1)?) / denom;
                if !val.is_finite() {
                    return None;
                }
                *a.get_mut(s2)?.get_mut(j)? = val;
                sum += val * *ndu.get(idx)?.get(pk)?;
            }
            if r <= pk {
                let denom = *ndu.get(pk + 1)?.get(r)?;
                if denom == 0.0 || !denom.is_finite() {
                    return None;
                }
                let val = -*a.get(s1)?.get(d - 1)? / denom;
                if !val.is_finite() {
                    return None;
                }
                *a.get_mut(s2)?.get_mut(d)? = val;
                sum += val * *ndu.get(r)?.get(pk)?;
            }
            *ders.get_mut(d)?.get_mut(r)? = sum;
            std::mem::swap(&mut s1, &mut s2);
        }
    }
    let f1 = k as f64;
    let f2 = (k * k.saturating_sub(1)) as f64;
    for j in 0..=k {
        *ders.get_mut(1)?.get_mut(j)? *= f1;
        *ders.get_mut(2)?.get_mut(j)? *= f2;
    }
    Some((*ders.first()?, *ders.get(1)?, *ders.get(2)?))
}

/// Exact Bézier control polygon `B[0..=k]` of knot span `[knot(s), knot(s + 1)]`, computed by
/// local blossoming `B[i] = blossom(u_lo [k - i times], u_hi [i times])` without heap allocation.
fn span_bezier_ctrl(
    s: usize,
    k: usize,
    span_ctrl: &[Vec2; MAX_BSPLINE_COLS],
    knot: &dyn Fn(usize) -> f64,
) -> Option<[Vec2; MAX_BSPLINE_COLS]> {
    let u_lo = knot(s);
    let u_hi = knot(s.checked_add(1)?);
    let mut bez = [Vec2::ZERO; MAX_BSPLINE_COLS];
    for i in 0..=k {
        let mut d = *span_ctrl;
        for r in 1..=k {
            let u = if r <= k - i { u_lo } else { u_hi };
            for j in (r..=k).rev() {
                let t_l = knot(s.checked_sub(k)?.checked_add(j)?);
                let t_r = knot(s.checked_add(j)?.checked_add(1)?.checked_sub(r)?);
                let denom = t_r - t_l;
                if denom == 0.0 || !denom.is_finite() {
                    return None;
                }
                let alpha = (u - t_l) / denom;
                if !alpha.is_finite() {
                    return None;
                }
                let prev = *d.get(j - 1)?;
                let curr = *d.get(j)?;
                *d.get_mut(j)? = prev * (1.0 - alpha) + curr * alpha;
            }
        }
        *bez.get_mut(i)? = *d.get(k)?;
    }
    Some(bez)
}

/// Split degree-`k` Bézier polygon `sub` at midpoint `t = 0.5` by exact de Casteljau subdivision.
fn bezier_halves(
    sub: &[Vec2; MAX_BSPLINE_COLS],
    k: usize,
) -> Option<([Vec2; MAX_BSPLINE_COLS], [Vec2; MAX_BSPLINE_COLS])> {
    let mut work = *sub;
    let mut left = [Vec2::ZERO; MAX_BSPLINE_COLS];
    let mut right = [Vec2::ZERO; MAX_BSPLINE_COLS];
    *left.get_mut(0)? = *work.first()?;
    *right.get_mut(k)? = *work.get(k)?;
    for r in 1..=k {
        for j in 0..=(k - r) {
            let a = *work.get(j)?;
            let b = *work.get(j + 1)?;
            *work.get_mut(j)? = (a + b) * 0.5;
        }
        *left.get_mut(r)? = *work.first()?;
        *right.get_mut(k - r)? = *work.get(k - r)?;
    }
    Some((left, right))
}

/// Exact closest point on a non-rational planar B-spline (open uniform, closed periodic uniform,
/// or non-rational custom-knot NURBS).
///
/// Uses exact convex-hull AABB pruning per knot span and per-span Bézier branch-and-bound with
/// hodograph monotonicity and convexity certificates (`df > 0`), guaranteeing every local minimum
/// and both span endpoints are retained before bracketed analytic Newton refinement. Returns `None`
/// for rational splines (non-uniform weights) or invalid inputs so callers can fall back.
#[must_use]
pub fn bspline_closest(
    ctrl: &[Vec2],
    degree: u8,
    periodic: bool,
    knots: Option<&[f64]>,
    weights: Option<&[f64]>,
    q: Vec2,
) -> Option<BsplineClosest> {
    enum KnotMode<'a> {
        OpenUniform { k: usize, n: usize, spans: f64 },
        ClosedUniform,
        Custom(&'a [f64]),
    }
    struct BestState {
        d: f64,
        u: f64,
        span: usize,
        pt: Vec2,
        d1: Vec2,
        basis: [f64; MAX_BSPLINE_COLS],
        cp: [usize; MAX_BSPLINE_COLS],
        near_tie: bool,
    }
    let n = ctrl.len();
    if n < 2 || !finite(&q) || ctrl.iter().any(|p| !finite(p)) {
        return None;
    }
    let (k, span_range, mode, u_min, u_max) = if let Some(custom_knots) = knots {
        let w = weights.unwrap_or(&[]);
        if periodic
            || w.windows(2).any(|pair| pair.first() != pair.get(1))
            || check_control(n, usize::from(degree), custom_knots, w, MAX_CONTROLS).is_err()
        {
            return None;
        }
        let k = usize::from(degree);
        if k == 0 || k > MAX_DEGREE {
            return None;
        }
        let u_min = *custom_knots.get(k)?;
        let u_max = *custom_knots.get(n)?;
        (k, k..n, KnotMode::Custom(custom_knots), u_min, u_max)
    } else if periodic {
        let k = usize::from(degree);
        if k == 0 || k > MAX_DEGREE || n < k + 1 {
            return None;
        }
        (
            k,
            k..(n + k),
            KnotMode::ClosedUniform,
            k as f64,
            (n + k) as f64,
        )
    } else {
        let k = usize::from(degree)
            .min(MAX_DEGREE)
            .min(n.saturating_sub(1))
            .max(1);
        let spans = (n - k) as f64;
        (k, k..n, KnotMode::OpenUniform { k, n, spans }, 0.0, 1.0)
    };
    let domain_len = u_max - u_min;
    if !domain_len.is_finite() || domain_len <= 0.0 {
        return None;
    }
    let knot = |j: usize| -> f64 {
        match mode {
            KnotMode::OpenUniform { k, n, spans } => {
                if j <= k {
                    0.0
                } else if j >= n {
                    1.0
                } else {
                    (j - k) as f64 / spans
                }
            }
            KnotMode::ClosedUniform => j as f64,
            KnotMode::Custom(ks) => ks.get(j).copied().unwrap_or(u_max),
        }
    };

    // Exact convex-hull AABB lower bound per strictly increasing knot span.
    let mut candidates: Vec<(f64, usize)> = Vec::new();
    for s in span_range {
        let (u_lo, u_hi) = (knot(s), knot(s + 1));
        if !u_lo.is_finite() || !u_hi.is_finite() || u_hi <= u_lo {
            continue;
        }
        let mut lb_pts = [Vec2::ZERO; MAX_BSPLINE_COLS];
        for r in 0..=k {
            let mut idx = s - k + r;
            if periodic && idx >= n {
                idx -= n;
            }
            *lb_pts.get_mut(r)? = *ctrl.get(idx)?;
        }
        let lb2 = points_aabb_dist2(lb_pts.get(..=k)?, q);
        candidates.push((lb2, s));
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut best = BestState {
        d: f64::INFINITY,
        u: u_min,
        span: 0,
        pt: Vec2::ZERO,
        d1: Vec2::ZERO,
        basis: [0.0_f64; MAX_BSPLINE_COLS],
        cp: [0usize; MAX_BSPLINE_COLS],
        near_tie: false,
    };

    let param_sep = |a: f64, b: f64| -> f64 {
        let diff = (a - b).abs();
        if periodic {
            diff.min((domain_len - diff).abs())
        } else {
            diff
        }
    };

    let consider = |best: &mut BestState,
                    s: usize,
                    span_cp: [usize; MAX_BSPLINE_COLS],
                    u: f64,
                    pt: Vec2,
                    d1: Vec2,
                    nv: [f64; MAX_BSPLINE_COLS]| {
        let d = distance(pt, q);
        if !d.is_finite() {
            return;
        }
        let tie_band = 1e-5 * (1.0 + best.d.min(d));
        let distinct = best.d.is_finite()
            && param_sep(u, best.u) > 1e-4 * domain_len
            && distance(pt, best.pt) > tie_band;
        let strictly_clear = !best.d.is_finite() || d + tie_band < best.d;
        if best.d.is_finite() && distinct && (d - best.d).abs() <= tie_band {
            best.near_tie = true;
        }
        let better = !best.d.is_finite()
            || d + 1e-12 * (1.0 + d) < best.d
            || ((d - best.d).abs() <= 1e-12 * (1.0 + d) && u < best.u);
        if better {
            if strictly_clear {
                best.near_tie = false;
            }
            best.d = d;
            best.u = u;
            best.span = s;
            best.pt = pt;
            best.d1 = d1;
            best.basis = nv;
            best.cp = span_cp;
        }
    };

    for (lb2, s) in candidates {
        if best.d.is_finite() {
            // Keep a margin above best.d so we also catch distinct branches within the tie band.
            let guard = best.d + 1e-4 * (1.0 + best.d);
            if lb2 > guard * guard {
                break;
            }
        }
        let (u_lo, u_hi) = (knot(s), knot(s + 1));
        let span_len = u_hi - u_lo;
        let mut span_ctrl = [Vec2::ZERO; MAX_BSPLINE_COLS];
        let mut span_cp = [0usize; MAX_BSPLINE_COLS];
        for r in 0..=k {
            let mut idx = s - k + r;
            if periodic && idx >= n {
                idx -= n;
            }
            *span_ctrl.get_mut(r)? = *ctrl.get(idx)?;
            *span_cp.get_mut(r)? = idx;
        }
        let eval_at = |u: f64| -> Option<(Vec2, Vec2, [f64; MAX_BSPLINE_COLS])> {
            let (nv, dnv, _) = bspline_basis_ders2(s, k, u, &knot)?;
            let (mut pt, mut d1) = (Vec2::ZERO, Vec2::ZERO);
            for r in 0..=k {
                let cp = *span_ctrl.get(r)?;
                pt += cp * *nv.get(r)?;
                d1 += cp * *dnv.get(r)?;
            }
            Some((pt, d1, nv))
        };
        let refine_interval =
            |mut lo: f64, mut hi: f64| -> Option<(f64, Vec2, Vec2, [f64; MAX_BSPLINE_COLS])> {
                let mut u = 0.5 * (lo + hi);
                let tol = 1e-14 * span_len;
                for _ in 0..28 {
                    let (nv, dnv, ddnv) = bspline_basis_ders2(s, k, u, &knot)?;
                    let (mut pt, mut d1, mut d2) = (Vec2::ZERO, Vec2::ZERO, Vec2::ZERO);
                    for r in 0..=k {
                        let cp = *span_ctrl.get(r)?;
                        pt += cp * *nv.get(r)?;
                        d1 += cp * *dnv.get(r)?;
                        d2 += cp * *ddnv.get(r)?;
                    }
                    let h = pt - q;
                    let f = dot2(h, d1);
                    let df = dot2(d1, d1) + dot2(h, d2);
                    if f < 0.0 {
                        lo = u;
                    } else if f > 0.0 {
                        hi = u;
                    } else {
                        return Some((u, pt, d1, nv));
                    }
                    let next = if df.is_finite() && df > 1e-300 {
                        let step = u - f / df;
                        if step.is_finite() && (step - u).abs() <= tol && step >= lo && step <= hi {
                            return Some((u, pt, d1, nv));
                        }
                        if step > lo && step < hi {
                            step
                        } else {
                            0.5 * (lo + hi)
                        }
                    } else {
                        0.5 * (lo + hi)
                    };
                    if next == u || (hi - lo) <= tol {
                        u = next;
                        break;
                    }
                    u = next;
                }
                let (pt, d1, nv) = eval_at(u)?;
                Some((u, pt, d1, nv))
            };

        if let Some((pt, d1, nv)) = eval_at(u_lo) {
            consider(&mut best, s, span_cp, u_lo, pt, d1, nv);
        }
        if let Some((pt, d1, nv)) = eval_at(u_hi) {
            consider(&mut best, s, span_cp, u_hi, pt, d1, nv);
        }

        let bez = span_bezier_ctrl(s, k, &span_ctrl, &knot)?;
        let mut stack: Vec<([Vec2; MAX_BSPLINE_COLS], f64, f64, u8)> = Vec::new();
        stack.push((bez, 0.0, 1.0, 0));
        while let Some((sub, t0, t1, depth)) = stack.pop() {
            let sub_lb2 = points_aabb_dist2(sub.get(..=k)?, q);
            if best.d.is_finite() {
                let guard = best.d + 1e-4 * (1.0 + best.d);
                if sub_lb2 > guard * guard {
                    continue;
                }
            }
            // Hodograph control points D_j = k * (B_{j+1} - B_j).
            let mut d1_ctrl = [Vec2::ZERO; MAX_BSPLINE_COLS];
            let kf = k as f64;
            for j in 0..k {
                *d1_ctrl.get_mut(j)? = (*sub.get(j + 1)? - *sub.get(j)?) * kf;
            }
            // Convex-hull bounds on f(t) = (B(t) - q) · B'(t): if strictly positive or strictly
            // negative across all control pairs, no interior stationary point can exist on [t0, t1].
            let mut min_f = f64::INFINITY;
            let mut max_f = f64::NEG_INFINITY;
            for i in 0..=k {
                let hi = *sub.get(i)? - q;
                for j in 0..k {
                    let v = dot2(hi, *d1_ctrl.get(j)?);
                    min_f = min_f.min(v);
                    max_f = max_f.max(v);
                }
            }
            if min_f > 0.0 {
                let u0 = u_lo + t0 * span_len;
                if let Some((pt, d1, nv)) = eval_at(u0) {
                    consider(&mut best, s, span_cp, u0, pt, d1, nv);
                }
                continue;
            }
            if max_f < 0.0 {
                let u1 = u_lo + t1 * span_len;
                if let Some((pt, d1, nv)) = eval_at(u1) {
                    consider(&mut best, s, span_cp, u1, pt, d1, nv);
                }
                continue;
            }
            // Convex-hull lower bound on f'(t) = |B'(t)|^2 + (B(t) - q) · B''(t). When strictly
            // positive everywhere on [t0, t1], f is strictly increasing so at most one stationary
            // point exists and bracketed Newton finds it uniquely.
            let mut min_d1_dot = f64::INFINITY;
            for i in 0..k {
                let di = *d1_ctrl.get(i)?;
                for j in 0..k {
                    min_d1_dot = min_d1_dot.min(dot2(di, *d1_ctrl.get(j)?));
                }
            }
            let min_h_dd = if k >= 2 {
                let km1 = (k - 1) as f64;
                let mut m_val = f64::INFINITY;
                for m in 0..(k - 1) {
                    let ddm = (*d1_ctrl.get(m + 1)? - *d1_ctrl.get(m)?) * km1;
                    for i in 0..=k {
                        m_val = m_val.min(dot2(*sub.get(i)? - q, ddm));
                    }
                }
                m_val
            } else {
                0.0
            };
            let convex =
                min_d1_dot.is_finite() && min_h_dd.is_finite() && min_d1_dot + min_h_dd > 0.0;
            if convex || depth >= 24 || (t1 - t0) <= 1e-12 {
                let ua = u_lo + t0 * span_len;
                let ub = u_lo + t1 * span_len;
                if let Some((u, pt, d1, nv)) = refine_interval(ua, ub) {
                    consider(&mut best, s, span_cp, u, pt, d1, nv);
                }
                if !convex {
                    if let Some((pt, d1, nv)) = eval_at(ua) {
                        consider(&mut best, s, span_cp, ua, pt, d1, nv);
                    }
                    if let Some((pt, d1, nv)) = eval_at(ub) {
                        consider(&mut best, s, span_cp, ub, pt, d1, nv);
                    }
                }
                continue;
            }
            let (left, right) = bezier_halves(&sub, k)?;
            let tm = 0.5 * (t0 + t1);
            let lb_l = points_aabb_dist2(left.get(..=k)?, q);
            let lb_r = points_aabb_dist2(right.get(..=k)?, q);
            // Explore the nearer half first to tighten best.d before inspecting the other half.
            if lb_l <= lb_r {
                stack.push((right, tm, t1, depth + 1));
                stack.push((left, t0, tm, depth + 1));
            } else {
                stack.push((left, t0, tm, depth + 1));
                stack.push((right, tm, t1, depth + 1));
            }
        }
    }

    if !best.d.is_finite() {
        return None;
    }
    let delta = q - best.pt;
    let d = det::hypot(delta.x, delta.y);
    let t_len = det::hypot(best.d1.x, best.d1.y);
    let is_interior =
        periodic || (best.u > u_min + 1e-7 * domain_len && best.u < u_max - 1e-7 * domain_len);
    let (span_lo, span_hi) = (knot(best.span), knot(best.span + 1));
    let span_eps = 1e-7 * (span_hi - span_lo);
    let at_left_c0 = (best.u - span_lo).abs() <= span_eps
        && (knot(best.span) - knot(best.span.saturating_sub(k - 1))).abs() <= 1e-12;
    let at_right_c0 = (span_hi - best.u).abs() <= span_eps
        && (knot(best.span + k) - knot(best.span + 1)).abs() <= 1e-12;
    let smooth_c1 = !at_left_c0 && !at_right_c0;
    // The tangent of span `s` at its end (`at_end`) or start.
    let span_tangent = |s: usize, at_end: bool| -> Option<Vec2> {
        let u = knot(if at_end { s + 1 } else { s });
        let (_, dnv, _) = bspline_basis_ders2(s, k, u, &knot)?;
        let mut d1 = Vec2::ZERO;
        for r in 0..=k {
            let mut idx = s.checked_sub(k)? + r;
            if periodic && idx >= n {
                idx -= n;
            }
            d1 += *ctrl.get(idx)? * *dnv.get(r)?;
        }
        Some(d1)
    };
    // At a corner the foot is the end of one span and the start of the next, each with its own
    // tangent: the one arriving and the one leaving. The span the foot was found on has one of
    // them; the other is that of the nearest span of some length on the other side (the first
    // span of a closed spline follows its last).
    let (first_span, last_span) = if periodic { (k, n + k - 1) } else { (k, n - 1) };
    let has_length = |s: &usize| knot(s + 1) > knot(*s);
    let corner = if at_left_c0 {
        let before = (first_span..best.span).rev().find(has_length).or_else(|| {
            (best.span + 1..=last_span)
                .rev()
                .find(has_length)
                .filter(|_| periodic)
        });
        before
            .and_then(|s| span_tangent(s, true))
            .map(|arriving| (arriving, best.d1))
    } else if at_right_c0 {
        let after = (best.span + 1..=last_span).find(has_length).or_else(|| {
            (first_span..best.span)
                .find(has_length)
                .filter(|_| periodic)
        });
        after
            .and_then(|s| span_tangent(s, false))
            .map(|leaving| (best.d1, leaving))
    } else {
        None
    };
    // Left of the curve is positive. A point whose foot is the corner itself is in the corner's
    // normal cone: not behind the end of the arriving span and not ahead of the start of the
    // leaving one. That is outside the bend, the right side where the curve turns left and the
    // left side where it turns right, whatever side of either tangent the point is on (#33568:
    // the sign was that of the span searched first). A foot inside a span, however near the
    // corner, is not in the cone and keeps its span's side; so does an open spline's end, which
    // has no span on its other side.
    let on_left = match corner {
        Some((arriving, leaving))
            if dot2(arriving, delta) >= 0.0
                && dot2(leaving, delta) <= 0.0
                && cross2(arriving, leaving) != 0.0 =>
        {
            cross2(arriving, leaving) < 0.0
        }
        _ => cross2(best.d1, delta) >= 0.0,
    };
    let signed_dist = if on_left { d } else { -d };
    let ortho_ok = t_len > 1e-12 && dot2(delta, best.d1).abs() <= 1e-6 * t_len * (1.0 + d);
    let normal = if t_len > 1e-12 {
        Vec2::new(-best.d1.y / t_len, best.d1.x / t_len)
    } else {
        Vec2::ZERO
    };
    let analytic_grad_ok = is_interior
        && smooth_c1
        && ortho_ok
        && !best.near_tie
        && signed_dist.is_finite()
        && normal.x.is_finite()
        && normal.y.is_finite();
    Some(BsplineClosest {
        signed_dist,
        normal,
        degree: k,
        cp_indices: best.cp,
        basis: best.basis,
        analytic_grad_ok,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_spline_line_checks_use_visible_derivative_tips() {
        let points = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(2.0, 0.0),
        ];
        let tips = [
            vec![Vec2::new(0.2, 0.0), Vec2::new(0.3, 0.0)],
            vec![Vec2::new(1.2, 0.0), Vec2::new(1.3, 4.0)],
            vec![Vec2::new(2.2, 0.0), Vec2::new(2.3, 0.0)],
        ];
        assert!(super::super::fit_point_spline::stays_on_chord_line(
            &points, &tips, 5, 3, 0
        ));
        assert!(!super::super::fit_point_spline::stays_on_chord_line(
            &points, &tips, 5, 2, 0
        ));
    }

    #[test]
    fn bezier_chord_check_detects_a_reversing_span() {
        let forward = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0 / 3.0, 0.0),
            Vec2::new(2.0 / 3.0, 0.0),
            Vec2::new(1.0, 0.0),
        ];
        let reversing = [
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(-1.0, 0.0),
            Vec2::new(1.0, 0.0),
        ];
        assert!(super::super::fit_point_spline::bezier_is_forward_on_chord(
            &forward
        ));
        assert!(!super::super::fit_point_spline::bezier_is_forward_on_chord(
            &reversing
        ));
    }

    #[test]
    fn cursor_refinement_step_preserves_the_two_parameter_newton_solution() {
        let step = super::super::fit_point_spline::cursor_refinement_step(
            Vec2::new(1.0, 0.0),
            Vec2::new(1.00001, 0.0),
            Vec2::new(0.0, 1.0),
            1.0,
            1.00001,
            0.25,
            Vec2::new(1.1, 0.2),
            [0.5, 2.0],
        );
        let Some((interval, parameter)) = step else {
            panic!("the non-singular step should be available");
        };
        assert!((interval - 1.1).abs() <= 1e-12);
        assert!((parameter - 0.45).abs() <= 1e-12);
        assert_eq!(
            super::super::fit_point_spline::cursor_refinement_step(
                Vec2::ZERO,
                Vec2::new(1.0, 0.0),
                Vec2::new(1.0, 0.0),
                1.0,
                2.0,
                0.5,
                Vec2::new(0.0, 1.0),
                [0.5, 2.0],
            ),
            None
        );
    }

    #[test]
    fn fit_point_drag_geometry_preserves_mirroring_and_rotation() {
        let scale = Vec2::new(-1.0, 1.0);
        let offset = super::super::fit_point_spline::fit_point_drag_offset(
            Vec2::new(5.0, 3.0),
            Vec2::new(2.0, 1.0),
            scale,
        );
        let Some(offset) = offset else {
            panic!("finite drag values should map");
        };
        let dragged = super::super::fit_point_spline::fit_point_drag_apply(
            Vec2::new(4.0, 2.0),
            offset,
            scale,
        );
        assert_eq!(dragged, Some(Vec2::new(3.0, 4.0)));
        let pointer = super::super::fit_point_spline::fit_point_drag_pointer(
            Vec2::new(3.0, 4.0),
            offset,
            scale,
        );
        assert_eq!(pointer, Some(Vec2::new(4.0, 2.0)));
        assert_eq!(
            super::super::fit_point_spline::fit_point_drag_delta(
                Vec2::new(5.0, 3.0),
                Vec2::new(2.0, 1.0),
                Vec2::new(4.0, 2.0),
                scale,
            ),
            Some(Vec2::new(3.0, 4.0))
        );
        let rotated = super::super::fit_point_spline::rotate_point_between(
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
            Vec2::new(2.0, 0.0),
        );
        assert_eq!(rotated, Some(Vec2::new(1.0, 3.0)));
    }

    #[test]
    fn osculating_circle_from_derivatives_matches_a_parabola() {
        let circle = super::super::fit_point_spline::osculating_circle_from_derivatives(
            Vec2::ZERO,
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 2.0),
        );
        let Some((center, radius)) = circle else {
            panic!("a regular parabola endpoint has a circle");
        };
        assert!((center - Vec2::new(0.0, 0.5)).length() <= 1e-12);
        assert!((radius - 0.5).abs() <= 1e-12);
        assert_eq!(
            super::super::fit_point_spline::osculating_circle_from_derivatives(
                Vec2::ZERO,
                Vec2::new(1.0, 0.0),
                Vec2::ZERO,
            ),
            None
        );
    }

    #[test]
    fn directed_rounding_preserves_binary64_boundary_values() {
        for (x, expected) in [
            (0.0, f64::from_bits(1)),
            (-0.0, f64::from_bits(1)),
            (-f64::from_bits(1), -0.0),
            (
                f64::MIN_POSITIVE,
                f64::from_bits(f64::MIN_POSITIVE.to_bits() + 1),
            ),
            (1.0, f64::from_bits(1.0f64.to_bits() + 1)),
            (-1.0, f64::from_bits((-1.0f64).to_bits() - 1)),
            (f64::MAX, f64::INFINITY),
            (f64::NEG_INFINITY, -f64::MAX),
            (f64::INFINITY, f64::INFINITY),
        ] {
            assert_eq!(next_up(x).to_bits(), expected.to_bits());
            assert_eq!(next_down(-x).to_bits(), (-expected).to_bits());
        }
        assert!(next_up(f64::NAN).is_nan());
        assert!(next_down(f64::NAN).is_nan());
    }

    #[test]
    fn scalar_range_encloses_interior_and_rational_extrema() {
        let ctrl: Vec<_> = [0., 90., 17., 0.]
            .into_iter()
            .map(|x| [x, 0., 0., 1.])
            .collect();
        let [lo, hi] = bezier_scalar_range(&ctrl, 1e-10, &mut 100_000).unwrap();
        let exact = 44.05262897859362;
        assert!(lo <= 0. && lo > -1e-10);
        assert!(hi >= exact && hi - exact < 1e-10, "{hi}");
        for ratio in [1., 1e6, 1e12] {
            let ctrl = [[0., 0., 0., 1.], [ratio, 0., 0., ratio], [0., 0., 0., 1.]];
            let exact = ratio / (ratio + 1.);
            let r = bezier_scalar_range(&ctrl, 1e-10, &mut 100_000).unwrap();
            assert!(r[0] <= 0. && r[0] > -1e-10);
            assert!(r[1] >= exact && r[1] - exact < 1e-10, "{ratio}: {r:?}");
        }
        assert!(bezier_scalar_range(&ctrl, 1e-10, &mut 0).is_err());
        assert!(bezier_scalar_range(&[[0.; 4]; 4], 1e-10, &mut 100).is_err());
    }

    #[test]
    fn compact_fit_reconstructs_whole_bezier_coefficients() {
        for periodic in [false, true] {
            for count in [4usize, 8, 168, 498, 499, 500] {
                let mut points: Vec<_> = (0..count)
                    .map(|i| {
                        if periodic {
                            let a = std::f64::consts::TAU * i as f64 / (count - 1) as f64;
                            Vec2::new(10. * det::cos(a), 7. * det::sin(a))
                        } else {
                            Vec2::new(
                                0.01 * (i * i) as f64 + i as f64 * 0.1,
                                det::sin(i as f64 * 0.37) * 3.,
                            )
                        }
                    })
                    .collect();
                if periodic {
                    points[count - 1] = points[0];
                }
                let expected = fit_beziers(&points, periodic).unwrap();
                let curves = fit_splines(&points, periodic, 500).unwrap();
                if count <= 498 {
                    assert_eq!(curves.len(), 1);
                    assert_eq!(curves[0].points.len(), count + 2);
                }
                let mut actual = Vec::new();
                for curve in curves {
                    assert!(curve.points.len() <= 500);
                    let h = homogeneous_controls(&curve.points, &curve.weights).unwrap();
                    actual.extend(
                        crate::curve::spline_projection::bezier_spans(3, &curve.knots, &h).unwrap(),
                    );
                }
                assert_eq!(actual.len(), expected.len());
                for (actual, expected) in actual.into_iter().zip(expected) {
                    for ([x, y, _, w], expected) in actual.into_iter().zip(expected) {
                        assert!(
                            Vec2::new(x / w, y / w).distance(expected) < 1e-8,
                            "count={count}, periodic={periodic}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cyclic_fit_is_c2_on_unequal_chords() {
        let p = [
            Vec2::new(0., 0.),
            Vec2::new(4., 0.),
            Vec2::new(3., 2.),
            Vec2::new(-1., 1.),
            Vec2::new(0., 0.),
        ];
        let curves = fit_beziers(&p, true).unwrap();
        for i in 0..curves.len() {
            let j = (i + 1) % curves.len();
            let (a, b) = (curves[i], curves[j]);
            let (ha, hb) = (p[i].distance(p[i + 1]), p[j].distance(p[j + 1]));
            assert_eq!(a[3], b[0]);
            assert!(((a[3] - a[2]) * (3. / ha) - (b[1] - b[0]) * (3. / hb)).length() < 1e-12);
            assert!(
                ((a[3] - a[2] * 2. + a[1]) * (6. / (ha * ha))
                    - (b[2] - b[1] * 2. + b[0]) * (6. / (hb * hb)))
                    .length()
                    < 1e-12
            );
        }
    }

    #[test]
    fn line_extent_ignores_shared_weight_scale_and_refuses_planar_controls() {
        let controls = [
            Vec2::new(0., 0.),
            Vec2::new(90., 0.),
            Vec2::new(17., 0.),
            Vec2::new(0., 0.),
        ];
        let knots = [0., 0., 0., 0., 1., 1., 1., 1.];
        for scale in [1e-320, 1., 1e300] {
            let [a, b] = linear_image(&controls, 3, &knots, &[scale; 4], 1e-12)
                .unwrap()
                .unwrap();
            assert!(a.x <= 0. && a.x > -1e-8);
            assert!(b.x >= 44.05262897859362 && b.x - 44.05262897859362 < 1e-8);
        }
        let p = [
            Vec2::new(0., 0.),
            Vec2::new(90., 1.),
            Vec2::new(17., 0.),
            Vec2::new(0., 0.),
        ];
        assert!(linear_image(&p, 3, &knots, &[], 1e-12).unwrap().is_none());
        let p = [Vec2::new(5., 0.); 4];
        assert_eq!(
            linear_image(&p, 3, &knots, &[], 1e-12).unwrap(),
            Some([p[0]; 2])
        );
    }

    #[test]
    fn control_metadata_rejects_hostile_values_and_limits_effective_degree() {
        assert_eq!(uniform_knots(2, 9).unwrap(), (1, vec![0., 0., 1., 1.]));
        let knots = [0., 0., 0., 1., 1., 1.];
        assert!(check_control(3, 2, &knots, &[1., 1e12, 1.], 500).is_ok());
        assert!(check_control(3, 2, &knots, &[1., 1e13, 1.], 500).is_err());
        assert!(check_control(3, 2, &knots, &[1., 0., 1.], 500).is_err());
        assert!(check_control(3, 2, &[0., 0., f64::NAN, 1., 1., 1.], &[], 500).is_err());
        assert!(fit_splines(&[Vec2::ZERO; 4], true, 500).is_err());
        assert!(fit_splines(&[Vec2::ZERO, Vec2::new(1., 0.)], false, 3).is_err());
        assert!(uniform_knots(MAX_CONTROLS + 1, 3).is_err());
        assert!(check_control(MAX_CONTROLS + 1, 3, &[], &[], MAX_CONTROLS).is_err());
        assert!(natural_spans(&vec![Vec2::ZERO; MAX_CONTROLS + 1]).is_err());
    }

    /// #33568: at a corner the sign was that of the tangent of whichever span was searched
    /// first. The foot of (7.351, 1.229) on this degree-1 spline is the vertex (5.294, 0.515),
    /// where the line turns left by about 150 degrees: the point is outside the bend, on the
    /// right, so its distance is negative. Mirrored (a right turn, the point on the left) it is
    /// positive, and so it is for the same line run the other way; a closed line gives the same
    /// at the corner where it closes.
    #[test]
    fn bspline_closest_gives_the_side_of_a_corner_by_the_way_the_spline_turns() {
        let pts = [
            [-5.575, -4.112],
            [-1.388, -9.244],
            [9.693, -2.215],
            [-0.232, -3.410],
            [9.615, -6.526],
            [-7.991, 4.233],
            [5.294, 0.515],
            [-6.714, 7.122],
        ];
        let ctrl: Vec<Vec2> = pts.iter().map(|[x, y]| Vec2::new(*x, *y)).collect();
        let q = Vec2::new(7.351, 1.229);
        let d = distance(q, Vec2::new(5.294, 0.515));
        assert!((d - 2.177394).abs() < 1e-6, "{d}");
        let side = |ctrl: &[Vec2], periodic: bool, q: Vec2| {
            let hit = bspline_closest(ctrl, 1, periodic, None, None, q).unwrap();
            assert!((hit.signed_dist.abs() - d).abs() < 1e-12, "{hit:?}");
            assert!(!hit.analytic_grad_ok, "{hit:?}");
            hit.signed_dist > 0.0
        };
        assert!(!side(&ctrl, false, q));
        let reversed: Vec<Vec2> = ctrl.iter().rev().copied().collect();
        assert!(side(&reversed, false, q));
        let mirror = |p: &Vec2| Vec2::new(p.x, -p.y);
        let mirrored: Vec<Vec2> = ctrl.iter().map(mirror).collect();
        assert!(side(&mirrored, false, mirror(&q)));
        // closed, with the corner where the line closes: the vertex first, then last
        for turn in [6, 7] {
            let mut closed = ctrl.clone();
            closed.rotate_left(turn);
            assert!(!side(&closed, true, q), "turned {turn}");
            closed.reverse();
            assert!(side(&closed, true, q), "turned {turn}, reversed");
        }
        // a corner 5e-8 of the way along the knots is a corner all the same (it was taken for
        // the end of the curve): a left turn at (0, 0), the point outside it
        let ctrl = [Vec2::new(-1., -1.), Vec2::ZERO, Vec2::new(-2., 0.)];
        let knots = [0., 0., 5e-8, 1., 1.];
        let hit = bspline_closest(&ctrl, 1, false, Some(&knots), None, Vec2::new(1., 2.)).unwrap();
        assert!((hit.signed_dist + det::sqrt(5.0)).abs() < 1e-12, "{hit:?}");
        // a foot inside a span, very near the corner, keeps that span's side: left of the
        // first leg here, where the turn rule would say right
        let big = 1048576.0;
        let ctrl = [Vec2::new(-big, 0.), Vec2::ZERO, Vec2::new(-big, big)];
        let q = Vec2::new(-0.015625, 0.0009765625);
        let hit = bspline_closest(&ctrl, 1, false, None, None, q).unwrap();
        assert_eq!(hit.signed_dist, 0.0009765625, "{hit:?}");
    }

    #[test]
    fn bspline_closest_retains_narrow_spans_and_all_subspan_minima() {
        // CodeRabbit #26025 finding 1: a strictly increasing span narrower than 1e-15 must not be
        // skipped when finding the closest point on a custom-knot spline.
        let narrow_ctrl = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
        ];
        let narrow_knots = [0.0, 0.0, 5e-16, 1.0, 1.0];
        let narrow_weights = [1.0, 1.0, 1.0];
        let hit = bspline_closest(
            &narrow_ctrl,
            1,
            false,
            Some(&narrow_knots),
            Some(&narrow_weights),
            Vec2::new(5.0, 0.0),
        )
        .unwrap();
        assert!(hit.signed_dist.abs() < 1e-12, "narrow span hit={hit:?}");

        // CodeRabbit #26025 finding 2: a quadratic with two close minima inside [0, 1/12] where
        // C(0.035) = (0, 0) and a secondary minimum sits near t = 0.05495 (d ≈ 0.02).
        let sharp_ctrl = [
            Vec2::new(1.925, -0.035),
            Vec2::new(-43.075, 0.465),
            Vec2::new(911.925, 0.965),
        ];
        let hit = bspline_closest(&sharp_ctrl, 2, false, None, None, Vec2::ZERO).unwrap();
        assert!(
            hit.signed_dist.abs() < 1e-12,
            "missed on-curve minimum: {hit:?}"
        );
        assert!(
            hit.analytic_grad_ok,
            "expected unique interior minimum: {hit:?}"
        );

        // Envelope-theorem gradient matches central finite differences across open degrees 1..=9
        // and periodic quintics.
        for &(deg, count, periodic) in &[
            (1u8, 5usize, false),
            (2, 7, false),
            (3, 10, false),
            (5, 16, false),
            (7, 12, false),
            (9, 10, false),
            (5, 10, true),
        ] {
            let ctrl: Vec<Vec2> = (0..count)
                .map(|i| {
                    if periodic {
                        let a = std::f64::consts::TAU * (i as f64) / (count as f64);
                        let r = 20.0 + 3.0 * det::cos(2.0 * a);
                        Vec2::new(r * det::cos(a), r * det::sin(a))
                    } else {
                        let x = i as f64 * 4.0;
                        let y = 8.0 * det::sin((i as f64) * 0.55);
                        Vec2::new(x, y)
                    }
                })
                .collect();
            let q = if periodic {
                Vec2::new(22.5, 4.0)
            } else {
                Vec2::new((count as f64) * 2.0 + 0.3, 2.5)
            };
            let hit = bspline_closest(&ctrl, deg, periodic, None, None, q).unwrap();
            assert!(
                hit.analytic_grad_ok,
                "deg={deg} periodic={periodic}: {hit:?}"
            );
            let h = 1e-6;
            let dq_x = (bspline_closest(&ctrl, deg, periodic, None, None, Vec2::new(q.x + h, q.y))
                .unwrap()
                .signed_dist
                - bspline_closest(&ctrl, deg, periodic, None, None, Vec2::new(q.x - h, q.y))
                    .unwrap()
                    .signed_dist)
                / (2.0 * h);
            let dq_y = (bspline_closest(&ctrl, deg, periodic, None, None, Vec2::new(q.x, q.y + h))
                .unwrap()
                .signed_dist
                - bspline_closest(&ctrl, deg, periodic, None, None, Vec2::new(q.x, q.y - h))
                    .unwrap()
                    .signed_dist)
                / (2.0 * h);
            assert!(
                (dq_x - hit.normal.x).abs() < 1e-6 && (dq_y - hit.normal.y).abs() < 1e-6,
                "deg={deg} periodic={periodic}: dq=({dq_x},{dq_y}) vs {:?}",
                hit.normal
            );
            for j in 0..count {
                let mut plus = ctrl.clone();
                let mut minus = ctrl.clone();
                plus[j].y += h;
                minus[j].y -= h;
                let fd = (bspline_closest(&plus, deg, periodic, None, None, q)
                    .unwrap()
                    .signed_dist
                    - bspline_closest(&minus, deg, periodic, None, None, q)
                        .unwrap()
                        .signed_dist)
                    / (2.0 * h);
                let mut analytic = 0.0;
                for r in 0..=hit.degree {
                    if hit.cp_indices[r] == j {
                        analytic -= hit.basis[r] * hit.normal.y;
                    }
                }
                assert!(
                    (fd - analytic).abs() < 1e-6,
                    "deg={deg} periodic={periodic} j={j}: fd={fd} analytic={analytic}"
                );
            }
        }
    }
}
