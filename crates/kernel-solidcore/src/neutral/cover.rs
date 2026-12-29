//! Whether what a round is made from is there for the whole of its net.
//!
//! Over the net's whole range along the spine, taken through the map, the spine and the law are
//! defined, and each support is defined where the section meets it. A closed curve or a surface
//! direction that is periodic is defined everywhere. Where that fails the definition is lost by
//! name; the net still builds the face. The spine's ends are not the edge's ends; the face's
//! trims say what is used.
//!
//! solidcore's own records do not all keep to that: the ends of a round that widens lean out past
//! its edge's, and there solidcore goes on along the last piece of the spine, of the law and of a
//! support straight that way. No other reader is to guess so. The writer makes those pieces
//! longer ([`Short::Lengthened`]): the same polynomial by its polar form, with no new knot and at
//! the same parameters. The reader refuses what falls short ([`Short::Refused`]).
//!
//! What falls short by a rounding is let stand, but only where the last piece carried on over what
//! is missing is proved to go no farther from the end than a section is solved to, and to keep its
//! weights and a radius over 0: not because the parameters are near one another.
//!
//! The feet looked at so are the stated ones, where a reader starts to solve ([`round`]). Where the
//! solved ones are is looked at by itself ([`solved`]), for every definition written or read: the
//! kernel's proof of a net does not say it. That proof takes each support, over a span between two
//! stations or an even part of one, on the polynomial piece at the middle of the two feet solved
//! at its ends, and carries the piece on past its own ends. It asks only of the feet at the two
//! stations that no knot of the support is between them. A foot that leaves the piece in between
//! and comes back is one of the piece's, and not of the support.

use std::rc::Rc;

use solidcore_ops::blend_feet::{Feet, FeetOver, STOPS, Stand, feet as kernel_feet};
use solidcore_record::brep::blend::{
    BlendDefinition, BlendDefinitionRecord, ExactRoundDefinition, NurbsCurveRecord, NurbsSurfaceRecord, ProceduralBlendRecord, RadiusRecord,
    RevolutionRecord, SupportKindRecord, SupportRecord,
};

use super::define::{SAME_END, Stated, run};
use super::prove::{longer, out_by, piece_within, span_on, spans};
use super::{P3, cross, dot, sub, unit};

/// What is done about a definition that ends short of its net.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Short {
    /// It is refused.
    Refused,
    /// Its last pieces are made longer, where they can be.
    Lengthened,
}

/// How near the kernel solves each section to, mm, and of the distance from the origin where that
/// is over 1 mm: its `certify` solves a station whose spine is at `m` to `1e-9 max(1, |m|)`
/// (solidcore-kernel, blend/fillet_section/section.rs, `solve_tol`). A foot at a support's very
/// edge stands that far to either side of it, and no farther.
const SOLVED: f64 = 1e-9;
/// The share of the reader's room the writer leaves unlengthened, so that what it writes is still
/// inside that room after a motion or a change of unit has rounded it.
const WRITTEN: f64 = 0.1;
/// How near a closed curve's ends are, mm, and of its size where that is under 1 mm. Where the
/// curve is does not matter.
const CLOSED: f64 = 1e-9;
/// How near the weights of a closed net's first and last lines are to one ratio, of it.
const ONE_RATIO: f64 = 64.0 * f64::EPSILON;
/// The least weight the record holds.
const LEAST_WEIGHT: f64 = 1e-12;

type H = [f64; 4];

fn homogeneous(points: &[P3], weights: Option<&[f64]>) -> Vec<H> {
    points.iter().enumerate().map(|(i, p)| [p[0], p[1], p[2], weights.and_then(|w| w.get(i)).copied().unwrap_or(1.0)]).collect()
}

/// `points` back as the record holds them: without weights where there were none.
fn plain(points: Vec<H>, rational: bool) -> (Vec<P3>, Option<Vec<f64>>) {
    let weights = rational.then(|| points.iter().map(|h| h[3]).collect());
    (points.into_iter().map(|h| [h[0], h[1], h[2]]).collect(), weights)
}

/// The parameters `[a, b]` the net runs over, by a line `offset + scale t` of its own.
fn along(net: &NurbsSurfaceRecord, second: bool, offset: f64, scale: f64) -> Stated<[f64; 2]> {
    let (knots, degree) = if second { (&net.v_knots, net.v_degree) } else { (&net.u_knots, net.u_degree) };
    run(knots, degree, offset, scale)
}

/// Whether what is there over `of` is there over `at` but for `near`.
fn reaches(of: [f64; 2], at: [f64; 2], near: f64) -> bool {
    at[0] >= of[0] - near && at[1] <= of[1] + near
}

fn place(h: &H) -> P3 {
    [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
}

fn length(p: P3) -> f64 {
    dot(p, p).sqrt()
}

/// How near a section is solved to at `m` ([`SOLVED`]), `m` that far from the origin.
fn solved_at(m: f64) -> f64 {
    SOLVED * m.max(1.0)
}

/// How often a list of knots or stations was looked at, for what it costs.
#[cfg(test)]
pub(super) mod looks {
    use std::cell::Cell;
    thread_local!(static LOOKS: Cell<usize> = const { Cell::new(0) });
    pub(in super::super) fn one() {
        LOOKS.with(|n| n.set(n.get() + 1));
    }
    pub(in super::super) fn taken() -> usize {
        LOOKS.with(|n| n.replace(0))
    }
}

pub(super) fn looked<T>(at: T) -> T {
    #[cfg(test)]
    looks::one();
    at
}

/// `a b` and what it leaves out, by each cut into halves whose products are exact.
fn exact_product(a: f64, b: f64) -> (f64, f64) {
    let halves = |x: f64| {
        let c = 134_217_729.0 * x;
        let hi = c - (c - x);
        (hi, x - hi)
    };
    let (p, (a0, a1), (b0, b1)) = (a * b, halves(a), halves(b));
    (p, ((a0 * b0 - p) + a0 * b1 + a1 * b0) + a1 * b1)
}

/// How far the places of `a` and `b` are apart, and no less than that number is out by. It goes by
/// `a w_b - b w_a`, what is left of it when the two products are taken off one another exactly, so
/// where the two are does not come into it.
fn apart(a: &H, b: &H) -> (f64, f64) {
    let over = a[3] * b[3];
    let mut doubt = 0.0;
    let d: P3 = std::array::from_fn(|i| {
        let ((p, ep), (q, eq)) = (exact_product(a[i], b[3]), exact_product(b[i], a[3]));
        let (d, ed) = exact_sum(p, -q);
        let left = (ep - eq) + ed;
        doubt += f64::EPSILON * (4.0 * d.abs() + 4.0 * (ep.abs() + eq.abs() + ed.abs())) / over;
        (d + left) / over
    });
    let far = length(d);
    (far, doubt + 4.0 * f64::EPSILON * far)
}

/// How far the weights of `b` to `a` and of `d` to `c` are from one ratio, of it, and no less than
/// that number is out by: by `b c - a d`, the two products taken off one another exactly.
fn mixed([a, b]: [f64; 2], [c, d]: [f64; 2]) -> (f64, f64) {
    let ((p, ep), (q, eq)) = (exact_product(b, c), exact_product(a, d));
    let (far, ed) = exact_sum(p, -q);
    let left = (ep - eq) + ed;
    let doubt = 4.0 * f64::EPSILON * (far.abs() + ep.abs() + eq.abs() + ed.abs());
    let ratio = ((far + left) / q).abs();
    (ratio, doubt / q + 4.0 * f64::EPSILON * ratio)
}

/// How far a mean of the first of each of `pairs` by its weights is from the same mean of the
/// second, whatever share of each is taken: no more than the number returned. Where each two are
/// within `gap`, and their weights within the share `m` of one ratio, that is `gap + m size / (1 -
/// m)`, `size` how far any of the first is from one of them. `None` where the weights are not
/// within [`ONE_RATIO`] of one ratio.
fn mean_apart(pairs: &[[H; 2]]) -> Option<f64> {
    let [a0, b0] = pairs.first()?;
    let (mut gap, mut share, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
    for [a, b] in pairs {
        let ((far, doubt), (off, unsure), (wide, more)) = (apart(a, b), mixed([a[3], b[3]], [a0[3], b0[3]]), apart(a, a0));
        let (far, off, wide) = (far + doubt, off + unsure, wide + more);
        if !(far.is_finite() && wide.is_finite() && off <= ONE_RATIO) {
            return None;
        }
        (gap, share, size) = (gap.max(far), share.max(off), size.max(wide));
    }
    // (the last factor takes in 1 - m, and the rounding of the sum itself)
    Some((gap + share * size) * (1.0 + 2.0 * ONE_RATIO))
}

/// How far a mean of `points`, each worked out to within what is beside it, is from the same mean of
/// what they are of, whatever share of each is taken: no more than the number returned. Their
/// places are off by so much, and their weights by a share that moves it by twice that of how far
/// they are from one another.
fn mean_out(points: &[(H, H)]) -> f64 {
    let Some((from, _)) = points.first() else { return 0.0 };
    let (mut gap, mut share, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (h, e) in points {
        gap = gap.max(out_by(h, e));
        share = share.max(e[3] / (h[3] - e[3]));
        size = size.max(length(sub(place(h), place(from))));
    }
    if share < 0.25 { gap + 4.0 * share * (size + 2.0 * gap) } else { f64::INFINITY }
}

/// Whether lines of control points end where they start, so that what they are of goes on round
/// from its end into its start: at the same points, and with weights in one ratio, without which
/// what lies between the lines does not meet. What is not known of how near they are counts as a
/// gap, and what is not known of their size counts against it.
fn close(lines: &[Vec<H>]) -> bool {
    let Some(from) = lines.first().and_then(|l| l.first()) else { return false };
    let size = lines.iter().flatten().fold(0.0_f64, |m, h| {
        let (far, doubt) = apart(h, from);
        m.max(far - doubt)
    });
    let ends: Option<Vec<[H; 2]>> = lines.iter().map(|l| Some([*l.first()?, *l.last()?])).collect();
    ends.and_then(|ends| mean_apart(&ends)).is_some_and(|gap| gap <= CLOSED * size.min(1.0))
}

/// Whether `c` ends where it starts.
fn is_closed(c: &NurbsCurveRecord) -> bool {
    close(&[homogeneous(&c.points, c.weights.as_deref())])
}

/// `a + b` and what it leaves out.
fn exact_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let t = s - a;
    (s, (a - (s - t)) + (b - t))
}

/// `knots`, one curve's a period on, each once and rising, on the `stations` that taking the
/// period off rounded them away from; the stations each once and rising. A section is solved at
/// each station by the piece that starts there and the one that ends there, so a knot a rounding to
/// one side of it gives it the wrong one. One that is on a station stays, one with a single station
/// within `near` goes there, and one with none is no station. `None` where one has two to choose
/// from, or two come to one.
fn onto_stations(knots: &[f64], stations: &[f64], near: f64) -> Option<Vec<f64>> {
    let first = |before: &dyn Fn(f64) -> bool| stations.partition_point(|s| looked(before(*s)));
    let placed: Option<Vec<f64>> = knots
        .iter()
        .map(|t| {
            if stations.get(first(&|s| s < *t)) == Some(t) {
                return Some(*t);
            }
            let i = first(&|s| s - t < -near);
            let beside = |i: usize| stations.get(i).filter(|s| **s - t <= near);
            match (beside(i), beside(i + 1)) {
                (None, _) => Some(*t),
                (Some(s), None) => Some(*s),
                (Some(_), Some(_)) => None,
            }
        })
        .collect();
    placed.filter(|p| p.windows(2).all(|w| w[0] < w[1]))
}

/// The one of `row`, rising, nearest to `t`, where that is within `near`: `t` itself where it is one.
pub(super) fn nearest(row: &[f64], t: f64, near: f64) -> Option<f64> {
    let after = row.partition_point(|x| *x < t);
    let beside = [after.checked_sub(1), Some(after)].into_iter().flatten().filter_map(|i| row.get(i).copied());
    beside.filter(|x| (x - t).abs() <= near).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
}

/// The first inner knot of `knots` between `lo` and `hi` that is none of `stations`, to the bit.
fn no_station(knots: &[f64], [lo, hi]: [f64; 2], stations: &[f64]) -> Option<f64> {
    let inner = knots.iter().filter(|t| knots.first() < Some(*t) && Some(*t) < knots.last() && lo < **t && **t < hi);
    inner.copied().find(|t| stations.get(stations.partition_point(|s| s < t)) != Some(t))
}

/// The most `c` moves for each unit of its parameter.
fn fastest(c: &NurbsCurveRecord) -> Option<f64> {
    let (p, own) = (c.degree as usize, homogeneous(&c.points, c.weights.as_deref()));
    let mut most = 0.0_f64;
    for (k, q) in spans(&c.knots, p, own.len()) {
        let c = piece_within(&c.knots, p, &own, k, q)?;
        let (lo, hi) = c.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), (h, e)| (lo.min(h[3] - e[3]), hi.max(h[3] + e[3])));
        let out = |(h, e): &(H, H)| out_by(h, e);
        let leg = c.windows(2).fold(0.0_f64, |m, w| m.max(length(sub(place(&w[1].0), place(&w[0].0))) + out(&w[0]) + out(&w[1])));
        if !(lo > 0.0) {
            return None;
        }
        most = most.max(p as f64 * (hi / lo) * (hi / lo) * leg / (q[1] - q[0]));
    }
    most.is_finite().then_some(most)
}

