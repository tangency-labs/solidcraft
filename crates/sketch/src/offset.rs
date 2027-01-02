//! Associative offsets keep their output entity ids while their source curves move.
use crate::{ConstraintKind, CurveKind, Shape, Sketch, SketchError, intersections, touches_by_corner};
use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OffsetChain {
    pub sources: Vec<(String, bool)>,
    pub outputs: Vec<String>,
    pub distance: f64,
    pub closed: bool,
    /// The two ends of an open offset may slide along their line or arc.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free_ends: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology: Option<crate::offset_topology::OffsetTopology>,
    /// The outline's arcs that had no room for a copy when the offset was made. An arc drawn
    /// between two sources later, such as a fillet of the corner they made, isn't one of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

/// Rounds of placing the offsets and solving that [`Sketch::free_restless_offset_ends`] watches.
const RESTLESS_ROUNDS: usize = 6;
/// Offset ends that move no further than this, in mm, are at rest.
const AT_REST: f64 = 1e-6;

impl OffsetChain {
    fn has_free_ends(&self) -> bool {
        self.free_ends && !self.closed && self.topology.is_none()
    }

    /// This offset as an ordinary one of the curves it draws now: a convex offset whose outline
    /// is no longer rounded all the way round is worked out as that, the arcs with no copy left
    /// out. Its record keeps the convex one's identities, for the features that use them and for
    /// an outline that is rounded again.
    fn of_its_curves(mut self) -> Self {
        let Some(topology) = self.topology.take() else { return self };
        let (left_out, followed): (Vec<_>, Vec<_>) = self.sources.into_iter().zip(topology.roles).partition(|(_, role)| role.retired);
        self.left_out = left_out.into_iter().map(|((id, _), _)| id).collect();
        self.sources = followed.into_iter().map(|(source, _)| source).collect();
        self
    }

    /// Includes reserved corner roles that may temporarily disappear from the boundary.
    pub fn owns_output(&self, output: &str) -> bool {
        self.outputs.iter().any(|id| id == output) || self.topology.as_ref().is_some_and(|t| t.roles.iter().any(|r| r.output == output))
    }
}

/// The points and curves of one offset, by index: what it draws, and what it follows.
struct OwnGeometry {
    outputs: Owned,
    sources: Owned,
}

#[derive(Default)]
struct Owned {
    points: std::collections::BTreeSet<usize>,
    curves: std::collections::BTreeSet<usize>,
}

impl OwnGeometry {
    fn of(sk: &Sketch, offset: &OffsetChain) -> Self {
        let outputs: std::collections::HashSet<&str> = offset.outputs.iter().map(String::as_str).collect();
        let sources: std::collections::HashSet<&str> = offset.sources.iter().map(|(id, _)| id.as_str()).collect();
        let mut own = Self { outputs: Owned::default(), sources: Owned::default() };
        for (i, curve) in sk.curves.iter().enumerate() {
            for (ids, owned) in [(&outputs, &mut own.outputs), (&sources, &mut own.sources)] {
                if ids.contains(curve.id.as_str()) {
                    owned.curves.insert(i);
                    if let CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } = curve.kind {
                        owned.points.extend([a, b]);
                    }
                }
            }
        }
        own
    }

    /// Whether the constraint is a dimension of the offset's own curves alone (a diameter). A circle
    /// has its centre from its source, so nothing else needs the offset freed.
    fn sizes_itself(&self, kind: &ConstraintKind) -> bool {
        let (points, curves) = kind.indices();
        kind.is_dimension() && points.is_empty() && curves.iter().all(|c| self.outputs.curves.contains(c) || self.sources.curves.contains(c))
    }

    /// Whether the constraint reads what the offset draws, and nothing else that can move to meet
    /// it: the rest is the offset's too, or fixed. One that reads other free geometry (a point
    /// dimensioned to an offset side) moves that against the outputs held in place, and leaves
    /// the sources as drawn. A constraint between a source and its own offset, other than a
    /// dimension, says how the two lie to each other, which the offset decides.
    fn alone_meets(&self, sk: &Sketch, kind: &ConstraintKind) -> bool {
        // Holding a corner where the offset puts it asks nothing of the outline.
        if matches!(kind, ConstraintKind::Fix { .. } | ConstraintKind::Pierce { .. }) {
            return false;
        }
        let (points, curves) = kind.indices();
        if !(points.iter().any(|p| self.outputs.points.contains(p)) || curves.iter().any(|c| self.outputs.curves.contains(c))) {
            return false;
        }
        let from_sources = kind.is_dimension();
        points.iter().all(|p| self.outputs.points.contains(p) || (from_sources && self.sources.points.contains(p)) || point_is_fixed(sk, *p))
            && curves.iter().all(|c| self.outputs.curves.contains(c) || (from_sources && self.sources.curves.contains(c)) || curve_is_fixed(sk, *c))
    }
}

/// Whether point `p` is fixed or projected, not only held where an offset puts it.
fn point_is_fixed(sk: &Sketch, p: usize) -> bool {
    sk.point_locked(p) && !sk.curves.iter().any(|c| c.kind.uses(p) && sk.is_any_offset_output(&c.id))
}

/// Whether curve `c` is fixed or projected as a whole, not only held where an offset puts it.
fn curve_is_fixed(sk: &Sketch, c: usize) -> bool {
    let Some(curve) = sk.curves.get(c) else { return false };
    if sk.is_any_offset_output(&curve.id) {
        return false;
    }
    let line = matches!(curve.kind, CurveKind::Line { .. });
    sk.curve_locked(c) || (line && curve.kind.point_ids().iter().all(|p| point_is_fixed(sk, *p)))
}

/// An end of an offset's line or arc that nothing but the offset keeps from sliding along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffsetEnd {
    /// The source curve.
    pub source: usize,
    /// The source's end that the offset's end is straight across from.
    pub from: usize,
    /// The offset's end.
    pub end: usize,
}

/// How a piece of a driven offset meets the piece before it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Join {
    /// Its start is its own: an open chain's start, or an end of a round.
    Open,
    /// It starts where the piece before ends, and their sources meet at a corner.
    Corner,
    /// It starts where the piece before ends, and their sources meet tangent.
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Along {
    Line,
    Arc,
    Circle,
}

/// One piece of a driven offset, by point and curve index.
#[derive(Clone, Copy, Debug)]
struct DrivenPiece {
    along: Along,
    source: usize,
    output: usize,
    forward: bool,
    /// The source's ends, the way the chain runs.
    from: usize,
    to: usize,
    /// The output's ends, the way the chain runs.
    start: usize,
    end: usize,
    join: Join,
    /// Its end is its own, not the next piece's start.
    open_end: bool,
    /// One of several joined infinite lines ([`Sketch::joined_infinite`]): an open end the corner at
    /// its other end has reached moves on past it ([`hold_open_ends`]).
    infinite: bool,
}

/// The solver measures the signed distance at the first start and holds all other ends
/// at that distance. Unshared ends lie on the source normals unless the two outer ends
/// are free. At a tangent join the common normal replaces one distance equation because
/// the crossing there is a double root.
#[derive(Clone, Debug)]
pub(crate) struct DrivenOffset {
    pieces: std::rc::Rc<Vec<DrivenPiece>>,
    free_ends: bool,
    /// The signed distance to hold, or None for a driven (measured) distance.
    held: Option<f64>,
    /// The one piece whose rows these are ([`Self::per_piece`]), or None for all of them.
    only: Option<usize>,
}

type At<'a> = &'a dyn Fn(usize) -> Vec2;
type Round<'a> = &'a dyn Fn(usize) -> (Vec2, f64);

impl DrivenOffset {
    /// With the distance held, a piece's rows read only itself and the piece before, so each
    /// piece gets rows of its own: one block for all of them reads every point of the offset,
    /// and the solver's matrix is then full (#43036). A measured distance is read by every row,
    /// so it stays whole.
    pub(crate) fn per_piece(self) -> Vec<Self> {
        if self.held.is_none() || self.pieces.iter().any(|p| p.along == Along::Circle) {
            return vec![self];
        }
        (0..self.pieces.len()).map(|i| Self { only: Some(i), ..self.clone() }).collect()
    }

    /// The points and the curves the rows read.
    pub(crate) fn reads(&self) -> (Vec<usize>, Vec<usize>) {
        if let Some(i) = self.only {
            let Some(piece) = self.pieces.get(i) else { return Default::default() };
            let points = std::iter::once(piece.start).chain(piece.open_end.then_some(piece.end)).collect();
            let mut curves = vec![piece.source];
            if piece.join != Join::Open && (i != 0 || !self.free_ends) {
                curves.extend(self.pieces.get((i + self.pieces.len() - 1) % self.pieces.len()).map(|before| before.source));
            }
            return (points, curves);
        }
        let points = self.pieces.iter().filter(|p| p.along != Along::Circle).flat_map(|p| [p.start, p.end]).collect();
        let curves = self.pieces.iter().flat_map(|p| [Some(p.source), (p.along == Along::Circle).then_some(p.output)]).flatten().collect();
        (points, curves)
    }

    /// The signed distance, as [`OffsetChain::distance`] holds it.
    pub(crate) fn distance(&self, p: At, round: Round) -> Option<f64> {
        let first = self.pieces.first()?;
        Some(first.signed(p(first.start), p, round))
    }

