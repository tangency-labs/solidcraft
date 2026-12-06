//! The closed loops of a sketch's drawn lines and arcs, whether a solve left one folded,
//! collapsed or turned over, and a solve that turns held geometry in steps so the geometry joined
//! to it keeps its shape.
//!
//! A solve that moves held geometry far in one jump can pull what is joined to it onto another
//! solution of the same relations: a regular polygon sharing a side with a turned one comes out
//! as a zig-zag with two pairs of corners on one point, which satisfies "equal sides, corners on
//! a circle" as well. No relation is broken, so the solve reports it solved. What is broken is
//! the loop: it no longer bounds the region it did. [`ClosedLoop`] keeps each loop's shape where
//! it was traced, and [`ClosedLoop::misshapen`] says how a later state of the same curves broke
//! it; [`solve_held_turn`] walks held points to their new places in steps, each solved from the
//! last, and gives up rather than end on a broken loop.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec2;

use crate::model::{CurveKind, Sketch};
use crate::solver::{Analysis, Hold, SolveReport, held_points, solve_with};
use crate::union_find::{find, union};

/// Most line and arc pieces [`Sketch::closed_loops`] traces: a larger drawing gives no loops
/// (and so no loop is checked).
const MAX_PIECES: usize = 20_000;
/// Most steps [`Sketch::closed_loops`] spends searching for loops (a shortest-way search from
/// every piece): a drawing that needs more gives no loops.
const MAX_LOOP_WORK: usize = 2_000_000;
/// A loop of more pieces is not searched for crossing sides or corners that fell together (the
/// search takes the square of the count); its area is still checked.
const MAX_PAIRWISE: usize = 1_000;
/// Two corners are on one point, or a loop is flat, within this fraction of the loop's size
/// where it was traced (the diagonal of its corners' box). Far below any drawn feature and far
/// above the solver's residual on a part a few metres across.
const SAME_POINT: f64 = 1e-7;

/// One closed loop of drawn lines and arcs: its curves in the order the loop runs through them,
/// each walked from its start to its end or the other way, and its shape where it was traced.
#[derive(Clone, Debug, PartialEq)]
pub struct ClosedLoop {
    /// The curves' ids, in the order the loop runs.
    pub curves: Vec<String>,
    /// Per curve: walked from its end to its start.
    reversed: Vec<bool>,
    shape: LoopShape,
}

/// Where a loop's corners are, the area it bounds (positive counter-clockwise) and whether no two
/// of its sides cross.
#[derive(Clone, Debug, PartialEq)]
struct LoopShape {
    corners: Vec<Vec2>,
    area: f64,
    size: f64,
    simple: bool,
}

/// How a state of a loop's curves breaks the loop it was traced as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misshapen {
    /// It bounds no area any more (its corners fell on one point or one line).
    Collapsed,
    /// It runs the other way round: it is its mirror image.
    TurnedOver,
    /// Two of its corners that were apart are on one point.
    CornersTogether,
    /// Two of its sides that did not cross cross.
    Crossed,
}

impl Misshapen {
    /// The break in words, for a message naming the loop.
    pub fn describe(self) -> &'static str {
        match self {
            Misshapen::Collapsed => "collapse to a point or a line",
            Misshapen::TurnedOver => "turn over",
            Misshapen::CornersTogether => "fold so that two of its corners meet",
            Misshapen::Crossed => "fold so that its sides cross",
        }
    }
}

/// A piece of a loop: curve index, start point, end point, and for an arc its centre point.
#[derive(Clone, Copy)]
struct Piece {
    curve: usize,
    from: usize,
    to: usize,
    centre: Option<usize>,
}

impl Piece {
    fn of(sk: &Sketch, curve: usize, reversed: bool) -> Option<Piece> {
        let c = sk.curves.get(curve)?;
        let (a, b, centre) = match c.kind {
            CurveKind::Line { a, b } => (a, b, None),
            CurveKind::Arc { c, a, b } => (a, b, Some(c)),
            _ => return None,
        };
        Some(if reversed { Piece { curve, from: b, to: a, centre } } else { Piece { curve, from: a, to: b, centre } })
    }

