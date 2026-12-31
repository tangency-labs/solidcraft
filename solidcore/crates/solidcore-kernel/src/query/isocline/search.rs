//! Every curve of one normal angle on a rectangle of a surface's parameters.
//!
//! The rectangle is parted until each part is proved to be one of
//! - empty: the angle is larger, or smaller, all over it ([`Field::side`]);
//! - a graph: the angle rises all along one parameter ([`Field::is_monotone`]), so for each value
//!   of the other one the curve is met once at most, and where it is met is known from the two
//!   sides of the part, whose own crossings are isolated the same way;
//! - a crossing of two branches at a point where the angle is reached and changes in no
//!   direction (a lying torus seen square to its axis has four). That exactly four branches leave the
//!   small box round it is proved on the box's sides, and that no other curve is inside by
//!   how the angle bends ([`Field::is_a_crossing`]); that the four meet at the point is measured.
//!
//! A part that is none of these when it has become too small is reported with its place, as
//! is an end of a graph that nothing goes on from. So no curve is lost without a word.
//!
//! Parts are cut off the middle, so that the lines a design is symmetric about, where
//! curves like to run, are not cuts. A side of the rectangle a curve runs along is found first
//! and is a curve itself; the search begins a little inside it.

use super::field::{Field, Here, Rect, Run};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Vec3};

const OP: &str = "query::isocline::search::curves";
/// Where a part is cut.
const CUT: f64 = 0.4871;
/// The parts one search makes at most.
const MOST_PARTS: usize = 200_000;
/// The places it names at most: where there are more, the angle is touched along a line.
const MOST_UNCLEAR: usize = 32;
/// A part this small beside the whole is given up.
const SMALLEST: f64 = 1e-7;
/// The parts of a line between which its crossings are isolated, at most this deep.
const DEEPEST: usize = 48;
/// The parts from which a crossing of branches is looked for.
const CROSSING_FROM: usize = 2;
/// How near zero the sine is where branches cross.
const CROSSING: f64 = 1e-10;
/// Half a crossing's box beside the whole, and the least it may shrink to.
const BOX: f64 = 4e-3;
const LEAST_BOX: f64 = 1e-5;
/// Two ends of one curve are this near each other beside the whole.
const SAME: f64 = 1e-7;

