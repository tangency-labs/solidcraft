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
//! kernel's proof of a net does not say it. That proof takes each support on the polynomial piece a
//! foot is on at the middle of a span and carries the piece on past its ends, and asks of the
//! feet at a span's two ends alone that no knot of the support is between them. A foot that leaves
//! the piece in between and comes back is one of the piece's, and not of the support.

use std::rc::Rc;

use solidcore_ops::blend_feet::{Feet, FeetOver, Stand, feet as kernel_feet};
use solidcore_record::brep::blend::{
    BlendDefinition, BlendDefinitionRecord, ExactRoundDefinition, NurbsCurveRecord, NurbsSurfaceRecord, ProceduralBlendRecord, RadiusRecord,
    RevolutionRecord, SupportKindRecord, SupportRecord,
};

use super::define::{SAME_END, Stated, run};
use super::prove::{longer, piece, piece_within, span_on, spans};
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
mod looks {
    use std::cell::Cell;
    thread_local!(static LOOKS: Cell<usize> = const { Cell::new(0) });
    pub(super) fn one() {
        LOOKS.with(|n| n.set(n.get() + 1));
    }
    pub(super) fn taken() -> usize {
        LOOKS.with(|n| n.replace(0))
    }
}

fn looked<T>(at: T) -> T {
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
    let mut one = None;
    lines.iter().all(|l| {
        let (Some(a), Some(b)) = (l.first(), l.last()) else { return false };
        let ratio = b[3] / a[3];
        let one = *one.get_or_insert(ratio);
        let mixed = (ratio - one).abs();
        let (gap, doubt) = apart(a, b);
        mixed <= ONE_RATIO * one && gap + doubt + mixed / one * size <= CLOSED * size.min(1.0)
    })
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

/// The most `c` moves for each unit of its parameter.
fn fastest(c: &NurbsCurveRecord) -> Option<f64> {
    let (p, own) = (c.degree as usize, homogeneous(&c.points, c.weights.as_deref()));
    let mut most = 0.0_f64;
    for (k, q) in spans(&c.knots, p, own.len()) {
        let c = piece(&c.knots, p, &own, k, q)?;
        let (lo, hi) = c.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), h| (lo.min(h[3]), hi.max(h[3])));
        let leg = c.windows(2).fold(0.0_f64, |m, w| m.max(length(sub(place(&w[1]), place(&w[0])))));
        most = most.max(p as f64 * (hi / lo) * (hi / lo) * leg / (q[1] - q[0]));
    }
    most.is_finite().then_some(most)
}

