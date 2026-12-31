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
use solidcore_ops::{eval_curve, eval_surface};
use solidcore_record::brep::sweep::{SweepDefinition, SweepMap, SweepMotion};
use solidcore_record::brep::{Brep, Curve, Loop, Surface};

use super::cover::looked;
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
const TOO_LARGE: &str = "its net is too large to be compared with the wall over the whole of it";
/// How often a piece of an edge's net is halved to see that it runs one way, and how many halvings
/// one net is given over the two to a piece.
const HALVINGS: usize = 12;
const MORE_HALVINGS: usize = 4096;
/// How far past a whole turn a net that closes comes out by rounding: what solidcore's reading of
/// an edge's angles takes for a whole turn.
const WHOLE_TURN: f64 = 1e-12;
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

/// What is worked out and, number by number, no less than its rounding.
type Within<const D: usize> = ([f64; D], [f64; D]);

/// The polar form of the piece of a spline on its knots `k` and `k + 1`, at the `p` places `at`.
fn polar<const D: usize>(knots: &[f64], p: usize, points: &[[f64; D]], k: usize, at: &[f64]) -> Option<Within<D>> {
    let first = k.checked_sub(p)?;
    let mut d: Vec<Within<D>> = points.get(first..=k)?.iter().map(|x| (*x, [0.0; D])).collect();
    for (r, at) in (1..=p).zip(at) {
        for i in (r..=p).rev() {
            let (lo, hi) = (*knots.get(first + i)?, *knots.get(first + i + 1 + p - r)?);
            let f = (at - lo) / (hi - lo);
            let (before, off_before) = *d.get(i - 1)?;
            let (now, off) = d.get_mut(i)?;
            for (((x, e), y), ey) in now.iter_mut().zip(off).zip(before).zip(off_before) {
                // Past the piece's ends f is no share between 0 and 1, and the rounding grows.
                let made = 4.0 * f64::EPSILON * ((1.0 + f.abs()) * y.abs() + f.abs() * x.abs());
                *e = (1.0 - f).abs() * ey + f.abs() * *e + made;
                *x = (1.0 - f) * y + f * *x;
            }
        }
    }
    d.pop().filter(|(c, e)| c.iter().chain(e).all(|x| x.is_finite()))
}

/// The pieces of a spline of `points` control points that have a length, first to last: the place
/// of the knot each starts at, and its ends. A piece is known by that place and by nothing worked
/// out: a middle can round onto the next one's start.
pub(super) fn spans(knots: &[f64], p: usize, points: usize) -> impl Iterator<Item = (usize, [f64; 2])> + '_ {
    (p..points).filter_map(|k| Some((k, [*knots.get(k)?, *knots.get(k + 1)?]))).filter(|(_, q)| q[0] < q[1])
}

/// The piece of [`spans`] that all of `q` is on, the first and the last also for what is before
/// and after them; `None` where `q` is on two.
pub(super) fn span_on(knots: &[f64], p: usize, points: usize, q: [f64; 2]) -> Option<usize> {
    let (first, last) = (*knots.get(p)?, *knots.get(points)?);
    // The last knot at or before `q`'s start, and the last of those as far on as it.
    let from = if q[0] >= last { knots.partition_point(|t| looked(*t < last)) } else { knots.partition_point(|t| looked(*t <= q[0].max(first))) };
    let k = from.checked_sub(1).filter(|k| (p..points).contains(k))?;
    let end = *knots.get(k + 1)?;
    (end == last || q[1] <= end).then_some(k)
}

/// The Bernstein coefficients over `[a, b]`, which may fall and may leave the piece, of the piece of
/// a spline that starts at its knot `k` ([`spans`]), each with its rounding: the piece's polar form
/// at `a` and `b`.
pub(super) fn piece_within<const D: usize>(knots: &[f64], p: usize, points: &[[f64; D]], k: usize, [a, b]: [f64; 2]) -> Option<Vec<Within<D>>> {
    (0..=p).map(|j| polar(knots, p, points, k, &(1..=p).map(|r| if r <= p - j { a } else { b }).collect::<Vec<_>>())).collect()
}

