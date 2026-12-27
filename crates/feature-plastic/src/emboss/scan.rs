//! Spatial pre-filters for the scans of [`super::join_touching`] and [`super::validate_profiles`].
//!
//! Every filter here only decides which candidates the original test still has to look at: the
//! test itself (the distance, `same`, `segs_meet`, `contains` ... as they were) always decides, on
//! the candidates in their original order, so the answer is the one the full scan gave. A filter
//! keeps a candidate unless the test is certain to refuse it, with a margin for rounding. Where
//! that cannot be told (a number that is not finite or is huge, a tolerance that is not a usable
//! number, a segment [`Seg2Geom::check`] refuses, a line pair whose cross product is too noisy
//! for the margin) the filter is not built and the scan runs in full, as before.

use super::{curve_controls, seg_box};
use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_math::SliceSort as _;
use solidcraft_math::prelude::*;

/// Coordinates (and tolerances) past this size, or not finite, keep a scan in its full form.
const LIMIT: f64 = 1e9;
/// What [`Seg2Geom::check`] must accept of a segment for its box to be trusted.
const SEG_LIMIT: f64 = 1e6;
/// Under this many items a scan is not worth indexing.
const SMALL: usize = 16;

/// Counts of the work the scans do, for tests (a gain is shown by counts, not times).
#[cfg(test)]
pub(super) mod count {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Counts {
        /// Pairs of boundary edges whose intersection and closeness were worked out.
        pub edge_pairs: u64,
        /// Calls of `segs_meet` from a pair (the entry of each, not its halvings).
        pub meet_entries: u64,
        /// Calls of `segs_meet` in all, halvings included.
        pub segs_meet: u64,
        /// Calls of `points_along_segment`.
        pub along_calls: u64,
        /// Points `points_along_segment` was given in all.
        pub along_points: u64,
        /// Pairs of cut pieces tried by `same`.
        pub same_pairs: u64,
        /// Pieces whose start was measured against a loop's end while closing it.
        pub close_probes: u64,
        /// Calls of a loop's or a region's `contains`.
        pub contains_calls: u64,
    }

    thread_local! {
        static COUNTS: Cell<Counts> = const { Cell::new(Counts { edge_pairs: 0, meet_entries: 0, segs_meet: 0, along_calls: 0, along_points: 0, same_pairs: 0, close_probes: 0, contains_calls: 0 }) };
    }

    pub(crate) fn bump(f: impl FnOnce(&mut Counts)) {
        COUNTS.with(|c| {
            let mut v = c.get();
            f(&mut v);
            c.set(v);
        });
    }

    /// The counts so far on this thread, which start again from zero.
    pub(crate) fn take() -> Counts {
        COUNTS.with(|c| c.replace(Counts::default()))
    }
}

/// The kernel's `points_along_segment`, counted.
pub(super) fn along(a: Vec2, b: Vec2, points: &[Vec2], tol: f64) -> Vec<f64> {
    #[cfg(test)]
    count::bump(|c| {
        c.along_calls += 1;
        c.along_points += points.len() as u64;
    });
    solidcraft_kernel::affine::points_along_segment(a, b, points, tol)
}

/// `lp.contains(p)`, counted.
pub(super) fn loop_contains(lp: &Loop2, p: Vec2) -> bool {
    #[cfg(test)]
    count::bump(|c| c.contains_calls += 1);
    lp.contains(p)
}

/// `region.contains(p)`, counted.
pub(super) fn region_contains(r: &Region2, p: Vec2) -> bool {
    #[cfg(test)]
    count::bump(|c| c.contains_calls += 1);
    r.contains(p)
}

/// An axis-aligned box.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Rect {
    pub(super) fn point(p: Vec2) -> Rect {
        Rect { x0: p.x, y0: p.y, x1: p.x, y1: p.y }
    }
    fn of_seg(s: &Seg2) -> Rect {
        let (l, h) = seg_box(s);
        Rect { x0: l.x, y0: l.y, x1: h.x, y1: h.y }
    }
    fn grown(self, m: f64) -> Rect {
        Rect { x0: self.x0 - m, y0: self.y0 - m, x1: self.x1 + m, y1: self.y1 + m }
    }
    fn meets(self, o: Rect) -> bool {
        self.x0 <= o.x1 && o.x0 <= self.x1 && self.y0 <= o.y1 && o.y0 <= self.y1
    }
    fn union(self, o: Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    /// Finite and of a size the margins below make sense for.
    fn usable(self) -> bool {
        [self.x0, self.y0, self.x1, self.y1].iter().all(|v| v.is_finite() && v.abs() <= LIMIT)
    }
    fn reach(self) -> f64 {
        self.x0.abs().max(self.y0.abs()).max(self.x1.abs()).max(self.y1.abs())
    }
}

