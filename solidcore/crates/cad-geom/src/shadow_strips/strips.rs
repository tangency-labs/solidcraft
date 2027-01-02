//! The area of a region that faces up or down which lies under its blockers, by strips.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use cad_values::Vec3;

use super::seen::{Edge, Seen};
use super::{Halt, Poll, Shape, Tolerances, View};
use crate::det;
use crate::vec_geom::Vec3Geom as _;

/// Two strip limits, or the facing sides of two pieces, closer than this are one.
pub(super) const SAME_LIMIT: f64 = 1e-9;

/// What covers a region or a wall. Areas are on its own surface, not as seen.
#[derive(Default)]
pub(super) struct Covered {
    /// The region's area.
    pub(super) total: f64,
    /// The area under a blocker.
    pub(super) blocked: f64,
    /// The area that only what could not be read may cover: the box of a face, or a blocker
    /// whose outline doesn't close.
    pub(super) unsure: f64,
    /// The largest single blocked piece: its area and its middle, on the surface. A piece is
    /// no larger than what one strip of a region, or one part of a stretch of a wall, holds.
    pub(super) widest: Option<(f64, Vec3)>,
    /// The faces that block some of it.
    pub(super) by: BTreeSet<usize>,
    /// A stretch of a wall was measured in steps, or by a height that is not quite the one at
    /// the wall. Never set for a region, which is summed without steps.
    pub(super) sloped: bool,
    /// How far the surface of a wall moves across the view from one end of its height to where
    /// it is walked. 0 for a region, and for a wall that is upright.
    pub(super) lean: f64,
    /// The outline doesn't close, or the view or a tolerance is not a finite number: none of
    /// these numbers can be trusted.
    pub(super) open: bool,
}

/// The area of `region` under `blockers`: regions of the same solid that face the other way,
/// and all regions of other solids. "Under" is further along `region`'s own side. A
/// cylindrical region needs the view [`View::across`] its axis. Where a blocker's outline
/// doesn't close, all it spans counts as `unsure`.
///
/// A cover no wider than `tol.overlap` doesn't count: the outlines of two faces side by side may
/// overlap by that much. A curved face made of pieces is not held to it piece by piece: see
/// [`counted`].
///
/// # Errors
///
/// [`Halt`] when the poll says so.
pub(super) fn covered(
    region: &Seen,
    blockers: &[&Seen],
    view: &View,
    tol: &Tolerances,
    poll: &mut Poll<'_>,
) -> Result<Covered, Halt> {
    let mut out = Covered::default();
    if !(view.is_finite() && tol.is_finite()) {
        out.open = true;
        return Ok(out);
    }
    let Some(measure) = Measure::of(region, view) else {
        return Ok(out);
    };
    let mut near: Vec<&Seen> = blockers
        .iter()
        .copied()
        .filter(|b| may_cover(b, region, tol.height_of(region, b)))
        .collect();
    near.sort_by(|a, b| a.min[0].total_cmp(&b.min[0]));
    let limits = limits(region, &near, poll)?;
    // Every edge is sorted into its sweep.
    for seen in std::iter::once(&region).chain(&near) {
        poll.tick(count(seen.edges.len()))?;
    }

    let mut own = Sweep::new(region);
    let mut waiting = near.into_iter().map(|b| (b, Sweep::new(b))).peekable();
    let mut live: Vec<(&Seen, Sweep)> = Vec::new();
    for pair in limits.windows(2) {
        let &[left, right] = pair else { continue };
        let strip = Strip {
            left,
            middle: 0.5 * (left + right),
            right,
        };
        let (pieces, open) = own.pieces(strip);
        out.open |= open;
        poll.tick(count(own.across.len()).saturating_add(1))?;
        while let Some(next) = waiting.next_if(|(b, _)| b.min[0] <= strip.middle) {
            live.push(next);
        }
        live.retain(|(b, _)| b.max[0] > strip.middle);
        let mut over = Vec::with_capacity(live.len());
        for (blocker, sweep) in &mut live {
            let (mut theirs, open) = sweep.pieces(strip);
            poll.tick(count(sweep.across.len()).saturating_add(1))?;
            if open {
                // Where it lies here is not known: it may cover all that it spans.
                theirs = vec![Piece::level(blocker.min[1], blocker.max[1])];
            }
            over.push((*blocker, theirs, open));
        }
        let held = count(over.iter().map(|(_, theirs, _)| theirs.len()).sum());

        for piece in pieces {
            poll.tick(held)?;
            out.total += measure.area(piece, strip);
            // What any blocker covers, and what a face that was read covers.
            let mut any = Vec::new();
            let mut known = Vec::new();
            for (blocker, theirs, open) in &over {
                for (held, shared) in theirs.iter().filter_map(|t| Some((t, piece.overlap(*t)?))) {
                    // Reaching further than the region at all, it may lie over any of it.
                    if *open {
                        any.push(Shared::new(shared, blocker));
                        continue;
                    }
                    if matches!(blocker.shape, Shape::Box) {
                        // It counts with the end that faces the region. It has one height and
                        // may cross a leaning region, so it lies over all of the piece as soon
                        // as it reaches further than any of it.
                        let end = if region.side > 0.0 {
                            blocker.high
                        } else {
                            blocker.low
                        };
                        let nearest = nearest(region, piece, shared, view, tol, strip);
                        if region.side * end - nearest > tol.height_of(region, blocker) {
                            any.push(Shared::new(shared, blocker));
                        }
                        continue;
                    }
                    if reaches_further([region, *blocker], [piece, *held], shared, view, tol, strip)
                    {
                        any.push(Shared::new(shared, blocker));
                        known.push(Shared::new(shared, blocker));
                    }
                }
            }
            let mut under_known = 0.0;
            // The width is asked on the surface, as a steep face looks thin.
            let least = [tol.overlap, measure.along()];
            let own = region.piece.then_some(piece);
            for joined in counted(union(known), least, own) {
                out.by.extend(joined.faces);
                let joined = joined.held;
                let area = measure.area(joined, strip);
                under_known += area;
                if out.widest.is_none_or(|(widest, _)| area > widest) {
                    let at = [strip.middle, joined.middle()];
                    let high = height(region, piece, view, tol, at);
                    let lifted = view.x * at[0] + view.y * at[1] + view.up * high;
                    out.widest = Some((area, lifted));
                }
            }
            let under_any: f64 = counted(union(any), least, own)
                .iter()
                .map(|joined| measure.area(joined.held, strip))
                .sum();
            out.blocked += under_known;
            out.unsure += (under_any - under_known).max(0.0);
        }
    }
    Ok(out)
}

/// Whether a blocker that was read lies further along the region's side than the region, over
/// what their pieces of a strip share. Faces of a solid don't cross, so one place settles it,
/// unless they touch there. Where they touch along a line, one is further on beside it.
fn reaches_further(
    [region, blocker]: [&Seen; 2],
    [piece, held]: [Piece; 2],
    shared: Piece,
    view: &View,
    tol: &Tolerances,
    strip: Strip,
) -> bool {
    let least = tol.height_of(region, blocker);
    let middle = [strip.middle, shared.middle()];
    let on_surfaces =
        |at: [f64; 2]| region.side * (blocker.height(view, at) - region.height(view, at));
    let told = [region, blocker].map(|seen| told_by_outline(seen, view, tol));
    if told == [true; 2] && parallel(region, blocker) {
        // One is as far from the other all along them, so it doesn't matter how far up a place
        // is taken to lie. The outlines of two that touch may be the same beside the line, or
        // lie the wrong way round.
        return std::iter::once(middle)
            .chain(shared.beside(strip, 0.0))
            .any(|at| on_surfaces(at) > least);
    }
    let there = region.side
        * (height(blocker, held, view, tol, middle) - height(region, piece, view, tol, middle));
    // A height told by an outline goes with the middle of the strip only.
    there > least
        || told == [false; 2]
            && there >= -least
            && shared
                .beside(strip, 4.0 * region.error.max(blocker.error))
                .any(|at| on_surfaces(at) > least)
}

/// Whether two faces are cylinders whose axes run the same way.
fn parallel(a: &Seen, b: &Seen) -> bool {
    matches!((&a.shape, &b.shape), (Shape::Cylinder { axis: a, .. }, Shape::Cylinder { axis: b, .. })
        if a.cross(*b).len() <= SAME_LIMIT * a.len() * b.len())
}

/// Whether the heights of a face are better told by its outline than by its surface. A round
/// face's outline lies a little beside its surface. On one that is steep the surface is far
/// higher or lower there than the outline. Seen across its axis, one x is one of its straight
/// lines, so it lies between the outline's own heights at the two ends of a piece.
fn told_by_outline(seen: &Seen, view: &View, tol: &Tolerances) -> bool {
    matches!(seen.shape, Shape::Cylinder { axis, .. }
        if axis.dot(view.x).abs() <= SAME_LIMIT
            && seen.error > tol.overlap * axis.cross(view.up).len())
}

