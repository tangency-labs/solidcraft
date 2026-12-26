//! The region a polygon sweeps in its own plane under [`Moves`] that keep it there (turns about
//! axes square to the plane, slides along it), as the loops bounding it.
//!
//! Every point of the region's boundary lies on the polygon where it starts or ends, on a
//! corner's path, or on an edge's envelope: over a stretch where an edge `a + s (b − a)`'s
//! sweep `(s, t) ↦ M(t)(a + s (b − a))` folds, its Jacobian `e × v` (`e` the edge, `v` the
//! velocity, linear in `s`) vanishes at one `s*(t)` on the edge, the point where the motion runs
//! along it, whose path is the envelope of the edge's line. Those curves are put together into
//! the region's loops by [`super::arrange`].
//!
//! The corners' paths and the envelopes are transcendental (trochoids), so they are fitted:
//! cubic Hermite pieces through exact points with their tangents (by central differences,
//! one-sided at a curve's ends), each piece halved until the exact point at its middle and
//! quarters lies within the tolerance of it at the same time. The largest distance measured is
//! returned.
//!
//! None of that is trusted: the finished loops are checked against the motion itself by
//! [`super::certify`], with bounds and no samples, whatever curve or crossing was missed.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use core::cell::Cell;

use super::moves::{Bounds, Moves, Rigid};
use super::{cross, dot, norm, sub, Refusal, V};
use crate::nurbs::math::MODEL_TOL;

/// Below this fraction of its largest, an edge's Jacobians' difference is taken as vanishing.
const VANISHING: f64 = 1e-9;
/// The step either side of a time where an edge's Jacobians vanish together.
const LIMIT_STEP: f64 = 1e-6;
/// How long before a break of the motion a stretch that ends at it is looked at.
const BEFORE_BREAK: f64 = 1e-14;
/// How far an edge may move, in the tolerance, while its envelope runs from one end of it to the
/// other, for that to be at once.
const AT_ONCE: f64 = 0.25;
/// Samples of an edge's `e × v` at its ends over one interval, before each sign change is
/// bisected.
const SIGN_SAMPLES: usize = 64;
/// The joining tolerances the curves are put together at, in fits' tolerances, each tried until
/// the region it gives is shown to be the swept one: a crossing nearer a curve's end than this is
/// taken at the end, so a finer one moves the boundary less, and a coarser one takes curves
/// that run together as one.
const JOINING: [f64; 4] = [10.0, 5.0, 20.0, 40.0];
/// The tolerances the curves are fitted to in turn, in the caller's: a hole not far larger than
/// the first joins only on finer curves, and is only told from the distance allowed when that is
/// finer too.
const FITS: [f64; 2] = [1.0, 1.0 / 16.0];
/// The length under which a piece of a loop is taken into the next, in fits' tolerances.
const SHORT: f64 = 100.0;
/// How far the loops may be from the boundary of what the polygon sweeps, in fits' tolerances.
const NEAR: f64 = 20.0;
/// How far from the loops [`closed_slits`] lets the region swept's boundary lie inside them
/// without saying so, in the tolerance's: the finest joining, so loops put together at it are
/// not reported for their joins.
const REPORTED: f64 = 0.5 * NEAR;
/// The work ([`Flat::spend`]) between two asks whether to stop, some hundredths of a second, and
/// the most done before the region is refused.
const POLL: u32 = 20;
const MOST_WORK: u64 = 1 << 33;
/// The work of fitting a curve over one interval.
const FIT_WORK: usize = 1024;
/// Bisections of a sign change, and the deepest a fitted piece is halved.
const BISECTIONS: usize = 60;
const DEEPEST: usize = 40;

pub(super) type P2 = [f64; 2];

/// A segment of a piece's loop in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    /// From the first point to the second.
    Line(P2, P2),
    /// A cubic Bézier through its four control points.
    Cubic([P2; 4]),
}

/// The plane the polygon lies in: its origin and two unit axes square to each other.
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    /// The origin.
    pub origin: V,
    /// The unit x axis.
    pub x: V,
    /// The unit y axis.
    pub y: V,
}

/// How far from 1 an axis's length, and from 0 the axes' dot product, a plane's axes may be.
const SQUARE: f64 = 1e-9;

impl Plane {
    /// Whether the plane is as documented: a finite origin and finite unit axes square to each
    /// other (each within [`SQUARE`]).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        super::finite(self.origin)
            && super::finite(self.x)
            && super::finite(self.y)
            && (norm(self.x) - 1.0).abs() <= SQUARE
            && (norm(self.y) - 1.0).abs() <= SQUARE
            && dot(self.x, self.y).abs() <= SQUARE
    }
    /// The point of space at `q` in the plane.
    #[must_use]
    pub fn lift(&self, q: P2) -> V {
        let mut p = self.origin;
        for k in 0..3 {
            if let (Some(pk), Some(xk), Some(yk)) = (p.get_mut(k), self.x.get(k), self.y.get(k)) {
                *pk += q[0] * xk + q[1] * yk;
            }
        }
        p
    }
    fn flat(&self, p: V) -> P2 {
        let d = sub(p, self.origin);
        [dot(d, self.x), dot(d, self.y)]
    }
    fn flat_vector(&self, v: V) -> P2 {
        [dot(v, self.x), dot(v, self.y)]
    }
}

/// The index after `i` round a loop of `n`.
pub(super) fn after(i: usize, n: usize) -> usize {
    if i + 1 < n {
        i + 1
    } else {
        0
    }
}

fn cross2(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn lerp2(a: P2, b: P2, s: f64) -> P2 {
    [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]
}

fn dist2(a: P2, b: P2) -> f64 {
    norm([a[0] - b[0], a[1] - b[1], 0.0])
}

/// The motion as seen in the plane.
pub(super) struct Flat<'a> {
    moves: &'a dyn Rigid,
    plane: Plane,
    /// Asked now and then whether to stop.
    stop: &'a dyn Fn() -> bool,
    /// The work done, in edges a point's depth in the polygon is taken to.
    spent: Cell<u64>,
    halt: Cell<Option<Refusal>>,
}

impl Flat<'_> {
    #[cfg(test)]
    pub(super) fn new(moves: &dyn Rigid, plane: Plane) -> Flat<'_> {
        Flat::until(moves, plane, &|| false)
    }
    fn until<'a>(moves: &'a dyn Rigid, plane: Plane, stop: &'a dyn Fn() -> bool) -> Flat<'a> {
        Flat {
            moves,
            plane,
            stop,
            spent: Cell::new(0),
            halt: Cell::new(None),
        }
    }
    /// Counts `work` done, and asks whether to stop each time 2^[`POLL`] more is. `false` once it
    /// is to stop or more than [`MOST_WORK`] is done: nothing found from then on counts.
    pub(super) fn spend(&self, work: usize) -> bool {
        let before = self.spent.get();
        let now = before.saturating_add(work as u64);
        self.spent.set(now);
        if self.halt.get().is_none() && before >> POLL != now >> POLL {
            if (self.stop)() {
                self.halt.set(Some(Refusal::Cancelled));
            } else if now > MOST_WORK {
                self.halt.set(Some(Refusal::TooMuchWork));
            }
        }
        !self.halted()
    }
    pub(super) fn halted(&self) -> bool {
        self.halt.get().is_some()
    }
    /// The largest number the motion and the plane are given by.
    pub(super) fn largest(&self) -> f64 {
        self.moves.largest() + norm(self.plane.origin)
    }
    /// The instants its velocity may jump at.
    pub(super) fn breaks(&self) -> &[f64] {
        self.moves.breaks()
    }
    /// `q` moved by the motion's fraction `t`.
    pub(super) fn at(&self, q: P2, t: f64) -> P2 {
        self.plane.flat(self.moves.at(self.plane.lift(q), t))
    }
    /// The same, and its velocity there.
    pub(super) fn at_with_velocity(&self, q: P2, t: f64) -> (P2, P2) {
        let (p, v) = self.moves.at_with_velocity(self.plane.lift(q), t);
        (self.plane.flat(p), self.plane.flat_vector(v))
    }
    /// Bounds over the motion's stretch `[t0, t1]` on every point within `radius` of `q`.
    pub(super) fn bounds(&self, q: P2, radius: f64, t0: f64, t1: f64) -> Bounds {
        self.moves.bounds(self.plane.lift(q), radius, t0, t1)
    }
    /// `e × v` at the edge's ends at `t`.
    fn jacobians(&self, a: P2, b: P2, t: f64) -> [f64; 2] {
        let (pa, va) = self.at_with_velocity(a, t);
        let (pb, vb) = self.at_with_velocity(b, t);
        let e = [pb[0] - pa[0], pb[1] - pa[1]];
        [cross2(e, va), cross2(e, vb)]
    }
    /// The envelope's fraction along the edge at `t`, `None` off it.
    fn envelope(&self, a: P2, b: P2, t: f64) -> Option<f64> {
        let [ja, jb] = self.jacobians(a, b, t);
        if (ja > 0.0) == (jb > 0.0) || ja == jb {
            return None;
        }
        Some(ja / (ja - jb))
    }
}