/// Whether `tol` is a number the margins can be built from.
fn tolerance_usable(tol: f64) -> bool {
    tol.is_finite() && (0.0..=LIMIT).contains(&tol)
}

/// A uniform grid over boxes: which boxes meet a query box, in ascending order.
pub(super) struct Index {
    rects: Vec<Rect>,
    x0: f64,
    y0: f64,
    inv: f64,
    nx: usize,
    ny: usize,
    start: Vec<usize>,
    items: Vec<usize>,
}

/// The cells `r` covers: columns `a..=b` and rows `c..=d`, clamped to the grid (the cell of a
/// value is monotone in it, so a box's cells hold every box that meets it).
fn span(r: &Rect, x0: f64, y0: f64, inv: f64, nx: usize, ny: usize) -> (usize, usize, usize, usize) {
    let cell = |v: f64, lo: f64, count: usize| (((v - lo) * inv).floor().max(0.0) as usize).min(count.saturating_sub(1));
    (cell(r.x0, x0, nx), cell(r.x1, x0, nx), cell(r.y0, y0, ny), cell(r.y1, y0, ny))
}

impl Index {
    /// `None` for no box, or a box that is not finite or is huge.
    pub(super) fn new(rects: Vec<Rect>) -> Option<Index> {
        let first = *rects.first()?;
        if rects.iter().any(|r| !r.usable()) {
            return None;
        }
        let all = rects.iter().fold(first, |a, r| a.union(*r));
        let (w, h) = (all.x1 - all.x0, all.y1 - all.y0);
        let mut side = (w * h / rects.len() as f64).sqrt().max(w.max(h) / 1024.0);
        if side.is_nan() || side <= 0.0 {
            side = 1.0;
        }
        let dims = |s: f64| ((w / s).floor() as usize + 1, (h / s).floor() as usize + 1);
        let (mut nx, mut ny) = dims(side);
        while nx.saturating_mul(ny) > 4 * rects.len() + 16 {
            side *= 1.5;
            (nx, ny) = dims(side);
        }
        let inv = 1.0 / side;
        let spans: Vec<(usize, usize, usize, usize)> = rects.iter().map(|r| span(r, all.x0, all.y0, inv, nx, ny)).collect();
        let mut start = vec![0usize; nx * ny + 1];
        for &(a, b, c, d) in &spans {
            for cy in c..=d {
                for cx in a..=b {
                    start[cy * nx + cx + 1] += 1;
                }
            }
        }
        let mut sum = 0;
        for slot in &mut start {
            sum += *slot;
            *slot = sum;
        }
        let mut items = vec![0usize; start[nx * ny]];
        let mut next = start.clone();
        for (id, &(a, b, c, d)) in spans.iter().enumerate() {
            for cy in c..=d {
                for cx in a..=b {
                    items[next[cy * nx + cx]] = id;
                    next[cy * nx + cx] += 1;
                }
            }
        }
        Some(Index { rects, x0: all.x0, y0: all.y0, inv, nx, ny, start, items })
    }

    /// The ids of the boxes that meet `q`, ascending.
    pub(super) fn query(&self, q: Rect, out: &mut Vec<usize>) {
        out.clear();
        if !q.x0.is_finite() || !q.y0.is_finite() || !q.x1.is_finite() || !q.y1.is_finite() {
            out.extend(0..self.rects.len());
            return;
        }
        let (a, b, c, d) = span(&q, self.x0, self.y0, self.inv, self.nx, self.ny);
        for cy in c..=d {
            for cx in a..=b {
                let cell = cy * self.nx + cx;
                let (Some(&lo), Some(&hi)) = (self.start.get(cell), self.start.get(cell + 1)) else { continue };
                for &id in self.items.get(lo..hi).unwrap_or(&[]) {
                    if self.rects.get(id).is_some_and(|r| r.meets(q)) {
                        out.push(id);
                    }
                }
            }
        }
        out.sort_erased();
        out.dedup();
    }
}

/// The points a line is cut at: the ends of the lines, with the lines near each one.
pub(super) struct Ends<'a> {
    pts: &'a [Vec2],
    index: Option<Index>,
    pad: f64,
}

