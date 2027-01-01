//! The lengths and pivots of a [`FourBar`] that take its marker nearest to target points, in
//! order: a search from many starts within given ranges, each by damped least squares, and what
//! the linkage found does between the points ([`fit`]).
//!
//! The search proves nothing about what it does not find. It says how many starts it got through,
//! and a linkage counts as a fit only when every point is within the tolerance and the motion
//! through all of them holds.

use std::f64::consts::{PI, TAU};

use crate::four_bar::{FourBar, MAX_TURNS, Motion, Trouble, distance};
use crate::steps::{now, rest};

/// A point the marker is to pass, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    /// In the plane of motion.
    pub point: [f64; 2],
    /// How high over the plane, as [`FourBar::marker_height`] is; any height will do without.
    pub height: Option<f64>,
    /// The input it is to be there at; free between the ones before and after it without.
    pub input: Option<f64>,
}

/// What to look for.
#[derive(Clone, Debug)]
pub struct Task<'a> {
    /// The input the motion starts from.
    pub start: f64,
    /// The input that targets after the last given one are looked for up to.
    pub end: f64,
    /// The points, in order.
    pub targets: &'a [Target],
    /// The largest error a fit may have at a target.
    pub tolerance: f64,
    /// The least transmission angle, radians.
    pub transmission: f64,
    /// The range of each dimension.
    pub ranges: &'a [[f64; 2]],
    /// The dimensions now: the first start.
    pub now: &'a [f64],
    /// How many starts.
    pub starts: usize,
    /// How many different linkages to answer.
    pub answers: usize,
}

impl Task<'_> {
    /// Whether the inputs given, in order and with the end where the last target is free, are near
    /// enough to each other for the motion between them to be checked.
    #[must_use]
    pub fn is_in_reach(&self) -> bool {
        let free = self.targets.last().is_some_and(|t| t.input.is_none());
        let given = self.targets.iter().filter_map(|t| t.input);
        let mut from = self.start;
        given
            .chain(free.then_some(self.end))
            .map(|q| (q - std::mem::replace(&mut from, q)).abs())
            .all(|leg| leg <= MAX_TURNS * TAU)
    }
}

/// Where the marker is for one target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The input.
    pub input: f64,
    /// The marker there.
    pub at: [f64; 2],
    /// Its distance from the target; also from how far the loop is open.
    pub error: f64,
    /// The same with the linkage assembled the other way.
    pub other_side: f64,
}

/// Whether a linkage does what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    /// Every target within the tolerance, and the motion through them holds.
    Fits,
    /// The motion holds, and a target is farther off than the tolerance.
    Misses,
    /// The targets are met, and the motion between them does not hold.
    Breaks,
    /// The targets are met only by jumping to the other way of assembling it.
    Jumps,
    /// Neither the targets nor the motion.
    Fails,
}

/// A linkage found.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// The dimensions, in the order of the ranges.
    pub values: Vec<f64>,
    /// The linkage they make.
    pub linkage: FourBar,
    /// The targets, in order.
    pub hits: Vec<Hit>,
    /// The largest error.
    pub worst: f64,
    /// The motion from the start through every target, one to each; none where one of them could
    /// not be checked.
    pub legs: Vec<Motion>,
    /// What it amounts to.
    pub verdict: Verdict,
}

/// What a search came to.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The best first.
    pub candidates: Vec<Candidate>,
    /// Starts gone through to the end, of [`Task::starts`].
    pub starts_done: usize,
    /// Whether the search ran to its end; stopped before it, there may be better.
    pub complete: bool,
    /// Linkages worked out.
    pub tried: usize,
    /// Dimensions within the ranges that make no linkage.
    pub no_linkage: usize,
}

/// The most dimensions a search may vary.
pub const MAX_DIMENSIONS: usize = 8;
/// The most targets.
pub const MAX_TARGETS: usize = 32;
/// Inputs a free target is looked for at, over its stretch.
const GRID: usize = 180;
/// Steps of least squares from one start.
const STEPS: usize = 40;

