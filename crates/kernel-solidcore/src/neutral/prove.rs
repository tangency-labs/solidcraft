//! How far a net is from what it is said to be, over the whole of it.
//!
//! Nothing here looks at sample points. A net and what it is said to be are cut at the knots of
//! both into pieces on which each is a polynomial in homogeneous coordinates, and the difference
//! is bounded by its Bernstein coefficients: a piece lies in their hull, so what holds for every
//! coefficient holds between them too. Where no such bound is had, the caller is told so and keeps
//! the net: there is no fallback that looks at fewer places.
//!
//! - [`off_wall`]: a screw wall, its rise and its taper included.
//! - [`off_curve`]: a line, circle or ellipse, and that the net runs along it one way.
//! - [`off_ball`], [`edges_on_ball`]: a piece of a sphere, by the kernel's own certificate.

use cad_geom::det::DetMath;
use solidcore::eval::{self, sphere};
use solidcore_record::brep::sweep::{SweepDefinition, SweepMap, SweepMotion};
use solidcore_record::brep::{Brep, Curve, Loop, Surface};

use super::define::Stated;
use super::{P3, along, cross, dot, sub, unit};

/// A control point multiplied by its weight, with the weight.
type H = [f64; 4];

/// The degree across the turns the wall and its net are compared at: the angle's series to its
/// fifteenth power, times the arc's own square.
const TURN_DEGREE: usize = 17;
/// Into how many parts each span of the turns is cut, so the coefficients stand close about the
/// difference they bound.
const PARTS: usize = 8;
/// The most coefficients one wall is compared at.
const MAX_COEFFICIENTS: usize = 40_000_000;
/// The rounding of a few operations on numbers of size 1.
const ROUNDING: f64 = 256.0 * f64::EPSILON;

/// `n` choose `k`, exact for the degrees taken.
fn choose(n: usize, k: usize) -> f64 {
    (1..=k).fold(1.0, |c, i| c * (n + 1 - i) as f64 / i as f64)
}

fn length(p: P3) -> f64 {
    dot(p, p).sqrt()
}

/// The degree of a spline of `points` control points, where its knots fit them and rise.
fn degree(knots: &[f64], points: usize) -> Option<usize> {
    let p = knots.len().checked_sub(points + 1)?;
    let rise = knots.iter().all(|k| k.is_finite()) && knots.windows(2).all(|w| w[0] <= w[1]);
    (p >= 1 && points > p && rise && knots.get(p)? < knots.get(points)?).then_some(p)
}

/// The polar form of the piece of a spline on its knots `k` and `k + 1`, at the `p` places `at`.
fn polar<const D: usize>(knots: &[f64], p: usize, points: &[[f64; D]], k: usize, at: &[f64]) -> Option<[f64; D]> {
    let first = k.checked_sub(p)?;
    let mut d = points.get(first..=k)?.to_vec();
    for (r, at) in (1..=p).zip(at) {
        for i in (r..=p).rev() {
            let (lo, hi) = (*knots.get(first + i)?, *knots.get(first + i + 1 + p - r)?);
            let f = (at - lo) / (hi - lo);
            let before = *d.get(i - 1)?;
            for (x, y) in d.get_mut(i)?.iter_mut().zip(before) {
                *x = (1.0 - f) * y + f * *x;
            }
        }
    }
    d.pop().filter(|c| c.iter().all(|x| x.is_finite()))
}

/// The Bernstein coefficients over `[a, b]`, which may fall, of the piece of a spline that its
/// middle is on: the piece's polar form at `a` and `b`.
pub(super) fn piece<const D: usize>(knots: &[f64], p: usize, points: &[[f64; D]], [a, b]: [f64; 2]) -> Option<Vec<[f64; D]>> {
    let middle = 0.5 * (a + b);
    let last = points.len().checked_sub(1).filter(|last| *last >= p)?;
    let k = knots.partition_point(|t| *t <= middle).checked_sub(1)?.clamp(p, last);
    (0..=p).map(|j| polar(knots, p, points, k, &(1..=p).map(|r| if r <= p - j { a } else { b }).collect::<Vec<_>>())).collect()
}

