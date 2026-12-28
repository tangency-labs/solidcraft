//! A part of a B-spline curve between two of its places, on as many control points as every other
//! part of that curve, and the places of a curve nearest a point.
//!
//! A part follows its curve: its ends move along it, over its knots, and what else refers to the
//! part's control points by number must go on doing so. So the count is the caller's, and what a
//! part has too few of is made up with knots that change nothing (Boehm insertion).

use std::borrow::Cow;

use super::{
    bezier_point, binomial, check_knots, find_span, insert_knot, insert_to_multiplicity, invalid,
    segment, subdivide, HPoint, SplineResult,
};
use cad_geom::det::DetMath;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// How near a knot, as a share of the domain, an end of a part is that knot: a rounding of the
/// place's search. Only where the curve goes no farther than [`KNOT_REACH`] up to there: a span
/// this narrow can still be a long way.
const AT_KNOT: f64 = 1e-12;
/// How far the curve goes at most between an end of a part and the knot it is taken for, as a share
/// of how far its control points reach. A curve that runs evenly goes a thousandth of that.
const KNOT_REACH: f64 = 1e-9;
/// The shortest part, as a share of the domain.
const SHORTEST: f64 = 1e-9;
/// The share of a span below which a part of it is one place.
const ONE_POINT: f64 = 1.0 / (1_u64 << 50) as f64;
/// Two places this near each other, as a share of a span, are one found from both sides of a joint.
const SAME_PLACE: f64 = 1e-7;
/// The most parts looked at for each span, on average. A span is halved at the places where the
/// distance turns, of which it has fewer than three times its degree, 50 times each at the most.
const MOST_PARTS: usize = 1 << 14;

/// The domain `[knots[p], knots[n]]` of a clamped B-spline, or why it is not one.
fn clamped_domain(p: usize, knots: &[f64], n: usize) -> SplineResult<(f64, f64)> {
    check_knots(knots)?;
    if p == 0 || n <= p || knots.len() != n + p + 1 {
        return invalid("knot and control point counts do not match the degree");
    }
    match (knots.first(), knots.get(p), knots.get(n), knots.last()) {
        (Some(a), Some(&lo), Some(&hi), Some(b)) if *a == lo && *b == hi && lo < hi => Ok((lo, hi)),
        _ => invalid("the curve is not clamped at its ends"),
    }
}

/// The clamped curves of degree `p` one after the other as one: each starts where the one before
/// ends (its first point gives way to that end), over the domain that follows on. The joints keep
/// full knots, so no point moves. The weights of a curve are scaled by one factor to agree with the
/// one before at the joint, which moves none either.
pub fn joined(
    p: usize,
    curves: &[(Vec<f64>, Vec<HPoint>)],
) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
    let (mut k, mut c): (Vec<f64>, Vec<HPoint>) = (Vec::new(), Vec::new());
    let mut end = 0.0;
    for (knots, ctrl) in curves {
        let (lo, hi) = clamped_domain(p, knots, ctrl.len())?;
        let Some(first) = ctrl.first() else {
            return invalid("no control points");
        };
        // Without the last knot, which the first knots of the next curve stand for.
        let open = knots.split_last().map_or(&[][..], |(_, rest)| rest);
        let Some(last) = c.last().copied() else {
            k.extend_from_slice(open);
            c.extend_from_slice(ctrl);
            end = hi;
            continue;
        };
        let factor = last.w / first.w;
        if !(factor.is_finite() && factor > 0.0) {
            return invalid("a weight is not positive");
        }
        let from = end;
        k.extend(open.iter().skip(p + 1).map(|x| from + (x - lo)));
        c.extend(ctrl.iter().skip(1).map(|q| *q * factor));
        end = from + (hi - lo);
    }
    k.push(end);
    clamped_domain(p, &k, c.len())?;
    Ok((k, c))
}

/// How the points of a curve were carried to those of the same curve read again: run the other way
/// or not, and, for a closed curve, the share of its length the new reading starts further on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Carried {
    /// The new reading runs the other way.
    pub reversed: bool,
    /// Where the old start is on the new reading, as a share of its length from its start.
    pub shift: f64,
}

/// The sum of squares left between `old` and `new` after the best turn and move in the plane, and
/// before it.
fn left_over(pairs: &[(Vec3, Vec3)]) -> [f64; 2] {
    let n = pairs.len().max(1) as f64;
    let (a, b) = pairs
        .iter()
        .fold((Vec3::ZERO, Vec3::ZERO), |(a, b), (p, q)| (a + *p, b + *q));
    let (a, b) = (a * (1.0 / n), b * (1.0 / n));
    let (mut size, mut along, mut across, mut moved) = (0.0, 0.0, 0.0, 0.0);
    for (p, q) in pairs {
        let (u, v) = (*p - a, *q - b);
        size += u.dot(u) + v.dot(v);
        along += u.dot(v);
        across += u.x * v.y - u.y * v.x;
        moved += (*q - *p).dot(*q - *p);
    }
    [(size - 2.0 * along.det_hypot(across)).max(0.0), moved]
}

/// At how many even steps of its length a curve is compared with another reading of it.
const SAMPLES: usize = 32;

fn share(i: usize) -> f64 {
    i as f64 / SAMPLES as f64
}

/// The points of a curve at even shares of its length, but for a closed curve's end, its start.
fn sampled(curve: &impl Fn(f64) -> Option<Vec3>, closed: bool) -> Option<Vec<Vec3>> {
    let last = if closed { SAMPLES - 1 } else { SAMPLES };
    (0..=last).map(|i| curve(share(i))).collect()
}

/// Each point of `from` ([`sampled`]) with the one that `new` has in its place when read as `r`.
fn paired(
    from: &[Vec3],
    new: &impl Fn(f64) -> Option<Vec3>,
    closed: bool,
    r: Carried,
) -> Option<Vec<(Vec3, Vec3)>> {
    let pair = |(i, p): (usize, &Vec3)| {
        let s = if r.reversed {
            r.shift - share(i)
        } else {
            r.shift + share(i)
        };
        let s = if closed {
            s.rem_euclid(1.0)
        } else {
            s.clamp(0.0, 1.0)
        };
        Some((*p, new(s)?))
    };
    from.iter().enumerate().map(pair).collect()
}

/// What two sums of squares over `from` may differ by and still be one.
fn rounding(from: &[Vec3]) -> f64 {
    let steps = from.iter().zip(from.iter().skip(1));
    1e-9 * steps.map(|(a, b)| (*b - *a).dot(*b - *a)).sum::<f64>()
}

/// The two curves of `pairs`, each about its own centre.
fn centred(pairs: Vec<(Vec3, Vec3)>) -> Vec<(Vec3, Vec3)> {
    let n = pairs.len().max(1) as f64;
    let (a, b) = pairs
        .iter()
        .fold((Vec3::ZERO, Vec3::ZERO), |(a, b), (p, q)| (a + *p, b + *q));
    let (a, b) = (a * (1.0 / n), b * (1.0 / n));
    pairs.into_iter().map(|(p, q)| (p - a, q - b)).collect()
}

/// How alike the shapes of the two curves of `pairs` ([`centred`]) are, whatever a move, a turn or a
/// scale does to one of them: the cosine of the angle between them (Kendall's distance between
/// planar shapes), 1 for one shape.
fn likeness(pairs: &[(Vec3, Vec3)]) -> f64 {
    let (mut old, mut new, mut along, mut across) = (0.0, 0.0, 0.0, 0.0);
    for (u, v) in pairs {
        old += u.dot(*u);
        new += v.dot(*v);
        along += u.dot(*v);
        across += u.x * v.y - u.y * v.x;
    }
    let size = (old * new).sqrt();
    if size > 0.0 {
        (along.det_hypot(across) / size).min(1.0)
    } else {
        0.0
    }
}

/// Whether a closed curve through `points` (about its centre) goes round counterclockwise. `None`
/// where it goes as much one way as the other, but for rounding, as a figure eight with equal loops
/// does.
fn way_round(points: &[Vec3]) -> Option<bool> {
    let next = points.iter().skip(1).chain(points.first());
    let twice_area: f64 = points
        .iter()
        .zip(next)
        .map(|(p, q)| p.x * q.y - q.x * p.y)
        .sum();
    let size: f64 = points.iter().map(|p| p.dot(*p)).sum();
    (twice_area.abs() > ONE_PLACE * size).then_some(twice_area > 0.0)
}

/// The square of the sine of the angle ([`likeness`]) below which two shapes are one, up to rounding.
const ONE_SHAPE: f64 = 1e-9;

/// The share of a curve's length within which two places are one, up to rounding, and the share of
/// the square of its size below which its area is none.
const ONE_PLACE: f64 = 1e-6;