/// The most `c`, of the points `own`, is moved by anywhere where its pieces are put on `knots`,
/// with `points`, one time or more over, no knot farther than `most` from where it was.
fn moved_by(c: &NurbsCurveRecord, own: &[H], (knots, points): (&[f64], &[H]), most: f64) -> Option<f64> {
    // A place of a piece is the same share of the way along the piece it is of, whose knots are no
    // farther from there than they were moved; and that piece is not quite its own, for where its
    // knots are not as many as its degree its points go by those beside it too.
    let p = c.degree as usize;
    let was: Vec<(usize, [f64; 2])> = spans(&c.knots, p, own.len()).collect();
    let is: Vec<(usize, [f64; 2])> = spans(knots, p, points.len()).collect();
    if !is.len().is_multiple_of(was.len().max(1)) {
        return None;
    }
    let mut turned = 0.0_f64;
    for ((k, q), (l, r)) in was.iter().cycle().zip(&is) {
        let (from, to) = piece_within(&c.knots, p, own, *k, *q).zip(piece_within(knots, p, points, *l, *r))?;
        let pairs: Vec<[H; 2]> = from.iter().zip(&to).map(|(a, b)| [a.0, b.0]).collect();
        turned = turned.max(mean_apart(&pairs)? + mean_out(&from) + mean_out(&to));
    }
    Some(most * fastest(c)? + turned)
}

/// `c`, a closed curve, carried on once round before its start or after its end, where `at` runs
/// past them. The pieces are its own, moved by its period, their knots on `stations`
/// ([`onto_stations`]). What the rounding of the knots moves the curve by, all along it, is no more
/// than a section is solved to, so what holds for the curve returned holds for `c` gone round. That
/// is of a curve in one: one whose pieces need not meet at some knot is refused.
fn carried_round(c: &NurbsCurveRecord, at: [f64; 2], stations: &[f64], radius: bool, what: &str) -> Stated<NurbsCurveRecord> {
    let lost = |why: &str| format!("{what} is closed, and could not be carried round it: {why}");
    let shape = || lost("its knots");
    let p = c.degree as usize;
    let of = run(&c.knots, c.degree, 0.0, 1.0)?;
    let (period, short) = exact_sum(of[1], -of[0]);
    let n = c.knots.len();
    let ends = c.knots.get(..=p).zip(n.checked_sub(p + 1).and_then(|i| c.knots.get(i..))).ok_or_else(shape)?;
    if !(ends.0.iter().all(|x| *x == of[0]) && ends.1.iter().all(|x| *x == of[1]) && period > 0.0) {
        return Err(shape());
    }
    let own = homogeneous(&c.points, c.weights.as_deref());
    let (Some(first), Some(last)) = (own.first().map(|h| h[3]), own.last().map(|h| h[3])) else { return Err(shape()) };
    let inner = c.knots.get(p + 1..n - p - 1).ok_or_else(shape)?;
    let rising = |x: &[f64]| x.windows(2).all(|w| w[0] <= w[1]);
    if !rising(&c.knots) || inner.windows(p + 1).any(|w| w.first() == w.last()) {
        return Err(shape());
    }
    if !rising(stations) {
        return Err(lost("its stations"));
    }
    let mut stations = stations.to_vec();
    stations.dedup();
    let mut breaks = inner.to_vec();
    breaks.dedup();
    let mut most = 0.0_f64;
    // The inner knots and the far end, `by` on.
    let mut moved = |by: f64, far: f64| -> Stated<(Vec<f64>, f64)> {
        let mut from = breaks.clone();
        if by < 0.0 {
            from.insert(0, far)
        } else {
            from.push(far)
        }
        let exact: Vec<(f64, f64)> = from.iter().map(|x| exact_sum(*x, by)).collect();
        let near = 4.0 * f64::EPSILON * period.max(of[0].abs()).max(of[1].abs());
        let to: Vec<f64> = exact.iter().map(|x| x.0).collect();
        let to = onto_stations(&to, &stations, near).ok_or_else(|| lost("its knots and its stations are too close together to be told apart"))?;
        let beside = if by < 0.0 { to.last().is_some_and(|x| *x < of[0]) } else { to.first().is_some_and(|x| *x > of[1]) };
        if !beside {
            return Err(shape());
        }
        most = to.iter().zip(&exact).fold(most, |m, (t, (s, e))| m.max((t - s).abs() + e.abs()));
        // As often as the curve has each of its own: `from` in its order, the far end apart.
        let far = if by < 0.0 { to.first() } else { to.last() };
        let mut new = to.iter().skip(usize::from(by < 0.0));
        let of = inner.chunk_by(|x, y| looked(x == y)).map(|same| Some(vec![*new.next()?; same.len()]));
        let of: Option<Vec<Vec<f64>>> = of.collect();
        Ok((of.ok_or_else(shape)?.concat(), *far.ok_or_else(shape)?))
    };
    let (mut knots, mut points) = (c.knots.clone(), own.clone());
    if at[0] < of[0] {
        // The weights of a piece may all be scaled together: the copy ends at the weight the
        // curve starts at.
        let scale = first / last;
        let mut before: Vec<H> = own.iter().map(|h| h.map(|x| x * scale)).collect();
        before.pop();
        before.append(&mut points);
        points = before;
        let (inner, far) = moved(-period, of[0])?;
        let mut k = vec![far; p + 1];
        k.extend(inner);
        k.extend(vec![of[0]; p]);
        k.extend(knots.get(p + 1..).ok_or_else(shape)?);
        knots = k;
    }
    if at[1] > of[1] {
        let scale = points.last().ok_or_else(shape)?[3] / first;
        points.extend(own.iter().skip(1).map(|h| h.map(|x| x * scale)));
        let (inner, far) = moved(period, of[1])?;
        knots.pop();
        knots.extend(inner);
        knots.extend(vec![far; p + 1]);
    }
    let by = moved_by(c, &own, (&knots, &points), most + short.abs()).ok_or_else(shape)?;
    let near = if radius { SOLVED } else { solved_between(own.iter().map(place), 0.0) };
    if !(by <= near) {
        return Err(lost(&format!("the rounding of its knots would move it by up to {by} mm")));
    }
    if !points.iter().all(|h| h.iter().all(|x| x.is_finite()) && h[3] >= LEAST_WEIGHT) {
        return Err(lost("its weights"));
    }
    let (points, weights) = plain(points, c.weights.is_some());
    Ok(NurbsCurveRecord { knots, points, weights, ..c.clone() })
}

/// That `c` keeps its weights, and as a radius (`positive`: its first coordinate) itself, over 0
/// over `q`, by the coefficients of its piece there and more than their rounding; the
/// coefficients, each with its rounding. A coefficient at 0 or under does not say that the curve gets there, only that it
/// is not seen not to.
fn over_nothing(c: &NurbsCurveRecord, q: [f64; 2], positive: bool, what: &str) -> Stated<Vec<(H, H)>> {
    let points = homogeneous(&c.points, c.weights.as_deref());
    let p = c.degree as usize;
    let made = span_on(&c.knots, p, points.len(), q).and_then(|k| piece_within(&c.knots, p, &points, k, q));
    let made = made.ok_or_else(|| format!("{what} could not be followed over {q:?}"))?;
    if !made.iter().all(|(h, e)| h[3] > e[3]) {
        return Err(format!("{what} is not seen to keep its weights over 0 where it is carried on over {q:?}"));
    }
    if positive && !made.iter().all(|(h, e)| h[0] > e[0]) {
        return Err(format!("{what} is not seen to stay over 0 where it is carried on over {q:?}"));
    }
    Ok(made)
}

/// What `at` runs past `of` by, before it and after it.
fn beyond(of: [f64; 2], at: [f64; 2]) -> [Option<[f64; 2]>; 2] {
    [(at[0] < of[0]).then_some([at[0], of[0]]), (at[1] > of[1]).then_some([of[1], at[1]])]
}

/// Whether `c` is there over `at`, but for what its last pieces go on over without leaving the
/// curve's end by more than `room` of what a section is solved to. An error is a piece that is
/// that short and not seen to stay over 0.
fn stands(c: &NurbsCurveRecord, at: [f64; 2], room: f64, positive: bool, what: &str) -> Stated<bool> {
    let of = run(&c.knots, c.degree, 0.0, 1.0)?;
    if !reaches(of, at, room * SAME_END * (of[1] - of[0])) {
        return Ok(false);
    }
    let own = homogeneous(&c.points, c.weights.as_deref());
    for (q, end) in beyond(of, at).into_iter().zip([own.first(), own.last()]) {
        let (Some(q), Some(end)) = (q, end.map(place)) else { continue };
        let on = over_nothing(c, q, positive, what)?;
        // A radius is a length by itself, wherever its section is.
        let near = if positive { SOLVED } else { solved_at(length(end)) };
        if !on.iter().all(|(h, e)| length(sub(place(h), end)) + out_by(h, e) <= room * near) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `c` over `at` too, its last pieces longer. `positive`: whether its first coordinate, a radius,
/// is to stay over 0 there.
fn lengthened(c: &NurbsCurveRecord, at: [f64; 2], positive: bool, what: &str) -> Stated<NurbsCurveRecord> {
    let of = run(&c.knots, c.degree, 0.0, 1.0)?;
    let to = [at[0].min(of[0]), at[1].max(of[1])];
    let points = homogeneous(&c.points, c.weights.as_deref());
    let bad = || format!("{what} ends at {of:?}, its net runs over {at:?}, and it could not be carried on as far");
    let (knots, points) = longer(&c.knots, c.degree as usize, &points, to).ok_or_else(bad)?;
    if !points.iter().flatten().all(|x| x.is_finite()) {
        return Err(bad());
    }
    let least = points.iter().all(|h| h[3] >= LEAST_WEIGHT);
    let (points, weights) = plain(points, c.weights.is_some());
    let long = NurbsCurveRecord { knots, points, weights, ..c.clone() };
    if !least {
        return Err(format!("{what} is not seen to keep its weights over 0 where it is carried on over {at:?}"));
    }
    // Of the curve as it is to be stored.
    for q in beyond(of, at).into_iter().flatten() {
        over_nothing(&long, q, positive, what)?;
    }
    Ok(long)
}

/// Where a foot is on its support over a part of the spine, its box there, and how near its
/// section is solved to there.
type Foot = ([[f64; 2]; 2], f64);

/// How near a section is solved to anywhere on a spine between `points`: it is no nearer the
/// origin than their box. `out`: how far each may be from where it is said to be.
fn solved_between(points: impl Iterator<Item = P3> + Clone, out: f64) -> f64 {
    let least: P3 = std::array::from_fn(|i| {
        let (lo, hi) = points.clone().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x[i]), hi.max(x[i])));
        lo.max(-hi).max(0.0)
    });
    solved_at(length(least) - out)
}

