//! Face trimming in the surface chart. Boundary loops are sampled from the exact edge curves,
//! unwrapped across periodic directions, and a point is classified by the parity of boundary
//! crossings on a path to a point known to be inside. Seams (an edge used twice by one face)
//! are crossed twice, so they cancel without special cases.

// Moved from SolidCraft's `crates/geom/src/hlr` as it was, so the move reads line for line against
// it: the pedantic restyling these would ask for waits for a change of its own. A comparison that
// is not true takes the refusing branch, so a NaN is refused too.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::cast_lossless,
    clippy::single_match_else,
    clippy::manual_let_else,
    clippy::semicolon_if_nothing_returned,
    clippy::type_complexity,
    clippy::match_same_arms,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::nonminimal_bool,
    clippy::option_if_let_else,
    clippy::map_unwrap_or,
    clippy::unnecessary_wraps,
    clippy::doc_markdown
)]

use super::body::{Face, Loop, OrientedEdge};
use super::curve::C3;
use super::surface::S3;
use super::vec::V3;
use crate::eval::SurfaceEval;
use crate::math::det;
use crate::math::Vec3;

#[derive(Clone, Debug)]
pub(crate) struct Trim {
    /// Unwrapped chart segments of all loops.
    segs: Vec<([f64; 2], [f64; 2])>,
    period: [Option<f64>; 2],
    /// A point inside the face; `None` when the face covers its whole chart.
    inside: Option<[f64; 2]>,
    /// 3D boundary chords of the curved edges, for distance-to-boundary margins.
    chords: Vec<(Vec3, Vec3)>,
    /// The straight edges, each one chord where its samples would all lie on it, with how it
    /// was sampled ([`Straight`]).
    straight: Vec<Straight>,
    /// Largest distance between an exact boundary curve and its chords.
    pub chord_error: f64,
    pub lo: Vec3,
    pub hi: Vec3,
    /// Why classification is unavailable, if it is.
    pub unsupported: Option<&'static str>,
    /// Index for the two-leg parity path q -> (r.u, q.v) -> r.
    index: Option<Index>,
    /// `chords` on a grid, for boundaries with many of them.
    grid: Option<ChordGrid>,
}

/// A straight edge of the boundary, kept as its one chord: `samples` points evenly from `t0` to
/// `t1` on the segment `a`..`b` (reversed when not `forward`) are the points a curved edge would
/// keep as chords, and [`Trim::chord_starts`] gives them, to the bit, where they are wanted.
#[derive(Clone, Debug)]
struct Straight {
    /// How many of the curved edges' chords come before it in the boundary.
    at: usize,
    a: Vec3,
    b: Vec3,
    t0: f64,
    t1: f64,
    per_break: usize,
    forward: bool,
    /// Its chord: its first and last samples, worked out once.
    ends: (Vec3, Vec3),
}

impl Straight {
    /// The straight edge `a`..`b`, sampled from `t0` to `t1` (in reverse unless `forward`),
    /// `at` chords of curved edges before it.
    fn new(
        at: usize,
        a: Vec3,
        b: Vec3,
        [t0, t1]: [f64; 2],
        per_break: usize,
        forward: bool,
    ) -> Straight {
        let mut s = Straight {
            at,
            a,
            b,
            t0,
            t1,
            per_break,
            forward,
            ends: (a, b),
        };
        let ts = s.params();
        let (first, last) = (
            ts.first().copied().unwrap_or(t0),
            ts.last().copied().unwrap_or(t1),
        );
        s.ends = (s.at(first), s.at(last));
        s
    }

    /// The parameters it was sampled at, in the boundary's order, as [`build`] samples a piece.
    fn params(&self) -> Vec<f64> {
        let mut ts: Vec<f64> = (0..self.per_break)
            .map(|i| self.t0 + (self.t1 - self.t0) * i as f64 / self.per_break as f64)
            .collect();
        ts.push(self.t1);
        if !self.forward {
            ts.reverse();
        }
        ts
    }

