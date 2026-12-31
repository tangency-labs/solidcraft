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
use std::sync::OnceLock;

/// Polylines one after another: each point is joined to the next one of its run. A segment is
/// named by the place of its first point. A boundary sampled densely is held once as points,
/// not as pairs of points, nor once more per index over it.
#[derive(Clone, Debug)]
struct Runs<P> {
    points: Vec<P>,
    /// One past the last point of each run, ascending.
    ends: Vec<usize>,
}

impl<P: Copy> Runs<P> {
    fn new() -> Self {
        Runs {
            points: Vec::new(),
            ends: Vec::new(),
        }
    }

    /// Ends the run begun after the previous one (an empty run is none).
    fn close_run(&mut self) {
        if self.ends.last().copied().unwrap_or(0) < self.points.len() {
            self.ends.push(self.points.len());
        }
    }

    /// The segments in order, each with the place of its first point.
    fn segments(&self) -> impl Iterator<Item = (usize, P, P)> + '_ {
        let mut start = 0usize;
        self.ends.iter().flat_map(move |&end| {
            let run = self.points.get(start..end).unwrap_or_default();
            let first = start;
            start = end;
            run.windows(2)
                .enumerate()
                .filter_map(move |(k, w)| Some((first + k, *w.first()?, *w.get(1)?)))
        })
    }

    /// The segment whose first point is at `j`.
    fn segment(&self, j: usize) -> Option<(P, P)> {
        Some((*self.points.get(j)?, *self.points.get(j.checked_add(1)?)?))
    }

    /// How many segments there are.
    #[cfg(test)]
    fn count(&self) -> usize {
        self.points.len().saturating_sub(self.ends.len())
    }

    fn heap_bytes(&self) -> usize {
        self.points.capacity() * size_of::<P>() + self.ends.capacity() * size_of::<usize>()
    }

    fn shrink(&mut self) {
        self.points.shrink_to_fit();
        self.ends.shrink_to_fit();
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Trim {
    /// Unwrapped chart polylines of all loops, each closed at the lifted copy of its start.
    uv: Runs<[f64; 2]>,
    period: [Option<f64>; 2],
    /// A point inside the face; `None` when the face covers its whole chart.
    inside: Option<[f64; 2]>,
    /// 3D boundary chords of the edges not kept as themselves, for distance-to-boundary margins.
    chords: Vec<(Vec3, Vec3)>,
    /// The straight edges and circular arcs, kept as themselves ([`Exact`]).
    exact: Vec<Exact>,
    /// The arcs of `exact` in pieces, as the grid holds them after `chords`.
    pieces: Vec<Piece>,
    /// Largest distance between a boundary curve and the chords its samples make, an edge kept as
    /// itself's too: the margin near the boundary is as wide as the samples make it.
    pub chord_error: f64,
    pub lo: Vec3,
    pub hi: Vec3,
    /// Why classification is unavailable, if it is.
    pub unsupported: Option<&'static str>,
    /// Index for the two-leg parity path q -> (r.u, q.v) -> r.
    index: Option<Index>,
    /// `chords`, then `pieces`, on a grid, for boundaries with many of them.
    grid: Option<ChordGrid>,
}

/// An edge of the boundary kept as its own curve, a straight line or a circular arc, not as
/// chords: how near a point is to it is measured on the curve ([`Exact::dist`]). The samples a
/// curved edge keeps as chords, `per_break` per piece between `breaks` in the boundary's order,
/// are given back from the curve, to the bit, where they are wanted ([`Trim::chord_starts`]).
#[derive(Clone, Debug)]
struct Exact {
    /// How many chords of the other edges come before it in the boundary.
    at: usize,
    curve: C3,
    breaks: Vec<f64>,
    per_break: usize,
    forward: bool,
    /// Its first and last samples, worked out once.
    ends: (Vec3, Vec3),
    /// What its distance is measured on.
    shape: Shape,
}

/// A stretch of a circular [`Exact`] edge, as the boundary's grid holds it: the edge's index, and
/// the directions (cosine and sine of the angle) its stretch starts and ends at, at most an eighth
/// of a [`C3::breaks`] piece apart, so the test of which side of them a point lies takes no
/// trigonometry.
#[derive(Clone, Copy, Debug)]
struct Piece {
    edge: usize,
    start: [f64; 2],
    end: [f64; 2],
}

/// The stretches a [`C3::breaks`] piece of a circle is cut into for the grid ([`Piece`]).
const PIECE_SPLIT: usize = 8;

/// What an [`Exact`] edge is, for measuring distances to it.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// The segment between its ends.
    Segment,
    /// The circle about `o` of radius `r` in the plane of the unit vectors `x` and `y`, from angle
    /// `from` through `turn` (0 to a whole turn) towards `y`.
    Arc {
        o: Vec3,
        x: Vec3,
        y: Vec3,
        r: f64,
        from: f64,
        turn: f64,
    },
}