/// A piece of a curve that is one function of its parameter, [`Piece::range`].
#[derive(Clone, Copy, Debug)]
pub(super) enum Shape {
    /// The other parameter, between two values, as a function of the running one.
    Graph { run: Run, other: [f64; 2] },
    /// From the place (0 to 4) on a box's sides to its middle, as the box shrinks (1 to 0).
    Branch {
        middle: [f64; 2],
        half: [f64; 2],
        from: f64,
    },
    /// A side of the rectangle.
    Side { run: Run, other: f64 },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Piece {
    pub shape: Shape,
    /// The part of the field it was found in ([`Field::zone`]).
    pub zone: usize,
    pub range: [f64; 2],
    /// Its ends in the parameters, at the ends of the range.
    pub ends: [[f64; 2]; 2],
}

/// Pieces that go on into one another, each with whether it is gone through forward.
#[derive(Clone, Debug)]
pub(super) struct Chain {
    pub pieces: Vec<(Piece, bool)>,
}

/// The place `t` (0 to 4) on the sides of the box of the half sizes 1 about the origin.
fn on_box(t: f64) -> [f64; 2] {
    let t = t.rem_euclid(4.0);
    let x = 2.0 * t.fract() - 1.0;
    if t < 1.0 {
        [x, -1.0]
    } else if t < 2.0 {
        [1.0, x]
    } else if t < 3.0 {
        [-x, 1.0]
    } else {
        [-1.0, -x]
    }
}

/// The zero of `f` between `a` and `b`, where it has two signs.
fn root(f: impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> Option<f64> {
    let (mut fa, mut fb) = (f(a), f(b));
    if fa == 0.0 {
        return Some(a);
    }
    if fb == 0.0 {
        return Some(b);
    }
    let product = fa * fb;
    if product.is_nan() || product >= 0.0 {
        return None;
    }
    // regula falsi with halving where it is slow (Illinois), then bisection to the end
    for step in 0..200 {
        let middle = 0.5 * (a + b);
        if middle <= a.min(b) || middle >= a.max(b) {
            break;
        }
        let guess = b - fb * (b - a) / (fb - fa);
        let x = if step % 8 < 6 && guess > a.min(b) && guess < a.max(b) {
            guess
        } else {
            middle
        };
        let fx = f(x);
        if fx == 0.0 {
            return Some(x);
        }
        if fx * fb < 0.0 {
            (a, fa) = (b, fb);
        } else {
            fa *= 0.5;
        }
        (b, fb) = (x, fx);
        if (b - a).abs() <= 1e-15 * (a.abs() + b.abs()) {
            break;
        }
    }
    Some(if f(a).abs() < f(b).abs() { a } else { b })
}

impl Piece {
    fn new(field: &Field, zone: usize, shape: Shape, range: [f64; 2]) -> Option<Self> {
        let mut piece = Self {
            shape,
            zone,
            range,
            ends: [[0.0; 2]; 2],
        };
        piece.ends = [piece.solve(field, range[0])?, piece.solve(field, range[1])?];
        Some(piece)
    }

    /// The curve at `t` of [`Piece::range`].
    pub(super) fn at(&self, field: &Field, t: f64) -> Option<[f64; 2]> {
        if t == self.range[0] {
            Some(self.ends[0])
        } else if t == self.range[1] {
            Some(self.ends[1])
        } else {
            self.solve(field, t)
        }
    }

    fn solve(&self, field: &Field, t: f64) -> Option<[f64; 2]> {
        let field = field.zone(self.zone);
        match self.shape {
            Shape::Side { run, other } => Some(run.uv(t, other)),
            Shape::Graph {
                run,
                other: [lo, hi],
            } => {
                let f = |x: f64| field.off(run.uv(t, x));
                let x = root(f, lo, hi).or_else(|| {
                    // where the curve leaves through a side, that side is it to rounding
                    let x = if f(lo).abs() < f(hi).abs() { lo } else { hi };
                    (f(x).abs() < 1e-9).then_some(x)
                })?;
                Some(run.uv(t, x))
            }
            Shape::Branch { middle, half, from } => {
                let place = |w: f64| {
                    let [x, y] = on_box(w);
                    [middle[0] + x * half[0] * t, middle[1] + y * half[1] * t]
                };
                if t < 1e-6 {
                    return Some(middle);
                }
                let f = |w: f64| field.off(place(w));
                (1..=8)
                    .map(|i| f64::from(i) * 0.05)
                    .find(|d| f(from - d) * f(from + d) < 0.0)
                    .and_then(|d| root(f, from - d, from + d))
                    .map(place)
            }
        }
    }

    /// The surface at `t`, seen from the parameters toward `lean` (another value of the range),
    /// with the curve's direction as `t` grows.
    pub(super) fn here(
        &self,
        field: &Field,
        t: f64,
        lean: f64,
    ) -> Option<([f64; 2], Here, [f64; 2], Vec3)> {
        let field = field.zone(self.zone);
        let mut uv = self.at(field, t)?;
        let toward = self.at(field, lean)?;
        let mut here = field.here(uv, toward)?;
        // On a side that is a point the place along the side is rounding, and right beside it nearly
        // so: that and the way there are the parabola's through three places of the curve.
        let mut way = None;
        if here.course().is_none() && here.is_at_a_point() {
            let (a, b) = (
                self.at(field, t + (lean - t) * 0.25)?,
                self.at(field, t + (lean - t) * 0.5)?,
            );
            let by = |k: [f64; 3]| {
                let sum = |a: f64, b: f64, c: f64| k[0] * a + k[1] * b + k[2] * c;
                [sum(a[0], b[0], toward[0]), sum(a[1], b[1], toward[1])]
            };
            let end = by([8.0 / 3.0, -2.0, 1.0 / 3.0]);
            if here.along_u == Vec3::ZERO {
                uv[0] = end[0];
            } else {
                uv[1] = end[1];
            }
            here = field.here(uv, toward)?;
            let k = 1.0 / (lean - t);
            way = Some(by([-8.0 * k, 10.0 * k, -2.0 * k]));
        }
        let sign = if lean > t { 1.0 } else { -1.0 };
        let along = |d: [f64; 2]| {
            let v = here.along_u * d[0] + here.along_v * d[1];
            let len = v.length();
            (len > 0.0).then(|| ([d[0] / len, d[1] / len], v * (1.0 / len)))
        };
        if let Some(way) = way {
            let (duv, tangent) = along(way)?;
            return Some((uv, here, duv, tangent));
        }
        let straight = |to: [f64; 2]| along([(to[0] - uv[0]) * sign, (to[1] - uv[1]) * sign]);
        let (duv, tangent) = match self.shape {
            Shape::Side { run, .. } => along(run.uv(1.0, 0.0))?,
            Shape::Branch { middle, .. } if t < 1e-3 => {
                // the direction of the chords to nearer and nearer points, taken to the end
                let chord = |s: f64| {
                    let p = self.at(field, s)?;
                    along([p[0] - middle[0], p[1] - middle[1]])
                };
                let (far, near) = (chord(0.25)?, chord(0.125)?);
                along([2.0 * near.0[0] - far.0[0], 2.0 * near.0[1] - far.0[1]])?
            }
            _ => match here.course() {
                Some((duv, tangent)) => {
                    let toward = straight(toward)?;
                    if tangent.dot(toward.1) < 0.0 {
                        ([-duv[0], -duv[1]], tangent * -1.0)
                    } else {
                        (duv, tangent)
                    }
                }
                None => straight(toward)?,
            },
        };
        Some((uv, here, duv, tangent))
    }
}

/// What a search found.
#[derive(Clone, Debug, Default)]
pub(super) struct Found {
    pub chains: Vec<Chain>,
    /// Places where nothing could be proved.
    pub unclear: Vec<[f64; 2]>,
}

struct Search<'a> {
    kernel: &'a Kernel,
    field: &'a Field,
    zone: usize,
    whole: Rect,
    pieces: Vec<Piece>,
    unclear: Vec<[f64; 2]>,
}

/// Every curve of the angle on `rect`, the part `zone` of `field`; its sides that lie on it within
/// `tol` in space count as curves themselves.
pub(super) fn curves(
    kernel: &Kernel,
    field: &Field,
    (zone, rect): (usize, Rect),
    tol: f64,
) -> Result<Found> {
    let mut search = Search {
        kernel,
        field: field.zone(zone),
        zone,
        whole: rect,
        pieces: Vec::new(),
        unclear: Vec::new(),
    };
    let inner = search.sides(tol);
    let sides = std::mem::take(&mut search.pieces);
    search.part(inner)?;
    search.extend_to_sides(inner);
    let mut found = Found {
        chains: chains(&search.pieces, &rect, &mut search.unclear),
        unclear: search.unclear,
    };
    found.chains.extend(sides.into_iter().map(|p| Chain {
        pieces: vec![(p, true)],
    }));
    Ok(found)
}

impl Search<'_> {
    /// Takes the sides the curve runs along as pieces; the rectangle without them.
    fn sides(&mut self, tol: f64) -> Rect {
        const SAMPLES: usize = 32;
        let whole = self.whole;
        let mut inner = whole;
        for (run, side) in [(Run::U, 0), (Run::U, 1), (Run::V, 0), (Run::V, 1)] {
            let (range, others) = (run.range(&whole), run.other().range(&whole));
            let [out, away] = if side == 0 {
                others
            } else {
                [others[1], others[0]]
            };
            let mut farthest = 0.0_f64;
            let mut longest = 0.0_f64;
            let mut near = true;
            let on = (0..=SAMPLES).all(|i| {
                let t = range[0] + (range[1] - range[0]) * i as f64 / SAMPLES as f64;
                let uv = run.uv(t, out);
                let Some(here) = self.field.here(uv, run.uv(t, away)) else {
                    return false;
                };
                let along = match run {
                    Run::U => here.along_u,
                    Run::V => here.along_v,
                };
                longest = longest.max(along.length() * (range[1] - range[0]));
                let across = match run {
                    Run::U => here.off_v,
                    Run::V => here.off_u,
                };
                if across != 0.0 && here.off.abs() > 1e-9 {
                    farthest = farthest.max((here.off / across).abs());
                }
                let close = here.off.abs() <= 1e-4 && here.distance() <= tol;
                near &= close;
                close || here.off.abs() <= 1e-9
            });
            // An angle that hardly changes is close to the one asked for without reaching it: such a side
            // is no curve where it is proved to meet the angle at single points or nowhere.
            if !on || (!near && self.crossings(run, range, out).is_some()) {
                continue;
            }
            // begin where the angle is clear of the side's own
            let mut gap = f64::max(1e-7 * (away - out).abs(), 4.0 * farthest);
            let clear = loop {
                let x = out + gap * (away - out).signum();
                if self.crossings(run, range, x).is_some() {
                    break Some(x);
                }
                gap *= 8.0;
                if gap > 1e-2 * (away - out).abs() {
                    break None;
                }
            };
            let Some(x) = clear else { continue };
            match (run, side) {
                (Run::U, 0) => inner[2] = x,
                (Run::U, _) => inner[3] = x,
                (Run::V, 0) => inner[0] = x,
                (Run::V, _) => inner[1] = x,
            }
            // a side that is a point is no curve, but others may run into it
            if longest <= tol {
                continue;
            }
            self.pieces.push(Piece {
                shape: Shape::Side { run, other: out },
                zone: self.zone,
                range,
                ends: [run.uv(range[0], out), run.uv(range[1], out)],
            });
        }
        inner
    }