    /// The point at `t`, as [`C3::at`] gives a line's.
    fn at(&self, t: f64) -> Vec3 {
        self.a + (self.b - self.a) * t
    }

    /// Its chord: its first and last samples.
    fn chord(&self) -> (Vec3, Vec3) {
        self.ends
    }
}

/// `pts[from..]` with the points dropped that lie on the chart line between the points kept either
/// side of them, within rounding: a run straight in the chart (a line on a plane or along a
/// cylinder, a parallel of a surface of revolution) becomes one segment, and the polygon stays
/// the same. A run whose points pass every three-point test but stray from its one segment, as a
/// very flat curve could, keeps all its points.
fn straighten(pts: &mut Vec<([f64; 2], bool)>, from: usize) {
    let keep = from.min(pts.len());
    let tail = pts.get(keep..).unwrap_or_default().to_vec();
    pts.truncate(keep);
    let tol =
        |a: [f64; 2], b: [f64; 2]| 1e-12 * (1. + a[0].abs() + a[1].abs() + b[0].abs() + b[1].abs());
    // Whether `m` lies on the segment `a`..`b`, within rounding.
    let on = |a: [f64; 2], m: [f64; 2], b: [f64; 2]| point_segment(m, a, b) <= tol(a, b);
    let mut i = 0;
    let mut kept = Vec::new();
    while let Some(start) = tail.get(i).copied() {
        kept.push(start);
        let mut j = i + 1;
        while let (Some(m), Some(next)) = (tail.get(j), tail.get(j + 1)) {
            if !on(tail.get(j - 1).map_or(start.0, |p| p.0), m.0, next.0) {
                break;
            }
            j += 1;
        }
        let Some(end) = tail.get(j).copied() else {
            break;
        };
        let straight = tail
            .get(i + 1..j)
            .unwrap_or_default()
            .iter()
            .all(|m| on(start.0, m.0, end.0));
        if straight {
            i = j;
        } else {
            kept.extend(tail.get(i + 1..j).unwrap_or_default().iter().copied());
            i = j;
        }
    }
    pts.extend(kept);
}

/// Boundary chords bucketed on a uniform grid over the boundary's box, so a point is checked
/// against the chords around it, not all of them (a circle alone has `trim_samples` per break).
/// Cells are at least as long as the longest chord, so a chord lies in at most two per axis.
#[derive(Clone, Debug)]
struct ChordGrid {
    lo: Vec3,
    cell: f64,
    n: [usize; 3],
    /// (cell, chord) pairs sorted by cell.
    entries: Vec<(u32, u32)>,
}

impl ChordGrid {
    fn new(chords: &[(Vec3, Vec3)], lo: Vec3, hi: Vec3) -> Option<ChordGrid> {
        // A few chords are checked faster one by one than through a grid.
        if chords.len() < 64 || u32::try_from(chords.len()).is_err() {
            return None;
        }
        let ext = hi - lo;
        let longest = chords.iter().map(|(a, b)| a.dist(*b)).fold(0., f64::max);
        let cell = longest
            .max(ext.len() / 256.)
            .max(ext.x.max(ext.y).max(ext.z) / 512.);
        if !(cell > 0. && cell.is_finite()) {
            return None;
        }
        let n =
            [ext.x, ext.y, ext.z].map(|e| ((e / cell).floor() as usize).saturating_add(1).min(513));
        let mut grid = ChordGrid {
            lo,
            cell,
            n,
            entries: Vec::new(),
        };
        for (i, (a, b)) in (0u32..).zip(chords) {
            let (c0, c1) = (grid.cell_of(a.min(*b)), grid.cell_of(a.max(*b)));
            for x in c0[0]..=c1[0] {
                for y in c0[1]..=c1[1] {
                    for z in c0[2]..=c1[2] {
                        grid.entries.push((grid.key([x, y, z]), i));
                    }
                }
            }
        }
        grid.entries.sort_unstable();
        Some(grid)
    }