/// The error at a target, and how far the loop is from closing there.
fn miss(bar: &FourBar, input: f64, target: &Target) -> f64 {
    let p = bar.pose(input);
    let (flat, up) = (distance(p.marker, target.point), above(bar, target));
    let off = if up == 0.0 {
        flat
    } else {
        (flat * flat + up * up).sqrt()
    };
    off + p.open_by
}

/// How much higher over the plane the marker is than the target.
fn above(bar: &FourBar, target: &Target) -> f64 {
    target.height.map_or(0.0, |h| bar.marker_height - h)
}

/// The input for each target: the ones given, and between them the ones in order that bring the
/// marker nearest. `either` measures to the nearer of the two ways of assembling it.
fn inputs(bar: &FourBar, task: &Task, either: bool) -> Vec<f64> {
    let other = bar.other_side();
    let off = |q: f64, t: &Target| {
        if either {
            miss(bar, q, t).min(miss(&other, q, t))
        } else {
            miss(bar, q, t)
        }
    };
    let mut out: Vec<f64> = Vec::with_capacity(task.targets.len());
    let mut rest = task.targets;
    let mut from = task.start;
    while let Some(first) = rest.first() {
        if let Some(q) = first.input {
            out.push(q);
            from = q;
            rest = rest.get(1..).unwrap_or(&[]);
            continue;
        }
        let free = rest.iter().take_while(|t| t.input.is_none()).count();
        let (run, after) = rest.split_at(free);
        let to = after.first().and_then(|t| t.input).unwrap_or(task.end);
        let at = |k: usize| from + (to - from) * k as f64 / GRID as f64;
        // The least sum of squares over the grid with the inputs in order.
        let mut sums = vec![0.0f64; GRID + 1];
        let mut picked: Vec<Vec<usize>> = Vec::with_capacity(run.len());
        for t in run {
            let mut best = (f64::INFINITY, 0);
            let mut row = Vec::with_capacity(GRID + 1);
            for (k, sum) in sums.iter_mut().enumerate() {
                if *sum < best.0 {
                    best = (*sum, k);
                }
                row.push(best.1);
                let e = off(at(k), t);
                *sum = best.0 + e * e;
            }
            picked.push(row);
        }
        let mut k = sums
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(k, _)| k);
        let mut ks = Vec::with_capacity(run.len());
        for row in picked.iter().rev() {
            ks.push(k);
            k = row.get(k).copied().unwrap_or(0);
        }
        ks.reverse();
        // Then each to the nearest between its neighbours on the grid.
        let mut last = from;
        let way = if to < from { -1.0 } else { 1.0 };
        for (t, k) in run.iter().zip(ks) {
            let q = nearest(
                &|q| off(q, t),
                at(k.saturating_sub(1)),
                at((k + 1).min(GRID)),
            );
            last = if (q - last) * way < 0.0 { last } else { q };
            out.push(last);
        }
        from = last;
        rest = after;
    }
    out
}