/// As [`carried`], for a curve with a start of its own, which reads as before (moved, turned,
/// scaled or mirrored) unless it was reversed. `None` where neither explains `new`.
///
/// It reads as before while an open curve runs roughly the way it did, and a closed one goes round
/// the way it did. A closed one that goes round neither way does where its points are nearer to where
/// they were than reversed, with only the centres put together. Else a reading is told by its shape:
/// `new` must be nearer to it than half way to the other reading of `old`.
///
/// It counts as reversed only where `new` is nearer to the reversed curve than half way to the turned
/// one and to the mirrored one. Where the reversed curve is one of those itself (an S, or an arch and
/// its mirror image) the shape can't set the two apart: it counts as reversed, so what is on it stays
/// in place. An open curve with an end where that end was reads as before unless the shape sets the
/// reversed reading apart from both others. That the two ends are each where the other was says
/// nothing alone: a curve turned half round and then reshaped has them there too.
/// `start`: where a reversed closed curve has the start it had, if that is known.
pub fn carried_from_start(
    old: impl Fn(f64) -> Option<Vec3>,
    new: impl Fn(f64) -> Option<Vec3>,
    closed: bool,
    start: Option<f64>,
) -> Option<Carried> {
    let onward = Carried::default();
    let (a, b, c, d) = (old(0.0)?, old(1.0)?, new(0.0)?, new(1.0)?);
    if !closed && (b - a).dot(d - c) >= 0.0 {
        return Some(onward);
    }
    let from = sampled(&old, closed)?;
    let as_before = centred(paired(&from, &new, closed, onward)?);
    let ways = if closed {
        let (was, now): (Vec<Vec3>, Vec<Vec3>) = as_before.iter().copied().unzip();
        way_round(&was).zip(way_round(&now))
    } else {
        None
    };
    if ways.is_some_and(|(was, now)| was == now) {
        return Some(onward);
    }
    let back = match start {
        _ if !closed => Carried {
            reversed: true,
            shift: 1.0,
        },
        Some(shift) => Carried {
            reversed: true,
            shift,
        },
        None => carried(&old, &new, closed, Some(true))?,
    };
    let reversed = centred(paired(&from, &new, closed, back)?);
    let along = |pairs: &[(Vec3, Vec3)]| pairs.iter().map(|(p, q)| p.dot(*q)).sum::<f64>();
    let nearer_as_before = closed && along(&as_before) > along(&reversed);
    if ways.is_none() && nearer_as_before {
        return Some(onward);
    }
    // How alike the curves of `pairs` are, and the first and the mirror image of the second.
    let both = |pairs: &[(Vec3, Vec3)]| {
        let mirrored: Vec<(Vec3, Vec3)> = pairs
            .iter()
            .map(|(p, q)| (*p, Vec3::new(q.x, -q.y, q.z)))
            .collect();
        [likeness(pairs), likeness(&mirrored)]
    };
    let now = both(&as_before);
    let reversed = likeness(&reversed);
    // And how alike `old` itself is to its reversed reading, which is how far apart the two are.
    let apart = both(&centred(paired(&from, &old, closed, back)?));
    // The cosine of twice an angle is twice the square of its cosine, less 1.
    let differ = |other: f64| 1.0 - other * other > ONE_SHAPE;
    let told = |by: f64, other: f64| differ(other) && 2.0 * by * by - 1.0 > other;
    if now
        .into_iter()
        .zip(apart)
        .any(|(by, other)| told(by, other))
    {
        return Some(onward);
    }
    let steps = from.iter().zip(from.iter().skip(1));
    let near = ONE_PLACE * steps.map(|(p, q)| p.dist(*q)).sum::<f64>();
    let is = |p: Vec3, q: Vec3| p.dist(q) <= near;
    if !closed && (is(a, c) || is(b, d)) {
        let clearly = apart.into_iter().all(|other| told(reversed, other));
        return Some(if clearly { back } else { onward });
    }
    let [turned, mirrored] = apart;
    // The shape would fit both: a figure eight whose larger loop became the smaller one.
    let [as_drawn, _] = now;
    if nearer_as_before && told(as_drawn, turned.min(mirrored)) {
        return Some(onward);
    }
    let clearly = apart
        .into_iter()
        .all(|other| !differ(other) || told(reversed, other));
    let alike = !differ(turned) && !differ(mirrored);
    (clearly && !(alike && differ(reversed))).then_some(back)
}

/// Which way the planar curve `old` was read again as `new`, both given by the point at a share of
/// their length: as itself, reversed, or (`closed`) from another start. A turn and a move of the
/// whole curve tell nothing about its reading, so the reading that such a motion explains best is
/// taken; of readings it explains equally well (a symmetric curve), the one that moved least.
/// `turned`: only the reversed readings (`true`) or the others, where that is known already.
pub fn carried(
    old: impl Fn(f64) -> Option<Vec3>,
    new: impl Fn(f64) -> Option<Vec3>,
    closed: bool,
    turned: Option<bool>,
) -> Option<Carried> {
    let from = sampled(&old, closed)?;
    let judged = |r: Carried| Some(left_over(&paired(&from, &new, closed, r)?));
    let shifts = |reversed: bool| {
        if closed {
            (0..SAMPLES).map(share).collect()
        } else {
            vec![if reversed { 1.0 } else { 0.0 }]
        }
    };
    let mut tried: Vec<(Carried, [f64; 2])> = Vec::new();
    let ways = [false, true].into_iter();
    for reversed in ways.filter(|way| turned.is_none_or(|t| t == *way)) {
        for shift in shifts(reversed) {
            let r = Carried { reversed, shift };
            tried.push((r, judged(r)?));
        }
    }
    let same = rounding(&from);
    let least = |tried: &[(Carried, [f64; 2])]| {
        let best = tried
            .iter()
            .map(|(_, [left, _])| *left)
            .fold(f64::INFINITY, f64::min);
        tried
            .iter()
            .filter(|(_, [left, _])| *left <= best + same)
            .min_by(|a, b| a.1[1].total_cmp(&b.1[1]))
            .copied()
    };
    let (mut best, [left, _]) = least(&tried)?;
    if !closed || left <= same {
        return Some(best);
    }
    // The start may lie between two samples: the shift is narrowed down between them.
    let (mut a, mut b) = (best.shift - share(1), best.shift + share(1));
    for _ in 0..40 {
        let third = (b - a) / 3.0;
        let at = |shift: f64| judged(Carried { shift, ..best }).map(|[left, _]| left);
        if at(a + third)? <= at(b - third)? {
            b -= third;
        } else {
            a += third;
        }
    }
    let finer = Carried {
        shift: (0.5 * (a + b)).rem_euclid(1.0),
        ..best
    };
    if judged(finer)?[0] < left - same {
        best = finer;
    }
    Some(best)
}

/// As [`carried`], for an edge of a body: a rebuild can give it either direction, and its sketch can
/// be mirrored. So an open one that is reversed by that, with its ends the other way round, is so only
/// where [`carried_from_start`] tells it too. `None` where that tells nothing.
pub fn carried_edge(
    old: impl Fn(f64) -> Option<Vec3>,
    new: impl Fn(f64) -> Option<Vec3>,
    closed: bool,
) -> Option<Carried> {
    let read = carried(&old, &new, closed, None)?;
    let turned = (old(1.0)? - old(0.0)?).dot(new(1.0)? - new(0.0)?) < 0.0;
    if read.reversed && !closed && turned {
        return carried_from_start(old, new, false, None);
    }
    Some(read)
}

/// The same curve on `count` control points: a knot goes in the middle of the widest span, the
/// first of equals, until it has them. One that has as many already is as it was.
pub fn padded(
    p: usize,
    knots: Vec<f64>,
    ctrl: Vec<HPoint>,
    count: usize,
) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
    let (mut k, mut c) = (knots, ctrl);
    while c.len() < count {
        let widest = k
            .windows(2)
            .filter_map(|w| if let [a, b] = w { Some((*a, *b)) } else { None })
            .fold(None, |best: Option<(f64, f64)>, (a, b)| {
                if best.is_none_or(|(x, y)| b - a > y - x) {
                    Some((a, b))
                } else {
                    best
                }
            });
        let Some((a, b)) = widest.filter(|(a, b)| b > a) else {
            return invalid("the curve has no span");
        };
        let middle = a + 0.5 * (b - a);
        if !(a < middle && middle < b) {
            return invalid("the curve's spans are too narrow to divide");
        }
        (k, c) = insert_knot(p, &k, &c, middle)?;
    }
    Ok((k, c))
}

/// Whether the curve goes no farther than [`KNOT_REACH`] between the parameters `u` and `v` of one
/// span. With the control points `P` that shape the span, their weights `w` and the origin at a point
/// `C` of the curve, its derivative there is `Σ N p (w' (P' − P) + (w' − w) (P − C)) / gap / w(u)`,
/// over neighbours `P`, `P'` and the knots `gap` apart they are blended over. The `N` add up to one,
/// `C` is among the `P`, and `w(u)` is at least the least weight.
fn is_short(p: usize, knots: &[f64], ctrl: &[HPoint], u: f64, v: f64) -> bool {
    let bound = || {
        let first = find_span(knots, p, ctrl.len(), u.min(v))?.checked_sub(p)?;
        let points = ctrl.get(first..=first + p)?;
        let at: Vec<(Vec3, f64)> = points
            .iter()
            .map(|h| (h.w > 0.0).then(|| Some((h.project()?, h.w))).flatten())
            .collect::<Option<_>>()?;
        let (start, _) = *at.first()?;
        let across = 2.0 * at.iter().map(|(q, _)| q.dist(start)).fold(0.0, f64::max);
        let least = at.iter().map(|(_, w)| *w).fold(f64::INFINITY, f64::min);
        let mut fastest = 0.0_f64;
        for (j, pair) in at.windows(2).enumerate() {
            let [(a, wa), (b, wb)] = pair else {
                return None;
            };
            let gap = knots.get(first + j + p + 1)? - knots.get(first + j + 1)?;
            fastest = fastest.max((wb * a.dist(*b) + (wb - wa).abs() * across) / gap);
        }
        Some(p as f64 * fastest / least * (u - v).abs())
    };
    let Some(origin) = ctrl.first().and_then(|h| h.project()) else {
        return false;
    };
    let reach = ctrl
        .iter()
        .filter_map(|h| h.project())
        .map(|q| q.dist(origin))
        .fold(0.0, f64::max);
    bound().is_some_and(|far| far <= KNOT_REACH * reach)
}