/// How high a face lies at a point `at` of one of its pieces of a strip, in the strip's middle.
fn height(seen: &Seen, piece: Piece, view: &View, tol: &Tolerances, at: [f64; 2]) -> f64 {
    if told_by_outline(seen, view, tol) && piece.width() > 0.0 {
        let t = ((at[1] - piece.low.middle) / piece.width()).clamp(0.0, 1.0);
        return piece.low.height + (piece.high.height - piece.low.height) * t;
    }
    seen.height(view, at)
}

/// No point of `region` within `shared`, a part of its own `piece` of a strip, lies nearer than
/// this along its own side.
fn nearest(
    region: &Seen,
    piece: Piece,
    shared: Piece,
    view: &View,
    tol: &Tolerances,
    strip: Strip,
) -> f64 {
    if told_by_outline(region, view, tol) {
        // How far up the face the shared part begins can't be told: the line error may be more
        // than all that is seen of it. So this is the least of the whole piece: it lies between
        // two edges, and no point of an edge is further than the error from the straight line
        // between its two ends.
        let ends = [piece.low.ends, piece.high.ends];
        let ends = ends.as_flattened().iter();
        let least = ends.map(|h| region.side * h).fold(f64::INFINITY, f64::min);
        return least - region.error;
    }
    let ends = [
        (strip.left, shared.low.left, shared.high.left),
        (strip.right, shared.low.right, shared.high.right),
    ];
    let least = |points: &mut dyn Iterator<Item = [f64; 2]>| {
        points
            .map(|at| region.side * region.height(view, at))
            .fold(f64::INFINITY, f64::min)
    };
    match region.shape {
        // Lowest at a corner.
        Shape::Plane { .. } | Shape::Piece { .. } | Shape::Box => least(
            &mut ends
                .iter()
                .flat_map(|&(x, low, high)| [[x, low], [x, high]]),
        ),
        // Seen across its axis, the height is a sum of one part that goes with x, and is lowest
        // at a side of the strip or over the axis, and one that goes evenly with y.
        Shape::Cylinder { origin, .. } => {
            let across = [
                strip.left,
                origin.dot(view.x).clamp(strip.left, strip.right),
                strip.right,
            ];
            let ys = ends.map(|(_, low, high)| [low, high]);
            let ys = ys.as_flattened();
            least(&mut across.iter().flat_map(|&x| ys.iter().map(move |&y| [x, y])))
        }
    }
}

/// Whether `blocker` overlaps the region in the picture and reaches further than it.
fn may_cover(blocker: &Seen, region: &Seen, height: f64) -> bool {
    let further = if region.side > 0.0 {
        blocker.high > region.low + height
    } else {
        blocker.low < region.high - height
    };
    further
        && blocker.min[0] < region.max[0]
        && region.min[0] < blocker.max[0]
        && blocker.min[1] < region.max[1]
        && region.min[1] < blocker.max[1]
}

/// The steps counted for a crossing of two outlines that is kept. Each takes memory, and a
/// strip of its own later on, so the limit on the work bounds how many there are.
const CROSSING: u32 = 16;

/// The values of x that bound the strips: every corner, and every crossing of two outlines,
/// within the region's reach.
fn limits(region: &Seen, near: &[&Seen], poll: &mut Poll<'_>) -> Result<Vec<f64>, Halt> {
    let (from, to) = (region.min[0], region.max[0]);
    let inside = |x: &f64| *x > from && *x < to;
    poll.tick(count(region.edges.len()))?;
    let mut limits: Vec<f64> = region.edges.iter().flatten().map(|p| p[0]).collect();
    if !near.is_empty() {
        // Every edge with the outline it belongs to, its lower end first.
        let mut all: Vec<(Edge, usize)> = Vec::new();
        for (owner, seen) in std::iter::once(&region).chain(near).enumerate() {
            poll.tick(count(seen.edges.len()))?;
            all.extend(
                seen.edges
                    .iter()
                    .map(|e| (rightwards(*e), owner))
                    .filter(|(e, _)| e[1][0] >= from && e[0][0] <= to),
            );
            if owner > 0 {
                limits.extend(seen.edges.iter().flatten().map(|p| p[0]).filter(inside));
            }
        }
        poll.tick(count(all.len()))?;
        if region.piece || near.iter().any(|b| b.piece) {
            // Curved faces that repeat along the view have the same lines over each other, as many as
            // there are faces. They cross any other at the same place.
            all = without_repeats(all);
        } else {
            all.sort_by(|a, b| a.0[0][0].total_cmp(&b.0[0][0]));
        }
        for (i, &(first, owner)) in all.iter().enumerate() {
            for &(second, other) in all.iter().skip(i + 1) {
                if second[0][0] > first[1][0] {
                    break;
                }
                poll.tick(1)?;
                // An outline does not cross itself.
                if (owner != other || owner == SHARED)
                    && let Some(x) = crossing(first, second).filter(inside)
                {
                    poll.tick(CROSSING)?;
                    limits.push(x);
                }
            }
        }
    }
    poll.tick(count(limits.len()))?;
    limits.sort_by(f64::total_cmp);
    limits.dedup_by(|a, b| (*a - *b).abs() < SAME_LIMIT);
    Ok(limits)
}

/// The owner of an edge that several outlines have: none of them, so that it is asked for its
/// crossings with the edges of each.
const SHARED: usize = usize::MAX;

/// Each of some edges once, by the x of their lower ends, those of more than one outline as
/// [`SHARED`]. Two that are shared may have the same owners and no others: to ask for their crossing
/// then finds no more than a corner that they have in common.
fn without_repeats(mut edges: Vec<(Edge, usize)>) -> Vec<(Edge, usize)> {
    let order = |a: &Edge, b: &Edge| {
        let pairs = a.as_flattened().iter().zip(b.as_flattened());
        pairs.fold(Ordering::Equal, |so_far, (a, b)| {
            so_far.then(a.total_cmp(b))
        })
    };
    edges.sort_by(|(a, _), (b, _)| order(a, b));
    edges.dedup_by(|(next, other), (kept, owner)| {
        let same = order(next, kept).is_eq();
        if same && owner != other {
            *owner = SHARED;
        }
        same
    });
    edges
}

/// A number of things looked at, as steps.
pub(super) fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn rightwards([a, b]: Edge) -> Edge {
    if a[0] <= b[0] { [a, b] } else { [b, a] }
}

/// The x at which two edges cross; `None` if they don't, or run parallel.
fn crossing([a, b]: Edge, [c, d]: Edge) -> Option<f64> {
    let cross = |u: [f64; 2], v: [f64; 2]| u[0] * v[1] - u[1] * v[0];
    let first = [b[0] - a[0], b[1] - a[1]];
    let second = [d[0] - c[0], d[1] - c[1]];
    let between = [c[0] - a[0], c[1] - a[1]];
    let span = cross(first, second);
    if span == 0.0 {
        return None;
    }
    let on_first = cross(between, second) / span;
    let on_second = cross(between, first) / span;
    ((0.0..=1.0).contains(&on_first) && (0.0..=1.0).contains(&on_second))
        .then(|| a[0] + on_first * first[0])
}

/// The part of the picture between two limits.
#[derive(Clone, Copy)]
struct Strip {
    left: f64,
    middle: f64,
    right: f64,
}

/// An edge where it runs across a strip: its y at the strip's sides and middle.
#[derive(Clone, Copy)]
struct Line {
    left: f64,
    middle: f64,
    right: f64,
    /// How high it lies in the middle.
    height: f64,
    /// How high the two ends of the edge lie, wherever they are.
    ends: [f64; 2],
}

/// A four-sided piece of a strip: what an outline holds between two of its edges.
#[derive(Clone, Copy)]
struct Piece {
    low: Line,
    high: Line,
}

impl Piece {
    /// The piece between two values of y, all across a strip.
    fn level(low: f64, high: f64) -> Piece {
        let line = |y: f64| Line {
            left: y,
            middle: y,
            right: y,
            height: 0.0,
            ends: [0.0; 2],
        };
        Piece {
            low: line(low),
            high: line(high),
        }
    }

    /// How far it reaches in y, in the middle of the strip.
    fn width(self) -> f64 {
        self.high.middle - self.low.middle
    }

    /// The y half way up, in the middle of the strip.
    fn middle(self) -> f64 {
        0.5 * (self.low.middle + self.high.middle)
    }

    /// Four places half way from the middle of the piece to its sides, two along x and two
    /// along y: no straight line through the middle meets them all. None for a piece less than
    /// `least` wide either way, as its outline may lie beside its surface by a part of that.
    fn beside(self, strip: Strip, least: f64) -> impl Iterator<Item = [f64; 2]> {
        let at = |x: f64, low: f64, high: f64, t: f64| [x, low + (high - low) * t];
        let Line {
            left,
            middle,
            right,
            ..
        } = self.low;
        let high = self.high;
        let half = f64::midpoint;
        let wide = strip.right - strip.left > least && self.width() > least;
        [
            at(
                half(strip.left, strip.middle),
                half(left, middle),
                half(high.left, high.middle),
                0.5,
            ),
            at(
                half(strip.middle, strip.right),
                half(middle, right),
                half(high.middle, high.right),
                0.5,
            ),
            at(strip.middle, middle, high.middle, 0.25),
            at(strip.middle, middle, high.middle, 0.75),
        ]
        .into_iter()
        .filter(move |_| wide)
    }