/// `c`, a closed curve, carried on once round before its start or after its end, where `at` runs
/// past them. The pieces are its own, moved by its period, their knots on `stations`
/// ([`onto_stations`]). What the rounding of the knots moves the curve by is no more than a
/// section is solved to, so what holds for the curve returned holds for `c` gone round. That is of
/// a curve in one: one whose pieces need not meet at some knot is refused.
fn carried_round(c: &NurbsCurveRecord, at: [f64; 2], stations: &[f64], what: &str) -> Stated<NurbsCurveRecord> {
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
    let by = (most + short.abs()) * fastest(c).ok_or_else(shape)?;
    if !(by <= SOLVED) {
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
/// coefficients. A coefficient at 0 or under does not say that the curve gets there, only that it
/// is not seen not to.
fn over_nothing(c: &NurbsCurveRecord, q: [f64; 2], positive: bool, what: &str) -> Stated<Vec<H>> {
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
    Ok(made.into_iter().map(|m| m.0).collect())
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
        if !on.iter().all(|h| length(sub(place(h), end)) <= room * solved_at(length(end))) {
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

/// How near a section is solved to anywhere over `q`, of the spine `leader` whose piece there
/// starts at its knot `k`: the spine is no nearer the origin than the box of its points there.
fn least_solved(leader: &NurbsCurveRecord, spine: &[H], k: usize, q: [f64; 2]) -> Option<f64> {
    let m: Vec<P3> = piece(&leader.knots, leader.degree as usize, spine, k, q)?.iter().map(place).collect();
    let least: P3 = std::array::from_fn(|i| {
        let (lo, hi) = m.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x[i]), hi.max(x[i])));
        lo.max(-hi).max(0.0)
    });
    Some(solved_at(length(least)))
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
                if !(x.is_finite() && c[3] > e[3]) {
                    return Err(bad());
                }
                *r = [r[0].min(x), r[1].max(x)];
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
            far = far.max(length(sub(place(&h), place(end))));
            *r = (r.0.min(h[3] / end[3]), r.1.max(h[3] / end[3]));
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
    let mut round = carried_round(c, at, stations, what)?;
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
        if !(closed && is_closed(law)) {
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
/// halvings one round is given.
const FOOT_HALVINGS: usize = 24;
const MORE_FOOT_HALVINGS: usize = 4096;

/// One direction of a support a foot goes along.
struct Along<'a> {
    knots: &'a [f64],
    degree: usize,
    /// Where the net starts and ends.
    ends: [f64; 2],
    /// Whether the last piece carried on past the net's end is the support still: that of a
    /// cylinder, a cone, a sphere or a torus that closes that way, whose every piece is on the one
    /// surface.
    round: bool,
}

impl Along<'_> {
    /// The piece that `[a, b]` leaves by the least, by the knot it starts at.
    fn piece(&self, [a, b]: [f64; 2]) -> Option<usize> {
        let (lo, hi) = (a.min(b), a.max(b));
        let points = self.knots.len().checked_sub(self.degree + 1)?;
        let out = |[from, to]: [f64; 2]| (from - lo).max(hi - to).max(0.0);
        spans(self.knots, self.degree, points).min_by(|x, y| out(x.1).total_cmp(&out(y.1))).map(|(k, _)| k)
    }

    /// How far `[lo, hi]` is past the piece at knot `k`, but where that is the support still.
    fn past(&self, k: usize, [lo, hi]: [f64; 2]) -> Option<f64> {
        let (from, to) = (*self.knots.get(k)?, *self.knots.get(k + 1)?);
        let before = if self.round && from == self.ends[0] { 0.0 } else { from - lo };
        let after = if self.round && to == self.ends[1] { 0.0 } else { hi - to };
        // (either may be no number, and then is no answer)
        (before.is_finite() && after.is_finite()).then(|| before.max(after).max(0.0))
    }
}

/// Where a foot is over a part of the spine `h` long, by its box there `on`, its boxes at the two
/// ends and its rate between them: from each end it has gone no farther than its rate takes it.
fn between(on: [f64; 2], [a, b]: [[f64; 2]; 2], rate: [f64; 2], h: f64) -> [f64; 2] {
    let (down, up) = (rate[0].min(0.0) * h, rate[1].max(0.0) * h);
    // Backwards from the end: a foot that only rises was no higher than where it ends.
    let lo = on[0].max(a[0] + down).max(b[0] - up);
    let hi = on[1].min(a[1] + up).min(b[1] - down);
    let off = 16.0 * f64::EPSILON * (lo.abs().max(hi.abs()) + up - down);
    [lo - off, hi + off]
}

/// What is asked of a round's solved feet over one part of its spine.
enum Seen {
    /// They stay on their supports.
    On,
    /// Not seen: over less of the spine they may be.
    Unseen,
    /// At one of its ends they are not seen on them, and no shorter part shows more.
    Off(String),
}

/// Whether the feet over `q`, between the sections `a` and `b` solved at its ends, stay on the
/// piece of each support that they are on, but for `near`, mm.
fn stay(feet: &Feet<'_>, along: &[[Along<'_>; 2]; 2], q: [f64; 2], [a, b]: [&Stand; 2], spine: usize, near: f64) -> Seen {
    let (from, to) = (a.feet(), b.feet());
    let mut pieces = [[0; 2]; 2];
    for (i, row) in pieces.iter_mut().enumerate() {
        for (j, k) in row.iter_mut().enumerate() {
            let Some(on) = along[i][j].piece([from[i][j], to[i][j]]) else { return Seen::Off("a support has no piece there".into()) };
            *k = on;
        }
    }
    let [Some(first), Some(last)] = [a, b].map(|end| feet.over(end, end, spine, pieces)) else { return Seen::Unseen };
    // How far past its piece the foot on support `i` may be, mm: over a box no wider than the
    // one its support's steepest was taken over.
    let past = |over: &FeetOver, on: [f64; 2], i: usize, j: usize| Some(along[i][j].past(pieces[i][j], on)? * over.speeds[i][j]);
    let at = |i: usize, j: usize| (["first", "second"][i], ["first", "second"][j]);
    for i in 0..2 {
        for j in 0..2 {
            for (end, s) in [(&first, q[0]), (&last, q[1])] {
                let off = past(end, end.on[i][j], i, j).filter(|off| off.is_finite());
                if !off.is_some_and(|off| off <= near) {
                    let own = end.on[i][j];
                    if along[i][j].piece(own) != Some(pieces[i][j]) {
                        // On another piece than the one taken for the whole of the part.
                        return Seen::Unseen;
                    }
                    let ((n, way), on) = (at(i, j), end.on[i][j]);
                    return Seen::Off(format!("at {s} of its spine its section, as solved, meets its {n} support at {on:?} of the {way} parameter"));
                }
            }
        }
    }
    let Some(whole) = feet.over(a, b, spine, pieces) else { return Seen::Unseen };
    let stays = |i: usize, j: usize| {
        let (on, ends) = (whole.on[i][j], [first.on[i][j], last.on[i][j]]);
        // One foot, and not two: the box over the part has those at its ends in it.
        let one = ends.iter().all(|e| e[0] <= on[1] && on[0] <= e[1]);
        let on = between(on, ends, whole.rates[i][j], q[1] - q[0]);
        one && past(&whole, on, i, j).is_some_and(|off| off <= near)
    };
    if (0..2).all(|i| (0..2).all(|j| stays(i, j))) { Seen::On } else { Seen::Unseen }
}