/// The part of a clamped curve from the parameter `from` to `to`, on `count` control points and
/// the domain `[0, 1]`: the curve itself, exact up to rounding, run backwards where `to < from`.
///
/// # Errors
/// A part of (nearly) no length, one past the curve's ends, or one that needs more than `count`
/// points.
pub fn part(
    p: usize,
    knots: &[f64],
    ctrl: &[HPoint],
    from: f64,
    to: f64,
    count: usize,
) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
    let (lo, hi) = clamped_domain(p, knots, ctrl.len())?;
    let near = AT_KNOT * (hi - lo);
    let is_knot = |k: f64, u: f64| k == u || is_short(p, knots, ctrl, k, u);
    let on_knot = |u: f64| {
        let after = knots.partition_point(|k| *k < u);
        [after.checked_sub(1), Some(after)]
            .into_iter()
            .flatten()
            .filter_map(|i| knots.get(i).copied())
            .filter(|k| (k - u).abs() <= near && is_knot(*k, u))
            .min_by(|a, b| (a - u).abs().total_cmp(&(b - u).abs()))
            .unwrap_or(u)
    };
    let (a, b) = (on_knot(from.min(to)), on_knot(from.max(to)));
    if !(b - a >= SHORTEST * (hi - lo)) {
        return invalid("the part has no length");
    }
    let (k, c) = segment(p, knots, ctrl, a, b)?;
    let (k, mut c) = padded(p, k, c, count)?;
    if c.len() > count {
        return invalid("the part has more control points than it was given");
    }
    // Weights as shares of the greatest: insertion is linear in them, and so is the point.
    let most = c.iter().map(|q| q.w).fold(0.0, f64::max);
    if most > 0.0 && most.is_finite() {
        for q in &mut c {
            *q = *q * (1.0 / most);
        }
    }
    let scaled = |x: f64| {
        if x <= a {
            0.0
        } else if x >= b {
            1.0
        } else {
            (x - a) / (b - a)
        }
    };
    let mut k: Vec<f64> = k.into_iter().map(scaled).collect();
    if to < from {
        c.reverse();
        k.reverse();
        for x in &mut k {
            *x = 1.0 - *x;
        }
    }
    Ok((k, c))
}

/// `h` as seen from `q`: the weighted way there.
fn seen_from(h: HPoint, q: Vec3) -> HPoint {
    let way = h.xyz() - q * h.w;
    HPoint {
        x: way.x,
        y: way.y,
        z: way.z,
        w: h.w,
    }
}

/// The Bernstein coefficients of the product of two polynomials given by theirs.
fn product<T: Copy>(a: &[T], b: &[T], times: impl Fn(T, T) -> f64) -> Vec<f64> {
    let row = |n: usize| -> Vec<f64> { (0..n).map(|k| binomial(n - 1, k)).collect() };
    let (ra, rb) = (row(a.len()), row(b.len()));
    let rows = row((a.len() + b.len()).saturating_sub(1));
    let mut sums = vec![0.0; rows.len()];
    for (i, (x, cx)) in a.iter().zip(&ra).enumerate() {
        for (sum, (y, cy)) in sums.iter_mut().skip(i).zip(b.iter().zip(&rb)) {
            *sum += cx * cy * times(*x, *y);
        }
    }
    sums.iter().zip(&rows).map(|(sum, c)| sum / c).collect()
}

/// How the distance to a point goes along a part of a curve, from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Run {
    /// It stays the same, as far as rounding tells.
    Level,
    Rises,
    Falls,
    /// It falls up to this share of the part and rises from there.
    Dips(f64),
    /// It rises and then falls.
    Peaks,
    /// It may turn more than once.
    Unclear,
}

/// How the distance from the origin goes along the Bézier curve `c`, whose points, without their
/// weights, are off by `rounding` at most.
///
/// With `B` the weighted coordinates and `w` the weight, the distance's square is `B·B / w²`, and its
/// derivative has the sign of `w B·B' − w' B·B`. A polynomial has no more roots between 0 and 1 than
/// its Bernstein coefficients have changes of sign, and as many less an even number: none tells that
/// the distance runs one way, and one that it turns once.
///
/// A coefficient counts as zero where `rounding` could give it either sign. Each point is off by its
/// own weight's worth, so what that makes of a coefficient is bounded with the weights in it, and
/// where they all count as zero the distance changes by a few times `rounding` only.
fn run_of(c: &[HPoint], rounding: f64) -> Run {
    fn pairs<T: Copy>(v: &[T], of: impl Fn(T, T) -> T) -> Vec<T> {
        v.iter()
            .zip(v.iter().skip(1))
            .map(|(a, b)| of(*a, *b))
            .collect()
    }
    let scalars = |a: &[f64], b: &[f64]| product(a, b, |x, y| x * y);
    let sums = |a: &[f64], b: &[f64], times: f64| -> Vec<f64> {
        a.iter().zip(b).map(|(x, y)| x + times * y).collect()
    };
    let way: Vec<Vec3> = c.iter().map(|h| h.xyz()).collect();
    let weight: Vec<f64> = c.iter().map(|h| h.w).collect();
    let weight_on = pairs(&weight, |a, b| b - a);
    let along = product(&way, &pairs(&way, |a, b| b - a), |a, b| a.dot(b));
    // The same sums of sizes, one factor of each product an error.
    let size: Vec<f64> = way.iter().map(|v| v.len()).collect();
    let (size_both, weight_both) = (pairs(&size, |a, b| a + b), pairs(&weight, |a, b| a + b));
    let along_off = sums(
        &scalars(&weight, &size_both),
        &scalars(&size, &weight_both),
        1.0,
    );
    let (slope, off) = if weight_on.iter().all(|w| *w == 0.0) {
        (along, along_off)
    } else {
        let square = product(&way, &way, |a, b| a.dot(b));
        let square_off = scalars(&weight, &size);
        (
            sums(
                &scalars(&weight, &along),
                &scalars(&weight_on, &square),
                -1.0,
            ),
            sums(
                &scalars(&weight, &along_off),
                &scalars(&weight_both, &square_off),
                2.0,
            ),
        )
    };
    // What a rounding could turn is zero for the root too: its sign would make another one.
    let slope: Vec<f64> = slope
        .iter()
        .zip(&off)
        .map(|(x, off)| {
            if x.abs() <= 3.0 * rounding * off {
                0.0
            } else {
                *x
            }
        })
        .collect();
    let (mut first, mut last, mut turns) = (None::<bool>, None::<bool>, 0_usize);
    for x in slope.iter().filter(|x| **x != 0.0) {
        let rises = *x > 0.0;
        if last.is_some_and(|l| l != rises) {
            turns += 1;
        }
        first = first.or(Some(rises));
        last = Some(rises);
    }
    match (first, turns) {
        (None, _) => Run::Level,
        (Some(true), 0) => Run::Rises,
        (Some(false), 0) => Run::Falls,
        (Some(false), 1) => Run::Dips(turn_of(&slope)),
        (Some(true), 1) => Run::Peaks,
        _ => Run::Unclear,
    }
}

/// Where the polynomial with these Bernstein coefficients, which has one root between 0 and 1 and is
/// negative before it, has that root. One nearer to 1 than numbers go is the last number before 1:
/// next to no weight at the end takes the curve a long way from there to its end.
fn turn_of(coefficients: &[f64]) -> f64 {
    let value = |x: f64| {
        let mut row = coefficients.to_vec();
        while row.len() > 1 {
            row = row
                .windows(2)
                .filter_map(|w| {
                    if let [a, b] = w {
                        Some(a * (1.0 - x) + b * x)
                    } else {
                        None
                    }
                })
                .collect();
        }
        row.first().copied().unwrap_or(0.0)
    };
    let (mut a, mut b) = (0.0, 1.0);
    loop {
        let middle = 0.5 * (a + b);
        if !(a < middle && middle < b) {
            return a;
        }
        if b - a <= f64::EPSILON * 0.25 {
            return middle;
        }
        let at = value(middle);
        if at == 0.0 {
            return middle;
        }
        if at > 0.0 {
            b = middle;
        } else {
            a = middle;
        }
    }
}

/// A place on one of several spans in a row, and how far it is from the point it was sought for.
#[derive(Clone, Copy, Debug)]
struct Near {
    span: usize,
    /// Its share of the span.
    share: f64,
    off: f64,
}

/// The places where the distance to a point is least among those round them, of a curve walked
/// from its start a part at a time.
#[derive(Default)]
struct Dips {
    found: Vec<Near>,
    /// Where the walk is, and the least place of the level or falling stretch that leads there:
    /// `None` where the distance rises to there.
    reached: Option<((usize, f64), Option<Near>)>,
}