    /// Twice the piece's share of the signed area its loop bounds (Green's theorem, exact for a
    /// line and a circular arc). A stored arc runs counter-clockwise from its start to its end.
    fn twice_area(&self, sk: &Sketch) -> Option<f64> {
        let (p, q) = (sk.point(self.from)?, sk.point(self.to)?);
        let Some(c) = self.centre else { return Some(p.cross(q)) };
        let c = sk.point(c)?;
        let CurveKind::Arc { a, b, .. } = sk.curves.get(self.curve)?.kind else { return None };
        let (start, end) = (sk.point(a)?, sk.point(b)?);
        let sweep = ((end - c).angle() - (start - c).angle()).rem_euclid(TAU);
        let r2 = (start - c).len() * (end - c).len();
        let forward = c.cross(end - start) + r2 * sweep;
        Some(if self.from == a { forward } else { -forward })
    }

    /// The piece's length: a line's, or an arc's round its centre.
    fn length(&self, sk: &Sketch) -> Option<f64> {
        let (p, q) = (sk.point(self.from)?, sk.point(self.to)?);
        let Some(c) = self.centre else { return Some(p.dist(q)) };
        let c = sk.point(c)?;
        let CurveKind::Arc { a, b, .. } = sk.curves.get(self.curve)?.kind else { return None };
        let (start, end) = (sk.point(a)?, sk.point(b)?);
        let sweep = ((end - c).angle() - (start - c).angle()).rem_euclid(TAU);
        Some((start - c).len() * sweep)
    }
}

/// Whether segments `a`-`b` and `c`-`d` meet, within `tol`.
fn segments_meet(a: Vec2, b: Vec2, c: Vec2, d: Vec2, tol: f64) -> bool {
    let side = |p: Vec2, q: Vec2, r: Vec2| {
        let len = (q - p).len();
        if len <= tol { 0.0 } else { (q - p).cross(r - p) / len }
    };
    let sign = |x: f64| {
        if x > tol {
            1
        } else if x < -tol {
            -1
        } else {
            0
        }
    };
    let (d1, d2, d3, d4) = (sign(side(a, b, c)), sign(side(a, b, d)), sign(side(c, d, a)), sign(side(c, d, b)));
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    let within = |p: Vec2, q: Vec2, r: Vec2| {
        let t = (r - p).dot(q - p);
        t >= -tol * (q - p).len() && t <= (q - p).dot(q - p) + tol * (q - p).len()
    };
    (d1 == 0 && within(a, b, c)) || (d2 == 0 && within(a, b, d)) || (d3 == 0 && within(c, d, a)) || (d4 == 0 && within(c, d, b))
}

impl ClosedLoop {
    /// The loop's pieces in `sk`, by its curves' ids: `None` when one of them is gone, is no
    /// longer a line or an arc, or no longer meets the next.
    fn pieces(&self, sk: &Sketch, joined: &dyn Fn(usize, usize) -> bool) -> Option<Vec<Piece>> {
        let pieces: Vec<Piece> =
            self.curves.iter().zip(&self.reversed).map(|(id, &reversed)| Piece::of(sk, sk.curve_index(id)?, reversed)).collect::<Option<_>>()?;
        let closed = pieces.iter().zip(pieces.iter().cycle().skip(1)).all(|(p, q)| joined(p.to, q.from));
        closed.then_some(pieces)
    }

    fn shape(sk: &Sketch, pieces: &[Piece]) -> Option<LoopShape> {
        let corners: Vec<Vec2> = pieces.iter().map(|p| sk.point(p.from)).collect::<Option<_>>()?;
        let area = pieces.iter().map(|p| p.twice_area(sk)).sum::<Option<f64>>()? / 2.0;
        let (lo, hi) = corners.iter().fold((Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN)), |(lo, hi), p| {
            (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
        });
        let size = if corners.is_empty() { 0.0 } else { lo.dist(hi) };
        let simple = pieces.len() > MAX_PAIRWISE || Self::sides_apart(sk, pieces, SAME_POINT * size);
        Some(LoopShape { corners, area, size, simple })
    }