    fn cell_of(&self, p: Vec3) -> [usize; 3] {
        let at = |v: f64, l: f64, n: usize| {
            (((v - l) / self.cell).floor().max(0.) as usize).min(n.saturating_sub(1))
        };
        [
            at(p.x, self.lo.x, self.n[0]),
            at(p.y, self.lo.y, self.n[1]),
            at(p.z, self.lo.z, self.n[2]),
        ]
    }

    fn key(&self, c: [usize; 3]) -> u32 {
        // At most 513 cells per axis: the key fits in 28 bits.
        ((c[0] * self.n[1] + c[1]) * self.n[2] + c[2]) as u32
    }

    /// Whether a chord touching a cell of the box `p` +- `tol` is within `tol` of `p`; `None`
    /// when that box covers too many cells to be worth it.
    fn near(&self, chords: &[(Vec3, Vec3)], p: Vec3, tol: f64) -> Option<bool> {
        // A little wider than `tol`, so rounding in the distance cannot pick a chord whose
        // nearest point lies in a cell left out.
        let w = tol * (1. + 1e-6);
        let t = Vec3::new(w, w, w);
        let (c0, c1) = (self.cell_of(p - t), self.cell_of(p + t));
        let span = |k: usize| {
            super::vec::at(c1, k)
                .saturating_sub(super::vec::at(c0, k))
                .saturating_add(1)
        };
        if span(0).saturating_mul(span(1)).saturating_mul(span(2)) > 64 {
            return None;
        }
        for x in c0[0]..=c1[0] {
            for y in c0[1]..=c1[1] {
                for z in c0[2]..=c1[2] {
                    let k = self.key([x, y, z]);
                    let first = self.entries.partition_point(|e| e.0 < k);
                    let close = self
                        .entries
                        .get(first..)
                        .unwrap_or_default()
                        .iter()
                        .take_while(|e| e.0 == k)
                        .any(|(_, i)| {
                            chords.get(*i as usize).is_some_and(|(a, b)| {
                                p.x >= a.x.min(b.x) - w
                                    && p.x <= a.x.max(b.x) + w
                                    && p.y >= a.y.min(b.y) - w
                                    && p.y <= a.y.max(b.y) + w
                                    && p.z >= a.z.min(b.z) - w
                                    && p.z <= a.z.max(b.z) + w
                                    && p.dist_to_segment(*a, *b) <= tol
                            })
                        });
                    if close {
                        return Some(true);
                    }
                }
            }
        }
        Some(false)
    }
}

/// The sorted crossings of the vertical line u = r.u, and v-buckets of the non-horizontal
/// segments shifted across periods near the inside point.
#[derive(Clone, Debug)]
struct Index {
    non_horizontal: Vec<([f64; 2], [f64; 2])>,
    vcross: Vec<f64>,
    buckets: Vec<Vec<u32>>,
    v0: f64,
    v1: f64,
    dv: f64,
}

fn spans(x: f64, a: f64, b: f64) -> bool {
    (a <= x && x < b) || (b <= x && x < a)
}