    /// Takes the curves that end on the sides of `inner` on to the whole's sides, along the way
    /// across: what lies between is thinner than any tolerance.
    fn extend_to_sides(&mut self, inner: Rect) {
        let whole = self.whole;
        let mut more = Vec::new();
        for (across, side) in [(Run::U, 0), (Run::U, 1), (Run::V, 0), (Run::V, 1)] {
            let (Some(&from), Some(&to)) = (
                across.range(&inner).get(side),
                across.range(&whole).get(side),
            ) else {
                continue;
            };
            if from == to {
                continue;
            }
            for piece in self.pieces.iter_mut().chain(&mut more) {
                let goes_across = matches!(piece.shape, Shape::Graph { run, .. } if run == across);
                for (t, end) in piece.range.iter_mut().zip(&mut piece.ends) {
                    let [at, along] = across.of(*end);
                    if at != from {
                        continue;
                    }
                    if goes_across {
                        (*t, *end) = (to, across.uv(to, along));
                    }
                }
            }
            let bare: Vec<f64> = (self.pieces.iter().chain(&more).flat_map(|p| p.ends))
                .map(|end| across.of(end))
                .filter(|[at, _]| *at == from)
                .map(|[_, along]| along)
                .collect();
            more.extend(
                bare.into_iter()
                    .filter_map(|x| self.across(across, [from, to], x)),
            );
        }
        self.pieces.append(&mut more);
    }