    pub(crate) fn rows(&self, p: At, round: Round, out: &mut Vec<f64>) {
        let (Some(first), n) = (self.pieces.first(), self.pieces.len()) else { return };
        let measured = || first.signed(p(first.start), p, round);
        // A lone circle has no ends to place: the distance is all there is to hold.
        if first.along == Along::Circle {
            if let Some(held) = self.held {
                out.push(measured() - held);
            }
            return;
        }
        // One piece's rows compare with the held distance itself, not with the first piece's
        // reading of it, which the first piece's own row holds to it.
        let (d, mine) = match (self.only, self.held) {
            (Some(i), Some(held)) => {
                if i == 0 {
                    out.push(measured() - held);
                }
                (held, i..i + 1)
            }
            _ => {
                let d = measured();
                if let Some(held) = self.held {
                    out.push(d - held);
                }
                (d, 0..n)
            }
        };
        for (i, piece) in self.pieces.iter().enumerate().skip(mine.start).take(mine.len()) {
            let before = self.pieces.get((i + n - 1) % n).unwrap_or(piece);
            let start = p(piece.start);
            // Only the two outer ends slide. A round inside the chain also has
            // unshared ends, which must stay on the source normals.
            if i != 0 || !self.free_ends {
                out.push(match piece.join {
                    Join::Open if piece.infinite && !piece.open_end && piece.normal(p(piece.end), false, p, round) <= END_ROOM => {
                        piece.run(start, p(piece.end), p, round)
                    }
                    Join::Open => piece.normal(start, false, p, round),
                    Join::Corner => before.signed(start, p, round) - d,
                    Join::Smooth => before.normal(start, true, p, round),
                });
            }
            if i != 0 {
                out.push(piece.signed(start, p, round) - d);
            }
            if piece.open_end {
                let end = p(piece.end);
                if i + 1 != n || !self.free_ends {
                    let reached = piece.infinite && piece.join != Join::Open && -piece.normal(start, true, p, round) <= END_ROOM;
                    out.push(if reached { piece.run(start, end, p, round) } else { piece.normal(end, true, p, round) });
                }
                out.push(piece.signed(end, p, round) - d);
            }
        }
    }
}

impl DrivenPiece {
    /// How far `q` lies from the source, the way the offset's distance counts.
    fn signed(&self, q: Vec2, p: At, round: Round) -> f64 {
        match self.along {
            Along::Line => {
                let a = p(self.from);
                (q - a).dot((p(self.to) - a).normalized().unwrap_or(Vec2::X).perp())
            }
            Along::Arc => {
                let (c, r) = round(self.source);
                if self.forward { r - q.dist(c) } else { q.dist(c) - r }
            }
            // The solver keeps the size of a radius it takes below zero (`write_back`), so that is
            // the radius to measure: a ring of 4 can't lie 5 outside a circle of -1 (#6335).
            Along::Circle => round(self.source).1.abs() - round(self.output).1.abs(),
        }
    }

    /// How far `q` lies off the source's normal at its start, or at its end.
    fn normal(&self, q: Vec2, end: bool, p: At, round: Round) -> f64 {
        let at = p(if end { self.to } else { self.from });
        match self.along {
            Along::Line => (q - at).dot((p(self.to) - p(self.from)).normalized().unwrap_or(Vec2::X)),
            Along::Arc => {
                let c = round(self.source).0;
                (at - c).normalized().unwrap_or(Vec2::X).cross(q - c)
            }
            Along::Circle => 0.0,
        }
    }

    /// How much longer than its source the piece from `start` to `end` runs, along the source.
    fn run(&self, start: Vec2, end: Vec2, p: At, round: Round) -> f64 {
        self.normal(end, true, p, round) - self.normal(start, false, p, round)
    }

    /// The source's direction at its start or at its end, the way the chain runs.
    fn tangent(&self, end: bool, sk: &Sketch) -> Option<Vec2> {
        let (from, to) = (sk.point(self.from)?, sk.point(self.to)?);
        match self.along {
            Along::Line => (to - from).normalized(),
            Along::Arc => {
                let CurveKind::Arc { c, .. } = sk.curves.get(self.source)?.kind else { return None };
                let c = sk.point(c)?;
                let t = ((if end { to } else { from }) - c).normalized()?.perp();
                Some(if self.forward { t } else { -t })
            }
            Along::Circle => None,
        }
    }
}