    /// What two pieces of one strip share. No edges cross within it, so their order in the
    /// middle is their order all the way.
    fn overlap(self, other: Piece) -> Option<Piece> {
        let low = if other.low.middle > self.low.middle {
            other.low
        } else {
            self.low
        };
        let high = if other.high.middle < self.high.middle {
            other.high
        } else {
            self.high
        };
        (high.middle > low.middle).then_some(Piece { low, high })
    }
}

/// What a blocker covers of a piece of a strip.
struct Shared {
    held: Piece,
    face: usize,
    /// The blocker is a piece of a curved face.
    of_curved: bool,
}

impl Shared {
    fn new(held: Piece, blocker: &Seen) -> Shared {
        Shared {
            held,
            face: blocker.face,
            of_curved: blocker.piece,
        }
    }
}

/// What several blockers cover of a piece of a strip without a break.
struct Joined {
    held: Piece,
    faces: Vec<usize>,
    /// A piece of a curved face is among them.
    of_curved: bool,
}

/// The pieces of one strip joined where they overlap or touch, so that nothing counts twice,
/// each with the faces its parts are of.
fn union(mut pieces: Vec<Shared>) -> Vec<Joined> {
    pieces.sort_by(|a, b| a.held.low.middle.total_cmp(&b.held.low.middle));
    let mut joined: Vec<Joined> = Vec::new();
    for next in pieces {
        match joined.last_mut() {
            Some(last) if next.held.low.middle <= last.held.high.middle + SAME_LIMIT => {
                if next.held.high.middle > last.held.high.middle {
                    last.held.high = next.held.high;
                }
                last.faces.push(next.face);
                last.of_curved |= next.of_curved;
            }
            _ => joined.push(Joined {
                held: next.held,
                faces: vec![next.face],
                of_curved: next.of_curved,
            }),
        }
    }
    joined
}

/// Of what is joined, that which is wider than `overlap` on the surface, where one unit of y
/// measures `along`: asked before joining, narrow faces side by side would cover nothing.
///
/// Two limits are for whole faces only, as their pieces would lose all there is. In a run with no
/// gap wider than that, whatever its faces are, those that are pieces of curved faces are asked for
/// their width together; the gaps themselves stay uncovered. And `own`, the region's piece of the
/// strip where the region is itself a piece of a curved face, may be narrower: a run that covers it
/// from side to side counts, all of it.
fn counted(joined: Vec<Joined>, [overlap, along]: [f64; 2], own: Option<Piece>) -> Vec<Joined> {
    let wide = |width: f64| width * along > overlap;
    let near = |a: &Joined, b: &Joined| !wide(b.held.low.middle - a.held.high.middle);
    let counts = |run: &[Joined]| -> Vec<bool> {
        let curved = run.iter().filter(|j| j.of_curved);
        let curved_wide = wide(curved.map(|j| j.held.width()).sum());
        let whole = own.is_some_and(|own| {
            let from = run.first().map(|j| j.held.low.middle);
            let to = run.last().map(|j| j.held.high.middle);
            from.is_some_and(|y| y <= own.low.middle + SAME_LIMIT)
                && to.is_some_and(|y| y >= own.high.middle - SAME_LIMIT)
        });
        let one = |j: &Joined| whole || j.of_curved && curved_wide || wide(j.held.width());
        run.iter().map(one).collect()
    };
    let kept: Vec<bool> = joined.chunk_by(near).flat_map(counts).collect();
    let kept = joined.into_iter().zip(kept);
    kept.filter_map(|(j, keep)| keep.then_some(j)).collect()
}

/// Walks an outline's edges from left to right: an edge joins once its left end is passed and
/// leaves after its right end, so that each strip looks only at the edges across it.
struct Sweep {
    waiting: std::iter::Peekable<std::vec::IntoIter<Raised>>,
    across: Vec<Raised>,
}

/// An edge, its left end first, and the heights of its two ends.
type Raised = (Edge, [f64; 2]);

impl Sweep {
    fn new(seen: &Seen) -> Sweep {
        // A box has no heights along its edges.
        let rises = seen
            .rises
            .iter()
            .copied()
            .chain(std::iter::repeat([0.0; 2]));
        let mut edges: Vec<Raised> = seen
            .edges
            .iter()
            .zip(rises)
            .map(|(&[a, b], [at_a, at_b])| {
                if a[0] <= b[0] {
                    ([a, b], [at_a, at_b])
                } else {
                    ([b, a], [at_b, at_a])
                }
            })
            .collect();
        edges.sort_by(|(a, _), (b, _)| a[0][0].total_cmp(&b[0][0]));
        Sweep {
            waiting: edges.into_iter().peekable(),
            across: Vec::new(),
        }
    }

    /// What the outline holds of a strip, by the even-odd count, and whether an edge is left
    /// without a partner, as only an outline that doesn't close leaves one. The strips must
    /// be asked for from left to right.
    fn pieces(&mut self, strip: Strip) -> (Vec<Piece>, bool) {
        while let Some(edge) = self.waiting.next_if(|(e, _)| e[0][0] <= strip.middle) {
            self.across.push(edge);
        }
        self.across.retain(|(e, _)| e[1][0] > strip.middle);
        let mut lines: Vec<Line> = self
            .across
            .iter()
            .map(|&([a, b], [at_a, at_b])| {
                let slope = (b[1] - a[1]) / (b[0] - a[0]);
                let y = |x: f64| a[1] + slope * (x - a[0]);
                let way = (strip.middle - a[0]) / (b[0] - a[0]);
                Line {
                    left: y(strip.left),
                    middle: y(strip.middle),
                    right: y(strip.right),
                    height: at_a + (at_b - at_a) * way,
                    ends: [at_a, at_b],
                }
            })
            .collect();
        lines.sort_by(|a, b| a.middle.total_cmp(&b.middle));
        let (pairs, alone) = lines.as_chunks::<2>();
        let pieces = pairs.iter().map(|&[low, high]| Piece { low, high });
        (pieces.collect(), !alone.is_empty())
    }
}

/// How an area of the picture measures on the region's surface.
enum Measure {
    /// A plane: the seen area times `stretch`.
    Flat { stretch: f64, along: f64 },
    /// A cylinder whose axis runs along the strips, at `axis_x` in the picture.
    Round {
        axis_x: f64,
        radius: f64,
        stretch: f64,
        along: f64,
    },
}

impl Measure {
    /// `None` for a box, which has no surface to measure. A piece is seen as its plane.
    fn of(region: &Seen, view: &View) -> Option<Measure> {
        match region.shape {
            Shape::Plane { normal, .. } => {
                let (rise, up) = (normal.dot(view.y), normal.dot(view.up));
                Some(Measure::Flat {
                    stretch: 1.0 / up.abs(),
                    along: det::sqrt(rise * rise + up * up) / up.abs(),
                })
            }
            // The axis looks shorter than it is by the sine of its angle to the view.
            Shape::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => Some(Measure::Round {
                axis_x: origin.dot(view.x),
                radius,
                stretch: radius / axis.dot(view.y).abs(),
                along: 1.0 / axis.dot(view.y).abs(),
            }),
            Shape::Piece { .. } | Shape::Box => None,
        }
    }

    /// The way along the surface to one unit of y, at one x. A band of the surface is no wider
    /// than any way across it, so none is taken for narrower than it is.
    fn along(&self) -> f64 {
        match *self {
            Measure::Flat { along, .. } | Measure::Round { along, .. } => along,
        }
    }