impl Dips {
    /// On over the part from `start` to `end`. Where the walk is elsewhere, what lies between is too
    /// far off to matter.
    fn walk(&mut self, run: Run, start: Near, end: Near, dip: Option<Near>) {
        let before = match self.reached.take() {
            Some((at, least)) if at == (start.span, start.share) => least,
            elsewhere => {
                self.found.extend(elsewhere.and_then(|(_, least)| least));
                Some(start)
            }
        };
        let least = match run {
            Run::Falls => Some(end),
            Run::Level | Run::Unclear => {
                before.map(|known| if end.off < known.off { end } else { known })
            }
            Run::Rises | Run::Peaks => {
                self.found.extend(before);
                (run == Run::Peaks).then_some(end)
            }
            Run::Dips(_) => {
                self.found.extend(dip);
                None
            }
        };
        let at = if end.share >= 1.0 {
            (end.span + 1, 0.0)
        } else {
            (end.span, end.share)
        };
        self.reached = Some((at, least));
    }

    fn all(mut self) -> Vec<Near> {
        self.found.extend(self.reached.and_then(|(_, least)| least));
        self.found
    }
}

/// The least distance from `q` to the box round a piece's control points, which holds the piece
/// where its weights are positive.
fn box_distance(ctrl: &[HPoint], q: Vec3) -> Option<f64> {
    // As seen from `q`, with the rounding of the distances it is compared with.
    let (mut low, mut high) = (
        Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for h in ctrl {
        let p = (h.w > 0.0).then(|| seen_from(*h, q).project()).flatten()?;
        low = Vec3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z));
        high = Vec3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z));
    }
    let out = |a: f64, b: f64| a.max(-b).max(0.0);
    Some(Vec3::new(out(low.x, high.x), out(low.y, high.y), out(low.z, high.z)).len())
}

/// The parameters of the places of a clamped curve nearest `q`, as [`CurveSpans::places`] finds them.
pub fn nearest_places(
    p: usize,
    knots: &[f64],
    ctrl: &[HPoint],
    q: Vec3,
    within: f64,
) -> SplineResult<Vec<f64>> {
    CurveSpans::of(p, knots, ctrl)?.places(q, within)
}

/// A clamped curve as its Bézier spans, for asking again and again how near it a point is.
#[derive(Clone, Debug)]
pub struct CurveSpans {
    /// Its first parameter and its last.
    domain: [f64; 2],
    /// Each span: its parameters and its Bézier control points.
    spans: Vec<([f64; 2], Vec<HPoint>)>,
}

impl CurveSpans {
    /// The spans of a clamped curve of degree `p`.
    ///
    /// # Errors
    /// Knots and control points that are no clamped curve.
    pub fn of(p: usize, knots: &[f64], ctrl: &[HPoint]) -> SplineResult<CurveSpans> {
        let (lo, hi) = clamped_domain(p, knots, ctrl.len())?;
        let mut inner: Vec<f64> = knots
            .iter()
            .copied()
            .filter(|x| *x > lo && *x < hi)
            .collect();
        inner.dedup();
        let (k, c) = insert_to_multiplicity(p, knots, ctrl, &inner, p)?;
        let spans = (p..c.len())
            .filter_map(|i| {
                let (a, b) = (*k.get(i)?, *k.get(i + 1)?);
                (a < b)
                    .then(|| Some(([a, b], c.get(i - p..=i)?.to_vec())))
                    .flatten()
            })
            .collect();
        Ok(CurveSpans {
            domain: [lo, hi],
            spans,
        })
    }

    /// The parameters of the places of the curve nearest `q`, increasing: the nearest one, and
    /// every other place where the curve passes `q` no more than `within` farther off (where it
    /// crosses itself, or a closed curve's start and end). A place is where the distance is least
    /// among those round it; a stretch that is as far all along, such as an arc about `q`, is one.
    /// The spans that can hold one are halved until the distance turns once at the most in each
    /// part ([`run_of`]), so none is missed, however many spans pass as near.
    ///
    /// # Errors
    /// A control point of no positive weight, or places that rounding doesn't let tell apart.
    pub fn places(&self, q: Vec3, within: f64) -> SplineResult<Vec<f64>> {
        let found = self.nearest(q, within, &self.inside(&[self.domain]))?;
        Ok(found.into_iter().map(|(u, _)| u).collect())
    }