/// The knots and control points of a spline whose first piece starts at `lo` and whose last ends
/// at `hi`, each its own or past it: the same polynomials over longer pieces, with no knot where
/// they ended. A control point is its piece's polar form at the knots it is under. `None` for a
/// spline that does not start and end on its first and last control points.
pub(super) fn longer<const D: usize>(knots: &[f64], p: usize, points: &[[f64; D]], [lo, hi]: [f64; 2]) -> Option<(Vec<f64>, Vec<[f64; D]>)> {
    let n = points.len();
    let sound = p >= 1 && n > p && knots.len() == n + p + 1 && knots.windows(2).all(|w| w[0] <= w[1]);
    let (a, b) = (*knots.first()?, *knots.last()?);
    let clamped = sound && knots.get(p) == Some(&a) && knots.get(n) == Some(&b) && *knots.get(p + 1)? > a && *knots.get(n - 1)? < b;
    if !clamped || !(lo <= a && hi >= b && lo.is_finite() && hi.is_finite()) {
        return None;
    }
    let (mut knots, mut points) = (knots.to_vec(), points.to_vec());
    for (ends, to, k, under) in [(0..p + 1, lo, p, 0..p), (n..n + p + 1, hi, n - 1, n - p..n)] {
        if knots.get(ends.start) == Some(&to) {
            continue;
        }
        let mut long = knots.clone();
        long.get_mut(ends)?.fill(to);
        let moved: Option<Vec<_>> = under.clone().map(|i| polar(&knots, p, &points, k, long.get(i + 1..=i + p)?)).collect();
        points.get_mut(under)?.copy_from_slice(&moved?);
        knots = long;
    }
    Some((knots, points))
}

/// Coefficients of degree `n` as those of degree `to`.
fn raised(c: &[H], to: usize) -> Option<Vec<H>> {
    let n = c.len().checked_sub(1)?;
    let more = to.checked_sub(n)?;
    Some(
        (0..=to)
            .map(|j| {
                let mut out = [0.0; 4];
                for (i, h) in c.iter().enumerate().filter(|(i, _)| *i <= j && j - i <= more) {
                    let f = choose(n, i) * choose(more, j - i) / choose(to, j);
                    out.iter_mut().zip(h).for_each(|(o, x)| *o += f * x);
                }
                out
            })
            .collect(),
    )
}

/// The places a net's domain is cut at: its own knots there, and `others` that are not one of
/// them but for `near`. `None` where two of its own are that near each other.
fn cuts(knots: &[f64], p: usize, others: impl Iterator<Item = f64>, near: f64) -> Option<Vec<f64>> {
    let mut at: Vec<f64> = knots.get(p..knots.len().checked_sub(p)?)?.to_vec();
    at.dedup();
    let (first, last) = (*at.first()?, *at.last()?);
    if at.windows(2).any(|w| w[1] - w[0] <= 4.0 * near) {
        return None;
    }
    let mut others: Vec<f64> = others.filter(|x| *x > first && *x < last).collect();
    others.sort_by(f64::total_cmp);
    for x in others {
        let i = at.partition_point(|t| *t < x);
        let beside = |t: Option<&f64>| t.is_some_and(|t| (t - x).abs() <= near);
        if !(beside(at.get(i)) || beside(i.checked_sub(1).and_then(|i| at.get(i)))) {
            at.insert(i, x);
        }
    }
    Some(at)
}

fn curve_points(c: &Curve) -> Option<(&[f64], Vec<H>)> {
    match c {
        Curve::Spline { knots, points } => Some((knots, points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect())),
        Curve::RationalSpline { knots, homogeneous } => Some((knots, homogeneous.clone())),
        _ => None,
    }
}

fn net_points(s: &Surface) -> Option<(&[f64], &[f64], Vec<Vec<H>>)> {
    let (u, v, rows): (&[f64], &[f64], Vec<Vec<H>>) = match s {
        Surface::Spline { u_knots, v_knots, points } => {
            (u_knots, v_knots, points.iter().map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect())
        }
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.clone()),
        _ => return None,
    };
    let across = rows.first()?.len();
    let sound = rows.iter().all(|r| r.len() == across && r.iter().all(|h| h.iter().all(|x| x.is_finite()) && h[3] > 0.0));
    sound.then_some((u, v, rows))
}

