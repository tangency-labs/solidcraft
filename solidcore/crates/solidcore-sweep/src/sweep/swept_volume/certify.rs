//! Whether loops bound the region a polygon sweeps in its plane, shown by bounds and not by
//! samples: an independent check of a finished region, whatever built it.
//!
//! Write `S` for what the polygon sweeps, `R` for the region the loops bound and `d` for the
//! distance they may differ by along the loops ([`Limits::near`]). Every point of `S`'s
//! boundary is a *candidate*: on the polygon where it starts or ends or where the motion's
//! velocity jumps, on a corner's path, or a
//! point an edge passes while its velocity there runs along the edge (`e × v = 0`); at any
//! other point of an edge the sweep is one-to-one about it, so the point is inside `S`. What
//! is checked:
//!
//! 1. every candidate lies within `d` of a loop, or in `R` and inside `S`: some instant of the
//!    motion carries the polygon over the whole of a disc it lies in. The candidates are taken
//!    a cell at a time (a stretch of the motion by a stretch of an edge), each cell's held in a
//!    box by bounds on the motion's speed and acceleration, and a cell is halved until one of
//!    the two is shown;
//! 2. the plane without what lies within `d` of the loops falls into parts, each wholly in `S` or
//!    wholly out of it by 1. Every one of them runs along some loop at the distance `d`, so that
//!    line is followed along both sides of every loop, and of each part it enters one point is
//!    shown covered, where the part is in `R`, or never covered (its distance from the polygon
//!    cannot shrink faster than the motion's speed), where it is not ([`Check::side`]). A stretch
//!    of the line that is neither shown free of the loops nor shown to lie within `d` of them is
//!    halved until it is; none is passed over;
//! 3. each loop runs on without a gap and over no part of itself again, and lies along the swept
//!    region's boundary also where it runs close to itself or another, with no room beside it
//!    for a point of 2: every chord starts, and there at least every [`TIP`] a point of it lies,
//!    within reach of the region ([`STRAY`]), no chord starts where an instant covers deeper than
//!    that, and a point between the two runs is shown never covered at least every [`TIP`]. So a
//!    fin or a slit thinner than `d` is not passed for the end of a hole.
//!
//! By 1 and 2 `R` and `S` are the same but within `d` of the loops' chords, `9/8 d` of the loops.
//! By 3 the loops nowhere stray from `S`'s boundary but for a slit into `R` thinner than `2 d` and
//! no deeper than about `4 d`. A hole of any size that `R` lacks has a boundary of candidates no
//! instant covers, and is not passed.
//!
//! What is let be: candidates not shown either way that lie together within [`Limits::speck`]
//! (a point the motion turns the polygon's own edge about is on that edge throughout, never
//! inside it), and those that two instants cover the surroundings of between them, but for a strip
//! under a fraction of a speck wide ([`SEAM`]: two passes that just touch). A hole they bound is no
//! larger, or no wider, than that.
//!
//! A slit into `R` thinner than `2 d` passes, so [`left_inside`] takes the candidates of 1 once
//! more at a smaller `d`, to say where the loops may have closed one.
//!
//! Rounding is allowed for: a point carried back by the motion is taken to be off by
//! [`ROUNDINGS`] roundings of the largest number the motion is given by, and a motion so far from
//! the origin that this is not small against a speck is not looked at.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::arrange::{cross2, len2, signed_depth, sub2};
use super::planar::{after, Flat, Seg, P2};
use crate::math::det;

/// The distances the check is made to.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    /// How far the loops may lie from the swept region's boundary.
    pub near: f64,
    /// The size across of a cluster of candidates that may be left not shown.
    pub speck: f64,
}

/// The loops' chords' distance from their curves, as a fraction of [`Limits::near`].
const FLAT: f64 = 0.125;
/// Chords in one box of the index, and boxes in one of the level above.
const BUNCH: usize = 8;
/// The motion's instants a covering is looked for at, at the least, and at the least for each
/// interval.
const LEAST_PLACES: usize = 512;
const PLACES_PER_INTERVAL: usize = 16;
/// The best of them refined.
const REFINED: usize = 12;
/// The golden section, and its steps.
const GOLD: f64 = 0.618_033_988_749_894_9;
const GOLDEN: usize = 40;
/// The most a strip between two passes that touch may be wide, as a fraction of a speck.
const SEAM: f64 = 0.25;
/// The most a strip an edge slides along itself in may be wide, as a fraction of a speck.
const ASIDE: f64 = 0.01;
/// The most chords a segment is laid along before it is halved instead.
const MOST_ALONG: usize = 64;
/// The most a loop's pieces may miss each other by at a join, as a fraction of a speck.
const JOIN: f64 = 0.1;
/// How far from the swept region's boundary a loop's chord may be shown to start, as a multiple
/// of the distance allowed.
const STRAY: f64 = 1.2;
/// How far along a loop that runs close to itself or another nothing need be shown beside it, as
/// a multiple of the distance allowed: the tip of a hole narrows to nothing.
const TIP: f64 = 8.0;
/// The line beside a loop that its parts are looked for on runs [`Limits::near`] from it. In
/// that measure: how far from every chord a piece of it is free (further than any candidate not
/// shown lies from one), how near to them it is taken up, how short a piece is told by its middle,
/// and the steps, in radians, it goes round a corner in.
const FREE: f64 = 0.9;
const TAKEN: f64 = 0.97;
const LEAST_BESIDE: f64 = 0.1;
const ROUND: f64 = 0.1;
/// The most places looked at along such stretches, and the most stretches on one side.
const MOST_BESIDE: usize = 20_000;
/// Roundings of the motion's largest number a point carried back by it is off by, at the most.
const ROUNDINGS: f64 = 16.0;
/// The most that may come to, as a fraction of a speck.
const LOST: f64 = 0.25;
/// The most cells looked at before the region is refused.
const MOST_CELLS: usize = 2_000_000;
/// The work of a cell, beside the places looked at, in edges the polygon's depth is taken to.
const CELL_WORK: usize = 16;
/// The most instants a point is shown never covered by.
const MOST_INSTANTS: usize = 4_000_000;
/// The most candidates left not shown.
const MOST_UNSHOWN: usize = 4096;

/// The polygon's place at one instant: turned about its middle `from` by the angle of cosine `c`
/// and sine `s`, the middle then at `to`. So a polygon far from the origin loses no digits: the
/// turn is read off two points of it as far apart as it is wide, and has only its own width for
/// a lever.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    c: f64,
    s: f64,
    from: P2,
    to: P2,
}

impl Place {
    /// The place at `t` of a polygon within `reach` of `from`.
    fn of(flat: &Flat<'_>, (from, reach): (P2, f64), t: f64) -> Place {
        let to = flat.at(from, t);
        let aside = [from[0] + if reach > 0.0 { reach } else { 1.0 }, from[1]];
        let x = sub2(flat.at(aside, t), to);
        let wide = aside[0] - from[0];
        Place {
            c: x[0] / wide,
            s: x[1] / wide,
            from,
            to,
        }
    }
    fn back(&self, q: P2) -> P2 {
        let d = sub2(q, self.to);
        [
            self.from[0] + self.c * d[0] + self.s * d[1],
            self.from[1] + self.c * d[1] - self.s * d[0],
        ]
    }
}

fn mid2(a: P2, b: P2) -> P2 {
    [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])]
}

fn lerp2(a: P2, b: P2, s: f64) -> P2 {
    [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]
}