/// Sees that the feet the kernel solves for the round `d`, stated over the whole of `net`
/// ([`round`]), stay on its supports as they are stated, between the sections it solves too and
/// not at those alone, and those of each round it is made from. An error is a stop.
///
/// Each part of the spine the net runs over is cut at the feet's stations and at the knots of the
/// spine and the law. The kernel encloses the feet over a part with each support on one piece,
/// carried on. They are the round's own where they are on that piece, but for what a section is
/// solved to; where that is not seen the part is halved, and what is still not seen after
/// [`FOOT_HALVINGS`] is refused.
pub(super) fn solved(d: &BlendDefinitionRecord, net: &NurbsSurfaceRecord) -> crate::Result<Stated<()>> {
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

fn stay_on(kernel: &Feet<'_>, d: &BlendDefinitionRecord, net: &NurbsSurfaceRecord) -> Stated<()> {
    let bad = || "it could not be followed".to_owned();
    let of = run(&d.seeds[0].knots, d.seeds[0].degree, 0.0, 1.0)?;
    let at = along(net, d.map.swapped, d.map.a[0], d.map.b[0])?;
    // What the net runs past the stated feet by is a rounding ([`round`]).
    let at = [at[0].max(of[0]), at[1].min(of[1])];
    if !(at[0] < at[1]) {
        return Err(bad());
    }
    fn way(knots: &[f64], degree: usize, round: bool) -> Option<Along<'_>> {
        let ends = [*knots.get(degree)?, *knots.get(knots.len().checked_sub(degree + 1)?)?];
        Some(Along { knots, degree, ends, round })
    }
    let ways = |i: usize| -> Option<[Along<'_>; 2]> {
        let turned = match &d.supports[i] {
            SupportRecord::Nurbs { kind, form, .. } => {
                use SupportKindRecord::{Cone, Cylinder, Sphere, Torus};
                matches!(kind, Cylinder | Cone | Sphere | Torus).then_some(form)
            }
            SupportRecord::Blend(_) => None,
        };
        let [u, v] = kernel.support(i)?;
        let closes = |second: bool| turned.is_some_and(|form| close(&lines(form, second)));
        Some([way(u.0, u.1, closes(false))?, way(v.0, v.1, closes(true))?])
    };
    let ways = [ways(0).ok_or_else(bad)?, ways(1).ok_or_else(bad)?];
    let spine = homogeneous(&d.leader.points, d.leader.weights.as_deref());
    let (knots, p) = kernel.spine();
    if knots != d.leader.knots.as_slice() || p != d.leader.degree as usize {
        return Err(bad());
    }
    let stand = |k: usize, s: f64| {
        let m = piece(knots, p, &spine, k, [s, s])?;
        kernel.stand(s, solved_at(length(place(m.first()?))))
    };
    let law: &[f64] = if let RadiusRecord::Law(law) = &d.radius { &law.knots } else { &[] };
    let mut room = MORE_FOOT_HALVINGS;
    for q in cut_at(at, d.seeds.iter().flat_map(|s| &s.knots).chain(knots).chain(law)) {
        let unseen = |q: [f64; 2]| format!("over {q:?} of its spine");
        let k = span_on(knots, p, spine.len(), q).ok_or_else(|| unseen(q))?;
        let ends = stand(k, q[0]).zip(stand(k, q[1])).ok_or_else(|| unseen(q))?;
        let mut left = vec![(q, Rc::new(ends.0), Rc::new(ends.1), 0)];
        while let Some((q, a, b, depth)) = left.pop() {
            // The kernel takes the law on the piece the part's middle is on, so that has to be
            // inside the part.
            let middle = 0.5 * (q[0] + q[1]);
            if !(q[0] < middle && middle < q[1]) {
                return Err(unseen(q));
            }
            let near = least_solved(&d.leader, &spine, k, q).ok_or_else(|| unseen(q))?;
            match stay(kernel, &ways, q, [&a, &b], k, near) {
                Seen::On => {}
                Seen::Off(why) => return Err(why),
                Seen::Unseen => {
                    room = room.checked_sub(1).filter(|_| depth < FOOT_HALVINGS).ok_or_else(|| unseen(q))?;
                    let half = Rc::new(stand(k, middle).ok_or_else(|| unseen(q))?);
                    left.push(([middle, q[1]], half.clone(), b, depth + 1));
                    left.push(([q[0], middle], a, half, depth + 1));
                }
            }
        }
    }
    Ok(())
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
        let round = carried_round(&square, [-1.1, 0.5], &stations, "it").unwrap();
        assert_eq!(round.knots[2..=6], [-1.1, -0.7, -0.3, 0.1, 0.5]);
        assert_eq!(round.points, [&square.points[..4], &square.points[..]].concat());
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
        let round = carried_round(&c, [-(n as f64), n as f64], &stations, "it").unwrap();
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
        assert!(carried_round(&c, [-4.0, 4.0], &stations, "it").is_ok());
        // Its corner at 2 twice, a millimetre apart.
        c.knots.insert(3, 2.0);
        c.points.insert(3, [2.0, 1.0, 0.0]);
        assert!(carried_round(&c, [-4.0, 4.0], &stations, "it").unwrap_err().contains("its knots"));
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
        assert_eq!(over[1], [1.0, 2.0], "{over:?}");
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
        let round = carried_round(&c, [far - 4.0, far + 1.0], &stations, "it").unwrap();
        assert_eq!(round.knots[1..=9], [-4.0, -3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0].map(|i| far + i));
        assert_eq!(round.points, [&c.points[..4], &c.points[..]].concat());
        // One of the copy's own, with a station on each side of it and none on it, is not guessed.
        let either = [far - 3.0 - 2.0_f64.det_powi(-21), far - 3.0 + 2.0_f64.det_powi(-21)];
        assert!(carried_round(&c, [far - 4.0, far + 1.0], &either, "it").unwrap_err().contains("too close together"));
        // Nor is it moved by more than a section is solved to: here 2^-21 mm.
        assert!(carried_round(&c, [far - 4.0, far + 1.0], &either[..1], "it").unwrap_err().contains("would move it"));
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
        assert!((far[0].1, far[1].1) == (1e-9, 5e-6), "{far:?}");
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