    /// The short piece from a curve's end on a side of the searched part to the whole's side.
    fn across(&self, run: Run, [from, to]: [f64; 2], x: f64) -> Option<Piece> {
        let [a, b] = run.other().range(&self.whole);
        let changes = |d: f64| {
            [0.0, 0.5, 0.9].iter().all(|k| {
                let off = |x: f64| self.field.off(run.uv(from + (to - from) * k, x));
                off((x - d).max(a)) * off((x + d).min(b)) < 0.0
            })
        };
        let d = [1e-6, 1e-5, 1e-4, 1e-3].map(|d| d * (b - a));
        let d = d.into_iter().find(|d| changes(*d))?;
        Some(Piece {
            shape: Shape::Graph {
                run,
                other: [(x - d).max(a), (x + d).min(b)],
            },
            zone: self.zone,
            range: [from, to],
            ends: [run.uv(from, x), run.uv(to, x)],
        })
    }

    fn part(&mut self, rect: Rect) -> Result<()> {
        let mut open = vec![(rect, 0_usize)];
        let mut made = 0;
        while let Some((r, depth)) = open.pop() {
            self.kernel.check_cancelled(OP)?;
            made += 1;
            if made > MOST_PARTS {
                self.unclear.push(middle(&r));
                self.unclear
                    .extend(open.iter().take(16).map(|(r, _)| middle(r)));
                break;
            }
            if self.field.side(&r).is_some() || self.graph(&r) {
                continue;
            }
            if depth >= CROSSING_FROM {
                if let Some(rest) = self.crossing(&r) {
                    open.extend(rest.into_iter().map(|r| (r, depth)));
                    continue;
                }
            }
            let small = |run: Run| {
                let ([a, b], [c, d]) = (run.range(&r), run.range(&self.whole));
                b - a <= SMALLEST * (d - c)
            };
            if small(Run::U) && small(Run::V) {
                self.unclear.push(middle(&r));
                if self.unclear.len() >= MOST_UNCLEAR {
                    break;
                }
                continue;
            }
            let [tu, tv] = self.field.turns(&r);
            let along_u = !small(Run::U) && (tu >= 0.5 * tv || small(Run::V));
            let along_v = !small(Run::V) && (tv >= 0.5 * tu || small(Run::U));
            let cut = |[a, b]: [f64; 2], yes: bool| {
                let m = a + (b - a) * CUT;
                if yes && m > a && m < b {
                    vec![[a, m], [m, b]]
                } else {
                    vec![[a, b]]
                }
            };
            let us = cut([r[0], r[1]], along_u);
            let vs = cut([r[2], r[3]], along_v);
            if us.len() * vs.len() == 1 {
                self.unclear.push(middle(&r));
                continue;
            }
            for u in &us {
                for v in &vs {
                    open.push(([u[0], u[1], v[0], v[1]], depth + 1));
                }
            }
        }
        Ok(())
    }