/// The curve `f` over `[t0, t1]` as cubic Hermite pieces through its exact points, their
/// tangents by central differences, each halved until it lies within `tolerance` of `f` at its
/// middle and quarters (at the same parameter). The pieces and the largest distance measured.
///
/// The differences' step is a fixed fraction of the whole interval, not of each piece: a
/// tangent's rounding (an envelope's point is a ratio of two Jacobians, good to some 1e-13)
/// over a step that shrank with the piece would stay as large in the piece's length, so
/// halving would never bring it within `tolerance`.
fn fitted(f: &impl Fn(f64) -> P2, t0: f64, t1: f64, tolerance: f64) -> Option<(Vec<Seg>, f64)> {
    // central differences inside the curve's interval; one-sided (second order) at its ends,
    // where the curve may not run on
    let h = 1e-6 * (t1 - t0);
    let derivative = |t: f64| -> P2 {
        let d = |p: P2, q: P2, r: P2, k: f64| {
            [
                (p[0] - q[0] * 4.0 + r[0] * 3.0) * k,
                (p[1] - q[1] * 4.0 + r[1] * 3.0) * k,
            ]
        };
        if t - h < t0 {
            // forward: (−3 f(t) + 4 f(t + h) − f(t + 2h)) / 2h
            let (a, b, c) = (f(t + 2.0 * h), f(t + h), f(t));
            return d(a, b, c, -1.0 / (2.0 * h));
        }
        if t + h > t1 {
            // backward: (3 f(t) − 4 f(t − h) + f(t − 2h)) / 2h
            let (a, b, c) = (f(t - 2.0 * h), f(t - h), f(t));
            return d(a, b, c, 1.0 / (2.0 * h));
        }
        let (p, q) = (f(t + h), f(t - h));
        [(p[0] - q[0]) / (2.0 * h), (p[1] - q[1]) / (2.0 * h)]
    };
    let mut out = Vec::new();
    let mut worst = 0.0f64;
    // spans to do, last first
    let mut todo: Vec<(f64, f64, usize)> = (0..4_i32)
        .rev()
        .map(|k| {
            let (a, b) = (f64::from(k) / 4.0, f64::from(k + 1) / 4.0);
            (t0 + (t1 - t0) * a, t0 + (t1 - t0) * b, 0)
        })
        .collect();
    while let Some((a, b, depth)) = todo.pop() {
        let span = b - a;
        let (p0, p3) = (f(a), f(b));
        let (d0, d3) = (derivative(a), derivative(b));
        let bez = [
            p0,
            [p0[0] + d0[0] * span / 3.0, p0[1] + d0[1] * span / 3.0],
            [p3[0] - d3[0] * span / 3.0, p3[1] - d3[1] * span / 3.0],
            p3,
        ];
        let mut far = 0.0f64;
        for u in [0.25, 0.5, 0.75] {
            far = far.max(dist2(bezier(&bez, u), f(a + span * u)));
        }
        if far > tolerance && depth < DEEPEST {
            let m = 0.5 * (a + b);
            todo.push((m, b, depth + 1));
            todo.push((a, m, depth + 1));
            continue;
        }
        if far > tolerance {
            return None;
        }
        worst = worst.max(far);
        out.push(Seg::Cubic(bez));
    }
    Some((out, worst))
}

fn bezier(b: &[P2; 4], u: f64) -> P2 {
    let v = 1.0 - u;
    let w = [v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u];
    let mut p = [0.0; 2];
    for (wk, bk) in w.iter().zip(b) {
        p[0] += wk * bk[0];
        p[1] += wk * bk[1];
    }
    p
}

/// The times where `g` changes sign over `grid`, each interval sampled [`SIGN_SAMPLES`] times,
/// bisected, in order. A sample where `g` is zero (an edge's end where the motion stops turning,
/// a frame at a curve's inflection) is passed over: the change is taken between the samples
/// either side of it that are not zero, even across a grid point. A sample below a
/// [`VANISHING`] fraction of `g`'s largest over the grid is taken as zero, so a `g` that is
/// zero throughout (an edge's end that stays on its envelope) gives rounding, not changes.
fn sign_changes(g: &impl Fn(f64) -> f64, grid: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    let small = VANISHING * grid.iter().fold(0.0f64, |m, &t| m.max(g(t).abs()));
    // the last sample that was not zero
    let mut last: Option<(f64, f64)> = None;
    for w in grid.windows(2) {
        let (Some(&t0), Some(&t1)) = (w.first(), w.get(1)) else {
            continue;
        };
        let first = usize::from(last.is_some());
        for k in first..=SIGN_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = t0 + (t1 - t0) * k as f64 / SIGN_SAMPLES as f64;
            let now = g(t);
            if now.abs() <= small || !now.is_finite() {
                continue;
            }
            if let Some((tp, prev)) = last {
                if (prev > 0.0) != (now > 0.0) {
                    let (mut lo, mut hi) = (tp, t);
                    for _ in 0..BISECTIONS {
                        let m = 0.5 * (lo + hi);
                        if (g(m) > 0.0) == (prev > 0.0) {
                            lo = m;
                        } else {
                            hi = m;
                        }
                    }
                    out.push(0.5 * (lo + hi));
                }
            }
            last = Some((t, now));
        }
    }
    out
}

/// The loops bounding the region `polygon` sweeps in its plane under `moves` (outer loops
/// counter-clockwise, holes clockwise), built directly from the curves its boundary can run
/// along ([`super::arrange`]): the polygon where it starts and where it ends, each corner's
/// path and each edge's envelope over the stretches it lies on the edge, fitted to
/// `tolerance`, and the largest distance measured between a fitted curve and the exact path.
///
/// The loops are shown to bound what the polygon sweeps ([`super::certify`]), or it is refused:
/// the two are the same but within [`NEAR`] tolerances of the loops, and but for holes no larger
/// across than the model's tolerance ([`MODEL_TOL`]), which are filled in. Any larger hole is built or the
/// region refused.
///
/// # Errors
/// - [`Refusal::Section`] for a plane that is not finite with unit axes square to each other, a
///   corner that is not finite, or a tolerance that is not finite and positive;
///   [`Refusal::SurfaceKind`] for fewer than three corners;
/// - [`Refusal::Motion`] for moves that are not finite, [`Refusal::OutOfPlane`] for ones that do
///   not keep the plane on itself, [`Refusal::Fit`] for a curve that does not fit;
/// - [`Refusal::FarFromOrigin`] for numbers too large to hold the tolerance;
/// - [`Refusal::Region`] where the loops are not shown to bound the region swept, and
///   [`Refusal::TooMuchWork`] where that takes more than is done for one region.
pub fn region_loops(
    moves: &Moves,
    plane: Plane,
    polygon: &[P2],
    tolerance: f64,
) -> Result<(Vec<Vec<Seg>>, f64), Refusal> {
    region_loops_of(&moves.rigid()?, plane, polygon, tolerance, &|| false)
}