/// How near a section is solved to anywhere over `q`, of the spine `leader` whose piece there
/// starts at its knot `k`.
fn least_solved(leader: &NurbsCurveRecord, spine: &[H], k: usize, q: [f64; 2]) -> Option<f64> {
    let on = piece_within(&leader.knots, leader.degree as usize, spine, k, q)?;
    let out = on.iter().fold(0.0_f64, |m, (h, e)| m.max(out_by(h, e)));
    Some(solved_between(on.iter().map(|(h, _)| place(h)), out))
}

/// `at` cut at those of `knots` inside it.
fn cut_at<'a>(at: [f64; 2], knots: impl Iterator<Item = &'a f64>) -> Vec<[f64; 2]> {
    let mut cuts = vec![at[0]];
    cuts.extend(knots.filter(|t| at[0] < **t && **t < at[1]));
    cuts.push(at[1]);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    cuts.windows(2).map(|q| [q[0], q[1]]).collect()
}

/// Where `foot` is on its support over each part of `at`, of the spine `leader`.
fn feet(foot: &NurbsCurveRecord, leader: &NurbsCurveRecord, at: [f64; 2]) -> Stated<Vec<Foot>> {
    let bad = || "where its section meets a support could not be followed on it".to_owned();
    let (points, spine) = (homogeneous(&foot.points, foot.weights.as_deref()), homogeneous(&leader.points, leader.weights.as_deref()));
    let (p, m) = (foot.degree as usize, leader.degree as usize);
    let mut found = Vec::new();
    for q in cut_at(at, foot.knots.iter().chain(&leader.knots)) {
        let mut range = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        let on = span_on(&foot.knots, p, points.len(), q).and_then(|k| piece_within(&foot.knots, p, &points, k, q));
        for (c, e) in on.ok_or_else(bad)? {
            for (r, x) in range.iter_mut().zip([c[0] / c[3], c[1] / c[3]]) {
                let out = out_by(&c, &e);
                if !(x.is_finite() && out.is_finite()) {
                    return Err(bad());
                }
                *r = [r[0].min(x - out), r[1].max(x + out)];
            }
        }
        let near = span_on(&leader.knots, m, spine.len(), q).and_then(|k| least_solved(leader, &spine, k, q));
        found.push((range, near.ok_or_else(bad)?));
    }
    Ok(found)
}

/// The lines of control points of `net` along its first direction, or its second.
fn lines(net: &NurbsSurfaceRecord, second: bool) -> Vec<Vec<H>> {
    let points = homogeneous(&net.points, net.weights.as_deref());
    let across = (net.v_count as usize).max(1);
    if second {
        points.chunks(across).map(<[H]>::to_vec).collect()
    } else {
        (0..across).map(|j| points.iter().skip(j).step_by(across).copied().collect()).collect()
    }
}

/// How far from its end a net goes over `q`, past that end, by its last pieces: no more than the
/// number returned. `lines`: its lines of control points along the direction. `None` where a
/// weight is not seen to stay over 0.
///
/// Each coefficient over `q` is a line of points across, each so far from the end's own; and where
/// their weights are not the end's in one ratio, a point between them is moved by the difference
/// too, of the end's own size.
fn past_its_end(knots: &[f64], degree: u32, lines: &[Vec<H>], q: [f64; 2], start: bool) -> Option<f64> {
    let ends: Vec<&H> = lines.iter().map(|l| if start { l.first() } else { l.last() }).collect::<Option<_>>()?;
    let middle = place(ends.first()?);
    let size = ends.iter().fold(0.0_f64, |m, e| m.max(length(sub(place(e), middle))));
    let mut far = 0.0_f64;
    let mut ratios = vec![(f64::INFINITY, 0.0_f64); degree as usize + 1];
    for (line, end) in lines.iter().zip(&ends) {
        let k = span_on(knots, degree as usize, line.len(), q)?;
        for ((h, e), r) in piece_within(knots, degree as usize, line, k, q)?.into_iter().zip(&mut ratios) {
            if !(h[3] > e[3]) {
                return None;
            }
            far = far.max(length(sub(place(&h), place(end))) + out_by(&h, &e));
            *r = (r.0.min((h[3] - e[3]) / end[3]), r.1.max((h[3] + e[3]) / end[3]));
        }
    }
    let mixed = ratios.iter().fold(0.0_f64, |m, (lo, hi)| m.max((hi - lo) / lo));
    Some(far + mixed * size).filter(|x| x.is_finite())
}

/// Whether every point of `lines` is on the side of the apex of the cone `r` that its body is on.
fn short_of_the_apex(r: &RevolutionRecord, lines: &[Vec<H>]) -> bool {
    use cad_geom::det::DetMath;
    let Some(axis) = unit(cross(r.x_axis, r.y_axis)) else { return false };
    let slope = r.semi_angle_deg.to_radians().det_tan();
    let radius = |h: &H| r.radius + dot(sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], r.origin), axis) * slope;
    let (least, most) = lines.iter().flatten().map(radius).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
    // One side of the apex, and off it by more than the rounding of the distances.
    least > SOLVED * most.abs() || most < -SOLVED * least.abs()
}

/// Sees that the support is there where the section meets it, `on`.
fn support(s: &mut SupportRecord, on: &[Foot], short: Short) -> Stated<bool> {
    let (net, straight, turned) = match s {
        SupportRecord::Nurbs { kind, form, revolution, .. } => {
            let straight = matches!(kind, SupportKindRecord::Plane | SupportKindRecord::Cylinder | SupportKindRecord::Cone);
            (form, straight, (*kind == SupportKindRecord::Cone).then_some(revolution.as_ref()))
        }
        SupportRecord::Blend(b) => (&mut b.net, false, None),
    };
    let mut changed = false;
    for second in [false, true] {
        let i = usize::from(second);
        let r = on.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |r, (b, _)| [r[0].min(b[i][0]), r[1].max(b[i][1])]);
        let (knots, degree) = if second { (&net.v_knots, net.v_degree) } else { (&net.u_knots, net.u_degree) };
        let of = run(knots, degree, 0.0, 1.0)?;
        if reaches(of, r, 0.0) {
            continue;
        }
        let own = lines(net, second);
        // What can be made longer is, before a rounding on the way can cost it.
        let long = short == Short::Lengthened && straight && degree == 1;
        let room = if long { WRITTEN } else { 1.0 };
        // Each part by itself: one far from the origin is solved less near than another.
        let there = |(b, near): &Foot| {
            let past = beyond(of, b[i]).into_iter().zip([true, false]).filter_map(|(q, start)| Some((q?, start)));
            past.into_iter().all(|(q, start)| past_its_end(knots, degree, &own, q, start).is_some_and(|far| far <= room * near))
        };
        if close(&own) || on.iter().all(there) {
            continue;
        }
        let past = || format!("its section meets a support over {r:?}, past the {of:?} the support is there for");
        if !long {
            return Err(past());
        }
        let to = [r[0].min(of[0]), r[1].max(of[1])];
        let long: Option<Vec<_>> = own.iter().map(|l| longer(knots, 1, l, to)).collect();
        let long = long.filter(|l| !l.is_empty()).ok_or_else(past)?;
        let knots = long.first().map(|(k, _)| k.clone()).ok_or_else(past)?;
        let long: Vec<Vec<H>> = long.into_iter().map(|(_, l)| l).collect();
        if !long.iter().flatten().all(|h| h.iter().all(|x| x.is_finite()) && h[3] >= LEAST_WEIGHT) {
            return Err(format!("{}: it is not seen to keep its weights over 0", past()));
        }
        if turned.is_some_and(|r| r.is_none_or(|r| !short_of_the_apex(r, &long))) {
            return Err(format!("{}: the cone would reach its apex", past()));
        }
        // Back in the order the record has them: along the second direction first.
        let ordered: Vec<H> = if second {
            long.into_iter().flatten().collect()
        } else {
            (0..net.u_count as usize).flat_map(|i| long.iter().filter_map(move |l| l.get(i).copied())).collect()
        };
        if ordered.len() != net.points.len() {
            return Err(past());
        }
        (net.points, net.weights) = plain(ordered, net.weights.is_some());
        if second {
            net.v_knots = knots
        } else {
            net.u_knots = knots
        }
        changed = true;
    }
    Ok(changed)
}

/// Sees that `c`, of the spine's parameter, is there over `at`.
fn curve(c: &mut NurbsCurveRecord, at: [f64; 2], short: Short, radius: bool, what: &str) -> Stated<bool> {
    let room = if short == Short::Refused { 1.0 } else { WRITTEN };
    if stands(c, at, room, radius, what)? {
        return Ok(false);
    }
    if short == Short::Refused {
        let of = run(&c.knots, c.degree, 0.0, 1.0)?;
        return Err(format!("its net runs over {at:?} of its spine, and {what} is stated over {of:?}"));
    }
    *c = lengthened(c, at, radius, what)?;
    Ok(true)
}

/// `c`, closed, as it is there over `at`: gone round where it has to be.
fn gone_round(c: &NurbsCurveRecord, at: [f64; 2], stations: &[f64], radius: bool, what: &str) -> Stated<NurbsCurveRecord> {
    let mut round = carried_round(c, at, stations, radius, what)?;
    curve(&mut round, at, Short::Refused, radius, what).map_err(|why| format!("{why}, more than once round it"))?;
    Ok(round)
}