/// The most the half angles of the wall `d` can move it by where each is off by no more than
/// `by`, rounded up. The turn at a place of a span is `m + 2 atan(tan(h / 2) s)`, whose rate in
/// `h` is at most 1 (at the span's ends, so a station has the turn of each span it ends moved on
/// its own side). A point turned by `by` at distance R moves by the chord `2 R sin(by / 2)`, under
/// `R by`; it rises by the pitch's share and moves outward by the taper's steepest slope. Twice
/// their sum is stated.
pub(super) fn turned_by(d: &SweepDefinition, by: f64) -> Option<f64> {
    if by == 0.0 {
        return Some(0.0);
    }
    let SweepMotion::Screw { origin, axis, pitch, law } = &d.motion;
    let (_, profile) = curve_points(&d.profile)?;
    let reach = profile.iter().fold(0.0_f64, |m, h| {
        let v = sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], *origin);
        let far = length(cross(v, *axis));
        if far.is_nan() { f64::INFINITY } else { m.max(far) }
    });
    let (moved, steepest) = law.as_ref().map_or((0.0, 0.0), |l| {
        let most = l.offsets.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        let steps = l.angles.windows(2).zip(l.offsets.windows(2));
        (most, steps.fold(0.0_f64, |m, (a, d)| m.max(((d[1] - d[0]) / (a[1] - a[0])).abs())))
    });
    let most = (2.0 * by * (reach + moved + steepest + pitch.abs() / std::f64::consts::TAU)).next_up();
    (most.is_finite() && by >= 0.0).then_some(most)
}

/// The polynomials in x a wall is made of over a piece of a span, as Bernstein coefficients:
/// 1, x and x², and those times `2 atan x` to its fifteenth power.
type Basis = [[f64; TURN_DEGREE + 1]; 6];

fn basis([a, b]: [f64; 2]) -> Basis {
    // The coefficient `j` of xᵐ is the mean of the products of m of the arguments, `b` j times and
    // `a` for the rest: the coefficients of Π (1 + a z)(1 + b z) over the binomials.
    let mut out = [[0.0; TURN_DEGREE + 1]; 6];
    for j in 0..=TURN_DEGREE {
        let mut e = [0.0; TURN_DEGREE + 1];
        e[0] = 1.0;
        for r in 0..TURN_DEGREE {
            let at = if r < j { b } else { a };
            for m in (1..=r + 1).rev() {
                e[m] += at * e[m - 1];
            }
        }
        let power = |m: usize| e.get(m).map_or(0.0, |x| x / choose(TURN_DEGREE, m));
        let angle = |by: usize| {
            (0..=7).fold(0.0, |s, k| {
                let n = 2 * k + 1;
                s + if k % 2 == 0 { 2.0 } else { -2.0 } / n as f64 * power(n + by)
            })
        };
        for (row, x) in out.iter_mut().zip([power(0), power(1), power(2), angle(0), angle(1), angle(2)]) {
            row[j] = x;
        }
    }
    out
}

/// `a x + b y + c z`.
fn sum(x: P3, a: f64, y: P3, b: f64, z: P3, c: f64) -> P3 {
    [0, 1, 2].map(|i| a * x[i] + b * y[i] + c * z[i])
}

/// How far `net` is, anywhere, from the wall `d`, no more than the number returned; or why that is
/// not known.
///
/// On a span of middle m and half angle h, with τ = tan(h/2) and x = τ s, the turn is
/// θ = m + φ, φ = 2 atan x, and (1 + x²) cos φ = 1 − x², (1 + x²) sin φ = 2x: times the weight
/// (1 + x²)/(1 + τ²) the turned profile is a polynomial of degree 2 in x. The rise and a taper are
/// straight in φ, which goes in by its series; what that leaves out is added.
pub(super) fn off_wall(d: &SweepDefinition, net: &Surface) -> Stated<f64> {
    compared(d, net).unwrap_or_else(|| Err("its net could not be compared with the wall over the whole of it".into()))
}

