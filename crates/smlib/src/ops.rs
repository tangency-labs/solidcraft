//! SMLib's modelling operations: booleans, fillet, chamfer, shell, offset faces and thicken.
//! Each returns a new body
//! and leaves its inputs unchanged.
//!
//! Edges and faces are chosen by points, never by SMLib's internal order: each point selects the
//! edge (face) nearest to it, which must lie within `tolerance` of it and be nearer than any other
//! by more than the body's modelling tolerance ([`Error::NoMatch`], [`Error::Ambiguous`]).

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use crate::trace::{self, PickKind};
use crate::{Brep, Error, Result, core};

/// How [`Brep::boolean`] combines two bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOp {
    Union,
    /// The first body minus the second.
    Subtract,
    Intersect,
}

impl BooleanOp {
    /// The operation's name in a trace ([`crate::trace`]).
    pub fn word(self) -> &'static str {
        match self {
            BooleanOp::Union => "union",
            BooleanOp::Subtract => "subtract",
            BooleanOp::Intersect => "intersect",
        }
    }
}

/// What [`Brep::blend`] makes of each selected edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// A circular cross-section at a constant radius ([`Brep::fillet`]).
    Round,
    /// A curvature-continuous (G2) cross-section between the contact lines of the round of
    /// that radius.
    Curvature,
    /// A circular cross-section of constant width from contact line to contact line: the size
    /// is that width.
    Chord,
    /// An equal-distance chamfer ([`Brep::chamfer`]): the size is the setback along each face.
    Chamfer,
}

impl Blend {
    /// The section's name in a trace ([`crate::trace`]).
    pub fn word(self) -> &'static str {
        match self {
            Blend::Round => "round",
            Blend::Curvature => "curvature",
            Blend::Chord => "chord",
            Blend::Chamfer => "chamfer",
        }
    }
}

/// What a lone constant round bigger than a face beside its edge does at that face's far edge
/// (#30466), for every blend made on this thread while an [`OverflowScope`] is held: with none
/// held, [`Overflow::RollPast`], as blends were built before the choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overflow {
    /// The round keeps the far edge: the ball stays tangent to the other face and passes
    /// through the edge.
    KeepEdges,
    /// The round rolls past the far edge on the face continued and is trimmed at its crease
    /// with the face beyond, swallowing the edge.
    #[default]
    RollPast,
    /// As [`Overflow::KeepEdges`], and a concave round whose contact line leaves its face partway
    /// across a sharp edge and comes back across it rolls on that edge between the two, or up to
    /// the point where its face closes at the end of the picked edges
    /// ([`solidcore_ops::EdgeOverflow::RideEdges`], #16948).
    RideEdges,
}

thread_local! {
    static OVERFLOW: std::cell::Cell<Overflow> = const { std::cell::Cell::new(Overflow::RollPast) };
}

/// The [`Overflow`] this thread's blends take until it is dropped, when the one before it is
/// back ([`overflow_scope`]).
#[must_use = "the overflow holds only while the scope is kept"]
#[derive(Debug)]
pub struct OverflowScope {
    before: Overflow,
    overflow: Overflow,
    worker_kept: AtomicBool,
    worker_left_ride: AtomicBool,
    worker_cut_past: AtomicBool,
    worker_rolled_past: AtomicBool,
    /// [`solidcore_ops::edges_kept`] when the scope was made.
    kept_at: u64,
    /// [`solidcore_ops::edge_rides_left`] when the scope was made.
    rides_at: u64,
    /// [`solidcore_ops::chamfers_cut_past`] when the scope was made.
    cut_at: u64,
    /// [`solidcore_ops::rounds_rolled_past`] when the scope was made.
    rolled_at: u64,
}

impl OverflowScope {
    /// What `build` gives on a worker thread, whose blends take this scope's overflow meanwhile.
    /// What they did counts as done in this scope, also where one of them was refused.
    pub fn on_worker<T>(&self, build: impl FnOnce() -> T) -> T {
        let scope = overflow_scope(self.overflow);
        let result = build();
        for (seen, noted) in [
            (scope.kept_edges(), &self.worker_kept),
            (scope.left_a_ride(), &self.worker_left_ride),
            (scope.cut_past(), &self.worker_cut_past),
            (scope.rolled_past(), &self.worker_rolled_past),
        ] {
            if seen {
                noted.store(true, Ordering::Relaxed);
            }
        }
        result
    }

    /// Whether a blend made on this thread or on a worker ([`Self::on_worker`]) since the scope was made kept edges
    /// ([`solidcore_ops::edges_kept`]). Where none did, every blend made meanwhile ran as it runs
    /// with [`Overflow::RollPast`]: [`Overflow::KeepEdges`] changed nothing.
    #[must_use]
    pub fn kept_edges(&self) -> bool {
        self.worker_kept.load(Ordering::Relaxed) || solidcore_ops::edges_kept() != self.kept_at
    }

    /// Whether a round made here or on a worker since the scope was made was judged as running off
    /// its face where [`Overflow::RideEdges`] may roll it on an edge
    /// ([`solidcore_ops::edge_rides_left`]). Where none was, asking for it changes nothing.
    #[must_use]
    pub fn left_a_ride(&self) -> bool {
        self.worker_left_ride.load(Ordering::Relaxed) || solidcore_ops::edge_rides_left() != self.rides_at
    }

    /// Whether a chamfer made here or on a worker since the scope was made was to keep edges, was
    /// wider than a face beside its edge and cut past that face's far edge all the same
    /// ([`solidcore_ops::chamfers_cut_past`]).
    #[must_use]
    pub fn cut_past(&self) -> bool {
        self.worker_cut_past.load(Ordering::Relaxed) || solidcore_ops::chamfers_cut_past() != self.cut_at
    }

    /// Whether a lone round made here or on a worker since the scope was made was to keep edges and
    /// rolled past a far edge of its faces all the same ([`solidcore_ops::rounds_rolled_past`]).
    #[must_use]
    pub fn rolled_past(&self) -> bool {
        self.worker_rolled_past.load(Ordering::Relaxed) || solidcore_ops::rounds_rolled_past() != self.rolled_at
    }
}

impl Drop for OverflowScope {
    fn drop(&mut self) {
        OVERFLOW.with(|o| o.set(self.before));
    }
}

/// This thread's blends take `overflow` until the returned scope is dropped.
pub fn overflow_scope(overflow: Overflow) -> OverflowScope {
    OverflowScope {
        before: OVERFLOW.with(|o| o.replace(overflow)),
        overflow,
        worker_kept: AtomicBool::new(false),
        worker_left_ride: AtomicBool::new(false),
        worker_cut_past: AtomicBool::new(false),
        worker_rolled_past: AtomicBool::new(false),
        kept_at: solidcore_ops::edges_kept(),
        rides_at: solidcore_ops::edge_rides_left(),
        cut_at: solidcore_ops::chamfers_cut_past(),
        rolled_at: solidcore_ops::rounds_rolled_past(),
    }
}

/// The [`Overflow`] this thread's blends take now.
#[must_use]
pub fn overflow() -> Overflow {
    OVERFLOW.with(std::cell::Cell::get)
}