impl<'a> Ends<'a> {
    pub(super) fn new(pts: &'a [Vec2], tol: f64) -> Ends<'a> {
        let index = (pts.len() >= SMALL && tolerance_usable(tol)).then(|| Index::new(pts.iter().map(|p| Rect::point(*p)).collect())).flatten();
        let reach = pts.iter().fold(0.0f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
        // A point cut at lies within `tol` of the segment's line and between its ends: within
        // `tol` of its box. The rest is rounding, far below a billionth of the reach.
        Ends { pts, index, pad: 2.0 * tol + 1e-9 * reach }
    }

    /// `points_along_segment(a, b, ends, tol)`, from the ends near the segment alone.
    pub(super) fn along(&self, a: Vec2, b: Vec2, tol: f64, near: &mut Vec<usize>, picked: &mut Vec<Vec2>) -> Vec<f64> {
        let Some(index) = &self.index else { return along(a, b, self.pts, tol) };
        let q = Rect { x0: a.x.min(b.x), y0: a.y.min(b.y), x1: a.x.max(b.x), y1: a.y.max(b.y) }.grown(self.pad);
        if !q.usable() {
            return along(a, b, self.pts, tol);
        }
        index.query(q, near);
        picked.clear();
        picked.extend(near.iter().filter_map(|&k| self.pts.get(k).copied()));
        along(a, b, picked, tol)
    }
}

/// How a piece is matched when it is cancelled against another: lines with lines, arcs with
/// arcs, splines with splines, from the end of one to the start of the other.
fn match_keys(s: &Seg2) -> (u8, Vec2, Vec2) {
    match s {
        Seg2::Line { .. } => (0, s.start(), s.end()),
        Seg2::Arc { .. } => (1, s.start(), s.end()),
        _ => match curve_controls(s) {
            Some((p, _)) => (2, p.first().copied().unwrap_or_default(), p.last().copied().unwrap_or_default()),
            None => (3, s.start(), s.end()),
        },
    }
}

/// The pieces cancelled in pairs: for each piece not yet gone, in order, the first later piece not
/// gone that `same` says runs back over it, both then gone. `same` needs the start of the first
/// within `tol` of the end of the second (of the same kind), so only the pieces whose end is
/// near that start are tried, in order.
pub(super) fn cancel_pairs(cut: &[(Seg2, Vec<usize>)], tol: f64, same: &dyn Fn(&Seg2, &Seg2) -> bool) -> Vec<bool> {
    let n = cut.len();
    let mut gone = vec![false; n];
    let keys: Vec<(u8, Vec2, Vec2)> = cut.iter().map(|(s, _)| match_keys(s)).collect();
    let index = (n >= SMALL && tolerance_usable(tol)).then(|| Index::new(keys.iter().map(|k| Rect::point(k.2)).collect())).flatten();
    let reach = keys.iter().fold(0.0f64, |m, k| m.max(k.1.x.abs()).max(k.1.y.abs()).max(k.2.x.abs()).max(k.2.y.abs()));
    let pad = 2.0 * tol + 1e-9 * reach;
    let mut near: Vec<usize> = Vec::new();
    for i in 0..n {
        if gone[i] {
            continue;
        }
        let (Some((s, _)), Some(key)) = (cut.get(i), keys.get(i)) else { continue };
        let mut found = None;
        match &index {
            Some(ix) if Rect::point(key.1).grown(pad).usable() => {
                ix.query(Rect::point(key.1).grown(pad), &mut near);
                for &j in &near {
                    let (Some((t, _)), Some(other)) = (cut.get(j), keys.get(j)) else { continue };
                    if j <= i || gone[j] || other.0 != key.0 {
                        continue;
                    }
                    #[cfg(test)]
                    count::bump(|c| c.same_pairs += 1);
                    if same(s, t) {
                        found = Some(j);
                        break;
                    }
                }
            }
            _ => {
                for (j, (t, _)) in cut.iter().enumerate().skip(i + 1) {
                    if gone[j] {
                        continue;
                    }
                    #[cfg(test)]
                    count::bump(|c| c.same_pairs += 1);
                    if same(s, t) {
                        found = Some(j);
                        break;
                    }
                }
            }
        }
        if let Some(j) = found {
            gone[i] = true;
            gone[j] = true;
        }
    }
    gone
}

/// The starts of the pieces a loop is closed from.
pub(super) struct Starts {
    pts: Vec<Vec2>,
    index: Option<Index>,
    pad: f64,
}

impl Starts {
    pub(super) fn new(pts: Vec<Vec2>, tol: f64) -> Starts {
        let index = (pts.len() >= SMALL && tolerance_usable(tol)).then(|| Index::new(pts.iter().map(|p| Rect::point(*p)).collect())).flatten();
        let reach = pts.iter().fold(0.0f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
        Starts { pts, index, pad: 2.0 * tol + 1e-9 * reach }
    }

    /// The first piece not `used` whose start is within `tol` of `end`.
    pub(super) fn first_near(&self, end: Vec2, tol: f64, used: &[bool], near: &mut Vec<usize>) -> Option<usize> {
        let q = Rect::point(end).grown(self.pad);
        match &self.index {
            Some(ix) if q.usable() => {
                ix.query(q, near);
                near.iter().copied().find(|&j| {
                    !used.get(j).copied().unwrap_or(true)
                        && self.pts.get(j).is_some_and(|p| {
                            #[cfg(test)]
                            count::bump(|c| c.close_probes += 1);
                            p.dist(end) <= tol
                        })
                })
            }
            _ => (0..self.pts.len()).find(|&j| {
                !used.get(j).copied().unwrap_or(true)
                    && self.pts.get(j).is_some_and(|p| {
                        #[cfg(test)]
                        count::bump(|c| c.close_probes += 1);
                        p.dist(end) <= tol
                    })
            }),
        }
    }
}

/// The reach of a loop's boxes and the box of the loop: `None` for an empty loop or a segment
/// [`Seg2Geom::check`] refuses (so that its boxes, and those of its polyline, can be trusted).
fn loop_box(lp: &Loop2) -> Option<(Rect, f64)> {
    let mut all: Option<Rect> = None;
    let mut reach = 0.0f64;
    for s in &lp.segs {
        s.check(SEG_LIMIT).ok()?;
        let r = Rect::of_seg(s);
        reach = reach.max(r.reach());
        if let Seg2::Arc { center, radius, .. } = *s {
            reach = reach.max(center.x.abs().max(center.y.abs()) + radius);
        }
        all = Some(all.map_or(r, |a| a.union(r)));
    }
    Some((all?, reach))
}

/// Loops with their boxes and first points: which loops' boxes hold a point, and which later loops
/// to try a pair of containment tests against. A loop holds no point outside its box (its
/// polyline lies in it, up to rounding; an even-odd ray test of a point outside the box counts
/// no crossing, or all of a closed ring's, an even number).
pub(super) struct LoopSet {
    n: usize,
    rects: Vec<Rect>,
    firsts: Vec<Vec2>,
    boxes: Option<Index>,
    points: Option<Index>,
    pad: f64,
}

impl LoopSet {
    pub(super) fn new(loops: &[&Loop2], tol: f64) -> LoopSet {
        let plain = |n| LoopSet { n, rects: Vec::new(), firsts: Vec::new(), boxes: None, points: None, pad: 0.0 };
        let n = loops.len();
        if n < SMALL || !tolerance_usable(tol) {
            return plain(n);
        }
        let mut rects = Vec::new();
        let mut firsts = Vec::new();
        let mut reach = 0.0f64;
        for lp in loops {
            let (Some((r, e)), Some(first)) = (loop_box(lp), lp.segs.first()) else { return plain(n) };
            rects.push(r);
            firsts.push(first.start());
            reach = reach.max(e);
        }
        let boxes = Index::new(rects.clone());
        let points = Index::new(firsts.iter().map(|p| Rect::point(*p)).collect());
        if boxes.is_none() || points.is_none() || firsts.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return plain(n);
        }
        LoopSet { n, rects, firsts, boxes, points, pad: 2.0 * tol + 1e-8 * reach }
    }

    /// The loops whose box may hold `p`, ascending; all of them where there is no index.
    pub(super) fn holding(&self, p: Vec2, out: &mut Vec<usize>) {
        match &self.boxes {
            Some(ix) if Rect::point(p).grown(self.pad).usable() => ix.query(Rect::point(p).grown(self.pad), out),
            _ => {
                out.clear();
                out.extend(0..self.n);
            }
        }
    }

    /// The loops after `h` that a pair with `h` must try: the first point of one lies in the
    /// box of the other; ascending. All the later ones where there is no index.
    pub(super) fn after(&self, h: usize, out: &mut Vec<usize>) {
        let (Some(boxes), Some(points), Some(rect), Some(first)) = (&self.boxes, &self.points, self.rects.get(h), self.firsts.get(h)) else {
            out.clear();
            out.extend(h + 1..self.n);
            return;
        };
        let mut other: Vec<usize> = Vec::new();
        points.query(rect.grown(self.pad), out);
        boxes.query(Rect::point(*first).grown(self.pad), &mut other);
        out.extend(other);
        out.retain(|&o| o > h);
        out.sort_erased();
        out.dedup();
    }
}

/// Whether `hit` holds for some pair `k < m` of the segments, tried in the order of the pairs
/// until one does. The pairs it does not try are those whose boxes lie apart by more than the
/// test can bring together:
///
/// * a pair with a curve: `segs_meet` refuses it when its boxes lie more than `tol` apart (its
///   first test, on the same boxes), and a segment's end within `tol` of the other (a point of
///   it, in its box) puts the boxes within `tol` of each other, with rounding;
/// * two lines: the same, and their crossing test. It divides by the cross product of the two
///   directions, which is only `tol^2` or more where the lines are not nearly parallel, if the
///   product's own rounding error (`16 eps` of the longest line squared) stays under a quarter
///   of that; then the parameters it finds are off by at most `64 eps L (S + L) / tol^2`
///   (`L` the longest line, `S` the largest coordinate), so the points they name on the two lines
///   lie within `128 eps L^2 (S + L) / tol^2` of each other, and lines further apart than that
///   (here half as much again) do not cross as far as it can tell. Where the error is not under
///   that quarter, the lines are all tried against each other.
pub(super) fn any_edge_pair(segs: &[Seg2], tol: f64, mut hit: impl FnMut(usize, usize) -> bool) -> bool {
    let n = segs.len();
    let Some(plan) = (n >= SMALL).then(|| EdgePlan::new(segs, tol)).flatten() else {
        return (0..n).any(|k| (k + 1..n).any(|m| hit(k, m)));
    };
    let is_line = |k: usize| matches!(segs.get(k), Some(Seg2::Line { .. }));
    let mut near: Vec<usize> = Vec::new();
    for k in 0..n {
        let Some(rect) = plan.rects.get(k) else { continue };
        plan.all.query(rect.grown(plan.near), &mut near);
        for &m in &near {
            if m > k && !(is_line(k) && is_line(m)) && hit(k, m) {
                return true;
            }
        }
        if !is_line(k) {
            continue;
        }
        match (&plan.lines, plan.line_near) {
            (Some(ix), Some(margin)) => {
                ix.query(rect.grown(margin), &mut near);
                for &p in &near {
                    if let Some(&m) = plan.line_ids.get(p)
                        && m > k
                        && hit(k, m)
                    {
                        return true;
                    }
                }
            }
            (None, Some(_)) => {}
            (_, None) => {
                for &m in plan.line_ids.iter().filter(|&&m| m > k) {
                    if hit(k, m) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

struct EdgePlan {
    rects: Vec<Rect>,
    all: Index,
    /// The margin for a pair with a curve.
    near: f64,
    line_ids: Vec<usize>,
    lines: Option<Index>,
    /// The margin for two lines; `None` where every pair of lines is tried.
    line_near: Option<f64>,
}

impl EdgePlan {
    fn new(segs: &[Seg2], tol: f64) -> Option<EdgePlan> {
        if !tol.is_finite() || tol <= 0.0 || tol > SEG_LIMIT || segs.iter().any(|s| s.check(SEG_LIMIT).is_err()) {
            return None;
        }
        let rects: Vec<Rect> = segs.iter().map(Rect::of_seg).collect();
        let mut reach = rects.iter().fold(0.0f64, |m, r| m.max(r.reach()));
        let mut longest = 0.0f64;
        let mut line_ids = Vec::new();
        for (k, s) in segs.iter().enumerate() {
            match *s {
                Seg2::Line { a, b } => {
                    line_ids.push(k);
                    longest = longest.max((b - a).len());
                }
                Seg2::Arc { center, radius, .. } => reach = reach.max(center.x.abs().max(center.y.abs()) + radius),
                _ => {}
            }
        }
        let near = 2.0 * tol + 1e-8 * reach;
        let eps = f64::EPSILON;
        let longest = longest * (1.0 + 1e-9);
        let line_near =
            (64.0 * eps * longest * longest <= tol * tol).then(|| near.max(200.0 * eps * longest * longest * (reach + longest) / (tol * tol)));
        let lines = Index::new(line_ids.iter().filter_map(|&k| rects.get(k).copied()).collect());
        Some(EdgePlan { all: Index::new(rects.clone())?, rects, near, line_ids, lines, line_near })
    }
}