    /// Where the angle is met on the line whose `run` parameter goes over `range` and whose other
    /// one is `x`, in order; `None` where that could not be told.
    fn crossings(&self, run: Run, range: [f64; 2], x: f64) -> Option<Vec<f64>> {
        let mut found = Vec::new();
        let mut open = vec![(range, 0)];
        while let Some((t, depth)) = open.pop() {
            let line = run.rect(t, [x, x]);
            if self.field.side(&line).is_some() {
                continue;
            }
            if self.field.is_monotone(&line, run) {
                let f = |t: f64| self.field.off(run.uv(t, x));
                // an end that is a zero belongs to the part that begins there
                let (a, b) = (f(t[0]), f(t[1]));
                if a == 0.0 {
                    found.push(t[0]);
                } else if a * b < 0.0 {
                    found.push(root(f, t[0], t[1])?);
                } else if b == 0.0 && t[1] == range[1] {
                    found.push(t[1]);
                }
                continue;
            }
            let m = t[0] + (t[1] - t[0]) * CUT;
            if depth >= DEEPEST || m <= t[0] || m >= t[1] {
                return None;
            }
            open.push(([m, t[1]], depth + 1));
            open.push(([t[0], m], depth + 1));
        }
        found.dedup();
        Some(found)
    }

    /// Takes the curve on `r` where it is a graph over one parameter.
    fn graph(&mut self, r: &Rect) -> bool {
        let center = middle(r);
        let steep = self.field.here(center, center).map(|h| {
            [
                (h.off_u * (r[1] - r[0])).abs(),
                (h.off_v * (r[3] - r[2])).abs(),
            ]
        });
        // the parameter it changes least along runs
        let runs = match steep {
            Some([u, v]) if u > v => [Run::V, Run::U],
            _ => [Run::U, Run::V],
        };
        for run in runs {
            if !self.field.is_monotone(r, run.other()) {
                continue;
            }
            let (range, other) = (run.range(r), run.other().range(r));
            let (Some(low), Some(high)) = (
                self.crossings(run, range, other[0]),
                self.crossings(run, range, other[1]),
            ) else {
                continue;
            };
            let mut at: Vec<f64> = low.into_iter().chain(high).chain(range).collect();
            // and where the patch changes, as the curve may turn a corner there (a line that cannot
            // be told, as where the curve runs along it, only leaves the piece whole)
            let [us, vs] = self.field.breaks();
            let (own, across) = match run {
                Run::U => (us, vs),
                Run::V => (vs, us),
            };
            at.extend(own.iter().filter(|t| **t > range[0] && **t < range[1]));
            for x in across.iter().filter(|x| **x > other[0] && **x < other[1]) {
                at.extend(self.crossings(run, range, *x).into_iter().flatten());
            }
            at.sort_by(f64::total_cmp);
            // (a curve through a corner of the patches meets both its lines there, to rounding)
            let [a, b] = run.range(&self.whole);
            let near = f64::min(1e-2 * SAME * (b - a), 0.1 * (range[1] - range[0]));
            at.retain(|t| t - range[0] > near && range[1] - t > near);
            at.dedup_by(|b, a| *b - *a <= near);
            at.insert(0, range[0]);
            at.push(range[1]);
            let mut pieces = Vec::new();
            let whole = at.windows(2).all(|w| {
                let [a, b] = *w else { return true };
                let m = 0.5 * (a + b);
                let f = |x: f64| self.field.off(run.uv(m, x));
                let product = f(other[0]) * f(other[1]);
                if product.is_nan() || product >= 0.0 {
                    return true;
                }
                let piece = Piece::new(self.field, self.zone, Shape::Graph { run, other }, [a, b]);
                pieces.extend(piece);
                piece.is_some()
            });
            if whole {
                self.pieces.append(&mut pieces);
                return true;
            }
        }
        false
    }