thread_local! {
    static PAIRED_RISER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// This thread's blends build only a pair of rounds that consumes a riser
/// ([`solidcore_ops::BlendOptions::paired_riser`]) until it is dropped ([`paired_riser_scope`]).
#[must_use = "only a paired riser is built while the scope is kept"]
#[derive(Debug)]
pub struct PairedRiserScope {
    before: bool,
}

impl Drop for PairedRiserScope {
    fn drop(&mut self) {
        PAIRED_RISER.with(|p| p.set(self.before));
    }
}

/// This thread's blends build only a pair of rounds that consumes a riser until the returned
/// scope is dropped.
pub fn paired_riser_scope() -> PairedRiserScope {
    PairedRiserScope { before: PAIRED_RISER.with(|p| p.replace(true)) }
}

/// Whether a [`PairedRiserScope`] is held on this thread.
#[must_use]
pub fn paired_riser() -> bool {
    PAIRED_RISER.with(std::cell::Cell::get)
}

thread_local! {
    static SPLIT_INSIDE_ENDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// This thread's blends may end a round on an inside edge on both faces that meet at the edge's end
/// ([`solidcore_ops::BlendOptions::inside_ends`]) until it is dropped ([`split_inside_ends_scope`]).
#[must_use = "such an end is split only while the scope is kept"]
#[derive(Debug)]
pub struct SplitInsideEndsScope {
    before: bool,
}

impl Drop for SplitInsideEndsScope {
    fn drop(&mut self) {
        SPLIT_INSIDE_ENDS.with(|s| s.set(self.before));
    }
}

/// This thread's blends may end a round on an inside edge on both faces that meet at the edge's
/// end, where it is refused on one of them, until the returned scope is dropped.
pub fn split_inside_ends_scope() -> SplitInsideEndsScope {
    SplitInsideEndsScope { before: SPLIT_INSIDE_ENDS.with(|s| s.replace(true)) }
}

/// Whether a [`SplitInsideEndsScope`] is held on this thread.
#[must_use]
pub fn split_inside_ends() -> bool {
    SPLIT_INSIDE_ENDS.with(std::cell::Cell::get)
}

/// How equal chamfers close a corner where every edge meeting it is chamfered (#14244), for every
/// chamfer made on this thread while a [`ChamferCornerScope`] is held: with none held,
/// [`ChamferCorner::Mitre`], as chamfers were built before the choice
/// (solidcore-ops' `ChamferCorner`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChamferCorner {
    /// The chamfer faces run on until they meet in a point.
    #[default]
    Mitre,
    /// The corner is cut off by a flat face through the points where the chamfers' edges cross.
    Facet,
}

thread_local! {
    static CHAMFER_CORNER: std::cell::Cell<ChamferCorner> = const { std::cell::Cell::new(ChamferCorner::Mitre) };
}

/// The [`ChamferCorner`] this thread's chamfers take until it is dropped, when the one before it
/// is back ([`chamfer_corner_scope`]).
#[must_use = "the corner type holds only while the scope is kept"]
#[derive(Debug)]
pub struct ChamferCornerScope {
    before: ChamferCorner,
    // Not `Send`: dropped on another thread, it would restore that thread's corner type and
    // leave this one's as the scope set it.
    _this_thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl Drop for ChamferCornerScope {
    fn drop(&mut self) {
        CHAMFER_CORNER.with(|c| c.set(self.before));
    }
}

/// This thread's chamfers close their corners as `corner` says until the returned scope is
/// dropped.
pub fn chamfer_corner_scope(corner: ChamferCorner) -> ChamferCornerScope {
    ChamferCornerScope { before: CHAMFER_CORNER.with(|c| c.replace(corner)), _this_thread: std::marker::PhantomData }
}

/// The [`ChamferCorner`] this thread's chamfers take now.
#[must_use]
pub fn chamfer_corner() -> ChamferCorner {
    CHAMFER_CORNER.with(std::cell::Cell::get)
}

/// How two rounds turn where they meet at a sharp side edge on a face they share (the rounds along
/// a boss's base, at its upright edges): the turn of [`Brep::blend_dropping`]'s rounds.
/// [`Turn::Swept`] is for [`Blend::Round`] only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    /// The rounds run on to where they cross and meet in a mitre, the plane section of the two.
    #[default]
    Mitre,
    /// The rounds end on their sections at the side edge, and the corner's face is that section
    /// revolved about the side edge, an exact torus tangent to both rounds. A corner where this
    /// is not built is [`Error::TurnRefused`].
    Swept,
    /// Each turn [`Turn::Swept`] where it is built and [`Turn::Mitre`] where it is not, decided
    /// per corner before anything is built: never refused where a mitre is made. Chamfers are
    /// mitred.
    Auto,
    /// Every turn [`Turn::Mitre`], and [`Turn::Auto`]'s turns only where that blend does not
    /// build (solidcore-ops' `Turn::MitreFirst`).
    MitreFirst,
}

impl Turn {
    /// The turn's name in a trace ([`crate::trace`]).
    pub fn word(self) -> &'static str {
        match self {
            Turn::Mitre => "mitre",
            Turn::Swept => "swept",
            Turn::Auto => "auto",
            Turn::MitreFirst => "mitre_first",
        }
    }
}

/// Per-edge turn rule for [`Brep::blend_dropping_turns`]: at a two-round sharp-side-edge Turn
/// corner, whichever blended edge carries the highest `group` chooses how the corner turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeTurn {
    /// How turns owned by this edge's group close.
    pub turn: Turn,
    /// Chronological precedence group (higher wins where two groups meet at one Turn corner).
    pub group: u32,
}

/// The second side of [`Brep::chamfer_sides`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChamferSecond {
    /// The setback along the other face.
    Distance(f64),
    /// The angle (radians) the chamfer makes with the first face.
    Angle(f64),
}

/// Most bodies [`Brep::union_all`] takes.
pub const MAX_UNION_BREPS: usize = 100_000;

/// Most points one selection may hold.
pub const MAX_POINTS: usize = 4096;

/// A resolved face in the body's native face list, and the point and reach that selected it.
/// Keeping the resolved index avoids picking a different piece at a shared edge.
#[derive(Clone, Copy, Debug)]
pub struct PickedFace {
    pub index: usize,
    pub at: [f64; 3],
    pub tolerance: f64,
}

/// One edge round an opened corner's hole ([`Brep::blend_setback_open`]): its index in the
/// sheet's edge order, the face beside it in its face order, and whether that face, run
/// counter-clockwise about its outward normal, runs the edge from its start vertex to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoleEdge {
    pub edge: usize,
    pub face: usize,
    pub forward: bool,
}

/// The edges round an opened corner's hole, in order: each starts where the one before it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hole {
    pub edges: Vec<HoleEdge>,
}

impl Brep {
    /// `self` and `other` combined by `op`: `None` when the result is empty (disjoint bodies
    /// intersected, a body subtracted by one that encloses it). Several separate solids come back
    /// as one body, counted by [`Brep::solid_count`]. Tagged operands ([`Brep::tagged`]) give a
    /// result whose [`Brep::history`] says where each face and edge came from.
    pub fn boolean(&self, other: &Brep, op: BooleanOp) -> Result<Option<Brep>> {
        let r = core::boolean::boolean(self.core(), other.core(), op).map(|r| r.map(Brep::made_core));
        trace::maybe("boolean", &[self, other], &r, || json!({"op": op.word()}));
        r
    }

    /// [`Brep::boolean`] of `self` tagged as operand 0 and `other` as operand 1
    /// ([`Brep::tagged`]), the result's [`Brep::history`] naming them: the same result as
    /// `self.tagged(0)?.boolean(&other.tagged(1)?, op)`, with one copy of each operand fewer.
    pub fn boolean_tagged(&self, other: &Brep, op: BooleanOp) -> Result<Option<Brep>> {
        let r = core::boolean::boolean_tagged(self.core(), other.core(), op).map(|r| r.map(Brep::made_core));
        trace::maybe("boolean_tagged", &[self, other], &r, || json!({"op": op.word()}));
        r
    }