/// No less than the place of a homogeneous point worked out as `h` is off by, each number of it
/// within `e`: `x / w - h / v = ((x - h) - (h / v) (w - v)) / w`. No number that is any use where
/// its weight is not seen to be over 0.
pub(super) fn out_by(h: &H, e: &H) -> f64 {
    let weight = h[3] - e[3];
    if !(weight > 0.0) {
        return f64::INFINITY;
    }
    (length([e[0], e[1], e[2]]) + length([h[0], h[1], h[2]]) / h[3] * e[3]) / weight * (1.0 + ROUNDING)
}

/// [`piece_within`] without the rounding, for what is compared with nothing.
#[cfg(test)]
pub(super) fn piece<const D: usize>(knots: &[f64], p: usize, points: &[[f64; D]], k: usize, over: [f64; 2]) -> Option<Vec<[f64; D]>> {
    Some(piece_within(knots, p, points, k, over)?.into_iter().map(|c| c.0).collect())
}

/// The knots and control points of a spline whose first piece starts at `lo` and whose last ends
/// at `hi`, each its own or past it: the same polynomials over longer pieces, with no knot where
/// they ended. A control point is its piece's polar form at the knots it is under, rounded: what is
/// made of it is its own curve, and is to be proved as that. `None` for a spline that does not
/// start and end on its first and last control points.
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
        let moved: Option<Vec<_>> = under.clone().map(|i| Some(polar(&knots, p, &points, k, long.get(i + 1..=i + p)?)?.0)).collect();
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

/// The places a net's domain is cut at ([`cuts`]).
struct Cuts {
    at: Vec<f64>,
    /// For each of `at`, how many breaks of each list are there or before it, the net's own knots
    /// first: which piece of each function follows it, known by counting.
    upto: Vec<Vec<usize>>,
}

/// The places a net's domain is cut at: its own knots there, `own`, and the breaks of what it is
/// compared with, `others`, each list by itself with no break twice. A break is one with a knot, or
/// with a break of the other list, where they are within `near`, the rounding of its place. Every
/// other two are over `4 near` apart, those just past the ends too, so between two cuts, but for
/// `near` at each, there is one piece of each function, and the count of the breaks before it says
/// which.
///
/// Refused where two breaks are not one and too close for that, and where more than `most` places
/// come together, before they are all gathered.
fn cuts(own: &[f64], others: &[Vec<f64>], near: f64, most: usize) -> Stated<Cuts> {
    let large = || Err(TOO_LARGE.to_owned());
    let (Some(first), Some(last)) = (own.first().copied(), own.last().copied()) else { return Err("its net has no domain".into()) };
    let mut all: Vec<(f64, usize)> = Vec::new();
    let mut count = Vec::with_capacity(others.len() + 1);
    for (list, from) in std::iter::once(own).chain(others.iter().map(Vec::as_slice)).enumerate() {
        count.push(from.iter().filter(|x| **x < first - 4.0 * near).count());
        let here = from.iter().filter(|x| **x >= first - 4.0 * near && **x <= last + 4.0 * near);
        all.extend(here.take(most.saturating_add(1)).map(|x| (*x, list)));
        if all.len() > most.saturating_mul(list + 1) {
            return large();
        }
    }
    all.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut at, mut upto) = (Vec::with_capacity(all.len()), Vec::with_capacity(all.len()));
    for together in all.chunk_by(|x, y| y.0 - x.0 <= 4.0 * near) {
        let mut lists: Vec<usize> = together.iter().map(|x| x.1).collect();
        lists.sort_unstable();
        let one = lists.windows(2).all(|w| w[0] < w[1]);
        let wide = together.first().zip(together.last()).map_or(0.0, |(x, y)| y.0 - x.0);
        if !one || !(wide <= near) {
            return Err("two breaks of its definition or its net are too close together to be told apart".into());
        }
        for (list, count) in count.iter_mut().enumerate() {
            *count += usize::from(lists.contains(&list));
        }
        if let Some((x, _)) = together.iter().min_by_key(|x| x.1).filter(|(x, _)| *x >= first && *x <= last) {
            at.push(*x);
            upto.push(count.clone());
        }
    }
    if at.len() > most { large() } else { Ok(Cuts { at, upto }) }
}