    /// The place nearest `q` of the part of the curve between two parameters, given either way
    /// round: its parameter, which is the number nearest to it, and how far the curve is from `q`
    /// there. Where a span is so narrow that the curve goes a long way from one number to the next,
    /// that is farther than the place itself. On a closed curve the greater of the two may lie in
    /// the next turn, a domain farther on; the place's parameter is in the first one.
    ///
    /// # Errors
    /// A control point of no positive weight.
    pub fn nearest_of_part(&self, q: Vec3, from: f64, to: f64) -> SplineResult<(f64, f64)> {
        let found = self.nearest(q, 0.0, &self.part_between(from, to))?;
        match found.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
            Some(place) => Ok(place),
            None => invalid("the part has no place"),
        }
    }

    /// Points in order along the part of the curve between two parameters as
    /// [`CurveSpans::nearest_of_part`] takes them, from the lesser: `per_span` even steps of the
    /// parameter over each span of it, and its last point.
    ///
    /// # Errors
    /// A control point of no weight.
    pub fn points_of_part(&self, from: f64, to: f64, per_span: usize) -> SplineResult<Vec<Vec3>> {
        let steps = per_span.max(1);
        let spans = self.part_between(from, to);
        let shares = (0..steps).map(|i| i as f64 / steps as f64);
        let along = spans
            .iter()
            .flat_map(|(_, c)| shares.clone().map(move |x| (c, x)));
        let last = spans.last().map(|(_, c)| (c, 1.0));
        let points = along.chain(last).map(|(c, x)| bezier_point(c, x).project());
        match points.collect::<Option<Vec<Vec3>>>() {
            Some(points) if !points.is_empty() => Ok(points),
            _ => invalid("the part has no place"),
        }
    }

    /// The spans of the part between two parameters, given either way round, from the lesser on
    /// and over the end of a closed curve into its next turn.
    fn part_between(&self, from: f64, to: f64) -> Vec<([f64; 2], Cow<'_, [HPoint]>)> {
        let [lo, hi] = self.domain;
        let (a, b) = (from.min(to), from.max(to));
        if b > hi {
            self.inside(&[[a, hi], [lo, b - (hi - lo)]])
        } else {
            self.inside(&[[a, b]])
        }
    }

    /// The spans' shares inside `parts`: a part of no length has the one point of it.
    fn inside(&self, parts: &[[f64; 2]]) -> Vec<([f64; 2], Cow<'_, [HPoint]>)> {
        let mut found = Vec::new();
        for [from, to] in parts {
            for ([a, b], c) in &self.spans {
                let (x, y) = (from.max(*a), to.min(*b));
                if !(x <= y) || (x == y && from < to) {
                    continue;
                }
                if x == *a && y == *b {
                    found.push(([x, y], Cow::Borrowed(c.as_slice())));
                    continue;
                }
                let (_, onward) = subdivide(c, (x - a) / (b - a));
                let share = if *b > x { (y - x) / (b - x) } else { 0.0 };
                found.push(([x, y], Cow::Owned(subdivide(&onward, share).0)));
            }
        }
        found
    }

    /// The places of `spans` nearest `q` by [`CurveSpans::places`]: the number nearest to each, and
    /// how far the curve is there.
    fn nearest(
        &self,
        q: Vec3,
        within: f64,
        spans: &[([f64; 2], Cow<'_, [HPoint]>)],
    ) -> SplineResult<Vec<(f64, f64)>> {
        let off = |h: Option<&HPoint>| {
            h.and_then(|h| seen_from(*h, q).project())
                .map_or(f64::INFINITY, |way| way.len())
        };
        let boxes: Option<Vec<f64>> = spans.iter().map(|(_, c)| box_distance(c, q)).collect();
        let Some(boxes) = boxes else {
            return invalid("a control point has no positive weight");
        };
        let (mut best, mut reach, mut heaviest) = (f64::INFINITY, q.len(), 0.0_f64);
        for (_, c) in spans {
            best = best.min(off(c.first())).min(off(c.last()));
            let far = |h: &HPoint| h.project().map_or(0.0, |p| p.len());
            reach = c.iter().map(far).fold(reach, f64::max);
            heaviest = c.iter().map(|h| h.w).fold(heaviest, f64::max);
        }
        let mut dips = Dips::default();
        let mut left = MOST_PARTS.saturating_mul(spans.len());
        for (span, ((_, c), box_off)) in spans.iter().zip(&boxes).enumerate() {
            // A few roundings for each blend that made a coordinate, and the way from `q`.
            let rounding = 16.0 * c.len() as f64 * f64::EPSILON * reach;
            // The nearest place can be a corner of its box, such as an end of the curve, and the
            // box's distance is rounded on its own: it may come out a little greater.
            let farthest = |best: f64| best + within + rounding;
            if *box_off > farthest(best) {
                continue;
            }
            // With weights as shares of the greatest, whatever the curve's are.
            let seen: Vec<HPoint> = c
                .iter()
                .map(|h| seen_from(*h, q) * (1.0 / heaviest))
                .collect();
            // The next part is the last of these.
            let mut parts = vec![([0.0, 1.0], seen)];
            while let Some(([a, b], c)) = parts.pop() {
                let Some(rest) = left.checked_sub(1) else {
                    return invalid(
                        "the places of the curve nearest the point can't be told apart",
                    );
                };
                left = rest;
                if !box_distance(&c, Vec3::ZERO).is_some_and(|off| off <= farthest(best)) {
                    continue;
                }
                let near = |share: f64, h: Option<HPoint>| {
                    let off = h
                        .and_then(HPoint::project)
                        .map_or(f64::INFINITY, |way| way.len());
                    Near { span, share, off }
                };
                let (start, end) = (near(a, c.first().copied()), near(b, c.last().copied()));
                best = best.min(start.off).min(end.off);
                let run = if b - a <= ONE_POINT {
                    Run::Level
                } else {
                    run_of(&c, rounding)
                };
                if run == Run::Unclear {
                    let (one, other) = subdivide(&c, 0.5);
                    let middle = 0.5 * (a + b);
                    parts.push(([middle, b], other));
                    parts.push(([a, middle], one));
                    continue;
                }
                let dip = if let Run::Dips(x) = run {
                    let turn = near(a + (b - a) * x, Some(bezier_point(&c, x)));
                    // Beside an end of next to no weight, the turn can be nearer to that end than
                    // the numbers there are: the end is the place then.
                    let nearer = if end.off < start.off { end } else { start };
                    Some(if nearer.off + rounding < turn.off {
                        nearer
                    } else {
                        turn
                    })
                } else {
                    None
                };
                best = dip.map_or(best, |dip| best.min(dip.off));
                dips.walk(run, start, end, dip);
            }
        }
        let mut found = dips.all();
        let Some(nearest) = found.iter().map(|n| n.off).min_by(f64::total_cmp) else {
            return invalid("the curve has no place nearest the point");
        };
        // Every end of a part was looked at: none may be nearer than what was found.
        if !(nearest <= best + 1e-9 * reach) {
            return invalid("the place of the curve nearest the point isn't certain");
        }
        found.retain(|n| n.off <= nearest + within);
        // One at a joint may be found from both sides of it, a few roundings apart: the nearer one.
        let mut places: Vec<Near> = Vec::new();
        for near in found {
            let apart = |known: &Near| {
                if near.span == known.span {
                    near.share - known.share
                } else if near.span == known.span + 1 {
                    1.0 - known.share + near.share
                } else {
                    f64::INFINITY
                }
            };
            match places.last_mut() {
                Some(known) if apart(known) <= SAME_PLACE => {
                    if near.off < known.off {
                        *known = near;
                    }
                }
                _ => places.push(near),
            }
        }
        let parameter = |n: Near| {
            let ([a, b], c) = spans.get(n.span)?;
            let u = if n.share >= 1.0 {
                *b
            } else {
                (a + (b - a) * n.share).min(*b)
            };
            // Of a part of one point, that point.
            let share = if b > a { (u - a) / (b - a) } else { 0.0 };
            let seen: Vec<HPoint> = c.iter().map(|h| seen_from(*h, q)).collect();
            Some((u, bezier_point(&seen, share).project()?.len()))
        };
        Ok(places.into_iter().filter_map(parameter).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(x: f64, y: f64, w: f64) -> HPoint {
        HPoint::weighted(Vec3::new(x, y, 0.0), w)
    }

    fn at(p: usize, k: &[f64], c: &[HPoint], u: f64) -> Vec3 {
        let Some(span) = find_span(k, p, c.len(), u) else {
            panic!("in the domain")
        };
        let mut row: Vec<HPoint> = c[span - p..=span].to_vec();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span + j - p;
                let x = (u - k[i]) / (k[i + p + 1 - r] - k[i]);
                row[j] = row[j - 1] * (1.0 - x) + row[j] * x;
            }
        }
        let Some(q) = row[p].project() else {
            panic!("a point")
        };
        q
    }

    /// A weighted cubic with uneven knots.
    fn cubic() -> (Vec<f64>, Vec<HPoint>) {
        (
            vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.55, 1.0, 1.0, 1.0, 1.0],
            vec![
                h(0.0, 0.0, 1.0),
                h(5.0, 9.0, 2.0),
                h(12.0, -4.0, 0.5),
                h(20.0, 6.0, 1.5),
                h(26.0, 1.0, 1.0),
                h(30.0, 0.0, 1.0),
            ],
        )
    }

    /// Whatever knots it spans, a part has the count asked for and is the curve: its share `t` of
    /// the domain is the curve at `from + t (to - from)`, which holds for a backwards part too.
    #[test]
    fn a_part_is_the_curve_on_the_count_asked_for() {
        let (k, c) = cubic();
        for (from, to) in [
            (0.0, 1.0),
            (0.05, 0.15),
            (0.1, 0.9),
            (0.2, 0.55),
            (0.7, 0.3),
            (1.0, 0.0),
        ] {
            let Ok((pk, pc)) = part(3, &k, &c, from, to, 6) else {
                panic!("{from} to {to}")
            };
            assert_eq!((pc.len(), pk.len()), (6, 10));
            assert!(
                pk.windows(2).all(|w| w[0] <= w[1])
                    && pk[3] == 0.0
                    && pk[4] > 0.0
                    && pk[5] < 1.0
                    && pk[6] == 1.0,
                "{pk:?}"
            );
            for i in 0..=20 {
                let t = f64::from(i) * 0.05;
                let miss = at(3, &pk, &pc, t).dist(at(3, &k, &c, from + t * (to - from)));
                assert!(miss < 1e-12 * 30.0, "{from} to {to} at {t}: {miss}");
            }
        }
        assert!(part(3, &k, &c, 0.4, 0.4, 6).is_err(), "no length");
        assert!(part(3, &k, &c, 0.4, 1.2, 6).is_err(), "past the end");
        assert!(
            part(3, &k, &c, 0.1, 0.9, 5).is_err(),
            "two inner knots need six points"
        );
    }

    /// Two turns of a closed curve: turn two is turn one a domain later, and a part over the seam
    /// is one curve. A square's corners of degree 1, whose last weight is twice its first.
    #[test]
    fn a_part_runs_over_the_seam_of_a_closed_curve() {
        let k = vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
        let c = vec![
            h(0.0, 0.0, 1.0),
            h(4.0, 0.0, 1.0),
            h(4.0, 4.0, 1.0),
            h(0.0, 4.0, 1.0),
            h(0.0, 0.0, 2.0),
        ];
        let one = (k.clone(), c.clone());
        let Ok((uk, uc)) = joined(1, &[one.clone(), one]) else {
            panic!("unrolls")
        };
        assert_eq!(uk.len(), uc.len() + 2);
        for u in [0.1, 0.3, 0.6, 0.9] {
            assert!(at(1, &uk, &uc, u).dist(at(1, &uk, &uc, u + 1.0)) < 1e-12);
        }
        let Ok((pk, pc)) = part(1, &uk, &uc, 0.625, 1.125, 6) else {
            panic!("over the seam")
        };
        assert!(at(1, &pk, &pc, 0.0).dist(Vec3::new(2.0, 4.0, 0.0)) < 1e-12);
        assert!(
            at(1, &pk, &pc, 0.75).dist(Vec3::ZERO) < 1e-12,
            "the seam, 3/4 of the way from 0.625 to 1.125"
        );
        assert!(at(1, &pk, &pc, 1.0).dist(Vec3::new(2.0, 0.0, 0.0)) < 1e-12);
    }

    /// An ellipse's quarters read from the other end of its major axis: half a turn on. The same
    /// ellipse turned by 30 degrees and moved is read as itself, though its points went far. An arc
    /// of a parabola read backwards is reversed, also after the turn.
    #[test]
    fn a_reading_is_told_from_a_motion() {
        let turn = |p: Vec3| {
            Vec3::new(
                100.0 + 0.75_f64.sqrt() * p.x - 0.5 * p.y,
                0.5 * p.x + 0.75_f64.sqrt() * p.y,
                0.0,
            )
        };
        // Uneven, so that no other reading fits: an egg, by angle.
        let egg = |s: f64| {
            let a = s * std::f64::consts::TAU;
            Some(Vec3::new(
                9.0 * a.det_cos() + 2.0 * (2.0 * a).det_cos(),
                5.0 * a.det_sin(),
                0.0,
            ))
        };
        let on = |r: Option<Carried>, reversed: bool, shift: f64| {
            r.is_some_and(|r| {
                r.reversed == reversed
                    && ((r.shift - shift + 0.5).rem_euclid(1.0) - 0.5).abs() < 1e-6
            })
        };
        assert!(on(
            carried(egg, |s| egg(s).map(turn), true, None),
            false,
            0.0
        ));
        assert!(on(
            carried(
                egg,
                |s| egg((s + 0.5).rem_euclid(1.0)).map(turn),
                true,
                None
            ),
            false,
            0.5
        ));
        assert!(on(
            carried(
                egg,
                |s| egg((0.3 - s).rem_euclid(1.0)).map(turn),
                true,
                None
            ),
            true,
            0.3
        ));
        // Told which way, only the readings that run that way are looked at.
        let back = |s: f64| egg((0.3 - s).rem_euclid(1.0));
        assert!(on(carried(egg, back, true, Some(true)), true, 0.3));
        assert!(carried(egg, back, true, Some(false)).is_some_and(|r| !r.reversed));
        let arc = |s: f64| Some(Vec3::new(s, s * s * (2.0 - s), 0.0));
        assert!(on(
            carried(arc, |s| arc(s).map(turn), false, None),
            false,
            0.0
        ));
        assert!(on(
            carried(arc, |s| arc(1.0 - s).map(turn), false, None),
            true,
            1.0
        ));
        // Both readings of a symmetric arc fit: the one that moved least.
        let bow = |s: f64| Some(Vec3::new(s, s * (1.0 - s), 0.0));
        assert!(
            on(carried(bow, bow, false, None), false, 0.0)
                && on(carried(bow, |s| bow(1.0 - s), false, None), true, 1.0)
        );
    }

    /// The cubic x = 4s² − 1, y = 4s³ − s with s = 2t − 1 crosses itself at the origin, where
    /// 4s² = 1: t = 1/4 and 3/4, inside one span. Its ends are (3, −3) and (3, 3), and its
    /// derivatives by t there (−16, 22) and (16, 22), so its Bézier points are the ends and a third
    /// of these in from them.
    #[test]
    fn both_passes_of_a_crossing_are_found() {
        let k = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let c = vec![
            h(3.0, -3.0, 1.0),
            h(3.0 - 16.0 / 3.0, 13.0 / 3.0, 1.0),
            h(3.0 - 16.0 / 3.0, -13.0 / 3.0, 1.0),
            h(3.0, 3.0, 1.0),
        ];
        let Ok(places) = nearest_places(3, &k, &c, Vec3::ZERO, 1e-6) else {
            panic!("found")
        };
        assert!(
            matches!(places.as_slice(), [a, b] if (a - 0.25).abs() < 1e-12 && (b - 0.75).abs() < 1e-12),
            "{places:?}"
        );
        let on = at(3, &k, &c, 0.4);
        let Ok(places) = nearest_places(3, &k, &c, on, 1e-6) else {
            panic!("found")
        };
        assert!(
            matches!(places.as_slice(), [a] if (a - 0.4).abs() < 1e-12),
            "{places:?}"
        );
        // The start and the end of a closed curve are one place each way round.
        let (k, c) = (
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            vec![h(0.0, 0.0, 1.0), h(4.0, 1.0, 1.0), h(0.0, 0.0, 1.0)],
        );
        assert_eq!(
            nearest_places(1, &k, &c, Vec3::ZERO, 1e-6),
            Ok(vec![0.0, 1.0])
        );
    }

    /// A curve with a start of its own reads as before when it is reshaped a little, moved, turned
    /// half round or mirrored, and the other way when it is reversed, also with that and moved.
    /// One that a half turn or a mirroring maps to itself counts as reversed where its ends changed
    /// places. Nothing is told of one that is far from both.
    #[test]
    fn a_curve_with_a_start_of_its_own_is_reversed_or_reads_as_before() {
        type At = fn(f64) -> Option<Vec3>;
        let skew: At = |s| Some(Vec3::new(10.0 * s, 8.0 * s * s * (1.0 - s), 0.0));
        let bow: At = |s| Some(Vec3::new(10.0 * s, 8.0 * s * (1.0 - s), 0.0));
        let wave: At = |s| Some(Vec3::new(10.0 * s, 20.0 * s * (1.0 - s) * (0.5 - s), 0.0));
        let bump = |s: f64| {
            let u = (s - 0.2) / 0.1;
            Vec3::new(
                0.0,
                if u.abs() < 1.0 {
                    0.03 * (1.0 - u * u)
                } else {
                    0.0
                },
                0.0,
            )
        };
        let moved = |p: Vec3| p + Vec3::new(3.0, -40.0, 0.0);
        let half_round = |p: Vec3| Vec3::new(10.0 - p.x, -p.y, 0.0);
        let mirrored = |p: Vec3| Vec3::new(10.0 - p.x, p.y, 0.0);
        let reversed = |old: At, new: &dyn Fn(f64) -> Option<Vec3>| {
            let read = carried_from_start(old, new, false, None);
            read.is_some_and(|r| {
                assert!(r.shift == if r.reversed { 1.0 } else { 0.0 });
                r.reversed
            })
        };
        for (name, on) in [("skew", skew), ("bow", bow), ("wave", wave)] {
            let more = |s: f64| on(s).map(|p| p + bump(s));
            assert!(!reversed(on, &on), "{name}");
            assert!(!reversed(on, &more), "{name}, reshaped");
            assert!(!reversed(on, &|s| more(s).map(moved)), "{name}, moved");
            assert!(reversed(on, &|s| on(1.0 - s)), "{name}, reversed");
            assert!(reversed(on, &|s| more(1.0 - s)), "{name}, both");
            assert!(
                reversed(on, &|s| more(1.0 - s).map(moved)),
                "{name}, all three"
            );
            let turned = reversed(on, &|s| more(s).map(half_round));
            assert!(turned == (name == "wave"), "{name}, half round");
            let mirrored = reversed(on, &|s| more(s).map(mirrored));
            assert!(mirrored == (name == "bow"), "{name}, mirrored");
        }
        // Reversed and moved by its own length, so that one end is back where it was: told where the
        // reversed curve is neither the turned nor the mirrored one.
        for (name, on) in [("skew", skew), ("bow", bow), ("wave", wave)] {
            for by in [10.0, -10.0] {
                let slid = |s: f64| on(1.0 - s).map(|p| p + Vec3::new(by, 0.0, 0.0));
                assert!(reversed(on, &slid) == (name == "skew"), "{name}, by {by}");
            }
        }
        // One end drawn back past the other: the curve reads as before while the other is where it
        // was. Where that moves too, the shape is as far from both readings.
        for (name, on) in [("skew", skew), ("bow", bow), ("wave", wave)] {
            let drawn = |at: Vec3, x: f64, s: f64| at + Vec3::new(x, 10.0, 0.0) * (s * s * s);
            let end = |s: f64| on(s).map(|p| drawn(p, -14.0, s));
            let start = |s: f64| on(s).map(|p| drawn(p, 14.0, 1.0 - s));
            let both = |s: f64| end(s).map(|p| p + Vec3::new(2.0 * (1.0 - s), 0.0, 0.0));
            for read in [
                carried_from_start(on, end, false, None),
                carried_from_start(on, start, false, None),
            ] {
                assert!(read == Some(Carried::default()), "{name}: {read:?}");
            }
            let read = carried_from_start(on, both, false, None);
            assert!(read.is_none(), "{name}: {read:?}");
        }
        // Both sides of half way to the other reading, which is 0.21 rad for the bow: reversed,
        // moved and twice as high it is 0.19 from its reversed reading, and higher still 0.24. That
        // each end is where the other was changes nothing.
        for (height, by, told) in [(16.0, 3.0, true), (18.0, 3.0, false), (18.0, 0.0, false)] {
            let high = |s: f64| {
                Some(Vec3::new(
                    10.0 * (1.0 - s) + by,
                    height * s * (1.0 - s),
                    0.0,
                ))
            };
            let read = carried_from_start(bow, high, false, None);
            assert!(
                read.map(|r| r.reversed) == told.then_some(true),
                "{height}, {by}: {read:?}"
            );
        }
        // An egg walked round, and the other way from a tenth of the way on.
        let egg = |s: f64| {
            let a = std::f64::consts::TAU * s;
            let (sin, cos) = (a.det_sin(), a.det_cos());
            Some(Vec3::new(
                3.0 * cos + 0.4 * cos * cos,
                2.0 * sin + 0.3 * cos,
                0.0,
            ))
        };
        let round = |s: f64| s.rem_euclid(1.0);
        let same = carried_from_start(egg, |s| egg(s).map(half_round), true, None);
        assert!(same == Some(Carried::default()), "{same:?}");
        for start in [None, Some(0.1)] {
            let back = carried_from_start(egg, |s| egg(round(0.1 - s)), true, start);
            assert!(
                back.is_some_and(|r| r.reversed && (r.shift - 0.1).abs() < 1e-6),
                "{back:?}"
            );
        }
    }

    /// An edge over a hill read from its other end, and that turned half round, is reversed; seen in a
    /// mirror it isn't, though it is nearer to the reversed one then than to itself. Reversed and with
    /// its top pressed down it is as near to either.
    #[test]
    fn an_edge_is_reversed_only_where_the_shape_tells() {
        let hill = |high: f64| {
            move |s: f64| Some(Vec3::new(10.0 * s, high * s * (1.0 - s) * (1.0 - s), 0.0))
        };
        let on = hill(30.0);
        let with = |x: f64, y: f64, back: bool| {
            move |s: f64| {
                let p = on(if back { 1.0 - s } else { s })?;
                Some(Vec3::new(x * p.x, y * p.y, 0.0))
            }
        };
        for (x, y, back, want) in [
            (1.0, 1.0, false, false),
            (1.0, 1.0, true, true),
            (-1.0, -1.0, false, false),
            (-1.0, -1.0, true, true),
            (-1.0, 1.0, false, false),
        ] {
            let read = carried_edge(on, with(x, y, back), false);
            assert!(
                read.is_some_and(|r| r.reversed == want),
                "{x}, {y}, {back}: {read:?}"
            );
        }
        let flat = hill(2.0);
        let read = carried_edge(on, |s| flat(1.0 - s), false);
        assert!(read.is_none(), "{read:?}");
    }

    /// A figure eight with equal loops goes round no more one way than the other, so the way round says
    /// nothing: drawn from its crossing, where half a turn makes it its own reversal, and from a tip,
    /// where a mirroring does. Moved it reads as before, and reversed as reversed, wherever it is and
    /// with the rounding of any place. So does one whose larger loop became the smaller one, which goes
    /// round the other way.
    #[test]
    fn a_figure_eight_is_reversed_only_where_it_was() {
        let turn = |s: f64| std::f64::consts::TAU * s;
        // The loop on the right is `k` longer than 40, and the one on the left as much shorter.
        let crossing = |s: f64, k: f64| {
            let x = turn(s).det_sin();
            Vec3::new(40.0 * x + k * x.abs(), 15.0 * turn(2.0 * s).det_sin(), 0.0)
        };
        let tip = |s: f64, _: f64| {
            Vec3::new(
                40.0 * turn(s).det_cos(),
                15.0 * turn(2.0 * s).det_sin(),
                0.0,
            )
        };
        let shapes: [&dyn Fn(f64, f64) -> Vec3; 2] = [&crossing, &tip];
        for (i, eight) in shapes.into_iter().enumerate() {
            for step in 0..40 {
                let by = Vec3::new(-71.3 + 3.7 * f64::from(step), 0.31 * f64::from(step), 0.0);
                let old = |s: f64| Some(eight(s, 0.0));
                let moved = carried_from_start(old, |s| Some(eight(s, 0.0) + by), true, Some(0.0));
                assert!(moved == Some(Carried::default()), "{i}, {step}: {moved:?}");
                let back = carried_from_start(old, |s| Some(eight(-s, 0.0) + by), true, Some(0.0));
                assert!(back.is_some_and(|r| r.reversed), "{i}, {step}: {back:?}");
            }
        }
        let old = |s: f64| Some(crossing(s, 1.0));
        let other = carried_from_start(old, |s| Some(crossing(s, -1.0)), true, Some(0.0));
        assert!(other == Some(Carried::default()), "{other:?}");
    }

    /// A zigzag of degree 1 between (−1, −1) and (1, 2), which passes the origin at a distance,
    /// ends in a line from (−1, −1) to (1, 1) through it. The boxes of all its spans hold the
    /// origin, so nothing but looking at each tells the last one, however many there are.
    #[test]
    fn the_last_of_many_spans_is_found() {
        for spans in [256_usize, 257, 258, 2049] {
            let start = |i: usize| (spans - 1 - i) % 2 == 0;
            let mut c: Vec<HPoint> = (0..spans)
                .map(|i| {
                    if start(i) {
                        h(-1.0, -1.0, 1.0)
                    } else {
                        h(1.0, 2.0, 1.0)
                    }
                })
                .collect();
            c.push(h(1.0, 1.0, 1.0));
            let mut k = vec![0.0];
            k.extend((0..=spans).map(|i| i as f64));
            k.push(spans as f64);
            let Ok(places) = nearest_places(1, &k, &c, Vec3::ZERO, 1e-6) else {
                panic!("found")
            };
            let middle = spans as f64 - 0.5;
            assert!(
                matches!(places.as_slice(), [u] if (u - middle).abs() < 1e-9),
                "{spans}: {places:?}"
            );
        }
    }

    /// Bézier curves of degree `p` one after the other, each over a domain of 1. The next one starts
    /// where the one before ends.
    fn in_a_row(p: usize, spans: &[Vec<HPoint>]) -> (Vec<f64>, Vec<HPoint>) {
        let mut c = vec![spans[0][0]];
        let mut k = vec![0.0; p + 1];
        for (i, span) in spans.iter().enumerate() {
            c.extend(&span[1..]);
            k.extend(vec![(i + 1) as f64; p]);
        }
        k.push(spans.len() as f64);
        (k, c)
    }

    /// The cubic of [`both_passes_of_a_crossing_are_found`] run there and back 1025 times: every one
    /// of its spans crosses the origin at a quarter and at three quarters, and comes to its middle at
    /// (−1, 0), square to the way to the origin. All 2050 places are found.
    #[test]
    fn both_passes_of_every_one_of_many_spans_are_found() {
        let there = vec![
            h(3.0, -3.0, 1.0),
            h(3.0 - 16.0 / 3.0, 13.0 / 3.0, 1.0),
            h(3.0 - 16.0 / 3.0, -13.0 / 3.0, 1.0),
            h(3.0, 3.0, 1.0),
        ];
        let back: Vec<HPoint> = there.iter().rev().copied().collect();
        for count in [1, 2, 1025] {
            let spans: Vec<Vec<HPoint>> = (0..count)
                .map(|i| if i % 2 == 0 { &there } else { &back }.clone())
                .collect();
            let (k, c) = in_a_row(3, &spans);
            let Ok(places) = nearest_places(3, &k, &c, Vec3::ZERO, 1e-6) else {
                panic!("found")
            };
            assert_eq!(places.len(), 2 * count);
            for (i, u) in places.iter().enumerate() {
                assert!((u - (0.25 + 0.5 * i as f64)).abs() < 1e-10, "{i}: {u}");
            }
        }
    }

    /// 1025 spans that each go from the origin to (1, 0) and back: x = 4t (1 − t), which stands still
    /// at its farthest place, its middle. The origin is the start and the end of each, and those are
    /// the places, not the middles.
    #[test]
    fn a_place_where_the_curve_stands_still_is_not_taken_for_a_nearer_one() {
        let out_and_back = vec![h(0.0, 0.0, 1.0), h(2.0, 0.0, 1.0), h(0.0, 0.0, 1.0)];
        for count in [1_u32, 1025] {
            let (k, c) = in_a_row(2, &vec![out_and_back.clone(); count as usize]);
            let ends: Vec<f64> = (0..=count).map(f64::from).collect();
            assert_eq!(nearest_places(2, &k, &c, Vec3::ZERO, 0.0), Ok(ends));
        }
    }

    /// Every place of an arc is as far from its centre: a circle in quarters round the origin is one
    /// place, at its radius. Off the centre the nearest one is on the line through both.
    #[test]
    fn a_circle_round_the_point_is_one_place() {
        let w = 0.5_f64.sqrt();
        let quarter = |a: [f64; 2], m: [f64; 2], b: [f64; 2]| {
            vec![h(a[0], a[1], 1.0), h(m[0], m[1], w), h(b[0], b[1], 1.0)]
        };
        let (k, c) = in_a_row(
            2,
            &[
                quarter([10.0, 0.0], [10.0, 10.0], [0.0, 10.0]),
                quarter([0.0, 10.0], [-10.0, 10.0], [-10.0, 0.0]),
                quarter([-10.0, 0.0], [-10.0, -10.0], [0.0, -10.0]),
                quarter([0.0, -10.0], [10.0, -10.0], [10.0, 0.0]),
            ],
        );
        let Ok(circle) = CurveSpans::of(2, &k, &c) else {
            panic!("clamped")
        };
        let places = circle.places(Vec3::ZERO, 1e-6);
        assert!(places.as_ref().is_ok_and(|p| p.len() == 1), "{places:?}");
        let centre = circle.nearest_of_part(Vec3::ZERO, 0.0, 4.0);
        assert!(
            centre.as_ref().is_ok_and(|(_, d)| (d - 10.0).abs() < 1e-12),
            "{centre:?}"
        );
        // Half way round a quarter by symmetry: t = 1/2 of the third.
        let beside = circle.nearest_of_part(Vec3::new(-1.0, -1.0, 0.0), 0.0, 4.0);
        assert!(
            beside.as_ref().is_ok_and(
                |(u, d)| (u - 2.5).abs() < 1e-10 && (d - (10.0 - 2.0_f64.sqrt())).abs() < 1e-12
            ),
            "{beside:?}"
        );
    }

    /// A parabola from (−10, 0) to (10, 0) whose ends weigh next to nothing. By symmetry its middle is
    /// at t = 1/2, where the weights are `w/4`, `1/2` and `w/4`: at (0, 10 / (1 + w)). It is the place
    /// nearest to itself, though the coefficients that tell so are smaller than what a rounding of the
    /// greatest weight makes. An arc about the point with weights as uneven is still one place.
    #[test]
    fn next_to_no_weight_is_not_taken_for_a_level_distance() {
        for w in [1.0, 1e-6, 1e-13, 1e-30] {
            let (k, c) = in_a_row(
                2,
                &[vec![h(-10.0, 0.0, w), h(0.0, 10.0, 1.0), h(10.0, 0.0, w)]],
            );
            let q = Vec3::new(0.0, 10.0 / (1.0 + w), 0.0);
            let places = nearest_places(2, &k, &c, q, 0.0);
            assert!(
                places
                    .as_ref()
                    .is_ok_and(|p| p.len() == 1 && (p[0] - 0.5).abs() < 1e-6),
                "{w}: {places:?}"
            );
        }
        // A quarter of a circle with the weights 1, s / √2 and s², which only change its speed.
        for s in [1e-3, 1e-6] {
            let quarter = vec![
                h(10.0, 0.0, 1.0),
                h(10.0, 10.0, s * 0.5_f64.sqrt()),
                h(0.0, 10.0, s * s),
            ];
            let (k, c) = in_a_row(2, &[quarter]);
            let places = nearest_places(2, &k, &c, Vec3::ZERO, 1e-6);
            assert!(
                places.as_ref().is_ok_and(|p| p.len() == 1),
                "{s}: {places:?}"
            );
        }
    }

    /// A point of weight 1e-30 at an end takes the curve there within the last 1e-30 of the span, nearer
    /// to the end than numbers go. First a parabola that is at (10, 0) up to there, its middle point,
    /// and leaps to (10, 20): from (11, −1) and from (10, 3) the nearest place there is a number for is
    /// (10, 0), √2 and 3 away. Then two lines from (0, 0) to (20, 0) that meet in such a point at
    /// (10, 0): from (9, 3) and (11, 3) it is that point, √10 away.
    #[test]
    fn a_leap_to_an_end_of_no_weight_loses_no_place() {
        let near = |k: &[f64], c: &[HPoint], p: usize, [x, y]: [f64; 2], want: f64| {
            let Ok(curve) = CurveSpans::of(p, k, c) else {
                panic!("clamped")
            };
            let (from, to) = (k[0], k[k.len() - 1]);
            let found = curve.nearest_of_part(Vec3::new(x, y, 0.0), from, to);
            assert!(
                found.as_ref().is_ok_and(|(_, d)| (d - want).abs() < 1e-9),
                "{x}, {y}: {found:?}, not {want}"
            );
        };
        let leap = vec![h(0.0, 0.0, 1.0), h(10.0, 0.0, 1.0), h(10.0, 20.0, 1e-30)];
        let back: Vec<HPoint> = leap.iter().rev().copied().collect();
        for parabola in [leap, back] {
            let (k, c) = in_a_row(2, &[parabola]);
            near(&k, &c, 2, [11.0, -1.0], 2.0_f64.sqrt());
            near(&k, &c, 2, [10.0, 3.0], 3.0);
        }
        let k = [0.0, 0.0, 1.0, 2.0, 2.0];
        let c = [h(0.0, 0.0, 1.0), h(10.0, 0.0, 1e-30), h(20.0, 0.0, 1.0)];
        near(&k, &c, 1, [9.0, 3.0], 10.0_f64.sqrt());
        near(&k, &c, 1, [11.0, 3.0], 10.0_f64.sqrt());
    }

    /// The end of a part is on the curve, so it is its own nearest place, at no distance: with weights
    /// whose shares of the greatest round, and curves from a millionth across to a million.
    #[test]
    fn the_end_of_a_part_is_its_own_nearest_place() {
        let (k, cubic) = cubic();
        for size in [1e-6, 1.0, 1e6] {
            let c: Vec<HPoint> = cubic
                .iter()
                .map(|q| HPoint {
                    x: q.x * size,
                    y: q.y * size,
                    z: 0.0,
                    w: q.w,
                })
                .collect();
            let Ok(curve) = CurveSpans::of(3, &k, &c) else {
                panic!("clamped")
            };
            for (from, to) in (0..20).flat_map(|i| (i + 1..=20).map(move |j| (i, j))) {
                let (from, to) = (f64::from(from) / 20.0, f64::from(to) / 20.0);
                for end in [from, to] {
                    let found = curve.nearest_of_part(at(3, &k, &c, end), from, to);
                    assert!(
                        found.as_ref().is_ok_and(|(_, d)| *d < 1e-12 * 30.0 * size),
                        "{size}, {from} to {to}: {found:?}"
                    );
                }
            }
        }
    }

    /// No sample of a weighted cubic is nearer to a point than the place found, and one of them is
    /// nearly as near: for points on a grid round the curve, and for parts of it.
    #[test]
    fn no_place_is_nearer_than_the_one_found() {
        let (k, c) = cubic();
        let Ok(curve) = CurveSpans::of(3, &k, &c) else {
            panic!("clamped")
        };
        for [from, to] in [[0.0, 1.0], [0.1, 0.62], [0.2, 0.55]] {
            let samples: Vec<Vec3> = (0..=2000)
                .map(|i| at(3, &k, &c, from + (to - from) * f64::from(i) / 2000.0))
                .collect();
            for (x, y) in (-2..=8).flat_map(|x| (-3..=4).map(move |y| (x, y))) {
                let q = Vec3::new(5.0 * f64::from(x) + 0.3, 3.0 * f64::from(y) + 0.1, 0.0);
                let Ok((u, d)) = curve.nearest_of_part(q, from, to) else {
                    panic!("a place")
                };
                assert!((at(3, &k, &c, u).dist(q) - d).abs() < 1e-12);
                let least = samples.iter().map(|p| p.dist(q)).fold(f64::MAX, f64::min);
                // The samples are less than 0.5 apart.
                assert!(
                    d <= least + 1e-12 && least < d + 0.5,
                    "{q:?}: {d}, not {least}"
                );
            }
        }
    }

    /// A line of degree 1 that goes from (−1, 0) to (1, 0) between knots one or three numbers apart. With
    /// one step it is at (−1, 0) or at (1, 0): from (−1/2, 0) the first is nearest, 1/2 away, and from
    /// (1/2, 0) the second. With three it is at −1, −1/3, 1/3 and 1 on the way: the place at (0, 0)
    /// lies half way between two of these, so either is the nearest number, 1/3 away.
    #[test]
    fn the_distance_is_the_one_at_the_parameter_found() {
        let step = 0.5 * f64::EPSILON;
        for (steps, x, want) in [(1.0, -0.5, 0.5), (1.0, 0.5, 0.5), (3.0, 0.0, 1.0 / 3.0)] {
            let k = [0.0, 0.0, 0.5, 0.5 + steps * step, 1.0, 1.0];
            let c = [
                h(-10.0, 10.0, 1.0),
                h(-1.0, 0.0, 1.0),
                h(1.0, 0.0, 1.0),
                h(10.0, 10.0, 1.0),
            ];
            let Ok(curve) = CurveSpans::of(1, &k, &c) else {
                panic!("clamped")
            };
            let q = Vec3::new(x, 0.0, 0.0);
            let Ok((u, d)) = curve.nearest_of_part(q, 0.0, 1.0) else {
                panic!("a place")
            };
            assert!((d - want).abs() < 1e-12, "{steps} from {x}: {d} at {u}");
            let there = at(1, &k, &c, u).dist(q);
            assert!((there - d).abs() < 1e-12, "{steps} from {x}: {d}, {there}");
        }
    }

    /// A line of degree 1 from (−1, 0) to (0, 100) over a span 1e-13 wide, and on to (1, 0). A part
    /// from 4e-14 on starts at 0.4 of the first leg, (−0.6, 40), though it is no farther from the
    /// knots than a rounding. On an ordinary curve an end as near a knot is that knot.
    #[test]
    fn a_part_is_cut_at_a_knot_only_where_the_curve_is_near_it() {
        let k = [0.0, 0.0, 1e-13, 1.0, 1.0];
        let c = [h(-1.0, 0.0, 1.0), h(0.0, 100.0, 1.0), h(1.0, 0.0, 1.0)];
        for (from, to, end) in [(4e-14, 1.0, 0.0), (1.0, 4e-14, 1.0)] {
            let Ok((pk, pc)) = part(1, &k, &c, from, to, 3) else {
                panic!("a part")
            };
            let start = at(1, &pk, &pc, end);
            assert!(
                start.dist(Vec3::new(-0.6, 40.0, 0.0)) < 1e-9,
                "{from} to {to}: {start:?}"
            );
        }
        let (k, c) = cubic();
        for off in [-5e-13, 5e-13] {
            assert_eq!(
                part(3, &k, &c, 0.2 + off, 0.9, 6),
                part(3, &k, &c, 0.2, 0.9, 6)
            );
        }
    }

    /// Of a line of two spans from (0, 0) to (10, 0), and of a square walked round from (0, 0): how
    /// far a point is from a part, whose own ends are the nearest to what lies past them.
    #[test]
    fn a_part_is_as_far_as_its_nearest_place() {
        let line = CurveSpans::of(
            1,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
            &[h(0.0, 0.0, 1.0), h(5.0, 0.0, 1.0), h(10.0, 0.0, 1.0)],
        );
        let square = CurveSpans::of(
            1,
            &[0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
            &[
                h(0.0, 0.0, 1.0),
                h(4.0, 0.0, 1.0),
                h(4.0, 4.0, 1.0),
                h(0.0, 4.0, 1.0),
                h(0.0, 0.0, 1.0),
            ],
        );
        let (Ok(line), Ok(square)) = (line, square) else {
            panic!("clamped")
        };
        let far = |on: &CurveSpans, [x, y]: [f64; 2], [from, to]: [f64; 2], want: f64| {
            let Ok((_, d)) = on.nearest_of_part(Vec3::new(x, y, 0.0), from, to) else {
                panic!("a distance")
            };
            assert!(
                (d - want).abs() < 1e-12,
                "{x}, {y} from {from} to {to}: {d}"
            );
        };
        far(&line, [5.0, 0.0], [0.2, 0.8], 0.0);
        far(&line, [5.0, 3.0], [0.2, 0.8], 3.0);
        far(&line, [9.0, 0.0], [0.2, 0.8], 1.0);
        far(&line, [0.0, 0.0], [0.8, 0.2], 2.0);
        far(&line, [9.0, 0.0], [0.6, 0.6], 3.0);
        far(&line, [0.0, 0.0], [0.5, 1.0], 5.0);
        // From (0, 2) over the start to (2, 0): the corner is on it, (4, 0) and (0, 4) are not.
        let over = [0.875, 1.125];
        far(&square, [0.0, 0.0], over, 0.0);
        far(&square, [4.0, 0.0], over, 2.0);
        far(&square, [0.0, 4.0], over, 2.0);
        far(&square, [4.0, 0.0], [0.125, 0.875], 0.0);
        // 0.4 of a side after the start, which is a tenth of the square.
        let place = square.nearest_of_part(Vec3::new(1.6, 1.0, 0.0), over[0], over[1]);
        assert!(
            matches!(place, Ok((u, d)) if (u - 0.1).abs() < 1e-12 && (d - 1.0).abs() < 1e-12),
            "{place:?}"
        );
        let on = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let want = vec![
            on(0.0, 2.0),
            on(0.0, 1.0),
            on(0.0, 0.0),
            on(1.0, 0.0),
            on(2.0, 0.0),
        ];
        assert_eq!(square.points_of_part(1.125, 0.875, 2), Ok(want));
    }
}