    /// The first of `points` that shows `result` is not `self` and `other` combined by `op` (`None`:
    /// the result is empty), as [`solidcore_ops::boolean::refuting_point`] finds it.
    pub fn refuting_point(&self, other: &Brep, op: BooleanOp, result: Option<&Brep>, points: &[[f64; 3]], reach: f64) -> Result<Option<[f64; 3]>> {
        core::boolean::refuting_point(self.core(), other.core(), op, result.map(Brep::core), points, reach)
    }

    /// Whether every one of `points` shows that `result` is `self` and `other` combined by `op` there,
    /// as [`solidcore_ops::boolean::right_at_every_point`] tells it.
    pub fn right_at_every_point(&self, other: &Brep, op: BooleanOp, result: Option<&Brep>, points: &[[f64; 3]]) -> Result<bool> {
        core::boolean::right_at_every_point(self.core(), other.core(), op, result.map(Brep::core), points)
    }

    /// [`Brep::boolean_tagged`] of operands each either read (`Ok`) or handed over by the caller,
    /// who never reads it again (`Err`): a handed-over operand is tagged itself rather than a copy
    /// of it, so the boolean skips that copy, and its result is the one [`Brep::boolean_tagged`]
    /// gives. While a trace or a failure dump folder needs the operands as they came in, every
    /// operand is read, as by [`Brep::boolean_tagged`].
    pub fn boolean_tagged_owned(a: std::result::Result<&Brep, Brep>, b: std::result::Result<&Brep, Brep>, op: BooleanOp) -> Result<Option<Brep>> {
        if trace::on() || core::dump::dumping() {
            let a = match &a {
                Ok(x) => *x,
                Err(x) => x,
            };
            let b = match &b {
                Ok(x) => *x,
                Err(x) => x,
            };
            return a.boolean_tagged(b, op);
        }
        let a = a.map(Brep::core).map_err(|x| x.body);
        let b = b.map(Brep::core).map_err(|x| x.body);
        core::boolean::boolean_tagged_owned(a, b, op).map(|r| r.map(Brep::made_core))
    }

    /// The union of `breps` in one call: they are unioned pairwise, level by level, so none takes
    /// part in more than about log2(n) unions. The result is as [`Brep::boolean`]'s; operands
    /// tagged each with its own number ([`Brep::tagged`]) give a result whose [`Brep::history`]
    /// names them. At least one body and at most [`MAX_UNION_BREPS`].
    pub fn union_all(breps: &[&Brep]) -> Result<Brep> {
        if breps.is_empty() || breps.len() > MAX_UNION_BREPS {
            return Err(Error::Argument);
        }
        let bodies: Vec<&core::Body> = breps.iter().map(|b| b.core()).collect();
        let r = core::boolean::union_all(&bodies).map(Brep::made_core);
        trace::made("union_all", breps, &r, || json!({}));
        r
    }

    /// [`Brep::union_all`] of `breps` each tagged as its own operand, in order ([`Brep::tagged`]):
    /// the same result as the union of `breps[i].tagged(i)`, with one copy of each operand fewer.
    /// At least one body and at most [`MAX_UNION_BREPS`].
    pub fn union_all_tagged(breps: &[&Brep]) -> Result<Brep> {
        if breps.is_empty() || breps.len() > MAX_UNION_BREPS {
            return Err(Error::Argument);
        }
        let bodies: Vec<&core::Body> = breps.iter().map(|b| b.core()).collect();
        let r = core::boolean::union_all_tagged(&bodies).map(Brep::made_core);
        trace::made("union_all_tagged", breps, &r, || json!({}));
        r
    }

    /// `self` and `other`, sheets of planar faces on one plane ([`Brep::planar_faces`]), combined
    /// as regions of that plane by `op`: `None` when the result is empty. The result's edges are
    /// the inputs' own curves, split where they cross.
    pub fn boolean2d(&self, other: &Brep, op: BooleanOp) -> Result<Option<Brep>> {
        let r = core::boolean::boolean2d(self.core(), other.core(), op).map(|r| r.map(Brep::made_core));
        trace::maybe("boolean2d", &[self, other], &r, || json!({"op": op.word()}));
        r
    }

    /// `self` with each face `tool` meets cut along the intersection, the pieces kept as faces of
    /// one body: `None` when the tool cuts no face. Tagged operands give the pieces' history
    /// (each piece is a split of the face it was cut from).
    pub fn imprint(&self, tool: &Brep) -> Result<Option<Brep>> {
        let r = core::boolean::imprint(self.core(), tool.core()).map(|r| r.map(Brep::made_core));
        trace::maybe("imprint", &[self, tool], &r, || json!({}));
        r
    }

    /// [`Brep::imprint`], `None` only when the imprint placed nothing on `self`: an edge placed
    /// inside a face without cutting it (an intersection curve that ends inside the face) counts,
    /// where [`Brep::imprint`] gives `None` for it as it cuts no face.
    pub fn imprint_edges(&self, tool: &Brep) -> Result<Option<Brep>> {
        let r = core::boolean::imprint_edges(self.core(), tool.core()).map(|r| r.map(Brep::made_core));
        trace::maybe("imprint_edges", &[self, tool], &r, || json!({}));
        r
    }

    /// The number of separate solid regions (voids not counted).
    pub fn solid_count(&self) -> Result<usize> {
        crate::core::solid_count(self.core())
    }

    /// The edges nearest to `edges` (each within `tolerance`), exactly those, rounded
    /// at `radius`.
    pub fn fillet(&self, edges: &[[f64; 3]], tolerance: f64, radius: f64) -> Result<Brep> {
        let r = self.core_blend(Blend::Round, edges, &[radius], tolerance, &[], &[], core::blend::Corners::Filled);
        trace::made("fillet", &[self], &r, || json!({"edges": trace::picks(self, PickKind::Edge, edges, tolerance), "radius": radius}));
        r
    }

    /// The edges nearest to `edges` (each within `tolerance`), exactly those, cut by
    /// an equal-distance chamfer `distance` back along each face (measured at each edge's
    /// midpoint), with bevelled corners.
    pub fn chamfer(&self, edges: &[[f64; 3]], tolerance: f64, distance: f64) -> Result<Brep> {
        let r = self.core_blend(Blend::Chamfer, edges, &[distance], tolerance, &[], &[], core::blend::Corners::Filled);
        trace::made("chamfer", &[self], &r, || json!({"edges": trace::picks(self, PickKind::Edge, edges, tolerance), "distance": distance}));
        r
    }

    /// The edges nearest to `edges` (each within `tolerance`), exactly those, blended
    /// as `kind`, edge i at `sizes[i]`.
    pub fn blend(&self, kind: Blend, edges: &[[f64; 3]], sizes: &[f64], tolerance: f64) -> Result<Brep> {
        if edges.len() > MAX_POINTS || edges.is_empty() || sizes.len() != edges.len() {
            return Err(Error::Argument);
        }
        let r = self.core_blend(kind, edges, sizes, tolerance, &[], &[], core::blend::Corners::Filled);
        trace::made(
            "blend",
            &[self],
            &r,
            || json!({"kind": kind.word(), "edges": trace::picks(self, PickKind::Edge, edges, tolerance), "sizes": sizes}),
        );
        r
    }