impl Sketch {
    /// Whether `sources` are two or more infinite lines. Their offsets meet at new corners at any
    /// distance, so the two points that define each are no ends to run out of (#36431).
    pub fn joined_infinite<'a>(&self, sources: impl IntoIterator<Item = &'a str>) -> bool {
        let mut count = 0;
        sources.into_iter().all(|id| {
            count += 1;
            self.curve_index(id).is_some_and(|i| self.is_infinite_line(i))
        }) && count > 1
    }

    /// Whether line `id` was offset from joined infinite lines past where its two corners change
    /// places, so it runs against the line it was made from: its left is that line's right, and an
    /// offset of its chain would turn back towards the first lines (#36431).
    pub fn runs_back(&self, id: &str) -> bool {
        let along = |id: &str| match self.curves.get(self.curve_index(id)?)?.kind {
            CurveKind::Line { a, b } => {
                let run = self.point(b)? - self.point(a)?;
                Some([run.x, run.y, 0.0])
            }
            _ => None,
        };
        self.offsets.iter().any(|offset| {
            let Some((source, forward)) = offset.outputs.iter().position(|o| o == id).and_then(|i| offset.sources.get(i)) else { return false };
            self.joined_infinite(offset.sources.iter().map(|(id, _)| id.as_str()))
                && along(source)
                    .zip(along(id))
                    .and_then(|(s, o)| solidcraft_kernel::direction_cosine(s, o))
                    .is_some_and(|cosine| if *forward { cosine < 0.0 } else { cosine > 0.0 })
        })
    }

    /// Whether the curve at `index` is an infinite line.
    fn is_infinite_line(&self, index: usize) -> bool {
        self.curves.get(index).is_some_and(|c| c.infinite && matches!(c.kind, CurveKind::Line { .. }))
    }

    /// The analytic offsets the solver reads, with their indices in `offsets`.
    /// A driven distance is unknown. Free ends and dimensions on the outputs keep
    /// the stored distance, even if its driving dimension has been deleted.
    pub(crate) fn driven_offsets(&self) -> Vec<(usize, DrivenOffset)> {
        if self.offsets.is_empty() {
            return Vec::new();
        }
        (0..self.offsets.len())
            .filter_map(|i| {
                if self.offset_is_driven(i) {
                    return Some((i, self.offset_as_solved(i)?));
                }
                if !self.offset_needs_held_distance(i) {
                    return None;
                }
                let mut offset = self.offset_as_solved(i)?;
                offset.held = Some(self.offsets.get(i)?.distance);
                Some((i, offset))
            })
            .collect()
    }

    /// Whether offset `index` has a driven dimension.
    pub(crate) fn offset_is_driven(&self, index: usize) -> bool {
        let Some(offset) = self.offsets.get(index) else { return false };
        self.constraints.iter().any(|c| c.driven && matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if offset.owns_output(output)))
    }

    /// Open offsets with free ends, and offsets with a dimension or a constraint that only their
    /// own geometry can meet (the length of a side, #32863; the size of a circle, #6335; a corner
    /// on the origin, #45177), need the solver to position their outputs while holding the offset
    /// distance.
    fn offset_needs_held_distance(&self, index: usize) -> bool {
        let Some(offset) = self.offsets.get(index).filter(|o| o.topology.is_none()) else { return false };
        let needs_solve = offset.has_free_ends() || {
            let own = OwnGeometry::of(self, offset);
            let circle = own.outputs.curves.iter().any(|i| self.curves.get(*i).is_some_and(|c| matches!(c.kind, CurveKind::Circle { .. })));
            self.constraints.iter().any(|c| {
                !c.driven
                    && !matches!(c.kind, ConstraintKind::OffsetDistance { .. } | ConstraintKind::PatternSpacing { .. })
                    && own.alone_meets(self, &c.kind)
                    && (!circle || own.sizes_itself(&c.kind))
                    && !self.follows_its_source(&c.kind)
            })
        };
        needs_solve && self.offset_as_solved(index).is_some()
    }

    /// Whether some offset's output is curve `id`, or a curve drawn by it: held where the offset
    /// puts it, which is not fixed geometry.
    fn is_any_offset_output(&self, id: &str) -> bool {
        self.offsets.iter().any(|o| o.owns_output(id))
            || self.freeform_offsets.iter().any(|o| o.output == id)
            || self.freeform_chain_offsets.iter().any(|o| o.outputs.iter().any(|output| output == id))
    }

    /// Frees the offset the constraints `new`, just added, are for the solver to position: its
    /// curves are no longer held where they were, and `report`, the solve before them, says of
    /// each what it says of its source. A corner follows the direction of its source curves too, so
    /// it is determined only when they are.
    pub fn free_offsets_for(&mut self, new: &[String], report: &mut crate::SolveReport) -> Result<(), SketchError> {
        let solved = |sk: &Sketch| -> Vec<bool> { (0..sk.offsets.len()).map(|i| sk.offset_is_solved(i)).collect() };
        let now = solved(self);
        if !now.contains(&true) {
            return Ok(());
        }
        let mut before = self.clone();
        before.constraints.retain(|c| !new.contains(&c.id));
        let freed: Vec<usize> = solved(&before).iter().zip(&now).enumerate().filter(|(_, (was, is))| !**was && **is).map(|(i, _)| i).collect();
        if freed.is_empty() {
            return Ok(());
        }
        self.refresh_offsets()?;
        for offset in freed.into_iter().filter_map(|i| self.offset_as_solved(i)) {
            let mut corners = std::collections::BTreeMap::new();
            for piece in offset.pieces.iter() {
                let curve = report.curve_determined.get(piece.source).copied().unwrap_or(false);
                for (from, to) in [(piece.from, piece.start), (piece.to, piece.end)] {
                    let point = report.point_determined.get(from).copied().unwrap_or(false);
                    *corners.entry(to).or_insert(true) &= curve && point;
                }
                if let Some(slot) = report.curve_determined.get_mut(piece.output) {
                    *slot = curve;
                }
            }
            for (corner, determined) in corners {
                if let Some(slot) = report.point_determined.get_mut(corner) {
                    *slot = determined;
                }
            }
        }
        Ok(())
    }

    /// Frees the ends of the open offsets that never come to rest in this solved sketch, and
    /// says whether there were any (#6611).
    ///
    /// The ends of an open offset stay straight across from its source's ends, and are put there
    /// after each solve. When the end of the source is held to the end of the offset in another
    /// way too, such as both on one horizontal line while the source leans, one follows the other
    /// for ever: every edit pushed both a little further, and a drag never got where it went. An
    /// offset that comes to rest by itself, however slowly, is left as it is.
    pub fn free_restless_offset_ends(&mut self) -> bool {
        let candidates: Vec<usize> = self.offsets_that_may_be_restless();
        if candidates.is_empty() {
            return false;
        }
        let mut trial = self.clone();
        let mut first = Vec::new();
        for round in 0..=RESTLESS_ROUNDS {
            let mut placed = trial.clone();
            if placed.refresh_offsets().is_err() {
                return false;
            }
            let moved: Vec<f64> = candidates.iter().map(|&i| trial.offset_ends_moved(i, &placed)).collect();
            if round == 0 {
                if moved.iter().all(|m| *m <= AT_REST) {
                    return false;
                }
                first = moved;
            } else if round == RESTLESS_ROUNDS {
                let restless: Vec<usize> =
                    candidates.iter().zip(first.iter().zip(&moved)).filter(|(_, (a, b))| **b > AT_REST && **b > 0.5 * **a).map(|(i, _)| *i).collect();
                for i in &restless {
                    if let Some(offset) = self.offsets.get_mut(*i) {
                        offset.free_ends = true;
                    }
                }
                return !restless.is_empty();
            }
            if !crate::solve_with(&mut placed, &crate::Hold::default(), None, crate::Analysis::StatusOnly, None).keeps_orientation() {
                return false;
            }
            trial = placed;
        }
        false
    }

    /// The open offsets of lines and arcs whose ends are put in place after a solve and that a
    /// constraint holds to something else.
    fn offsets_that_may_be_restless(&self) -> Vec<usize> {
        let held = |index: usize| {
            let Some(offset) = self.offsets.get(index) else { return false };
            let ends: std::collections::BTreeSet<usize> = self
                .curves
                .iter()
                .filter(|c| offset.outputs.contains(&c.id))
                .flat_map(|c| match c.kind {
                    CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => vec![a, b],
                    _ => Vec::new(),
                })
                .collect();
            self.constraints.iter().any(|c| {
                let own = matches!(c.kind, ConstraintKind::OffsetDistance { .. }) || self.follows_its_source(&c.kind);
                !c.driven && !own && self.constraint_points(&c.kind).iter().any(|p| ends.contains(p))
            })
        };
        (0..self.offsets.len())
            .filter(|&i| {
                let open = self.offsets.get(i).is_some_and(|o| !o.closed && !o.free_ends && o.topology.is_none());
                open && held(i)
                    && !self.offset_is_solved(i)
                    && self.offset_as_solved(i).is_some_and(|o| o.pieces.iter().all(|p| p.along != Along::Circle))
            })
            .collect()
    }

    /// How far the ends of offset `index` lie from where `other`, the same sketch, has them.
    fn offset_ends_moved(&self, index: usize, other: &Sketch) -> f64 {
        let Some(offset) = self.offset_as_solved(index) else { return 0.0 };
        let ends = offset.pieces.iter().flat_map(|p| [p.start, p.end]);
        ends.filter_map(|p| Some(self.point(p)?.dist(other.point(p)?))).fold(0.0, f64::max)
    }

    /// Whether the solve reads offset `index`: its outputs are unknowns, not held in place.
    pub(crate) fn offset_is_solved(&self, index: usize) -> bool {
        self.offset_is_driven(index) || self.offset_needs_held_distance(index)
    }

    /// Whether a new distance leaves an offset behind its source in the next solve, refresh and
    /// solve, so that they are needed once more (#46120). An offset with a size, a corner on the
    /// origin or free ends is solved at its stored distance and takes the new one in the refresh.
    /// Only the solve after that moves its source, and the refresh has put the offsets that just
    /// follow beside the place the source had before.
    pub fn new_distance_moves_sources(&self) -> bool {
        let changed = |c: &crate::Constraint| {
            let ConstraintKind::OffsetDistance { output, value, reverse } = &c.kind else { return false };
            let distance = if *reverse { -*value } else { *value };
            // The offset a refresh gives the distance to.
            let Some((index, offset)) = self.offsets.iter().enumerate().find(|(_, o)| o.owns_output(output)) else { return false };
            !c.driven && offset.distance != distance && self.offset_needs_held_distance(index)
        };
        self.constraints.iter().any(changed) && (self.has_freeform_offsets() || (0..self.offsets.len()).any(|i| !self.offset_is_solved(i)))
    }

    /// Offset `index` as a solve reads it: `None` unless each source is a line, an arc or a
    /// lone circle with its output of the same kind round the same centre.
    pub(crate) fn offset_as_solved(&self, index: usize) -> Option<DrivenOffset> {
        self.driven_offset(self.offsets.get(index).filter(|o| o.topology.is_none())?)
    }

    /// `offset`'s curves with how each meets the one before it ([`Sketch::offset_as_solved`]).
    fn driven_offset(&self, offset: &OffsetChain) -> Option<DrivenOffset> {
        let n = offset.sources.len();
        // Each curve's first index, as `curve_index` finds it, from one pass for every piece.
        let curve_at = crate::pattern::first_index(self.curves.iter().map(|c| c.id.as_str()));
        let mut pieces = Vec::with_capacity(n);
        // As `joined_infinite` tells it, from the same pass.
        let infinite = n > 1 && offset.sources.iter().all(|(id, _)| curve_at.get(id.as_str()).is_some_and(|&i| self.is_infinite_line(i)));
        for ((id, forward), output) in offset.sources.iter().zip(&offset.outputs) {
            let source = *curve_at.get(id.as_str())?;
            let output = *curve_at.get(output.as_str())?;
            let order = |a: usize, b: usize| if *forward { (a, b) } else { (b, a) };
            let (along, (from, to), (start, end)) = match (&self.curves.get(source)?.kind, &self.curves.get(output)?.kind) {
                (CurveKind::Line { a, b }, CurveKind::Line { a: s, b: e }) => (Along::Line, order(*a, *b), (*s, *e)),
                (CurveKind::Arc { c, a, b }, CurveKind::Arc { c: oc, a: s, b: e }) if c == oc => (Along::Arc, order(*a, *b), order(*s, *e)),
                (CurveKind::Circle { c, .. }, CurveKind::Circle { c: oc, .. }) if c == oc && n == 1 => (Along::Circle, (*c, *c), (*c, *c)),
                _ => return None,
            };
            pieces.push(DrivenPiece { along, source, output, forward: *forward, from, to, start, end, join: Join::Open, open_end: true, infinite });
        }
        if pieces.len() != n || pieces.iter().any(|p| p.along == Along::Circle) {
            return Some(DrivenOffset { pieces: pieces.into(), free_ends: false, held: None, only: None });
        }
        for i in 0..n {
            let Some(h) = (if i > 0 { Some(i - 1) } else { offset.closed.then(|| n - 1) }) else { continue };
            let (Some(before), Some(piece)) = (pieces.get(h).copied(), pieces.get(i).copied()) else { continue };
            if before.end != piece.start {
                continue;
            }
            let smooth = before.tangent(true, self).zip(piece.tangent(false, self)).is_some_and(|(u, v)| u.dot(v) > 0.0 && u.cross(v).abs() < 1e-6);
            if let Some(slot) = pieces.get_mut(i) {
                slot.join = if smooth { Join::Smooth } else { Join::Corner };
            }
            if let Some(slot) = pieces.get_mut(h) {
                slot.open_end = false;
            }
        }
        Some(DrivenOffset { pieces: pieces.into(), free_ends: offset.has_free_ends(), held: None, only: None })
    }

    /// The ends of offset `index` that its distance alone leaves free to slide along their curves:
    /// an open chain's two ends, and the ends where two sources meet tangent. An end at a corner
    /// is where two offsets cross. The two ends of an offset with free ends slide on purpose and
    /// are left out.
    pub fn offset_sliding_ends(&self, index: usize) -> Vec<OffsetEnd> {
        let mut ends = Vec::new();
        // The sources of a convex offset all meet tangent: only next to a used-up round do its
        // curves cross, and at a corner the outline got since.
        if let Some((offset, topology)) = self.offsets.get(index).and_then(|o| Some((o, o.topology.as_ref()?))) {
            let now = self.driven_offset(&offset.clone().of_its_curves());
            let corners: std::collections::BTreeSet<usize> =
                now.iter().flat_map(|o| o.pieces.iter()).filter(|p| p.join == Join::Corner).map(|p| p.source).collect();
            let mut before = topology.roles.last();
            for ((id, forward), role) in offset.sources.iter().zip(&topology.roles) {
                let smooth = !role.retired && before.is_some_and(|b| !b.retired);
                before = Some(role);
                if smooth
                    && let Some(source) = self.curve_index(id)
                    && !corners.contains(&source)
                    && let Some((a, b)) = self.curves.get(source).and_then(|c| c.kind.ends())
                    && let Some(end) = self.point_index(&role.start)
                {
                    ends.push(OffsetEnd { source, from: if *forward { a } else { b }, end });
                }
            }
            return ends;
        }
        let Some(offset) = self.offset_as_solved(index) else { return ends };
        let n = offset.pieces.len();
        for (i, piece) in offset.pieces.iter().enumerate().filter(|(_, p)| p.along != Along::Circle) {
            if piece.join != Join::Corner && (i != 0 || !offset.free_ends) {
                ends.push(OffsetEnd { source: piece.source, from: piece.from, end: piece.start });
            }
            if piece.open_end && (i + 1 != n || !offset.free_ends) {
                ends.push(OffsetEnd { source: piece.source, from: piece.to, end: piece.end });
            }
        }
        ends
    }

    /// The signed distance of the association that owns an output (including retired roles).
    pub fn offset_distance(&self, output: &str) -> Option<f64> {
        self.offsets
            .iter()
            .find(|o| o.owns_output(output))
            .map(|o| o.distance)
            .or_else(|| self.freeform_offsets.iter().find(|o| o.output == output).map(|o| o.distance))
            .or_else(|| self.freeform_chain_offsets.iter().find(|o| o.outputs.iter().any(|id| id == output)).map(|o| o.distance))
    }

    /// A Parallel between an offset line and the source it follows (#4464). The association
    /// keeps them parallel already, and the output's points are held during a solve, so solving
    /// it would only pin the source to the output's current direction. It drives again once
    /// Break releases the output.
    pub(crate) fn follows_its_source(&self, kind: &ConstraintKind) -> bool {
        let ConstraintKind::Parallel { a, b } = *kind else {
            return false;
        };
        let (Some(a), Some(b)) = (self.curves.get(a).map(|c| c.id.as_str()), self.curves.get(b).map(|c| c.id.as_str())) else {
            return false;
        };
        self.offsets.iter().any(|o| {
            o.sources.iter().enumerate().any(|(i, (source, _))| {
                let output = match &o.topology {
                    Some(t) => t.roles.get(i).map(|r| r.output.as_str()),
                    None => o.outputs.get(i).map(String::as_str),
                };
                output.is_some_and(|output| (source == a && output == b) || (source == b && output == a))
            })
        })
    }

    /// An arc an offset made round its source's own centre (#6569). Its ends are held while the
    /// sketch solves, so its own condition, both ends as far from the centre, only tied that
    /// centre (and the source with it) to the middle of the held ends: a slot offset by 1 mm
    /// could no longer be moved by the dimension that places it. The source's own arc keeps the
    /// centre, and the offset is rebuilt from the source after the solve.
    pub(crate) fn offset_arc_follows_source(&self, curve: usize) -> bool {
        if self.offsets.is_empty() {
            return false;
        }
        let Some(arc) = self.curves.get(curve) else { return false };
        let CurveKind::Arc { c: centre, .. } = arc.kind else { return false };
        let output = |id: &str| self.offsets.iter().any(|o| o.owns_output(id));
        output(&arc.id) && self.curves.iter().enumerate().any(|(k, other)| k != curve && other.kind.uses(centre) && !output(&other.id))
    }

    /// A circle an offset made (#9264). The offset sets its radius from the source's after the
    /// solve, so the solve holds that radius instead of counting it as a free unknown, unless it
    /// solves the offset too: its distance is driven, or a dimension sizes this circle (#6335).
    pub(crate) fn offset_circle_follows_source(&self, curve: usize) -> bool {
        let Some(circle) = self.curves.get(curve) else { return false };
        matches!(circle.kind, CurveKind::Circle { .. })
            && self.offsets.iter().position(|o| o.owns_output(&circle.id)).is_some_and(|i| !self.offset_is_solved(i))
    }

    /// The offset output curve that pins `point` in place (`point.fixed = true` on every
    /// `refresh_offsets`), if any: a line or arc endpoint or convex-offset node of a non-driven
    /// analytic offset (not a shared circle or arc centre), or a curve point of a free-form
    /// offset (#28023).
    pub fn offset_pinned_point_curve(&self, point: usize) -> Option<&str> {
        for (index, offset) in self.offsets.iter().enumerate() {
            if self.offset_is_solved(index) {
                continue;
            }
            for id in &offset.outputs {
                let Some(curve) = self.curve_index(id).and_then(|ci| self.curves.get(ci)) else { continue };
                let pinned = match &curve.kind {
                    CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => *a == point || *b == point,
                    CurveKind::Circle { .. } => false,
                    other => other.uses(point),
                };
                if pinned {
                    return Some(curve.id.as_str());
                }
            }
            if let Some(topology) = &offset.topology
                && let Some(point_id) = self.points.get(point).map(|p| p.id.as_str())
                && let Some(role) = topology.roles.iter().find(|role| role.start == point_id || role.end == point_id)
            {
                return Some(role.output.as_str());
            }
        }
        for offset in &self.freeform_offsets {
            if self.curve_index(&offset.output).and_then(|ci| self.curves.get(ci)).is_some_and(|c| c.kind.uses(point)) {
                return Some(offset.output.as_str());
            }
        }
        for offset in &self.freeform_chain_offsets {
            for id in &offset.outputs {
                if self.curve_index(id).and_then(|ci| self.curves.get(ci)).is_some_and(|c| c.kind.uses(point)) {
                    return Some(id.as_str());
                }
            }
        }
        None
    }

    /// Mark every point whose `fixed` flag is maintained by a non-driven offset association
    /// (`refresh_offsets`) rather than by a user Fix constraint (#28023).
    pub fn mark_offset_pinned_points(&self, out: &mut [bool]) {
        if self.offsets.is_empty() && self.freeform_offsets.is_empty() && self.freeform_chain_offsets.is_empty() {
            return;
        }
        let curves_by_id: std::collections::HashMap<&str, &crate::Curve> = self.curves.iter().map(|c| (c.id.as_str(), c)).collect();
        let points_by_id: std::collections::HashMap<&str, usize> = if self.offsets.iter().any(|o| o.topology.is_some()) {
            self.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect()
        } else {
            std::collections::HashMap::new()
        };
        let mark = |out: &mut [bool], pi: usize| {
            if let Some(slot) = out.get_mut(pi) {
                *slot = true;
            }
        };
        let mark_curve = |out: &mut [bool], id: &str, analytic: bool| {
            let Some(curve) = curves_by_id.get(id) else { return };
            if analytic {
                match &curve.kind {
                    CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => {
                        mark(out, *a);
                        mark(out, *b);
                    }
                    CurveKind::Circle { .. } => {}
                    other => {
                        for pi in other.point_ids() {
                            mark(out, pi);
                        }
                    }
                }
            } else {
                for pi in curve.kind.point_ids() {
                    mark(out, pi);
                }
            }
        };
        for (index, offset) in self.offsets.iter().enumerate() {
            if self.offset_is_solved(index) {
                continue;
            }
            for id in &offset.outputs {
                mark_curve(out, id, true);
            }
            if let Some(topology) = &offset.topology {
                for role in &topology.roles {
                    for pid in [role.start.as_str(), role.end.as_str()] {
                        if let Some(&pi) = points_by_id.get(pid) {
                            mark(out, pi);
                        }
                    }
                }
            }
        }
        for offset in &self.freeform_offsets {
            mark_curve(out, &offset.output, false);
        }
        for offset in &self.freeform_chain_offsets {
            for id in &offset.outputs {
                mark_curve(out, id, false);
            }
        }
    }

    /// Endpoints of a normal-distance annotation, evaluated from its source curve.
    pub fn offset_dimension_points(&self, output: &str) -> Option<(Vec2, Vec2)> {
        let (source, forward, distance) = self
            .offsets
            .iter()
            .find(|o| o.owns_output(output))
            .and_then(|o| o.sources.first().map(|(id, forward)| (id.as_str(), *forward, o.distance)))
            .or_else(|| self.freeform_offsets.iter().find(|o| o.output == output).map(|o| (o.source.as_str(), o.forward, o.distance)))
            .or_else(|| {
                self.freeform_chain_offsets
                    .iter()
                    .find(|o| o.outputs.iter().any(|id| id == output))
                    .and_then(|o| o.sources.first().map(|(id, forward)| (id.as_str(), *forward, o.distance)))
            })?;
        let index = self.curve_index(source)?;
        let segment = self.exact_segs(index).unwrap_or_else(|| self.segs(index)).into_iter().next()?;
        let p = segment.point_at(0.5);
        let tangent = (segment.point_at(0.5001) - segment.point_at(0.4999)).normalized()?;
        Some((p, p + tangent.perp() * if forward { distance } else { -distance }))
    }
    /// Removing an output removes its relationship. A partial analytic chain
    /// deletion releases the surviving outputs, while retained dependents keep
    /// their source references so the command's refresh refuses broken sources.
    pub(crate) fn prune_offsets_for_removed_curves(&mut self, which: &[usize]) {
        let removed = which.iter().filter_map(|i| self.curves.get(*i).map(|curve| curve.id.clone())).collect::<std::collections::BTreeSet<_>>();
        if removed.is_empty() {
            return;
        }
        let released = self
            .offsets
            .iter()
            .filter(|offset| offset.outputs.iter().any(|id| removed.contains(id)))
            .flat_map(|offset| offset.outputs.iter().cloned().chain(offset.topology.iter().flat_map(|t| t.roles.iter().map(|r| r.output.clone()))))
            .chain(self.freeform_offsets.iter().filter(|offset| removed.contains(&offset.output)).map(|offset| offset.output.clone()))
            .chain(
                self.freeform_chain_offsets
                    .iter()
                    .filter(|offset| {
                        offset.outputs.iter().any(|id| removed.contains(id)) || offset.sources.iter().any(|(source, _)| removed.contains(source))
                    })
                    .flat_map(|offset| offset.outputs.iter().cloned()),
            )
            .collect::<std::collections::BTreeSet<_>>();
        self.offsets.retain(|offset| !offset.outputs.iter().any(|id| removed.contains(id)));
        for offset in &mut self.offsets {
            offset.left_out.retain(|id| !removed.contains(id));
        }
        self.freeform_offsets.retain(|offset| !removed.contains(&offset.output));
        // A trimmed chain offset whose source is gone keeps its curves as ordinary geometry.
        self.freeform_chain_offsets.retain(|offset| {
            !offset.outputs.iter().any(|id| removed.contains(id)) && !offset.sources.iter().any(|(source, _)| removed.contains(source))
        });
        self.release_offset_outputs(&released);
    }

    /// A user deletes curves that offsets follow: each such offset is released, and its curves
    /// stay as ordinary geometry, as when one of its own curves is deleted. Call it before the
    /// curves go; a rebuild of a link, which is not a deletion, must not.
    pub fn release_offsets_following(&mut self, removed: &std::collections::BTreeSet<String>) {
        let follows = |offset: &OffsetChain| offset.sources.iter().any(|(source, _)| removed.contains(source));
        let released = self
            .offsets
            .iter()
            .filter(|offset| follows(offset))
            .flat_map(|offset| offset.outputs.iter().cloned().chain(offset.topology.iter().flat_map(|t| t.roles.iter().map(|r| r.output.clone()))))
            .collect::<std::collections::BTreeSet<_>>();
        self.offsets.retain(|offset| !follows(offset));
        self.release_offset_outputs(&released);
    }

    /// Curves that no offset drives any more: their distance dimension goes and the points only
    /// they use are free to move.
    fn release_offset_outputs(&mut self, released: &std::collections::BTreeSet<String>) {
        self.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if released.contains(output)));
        let points = self
            .curves
            .iter()
            .filter(|curve| released.contains(&curve.id))
            .flat_map(|curve| curve.kind.point_ids())
            .collect::<std::collections::BTreeSet<_>>();
        for index in points {
            if index != 0
                && self.curves.iter().all(|curve| !curve.kind.uses(index) || released.contains(&curve.id))
                && let Some(point) = self.points.get_mut(index)
            {
                point.fixed = false;
            }
        }
    }

    /// Retry a failed solve whose source edit was blocked by attachments to an offset's old
    /// fixed points. Seed the sources without those attachments, rebuild the offsets, then
    /// solve every attachment with the sources held. Nothing is adopted unless the complete
    /// sketch solves with its original constraints and orientation.
    pub fn solve_after_offset_edit(
        &mut self,
        old: &crate::DrivingValues,
        reference: Option<&[Vec2]>,
        analysis: crate::Analysis,
    ) -> Option<crate::SolveReport> {
        let source = |id: &str| {
            self.offsets.iter().any(|o| o.sources.iter().any(|(s, _)| s == id))
                || self.freeform_offsets.iter().any(|o| o.source == id)
                || self.freeform_chain_offsets.iter().any(|o| o.sources.iter().any(|(s, _)| s == id))
        };
        let output = |id: &str| self.offsets.iter().any(|o| o.owns_output(id)) || self.is_freeform_offset_output(id);
        let source_points: std::collections::BTreeSet<usize> =
            self.curves.iter().filter(|c| source(&c.id)).flat_map(|c| c.kind.point_ids()).collect();
        let outputs: std::collections::BTreeSet<usize> = self.curves.iter().enumerate().filter(|(_, c)| output(&c.id)).map(|(i, _)| i).collect();
        let output_points: std::collections::BTreeSet<usize> =
            outputs.iter().filter_map(|i| self.curves.get(*i)).flat_map(|c| c.kind.point_ids()).filter(|p| !source_points.contains(p)).collect();
        let mut candidate = self.clone();
        candidate.constraints.retain(|c| {
            !c.kind.indices().1.iter().any(|i| outputs.contains(i)) && !self.constraint_points(&c.kind).iter().any(|p| output_points.contains(p))
        });
        if candidate.constraints.len() == self.constraints.len() {
            return None;
        }
        let before: Vec<Vec2> = reference.map_or_else(|| self.points.iter().map(|p| p.pos).collect(), <[Vec2]>::to_vec);
        if !crate::solve_after_edit_with_analysis(&mut candidate, old, Some(&before), crate::Analysis::StatusOnly).keeps_orientation() {
            return None;
        }
        candidate.constraints.clone_from(&self.constraints);
        candidate.refresh_offsets().ok()?;
        let readings = crate::DrivenReadings::of(&candidate);
        // Keep the freshly rebuilt offset exact while its attached geometry catches up.
        // Refresh may retire output curves or refine a dependent spline: resolve holds again.
        let hold = crate::Hold {
            points: candidate.curves.iter().filter(|c| source(&c.id)).flat_map(|c| c.kind.point_ids()).collect(),
            radii: candidate.curves.iter().enumerate().filter(|(_, c)| source(&c.id) || output(&c.id)).map(|(i, _)| i).collect(),
        };
        if !crate::solve_with(&mut candidate, &hold, Some(&before), crate::Analysis::StatusOnly, None).keeps_orientation() {
            // A cap tangent to an arc can land on the other tangency branch after a large
            // jump. Walk the held source and output points from their stored positions.
            // Their own dimensions are restored after the walk, not imposed at each step.
            let mut walking = candidate.clone();
            walking.constraints.retain(|c| candidate.constraint_points(&c.kind).iter().any(|p| !hold.points.contains(p)));
            for i in &hold.points {
                if let Some(p) = walking.points.get_mut(*i) {
                    p.fixed = true;
                }
            }
            for i in &hold.radii {
                if let Some(c) = walking.curves.get_mut(*i) {
                    c.fixed = true;
                }
            }
            let mut from = walking.clone();
            for (p, pos) in from.points.iter_mut().zip(&before) {
                p.pos = *pos;
            }
            crate::solve_after_link_move(&mut walking, &from, old, crate::Analysis::StatusOnly)?;
            for (p, q) in candidate.points.iter_mut().zip(&walking.points) {
                p.pos = q.pos;
            }
            for (c, d) in candidate.curves.iter_mut().zip(&walking.curves) {
                c.kind.clone_from(&d.kind);
            }
        }
        // The solve with the holds is not published, and may have been given up for the walk: the
        // driven angles go on from what they read before it.
        readings.restore_angles(&mut candidate);
        // Publish ordinary freedom/redundancy diagnostics, without the temporary holds.
        let report = crate::solve_after_edit_with_analysis(&mut candidate, old, Some(&before), analysis);
        if !report.keeps_orientation() {
            return None;
        }
        *self = candidate;
        Some(report)
    }

    pub fn refresh_offsets(&mut self) -> Result<(), SketchError> {
        if self.offsets.is_empty() && self.freeform_offsets.is_empty() && self.freeform_chain_offsets.is_empty() {
            return Ok(());
        }
        let mut candidate = self.clone();
        let mut driven = std::collections::BTreeSet::new();
        for constraint in &self.constraints {
            if let ConstraintKind::OffsetDistance { output, value, reverse } = &constraint.kind {
                self.validate(&constraint.kind)?;
                let analytic = candidate.offsets.iter().position(|o| o.owns_output(output));
                let freeform = candidate.freeform_offsets.iter().position(|o| o.output == *output);
                let chain = candidate.freeform_chain_offsets.iter().position(|o| o.outputs.iter().any(|id| id == output));
                let identity = analytic
                    .or_else(|| freeform.map(|i| candidate.offsets.len() + i))
                    .or_else(|| chain.map(|i| candidate.offsets.len() + candidate.freeform_offsets.len() + i))
                    .ok_or_else(|| SketchError::Invalid("missing offset dimension association".into()))?;
                if !driven.insert(identity) {
                    return Err(SketchError::Invalid("an offset must have exactly one distance dimension".into()));
                }
                if constraint.driven {
                    if analytic.and_then(|i| candidate.offset_as_solved(i)).is_none() {
                        return Err(SketchError::Invalid(
                            "only an offset of lines, arcs or a circle, not of a rounded convex outline or a spline, can have a driven distance"
                                .into(),
                        ));
                    }
                    continue;
                }
                let distance = if *reverse { -*value } else { *value };
                if let Some(offset) = analytic.and_then(|i| candidate.offsets.get_mut(i)) {
                    offset.distance = distance;
                }
                if let Some(offset) = freeform.and_then(|i| candidate.freeform_offsets.get_mut(i)) {
                    offset.distance = distance;
                }
                if let Some(offset) = chain.and_then(|i| candidate.freeform_chain_offsets.get_mut(i)) {
                    offset.distance = distance;
                }
            }
        }
        candidate.refresh_analytic_offsets()?;
        candidate.refresh_freeform_offsets()?;
        candidate.refresh_freeform_chain_offsets()?;
        // After the analytic lines are put back on their exact parallels: a fitted neighbour
        // can still miss one by more than a profile joins, and the next rebuild would undo a
        // move made anywhere else.
        candidate.join_tangent_offset_contacts();
        // A later offset of the joined line was rebuilt above, before the end moved. Rebuild
        // the fitted ones from the line they now see. The analytic rebuild is not repeated:
        // it would put the joined line back on its exact parallel.
        candidate.refresh_freeform_offsets()?;
        candidate.refresh_freeform_chain_offsets()?;
        candidate.carry_offset_end_arcs();
        *self = candidate;
        Ok(())
    }

    /// Put the centre of each half circle that closes an offset's end between its ends again
    /// (#14925). The refresh above moved only the offset's own points. Left to the solve, the
    /// half circle would pull the source along with its centre, although nothing asked the
    /// source to move.
    ///
    /// The ends and the tangency at one of them settle the centre: it is on the curve's normal
    /// there, as far from one end as from the other. An arc that would not be a half circle is
    /// left to the solve as it was.
    fn carry_offset_end_arcs(&mut self) {
        /// A fitted spline's end stands across from its source's only nearly: how far off the
        /// middle the centre may be, by the distance between the ends.
        const ACROSS: f64 = 0.01;
        let output = |curve: &crate::Curve| self.offsets.iter().any(|o| o.owns_output(&curve.id)) || self.is_freeform_offset_output(&curve.id);
        let centred = |curve: usize, arc: usize| -> Option<(usize, Vec2)> {
            let (made, closing) = (self.curves.get(curve)?, self.curves.get(arc)?);
            let ((p, q), CurveKind::Arc { c, a, b }) = (made.kind.ends()?, &closing.kind) else { return None };
            let (shared, other) = if [p, q].contains(a) { (*a, *b) } else { (*b, *a) };
            if ![p, q].contains(&shared) || !output(made) || output(closing) || self.points.get(*c)?.fixed {
                return None;
            }
            let (from, to) = (self.point(shared)?, self.point(other)?);
            let normal = crate::solver::direction_at(self, curve, shared)?.perp();
            let middle = from.lerp(to, 0.5);
            let centre = crate::intersect_infinite_lines(from, normal, middle, (to - from).perp())?;
            (centre.dist(middle) <= ACROSS * from.dist(to)).then_some((*c, centre))
        };
        let centres: Vec<(usize, Vec2)> = self
            .constraints
            .iter()
            .filter_map(|constraint| match constraint.kind {
                ConstraintKind::Tangent { a, b } if !constraint.driven => centred(a, b).or_else(|| centred(b, a)),
                _ => None,
            })
            .collect();
        for (c, at) in centres {
            if let Some(centre) = self.points.get_mut(c) {
                centre.pos = at;
            }
        }
    }

    /// Pull a tangent line's offset onto the offset of the curve it ends on.
    ///
    /// The line is not in that curve's chain (it meets it in the middle), so the two offsets
    /// do not share an endpoint. A fitted copy of the curve is allowed to miss the line's exact
    /// parallel by the offset fit, which is wider than the gap a profile still treats as one
    /// point. When the miss is small, the line's free end moves onto the fitted copy. A miss
    /// as wide as the line standing on the other side is left alone.
    fn join_tangent_offset_contacts(&mut self) {
        /// Wider than a profile's join (1e-4 mm) and wider than the offset fit (0.002 mm).
        /// Twice a few millimetres, the other side of an outline, stays outside it.
        const MAX_GAP: f64 = 0.05;
        let held: Vec<(usize, usize)> = self
            .constraints
            .iter()
            .filter_map(|constraint| match constraint.kind {
                ConstraintKind::PointOnCurve { p, c } if !constraint.driven => Some((p, c)),
                _ => None,
            })
            .collect();
        let tangents: Vec<(usize, usize)> = self
            .constraints
            .iter()
            .filter_map(|constraint| match constraint.kind {
                ConstraintKind::Tangent { a, b } if !constraint.driven => Some((a, b)),
                _ => None,
            })
            .collect();
        // (contact point, spur curve id, host curve id)
        let mut contacts: Vec<(usize, String, String)> = Vec::new();
        for (p, host) in held {
            let Some(spur) = self.curves.iter().enumerate().find_map(|(index, curve)| {
                let shares_contact = curve.kind.ends().is_some_and(|(a, b)| a == p || b == p);
                let tangent_to_host = tangents.iter().any(|&(a, b)| (a == index && b == host) || (a == host && b == index));
                (index != host && shares_contact && tangent_to_host).then_some(index)
            }) else {
                continue;
            };
            let (Some(spur_id), Some(host_id)) =
                (self.curves.get(spur).map(|curve| curve.id.clone()), self.curves.get(host).map(|curve| curve.id.clone()))
            else {
                continue;
            };
            contacts.push((p, spur_id, host_id));
        }
        let mut moves: Vec<(usize, Vec2, f64)> = Vec::new();
        for (contact, spur_id, host_id) in &contacts {
            let host_outputs = self.offset_outputs_of(host_id);
            if host_outputs.is_empty() {
                continue;
            }
            let lines: Vec<(usize, bool, String)> = self
                .offsets
                .iter()
                .enumerate()
                .filter_map(|(index, offset)| {
                    if offset.topology.is_some() {
                        return None;
                    }
                    let place = offset.sources.iter().position(|(id, _)| id == spur_id)?;
                    let forward = offset.sources.get(place).map(|(_, forward)| *forward)?;
                    let output = offset.outputs.get(place)?.clone();
                    Some((index, forward, output))
                })
                .collect();
            for (index, forward, output_id) in lines {
                if self.offset_is_driven(index) {
                    continue;
                }
                let Some(output) = self.curve_index(&output_id) else { continue };
                if self.curves.get(output).is_some_and(|curve| curve.fixed) {
                    continue;
                }
                let Some(end) = self.offset_line_end(output, spur_id, forward, *contact) else { continue };
                if self.curves.iter().filter(|curve| curve.kind.uses(end)).count() != 1 {
                    continue;
                }
                let Some(pos) = self.point(end).filter(|pos| pos.x.is_finite() && pos.y.is_finite()) else { continue };
                let Some((gap, on)) = self.closest_on_curves(&host_outputs, pos) else { continue };
                // Only a fitted miss: the nearest point of the other offset lies within the
                // fit of this line. A separate offset on the other side is farther, and moving
                // to it would pull the line across its source.
                let (la, lb) = match self.curves.get(output).map(|curve| &curve.kind) {
                    Some(CurveKind::Line { a, b }) => (*a, *b),
                    _ => continue,
                };
                let (Some(pa), Some(pb)) = (self.point(la), self.point(lb)) else { continue };
                let along = pb - pa;
                if along.len() <= 1e-9 {
                    continue;
                }
                let toward = on - pos;
                let off_the_line = toward.len() * along.angle_between(toward).det_sin();
                if gap < MAX_GAP && off_the_line <= crate::freeform_offset::OFFSET_TOLERANCE && on.x.is_finite() && on.y.is_finite() {
                    match moves.iter_mut().find(|(point, _, _)| *point == end) {
                        Some((_, best, best_gap)) if gap < *best_gap => {
                            *best = on;
                            *best_gap = gap;
                        }
                        Some(_) => {}
                        None => moves.push((end, on, gap)),
                    }
                }
            }
        }
        for (point, pos, _) in moves {
            if let Some(p) = self.points.get_mut(point) {
                p.pos = pos;
            }
        }
    }

    /// The output line's end that corresponds to source point `contact`.
    /// A line offset stores its start as the first point along the walk.
    fn offset_line_end(&self, output: usize, spur_id: &str, forward: bool, contact: usize) -> Option<usize> {
        let CurveKind::Line { a, b } = self.curves.get(output)?.kind else { return None };
        let CurveKind::Line { a: source_a, b: source_b } = self.curves.get(self.curve_index(spur_id)?)?.kind else { return None };
        let (walk_start, walk_end) = if forward { (source_a, source_b) } else { (source_b, source_a) };
        if contact == walk_start {
            Some(a)
        } else if contact == walk_end {
            Some(b)
        } else {
            None
        }
    }

    /// Curve indices of every offset made from `source`.
    fn offset_outputs_of(&self, source: &str) -> Vec<usize> {
        let mut out = Vec::new();
        for offset in &self.offsets {
            if offset.sources.iter().any(|(id, _)| id == source) {
                out.extend(offset.outputs.iter().filter_map(|id| self.curve_index(id)));
            }
        }
        for offset in &self.freeform_offsets {
            if offset.source == source
                && let Some(index) = self.curve_index(&offset.output)
            {
                out.push(index);
            }
        }
        for offset in &self.freeform_chain_offsets {
            if offset.sources.iter().any(|(id, _)| id == source) {
                out.extend(offset.outputs.iter().filter_map(|id| self.curve_index(id)));
            }
        }
        out
    }

    /// The nearest point of `curves` to `at`, and how far it is.
    fn closest_on_curves(&self, curves: &[usize], at: Vec2) -> Option<(f64, Vec2)> {
        let mut best: Option<(f64, Vec2)> = None;
        for curve in curves {
            for piece in self.exact_pieces(*curve) {
                let t = piece.closest_param(at);
                let p = piece.point_at(t);
                let d = at.dist(p);
                if !d.is_finite() || best.as_ref().is_some_and(|(bd, _)| d >= *bd) {
                    continue;
                }
                best = Some((d, p));
            }
        }
        best
    }

    fn refresh_analytic_offsets(&mut self) -> Result<(), SketchError> {
        // Each curve's first index, as `curve_index` finds it. Built when an offset first needs
        // it, and again after a convex offset, the only step here that adds or removes curves.
        let mut curve_at: Option<std::collections::HashMap<String, usize>> = None;
        for index in 0..self.offsets.len() {
            // A driven offset's points are unknowns of the solve, which keeps them one offset;
            // so are those of an offset with free ends or a dimension on its outputs.
            let pinned = !self.offset_is_solved(index);
            if pinned && self.refresh_convex_offset(index)? {
                curve_at = None;
                continue;
            }
            let offset = self.offsets.get(index).cloned().ok_or_else(|| SketchError::Invalid("missing offset chain".into()))?.of_its_curves();
            let count = offset.sources.len();
            if !(count..=2 * count).contains(&offset.outputs.len()) || count > 10_000 || !offset.distance.is_finite() {
                return Err(SketchError::Invalid("damaged offset chain".into()));
            }
            let bad = || SketchError::Invalid("an offset source vanished or changed shape".into());
            let at = &*curve_at.get_or_insert_with(|| {
                let mut map = std::collections::HashMap::new();
                for (i, curve) in self.curves.iter().enumerate() {
                    map.entry(curve.id.clone()).or_insert(i);
                }
                map
            });
            let find = |id: &str| at.get(id).copied();
            let mut pieces = Vec::new();
            let mut outline = Vec::new();
            // The point each source ends at, the way the chain runs.
            let mut ends_at = Vec::new();
            for (id, forward) in &offset.sources {
                let i = find(id).ok_or_else(bad)?;
                let kind = &self.curves.get(i).ok_or_else(bad)?.kind;
                if let CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } = *kind {
                    ends_at.push(if *forward { b } else { a });
                }
                let piece = match *kind {
                    CurveKind::Line { a, b } => {
                        let (a, b) = (self.point(a).ok_or_else(bad)?, self.point(b).ok_or_else(bad)?);
                        let (a, b) = if *forward { (a, b) } else { (b, a) };
                        outline.push((Shape::Line { a, b }, a, b, None));
                        let n = (b - a).normalized().ok_or_else(bad)?.perp() * offset.distance;
                        (Shape::Line { a: a + n, b: b + n }, a + n, b + n)
                    }
                    CurveKind::Arc { c, a, b } => {
                        let (c, a, b) = (self.point(c).ok_or_else(bad)?, self.point(a).ok_or_else(bad)?, self.point(b).ok_or_else(bad)?);
                        let start = (a - c).angle();
                        let sweep = ((b - c).angle() - start).rem_euclid(std::f64::consts::TAU);
                        outline.push((Shape::Round { c, r: c.dist(a), start, sweep }, a, b, Some(*forward)));
                        let r = cad_geom::sketch::arc_copy_radius(c.dist(a), *forward, offset.distance)
                            .ok_or_else(|| SketchError::Invalid("the offset collapses an arc".into()))?;
                        let a = c + (a - c).normalized().ok_or_else(bad)? * r;
                        let b = c + (b - c).normalized().ok_or_else(bad)? * r;
                        let (a, b) = if *forward { (a, b) } else { (b, a) };
                        (Shape::Round { c, r, start: 0.0, sweep: std::f64::consts::TAU }, a, b)
                    }
                    CurveKind::Circle { c, r } => {
                        let c = self.point(c).ok_or_else(bad)?;
                        // Solved for, the source can shrink to nothing too.
                        let gone = !pinned && r <= 1e-6;
                        let r = r - offset.distance;
                        if gone || r <= 1e-9 {
                            return Err(SketchError::Invalid("the offset collapses a circle".into()));
                        }
                        let out = offset.outputs.first().and_then(|id| find(id.as_str())).ok_or_else(bad)?;
                        if let Some(crate::Curve { kind: CurveKind::Circle { r: target, .. }, .. }) = self.curves.get_mut(out) {
                            *target = r;
                        } else {
                            return Err(bad());
                        }
                        let _ = c;
                        continue;
                    }
                    _ => return Err(bad()),
                };
                pieces.push(piece);
            }
            if pieces.is_empty() {
                continue;
            }
            // Which way a piece runs at `p`: a line along itself, an arc anticlockwise round its
            // centre when it follows its source forward.
            let along = |i: usize, piece: &(Shape, Vec2, Vec2), p: Vec2| match (&piece.0, outline.get(i).and_then(|o| o.3)) {
                (Shape::Line { a, b }, _) => *b - *a,
                (Shape::Round { c, .. }, Some(true)) => (p - *c).perp(),
                (Shape::Round { c, .. }, Some(false)) => (*c - p).perp(),
                _ => Vec2::new(0.0, 0.0),
            };
            let n = pieces.len();
            // A short line the offset left out when it was made, because the copies of the
            // pieces beside it met before its own copy started (#32535), is still drawn between
            // two sources that no longer touch. While it stays run over, the pieces beside it
            // meet at their crossing as they did. Once its copy has room (a smaller distance, a
            // longer line), that crossing lies outside the outline: the offset is refused rather
            // than drawn across the corner.
            for i in 0..if offset.closed { n } else { n.saturating_sub(1) } {
                let j = (i + 1) % n;
                let (Some(from), Some(to)) = (outline.get(i), outline.get(j)) else { continue };
                // Where source `i` ends and source `j` starts, the way the chain runs.
                let (e, s) = (if from.3 == Some(false) { from.1 } else { from.2 }, if to.3 == Some(false) { to.2 } else { to.1 });
                let near = |p: usize, q: Vec2| self.point(p).is_some_and(|at| at.dist(q) <= 1e-6);
                // An arc the distance used up was left out too (#11251): it has a copy again once
                // its radius is larger than the distance.
                let arc_has_room = e.dist(s) > 1e-6
                    && offset.left_out.iter().filter_map(|id| self.curves.get(find(id)?)).any(|curve| {
                        let CurveKind::Arc { c, a, b } = curve.kind else { return false };
                        let ccw = near(a, e) && near(b, s);
                        (ccw || (near(a, s) && near(b, e)))
                            && self.point(c).is_some_and(|c| cad_geom::sketch::arc_copy_radius(c.dist(e), ccw, offset.distance).is_some())
                    });
                if arc_has_room {
                    return Err(SketchError::Invalid(
                        "an arc this offset left out has room for a copy now: delete the offset and make it again to follow the whole outline".into(),
                    ));
                }
                let Some((ca, cb)) = cad_geom::sketch::line_copy(e, s, offset.distance) else { continue };
                let drawn = e.dist(s) > 1e-6
                    && self
                        .curves
                        .iter()
                        .any(|c| matches!(c.kind, CurveKind::Line { a, b } if (near(a, e) && near(b, s)) || (near(a, s) && near(b, e))));
                if !drawn {
                    continue;
                }
                let (Some(x), Some(y)) = (pieces.get(i), pieces.get(j)) else { continue };
                let copy = Shape::Line { a: ca, b: cb };
                let nearest =
                    |shape: &Shape, guess: Vec2| intersections(shape, &copy).into_iter().min_by(|p, q| p.dist(guess).total_cmp(&q.dist(guess)));
                if let (Some(ja), Some(jb)) = (nearest(&x.0, (x.2 + ca) * 0.5), nearest(&y.0, (y.1 + cb) * 0.5))
                    && cad_geom::sketch::runs_along(ja, jb, e, s, 1e-7)
                {
                    return Err(SketchError::Invalid(
                        "a short line this offset left out has room for a copy now: delete the offset and make it again to follow the whole outline"
                            .into(),
                    ));
                }
            }
            // The outputs past the sources' own are rounds (#8107): each an arc of the offset
            // distance about the point where two sources touch, where their copies move apart and
            // no longer meet, as the ends of a dog bone do drawn inside it. Keyed by the piece
            // before it.
            let mut rounds = std::collections::BTreeMap::new();
            for id in offset.outputs.iter().skip(count) {
                let curve = self.curves.get(find(id).ok_or_else(bad)?).ok_or_else(bad)?;
                let CurveKind::Arc { c, a, b } = curve.kind else { return Err(bad()) };
                let i = ends_at.iter().position(|end| *end == c).filter(|i| offset.closed || i + 1 < n).ok_or_else(bad)?;
                let touch = (outline.get(i).ok_or_else(bad)?.2, outline.get((i + 1) % n).ok_or_else(bad)?.1);
                if touch.0.dist(touch.1) > 1e-6 || rounds.insert(i, (self.point(c).ok_or_else(bad)?, a, b)).is_some() {
                    return Err(bad());
                }
            }
            // Where piece `i` ends and piece `j` starts: one point where they meet, or the two
            // ends of a round between them.
            let joint = |i: usize, j: usize| -> Result<(Vec2, Vec2), SketchError> {
                let (x, y) = (pieces.get(i).ok_or_else(bad)?, pieces.get(j).ok_or_else(bad)?);
                if rounds.contains_key(&i) {
                    return Ok((x.2, y.1));
                }
                if x.2.dist(y.1) < 1e-6 {
                    return Ok((x.2, x.2));
                }
                let guess = (x.2 + y.1) * 0.5;
                let mut found = intersections(&x.0, &y.0);
                if found.is_empty() {
                    // Copies of an almost tangent pair touch, and rounding can hide the touch (#37972).
                    found = touches_by_corner(&x.0, x.1, (x.2, y.1), &y.0, y.2, 1e-6);
                }
                found.sort_by(|a, b| a.dist(guess).total_cmp(&b.dist(guess)));
                // Where the sources touch, as two tangent arcs do at a dog bone's notch (#10984),
                // both crossings are as far from the corner and rounding chose one. The pieces
                // overlap there: they meet where both are cut short, not where both run on and
                // cross into a loop.
                let cut_short = |p: Vec2| (p - x.2).dot(along(i, x, x.2)) < 0.0 && (p - y.1).dot(along(j, y, y.1)) > 0.0;
                match found.as_slice() {
                    [p, q, ..] if (q.dist(guess) - p.dist(guess)).abs() <= 1e-9 * (1.0 + p.dist(*q)) && !cut_short(*p) && cut_short(*q) => {
                        Ok((*q, *q))
                    }
                    [p, ..] => Ok((*p, *p)),
                    [] => Err(SketchError::Invalid("the offset curves no longer meet".into())),
                }
            };
            let mut joints = vec![if offset.closed {
                joint(n - 1, 0)?
            } else {
                let p = pieces.first().ok_or_else(bad)?.1;
                (p, p)
            }];
            for i in 0..n.saturating_sub(1) {
                joints.push(joint(i, i + 1)?);
            }
            if !offset.closed {
                let p = pieces.last().ok_or_else(bad)?.2;
                joints.push((p, p));
            }
            let infinite = n > 1 && offset.sources.iter().all(|(id, _)| find(id).is_some_and(|i| self.is_infinite_line(i)));
            if infinite && offset.sources.iter().any(|(id, _)| self.runs_back(id)) {
                return Err(SketchError::Invalid(
                    "the offset it follows runs back past its corners: use a smaller distance or fewer instances".into(),
                ));
            }
            if infinite && !offset.closed {
                hold_open_ends(&pieces.iter().map(|p| p.2 - p.1).collect::<Vec<_>>(), &mut joints);
            }
            let after = |i: usize| if offset.closed { (i + 1) % n } else { i + 1 };
            // A round turns about its centre the way the copies run past it: clockwise for a
            // copy to the left, anticlockwise for one to the right.
            let ccw = offset.distance < 0.0;
            let round_at: Vec<Option<Vec2>> = (0..n).map(|i| rounds.get(&i).map(|r| r.0)).collect();
            if offset.closed
                && !infinite
                && !crosses_itself(&outline, true)
                && crosses_itself(&cut_to_joints(&pieces, &outline, &joints, &round_at, offset.distance), false)
            {
                return Err(SketchError::Invalid("the offset curves would cross".into()));
            }
            for (i, (_, a, b)) in &rounds {
                let (end, start) = *joints.get(after(*i)).ok_or_else(bad)?;
                for (pi, pos) in if ccw { [(*a, end), (*b, start)] } else { [(*a, start), (*b, end)] } {
                    if let Some(p) = self.points.get_mut(pi) {
                        p.pos = pos;
                        p.fixed = pinned;
                    }
                }
            }
            for (i, id) in offset.outputs.iter().take(count).enumerate() {
                let ci = find(id).ok_or_else(bad)?;
                let kind = self.curves.get(ci).ok_or_else(bad)?.kind.clone();
                let (pa, pb) = match kind {
                    CurveKind::Line { a, b } => (a, b),
                    CurveKind::Arc { a, b, .. } => {
                        if offset.sources.get(i).is_some_and(|x| x.1) {
                            (a, b)
                        } else {
                            (b, a)
                        }
                    }
                    _ => return Err(bad()),
                };
                // Test the actual extent. A constrained end can still be beyond the
                // corner when the end aligned with the source would have reached it.
                let shape = &pieces.get(i).ok_or_else(bad)?.0;
                let a =
                    if offset.has_free_ends() && i == 0 { shape.project(self.point(pa).ok_or_else(bad)?) } else { joints.get(i).ok_or_else(bad)?.1 };
                let b = if offset.has_free_ends() && i + 1 == count {
                    shape.project(self.point(pb).ok_or_else(bad)?)
                } else {
                    joints.get(after(i)).ok_or_else(bad)?.0
                };
                if let Shape::Line { a: p, b: q } = shape
                    && if infinite { a.dist(b) <= 1e-9 } else { (b - a).dot(*q - *p) <= 1e-9 }
                {
                    return Err(SketchError::Invalid("the offset curves would cross".into()));
                }
                // A corner of infinite lines can be far from both of them.
                if infinite && !(crate::model::in_range(a) && crate::model::in_range(b)) {
                    return Err(SketchError::Invalid("the offset puts a point outside the largest sketch".into()));
                }
                for (pi, pos) in [(pa, a), (pb, b)] {
                    if let Some(p) = self.points.get_mut(pi) {
                        p.pos = pos;
                        p.fixed = pinned;
                    }
                }
            }
        }
        Ok(())
    }
}