impl Exact {
    /// `curve` kept as itself when it is a straight line in one piece or a circular arc, sampled
    /// `per_break` times a piece between `breaks` (in reverse unless `forward`), after `at` chords
    /// of the other edges; `None` for any other curve, whose chords stay.
    fn of(at: usize, curve: &C3, breaks: &[f64], per_break: usize, forward: bool) -> Option<Exact> {
        let shape = match curve {
            C3::Line { .. } if breaks.len() == 2 => Shape::Segment,
            C3::Arc { o, x, y, r, range } => {
                // Measured on its circle, an arc must be that circle: both radii the same number
                // (an ellipse, however round, keeps its chords), and its frame unit and square to
                // within the rounding of normalising it, so the circle measured is the curve to a
                // few ulps of its radius.
                let frame = crate::nurbs::math::gamma(8);
                let unit = |v: Vec3| (v.len() - 1.).abs() <= frame;
                #[allow(clippy::float_cmp)]
                let round = r[0] == r[1];
                let turn = range[1] - range[0];
                if !(round && unit(*x) && unit(*y) && x.dot(*y).abs() <= frame)
                    || !(r[0] > 0. && r[0].is_finite())
                    || !(0. ..=std::f64::consts::TAU * (1. + 1e-12)).contains(&turn)
                {
                    return None;
                }
                Shape::Arc {
                    o: *o,
                    x: *x,
                    y: *y,
                    r: r[0],
                    from: range[0],
                    turn,
                }
            }
            _ => return None,
        };
        let mut e = Exact {
            at,
            curve: curve.clone(),
            breaks: breaks.to_vec(),
            per_break,
            forward,
            ends: (Vec3::new(0., 0., 0.), Vec3::new(0., 0., 0.)),
            shape,
        };
        let ts = e.params();
        let (first, last) = (ts.first().copied(), ts.last().copied());
        let (Some(first), Some(last)) = (first, last) else {
            return None;
        };
        e.ends = (curve.at(first), curve.at(last));
        Some(e)
    }

    /// The parameters it was sampled at, in the boundary's order, as [`build`] samples a curve.
    fn params(&self) -> Vec<f64> {
        samples(&self.breaks, self.per_break, self.forward)
    }

    /// Its chord: its first and last samples.
    fn chord(&self) -> (Vec3, Vec3) {
        self.ends
    }

    /// How far `p` is from it, along the stretch from angle `from` through `turn` for an arc.
    fn dist_along(&self, p: Vec3, from: f64, turn: f64) -> f64 {
        match self.shape {
            Shape::Segment => p.dist_to_segment(self.ends.0, self.ends.1),
            Shape::Arc { o, x, y, r, .. } => {
                let d = p - o;
                let (u, v) = (x.dot(d), y.dot(d));
                let h = x.cross(y).dot(d);
                let radial = det::hypot(u, v);
                // On the axis, every point of the circle is as far.
                if radial <= 1e-300 {
                    return det::hypot(h, r);
                }
                let angle = det::atan2(v, u) - from;
                let tau = std::f64::consts::TAU;
                let past = angle - (angle / tau).floor() * tau;
                if past <= turn {
                    return det::hypot(h, radial - r);
                }
                let at = |a: f64| {
                    let (sin, cos) = det::sin_cos(a);
                    o + x * (r * cos) + y * (r * sin)
                };
                at(from).dist(p).min(at(from + turn).dist(p))
            }
        }
    }

    /// How far `p` is from its stretch from direction `start` to direction `end` (cosine and sine
    /// of their angles, less than half a turn apart); for a segment, from the whole of it.
    fn dist_piece(&self, p: Vec3, start: [f64; 2], end: [f64; 2]) -> f64 {
        let Shape::Arc { o, x, y, r, .. } = self.shape else {
            return p.dist_to_segment(self.ends.0, self.ends.1);
        };
        let d = p - o;
        let (u, v) = (x.dot(d), y.dot(d));
        let h = x.cross(y).dot(d);
        let radial = det::hypot(u, v);
        // On the axis, every point of the circle is as far.
        if radial <= 1e-300 {
            return det::hypot(h, r);
        }
        // Between the two directions: past the start turning towards `y`, and not past the end.
        let [c0, s0] = start;
        let [c1, s1] = end;
        if c0 * v - s0 * u >= 0. && u * s1 - v * c1 >= 0. {
            return det::hypot(h, radial - r);
        }
        let at = |[cos, sin]: [f64; 2]| o + x * (r * cos) + y * (r * sin);
        at(start).dist(p).min(at(end).dist(p))
    }

    /// How far `p` is from it.
    fn dist(&self, p: Vec3) -> f64 {
        match self.shape {
            Shape::Segment => self.dist_along(p, 0., 0.),
            Shape::Arc { from, turn, .. } => self.dist_along(p, from, turn),
        }
    }