    /// No two lines of the loop that are not neighbours in it meet (an arc's crossings are not
    /// searched).
    fn sides_apart(sk: &Sketch, pieces: &[Piece], tol: f64) -> bool {
        let n = pieces.len();
        let line = |i: usize| -> Option<(Vec2, Vec2)> {
            let p = pieces.get(i)?;
            if p.centre.is_some() {
                return None;
            }
            Some((sk.point(p.from)?, sk.point(p.to)?))
        };
        for i in 0..n {
            let Some((a, b)) = line(i) else { continue };
            for j in i + 2..n {
                if i == 0 && j == n - 1 {
                    continue;
                }
                if let Some((c, d)) = line(j)
                    && segments_meet(a, b, c, d, tol)
                {
                    return false;
                }
            }
        }
        true
    }

    /// How `sk` (the sketch the loop was traced in, after a solve; the same point and curve ids)
    /// breaks the loop, if it does: it bounds no area, has two corners on one point that were
    /// apart, runs the other way round, or has two sides that cross that did not. `None` also
    /// when the loop's curves are no longer all there. A turn-over or a crossing can be what the
    /// drawing says (lines from a turned polygon's corners to a fixed point): a solve that leaves
    /// one is worth solving again in steps, not refusing; see [`ClosedLoop::degenerate`].
    pub fn misshapen(&self, sk: &Sketch) -> Option<Misshapen> {
        self.breaks(sk, true)
    }

    /// Whether `sk` leaves the loop degenerate: bounding no area, or with two corners that were
    /// apart on one point. No continuous change of a drawing does that unless the drawing itself
    /// says so (a polygon whose centre is fixed where its corner is pulled).
    pub fn degenerate(&self, sk: &Sketch) -> Option<Misshapen> {
        self.breaks(sk, false)
    }

    fn breaks(&self, sk: &Sketch, reshaped: bool) -> Option<Misshapen> {
        let (pieces, now) = self.now(sk)?;
        let was = &self.shape;
        let tol = SAME_POINT * was.size;
        if now.area.abs() <= tol * was.size {
            return Some(Misshapen::Collapsed);
        }
        if now.corners.len() <= MAX_PAIRWISE && pieces.len() == was.corners.len() {
            for (i, (a, p)) in was.corners.iter().zip(&now.corners).enumerate() {
                for (b, q) in was.corners.iter().zip(&now.corners).skip(i + 1) {
                    if a.dist(*b) > tol && p.dist(*q) <= tol {
                        return Some(Misshapen::CornersTogether);
                    }
                }
            }
        }
        if !reshaped {
            return None;
        }
        if now.area.signum() != was.area.signum() {
            return Some(Misshapen::TurnedOver);
        }
        (was.simple && !now.simple).then_some(Misshapen::Crossed)
    }

    /// The loop's pieces and shape in `sk`.
    fn now(&self, sk: &Sketch) -> Option<(Vec<Piece>, LoopShape)> {
        let joined = |p: usize, q: usize| p == q || sk.point(p).zip(sk.point(q)).is_some_and(|(a, b)| a.dist(b) <= SAME_POINT * self.shape.size);
        let pieces = self.pieces(sk, &joined)?;
        let now = Self::shape(sk, &pieces)?;
        Some((pieces, now))
    }

    /// The loop with its shape as `sk` has it (`None` when its curves are no longer a loop).
    pub fn retraced(&self, sk: &Sketch) -> Option<ClosedLoop> {
        let (_, shape) = self.now(sk)?;
        Some(ClosedLoop { shape, ..self.clone() })
    }