/// How far the open end of one of joined infinite lines stays from the corner at its other end
/// before it moves, in mm: nearer, the two points would define no line.
const END_ROOM: f64 = 1e-7;

/// Places the two open ends of joined infinite lines (#36431). Each stays where it is, straight
/// across from the end of its source, until the corner at the line's other end reaches it; from
/// there on it is as far past the corner as its source's two points are apart (`along`: each source
/// from its start to its end), so the line has two points at any distance. `joints` are where each
/// piece starts, then the chain's end.
pub fn hold_open_ends(along: &[Vec2], joints: &mut [(Vec2, Vec2)]) {
    let (Some(first), Some(last)) = (along.first(), along.last()) else { return };
    if along.len() < 2 || joints.len() != along.len() + 1 {
        return;
    }
    let at = |p: Vec2| [p.x, p.y, 0.0];
    let room = |from: Vec2, to: Vec2, along: Vec2| {
        solidcraft_kernel::affine::directed_unit(at(along)).map_or(0.0, |u| solidcraft_kernel::affine::distance_along(at(from), u, at(to)))
    };
    if let [start, (corner, _), ..] = joints
        && room(start.0, *corner, *first) <= END_ROOM
    {
        *start = (*corner - *first, *corner - *first);
    }
    if let [.., (_, corner), end] = joints
        && room(*corner, end.0, *last) <= END_ROOM
    {
        *end = (*corner + *last, *corner + *last);
    }
}