/// Sees that the round `d` is stated over the whole of `net`, and so each round it is made from.
/// Whether anything of it was changed for that: under [`Short::Refused`], only a closed spine
/// carried round.
pub(super) fn round(d: &mut BlendDefinitionRecord, net: &NurbsSurfaceRecord, short: Short) -> Stated<bool> {
    // The definition's first parameter is the spine's.
    let at = along(net, d.map.swapped, d.map.a[0], d.map.b[0])?;
    let mut changed = false;
    // A closed spine is there everywhere, and a law that closes with it. Whether the two are gone
    // round is one decision, for the writer and the reader and for both of them: closed, and `at`
    // past the ends by anything at all. How much that is, and what room either has for it, does not
    // come into it, for the last piece carried on is not where the curve goes. solidcore goes on
    // along the last pieces, so it is handed the pieces they come to.
    let own = run(&d.leader.knots, d.leader.degree, 0.0, 1.0)?;
    let closed = is_closed(&d.leader);
    let stations = &d.seeds[0].knots;
    let leader = if !closed {
        changed |= curve(&mut d.leader, at, short, false, "the spine")?;
        d.leader.clone()
    } else if reaches(own, at, 0.0) {
        d.leader.clone()
    } else {
        gone_round(&d.leader, at, stations, false, "the spine")?
    };
    if let RadiusRecord::Law(law) = &mut d.radius {
        let of = run(&law.knots, law.degree, 0.0, 1.0)?;
        if short == Short::Lengthened {
            // Written, an inner knot that is a station but for its last places is that station. The
            // net is proved against the law as it is then written ([`super::rebuild::as_written`]).
            let near = 4.0 * f64::EPSILON * of[0].abs().max(of[1].abs());
            for t in law.knots.iter_mut().filter(|t| of[0] < **t && **t < of[1]) {
                let station = stations.get(stations.partition_point(|s| *s < *t - near)).copied();
                if let Some(s) = station.filter(|s| s != t && *s <= *t + near && of[0] < *s && *s < of[1]) {
                    (*t, changed) = (s, true);
                }
            }
        }
        let gone = closed && !reaches(own, at, 0.0);
        if gone && !is_closed(law) {
            // The spine goes round to where this law says nothing: carried on, it would not be what
            // it is there. It has to be stated that far itself.
            if !reaches(of, at, 0.0) {
                return Err(format!("its net runs over {at:?}, round its closed spine, and its radius, which does not close, is stated over {of:?}"));
            }
        } else if !(closed && is_closed(law)) {
            changed |= curve(law, at, short, true, "its radius")?;
        } else if !reaches(of, at, 0.0) {
            if of != own {
                return Err(format!("its net runs over {at:?} of its closed spine, and its radius closes over {of:?}, not the spine's {own:?}"));
            }
            let round = gone_round(law, at, stations, true, "its radius")?;
            if short == Short::Refused {
                (*law, changed) = (round, true);
            }
        }
    }
    if short == Short::Refused && closed && !reaches(own, at, 0.0) {
        d.leader = leader.clone();
        changed = true;
    }
    for (foot, s) in d.seeds.iter().zip(&mut d.supports) {
        // A foot is where a reader starts to solve, and is not carried on.
        let of = run(&foot.knots, foot.degree, 0.0, 1.0)?;
        if !reaches(of, at, SAME_END * (of[1] - of[0])) {
            return Err(format!("its net runs over {at:?} of its spine, and where its section meets a support is stated over {of:?}"));
        }
        changed |= support(s, &feet(foot, &leader, at)?, short)?;
        if let SupportRecord::Blend(b) = s {
            changed |= inner(b, short)?;
        }
    }
    Ok(changed)
}

/// How often a part of the spine is halved to see its feet on their supports, and how many
/// additional halvings one round is given for that: those every part is looked at in from the
/// start ([`CLOSER_LOOKS`]) are not among them, and are bounded by themselves. A box over a part is wider than where the foot goes by a share of
/// the part's length, so one that comes to its support's edge at a station is seen on it when the
/// part there is about as short as a section is solved near: 1e-9 of it, which is 30 halvings and
/// some more for the size of things. It is a limit on the work, and says nothing of what is seen.
const FOOT_HALVINGS: usize = 40;
const ALL_FOOT_HALVINGS: usize = 4096;

/// How often a span is halved at the most to see that a foot at a knot of its support goes off it.
const CLOSER_LOOKS: usize = 5;
/// The most combinations of the supports' pieces one span is looked at on: two of each of the four
/// numbers its feet are.
const MOST_PIECES: usize = 16;

/// [`FOOT_HALVINGS`], or what a test puts in its place.
#[cfg(test)]
pub(super) mod halvings {
    use std::cell::Cell;
    thread_local!(static MOST: Cell<usize> = const { Cell::new(super::FOOT_HALVINGS) });
    pub(in super::super) fn most() -> usize {
        MOST.with(Cell::get)
    }
    /// `work` with no more than `most` halvings of a part.
    pub(in super::super) fn within<T>(most: usize, work: impl FnOnce() -> T) -> T {
        let was = MOST.with(|n| n.replace(most));
        let made = work();
        MOST.with(|n| n.set(was));
        made
    }
}

fn foot_halvings() -> usize {
    #[cfg(test)]
    return halvings::most();
    #[cfg(not(test))]
    FOOT_HALVINGS
}

/// How short the spans the kernel's certificate takes are, of one between two stations: it halves
/// that up to ten times (solidcore-kernel, blend/fillet_section, `SPAN_MAX_LEVEL` and
/// `DEEPER_LEVELS`), and the middle of the last is half as far from its end.
const LEAST_SPAN: f64 = 1.0 / 2048.0;
/// How far off a solved foot the kernel looks for the true one, of its parameter and of 1
/// (solidcore-kernel, blend/fillet_section/certificate.rs, `guess_box`).
const GUESSED: f64 = 1e-9;

/// One direction of a support a foot goes along.
struct Along<'a> {
    knots: &'a [f64],
    degree: usize,
    /// Whether every piece carried on is the support still, everywhere: that of a cylinder, a cone
    /// or a torus that closes that way, whose every piece is on the one surface.
    round: bool,
}

/// The places of the pieces before and after one that a span's middle may be on too.
type Beside = [Option<usize>; 2];

impl Along<'_> {
    fn points(&self) -> Option<usize> {
        self.knots.len().checked_sub(self.degree + 1)
    }

    /// The piece the kernel's certificate takes over a span whose feet at its ends, as solved, are
    /// at `a` and `b`, by the knot it starts at ([`solidcore_ops::blend_feet::piece_at`]).
    fn piece(&self, [a, b]: [f64; 2]) -> Option<usize> {
        let middle = 0.5 * (a + b);
        span_on(self.knots, self.degree, self.points()?, [middle; 2])
    }

    /// The piece at knot `k`, and whether the net starts and ends with it.
    fn ends(&self, k: usize) -> Option<([f64; 2], [bool; 2])> {
        let on = [*self.knots.get(k)?, *self.knots.get(k + 1)?];
        let net = [*self.knots.get(self.degree)?, *self.knots.get(self.points()?)?];
        Some((on, [on[0] == net[0], on[1] == net[1]]))
    }

    /// How far the box `on` is past the piece at knot `k`, but where that is the support still, and
    /// but for the net's own ends where the support is not `asked` to be there. `None` for what is
    /// no box, and where the way back to the piece is not all in the box `wide` that `on` is in.
    fn past(&self, k: usize, on: [f64; 2], wide: [f64; 2], asked: bool) -> Option<f64> {
        let ([from, to], [first, last]) = self.ends(k)?;
        let ([lo, hi], [low, high]) = (on, wide);
        if !(low.is_finite() && high.is_finite() && low <= lo && lo <= hi && hi <= high) {
            return None;
        }
        if self.round {
            return Some(0.0);
        }
        let before = if first && !asked { 0.0 } else { (from - lo).max(0.0) };
        let after = if last && !asked { 0.0 } else { (hi - to).max(0.0) };
        ((before == 0.0 || from <= high) && (after == 0.0 || low <= to)).then(|| before.max(after))
    }

    /// The pieces beside the one at knot `k` the certificate may take for a span it cuts one `long`
    /// between two stations into, whose feet are all in `on`, which is on the piece but for a
    /// tolerance, and go at `rate`. A span's middle is off the piece only where both its feet are at
    /// one inner knot. A foot that is nowhere near one is not, and one that goes one way and gets
    /// clear of it between any two places of such a span is not; of another it is not known.
    fn beside(&self, k: usize, on: [f64; 2], rate: [f64; 2], long: f64) -> Option<Beside> {
        let ([from, to], [first, last]) = self.ends(k)?;
        if self.round {
            return Some([None; 2]);
        }
        let clear = rate[0].max(-rate[1]) * long * LEAST_SPAN;
        // (either may be no number, and then is not clear)
        let off = |knot: f64, inside: f64| {
            let near = GUESSED * (1.0 + knot.abs());
            inside > near || clear > near + (-inside).max(0.0)
        };
        let before = if first || off(from, on[0] - from) { None } else { Some(self.knots.partition_point(|t| *t < from).checked_sub(1)?) };
        let after = if last || off(to, to - on[1]) { None } else { Some(self.knots.partition_point(|t| *t <= to).checked_sub(1)?) };
        Some([before, after])
    }
}

/// The box of a foot on its support, by its two directions.
type Box2 = [[f64; 2]; 2];