    /// Whether the loop runs round the corners of the outline `curves` (ids in `sk`): its
    /// curves and `curves` join the same corners, one for one, by shared points or coincident
    /// relations (an arc the same centre too). Where two outlines share a side drawn twice (a
    /// polygon on another's side, its own side on the other's), the loop through either copy is
    /// the outline of the polygon whose corners it runs round.
    pub fn runs_round(&self, sk: &Sketch, curves: &[String]) -> bool {
        let roots = sk.joined_points();
        let root = |p: usize| roots.get(p).copied().unwrap_or(p);
        let ends = |ids: &[String]| -> Option<Vec<(usize, usize, Option<usize>)>> {
            let mut ends: Vec<_> = ids
                .iter()
                .map(|id| {
                    let p = Piece::of(sk, sk.curve_index(id)?, false)?;
                    let (a, b) = (root(p.from), root(p.to));
                    Some((a.min(b), a.max(b), p.centre.map(root)))
                })
                .collect::<Option<_>>()?;
            ends.sort_unstable();
            Some(ends)
        };
        curves.len() == self.curves.len() && ends(&self.curves).is_some_and(|mine| ends(curves) == Some(mine))
    }

    /// Whether a point of one of the loop's curves in `sk` is one `moves` says moves.
    fn moves(&self, sk: &Sketch, moves: &dyn Fn(usize) -> bool) -> bool {
        self.curves.iter().filter_map(|id| sk.curves.get(sk.curve_index(id)?)).any(|c| c.kind.point_ids().into_iter().any(moves))
    }
}

impl Sketch {
    /// Per point, one point of the group it is joined to by coincident relations (the same for
    /// every point of the group).
    fn joined_points(&self) -> Vec<usize> {
        let mut parent: Vec<usize> = (0..self.points.len()).collect();
        for c in &self.constraints {
            if let crate::ConstraintKind::Coincident { p, q } = c.kind
                && !c.driven
                && p < parent.len()
                && q < parent.len()
            {
                union(&mut parent, p, q);
            }
        }
        let mut roots = parent.clone();
        for (i, r) in roots.iter_mut().enumerate() {
            *r = find(&mut parent, i);
        }
        roots
    }