/// A piece of a closed outline: its shape, its two ends, and for an arc whether the chain follows
/// it forward.
type Outline = (Shape, Vec2, Vec2, Option<bool>);

/// The closed offset outline's pieces, each cut to its joints: a line between them, an arc
/// anticlockwise from one to the other the way its source runs (`outline`: anticlockwise when
/// followed forward). A joint is where one piece ends and the next starts; where they differ,
/// the round about `rounds[i]` after piece `i` joins them.
fn cut_to_joints(
    pieces: &[(Shape, Vec2, Vec2)],
    outline: &[Outline],
    joints: &[(Vec2, Vec2)],
    rounds: &[Option<Vec2>],
    distance: f64,
) -> Vec<Outline> {
    let arc = |c: Vec2, r: f64, a: Vec2, b: Vec2, ccw: bool| {
        let (from, to) = if ccw { (a, b) } else { (b, a) };
        let start = (from - c).angle();
        (Shape::Round { c, r, start, sweep: ((to - c).angle() - start).rem_euclid(std::f64::consts::TAU) }, a, b, Some(ccw))
    };
    let n = pieces.len();
    let mut cut = Vec::with_capacity(n);
    for i in 0..n {
        let (Some(piece), Some(source), Some(&(_, a)), Some(&(b, next))) = (pieces.get(i), outline.get(i), joints.get(i), joints.get((i + 1) % n))
        else {
            continue;
        };
        cut.push(match (piece, source.3) {
            ((Shape::Round { c, r, .. }, _, _), Some(ccw)) => arc(*c, *r, a, b, ccw),
            _ => (Shape::Line { a, b }, a, b, None),
        });
        if let Some(Some(c)) = rounds.get(i) {
            cut.push(arc(*c, distance.abs(), b, next, distance < 0.0));
        }
    }
    cut
}