    /// A point of `r` where branches cross, taken with the small box round it; the rest of `r`.
    fn crossing(&mut self, r: &Rect) -> Option<Vec<Rect>> {
        let c = self.still(r)?;
        let whole = self.whole;
        let mut half = [
            f64::min(BOX * (whole[1] - whole[0]), 0.4 * (r[1] - r[0])),
            f64::min(BOX * (whole[3] - whole[2]), 0.4 * (r[3] - r[2])),
        ];
        let room = [
            f64::min(c[0] - r[0], r[1] - c[0]),
            f64::min(c[1] - r[2], r[3] - c[1]),
        ];
        for (h, room) in half.iter_mut().zip(room) {
            *h = h.min(0.9 * room);
        }
        // a smaller box where the proof does not hold for this one
        let (k, mut branches) = loop {
            for (h, run) in half.iter().zip([Run::U, Run::V]) {
                let [a, b] = run.range(&whole);
                if *h < LEAST_BOX * (b - a) {
                    return None;
                }
            }
            if let Some(found) = self.boxed(c, half) {
                break found;
            }
            half = half.map(|h| 0.25 * h);
        };
        self.pieces.append(&mut branches);
        Some(
            [
                [r[0], k[0], r[2], r[3]],
                [k[1], r[1], r[2], r[3]],
                [k[0], k[1], r[2], k[2]],
                [k[0], k[1], k[3], r[3]],
            ]
            .into_iter()
            .filter(|r| r[0] < r[1] && r[2] < r[3])
            .collect(),
        )
    }