fn index(segs: &[([f64; 2], [f64; 2])], period: [Option<f64>; 2], r: [f64; 2]) -> Index {
    let shifts = |k: usize| -> Vec<f64> {
        let Some(p) = super::vec::at(period, k) else {
            return vec![0.];
        };
        let (lo, hi) = segs.iter().fold((f64::MAX, f64::MIN), |(lo, hi), (a, b)| {
            (
                lo.min(super::vec::at(*a, k)).min(super::vec::at(*b, k)),
                hi.max(super::vec::at(*a, k)).max(super::vec::at(*b, k)),
            )
        });
        let k0 = ((super::vec::at(r, k) - p - hi) / p).floor() as i64;
        let k1 = ((super::vec::at(r, k) + p - lo) / p).ceil() as i64;
        (k0.max(-8)..=k1.min(8)).map(|i| i as f64 * p).collect()
    };
    let mut vcross = Vec::new();
    let mut non_horizontal = Vec::new();
    let (mut v0, mut v1, mut span_sum) = (f64::MAX, f64::MIN, 0.0f64);
    let v_shifts = shifts(1);
    for dx in shifts(0) {
        for &dy in &v_shifts {
            for (a, b) in segs {
                let a = [a[0] + dx, a[1] + dy];
                let b = [b[0] + dx, b[1] + dy];
                if spans(r[0], a[0], b[0]) {
                    vcross.push(a[1] + (b[1] - a[1]) * (r[0] - a[0]) / (b[0] - a[0]));
                }
                // Horizontal rims still cross the vertical leg. Keep only their crossings,
                // since they cannot cross the horizontal leg or appear in a v-bucket.
                if a[1] != b[1] {
                    v0 = v0.min(a[1]).min(b[1]);
                    v1 = v1.max(a[1]).max(b[1]);
                    span_sum += (b[1] - a[1]).abs();
                    non_horizontal.push((a, b));
                }
            }
        }
    }
    vcross.sort_by(f64::total_cmp);
    let non_horiz = non_horizontal.len();
    let (buckets, v0, v1, dv) = if non_horiz == 0 || !(v0 < v1) {
        (Vec::new(), 0., 0., 1.)
    } else {
        // Choose bucket width near the mean vertical segment span so total bucket entries stay
        // O(non_horiz) while keeping per-bucket scans small on dense circular boundaries.
        let avg_span = span_sum / non_horiz as f64;
        let by_span = if avg_span > 0. {
            ((v1 - v0) / avg_span).ceil() as usize
        } else {
            1
        };
        let min_n = ((non_horiz as f64).sqrt().ceil() as usize).max(1);
        let n = by_span.max(min_n).min(non_horiz).clamp(1, 4096);
        let dv = ((v1 - v0) / n as f64).max(1e-300);
        let mut buckets = vec![Vec::new(); n];
        for (i, (a, b)) in non_horizontal.iter().enumerate() {
            let k0 = (((a[1].min(b[1]) - v0) / dv).floor().max(0.) as usize).min(n - 1);
            let k1 = (((a[1].max(b[1]) - v0) / dv).floor().max(0.) as usize).min(n - 1);
            for bucket in buckets.iter_mut().take(k1 + 1).skip(k0) {
                bucket.push(i as u32);
            }
        }
        (buckets, v0, v1, dv)
    };
    Index {
        non_horizontal,
        vcross,
        buckets,
        v0,
        v1,
        dv,
    }
}

/// Every use of an edge in a face's loops.
pub(crate) fn uses(face: &Face) -> impl Iterator<Item = &OrientedEdge> {
    face.loops.iter().flat_map(|l| match l {
        Loop::Edges { edges } => edges.as_slice(),
        Loop::Vertex { .. } => &[],
    })
}

/// +1 where the chart's normal is the natural normal of the face's parameters, which its loops
/// are stored against, and -1 where it is the other side (a form turned against its label, a
/// recognised patch's own chart): the side the face is on, walking its loops in the chart.
fn loops_left(face: &Face, surface: &S3) -> f64 {
    let [[u0, u1], [v0, v1]] = face.domain;
    let natural = SurfaceEval::new(face.parameters())
        .ok()
        .and_then(|s| s.derivs(0.5 * (u0 + u1), 0.5 * (v0 + v1)));
    let along = natural.and_then(|(p, su, sv)| {
        let chart = surface.inverse(p, None).and_then(|uv| surface.normal(uv))?;
        Some(su.cross(sv).dot(chart))
    });
    if along.is_some_and(|a| a < 0.) {
        -1.
    } else {
        1.
    }
}