fn compared(d: &SweepDefinition, net: &Surface) -> Option<Stated<f64>> {
    let SweepMotion::Screw { origin, axis, pitch, law } = &d.motion;
    let (u_knots, v_knots, rows) = net_points(net)?;
    let SweepMap { a, b, swapped } = d.map;
    if !a.iter().chain(&b).all(|x| x.is_finite()) || b.contains(&0.0) {
        return None;
    }
    // `grid[i][j]`: i along the profile, j along the turns.
    let (across, turning, grid) = if swapped {
        let n = rows.first()?.len();
        (v_knots, u_knots, (0..n).map(|j| rows.iter().filter_map(|r| r.get(j).copied()).collect()).collect::<Vec<Vec<H>>>())
    } else {
        (u_knots, v_knots, rows)
    };
    let (profile_knots, profile) = curve_points(&d.profile)?;
    let p = degree(across, grid.len())?;
    let n = degree(turning, grid.first()?.len())?;
    if degree(profile_knots, profile.len())? != p || n > TURN_DEGREE {
        return Some(Err("its net is of another degree than its profile, and the two could not be compared".into()));
    }
    let largest = |x: &[f64]| x.iter().fold(0.0_f64, |m, t| m.max(t.abs()));
    let near = |own: &[f64], other: &[f64], i: usize| ROUNDING * (largest(own) + (largest(other) + a[i].abs()) / b[i].abs());
    let (near_w, near_t) = (near(across, profile_knots, 0), near(turning, &d.stations, 1));

    // Both ranges inside the definition's own.
    let (t_first, t_last) = (*d.stations.first()?, *d.stations.last()?);
    let (w_first, w_last) = (*profile_knots.get(p)?, *profile_knots.get(profile.len())?);
    let inside = |knots: &[f64], degree: usize, i: usize, [lo, hi]: [f64; 2], near: f64| {
        let ends = [knots.get(degree), knots.len().checked_sub(degree + 1).and_then(|k| knots.get(k))];
        ends.into_iter().all(|q| q.is_some_and(|q| (lo - near * b[i].abs()..=hi + near * b[i].abs()).contains(&(a[i] + b[i] * q))))
    };
    if !inside(across, p, 0, [w_first, w_last], near_w) || !inside(turning, n, 1, [t_first, t_last], near_t) {
        return Some(Err("its net runs past the profile or the turns it states".into()));
    }

    // The span the turn t is on: its middle, half its width and τ.
    let span = |t: f64| -> Option<(f64, f64, f64)> {
        let i = d.stations.partition_point(|s| *s <= t).checked_sub(1)?.min(d.half_angles.len().checked_sub(1)?);
        let (from, to, h) = (*d.stations.get(i)?, *d.stations.get(i + 1)?, *d.half_angles.get(i)?);
        let half = 0.5 * (to - from);
        (half > 0.0 && h > 0.0 && h < 1.0).then(|| (0.5 * (from + to), half, (0.5 * h).det_tan()))
    };
    let mut others = d.stations.clone();
    if let Some(l) = law {
        for angle in l.angles.iter().filter(|x| **x > t_first && **x < t_last) {
            let (m, half, tau) = span(*angle)?;
            others.push(m + half * (0.5 * (angle - m)).det_tan() / tau);
        }
    }
    let turns = cuts(turning, n, others.iter().map(|t| (t - a[1]) / b[1]), near_t)?;
    let pieces = cuts(across, p, profile_knots.iter().map(|w| (w - a[0]) / b[0]), near_w)?;
    let count = turns.len().checked_mul(PARTS * (TURN_DEGREE + 1))?.checked_mul(pieces.len().max(grid.len()))?.checked_mul(p + 1)?;
    if count > MAX_COEFFICIENTS {
        return Some(Err("its net is too large to be compared with the wall over the whole of it".into()));
    }

    // The profile's own coefficients over each piece, from the axis's point.
    let profile: Vec<Vec<(P3, f64)>> = pieces
        .windows(2)
        .map(|q| {
            let c = piece(profile_knots, p, &profile, [a[0] + b[0] * q[0], a[0] + b[0] * q[1]])?;
            Some(c.into_iter().map(|h| (along([h[0], h[1], h[2]], *origin, -h[3]), h[3])).collect())
        })
        .collect::<Option<_>>()?;
    let k = *axis;
    let rise = pitch / std::f64::consts::TAU;
    let (mut off, mut far, mut steepest, mut widest) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut kept: Option<([u64; 2], Basis)> = None;
    for q in turns.windows(2) {
        let at = |i: usize| q[0] + (q[1] - q[0]) * i as f64 / PARTS as f64;
        for part in 0..PARTS {
            let q = [at(part), at(part + 1)];
            let t = q.map(|q| a[1] + b[1] * q);
            let (m, half, tau) = span(0.5 * (t[0] + t[1]))?;
            let x = t.map(|t| tau * (t - m) / half);
            widest = widest.max(x[0].abs()).max(x[1].abs());
            let key = x.map(f64::to_bits);
            let basis = match &kept {
                Some((of, basis)) if *of == key => *basis,
                _ => kept.insert((key, basis(x))).1,
            };
            // The taper is straight between its angles, and still past them.
            let (out, slope, direction) = match law {
                None => (0.0, 0.0, [0.0; 3]),
                Some(l) => {
                    let turn = m + 2.0 * (0.5 * (x[0] + x[1])).det_atan();
                    let i = l.angles.partition_point(|x| *x <= turn);
                    match (i.checked_sub(1).and_then(|j| Some((l.angles.get(j)?, l.offsets.get(j)?))), l.angles.get(i).zip(l.offsets.get(i))) {
                        (Some((from, a)), Some((to, b))) => {
                            let slope = (b - a) / (to - from);
                            (a + slope * (m - from), slope, l.direction)
                        }
                        (None, Some((_, held))) | (Some((_, held)), None) => (*held, 0.0, l.direction),
                        (None, None) => return None,
                    }
                }
            };
            steepest = steepest.max(slope.abs());
            let (sin, cos) = m.det_sin_cos();
            // `v` turned: what is on 1, on x and on x².
            let turned = |v: P3| {
                let (side, up) = (cross(k, v), dot(k, v));
                [
                    sum(v, cos, side, sin, k, up * (1.0 - cos)),
                    sum(v, -2.0 * sin, side, 2.0 * cos, k, 2.0 * up * sin),
                    sum(v, -cos, side, -sin, k, up * (1.0 + cos)),
                ]
            };
            let grid: Vec<Vec<H>> = grid.iter().map(|row| raised(&piece(turning, n, row, q)?, TURN_DEGREE)).collect::<Option<_>>()?;
            for (c, q) in profile.iter().zip(pieces.windows(2)) {
                // Six vectors for each of the profile's coefficients, one for each polynomial.
                let of: Vec<([P3; 6], f64)> = c
                    .iter()
                    .map(|(v, w)| {
                        let [a0, a1, a2] = turned(along(*v, direction, out * w));
                        let [b0, b1, b2] = turned(direction.map(|x| x * slope * w));
                        let up = rise * w;
                        ([along(a0, k, up * m), a1, along(a2, k, up * m), along(b0, k, up), b1, along(b2, k, up)], *w)
                    })
                    .collect();
                let (mut apart, mut weight, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
                for j in 0..=TURN_DEGREE {
                    let column: Vec<H> = grid.iter().map(|row| row.get(j).copied()).collect::<Option<_>>()?;
                    let got = piece(across, p, &column, [q[0], q[1]])?;
                    let share = 1.0 / (1.0 + tau * tau);
                    for (h, (v, w)) in got.iter().zip(&of) {
                        let w = share * w * (basis[0][j] + basis[2][j]);
                        let mut want = [0.0; 3];
                        for (v, b) in v.iter().zip(&basis) {
                            want = along(want, *v, share * b[j]);
                        }
                        let is = along([h[0], h[1], h[2]], *origin, -h[3]);
                        if !(w > 0.0 && h[3] > 0.0) {
                            return None;
                        }
                        let (e, dw, r) = (length(sub(is, want)) / w, (h[3] - w).abs() / w, length(is) / h[3]);
                        if !(e.is_finite() && dw.is_finite() && r.is_finite()) {
                            return None;
                        }
                        (apart, weight, size) = (apart.max(e), weight.max(dw), size.max(r));
                    }
                }
                // A/w − B/v = ((A − B) + (A/w)(v − w)) / v.
                (off, far) = (off.max(apart + size * weight), far.max(size));
            }
        }
    }

    // What the comparison itself rounds, what a cut taken for the knot beside it moves, and what
    // the angle's series leaves out.
    let weights = profile.iter().flatten().fold((f64::INFINITY, 0.0_f64), |(lo, hi), (_, w)| (lo.min(*w), hi.max(*w)));
    let ratio = weights.1 / weights.0;
    let rate = far + rise.abs() + steepest;
    let narrowest = pieces.windows(2).fold(f64::INFINITY, |m, q| m.min(q[1] - q[0]));
    let turning = t_first.abs().max(t_last.abs());
    let rounding = ratio * ROUNDING * (length(*origin) + far + rate * (1.0 + turning))
        + 2.0 * near_t * b[1].abs() * rate
        + 4.0 * p as f64 * ratio * far * near_w / narrowest
        + 2.0 * widest.det_powi(17) / 17.0 * (rise.abs() + steepest);
    let bound = (off + rounding).next_up();
    bound.is_finite().then_some(Ok(bound))
}

/// How far the spline `net` is, anywhere, from the line, circle or ellipse `curve`, no more than
/// the number returned; `None` where it is not known, or `net` does not run along the curve
/// forward all the way.
pub(super) fn off_curve(curve: &Curve, net: &Curve) -> Option<f64> {
    let (knots, points) = curve_points(net)?;
    if !points.iter().all(|h| h.iter().all(|x| x.is_finite()) && h[3] > 0.0) {
        return None;
    }
    let p = degree(knots, points.len())?;
    let at = cuts(knots, p, std::iter::empty(), 0.0)?;
    let pieces = at.windows(2).map(|q| piece(knots, p, &points, [q[0], q[1]])).collect::<Option<Vec<_>>>()?;
    let (origin, x, y, radii) = match curve {
        Curve::Line { start, end } => {
            let u = unit(sub(*end, *start))?;
            // The distance from a line is convex and the place along it is monotone where the
            // coefficients' is, whatever the weights.
            let (mut off, mut size) = (0.0_f64, 0.0_f64);
            let (mut first, mut last) = (None, f64::NEG_INFINITY);
            for h in pieces.iter().flatten() {
                let v = sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], *start);
                let s = dot(v, u);
                size = size.max(length(v));
                off = off.max(length(along(v, u, -s)));
                if first.is_some() && s < last - ROUNDING * size {
                    return None;
                }
                first = first.or(Some(s));
                last = last.max(s);
            }
            let bound = off + ROUNDING * (size + length(*start));
            return (last - first? > bound && bound.is_finite()).then_some(bound);
        }
        Curve::Circle { frame, radius } => (frame.origin, frame.x_axis, frame.y_axis, [*radius; 2]),
        Curve::Ellipse { frame, radii } => (frame.origin, frame.x_axis, frame.y_axis, *radii),
        _ => return None,
    };
    let up = cross(x, y);
    let (mut across, mut round, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
    for c in &pieces {
        // In the unit circle's plane: (X, Y, W).
        let flat: Vec<P3> = c
            .iter()
            .map(|h| {
                let v = along([h[0], h[1], h[2]], origin, -h[3]);
                across = across.max((dot(v, up) / h[3]).abs());
                size = size.max(length(v) / h[3]);
                [dot(v, x) / radii[0], dot(v, y) / radii[1], h[3]]
            })
            .collect();
        // X² + Y² − W² over W², coefficient by coefficient.
        for k in 0..=2 * p {
            let (mut f, mut w) = (0.0, 0.0);
            for i in k.saturating_sub(p)..=k.min(p) {
                let (a, b) = (flat.get(i)?, flat.get(k - i)?);
                let c = choose(p, i) * choose(p, k - i) / choose(2 * p, k);
                f += c * (a[0] * b[0] + a[1] * b[1] - a[2] * b[2]);
                w += c * a[2] * b[2];
            }
            let e = (f / w).abs();
            if !e.is_finite() {
                return None;
            }
            round = round.max(e);
        }
        // X Y' − Y X', the sign of the angle's rate, whatever the weights.
        let (mut turn, mut scale) = (0.0_f64, 0.0_f64);
        let steps: Vec<P3> = flat.windows(2).map(|w| sub(w[1], w[0])).collect();
        for k in 0..2 * p {
            let mut g = 0.0;
            for i in k.saturating_sub(p - 1)..=k.min(p) {
                let (a, d) = (flat.get(i)?, steps.get(k - i)?);
                g += choose(p, i) * choose(p - 1, k - i) / choose(2 * p - 1, k) * (a[0] * d[1] - a[1] * d[0]);
            }
            scale = scale.max(flat.iter().fold(0.0_f64, |m, a| m.max(a[2] * a[2])));
            if !(g >= -ROUNDING * scale) {
                return None;
            }
            turn = turn.max(g);
        }
        if !(turn > ROUNDING * scale) {
            return None;
        }
    }
    // With ρ² = 1 + e the point is |ρ − 1| ≤ |e| of the curve's own size off it in the plane.
    let bound = across.det_hypot(round * radii[0].max(radii[1])) + ROUNDING * (size + length(origin));
    bound.is_finite().then_some(bound)
}

