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
//! 2. on the left of every loop a point is shown covered, and on its right one is shown never
//!    covered (its distance from the polygon cannot shrink faster than the motion's speed), with
//!    `R` on the left only. Loops that come within `2 d` of each other, or of themselves, are
//!    looked at on each stretch between.
//!
//! By 1 no part of `S`'s boundary lies in `R` further than `d` from a loop, so each part of `R`
//! further in than `d` is wholly in `S` or wholly out of it, and by 2 it is in; nor does any lie
//! outside `R` further than `d` from a loop, so by 2 no part of `S` does. So `R` and `S` are the
//! same but within `d` of the loops. A hole of any size that `R` lacks has a boundary of
//! candidates no instant covers, and is not passed.
//!
//! What is let be: candidates not shown either way that lie together within [`Limits::speck`]
//! (a point the motion turns the polygon's own edge about is on that edge throughout, never
//! inside it). A hole they bound is no larger than that.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::arrange::{cross2, len2, signed_depth, sub2};
use super::planar::{after, Flat, Seg, P2};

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
/// Golden-section steps.
const GOLDEN: usize = 40;
/// The most a strip an edge slides along itself in may be wide, as a fraction of a speck.
const ASIDE: f64 = 0.01;
/// The most chords a segment is laid along before it is halved instead.
const MOST_ALONG: usize = 64;
/// The most cells looked at before the region is refused.
const MOST_CELLS: usize = 2_000_000;
/// The most instants a point is shown never covered by.
const MOST_INSTANTS: usize = 4_000_000;
/// The most candidates left not shown.
const MOST_UNSHOWN: usize = 4096;

/// The polygon's place at one instant: turned by the angle of cosine `c` and sine `s`, then
/// moved by `o`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    c: f64,
    s: f64,
    o: P2,
}