    /// The closed loops of the drawn (not construction) lines and arcs joined to any of
    /// `through` (point indices): the curves joined at shared points or by coincident relations,
    /// ends that lead nowhere left out. Each piece's loop is the shortest way (by length) round
    /// from its end back to its start not along itself, so a polygon sharing a side or a corner
    /// with another, or crossing it, is a loop of its own sides whatever the other is; loops
    /// found from several pieces are kept once, and loops that bound no area are left out.
    /// Empty when the curves joined to `through` are more than [`MAX_PIECES`], or the search
    /// would take more than [`MAX_LOOP_WORK`] steps.
    pub fn closed_loops(&self, through: &[usize]) -> Vec<ClosedLoop> {
        let roots = self.joined_points();
        let root = |p: usize| roots.get(p).copied().unwrap_or(p);
        // Each piece once forward; its half-edges are 2k (forward) and 2k + 1 (backward).
        let mut pieces: Vec<(Piece, f64)> = Vec::new();
        for (i, c) in self.curves.iter().enumerate() {
            if c.construction {
                continue;
            }
            if let Some(p) = Piece::of(self, i, false)
                && root(p.from) != root(p.to)
                && let Some(length) = p.length(self)
            {
                pieces.push((p, length));
            }
        }
        // Only what is joined to `through`.
        let mut joined: HashSet<usize> = through.iter().map(|&p| root(p)).collect();
        loop {
            let before = joined.len();
            for (p, _) in &pieces {
                if joined.contains(&root(p.from)) || joined.contains(&root(p.to)) {
                    joined.insert(root(p.from));
                    joined.insert(root(p.to));
                }
            }
            if joined.len() == before {
                break;
            }
        }
        pieces.retain(|(p, _)| joined.contains(&root(p.from)));
        if pieces.len() > MAX_PIECES {
            return Vec::new();
        }
        // Prune what leads nowhere: a corner of one piece only.
        let mut alive = vec![true; pieces.len()];
        loop {
            let mut degree: HashMap<usize, usize> = HashMap::new();
            for ((p, _), _) in pieces.iter().zip(&alive).filter(|(_, a)| **a) {
                *degree.entry(root(p.from)).or_default() += 1;
                *degree.entry(root(p.to)).or_default() += 1;
            }
            let mut changed = false;
            for ((p, _), a) in pieces.iter().zip(alive.iter_mut()) {
                if *a && (degree.get(&root(p.from)) == Some(&1) || degree.get(&root(p.to)) == Some(&1)) {
                    *a = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let half = |h: usize| -> Option<Piece> {
            let (p, _) = *pieces.get(h / 2)?;
            Some(if h.is_multiple_of(2) { p } else { Piece { from: p.to, to: p.from, ..p } })
        };
        // Per corner, the half-edges leaving it.
        let mut leaving: HashMap<usize, Vec<usize>> = HashMap::new();
        for h in 0..2 * pieces.len() {
            if alive.get(h / 2).copied().unwrap_or(false)
                && let Some(p) = half(h)
            {
                leaving.entry(root(p.from)).or_default().push(h);
            }
        }
        let mut work = 0usize;
        let mut found: HashSet<Vec<usize>> = HashSet::new();
        let mut loops = Vec::new();
        for (k, (first, _)) in pieces.iter().enumerate() {
            if !alive.get(k).copied().unwrap_or(false) {
                continue;
            }
            // Dijkstra from the piece's end back to its start, not along the piece.
            let (source, target) = (root(first.to), root(first.from));
            let mut best: HashMap<usize, (f64, Option<usize>)> = HashMap::from([(source, (0.0, None))]);
            let mut queue = BinaryHeap::from([Reverse(Near(0.0, source))]);
            let mut reached = false;
            while let Some(Reverse(Near(d, v))) = queue.pop() {
                work += 1;
                if work > MAX_LOOP_WORK {
                    return Vec::new();
                }
                if best.get(&v).is_some_and(|&(b, _)| d > b) {
                    continue;
                }
                if v == target {
                    reached = true;
                    break;
                }
                for &h in leaving.get(&v).map(Vec::as_slice).unwrap_or(&[]) {
                    let (Some(p), Some(&(_, length))) = (half(h), pieces.get(h / 2)) else { continue };
                    if h / 2 == k {
                        continue;
                    }
                    let (w, nd) = (root(p.to), d + length);
                    if best.get(&w).is_none_or(|&(b, _)| nd < b) {
                        best.insert(w, (nd, Some(h)));
                        queue.push(Reverse(Near(nd, w)));
                    }
                }
            }
            if !reached {
                continue;
            }
            let mut walk = Vec::new();
            let mut at = target;
            while let Some(&(_, Some(h))) = best.get(&at) {
                walk.push(h);
                let Some(p) = half(h) else { break };
                at = root(p.from);
                if walk.len() > pieces.len() {
                    break;
                }
            }
            walk.push(2 * k);
            walk.reverse();
            let mut key: Vec<usize> = walk.iter().map(|h| h / 2).collect();
            key.sort_unstable();
            if !found.insert(key) {
                continue;
            }
            let Some(mut walked) = walk.iter().map(|&h| half(h)).collect::<Option<Vec<Piece>>>() else { continue };
            let Some(mut shape) = ClosedLoop::shape(self, &walked) else { continue };
            if shape.area.abs() <= SAME_POINT * shape.size * shape.size {
                continue;
            }
            // Kept counter-clockwise.
            if shape.area < 0.0 {
                walk.reverse();
                for h in &mut walk {
                    *h ^= 1;
                }
                let Some(again) = walk.iter().map(|&h| half(h)).collect::<Option<Vec<Piece>>>() else { continue };
                walked = again;
                let Some(again) = ClosedLoop::shape(self, &walked) else { continue };
                shape = again;
            }
            let Some(curves) = walked.iter().map(|p| self.curves.get(p.curve).map(|c| c.id.clone())).collect::<Option<Vec<_>>>() else { continue };
            loops.push(ClosedLoop { curves, reversed: walk.iter().map(|h| h % 2 == 1).collect(), shape });
        }
        loops
    }
}

/// A distance and a corner, ordered by distance for the shortest-way search.
#[derive(Clone, Copy, PartialEq)]
struct Near(f64, usize);

impl Eq for Near {}

impl PartialOrd for Near {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Near {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

/// The held points a [`solve_held_turn`] moves, each from where it is drawn to where it goes, on
/// a path round `centre`: its turn about the centre and its distance from it change in equal
/// parts along the way, so a polygon's corners stay a polygon of the same turn at every step.
#[derive(Clone, Debug)]
pub struct HeldTurn {
    pub centre: Vec2,
    /// Point index, from, to.
    pub moves: Vec<(usize, Vec2, Vec2)>,
}

impl HeldTurn {
    /// Where each moved point is at `t` (0 to 1) of the way. The points turn the same way and,
    /// where they turn by the same angle, by exactly that angle: each turns by the first point's
    /// turn (the shorter way round, at most half a turn) plus the shorter way from that to its
    /// own, so two corners half a turn round do not set off opposite ways.
    fn at(&self, t: f64) -> Vec<(usize, Vec2)> {
        let wrap = |a: f64| {
            let a = a.rem_euclid(TAU);
            if a > PI { a - TAU } else { a }
        };
        let raw = |from: Vec2, to: Vec2| (to - self.centre).angle() - (from - self.centre).angle();
        let common = self.moves.first().map_or(0.0, |&(_, from, to)| wrap(raw(from, to)));
        self.moves
            .iter()
            .map(|&(p, from, to)| {
                if t >= 1.0 {
                    return (p, to);
                }
                let turn = common + wrap(raw(from, to) - common);
                let (r0, r1) = ((from - self.centre).len(), (to - self.centre).len());
                let angle = (from - self.centre).angle() + turn * t;
                (p, self.centre + Vec2::from_angle(angle) * (r0 + (r1 - r0) * t))
            })
            .collect()
    }
}

/// Why a [`solve_held_turn`] stopped short of the end.
#[derive(Clone, Debug)]
pub enum TurnRefused {
    /// The walk could not go on keeping these loops (by index) their shape; empty when it ran
    /// out of solves without naming one.
    Misshapen(Vec<(usize, Misshapen)>),
    /// The walk came to the finest step before the end, but the end does not solve: its
    /// relations do not hold with the held geometry where the turn puts it. The relations the
    /// end's solve left broken (its report's `failing`).
    Unsolved(Vec<String>),
}

/// The finest step of a [`solve_held_turn`], in parts of the whole turn.
const TURN_STEPS: usize = 1024;
/// The walk's first step and the largest it grows to (32 and 128 parts of 1024 of a turn of at
/// most half a revolution: about 0.1 and 0.4 radians).
const TURN_FIRST_STEP: usize = 32;
const TURN_MAX_STEP: usize = 128;
/// Most solves one walk may spend.
const TURN_SOLVES: usize = 200;

/// Solve `sk` with `hold` held, moving the held points of `turn` from where `turn` has them
/// drawn to where it puts them in steps, each solved from the last, so the geometry joined to
/// them follows them instead of being pulled across to another solution. `sk` has the moved
/// points at their ends and everything else where it is solved; `loops` are its closed loops
/// where it is solved ([`Sketch::closed_loops`]). A step that fails, or that leaves one of
/// `loops` through a point it moves misshapen from the last step ([`ClosedLoop::misshapen`]), is
/// halved; at the finest step only a degenerate loop ([`ClosedLoop::degenerate`]) fails it. Before the
/// last step, relations among held and fixed geometry alone are not solved: they move nothing
/// else, and partway along a turn one that holds where the turn starts and ends need not hold (a
/// side kept horizontal, a count of sides changing, a distance from a side to a fixed point). The
/// last step solves them all.
///
/// `Ok` with the last step's report and `sk` solved; `Err` (`sk` unchanged) with the loops left
/// misshapen when the walk cannot reach the end keeping every loop's shape, or with the end's
/// broken relations when a step of the finest size to the end does not solve: a one-jump solve to the end
/// failing says no more than that, as the jump can start what is joined to the held geometry on
/// the line between two solutions (a triangle's far corner in line with the side it is moved
/// to), where the solve has no way to either.
pub fn solve_held_turn(sk: &mut Sketch, hold: &Hold, turn: &HeldTurn, loops: &[ClosedLoop]) -> Result<SolveReport, TurnRefused> {
    // Held for the walk: what `hold` holds and what is fixed (a lock, a Fix relation, a link),
    // the constants of each step's solve.
    let held = held_points(sk, hold);
    let is_held = |p: usize| held.get(p).copied().unwrap_or(false);
    let curve_held = |sk: &Sketch, c: usize| {
        sk.curves.get(c).is_some_and(|curve| {
            let radius_free = matches!(curve.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. } | CurveKind::Ellipse { .. })
                && !hold.radii.contains(&c)
                && !curve.fixed
                && curve.link.is_none();
            !radius_free && curve.kind.point_ids().into_iter().all(is_held)
        })
    };
    // The loops a walk can break: those through a point that moves.
    let free = |p: usize| !is_held(p);
    let watched: Vec<usize> = (0..loops.len()).filter(|&i| loops.get(i).is_some_and(|l| l.moves(sk, &free))).collect();
    // Each step is judged against the last one's shapes. A step may not leave a loop degenerate;
    // one that turns a loop over or crosses its sides is halved, and accepted at the finest step:
    // solved from a solution that close, it is the drawing following the turn (lines from the
    // polygon's corners to a fixed point swinging across it), not a jump to another solution.
    let mut was: Vec<ClosedLoop> = loops.to_vec();
    let broken = |was: &[ClosedLoop], at: &Sketch, finest: bool| -> Vec<(usize, Misshapen)> {
        watched
            .iter()
            .filter_map(|&i| {
                let l = was.get(i)?;
                Some((i, if finest { l.degenerate(at)? } else { l.misshapen(at)? }))
            })
            .collect()
    };
    let mut partway = sk.clone();
    for c in &mut partway.constraints {
        let (points, curves) = c.kind.indices();
        if !c.driven && points.iter().all(|&p| is_held(p)) && curves.iter().all(|&k| curve_held(sk, k)) {
            c.driven = true;
        }
    }
    let mut solved: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    for &(p, from, _) in &turn.moves {
        if let Some(s) = solved.get_mut(p) {
            *s = from;
        }
    }
    let place = |base: &Sketch, t: f64, from: &[Vec2]| -> Sketch {
        let mut step = base.clone();
        for (p, s) in step.points.iter_mut().zip(from) {
            p.pos = *s;
        }
        for (i, at) in turn.at(t) {
            if let Some(p) = step.points.get_mut(i) {
                p.pos = at;
            }
        }
        step
    };
    let (mut t, mut h, mut spent) = (0usize, TURN_FIRST_STEP, 0usize);
    let mut last_broken = Vec::new();
    while t < TURN_STEPS {
        if spent >= TURN_SOLVES {
            return Err(TurnRefused::Misshapen(last_broken));
        }
        spent += 1;
        let next = (t + h).min(TURN_STEPS);
        let end = next == TURN_STEPS;
        let mut step = place(if end { sk } else { &partway }, next as f64 / TURN_STEPS as f64, &solved);
        let report = solve_with(&mut step, hold, Some(&solved), Analysis::StatusOnly, None);
        let bad = broken(&was, &step, h == 1);
        if report.keeps_orientation() && bad.is_empty() {
            solved = step.points.iter().map(|p| p.pos).collect();
            for &i in &watched {
                if let (Some(l), Some(now)) = (was.get_mut(i), loops.get(i).and_then(|l| l.retraced(&step))) {
                    *l = now;
                }
            }
            t = next;
            h = (2 * h).min(TURN_MAX_STEP);
            if end {
                for (p, s) in sk.points.iter_mut().zip(&solved) {
                    p.pos = s.to_owned();
                }
                // The end state's own curves (radii of circles) as the last step solved them.
                sk.curves = step.curves;
                return Ok(report);
            }
        } else if h > 1 {
            h /= 2;
            if !bad.is_empty() {
                last_broken = bad;
            }
        } else if end && !report.ok() {
            return Err(TurnRefused::Unsolved(report.failing));
        } else {
            return Err(TurnRefused::Misshapen(if bad.is_empty() { last_broken } else { bad }));
        }
    }
    Err(TurnRefused::Misshapen(last_broken))
}