    /// [`Brep::blend`], with whether each point picked an edge that a larger round, overflowing
    /// its faces, removed whole: that edge is gone and not rounded (SMLib rounds the edges whose
    /// blends overflow first, then what is left of the others). Two rounds turn at a side edge as
    /// `turn` says; [`Turn::Swept`] is for [`Blend::Round`] only ([`Error::Argument`] otherwise).
    pub fn blend_dropping(&self, kind: Blend, turn: Turn, edges: &[[f64; 3]], sizes: &[f64], tolerance: f64) -> Result<(Brep, Vec<bool>)> {
        if edges.len() > MAX_POINTS || edges.is_empty() || sizes.len() != edges.len() {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_dropping(self.core(), kind, turn, edges, sizes, tolerance).map(|(b, d)| (Brep::made_core(b), d));
        trace::call(
            "blend_dropping",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || json!({"kind": kind.word(), "turn": turn.word(), "edges": trace::picks(self, PickKind::Edge, edges, tolerance), "sizes": sizes}),
        );
        r
    }

    /// [`Brep::blend_dropping`] with per-edge turn overrides ([`EdgeTurn`]), one per entry of
    /// `edges` (or empty to use `turn` for every edge).
    pub fn blend_dropping_turns(
        &self,
        kind: Blend,
        turn: Turn,
        edge_turns: &[EdgeTurn],
        edges: &[[f64; 3]],
        sizes: &[f64],
        tolerance: f64,
    ) -> Result<(Brep, Vec<bool>)> {
        if edges.len() > MAX_POINTS || edges.is_empty() || sizes.len() != edges.len() || !(edge_turns.is_empty() || edge_turns.len() == edges.len()) {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_dropping_turns(self.core(), kind, turn, edge_turns, edges, sizes, tolerance).map(|(b, d)| (Brep::made_core(b), d));
        trace::call(
            "blend_dropping_turns",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || {
                let turns: Vec<(&str, u32)> = edge_turns.iter().map(|t| (t.turn.word(), t.group)).collect();
                json!({"kind": kind.word(), "turn": turn.word(), "edge_turns": turns,
                    "edges": trace::picks(self, PickKind::Edge, edges, tolerance), "sizes": sizes})
            },
        );
        r
    }

    /// [`Brep::blend_dropping_turns`] taking edge indices directly in SMLib's edge order instead of
    /// picking them by 3D proximity.
    pub fn blend_dropping_turns_edges(
        &self,
        kind: Blend,
        turn: Turn,
        edge_turns: &[EdgeTurn],
        edges: &[usize],
        sizes: &[f64],
    ) -> Result<(Brep, Vec<bool>)> {
        if edges.len() > MAX_POINTS || edges.is_empty() || sizes.len() != edges.len() || !(edge_turns.is_empty() || edge_turns.len() == edges.len()) {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_dropping_turns_edges(self.core(), kind, turn, edge_turns, edges, sizes).map(|(b, d)| (Brep::made_core(b), d));
        trace::call(
            "blend_dropping_turns",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || {
                let turns: Vec<(&str, u32)> = edge_turns.iter().map(|t| (t.turn.word(), t.group)).collect();
                json!({"kind": kind.word(), "turn": turn.word(), "edge_turns": turns, "edges": traced_edge_indices(edges), "sizes": sizes})
            },
        );
        r
    }

    /// [`Brep::blend_dropping`] as a caller's last try (solidcore#3466): a blend refused as running
    /// into an open run of walls square to its face, that its edge runs into at its end, built
    /// cut off by those walls carried on (`solidcore_ops::BlendOptions::square_wall_runs`).
    pub fn blend_dropping_into_square_walls(
        &self,
        kind: Blend,
        turn: Turn,
        edges: &[[f64; 3]],
        sizes: &[f64],
        tolerance: f64,
    ) -> Result<(Brep, Vec<bool>)> {
        if edges.len() > MAX_POINTS || edges.is_empty() || sizes.len() != edges.len() {
            return Err(Error::Argument);
        }
        let r =
            core::blend::blend_dropping_into_square_walls(self.core(), kind, turn, core::blend::Edges::Nearest { points: edges, tolerance }, sizes)
                .map(|(b, d)| (Brep::made_core(b), d));
        trace::call(
            "blend_dropping_into_square_walls",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || json!({"kind": kind.word(), "turn": turn.word(), "edges": trace::picks(self, PickKind::Edge, edges, tolerance), "sizes": sizes}),
        );
        r
    }

    /// [`Brep::blend_dropping_into_square_walls`] taking edge indices directly in SMLib's edge
    /// order instead of picking them by 3D proximity.
    pub fn blend_dropping_edges_into_square_walls(&self, kind: Blend, turn: Turn, edges: &[usize], sizes: &[f64]) -> Result<(Brep, Vec<bool>)> {
        if edges.len() > MAX_POINTS || edges.is_empty() || sizes.len() != edges.len() {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_dropping_into_square_walls(self.core(), kind, turn, core::blend::Edges::Native(edges), sizes)
            .map(|(b, d)| (Brep::made_core(b), d));
        trace::call(
            "blend_dropping_into_square_walls",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || json!({"kind": kind.word(), "turn": turn.word(), "edges": traced_edge_indices(edges), "sizes": sizes}),
        );
        r
    }

    /// [`Brep::blend_dropping`] taking edge indices directly in SMLib's edge order instead of
    /// picking them by 3D proximity.
    pub fn blend_dropping_edges(&self, kind: Blend, turn: Turn, edges: &[usize], sizes: &[f64]) -> Result<(Brep, Vec<bool>)> {
        if edges.len() > MAX_POINTS || edges.is_empty() || sizes.len() != edges.len() {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_dropping_edges(self.core(), kind, turn, edges, sizes).map(|(b, d)| (Brep::made_core(b), d));
        trace::call(
            "blend_dropping",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || json!({"kind": kind.word(), "turn": turn.word(), "edges": traced_edge_indices(edges), "sizes": sizes}),
        );
        r
    }

    /// [`Brep::blend`] with corner setbacks: each of `corners` picks the vertex nearest it
    /// (within `tolerance`), a corner where every edge is blended, and that corner's patch starts
    /// `setbacks[j]` along each of its edges from the vertex (one distance per corner, as SMLib
    /// keeps it). A corner SMLib builds no setback on (some edge there not blended, a chamfer) is
    /// [`Error::Unsupported`]; a setback as long as an edge there, [`Error::NoRoom`].
    pub fn blend_setback(
        &self,
        kind: Blend,
        edges: &[[f64; 3]],
        sizes: &[f64],
        corners: &[[f64; 3]],
        setbacks: &[f64],
        tolerance: f64,
    ) -> Result<Brep> {
        if edges.len() > MAX_POINTS
            || edges.is_empty()
            || sizes.len() != edges.len()
            || corners.is_empty()
            || corners.len() > MAX_POINTS
            || setbacks.len() != corners.len()
        {
            return Err(Error::Argument);
        }
        let r = self.core_blend(kind, edges, sizes, tolerance, corners, setbacks, core::blend::Corners::Filled);
        trace::made("blend_setback", &[self], &r, || {
            json!({"kind": kind.word(), "edges": trace::picks(self, PickKind::Edge, edges, tolerance), "sizes": sizes,
                "corners": trace::picks(self, PickKind::Vertex, corners, tolerance), "setbacks": setbacks})
        });
        r
    }

    /// [`Brep::blend_setback`] taking edge indices directly in SMLib's edge order instead of
    /// picking edges by 3D proximity.
    pub fn blend_setback_edges(
        &self,
        kind: Blend,
        edges: &[usize],
        sizes: &[f64],
        corners: &[[f64; 3]],
        setbacks: &[f64],
        tolerance: f64,
    ) -> Result<Brep> {
        if edges.len() > MAX_POINTS
            || edges.is_empty()
            || sizes.len() != edges.len()
            || corners.is_empty()
            || corners.len() > MAX_POINTS
            || setbacks.len() != corners.len()
        {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_edges(self.core(), kind, edges, sizes, corners, setbacks, tolerance, core::blend::Corners::Filled)
            .map(Brep::made_core);
        trace::made("blend_setback", &[self], &r, || {
            json!({"kind": kind.word(), "edges": traced_edge_indices(edges), "sizes": sizes,
                "corners": trace::picks(self, PickKind::Vertex, corners, tolerance), "setbacks": setbacks})
        });
        r
    }

    /// [`Brep::blend_setback`] with each set-back corner left open: SMLib's patch between the
    /// corner's setback sections is removed, so the result is a sheet whose only free edges are
    /// the holes', one [`Hole`] per corner in `corners`' order (a vertex picked twice gives its
    /// hole twice). A corner whose patch SMLib does not build as a disc of faces of its own is
    /// [`Error::Unsupported`].
    pub fn blend_setback_open(
        &self,
        kind: Blend,
        edges: &[[f64; 3]],
        sizes: &[f64],
        corners: &[[f64; 3]],
        setbacks: &[f64],
        tolerance: f64,
    ) -> Result<(Brep, Vec<Hole>)> {
        if edges.len() > MAX_POINTS
            || edges.is_empty()
            || sizes.len() != edges.len()
            || corners.is_empty()
            || corners.len() > MAX_POINTS
            || setbacks.len() != corners.len()
        {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_holes(self.core(), kind, edges, sizes, tolerance, corners, setbacks, core::blend::Corners::Open)
            .map(|(b, holes)| (Brep::made_core(b), holes));
        trace::call(
            "blend_setback_open",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || {
                json!({"kind": kind.word(), "edges": trace::picks(self, PickKind::Edge, edges, tolerance), "sizes": sizes,
                    "corners": trace::picks(self, PickKind::Vertex, corners, tolerance), "setbacks": setbacks})
            },
        );
        r
    }

    /// [`Brep::blend_setback_open`] taking edge indices directly in SMLib's edge order instead of
    /// picking edges by 3D proximity.
    pub fn blend_setback_open_edges(
        &self,
        kind: Blend,
        edges: &[usize],
        sizes: &[f64],
        corners: &[[f64; 3]],
        setbacks: &[f64],
        tolerance: f64,
    ) -> Result<(Brep, Vec<Hole>)> {
        if edges.len() > MAX_POINTS
            || edges.is_empty()
            || sizes.len() != edges.len()
            || corners.is_empty()
            || corners.len() > MAX_POINTS
            || setbacks.len() != corners.len()
        {
            return Err(Error::Argument);
        }
        let r = core::blend::blend_holes_edges(self.core(), kind, edges, sizes, corners, setbacks, tolerance, core::blend::Corners::Open)
            .map(|(b, holes)| (Brep::made_core(b), holes));
        trace::call(
            "blend_setback_open",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || {
                json!({"kind": kind.word(), "edges": traced_edge_indices(edges), "sizes": sizes,
                    "corners": trace::picks(self, PickKind::Vertex, corners, tolerance), "setbacks": setbacks})
            },
        );
        r
    }

    /// The one edge nearest to `edge` (within `tolerance`) rounded with a radius
    /// that varies along it: a clamped B-spline of `degree` (1 to 3) with `knots` and control
    /// `radii` over the position along the edge, 0 at its end nearest `start` and 1 at the other
    /// (the edge curve's parameter scaled to 0..1).
    pub fn fillet_variable(&self, edge: [f64; 3], tolerance: f64, start: [f64; 3], degree: usize, knots: &[f64], radii: &[f64]) -> Result<Brep> {
        let r = core::blend::fillet_variable(self.core(), edge, tolerance, start, degree, knots, radii).map(Brep::made_core);
        trace::made(
            "fillet_variable",
            &[self],
            &r,
            || json!({"edge": trace::picks(self, PickKind::Edge, &[edge], tolerance), "start": start, "degree": degree, "knots": knots, "radii": radii}),
        );
        r
    }

    /// [`Brep::fillet_variable`] taking an edge index directly in SMLib's edge order instead of
    /// picking by 3D proximity.
    pub fn fillet_variable_edge(&self, edge: usize, start: [f64; 3], degree: usize, knots: &[f64], radii: &[f64]) -> Result<Brep> {
        let r = core::blend::fillet_variable_edge(self.core(), edge, start, degree, knots, radii).map(Brep::made_core);
        trace::made(
            "fillet_variable",
            &[self],
            &r,
            || json!({"edge": traced_edge_indices(&[edge]), "start": start, "degree": degree, "knots": knots, "radii": radii}),
        );
        r
    }

    /// The edges nearest to `edges` (each within `tolerance`), one tangent chain, rounded in one
    /// blend with the radius law of `degree`, `knots` and `radii` along the whole chain, 0 at its
    /// end nearest `start`: each edge takes the part of the law its interval in the joined-curve parameterization
    /// gives, scaled by endpoint-speed ratios so speed agrees at joints. Edges that are not one open chain are [`Error::Unported`], naming why.
    pub fn fillet_variable_chain(
        &self,
        edges: &[[f64; 3]],
        tolerance: f64,
        start: [f64; 3],
        degree: usize,
        knots: &[f64],
        radii: &[f64],
    ) -> Result<Brep> {
        let r = core::blend::fillet_variable_chain(self.core(), edges, tolerance, start, degree, knots, radii).map(Brep::made_core);
        trace::made(
            "fillet_variable_chain",
            &[self],
            &r,
            || json!({"edges": trace::picks(self, PickKind::Edge, edges, tolerance), "start": start, "degree": degree, "knots": knots, "radii": radii}),
        );
        r
    }

    /// The points of the rolling-ball law along the edges nearest `edges` (each within
    /// `tolerance`, one open chain between the same two faces), 0 at the chain's end nearest
    /// `start`, whose round touches the one of the two faces nearer `on` along the hold line
    /// `hold`, each `[position, radius, reach]` (the line's distance from the chain): the law [`Brep::fillet_variable_chain`] takes. A hold line no law follows is
    /// [`Error::Unported`], naming why.
    pub fn hold_line_radii(&self, edges: &[[f64; 3]], tolerance: f64, start: [f64; 3], hold: &[[f64; 3]], on: [f64; 3]) -> Result<Vec<[f64; 3]>> {
        core::blend::hold_line_radii_near(self.core(), edges, tolerance, start, hold, on)
    }

    /// [`Brep::hold_line_radii`] taking edge indices directly in SMLib's edge order.
    pub fn hold_line_radii_edges(&self, edges: &[usize], start: [f64; 3], hold: &[[f64; 3]], on: [f64; 3]) -> Result<Vec<[f64; 3]>> {
        core::blend::hold_line_radii_edges(self.core(), edges, start, hold, on)
    }

    /// [`Brep::fillet_variable_chain`] taking edge indices directly in SMLib's edge order instead
    /// of picking by 3D proximity.
    pub fn fillet_variable_chain_edges(&self, edges: &[usize], start: [f64; 3], degree: usize, knots: &[f64], radii: &[f64]) -> Result<Brep> {
        let r = core::blend::fillet_variable_chain_edges(self.core(), edges, start, degree, knots, radii).map(Brep::made_core);
        trace::made(
            "fillet_variable_chain",
            &[self],
            &r,
            || json!({"edges": traced_edge_indices(edges), "start": start, "degree": degree, "knots": knots, "radii": radii}),
        );
        r
    }

    /// Several tangent chains, each the edges nearest one of `chains` (each point within
    /// `tolerance`), rounded in one blend, each with the whole radius law along it as
    /// [`Brep::fillet_variable_chain`] runs it along one: chains that meet at a corner have their
    /// rounds joined there, which one blend after another cannot always do.
    pub fn fillet_variable_chains(
        &self,
        chains: &[Vec<[f64; 3]>],
        tolerance: f64,
        start: [f64; 3],
        degree: usize,
        knots: &[f64],
        radii: &[f64],
    ) -> Result<Brep> {
        let r = core::blend::fillet_variable_chains(self.core(), chains, tolerance, start, degree, knots, radii).map(Brep::made_core);
        trace::made("fillet_variable_chains", &[self], &r, || {
            let chains: Vec<_> = chains.iter().map(|edges| trace::picks(self, PickKind::Edge, edges, tolerance)).collect();
            json!({"chains": chains, "start": start, "degree": degree, "knots": knots, "radii": radii})
        });
        r
    }

    /// [`Brep::fillet_variable_chains`] taking edge indices directly in SMLib's edge order instead
    /// of picking by 3D proximity.
    pub fn fillet_variable_chains_edges(&self, chains: &[Vec<usize>], start: [f64; 3], degree: usize, knots: &[f64], radii: &[f64]) -> Result<Brep> {
        let r = core::blend::fillet_variable_chains_edges(self.core(), chains, start, degree, knots, radii).map(Brep::made_core);
        trace::made("fillet_variable_chains", &[self], &r, || {
            let chains: Vec<_> = chains.iter().map(|edges| traced_edge_indices(edges)).collect();
            json!({"chains": chains, "start": start, "degree": degree, "knots": knots, "radii": radii})
        });
        r
    }

    /// [`Brep::fillet_variable_chain`] with a law through the points of [`Brep::hold_line_radii`]:
    /// each radius belongs to the edges' own parameter.
    pub fn fillet_measured_chain(
        &self,
        edges: &[[f64; 3]],
        tolerance: f64,
        start: [f64; 3],
        degree: usize,
        knots: &[f64],
        radii: &[f64],
    ) -> Result<Brep> {
        let r = core::blend::fillet_measured_chain(self.core(), edges, tolerance, start, degree, knots, radii).map(Brep::made_core);
        trace::made(
            "fillet_measured_chain",
            &[self],
            &r,
            || json!({"edges": trace::picks(self, PickKind::Edge, edges, tolerance), "start": start, "degree": degree, "knots": knots, "radii": radii}),
        );
        r
    }

    /// [`Brep::fillet_measured_chain`] taking edge indices directly in SMLib's edge order.
    pub fn fillet_measured_chain_edges(&self, edges: &[usize], start: [f64; 3], degree: usize, knots: &[f64], radii: &[f64]) -> Result<Brep> {
        let r = core::blend::fillet_measured_chain_edges(self.core(), edges, start, degree, knots, radii).map(Brep::made_core);
        trace::made(
            "fillet_measured_chain",
            &[self],
            &r,
            || json!({"edges": traced_edge_indices(edges), "start": start, "degree": degree, "knots": knots, "radii": radii}),
        );
        r
    }

    /// The edges nearest to `edges` (each within `tolerance`), exactly those, cut by
    /// a chamfer `distance` back along the face whose outward normal leans most along `first`,
    /// and by `second` on the other, with bevelled corners (setbacks measured at each edge's
    /// midpoint).
    pub fn chamfer_sides(&self, edges: &[[f64; 3]], tolerance: f64, distance: f64, second: ChamferSecond, first: [f64; 3]) -> Result<Brep> {
        if edges.is_empty() || edges.len() > MAX_POINTS {
            return Err(Error::Argument);
        }
        let r = core::blend::chamfer_sides(self.core(), edges, tolerance, distance, second, first).map(Brep::made_core);
        trace::made("chamfer_sides", &[self], &r, || {
            let second = match second {
                ChamferSecond::Distance(d) => json!({"distance": d}),
                ChamferSecond::Angle(a) => json!({"angle": a}),
            };
            json!({"edges": trace::picks(self, PickKind::Edge, edges, tolerance), "distance": distance, "second": second, "first": first})
        });
        r
    }

    /// [`Brep::chamfer_sides`] taking edge indices directly in SMLib's edge order instead of
    /// picking by 3D proximity.
    pub fn chamfer_sides_edges(&self, edges: &[usize], distance: f64, second: ChamferSecond, first: [f64; 3]) -> Result<Brep> {
        if edges.is_empty() || edges.len() > MAX_POINTS {
            return Err(Error::Argument);
        }
        let r = core::blend::chamfer_sides_edges(self.core(), edges, distance, second, first).map(Brep::made_core);
        trace::made("chamfer_sides", &[self], &r, || {
            let second = match second {
                ChamferSecond::Distance(d) => json!({"distance": d}),
                ChamferSecond::Angle(a) => json!({"angle": a}),
            };
            json!({"edges": traced_edge_indices(edges), "distance": distance, "second": second, "first": first})
        });
        r
    }

    /// [`Brep::chamfer_sides`] with each edge's own direction, `firsts[i]` for the edge nearest
    /// `edges[i]`: its first distance is along the one of its two faces whose outward normal
    /// leans most along that direction.
    pub fn chamfer_sides_firsts(
        &self,
        edges: &[[f64; 3]],
        tolerance: f64,
        distance: f64,
        second: ChamferSecond,
        firsts: &[[f64; 3]],
    ) -> Result<Brep> {
        if edges.is_empty() || edges.len() > MAX_POINTS {
            return Err(Error::Argument);
        }
        let r = core::blend::chamfer_sides_firsts(self.core(), edges, tolerance, distance, second, firsts).map(Brep::made_core);
        trace::made("chamfer_sides_firsts", &[self], &r, || {
            let second = match second {
                ChamferSecond::Distance(d) => json!({"distance": d}),
                ChamferSecond::Angle(a) => json!({"angle": a}),
            };
            json!({"edges": trace::picks(self, PickKind::Edge, edges, tolerance), "distance": distance, "second": second, "firsts": firsts})
        });
        r
    }

    /// [`Brep::chamfer_sides_firsts`] taking edge indices directly in SMLib's edge order.
    pub fn chamfer_sides_firsts_edges(&self, edges: &[usize], distance: f64, second: ChamferSecond, firsts: &[[f64; 3]]) -> Result<Brep> {
        if edges.is_empty() || edges.len() > MAX_POINTS {
            return Err(Error::Argument);
        }
        let r = core::blend::chamfer_sides_firsts_edges(self.core(), edges, distance, second, firsts).map(Brep::made_core);
        trace::made("chamfer_sides_firsts", &[self], &r, || {
            let second = match second {
                ChamferSecond::Distance(d) => json!({"distance": d}),
                ChamferSecond::Angle(a) => json!({"angle": a}),
            };
            json!({"edges": traced_edge_indices(edges), "distance": distance, "second": second, "firsts": firsts})
        });
        r
    }

    /// A thread's end chamfered: the cut by the cone through the circle `distance` in from the
    /// crest's (out from it in a `bore`) on the end's flat face and the circle `depth` down the
    /// crest's wall, the crest the circle of `radius` about `axis` (the end face's outward
    /// normal) through `centre`, whose wall runs on `wall` from the end. The construction and refusals of a chamfer of a threaded rim
    /// picked by its edges, so the thread's chamfered end and a chamfer of its rim after it are
    /// one result.
    #[allow(clippy::too_many_arguments)]
    pub fn chamfer_end(&self, centre: [f64; 3], axis: [f64; 3], radius: f64, distance: f64, depth: f64, bore: bool, wall: f64) -> Result<Brep> {
        let r = core::blend::chamfer_end(self.core(), centre, axis, radius, distance, depth, bore, wall).map(Brep::made_core);
        trace::made(
            "chamfer_end",
            &[self],
            &r,
            || json!({"centre": centre, "axis": axis, "radius": radius, "distance": distance, "depth": depth, "bore": bore, "wall": wall}),
        );
        r
    }

    /// Round the nearest edges with a tangent conic between two face setbacks.
    pub fn fillet_two_distances(&self, edges: &[[f64; 3]], tolerance: f64, distances: [f64; 2], flip: bool) -> Result<Brep> {
        if edges.is_empty() || edges.len() > MAX_POINTS {
            return Err(Error::Argument);
        }
        let r = core::blend::fillet_two_distances(self.core(), edges, tolerance, distances, flip).map(Brep::made_core);
        trace::made(
            "fillet_two_distances",
            &[self],
            &r,
            || json!({"edges": trace::picks(self, PickKind::Edge, edges, tolerance), "distances": distances, "flip": flip}),
        );
        r
    }

    /// Hollowed to a wall of `thickness` (negative: inside the original surface, positive:
    /// outside), open at the faces nearest to `open_faces` (each within `tolerance`); none gives
    /// a closed hollow body. An inward wall that leaves no room inside is
    /// [`Error::WallLeavesNoRoom`]; one
    /// whose walls would just meet (a hole exactly twice the wall from a side) is
    /// [`Error::WallsTouch`]. A shell that fails on a body with a face whose outline touches
    /// itself (a pad's corner on its face's edge) is [`Error::OutlineTouches`].
    pub fn shell(&self, open_faces: &[[f64; 3]], tolerance: f64, thickness: f64) -> Result<Brep> {
        let r = core::offset::shell(self.core(), open_faces, tolerance, thickness).map(Brep::made_core);
        trace::made(
            "shell",
            &[self],
            &r,
            || json!({"open_faces": trace::picks(self, PickKind::Face, open_faces, tolerance), "thickness": thickness}),
        );
        r
    }

    /// Hollow the solid as in [`Brep::shell`], opening the faces at the given indices in this
    /// body's face order. An empty selection gives a closed hollow body.
    pub fn shell_faces(&self, open: &[usize], thickness: f64) -> Result<Brep> {
        self.shell_faces_with_walls(open, thickness, crate::ShellRules::Usual).map(|(made, _)| made)
    }

    /// [`Brep::shell_faces`], with each place where a feature the shell left solid leaves the
    /// wall thicker than asked (its faces cannot be offset by the wall): none for most shells. The
    /// offset is made by `rules`; [`crate::ShellRules::TouchingWalls`] is for a shell the usual
    /// rules refused on a body with [`Brep::curved_wall_at_four_face_corner`].
    pub fn shell_faces_with_walls(&self, open: &[usize], thickness: f64, rules: crate::ShellRules) -> Result<(Brep, Vec<crate::ThickWall>)> {
        let mut walls = Vec::new();
        let r = core::offset::shell_faces(self.core(), open, thickness, rules).map(|(made, thick)| {
            walls = thick;
            Brep::made_core(made)
        });
        trace::made("shell", &[self], &r, || json!({"open_faces": traced_face_indices(open), "thickness": thickness}));
        r.map(|made| (made, walls))
    }

    /// Whether four faces or more meet at a corner of this body, one of them curved: only then can
    /// [`crate::ShellRules::TouchingWalls`] shell it otherwise than the usual rules.
    pub fn curved_wall_at_four_face_corner(&self) -> Result<bool> {
        core::offset::curved_wall_at_four_face_corner(self.core())
    }

    /// The flat faces that are parts of the ends opened by the faces at the given indices in this
    /// body's face order, but are not among them, meeting them at corners only; and whether an
    /// inward wall of `wall` can hold no lid over those parts, whatever way the shell is made.
    pub fn rest_of_flat_ends(&self, open: &[usize], wall: f64) -> Result<(Vec<usize>, bool)> {
        core::offset::rest_of_flat_ends(self.core(), open, wall)
    }

    /// The solid with the faces nearest to `faces` (each within `tolerance`) moved `distance`
    /// along their outward normals (negative: into the body), onto their surfaces' offsets, the
    /// faces around them extended or trimmed to meet them. Faces moved in past all of the body
    /// behind them are [`Error::NoRoom`].
    pub fn offset_faces(&self, faces: &[[f64; 3]], tolerance: f64, distance: f64) -> Result<Brep> {
        let r = core::offset::offset_faces(self.core(), faces, tolerance, distance).map(Brep::made_core);
        trace::made("offset_faces", &[self], &r, || json!({"faces": trace::picks(self, PickKind::Face, faces, tolerance), "distance": distance}));
        r
    }

    /// [`Brep::offset_faces`] of the faces at the given indices in this body's face order, for an
    /// application that already knows which faces it means: no point is picked again, so a face
    /// that ends in a thin tip, where a point inside it can lie as near a neighbour, still moves.
    /// With it the axes, each a point on it and its direction, of the cylinders, cones, spheres and
    /// tori beside them that were extended and are on their own surface again.
    pub fn offset_faces_by_index(&self, faces: &[usize], distance: f64) -> Result<(Brep, Vec<solidcore_ops::offset::RoundAxis>)> {
        let r = core::offset::offset_faces_by_index(self.core(), faces, distance).map(|(b, kept)| (Brep::made_core(b), kept));
        trace::call("offset_faces", &[self], &r, |(b, _)| vec![b.id], || json!({"faces": traced_face_indices(faces), "distance": distance}));
        r
    }

    /// The faces, by index in this body's face order, that look like a round resting on a sharp
    /// edge and that a move of `faces` leaves behind; `motion` is [`Brep::transform_face`]'s
    /// translation, origin, axis and angle, none for [`Brep::offset_faces`]. With each the moved
    /// face that holds the edge, none where the wall the round is tangent to moves.
    pub fn rounds_left_on_edges(&self, faces: &[usize], motion: Option<([f64; 3], [f64; 3], [f64; 3], f64)>) -> Result<Vec<(usize, Option<usize>)>> {
        core::offset::rounds_left_on_edges(self.core(), faces, motion)
    }

    /// Rotate the selected support about `axis` through `origin`, then translate it. The
    /// boolean is false if the support was unchanged; no retrim took place in that case.
    pub fn transform_face(&self, face: PickedFace, translate: [f64; 3], origin: [f64; 3], axis: [f64; 3], angle: f64) -> Result<(Brep, bool)> {
        let r =
            core::offset::transform_face(self.core(), face.index, translate, origin, axis, angle).map(|(b, changed)| (Brep::made_core(b), changed));
        trace::call(
            "transform_face",
            &[self],
            &r,
            |(b, _)| vec![b.id],
            || {
                json!({"face": {"kind": "face", "points": [face.at], "tolerance": face.tolerance, "picked": [{"index": face.index, "at": []}]},
                "translate": translate, "origin": origin, "axis": axis, "angle": angle})
            },
        );
        r
    }

    /// A sheet thickened into a solid by `thickness` along its surfaces' normals (negative:
    /// against them), or by half each way when `symmetric`, with ruled walls along its open
    /// edges. A closed solid is [`Error::Argument`].
    pub fn thicken(&self, thickness: f64, symmetric: bool) -> Result<Brep> {
        let r = core::offset::thicken(self.core(), thickness, symmetric).map(Brep::made_core);
        trace::made("thicken", &[self], &r, || json!({"thickness": thickness, "symmetric": symmetric}));
        r
    }

    /// [`Brep::thicken`] with the sheet's rim edges first cut at the joints between their spans,
    /// so each stretch gets a side wall of its own. Where no rim edge has such a joint the
    /// kernel says it changes nothing.
    pub fn thicken_by_joints(&self, thickness: f64, symmetric: bool) -> Result<Brep> {
        let r = core::offset::thicken_by_joints(self.core(), thickness, symmetric).map(Brep::made_core);
        trace::made("thicken_by_joints", &[self], &r, || json!({"thickness": thickness, "symmetric": symmetric}));
        r
    }

    /// [`Brep::thicken`], or (`by_joints`) [`Brep::thicken_by_joints`], its offsets made by `rules`;
    /// [`crate::ShellRules::TouchingWalls`] is for a sheet with
    /// [`Brep::faces_touch_at_edge_end`] the usual rules gave no wall that stands.
    pub fn thicken_with(&self, thickness: f64, symmetric: bool, by_joints: bool, rules: crate::ShellRules) -> Result<Brep> {
        let r = core::offset::thicken_with(self.core(), thickness, symmetric, by_joints, rules).map(Brep::made_core);
        trace::made(
            "thicken_with",
            &[self],
            &r,
            || json!({"thickness": thickness, "symmetric": symmetric, "by_joints": by_joints, "touching_walls": rules == crate::ShellRules::TouchingWalls}),
        );
        r
    }

    /// Whether two faces touch at an end of an edge they meet sharply along: only then can
    /// [`crate::ShellRules::TouchingWalls`] thicken this sheet otherwise than the usual rules.
    pub fn faces_touch_at_edge_end(&self) -> Result<bool> {
        core::offset::faces_touch_at_edge_end(self.core())
    }

    /// Whether a rim edge (one face only) is a spline with a joint between two spans inside it.
    pub fn has_rim_joints(&self) -> Result<bool> {
        core::offset::has_rim_joints(self.core())
    }

    /// [`Self::thicken`] with the sheet's trims lifted onto its planes exactly, for a sheet that
    /// is refused without it. The walls can come out in fewer faces.
    pub fn thicken_lifting_exactly(&self, thickness: f64, symmetric: bool) -> Result<Brep> {
        let r = core::offset::thicken_lifting_exactly(self.core(), thickness, symmetric).map(Brep::made_core);
        trace::made("thicken_lifting_exactly", &[self], &r, || json!({"thickness": thickness, "symmetric": symmetric}));
        r
    }

    /// A closed single-shell sheet thickened into a hollow two-shell solid by `thickness` along
    /// its faces' normals (negative: against them), or half each way when `symmetric`.
    pub fn thicken_closed(&self, thickness: f64, symmetric: bool) -> Result<Brep> {
        let r = core::offset::thicken_closed(self.core(), thickness, symmetric).map(Brep::made_core);
        trace::made("thicken_closed", &[self], &r, || json!({"thickness": thickness, "symmetric": symmetric}));
        r
    }

    /// This closed solid grown by `distance` along its faces' outward normals (negative: shrunk):
    /// the convex edges extended until the moved faces meet, or (`round`) rounded with `distance`
    /// as the radius. A body that is not a closed solid is [`Error::Argument`].
    pub fn offset_solid(&self, distance: f64, round: bool) -> Result<Brep> {
        let r = core::offset::offset_solid(self.core(), distance, round).map(Brep::made_core);
        trace::made("offset_solid", &[self], &r, || json!({"distance": distance, "round": round}));
        r
    }

    /// This body with its topological edges and vertices removed (SMLib's
    /// `SmBrep::RemoveTopologicalEdgesAndVertices`): faces on one surface meeting along an edge
    /// become one, and two edges on one curve meeting at a vertex nothing else uses become one.
    /// The edges nearest to `keep` (each within `tolerance`) stay. The shape is unchanged, and
    /// SMLib's history tags follow the merge.
    pub fn merge_faces(&self, keep: &[[f64; 3]], tolerance: f64) -> Result<Brep> {
        if keep.len() > MAX_POINTS {
            return Err(Error::Argument);
        }
        let r = core::merge::merge_faces(self.core(), keep, tolerance).map(Brep::made_core);
        trace::made("merge_faces", &[self], &r, || json!({"keep": trace::picks(self, PickKind::Edge, keep, tolerance)}));
        r
    }

    /// Like [`Brep::merge_faces`], keeping the edges at indices `keep` (in SMLib's edge order)
    /// directly instead of picking them by 3D proximity. Has no [`MAX_POINTS`] cap and avoids the
    /// quadratic closest-point pick loop when keeping thousands of split-line edges.
    pub fn merge_faces_keeping_edges(&self, keep: &[usize]) -> Result<Brep> {
        let r = core::merge::merge_faces_keeping_edges(self.core(), keep).map(Brep::made_core);
        trace::made("merge_faces_keeping_edges", &[self], &r, || json!({"keep_edges": keep.len()}));
        r
    }

    /// The faces nearest to `faces` (each within `tolerance`) tilted by `angle` radians
    /// (0 < |angle| < 89.94 degrees) about the line or circle where each meets the neutral plane
    /// through `neutral_origin` with normal `neutral_normal`, a positive angle leaning them in going
    /// along `pull`; the faces around them extended or trimmed to meet them. A face that is neither
    /// a plane parallel to `pull` nor a cone or cylinder about it is refused with the reason
    /// ([`Error::Refused`]).
    pub fn draft(
        &self,
        faces: &[[f64; 3]],
        tolerance: f64,
        neutral_origin: [f64; 3],
        neutral_normal: [f64; 3],
        pull: [f64; 3],
        angle: f64,
    ) -> Result<Brep> {
        if faces.is_empty() || faces.len() > MAX_POINTS {
            return Err(Error::Argument);
        }
        let r = core::offset::draft(self.core(), faces, tolerance, neutral_origin, neutral_normal, pull, angle).map(Brep::made_core);
        trace::made("draft", &[self], &r, || {
            json!({"faces": trace::picks(self, PickKind::Face, faces, tolerance), "neutral_origin": neutral_origin,
                "neutral_normal": neutral_normal, "pull": pull, "angle": angle})
        });
        r
    }

    /// [`Brep::draft`] of the faces at the given indices in this body's face order, for an
    /// application that already knows which faces it means: no point is picked again, so a face
    /// that ends in a thin tip, where a point inside it can lie as near a neighbour, still drafts.
    pub fn draft_faces(&self, faces: &[usize], neutral_origin: [f64; 3], neutral_normal: [f64; 3], pull: [f64; 3], angle: f64) -> Result<Brep> {
        if faces.is_empty() {
            return Err(Error::Argument);
        }
        let r = core::offset::draft_faces(self.core(), faces, neutral_origin, neutral_normal, pull, angle).map(Brep::made_core);
        trace::made(
            "draft",
            &[self],
            &r,
            || json!({"faces": traced_face_indices(faces), "neutral_origin": neutral_origin, "neutral_normal": neutral_normal, "pull": pull, "angle": angle}),
        );
        r
    }

    /// [`Brep::blend`] and its kin on solidcore (`core::blend::blend`).
    #[allow(clippy::too_many_arguments)]
    fn core_blend(
        &self,
        kind: Blend,
        edges: &[[f64; 3]],
        sizes: &[f64],
        tolerance: f64,
        corners: &[[f64; 3]],
        setbacks: &[f64],
        open: core::blend::Corners,
    ) -> Result<Brep> {
        if edges.len() > MAX_POINTS || edges.is_empty() {
            return Err(Error::Argument);
        }
        core::blend::blend(self.core(), kind, edges, sizes, tolerance, corners, setbacks, open).map(Brep::made_core)
    }
}

fn traced_face_indices(faces: &[usize]) -> serde_json::Value {
    let picked: Vec<_> = faces.iter().map(|face| json!({"index": face, "at": []})).collect();
    json!({"kind": "face", "picked": picked})
}

fn traced_edge_indices(edges: &[usize]) -> serde_json::Value {
    let picked: Vec<_> = edges.iter().map(|edge| json!({"index": edge, "at": []})).collect();
    json!({"kind": "edge", "picked": picked})
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