fn lift(x: f64, near: f64, p: Option<f64>) -> f64 {
    match p {
        Some(p) if p > 0. => x + p * ((near - x) / p).round(),
        _ => x,
    }
}

pub(crate) fn build(face: &Face, edges: &[C3], surface: &S3, per_break: usize) -> Trim {
    let period = surface.periods();
    let mut segs = Vec::new();
    let mut seam = Vec::new();
    let mut chords = Vec::new();
    let mut straight = Vec::new();
    let mut chord_error = 0f64;
    let (mut lo, mut hi) = (
        Vec3::new(f64::MAX, f64::MAX, f64::MAX),
        Vec3::new(f64::MIN, f64::MIN, f64::MIN),
    );
    let mut counts = std::collections::BTreeMap::new();
    for u in uses(face) {
        *counts.entry(u.edge).or_insert(0usize) += 1;
    }
    let mut area_u = 0.; // -loop integral of v du
    let mut area_v = 0.; // loop integral of u dv
    let mut wraps = [false; 2];
    let mut unsupported = None;
    for lp in &face.loops {
        // A vertex loop (a pole) bounds nothing in the chart.
        let Loop::Edges { edges: lp } = lp else {
            continue;
        };
        let mut pts: Vec<([f64; 2], bool)> = Vec::new();
        let mut hint: Option<[f64; 2]> = None;
        for u in lp {
            let Some(c) = edges.get(u.edge as usize) else {
                unsupported = Some("edge reference");
                continue;
            };
            let is_seam = counts.get(&u.edge).copied().unwrap_or(0) > 1;
            let mut ts = Vec::new();
            let b = c.breaks();
            for w in b.windows(2) {
                let (Some(t0), Some(t1)) = (w.first(), w.get(1)) else {
                    continue;
                };
                for i in 0..per_break {
                    ts.push(t0 + (t1 - t0) * i as f64 / per_break as f64);
                }
            }
            if let Some(last) = b.last() {
                ts.push(*last);
            }
            if !u.forward {
                ts.reverse();
            }
            // A straight edge is its one chord ([`Straight`]); a curved one keeps every chord.
            let pieces = b.windows(2).count();
            let is_straight = match c {
                C3::Line { a: from, b: to } if pieces == 1 => {
                    straight.push(Straight::new(
                        chords.len(),
                        *from,
                        *to,
                        c.domain(),
                        per_break,
                        u.forward,
                    ));
                    true
                }
                _ => false,
            };
            let from = pts.len();
            let mut prev3: Option<(f64, Vec3)> = None;
            for t in ts {
                let p = c.at(t);
                lo = lo.min(p);
                hi = hi.max(p);
                if let (Some((tp, q)), false) = (prev3, is_straight) {
                    chords.push((q, p));
                    let m = c.at(0.5 * (t + tp));
                    chord_error = chord_error.max(m.dist_to_segment(q, p));
                }
                prev3 = Some((t, p));
                let Some(mut uv) = surface.inverse(p, hint) else {
                    unsupported = Some("boundary point off its surface");
                    continue;
                };
                if let Some(h) = hint {
                    uv = [lift(uv[0], h[0], period[0]), lift(uv[1], h[1], period[1])];
                }
                hint = Some(uv);
                pts.push((uv, is_seam));
            }
            straighten(&mut pts, from);
        }
        let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) else {
            continue;
        };
        // Close the loop at the lifted copy of its start (a wrapping loop ends a period away).
        let close = [
            lift(first.0[0], last.0[0], period[0]),
            lift(first.0[1], last.0[1], period[1]),
        ];
        for k in 0..2 {
            if (super::vec::at(close, k) - super::vec::at(first.0, k)).abs() > 1e-9 {
                super::vec::set(&mut wraps, k, true);
            }
        }
        pts.push((close, last.1));
        for w in pts.windows(2) {
            let (Some((a, _)), Some((b, s))) = (w.first(), w.get(1)) else {
                continue;
            };
            area_u -= 0.5 * (a[1] + b[1]) * (b[0] - a[0]);
            area_v += 0.5 * (a[0] + b[0]) * (b[1] - a[1]);
            segs.push((*a, *b));
            seam.push(*s);
        }
    }
    let area = match wraps {
        [true, true] => {
            unsupported = unsupported.or(Some("loops wrap in both chart directions"));
            0.
        }
        [false, true] => area_v,
        _ => area_u,
    };
    let net = segs.iter().fold([0f64; 2], |n, (a, b)| {
        [n[0] + b[0] - a[0], n[1] + b[1] - a[1]]
    });
    let open = (0..2)
        .any(|k| super::vec::at(period, k).is_some_and(|p| super::vec::at(net, k).abs() > 0.5 * p));
    // Loops are stored relative to the surface's natural normal, where the face is on
    // the loops' left (the B-rep convention). `loops_left` returns +1 when the chart's
    // normal is the natural normal (face is to the left) and -1 when reversed (face is
    // to the right). We must not rely on `area.signum()`: for faces on closed surfaces
    // with only inner hole loops (e.g. a sphere with a hole), the loop is clockwise so
    // chart area is negative, which would erroneously flip sigma into the void.
    let sigma = loops_left(face, surface);
    let dom = surface.domain();
    // Inside point: beside the longest non-seam segment, on the face's side.
    let mut inside = None;
    let real: Vec<usize> = (0..segs.len())
        .filter(|i| !seam.get(*i).copied().unwrap_or(true))
        .collect();
    if !real.is_empty() && (open || area != 0.) {
        let len = |i: usize| {
            segs.get(i).map_or(0., |(a, b)| {
                (det::powi(b[0] - a[0], 2) + det::powi(b[1] - a[1], 2)).sqrt()
            })
        };
        let best = real
            .iter()
            .copied()
            .max_by(|a, b| len(*a).total_cmp(&len(*b)));
        if let Some((a, b)) = best.and_then(|i| segs.get(i)) {
            let m = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
            let l = (det::powi(b[0] - a[0], 2) + det::powi(b[1] - a[1], 2)).sqrt();
            let n = [-(b[1] - a[1]) / l * sigma, (b[0] - a[0]) / l * sigma];
            // Stay well inside: a quarter of the distance to any other boundary piece.
            let mut room = l;
            for (j, (c, e)) in segs.iter().enumerate() {
                if Some(j) == best {
                    continue;
                }
                for (dx, dy) in shifts(period) {
                    let (c2, e2) = ([c[0] + dx, c[1] + dy], [e[0] + dx, e[1] + dy]);
                    room = room.min(point_segment(m, c2, e2));
                }
            }
            let delta = 0.25 * room;
            // At most half way to the chart's domain edge, so a face hugging that edge (a cone's
            // tip) keeps its point; a loop on the edge itself has no room on the outer side.
            let step = |dir: [f64; 2]| {
                let mut s = delta;
                for (((d, &c), &mk), p) in dom.iter().zip(&dir).zip(&m).zip(&period) {
                    if p.is_some() {
                        continue;
                    }
                    if c < 0. {
                        s = s.min(0.5 * (mk - d[0]) / -c);
                    } else if c > 0. {
                        s = s.min(0.5 * (d[1] - mk) / c);
                    }
                }
                s
            };
            let flip = [-n[0], -n[1]];
            let pick = [(n, step(n)), (flip, step(flip))]
                .into_iter()
                .find(|(_, s)| *s > 0. && s.is_finite());
            if let Some((dir, s)) = pick {
                inside = Some([m[0] + dir[0] * s, m[1] + dir[1] * s]);
            }
        }
        if inside.is_none() {
            unsupported = unsupported.or(Some("no room for an inside reference point"));
        }
    }
    let index = inside.map(|r| index(&segs, period, r));
    let grid = ChordGrid::new(&chords, lo, hi);
    Trim {
        segs,
        period,
        inside,
        chords,
        straight,
        chord_error,
        lo,
        hi,
        unsupported,
        index,
        grid,
    }
}