/// [`region_loops`] under any rigid motion that keeps the plane on itself ([`Rigid`]): checked
/// [`Moves`] ([`Moves::rigid`]) or a [`super::moves::Framed`] curve; given up when `stop`, asked
/// every few hundredths of a second, says so.
///
/// # Errors
/// As [`region_loops`]; [`Refusal::TurnsTooMuch`] for a motion that turns further than the
/// intervals it is cut into can follow, [`Refusal::Cancelled`] once `stop` says to.
pub fn region_loops_of(
    moves: &dyn Rigid,
    plane: Plane,
    polygon: &[P2],
    tolerance: f64,
    stop: &dyn Fn() -> bool,
) -> Result<(Vec<Vec<Seg>>, f64), Refusal> {
    checked_section(plane, polygon, tolerance)?;
    let n = cross(plane.x, plane.y);
    if !moves.keeps_plane(n) {
        return Err(Refusal::OutOfPlane);
    }
    let flat = Flat::until(moves, plane, stop);
    // refused past the most intervals: one would turn further than its edges' sweeps stay
    // one-to-one
    let grid = moves.intervals().ok_or(Refusal::TurnsTooMuch)?;
    let mut cover = super::certify::Cover::of(&flat, polygon, &grid);
    if cover.is_lost(tolerance.min(MODEL_TOL)) {
        return Err(Refusal::FarFromOrigin);
    }
    for part in FITS {
        let fit = part * tolerance;
        let limits = super::certify::Limits {
            near: NEAR * fit,
            speck: tolerance.min(MODEL_TOL),
        };
        let (curves, error) = boundary_curves(&flat, polygon, &grid, fit)?;
        for joining in JOINING {
            if let Some(why) = flat.halt.get() {
                return Err(why);
            }
            let eps = joining * fit;
            let Some(loops) = super::arrange::loops(&mut cover, &curves, eps, 0.5 * eps) else {
                continue;
            };
            // without its shortest pieces first, which what is built on them does better without
            let mut shown = |loops: &[Vec<Seg>]| {
                super::certify::bounds_swept(&mut cover, polygon, loops, &grid, limits)
            };
            let tidy = super::arrange::tidied(&loops, SHORT * tolerance);
            if let Some(tidy) = tidy.filter(|t| shown(t)) {
                return Ok((tidy, error));
            }
            if shown(&loops) {
                return Ok((loops, error));
            }
        }
    }
    Err(flat.halt.get().unwrap_or(Refusal::Region))
}

/// A place where the loops of [`region_loops_of`] may have closed a slit of the region swept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClosedSlit {
    /// A point of the plane, inside the loops, where the swept region's boundary may run; `None`
    /// where the look for such places gave up, and one may be anywhere along the loops.
    pub at: Option<[f64; 2]>,
    /// How far the loops may be off there: 20 of the tolerances asked for. A slit deeper than this
    /// is at most twice this wide; a shallower one can be of any width.
    pub off: f64,
}

/// Where `loops`, built by [`region_loops_of`] from the same arguments, may have closed a slit of
/// the region swept. Its check lets the loops pass over a slit narrower than 40 tolerances and no
/// deeper than about 80, and over one of any width that is no deeper than 20. Here
/// every point the region's boundary can run through is looked at again: it lies within 10 tolerances of the loops, or outside them, or is shown to be inside
/// the region swept, or it is reported. So an empty answer says nothing was closed further in
/// than 10 tolerances, but for specks no larger than the model's tolerance.
///
/// # Errors
/// As [`region_loops_of`] for the section and the motion, and [`Refusal::Cancelled`] once `stop`
/// says to.
pub fn closed_slits(
    moves: &dyn Rigid,
    plane: Plane,
    polygon: &[[f64; 2]],
    tolerance: f64,
    loops: &[Vec<Seg>],
    stop: &dyn Fn() -> bool,
) -> Result<Vec<ClosedSlit>, Refusal> {
    checked_section(plane, polygon, tolerance)?;
    if !moves.keeps_plane(cross(plane.x, plane.y)) {
        return Err(Refusal::OutOfPlane);
    }
    let flat = Flat::until(moves, plane, stop);
    let grid = moves.intervals().ok_or(Refusal::TurnsTooMuch)?;
    let mut cover = super::certify::Cover::of(&flat, polygon, &grid);
    let limits = super::certify::Limits {
        near: REPORTED * tolerance,
        speck: tolerance.min(MODEL_TOL),
    };
    let (at, all) = super::certify::left_inside(&mut cover, polygon, loops, &grid, limits);
    if flat.halt.get() == Some(Refusal::Cancelled) {
        return Err(Refusal::Cancelled);
    }
    let off = NEAR * tolerance;
    let mut found: Vec<ClosedSlit> = at
        .into_iter()
        .map(|p| ClosedSlit { at: Some(p), off })
        .collect();
    if !all {
        found.push(ClosedSlit { at: None, off });
    }
    Ok(found)
}