    /// The box of the half sizes `half` round the crossing `c` and its four branches, where nothing else
    /// is in it.
    fn boxed(&self, c: [f64; 2], half: [f64; 2]) -> Option<(Rect, Vec<Piece>)> {
        let k = [
            c[0] - half[0],
            c[0] + half[0],
            c[1] - half[1],
            c[1] + half[1],
        ];
        if !self.field.is_a_crossing(&k, c) {
            return None;
        }
        // the four sides, in the order `on_box` goes round
        let mut places = Vec::new();
        for (side, run, x, forward) in [
            (0.0, Run::U, k[2], true),
            (1.0, Run::V, k[1], true),
            (2.0, Run::U, k[3], false),
            (3.0, Run::V, k[0], false),
        ] {
            let [a, b] = run.range(&k);
            for t in self.crossings(run, [a, b], x)? {
                let part = (t - a) / (b - a);
                places.push(side + if forward { part } else { 1.0 - part });
            }
        }
        places.sort_by(f64::total_cmp);
        let &[w0, w1, w2, w3] = places.as_slice() else {
            return None;
        };
        // on smaller boxes too, four changes of sign: the branches meet
        for size in [1.0, 0.5, 0.25] {
            const ROUND: usize = 96;
            let off = |i: usize| {
                let [x, y] = on_box(4.0 * (i as f64 + 0.31) / ROUND as f64);
                self.field
                    .off([c[0] + x * half[0] * size, c[1] + y * half[1] * size])
            };
            if (0..ROUND).filter(|&i| off(i) * off(i + 1) < 0.0).count() != 4 {
                return None;
            }
        }
        let mut branches = Vec::new();
        for from in [w0, w1, w2, w3] {
            let shape = Shape::Branch {
                middle: c,
                half,
                from,
            };
            branches.push(Piece::new(self.field, self.zone, shape, [0.0, 1.0])?);
        }
        Some((k, branches))
    }

    /// A point inside `r` where the angle is reached and changes in no direction.
    fn still(&self, r: &Rect) -> Option<[f64; 2]> {
        let size = [r[1] - r[0], r[3] - r[2]];
        let mut at = middle(r);
        for _ in 0..30 {
            let h = [1e-4 * size[0], 1e-4 * size[1]];
            let slope = |u: f64, v: f64| {
                let uv = [at[0] + u, at[1] + v];
                self.field
                    .here(uv, uv)
                    .map(|here| [here.off_u * size[0], here.off_v * size[1]])
            };
            let [gu, gv] = slope(0.0, 0.0)?;
            let (a, b) = (slope(-h[0], 0.0)?, slope(h[0], 0.0)?);
            let (c, d) = (slope(0.0, -h[1])?, slope(0.0, h[1])?);
            let k = 1.0 / 2e-4;
            let (uu, vu) = ((b[0] - a[0]) * k, (b[1] - a[1]) * k);
            let (uv, vv) = ((d[0] - c[0]) * k, (d[1] - c[1]) * k);
            let det = uu * vv - uv * vu;
            // branches cross only where the angle rises one way and falls another
            if det.is_nan() || det >= 0.0 {
                return None;
            }
            let step = [(uv * gv - vv * gu) / det, (vu * gu - uu * gv) / det];
            let far = step[0].abs().max(step[1].abs());
            let k = if far > 0.5 { 0.5 / far } else { 1.0 };
            at = [at[0] + step[0] * size[0] * k, at[1] + step[1] * size[1] * k];
            if !(at[0] > r[0] && at[0] < r[1] && at[1] > r[2] && at[1] < r[3]) {
                return None;
            }
            if far < 1e-12 {
                break;
            }
        }
        (self.field.off(at).abs() <= CROSSING).then_some(at)
    }
}

fn middle(r: &Rect) -> [f64; 2] {
    [0.5 * (r[0] + r[1]), 0.5 * (r[2] + r[3])]
}