/// The distance from `p` to the segment `a b`.
fn to_segment(p: P2, [a, b]: [P2; 2]) -> f64 {
    let e = sub2(b, a);
    let l2 = e[0] * e[0] + e[1] * e[1];
    let s = if l2 > 0.0 {
        (((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    len2(sub2(p, lerp2(a, b, s)))
}

/// The distance from `p` to the box `lo`–`hi` (none inside it).
fn to_box(p: P2, [lo, hi]: [P2; 2]) -> f64 {
    let d = |k: usize| -> f64 {
        match (p.get(k), lo.get(k), hi.get(k)) {
            (Some(p), Some(l), Some(h)) => (l - p).max(p - h).max(0.0),
            _ => 0.0,
        }
    };
    len2([d(0), d(1)])
}

/// The loops as chords, each within [`FLAT`] of the distance allowed of its curve, in boxes of
/// [`BUNCH`], those in boxes of as many, and so on up to one.
struct Outline {
    /// Each loop's chords' range.
    loops: Vec<core::ops::Range<usize>>,
    chords: Vec<[P2; 2]>,
    /// The boxes, the chords' own first.
    levels: Vec<Vec<[P2; 2]>>,
}

impl Outline {
    /// `None` where a loop's piece starts further than `join` from where the last one ends: a
    /// piece is missing there, or taken twice.
    fn of(loops: &[Vec<Seg>], within: f64, join: f64) -> Option<Outline> {
        let mut out = Outline {
            loops: Vec::new(),
            chords: Vec::new(),
            levels: Vec::new(),
        };
        for lp in loops {
            let from = out.chords.len();
            for s in lp {
                match *s {
                    Seg::Line(a, b) => out.chords.push([a, b]),
                    Seg::Cubic(c) => flattened(&c, within, &mut out.chords)?,
                }
            }
            // each chord starts where the last ends, the loops' joins closed
            let n = out.chords.len() - from;
            for k in 0..n {
                let start = out.chords.get(from + after(k, n))?[0];
                let gap = len2(sub2(start, out.chords.get(from + k)?[1]));
                if gap.is_nan() || gap > join {
                    return None;
                }
                out.chords.get_mut(from + k)?[1] = start;
            }
            out.loops.push(from..out.chords.len());
        }
        let mut level: Vec<[P2; 2]> = bunches(&out.chords);
        while level.len() > 1 {
            let above = bunches(&level);
            out.levels.push(level);
            level = above;
        }
        out.levels.push(level);
        Some(out)
    }

    /// Every chord, with its place in the outline, in a box `open` lets in at every level.
    fn visit(&self, open: &mut dyn FnMut([P2; 2]) -> bool, each: &mut dyn FnMut(usize, [P2; 2])) {
        let top = self.levels.len();
        let mut todo = vec![(top, 0usize)];
        while let Some((above, k)) = todo.pop() {
            // the children of box `k` of the level `above`
            let (from, to) = (k * BUNCH, (k + 1) * BUNCH);
            let Some(level) = above.checked_sub(1) else {
                for i in from..to.min(self.chords.len()) {
                    if let Some(c) = self.chords.get(i) {
                        each(i, *c);
                    }
                }
                continue;
            };
            let Some(boxes) = self.levels.get(level) else {
                continue;
            };
            for i in from..to.min(boxes.len()) {
                if boxes.get(i).is_some_and(|b| open(*b)) {
                    todo.push((level, i));
                }
            }
        }
    }

    /// How far `p` is from the loops, or `most` if that is less.
    fn clearance(&self, p: P2, most: f64) -> f64 {
        let best = core::cell::Cell::new(most);
        self.visit(&mut |b| to_box(p, b) < best.get(), &mut |_, c| {
            best.set(best.get().min(to_segment(p, c)));
        });
        best.get()
    }

    /// Whether chords have all of `z` within `reach` between them. The part of `z` near a chord is
    /// one stretch, the distance to a segment being convex: one whose two ends are within `reach`
    /// is, all of it. Each chord is asked about the stretch beside it, or a little past its ends.
    fn along(&self, z: [P2; 2], reach: f64) -> bool {
        let lo = [z[0][0].min(z[1][0]), z[0][1].min(z[1][1])];
        let hi = [z[0][0].max(z[1][0]), z[0][1].max(z[1][1])];
        let mut near: Vec<(f64, f64)> = Vec::new();
        let many = core::cell::Cell::new(false);
        self.visit(
            &mut |[l, h]| {
                !many.get()
                    && (0..2).all(|k| match (lo.get(k), hi.get(k), l.get(k), h.get(k)) {
                        (Some(a), Some(b), Some(l), Some(h)) => *l <= b + reach && *h >= a - reach,
                        _ => false,
                    })
            },
            &mut |_, c| {
                let e = sub2(c[1], c[0]);
                let l = len2(e);
                let place = |p: P2| {
                    let d = sub2(p, c[0]);
                    if l > 0.0 {
                        (d[0] * e[0] + d[1] * e[1]) / l
                    } else {
                        0.0
                    }
                };
                // the stretch of `z` whose places along the chord are on it
                let (x0, x1) = (place(z[0]), place(z[1]));
                let (from, to) = (-0.5 * reach, l + 0.5 * reach);
                let (mut s0, mut s1) = (0.0f64, 1.0f64);
                if x0 == x1 {
                    if x0 < from || x0 > to {
                        return;
                    }
                } else {
                    let (a, b) = ((from - x0) / (x1 - x0), (to - x0) / (x1 - x0));
                    s0 = s0.max(a.min(b));
                    s1 = s1.min(a.max(b));
                }
                if s0 <= s1
                    && to_segment(lerp2(z[0], z[1], s0), c) <= reach
                    && to_segment(lerp2(z[0], z[1], s1), c) <= reach
                {
                    near.push((s0, s1));
                    many.set(near.len() >= MOST_ALONG);
                }
            },
        );
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut to = 0.0f64;
        for (s0, s1) in near {
            if s0 > to {
                return false;
            }
            to = to.max(s1);
        }
        to >= 1.0
    }

    /// Whether no chord comes within `reach` of `z`.
    fn free(&self, z: [P2; 2], reach: f64) -> bool {
        let q = mid2(z[0], z[1]);
        let half = 0.5 * len2(sub2(z[1], z[0]));
        let free = core::cell::Cell::new(true);
        self.visit(
            &mut |b| free.get() && to_box(q, b) <= reach + half,
            &mut |_, c| free.set(free.get() && apart(z, c) > reach),
        );
        free.get()
    }

    /// The loops' winding number about `p`.
    fn winding(&self, p: P2) -> i32 {
        let mut n = 0;
        self.visit(
            &mut |[lo, hi]| p[1] >= lo[1] && p[1] <= hi[1] && p[0] <= hi[0],
            &mut |_, [a, e]| {
                let side = cross2(sub2(e, a), sub2(p, a));
                if a[1] <= p[1] {
                    if e[1] > p[1] && side > 0.0 {
                        n += 1;
                    }
                } else if e[1] <= p[1] && side < 0.0 {
                    n -= 1;
                }
            },
        );
        n
    }
}

/// How far one loop's chords are from its curves, as a fraction of its size, where loops are
/// put one in another.
const ALONE: f64 = 1e-6;

/// One loop on its own, as chords.
pub(super) struct Alone {
    outline: Outline,
    /// How far the chords may be from the loop.
    within: f64,
}

impl Alone {
    pub(super) fn of(lp: &[Seg]) -> Option<Alone> {
        let ends: Vec<[P2; 2]> = lp
            .iter()
            .map(|s| match *s {
                Seg::Line(a, b) => [a, b],
                Seg::Cubic(c) => [c[0], c[3]],
            })
            .collect();
        let [lo, hi] = around(&ends);
        let within = ALONE * len2(sub2(hi, lo));
        let outline = Outline::of(&[lp.to_vec()], within, within)?;
        Some(Alone { outline, within })
    }

    /// The area in the loop, less than nothing for one that runs clockwise: about its own first
    /// point, so a small loop far from the origin keeps its digits.
    pub(super) fn area(&self) -> f64 {
        let Some(&[from, _]) = self.outline.chords.first() else {
            return 0.0;
        };
        self.outline
            .chords
            .iter()
            .map(|c| 0.5 * cross2(sub2(c[0], from), sub2(c[1], from)))
            .sum()
    }

    /// Whether the loop goes round `p`.
    #[cfg(test)]
    pub(super) fn around(&self, p: P2) -> bool {
        self.outline.winding(p) != 0
    }

    /// Whether `other`, which does not cross this loop, lies in it: by the winding about the
    /// point of `other` furthest from it. `None` where that is no further than the chords may
    /// be from the loop.
    pub(super) fn holds(&self, other: &Alone) -> Option<bool> {
        let (q, clear) = other
            .outline
            .chords
            .iter()
            .map(|c| (c[0], self.outline.clearance(c[0], f64::INFINITY)))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        (clear > self.within).then(|| self.outline.winding(q) != 0)
    }
}

/// The box about each [`BUNCH`] of `boxes` in turn, the last of what is left.
fn bunches(boxes: &[[P2; 2]]) -> Vec<[P2; 2]> {
    let mut out = Vec::new();
    let mut rest = boxes;
    while !rest.is_empty() {
        let (bunch, after) = rest.split_at_checked(BUNCH).unwrap_or((rest, &[]));
        out.push(around(bunch));
        rest = after;
    }
    out
}

/// The box that holds every one of `parts`' corners.
fn around(parts: &[[P2; 2]]) -> [P2; 2] {
    let mut b = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for p in parts.iter().flatten() {
        b[0] = [b[0][0].min(p[0]), b[0][1].min(p[1])];
        b[1] = [b[1][0].max(p[0]), b[1][1].max(p[1])];
    }
    b
}

/// `c` as chords within `within` of it: a cubic's distance from its chord is at most
/// `√3 / 18` (under 0.1) of `6 max |second difference|`, halved until that is.
fn flattened(c: &[P2; 4], within: f64, out: &mut Vec<[P2; 2]>) -> Option<()> {
    let mut todo = vec![(*c, 0usize)];
    while let Some(([p0, p1, p2, p3], depth)) = todo.pop() {
        let bend = |a: P2, b: P2, c: P2| len2([a[0] - 2.0 * b[0] + c[0], a[1] - 2.0 * b[1] + c[1]]);
        // |c″| ≤ 6 max, and the distance from the chord ≤ max |c″| / 8
        if 0.75 * bend(p0, p1, p2).max(bend(p1, p2, p3)) <= within {
            out.push([p0, p3]);
            continue;
        }
        if depth > 40 {
            return None;
        }
        let (a, b, d) = (mid2(p0, p1), mid2(p1, p2), mid2(p2, p3));
        let (e, f) = (mid2(a, b), mid2(b, d));
        let m = mid2(e, f);
        todo.push(([m, f, d, p3], depth + 1));
        todo.push(([p0, a, e, m], depth + 1));
    }
    Some(())
}

/// The places the polygon is looked for at, and where it was last found.
pub(super) struct Cover<'a> {
    flat: &'a Flat<'a>,
    polygon: &'a [P2],
    /// A disc that holds the polygon.
    about: (P2, f64),
    /// How far rounding may put a point carried back by the motion from where it is.
    rounding: f64,
    /// Its places at instants from 0 to 1, in order.
    places: Vec<(f64, Place)>,
    /// The most any of its points moves by over the whole motion, were it all at its fastest.
    rate: f64,
    hints: [f64; 4],
}

impl<'a> Cover<'a> {
    /// The places of `polygon` under the motion `grid` cuts from 0 to 1.
    pub(super) fn of(flat: &'a Flat<'a>, polygon: &'a [P2], grid: &[f64]) -> Cover<'a> {
        let mut middle = [0.0; 2];
        for p in polygon {
            #[allow(clippy::cast_precision_loss)] // a small count
            let n = polygon.len() as f64;
            middle = [middle[0] + p[0] / n, middle[1] + p[1] / n];
        }
        let reach = polygon
            .iter()
            .map(|p| len2(sub2(*p, middle)))
            .fold(0.0, f64::max);
        let about = (middle, reach * (1.0 + 1e-12));
        // every interval alike, however short
        let mut each = PLACES_PER_INTERVAL;
        while grid.len().max(2).saturating_sub(1).saturating_mul(each) < LEAST_PLACES {
            each += 1;
        }
        let mut places = vec![(0.0, Place::of(flat, about, 0.0))];
        for w in grid.windows(2) {
            if let (Some(&a), Some(&b)) = (w.first(), w.get(1)) {
                #[allow(clippy::cast_precision_loss)] // small counts
                let at = |k: usize| a + (b - a) * (k as f64 / each as f64);
                places.extend((1..=each).map(|k| (at(k), Place::of(flat, about, at(k)))));
            }
        }
        Cover {
            flat,
            polygon,
            about,
            places,
            rounding: ROUNDINGS * f64::EPSILON * (flat.largest() + len2(middle) + reach),
            rate: grid
                .windows(2)
                .filter_map(|w| Some(flat.bounds(middle, reach, *w.first()?, *w.get(1)?).speed))
                .fold(0.0, f64::max),
            hints: [0.0, 1.0, 0.25, 0.75],
        }
    }

    fn depth(&self, place: &Place, q: P2) -> f64 {
        self.flat.spend(self.polygon.len());
        signed_depth(self.polygon, place.back(q))
    }

    /// Whether rounding may put a point too far off for anything within `speck` to be told.
    pub(super) fn is_lost(&self, speck: f64) -> bool {
        self.rounding.is_nan() || self.rounding > LOST * speck
    }

    /// [`Flat::spend`].
    pub(super) fn spend(&self, work: usize) -> bool {
        self.flat.spend(work)
    }

    fn instant(&self, k: usize) -> f64 {
        self.places.get(k).map_or(1.0, |p| p.0)
    }

    /// Whether some instant is found at which the polygon covers the disc of radius `r` about
    /// `q`. Found, it is so; not found, nothing is known.
    pub(super) fn covers(&mut self, q: P2, r: f64) -> bool {
        for t in self.hints {
            if self.depth(&Place::of(self.flat, self.about, t), q) > r {
                return true;
            }
        }
        let Some(depths) = self.depths(q) else {
            return false;
        };
        let mut found = None;
        for (k, d) in depths.iter().enumerate() {
            if *d > r {
                found = Some(self.instant(k));
                break;
            }
        }
        if found.is_none() {
            let peaks = self.peaks(&depths);
            found = peaks
                .iter()
                .take(REFINED)
                .copied()
                // none deeper than the motion can make it
                .filter(|&(d, [lo, hi])| d + self.rate * (hi - lo) > r)
                .find_map(|(_, ends)| self.peak(q, r, ends));
        }
        let Some(t) = found else {
            return false;
        };
        let mut newer = t;
        for hint in &mut self.hints {
            newer = core::mem::replace(hint, newer);
        }
        true
    }

    /// The depth of `q` at each of the places; `None` once to stop.
    fn depths(&self, q: P2) -> Option<Vec<f64>> {
        let depths = self.places.iter().map(|(_, p)| self.depth(p, q)).collect();
        (!self.flat.halted()).then_some(depths)
    }

    /// Where among the places `depths` is at a peak: how deep, and the instants either side.
    fn peaks(&self, depths: &[f64]) -> Vec<(f64, [f64; 2])> {
        // the instants deeper than those either side, the deepest first; a run of them alike
        // (an edge that slides along itself) is one, looked at outward
        // from both its ends: within it the golden section would be led by rounding
        let alike = 1e-12 * self.about.1;
        let at = |k: usize| depths.get(k).copied().unwrap_or(f64::NEG_INFINITY);
        let mut peaks: Vec<(f64, [usize; 2])> = Vec::new();
        let mut k = 0;
        while k < depths.len() {
            let first = k;
            while at(k + 1) >= at(k) - alike && at(k + 1) <= at(k) + alike {
                k += 1;
            }
            if (first == 0 || at(first - 1) < at(first)) && at(k + 1) < at(k) {
                // so is a break of the motion: up to it an edge may slide along itself for less than
                // a place, and only then turn
                let breaks = self.flat.breaks().contains(&self.instant(k));
                if k == first && !breaks {
                    peaks.push((at(k), [k.saturating_sub(1), k + 1]));
                } else {
                    peaks.push((at(first), [first.saturating_sub(1), first]));
                    peaks.push((at(k), [k, k + 1]));
                }
            }
            k += 1;
        }
        peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
        peaks
            .into_iter()
            .map(|(d, ks)| (d, ks.map(|k| self.instant(k))))
            .collect()
    }

    /// Whether two instants are found that cover all of the disc of radius `r` about `q` but for
    /// a strip between them no wider than `wide`: at each only one side of the polygon runs
    /// through the disc ([`Cover::facing`]), and the two face each other. So two passes that just
    /// touch are no slit.
    fn seamed(&self, q: P2, r: f64, wide: f64) -> bool {
        let Some(depths) = self.depths(q) else {
            return false;
        };
        let near: Vec<[f64; 2]> = self
            .peaks(&depths)
            .into_iter()
            .take(REFINED)
            .filter(|&(d, [lo, hi])| d + self.rate * (hi - lo) > -wide - r)
            .map(|(_, ends)| ends)
            .collect();
        let mut sides: Vec<(f64, P2)> = Vec::new();
        for ends in near.iter().filter(|_| near.len() > 1) {
            let t = self.deepest(q, *ends, 0.1 * (r + wide) / self.rate);
            // where it is deepest a corner may be as near: a little before or after it is not
            let step = (r + wide) / self.rate;
            for aside in [0.0, 4.0, 16.0, 64.0, 256.0] {
                for t in [t - aside * step, t + aside * step] {
                    if (0.0..=1.0).contains(&t) {
                        sides.extend(self.facing(q, r + wide, t));
                    }
                }
            }
        }
        sides.iter().any(|&(d, n)| {
            sides.iter().any(|&(e, m)| {
                let apart = n[0] * m[0] + n[1] * m[1];
                apart < 0.0 && -(d + e) + 2.0 * r * cross2(n, m).abs() + 2.0 * self.rounding <= wide
            })
        })
    }

    /// Where at `t` one side of the polygon, and no corner, comes within `r` of `q`: how deep `q`
    /// is in the polygon and the way out of it there.
    fn facing(&self, q: P2, r: f64, t: f64) -> Option<(f64, P2)> {
        let place = Place::of(self.flat, self.about, t);
        let p = place.back(q);
        let n = self.polygon.len();
        let mut only: Option<P2> = None;
        for (i, &a) in self.polygon.iter().enumerate() {
            let &b = self.polygon.get(after(i, n))?;
            if to_segment(p, [a, b]) > r {
                continue;
            }
            let e = sub2(b, a);
            let l = len2(e);
            let along = ((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / l;
            if only.is_some() || along <= r || along >= l - r {
                return None;
            }
            only = Some([e[1] / l, -e[0] / l]);
        }
        let out = only?;
        // a polygon given clockwise has its inside on the other hand
        let within = [p[0] - 2.0 * out[0] * r, p[1] - 2.0 * out[1] * r];
        let [x, y] = if signed_depth(self.polygon, within) > 0.0 {
            out
        } else {
            [-out[0], -out[1]]
        };
        Some((
            signed_depth(self.polygon, p),
            [place.c * x - place.s * y, place.s * x + place.c * y],
        ))
    }

    /// The instant in `[lo, hi]` it is deepest at, by golden section, to within `close`.
    fn deepest(&self, q: P2, [mut lo, mut hi]: [f64; 2], close: f64) -> f64 {
        let depth = |t: f64| self.depth(&Place::of(self.flat, self.about, t), q);
        let mut best = (depth(lo), lo);
        let mut take = |t: f64| {
            let d = depth(t);
            if d > best.0 {
                best = (d, t);
            }
            d
        };
        take(hi);
        for _ in 0..GOLDEN {
            if hi - lo <= close {
                break;
            }
            let (x1, x2) = (hi - GOLD * (hi - lo), lo + GOLD * (hi - lo));
            if take(x1) > take(x2) {
                hi = x2;
            } else {
                lo = x1;
            }
        }
        best.1
    }

    /// An instant in `[lo, hi]` deeper than `r`, by golden section.
    fn peak(&self, q: P2, r: f64, [mut lo, mut hi]: [f64; 2]) -> Option<f64> {
        let g = GOLD;
        let depth = |t: f64| self.depth(&Place::of(self.flat, self.about, t), q);
        let (mut x1, mut x2) = (hi - g * (hi - lo), lo + g * (hi - lo));
        let (mut f1, mut f2) = (depth(x1), depth(x2));
        for _ in 0..GOLDEN {
            if f1 > r {
                return Some(x1);
            }
            if f2 > r {
                return Some(x2);
            }
            if f1.max(f2) + self.rate * (hi - lo) <= r {
                return None;
            }
            if f1 > f2 {
                hi = x2;
                (x2, f2) = (x1, f1);
                x1 = hi - g * (hi - lo);
                f1 = depth(x1);
            } else {
                lo = x1;
                (x1, f1) = (x2, f2);
                x2 = lo + g * (hi - lo);
                f2 = depth(x2);
            }
        }
        None
    }

    /// Whether the polygon is shown never to cover `q`: over each stretch of the motion its
    /// distance from `q` at the middle is more than it can move in half of it.
    fn never(&self, q: P2, grid: &[f64]) -> bool {
        let mut todo: Vec<[f64; 2]> = grid
            .windows(2)
            .filter_map(|w| Some([*w.first()?, *w.get(1)?]))
            .collect();
        let mut left = MOST_INSTANTS;
        while let Some([t0, t1]) = todo.pop() {
            if left == 0 || self.flat.halted() {
                return false;
            }
            left -= 1;
            let m = 0.5 * (t0 + t1);
            let away = -self.depth(&Place::of(self.flat, self.about, m), q) - self.rounding;
            if away <= 0.0 {
                return false;
            }
            let speed = self.flat.bounds(self.about.0, self.about.1, t0, t1).speed;
            if away > speed * 0.5 * (t1 - t0) {
                continue;
            }
            if m <= t0 || m >= t1 {
                return false;
            }
            todo.push([m, t1]);
            todo.push([t0, m]);
        }
        true
    }
}

/// What is shown of the candidates in a box: a segment and how far from it they lie.
enum Shown {
    /// Along the loops, or inside both regions.
    Yes,
    /// Not yet: the box is to be halved.
    Not,
    /// Not, and the box is no larger than the least looked at.
    Never,
    /// Not, and the box is as small and out of the region.
    Outside,
}

struct Check<'c, 'a> {
    outline: Outline,
    cover: &'c mut Cover<'a>,
    limits: Limits,
    /// The motion's intervals.
    grid: &'c [f64],
    cells: usize,
    /// The discs candidates may lie in that nothing is shown of.
    unshown: Vec<(P2, f64)>,
    /// Whether only what lies inside the loops is looked for, a candidate outside them let be.
    inward: bool,
}

impl Check<'_, '_> {
    /// Looks at the candidates within `off` of the segment `z`.
    fn look(&mut self, z: [P2; 2], off: f64) -> Shown {
        let near = self.limits.near * (1.0 - FLAT);
        // rounding, far under the least looked at
        let off = off + 1e-6 * self.limits.speck + self.cover.rounding;
        if off < near && self.outline.along(z, near - off) {
            return Shown::Yes;
        }
        let (q, r) = (mid2(z[0], z[1]), 0.5 * len2(sub2(z[1], z[0])) + off);
        // how far the loops are, as far as it matters here
        let clear = self.outline.clearance(q, 1.001 * r.max(near));
        if clear + r <= near {
            return Shown::Yes;
        }
        if clear > r
            && self.outline.winding(q) == 1
            && (self.cover.covers(q, r) || self.cover.seamed(q, r, SEAM * self.limits.speck))
        {
            return Shown::Yes;
        }
        if r > (0.125 * self.limits.speck).max(2.0 * self.cover.rounding) {
            return Shown::Not;
        }
        if self.outline.winding(q) != 1 {
            return Shown::Outside;
        }
        self.unshown.push((q, r));
        Shown::Never
    }

    /// One more cell; `None` past the most.
    fn count(&mut self) -> Option<()> {
        self.cells += 1;
        (self.cells <= MOST_CELLS
            && self.unshown.len() <= MOST_UNSHOWN
            && self.cover.flat.spend(CELL_WORK))
        .then_some(())
    }

    /// Whether the box of candidates within `off` of `z` is to be halved; `None` for one out of
    /// the region.
    fn halve(&mut self, z: [P2; 2], off: f64) -> Option<bool> {
        match self.look(z, off) {
            Shown::Yes | Shown::Never => Some(false),
            Shown::Not => Some(true),
            // what the loops leave out is not something they closed
            Shown::Outside => self.inward.then_some(false),
        }
    }

    /// The candidates within `off` of the segment `z`, all of it (an edge at one instant, or one
    /// that slides along itself).
    fn segment(&mut self, z: [P2; 2], off: f64) -> Option<()> {
        let mut todo = vec![z];
        while let Some(z) = todo.pop() {
            self.count()?;
            if self.halve(z, off)? {
                let m = mid2(z[0], z[1]);
                todo.push([m, z[1]]);
                todo.push([z[0], m]);
            }
        }
        Some(())
    }

    /// The path of the corner `a`: over a stretch of the motion it lies within
    /// `acceleration · stretch² / 8` of its chord.
    fn path(&mut self, a: P2, grid: &[f64]) -> Option<()> {
        for w in grid.windows(2) {
            let mut todo = vec![[*w.first()?, *w.get(1)?]];
            while let Some([t0, t1]) = todo.pop() {
                self.count()?;
                let flat = self.cover.flat;
                let bends = flat.bounds(a, 0.0, t0, t1).acceleration;
                let z = [flat.at(a, t0), flat.at(a, t1)];
                let off = 0.125 * bends * (t1 - t0) * (t1 - t0);
                if self.halve(z, off)? {
                    let m = 0.5 * (t0 + t1);
                    todo.push([m, t1]);
                    todo.push([t0, m]);
                }
            }
        }
        Some(())
    }

    /// The points the edge `a b` passes while they move along it.
    ///
    /// Over a stretch of the motion of half length `h` about `m`, a point `p` of a part of the
    /// edge has speed at most `V`, acceleration at most `A`, and the edge turns at most at `W`.
    /// Its `e × v` changes at most at `|e| (W V + A)`, so where that at `m` is further than
    /// `h |e| (W V + A)` from zero it is no candidate. If it is one at `t`, its velocity's part
    /// square to the edge's direction at `m` is nothing at `t` but for the edge's turning since
    /// `m`, at most `W V h`, and changes at most at `A`: so `p` at `t` lies within
    /// `(W V + A / 2) h²` of the edge's line at `m`, and within `V h` along it of `p` at `m`.
    fn envelope(&mut self, a: P2, b: P2, grid: &[f64]) -> Option<()> {
        let length = len2(sub2(b, a));
        if length <= 0.0 {
            return Some(());
        }
        for w in grid.windows(2) {
            let mut todo = vec![([*w.first()?, *w.get(1)?], [0.0, 1.0])];
            while let Some(([t0, t1], [s0, s1])) = todo.pop() {
                self.count()?;
                let flat = self.cover.flat;
                let (m, h) = (0.5 * (t0 + t1), 0.5 * (t1 - t0));
                let (qa, qb) = (lerp2(a, b, s0), lerp2(a, b, s1));
                let of = flat.bounds(mid2(qa, qb), 0.5 * (s1 - s0) * length, t0, t1);
                let (pa, va) = flat.at_with_velocity(qa, m);
                let (pb, vb) = flat.at_with_velocity(qb, m);
                let along = sub2(flat.at(b, m), flat.at(a, m));
                let e = [along[0] / length, along[1] / length];
                // the part of the edge whose velocity square to it may vanish
                let (ja, jb) = (cross2(e, va), cross2(e, vb));
                let may = h * (of.turn * of.speed + of.acceleration)
                    + 1e-14 * (of.speed + of.turn * length);
                let Some([f0, f1]) = within(ja, jb, may) else {
                    continue;
                };
                // an edge that slides along itself passes the same points at every instant: they are
                // looked at once, not at each. A point's place is its place at `m` and its
                // velocity there by the time since, to within `acceleration · h² / 2`
                let aside = 0.5 * of.acceleration * h * h + ja.abs().max(jb.abs()) * h;
                if f0 <= 0.0 && f1 >= 1.0 && aside <= ASIDE * self.limits.speck {
                    let along = |v: P2| (v[0] * e[0] + v[1] * e[1]) * h;
                    let (ga, gb) = (along(va), along(vb));
                    let wide = len2(sub2(pb, pa));
                    let lo = (-ga.abs()).min(wide - gb.abs());
                    let hi = ga.abs().max(wide + gb.abs());
                    let on = |x: f64| [pa[0] + e[0] * x, pa[1] + e[1] * x];
                    self.segment([on(lo), on(hi)], aside)?;
                    continue;
                }
                let slip = of.speed * h;
                let (z0, z1) = (lerp2(pa, pb, f0), lerp2(pa, pb, f1));
                let z = [
                    [z0[0] - e[0] * slip, z0[1] - e[1] * slip],
                    [z1[0] + e[0] * slip, z1[1] + e[1] * slip],
                ];
                let off = (of.turn * of.speed + 0.5 * of.acceleration) * h * h;
                if self.halve(z, off)? {
                    let (s0, s1) = (s0 + (s1 - s0) * f0, s0 + (s1 - s0) * f1);
                    if (s1 - s0) * length > 4.0 * slip {
                        let s = 0.5 * (s0 + s1);
                        todo.push(([t0, t1], [s, s1]));
                        todo.push(([t0, t1], [s0, s]));
                    } else {
                        todo.push(([m, t1], [s0, s1]));
                        todo.push(([t0, m], [s0, s1]));
                    }
                }
            }
        }
        Some(())
    }

    /// Whether the candidates nothing is shown of lie in clusters no larger than a speck.
    fn only_specks(&self) -> bool {
        self.clusters().is_empty()
    }

    /// A point of each cluster of candidates nothing is shown of that is larger than a speck.
    fn clusters(&self) -> Vec<P2> {
        let speck = self.limits.speck;
        let mut large = Vec::new();
        let mut left: Vec<(P2, f64)> = self.unshown.clone();
        while let Some(first) = left.pop() {
            let mut cluster = vec![first];
            let mut next = 0;
            while let Some(&(q, r)) = cluster.get(next) {
                next += 1;
                let (with, without): (Vec<_>, Vec<_>) = left
                    .into_iter()
                    .partition(|&(p, s)| len2(sub2(p, q)) <= r + s + 0.125 * speck);
                left = without;
                cluster.extend(with);
            }
            // no more across than twice the furthest reach from one of them
            let reach = cluster
                .iter()
                .map(|&(p, r)| len2(sub2(p, first.0)) + r)
                .fold(0.0, f64::max);
            if 2.0 * reach > speck {
                large.push(first.0);
            }
        }
        large
    }

    /// Whether each loop has the region covered on its left and never covered on its right
    /// ([`Check::side`]), and where it runs close to itself or another lies along the region's
    /// boundary ([`Check::along_swept`]).
    fn sides(&mut self) -> Option<()> {
        let near = self.limits.near;
        let reach = 2.0 * (near + self.limits.speck);
        for lp in self.outline.loops.clone() {
            let chords: Vec<[P2; 2]> = self.outline.chords.get(lp.clone())?.to_vec();
            // how far along the loop each chord starts
            let mut starts = Vec::new();
            let mut whole = 0.0;
            for c in &chords {
                starts.push(whole);
                whole += len2(sub2(c[1], c[0]));
            }
            starts.push(whole);
            // whether each chord comes near another part of the loops: not just the loop's own
            // run on either side of it
            let mut close = Vec::new();
            for (k, c) in chords.iter().enumerate() {
                let (from, to) = (*starts.get(k)?, *starts.get(k + 1)?);
                let half = 0.5 * (to - from);
                let q = mid2(c[0], c[1]);
                let own = |j: usize| -> bool {
                    let Some((x, y)) = j
                        .checked_sub(lp.start)
                        .and_then(|j| Some((*starts.get(j)?, *starts.get(j + 1)?)))
                    else {
                        return false;
                    };
                    let gap = (x - to).max(from - y);
                    let round = (whole - (y.max(to) - x.min(from))).max(0.0);
                    gap.min(round) <= 2.0 * reach
                };
                let (mut is_close, mut again) = (false, false);
                self.outline
                    .visit(&mut |b| to_box(q, b) <= reach + half, &mut |j, d| {
                        if !own(j) && apart(*c, d) <= reach {
                            is_close = true;
                            again = again || retraced(*c, d, 1e-3 * near);
                        }
                    });
                if again {
                    return None;
                }
                close.push(is_close);
            }
            self.along_swept(&chords, &close)?;
            self.side(&chords, true)?;
            self.side(&chords, false)?;
        }
        Some(())
    }

    /// Whether what lies beside the loop `chords` on one side is shown to be in the swept region
    /// where the loops have it in, and out of it where they have it out.
    ///
    /// Take the loops' chords fattened by `(1 − FLAT) near`, which hold every candidate not shown
    /// inside. What is left of the plane falls into parts, each wholly in the swept region or
    /// wholly out of it, and in or out of the loops: one point of each says which. A part with
    /// any point `near` from the chords has one on the line drawn that far from the loop's side
    /// (round its corners too). That line is cut into pieces that are shown free (nowhere within
    /// [`FREE`] of a chord: each in one part), taken up (all of it within [`TAKEN`] of the chords:
    /// no point of it is `near` from them), or so short that their middle speaks for them.
    /// Free pieces that follow each other are one run, in one part; one point is shown for every
    /// run ([`Check::told`]), or the loops are refused. So every part is asked about, however
    /// short the stretch it lies along.
    ///
    /// Where the loop is as narrow as `near` the line may lie past its other side, in another
    /// part. So on the left some run is to be in the loops, and on the right out of them.
    fn side(&mut self, chords: &[[P2; 2]], left: bool) -> Option<()> {
        let near = self.limits.near;
        // the free pieces of this run, and where the last one ends
        let mut run: Vec<Beside> = Vec::new();
        let mut end: Option<P2> = None;
        let mut runs = 0;
        let mut has_side = false;
        for line in lines_beside(chords, left, near)? {
            let mut todo = vec![line.z];
            while let Some(z) = todo.pop() {
                if !self.cover.flat.spend(CELL_WORK) {
                    return None;
                }
                let m = mid2(z[0], z[1]);
                let free = if self.outline.free(z, FREE * near) {
                    Some(z)
                } else if self.outline.along(z, TAKEN * near) {
                    None
                } else if len2(sub2(z[1], z[0])) > LEAST_BESIDE * near {
                    todo.push([m, z[1]]);
                    todo.push([z[0], m]);
                    continue;
                } else {
                    self.outline.free([m, m], FREE * near).then_some([m, m])
                };
                let Some([from, to]) = free else {
                    continue;
                };
                if !end.is_some_and(|e| self.outline.free([e, from], FREE * near)) {
                    if !run.is_empty() {
                        has_side = self.told(&run)? == left || has_side;
                    }
                    run.clear();
                    runs += 1;
                    if runs > MOST_BESIDE {
                        return None;
                    }
                }
                run.push(Beside {
                    z: [from, to],
                    ..line
                });
                end = Some(to);
            }
        }
        // a loop with nothing beside it on one side bounds no part that is told
        (!run.is_empty() && (self.told(&run)? == left || has_side)).then_some(())
    }

    /// Whether the part of the plane that `run` lies in is in the loops, a point of it shown
    /// covered, or out of them, one shown never covered; `None` where neither is shown. The
    /// furthest from the loops is asked first: each place is taken outward as far as nothing of
    /// the loops comes nearer than the loop's own side, each step within the disc about the last
    /// that the loops leave free.
    fn told(&mut self, run: &[Beside]) -> Option<bool> {
        let near = self.limits.near;
        let mut found: Vec<(f64, P2)> = Vec::new();
        let mut last = None;
        for part in 1..8 {
            let k = run.len() * part / 8;
            if last == Some(k) {
                continue;
            }
            last = Some(k);
            let &Beside { z, way: n, .. } = run.get(k)?;
            let p = mid2(z[0], z[1]);
            let mut best = (near, p);
            loop {
                let out = 1.5 * best.0;
                let by = out - near;
                let q = [p[0] + n[0] * by, p[1] + n[1] * by];
                if out > 1e9 * near || self.outline.clearance(q, out) < 0.9 * out {
                    break;
                }
                best = (out, q);
            }
            found.push(best);
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let least = self.limits.speck + self.cover.rounding;
        found
            .iter()
            .find_map(|&(_, q)| match self.outline.winding(q) {
                1 => self.cover.covers(q, least).then_some(true),
                0 => self.cover.never(q, self.grid).then_some(false),
                _ => None,
            })
    }

    /// Whether the loop `chords` runs along the swept region's boundary where a point either side
    /// of it says nothing. Every chord starts no further than [`STRAY`] from the region, and at
    /// no place an instant covers by more than that. Where the loop is `close` to itself or
    /// another, a point between the two is shown never covered, at least every [`TIP`]: a slit
    /// thinner than the distance allowed is told from the narrow end of a hole.
    fn along_swept(&mut self, chords: &[[P2; 2]], close: &[bool]) -> Option<()> {
        let near = self.limits.near;
        for c in chords {
            // found at about the last one's instant, as a rule
            let last = self.cover.hints[0];
            let ends = [(last - 0.01).max(0.0), (last + 0.01).min(1.0)];
            if let Some(t) = self.cover.peak(c[0], -STRAY * near, ends) {
                self.cover.hints[0] = t;
            } else if !self.cover.covers(c[0], -STRAY * near) {
                return None;
            }
            if self.cover.covers(c[0], STRAY * near) {
                return None;
            }
        }
        let mut looked = 0;
        // how far the loop has run since a place shown, from the first chord that is not close
        let turn = close.iter().position(|c| !c).unwrap_or(0);
        let mut run = 0.0;
        for k in (turn..chords.len()).chain(0..turn) {
            let c = *chords.get(k)?;
            if !*close.get(k)? {
                run = 0.0;
                continue;
            }
            let l = len2(sub2(c[1], c[0]));
            let mut at = 0.0;
            while at < l {
                let step = (l - at).min(0.25 * TIP * near);
                run += step;
                looked += 1;
                if looked > MOST_BESIDE {
                    return None;
                }
                let p = lerp2(c[0], c[1], (at + 0.5 * step) / l);
                // a long chord may leave the region between its ends (a fin right across a hole)
                if l > step && !self.cover.covers(p, -STRAY * near) {
                    return None;
                }
                // the last place of a run is the one that counts: none before it is looked at
                // until the run is half used up
                if run >= 0.5 * TIP * near && self.free_beside(p, c) {
                    run = 0.0;
                }
                if run > TIP * near {
                    return None;
                }
                at += step;
            }
        }
        Some(())
    }

    /// Whether the point on the right of `p` on the chord `c`, half way to the next chord there
    /// or as far as is allowed, is out of the region and shown never covered.
    fn free_beside(&self, p: P2, c: [P2; 2]) -> bool {
        let e = sub2(c[1], c[0]);
        let l = len2(e);
        let n = [e[1] / l, -e[0] / l];
        let near = self.limits.near;
        let far = [p[0] + n[0] * 2.0 * near, p[1] + n[1] * 2.0 * near];
        let lo = [p[0].min(far[0]), p[1].min(far[1])];
        let hi = [p[0].max(far[0]), p[1].max(far[1])];
        let mut wide = 2.0 * near;
        self.outline.visit(
            &mut |[l, h]| l[0] <= hi[0] && h[0] >= lo[0] && l[1] <= hi[1] && h[1] >= lo[1],
            &mut |_, [a, b]| {
                // where the chord crosses the way out
                let (sa, sb) = (cross2(n, sub2(a, p)), cross2(n, sub2(b, p)));
                if (sa <= 0.0) == (sb <= 0.0) {
                    return;
                }
                let x = lerp2(a, b, sa / (sa - sb));
                let out = (x[0] - p[0]) * n[0] + (x[1] - p[1]) * n[1];
                if out > 1e-9 * near && out < wide {
                    wide = out;
                }
            },
        );
        let q = [p[0] + n[0] * 0.5 * wide, p[1] + n[1] * 0.5 * wide];
        self.outline.winding(q) == 0 && self.cover.never(q, self.grid)
    }
}

/// A piece of the line beside a loop.
#[derive(Clone, Copy)]
struct Beside {
    z: [P2; 2],
    /// The way out from the loop there.
    way: P2,
}

/// The lines `out` from the loop `chords` on one side of it, in order, each with the way out from
/// the loop there: one beside each chord, and where the loop turns away from that side the arc
/// round the corner between two, in steps of at most [`ROUND`]. `None` for a loop of no length.
fn lines_beside(chords: &[[P2; 2]], left: bool, out: f64) -> Option<Vec<Beside>> {
    let mut each: Vec<([P2; 2], P2)> = Vec::new();
    for &[a, b] in chords {
        let e = sub2(b, a);
        let l = len2(e);
        if l > 0.0 {
            let n = [e[1] / l, -e[0] / l];
            each.push(([a, b], if left { [-n[0], -n[1]] } else { n }));
        }
    }
    let on = |p: P2, n: P2| [p[0] + n[0] * out, p[1] + n[1] * out];
    let mut before = each.last()?.1;
    let mut lines = Vec::new();
    for &([a, b], n) in &each {
        let turn = det::atan2(cross2(before, n), before[0] * n[0] + before[1] * n[1]);
        if (if left { -turn } else { turn }) > 0.0 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // at most 32
            let steps = (turn.abs() / ROUND).ceil().max(1.0) as usize;
            let way = |k: f64| {
                let (s, c) = (det::sin(turn * k), det::cos(turn * k));
                [before[0] * c - before[1] * s, before[1] * c + before[0] * s]
            };
            for k in 0..steps {
                #[allow(clippy::cast_precision_loss)] // small counts
                let at = |x: f64| way((k as f64 + x) / steps as f64);
                lines.push(Beside {
                    z: [on(a, at(0.0)), on(a, at(1.0))],
                    way: at(0.5),
                });
            }
        }
        lines.push(Beside {
            z: [on(a, n), on(b, n)],
            way: n,
        });
        before = n;
    }
    Some(lines)
}

/// Whether `b` runs over a part of `a` the same way, within `off` of it.
fn retraced(a: [P2; 2], b: [P2; 2], off: f64) -> bool {
    let (e, f) = (sub2(a[1], a[0]), sub2(b[1], b[0]));
    let (l, m) = (len2(e), len2(f));
    if l <= 0.0 || m <= 0.0 || e[0] * f[0] + e[1] * f[1] <= 0.9 * l * m {
        return false;
    }
    let along = |p: P2| ((p[0] - a[0][0]) * e[0] + (p[1] - a[0][1]) * e[1]) / l;
    let (from, to) = (along(b[0]).max(0.0), along(b[1]).min(l));
    let at = |x: f64| lerp2(a[0], a[1], x / l);
    to - from > 0.5 * l.min(m) && to_segment(at(from), b) <= off && to_segment(at(to), b) <= off
}

/// How far two segments are apart (nothing if they cross).
fn apart(a: [P2; 2], b: [P2; 2]) -> f64 {
    let side = |[p, q]: [P2; 2], r: P2| cross2(sub2(q, p), sub2(r, p));
    if side(a, b[0]) * side(a, b[1]) < 0.0 && side(b, a[0]) * side(b, a[1]) < 0.0 {
        return 0.0;
    }
    to_segment(a[0], b)
        .min(to_segment(a[1], b))
        .min(to_segment(b[0], a))
        .min(to_segment(b[1], a))
}

/// The part of `[0, 1]` where the linear function from `a` to `b` lies within `may` of zero.
fn within(a: f64, b: f64, may: f64) -> Option<[f64; 2]> {
    let d = b - a;
    if d == 0.0 {
        return (a.abs() <= may).then_some([0.0, 1.0]);
    }
    let (x, y) = ((-may - a) / d, (may - a) / d);
    let (lo, hi) = (x.min(y).max(0.0), x.max(y).min(1.0));
    // rounding of the quotients let in on both sides
    let (lo, hi) = ((lo - 1e-12).max(0.0), (hi + 1e-12).min(1.0));
    (lo <= hi).then_some([lo, hi])
}

/// Whether `loops` (outer ones counter-clockwise, holes clockwise) are shown to bound what
/// `polygon` sweeps, to `limits`. `grid` cuts the motion, from 0 to 1.
pub(super) fn bounds_swept(
    cover: &mut Cover<'_>,
    polygon: &[P2],
    loops: &[Vec<Seg>],
    grid: &[f64],
    limits: Limits,
) -> bool {
    let Some(outline) = Outline::of(loops, FLAT * limits.near, JOIN * limits.speck) else {
        return false;
    };
    let mut check = Check {
        outline,
        cover,
        limits,
        grid,
        cells: 0,
        unshown: Vec::new(),
        inward: false,
    };
    shown(&mut check, polygon, grid).is_some() && check.only_specks()
}

/// Where inside `loops` candidates of what `polygon` sweeps lie further than
/// [`Limits::near`] from them and are not shown to be inside it: a point of each such cluster
/// larger than a speck, and whether every candidate was looked at. With none, and all looked at,
/// `R` holds nothing outside `S` further than that from the loops, but for specks and seams.
/// `loops` are ones [`bounds_swept`] has passed, at a distance no smaller.
pub(super) fn left_inside(
    cover: &mut Cover<'_>,
    polygon: &[P2],
    loops: &[Vec<Seg>],
    grid: &[f64],
    limits: Limits,
) -> (Vec<P2>, bool) {
    let Some(outline) = Outline::of(loops, FLAT * limits.near, JOIN * limits.speck) else {
        return (Vec::new(), false);
    };
    let mut check = Check {
        outline,
        cover,
        limits,
        grid,
        cells: 0,
        unshown: Vec::new(),
        inward: true,
    };
    let all = candidates(&mut check, polygon, grid).is_some();
    (check.clusters(), all)
}

fn shown(check: &mut Check<'_, '_>, polygon: &[P2], grid: &[f64]) -> Option<()> {
    if check.outline.loops.is_empty() {
        return None;
    }
    check.sides()?;
    candidates(check, polygon, grid)
}

/// Every candidate looked at; `None` where the check gives up, or (not `inward`) one is out of
/// the region.
fn candidates(check: &mut Check<'_, '_>, polygon: &[P2], grid: &[f64]) -> Option<()> {
    let n = polygon.len();
    let flat = check.cover.flat;
    for (i, &a) in polygon.iter().enumerate() {
        let b = *polygon.get(after(i, n))?;
        // where the velocity jumps, a point of an edge may turn back without its velocity ever
        // running along the edge: all of the edge there
        for &t in [0.0, 1.0].iter().chain(flat.breaks()) {
            check.segment([flat.at(a, t), flat.at(b, t)], 0.0)?;
        }
        check.path(a, grid)?;
        check.envelope(a, b, grid)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::moves::Moves;
    use super::super::planar::Plane;
    use super::super::Motion;
    use super::*;
    use crate::math::det;
    use core::f64::consts::TAU;

    const PLANE: Plane = Plane {
        origin: [0.0; 3],
        x: [1.0, 0.0, 0.0],
        y: [0.0, 1.0, 0.0],
    };
    /// A square turned a whole turn about the origin, 1 from it, sweeps the ring from 1 to
    /// `√10`.
    const SQUARE: [P2; 4] = [[1.0, -1.0], [3.0, -1.0], [3.0, 1.0], [1.0, 1.0]];

    /// A circle about `c` as chords no further than `1e-9 r` from it, counter-clockwise or, for
    /// a radius below nothing, clockwise.
    fn circle(c: P2, r: f64) -> Vec<Seg> {
        let n = 1 << 16;
        let at = |k: i32| {
            let a = TAU * f64::from(k % n) / f64::from(n) * r.signum();
            [c[0] + r.abs() * det::cos(a), c[1] + r.abs() * det::sin(a)]
        };
        (0..n).map(|k| Seg::Line(at(k), at(k + 1))).collect()
    }

    fn shown_for(polygon: &[P2], loops: &[Vec<Seg>]) -> bool {
        let moves = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: TAU,
            }],
        };
        let grid: Vec<f64> = (0..=24).map(|k| f64::from(k) / 24.0).collect();
        let moves = moves.rigid().unwrap();
        let flat = Flat::new(&moves, PLANE);
        let limits = Limits {
            near: 1e-5,
            speck: 1e-7,
        };
        bounds_swept(
            &mut Cover::of(&flat, polygon, &grid),
            polygon,
            loops,
            &grid,
            limits,
        )
    }

    /// The ring is shown to be what the square sweeps.
    #[test]
    fn the_region_swept_is_shown() {
        let outer = 10f64.sqrt();
        assert!(shown_for(
            &SQUARE,
            &[circle([0.0; 2], outer), circle([0.0; 2], -1.0)]
        ));
    }

    /// The ring with its hole filled in, with one more hole (as small as a thousandth), with
    /// either circle out by three times the distance allowed either way, with a loop turned
    /// round, or with nothing at all is not shown.
    #[test]
    fn a_region_not_the_one_swept_is_not_shown() {
        let outer = 10f64.sqrt();
        let ring = |r: f64, h: f64| vec![circle([0.0; 2], r), circle([0.0; 2], h)];
        let mut holed = ring(outer, -1.0);
        holed.push(circle([2.0, 0.0], -1e-3));
        for (what, loops) in [
            ("filled in", vec![circle([0.0; 2], outer)]),
            ("one more hole", holed),
            ("wide", ring(outer + 3e-5, -1.0)),
            ("narrow", ring(outer - 3e-5, -1.0)),
            ("a wide hole", ring(outer, -1.0 - 3e-5)),
            ("a narrow hole", ring(outer, -1.0 + 3e-5)),
            ("a hole the wrong way round", ring(outer, 1.0)),
            ("inside out", ring(-outer, 1.0)),
            ("nothing", Vec::new()),
        ] {
            assert!(!shown_for(&SQUARE, &loops), "{what}");
        }
    }

    /// A square `d` from the origin leaves a hole of radius `d`. Filled in, the region is shown
    /// only for a hole no larger than a speck: one the square's own edge turns about (`d` = 0,
    /// the origin never inside the square, always on its edge), and one far under it.
    #[test]
    fn only_a_speck_may_be_filled_in() {
        for (d, passes) in [
            (0.0f64, true),
            (1e-9, true),
            (1e-7, false),
            (1e-6, false),
            (1e-4, false),
        ] {
            let square = [[d, -1.0], [d + 2.0, -1.0], [d + 2.0, 1.0], [d, 1.0]];
            let outer = ((d + 2.0) * (d + 2.0) + 1.0).sqrt();
            let filled = [circle([0.0; 2], outer)];
            assert_eq!(shown_for(&square, &filled), passes, "{d}");
        }
    }

    /// A block `[-1, 1] × [0, 3]` with a slot `2g` wide and `deep` deep in its top, slid 1
    /// along the slot, sweeps `[-1, 1] × [0, 4]` less a slit `2g` wide from `y = 4 - deep` to 4.
    /// With `near` 1e-5, `g` 2.5e-6 and `deep` 8e-6 the slit is under `2 near` wide and all of it
    /// lies within `7/8 near` of the top side, so the plain rectangle is shown. Half as far, the
    /// slit's walls below `y = 4 - 4.4e-6` lie further than that from the rectangle and are never
    /// inside: the closed slit is found there.
    #[test]
    fn a_slit_the_loops_closed_is_found() {
        let (g, deep, near, speck) = (2.5e-6, 8e-6, 1e-5, 1e-7);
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
        }
        .rigid()
        .unwrap();
        let grid: Vec<f64> = (0..=8).map(|k| f64::from(k) / 8.0).collect();
        let flat = Flat::new(&moves, PLANE);
        let mut cover = Cover::of(&flat, &block, &grid);
        let filled = [closed(&[[-1.0, 0.0], [1.0, 0.0], [1.0, 4.0], [-1.0, 4.0]])];
        let limits = Limits { near, speck };
        assert!(bounds_swept(&mut cover, &block, &filled, &grid, limits));
        let tight = Limits {
            near: 0.5 * near,
            speck,
        };
        let (at, all) = left_inside(&mut cover, &block, &filled, &grid, tight);
        assert!(all && !at.is_empty());
        for p in at {
            assert!(p[0].abs() <= g + speck, "{p:?}");
            assert!(p[1] >= 4.0 - deep - speck && p[1] <= 4.0, "{p:?}");
        }
    }

    /// Every point of a cubic is within the distance asked of its chords.
    #[test]
    fn a_cubic_s_chords_lie_within_what_is_asked() {
        let c = [[0.0, 0.0], [1.0, 2.0], [3.0, -2.0], [4.0, 0.5]];
        for within in [1e-2, 1e-4, 1e-6] {
            let mut chords = Vec::new();
            flattened(&c, within, &mut chords).unwrap();
            for k in 0..=1000 {
                let u = f64::from(k) / 1000.0;
                let v = 1.0 - u;
                let w = [v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u];
                let mut p = [0.0; 2];
                for (w, q) in w.iter().zip(&c) {
                    p = [p[0] + w * q[0], p[1] + w * q[1]];
                }
                let far = chords
                    .iter()
                    .map(|s| to_segment(p, *s))
                    .fold(f64::INFINITY, f64::min);
                assert!(far <= within * (1.0 + 1e-9), "{within} {u} {far}");
            }
        }
    }

    /// One motion of a section, and what it sweeps as built.
    struct Case {
        name: &'static str,
        moves: Moves,
        polygon: Vec<P2>,
        /// The motion's size, its tolerance 1e-7 of it.
        size: f64,
    }

    /// Shapes whose parts are `size` across: a bar turned round with a hole left, a triangle
    /// turned while it slides with two holes left, a planet carrier's square, and a bar turned
    /// a quarter while it slides (no hole, straight pieces and corners).
    fn cases(size: f64) -> Vec<Case> {
        let z = [0.0, 0.0, 1.0];
        let turn = |x: f64, y: f64, angle: f64| Motion::Turn {
            point: [x * size, y * size, 0.0],
            axis: z,
            angle,
        };
        let slide = |x: f64, y: f64| Motion::Slide {
            by: [x * size, y * size, 0.0],
        };
        let of = |name, steps, corners: &[P2], far: f64| Case {
            name,
            moves: Moves { steps },
            polygon: corners.iter().map(|p| [p[0] * size, p[1] * size]).collect(),
            size: far * size,
        };
        let square = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
        vec![
            of("ring", vec![turn(-0.7, 0.0, TAU)], &square, 2.0),
            of(
                "two holes",
                vec![turn(-1.1, 0.0, 1.5 * TAU), slide(4.0, 1.0)],
                &[[-0.5, -0.3], [0.5, -0.3], [0.0, 0.5]],
                4.0,
            ),
            of(
                "carrier",
                vec![turn(0.0, 0.0, -3.0 * TAU), turn(-2.5, 0.0, TAU)],
                &square,
                5.0,
            ),
            of("slid square", vec![slide(3.0, 2.0)], &square, 4.0),
            of(
                "slid bar",
                vec![turn(0.0, 0.0, 0.25 * TAU), slide(3.0, 0.5)],
                &square,
                3.0,
            ),
        ]
    }

    /// The loop as chords, `within` of it.
    fn chorded(lp: &[Seg], within: f64) -> Vec<P2> {
        let mut out = Vec::new();
        for s in lp {
            match *s {
                Seg::Line(a, b) => out.push([a, b]),
                Seg::Cubic(c) => flattened(&c, within, &mut out).unwrap(),
            }
        }
        out.iter().map(|c| c[0]).collect()
    }

    fn closed(p: &[P2]) -> Vec<Seg> {
        (0..p.len())
            .map(|k| Seg::Line(p[k], p[(k + 1) % p.len()]))
            .collect()
    }

    /// A fin `tall` and `wide` out of the loop's right (or, `tall` below nothing, a slit in from
    /// it) on its `k`th chord.
    fn finned(p: &[P2], k: usize, tall: f64, wide: f64) -> Vec<Seg> {
        let (a, b) = (p[k], p[(k + 1) % p.len()]);
        let e = sub2(b, a);
        let l = len2(e);
        let (e, n) = ([e[0] / l, e[1] / l], [e[1] / l, -e[0] / l]);
        let m = mid2(a, b);
        let at = |x: f64, y: f64| [m[0] + e[0] * x + n[0] * y, m[1] + e[1] * x + n[1] * y];
        let w = 0.5 * wide.min(0.8 * l);
        let mut q = p[..=k].to_vec();
        q.extend([at(-w, 0.0), at(-w, tall), at(w, tall), at(w, 0.0)]);
        q.extend_from_slice(&p[k + 1..]);
        closed(&q)
    }

    /// `loops` with the `i`th in place of what it was.
    fn with(loops: &[Vec<Seg>], i: usize, lp: Vec<Seg>) -> Vec<Vec<Seg>> {
        let mut out = loops.to_vec();
        out[i] = lp;
        out
    }

    /// A small circle about `c`, clockwise for a radius below nothing.
    fn dot_at(c: P2, r: f64) -> Vec<Seg> {
        let at = |k: i32| {
            let a = TAU * f64::from(k) / 64.0 * r.signum();
            [c[0] + r.abs() * det::cos(a), c[1] + r.abs() * det::sin(a)]
        };
        closed(&(0..64).map(at).collect::<Vec<_>>())
    }

    /// A case as built: its loops, the distance they are shown to and a point well inside.
    struct Built<'c> {
        loops: &'c [Vec<Seg>],
        /// The motion's size.
        size: f64,
        near: f64,
        inside: P2,
    }

    /// The faults made of `loops`, built for what `polygon` sweeps, that the check lets through.
    /// The loops themselves are to be shown.
    fn let_through(
        flat: &Flat<'_>,
        polygon: &[P2],
        grid: &[f64],
        (loops, size): (&[Vec<Seg>], f64),
        faults: Faults,
    ) -> Vec<String> {
        let near = 20.0 * 1e-7 * size;
        let limits = Limits { near, speck: 1e-7 };
        let mut cover = Cover::of(flat, polygon, grid);
        let mut shown = |loops: &[Vec<Seg>]| bounds_swept(&mut cover, polygon, loops, grid, limits);
        assert!(shown(loops), "right, not shown");
        let built = Built {
            loops,
            size,
            near,
            inside: flat.at([0.0, 0.0], 0.5),
        };
        let wrong = faults(&built);
        assert!(!wrong.is_empty());
        wrong
            .into_iter()
            .filter_map(|(what, loops)| shown(&loops).then_some(what))
            .collect()
    }

    /// Each of `names`' shapes, parts 10 across and 1000 across, is built and its loops shown
    /// right; every wrong region `faults` makes of them is handed to the check and not shown.
    fn all_refused(names: &[&str], faults: Faults) {
        for size in [10.0, 1000.0] {
            for case in cases(size).iter().filter(|c| names.contains(&c.name)) {
                let (loops, _) = super::super::planar::region_loops(
                    &case.moves,
                    PLANE,
                    &case.polygon,
                    1e-7 * case.size,
                )
                .unwrap();
                let moves = case.moves.rigid().unwrap();
                let flat = Flat::new(&moves, PLANE);
                let grid: Vec<f64> = (0..=96).map(|k| f64::from(k) / 96.0).collect();
                let passed = let_through(&flat, &case.polygon, &grid, (&loops, case.size), faults);
                assert!(passed.is_empty(), "{} {size}: {passed:#?}", case.name);
            }
        }
    }

    type Faults = fn(&Built<'_>) -> Vec<(String, Vec<Vec<Seg>>)>;

    fn loop_faults(b: &Built<'_>) -> Vec<(String, Vec<Vec<Seg>>)> {
        let mut out = Vec::new();
        for i in 0..b.loops.len() {
            let mut without = b.loops.to_vec();
            let lp = without.remove(i);
            out.push((format!("loop {i} missing"), without));
            let mut twice = b.loops.to_vec();
            twice.push(lp);
            out.push((format!("loop {i} twice"), twice));
        }
        out
    }

    fn extra_faults(b: &Built<'_>) -> Vec<(String, Vec<Vec<Seg>>)> {
        let size = b.size;
        let away = [b.inside[0] + 20.0 * size, b.inside[1]];
        let mut out = Vec::new();
        for r in [0.3 * b.near, 3.0 * b.near, 0.02 * size] {
            for (what, c, r) in [
                ("hole", b.inside, -r),
                ("island inside", b.inside, r),
                ("island outside", away, r),
            ] {
                let mut more = b.loops.to_vec();
                more.push(dot_at(c, r));
                out.push((format!("{what} of radius {r:e}"), more));
            }
        }
        out
    }

    fn moved_faults(b: &Built<'_>) -> Vec<(String, Vec<Vec<Seg>>)> {
        let mut out = Vec::new();
        for (i, lp) in b.loops.iter().enumerate() {
            let p = chorded(lp, 0.01 * b.near);
            for d in [[1.1, 0.0], [0.0, -1.1]] {
                let by = [d[0] * b.near, d[1] * b.near];
                let moved: Vec<P2> = p.iter().map(|q| [q[0] + by[0], q[1] + by[1]]).collect();
                out.push((
                    format!("loop {i} by {d:?}"),
                    with(b.loops, i, closed(&moved)),
                ));
            }
        }
        out
    }

    fn piece_faults(b: &Built<'_>) -> Vec<(String, Vec<Vec<Seg>>)> {
        let mut out = Vec::new();
        for (i, lp) in b.loops.iter().enumerate() {
            let long = |k: &usize| {
                let c = super::super::arrange::cubic(&lp[*k]);
                len2(sub2(c[3], c[0]))
            };
            let mut order: Vec<usize> = (0..lp.len()).collect();
            order.sort_by(|a, b| long(a).total_cmp(&long(b)));
            for k in [order[0], order[lp.len() / 2], order[lp.len() - 1]] {
                let mut l = lp.clone();
                l.remove(k);
                out.push((format!("loop {i} without {k}"), with(b.loops, i, l)));
                let mut l = lp.clone();
                l.insert(k, lp[k]);
                out.push((format!("loop {i}, {k} twice"), with(b.loops, i, l.clone())));
                let c = super::super::arrange::cubic(&lp[k]);
                l.insert(k + 1, Seg::Cubic([c[3], c[2], c[1], c[0]]));
                out.push((format!("loop {i}, {k} and back"), with(b.loops, i, l)));
            }
        }
        out
    }

    fn fin_faults(b: &Built<'_>) -> Vec<(String, Vec<Vec<Seg>>)> {
        let mut out = Vec::new();
        for (i, lp) in b.loops.iter().enumerate() {
            let p = chorded(lp, 0.01 * b.near);
            let n = p.len();
            let turn = |k: usize| {
                let (d, e) = (sub2(p[k], p[(k + n - 1) % n]), sub2(p[(k + 1) % n], p[k]));
                (d[0] * e[0] + d[1] * e[1]) / (len2(d) * len2(e))
            };
            let corner = (0..n).min_by(|a, b| turn(*a).total_cmp(&turn(*b))).unwrap();
            let long = 0.0125 * b.size;
            for (place, k) in [("corner", corner), ("seam", 0)] {
                for tall in [1.3 * b.near, long, -4.5 * b.near, -long] {
                    for wide in [0.01, 1.9, 5.0] {
                        out.push((
                            format!("loop {i} at its {place}: {tall:e} by {wide}"),
                            with(b.loops, i, finned(&p, k, tall, wide * b.near)),
                        ));
                    }
                }
            }
        }
        out
    }

    /// Each loop cut right across into two: a slit through the region from side to side (of an
    /// outer loop), or a bridge right over a hole (of a hole's).
    fn cut_faults(b: &Built<'_>) -> Vec<(String, Vec<Vec<Seg>>)> {
        let mut out = Vec::new();
        for (i, lp) in b.loops.iter().enumerate() {
            let p = chorded(lp, 0.01 * b.near);
            let (n, half) = (p.len(), p.len() / 2);
            for from in [0, n / 5] {
                let q: Vec<P2> = (0..n).map(|k| p[(k + from) % n]).collect();
                let e = sub2(q[half], q[0]);
                let l = len2(e);
                for wide in [0.0, 0.5, 1.5] {
                    // the second half set back from the cut, on its own side of it
                    let w = wide * b.near / l;
                    let by = [e[1] * w, -e[0] * w];
                    let one = q[..=half].to_vec();
                    let mut two = q[half..].to_vec();
                    two.push(q[0]);
                    let last = two.len() - 1;
                    let off = |c: P2| [c[0] + by[0], c[1] + by[1]];
                    let back = |c: P2| [c[0] - by[0], c[1] - by[1]];
                    for (way, a, z) in [
                        ("one way", off(two[0]), off(two[last])),
                        ("the other", back(two[0]), back(two[last])),
                    ] {
                        let mut two = two.clone();
                        two[0] = a;
                        two[last] = z;
                        let mut loops = with(b.loops, i, closed(&one));
                        loops.push(closed(&two));
                        out.push((format!("loop {i} cut at {from}, {wide} {way}"), loops));
                    }
                }
            }
        }
        out
    }

    const SHAPES: [&str; 5] = ["ring", "two holes", "carrier", "slid square", "slid bar"];

    /// A loop missing (a hole filled in, or the outside gone), and a loop taken twice.
    #[test]
    fn a_loop_missing_or_twice_is_not_shown() {
        all_refused(&SHAPES, loop_faults);
    }

    /// A hole that is not there, a loose island outside, and one inside, each from a third of
    /// the distance allowed to a tenth of the part.
    #[test]
    fn a_hole_or_an_island_too_many_is_not_shown() {
        all_refused(&SHAPES, extra_faults);
    }

    /// A loop moved, all of it, by a tenth more than the distance allowed.
    #[test]
    fn a_loop_moved_past_the_distance_allowed_is_not_shown() {
        all_refused(&SHAPES, moved_faults);
    }

    /// A piece of a loop missing (the shortest, a middling and the longest, straight ones among
    /// them), taken twice, or run there, back and there again.
    #[test]
    fn a_piece_missing_or_run_over_again_is_not_shown() {
        all_refused(&SHAPES, piece_faults);
    }

    /// A region wrong only by its sharpest corner or at its seam: a fin out of it, a tenth more
    /// than the distance allowed tall or a twentieth of the part, or a slit into it, each a
    /// hundredth of the distance allowed wide, just under two of it, and five. A slit thinner
    /// than the distance allowed is only sure to be told from about four of it deep.
    #[test]
    fn a_fin_or_a_slit_is_not_shown() {
        all_refused(&["ring", "two holes", "slid square"], fin_faults);
    }

    /// A slit right through the region, or a bridge right over a hole, too thin to have a point
    /// beside it all along: none wide, half the distance allowed and one and a half of it.
    #[test]
    fn a_slit_right_through_or_a_bridge_over_a_hole_is_not_shown() {
        all_refused(&["ring", "two holes", "slid square"], cut_faults);
    }

    /// A block carried along a line, a tight arc and a line: a point of its lower edge just behind
    /// its front is on that edge until the arc begins, and inside only for some 6e-5 of the motion
    /// after. (A case of a search over random paths; its region was refused.)
    #[test]
    fn a_point_inside_only_just_after_the_path_bends_is_found_inside() {
        use super::super::moves::Framed;
        let (along, bent) = (157.491_969_265_808_08, 163.113_471_306_989_8);
        let end = 389.215_327_207_453_5;
        let points = [
            [0.0, 0.0, 1.0],
            [78.745_984_632_904_04, 0.0, 1.0],
            [along, 0.0, 1.0],
            [160.450_018_121_716_25, 0.0, 0.926_953_282_826_421_6],
            [162.575_331_194_561_04, -2.057_449_240_281_445_5, 1.0],
            [243.800_701_962_176_48, -80.689_195_081_715_75, 1.0],
            [325.026_072_729_791_9, -159.320_940_923_150_06, 1.0],
        ]
        .map(|[x, y, w]| [x, y, 0.0, w]);
        let knots = [0.0, 0.0, 0.0, along, along, bent, bent, end, end, end];
        let f = Framed::new(2, &knots, &points, [0.0, 0.0, 1.0]).unwrap();
        let (l, r, low, high) = (-0.982_952_8, 108.986_358_4, -63.268_228_6, 17.759_268_6);
        let block = [[l, low], [r, low], [r, high], [l, high]];
        let (loops, _) =
            super::super::planar::region_loops_of(&f, PLANE, &block, 3.9e-5, &|| false).unwrap();
        assert_eq!(loops.len(), 1);
    }

    /// The same faults made of what a key sweeps carried along a line, a quarter arc and a line,
    /// 10 across and 1000 across.
    #[test]
    fn a_wrong_region_of_a_key_carried_along_a_curve_is_not_shown() {
        use super::super::moves::{Framed, Rigid};
        for size in [10.0, 1000.0] {
            let r = 0.6;
            let w = det::sqrt(0.5);
            let points = [
                [0.0, 0.0, 1.0],
                [0.4, 0.0, 1.0],
                [0.8, 0.0, 1.0],
                [0.8 + r, 0.0, w],
                [0.8 + r, r, 1.0],
                [0.8 + r, r + 0.4, 1.0],
                [0.8 + r, r + 0.8, 1.0],
            ]
            .map(|[x, y, w]| [x * size, y * size, 0.0, w]);
            let quarter = 0.25 * TAU * r;
            let (a, b, c) = (0.8, 0.8 + quarter, 1.6 + quarter);
            let knots = [0.0, 0.0, 0.0, a, a, b, b, c, c, c];
            let f = Framed::new(2, &knots, &points, [0.0, 0.0, 1.0]).unwrap();
            let key = [[-0.5, -0.25], [0.5, -0.25], [0.5, 0.25], [-0.5, 0.25]]
                .map(|p| [p[0] * size, p[1] * size]);
            let far = 2.0 * size;
            let (loops, _) =
                super::super::planar::region_loops_of(&f, PLANE, &key, 1e-7 * far, &|| false)
                    .unwrap();
            let flat = Flat::new(&f, PLANE);
            let grid = f.intervals().unwrap();
            for faults in [
                loop_faults as Faults,
                extra_faults,
                moved_faults,
                piece_faults,
                fin_faults,
                cut_faults,
            ] {
                let passed = let_through(&flat, &key, &grid, (&loops, far), faults);
                assert!(passed.is_empty(), "{size}: {passed:#?}");
            }
        }
    }
}