/// The curves the boundary of what `polygon` sweeps can run along, fitted to `tolerance` over
/// the motion's intervals `grid`, and the largest distance measured of a fit.
fn boundary_curves(
    flat: &Flat<'_>,
    polygon: &[P2],
    grid: &[f64],
    tolerance: f64,
) -> Result<(Vec<Vec<Seg>>, f64), Refusal> {
    let corners = polygon.len();
    let mut error = 0.0f64;
    let mut curves: Vec<Vec<Seg>> = Vec::new();
    // each edge's cuts: where its envelope reaches either end, and where it runs along all of the
    // edge at once
    let mut edge_cuts: Vec<Vec<f64>> = Vec::new();
    let still = |a: P2, b: P2, s: f64, t: f64| {
        // a whole turn brings an edge back too: that is not at once, so no more than one of the
        // grid's instants may lie between
        let between = |g: &&f64| **g > s.min(t) && **g < s.max(t);
        let at_once = grid.iter().filter(between).nth(1).is_none();
        at_once
            && [a, b]
                .iter()
                .all(|p| dist2(flat.at(*p, s), flat.at(*p, t)) <= AT_ONCE * tolerance)
    };
    for i in 0..corners {
        let (a, b) = (
            *polygon.get(i).ok_or(Refusal::SurfaceKind)?,
            *polygon.get(after(i, corners)).ok_or(Refusal::SurfaceKind)?,
        );
        let changes = [0, 1].map(|end| {
            let g = |t: f64| flat.jacobians(a, b, t).get(end).copied().unwrap_or(0.0);
            sign_changes(&g, grid)
        });
        // the whole edge turns back where it moves along itself (a tool wholly ahead of its frame
        // at an inflection of the path): it is swept from both sides up to there
        let [of_a, of_b] = &changes;
        for &s in of_a {
            if let Some(&t) = of_b.iter().find(|&&t| still(a, b, s, t)) {
                let t = 0.5 * (s + t);
                curves.push(vec![Seg::Line(flat.at(a, t), flat.at(b, t))]);
            }
        }
        let mut cuts = changes.concat();
        cuts.sort_by(f64::total_cmp);
        edge_cuts.push(cuts);
    }
    // the polygon at both ends, each edge split where an envelope leaves it there
    for i in 0..corners {
        let (a, b) = (
            *polygon.get(i).ok_or(Refusal::SurfaceKind)?,
            *polygon.get(after(i, corners)).ok_or(Refusal::SurfaceKind)?,
        );
        // a motion that ends where it starts (a planet's whole turn) leaves the polygon where it
        // began: its end is its start, taken once
        let back_home = polygon
            .iter()
            .all(|q| dist2(flat.at(*q, 1.0), flat.at(*q, 0.0)) <= tolerance);
        let ends: &[f64] = if back_home { &[0.0] } else { &[0.0, 1.0] };
        for &t in ends {
            let (pa, pb) = (flat.at(a, t), flat.at(b, t));
            // an edge where the polygon ends lying on one where it starts (a motion that brings
            // it back onto itself, its corners changed round) is that edge, taken once
            let on_start = |p: P2| {
                (0..corners).any(|k| {
                    let (Some(&c), Some(&d)) = (polygon.get(k), polygon.get(after(k, corners)))
                    else {
                        return false;
                    };
                    let (c, d) = (flat.at(c, 0.0), flat.at(d, 0.0));
                    let e = [d[0] - c[0], d[1] - c[1]];
                    let l2 = e[0] * e[0] + e[1] * e[1];
                    let s = (((p[0] - c[0]) * e[0] + (p[1] - c[1]) * e[1]) / l2).clamp(0.0, 1.0);
                    dist2(p, lerp2(c, d, s)) <= tolerance
                })
            };
            if t == 1.0 && on_start(pa) && on_start(pb) && on_start(lerp2(pa, pb, 0.5)) {
                continue;
            }
            match flat.envelope(a, b, t) {
                Some(s) if s > 0.0 && s < 1.0 => {
                    let e = flat.at(lerp2(a, b, s), t);
                    curves.push(vec![Seg::Line(pa, e), Seg::Line(e, pb)]);
                }
                _ => curves.push(vec![Seg::Line(pa, pb)]),
            }
        }
    }
    // where the motion's velocity jumps, an edge's envelope may jump along it: what lies between
    // is swept by the edge at that instant alone, and may bound the region
    for &t in flat.breaks() {
        for i in 0..corners {
            let (a, b) = (
                *polygon.get(i).ok_or(Refusal::SurfaceKind)?,
                *polygon.get(after(i, corners)).ok_or(Refusal::SurfaceKind)?,
            );
            let feet = [
                flat.envelope(a, b, t - BEFORE_BREAK),
                flat.envelope(a, b, t),
            ];
            let jumps = match feet {
                [Some(l), Some(r)] => (l - r).abs() * dist2(a, b) > tolerance,
                [None, None] => false,
                _ => true,
            };
            if !jumps {
                continue;
            }
            let mut stops = vec![0.0, 1.0];
            stops.extend(feet.iter().flatten().copied());
            stops.sort_by(f64::total_cmp);
            let points: Vec<P2> = stops.iter().map(|&s| flat.at(lerp2(a, b, s), t)).collect();
            curves.push(
                points
                    .windows(2)
                    .filter_map(|w| Some(Seg::Line(*w.first()?, *w.get(1)?)))
                    .filter(|s| !matches!(s, Seg::Line(p, q) if dist2(*p, *q) <= tolerance))
                    .collect(),
            );
        }
    }
    // each corner's path, broken at the grid and where an envelope reaches it
    for v in 0..corners {
        let q = *polygon.get(v).ok_or(Refusal::SurfaceKind)?;
        let mut breaks: Vec<f64> = grid.to_vec();
        breaks.extend(edge_cuts.get(v).into_iter().flatten().copied());
        breaks.extend(
            edge_cuts
                .get(if v == 0 { corners - 1 } else { v - 1 })
                .into_iter()
                .flatten()
                .copied(),
        );
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        let path = |t: f64| flat.at(q, t);
        let mut curve = Vec::new();
        for w in breaks.windows(2) {
            let (t0, t1) = (
                *w.first().ok_or(Refusal::Motion)?,
                *w.get(1).ok_or(Refusal::Motion)?,
            );
            if t1 - t0 <= 0.0 {
                continue;
            }
            if !flat.spend(FIT_WORK) {
                return Err(flat.halt.get().unwrap_or(Refusal::Region));
            }
            let (c, e) = fitted(&path, t0, t1, tolerance).ok_or(Refusal::Fit)?;
            error = error.max(e);
            curve.extend(c);
        }
        curves.push(curve);
    }
    // each edge's envelope over the stretches it lies on the edge
    for (i, cuts) in edge_cuts.iter().enumerate() {
        let (a, b) = (
            *polygon.get(i).ok_or(Refusal::SurfaceKind)?,
            *polygon.get(after(i, corners)).ok_or(Refusal::SurfaceKind)?,
        );
        let mut stops = vec![0.0];
        stops.extend(cuts.iter().copied());
        // where the motion's velocity jumps the envelope may too, or start or end
        stops.extend(flat.breaks().iter().copied());
        stops.push(1.0);
        stops.sort_by(f64::total_cmp);
        // the Jacobians' difference at its largest over the motion, the scale below which
        // the fraction along the edge is a ratio of two vanishing numbers
        let scale = grid.iter().fold(0.0f64, |m, &t| {
            let [ja, jb] = flat.jacobians(a, b, t);
            m.max((ja - jb).abs())
        });
        let fraction = |t: f64| {
            let [ja, jb] = flat.jacobians(a, b, t);
            let d = ja - jb;
            (d.abs() > VANISHING * scale).then(|| (ja / d).clamp(0.0, 1.0))
        };
        let env = |t: f64| {
            // where both Jacobians vanish together (an edge along the motion where it stops
            // turning, a frame at a curve's inflection) the fraction is their limit, the mean
            // of the fractions either side, good to the step's square
            let s = fraction(t)
                .or_else(|| {
                    let (l, r) = (fraction(t - LIMIT_STEP), fraction(t + LIMIT_STEP));
                    match (l, r) {
                        (Some(l), Some(r)) => Some(0.5 * (l + r)),
                        (l, r) => l.or(r),
                    }
                })
                .unwrap_or(0.5);
            flat.at(lerp2(a, b, s), t)
        };
        for w in stops.windows(2) {
            let (t0, t1) = (
                *w.first().ok_or(Refusal::Motion)?,
                *w.get(1).ok_or(Refusal::Motion)?,
            );
            if t1 - t0 <= 0.0
                || still(a, b, t0, t1) && still(a, b, t0, 0.5 * (t0 + t1))
                || flat.envelope(a, b, 0.5 * (t0 + t1)).is_none()
            {
                continue;
            }
            // an envelope that stays on the edge's end over the stretch is that corner's path,
            // already a curve of the boundary: taken twice it would lie along itself
            let length = dist2(a, b);
            #[allow(clippy::cast_precision_loss)]
            let on_an_end = (0..=SIGN_SAMPLES).all(|k| {
                let t = t0 + (t1 - t0) * k as f64 / SIGN_SAMPLES as f64;
                fraction(t).is_none_or(|s| s.min(1.0 - s) * length <= tolerance)
            });
            if on_an_end {
                continue;
            }
            // fitted a grid interval at a time, so it breaks where the corners' paths do
            let mut curve = Vec::new();
            let mut marks: Vec<f64> = grid.iter().copied().filter(|&g| g > t0 && g < t1).collect();
            marks.insert(0, t0);
            marks.push(t1);
            for m in marks.windows(2) {
                let (s0, s1) = (
                    *m.first().ok_or(Refusal::Motion)?,
                    *m.get(1).ok_or(Refusal::Motion)?,
                );
                // up to a break, not at it: there the motion is already the next stretch's
                let last = if flat.breaks().contains(&s1) {
                    s1 - BEFORE_BREAK
                } else {
                    s1
                };
                let up_to = |t: f64| env(t.min(last));
                if !flat.spend(FIT_WORK) {
                    return Err(flat.halt.get().unwrap_or(Refusal::Region));
                }
                let (c, e) = fitted(&up_to, s0, s1, tolerance).ok_or(Refusal::Fit)?;
                error = error.max(e);
                curve.extend(c);
            }
            curves.push(curve);
        }
    }
    Ok((curves, error))
}