/// How far from the piece `k` of its support a foot anywhere in the box `on` is, mm: no more than
/// the number returned. The way from there to the nearest point of the piece, first in the one
/// direction and then in the other, is in the box `wide` ([`Along::past`]), over which `speeds` are
/// the longest the support's first derivatives are.
fn off(along: &[Along<'_>; 2], k: [usize; 2], on: Box2, (wide, speeds): (Box2, [f64; 2]), asked: bool) -> Option<f64> {
    let mut off = 0.0;
    for j in 0..2 {
        let past = along[j].past(k[j], on[j], wide[j], asked)?;
        off += if past > 0.0 { past * speeds[j] } else { 0.0 };
    }
    Some(off * (1.0 + 8.0 * f64::EPSILON)).filter(|off| off.is_finite())
}

/// The spans between two `stations`, rising and each once, that a net over `at` of the spine
/// needs, each cut where the net starts and ends. The first and the last also have what `at` runs
/// past the stations by. So `at` is made up of some of the parts to the bit, whatever the stations
/// are. `None` where a net is past all of them.
fn spans_of(at: [f64; 2], stations: &[f64]) -> Option<Vec<Span>> {
    let most = stations.len().checked_sub(1).filter(|n| *n > 0)?;
    let first = stations.partition_point(|s| *s <= at[0]).saturating_sub(1);
    let last = stations.partition_point(|s| *s < at[1]).min(most);
    if !(at[0] < at[1] && first < last) {
        return None;
    }
    let spans = stations.get(first..=last)?.windows(2).enumerate().map(|(i, s)| {
        let from = if i == 0 { s[0].min(at[0]) } else { s[0] };
        let to = if first + i + 1 == last { s[1].max(at[1]) } else { s[1] };
        Span { ends: [s[0], s[1]], parts: cut_at([from, to], at.iter()) }
    });
    Some(spans.collect())
}

/// A span between two stations, and the parts of the spine to look at for it.
struct Span {
    ends: [f64; 2],
    parts: Vec<[f64; 2]>,
}

/// Sees that the feet the kernel solves for the round `d`, stated over the whole of `net`
/// ([`round`]), stay on its supports as they are stated, between the sections it solves too and
/// not at those alone, and those of each round it is made from. An error is a stop.
///
/// The kernel encloses the feet over a part of a span between two stations with each support on the
/// one piece its certificate takes there, carried on; and on each other piece it may take there.
/// Where the box of all of them is on that piece, but for what a section is solved to, they are the
/// round's own; where it is not the part is halved, and what is still not seen after
/// [`FOOT_HALVINGS`] is refused. Of a span the net needs only some of, the rest is looked at too
/// ([`spans_of`]), for the certificate's piece goes by feet there; but there the support need not
/// be, and its last pieces go on.
pub(super) fn solved(d: &BlendDefinitionRecord, net: &NurbsSurfaceRecord) -> crate::Result<Stated<()>> {
    Ok(followed(d, net)?.map(|_| ()))
}

/// [`solved`], and the parts of the net's own that were seen, in order.
pub(super) fn followed(d: &BlendDefinitionRecord, net: &NurbsSurfaceRecord) -> crate::Result<Stated<Vec<[f64; 2]>>> {
    for s in &d.supports {
        if let SupportRecord::Blend(b) = s
            && let Err(why) = solved(&b.definition, &b.net)?
        {
            return Ok(Err(format!("the round it is made from is lost: {why}")));
        }
    }
    let made = super::rebuild::spline(net);
    let label = BlendDefinition::Procedural(Box::new(d.clone()));
    match kernel_feet(&label, &made, |feet| stay_on(feet, d, net)) {
        Ok(seen) => Ok(seen.map_err(|why| format!("its section is not seen to stay on its supports: {why}"))),
        Err(e) => match crate::body::ops_failure("following a round on its supports", e) {
            stopped @ crate::KernelError::Stopped(_) => Err(stopped),
            refused => Ok(Err(format!("its section could not be followed on its supports ({refused})"))),
        },
    }
}

fn stay_on(kernel: &Feet<'_>, d: &BlendDefinitionRecord, net: &NurbsSurfaceRecord) -> Stated<Vec<[f64; 2]>> {
    let bad = || "it could not be followed".to_owned();
    let ways = |i: usize| -> Option<[Along<'_>; 2]> {
        let turned = match &d.supports[i] {
            SupportRecord::Nurbs { kind, form, .. } => {
                use SupportKindRecord::{Cone, Cylinder, Torus};
                matches!(kind, Cylinder | Cone | Torus).then_some(form)
            }
            SupportRecord::Blend(_) => None,
        };
        let [u, v] = kernel.support(i)?;
        let way = |(knots, degree), second: bool| {
            let round = turned.is_some_and(|form| close(&lines(form, second)));
            Along { knots, degree, round }
        };
        Some([way(u, false), way(v, true)])
    };
    let ways = [ways(0).ok_or_else(bad)?, ways(1).ok_or_else(bad)?];
    let spine = homogeneous(&d.leader.points, d.leader.weights.as_deref());
    let (knots, p) = kernel.spine();
    if knots != d.leader.knots.as_slice() || p != d.leader.degree as usize {
        return Err(bad());
    }
    let [stations, others] = [0, 1].map(|i| {
        let mut stations = d.seeds[i].knots.clone();
        stations.dedup();
        stations
    });
    if stations != others || !stations.is_sorted() {
        return Err("its feet are not stated over one row of stations".into());
    }
    let at = along(net, d.map.swapped, d.map.a[0], d.map.b[0])?;
    let spans = spans_of(at, &stations).ok_or_else(bad)?;
    // The certificate takes the spine and the law over a span each on one piece too, the spine on the
    // one at the span's middle and the law on the one at the middle of each part of it. So all over
    // the parts looked at, what they run past the stations by too, their knots are to be stations.
    let law = if let RadiusRecord::Law(law) = &d.radius { Some(("radius", law)) } else { None };
    let hull = spans.first().and_then(|s| s.parts.first()).zip(spans.last().and_then(|s| s.parts.last()));
    let hull = hull.map(|(a, b)| [a[0], b[1]]).ok_or_else(bad)?;
    for (what, c) in [("spine", &d.leader)].into_iter().chain(law) {
        if let Some(t) = no_station(&c.knots, hull, &stations) {
            return Err(format!("its {what} has a knot at {t}, where none of its stations is"));
        }
    }
    let stand = |k: usize, s: f64| Some(Rc::new(kernel.stand(s, least_solved(&d.leader, &spine, k, [s, s])?)?));
    let (mut seen, mut room) = (Vec::new(), ALL_FOOT_HALVINGS);
    for span in spans {
        let lost = || format!("over {:?} of its spine", span.ends);
        let k = span_on(knots, p, spine.len(), [0.5 * (span.ends[0] + span.ends[1]); 2]).ok_or_else(lost)?;
        let (a, b) = stand(k, span.ends[0]).zip(stand(k, span.ends[1])).ok_or_else(lost)?;
        // The piece of each support the certificate takes over the whole of the span.
        let (from, to) = (a.feet(), b.feet());
        let mut on = [[0; 2]; 2];
        for (i, row) in on.iter_mut().enumerate() {
            for (j, on) in row.iter_mut().enumerate() {
                *on = ways[i][j].piece([from[i][j], to[i][j]]).ok_or_else(lost)?;
            }
        }
        // And each other it may take over a share of it, each combination once.
        let (mut all, mut next) = (vec![on], 0);
        while let Some(on) = all.get(next).copied() {
            if all.len() > MOST_PIECES {
                return Err(format!("{}, where it is by too many knots at once", lost()));
            }
            let over = Over { kernel, ways: &ways, leader: &d.leader, spine: &spine, k, on, at, ends: [&a, &b] };
            // One box over all of the span says little of how its feet go: shorter ones are asked
            // before a foot that is at a knot is taken to go along it.
            let mut beside = Vec::new();
            for least in 0..=CLOSER_LOOKS {
                let hull = over.see(&span.parts, &stand, &mut room, least)?;
                beside.clear();
                for (i, j) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let long = span.ends[1] - span.ends[0];
                    let pieces = ways[i][j].beside(on[i][j], hull.on[i][j], hull.rates[i][j], long).ok_or_else(lost)?;
                    beside.extend(pieces.into_iter().flatten().map(|piece| (i, j, piece)));
                }
                if beside.is_empty() {
                    break;
                }
            }
            if next == 0 {
                seen.extend(span.parts.iter().filter(|q| over.asked(q)));
            }
            for (i, j, piece) in beside {
                let mut other = on;
                other[i][j] = piece;
                if !all.contains(&other) {
                    all.push(other);
                }
            }
            next += 1;
        }
    }
    Ok(seen)
}

/// What a round's feet are looked at with over one span between two stations.
struct Over<'a, 'k> {
    kernel: &'a Feet<'k>,
    ways: &'a [[Along<'a>; 2]; 2],
    leader: &'a NurbsCurveRecord,
    spine: &'a [H],
    /// The spine's piece, by the knot it starts at, and each support's.
    k: usize,
    on: [[usize; 2]; 2],
    /// What the net runs over.
    at: [f64; 2],
    /// The sections at the span's two stations.
    ends: [&'a Stand; 2],
}

/// Whether the foot parameter `x`, as solved, is in the box `[lo, hi]`, but for `room`. What is no
/// number is not.
fn holds([lo, hi]: [f64; 2], x: f64, room: f64) -> bool {
    lo - room <= x && x <= hi + room
}

/// Whether the section `stand` is of the solution that `over` encloses, where it is one of those
/// over `q`: its feet are in the boxes, but for what its solve stops at.
fn of_one(over: &FeetOver, q: [f64; 2], stand: &Stand) -> bool {
    let (step, places) = STOPS;
    let feet = stand.feet();
    let there = |i: usize, j: usize| {
        let far = over.points[i].iter().flatten().fold(1.0_f64, |m, x| m.max(x.abs()));
        let least = over.least[i][j];
        let rounding = if least > 0.0 { places * f64::EPSILON * far / least } else { 0.0 };
        holds(over.on[i][j], feet[i][j], step * (1.0 + feet[i][j].abs()) + rounding)
    };
    !(q[0] <= stand.at() && stand.at() <= q[1]) || (there(0, 0) && there(0, 1) && there(1, 0) && there(1, 1))
}

/// The feet `t` of the way from those of `a` to those of `b`.
fn feet_between([a, b]: [&Stand; 2], t: f64) -> Box2 {
    let (a, b) = (a.feet(), b.feet());
    std::array::from_fn(|i| std::array::from_fn(|j| (1.0 - t) * a[i][j] + t * b[i][j]))
}

impl Over<'_, '_> {
    /// Whether the supports are asked to be there over `q`: over what the net runs over.
    fn asked(&self, q: &[f64; 2]) -> bool {
        self.at[0] <= q[0] && q[1] <= self.at[1]
    }

    /// The section at `s`, half way from that of `a` to that of `b`, solved as the certificate solves
    /// it as the middle of a piece and as the end of two: from the feet half way between the two, and
    /// from those as far between the ones at the span's stations. The two are to be one.
    /// Past the stations, where it solves none, it is the station's own.
    fn half(&self, s: f64, [a, b]: [&Stand; 2], stand: &impl Fn(usize, f64) -> Option<Rc<Stand>>) -> Option<Rc<Stand>> {
        let [from, to] = self.ends.map(Stand::at);
        if !(from < s && s < to && a.at() < b.at()) {
            return stand(self.k, s);
        }
        let near = least_solved(self.leader, self.spine, self.k, [s, s])?;
        let share = |[a, b]: [&Stand; 2]| (s - a.at()) / (b.at() - a.at());
        let [middle, end] = [[a, b], self.ends].map(|of| self.kernel.stand_from(s, feet_between(of, share(of)), near));
        let (middle, end) = middle.zip(end)?;
        // Within the room the kernel gives a guess, each is in the other's box, and there is one there.
        let one = middle.feet().iter().flatten().zip(end.feet().iter().flatten()).all(|(x, y)| (x - y).abs() <= GUESSED * (1.0 + x.abs()));
        one.then(|| Rc::new(middle))
    }

    /// The feet over all of `parts`, seen to stay on the supports' pieces over each: by one box over
    /// the whole of it, or over the whole of each half, and so on, each halved `least` times at
    /// least. `room`: how many additional halvings there may be past those.
    fn see(&self, parts: &[[f64; 2]], stand: &impl Fn(usize, f64) -> Option<Rc<Stand>>, room: &mut usize, least: usize) -> Stated<FeetOver> {
        let unseen = |q: [f64; 2]| format!("over {q:?} of its spine");
        let mut all: Option<FeetOver> = None;
        for part in parts {
            let asked = self.asked(part);
            let ends = stand(self.k, part[0]).zip(stand(self.k, part[1])).ok_or_else(|| unseen(*part))?;
            let mut left = vec![(*part, ends.0, ends.1, 0, None::<FeetOver>)];
            while let Some((q, a, b, depth, mut wide)) = left.pop() {
                // The kernel takes the law on the piece the part's middle is on, so that has to be
                // inside the part.
                let middle = 0.5 * (q[0] + q[1]);
                if !(q[0] < middle && middle < q[1]) {
                    return Err(unseen(q));
                }
                let near = least_solved(self.leader, self.spine, self.k, q).ok_or_else(|| unseen(q))?;
                let half = self.half(middle, [&a, &b], stand).ok_or_else(|| unseen(q))?;
                // What the box says is of the certificate's own feet where the sections solved over `q`
                // are in it: what ties the two is at `Feet::over`.
                let over = if depth < least { None } else { self.kernel.over(q, [&a, &b], self.k, self.on) };
                let over = over.filter(|over| [&a, &half, &b].into_iter().all(|x| of_one(over, q, x)));
                let known = |over: &FeetOver| over.rates.iter().flatten().flatten().all(|x| x.is_finite());
                if let Some(over) = over.filter(known) {
                    // A foot that crosses a knot at a station may be past it by a rounding all over a
                    // short part: the way back to it is in the box of the longer part that is of.
                    let far = |wide: &FeetOver| -> Option<f64> {
                        let far = |i: usize| off(&self.ways[i], self.on[i], over.on[i], (wide.on[i], wide.speeds[i]), asked);
                        Some(far(0)?.max(far(1)?))
                    };
                    let own = far(&over);
                    if own.or_else(|| far(wide.as_ref()?)).is_some_and(|far| far <= near) {
                        all = Some(all.map_or(over, |all| both(&all, &over)));
                        continue;
                    }
                    if own.is_some() {
                        wide = Some(over);
                    }
                }
                if depth >= least {
                    *room = room.checked_sub(1).filter(|_| depth < foot_halvings()).ok_or_else(|| unseen(q))?;
                }
                left.push(([middle, q[1]], half.clone(), b, depth + 1, wide));
                left.push(([q[0], middle], a, half, depth + 1, wide));
            }
        }
        all.ok_or_else(|| "it could not be followed".to_owned())
    }
}

/// What holds over two parts of the spine, each with its feet.
fn both(a: &FeetOver, b: &FeetOver) -> FeetOver {
    let hull = |a: [f64; 2], b: [f64; 2]| [a[0].min(b[0]), a[1].max(b[1])];
    let each = |a: &[[[f64; 2]; 2]; 2], b: &[[[f64; 2]; 2]; 2]| std::array::from_fn(|i| std::array::from_fn(|j| hull(a[i][j], b[i][j])));
    let speeds = std::array::from_fn(|i| std::array::from_fn(|j| a.speeds[i][j].max(b.speeds[i][j])));
    let least = std::array::from_fn(|i| std::array::from_fn(|j| a.least[i][j].min(b.least[i][j])));
    let points = std::array::from_fn(|i| std::array::from_fn(|j| hull(a.points[i][j], b.points[i][j])));
    FeetOver { on: each(&a.on, &b.on), rates: each(&a.rates, &b.rates), speeds, least, points }
}