    fn area(&self, piece: Piece, strip: Strip) -> f64 {
        let width = strip.right - strip.left;
        let at_left = piece.high.left - piece.low.left;
        let at_right = piece.high.right - piece.low.right;
        match *self {
            Measure::Flat { stretch, .. } => 0.5 * (at_left + at_right) * width * stretch,
            // With s the distance in x from the axis and h the piece's height in y, the
            // integral of h radius / sqrt(radius² - s²), over the sine. A nearly upright
            // edge can make a strip a hair wide with a very steep side, so it is written
            // without the difference of two large terms.
            Measure::Round {
                axis_x,
                radius,
                stretch,
                ..
            } => {
                let from = (strip.left - axis_x).clamp(-radius.abs(), radius.abs());
                let to = (strip.right - axis_x).clamp(-radius.abs(), radius.abs());
                let run = to - from;
                if run <= 0.0 {
                    return 0.0;
                }
                // The circle's height over the line through the axis, and how it changes.
                let over = |s: f64| det::sqrt(((radius - s) * (radius + s)).max(0.0));
                let both = over(from) + over(to);
                let rise = if both > 0.0 {
                    -run * (from + to) / both
                } else {
                    0.0
                };
                // The angle round the axis, from the chord.
                let chord = det::sqrt(run * run + rise * rise);
                let turn = 2.0 * det::asin((chord / (2.0 * radius)).min(1.0));
                let tilt = (at_right - at_left) / width;
                // The height half way along what is measured, which is not the middle of
                // the strip where the strip reaches past the radius.
                let cut = 0.5 * (from + to) - (0.5 * (strip.left + strip.right) - axis_x);
                let mean = 0.5 * (at_left + at_right) + tilt * cut;
                stretch * (mean * turn - tilt * (rise + 0.5 * (from + to) * turn))
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeSet;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

    use cad_values::Vec3;

    use super::super::seen::{Seen, Unusable, holds};
    use super::super::{Halt, Patch, Poll, Shape, Tolerances, View};
    use super::{Covered, Line, Measure, Piece, Strip, Sweep, covered};
    use crate::det;
    use crate::vec_geom::Vec3Geom as _;

    /// How far the outlines of the curved tests lie from the true circles.
    pub(in super::super) const SAG: f64 = 1e-3;

    pub(in super::super) fn tolerances() -> Tolerances {
        Tolerances {
            angle: 1e-6,
            height: 1e-6,
            piece_height: 5e-3,
            overlap: 2e-3,
            steps: 16,
        }
    }

    pub(in super::super) fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// A flat face of solid 0 with these corners, its normal out of the material.
    pub(in super::super) fn flat(normal: Vec3, corners: &[Vec3]) -> Patch {
        Patch {
            face: 0,
            solid: 0,
            shape: Shape::Plane {
                normal,
                on: corners.first().copied().unwrap_or_default(),
            },
            rings: vec![corners.to_vec()],
            error: 0.0,
        }
    }

    /// A level rectangle at height `z`, facing up or down.
    pub(in super::super) fn rect(z: f64, x0: f64, x1: f64, y0: f64, y1: f64, up: bool) -> Patch {
        flat(
            v(0.0, 0.0, if up { 1.0 } else { -1.0 }),
            &[v(x0, y0, z), v(x1, y0, z), v(x1, y1, z), v(x0, y1, z)],
        )
    }

    /// The points of an arc within [`SAG`] of it: `centre + radius (cos t e1 + sin t e2)`.
    pub(in super::super) fn arc(
        centre: Vec3,
        radius: f64,
        e1: Vec3,
        e2: Vec3,
        from: f64,
        to: f64,
    ) -> Vec<Vec3> {
        arc_within(SAG, centre, radius, e1, e2, from, to)
    }

    /// The points of an arc no further than `within` from it.
    pub(in super::super) fn arc_within(
        within: f64,
        centre: Vec3,
        radius: f64,
        e1: Vec3,
        e2: Vec3,
        from: f64,
        to: f64,
    ) -> Vec<Vec3> {
        let most = 2.0 * det::acos(1.0 - within / radius);
        let count = ((to - from).abs() / most).ceil() as u32;
        (0..=count)
            .map(|i| {
                let t = from + (to - from) * f64::from(i) / f64::from(count);
                centre + (e1 * det::cos(t) + e2 * det::sin(t)) * radius
            })
            .collect()
    }

    pub(in super::super) fn cylinder(
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        outward: f64,
        rings: Vec<Vec<Vec3>>,
    ) -> Patch {
        Patch {
            face: 0,
            solid: 0,
            shape: Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            },
            rings,
            error: SAG,
        }
    }

    /// A whole cylinder with square ends, its one loop running out and back along the seam
    /// at the angle `seam`.
    fn whole_cylinder(axis: Vec3, radius: f64, length: f64, seam: f64) -> Patch {
        let e1 = v(1.0, 0.0, 0.0);
        let e2 = axis.cross(e1);
        // Round one end, along the seam, back round the other end and along the seam again.
        let mut ring = arc(v(0.0, 0.0, 0.0), radius, e1, e2, seam, seam + TAU);
        ring.extend(arc(axis * length, radius, e1, e2, seam + TAU, seam));
        cylinder(v(0.0, 0.0, 0.0), axis, radius, 1.0, vec![ring])
    }

    fn sum(region: &Seen, blockers: &[&Seen], view: &View) -> Covered {
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        covered(region, blockers, view, &tolerances(), &mut poll).unwrap()
    }

    fn seen(patch: &Patch, view: &View, side: f64) -> Seen {
        Seen::new(patch, view, side).unwrap().unwrap()
    }

    /// Measures the side `side` of `region` under `patches`, choosing the blockers as a caller
    /// does: of its own solid what faces the other way, of other solids everything.
    fn under(region: &Patch, patches: &[Patch], view: &View, side: f64) -> Covered {
        let region = seen(region, view, side);
        let others: Vec<(f64, Seen)> = patches
            .iter()
            .flat_map(|p| [1.0, -1.0].map(|s| Seen::new(p, view, s).unwrap().map(|seen| (s, seen))))
            .flatten()
            .collect();
        let blockers: Vec<&Seen> = others
            .iter()
            .filter(|(s, other)| other.solid != region.solid || *s != side)
            .map(|(_, other)| other)
            .collect();
        sum(&region, &blockers, view)
    }

    fn upright() -> View {
        View::along(v(0.0, 0.0, 1.0)).unwrap()
    }

    pub(in super::super) fn near(got: f64, want: f64, within: f64) {
        assert!((got - want).abs() <= within, "{got}, not {want}");
    }

    #[test]
    fn a_lug_narrower_than_any_grid_is_measured() {
        let plate = rect(0.0, 0.0, 100.0, 0.0, 100.0, true);
        let lug = Patch {
            face: 7,
            ..rect(15.0, 10.0, 28.0, 50.0, 50.02, false)
        };
        let got = under(&plate, &[lug], &upright(), 1.0);
        // 100 × 100, of which 18 × 0.02.
        near(got.total, 10_000.0, 1e-6);
        near(got.blocked, 0.36, 1e-6);
        assert_eq!(got.by, BTreeSet::from([7]));
        // The one piece is the lug's shadow: its middle is on the plate, under the lug's middle.
        let (area, at) = got.widest.unwrap();
        near(area, 0.36, 1e-6);
        assert!(at.dist(v(19.0, 50.01, 0.0)) < 1e-9, "{at:?}");
    }

    /// A steep face looks thinner than any overlap that counts, whichever way it leans.
    #[test]
    fn a_steep_face_is_as_wide_as_it_is_not_as_it_looks() {
        // 100 wide and 100 high, leaning 5e-6 off the view: 0.0005 deep in the picture.
        let lean = 5e-6;
        for angle in [0.0, FRAC_PI_4, FRAC_PI_2, 2.0] {
            let (sin, cos) = det::sin_cos(angle);
            let (out, along) = (v(cos, sin, 0.0), v(-sin, cos, 0.0));
            let at = |s: f64, z: f64| along * s - out * (lean * z) + v(0.0, 0.0, z);
            let wall = flat(
                out + v(0.0, 0.0, lean),
                &[
                    at(0.0, 0.0),
                    at(100.0, 0.0),
                    at(100.0, 100.0),
                    at(0.0, 100.0),
                ],
            );
            let roof = rect(100.5, -200.0, 200.0, -200.0, 200.0, false);
            near(
                under(&wall, &[roof], &square_on(), 1.0).blocked,
                10_000.0,
                1e-3,
            );
        }
        // Half of a cylinder of radius 5 and length 100 whose axis leans as little.
        let axis = v(0.0, lean, 1.0).normalized().unwrap();
        let view = View::across(v(0.0, 0.0, 1.0), axis).unwrap();
        let roof = rect(100.5, -50.0, 50.0, -50.0, 50.0, false);
        let got = under(&whole_cylinder(axis, 5.0, 100.0, 0.3), &[roof], &view, 1.0);
        near(got.blocked, 500.0 * PI, 0.1);
        // The place it names is on the cylinder, whose axis is the Z axis but for 0.0005.
        let (_, at) = got.widest.unwrap();
        near(det::sqrt(at.x * at.x + at.y * at.y), 5.0, 0.002);
        assert!((-0.001..=100.001).contains(&at.z), "{at:?}");
    }

    /// The outline of a steep round face can't tell how far up it a place of the picture lies:
    /// 0.0005 of the picture is all of its height, and the outline is up to 0.001 off.
    #[test]
    fn a_box_over_part_of_a_steep_round_face_leaves_that_part_unsure() {
        let axis = v(0.0, 5e-6, 1.0).normalized().unwrap();
        let view = View::across(v(0.0, 0.0, 1.0), axis).unwrap();
        let round = whole_cylinder(axis, 5.0, 100.0, 0.3);
        let strip = Strip {
            left: -0.001,
            middle: 0.0,
            right: 0.001,
        };
        for side in [1.0, -1.0] {
            let (pieces, _) = Sweep::new(&seen(&round, &view, side)).pieces(strip);
            let [piece] = pieces[..] else {
                panic!("{} pieces", pieces.len())
            };
            // From half way up the face as seen, and in height to or from its middle.
            let from = piece.middle();
            let (low, high) = if side > 0.0 {
                (40.0, 50.0)
            } else {
                (50.0, 60.0)
            };
            let at = |z: f64| {
                let corners = [
                    (-0.001, from),
                    (0.001, from),
                    (0.001, from + 1.0),
                    (-0.001, from + 1.0),
                ];
                corners
                    .map(|(x, y)| view.x * x + view.y * y + view.up * z)
                    .to_vec()
            };
            let boxed = Patch {
                shape: Shape::Box,
                rings: vec![at(low), at(high)],
                ..rect(0.0, 0.0, 1.0, 0.0, 1.0, false)
            };
            // 0.002 wide and half of 100 long.
            near(under(&round, &[boxed], &view, side).unsure, 0.1, 0.01);
        }
    }

    /// The box is over the low part of the piece and under its high part.
    #[test]
    fn a_box_that_reaches_past_any_of_a_leaning_piece_leaves_it_unsure() {
        let boxed = |y0: f64, z0: f64, z1: f64| {
            let mut patch = rect(z0, 0.0, 10.0, y0, 10.0, false);
            patch
                .rings
                .extend(rect(z1, 0.0, 10.0, y0, 10.0, false).rings);
            Patch {
                shape: Shape::Box,
                ..patch
            }
        };
        // The plane z = y, 10 × 10 in the picture and 10 × 10 √2 itself.
        let up = flat(
            v(0.0, -1.0, 1.0),
            &[
                v(0.0, 0.0, 0.0),
                v(10.0, 0.0, 0.0),
                v(10.0, 10.0, 10.0),
                v(0.0, 10.0, 10.0),
            ],
        );
        let down = flat(v(0.0, 1.0, -1.0), &up.rings[0]);
        let whole = 100.0 * det::sqrt(2.0);
        let unsure = |region: &Patch, side: f64, by: Patch| {
            let got = under(region, &[by], &square_on(), side);
            near(got.blocked, 0.0, 0.0);
            near(got.total, whole, 1e-9);
            got.unsure
        };
        near(unsure(&up, 1.0, boxed(0.0, 4.8, 4.9)), whole, 1e-9);
        near(unsure(&down, -1.0, boxed(0.0, 5.1, 5.2)), whole, 1e-9);
        // Below all of the plane; and below all of the part it spans, where z is 5 to 10.
        near(unsure(&up, 1.0, boxed(0.0, -5.0, -4.0)), 0.0, 0.0);
        near(unsure(&up, 1.0, boxed(5.0, 3.0, 4.0)), 0.0, 0.0);

        // A cylinder of radius 5 rising at 45° over a length of 10 √2. Along each of its
        // lines the upper half starts at most 5/√2 high and ends 10 higher.
        let axis = v(0.0, 1.0, 1.0).normalized().unwrap();
        let round = whole_cylinder(axis, 5.0, 10.0 * det::sqrt(2.0), 0.3);
        let mut flat_box = rect(4.0, -20.0, 20.0, -20.0, 20.0, false);
        flat_box
            .rings
            .extend(rect(5.0, -20.0, 20.0, -20.0, 20.0, false).rings);
        let flat_box = Patch {
            shape: Shape::Box,
            ..flat_box
        };
        // Half of it: 5 π × 10 √2.
        near(
            under(&round, &[flat_box], &square_on(), 1.0).unsure,
            222.144,
            0.05,
        );
    }

    /// Teeth beside each other, each a little longer than the last, on a spine at x = 0.
    fn comb(teeth: u32) -> Patch {
        let corners: Vec<Vec3> = (0..teeth)
            .flat_map(|i| {
                let (y, long) = (f64::from(i), 100.0 + f64::from(i) * 0.01);
                [
                    v(0.0, y, 0.0),
                    v(long, y, 0.0),
                    v(long, y + 0.5, 0.0),
                    v(0.0, y + 0.5, 0.0),
                ]
            })
            .chain([v(-1.0, f64::from(teeth), 0.0), v(-1.0, 0.0, 0.0)])
            .collect();
        flat(v(0.0, 0.0, 1.0), &corners)
    }

    /// Every strip goes through all the edges across it, also with nothing above.
    #[test]
    fn a_comb_with_nothing_above_it_counts_its_steps() {
        let comb = seen(&comb(1000), &square_on(), 1.0);
        let run = |stopped: &dyn Fn() -> bool, limit: Option<u64>| {
            let mut poll = Poll::new(stopped, limit);
            covered(&comb, &[], &square_on(), &tolerances(), &mut poll).err()
        };
        assert_eq!(run(&|| false, Some(100_000)), Some(Halt::Spent));
        // Asked first at the start, then every 4,096 steps.
        let asked = std::cell::Cell::new(0);
        let later = || {
            asked.set(asked.get() + 1);
            asked.get() > 5
        };
        assert_eq!(run(&later, None), Some(Halt::Stopped));
    }

    #[test]
    fn overlapping_blockers_count_once() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let blockers = [
            rect(5.0, 0.0, 6.0, 0.0, 10.0, false),
            rect(6.0, 4.0, 10.0, 0.0, 10.0, false),
        ];
        // Together the two cover all 10 × 10.
        near(
            under(&region, &blockers, &upright(), 1.0).blocked,
            100.0,
            1e-9,
        );
    }

    #[test]
    fn a_blocker_below_does_not_count() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let below = [
            rect(-1.0, 0.0, 6.0, 0.0, 10.0, false),
            rect(-1.0, 4.0, 10.0, 0.0, 10.0, false),
        ];
        let got = under(&region, &below, &upright(), 1.0);
        near(got.blocked, 0.0, 0.0);
        assert!(got.by.is_empty());

        // A region that faces down is covered from below.
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, false);
        let below = [
            rect(-1.0, 0.0, 6.0, 0.0, 10.0, true),
            rect(-1.0, 4.0, 10.0, 0.0, 10.0, true),
        ];
        near(
            under(&region, &below, &upright(), -1.0).blocked,
            100.0,
            1e-9,
        );
    }

    #[test]
    fn a_slanted_plane_reports_its_own_area() {
        // 10 × 10 on a plane 60° from level: seen from above it is 10 × 5.
        let (cos, sin) = (0.5, 3f64.sqrt() / 2.0);
        let slope = flat(
            v(0.0, -sin, cos),
            &[
                v(0.0, 0.0, 0.0),
                v(10.0, 0.0, 0.0),
                v(10.0, 10.0 * cos, 10.0 * sin),
                v(0.0, 10.0 * cos, 10.0 * sin),
            ],
        );
        let lid = rect(20.0, -1.0, 11.0, -1.0, 11.0, false);
        let got = under(&slope, &[lid], &upright(), 1.0);
        near(got.total, 100.0, 1e-6);
        near(got.blocked, 100.0, 1e-6);
    }

    #[test]
    fn half_a_cylinder_seen_from_above_keeps_its_full_area() {
        let (x, z) = (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let along = v(0.0, 30.0, 0.0);
        let first = arc(v(0.0, 0.0, 0.0), 10.0, x, z, 0.0, PI);
        let second = arc(along, 10.0, x, z, PI, 0.0);
        let ring = [first, second].concat();
        let view = View::across(z, v(0.0, 1.0, 0.0)).unwrap();
        let boss = cylinder(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 10.0, 1.0, vec![ring]);
        // Half of 2π × 10 × 30.
        near(under(&boss, &[], &view, 1.0).total, 942.478, 0.01);

        // At x = 6 the circle of radius 10 is 8 above and below its axis. A boss has its side
        // that faces up above; a hole has it below, as the floor of the hole.
        let hole = Patch {
            shape: Shape::Cylinder {
                origin: v(0.0, 0.0, 0.0),
                axis: v(0.0, 1.0, 0.0),
                radius: 10.0,
                outward: -1.0,
            },
            rings: boss.rings.clone(),
            ..boss
        };
        let top = Seen::new(&boss, &view, 1.0).unwrap().unwrap();
        near(top.height(&view, [6.0, 15.0]), 8.0, 1e-9);
        let ceiling = Seen::new(&hole, &view, -1.0).unwrap().unwrap();
        near(ceiling.height(&view, [6.0, 15.0]), 8.0, 1e-9);
        // The other side of each lies the other way.
        let whole = whole_cylinder(v(0.0, 1.0, 0.0), 10.0, 30.0, 0.0);
        let bored = Patch {
            shape: hole.shape,
            ..whole.clone()
        };
        let bottom = Seen::new(&whole, &view, -1.0).unwrap().unwrap();
        near(bottom.height(&view, [6.0, 15.0]), -8.0, 1e-9);
        let floor = Seen::new(&bored, &view, 1.0).unwrap().unwrap();
        near(floor.height(&view, [6.0, 15.0]), -8.0, 1e-9);
    }

    #[test]
    fn a_tilted_cylinder_keeps_its_full_area() {
        let (s, c) = det::sin_cos(FRAC_PI_4);
        let axis = v(0.0, s, c);
        let patch = whole_cylinder(axis, 4.0, 30.0, 0.0);
        let view = View::across(v(0.0, 0.0, 1.0), axis).unwrap();
        // The half that faces up: π × 4 × 30.
        near(under(&patch, &[], &view, 1.0).total, 376.991, 0.01);
    }

    #[test]
    fn a_seam_facing_the_viewer_changes_nothing() {
        let axis = v(0.0, 1.0, 0.0);
        let view = View::across(v(0.0, 0.0, 1.0), axis).unwrap();
        // With the axis along Y, the angle -π/2 from X is the top.
        for seam in [-FRAC_PI_2, -FRAC_PI_2 + 40f64.to_radians()] {
            let patch = whole_cylinder(axis, 10.0, 30.0, seam);
            // The half that faces up: π × 10 × 30.
            near(under(&patch, &[], &view, 1.0).total, 942.478, 0.01);
            let up = Seen::new(&patch, &view, 1.0).unwrap().unwrap();
            assert!(holds(&up.edges, [0.01, 15.0]) && holds(&up.edges, [9.0, 1.0]));
            assert!(!holds(&up.edges, [10.5, 15.0]) && !holds(&up.edges, [0.0, 31.0]));
        }
    }

    #[test]
    fn a_blocker_crossing_the_edge_counts_only_inside() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let blocker = rect(5.0, 5.0, 15.0, 5.0, 15.0, false);
        // The corner they share: 5 × 5.
        near(
            under(&region, &[blocker], &upright(), 1.0).blocked,
            25.0,
            1e-9,
        );
    }

    #[test]
    fn a_box_blocker_is_unsure_not_blocked() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let quarter = Patch {
            shape: Shape::Box,
            ..rect(5.0, 0.0, 5.0, 0.0, 5.0, false)
        };
        let got = under(&region, &[quarter], &upright(), 1.0);
        near(got.blocked, 0.0, 0.0);
        near(got.unsure, 25.0, 1e-9);
        assert!(got.by.is_empty());

        // The same box given by all eight of its corners. A region that faces down meets it
        // only from above it, at its bottom.
        let at = |z: f64| {
            [
                v(0.0, 0.0, z),
                v(5.0, 0.0, z),
                v(5.0, 5.0, z),
                v(0.0, 5.0, z),
            ]
        };
        let (low, high) = (at(-7.0), at(-5.0));
        let below = Patch {
            shape: Shape::Box,
            rings: vec![low.to_vec(), high.to_vec()],
            ..rect(0.0, 0.0, 1.0, 0.0, 1.0, false)
        };
        let down = rect(0.0, 0.0, 10.0, 0.0, 10.0, false);
        let patches = [below];
        near(under(&down, &patches, &upright(), -1.0).unsure, 25.0, 1e-9);
        near(under(&region, &patches, &upright(), 1.0).unsure, 0.0, 0.0);
    }

    #[test]
    fn a_stop_request_stops_the_sum() {
        let view = upright();
        let plate = rect(0.0, 0.0, 100.0, 0.0, 100.0, true);
        let lug = rect(15.0, 10.0, 28.0, 50.0, 50.02, false);
        let plate = Seen::new(&plate, &view, 1.0).unwrap().unwrap();
        let lug = Seen::new(&lug, &view, -1.0).unwrap().unwrap();
        let stopped = || true;
        let mut poll = Poll::new(&stopped, None);
        let got = covered(&plate, &[&lug], &view, &tolerances(), &mut poll);
        assert!(matches!(got, Err(Halt::Stopped)));
    }

    #[test]
    fn a_spent_limit_ends_the_sum() {
        let view = upright();
        let plate = rect(0.0, 0.0, 100.0, 0.0, 100.0, true);
        let lug = rect(15.0, 10.0, 28.0, 50.0, 50.02, false);
        let plate = Seen::new(&plate, &view, 1.0).unwrap().unwrap();
        let lug = Seen::new(&lug, &view, -1.0).unwrap().unwrap();
        let stopped = || false;
        let mut poll = Poll::new(&stopped, Some(1));
        let got = covered(&plate, &[&lug], &view, &tolerances(), &mut poll);
        assert!(matches!(got, Err(Halt::Spent)));
    }

    #[test]
    fn another_solid_pressed_on_top_blocks() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let other = |patch: Patch| Patch { solid: 1, ..patch };
        let bottom = other(rect(0.0, 0.0, 5.0, 0.0, 5.0, false));
        let top = other(rect(5.0, 0.0, 5.0, 0.0, 5.0, true));
        // The bottom is no higher than the region; the top covers a quarter, 5 × 5.
        near(
            under(&region, &[bottom, top], &upright(), 1.0).blocked,
            25.0,
            1e-9,
        );
        let bottom = other(rect(0.0, 0.0, 5.0, 0.0, 5.0, false));
        near(under(&region, &[bottom], &upright(), 1.0).blocked, 0.0, 0.0);
    }

    /// A picture measured with x and y along the world's.
    fn square_on() -> View {
        View {
            up: v(0.0, 0.0, 1.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 1.0, 0.0),
        }
    }

    /// [`square_on`] turned by `angle` about `up`.
    fn turned(angle: f64) -> View {
        let (s, c) = det::sin_cos(angle);
        View {
            up: v(0.0, 0.0, 1.0),
            x: v(c, s, 0.0),
            y: v(-s, c, 0.0),
        }
    }

    /// The half under its axis of a cylinder of radius 4 and length 30 along Y, the corners
    /// at the ends of its arcs lifted and lowered by `noise` in turn.
    fn lower_half(noise: f64) -> Patch {
        let (x, z) = (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let along = v(0.0, 30.0, 0.0);
        let mut first = arc(v(0.0, 0.0, 0.0), 4.0, x, z, PI, TAU);
        let mut second = arc(along, 4.0, x, z, TAU, PI);
        let lift = v(0.0, 0.0, noise);
        for points in [&mut first, &mut second] {
            let last = points.len() - 1;
            points[0] += lift;
            points[last] -= lift;
        }
        let ring = [first, second].concat();
        cylinder(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 4.0, 1.0, vec![ring])
    }

    fn floor_under_it() -> Patch {
        rect(-10.0, -40.0, 40.0, -20.0, 50.0, true)
    }

    /// A tilted shadow ends in tips thinner than `overlap`, which do not count: less than
    /// 2e-3 × 2e-3 at each of its four corners.
    const TIPS: f64 = 1.6e-5;

    #[test]
    fn a_round_blocker_with_its_seam_at_the_side_casts_its_whole_shadow() {
        // With the axis along Y the angle 0 from X is the side, where the face turns over.
        let round = [whole_cylinder(v(0.0, 1.0, 0.0), 4.0, 30.0, 0.0)];
        // The axis along the strips, across them, and at odd angles to them.
        for angle in [0.0, FRAC_PI_2, FRAC_PI_4, 0.3] {
            // Its shadow is 2 × 4 wide and 30 long, on a floor below it and on a ceiling
            // above it: one half of it casts each.
            let ceiling = rect(10.0, -40.0, 40.0, -20.0, 50.0, false);
            for (plate, side) in [(floor_under_it(), 1.0), (ceiling, -1.0)] {
                let got = under(&plate, &round, &turned(angle), side);
                near(got.blocked, 240.0, TIPS);
                near(got.unsure, 0.0, 0.0);
            }
        }
    }

    #[test]
    fn noise_on_the_turn_over_line_loses_nothing() {
        // The last of these has no error to hide the noise in.
        for (noise, error) in [(1e-12, SAG), (-1e-12, SAG), (1e-9, SAG), (1e-12, 0.0)] {
            for angle in [0.0, FRAC_PI_2, FRAC_PI_4] {
                let half = Patch {
                    error,
                    ..lower_half(noise)
                };
                let got = under(&floor_under_it(), &[half], &turned(angle), 1.0);
                near(got.blocked, 240.0, TIPS);
                near(got.unsure, 0.0, 0.0);
            }
        }
    }

    #[test]
    fn a_blocker_that_does_not_close_is_unsure_not_free() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        // The edges of a 5 × 5 square, each left out in turn.
        let view = square_on();
        let region = seen(&region, &view, 1.0);
        let without = |gone: usize| {
            let mut lid = seen(&rect(5.0, 2.0, 7.0, 2.0, 7.0, false), &view, -1.0);
            lid.edges.remove(gone);
            sum(&region, &[&lid], &view)
        };
        for gone in 0..4 {
            let got = without(gone);
            near(got.blocked + got.unsure, 25.0, 1e-9);
        }
        // Without its edge along y = 2, which runs across the strips, nothing is certain.
        let got = without(0);
        near(got.blocked, 0.0, 0.0);
        near(got.unsure, 25.0, 1e-9);
        assert!(got.by.is_empty());
    }

    #[test]
    fn narrow_blockers_side_by_side_count_together() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        // 1,000 strips 0.0015 wide and 10 long, their shared sides rounded apart. Widths are
        // measured along the strips, so with the narrow side along y one more strip, alone
        // and 0.001 wide, is too narrow to count.
        let (wide, long) = (0.0015, (0.0, 10.0));
        for along_x in [true, false] {
            for boxed in [false, true] {
                let strip = |face: usize, from: f64, to: f64| {
                    let (x, y) = if along_x {
                        ((from, to), long)
                    } else {
                        (long, (from, to))
                    };
                    let flat = rect(5.0, x.0, x.1, y.0, y.1, false);
                    let shape = if boxed { Shape::Box } else { flat.shape };
                    Patch {
                        face,
                        shape,
                        ..flat
                    }
                };
                let mut lids: Vec<Patch> = (0..1000)
                    .map(|i| {
                        let from = f64::from(i) * wide;
                        strip(i as usize, from, from + wide)
                    })
                    .collect();
                if !along_x {
                    lids.push(strip(5000, 8.0, 8.001));
                }
                let got = under(&region, &lids, &square_on(), 1.0);
                // 1.5 × 10.
                if boxed {
                    near(got.unsure, 15.0, 1e-9);
                    near(got.blocked, 0.0, 0.0);
                    assert!(got.by.is_empty());
                } else {
                    near(got.blocked, 15.0, 1e-9);
                    near(got.unsure, 0.0, 1e-9);
                    assert_eq!(got.by, (0..1000).collect());
                }
            }
        }
    }

    /// A level piece of a curved face over these x and y, 10 long.
    fn piece(z: f64, along_x: bool, [from, to]: [f64; 2], up: bool) -> Patch {
        let flat = if along_x {
            rect(z, from, to, 0.0, 10.0, up)
        } else {
            rect(z, 0.0, 10.0, from, to, up)
        };
        let side = v(0.0, 0.0, if up { 1.0 } else { -1.0 });
        Patch {
            shape: Shape::Piece {
                normal: side,
                faces: side,
            },
            ..flat
        }
    }

    #[test]
    fn narrow_pieces_under_one_lid_are_covered() {
        let wide = 0.0015;
        for along_x in [true, false] {
            for boxed in [false, true] {
                let mut lid = rect(5.0, -1.0, 11.0, -1.0, 11.0, false);
                if boxed {
                    lid.shape = Shape::Box;
                }
                let (mut total, mut covered) = (0.0, 0.0);
                for i in 0..1000 {
                    let from = f64::from(i) * wide;
                    let region = piece(0.0, along_x, [from, from + wide], true);
                    let got = under(&region, std::slice::from_ref(&lid), &square_on(), 1.0);
                    total += got.total;
                    covered += if boxed { got.unsure } else { got.blocked };
                }
                // 1,000 × 0.0015 × 10.
                near(total, 15.0, 1e-9);
                near(covered, 15.0, 1e-9);
            }
        }
    }

    /// The grooves of a shaft lie over each other like this, each of the same pieces.
    #[test]
    fn pieces_that_repeat_along_the_view_are_crossed_once() {
        let down = v(0.0, 0.0, -1.0);
        // Two halves of the square that overlap: under both together lies all of it but the corner
        // between their slanted sides, 10 × 5 / 2.
        let halves = [
            [[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]],
            [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
        ];
        let lids: Vec<Patch> = (0..200)
            .map(|face| {
                let corners = halves[face % 2].map(|[x, y]| v(x, y, 1.0 + face as f64));
                Patch {
                    face,
                    shape: Shape::Piece {
                        normal: down,
                        faces: down,
                    },
                    ..flat(down, &corners)
                }
            })
            .collect();
        let view = square_on();
        let region = seen(&piece(0.0, true, [0.0, 10.0], true), &view, 1.0);
        let lids: Vec<Seen> = lids.iter().map(|lid| seen(lid, &view, -1.0)).collect();
        let lids: Vec<&Seen> = lids.iter().collect();
        let running = || false;
        let mut poll = Poll::new(&running, None);
        let got = covered(&region, &lids, &view, &tolerances(), &mut poll).unwrap();
        near(got.blocked, 75.0, 1e-9);
        assert_eq!(got.by, (0..200).collect());
        // Their 600 sides, each with every other, would be 179,700.
        assert!(poll.used() < 10_000, "{}", poll.used());
    }

    #[test]
    fn a_narrow_piece_covered_from_side_to_side_is_covered() {
        let region = piece(0.0, false, [3.0, 3.001], true);
        let under = |from: f64, to: f64| {
            let lid = rect(5.0, 0.0, 10.0, from, to, false);
            under(&region, &[lid], &square_on(), 1.0).blocked
        };
        // 0.001 × 10, under a lid no wider than itself. One over half of it is a sliver.
        near(under(3.0, 3.001), 0.01, 1e-9);
        near(under(3.0, 3.0005), 0.0, 0.0);
    }

    #[test]
    fn narrow_pieces_a_hair_apart_cover_together() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let (wide, gap) = (0.0015, 1e-6);
        for along_x in [true, false] {
            let lids: Vec<Patch> = (0..1000)
                .map(|i| {
                    let from = f64::from(i) * wide;
                    piece(5.0, along_x, [from, from + wide - gap], false)
                })
                .collect();
            // 1,000 × (0.0015 - 0.000001) × 10: the gaps are not covered.
            near(
                under(&region, &lids, &square_on(), 1.0).blocked,
                14.99,
                1e-9,
            );
        }
        // One alone is as narrow as ever.
        let alone = piece(5.0, false, [3.0, 3.0 + wide], false);
        near(
            under(&region, &[alone], &square_on(), 1.0).blocked,
            0.0,
            0.0,
        );
    }

    /// A flat face among the pieces over a narrow region doesn't break them up: all of it is covered
    /// but for the gaps, as with a third piece there.
    #[test]
    fn a_flat_face_between_two_pieces_covers_with_them() {
        for along_x in [true, false] {
            let region = piece(0.0, along_x, [0.0, 0.003], true);
            for flat in [false, true] {
                let lids: Vec<Patch> = [[0.0, 0.0009], [0.001, 0.0019], [0.0021, 0.003]]
                    .into_iter()
                    .enumerate()
                    .map(|(i, [from, to])| {
                        if !flat || i != 1 {
                            piece(1.0, along_x, [from, to], false)
                        } else if along_x {
                            rect(1.0, from, to, 0.0, 10.0, false)
                        } else {
                            rect(1.0, 0.0, 10.0, from, to, false)
                        }
                    })
                    .collect();
                // 3 × 0.0009 × 10.
                let got = under(&region, &lids, &square_on(), 1.0).blocked;
                near(got, 0.027, 1e-9);
            }
        }
        // Over a whole flat face narrow flat ones stay slivers, however many lie side by side.
        let floor = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let flat = |from: f64| rect(1.0, 0.0, 10.0, from, from + 0.0015, false);
        let lids: Vec<Patch> = (0..5).map(|i| flat(f64::from(i) * 0.0016)).collect();
        near(under(&floor, &lids, &square_on(), 1.0).blocked, 0.0, 0.0);
        // Nor does one count because it lies beside pieces that do.
        let mut lids: Vec<Patch> = (0..2)
            .map(|i| f64::from(i) * 0.0016)
            .map(|from| piece(1.0, false, [from, from + 0.0015], false))
            .collect();
        lids.push(flat(0.0032));
        near(under(&floor, &lids, &square_on(), 1.0).blocked, 0.03, 1e-9);
    }

    /// The outline of a round face may reach over its neighbour by the line error.
    #[test]
    fn a_flat_face_beside_a_round_one_gains_no_slivers() {
        let round = [lower_half(0.0)];
        // Seen with x along the strips, the round face ends at x = 4.
        let view = turned(FRAC_PI_2);
        for to in [4.0, 10.0] {
            let floor = rect(-10.0, 4.0 - 0.0009, to, 0.0, 30.0, true);
            let got = under(&floor, &round, &view, 1.0);
            near(got.total, (to - 4.0 + 0.0009) * 30.0, 1e-9);
            near(got.blocked, 0.0, 0.0);
            near(got.unsure, 0.0, 0.0);
        }
    }

    #[test]
    fn a_sliver_across_the_turn_over_line_faces_both_ways() {
        // 1e-4 radians to each side of the line: half of it faces up and half down.
        let (x, y, z) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
        let low = arc(v(0.0, 0.0, 0.0), 4.0, x, z, -1e-4, 1e-4);
        let high = arc(y * 30.0, 4.0, x, z, 1e-4, -1e-4);
        let ring = [low, high].concat();
        let sliver = cylinder(v(0.0, 0.0, 0.0), y, 4.0, 1.0, vec![ring]);
        let view = View::across(z, y).unwrap();
        for side in [1.0, -1.0] {
            // 4 × 1e-4 × 30.
            near(under(&sliver, &[], &view, side).total, 0.012, 1e-9);
        }
    }

    #[test]
    fn the_halves_of_a_hole_cover_each_other_and_those_of_a_boss_do_not() {
        let axis = v(0.0, 1.0, 0.0);
        let view = View::across(v(0.0, 0.0, 1.0), axis).unwrap();
        let boss = whole_cylinder(axis, 4.0, 30.0, 0.0);
        let hole = Patch {
            shape: Shape::Cylinder {
                origin: v(0.0, 0.0, 0.0),
                axis,
                radius: 4.0,
                outward: -1.0,
            },
            ..boss.clone()
        };
        for side in [1.0, -1.0] {
            // Half of the wall: π × 4 × 30.
            let got = under(&hole, std::slice::from_ref(&hole), &view, side);
            near(got.total, 376.991, 0.01);
            near(got.blocked, 376.991, 0.01);
            let got = under(&boss, std::slice::from_ref(&boss), &view, side);
            near(got.blocked, 0.0, 0.0);
        }
    }

    #[test]
    fn a_region_that_does_not_close_is_told() {
        let view = square_on();
        let mut region = seen(&rect(0.0, 0.0, 10.0, 0.0, 10.0, true), &view, 1.0);
        assert!(!sum(&region, &[], &view).open);
        region.edges.remove(0);
        assert!(sum(&region, &[], &view).open);
    }

    #[test]
    fn a_turn_over_line_crossed_an_odd_number_of_times_is_unusable() {
        // A face with one end loop only: it goes once round the axis, and so crosses each
        // straight line of the turn-over an odd number of times.
        let (x, z) = (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let end = arc(v(0.0, 30.0, 0.0), 4.0, x, z, 0.0, TAU);
        let half = cylinder(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 4.0, 1.0, vec![end]);
        assert!(matches!(
            Seen::new(&half, &square_on(), -1.0),
            Err(Unusable)
        ));
    }

    #[test]
    fn a_number_that_cannot_be_used_is_never_passed_over() {
        let good = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let corner = |value: f64| {
            let mut patch = good.clone();
            patch.rings[0][1].z = value;
            patch
        };
        let shaped = |shape: Shape| Patch {
            shape,
            ..good.clone()
        };
        let round = |origin: f64, axis: f64, radius: f64, outward: f64| {
            shaped(Shape::Cylinder {
                origin: v(origin, 0.0, 0.0),
                axis: v(0.0, axis, 0.0),
                radius,
                outward,
            })
        };
        let mut endless_box = corner(f64::INFINITY);
        endless_box.shape = Shape::Box;
        let bad = [
            ("a corner", corner(f64::NAN)),
            ("a height", corner(f64::INFINITY)),
            ("a box's side", endless_box),
            (
                "a normal",
                shaped(Shape::Plane {
                    normal: v(0.0, 0.0, f64::NAN),
                    on: v(0.0, 0.0, 0.0),
                }),
            ),
            (
                "no normal",
                shaped(Shape::Plane {
                    normal: v(0.0, 0.0, 0.0),
                    on: v(0.0, 0.0, 0.0),
                }),
            ),
            (
                "an error",
                Patch {
                    error: f64::NAN,
                    ..good.clone()
                },
            ),
            ("an origin", round(f64::NAN, 1.0, 4.0, 1.0)),
            ("an axis", round(0.0, f64::INFINITY, 4.0, 1.0)),
            ("no axis", round(0.0, 0.0, 4.0, 1.0)),
            ("a radius", round(0.0, 1.0, f64::NAN, 1.0)),
            ("no radius", round(0.0, 1.0, 0.0, 1.0)),
            ("an outward side", round(0.0, 1.0, 4.0, f64::NAN)),
            ("no outward side", round(0.0, 1.0, 4.0, 0.0)),
        ];
        for (what, patch) in bad {
            let got = Seen::new(&patch, &square_on(), 1.0);
            assert!(matches!(got, Err(Unusable)), "{what}");
        }
        let blind = View {
            x: v(f64::NAN, 0.0, 0.0),
            ..square_on()
        };
        assert!(matches!(Seen::new(&good, &blind, 1.0), Err(Unusable)));

        // In the sum itself, a view or a tolerance that cannot be used spoils every number.
        let view = square_on();
        let region = Seen::new(&good, &view, 1.0).unwrap().unwrap();
        let stopped = || false;
        let open = |view: &View, tol: Tolerances| {
            let mut poll = Poll::new(&stopped, None);
            covered(&region, &[], view, &tol, &mut poll).unwrap().open
        };
        assert!(!open(&view, tolerances()));
        assert!(open(&blind, tolerances()));
        let tol = tolerances();
        assert!(open(
            &view,
            Tolerances {
                height: f64::NAN,
                ..tol
            }
        ));
        assert!(open(
            &view,
            Tolerances {
                overlap: f64::INFINITY,
                ..tol
            }
        ));
    }

    #[test]
    fn a_trim_at_any_distance_from_the_turn_over_line_keeps_its_whole_shadow() {
        let (x, z) = (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let axis = v(0.0, 1.0, 0.0);
        let across = View::across(z, axis).unwrap();
        // The straight edges `depth` under the plane of the axis: on the line, and at the
        // outline's error and a hair to each side of it.
        for depth in [0.0, 0.000_999_9, 0.001, 0.001_000_1] {
            let turn = det::asin(depth / 4.0);
            for noise in [1e-12, 1e-9, 1e-6] {
                for seed in 0..40u32 {
                    let mut state = seed.wrapping_mul(2_654_435_761);
                    let mut wobble = |p: Vec3| {
                        let mut next = || {
                            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                            (f64::from((state >> 16) % 5) - 2.0) / 2.0 * noise
                        };
                        p + v(next(), next(), next())
                    };
                    let low = arc(v(0.0, 0.0, 0.0), 4.0, x, z, PI + turn, TAU - turn);
                    let high = arc(axis * 30.0, 4.0, x, z, TAU - turn, PI + turn);
                    // The loop closes on its first corner again, a hair apart.
                    let again = low[0];
                    let ring: Vec<Vec3> = low
                        .into_iter()
                        .chain(high)
                        .chain([again])
                        .map(&mut wobble)
                        .collect();
                    let half = [cylinder(v(0.0, 0.0, 0.0), axis, 4.0, 1.0, vec![ring])];
                    // 2 × √(4² − depth²) wide and 30 long: 240 less 7.5 × depth², under
                    // 1e-5. Noise moves the loop's 76 mm by at most 1e-6.
                    let want = 60.0 * det::sqrt(16.0 - depth * depth);
                    for view in [square_on(), turned(FRAC_PI_2), turned(FRAC_PI_4)] {
                        let got = under(&floor_under_it(), &half, &view, 1.0);
                        near(got.blocked, want, TIPS + 80.0 * noise);
                        near(got.unsure, 0.0, 0.0);
                        assert!(!got.open);
                    }
                    // Its own area is 4 × (π − 2 asin(depth / 4)) × 30. So near the line, a
                    // corner `noise` to the side moves it √(noise / 2) radians round, along
                    // each of the two straight edges, 4 × 30 mm² to the radian.
                    let got = under(&half[0], &[], &across, -1.0);
                    let area = 120.0 * (PI - 2.0 * turn);
                    near(got.total, area, 1e-4 + 240.0 * det::sqrt(noise / 2.0));
                    assert!(!got.open);
                }
            }
        }
    }

    #[test]
    fn a_thin_band_beside_the_turn_over_line_is_measured() {
        // From the plane of the axis to 0.0005 above it.
        let (x, y, z) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
        let turn = det::asin(0.0005 / 4.0);
        let low = arc(v(0.0, 0.0, 0.0), 4.0, x, z, 0.0, turn);
        let high = arc(y * 30.0, 4.0, x, z, turn, 0.0);
        let band = cylinder(v(0.0, 0.0, 0.0), y, 4.0, 1.0, vec![[low, high].concat()]);
        let view = View::across(z, y).unwrap();
        // 4 × asin(0.0005 / 4) × 30.
        near(under(&band, &[], &view, 1.0).total, 0.015, 1e-9);
        assert!(matches!(Seen::new(&band, &view, -1.0), Ok(None)));
    }

    #[test]
    fn a_loop_of_two_corners_is_a_seam_and_of_one_is_unusable() {
        let mut region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        // Out and back, inside the face: it takes nothing away.
        region.rings.push(vec![v(2.0, 2.0, 0.0), v(8.0, 7.0, 0.0)]);
        near(under(&region, &[], &square_on(), 1.0).total, 100.0, 1e-9);
        region.rings.push(vec![v(5.0, 5.0, 0.0)]);
        assert!(matches!(
            Seen::new(&region, &square_on(), 1.0),
            Err(Unusable)
        ));
    }

    #[test]
    fn a_patch_with_no_loops_at_all_is_unusable() {
        let flat = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let round = whole_cylinder(v(0.0, 1.0, 0.0), 4.0, 30.0, 0.0);
        let boxed = Patch {
            shape: Shape::Box,
            ..flat.clone()
        };
        for mut patch in [flat, round, boxed] {
            patch.rings.clear();
            for side in [1.0, -1.0] {
                let got = Seen::new(&patch, &square_on(), side);
                assert!(matches!(got, Err(Unusable)), "{:?}", patch.shape);
            }
        }
    }

    #[test]
    fn a_strip_past_the_radius_is_measured_up_to_it() {
        // Radius 4, the axis along the strips at x = 0, and one strip from x = 3.99 to
        // 4.001, a corner 1e-3 outside. The height runs from 1 at 3.99 to 30 at 4.001:
        // h = k0 + k1 x with k1 = 29 / 0.011 and k0 = 1 - 3.99 k1. On the surface that is
        // 4 ∫ h / sqrt(16 - x²) dx from 3.99 to 4
        //   = 4 (k0 acos(3.99 / 4) + k1 sqrt(16 - 3.99²)) = 5.254698.
        let line = |left: f64, right: f64| Line {
            left,
            middle: 0.5 * (left + right),
            right,
            height: 0.0,
            ends: [0.0; 2],
        };
        let round = Measure::Round {
            axis_x: 0.0,
            radius: 4.0,
            stretch: 4.0,
            along: 1.0,
        };
        // And the same on the other side of the axis.
        for (left, right, at_left, at_right) in
            [(3.99, 4.001, 1.0, 30.0), (-4.001, -3.99, 30.0, 1.0)]
        {
            let piece = Piece {
                low: line(0.0, 0.0),
                high: line(at_left, at_right),
            };
            let strip = Strip {
                left,
                middle: 0.5 * (left + right),
                right,
            };
            near(round.area(piece, strip), 5.254698, 1e-5);
        }
    }
}