fn shifts(period: [Option<f64>; 2]) -> Vec<(f64, f64)> {
    let ks = |p: Option<f64>| p.map_or_else(|| vec![0.], |p| vec![-p, 0., p]);
    let mut out = Vec::new();
    for dx in ks(period[0]) {
        for dy in ks(period[1]) {
            out.push((dx, dy));
        }
    }
    out
}

fn point_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
    let l2 = ex * ex + ey * ey;
    let t = if l2 > 0. {
        (((p[0] - a[0]) * ex + (p[1] - a[1]) * ey) / l2).clamp(0., 1.)
    } else {
        0.
    };
    (det::powi(a[0] + t * ex - p[0], 2) + det::powi(a[1] + t * ey - p[1], 2)).sqrt()
}

impl Trim {
    /// An estimate of the heap the trim holds: its boundary in the chart and in space, and the
    /// indexes over them. A circle alone is `trim_samples` chords per break.
    pub(crate) fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        let index = self.index.as_ref().map_or(0, |ix| {
            ix.non_horizontal.capacity() * size_of::<([f64; 2], [f64; 2])>()
                + ix.vcross.capacity() * size_of::<f64>()
                + ix.buckets
                    .iter()
                    .map(|b| b.capacity() * size_of::<u32>() + size_of::<Vec<u32>>())
                    .sum::<usize>()
        });
        let grid = self
            .grid
            .as_ref()
            .map_or(0, |g| g.entries.capacity() * size_of::<(u32, u32)>());
        self.segs.capacity() * size_of::<([f64; 2], [f64; 2])>()
            + self.chords.capacity() * size_of::<(Vec3, Vec3)>()
            + self.straight.capacity() * size_of::<Straight>()
            + index
            + grid
    }

    /// How many segments the boundary is in the chart.
    #[cfg(test)]
    pub(crate) fn segment_count(&self) -> usize {
        self.segs.len()
    }

    /// The boundary in space: each curved edge's chords, then each straight edge as its one chord.
    pub fn boundary_chords(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        self.chords
            .iter()
            .copied()
            .chain(self.straight.iter().map(Straight::chord))
    }

    /// The start of every chord of the boundary in its order, a straight edge's as if it were
    /// sampled as a curved one is ([`Straight`]): the points a search for where a curve meets the
    /// boundary starts from.
    pub fn chord_starts(&self) -> Vec<Vec3> {
        let mut out = Vec::new();
        let mut straight = self.straight.iter().peekable();
        for i in 0..=self.chords.len() {
            while let Some(s) = straight.next_if(|s| s.at == i) {
                let ts = s.params();
                out.extend(ts.iter().take(ts.len().saturating_sub(1)).map(|t| s.at(*t)));
            }
            if let Some((q, _)) = self.chords.get(i) {
                out.push(*q);
            }
        }
        out
    }

    /// Whether chart point `uv` lies inside the face; `None` when the trim is unsupported.
    /// Parity of boundary crossings on the path q -> (r.u, q.v) -> r to the inside point r.
    pub fn contains(&self, uv: [f64; 2]) -> Option<bool> {
        if self.unsupported.is_some() {
            return None;
        }
        let (Some(r), Some(ix)) = (self.inside, self.index.as_ref()) else {
            return Some(true);
        };
        let q = [
            lift(uv[0], r[0], self.period[0]),
            lift(uv[1], r[1], self.period[1]),
        ];
        let mut crossings = 0usize;
        // Horizontal leg at v = q.v between q.u and r.u. Outside [v0, v1) no non-horizontal
        // segment can span q.v.
        if !ix.buckets.is_empty() && q[1] >= ix.v0 && q[1] < ix.v1 {
            let (ulo, uhi) = (q[0].min(r[0]), q[0].max(r[0]));
            let k = (((q[1] - ix.v0) / ix.dv).floor().max(0.) as usize)
                .min(ix.buckets.len().saturating_sub(1));
            for i in ix.buckets.get(k).map(Vec::as_slice).unwrap_or(&[]) {
                let Some((a, b)) = ix.non_horizontal.get(*i as usize) else {
                    continue;
                };
                if spans(q[1], a[1], b[1]) {
                    let u = a[0] + (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]);
                    if u > ulo && u <= uhi {
                        crossings += 1;
                    }
                }
            }
        }
        // Vertical leg at u = r.u between q.v and r.v.
        let (vlo, vhi) = (q[1].min(r[1]), q[1].max(r[1]));
        let first = ix.vcross.partition_point(|v| *v <= vlo);
        let last = ix.vcross.partition_point(|v| *v <= vhi);
        crossings += last.saturating_sub(first);
        Some(crossings % 2 == 0)
    }

    /// The chart box of the unwrapped boundary.
    pub fn uv_bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        let mut it = self.segs.iter().flat_map(|(a, b)| [a, b]);
        let first = *it.next()?;
        Some(it.fold((first, first), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1])],
                [hi[0].max(p[0]), hi[1].max(p[1])],
            )
        }))
    }

    /// Whether a 3D point is within `tol` of the sampled boundary: the boundary's box first,
    /// then the chords around the point (all of them for a short boundary or a wide `tol`).
    pub fn near(&self, p: Vec3, tol: f64) -> bool {
        let out = (self.lo - p).max(p - self.hi).max(Vec3::new(0., 0., 0.));
        if !(out.len() <= tol) {
            return false;
        }
        let curved = match self
            .grid
            .as_ref()
            .and_then(|g| g.near(&self.chords, p, tol))
        {
            Some(close) => close,
            None => self
                .chords
                .iter()
                .any(|(a, b)| p.dist_to_segment(*a, *b) <= tol),
        };
        curved
            || self.straight.iter().any(|s| {
                let (a, b) = s.chord();
                p.dist_to_segment(a, b) <= tol
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{index, straighten};

    /// A run straight in the chart is its two ends; a curved one, and one whose points each lie on
    /// the line through their neighbours but not on the run's one segment, keep every point.
    #[test]
    fn a_run_straight_in_the_chart_is_one_segment() {
        let run = |f: &dyn Fn(f64) -> [f64; 2]| -> Vec<([f64; 2], bool)> {
            (0..=256).map(|i| (f(i as f64 / 256.), false)).collect()
        };
        let mut pts = vec![([9., 9.], true)];
        pts.extend(run(&|t| [1. + 3. * t, 2. - 5. * t]));
        straighten(&mut pts, 1);
        assert_eq!(
            pts,
            [([9., 9.], true), ([1., 2.], false), ([4., -3.], false)]
        );
        let arc = run(&|t| [crate::math::det::cos(t), crate::math::det::sin(t)]);
        let mut pts = arc.clone();
        straighten(&mut pts, 0);
        assert_eq!(pts, arc);
        // Each turn is under rounding, but they add up across the run.
        let flat = run(&|t| [t, 1e-9 * t * t]);
        let mut pts = flat.clone();
        straighten(&mut pts, 0);
        assert_eq!(pts, flat);
    }

    #[test]
    fn horizontal_periodic_rims_keep_crossings_without_segment_copies() {
        let turn = std::f64::consts::TAU;
        let rims = [([0., 0.], [turn, 0.]), ([turn, 1.], [0., 1.])];
        let index = index(&rims, [Some(turn), None], [1., 0.5]);
        assert!(index.non_horizontal.is_empty());
        assert!(index.buckets.is_empty());
        assert_eq!(index.vcross, [0., 1.]);
    }
}