/// Sees that the spine of a round of an exact class is stated over the whole of `net`, and each
/// round it is made from over its own. The class says nothing of where its section meets its
/// supports, so nothing is asked of that.
pub(super) fn exact_round(d: &mut ExactRoundDefinition, net: &NurbsSurfaceRecord, short: Short) -> Stated<bool> {
    let at = along(net, d.leader_map.along_v, d.leader_map.a, d.leader_map.b)?;
    let mut changed = match &mut d.leader {
        Some(leader) if !is_closed(leader) => curve(leader, at, short, false, "the spine")?,
        _ => false,
    };
    for s in &mut d.supports {
        if let SupportRecord::Blend(b) = s {
            changed |= inner(b, short)?;
        }
    }
    Ok(changed)
}

/// [`round`], of a round another is made from.
pub(super) fn inner(b: &mut ProceduralBlendRecord, short: Short) -> Stated<bool> {
    round(&mut b.definition, &b.net, short).map_err(|why| format!("the round it is made from is lost: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// `x(t) = 1 + t` over [0, 1] as a law, its values multiplied by `weights` where given.
    fn line(values: [f64; 2], weights: Option<[f64; 2]>) -> NurbsCurveRecord {
        let w = weights.unwrap_or([1.0; 2]);
        NurbsCurveRecord {
            dim: 3,
            points_3d: true,
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[values[0] * w[0], 0.0, 0.0], [values[1] * w[1], 0.0, 0.0]],
            weights: weights.map(|w| w.to_vec()),
        }
    }

    #[test]
    fn a_curve_is_carried_on_as_the_same_polynomial() {
        // t³ − t over [0, 1] and [1, 3], its polar form at the knots, carried on to [−1/2, 4].
        let polar = |a: f64, b: f64, c: f64| a * b * c - (a + b + c) / 3.0;
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0, 3.0];
        let points: Vec<H> = (1..=5).map(|i| [polar(knots[i], knots[i + 1], knots[i + 2]), 0.0, 0.0, 1.0]).collect();
        let (long, moved) = longer(&knots, 3, &points, [-0.5, 4.0]).unwrap();
        assert_eq!(long, [-0.5, -0.5, -0.5, -0.5, 1.0, 4.0, 4.0, 4.0, 4.0], "no new knot");
        for (i, h) in (1..=5).zip(&moved) {
            let want = polar(long[i], long[i + 1], long[i + 2]);
            assert!((h[0] - want).abs() <= 1e-13 * (1.0 + want.abs()) && h[3] == 1.0, "{i}: {h:?} for {want}");
        }
    }

    /// A square of side 1 whose corners are at `from`, `from + side` and so on: `4 side` round.
    fn square(from: f64, side: f64) -> NurbsCurveRecord {
        let at = [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0].map(|i| from + side * i);
        let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]];
        NurbsCurveRecord { dim: 3, points_3d: true, degree: 1, knots: at.to_vec(), points: corners.to_vec(), weights: None }
    }

    #[test]
    fn a_closed_curve_is_carried_round_onto_its_stations() {
        // From its corner at t = 0.1, 0.4 on each side: 1.6 round. Turned back once, its corners
        // are at -1.1, -0.7 and -0.3, where 0.5 - 1.6 and its like do not round to.
        let mut square = square(0.1, 0.4);
        square.knots = vec![0.1, 0.1, 0.5, 0.9, 1.3, 1.7, 1.7];
        let stations = [-1.1, -0.7, -0.3, 0.1, 0.5];
        assert!([0.5, 0.9, 1.3].iter().any(|t| !stations.contains(&(t - 1.6))), "nothing rounds");
        let round = carried_round(&square, [-1.1, 0.5], &stations, false, "it").unwrap();
        assert_eq!(round.knots[2..=6], [-1.1, -0.7, -0.3, 0.1, 0.5]);
        assert_eq!(round.points, [&square.points[..4], &square.points[..]].concat());
        // Nor does it matter how far off it is: there a place is rounded by more.
        square.points.iter_mut().for_each(|p| p[0] += 1e7 / 3.0);
        assert!(carried_round(&square, [-1.1, 0.5], &stations, false, "it").is_ok());
        assert!(gone_round(&square, [-1.6, 0.5], &stations, false, "it").unwrap_err().contains("more than once round"));
    }

    #[test]
    fn a_long_curve_is_carried_round_without_looking_at_every_station_for_every_knot() {
        // A spine of as many corners as a large record may well have, with a station at each and at
        // each of a turn before.
        let n = 4096_usize;
        let corner = |i: usize| {
            let a = std::f64::consts::TAU * (i % n) as f64 / n as f64;
            [100.0 * a.det_cos(), 100.0 * a.det_sin(), 0.0]
        };
        let knots = [vec![0.0], (0..=n).map(|i| i as f64).collect(), vec![n as f64]].concat();
        let c = NurbsCurveRecord { dim: 3, points_3d: true, degree: 1, knots, points: (0..=n).map(corner).collect(), weights: None };
        let stations: Vec<f64> = (0..=2 * n).map(|i| i as f64 - n as f64).collect();
        looks::taken();
        let round = carried_round(&c, [-(n as f64), n as f64], &stations, false, "it").unwrap();
        let looks = looks::taken();
        assert_eq!((round.knots.len(), round.knots[1]), (2 * n + 3, -(n as f64)));
        // 2^13 stations and one: fourteen looks find a place among them, two places at most to a
        // knot, and one look more to see which knots are the same.
        assert!(looks > 0 && looks <= (2 * 14 + 1) * (n + 1), "{looks} looks for {n} knots and {} stations", stations.len());
    }

    #[test]
    fn a_curve_in_pieces_that_need_not_meet_is_not_carried_round() {
        let mut c = square(0.0, 1.0);
        let stations = [-4.0, -3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
        assert!(carried_round(&c, [-4.0, 4.0], &stations, false, "it").is_ok());
        // Its corner at 2 twice, a millimetre apart.
        c.knots.insert(3, 2.0);
        c.points.insert(3, [2.0, 1.0, 0.0]);
        assert!(carried_round(&c, [-4.0, 4.0], &stations, false, "it").unwrap_err().contains("its knots"));
    }

    #[test]
    fn a_piece_as_short_as_rounding_is_followed_as_itself() {
        // From 2 back to 1 between two numbers next to one another, whose middle is the second.
        let least = 2.0_f64.det_powi(-53);
        let (a, b) = (0.5 + least, 0.5 + 2.0 * least);
        let knots = vec![0.0, 0.0, a, b, b + 2.0_f64.det_powi(-20), 1.0, 1.0];
        let points = [0.0, 2.0, 1.0, 3.0, 4.0].map(|x| [x, 0.0, 0.0]).to_vec();
        let c = NurbsCurveRecord { knots, points, ..line([0.0; 2], None) };
        let fastest = fastest(&c).unwrap();
        assert!(fastest >= 1.0 / (b - a), "1 mm over {}: {fastest}", b - a);
        let over: Vec<[f64; 2]> = feet(&c, &c, [0.0, 1.0]).unwrap().iter().map(|(on, _)| on[0]).collect();
        // Itself, and the rounding of working it out.
        let near = |x: f64, to: f64| (0.0..=1e-14).contains(&(x - to));
        assert!(near(1.0, over[1][0]) && near(over[1][1], 2.0), "{over:?}");
    }

    #[test]
    fn a_curve_of_weights_closes_by_its_places_wherever_it_is() {
        // A side out and a side back of 1 mm, its ends `gap` apart, each weight 2.
        let c = |x: f64, gap: f64| {
            let points = [[x, 0.0, 0.0], [x, 1.0, 0.0], [x + gap, 0.0, 0.0]];
            let points = points.iter().map(|p| p.map(|x| 2.0 * x)).collect();
            NurbsCurveRecord { knots: vec![0.0, 0.0, 0.5, 1.0, 1.0], points, weights: Some(vec![2.0; 3]), ..line([0.0; 2], None) }
        };
        let (far, gap) = (2.0_f64.det_powi(30), 2.0_f64.det_powi(-21));
        assert_eq!((far + gap) - far, gap, "a gap there");
        for x in [0.0, far] {
            assert!(is_closed(&c(x, 0.0)), "at {x}");
            assert!(!is_closed(&c(x, gap)), "{gap} mm apart at {x}");
        }
        // Of three times the weight at its end, and still at one place.
        let mut thirds = c(far, 0.0);
        thirds.points[2] = [far * 6.0, 0.0, 0.0];
        thirds.weights = Some(vec![2.0, 2.0, 6.0]);
        assert!(is_closed(&thirds));
    }

    #[test]
    fn a_curve_carried_round_keeps_its_own_knots_where_they_are() {
        // Far along its parameter, where a rounding is 2^-22: a station that near a corner of the
        // curve's own does not draw it over.
        let far = 2.0_f64.det_powi(30);
        let c = square(far, 1.0);
        let stations = [far - 4.0, far - 3.0, far - 2.0, far - 1.0, far, far + 1.0 - 2.0_f64.det_powi(-21), far + 1.0];
        let round = carried_round(&c, [far - 4.0, far + 1.0], &stations, false, "it").unwrap();
        assert_eq!(round.knots[1..=9], [-4.0, -3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0].map(|i| far + i));
        assert_eq!(round.points, [&c.points[..4], &c.points[..]].concat());
        // One of the copy's own, with a station on each side of it and none on it, is not guessed.
        let either = [far - 3.0 - 2.0_f64.det_powi(-21), far - 3.0 + 2.0_f64.det_powi(-21)];
        assert!(carried_round(&c, [far - 4.0, far + 1.0], &either, false, "it").unwrap_err().contains("too close together"));
        // Nor is it moved by more than a section is solved to: here 2^-21 mm.
        assert!(carried_round(&c, [far - 4.0, far + 1.0], &either[..1], false, "it").unwrap_err().contains("would move it"));
        // Two that would come to one station are not made one.
        assert_eq!(onto_stations(&[1.0, 1.25], &[1.125], 0.25), None);
        assert_eq!(onto_stations(&[1.0, 1.25], &[1.0, 1.125], 0.0625), Some(vec![1.0, 1.25]));
    }

    #[test]
    fn whether_a_curve_closes_does_not_go_by_where_it_is() {
        for x in [0.0, 1e9] {
            let mut c = line([x, x + 0.5], None);
            assert!(!is_closed(&c), "half a millimetre at {x}");
            // Short of its net it is made longer, or refused, and never gone round.
            assert_eq!(curve(&mut c.clone(), [0.0, 1.1], Short::Lengthened, false, "it"), Ok(true));
            assert!(curve(&mut c, [0.0, 1.1], Short::Refused, false, "it").is_err());
            let mut round = square(0.0, 1.0);
            round.points.iter_mut().for_each(|p| p[0] += x);
            assert!(is_closed(&round), "a square at {x}");
        }
    }

    #[test]
    fn a_radius_or_a_weight_not_seen_to_stay_over_nothing_is_not_carried_on() {
        let refused = |c: &NurbsCurveRecord, at: [f64; 2]| {
            let said = [Short::Lengthened, Short::Refused].map(|short| curve(&mut c.clone(), at, short, true, "its radius").unwrap_err());
            assert!(said[0].contains("not seen"), "{said:?}");
            said
        };
        // A radius of t + 0.004 is 0 at −0.004.
        let law = line([0.004, 1.004], None);
        let short_of = lengthened(&law, [-0.0039, 1.0], true, "its radius").unwrap();
        assert!((short_of.points[0][0] - 0.0001).abs() <= 1e-15);
        assert!(refused(&law, [-0.0041, 1.0])[0].contains("stay over 0"));
        // A weight of the same course, under a radius that stays 1.
        let law = line([1.0, 1.0], Some([0.004, 1.004]));
        assert!(lengthened(&law, [-0.0039, 1.0], true, "its radius").is_ok());
        assert!(refused(&law, [-0.0041, 1.0])[0].contains("its weights over 0"));

        // The same of one that reaches 0 within what the parameters may be out by: 2^-36 + t, to
        // -2^-35, is missing 3e-11 of its range, and is refused for its sign on either side.
        let (least, to) = (2.0_f64.det_powi(-36), [-(2.0_f64.det_powi(-35)), 1.0]);
        let radius = line([least, least + 1.0], None);
        let weight = line([1.0, 1.0], Some([least, least + 1.0]));
        for (c, says) in [(&radius, "stay over 0"), (&weight, "its weights over 0")] {
            for said in refused(c, to) {
                assert!(said.contains(says), "{said}");
            }
        }
        // One of 1 there is let stand.
        assert_eq!(curve(&mut line([1.0, 2.0], None), to, Short::Refused, true, "its radius"), Ok(false));

        // (t + 1/2)² carried on to -1 is 0 on the way, though it is 1/4 at both ends; with 0.3 on
        // top all its coefficients there are over 0.
        let square = |up: f64| NurbsCurveRecord {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: [0.25, 0.75, 2.25].map(|x| [x + up, 0.0, 0.0]).to_vec(),
            ..line([0.0; 2], None)
        };
        refused(&square(0.0), [-1.0, 1.0]);
        assert_eq!(curve(&mut square(0.3), [-1.0, 1.0], Short::Lengthened, true, "its radius"), Ok(true));
    }

    #[test]
    fn a_large_radius_is_there_by_no_more_than_a_small_one() {
        // A radius of 1 km that grows by a tenth of it to the parameter, 1e-10 short: 1e-5 mm, and
        // a hundredth of what is let pass at a place 1 km away from the origin. As a spine it is there.
        let mut law = line([1e6, 1.1e6], None);
        let at = [-1e-10, 1.0];
        assert!(curve(&mut law.clone(), at, Short::Refused, true, "its radius").unwrap_err().contains("stated over"));
        assert_eq!(curve(&mut law, at, Short::Refused, false, "the spine"), Ok(false));
    }

    #[test]
    fn a_curve_quick_at_its_end_is_not_there_for_being_near_in_its_parameter() {
        // 1000 mm to the parameter: 1e-10 of its range before its start, at the origin, is 1e-7 mm.
        let mut c = line([0.0, 1000.0], None);
        let at = [-1e-10, 1.0];
        assert!(curve(&mut c.clone(), at, Short::Refused, false, "it").unwrap_err().contains("stated over"));
        assert_eq!(curve(&mut c, at, Short::Lengthened, false, "it"), Ok(true));
        assert_eq!(curve(&mut c, at, Short::Refused, false, "it"), Ok(false));
    }

    /// A net of two lines from one place to the next, each by its points along X and its weights.
    fn two_lines(knots: &[f64], degree: u32, x: &[f64], weights: [&[f64]; 2]) -> NurbsSurfaceRecord {
        let row = |y: f64, w: &[f64]| x.iter().zip(w).map(|(x, w)| [x * w, y * w, 0.0]).collect::<Vec<_>>();
        NurbsSurfaceRecord {
            u_degree: 1,
            v_degree: degree,
            u_count: 2,
            v_count: x.len() as u32,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: knots.to_vec(),
            points: [row(0.0, weights[0]), row(1.0, weights[1])].concat(),
            weights: Some(weights.concat()),
        }
    }

    #[test]
    fn a_support_slow_at_its_end_is_not_there_far_past_it() {
        // It leaves its end at 3e-10 mm to the parameter and gathers speed: a thousandth of the way
        // on it is 3e-6 mm off by its square, though at that speed 1e-9 mm is 3 of its parameter.
        let knots = [[0.0; 4], [1.0; 4]].concat();
        let net = two_lines(&knots, 3, &[0.0, 1e-10, 1.0 - 1e-10, 1.0], [&[1.0; 4], &[1.0; 4]]);
        let free = SupportRecord::Nurbs { kind: SupportKindRecord::Free, form: net.clone(), revolution: None, plane: None };
        let to = |v: f64| support(&mut free.clone(), &[([[0.0, 1.0], [v, 1.0]], 1e-9)], Short::Refused);
        assert!(to(-0.1).unwrap_err().contains("the support is there for"));
        assert!(to(-1e-3).unwrap_err().contains("the support is there for"));
        assert_eq!(to(-1e-6), Ok(false), "3e-12 mm off");
        let far = past_its_end(&knots, 3, &lines(&net, true), [-0.1, 0.0], true).unwrap();
        // 3 t² − 2 t³ at −0.1, but for the 1e-10.
        assert!((0.0319..=0.1).contains(&far), "{far}");
    }

    #[test]
    fn a_net_closes_by_its_weights_too() {
        // Two lines through the same places, of weights 1, 1 and 1, 3: half way along one is at 0.5
        // and the other at 0.75.
        let closes = |w: [f64; 2]| {
            let points: Vec<H> = vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]];
            let end: Vec<H> = vec![[0.0, 0.0, 0.0, w[0]], [w[1], 0.0, 0.0, w[1]]];
            let middle: Vec<H> = vec![[0.0, 1.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0]];
            close(&[0, 1].map(|j| vec![points[j], middle[j], end[j]]))
        };
        assert!(closes([1.0, 1.0]) && closes([3.0, 3.0]));
        assert!(!closes([1.0, 3.0]));
    }

    #[test]
    fn a_net_whose_ends_differ_by_a_rounding_of_their_weights_does_not_close() {
        // Two lines from x = 0 and x = 2^26 round to where they start, of weights 1.5 there and of
        // 1 and 1 - 2^-53 at the end. Both ends are the same places and both ratios of the weights
        // the same double. Half way between the lines the start is at L/2 and the end at
        // L (1 - e) / (2 - e), e = 2^-53: L e / 4 short of it, 1.86e-9 mm.
        let (far, e) = (2.0_f64.det_powi(26), 2.0_f64.det_powi(-53));
        let net = |at: f64, last: f64| {
            let line = |x: f64, w: f64| vec![[x * 1.5, 0.0, 0.0, 1.5], [x, 1.0, 0.0, 1.0], [x * w, 0.0, 0.0, w]];
            [line(at, 1.0), line(at + far, last)]
        };
        assert!((1.0 - e) / 1.5 == 1.0 / 1.5 && far * (1.0 - e) / (1.0 - e) == far, "neither shows in a quotient");
        assert!(far * e / 4.0 > CLOSED);
        assert!(!close(&net(0.0, 1.0 - e)));
        assert!(close(&net(0.0, 1.0)));
        // The same share of lines a millimetre apart is nothing.
        let near = net(0.0, 1.0 - e).map(|l| l.into_iter().map(|h| [h[0] / far, h[1], h[2], h[3]]).collect::<Vec<_>>());
        assert!(close(&near));
    }

    /// Straight that way over [0, 1] and [1, 2], by a knot at each.
    const HALVES: [f64; 5] = [0.0, 0.0, 1.0, 2.0, 2.0];

    #[test]
    fn a_foot_off_its_piece_is_as_far_off_as_the_way_back_is_known_to_be() {
        let way = Along { knots: &HALVES, degree: 1, round: false };
        let ways = [way, Along { knots: &HALVES, degree: 1, round: false }];
        let on = |u: [f64; 2], v: [f64; 2]| off(&ways, [2, 2], [u, v], ([u, v], [1.0; 2]), true);
        assert_eq!(on([1.0, 1.5], [1.5, 2.0]), Some(0.0), "on it, its ends too");
        // Eight tenths of what is allowed in each direction are over it together.
        let near = 1e-9;
        let past = 0.8 * near;
        assert!(on([1.5, 2.0 + past], [1.2, 1.4]).unwrap() <= near);
        assert!(on([1.5, 2.0 + past], [1.0 - past, 1.4]).unwrap() > 1.5 * near);
        // x = 1.001 u - u²/2 up to u = 1 is 1e-7 to the parameter about u = 1.0009999, and 5e-7
        // past where it ends: the speed there says nothing of the way back.
        let there = [1.000_999_899, 1.000_999_901];
        let x = |u: f64| 1.001 * u - 0.5 * u * u;
        let slow = 1.001 - there[0];
        assert!((there[1] - 1.0) * slow < near && x(there[0]) - x(1.0) > 100.0 * near);
        let end = Along { knots: &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], degree: 2, round: false };
        assert_eq!(end.past(2, there, there, true), None);
        // Known over a box with the end in it, it is as far as that says; over one without the foot
        // in it, it is not.
        assert_eq!(end.past(2, there, [0.9, 1.1], true), Some(there[1] - 1.0));
        assert_eq!(end.past(2, there, [0.9, 1.000_999_9], true), None);
        // Where the net does not run the support need not be there, but past its inner knot it is
        // on another piece.
        assert_eq!((end.past(2, there, there, false), end.past(2, [0.5, 2.0], [0.5, 2.0], false)), (Some(0.0), Some(0.0)));
        assert_eq!((ways[0].past(1, [0.5, 1.5], [0.5, 1.5], false), ways[0].past(1, [1.1, 1.5], [1.1, 1.5], false)), (Some(0.5), None));
        // No box at all.
        for bad in [[0.9, 0.1], [0.1, f64::NAN], [0.1, f64::INFINITY]] {
            for round in [false, true] {
                assert_eq!(Along { knots: &HALVES, degree: 1, round }.past(1, bad, bad, true), None, "{bad:?}");
            }
        }
    }

    #[test]
    fn each_piece_the_certificate_may_take_is_followed() {
        let free = Along { knots: &HALVES, degree: 1, round: false };
        let beside = |k: usize, on: [f64; 2], rate: [f64; 2]| free.beside(k, on, rate, 1.0).unwrap();
        // From the knot at 1 on, and up to it: over any span the middle is clear of it.
        assert_eq!(beside(2, [1.0 - 1e-12, 2.0], [0.9, 1.1]), [None; 2]);
        assert_eq!(beside(1, [0.0, 1.0 + 1e-12], [0.9, 1.1]), [None; 2]);
        // Along it, or out from it and back: a span may have both its feet there, and its middle on
        // the other piece.
        assert_eq!((free.piece([1.0, 1.0]), free.piece([1.0, 1.0 - 1e-12])), (Some(2), Some(1)));
        assert_eq!(beside(2, [1.0, 1.0], [0.0, 0.0]), [Some(1), None]);
        assert_eq!(beside(1, [0.5, 1.0], [-2.0, 2.0]), [None, Some(2)]);
        // Clear of it, whichever way it goes, and at the net's own ends, where there is no other.
        assert_eq!(beside(1, [0.0, 0.9], [-2.0, 2.0]), [None; 2]);
        assert_eq!(beside(2, [1.1, 2.0], [0.0, 0.0]), [None; 2]);
        // A cylinder's pieces are all on it, all round it.
        let turned = Along { knots: &HALVES, degree: 1, round: true };
        assert_eq!(turned.beside(2, [1.0, 1.0], [0.0, 0.0], 1.0), Some([None; 2]));
    }

    #[test]
    fn a_dense_supports_piece_is_found_without_looking_at_every_one() {
        // 2^12 pieces, every eighth knot four times.
        let n = 4096_usize;
        let inner = (1..n).flat_map(|i| vec![i as f64; if i % 8 == 0 { 4 } else { 1 }]);
        let knots: Vec<f64> = [0.0; 4].into_iter().chain(inner).chain([n as f64; 4]).collect();
        let way = Along { knots: &knots, degree: 3, round: false };
        let points = knots.len() - 4;
        let places: Vec<f64> = (0..=2 * n).map(|i| 0.5 * i as f64).chain([-1.0, n as f64 + 1.0]).collect();
        looks::taken();
        let found: Vec<usize> = places.iter().map(|x| way.piece([x - 0.25, x + 0.25]).unwrap()).collect();
        let looks = looks::taken();
        // Between 2^12 and 2^13 knots: fourteen looks at most each.
        assert!(looks > 0 && knots.len() < 8192 && looks <= 14 * places.len(), "{looks} looks for {} feet", places.len());
        for (x, k) in places.iter().zip(found) {
            assert_eq!(k, solidcore_ops::blend_feet::piece_at((&knots, 3), points, *x), "the kernel's own at {x}");
            let least = x.floor().clamp(0.0, n as f64 - 1.0);
            assert_eq!([knots[k], knots[k + 1]], [least, least + 1.0], "{x}");
        }
    }

    #[test]
    fn a_knot_that_is_no_station_is_seen_wherever_the_net_runs() {
        // Stations at 0 and 1, and a net from 5e-10 before the one or to as far past the other. A knot
        // on the way there is under the net and between no two stations.
        let (far, near) = (5e-10, 2e-10);
        let stations = [0.0, 1.0];
        for (knots, over, at) in
            [([-far, -far, -near, 1.0, 1.0], [-far, 1.0], -near), ([0.0, 0.0, 1.0 + near, 1.0 + far, 1.0 + far], [0.0, 1.0 + far], 1.0 + near)]
        {
            assert_eq!(no_station(&knots, over, &stations), Some(at));
            assert_eq!(no_station(&knots, [0.0, 1.0], &stations), None, "where the net does not go");
        }
        // Three times at 0.6, and as near a station as a number can be without being it.
        assert_eq!(no_station(&[0.0, 0.0, 0.0, 0.0, 0.6, 0.6, 0.6, 1.0, 1.0, 1.0, 1.0], [0.0, 1.0], &stations), Some(0.6));
        let next = 0.5 + 2.0_f64.det_powi(-53);
        assert_eq!(no_station(&[0.0, 0.0, 0.5, 1.0, 1.0], [0.0, 1.0], &[0.0, next, 1.0]), Some(0.5));
        assert_eq!(no_station(&[0.0, 0.0, next, 1.0, 1.0], [0.0, 1.0], &[0.0, next, 1.0]), None);
    }

    #[test]
    fn what_a_piece_is_out_by_is_part_of_how_far_it_is() {
        // A radius of R = 2^27 up to 1 and of R + s - 1 after, carried on back to s = 1 - 2^-28: 2^-28
        // under R there, which rounds to R. By itself the number says 0; with what it is out by, no less
        // than the 3.7e-9 mm it is.
        let (r, by) = (2.0_f64.det_powi(27), 2.0_f64.det_powi(-28));
        let law = NurbsCurveRecord {
            knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
            points: vec![[r, 0.0, 0.0], [r, 0.0, 0.0], [r + 1.0, 0.0, 0.0]],
            ..line([0.0; 2], None)
        };
        let own = homogeneous(&law.points, None);
        let there = piece_within(&law.knots, 1, &own, 2, [1.0 - by, 1.0]).unwrap();
        assert_eq!(place(&there[0].0)[0], r, "nothing to be seen");
        assert!(by > SOLVED && out_by(&there[0].0, &there[0].1) >= by && mean_out(&there) >= by);
        // So such a curve, short by as much of a range, is not there but for a rounding.
        let short = NurbsCurveRecord { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[r, 0.0, 0.0], [r + 1.0, 0.0, 0.0]], ..line([0.0; 2], None) };
        let off = 0.5 * WRITTEN * SAME_END;
        assert!(!stands(&short, [-off, 1.0], 1.0, true, "its radius").unwrap());
        // One of 1 mm is.
        assert!(stands(&line([1.0, 2.0], None), [-off, 1.0], 1.0, true, "its radius").unwrap());
    }

    #[test]
    fn a_solved_foot_off_the_box_is_not_on_its_solution() {
        assert!(holds([1.0, 2.0], 1.0, 0.0) && holds([1.0, 2.0], 2.0, 0.0));
        // Beside it, on either side, by more and by less than a solve stops at.
        for x in [1.0 - 1e-9, 2.0 + 1e-9] {
            assert!(!holds([1.0, 2.0], x, 1e-12) && holds([1.0, 2.0], x, 1e-8));
        }
        for (on, x) in [([1.0, 2.0], f64::NAN), ([1.0, 2.0], f64::INFINITY), ([f64::NAN; 2], 1.0)] {
            assert!(!holds(on, x, 1e-12));
        }
    }

    #[test]
    fn the_whole_of_a_net_is_in_the_parts_looked_at() {
        let stations = [0.0, 1.0, 2.0, 3.0];
        let short = 1e-10;
        for (at, spans) in [
            ([0.0, 3.0], 3),
            // Past the first station, past the last, and both.
            ([-short, 3.0], 3),
            ([0.0, 3.0 + short], 3),
            ([-short, 3.0 + short], 3),
            // Only some of them, and some of one.
            ([1.0, 2.0], 1),
            ([0.5, 1.5], 2),
            ([1.25, 1.5], 1),
            ([2.5, 3.0 + short], 1),
        ] {
            let found = spans_of(at, &stations).unwrap();
            assert_eq!(found.len(), spans, "{at:?}");
            // Every span whole, one after the other, and the net's own ends among the cuts.
            let parts: Vec<[f64; 2]> = found.iter().flat_map(|s| s.parts.clone()).collect();
            assert!(parts.iter().all(|q| q[0] < q[1]) && parts.windows(2).all(|q| q[0][1] == q[1][0]), "{at:?}: {parts:?}");
            for s in &found {
                assert!(s.parts[0][0] <= s.ends[0] && s.parts[s.parts.len() - 1][1] >= s.ends[1], "{at:?}: {parts:?}");
            }
            let own: Vec<&[f64; 2]> = parts.iter().filter(|q| at[0] <= q[0] && q[1] <= at[1]).collect();
            assert_eq!([own[0][0], own[own.len() - 1][1]], at, "{parts:?}");
        }
        assert!(spans_of([3.5, 4.0], &stations).is_none() && spans_of([-1.0, -0.5], &stations).is_none());
        assert!(spans_of([1.0, 1.0], &stations).is_none() && spans_of([0.0, 1.0], &[0.0]).is_none());
    }

    #[test]
    fn a_support_is_there_by_what_its_own_station_is_solved_to() {
        // A spine from the origin out to 10 m: 5e-9 mm past a support's edge is nothing at its far
        // end, where a section is solved to 1e-5 mm, and too much at its start.
        let spine = NurbsCurveRecord { points: vec![[0.0; 3], [0.0, 0.0, 1e4]], ..line([0.0; 2], None) };
        let spine = NurbsCurveRecord { knots: vec![0.0, 0.0, 0.5, 1.0, 1.0], points: vec![[0.0; 3], [0.0, 0.0, 5e3], [0.0, 0.0, 1e4]], ..spine };
        let net = two_lines(&[0.0, 0.0, 10.0, 10.0], 1, &[0.0, 10.0], [&[1.0; 2], &[1.0; 2]]);
        let mut free = SupportRecord::Nurbs { kind: SupportKindRecord::Free, form: net, revolution: None, plane: None };
        let foot =
            |over: [f64; 3]| NurbsCurveRecord { knots: spine.knots.clone(), points: over.map(|v| [0.5, v, 0.0]).to_vec(), ..line([0.0; 2], None) };
        let far = feet(&foot([1.0, 0.0, -5e-9]), &spine, [0.0, 1.0]).unwrap();
        // Of the far one no more than that, less what its place is out by.
        assert!(far[0].1 == 1e-9 && far[1].1 <= 5e-6 && far[1].1 >= 5e-6 * (1.0 - 1e-12), "{far:?}");
        assert_eq!(support(&mut free, &far, Short::Refused), Ok(false));
        let near = feet(&foot([-5e-9, 0.0, 1.0]), &spine, [0.0, 1.0]).unwrap();
        assert!(support(&mut free, &near, Short::Refused).unwrap_err().contains("the support is there for"));
    }

    #[test]
    fn a_plane_goes_on_and_a_free_support_does_not() {
        // 10 by 4 at a millimetre to the parameter, met from −0.0412 to 10.
        let net = NurbsSurfaceRecord {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            u_knots: vec![0.0, 0.0, 10.0, 10.0],
            v_knots: vec![0.0, 0.0, 4.0, 4.0],
            points: vec![[10.0, 0.0, 0.0], [10.0, 0.0, 4.0], [10.0, 10.0, 0.0], [10.0, 10.0, 4.0]],
            weights: None,
        };
        let of = |kind| SupportRecord::Nurbs { kind, form: net.clone(), revolution: None, plane: None };
        let on = &[([[-0.0412, 10.0], [2.0, 3.0]], 1e-9)];
        let mut plane = of(SupportKindRecord::Plane);
        assert_eq!(support(&mut plane, on, Short::Lengthened), Ok(true));
        let SupportRecord::Nurbs { form, .. } = &plane else { panic!("a support on a net") };
        assert_eq!((&form.u_knots, &form.v_knots), (&vec![-0.0412, -0.0412, 10.0, 10.0], &net.v_knots));
        for (got, want) in form.points.iter().zip([[10.0, -0.0412, 0.0], [10.0, -0.0412, 4.0], [10.0, 10.0, 0.0], [10.0, 10.0, 4.0]]) {
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1e-14), "{got:?} for {want:?}");
        }
        assert_eq!(support(&mut plane, on, Short::Refused), Ok(false), "it covers now");
        for (kind, short) in [(SupportKindRecord::Free, Short::Lengthened), (SupportKindRecord::Plane, Short::Refused)] {
            assert!(support(&mut of(kind), on, short).unwrap_err().contains("the support is there for"), "{kind:?}");
        }
        // Either side of what a section is solved to, 1e-9 mm.
        assert_eq!(support(&mut of(SupportKindRecord::Free), &[([[-0.9e-9, 10.0], [2.0, 3.0]], 1e-9)], Short::Refused), Ok(false));
        assert!(support(&mut of(SupportKindRecord::Free), &[([[-1.1e-9, 10.0], [2.0, 3.0]], 1e-9)], Short::Refused).is_err());
    }

    #[test]
    fn a_cone_goes_on_short_of_its_apex() {
        // Radius 1 at z = 0 and 3 at z = 2, so its apex is at z = −1: two of its lines, across.
        let at = |z: f64| [[1.0 + z, 0.0, z], [0.0, 1.0 + z, z]];
        let net = NurbsSurfaceRecord {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 2.0, 2.0],
            points: vec![at(0.0)[0], at(2.0)[0], at(0.0)[1], at(2.0)[1]],
            weights: None,
        };
        let turned = RevolutionRecord { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0], radius: 1.0, semi_angle_deg: 45.0 };
        let cone = SupportRecord::Nurbs { kind: SupportKindRecord::Cone, form: net, revolution: Some(turned), plane: None };
        assert_eq!(support(&mut cone.clone(), &[([[0.0, 1.0], [-0.9, 2.0]], 1e-9)], Short::Lengthened), Ok(true));
        assert!(support(&mut cone.clone(), &[([[0.0, 1.0], [-1.1, 2.0]], 1e-9)], Short::Lengthened).unwrap_err().contains("apex"));
    }
}