/// The section's input as [`region_loops`] documents it: `plane` valid ([`Plane::is_valid`]),
/// at least three corners, every one finite, and `tolerance` finite and positive. Else
/// [`Refusal::Section`] ([`Refusal::SurfaceKind`] for fewer than three corners).
fn checked_section(plane: Plane, polygon: &[P2], tolerance: f64) -> Result<(), Refusal> {
    if polygon.len() < 3 {
        return Err(Refusal::SurfaceKind);
    }
    let finite = polygon.iter().all(|p| p[0].is_finite() && p[1].is_finite());
    if !(plane.is_valid() && finite && tolerance.is_finite() && tolerance > 0.0) {
        return Err(Refusal::Section);
    }
    Ok(())
}

/// The loops grouped into regions: each outer loop (counter-clockwise) with the holes
/// (clockwise) that lie in it and in no smaller outer loop, as indices into `loops`.
///
/// # Errors
/// [`Refusal::Region`] for a hole that lies in no outer loop (the region without it would be
/// wrong, so it is refused, never dropped), or that lies along one everywhere, so which side of
/// it the hole is on is not told.
pub fn regions_of(loops: &[Vec<Seg>]) -> Result<Vec<(usize, Vec<usize>)>, Refusal> {
    let outlines: Vec<super::certify::Alone> = loops
        .iter()
        .map(|lp| super::certify::Alone::of(lp))
        .collect::<Option<_>>()
        .ok_or(Refusal::Region)?;
    let mut out: Vec<(usize, Vec<usize>)> = outlines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.area() > 0.0)
        .map(|(i, _)| (i, Vec::new()))
        .collect();
    for (h, hole) in outlines.iter().enumerate() {
        if hole.area() > 0.0 {
            continue;
        }
        let mut best: Option<(f64, usize)> = None;
        for (at, (o, _)) in out.iter().enumerate() {
            let outer = outlines.get(*o).ok_or(Refusal::Region)?;
            if outer.holds(hole).ok_or(Refusal::Region)?
                && best.is_none_or(|(area, _)| outer.area() < area)
            {
                best = Some((outer.area(), at));
            }
        }
        let (_, holes) = best
            .and_then(|(_, at)| out.get_mut(at))
            .ok_or(Refusal::Region)?;
        holes.push(h);
    }
    Ok(out)
}

/// How far the polygon's corners reach from `from`: its size, for the tolerance.
#[must_use]
pub fn reach(polygon: &[P2], from: P2) -> f64 {
    polygon.iter().map(|p| dist2(*p, from)).fold(0.0, f64::max)
}

/// Whether `surface` is a plane along `plane`, as the ends of what a section sweeps are (its
/// sides are square to it).
#[must_use]
pub fn is_end(surface: &crate::eval::geometry::Surface, plane: Plane) -> bool {
    let n = cross(plane.x, plane.y);
    normal_of(surface).is_some_and(|(_, _, m)| norm(cross(m, n)) <= 1e-9)
}

/// A plane's origin, unit x axis and unit normal; `None` for any other surface.
fn normal_of(s: &crate::eval::geometry::Surface) -> Option<(V, V, V)> {
    use crate::eval::geometry::Surface;
    match s {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => {
            let n = super::unit(cross(*u_axis, *v_axis))?;
            Some((*origin, super::unit(*u_axis)?, n))
        }
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let (u, v) = (sub(*u_point, *origin), sub(*v_point, *origin));
            Some((*origin, super::unit(u)?, super::unit(cross(u, v))?))
        }
        _ => None,
    }
}

/// A prism's section: the plane of one of its two end faces, its corners there in order, and
/// the heights along the plane's normal (`x × y`) its corners span. `faces` are the body's
/// faces, each its surface and its outer loop's corners in order. `None` unless two faces are
/// planes with one normal (the ends) and every other face is a plane along that normal (a
/// side), so that every slice square to it is the same polygon, and `moves` keeps the ends'
/// planes on themselves.
#[must_use]
pub fn prism_of(
    faces: &[(crate::eval::geometry::Surface, Vec<V>)],
    moves: &dyn Rigid,
) -> Option<(Plane, Vec<P2>, [f64; 2])> {
    let planes: Vec<(V, V, V)> = faces
        .iter()
        .map(|(s, _)| normal_of(s))
        .collect::<Option<_>>()?;
    // the ends: two faces whose normals are one line; every other face along it
    let along = |a: V, b: V| norm(cross(a, b)) <= 1e-9;
    let square = |a: V, b: V| dot(a, b).abs() <= 1e-9;
    let (end, &(origin, x, n)) = planes.iter().enumerate().find(|&(i, &(_, _, n))| {
        moves.keeps_plane(n)
            && planes
                .iter()
                .enumerate()
                .all(|(j, &(_, _, m))| j == i || along(m, n) || square(m, n))
            && planes.iter().filter(|&&(_, _, m)| along(m, n)).count() == 2
    })?;
    let y = cross(n, x);
    let plane = Plane { origin, x, y };
    let (_, corners) = faces.get(end)?;
    let polygon: Vec<P2> = corners.iter().map(|p| plane.flat(*p)).collect();
    let mut heights = [f64::INFINITY, f64::NEG_INFINITY];
    for (_, cs) in faces {
        for p in cs {
            let h = dot(sub(*p, origin), n);
            heights = [heights[0].min(h), heights[1].max(h)];
        }
    }
    (polygon.len() >= 3 && heights[0] < heights[1]).then_some((plane, polygon, heights))
}

#[cfg(test)]
mod tests {
    use super::super::Motion;
    use super::*;
    use crate::math::det;

    fn loops_area(loops: &[Vec<Seg>]) -> f64 {
        let mut a = 0.0;
        for lp in loops {
            let pts: Vec<P2> = lp
                .iter()
                .flat_map(|s| {
                    let c = super::super::arrange::cubic(s);
                    (0..256).map(move |k| bezier(&c, f64::from(k) / 256.0))
                })
                .collect();
            for (i, p) in pts.iter().enumerate() {
                let q = pts[(i + 1) % pts.len()];
                a += 0.5 * (p[0] * q[1] - p[1] * q[0]);
            }
        }
        a
    }