/// Whether a closed outline of lines and arcs crosses itself away from the ends its pieces
/// share: two of its pieces cross, or two lines lie along each other. With `touching`, pieces
/// that aren't neighbours meeting at all count too (an outline split where it crosses itself
/// only touches itself there). A simple outline whose offset crosses itself is refused, not drawn
/// as a loop: an inward offset wider than a neck of the shape pinches it into two, which one
/// outline can't be (an outline that already crosses or touches itself, a figure eight, keeps
/// its crossing offset). Outlines of more than 1000 pieces aren't checked.
fn crosses_itself(outline: &[Outline], touching: bool) -> bool {
    let n = outline.len();
    if !(2..=1000).contains(&n) {
        return false;
    }
    // Tolerances from the outline's own size, plus the coordinates' rounding.
    let ends = || outline.iter().flat_map(|(_, a, b, _)| [*a, *b]);
    let (lo, hi) = ends().fold((Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN)), |(lo, hi), p| {
        (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
    });
    let reach = ends().fold(0.0f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
    let extent = (hi.x - lo.x).max(hi.y - lo.y).max(1e-9);
    let tol = 1e-9 * extent + 1e-12 * reach;
    let near = 1e-6 * extent + 1e-12 * reach;
    let bounds = |s: &Shape| match *s {
        Shape::Line { a, b } => (a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)),
        Shape::Round { c, r, .. } => (c.x - r, c.y - r, c.x + r, c.y + r),
    };
    // Only pairs whose boxes can overlap in x are visited, found by a sweep over the boxes sorted
    // by their left side with the very test below, so it only skips pairs that test would skip.
    // Boxes that aren't finite fall back to every pair.
    let mut boxes: Vec<_> = outline.iter().enumerate().map(|(i, o)| (bounds(&o.0), i)).collect();
    let finite = tol.is_finite() && boxes.iter().all(|(b, _)| [b.0, b.1, b.2, b.3].iter().all(|v| v.is_finite()) && b.0 <= b.2 && b.1 <= b.3);
    let mut partners: Vec<Vec<usize>> = (0..n).map(|i| if finite { Vec::new() } else { (i + 1..n).collect() }).collect();
    if finite {
        boxes.sort_by(|p, q| p.0.0.total_cmp(&q.0.0).then(p.1.cmp(&q.1)));
        for (k, (a, i)) in boxes.iter().enumerate() {
            for (_, j) in boxes.iter().skip(k + 1).take_while(|(b, _)| a.2 >= b.0 - tol) {
                if let Some(v) = partners.get_mut(*i.min(j)) {
                    v.push(*i.max(j));
                }
            }
        }
        partners.iter_mut().for_each(|v| v.sort_unstable());
    }
    #[cfg(test)]
    offset_crossing_tests::PAIRS.with(|c| c.set(c.get() + partners.iter().map(Vec::len).sum::<usize>()));
    for i in 0..n {
        for j in partners.get(i).into_iter().flatten().copied() {
            let (Some(x), Some(y)) = (outline.get(i), outline.get(j)) else { continue };
            let (bx, by) = (bounds(&x.0), bounds(&y.0));
            if bx.2 < by.0 - tol || by.2 < bx.0 - tol || bx.3 < by.1 - tol || by.3 < bx.1 - tol {
                continue;
            }
            #[cfg(test)]
            offset_crossing_tests::BOXED.with(|c| c.set(c.get() + 1));
            let neighbours = j == i + 1 || (i == 0 && j == n - 1);
            // Neighbours meet at their shared end, where a tangent pair's crossings are rounding
            // noise.
            let shared: Vec<Vec2> = [x.1, x.2].into_iter().filter(|p| p.dist(y.1).min(p.dist(y.2)) <= tol).collect();
            let on = |piece: &Outline, p: Vec2, with_ends: bool| {
                piece.0.param_on(p, tol).is_some() || (with_ends && (piece.1.dist(p) <= tol || piece.2.dist(p) <= tol))
            };
            let with_ends = touching && !neighbours;
            if with_ends && !shared.is_empty() {
                return true;
            }
            if intersections(&x.0, &y.0)
                .into_iter()
                .any(|p| on(x, p, with_ends) && on(y, p, with_ends) && (with_ends || shared.iter().all(|s| s.dist(p) > near)))
            {
                return true;
            }
            // Two lines along one another: no crossing point, but they overlap.
            if let (Shape::Line { a, b }, Shape::Line { a: c, b: d }) = (x.0, y.0)
                && let Some(u) = (b - a).normalized()
            {
                let off = |p: Vec2| ((p - a).x * u.y - (p - a).y * u.x).abs();
                let along = |p: Vec2| (p - a).dot(u);
                let (s0, s1) = (along(c).min(along(d)), along(c).max(along(d)));
                if off(c) <= tol && off(d) <= tol && s1.min(a.dist(b)) - s0.max(0.0) > near {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
#[path = "offset_crossing_tests.rs"]
mod offset_crossing_tests;