/// Where `f` is least from `a` to `b`, with one dip between them.
fn nearest(f: &dyn Fn(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    const PART: f64 = 0.618_033_988_749_894_9;
    let (mut p, mut q) = (b - (b - a) * PART, a + (b - a) * PART);
    let (mut fp, mut fq) = (f(p), f(q));
    for _ in 0..48 {
        if fp <= fq {
            (b, q, fq) = (q, p, fp);
            p = b - (b - a) * PART;
            fp = f(p);
        } else {
            (a, p, fp) = (p, q, fq);
            q = a + (b - a) * PART;
            fq = f(q);
        }
    }
    [a, b].into_iter().fold(
        f64::midpoint(a, b),
        |best, x| if f(x) < f(best) { x } else { best },
    )
}

/// The inputs the motion passes, the start first.
fn legs(task: &Task, inputs: &[f64]) -> Vec<[f64; 2]> {
    let mut from = task.start;
    inputs
        .iter()
        .map(|q| std::mem::replace(&mut from, *q))
        .zip(inputs)
        .map(|(a, b)| [a, *b])
        .collect()
}

/// What the least squares bring to 0: each target's error in x and y, weighted, and how far the
/// loop is from closing there. With `whole`, how far the motion between them is from holding, too.
fn residuals(bar: &FourBar, task: &Task, weights: &[f64], whole: bool) -> Vec<f64> {
    let other = bar.other_side();
    let qs = inputs(bar, task, !whole);
    let mut out = Vec::with_capacity(task.targets.len() * 7);
    for ((t, q), w) in task.targets.iter().zip(&qs).zip(weights) {
        let side = if !whole && miss(&other, *q, t) < miss(bar, *q, t) {
            &other
        } else {
            bar
        };
        let p = side.pose(*q);
        out.extend([
            (p.marker[0] - t.point[0]) * w,
            (p.marker[1] - t.point[1]) * w,
            p.open_by * w,
            above(bar, t) * w,
        ]);
    }
    if whole {
        for [a, b] in legs(task, &qs) {
            out.extend(shortfall(bar, a, b, task.transmission));
        }
    }
    out
}

/// How far, in lengths, the motion from `a` to `b` is from holding: how far the loop opens, how
/// far the transmission angle is below the one asked for (a little more than a dead point) and how
/// far a joint is past its range.
fn shortfall(bar: &FourBar, a: f64, b: f64, transmission: f64) -> [f64; 3] {
    let floor = transmission.max(4.0 * crate::four_bar::DEAD);
    let Some(m) = bar.check(a, b, floor) else {
        return [bar.coupler; 3];
    };
    let mut out = [0.0f64; 3];
    for s in &m.stretches {
        // The worst within a stretch is at its middle or at an end, near enough to steer by.
        for q in [s.from, f64::midpoint(s.from, s.to), s.to] {
            let [open, angle, limit] = &mut out;
            match s.trouble {
                Trouble::Open => *open = open.max(bar.pose(q).open_by),
                Trouble::Transmission => {
                    *angle = angle.max((floor - bar.pose(q).transmission) * bar.rocker);
                }
                Trouble::DeadPoint => {}
                Trouble::Limit(_) => {
                    for (v, j) in bar.values(q).iter().zip(&bar.joints) {
                        *limit = limit.max((j.min - v).max(v - j.max) * bar.crank);
                    }
                }
            }
        }
    }
    out
}

fn sum_of_squares(r: &[f64]) -> f64 {
    r.iter().map(|x| x * x).sum()
}

/// `x` of `m x = b` for a small full matrix (rows), by elimination with the largest pivot.
fn solve(mut m: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for i in 0..n {
        let p = (i..n).max_by(|p, q| {
            let of = |k: &usize| m.get(*k).and_then(|r| r.get(i)).map_or(0.0, |x| x.abs());
            of(p).total_cmp(&of(q))
        })?;
        m.swap(i, p);
        b.swap(i, p);
        let (row, right) = (m.get(i)?.clone(), *b.get(i)?);
        let pivot = *row.get(i)?;
        if pivot.abs() < 1e-300 {
            return None;
        }
        for (k, (r, y)) in m.iter_mut().zip(&mut b).enumerate() {
            if k != i {
                let f = r.get(i)? / pivot;
                r.iter_mut().zip(&row).for_each(|(x, a)| *x -= f * a);
                *y -= f * right;
            }
        }
    }
    b.iter()
        .enumerate()
        .map(|(i, y)| Some(y / m.get(i)?.get(i)?))
        .collect()
}

/// A search under way: the shape a set of dimensions makes, counted.
struct Search<'a, 'b> {
    task: &'a Task<'a>,
    shape: &'b mut dyn FnMut(&[f64]) -> Option<FourBar>,
    go_on: &'b mut dyn FnMut(usize) -> bool,
    tried: usize,
    no_linkage: usize,
    stopped: bool,
}

impl Search<'_, '_> {
    fn values(&self, x: &[f64]) -> Vec<f64> {
        self.task
            .ranges
            .iter()
            .zip(x)
            .map(|([lo, hi], x)| (lo + (hi - lo) * x).clamp(*lo, *hi))
            .collect()
    }

    async fn bar(&mut self, x: &[f64]) -> Option<FourBar> {
        rest().await;
        self.tried += 1;
        self.stopped |= !(self.go_on)(self.tried);
        if self.stopped {
            return None;
        }
        let values = self.values(x);
        let bar = (self.shape)(&values).filter(FourBar::is_sound);
        self.no_linkage += usize::from(bar.is_none());
        bar
    }

    async fn off(
        &mut self,
        x: &[f64],
        weights: &[f64],
        whole: bool,
    ) -> Option<(FourBar, Vec<f64>)> {
        let bar = self.bar(x).await?;
        let r = residuals(&bar, self.task, weights, whole);
        r.iter().all(|v| v.is_finite()).then_some((bar, r))
    }

    /// Damped least squares from `x`, each dimension from 0 to 1 over its range: where it ends,
    /// or has got to when the search is stopped.
    async fn descend(
        &mut self,
        mut x: Vec<f64>,
        weights: &[f64],
        whole: bool,
    ) -> Option<(Vec<f64>, FourBar)> {
        let (mut bar, mut r) = self.off(&x, weights, whole).await?;
        let mut cost = sum_of_squares(&r);
        let mut damping = 1e-3;
        for _ in 0..STEPS {
            if cost < 1e-24 {
                break;
            }
            let mut columns: Vec<Vec<f64>> = Vec::with_capacity(x.len());
            for i in 0..x.len() {
                let mut to = x.clone();
                let now = to.get(i).copied()?;
                let h = if now > 0.5 { -1e-6 } else { 1e-6 };
                *to.get_mut(i)? = now + h;
                let moved = self.off(&to, weights, whole).await;
                if self.stopped {
                    return Some((x, bar));
                }
                columns.push(moved.map_or_else(
                    || vec![0.0; r.len()],
                    |(_, m)| m.iter().zip(&r).map(|(a, b)| (a - b) / h).collect(),
                ));
            }
            let down: Vec<f64> = columns
                .iter()
                .map(|c| -c.iter().zip(&r).map(|(a, b)| a * b).sum::<f64>())
                .collect();
            // A dimension at the end of its range, pushed on past it, stays there.
            let free: Vec<bool> = x
                .iter()
                .zip(&down)
                .map(|(x, d)| !(*x <= 0.0 && *d <= 0.0 || *x >= 1.0 && *d >= 0.0))
                .collect();
            let mut better = false;
            for _ in 0..12 {
                let m = columns
                    .iter()
                    .zip(&free)
                    .enumerate()
                    .map(|(i, (a, fa))| {
                        let entry = |(k, (b, fb)): (usize, (&Vec<f64>, &bool))| {
                            let v = if *fa && *fb {
                                a.iter().zip(b).map(|(p, q)| p * q).sum::<f64>()
                            } else {
                                0.0
                            };
                            if i == k {
                                v * (1.0 + damping) + 1e-12 + if *fa { 0.0 } else { 1.0 }
                            } else {
                                v
                            }
                        };
                        columns.iter().zip(&free).enumerate().map(entry).collect()
                    })
                    .collect();
                let right = down
                    .iter()
                    .zip(&free)
                    .map(|(d, f)| if *f { *d } else { 0.0 })
                    .collect();
                let Some(step) = solve(m, right) else { break };
                let to: Vec<f64> = x
                    .iter()
                    .zip(&step)
                    .map(|(x, s)| (x + s).clamp(0.0, 1.0))
                    .collect();
                let there = self.off(&to, weights, whole).await;
                if self.stopped {
                    return Some((x, bar));
                }
                if let Some((made, there)) = there.filter(|(_, t)| sum_of_squares(t) < cost) {
                    let now = sum_of_squares(&there);
                    better = cost - now > cost * 1e-9;
                    (x, bar, r, cost) = (to, made, there, now);
                    damping = (damping * 0.2).max(1e-12);
                    break;
                }
                damping *= 6.0;
            }
            if !better {
                break;
            }
        }
        Some((x, bar))
    }

    /// The largest error at a target brought down, from the least squares: what is farthest off
    /// counts for more each time round.
    async fn level(&mut self, x: Vec<f64>, whole: bool) -> Option<(Vec<f64>, FourBar)> {
        let mut weights = vec![1.0; self.task.targets.len()];
        let (mut at, mut bar) = (x.clone(), self.bar(&x).await?);
        let mut best = (f64::INFINITY, x, bar.clone());
        for _ in 0..12 {
            let errors: Vec<f64> = hits(&bar, self.task, !whole)
                .iter()
                .map(|h| {
                    if whole {
                        h.error
                    } else {
                        h.error.min(h.other_side)
                    }
                })
                .collect();
            let worst = errors.iter().copied().fold(0.0, f64::max);
            if worst < best.0 {
                best = (worst, at.clone(), bar.clone());
            }
            if worst <= self.task.tolerance * 1e-3 {
                break;
            }
            let total: f64 = weights.iter().zip(&errors).map(|(w, e)| w * w * e).sum();
            if total <= 0.0 {
                break;
            }
            let n = weights.len() as f64;
            weights
                .iter_mut()
                .zip(&errors)
                .for_each(|(w, e)| *w = (*w * *w * e * n / total).max(1e-6).sqrt());
            let Some(to) = self.descend(at.clone(), &weights, whole).await else {
                break;
            };
            (at, bar) = to;
        }
        Some((best.1, best.2))
    }
}

fn hits(bar: &FourBar, task: &Task, either: bool) -> Vec<Hit> {
    let other = bar.other_side();
    let hit = |(t, q): (&Target, f64)| Hit {
        input: q,
        at: bar.pose(q).marker,
        error: miss(bar, q, t),
        other_side: miss(&other, q, t),
    };
    task.targets
        .iter()
        .zip(inputs(bar, task, either))
        .map(hit)
        .collect()
}

/// What `bar` does with the targets of `task`.
#[must_use]
pub fn judged(values: Vec<f64>, bar: FourBar, task: &Task) -> Candidate {
    let most = |h: &[Hit], of: &dyn Fn(&Hit) -> f64| h.iter().map(of).fold(0.0, f64::max);
    let mut found = hits(&bar, task, false);
    let mut jumps = false;
    if most(&found, &|h| h.error) > task.tolerance {
        let either = hits(&bar, task, true);
        if most(&either, &|h| h.error.min(h.other_side)) <= task.tolerance {
            (found, jumps) = (either, true);
        }
    }
    let worst = most(&found, &|h| h.error);
    let inputs: Vec<f64> = found.iter().map(|h| h.input).collect();
    let motion: Vec<Option<Motion>> = legs(task, &inputs)
        .into_iter()
        .map(|[a, b]| bar.check(a, b, task.transmission))
        .collect();
    let holds = motion.iter().all(|m| m.as_ref().is_some_and(Motion::holds));
    let verdict = match (worst <= task.tolerance, holds) {
        _ if jumps => Verdict::Jumps,
        (true, true) => Verdict::Fits,
        (false, true) => Verdict::Misses,
        (true, false) => Verdict::Breaks,
        (false, false) => Verdict::Fails,
    };
    Candidate {
        values,
        linkage: bar,
        hits: found,
        worst,
        legs: motion
            .into_iter()
            .collect::<Option<_>>()
            .unwrap_or_default(),
        verdict,
    }
}

/// The start `k` of a search, spread evenly over the ranges: the additive sequence of the root of
/// `x^(n + 1) = x + 1`.
fn spread(k: usize, n: usize) -> Vec<f64> {
    let mut root = 1.5f64;
    for _ in 0..40 {
        root = crate::det::powf(1.0 + root, 1.0 / (n as f64 + 1.0));
    }
    (1..=n)
        .map(|i| (0.5 + k as f64 / crate::det::powi(root, i32::try_from(i).unwrap_or(1))).fract())
        .collect()
}

/// Look for the dimensions within the ranges of `task` that take the marker through its targets.
/// `shape` gives the linkage that dimensions make, and `go_on`, asked before each one with how many
/// were worked out, stops the search by answering false. `None` for a task that has no ranges, no
/// targets or too many of either, a number that is none, or inputs further apart than a motion is
/// checked over ([`MAX_TURNS`]).
pub fn fit(
    task: &Task,
    shape: &mut dyn FnMut(&[f64]) -> Option<FourBar>,
    go_on: &mut dyn FnMut(usize) -> bool,
) -> Option<Found> {
    now(fit_in_steps(task, shape, go_on))
}

/// [`fit`] with a [`rest`] before each linkage.
pub async fn fit_in_steps(
    task: &Task<'_>,
    shape: &mut dyn FnMut(&[f64]) -> Option<FourBar>,
    go_on: &mut dyn FnMut(usize) -> bool,
) -> Option<Found> {
    let n = task.ranges.len();
    let numbers = [task.start, task.end, task.tolerance, task.transmission].into_iter();
    let given = task
        .targets
        .iter()
        .flat_map(|t| t.point.into_iter().chain(t.height).chain(t.input));
    let sound = numbers
        .chain(given)
        .chain(task.ranges.iter().flatten().copied())
        .chain(task.now.iter().copied())
        .all(f64::is_finite);
    if !sound
        || !(1..=MAX_DIMENSIONS).contains(&n)
        || task.now.len() != n
        || !(1..=MAX_TARGETS).contains(&task.targets.len())
        || task.ranges.iter().any(|[lo, hi]| lo > hi)
        || task.transmission > PI
        || !task.is_in_reach()
    {
        return None;
    }
    let mut search = Search {
        task,
        shape,
        go_on,
        tried: 0,
        no_linkage: 0,
        stopped: false,
    };
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut starts_done = 0;
    let ones = vec![1.0; task.targets.len()];
    // Linkages that hold all the way first. Where none is a fit, those that only meet the targets
    // are worth showing, with what is wrong between them.
    for whole in [true, false] {
        if !whole && candidates.iter().any(|c| c.verdict == Verdict::Fits) {
            break;
        }
        for k in 0..task.starts {
            let x = match k {
                0 => task
                    .now
                    .iter()
                    .zip(task.ranges)
                    .map(|(v, [lo, hi])| {
                        if hi > lo {
                            ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
                        } else {
                            0.0
                        }
                    })
                    .collect(),
                _ => spread(k, n),
            };
            if let Some((x, bar)) = search.descend(x, &ones, whole).await {
                keep(&mut candidates, judged(search.values(&x), bar, task), task);
            }
            if search.stopped {
                break;
            }
            starts_done += usize::from(whole);
        }
    }
    // The best ones that miss, evened out: least squares may leave one target farther off than need be.
    candidates.sort_by(rank);
    candidates.truncate(task.answers.max(1) * 2);
    for c in candidates
        .clone()
        .iter()
        .filter(|c| c.verdict != Verdict::Fits)
    {
        let x = c
            .values
            .iter()
            .zip(task.ranges)
            .map(|(v, [lo, hi])| if hi > lo { (v - lo) / (hi - lo) } else { 0.0 })
            .collect();
        let whole = matches!(c.verdict, Verdict::Misses | Verdict::Fails);
        if let Some((x, bar)) = search.level(x, whole).await {
            keep(&mut candidates, judged(search.values(&x), bar, task), task);
        }
    }
    candidates.sort_by(rank);
    candidates.truncate(task.answers.max(1));
    Some(Found {
        candidates,
        starts_done,
        complete: !search.stopped,
        tried: search.tried,
        no_linkage: search.no_linkage,
    })
}

fn rank(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    a.verdict.cmp(&b.verdict).then(a.worst.total_cmp(&b.worst))
}

/// Add a candidate, or put it in the place of one with the same dimensions that is not as good.
fn keep(candidates: &mut Vec<Candidate>, new: Candidate, task: &Task) {
    let same = |c: &&mut Candidate| {
        let near =
            |((a, b), [lo, hi]): ((&f64, &f64), &[f64; 2])| (a - b).abs() <= (hi - lo) * 1e-3;
        c.values.iter().zip(&new.values).zip(task.ranges).all(near)
    };
    match candidates.iter_mut().find(same) {
        Some(old) if rank(&new, old).is_lt() => *old = new,
        Some(_) => {}
        None => candidates.push(new),
    }
}

#[cfg(test)]
#[path = "four_bar_fit_tests.rs"]
mod tests;