/// How far `net` is, anywhere, from the ball about `centre`, no more than the number returned:
/// `None` where the kernel's certificate, which is what lets it keep a face as a piece of a ball,
/// refuses the net.
///
/// The certificate holds `|h|² − R² W²`, `h` a point's homogeneous arm, to `1e-12 (R max W)²` and
/// the rounding of working it out, so the arm is that much over `R W²` off the radius at most. It
/// is no bound of 0: the rounding is taken at the size of the points and the centre.
pub(super) fn off_ball(net: &Surface, centre: P3, radius: f64) -> Option<f64> {
    let (u_knots, v_knots, homogeneous) = net_points(net)?;
    let (mut arm, mut size, mut most, mut least) = (0.0_f64, 0.0_f64, 0.0_f64, f64::INFINITY);
    for h in homogeneous.iter().flatten() {
        let at = [h[0], h[1], h[2]];
        arm = arm.max(length(along(at, centre, -h[3])));
        size = size.max(length(at) + length(centre) * h[3]);
        (most, least) = (most.max(h[3]), least.min(h[3]));
    }
    let on = eval::Surface::RationalSpline { u_knots: u_knots.to_vec(), v_knots: v_knots.to_vec(), homogeneous };
    sphere::surface_on_sphere(&on, centre, radius, sphere::ON_SPHERE_REL_TOL).ok()?;
    let arm = arm.max(radius * most);
    let rounding = 8.0 * ROUNDING * arm * (arm + size);
    let bound = ((sphere::ON_SPHERE_REL_TOL * (radius * most) * (radius * most) + rounding) / (radius * least * least)).next_up();
    bound.is_finite().then_some(bound)
}

/// Whether every edge of face `face` is on the ball about `centre`, by the certificate the kernel
/// asks of them before it keeps the face as a piece of a ball.
pub(super) fn edges_on_ball(record: &Brep, face: usize, centre: P3, radius: f64) -> bool {
    let Some(f) = record.faces.get(face) else { return false };
    f.loops.iter().all(|l| match l {
        Loop::Edges { edges } => edges.iter().all(|u| {
            let on = |e: &solidcore_record::brep::Edge| {
                let (knots, homogeneous) = curve_points(e.nurbs.as_ref().unwrap_or(&e.curve))?;
                let on = eval::Curve::RationalSpline { knots: knots.to_vec(), homogeneous };
                sphere::curve_on_sphere(&on, centre, radius, sphere::ON_SPHERE_REL_TOL).ok()
            };
            record.edges.get(u.edge as usize).and_then(on).is_some()
        }),
        _ => true,
    })
}