    /// A square [4, 6] × [−1, 1] turned a quarter turn about the origin: its region's area by
    /// an independent integral, `∫ r (2α(r) + π/2) dr` over `r` from 4 to √37 (α(r) the
    /// square's half-angle at radius r, `asin(min(1, √(r² − 16)) / r)`), 20.6038625.
    #[test]
    fn a_turned_square_s_region() {
        let moves = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: core::f64::consts::FRAC_PI_2,
            }],
        };
        let plane = Plane {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        };
        let square = [[4.0, -1.0], [6.0, -1.0], [6.0, 1.0], [4.0, 1.0]];
        let (loops, error) = region_loops(&moves, plane, &square, 1e-7).unwrap();
        assert_eq!(loops.len(), 1);
        assert!(error <= 1e-7, "{error}");
        let a = loops_area(&loops);
        assert!((a - 20.603_862_5).abs() <= 1e-5, "{a}");
    }

    fn square_turned() -> (Moves, Plane, [P2; 4]) {
        let moves = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: core::f64::consts::FRAC_PI_2,
            }],
        };
        let plane = Plane {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        };
        let square = [[4.0, -1.0], [6.0, -1.0], [6.0, 1.0], [4.0, 1.0]];
        (moves, plane, square)
    }

    /// A square [d, d + 2] × [−1, 1] turned a whole turn about the origin sweeps the annulus
    /// between d and √((d + 2)² + 1), its area π(4d + 5). The hole is cut into pieces each some
    /// d/15 long: from shorter than the joining tolerance (`100 × 4.5e-7`), through shorter than
    /// the gap a join may have (ten of it), to longer. It is built or the region refused, never
    /// filled in; from a hole whose pieces are longer than the joining tolerance on, built.
    #[test]
    fn a_small_hole_is_built_or_refused_never_filled_in() {
        let (tolerance, eps) = (4.5e-7, 4.5e-5);
        let moves = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: 2.0 * core::f64::consts::PI,
            }],
        };
        let (_, plane, _) = square_turned();
        for k in [
            0.02, 0.3, 0.7, 1.0, 1.4, 3.0, 8.0, 14.0, 17.0, 25.0, 44.0, 100.0, 150.0, 160.0, 400.0,
        ] {
            let d = k * eps;
            let square = [[d, -1.0], [d + 2.0, -1.0], [d + 2.0, 1.0], [d, 1.0]];
            match region_loops(&moves, plane, &square, tolerance) {
                Ok((loops, _)) => {
                    assert_eq!(loops.len(), 2, "{k}");
                    // the holes' area alone, so a small one is not lost in the whole's rounding
                    let hole: f64 = loops
                        .iter()
                        .map(|lp| loops_area(std::slice::from_ref(lp)))
                        .filter(|a| *a < 0.0)
                        .sum();
                    let exact = -core::f64::consts::PI * d * d;
                    assert!((hole / exact - 1.0).abs() <= 0.05, "{k}: {hole} {exact}");
                }
                Err(e) => {
                    assert_eq!(e, Refusal::Region, "{k}");
                    assert!(k < 20.0, "{k} refused");
                }
            }
        }
    }

    /// A triangle a unit wide turned a turn and a half about a point beside it while it slides:
    /// it leaves two long thin holes (0.013 by 0.0001, and three times as wide), each bounded
    /// by three curves. Their pieces were once let go of as too short to matter, and the holes
    /// filled in. Each hole's area is by an independent count: the cell centres of a 900 by 900
    /// grid over it that no instant covers, the deepest of 1501 instants and those refined
    /// between them by thirds.
    #[test]
    fn two_small_holes_of_few_pieces_are_built() {
        let (_, plane, _) = square_turned();
        let triangle = [[-0.5, -0.3], [0.5, -0.3], [0.0, 0.5]];
        for (away, tolerance, area) in [
            (1.014_847_502, 4.5e-7, 1.941e-7),
            (1.014_957_055, 3e-6, 3.287e-6),
        ] {
            let moves = Moves {
                steps: vec![
                    Motion::Turn {
                        point: [-away, 0.0, 0.0],
                        axis: [0.0, 0.0, 1.0],
                        angle: 3.0 * core::f64::consts::PI,
                    },
                    Motion::Slide {
                        by: [4.0, 1.0, 0.0],
                    },
                ],
            };
            let (loops, _) = region_loops(&moves, plane, &triangle, tolerance).unwrap();
            let holes: Vec<f64> = loops
                .iter()
                .map(|l| loops_area(std::slice::from_ref(l)))
                .filter(|a| *a < 0.0)
                .collect();
            assert_eq!(holes.len(), 2, "{away}: {holes:?}");
            for hole in holes {
                assert!((hole / -area - 1.0).abs() <= 0.01, "{away}: {hole}");
            }
        }
    }

    /// A six-sided bar far from the origin turned a whole turn about an axis `d` beside the
    /// middle of one side leaves a hole of radius `d`: built with it or refused, never filled in,
    /// though the numbers the motion is given by leave only some digits of `d`.
    #[test]
    fn a_small_hole_far_from_the_origin_is_never_filled_in() {
        for (c, w, d) in [
            ([-577_466.0, 845_114.0], 235.0, 6.2e-4),
            ([-4_703.0, -29_883.0], 25.0, 9.2e-5),
            ([-16_463.0, 2_623.0], 32.0, 1.3e-6),
            ([848_487.0, 910_962.0], 100.0, 4.6e-2),
            ([848_487.0, 910_962.0], 100.0, 1.0),
            ([3e6, -7e6], 1.0, 1e-5),
        ] {
            let at = |k: i32, r: f64| {
                let a = f64::from(k) * core::f64::consts::PI / 6.0 + 0.3;
                [c[0] + r * det::cos(a), c[1] + r * det::sin(a)]
            };
            let hexagon: Vec<P2> = (0..6).map(|k| at(2 * k, w)).collect();
            let axis = at(1, w * det::cos(core::f64::consts::PI / 6.0) + d);
            let moves = Moves {
                steps: vec![Motion::Turn {
                    point: [axis[0], axis[1], 0.0],
                    axis: [0.0, 0.0, 1.0],
                    angle: 2.0 * core::f64::consts::PI,
                }],
            };
            let (_, plane, _) = square_turned();
            match region_loops(&moves, plane, &hexagon, 1e-7 * 4.0 * w) {
                Ok((loops, _)) => assert_eq!(loops.len(), 2, "{c:?} {d}"),
                Err(e) => {
                    let lost = c[0] > 1e6;
                    let why = if lost {
                        Refusal::FarFromOrigin
                    } else {
                        Refusal::Region
                    };
                    assert_eq!(e, why, "{c:?} {d}");
                    assert!(d < 1e-2, "{c:?} {d} refused");
                }
            }
        }
    }

    /// A block `[-1, 1] × [0, 3]` with a slot `2g` wide from `y = 1` up, slid 1 along it, sweeps
    /// `[-1, 1] × [0, 4]` less a slit from `y = 2` to 4. With a tolerance of 5e-7 the loops may be
    /// `20 · 5e-7 = 1e-5` off and a slit of 2e-5 can be closed; `g` 1.5e-4 makes this one 3e-4
    /// wide, so it is built open, `8 - 4g` in area, and nothing is reported. Slid as a square,
    /// with no slot at all, nothing is either.
    #[test]
    fn an_open_slit_and_a_plain_slide_report_nothing() {
        let tolerance = 5e-7;
        let g = 1.5e-4;
        let (_, plane, square) = square_turned();
        let block = [
            [-1.0, 0.0],
            [1.0, 0.0],
            [1.0, 3.0],
            [g, 3.0],
            [g, 1.0],
            [-g, 1.0],
            [-g, 3.0],
            [-1.0, 3.0],
        ];
        let moves = Moves {
            steps: vec![Motion::Slide {
                by: [0.0, 1.0, 0.0],
            }],
        };
        let rigid = moves.rigid().unwrap();
        for polygon in [&block[..], &square[..]] {
            let (loops, _) = region_loops(&moves, plane, polygon, tolerance).unwrap();
            let found = closed_slits(&rigid, plane, polygon, tolerance, &loops, &|| false);
            assert_eq!(found.unwrap(), Vec::new());
        }
    }

    /// A block `[-1, 1] × [0, 3]` with a step 0.5 wide and 7e-6 deep in its top, slid 1 up, sweeps
    /// `[-1, 1] × [0, 4]` less that step. With a tolerance of 5e-7 the loops may be `20 · 5e-7 =
    /// 1e-5` off, more than the step is deep, so they can pass over it however wide it is; this
    /// one is 25000 times as wide as the 2e-5 of the widest slit that can close. It is deeper than
    /// the 5e-6 left unsaid, so it is reported, in the step, and with the 1e-5 the loops may be
    /// off, which says nothing of its width. (Its floor is gone over in pieces of 5e-7, too many
    /// to finish, so the look also gives up: one more entry, with no point.)
    #[test]
    fn a_wide_shallow_step_is_reported_by_how_far_the_loops_may_be_off() {
        let (tolerance, g, deep) = (5e-7, 0.25, 7e-6);
        let (_, plane, _) = square_turned();
        let block = [
            [-1.0, 0.0],
            [1.0, 0.0],
            [1.0, 3.0],
            [g, 3.0],
            [g, 3.0 - deep],
            [-g, 3.0 - deep],
            [-g, 3.0],
            [-1.0, 3.0],
        ];
        let moves = Moves {
            steps: vec![Motion::Slide {
                by: [0.0, 1.0, 0.0],
            }],
        };
        let rigid = moves.rigid().unwrap();
        let (loops, _) = region_loops(&moves, plane, &block, tolerance).unwrap();
        let found = closed_slits(&rigid, plane, &block, tolerance, &loops, &|| false).unwrap();
        assert!(found.iter().any(|slit| slit.at.is_some()));
        for slit in found {
            assert!((slit.off - 1e-5).abs() < 1e-15, "{slit:?}");
            let Some(p) = slit.at else { continue };
            assert!(p[0].abs() <= g + slit.off, "{p:?}");
            assert!(p[1] >= 4.0 - deep - slit.off && p[1] <= 4.0, "{p:?}");
        }
    }

    /// A block with a slot in it slid along the slot leaves a slit as wide as the slot: built with
    /// it or refused, never closed up, from a hundredth of the distance the loops may be off by to
    /// a thousand of it; and built from three of it on.
    #[test]
    fn a_thin_slit_is_built_or_refused_never_closed_up() {
        let tolerance = 5e-7;
        let near = NEAR * tolerance;
        let (_, plane, _) = square_turned();
        for k in [
            0.01, 0.5, 0.8, 1.2, 1.6, 2.0, 2.5, 3.0, 4.0, 5.0, 30.0, 1000.0,
        ] {
            let g = 0.5 * k * near;
            let block = [
                [-1.0, 0.0],
                [1.0, 0.0],
                [1.0, 3.0],
                [g, 3.0],
                [g, 1.0],
                [-g, 1.0],
                [-g, 3.0],
                [-1.0, 3.0],
            ];
            let moves = Moves {
                steps: vec![Motion::Slide {
                    by: [0.0, 1.0, 0.0],
                }],
            };
            match region_loops(&moves, plane, &block, tolerance) {
                Ok((loops, _)) => {
                    assert_eq!(loops.len(), 1, "{k}");
                    let slit = 8.0 - loops_area(&loops);
                    assert!((slit / (4.0 * g) - 1.0).abs() <= 0.2, "{k}: {slit}");
                }
                Err(e) => {
                    assert_eq!(e, Refusal::Region, "{k}");
                    assert!(k < 3.0, "{k} refused");
                }
            }
        }
    }

    /// Told to stop, a motion that takes long gives up at the next ask.
    #[test]
    fn a_long_motion_stops_when_told_to() {
        let (_, plane, square) = square_turned();
        let moves = Moves {
            steps: vec![
                Motion::Turn {
                    point: [0.0; 3],
                    axis: [0.0, 0.0, 1.0],
                    angle: 80.0 * core::f64::consts::PI,
                },
                Motion::Slide {
                    by: [30.0, 0.0, 0.0],
                },
            ],
        };
        for n in [1, 5, 40] {
            let asked = Cell::new(0);
            let stop = || {
                asked.set(asked.get() + 1);
                asked.get() >= n
            };
            assert_eq!(
                region_loops_of(&moves.rigid().unwrap(), plane, &square, 3e-6, &stop).err(),
                Some(Refusal::Cancelled)
            );
            assert_eq!(asked.get(), n, "asked once more after it said to stop");
        }
    }

    /// A plane whose axes are not unit (skewing `flat` and `lift`), or nearly parallel (its
    /// normal near zero, so any motion would pass as keeping it), is refused, not built from.
    #[test]
    fn a_plane_not_unit_or_square_is_refused() {
        let (moves, plane, square) = square_turned();
        let long = Plane {
            x: [2.0, 0.0, 0.0],
            ..plane
        };
        assert_eq!(
            region_loops(&moves, long, &square, 1e-7).err(),
            Some(Refusal::Section)
        );
        let degenerate = Plane {
            y: [1.0, 1e-9, 0.0],
            ..plane
        };
        assert_eq!(
            region_loops(&moves, degenerate, &square, 1e-7).err(),
            Some(Refusal::Section)
        );
        let lost = Plane {
            origin: [f64::NAN, 0.0, 0.0],
            ..plane
        };
        assert_eq!(
            region_loops(&moves, lost, &square, 1e-7).err(),
            Some(Refusal::Section)
        );
        // a slide out of a degenerate plane's (near-zero) normal is refused for the plane, not
        // taken as keeping it
        let slide = Moves {
            steps: vec![Motion::Slide {
                by: [0.0, 0.0, 1.0],
            }],
        };
        assert_eq!(
            region_loops(&slide, degenerate, &square, 1e-7).err(),
            Some(Refusal::Section)
        );
    }

    /// A tolerance that is not finite and positive (a NaN would pass every fitted piece
    /// unchecked), or a corner that is not finite, is refused.
    #[test]
    fn a_tolerance_or_corner_not_finite_is_refused() {
        let (moves, plane, square) = square_turned();
        for tolerance in [f64::NAN, f64::INFINITY, 0.0, -1e-7] {
            assert_eq!(
                region_loops(&moves, plane, &square, tolerance).err(),
                Some(Refusal::Section),
                "{tolerance}"
            );
        }
        let mut corners = square;
        corners[2] = [f64::NAN, 1.0];
        assert_eq!(
            region_loops(&moves, plane, &corners, 1e-7).err(),
            Some(Refusal::Section)
        );
        corners[2] = [6.0, f64::INFINITY];
        assert_eq!(
            region_loops(&moves, plane, &corners, 1e-7).err(),
            Some(Refusal::Section)
        );
    }

    fn polygon(points: &[P2]) -> Vec<Seg> {
        (0..points.len())
            .map(|k| Seg::Line(points[k], points[(k + 1) % points.len()]))
            .collect()
    }

    /// A hole lies in its outer loop; a hole that lies in no outer loop is refused, never
    /// dropped.
    #[test]
    fn a_hole_in_no_outer_loop_is_refused() {
        let outer = polygon(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
        let hole = polygon(&[[1.0, 1.0], [1.0, 3.0], [3.0, 3.0], [3.0, 1.0]]);
        let away = polygon(&[[6.0, 1.0], [6.0, 3.0], [8.0, 3.0], [8.0, 1.0]]);
        assert_eq!(
            regions_of(&[outer.clone(), hole.clone()]),
            Ok(vec![(0, vec![1])])
        );
        assert_eq!(
            regions_of(&[outer, hole, away.clone()]),
            Err(Refusal::Region)
        );
        assert_eq!(regions_of(&[away]), Err(Refusal::Region));
    }

    /// A square carried two, three and four whole turns about a point beside it sweeps the ring it
    /// sweeps in one, between its nearest and furthest points' circles: after each turn an edge is
    /// back where it was, and is not taken not to have moved.
    #[test]
    fn whole_turns_more_than_one_leave_the_hole_one_does() {
        let (_, plane, square) = square_turned();
        for turns in [1.0, 2.0, 3.0, 4.0] {
            // about a point 0.3 past the middle of the square's right side
            let (x, y) = square
                .iter()
                .fold((f64::MIN, 0.0), |(x, y), p| (p[0].max(x), y + 0.25 * p[1]));
            let c = [x + 0.3, y];
            let spun = Moves {
                steps: vec![Motion::Turn {
                    point: [c[0], c[1], 0.0],
                    axis: [0.0, 0.0, 1.0],
                    angle: turns * core::f64::consts::TAU,
                }],
            };
            let (loops, _) = region_loops(&spun, plane, &square, 1e-7).unwrap();
            let r = square.iter().map(|p| dist2(*p, c)).fold(0.0, f64::max);
            let area = core::f64::consts::PI * (r * r - 0.09);
            assert_eq!(loops.len(), 2, "{turns}");
            let got = loops_area(&loops);
            assert!((got - area).abs() <= 1e-5, "{turns}: {got} {area}");
        }
    }

    /// A motion that turns further than the most intervals can follow (each at most π/12) is
    /// refused, not cut into too few for its edges' sweeps to stay one-to-one.
    #[test]
    fn a_motion_turning_past_the_most_intervals_is_refused() {
        let (_, plane, square) = square_turned();
        let spun = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                // 4097 intervals' worth
                angle: 4097.0 * core::f64::consts::PI / 12.0,
            }],
        };
        assert_eq!(
            region_loops(&spun, plane, &square, 1e-7).err(),
            Some(Refusal::TurnsTooMuch)
        );
    }

    /// A key carried along a line, half round a small arc and back along a line leaves a slit
    /// between its two passes as wide as the arc's diameter less the key's width: built with it or
    /// refused, never closed up, from a tenth of the distance the loops may be off by to a hundred
    /// of it; and built from three of it on.
    #[test]
    fn two_passes_that_almost_touch_keep_the_slit_between_them() {
        let (_, plane, _) = square_turned();
        let key = [[-0.2, -0.5], [0.2, -0.5], [0.2, 0.5], [-0.2, 0.5]];
        let tolerance = 5e-7;
        let near = NEAR * tolerance;
        for k in [0.1, 0.5, 0.8, 1.2, 1.6, 2.0, 2.5, 3.0, 4.0, 5.0, 100.0] {
            let gap = k * near;
            let r = 0.5 + 0.5 * gap;
            let (l, w) = (3.0, core::f64::consts::FRAC_1_SQRT_2);
            let points = [
                [0.0, 0.0, 1.0],
                [0.5 * l, 0.0, 1.0],
                [l, 0.0, 1.0],
                [l + r, 0.0, w],
                [l + r, r, 1.0],
                [l + r, 2.0 * r, w],
                [l, 2.0 * r, 1.0],
                [0.5 * l, 2.0 * r, 1.0],
                [0.0, 2.0 * r, 1.0],
            ]
            .map(|[x, y, w]| [x, y, 0.0, w]);
            let q = 0.5 * core::f64::consts::PI * r;
            let (a, b, c, d) = (l, l + q, l + 2.0 * q, 2.0 * l + 2.0 * q);
            let knots = [0.0, 0.0, 0.0, a, a, b, b, c, c, d, d, d];
            let f = super::super::moves::Framed::new(2, &knots, &points, [0.0, 0.0, 1.0]).unwrap();
            match region_loops_of(&f, plane, &key, tolerance, &|| false) {
                Ok((loops, _)) => {
                    // the slit's middle, a hundred places along it
                    for m in 0..100 {
                        let p = [f64::from(m) / 100.0 * (l - 0.1), r];
                        let inside = loops
                            .iter()
                            .any(|lp| super::super::certify::Alone::of(lp).unwrap().around(p));
                        assert!(!inside, "{k}: closed at {p:?}");
                    }
                }
                Err(e) => {
                    assert_eq!(e, Refusal::Region, "{k}");
                    assert!(k < 3.0, "{k} refused");
                }
            }
        }
    }

    /// A 3 × 1.6 key carried along a line of 2, a whole tangent loop of radius `r` and a line of
    /// `run`: in the loop it turns right round, so its region reaches past the strip
    /// `(2 + run + 3) × 1.6` it fills without the loop. That a turn too quick for even samples was
    /// missed gave the strip: the region has the turn in it, or is refused. What it has past the
    /// strip, by an independent count of cell centres (cells of 0.01 and 0.005, 4000 and 8000
    /// places round the loop): 4.0238 and 4.0290 for `r` 0.05 (4.0290 and 4.0283 with cells of
    /// 0.005 and 0.0025), 3.9160 and 3.9168 for 0.02, 3.8766 and 3.8812 for 0.01.
    #[test]
    fn a_key_turned_in_a_short_loop_is_never_the_plain_strip() {
        let (_, plane, _) = square_turned();
        let key = [[-3.5, -0.8], [-0.5, -0.8], [-0.5, 0.8], [-3.5, 0.8]];
        for (r, run, more) in [
            (0.05, 4000.0, 4.0287),
            (0.01, 1000.0, 3.8815),
            (0.02, 1000.0, 3.9170),
            (0.05, 6.0, 4.0287),
        ] {
            let (knots, points) = super::super::moves::tests::line_loop_line(r, run);
            let f = super::super::moves::Framed::new(2, &knots, &points, [0.0, 0.0, 1.0]).unwrap();
            match region_loops_of(&f, plane, &key, 1e-7 * run, &|| false) {
                Ok((loops, _)) => {
                    let over = loops_area(&loops) - (run + 5.0) * 1.6;
                    assert!((over - more).abs() <= 6e-3, "{r} {run}: {over}");
                }
                Err(e) => {
                    assert_eq!(e, Refusal::Region, "{r} {run}");
                    assert!(run > 6.0, "{r} {run} refused");
                }
            }
        }
    }

    /// The same key carried along a line of 8, a quarter arc of radius `r` tangent to it and a
    /// line of 8. The lines add 8 × 1.6 each to what the arc sweeps, `∫ ρ (π/2 + 2 asin(x(ρ)/ρ))
    /// dρ` from `r − 0.8` to `√(1.5² + (r + 0.8)²)`, `x(ρ) = min(1.5, √(ρ² − (r − 0.8)²))`, by
    /// Simpson's rule. The near edge's envelope starts and ends at the arc's knots, where the
    /// frame's turning does.
    #[test]
    fn a_key_carried_along_a_line_an_arc_and_a_line() {
        let (_, plane, _) = square_turned();
        let key = [[-1.5, -0.8], [1.5, -0.8], [1.5, 0.8], [-1.5, 0.8]];
        let w = det::sqrt(0.5);
        for (r, area) in [
            (10.0, 57.507_423_2),
            (3.0, 40.281_756_6),
            (1.0, 35.794_533_1),
        ] {
            let quarter = 0.5 * core::f64::consts::PI * r;
            let points = [
                [0.0, 0.0, 0.0, 1.0],
                [4.0, 0.0, 0.0, 1.0],
                [8.0, 0.0, 0.0, 1.0],
                [8.0 + r, 0.0, 0.0, w],
                [8.0 + r, r, 0.0, 1.0],
                [8.0 + r, r + 4.0, 0.0, 1.0],
                [8.0 + r, r + 8.0, 0.0, 1.0],
            ];
            let (a, b, c) = (8.0, 8.0 + quarter, 16.0 + quarter);
            let knots = [0.0, 0.0, 0.0, a, a, b, b, c, c, c];
            let f = super::super::moves::Framed::new(2, &knots, &points, [0.0, 0.0, 1.0]).unwrap();
            let (loops, _) = region_loops_of(&f, plane, &key, 1e-6, &|| false).unwrap();
            assert_eq!(loops.len(), 1, "{r}");
            let got = loops_area(&loops);
            assert!((got - area).abs() <= 1e-5, "{r}: {got}");
        }
    }
}