/// The pieces joined at their ends into chains. An end inside `whole` that no other goes on from is
/// unclear.
fn chains(pieces: &[Piece], whole: &Rect, unclear: &mut Vec<[f64; 2]>) -> Vec<Chain> {
    let size = [whole[1] - whole[0], whole[3] - whole[2]];
    let apart =
        |a: [f64; 2], b: [f64; 2]| det::hypot((a[0] - b[0]) / size[0], (a[1] - b[1]) / size[1]);
    // each end (piece, 0 or 1) and the one it goes on to
    let ends: Vec<(usize, usize, [f64; 2])> = (pieces.iter().enumerate())
        .flat_map(|(i, p)| [(i, 0, p.ends[0]), (i, 1, p.ends[1])])
        .collect();
    let mut next: Vec<[Option<(usize, usize)>; 2]> = vec![[None; 2]; pieces.len()];
    let mut link = |a: (usize, usize), b: (usize, usize)| {
        for (from, to) in [(a, b), (b, a)] {
            if let Some(slot) = next.get_mut(from.0).and_then(|n| n.get_mut(from.1)) {
                *slot = Some(to);
            }
        }
    };
    // a crossing's branches go straight on: the first with the third, the second with the fourth
    let mut crossing: Vec<usize> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        if matches!(p.shape, Shape::Branch { .. }) {
            crossing.push(i);
            if let &[a, b, c, d] = crossing.as_slice() {
                link((a, 0), (c, 0));
                link((b, 0), (d, 0));
                crossing.clear();
            }
        }
    }
    // the ends by place, so that each is compared with its neighbours only
    let is_middle = |i: usize, e: usize| {
        e == 0
            && pieces
                .get(i)
                .is_some_and(|p| matches!(p.shape, Shape::Branch { .. }))
    };
    let mut sorted: Vec<_> = ends.iter().filter(|e| !is_middle(e.0, e.1)).collect();
    sorted.sort_by(|a, b| a.2[0].total_cmp(&b.2[0]));
    let mut pairs = Vec::new();
    for (k, a) in sorted.iter().enumerate() {
        for b in sorted.iter().skip(k + 1) {
            if b.2[0] - a.2[0] > SAME * size[0] {
                break;
            }
            let d = apart(a.2, b.2);
            if d <= SAME && (a.0 != b.0 || pieces.len() == 1) {
                pairs.push((d, (a.0, a.1), (b.0, b.1)));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut taken = std::collections::BTreeSet::new();
    for (_, a, b) in pairs {
        if !taken.contains(&a) && !taken.contains(&b) {
            taken.insert(a);
            taken.insert(b);
            link(a, b);
        }
    }
    for e in sorted {
        let on_side = [(e.2[0], whole[0], whole[1]), (e.2[1], whole[2], whole[3])]
            .iter()
            .any(|(x, a, b)| (x - a).abs() <= SAME * (b - a) || (x - b).abs() <= SAME * (b - a));
        if !taken.contains(&(e.0, e.1)) && !on_side {
            unclear.push(e.2);
        }
    }
    let goes_on = |i: usize, e: usize| next.get(i).and_then(|n| n.get(e).copied().flatten());
    let mut done = vec![false; pieces.len()];
    let mut out = Vec::new();
    // from the open ends first, then the closed ones from anywhere
    let starts = (0..pieces.len()).flat_map(|i| [(i, 0), (i, 1)]);
    let open: Vec<_> = starts
        .filter(|(i, e)| goes_on(*i, *e).is_none())
        .chain((0..pieces.len()).map(|i| (i, 0)))
        .collect();
    for (first, entry) in open {
        if done.get(first).copied().unwrap_or(true) {
            continue;
        }
        let mut chain = Vec::new();
        let (mut i, mut e) = (first, entry);
        while let (Some(p), Some(d)) = (pieces.get(i), done.get_mut(i)) {
            if *d {
                break;
            }
            *d = true;
            chain.push((*p, e == 0));
            let Some((j, f)) = goes_on(i, 1 - e) else {
                break;
            };
            (i, e) = (j, f);
        }
        out.push(Chain { pieces: chain });
    }
    out
}