impl Place {
    fn of(flat: &Flat<'_>, t: f64) -> Place {
        let o = flat.at([0.0; 2], t);
        let x = sub2(flat.at([1.0, 0.0], t), o);
        Place {
            c: x[0],
            s: x[1],
            o,
        }
    }
    fn back(&self, q: P2) -> P2 {
        let d = sub2(q, self.o);
        [self.c * d[0] + self.s * d[1], self.c * d[1] - self.s * d[0]]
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
    fn of(loops: &[Vec<Seg>], within: f64) -> Option<Outline> {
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
        let outline = Outline::of(&[lp.to_vec()], within)?;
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
    /// Its places at instants from 0 to 1, in order.
    places: Vec<(f64, Place)>,
    hints: [f64; 4],
}

impl<'a> Cover<'a> {
    /// The places of `polygon` under the motion `grid` cuts from 0 to 1.
    pub(super) fn of(flat: &'a Flat<'a>, polygon: &'a [P2], grid: &[f64]) -> Cover<'a> {
        // every interval alike, however short
        let mut each = PLACES_PER_INTERVAL;
        while grid.len().max(2).saturating_sub(1).saturating_mul(each) < LEAST_PLACES {
            each += 1;
        }
        let mut places = vec![(0.0, Place::of(flat, 0.0))];
        for w in grid.windows(2) {
            if let (Some(&a), Some(&b)) = (w.first(), w.get(1)) {
                #[allow(clippy::cast_precision_loss)] // small counts
                let at = |k: usize| a + (b - a) * (k as f64 / each as f64);
                places.extend((1..=each).map(|k| (at(k), Place::of(flat, at(k)))));
            }
        }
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
        Cover {
            flat,
            polygon,
            about: (middle, reach * (1.0 + 1e-12)),
            places,
            hints: [0.0, 1.0, 0.25, 0.75],
        }
    }

    fn depth(&self, place: &Place, q: P2) -> f64 {
        signed_depth(self.polygon, place.back(q))
    }

    fn instant(&self, k: usize) -> f64 {
        self.places.get(k).map_or(1.0, |p| p.0)
    }

    /// Whether some instant is found at which the polygon covers the disc of radius `r` about
    /// `q`. Found, it is so; not found, nothing is known.
    pub(super) fn covers(&mut self, q: P2, r: f64) -> bool {
        for t in self.hints {
            if self.depth(&Place::of(self.flat, t), q) > r {
                return true;
            }
        }
        let depths: Vec<f64> = self.places.iter().map(|(_, p)| self.depth(p, q)).collect();
        let mut found = None;
        for (k, d) in depths.iter().enumerate() {
            if *d > r {
                found = Some(self.instant(k));
                break;
            }
        }
        if found.is_none() {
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
                    if k == first {
                        peaks.push((at(k), [k.saturating_sub(1), k + 1]));
                    } else {
                        peaks.push((at(first), [first.saturating_sub(1), first]));
                        peaks.push((at(k), [k, k + 1]));
                    }
                }
                k += 1;
            }
            peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
            found = peaks
                .iter()
                .take(REFINED)
                .find_map(|&(_, ks)| self.peak(q, r, ks.map(|k| self.instant(k))));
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

    /// An instant in `[lo, hi]` deeper than `r`, by golden section.
    fn peak(&self, q: P2, r: f64, [mut lo, mut hi]: [f64; 2]) -> Option<f64> {
        let g = 0.618_033_988_749_894_9;
        let depth = |t: f64| self.depth(&Place::of(self.flat, t), q);
        let (mut x1, mut x2) = (hi - g * (hi - lo), lo + g * (hi - lo));
        let (mut f1, mut f2) = (depth(x1), depth(x2));
        for _ in 0..GOLDEN {
            if f1 > r {
                return Some(x1);
            }
            if f2 > r {
                return Some(x2);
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
            if left == 0 {
                return false;
            }
            left -= 1;
            let m = 0.5 * (t0 + t1);
            let away = -self.depth(&Place::of(self.flat, m), q);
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
    cells: usize,
    /// The discs candidates may lie in that nothing is shown of.
    unshown: Vec<(P2, f64)>,
}

impl Check<'_, '_> {
    /// Looks at the candidates within `off` of the segment `z`.
    fn look(&mut self, z: [P2; 2], off: f64) -> Shown {
        let near = self.limits.near * (1.0 - FLAT);
        // rounding, far under the least looked at
        let off = off + 1e-6 * self.limits.speck;
        if off < near && self.outline.along(z, near - off) {
            return Shown::Yes;
        }
        let (q, r) = (mid2(z[0], z[1]), 0.5 * len2(sub2(z[1], z[0])) + off);
        // how far the loops are, as far as it matters here
        let clear = self.outline.clearance(q, 1.001 * r.max(near));
        if clear + r <= near {
            return Shown::Yes;
        }
        if clear > r && self.outline.winding(q) == 1 && self.cover.covers(q, r) {
            return Shown::Yes;
        }
        if r > 0.125 * self.limits.speck {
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
        (self.cells <= MOST_CELLS && self.unshown.len() <= MOST_UNSHOWN).then_some(())
    }

    /// Whether the box of candidates within `off` of `z` is to be halved; `None` for one out of
    /// the region.
    fn halve(&mut self, z: [P2; 2], off: f64) -> Option<bool> {
        match self.look(z, off) {
            Shown::Yes | Shown::Never => Some(false),
            Shown::Not => Some(true),
            Shown::Outside => None,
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
        let speck = self.limits.speck;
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
                return false;
            }
        }
        true
    }

    /// Whether each loop has the region covered on its left and never covered on its right, on
    /// every stretch between where the loops come within `2 near` of each other.
    fn sides(&mut self, grid: &[f64]) -> Option<()> {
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
                    gap.min(round) <= 4.0 * reach
                };
                let mut is_close = false;
                self.outline
                    .visit(&mut |b| to_box(q, b) <= reach + half, &mut |j, d| {
                        is_close = is_close || (!own(j) && apart(*c, d) <= reach);
                    });
                close.push(is_close);
            }
            // the stretches of one kind, cut open where the kind changes
            let turn = (0..close.len())
                .find(|&k| close.get(k) != close.get(if k == 0 { close.len() - 1 } else { k - 1 }))
                .unwrap_or(0);
            let mut stretches: Vec<Vec<usize>> = Vec::new();
            let mut last = None;
            for k in (turn..close.len()).chain(0..turn) {
                let kind = *close.get(k)?;
                if last != Some(kind) {
                    stretches.push(Vec::new());
                    last = Some(kind);
                }
                stretches.last_mut()?.push(k);
            }
            let mut seen = [false; 2];
            for ks in &stretches {
                for (side, seen) in seen.iter_mut().enumerate() {
                    let left = side == 0;
                    if let Some(q) = self.beside(&chords, ks, left) {
                        let right = if left {
                            self.outline.winding(q) == 1 && self.cover.covers(q, self.limits.speck)
                        } else {
                            self.outline.winding(q) == 0 && self.cover.never(q, grid)
                        };
                        if !right {
                            return None;
                        }
                        *seen = true;
                    }
                }
            }
            if seen != [true; 2] {
                return None;
            }
        }
        Some(())
    }

    /// A point on one side of the stretch `ks` of a loop, square to one of its chords, as far
    /// out as nothing else of the loops comes nearer than it. `None` where every one of them
    /// has another part of the loops within the distance allowed there.
    fn beside(&self, chords: &[[P2; 2]], ks: &[usize], left: bool) -> Option<P2> {
        let mut best: Option<(f64, P2)> = None;
        for part in 1..8 {
            let Some(c) = ks.get(ks.len() * part / 8).and_then(|&k| chords.get(k)) else {
                continue;
            };
            let e = sub2(c[1], c[0]);
            let l = len2(e);
            if l <= 0.0 {
                continue;
            }
            let n = if left {
                [-e[1] / l, e[0] / l]
            } else {
                [e[1] / l, -e[0] / l]
            };
            let q = mid2(c[0], c[1]);
            let mut out = 1.5 * self.limits.near;
            while out < 1e9 * self.limits.near {
                let p = [q[0] + n[0] * out, q[1] + n[1] * out];
                if self.outline.clearance(p, out) < 0.9 * out {
                    break;
                }
                if best.is_none_or(|(b, _)| out > b) {
                    best = Some((out, p));
                }
                out *= 1.5;
            }
        }
        best.map(|(_, p)| p)
    }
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
    let Some(outline) = Outline::of(loops, FLAT * limits.near) else {
        return false;
    };
    let mut check = Check {
        outline,
        cover,
        limits,
        cells: 0,
        unshown: Vec::new(),
    };
    shown(&mut check, polygon, grid).is_some() && check.only_specks()
}

fn shown(check: &mut Check<'_, '_>, polygon: &[P2], grid: &[f64]) -> Option<()> {
    if check.outline.loops.is_empty() {
        return None;
    }
    check.sides(grid)?;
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
}