    /// Its stretches the boundary's grid holds, each [`PIECE_SPLIT`] to a [`C3::breaks`] piece, as
    /// a [`Piece`] of edge `edge` and a box holding it. A segment is none: it is checked on its own.
    fn pieces(&self, edge: usize) -> Vec<(Piece, Vec3, Vec3)> {
        let Shape::Arc { o, x, y, r, .. } = self.shape else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let (u, gamma) = (f64::EPSILON * 0.5, crate::nurbs::math::gamma);
        let size = o.x.abs().max(o.y.abs()).max(o.z.abs());
        for w in self.breaks.windows(2) {
            let (Some(a0), Some(a1)) = (w.first().copied(), w.get(1).copied()) else {
                continue;
            };
            let step = (a1 - a0) / PIECE_SPLIT as f64;
            // Each angle worked out once, so neighbouring pieces meet at the same direction.
            let angles: Vec<f64> = (0..=PIECE_SPLIT)
                .map(|k| {
                    if k == PIECE_SPLIT {
                        a1
                    } else {
                        a0 + step * k as f64
                    }
                })
                .collect();
            // The arc lies within its sagitta of the chord between its true ends, so that chord's
            // box grown by it holds the arc. The box is built from computed ends instead, and grown
            // by what rounding can move them, counted as the standard model's gamma_k:
            // - an end, `o + x (r cos) + y (r sin)`, is four rounded operations a coordinate over
            //   at most |o| + 2r: gamma(4) (|o| + 2r); with `sin` and `cos` from the platform's
            //   libm, within 4 ulps (8u, their values being at most 1) of the true ones, adding 2 r 8u;
            // - the sagitta, `r (1 - cos(step / 2))`, is off by r 8u from `cos` and gamma(3) r from
            //   its halving, subtraction and product;
            // - the box's corners, `end -+ grow`, are one rounding more over |o| + 3r.
            // gamma(8) (|o| + 3r) + 32 u r covers the sum, with room.
            let sag = r * (1. - det::cos(0.5 * step));
            let rounding = gamma(8) * (size + 3. * r) + 32. * u * r;
            let grow = Vec3::new(sag + rounding, sag + rounding, sag + rounding);
            for ends in angles.windows(2) {
                let (Some(from), Some(to)) = (ends.first().copied(), ends.get(1).copied()) else {
                    continue;
                };
                let (s0, c0) = det::sin_cos(from);
                let (s1, c1) = det::sin_cos(to);
                let (p, q) = (
                    o + x * (r * c0) + y * (r * s0),
                    o + x * (r * c1) + y * (r * s1),
                );
                let piece = Piece {
                    edge,
                    start: [c0, s0],
                    end: [c1, s1],
                };
                out.push((piece, p.min(q) - grow, p.max(q) + grow));
            }
        }
        out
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

/// Boundary items (chords, and pieces of circular arcs) bucketed on a uniform grid over the
/// boundary's box by boxes holding them, so a point is checked against the items around it, not
/// all of them. Cells are at least as long as the longest box, so an item lies in at most two per
/// axis.
#[derive(Clone, Debug)]
struct ChordGrid {
    lo: Vec3,
    cell: f64,
    n: [usize; 3],
    /// (cell, chord) pairs sorted by cell.
    entries: Vec<(u32, u32)>,
}

impl ChordGrid {
    /// The grid of the items whose boxes (least and greatest corners) are `boxes`, in the box
    /// `lo`..`hi`.
    fn new(boxes: &[(Vec3, Vec3)], lo: Vec3, hi: Vec3) -> Option<ChordGrid> {
        // A few items are checked faster one by one than through a grid.
        if boxes.len() < 64 || u32::try_from(boxes.len()).is_err() {
            return None;
        }
        let ext = hi - lo;
        let longest = boxes.iter().map(|(a, b)| a.dist(*b)).fold(0., f64::max);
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
        for (i, (a, b)) in (0u32..).zip(boxes) {
            let (c0, c1) = (grid.cell_of(*a), grid.cell_of(*b));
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

    /// Whether an item touching a cell of the box `p` +- `tol` is one `close` takes (an item
    /// within `tol` of `p`); `None` when that box covers too many cells to be worth it.
    fn near(&self, p: Vec3, tol: f64, close: &dyn Fn(usize) -> bool) -> Option<bool> {
        // A little wider than `tol`, so rounding in the distance cannot pick an item whose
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
                        .any(|(_, i)| close(*i as usize));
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
/// segments shifted across periods near the inside point. A shifted segment is named by its
/// segment and its shift ([`code`]), not copied: its ends are shifted again where it is read,
/// by the same sums, so it is the same segment to the bit.
#[derive(Clone, Debug)]
struct Index {
    /// The shifts `[du, dv]` across periods, u's outer.
    shifts: Vec<[f64; 2]>,
    vcross: Vec<f64>,
    /// Those of `vcross` on segments that are not level. One that is level cannot be taken for
    /// lying on either side of a level path.
    tilted: Vec<f64>,
    /// A line u = const beside the whole boundary, and how often the boundary is crossed on the
    /// level path from it to the inside point. Made when it is first needed.
    beside: OnceLock<(f64, usize)>,
    /// Where each bucket's entries start in `entries`, and where the last one ends.
    starts: Vec<usize>,
    /// The buckets one after another, each in the order the segments were shifted.
    entries: Vec<u64>,
    v0: f64,
    v1: f64,
    dv: f64,
}

/// Bits of an index entry that hold the shift: at most 17 shifts a direction, 289 in all.
const SHIFT_BITS: u32 = 16;

/// An index entry: the segment whose first point is at `j`, under shift `s`.
fn code(j: usize, s: usize) -> Option<u64> {
    let s = u64::try_from(s).ok().filter(|s| *s < 1 << SHIFT_BITS)?;
    u64::try_from(j)
        .ok()
        .and_then(|j| j.checked_mul(1 << SHIFT_BITS))
        .map(|j| j | s)
}

/// The segment and the shift of an index entry.
fn decode(e: u64) -> Option<(usize, usize)> {
    Some((
        usize::try_from(e >> SHIFT_BITS).ok()?,
        usize::try_from(e & ((1 << SHIFT_BITS) - 1)).ok()?,
    ))
}

fn spans(x: f64, a: f64, b: f64) -> bool {
    (a <= x && x < b) || (b <= x && x < a)
}

/// `None` only past [`code`]'s range, more segments than memory can hold.
fn index(segs: &Runs<[f64; 2]>, period: [Option<f64>; 2], r: [f64; 2]) -> Option<Index> {
    let shifts = |k: usize| -> Vec<f64> {
        let Some(p) = super::vec::at(period, k) else {
            return vec![0.];
        };
        let (lo, hi) = segs
            .segments()
            .fold((f64::MAX, f64::MIN), |(lo, hi), (_, a, b)| {
                (
                    lo.min(super::vec::at(a, k)).min(super::vec::at(b, k)),
                    hi.max(super::vec::at(a, k)).max(super::vec::at(b, k)),
                )
            });
        let k0 = ((super::vec::at(r, k) - p - hi) / p).floor() as i64;
        let k1 = ((super::vec::at(r, k) + p - lo) / p).ceil() as i64;
        (k0.max(-8)..=k1.min(8)).map(|i| i as f64 * p).collect()
    };
    let v_shifts = shifts(1);
    let shifts: Vec<[f64; 2]> = shifts(0)
        .into_iter()
        .flat_map(|dx| v_shifts.iter().map(move |dy| [dx, *dy]))
        .collect();
    // Every segment under every shift, in the order the buckets list them.
    let shifted = || {
        shifts.iter().enumerate().flat_map(|(s, [dx, dy])| {
            segs.segments()
                .map(move |(j, a, b)| (j, s, [a[0] + dx, a[1] + dy], [b[0] + dx, b[1] + dy]))
        })
    };
    let (mut vcross, mut tilted) = (Vec::new(), Vec::new());
    let (mut v0, mut v1, mut span_sum, mut non_horiz) = (f64::MAX, f64::MIN, 0.0f64, 0usize);
    for (_, _, a, b) in shifted() {
        if spans(r[0], a[0], b[0]) {
            let v = a[1] + (b[1] - a[1]) * (r[0] - a[0]) / (b[0] - a[0]);
            vcross.push(v);
            if a[1] != b[1] {
                tilted.push(v);
            }
        }
        // Horizontal rims still cross the vertical leg. Keep only their crossings,
        // since they cannot cross the horizontal leg or appear in a v-bucket.
        if a[1] != b[1] {
            v0 = v0.min(a[1]).min(b[1]);
            v1 = v1.max(a[1]).max(b[1]);
            span_sum += (b[1] - a[1]).abs();
            non_horiz += 1;
        }
    }
    for list in [&mut vcross, &mut tilted] {
        list.sort_by(f64::total_cmp);
        list.shrink_to_fit();
    }
    let (starts, entries, v0, v1, dv) = if non_horiz == 0 || !(v0 < v1) {
        (Vec::new(), Vec::new(), 0., 0., 1.)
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
        // The buckets a non-horizontal segment lies in, first and last.
        let range = |a: [f64; 2], b: [f64; 2]| {
            (a[1] != b[1]).then(|| {
                let k0 = (((a[1].min(b[1]) - v0) / dv).floor().max(0.) as usize).min(n - 1);
                let k1 = (((a[1].max(b[1]) - v0) / dv).floor().max(0.) as usize).min(n - 1);
                (k0, k1)
            })
        };
        // Counted first, then filled: each bucket takes exactly its own room. `starts[k + 1]`
        // first counts bucket k's entries, then sums them into where bucket k ends.
        let mut starts = vec![0usize; n + 1];
        for (_, _, a, b) in shifted() {
            if let Some((k0, k1)) = range(a, b) {
                for c in starts.iter_mut().take(k1 + 2).skip(k0 + 1) {
                    *c = c.saturating_add(1);
                }
            }
        }
        let mut total = 0usize;
        for c in &mut starts {
            total = total.saturating_add(*c);
            *c = total;
        }
        let mut next = starts.clone();
        let mut entries = vec![0u64; total];
        for (j, s, a, b) in shifted() {
            let Some((k0, k1)) = range(a, b) else {
                continue;
            };
            let e = code(j, s)?;
            for at in next.iter_mut().take(k1 + 1).skip(k0) {
                if let Some(slot) = entries.get_mut(*at) {
                    *slot = e;
                }
                *at = at.saturating_add(1);
            }
        }
        (starts, entries, v0, v1, dv)
    };
    Some(Index {
        shifts,
        vcross,
        tilted,
        beside: OnceLock::new(),
        starts,
        entries,
        v0,
        v1,
        dv,
    })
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

/// The parameters a boundary curve with these `breaks` is sampled at, in the boundary's order:
/// `per_break` from each break to the next, and the last break (in reverse unless `forward`).
fn samples(breaks: &[f64], per_break: usize, forward: bool) -> Vec<f64> {
    let mut ts = Vec::new();
    for w in breaks.windows(2) {
        let (Some(t0), Some(t1)) = (w.first(), w.get(1)) else {
            continue;
        };
        for i in 0..per_break {
            ts.push(t0 + (t1 - t0) * i as f64 / per_break as f64);
        }
    }
    if let Some(last) = breaks.last() {
        ts.push(*last);
    }
    if !forward {
        ts.reverse();
    }
    ts
}

/// What an edge adds to the box and the chord error of a face it bounds, from the samples
/// [`build`] takes of it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EdgeSpan {
    lo: Vec3,
    hi: Vec3,
    /// The largest distance between the curve and its chords, walked forward and in reverse: the
    /// distance to a chord can round differently from its other end.
    chord_error: [f64; 2],
}

impl EdgeSpan {
    fn of(curve: &C3, per_break: usize) -> EdgeSpan {
        let mut span = EdgeSpan {
            lo: Vec3::new(f64::MAX, f64::MAX, f64::MAX),
            hi: Vec3::new(f64::MIN, f64::MIN, f64::MIN),
            chord_error: [0.; 2],
        };
        let mut before: Option<(f64, Vec3)> = None;
        for t in samples(&curve.breaks(), per_break, true) {
            let p = curve.at(t);
            span.lo = span.lo.min(p);
            span.hi = span.hi.max(p);
            if let Some((tq, q)) = before {
                let m = curve.at(0.5 * (t + tq));
                let [forward, reverse] = &mut span.chord_error;
                *forward = forward.max(m.dist_to_segment(q, p));
                *reverse = reverse.max(m.dist_to_segment(p, q));
            }
            before = Some((t, p));
        }
        span
    }
}

/// Why a trim [`left_out`] classifies nothing.
const NOT_ASKED_FOR: &str = "not asked for";

/// The trim of a face whose boundary is not asked for ([`super::prepare_face`]): it holds no
/// samples and classifies nothing, but its box and chord error are the ones [`build`] gives.
/// `spans` has a place for each of `edges`, filled when the first such face uses the edge.
pub(crate) fn left_out(
    face: &Face,
    edges: &[C3],
    spans: &mut [Option<EdgeSpan>],
    per_break: usize,
) -> Trim {
    let mut trim = Trim {
        uv: Runs::new(),
        period: [None; 2],
        inside: None,
        chords: Vec::new(),
        exact: Vec::new(),
        pieces: Vec::new(),
        chord_error: 0.,
        lo: Vec3::new(f64::MAX, f64::MAX, f64::MAX),
        hi: Vec3::new(f64::MIN, f64::MIN, f64::MIN),
        unsupported: Some(NOT_ASKED_FOR),
        index: None,
        grid: None,
    };
    for u in uses(face) {
        let edge = u.edge as usize;
        let (Some(curve), Some(span)) = (edges.get(edge), spans.get_mut(edge)) else {
            continue;
        };
        let span = span.get_or_insert_with(|| EdgeSpan::of(curve, per_break));
        trim.lo = trim.lo.min(span.lo);
        trim.hi = trim.hi.max(span.hi);
        let [forward, reverse] = span.chord_error;
        trim.chord_error = trim
            .chord_error
            .max(if u.forward { forward } else { reverse });
    }
    trim
}

pub(crate) fn build(face: &Face, edges: &[C3], surface: &S3, per_break: usize) -> Trim {
    let period = surface.periods();
    let mut segs = Runs::new();
    // Per chart point: whether it was sampled on a seam (the segment it ends inherits it).
    let mut seam = Vec::new();
    let mut chords = Vec::new();
    let mut exact: Vec<Exact> = Vec::new();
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
            let b = c.breaks();
            let ts = samples(&b, per_break, u.forward);
            // A line or a circular arc is kept as itself ([`Exact`]); another curve keeps every chord.
            let kept = Exact::of(chords.len(), c, &b, per_break, u.forward);
            let is_exact = kept.is_some();
            exact.extend(kept);
            let from = pts.len();
            let mut prev3: Option<(f64, Vec3)> = None;
            for t in ts {
                let p = c.at(t);
                lo = lo.min(p);
                hi = hi.max(p);
                if let Some((tp, q)) = prev3 {
                    // An edge kept as itself keeps no chords, but the margin near the boundary
                    // stays what its samples make it, as callers count on it.
                    if !is_exact {
                        chords.push((q, p));
                    }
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
            let (Some((a, _)), Some((b, _))) = (w.first(), w.get(1)) else {
                continue;
            };
            area_u -= 0.5 * (a[1] + b[1]) * (b[0] - a[0]);
            area_v += 0.5 * (a[0] + b[0]) * (b[1] - a[1]);
        }
        for (uv, s) in pts {
            segs.points.push(uv);
            seam.push(s);
        }
        segs.close_run();
    }
    let area = match wraps {
        [true, true] => {
            unsupported = unsupported.or(Some("loops wrap in both chart directions"));
            0.
        }
        [false, true] => area_v,
        _ => area_u,
    };
    let net = segs.segments().fold([0f64; 2], |n, (_, a, b)| {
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
    // Inside point: beside the longest non-seam segment, on the face's side. A segment is on a
    // seam when the point it ends at was sampled on one.
    let mut inside = None;
    let real: Vec<usize> = segs
        .segments()
        .map(|(j, _, _)| j)
        .filter(|j| !seam.get(j + 1).copied().unwrap_or(true))
        .collect();
    if !real.is_empty() && (open || area != 0.) {
        let len = |i: usize| {
            segs.segment(i).map_or(0., |(a, b)| {
                (det::powi(b[0] - a[0], 2) + det::powi(b[1] - a[1], 2)).sqrt()
            })
        };
        let best = real
            .iter()
            .copied()
            .max_by(|a, b| len(*a).total_cmp(&len(*b)));
        if let Some((a, b)) = best.and_then(|i| segs.segment(i)) {
            let m = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
            let l = (det::powi(b[0] - a[0], 2) + det::powi(b[1] - a[1], 2)).sqrt();
            let n = [-(b[1] - a[1]) / l * sigma, (b[0] - a[0]) / l * sigma];
            // Stay well inside: a quarter of the distance to any other boundary piece.
            let mut room = l;
            for (j, c, e) in segs.segments() {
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
    drop(seam);
    let index = match inside.map(|r| index(&segs, period, r)) {
        Some(None) => {
            unsupported = unsupported.or(Some("boundary too long to index"));
            None
        }
        made => made.flatten(),
    };
    segs.shrink();
    let mut pieces = Vec::new();
    let mut boxes: Vec<(Vec3, Vec3)> = chords.iter().map(|(a, b)| (a.min(*b), a.max(*b))).collect();
    for (i, e) in exact.iter().enumerate() {
        for (piece, low, high) in e.pieces(i) {
            pieces.push(piece);
            boxes.push((low, high));
        }
    }
    let grid = ChordGrid::new(&boxes, lo, hi);
    Trim {
        uv: segs,
        period,
        inside,
        chords,
        exact,
        pieces,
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
    /// Whether the boundary was not asked for ([`left_out`]).
    pub(crate) fn is_left_out(&self) -> bool {
        self.unsupported == Some(NOT_ASKED_FOR)
    }

    /// An estimate of the heap the trim holds: its boundary in the chart and in space, and the
    /// indexes over them. A circle alone is `trim_samples` chords per break.
    pub(crate) fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        let index = self.index.as_ref().map_or(0, |ix| {
            ix.shifts.capacity() * size_of::<[f64; 2]>()
                + (ix.vcross.capacity() + ix.tilted.capacity()) * size_of::<f64>()
                + ix.starts.capacity() * size_of::<usize>()
                + ix.entries.capacity() * size_of::<u64>()
        });
        let grid = self
            .grid
            .as_ref()
            .map_or(0, |g| g.entries.capacity() * size_of::<(u32, u32)>());
        self.uv.heap_bytes()
            + self.chords.capacity() * size_of::<(Vec3, Vec3)>()
            + self.exact.capacity() * size_of::<Exact>()
            + self
                .exact
                .iter()
                .map(|e| e.breaks.capacity() * size_of::<f64>() + e.curve.heap_bytes())
                .sum::<usize>()
            + self.pieces.capacity() * size_of::<Piece>()
            + index
            + grid
    }

    /// How many segments the boundary is in the chart.
    #[cfg(test)]
    pub(crate) fn segment_count(&self) -> usize {
        self.uv.count()
    }

    /// The boundary in space, coarsely: the chords of the edges not kept as themselves, then each
    /// edge kept as itself as the chord between its ends.
    pub fn boundary_chords(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        self.chords
            .iter()
            .copied()
            .chain(self.exact.iter().map(Exact::chord))
    }

    /// The start of every chord of the boundary in its order, an edge kept as itself's as if it were
    /// sampled as a curved one is ([`Straight`]): the points a search for where a curve meets the
    /// boundary starts from.
    pub fn chord_starts(&self) -> Vec<Vec3> {
        let mut out = Vec::new();
        let mut exact = self.exact.iter().peekable();
        for i in 0..=self.chords.len() {
            while let Some(e) = exact.next_if(|e| e.at == i) {
                let ts = e.params();
                out.extend(
                    ts.iter()
                        .take(ts.len().saturating_sub(1))
                        .map(|t| e.curve.at(*t)),
                );
            }
            if let Some((q, _)) = self.chords.get(i) {
                out.push(*q);
            }
        }
        out
    }

    /// Whether chart point `uv` lies inside the face; `None` when the trim is unsupported.
    /// Parity of boundary crossings on the path q -> (r.u, q.v) -> r to the inside point r. Where
    /// that turns within rounding of the boundary (r midway along a face, q as high as the lowest
    /// point of a round hole there), either leg can take the crossing there for the other's. Then
    /// they are counted on a path that turns beside the whole boundary, where nothing can touch it.
    /// A chart that closes on itself has no such place, and there it is the straight path from q to
    /// r. For a point on the boundary itself every path is as good, and this one is kept.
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
        let (level, touches) = self.level_crossings(ix, q, r[0]);
        let rounding = 1e-11 * (1. + ix.v0.abs().max(ix.v1.abs()));
        let below = |v: f64| ix.tilted.partition_point(|x| *x < v);
        let turns_on_it = touches || below(q[1] - rounding) < below(q[1] + rounding);
        let crossings = if !turns_on_it || self.on_boundary(ix, q, rounding) {
            // Vertical leg at u = r.u between q.v and r.v.
            let (vlo, vhi) = (q[1].min(r[1]), q[1].max(r[1]));
            let first = ix.vcross.partition_point(|v| *v <= vlo);
            let last = ix.vcross.partition_point(|v| *v <= vhi);
            level + last.saturating_sub(first)
        } else if self.period[0].is_none() {
            let (u, from_r) = *ix.beside.get_or_init(|| {
                let (lo, hi) = self.uv_bounds().unwrap_or((r, r));
                let u = lo[0] - 0.1 * (hi[0] - lo[0]);
                (u, self.level_crossings(ix, r, u).0)
            });
            self.level_crossings(ix, q, u).0 + from_r
        } else {
            self.straight_crossings(ix, q, r)
        };
        Some(crossings % 2 == 0)
    }

    /// Boundary crossings on the path from q level to the line `u`, and whether it ends within
    /// rounding of one. Outside [v0, v1) no non-horizontal segment can span q.v.
    fn level_crossings(&self, ix: &Index, q: [f64; 2], u: f64) -> (usize, bool) {
        let (mut count, mut touches) = (0usize, false);
        if !(q[1] >= ix.v0 && q[1] < ix.v1) {
            return (count, touches);
        }
        let rounding = 1e-11 * (1. + u.abs());
        let (ulo, uhi) = (q[0].min(u), q[0].max(u));
        for (a, b) in self.bucket(ix, q[1]) {
            if spans(q[1], a[1], b[1]) {
                let at = a[0] + (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]);
                touches |= (at - u).abs() < rounding;
                count += usize::from(at > ulo && at <= uhi);
            }
        }
        (count, touches)
    }

    /// Whether `q` is within `rounding` of a segment that is not level.
    fn on_boundary(&self, ix: &Index, q: [f64; 2], rounding: f64) -> bool {
        [q[1] - rounding, q[1] + rounding]
            .into_iter()
            .flat_map(|v| self.bucket(ix, v))
            .any(|(a, b)| point_segment(q, a, b) <= rounding)
    }

    /// The non-horizontal segments, shifted, of the bucket at height `v`, or of the one nearest it.
    fn bucket<'a>(
        &'a self,
        ix: &'a Index,
        v: f64,
    ) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + 'a {
        let buckets = ix.starts.len().saturating_sub(1);
        let k = (((v - ix.v0) / ix.dv).floor().max(0.) as usize).min(buckets.saturating_sub(1));
        let entries = match (ix.starts.get(k), ix.starts.get(k + 1)) {
            (Some(from), Some(to)) => ix.entries.get(*from..*to).unwrap_or_default(),
            _ => &[],
        };
        entries.iter().filter_map(|e| {
            let (j, s) = decode(*e)?;
            let ((a, b), [dx, dy]) = (self.uv.segment(j)?, ix.shifts.get(s)?);
            Some(([a[0] + dx, a[1] + dy], [b[0] + dx, b[1] + dy]))
        })
    }

    /// Boundary crossings on the straight path from `q` to `r`, neither of them on the boundary, all
    /// of which is looked at. It has no turn, and a corner of the boundary lies on one side of it
    /// for both segments that meet there, so a crossing at one counts once.
    fn straight_crossings(&self, ix: &Index, q: [f64; 2], r: [f64; 2]) -> usize {
        let d = [r[0] - q[0], r[1] - q[1]];
        let along = |p: [f64; 2]| (p[0] - q[0]) * d[0] + (p[1] - q[1]) * d[1];
        let left = |p: [f64; 2]| (p[1] - q[1]) * d[0] - (p[0] - q[0]) * d[1];
        self.copies(ix)
            .filter(|&(a, b)| {
                let (la, lb) = (left(a), left(b));
                if (la > 0.) == (lb > 0.) {
                    return false;
                }
                let at = along(a) + (along(b) - along(a)) * la / (la - lb);
                at > 0. && at < d[0] * d[0] + d[1] * d[1]
            })
            .count()
    }

    /// The boundary's segments under every shift.
    fn copies<'a>(&'a self, ix: &'a Index) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + 'a {
        ix.shifts.iter().flat_map(|[dx, dy]| {
            let shift = move |p: [f64; 2]| [p[0] + dx, p[1] + dy];
            self.uv
                .segments()
                .map(move |(_, a, b)| (shift(a), shift(b)))
        })
    }

    /// The chart box of the unwrapped boundary.
    pub fn uv_bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        let mut it = self.uv.segments().flat_map(|(_, a, b)| [a, b]);
        let first = it.next()?;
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
        // A little wider than `tol`, as the grid's cells are, for the boxes' test.
        let w = tol * (1. + 1e-6);
        let close = |i: usize| -> bool {
            match self.chords.get(i) {
                Some((a, b)) => {
                    p.x >= a.x.min(b.x) - w
                        && p.x <= a.x.max(b.x) + w
                        && p.y >= a.y.min(b.y) - w
                        && p.y <= a.y.max(b.y) + w
                        && p.z >= a.z.min(b.z) - w
                        && p.z <= a.z.max(b.z) + w
                        && p.dist_to_segment(*a, *b) <= tol
                }
                None => i
                    .checked_sub(self.chords.len())
                    .and_then(|k| self.pieces.get(k))
                    .and_then(|piece| {
                        Some(
                            self.exact
                                .get(piece.edge)?
                                .dist_piece(p, piece.start, piece.end),
                        )
                    })
                    .is_some_and(|d| d <= tol),
            }
        };
        let gridded = match self.grid.as_ref().and_then(|g| g.near(p, tol, &close)) {
            Some(found) => found,
            None => (0..self.chords.len() + self.pieces.len()).any(close),
        };
        // Segments are not in the grid: a face has few, and one can be as long as the face.
        gridded
            || self
                .exact
                .iter()
                .filter(|e| matches!(e.shape, Shape::Segment))
                .any(|e| e.dist(p) <= tol)
    }

    /// How far `p` is from the boundary, measured on every chord and edge kept as itself.
    #[cfg(test)]
    pub(crate) fn distance(&self, p: Vec3) -> f64 {
        self.chords
            .iter()
            .map(|(a, b)| p.dist_to_segment(*a, *b))
            .chain(self.exact.iter().map(|e| e.dist(p)))
            .fold(f64::INFINITY, f64::min)
    }
}

#[cfg(test)]
mod tests {
    use super::{index, straighten, Exact, Runs, Trim};
    use crate::hlr::curve::C3;
    use crate::math::Vec3;

    /// Only a circle is measured as one: an ellipse keeps its chords however round it is, and so
    /// does an arc whose frame is off unit by more than rounding.
    #[test]
    fn only_a_circle_is_kept_as_itself() {
        let arc = |r: [f64; 2], x: Vec3| C3::Arc {
            o: Vec3::new(0., 0., 0.),
            x,
            y: Vec3::new(0., 1., 0.),
            r,
            range: [1.5, 1.5 + 1e-6],
        };
        let breaks = [1.5, 1.5 + 1e-6];
        let unit_x = Vec3::new(1., 0., 0.);
        assert!(Exact::of(0, &arc([1e6, 1e6], unit_x), &breaks, 256, true).is_some());
        assert!(Exact::of(0, &arc([1e6, 1e6 + 5e-7], unit_x), &breaks, 256, true).is_none());
        let long_x = Vec3::new(1. + 1e-12, 0., 0.);
        assert!(Exact::of(0, &arc([1e6, 1e6], long_x), &breaks, 256, true).is_none());
    }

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

    /// Each segment as a run of its own.
    fn runs(segs: &[([f64; 2], [f64; 2])]) -> Runs<[f64; 2]> {
        let mut runs = Runs::new();
        for (a, b) in segs {
            runs.points.extend([*a, *b]);
            runs.close_run();
        }
        runs
    }

    #[test]
    fn horizontal_periodic_rims_keep_crossings_without_segment_copies() {
        let turn = std::f64::consts::TAU;
        let rims = [([0., 0.], [turn, 0.]), ([turn, 1.], [0., 1.])];
        let index = index(&runs(&rims), [Some(turn), None], [1., 0.5]).unwrap();
        assert!(index.entries.is_empty());
        assert!(index.starts.is_empty());
        assert_eq!(index.vcross, [0., 1.]);
    }

    /// A trim of these segments alone.
    fn trim_of(segs: &[([f64; 2], [f64; 2])], period: [Option<f64>; 2], inside: [f64; 2]) -> Trim {
        let uv = runs(segs);
        let far = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
        Trim {
            index: index(&uv, period, inside),
            uv,
            period,
            inside: Some(inside),
            chords: Vec::new(),
            exact: Vec::new(),
            pieces: Vec::new(),
            chord_error: 0.,
            lo: far,
            hi: -far,
            unsupported: None,
            grid: None,
        }
    }

    /// A square hole standing on its corner, midway along a plate whose inside point is beside the
    /// middle of its long edge: the path from a point as high as the hole's lowest or highest
    /// corner turns on that corner.
    #[test]
    fn a_point_as_high_as_a_corner_above_the_inside_point_is_inside() {
        let (long, wide, half) = (61.7, 33.1, 5.1);
        let (x, y) = (0.5 * long, 0.5 * wide);
        let ring = |p: [[f64; 2]; 4]| [0, 1, 2, 3].map(|i| (p[i], p[(i + 1) % 4]));
        let plate = ring([[0., 0.], [long, 0.], [long, wide], [0., wide]]);
        let hole = ring([[x - half, y], [x, y + half], [x + half, y], [x, y - half]]);
        let inside = [x, 0.9 * wide];
        let made = |segs: &[([f64; 2], [f64; 2])], inside| trim_of(segs, [None, None], inside);
        let trim = made(&[plate, hole].concat(), inside);
        for v in [y - half, y + half, y, 0.31 * wide] {
            for (u, want) in [
                (3.7, true),
                (long - 3.7, true),
                (-3.7, false),
                (long + 3.7, false),
            ] {
                assert_eq!(trim.contains([u, v]), Some(want), "at {u} {v}");
            }
        }
        assert_eq!(trim.contains([x, y]), Some(false));
        // A wide window whose top is level but for rounding, level with the point beside it.
        let top = f64::from_bits(y.to_bits() + 1);
        let window = ring([[9.1, 5.3], [9.1, y], [long - 9.1, top], [long - 9.1, 5.3]]);
        let trim = made(&[plate, window].concat(), inside);
        assert_eq!(trim.contains([3.7, y]), Some(true));
        assert_eq!(trim.contains([long - 3.7, y]), Some(true));
        // A second hole with a corner on the line the inside point is level with, wherever along it.
        for part in [0.05, 0.146, 0.382, 0.7] {
            let (u, v) = (part * long, inside[1]);
            let corner = ring([[u, v], [u - 0.7, v + 0.9], [u, v + 1.3], [u + 0.7, v + 0.9]]);
            let trim = made(&[plate, hole, corner].concat(), inside);
            assert_eq!(trim.contains([1.3, y + half]), Some(true), "{part}");
            assert_eq!(trim.contains([1.3, y - half]), Some(true), "{part}");
        }
    }

    /// The same on a chart that closes on itself, a sleeve between two rims: a wide window whose top
    /// is level but for rounding, and holes with a corner level with the inside point.
    #[test]
    fn a_point_as_high_as_a_rim_on_a_closed_chart_is_inside() {
        let (turn, tall) = (61.7_f64, 33.1_f64);
        let (x, y) = (0.5 * turn, 0.5 * tall);
        let inside = [x, 0.9 * tall];
        let rims = [([0., 0.], [turn, 0.]), ([turn, tall], [0., tall])];
        let ring = |p: [[f64; 2]; 4]| [0, 1, 2, 3].map(|i| (p[i], p[(i + 1) % 4]));
        let top = f64::from_bits(y.to_bits() + 1);
        for (left, right) in [(y, top), (top, y), (y, y)] {
            let window = ring([
                [9.1, 5.3],
                [9.1, left],
                [turn - 9.1, right],
                [turn - 9.1, 5.3],
            ]);
            let segs = [&rims[..], &window[..]].concat();
            let trim = trim_of(&segs, [Some(turn), None], inside);
            for u in [3.7, turn - 3.7, 3.7 + turn] {
                assert_eq!(trim.contains([u, y]), Some(true), "{u}");
                assert_eq!(trim.contains([u, top]), Some(true), "{u}");
            }
            assert_eq!(trim.contains([x, y - 1.]), Some(false));
        }
        let hole = ring([[x - 5.1, y], [x, y + 5.1], [x + 5.1, y], [x, y - 5.1]]);
        let mut segs = [&rims[..], &hole[..]].concat();
        for part in [0.146, 0.382, 0.764] {
            let (u, v) = (part * turn, inside[1]);
            segs.extend(ring([
                [u, v],
                [u - 0.7, v + 0.9],
                [u, v + 1.3],
                [u + 0.7, v + 0.9],
            ]));
        }
        let trim = trim_of(&segs, [Some(turn), None], inside);
        for v in [y - 5.1, y + 5.1] {
            for u in [1.3, turn - 1.3] {
                assert_eq!(trim.contains([u, v]), Some(true), "{u} {v}");
            }
        }
    }

    /// A segment shifted across periods is named, not copied: each bucket lists the segment and
    /// its shift once, and only the non-horizontal ones. Two vertical seams one period apart,
    /// two horizontal rims, the inside point between: u is shifted by -2, -1, 0, 1 and 2 periods
    /// (`index`'s range for a boundary from 0 to one period, inside point at u = 1), so the ten
    /// shifted seams are the non-horizontal segments. Their mean span is the whole height, so
    /// the bucket count is its floor, the square root of ten rounded up: four buckets, each
    /// spanned by all ten, and no rim in any.
    #[test]
    fn shifted_segments_are_listed_by_name_once_per_bucket() {
        let turn = std::f64::consts::TAU;
        let segs = [
            ([0., 0.], [turn, 0.]),
            ([turn, 0.], [turn, 1.]),
            ([turn, 1.], [0., 1.]),
            ([0., 1.], [0., 0.]),
        ];
        let index = index(&runs(&segs), [Some(turn), None], [1., 0.5]).unwrap();
        assert_eq!(index.shifts.len(), 5);
        assert_eq!(index.starts, [0, 10, 20, 30, 40]);
        // The seams are the runs' segments at points 2 and 6.
        let expected: Vec<(usize, usize)> = [2, 6]
            .into_iter()
            .flat_map(|j| (0..5).map(move |s| (j, s)))
            .collect();
        for bucket in index.entries.chunks(10) {
            let mut named: Vec<(usize, usize)> =
                bucket.iter().map(|e| super::decode(*e).unwrap()).collect();
            named.sort_unstable();
            assert_eq!(named, expected);
        }
    }
}