/// The piece after `upto` of a list's `breaks`, by its place among the pieces between them; from
/// the last where the list runs the other way (`turned`).
fn after(upto: usize, breaks: usize, turned: bool) -> Option<usize> {
    let i = if turned { breaks.checked_sub(upto + 1)? } else { upto.checked_sub(1)? };
    (i + 1 < breaks).then_some(i)
}

/// The knots of a net's domain, each once.
fn own_knots(knots: &[f64], p: usize) -> Option<Vec<f64>> {
    let mut at = knots.get(p..knots.len().checked_sub(p)?)?.to_vec();
    at.dedup();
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

    // A span of the turns: its middle, half its width and τ.
    let span = |i: usize| -> Option<(f64, f64, f64)> {
        let (from, to, h) = (*d.stations.get(i)?, *d.stations.get(i + 1)?, *d.half_angles.get(i)?);
        let half = 0.5 * (to - from);
        (half > 0.0 && h > 0.0 && h < 1.0).then(|| (0.5 * (from + to), half, (0.5 * h).det_tan()))
    };
    // The place of a turn angle where the taper breaks: the spans' own turn is even at their ends
    // alone. Two angles that come to one place are still two, and are refused as such.
    let mut angles = law.as_ref().map_or_else(Vec::new, |l| l.angles.clone());
    angles.dedup();
    let before = angles.partition_point(|x| *x <= t_first);
    let mut bends = Vec::new();
    for angle in angles.iter().filter(|x| **x > t_first && **x < t_last) {
        let (m, half, tau) = span(d.stations.partition_point(|s| s <= angle).checked_sub(1)?)?;
        bends.push((m + half * (0.5 * (angle - m)).det_tan() / tau - a[1]) / b[1]);
    }
    let bent = bends.len();
    let distinct = |of: &[f64], i: usize| {
        let mut of = of.to_vec();
        of.dedup();
        of.iter().map(|x| (x - a[i]) / b[i]).collect::<Vec<f64>>()
    };
    // A profile that jumps is off itself at the jump.
    let own = profile_knots.get(p..=profile.len())?;
    if own.windows(p + 1).any(|w| w[0] == w[p] && w[0] > w_first && w[0] < w_last) {
        return Some(Err("its profile is broken into pieces that need not meet".into()));
    }
    let most = MAX_COEFFICIENTS / (PARTS * (TURN_DEGREE + 1) * (p + 1));
    let breaks = distinct(own, 0);
    let profile_breaks = breaks.len();
    let Cuts { at: pieces, upto: in_pieces } = match cuts(&own_knots(across, p)?, &[breaks], near_w, most) {
        Ok(pieces) => pieces,
        Err(why) => return Some(Err(why)),
    };
    let most = most / pieces.len().max(grid.len()).max(1);
    let breaks = distinct(&d.stations, 1);
    let station_breaks = breaks.len();
    let Cuts { at: turns, upto: in_turns } = match cuts(&own_knots(turning, n)?, &[breaks, bends], near_t, most) {
        Ok(turns) => turns,
        Err(why) => return Some(Err(why)),
    };

    // The narrowest piece of either there is, the profile's from its own knots: those a net's end
    // stands on by rounding are among them.
    let (from, to) = (pieces.first()? - near_w, pieces.last()? + near_w);
    let narrowest = own
        .windows(2)
        .filter(|w| w[0] < w[1])
        .map(|w| [(w[0] - a[0]) / b[0], (w[1] - a[0]) / b[0]])
        .filter(|w| w[0].min(w[1]) <= to && w[0].max(w[1]) >= from)
        .map(|w| (w[1] - w[0]).abs())
        .chain(pieces.windows(2).map(|q| q[1] - q[0]))
        .fold(f64::INFINITY, f64::min);
    // The steepest the taper is anywhere, and the quickest the turn goes over its parameter: at
    // the middle of a span.
    let steepest = law.as_ref().map_or(0.0, |l| {
        let steps = l.angles.windows(2).zip(l.offsets.windows(2)).filter(|(_, d)| d[0] != d[1]);
        steps.fold(0.0_f64, |m, (a, d)| m.max(((d[1] - d[0]) / (a[1] - a[0])).abs()))
    });
    let quickest = d.stations.windows(2).zip(&d.half_angles).fold(1.0_f64, |m, (s, h)| m.max(4.0 * (0.5 * h).det_tan() / (s[1] - s[0])));
    let weights = profile.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), h| (lo.min(h[3]), hi.max(h[3])));
    if !(weights.0 > 0.0) {
        return None;
    }

    // The profile's own coefficients over each piece, from the axis's point.
    let profile_spans: Vec<usize> = spans(profile_knots, p, profile.len()).map(|s| s.0).collect();
    let across_spans: Vec<usize> = spans(across, p, grid.len()).map(|s| s.0).collect();
    let turning_spans: Vec<usize> = spans(turning, n, grid.first()?.len()).map(|s| s.0).collect();
    let station_spans: Vec<usize> = (0..d.half_angles.len()).filter(|i| d.stations.get(*i) < d.stations.get(i + 1)).collect();
    // Each piece across, with the net's own span it is on.
    let pieces_on: Vec<([f64; 2], usize)> = pieces
        .windows(2)
        .zip(&in_pieces)
        .map(|(q, upto)| Some(([q[0], q[1]], *across_spans.get(upto.first()?.checked_sub(1)?)?)))
        .collect::<Option<_>>()?;
    let profile: Vec<Vec<(P3, f64, H)>> = pieces
        .windows(2)
        .zip(&in_pieces)
        .map(|(q, upto)| {
            let k = *profile_spans.get(after(*upto.get(1)?, profile_breaks, b[0] < 0.0)?)?;
            let c = piece_within(profile_knots, p, &profile, k, [a[0] + b[0] * q[0], a[0] + b[0] * q[1]])?;
            Some(c.into_iter().map(|(h, e)| (along([h[0], h[1], h[2]], *origin, -h[3]), h[3], e)).collect())
        })
        .collect::<Option<_>>()?;
    let k = *axis;
    let rise = pitch / std::f64::consts::TAU;
    let (mut off, mut far, mut widest) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut kept: Option<([u64; 2], Basis)> = None;
    for (q, upto) in turns.windows(2).zip(&in_turns) {
        let [own, stations, bends] = upto.as_slice() else { return None };
        let on_net = *turning_spans.get(own.checked_sub(1)?)?;
        let (m, half, tau) = span(*station_spans.get(after(*stations, station_breaks, b[1] < 0.0)?)?)?;
        // The angles of the taper at or before this piece.
        let passed = before + if b[1] < 0.0 { bent.checked_sub(*bends)? } else { *bends };
        // The taper is straight between its angles, and still past them.
        let (out, slope, direction) = match law {
            None => (0.0, 0.0, [0.0; 3]),
            Some(l) => {
                let held = |i: usize| l.angles.get(i).zip(l.offsets.get(i));
                let from = passed.checked_sub(1).and_then(|i| angles.get(i)).and_then(|x| held(l.angles.partition_point(|y| y <= x).checked_sub(1)?));
                let to = angles.get(passed).and_then(|x| held(l.angles.partition_point(|y| y < x)));
                match (from, to) {
                    (Some((from, a)), Some((to, b))) => {
                        let slope = (b - a) / (to - from);
                        (a + slope * (m - from), slope, l.direction)
                    }
                    (None, Some((_, held))) | (Some((_, held)), None) => (*held, 0.0, l.direction),
                    (None, None) => return None,
                }
            }
        };
        let at = |i: usize| if i == PARTS { q[1] } else { q[0] + (q[1] - q[0]) * i as f64 / PARTS as f64 };
        for part in 0..PARTS {
            let q = [at(part), at(part + 1)];
            let t = q.map(|q| a[1] + b[1] * q);
            let x = t.map(|t| tau * (t - m) / half);
            widest = widest.max(x[0].abs()).max(x[1].abs());
            let key = x.map(f64::to_bits);
            let basis = match &kept {
                Some((of, basis)) if *of == key => *basis,
                _ => kept.insert((key, basis(x))).1,
            };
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
            // The net's lines over the turns, and by line the most any of its numbers is out by.
            let mut lines = Vec::with_capacity(grid.len());
            for row in &grid {
                let made = piece_within(turning, n, row, on_net, q)?;
                let out = made.iter().fold([0.0_f64; 4], |m, (_, e)| std::array::from_fn(|i| m[i].max(e[i])));
                lines.push((raised(&made.iter().map(|m| m.0).collect::<Vec<_>>(), TURN_DEGREE)?, out));
            }
            // Of a mean of them; twice, for a place a rounding past the piece's ends.
            let lines_out: H = lines.iter().fold([0.0; 4], |m, (_, e)| std::array::from_fn(|i| m[i].max(2.0 * e[i])));
            for (c, (q, on)) in profile.iter().zip(&pieces_on) {
                // Six vectors for each of the profile's coefficients, one for each polynomial.
                let of: Vec<([P3; 6], f64, H)> = c
                    .iter()
                    .map(|(v, w, e)| {
                        let [a0, a1, a2] = turned(along(*v, direction, out * w));
                        let [b0, b1, b2] = turned(direction.map(|x| x * slope * w));
                        let up = rise * w;
                        ([along(a0, k, up * m), a1, along(a2, k, up * m), along(b0, k, up), b1, along(b2, k, up)], *w, *e)
                    })
                    .collect();
                let (mut apart, mut weight, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
                for j in 0..=TURN_DEGREE {
                    let column: Vec<H> = lines.iter().map(|(row, _)| row.get(j).copied()).collect::<Option<_>>()?;
                    let got = piece_within(across, p, &column, *on, *q)?;
                    let share = 1.0 / (1.0 + tau * tau);
                    for ((h, e), (v, w, of_profile)) in got.iter().zip(&of) {
                        let w = share * w * (basis[0][j] + basis[2][j]);
                        let mut want = [0.0; 3];
                        for (v, b) in v.iter().zip(&basis) {
                            want = along(want, *v, share * b[j]);
                        }
                        let is = along([h[0], h[1], h[2]], *origin, -h[3]);
                        if !(w > 0.0 && h[3] > 0.0) {
                            return None;
                        }
                        // What the two are out by: the net's coefficient, and the profile's, turned,
                        // moved out and raised by its weight, under polynomials no more than 4 in
                        // all, twice that with the angle on them.
                        let net_out: H = std::array::from_fn(|i| e[i] + lines_out[i]);
                        let moved = |e: &H, by: f64| length([e[0], e[1], e[2]]) + by * e[3];
                        let by = out.abs() + slope.abs() + rise.abs() * (m.abs() + 1.0);
                        let out = moved(&net_out, length(*origin)) + 8.0 * moved(of_profile, length(*origin) + by);
                        let weight_out = net_out[3] + of_profile[3];
                        let (e, dw, r) = ((length(sub(is, want)) + out) / w, ((h[3] - w).abs() + weight_out) / w, length(is) / h[3]);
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

    // What the comparison itself rounds, what the angle's series leaves out, and what stands within
    // the rounding of a cut, where the piece compared may be the one beside the wall's own. There
    // the wall goes from the cut no faster than its rate, and neither does the piece compared,
    // which meets it: along the turns the rate of the turn, the rise and the steepest taper, those
    // of a piece passed over at the cut too; along the profile that of the narrowest piece,
    // carried on by as little.
    let ratio = weights.1 / weights.0;
    let far = far + off;
    let rate = far + rise.abs() + steepest;
    let past = near_w / narrowest;
    let turning = t_first.abs().max(t_last.abs());
    let rounding = ratio * ROUNDING * (length(*origin) + far + rate * (1.0 + turning))
        + 2.0 * near_t * b[1].abs() * quickest * rate
        + 4.0 * p as f64 * ratio * far * past * (1.0 + 2.0 * past).det_powi(i32::try_from(p).ok()?)
        + 2.0 * widest.det_powi(17) / 17.0 * (rise.abs() + steepest);
    let bound = (off + rounding).next_up();
    bound.is_finite().then_some(Ok(bound))
}

/// The first half and the second of a piece, by its Bernstein coefficients.
fn halved(c: &[P3]) -> [Vec<P3>; 2] {
    let (mut row, mut first, mut second) = (c.to_vec(), Vec::with_capacity(c.len()), Vec::with_capacity(c.len()));
    while let (Some(a), Some(b)) = (row.first(), row.last()) {
        first.push(*a);
        second.push(*b);
        row = row.windows(2).map(|w| sum(w[0], 0.5, w[1], 0.5, [0.0; 3], 0.0)).collect();
    }
    second.reverse();
    [first, second]
}

/// The angle a plane curve turns through about the origin, where it is proved to turn forward all
/// the way; `None` where it is not. `pieces`: the Bernstein coefficients of (X, Y), each within
/// `error`; what is third in them is not looked at. Any positive weight they are over changes no
/// angle.
///
/// The angle's rate has the sign of X Y' − Y X', whose own coefficients are all to be over 0 by
/// more than their rounding: one that is not halves the piece, and one still in doubt after
/// [`HALVINGS`] is not taken for forward. A piece whose coefficients are all on one side of a line
/// through the origin turns less than half way round, so its ends give its angle.
fn turns_forward(pieces: &[Vec<P3>], error: f64) -> Option<f64> {
    let mut room = 2 * pieces.len() + MORE_HALVINGS;
    let mut travel = 0.0;
    for whole in pieces {
        let p = whole.len().checked_sub(1).filter(|p| *p >= 1)?;
        let mut left = vec![(whole.clone(), 0)];
        while let Some((c, depth)) = left.pop() {
            let size = c.iter().fold(0.0_f64, |m, a| m.max(a[0].abs()).max(a[1].abs()));
            // Each halving averages p times over.
            let error = error + (depth * p) as f64 * f64::EPSILON * size;
            // A coefficient is a mean of X₁ Y₂ − Y₁ X₂, one of the two a difference: four products
            // of a number up to `size` and one up to twice it, and their own rounding.
            let doubt = 12.0 * size * error + 8.0 * (p + 8) as f64 * f64::EPSILON * size * size;
            let rate = |k: usize| {
                (k.saturating_sub(p - 1)..=k.min(p)).try_fold(0.0, |g, i| {
                    let (a, from, to) = (c.get(i)?, c.get(k - i)?, c.get(k - i + 1)?);
                    let turn = a[0] * (to[1] - from[1]) - a[1] * (to[0] - from[0]);
                    Some(g + choose(p, i) * choose(p - 1, k - i) / choose(2 * p - 1, k) * turn)
                })
            };
            let forward = (0..2 * p).all(|k| rate(k).is_some_and(|g| g > doubt));
            let (a, b) = (c.first()?, c.last()?);
            let middle = c.iter().fold([0.0; 2], |m, a| [m[0] + a[0], m[1] + a[1]]);
            let reach = middle[0].abs() + middle[1].abs();
            let beside = c.iter().all(|a| a[0] * middle[0] + a[1] * middle[1] > 2.0 * reach * (error + 8.0 * f64::EPSILON * size));
            if forward && beside {
                travel += (a[0] * b[1] - a[1] * b[0]).det_atan2(a[0] * b[0] + a[1] * b[1]);
            } else {
                room = room.checked_sub(1)?;
                if depth == HALVINGS {
                    return None;
                }
                left.extend(halved(&c).map(|half| (half, depth + 1)));
            }
        }
    }
    travel.is_finite().then_some(travel)
}

/// How far the spline `net` is, anywhere, from the line, circle or ellipse `curve`, no more than
/// the number returned; `None` where it is not known, or `net` is not proved to run along the curve
/// forward all the way, and no more than once round it: an edge on it is read by the angles of its
/// ends, which do not tell a turn from two.
pub(super) fn off_curve(curve: &Curve, net: &Curve) -> Option<f64> {
    let (knots, points) = curve_points(net)?;
    if !points.iter().all(|h| h.iter().all(|x| x.is_finite()) && h[3] > 0.0) {
        return None;
    }
    let p = degree(knots, points.len())?;
    // Each piece runs from its first knot to the one after, however near the two are, and starts
    // where the one before it ends: over a knot as often there as this the two share no point, and
    // one that jumps back is not run along one way.
    let at: Vec<(usize, [f64; 2])> = spans(knots, p, points.len()).collect();
    if at.windows(2).any(|w| w[1].0 - w[0].0 > p && points.get(w[0].0) != points.get(w[1].0 - p)) {
        return None;
    }
    let within = at.iter().map(|(k, q)| piece_within(knots, p, &points, *k, *q)).collect::<Option<Vec<_>>>()?;
    let pieces: Vec<Vec<H>> = within.iter().map(|c| c.iter().map(|c| c.0).collect()).collect();
    // What the coefficients, taken from `origin` and over `size`, and their weights are out by:
    // they are means of the control points.
    let error = |origin: P3, size: f64| {
        let most = points.iter().fold(0.0_f64, |m, h| m.max((length([h[0], h[1], h[2]]) + length(origin) * h[3]) / size + h[3]));
        let made = within.iter().flatten().fold(0.0_f64, |m, (_, e)| m.max((length([e[0], e[1], e[2]]) + length(origin) * e[3]) / size + e[3]));
        made + 16.0 * f64::EPSILON * most
    };
    let (origin, x, y, radii) = match curve {
        Curve::Line { start, end } => {
            let u = unit(sub(*end, *start))?;
            // The distance from a line is convex.
            let (mut off, mut size) = (0.0_f64, 0.0_f64);
            for (h, e) in within.iter().flatten() {
                let v = sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], *start);
                size = size.max(length(v));
                off = off.max(length(along(v, u, -dot(v, u))) + out_by(h, e));
            }
            // The place S/W along it goes the way (W, S) turns about the origin. From the net's own
            // start and of its own length, so that a piece far along the line is as good as any.
            let (h, l) = (pieces.first()?.first()?, pieces.last()?.last()?);
            let from = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
            let long = dot(sub([l[0] / l[3], l[1] / l[3], l[2] / l[3]], from), u);
            let bound = off + ROUNDING * (size + length(*start));
            if !(long > bound && bound.is_finite()) {
                return None;
            }
            let places = |c: &Vec<H>| c.iter().map(|h| [h[3], dot(along([h[0], h[1], h[2]], from, -h[3]), u) / long, 0.0]).collect();
            turns_forward(&pieces.iter().map(places).collect::<Vec<_>>(), error(from, long))?;
            return Some(bound);
        }
        Curve::Circle { frame, radius } => (frame.origin, frame.x_axis, frame.y_axis, [*radius; 2]),
        Curve::Ellipse { frame, radii } => (frame.origin, frame.x_axis, frame.y_axis, *radii),
        _ => return None,
    };
    let up = cross(x, y);
    let (mut across, mut round, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut flats = Vec::with_capacity(pieces.len());
    let least = radii[0].min(radii[1]);
    for c in &within {
        // In the unit circle's plane: (X, Y, W), and what they are out by together.
        let mut out = Vec::with_capacity(c.len());
        let flat: Vec<P3> = c
            .iter()
            .map(|(h, e)| {
                let v = along([h[0], h[1], h[2]], origin, -h[3]);
                across = across.max((dot(v, up) / h[3]).abs() + out_by(h, e));
                out.push((length([e[0], e[1], e[2]]) + length(origin) * e[3]) / least + e[3]);
                size = size.max(length(v) / h[3]);
                [dot(v, x) / radii[0], dot(v, y) / radii[1], h[3]]
            })
            .collect();
        // X² + Y² − W² over W², coefficient by coefficient.
        for k in 0..=2 * p {
            let (mut f, mut w, mut doubt) = (0.0, 0.0, 0.0);
            for i in k.saturating_sub(p)..=k.min(p) {
                let (a, b) = (flat.get(i)?, flat.get(k - i)?);
                let (off_a, off_b) = (*out.get(i)?, *out.get(k - i)?);
                let most = |a: &P3| a[0].abs() + a[1].abs() + a[2];
                let c = choose(p, i) * choose(p, k - i) / choose(2 * p, k);
                f += c * (a[0] * b[0] + a[1] * b[1] - a[2] * b[2]);
                w += c * a[2] * b[2];
                doubt += c * (most(a) * off_b + most(b) * off_a + off_a * off_b);
            }
            let e = (f.abs() + 2.0 * doubt) / w;
            if !e.is_finite() {
                return None;
            }
            round = round.max(e);
        }
        flats.push(flat);
    }
    if turns_forward(&flats, error(origin, radii[0].min(radii[1])))? > std::f64::consts::TAU + WHOLE_TURN {
        return None;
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
    let (_, _, homogeneous) = net_points(net)?;
    let (mut arm, mut size, mut most, mut least) = (0.0_f64, 0.0_f64, 0.0_f64, f64::INFINITY);
    for h in homogeneous.iter().flatten() {
        let at = [h[0], h[1], h[2]];
        arm = arm.max(length(along(at, centre, -h[3])));
        size = size.max(length(at) + length(centre) * h[3]);
        (most, least) = (most.max(h[3]), least.min(h[3]));
    }
    // Each coefficient of the certificate is within this of 0, of the radius squared.
    let within = eval_surface::on_sphere(net, centre, radius).ok()?;
    let arm = arm.max(radius * most);
    let rounding = 8.0 * ROUNDING * arm * (arm + size);
    let bound = ((within * (radius * most) * (radius * most) + rounding) / (radius * least * least)).next_up();
    bound.is_finite().then_some(bound)
}

/// Whether every edge of face `face` is on the ball about `centre`, by the certificate the kernel
/// asks of them before it keeps the face as a piece of a ball.
pub(super) fn edges_on_ball(record: &Brep, face: usize, centre: P3, radius: f64) -> bool {
    let Some(f) = record.faces.get(face) else { return false };
    f.loops.iter().all(|l| match l {
        Loop::Edges { edges } => edges.iter().all(|u| {
            let on = |e: &solidcore_record::brep::Edge| eval_curve::on_sphere(e.nurbs.as_deref().unwrap_or(&e.curve), centre, radius).ok();
            record.edges.get(u.edge as usize).and_then(on).is_some()
        }),
        _ => true,
    })
}
