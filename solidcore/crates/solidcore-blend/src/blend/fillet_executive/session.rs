//! Live object storage for one fillet executive.
//!
//! Upstream: `source/SMLib/src/SmFilletExecutive.cpp`, `source/SMLib/inc/SmFilletExecutive.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletSession`] | `SmFilletExecutive` and its owned objects |
//! | [`SolverObject`] | the concrete `SmFilletSolver` objects |
//! | [`FilletSession::set_self_intersection_handler`] | `SetSelfIntersectionHandler` |
//! | [`FilletSession::set_curve_blend_self_intersection_handler`] | `SetSelfIntersectionHandler` (`SmMakeCurveBlendSIH`) |
//! | [`FilletSession::fillet_corners`] | `GetFilletCorners` |
//! | [`FilletSession::set_bevel_corner`] | `SetBevelCorner` |
//! | [`FilletSession::prepare_variable_radius_edges`] | `SetFilletParameters` (same parameters on each edge) with `SM_FS_VARIABLE_RADIUS` |
//! | [`FilletSession::prepare_variable_radius_edge_laws`] | the same with each edge's own law (the laws `CreateSequenceOfLaws` makes, without its sequence list) |
//! | [`FilletSession::preview_fillet_surfaces`] | `GetPreviewFilletSurfaces` |
//!
//! Deviations: the retained handler's algorithm type is copied into every loaded
//! solver (on load and on each set), standing in for the solvers' live
//! `m_pExecutive->m_pSelfIntersectionHandler` read. One borrowed target (and, for a surface/surface fillet, an optional second base B-rep: `FilletSession::with_second_base`) and typed owned slots replace native pointers.
//! Slots are never reused. Target curves cannot be replaced while its loading caches
//! are retained: the session exposes only shared access to its borrowed target.
//! Loading creates and retains default full-tree curve caches: only their knot
//! continuities are consumed, calculated at a fixed 0.5 degrees before tessellation
//! (`SmCurveCache.cpp:1508`, `curve_cache.rs:608`). The frozen target makes repeated
//! loads equivalent. An external custom/non-full-tree cache provider is not yet
//! accepted; this is not an arbitrary warmed-cache parity claim.
//! Live corner stages dispatch `NByOne`, `NByTwo` and `NxN` corners
//! to the ported corner code. One vertex dispatch (`live_corner_vert_geom`) serves every corner kind;
//! mate vertices nest through it, bounded by `MAX_MATE_DEPTH`. An Nx2 corner's
//! vertex calculators receive every retained solver of the
//! vertex's geometries (one indexed table upstream). Two geometries on one solver at a
//! rail/rail vertex are an input error here (the indexed path runs on a copy).
//! A caller's fillet law is retained once and each variable-radius solver gets its
//! own copy (upstream every solver of one `SetFilletParameters` call points at the
//! caller's single law). The law's mutable state is the arc length (written, never
//! read), the B-spline extension cache (a pure function of the law curve) and
//! `SmTemporaryRadiusChange`, which only the solver it is applied to evaluates before
//! the change is reverted, so the copies evaluate as the shared object does.
//! This foundation supports solver construction/loading; it does not substitute a
//! result for the remaining fillet execution stages. Band checks recognize constrained
//! closest-point endpoints within the existing solver tolerance in geometric space.
//! No recursion.
//! Attributes (issue #1462): upstream they live on the bodies' objects; here
//! [`FilletSession::with_second_base`] moves the target's (and second base's) own
//! attributes ([`Brep::add_attribute`]) into the session store under the bodies' issued
//! identities, after the executive's `m_pAttributeE`, and dropping the session
//! (`~SmFilletExecutive`: `m_pAttributeE` leaves its users and is deleted) hands each
//! body the lists of its live objects back. While the session lives the bodies' own
//! stores are empty. `take_fillet_brep` gives the fillet B-rep its objects' attributes
//! less `m_pAttributeE`.

pub mod insertion;

use std::collections::{BTreeMap, BTreeSet};

use super::p1::{CornerCreation, ExecutiveObjects, SolverLoadingAccess};
use super::p2::{EdgeMapAccess, FilletParameters, FilletParametersAccess, RunOn, SolverSpec};
use super::p3::{
    BandFit, BrepCreationAccess, CornerAdjustmentAccess, CornerEdgeAccess, CornerVertexAccess,
    CornerView, ErrorInfo, FaceConstructionAccess, FaceShrinkAccess, FaceStitchAccess,
    FilletExecutive, OpenEnd, RailClassificationAccess, RailTrimAccess, SolverGeometryAccess,
    StitchAttempt, VertexEntry,
};
use crate::blend::fillet_corner::p1::{EndRibDrop, LawIntervalSolvers};
use crate::blend::fillet_corner::p3::{
    CornerFilletBrep, CornerPatchEnv, CornerSolverStore, ExecutiveErrorObject, FilletCorner,
    FilletCornerKind, Nx2AdjustContext, MIXED_CORNER_OF_FOUR_EDGES,
};
use crate::blend::fillet_geom::p1::{
    CornerLookup, EdgeMiddles, FilletBrep, FilletCornerId, FilletCornerType, FilletSolverId,
    FilletVertexType,
};
use crate::blend::fillet_geom::p3::SplitCorners;
use crate::blend::fillet_geom::p4::rail_crossing_nearest;
use crate::blend::fillet_geom::p5::FilletEdgeContext;
use crate::blend::fillet_section::section::OperationScope;
use crate::blend::fillet_solver::curve_blend_sih::MakeCurveBlendSih;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSolverOps, FilletSurfaceGenerator, MakeSurfaceBlendSih,
};
use crate::blend::fillet_solver::p4::FilletGeometryContext;
use crate::blend::fillet_standard_solver::p1::{
    constant_radius_from_edgeuse, ConstantDistanceFs, ConstantRadiusFs, FilletLaw,
    FilletSolverType, FilletSurfaceGeneratorType, OffsetRatio, SurfaceSurfaceFs, VariableRadiusFs,
};
use crate::curve::curve_cache::CurveCache;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, AttributeHandle, AttributeStore, Behavior};
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::heal::stitch::p1::{
    select_topology_to_keep, DefaultStitchCallback, KeepChoice, StitchCallback,
};
use crate::intersect::point_class::{ClassObject, ClassObjectKind};
use crate::kernel::Kernel;
use crate::surface::surface::Surface;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, VertexId};

pub mod ball_regular;
pub mod band_cuts;
mod band_reach;
mod blend_face_log;
pub(crate) mod classification;
mod cliff_overflow;
mod concave_nxn;
mod corner_marks;
mod ease;
mod edge_refusals;
mod end_rib_knees;
pub(crate) mod finish;
pub mod fit_size;
mod keep_features;
mod law_corners;
mod original_merge;
mod original_trim;
mod outline_rims;
mod overflow_first;
mod own_sections;
pub use own_sections::{chains_by_own_sections, without_own_sections};
mod piecewise;
mod planar_bands;
mod planned_end;
mod square_ends;
pub(crate) mod support_plan;
mod surface;
mod tangent_rollover;
mod touching_rails;
mod trace_reach;
mod trim_at_creases;
pub(in crate::blend) use trim_at_creases::straight_seam;
mod two_offsets;
pub(in crate::blend) use two_offsets::edge_section;

/// How far the traces of a ball along an edge go past the edge's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeTraces {
    /// As far as their surfaces let them.
    RunOn,
    /// So too, watched by [`watching_traces_past_the_edge`]; `true` once one was led astray.
    Watching(bool),
    /// No further than the edge's end ([`with_traces_ending_at_the_edge`]).
    EndAtTheEdge,
}

/// (#10843) The comment of the crease trim's refusal of an overflow on the body's boundary away
/// from its creases, sized by the rounds it comes from (`FilletErrorType::NoRoom`,
/// `NoRoomReason::RailLeavesFace`). A face move's put-back of its blends reads it: the blend it
/// puts back keeps its own size, so the size names nothing there, and the refusal keeps the
/// explanation it gave before it was sized (`offset_faces`'s `put_back_has_no_room`).
pub const BOUNDARY_OVERFLOW_SIZED: &str = "Fillet Error: a blend past its faces lies on the body's boundary away from its creases: a blend whose rails stay on its faces builds";

/// (#10843) How the comment of a crease trim's failure ends once it is given the size at which
/// the trimmed blends' rails stay on their faces (`FilletSession::size_overflow_not_trimmed`),
/// after the words of the failure itself, which stay ([`BOUNDARY_OVERFLOW_SIZED`] ends so too).
pub const BUILDS_ON_ITS_FACES: &str = ": a blend whose rails stay on its faces builds";

/// The comment of the refusal of a round meeting a corner whose geometry could not be computed
/// ("Fillet Corner Error: Unable to Compute Geometry"), sized by where its rails leave their
/// faces at a smooth edge (`FilletErrorType::NoRoom`, `NoRoomReason::RailLeavesFace`;
/// `FilletExecutive::refuse_corner_past_its_fit`), as on `main`: a face move's put-back reads it
/// as a bare `NoRoom`, as it did before #10843 (`offset_faces`'s `put_back_has_no_room`).
pub const CORNER_FIT_SIZED: &str = "Fillet Error: a round meeting a corner whose geometry failed is larger than its faces allow: its rail leaves the face it rolls on";

/// (#10843) The comment of the refusal of a round meeting a corner with a vertex that could not be
/// computed at its edges ("Vertex Computation Failure"), sized the same way
/// ([`CORNER_FIT_SIZED`]). A face move's put-back keeps its explanation, as it keeps
/// [`BOUNDARY_OVERFLOW_SIZED`]'s: before it was sized, the corner's failure was a blend not put
/// back (#36093 review).
pub const CORNER_EDGES_FIT_SIZED: &str = "Fillet Error: a round meeting a corner whose edges could not be computed is larger than its faces allow: its rail leaves the face it rolls on";

/// (#10843) [`CORNER_EDGES_FIT_SIZED`]'s for a round that could not be met with a side face at its
/// end (`SIDE_FACE_INTERSECTION_FAILED`).
pub const SIDE_FACE_FIT_SIZED: &str = "Fillet Error: a round that could not be met with the face at its end is larger than its faces allow: its rail leaves the face it rolls on";

/// (#10843) The failure behind a refusal for want of room that was only given a size: the size at
/// which the blend's rails stay on their faces, below which it has no overflow to fail at. A
/// caller that treats a blend that failed and one that has no room in two ways goes on treating
/// these as the failures they are: a face move's put-back keeps their explanation, a blend that
/// takes a face nearly whole is built another way, and a sphere's seam under the round's end is
/// turned away (#36093 review).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizedFailure {
    /// The trim of an overflow at its creases ([`BUILDS_ON_ITS_FACES`]).
    Trim,
    /// A vertex of a corner ([`CORNER_EDGES_FIT_SIZED`]).
    CornerVertex,
    /// A round's end on a side face ([`SIDE_FACE_FIT_SIZED`]).
    SideFace,
}

/// (#10843) The failure behind the refusal for want of room whose comment is `comment`; `None`
/// where the kernel found the want of room itself.
#[must_use]
pub fn sized_failure(comment: &str) -> Option<SizedFailure> {
    match comment {
        CORNER_EDGES_FIT_SIZED => Some(SizedFailure::CornerVertex),
        SIDE_FACE_FIT_SIZED => Some(SizedFailure::SideFace),
        trim => trim
            .ends_with(BUILDS_ON_ITS_FACES)
            .then_some(SizedFailure::Trim),
    }
}

/// The comment of the refusal of a round whose contact line passes over the whole of the closed face
/// it ends on (#33590), noted with no size; `FilletExecutive::refuse_corner_past_its_fit` sizes it
/// (#10843).
const END_PASSES_OVER_ITS_FACE: &str = "Fillet Error: the blend's contact line passes over the whole of the face the blend ends on, so no section of that face ends it (the blend is larger than the faces allow)";

thread_local! {
    /// [`with_open_chains_one_offset`] is running on this thread.
    static OPEN_CHAINS_ONE_OFFSET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// [`with_corner_stations`] is running on this thread.
    static CORNER_STATIONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How far this thread's traces go past the edge's end.
    static EDGE_TRACES: std::cell::Cell<EdgeTraces> = const { std::cell::Cell::new(EdgeTraces::RunOn) };
    /// Whether [`watching_ends_elsewhere`] is running on this thread, and then whether the
    /// blend built last has an end on another edge's ball.
    static ENDS_ELSEWHERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// How many chains (or single edges) this thread has chamfered station by station that
    /// may be tried again with one offset ([`open_chains_held_stationwise`]).
    static OPEN_CHAINS_STATIONWISE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// [`with_features_kept_in_fills`] is running on this thread.
    static FEATURES_KEPT_IN_FILLS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// [`with_failures_sized`] is running on this thread.
    static FAILURES_SIZED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The `[width, asked]` of the narrowest chamfer noted ([`take_narrow_rim_chamfer`]).
    static NARROW_RIM_CHAMFER: std::cell::Cell<Option<[f64; 2]>> = const { std::cell::Cell::new(None) };
    /// The corner noted for [`take_mitred_turn`].
    static MITRED_TURN: std::cell::RefCell<Option<MitredTurn>> = const { std::cell::RefCell::new(None) };
}

/// Not upstream: a corner whose turn was left to [`TurnChoice::Auto`] and is mitred, since the
/// swept turn does not build there.
///
/// [`TurnChoice::Auto`]: crate::blend::blend_corner::TurnChoice::Auto
#[derive(Debug, Clone, PartialEq)]
pub struct MitredTurn {
    /// The corner's vertex, in the body's frame; `None` where the turn is swept on its own and
    /// the blend as a whole does not build with it.
    pub at: Option<[f64; 3]>,
    /// Why the swept turn does not build.
    pub why: String,
}

/// The first corner this thread's blends mitred where the swept turn does not build, forgetting
/// it. A caller forgets what an earlier blend noted before its own.
#[must_use]
pub fn take_mitred_turn() -> Option<MitredTurn> {
    MITRED_TURN.with(|c| c.borrow_mut().take())
}

/// Note `turn` for [`take_mitred_turn`], where nothing is noted yet.
pub fn note_mitred_turn(turn: MitredTurn) {
    MITRED_TURN.with(|c| {
        c.borrow_mut().get_or_insert(turn);
    });
}

/// `f`, with what it notes for [`take_mitred_turn`] kept only where it succeeds: a failed blend's
/// corners are not in the result, and another size can sweep them.
///
/// # Errors
///
/// Those of `f`.
pub fn noting_mitred_turns<T, E>(
    f: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    let earlier = take_mitred_turn();
    let made = f();
    if made.is_err() || earlier.is_some() {
        MITRED_TURN.with(|c| *c.borrow_mut() = earlier);
    }
    made
}

/// `f`, with [`FilletSession::set_keep_features_in_fills`] on in every blend it makes from the
/// start (solidcraft#36808). For a caller whose blend was made without it and lost a boss or a
/// hole.
pub fn with_features_kept_in_fills<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            FEATURES_KEPT_IN_FILLS.with(|c| c.set(before));
        }
    }
    let _restore = Restore(FEATURES_KEPT_IN_FILLS.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_features_kept_in_fills`] is running on this thread.
pub(super) fn features_kept_in_fills() -> bool {
    FEATURES_KEPT_IN_FILLS.with(std::cell::Cell::get)
}

/// `f`, with a blend that fails past its faces on this thread refused as larger than they allow,
/// naming the size at which it stays on them (#10843): an overflow the crease trim does not build,
/// a corner whose edges or vertices fail, a round's end that takes all of the turn its end face
/// leaves open. Without it those keep the failure they are, which says what went wrong and which a
/// caller with another way to build the blend reads as its cue to try it.
///
/// For a caller that has been refused already and looks for a size to tell: the size is only where
/// the blend's rails stay on their faces, neither built nor the largest that builds (past its faces
/// a blend can build again).
pub fn with_failures_sized<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            FAILURES_SIZED.with(|c| c.set(before));
        }
    }
    let _restore = Restore(FAILURES_SIZED.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_failures_sized`] is running on this thread.
pub(super) fn failures_sized() -> bool {
    FAILURES_SIZED.with(std::cell::Cell::get)
}

/// Where this thread has chamfered a closed rim with one offset
/// ([`with_open_chains_one_offset`]) narrower than 9/10 of the size asked: `[width, asked]` of
/// the narrowest against its size, forgetting it. `width` is the least setback from the edge
/// along a face anywhere round the rim, taken at an enclosed upper bound of the wedge between
/// the faces, so no station of an edge so enclosed is narrower; on an edge that cannot be
/// enclosed it is the least at points along it. It reads the faces as flat across the edge, so
/// it is approximate where a face bends there. A chamfer that rolls across a smooth edge
/// also notes the least distance between its trimmed rails and its original edge, rather
/// than inferring its width from the original faces' wedge.
#[must_use]
pub fn take_narrow_rim_chamfer() -> Option<[f64; 2]> {
    NARROW_RIM_CHAMFER.with(std::cell::Cell::take)
}

/// `f`, with what it notes for [`take_narrow_rim_chamfer`] kept only where it succeeds: a
/// failed attempt's chamfer is not in the result.
///
/// # Errors
///
/// Those of `f`.
pub fn noting_narrow_rims<T, E>(
    f: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    let earlier = take_narrow_rim_chamfer();
    let made = f();
    if made.is_err() {
        NARROW_RIM_CHAMFER.with(|c| c.set(earlier));
    } else if let Some([width, asked]) = earlier {
        note_narrow_rim_chamfer(width, asked);
    }
    made
}

/// `f`, with nothing it notes for [`take_narrow_rim_chamfer`] kept, and what was noted before
/// kept: for a trial whose body is thrown away.
pub fn not_noting_narrow_rims<T>(f: impl FnOnce() -> T) -> T {
    let earlier = take_narrow_rim_chamfer();
    let made = f();
    NARROW_RIM_CHAMFER.with(|c| c.set(earlier));
    made
}

/// Note a chamfer `width` wide where `asked` was asked, keeping the narrowest against its size.
fn note_narrow_rim_chamfer(width: f64, asked: f64) {
    NARROW_RIM_CHAMFER.with(|c| {
        if c.get().is_none_or(|[w, a]| width * a < w * asked) {
            c.set(Some([width, asked]));
        }
    });
}

/// How many open chains, single edges or creased closed rims without a planar edge this thread
/// has chamfered station by station (T-7073, #38005), a count that only grows. A caller whose
/// blend failed with the count moved knows the station solve was in it, and may try the blend
/// again with one offset for those chains ([`with_open_chains_one_offset`]).
#[must_use]
pub fn open_chains_held_stationwise() -> u64 {
    OPEN_CHAINS_STATIONWISE.with(std::cell::Cell::get)
}

/// `f`, with the chains and single edges [`open_chains_held_stationwise`] counts chamfered with
/// one offset for the chain, as before T-7073 and #30528, not station by station.
pub fn with_open_chains_one_offset<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            OPEN_CHAINS_ONE_OFFSET.with(|c| c.set(before));
        }
    }
    let _restore = Restore(OPEN_CHAINS_ONE_OFFSET.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_open_chains_one_offset`] is running on this thread.
fn open_chains_one_offset() -> bool {
    OPEN_CHAINS_ONE_OFFSET.with(std::cell::Cell::get)
}

/// `f`, with the corners of chamfers held at every station solved from their own stations,
/// whatever order the edges come in: each corner's offsets are set again before its edges and its
/// vertices are made ([`set_stations_at_corner`]), the chamfer that meets the side edge farther
/// along places the corner, and a foot beside its continued wall is put back on it
/// (solidcraft#39098). For a blend refused without: neither way closes every rim the other does.
pub fn with_corner_stations<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            CORNER_STATIONS.with(|c| c.set(before));
        }
    }
    let _restore = Restore(CORNER_STATIONS.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_corner_stations`] is running on this thread.
pub(in crate::blend) fn corner_stations() -> bool {
    CORNER_STATIONS.with(std::cell::Cell::get)
}

/// `f`, with each ball's trace that runs on past its edge's end stopped at its first step past the
/// last point it is led through (the rails' ends), not at the end of the faces' extension. That
/// extension can reach where the ball's centre comes onto a cylinder's axis: the trace has no one
/// way on there, and whether it ends well is down to the last bits (tangency-labs/solidcraft#41907).
/// A lone edge's rails then end on its own edge's ball, never on another edge's of the same two faces
/// (`FilletBrep::calc_rail_int_edgeuse`).
pub fn with_traces_ending_at_the_edge<T>(f: impl FnOnce() -> T) -> T {
    tracing_edges(EdgeTraces::EndAtTheEdge, f).0
}

/// `f`, and whether a trace of a blend it makes on this thread was led astray past the edge's end:
/// it failed or could not go on while it ran on there, or a rail's end was found on the ball of
/// another edge that the same two faces meet along. Nothing is built differently. Where neither
/// happened, [`with_traces_ending_at_the_edge`] has nothing to mend. Within that nothing is noted.
pub fn watching_traces_past_the_edge<T>(f: impl FnOnce() -> T) -> (T, bool) {
    if traces_end_at_the_edge() {
        return (f(), false);
    }
    tracing_edges(EdgeTraces::Watching(false), f)
}

/// `f` with [`EDGE_TRACES`] at `state`, and whether a trace led astray was noted meanwhile. What
/// `f` noted is noted for a watch this runs within too.
fn tracing_edges<T>(state: EdgeTraces, f: impl FnOnce() -> T) -> (T, bool) {
    struct Restore(EdgeTraces);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            if EDGE_TRACES.with(|c| c.replace(before)) == EdgeTraces::Watching(true) {
                note_trace_past_the_edge();
            }
        }
    }
    let _restore = Restore(EDGE_TRACES.with(|c| c.replace(state)));
    let made = f();
    let noted = EDGE_TRACES.with(std::cell::Cell::get) == EdgeTraces::Watching(true);
    (made, noted)
}

/// Whether [`with_traces_ending_at_the_edge`] is running on this thread.
pub(crate) fn traces_end_at_the_edge() -> bool {
    EDGE_TRACES.with(std::cell::Cell::get) == EdgeTraces::EndAtTheEdge
}

/// Whether [`watching_traces_past_the_edge`] is running on this thread and has noted none yet.
pub(crate) fn traces_watched() -> bool {
    EDGE_TRACES.with(std::cell::Cell::get) == EdgeTraces::Watching(false)
}

/// Notes for [`watching_traces_past_the_edge`] a trace led astray past the edge's end.
pub(crate) fn note_trace_past_the_edge() {
    if traces_watched() {
        EDGE_TRACES.with(|c| c.set(EdgeTraces::Watching(true)));
    }
}

/// `f`, noting on this thread where `watch` whether a blend it builds ends on the ball of another
/// edge that the same two faces meet along ([`ends_elsewhere`]). Nothing is built differently.
/// Without `watch`, nothing is noted in `f`.
pub fn watching_ends_elsewhere<T>(watch: bool, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            ENDS_ELSEWHERE.with(|c| c.set(before));
        }
    }
    let _restore = Restore(ENDS_ELSEWHERE.with(|c| c.replace(watch.then_some(false))));
    f()
}

/// Whether the blend built last under [`watching_ends_elsewhere`] has a rail that ends on another
/// edge's ball: a chamfer of one size held along a lone edge, whose edge does not lie between the
/// two contacts at that end. False where nothing is watched.
#[must_use]
pub fn ends_elsewhere() -> bool {
    ENDS_ELSEWHERE.with(std::cell::Cell::get) == Some(true)
}

/// Whether [`watching_ends_elsewhere`] is watching on this thread.
pub(crate) fn ends_watched() -> bool {
    ENDS_ELSEWHERE.with(std::cell::Cell::get).is_some()
}

/// The blend built last was given up: [`ends_elsewhere`] answers false until another has such an end.
pub fn forget_ends_elsewhere() {
    note_ends_elsewhere(false);
}

/// What [`ends_elsewhere`] answers from here on, where it is watched: a blend begun or given up
/// has no such end, one with a rail's end on another edge's ball has.
pub(crate) fn note_ends_elsewhere(met: bool) {
    ENDS_ELSEWHERE.with(|c| {
        if c.get().is_some() {
            c.set(Some(met));
        }
    });
}

/// Count one chain taken station by station ([`open_chains_held_stationwise`]).
fn note_open_chain_stationwise() {
    OPEN_CHAINS_STATIONWISE.with(|c| c.set(c.get().wrapping_add(1)));
}
pub use original_trim::{OriginalSurfaceDeletion, OriginalSurfaceSelection};

const OP: &str = "blend::fillet_executive::session";

/// The tangency within which the band check takes two blended edges for one tangent chain
/// (`chains_among`), radians: 10 degrees, as a chamfer's chain (`two_offsets`) and an
/// edge's continuation (`edge_refusals`) take it.
pub const BAND_CHAIN_TANGENCY: f64 = 10.0 * (crate::math::PI / 180.0);

/// Whether a blend of `edges` edges is a lone round, which keeps the far edge of a face it is
/// bigger than where it is asked to ([`FilletSession::set_keep_edges`]). The rounds of several
/// edges all roll past it, those that meet no other too: a session decides it for all of its
/// edges together.
#[must_use]
pub const fn is_lone_round(edges: usize) -> bool {
    edges == 1
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Why a blended edge use has its fillet solver: the executive loads one for each blended
/// edge use before it classifies or builds a corner, and every edge use a corner names a
/// solver for is a blended one.
const SOLVER_OF_BLENDED_EDGEUSE: &str = "the executive loads a fillet solver for each blended edge use before it classifies or builds a corner, and the edge uses a corner takes solvers from are blended ones";

/// Why a fillet solver has its first edge use: each is built on the edge use it blends.
/// Why an Nx1 corner's gap has its other-side edge use and its face's extended surface once
/// it names an extended face: the corner's end sets all three together, when it builds the
/// extended surface and adds it to the session.
const GAP_EXTENSION_SET_TOGETHER: &str = "a gap's extended face, the edge use across it and the face's extended surface are set together, when the corner's end builds the extended surface and adds it";

/// Why a join corner holds the solver edge use the refusal names: the join is built on the
/// corner's solver edge uses, one per blend it joins, and names one of them.
const JOIN_EDGEUSES: &str = "a join corner holds its solver edge uses, one per blend it joins, and the refusal names one of them";

const SOLVER_ON_ITS_EDGEUSE: &str = "each fillet solver is built on the edge use it blends";

/// Why a corner id names a corner: the session hands out ids as indices of its corner
/// table, which only grows.
const CORNER_OF_ITS_ID: &str =
    "a corner id is an index of the session's corner table, which only grows";

/// A reviewed defect (section 6 of `docs/failure-codes-and-reproduction.md`): `why` says why
/// the missing thing is there. Status `SM_ERR_NULL_POINTER`, the fork's `NER`, as the phrase
/// cause it replaces had.
#[track_caller]
fn null_defect(op: &'static str, why: &'static str) -> SolidError {
    crate::error::Failure::new(op, crate::error::blend::BlendFailure::Defect { why })
        .with_status(crate::error::SM_ERR_NULL_POINTER)
        .into_error()
}

/// A reviewed defect, status `SM_ERR` (the default of a defect, as the cause it replaces had).
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    crate::error::Failure::new(op, crate::error::blend::BlendFailure::Defect { why }).into_error()
}

/// The target's edge use `id` without its edge: caller-body state.
fn edgeuse_without_edge(op: &'static str, id: EdgeuseId) -> SolidError {
    SolidError::blend_at(
        op,
        crate::error::blend::BlendFailure::EdgeUseWithoutEdge,
        EntityRef::Edgeuse(id),
    )
}

/// The target's edge `id` without a curve: caller-body state.
fn edge_without_curve(op: &'static str, id: EdgeId) -> SolidError {
    SolidError::blend_at(
        op,
        crate::error::blend::BlendFailure::EdgeWithoutCurve,
        EntityRef::Edge(id),
    )
}

pub use crate::blend::fillet_classification::FilletBody;
use crate::error::{TargetEdge, TargetFace, TargetVertex};

/// A reference to an actual object in a single executive's object store.
///
/// These identities are session-local. Bare solver/corner IDs and object values from
/// different sessions must not be mixed; they do not encode global provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FilletObject {
    /// The session's one actual executive.
    Executive,
    /// One of its actual B-reps.
    Body(FilletBody),
    /// Topology in that body's typed arena (different bodies never alias).
    Topology(FilletBody, EntityRef),
    /// The retained curve of an edge; separate from its topology identity.
    Curve(FilletBody, EdgeId),
    /// Actual curve retained by an intermediate edge.
    IntermediateCurve(EdgeId),
    /// An actual operation-owned curve copy with checked issued identity.
    InsertionCurve(insertion::curves::CurveBinding),
    /// Actual trim curve retained by an edge use.
    UvCurve(FilletBody, EdgeuseId),
    /// Actual intermediate edge-use trim curve.
    IntermediateUvCurve(EdgeuseId),
    /// Original Surface instance with checked body and geometry identity.
    Surface(insertion::geometry::SurfaceBinding),
    /// The current actual Surface of a body-qualified Face getter.
    FaceSurface(insertion::geometry::InsertionBody, FaceId),
    /// The actual intermediate B-rep allocated during face construction.
    IntermediateBrep,
    /// Actual topology in the separately allocated intermediate body.
    IntermediateTopology(EntityRef),
    /// A geometry retained in the pseudo-B-rep.
    Geometry(crate::blend::fillet_geom::p1::FilletGeomId),
    /// A concrete solver in the session's solver slots.
    Solver(FilletSolverId),
    /// A concrete corner in the session's corner slots.
    Corner(FilletCornerId),
    /// The actual retained executive topology intersector.
    Intersector,
    /// An actual retained cross-section generator.
    Generator(u32),
    /// An attribute owned by the session's actual attribute store.
    Attribute(AttributeHandle),
    /// The session's retained self-intersection handler.
    SelfIntersectionHandler,
    /// A caller-supplied fillet law retained by the session.
    Law(u32),
    /// A surface the corner code names in an error note (`RecordFilletError`).
    CornerError(ExecutiveErrorObject),
    /// A fillet surface or centre line a solver names in an error note
    /// (`SmFilletSolver::RecordFilletError`).
    SolverError(crate::blend::fillet_solver::p2::SolverErrorObject),
}

impl ClassObject for FilletObject {
    fn class_kind(&self) -> ClassObjectKind {
        match self {
            Self::Curve(..)
            | Self::IntermediateCurve(_)
            | Self::InsertionCurve(_)
            | Self::UvCurve(..)
            | Self::IntermediateUvCurve(_) => ClassObjectKind::Curve,
            Self::Surface(_) | Self::FaceSurface(..) => ClassObjectKind::Surface,
            Self::Topology(_, entity) | Self::IntermediateTopology(entity) => match entity {
                EntityRef::Vertex(_) => ClassObjectKind::Vertex,
                EntityRef::Edge(_) => ClassObjectKind::Edge,
                EntityRef::Face(_) => ClassObjectKind::Face,
                EntityRef::Region(_) => ClassObjectKind::Region,
                EntityRef::Loop(_) => ClassObjectKind::Loop,
                EntityRef::Edgeuse(_) => ClassObjectKind::Edgeuse,
                EntityRef::Vertexuse(_) => ClassObjectKind::Vertexuse,
                EntityRef::Faceuse(_) => ClassObjectKind::Faceuse,
                EntityRef::Loopuse(_) => ClassObjectKind::Loopuse,
                EntityRef::Brep(_) | EntityRef::Shell(_) => ClassObjectKind::Other,
            },
            _ => ClassObjectKind::Other,
        }
    }
}

impl SolutionObject for FilletObject {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Curve(..)
            | Self::IntermediateCurve(_)
            | Self::InsertionCurve(_)
            | Self::UvCurve(..)
            | Self::IntermediateUvCurve(_) => ObjectKind::Curve,
            Self::Surface(_) | Self::FaceSurface(..) => ObjectKind::Surface,
            Self::Topology(_, EntityRef::Vertex(_))
            | Self::IntermediateTopology(EntityRef::Vertex(_)) => ObjectKind::Vertex,
            Self::Topology(_, EntityRef::Edge(_))
            | Self::IntermediateTopology(EntityRef::Edge(_)) => ObjectKind::Edge,
            Self::Topology(_, EntityRef::Face(_))
            | Self::IntermediateTopology(EntityRef::Face(_)) => ObjectKind::Face,
            _ => ObjectKind::Other,
        }
    }
}

/// A fillet session object as the caller's entity it is, when it is one (an object of the
/// session's target body): the mapping a refusal's site uses.
pub trait OfFilletObject: Sized {
    /// The caller's entity `object` is: `Some` only for one of the session's target body.
    fn of_fillet_object(object: &FilletObject) -> Option<Self>;
}

/// The topology of the caller's body a blend object is, when it is that: an object of the
/// fillet session's target body ([`crate::blend::fillet_classification::FilletBody::Target`]).
fn target_entity(object: &FilletObject) -> Option<EntityRef> {
    match *object {
        FilletObject::Topology(FilletBody::Target, entity) => Some(entity),
        _ => None,
    }
}

impl OfFilletObject for TargetEdge {
    /// The edge of the caller's body a blend object is: `Some` only for an edge of the fillet
    /// session's target body.
    fn of_fillet_object(object: &FilletObject) -> Option<Self> {
        match target_entity(object)? {
            EntityRef::Edge(e) => Some(Self::of_target(e)),
            _ => None,
        }
    }
}

impl OfFilletObject for TargetFace {
    /// The face of the caller's body a blend object is: `Some` only for a face of the fillet
    /// session's target body.
    fn of_fillet_object(object: &FilletObject) -> Option<Self> {
        match target_entity(object)? {
            EntityRef::Face(f) => Some(Self::of_target(f)),
            _ => None,
        }
    }
}

impl OfFilletObject for TargetVertex {
    /// The vertex of the caller's body a blend object is: `Some` only for a vertex of the
    /// fillet session's target body.
    fn of_fillet_object(object: &FilletObject) -> Option<Self> {
        match target_entity(object)? {
            EntityRef::Vertex(v) => Some(Self::of_target(v)),
            _ => None,
        }
    }
}

/// An owned concrete solver, including its one authoritative mutable base.
#[derive(Debug)]
pub enum SolverObject {
    /// `SmConstantRadiusFS` / its assisted implementation.
    ConstantRadius(Box<ConstantRadiusFs>),
    /// `SmConstantDistanceFS`.
    ConstantDistance(Box<ConstantDistanceFs>),
    /// `SmVariableRadiusFS`, retaining its actual radius law.
    VariableRadius(Box<VariableRadiusFs>),
    /// `SmSurfaceSurfaceFS`.
    SurfaceSurface(Box<SurfaceSurfaceFs>),
}

impl SolverObject {
    /// Borrow the base of this actual concrete solver.
    #[must_use]
    pub fn base(&self) -> &FilletSolver {
        match self {
            Self::ConstantRadius(solver) => &solver.solver,
            Self::ConstantDistance(solver) => &solver.solver,
            Self::VariableRadius(solver) => &solver.curve_based.solver,
            Self::SurfaceSurface(solver) => &solver.base.solver,
        }
    }

    /// `GetSolverType` of this actual concrete solver (the derived class's override).
    ///
    /// # Errors
    /// Those of the concrete solver's [`FilletSolverOps::solver_type`].
    pub fn solver_type(&self) -> Result<FilletSolverType> {
        match self {
            Self::ConstantRadius(solver) => FilletSolverOps::solver_type(solver.as_ref()),
            Self::ConstantDistance(solver) => FilletSolverOps::solver_type(solver.as_ref()),
            Self::VariableRadius(solver) => FilletSolverOps::solver_type(solver.as_ref()),
            Self::SurfaceSurface(solver) => FilletSolverOps::solver_type(solver.as_ref()),
        }
    }

    /// Not upstream (#15906): the fixed offset distances of a constant-radius solver's two
    /// surfaces ([`ConstantRadiusFs::oriented_offsets`]); `None` for a solver whose offsets
    /// change along the blend (constant distance: its offset is solved at each section;
    /// variable radius: its law's).
    ///
    /// # Errors
    /// Those of [`ConstantRadiusFs::oriented_offsets`].
    pub fn constant_offsets(&self) -> Result<Option<[f64; 2]>> {
        match self {
            Self::ConstantRadius(solver) => Ok(Some(solver.oriented_offsets()?)),
            Self::SurfaceSurface(solver) => Ok(Some(solver.base.oriented_offsets()?)),
            Self::ConstantDistance(_) | Self::VariableRadius(_) => Ok(None),
        }
    }

    /// Borrow the same base for a native member write.
    pub fn base_mut(&mut self) -> &mut FilletSolver {
        match self {
            Self::ConstantRadius(solver) => &mut solver.solver,
            Self::ConstantDistance(solver) => &mut solver.solver,
            Self::VariableRadius(solver) => &mut solver.curve_based.solver,
            Self::SurfaceSurface(solver) => &mut solver.base.solver,
        }
    }
}

/// A surface/surface fillet's second base B-rep when its face is not in the target
/// (upstream `pBaseFace->GetBrep()` of the second rail), with its issued identity and
/// the intersector its rails merge through (see `session::surface`).
#[derive(Debug)]
struct SecondBase<'target> {
    body: &'target mut Brep,
    serial: u64,
    intersector:
        Option<crate::boolean::topology_intersector::p1::TopologyIntersector<FilletObject>>,
}

/// WR-459: the target's edges before filleting, each with its end vertices
/// (`edge::vertices`): the clean-up keeps an edge by its id only while it has those ends.
type CleanupKeptEdges = BTreeMap<EdgeId, Vec<Option<VertexId>>>;

/// (not upstream) How a chamfer's sizes are measured
/// ([`FilletSession::set_chamfers_as_before`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChamferMeasure {
    /// The sizes asked: a knife edge's distances along its faces from the edge, as on any other
    /// edge.
    Exact,
    /// As designs saved before were built: a knife edge's equal distances as the chord between
    /// the contacts of the ball of radius the distance.
    AsBefore,
}

/// Whether a round that meets no other may roll over a smooth far edge where its ball touches
/// the face beside it past that face's end (`tangent_rollover::sides_wholly_off`), and any round
/// onto two sharp rims that carry its ball only together (`tangent_rollover::rails_wholly_past`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PastWalls {
    /// It may, and none has.
    Allowed,
    /// A side of a round has.
    Taken,
    /// It may not ([`FilletSession::withhold_rolls_past_walls`]).
    Withheld,
}

/// Owned objects and the target borrowed by the executive.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // each an independent switch or note of the session
struct SessionObjects<'target> {
    target: &'target mut Brep,
    second_base: Option<SecondBase<'target>>,
    pseudo: FilletBrep,
    intermediate: Option<Brep>,
    insertion_curves: insertion::curves::InsertionCurves,
    notification_records: crate::topology::topology::NotifyRecords,
    solvers: Vec<Option<SolverObject>>,
    corners: Vec<FilletCorner>,
    generators: Vec<FilletSurfaceGenerator>,
    laws: Vec<FilletLaw>,
    /// (not upstream) Held where an edge this session blends is a concave knife edge
    /// ([`SessionObjects::blend_cusp`]).
    cusps: Option<crate::topology::edgeuse::p2::CuspScope>,
    attributes: AttributeStore,
    /// (not upstream) The target's and the second base's own attribute stores as the
    /// session took them, put back by `Drop` if handing the session's back fails.
    attributes_before: (AttributeStore, AttributeStore),
    merge_attributes: Option<Vec<AttributeHandle>>,
    /// WR-459: the target's edges, each with its end vertices, before filleting, kept by
    /// the clean-up.
    cleanup_kept: Option<CleanupKeptEdges>,
    /// WR-459 (#17169): the marks ([`ids::FILLET_TARGET_FACE`]) the session set on the
    /// target's faces before filleting, which the clean-up reads to leave the target's own
    /// faces, and which are removed when filleting ends.
    cleanup_face_marks: Vec<AttributeHandle>,
    /// (not upstream, tangency-labs/solidcore#3771) Each marked target face's own tolerance, at
    /// the place its mark names, as it was before the fillet's faces were merged into the
    /// target's; empty until then.
    target_face_tolerances: Vec<f64>,
    /// WR-661: the target's boundary (lamina edges) and faces before filleting, which an
    /// open result must keep to be kept ([`finish::OpenInput`]).
    open_input: finish::OpenInput,
    /// The target's vertices before filleting: those after it that are not among them are the
    /// fillet's (on its faces, or where it split the target's edges), placed on their faces'
    /// corners after the merge (`boolean::merge::p1::place_vertices_on_face_corners`).
    vertices_before: BTreeSet<VertexId>,
    extended_surfaces: BTreeMap<FaceId, Surface>,
    edge_caches: BTreeMap<EdgeId, CurveCache<FilletObject>>,
    target_serial: u64,
    self_intersection_handler: Option<MakeSurfaceBlendSih>,
    curve_blend_self_intersection_handler: Option<MakeCurveBlendSih>,
    /// How a blend corner's Turn is made ([`FilletSession::set_turns`]; the fork's
    /// `m_bSweptTurns`, WR-697, is [`TurnChoice::Swept`]).
    turns: crate::blend::blend_corner::TurnChoice,
    /// Not upstream: per-edge (and optionally per-vertex) turn overrides
    /// `(edge, vertex, turn, order)` ([`FilletSession::set_edge_turns`]). When non-empty, each
    /// `BlendCornerEvent::Turn` corner picks the [`TurnChoice`] of whichever matching blended
    /// edge at the vertex has the highest `order` (so earlier rounds re-blended with a later
    /// round keep their own turn choice at corners they already formed, even if cleanup merged
    /// collinear picks with different turns into one edge).
    edge_turns: Vec<(
        EdgeId,
        Option<VertexId>,
        crate::blend::blend_corner::TurnChoice,
        u32,
    )>,
    /// Not upstream (#10876): note the blend corner's Roll-over corners the corners step
    /// refuses ([`FilletSession::set_roll_over_classify`]).
    roll_over_classify: bool,
    /// Not upstream: see [`PastWalls`].
    past_walls: PastWalls,
    /// Not upstream: see [`FilletSession::bar_rolls_onto`].
    not_beyond_an_edge: Vec<FaceId>,
    /// Not upstream (#10876): the Roll-over corners noted.
    roll_overs: Vec<crate::blend::blend_corner::rollover::RollOver>,
    /// Not upstream (#10876): the session is the Roll-over's second pass
    /// ([`FilletSession::set_roll_over_pass`]), and its vertices V, the corners where the
    /// concave chain meets the cliff (empty: not the second pass).
    roll_over_ends: Vec<VertexId>,
    /// Not upstream (#16948): the pieces of the round's edges whose ball rides an edge up to the
    /// point where the face beside it closes ([`FilletSession::set_point_rides`]).
    point_rides: Vec<crate::blend::ride_to_point::PointRide>,
    /// Not upstream (#36542): what the rails' classifications read of the target's faces, kept
    /// from one rail to the next while the target is not written.
    rail_faces: crate::query::face::p2::FaceClassifyCaches,
    /// Not upstream (T-4583): the rounds of several whose rail rolls over onto a face that no
    /// face at an open end of their edge meets, each with the largest radius that rolls no rail
    /// (`tangent_rollover::rolled_end_unbuilt`); refused by
    /// `FilletExecutive::refuse_rolled_ends_unbuilt`.
    rolled_ends_unbuilt: Vec<(FilletSolverId, f64)>,
    /// Not upstream (#16404): the point of the first vertex where the corners step found a
    /// face beside a blended edge closing to a point
    /// ([`crate::blend::fillet_corner::p3::face_closes_to_a_point`]).
    narrowing_vertex: Option<crate::math::Point3>,
    /// Not upstream (T-5710): where the face closing at [`Self::narrowing_vertex`] lies between
    /// two walls that touch along a line through it, the widest that face is beside the blend
    /// ([`crate::blend::fillet_corner::p3::walls_touch_beside_closing_face`]).
    narrowing_walls_gap: Option<f64>,
    /// Not upstream (T-5606): the corners step asked the blend corner for a swept Turn where
    /// the choice was Auto ([`FilletSession::auto_turn_asked`]).
    auto_turn_asked: bool,
    /// Not upstream: the corners step came to a blend corner whose event is a Turn, the one
    /// kind of corner whose making reads the turn choice ([`FilletSession::met_a_turn`]).
    met_a_turn: bool,
    /// Not upstream (solidcraft#20018): sides roll over at a joint of the blend too
    /// ([`FilletSession::set_roll_over_at_joints`]).
    roll_over_at_joints: bool,
    /// A tube a concave round can't keep is the caller's to join back
    /// ([`FilletSession::set_tubes_left_to_caller`]).
    tubes_left_to_caller: bool,
    /// Not upstream (solidcraft#20018): a side was kept on its own face because its rail comes
    /// onto it at a joint ([`FilletSession::kept_a_side_at_a_joint`]).
    kept_a_side_at_a_joint: bool,
    /// The fork's `m_vSetBackVertices` (`AddSetBackVertex`; WR-697, 79d4763): the
    /// vertices the caller sets back, where no Ball is built.
    set_back_vertices: Vec<VertexId>,
    /// The fork's `m_vSetBackFills` (`SetSetBackFill`; smlib#104 61547af): the corners
    /// asked to be set back, before the corners are made.
    set_back_fills: Vec<crate::blend::blend_corner::setback::SetBackFill>,
    /// The fork's `m_vRadiusCornerSurfaces` and `m_vRadiusCornerPieces` (6eecf04, 58d03ef):
    /// the fillet surfaces noted before the merge where their radius law turns, which the
    /// split after it finds again ([`law_corners`]).
    radius_corner_surfaces: Vec<law_corners::RadiusCornerSurface>,
    /// Not the fork's (tangency-labs/solidcraft#29652): each round built exactly at its law's
    /// corners in the intermediate body, before the trim at the creases, with a face it was
    /// built into there ([`law_corners`]).
    round_faces: Vec<(crate::blend::fillet_geom::p1::FilletGeomId, FaceId)>,
    /// (not upstream) The last Setback refusal noted, as data, for `DoFilleting` to return
    /// once its later steps have made it their own failure (`edge_refusals`).
    setback_refusal: Option<crate::blend::blend_refusal::BlendRefusal>,
    /// (not upstream, #2489) The marks of the faces the session made, while
    /// `Kernel::blend_face_log` is on (`blend_face_log`).
    blend_face_marks: Vec<AttributeHandle>,
    /// The corner type of chamfers meeting at a vertex (`set_chamfer_corner`; WR-716),
    /// `None` where the caller asked none.
    chamfer_corner: Option<crate::blend::blend_corner::BlendChamferCorner>,
    band_cut_cache: Option<band_cuts::BandCutCache>,
    /// (not upstream) The edges `prepare_chamfers_along` chamfered as knife edges by the ball
    /// ([`FilletSession::set_chamfers_as_before`]): equal distances, the chord between the
    /// contacts of the ball of that radius, kept as the linear section on offsets equal to the
    /// distance. Their solvers keep no chamfer definition (there is no wedge), so
    /// [`FilletSession::chamfer_fit`] reads them here.
    knife_chamfers: Vec<EdgeId>,
    /// (not upstream, T-7073) The edges of open chains `prepare_chamfers_along` holds station by
    /// station, which main keeps on one offset: the held chamfer's room checks
    /// (`check_station_room`) are theirs alone.
    open_held_chamfers: Vec<EdgeId>,
    /// (not upstream, #36730) The edges beside a curved face that keep their own offset where
    /// their chain's edges between planes have another (`steady_beside_planes`).
    own_offset_chamfers: Vec<EdgeId>,
    /// (not upstream) How knife edges take a chamfer's distances
    /// ([`FilletSession::set_chamfers_as_before`]).
    measure: ChamferMeasure,
    /// (not upstream, #22798) The blends whose bands the band check found crossing only past
    /// free ends of their edges, edges that share no vertex
    /// ([`FilletSession::bands_crossing_past_ends`]): their target edges, two by two. Set where
    /// those crossings were the check's only refusal; empty otherwise.
    bands_crossing_past_ends: Vec<EdgeId>,
    /// (not upstream, #24996) The pairs of blends one of whose rails lies on the other's
    /// run-on past a free end of the other's edge, which the band check passed
    /// ([`FilletSession::run_ons_along_rails`]): their target edges, two by two.
    run_ons_along_rails: Vec<EdgeId>,
    /// (not upstream, #19967) [`FilletSession::bands_meeting_at_free_ends`].
    bands_meeting_at_free_ends: Vec<EdgeId>,
}

impl SessionObjects<'_> {
    /// (not upstream, #21937) Whether the band of solver `from`, on `edge`, runs on past its
    /// end at `at` onto material it keeps: along the tangent chain of blended convex edges
    /// that go on smoothly from it there (one at each vertex; none where two do), the first
    /// whose band keeps material behind some section of it ([`band_cuts::band_sections`]).
    /// A chain that ends, closes or turns concave keeps none.
    ///
    /// # Errors
    /// Those of the topology walks, the tangents and the sections.
    fn band_kept_beyond(
        &mut self,
        k: &Kernel,
        from: usize,
        edge: EdgeId,
        at: VertexId,
    ) -> Result<bool> {
        let mut visited = vec![from];
        let (mut edge, mut at) = (edge, at);
        for _ in 0..self.solvers.len() {
            let mut next: Option<(usize, EdgeId)> = None;
            for (i, slot) in self.solvers.iter().enumerate() {
                let Some(other) = slot.as_ref() else {
                    continue;
                };
                if visited.contains(&i) {
                    continue;
                }
                let Some(eu) = other.base().edgeuse(0)? else {
                    continue;
                };
                let Some(e) = crate::topology::edgeuse::p1::edge(self.target, eu)? else {
                    continue;
                };
                let ends = [
                    crate::topology::edge::start_vertex(self.target, e)?,
                    crate::topology::edge::end_vertex(self.target, e)?,
                ];
                if e == edge
                    || !ends.contains(&Some(at))
                    || !band_cuts::runs_on_smoothly(k, self.target, edge, e, at)?
                {
                    continue;
                }
                if next.is_some() {
                    return Ok(false);
                }
                next = Some((i, e));
            }
            let Some((i, e)) = next else {
                return Ok(false);
            };
            if !crate::blend::fillet_solver::p5::edge_bounds_material(self.target, e)?
                || crate::blend::fillet_solver::p5::is_concave_edge(k, self.target, e)?
            {
                return Ok(false);
            }
            let Some(solver) = self.solvers.get_mut(i).and_then(Option::as_mut) else {
                return Ok(false);
            };
            let Some(sections) =
                band_cuts::band_sections(k, self.target, solver, &mut self.band_cut_cache)?
            else {
                return Ok(false);
            };
            if sections.keeps_somewhere() {
                return Ok(true);
            }
            visited.push(i);
            let Some(far) = crate::topology::edge::other_vertex(self.target, e, Some(at))? else {
                return Ok(false);
            };
            (edge, at) = (e, far);
        }
        Ok(false)
    }

    /// Returns the shared tight-corner bridge for `id` if a corner in `self.corners` was
    /// classified as [`BlendCornerEvent::TightCornerJoin`] for it.
    fn tight_corner_bridge_for_solver(
        &self,
        id: FilletSolverId,
    ) -> Option<std::sync::Arc<crate::blend::blend_corner::tight_corner::TightCornerBridge>> {
        self.corners.iter().find_map(|c| {
            c.tight_corner
                .as_ref()
                .filter(|tc| tc.bridge.bridge_solver == id)
                .map(|tc| std::sync::Arc::clone(&tc.bridge))
        })
    }

    /// Disarms any classified [`BlendCornerEvent::TightCornerJoin`] corners so a post-match
    /// build failure falls back cleanly to `refuse_irregular_balls`.
    fn clear_tight_corner_bridges(&mut self) {
        for corner in &mut self.corners {
            if corner
                .blend
                .is_some_and(crate::blend::blend_corner::BlendCorner::is_tight_corner_join)
            {
                if let Some(blend) = corner.blend.as_mut() {
                    blend.event = crate::blend::blend_corner::BlendCornerEvent::Join;
                }
                corner.tight_corner = None;
            }
        }
    }
    /// The edges of the session's blends other than solver `id`'s: where a chain runs on into
    /// the next round.
    fn other_blends_edges(&mut self, id: FilletSolverId) -> Result<Vec<EdgeId>> {
        let mut joined = Vec::new();
        for (index, other) in self.solvers.iter_mut().enumerate() {
            let Some(other) = other.as_mut() else {
                continue;
            };
            if index == id.0 as usize {
                continue;
            }
            if let Some(use0) = ball_regular::ops_of(other).solver().edgeuse(0)? {
                if let Some(e) = crate::topology::edgeuse::p1::edge(self.target, use0)? {
                    joined.push(e);
                }
            }
        }
        Ok(joined)
    }

    fn intermediate_identity(&self, entity: EntityRef) -> Result<crate::geom::object::ObjectRef> {
        let body = self
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let serial = body
            .notify_serial()
            .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
        Ok(crate::topology::brep::p3::topology_ref(serial, entity))
    }
    fn fillet_surface(
        &self,
        geom: crate::blend::fillet_geom::p1::FilletGeomId,
    ) -> Result<Option<&Surface>> {
        use crate::blend::fillet_geom::p1::{FilletSurfaceOwner, FilletSurfaceStorage};
        let geometry = self.pseudo.geom(geom)?;
        // Before installation no intermediate body may exist yet.
        let owner = match geometry.fillet_surface {
            Some(FilletSurfaceStorage::ManagedFace { .. }) => Some(FilletSurfaceOwner {
                identity: self.intermediate_identity(EntityRef::Brep(
                    crate::topology::BrepId::from_index(0),
                ))?,
                body: self
                    .intermediate
                    .as_ref()
                    .ok_or_else(|| invalid("managed surface body is not allocated"))?,
            }),
            _ => None,
        };
        geometry.fillet_surface(owner)
    }
    fn mapping_edge(
        &self,
        object: FilletObject,
    ) -> Result<&crate::blend::fillet_geom::p1::FilletEdge> {
        let FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edge(edge)) = object else {
            return Err(invalid("mapping edge is not actual pseudo topology"));
        };
        self.pseudo.fillet_edge(edge)
    }

    fn solver(&self, id: FilletSolverId) -> Result<&SolverObject> {
        self.solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("solver is not live in this session"))
    }

    fn solver_mut(&mut self, id: FilletSolverId) -> Result<&mut SolverObject> {
        self.solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))
    }

    /// An additional planar straight-band overlap certificate (both parallel
    /// and opposing non-parallel lines), including when current rails have
    /// passed completely beyond the opposite edges. A missing certificate
    /// leaves the independent rail checks to decide their geometry.
    fn planar_bands_overlap(
        &mut self,
        k: &Kernel,
        pair: [FilletObject; 2],
        face: FaceId,
        blended: &[EdgeId],
        solvers: &[FilletObject],
    ) -> Result<bool> {
        let [FilletObject::Solver(ia), FilletObject::Solver(ib)] = pair else {
            return Err(invalid("object is not a solver"));
        };
        let contact = {
            let solvers_ref = &self.solvers;
            let solver_of = |id: FilletSolverId| -> Result<&SolverObject> {
                solvers_ref
                    .get(id.0 as usize)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| invalid("solver is not live in this session"))
            };
            let (a, b) = (solver_of(ia)?, solver_of(ib)?);
            let rail_on_face = |solver: &SolverObject| -> Result<Option<usize>> {
                for rail in 0..2 {
                    if let Some(use_) = solver.base().edgeuse(rail)? {
                        if crate::topology::edgeuse::p1::face(self.target, use_)? == Some(face) {
                            return Ok(Some(rail));
                        }
                    }
                }
                Ok(None)
            };
            let (Some(rail_a), Some(rail_b)) = (rail_on_face(a)?, rail_on_face(b)?) else {
                return Ok(false);
            };
            let mut corners = Vec::new();
            for &object in solvers {
                let FilletObject::Solver(id) = object else {
                    return Err(invalid("object is not a solver"));
                };
                if id == ia || id == ib {
                    continue;
                }
                if let Some(corner) = planar_bands::corner_band(self.target, solver_of(id)?, face)?
                {
                    corners.push(corner);
                }
            }
            planar_bands::retained_contact(
                k,
                self.target,
                a,
                b,
                [rail_a, rail_b],
                blended,
                &corners,
                true,
            )?
        };
        let Some(contact) = contact else {
            return Ok(false);
        };
        if sample_off_face(k, self.target, contact.face, contact.at)? {
            return Ok(false);
        }
        Ok(contact.overlapping)
    }
    /// `pFilletSolver->CalcFilletGeom()`; the solver's `RecordFilletError` notes are
    /// replayed into the executive's record (`m_pExecutive->NoteFilletError`). Not upstream:
    /// the pieces of the solver's planned end are then made from the traced geometry
    /// (`planned_end`), here, so that every entry that builds a solver's geometry (the
    /// executive's stage, the single-solver stage and the surfacing loop) builds the same.
    fn calc_solver_geometry(
        &mut self,
        k: &mut Kernel,
        id: FilletSolverId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let mut note = ErrorInfo::default();
        let result = self.calc_solver_geometry_noting(k, id, executive, &mut note);
        replay_solver_error(&mut executive.error, &note);
        let Err(error) = result else {
            return self.apply_end_plans(k, id, executive);
        };
        // not upstream (#18506): a round whose trace found no point, refused where its ball
        // runs off a face it rolls on
        let Some(Some(solver)) = self.solvers.get_mut(id.0 as usize) else {
            return Err(error);
        };
        Err(edge_refusals::untraced_round_leaves_its_face(
            k,
            self.target,
            solver,
            executive,
            error,
        )?)
    }

    fn calc_solver_geometry_noting(
        &mut self,
        k: &Kernel,
        id: FilletSolverId,
        executive: &FilletExecutive<FilletObject>,
        note: &mut ErrorInfo<crate::blend::fillet_solver::p2::SolverErrorObject>,
    ) -> Result<()> {
        let index = id.0 as usize;
        if index >= self.solvers.len() {
            return Err(invalid("solver is not live in this session"));
        }
        if let Some(bridge) = self.tight_corner_bridge_for_solver(id) {
            let solver = self
                .solvers
                .get(index)
                .and_then(Option::as_ref)
                .ok_or_else(|| invalid("solver is not live in this session"))?;
            return crate::blend::blend_corner::tight_corner::build_bridge_solver_geom(
                k,
                self.target,
                &mut self.pseudo,
                &bridge,
                solver.base(),
            );
        }
        let (before, rest) = self.solvers.split_at_mut(index);
        let (current, after) = rest
            .split_first_mut()
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let current = current
            .as_mut()
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let mut context = SessionGeometryContext {
            current: id,
            before,
            after,
            executive,
            corners: &mut self.corners,
        };
        match current {
            SolverObject::ConstantRadius(solver) => FilletSolver::calc_fillet_geom_with_context(
                solver.as_mut(),
                k,
                self.target,
                &mut self.pseudo,
                &mut context,
                note,
            ),
            // `SmVariableRadiusFS` inherits `SmFilletSolver::CalcFilletGeom`.
            SolverObject::VariableRadius(solver) => FilletSolver::calc_fillet_geom_with_context(
                solver.as_mut(),
                k,
                self.target,
                &mut self.pseudo,
                &mut context,
                note,
            ),
            // `SmConstantDistanceFS` inherits `SmFilletSolver::CalcFilletGeom`.
            SolverObject::ConstantDistance(solver) => FilletSolver::calc_fillet_geom_with_context(
                solver.as_mut(),
                k,
                self.target,
                &mut self.pseudo,
                &mut context,
                note,
            ),
            // SmSurfaceSurfaceFS::CalcFilletGeom
            SolverObject::SurfaceSurface(solver) => solver.calc_fillet_geom_with_context(
                k,
                &mut crate::blend::fillet_standard_solver::surface_surface::BaseBodies {
                    target: self.target,
                    second: self.second_base.as_mut().map(|base| &mut *base.body),
                },
                &mut self.pseudo,
                &mut surface::SurfaceSurfaceSession {
                    corners: &self.corners,
                },
            ),
        }
    }
}

/// The retained virtual operations of a concrete solver.
fn live_solver_ops(solver: &mut SolverObject) -> &mut dyn FilletSolverOps {
    match solver {
        SolverObject::ConstantRadius(solver) => solver.as_mut(),
        SolverObject::VariableRadius(solver) => solver.as_mut(),
        SolverObject::ConstantDistance(solver) => solver.as_mut(),
        SolverObject::SurfaceSurface(solver) => solver.as_mut(),
    }
}

/// The retained solvers of every fillet geometry at pseudo vertex `fv`, with their
/// actual identities, for the corner-vertex calculators.
impl LawIntervalSolvers for [Option<SolverObject>] {
    fn variable_radius_mut(&mut self, id: FilletSolverId) -> Result<Option<&mut VariableRadiusFs>> {
        let solver = self
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("fillet geometry solver is not live"))?;
        // pThisFS->OffsetRadiiCanChange() (FALSE for SmConstantRadiusFS), then the
        // SM_CAST_PTR(SmVariableRadiusFS, pThisFS) that only a variable-radius solver passes.
        match solver {
            SolverObject::VariableRadius(vrfs) => {
                if !vrfs.offset_radii_can_change()? {
                    return Ok(None);
                }
                Ok(Some(vrfs))
            }
            _ => Ok(None),
        }
    }
}

/// The session's solver slots, and the executive's edge-use map where it is at hand, as
/// the blend corner's Swept turn reads them (WR-697).
struct SweptSessionSolvers<'s> {
    solvers: &'s [Option<SolverObject>],
    executive: Option<&'s FilletExecutive<FilletObject>>,
}

impl SweptSessionSolvers<'_> {
    fn live(&self, eu: EdgeuseId) -> Result<&SolverObject> {
        let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
        let Some(FilletObject::Solver(id)) = self
            .executive
            .and_then(|executive| executive.fillet_solver_of_edgeuse(object))
        else {
            return Err(null_defect(
                "SmBlendCorner::Classify",
                SOLVER_OF_BLENDED_EDGEUSE,
            ));
        };
        self.solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("swept turn solver is not live"))
    }
}

impl crate::blend::blend_corner::swept::SweptSolvers for SweptSessionSolvers<'_> {
    fn solver_of_edgeuse(&self, eu: EdgeuseId) -> Result<&FilletSolver> {
        Ok(self.live(eu)?.base())
    }
    fn offset_radii_can_change(&self, eu: EdgeuseId) -> Result<bool> {
        match self.live(eu)? {
            SolverObject::ConstantRadius(s) => FilletSolverOps::offset_radii_can_change(&**s),
            SolverObject::VariableRadius(s) => FilletSolverOps::offset_radii_can_change(&**s),
            SolverObject::ConstantDistance(s) => FilletSolverOps::offset_radii_can_change(&**s),
            SolverObject::SurfaceSurface(s) => FilletSolverOps::offset_radii_can_change(&**s),
        }
    }
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver> {
        self.solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .map(SolverObject::base)
            .ok_or_else(|| invalid("swept turn solver is not live"))
    }
    fn constant_offsets(&self, id: FilletSolverId) -> Result<Option<[f64; 2]>> {
        self.solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("swept turn solver is not live"))?
            .constant_offsets()
    }
}

impl SweptSessionSolvers<'_> {
    fn slot(&self, id: FilletSolverId) -> Result<&SolverObject> {
        self.solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("ball solver is not live"))
    }
}

impl crate::blend::blend_corner::ball::BallSolvers for SweptSessionSolvers<'_> {
    fn solver_of_edgeuse(&self, eu: EdgeuseId) -> Result<Option<FilletSolverId>> {
        let executive = self
            .executive
            .ok_or_else(|| invalid("ball solver lookup without the executive"))?;
        let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
        match executive.fillet_solver_of_edgeuse(object) {
            Some(FilletObject::Solver(id)) => Ok(Some(id)),
            None => Ok(None),
            Some(_) => Err(invalid("edge use does not name an actual solver")),
        }
    }
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver> {
        Ok(self.slot(id)?.base())
    }
    fn solver_type(&self, id: FilletSolverId) -> Result<FilletSolverType> {
        self.slot(id)?.solver_type()
    }
    fn offset_radii_can_change(&self, id: FilletSolverId) -> Result<bool> {
        match self.slot(id)? {
            SolverObject::ConstantRadius(s) => FilletSolverOps::offset_radii_can_change(&**s),
            SolverObject::VariableRadius(s) => FilletSolverOps::offset_radii_can_change(&**s),
            SolverObject::ConstantDistance(s) => FilletSolverOps::offset_radii_can_change(&**s),
            SolverObject::SurfaceSurface(s) => FilletSolverOps::offset_radii_can_change(&**s),
        }
    }
}

/// The live objects a Setback's fill reaches: the solvers as [`SweptSessionSolvers`] reads
/// them, and (to grow its setbacks beside curved faces, solidcore#2343) the concrete solvers'
/// `CalcSetBackVert` of its setback vertices.
struct SetbackSessionSolvers<'s> {
    solvers: &'s mut [Option<SolverObject>],
    executive: &'s FilletExecutive<FilletObject>,
    corner: FilletCornerId,
}

impl SetbackSessionSolvers<'_> {
    fn lookup(&self) -> SweptSessionSolvers<'_> {
        SweptSessionSolvers {
            solvers: &*self.solvers,
            executive: Some(self.executive),
        }
    }
}

impl crate::blend::blend_corner::ball::BallSolvers for SetbackSessionSolvers<'_> {
    fn solver_of_edgeuse(&self, eu: EdgeuseId) -> Result<Option<FilletSolverId>> {
        crate::blend::blend_corner::ball::BallSolvers::solver_of_edgeuse(&self.lookup(), eu)
    }
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver> {
        self.solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .map(SolverObject::base)
            .ok_or_else(|| invalid("setback solver is not live"))
    }
    fn solver_type(&self, id: FilletSolverId) -> Result<FilletSolverType> {
        crate::blend::blend_corner::ball::BallSolvers::solver_type(&self.lookup(), id)
    }
    fn offset_radii_can_change(&self, id: FilletSolverId) -> Result<bool> {
        crate::blend::blend_corner::ball::BallSolvers::offset_radii_can_change(&self.lookup(), id)
    }
}

impl crate::blend::blend_corner::setback::SetbackSolvers for SetbackSessionSolvers<'_> {
    fn calc_set_back_vert(
        &mut self,
        k: &Kernel,
        target: &Brep,
        pseudo: &mut FilletBrep,
        corner: &FilletCorner,
        fv: VertexId,
    ) -> Result<()> {
        let live = live_vertex_solvers(pseudo, self.solvers, fv)?;
        pseudo.calc_set_back_vert_with_live_solvers(
            k,
            fv,
            CornerLookup {
                this: Some((Some(self.corner), corner)),
                ..CornerLookup::default()
            },
            live,
            target,
        )
    }
}

impl crate::blend::blend_corner::chamfer::ChamferSolvers for SweptSessionSolvers<'_> {
    fn chamfer_solver(
        &self,
        b: &Brep,
        eu: EdgeuseId,
    ) -> Result<
        Option<(
            &FilletSolver,
            Option<crate::blend::blend_corner::chamfer::ChamferSizeKind>,
        )>,
    > {
        use crate::blend::blend_corner::chamfer::ChamferSizeKind;
        let executive = self
            .executive
            .ok_or_else(|| invalid("chamfer solver lookup without the executive"))?;
        let of = |eu: EdgeuseId| {
            let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
            match executive.fillet_solver_of_edgeuse(object) {
                Some(FilletObject::Solver(id)) => Some(id),
                _ => None,
            }
        };
        let id = match of(eu) {
            Some(id) => Some(id),
            None => crate::topology::edgeuse::p1::mate(b, eu)?.and_then(of),
        };
        let Some(id) = id else {
            return Ok(None);
        };
        let slot = self
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("chamfer solver is not live"))?;
        let size = match slot {
            SolverObject::ConstantRadius(s) if !FilletSolverOps::offset_radii_can_change(&**s)? => {
                Some(ChamferSizeKind::Offsets)
            }
            SolverObject::ConstantDistance(s) if s.solver.station_size().is_none() => {
                Some(ChamferSizeKind::Chord(s.distance()))
            }
            _ => None,
        };
        Ok(Some((slot.base(), size)))
    }
}

/// The fork's Setback noting why it refused at its vertex (`SetBackNotBuilt`, its
/// `NoteError(m_cpVertex, SM_FIL_FAILURE, ..)`), and the setback that builds
/// (`NoteFitSetBack`) where it names one.
fn note_setback_refusal(
    executive: &mut FilletExecutive<FilletObject>,
    target: &Brep,
    vertex: Option<VertexId>,
    refusal: &crate::blend::blend_corner::setback::SetbackRefusal,
) {
    if let Some(fit) = refusal.fit_setback {
        executive.fit_setback = fit;
    }
    let location = vertex.and_then(|v| crate::topology::vertex::point(target, v).ok());
    executive.error.note_vertex_error(
        vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
        location,
        crate::blend::fillet_geom::p1::FilStatus::Failure,
        refusal.error,
        Some(&refusal.comment),
    );
}

/// Notes at its vertex why the Mitre turn that ends on its end face is refused at `step`
/// ([`crate::blend::blend_corner::end_face_mitre`]): a corner not supported, in the step's
/// words, so the executive keeps that reason over its own note of the stage that failed.
fn note_end_face_mitre_refusal(
    executive: &mut FilletExecutive<FilletObject>,
    target: &Brep,
    vertex: Option<VertexId>,
    step: crate::error::blend::CornerStep,
) {
    let location = vertex.and_then(|v| crate::topology::vertex::point(target, v).ok());
    executive.error.note_vertex_error(
        vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
        location,
        crate::blend::fillet_geom::p1::FilStatus::Failure,
        crate::blend::fillet_geom::p1::FilletErrorType::CornerUnsupported,
        Some(step.what()),
    );
}

/// The error of a refused Setback: its refusal as data where it has one
/// ([`SolidError::BlendRefused`]), else `SM_ERR`; the status is `SM_ERR` either way.
fn setback_refused(
    operation: &'static str,
    refusal: &crate::blend::blend_corner::setback::SetbackRefusal,
) -> SolidError {
    match refusal.refusal {
        Some(typed) => typed.error(operation, crate::error::SM_ERR),
        None => SolidError::blend(operation, crate::error::blend::BlendFailure::CornerRefused),
    }
}

/// The session's solver slots as the corner-patch builders' solver store.
struct SessionSolvers<'s>(&'s [Option<SolverObject>]);

impl CornerSolverStore for SessionSolvers<'_> {
    fn get(&self, index: usize) -> Option<&FilletSolver> {
        self.0
            .get(index)
            .and_then(Option::as_ref)
            .map(SolverObject::base)
    }
    fn len(&self) -> usize {
        self.0.len()
    }
    fn solver_type(&self, index: usize) -> Option<Result<FilletSolverType>> {
        self.0
            .get(index)
            .and_then(Option::as_ref)
            .map(SolverObject::solver_type)
    }
}

/// `SmFilletVertex::CalcCornerVertGeom` over the live session's objects: dispatches an
/// unprocessed corner vertex to its calculator by type. `depth` counts the mate
/// vertices whose main vertex is being computed (bounded by
/// [`crate::blend::fillet_geom::p3::MAX_MATE_DEPTH`]).
#[allow(clippy::too_many_arguments)] // the session's borrowed object stores
fn live_corner_vert_geom(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    solvers: &mut [Option<SolverObject>],
    corners: &[FilletCorner],
    extended_surfaces: &BTreeMap<FaceId, Surface>,
    fv: VertexId,
    depth: usize,
) -> Result<()> {
    let vertex = pseudo.fillet_vertex(fv)?;
    if vertex.is_processed() {
        return Ok(());
    }
    match vertex.fillet_vertex_type() {
        FilletVertexType::OnVertex => pseudo.calc_vert_on_vert(fv, target),
        FilletVertexType::RailXEdgeuse => {
            let live = live_vertex_solvers(pseudo, solvers, fv)?;
            pseudo.calc_rail_int_edgeuse_with_live_solvers(
                k,
                fv,
                None,
                CornerLookup::table(corners),
                live,
                target,
            )
        }
        FilletVertexType::RailXRail => {
            let live = live_vertex_solvers(pseudo, solvers, fv)?;
            pseudo.calc_rail_int_rail_with_solver_ops(
                k,
                fv,
                CornerLookup::table(corners),
                live,
                target,
            )
        }
        FilletVertexType::FilletXFillet => pseudo.calc_fillet_int_fillet_with_context(
            k,
            fv,
            CornerLookup::table(corners),
            &SessionEdgeLookup {
                solvers,
                extended_surfaces,
                straight_side: None,
            },
            target,
        ),
        FilletVertexType::RailXExtendedEdgeuse => pseudo
            .calc_rail_int_extended_edgeuse_with_context(
                k,
                fv,
                CornerLookup::table(corners),
                &SessionEdgeLookup {
                    solvers,
                    extended_surfaces,
                    straight_side: None,
                },
                target,
            ),
        FilletVertexType::FilletX2Fillets => pseudo.calc_fillet_int_2_fillets_with_context(
            k,
            fv,
            CornerLookup::table(corners),
            &SessionEdgeLookup {
                solvers,
                extended_surfaces,
                straight_side: None,
            },
            target,
        ),
        FilletVertexType::Mate => pseudo.calc_mate_geom_with(
            k,
            fv,
            target,
            solvers,
            depth,
            |pseudo, target, solvers, main| {
                live_corner_vert_geom(
                    k,
                    target,
                    pseudo,
                    solvers,
                    corners,
                    extended_surfaces,
                    main,
                    depth + 1,
                )
            },
            |solvers, target, solver, side| {
                solvers
                    .get(solver.0 as usize)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| invalid("mate vertex solver is not live"))?
                    .base()
                    .find_index_of_rail_x_side_edgeuse(target, side)
            },
        ),
        FilletVertexType::OnCrossSection => {
            let live = live_vertex_solvers(pseudo, solvers, fv)?;
            pseudo.calc_vert_on_cross_section_with_live_solvers(
                k,
                fv,
                None,
                CornerLookup::table(corners),
                live,
                target,
            )
        }
        FilletVertexType::Setback => {
            let live = live_vertex_solvers(pseudo, solvers, fv)?;
            pseudo.calc_set_back_vert_with_live_solvers(
                k,
                fv,
                CornerLookup::table(corners),
                live,
                target,
            )
        }
        // the fork's SM_FV_JOIN_SECTION (543d25a; WR-697)
        FilletVertexType::JoinSection => {
            let live = live_vertex_solvers(pseudo, solvers, fv)?;
            pseudo.calc_join_section_with_live_solvers(
                k,
                fv,
                CornerLookup::table(corners),
                live,
                target,
            )
        }
        // SM_FV_FILLET_X_EDGEUSE and the rest: nothing to calculate.
        FilletVertexType::FilletXEdgeuse
        | FilletVertexType::CliffRailXEdge
        | FilletVertexType::RailEnd
        | FilletVertexType::RailXVertex
        | FilletVertexType::Unknown
        // the fork's SM_FV_PRECOMPUTED (61547af): placed by its corner's own build
        | FilletVertexType::Precomputed => Ok(()),
    }
}

/// Not the fork's (SolidCraft #19454): the vertices, the edges or a face of the blend of
/// corner `failed` failed with `error`. Where that corner is an End on its end face whose
/// contact line passes over that face
/// ([`crate::blend::blend_corner::end::largest_ball_ending_on_end_face`]: the largest ball
/// whose rail still ends on the end face is smaller than the round), the round is refused as
/// too large: `SM_FILERR_NO_ROOM` noted at the vertex, the fit on the blended edge (that
/// largest ball less the fork's `FitMargin`, a thousand of the edge's tolerances, as the
/// other open fits: at that radius the rail's end only touches the end face's surface), and
/// the returned error the typed [`crate::error::blend::BlendFailure::NoRoom`]
/// ([`super::NoRoomReason::EndPassesOverEndFace`]) carrying that fit. Anything else returns
/// `error` as it is. Asked only after the failure, so it never refuses an End that builds.
/// A round within the margin of that largest ball is refused with the larger ones: its End
/// takes all of its blend, and its edges or its face fail. With `missed` (the vertices'
/// failure) only a rail is judged whose end the vertices did not find on the end face. The
/// refusal keeps `error`'s operation, the step that failed. A judgement that itself fails
/// establishes no fit, and `error` stands.
///
/// The fit named is the least over every such End of the session (the other corners are
/// judged the same way, on their topology, whether or not their vertices are computed yet),
/// at its vertex and on its edge: a size under one End's limit and over another's builds
/// neither.
///
/// # Errors
/// Those of the judgement and of the topology queries.
#[allow(clippy::too_many_arguments)] // the session's borrowed object stores
fn end_passing_over_end_face(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    solvers: &[Option<SolverObject>],
    extended_surfaces: &BTreeMap<FaceId, Surface>,
    corners: &[FilletCorner],
    failed: usize,
    missed: bool,
    executive: &mut FilletExecutive<FilletObject>,
    error: SolidError,
) -> Result<SolidError> {
    use crate::blend::blend_corner::end::{
        describe_end_passing_over_end_face, largest_ball_ending_on_end_face,
    };
    use crate::blend::fillet_executive::NoRoomReason;
    // the refusal keeps the operation of the failure it stands for: the step that failed
    let operation = error.operation();
    let lookup = SweptSessionSolvers {
        solvers,
        executive: None,
    };
    // the fit of one corner, with its blended edge: `None` where it is not such an End.
    // `missed`: only of a rail whose end the corner's vertices did not find on the end face
    let judge = |target: &mut Brep,
                 corner: &FilletCorner,
                 missed: bool|
     -> Result<Option<(f64, Option<EdgeId>)>> {
        let Some(first) = corner
            .solver_eus
            .as_deref()
            .and_then(|eus| eus.first().copied())
        else {
            return Ok(None);
        };
        let edge = crate::topology::edgeuse::p1::edge(target, first)?;
        // FitMargin: a thousand of the blended edge's tolerances
        let margin = match edge {
            Some(e) => 1000.0 * crate::topology::edge::tolerance(target, e)?,
            None => 0.0,
        };
        let largest = largest_ball_ending_on_end_face(
            k,
            target,
            pseudo,
            corner,
            &lookup,
            extended_surfaces,
            margin,
            missed,
        )?;
        Ok(largest.map(|largest| (largest - margin, edge)))
    };
    let Some(this) = corners.get(failed) else {
        return Ok(error);
    };
    // a judgement that fails establishes no fit: the construction's own failure stands
    let mut least = match judge(target, this, missed) {
        Ok(Some(found)) => found,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(error),
    };
    let mut at = this;
    for (i, other) in corners.iter().enumerate() {
        if i == failed {
            continue;
        }
        // another corner's judgement that fails proves nothing of this one's
        let judged = match judge(target, other, false) {
            Ok(judged) => judged,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        };
        if let Some(found) = judged {
            if found.0 < least.0 {
                least = found;
                at = other;
            }
        }
    }
    let (fit, edge) = least;
    if fit <= 0.0 {
        return Ok(error);
    }
    let vertex = at.filleted_vertex();
    let location = match vertex {
        Some(v) => crate::topology::vertex::point(target, v).ok(),
        None => None,
    };
    executive.error.note_vertex_error(
        vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
        location,
        crate::blend::fillet_geom::p1::FilStatus::Failure,
        crate::blend::fillet_geom::p1::FilletErrorType::NoRoom,
        Some(&describe_end_passing_over_end_face(fit)),
    );
    executive.error.no_room = Some(NoRoomReason::EndPassesOverEndFace);
    let edge_object = edge.map(|e| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e)));
    executive.note_fit_radius(
        fit,
        edge_object,
        crate::blend::fillet_executive::p3::FitKind::Radius,
    );
    let mut failure = crate::error::Failure::new(
        operation,
        crate::error::blend::BlendFailure::NoRoom(NoRoomReason::EndPassesOverEndFace),
    )
    .with_fit(crate::error::Fit::closed(
        fit,
        crate::error::FitMeasure::Radius,
        crate::error::Bound::AtMost,
        edge_object.as_ref().and_then(TargetEdge::of_fillet_object),
    ));
    if let Some(v) = vertex {
        failure = failure.at(EntityRef::Vertex(v));
    }
    Ok(failure.into_error())
}

/// The approximation tolerance of the live solver `id`.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a solver that is not live.
fn approximation_tolerance(solvers: &[Option<SolverObject>], id: FilletSolverId) -> Result<f64> {
    solvers
        .get(id.0 as usize)
        .and_then(Option::as_ref)
        .map(|solver| solver.base().this_approx_tol_3d())
        .ok_or_else(|| invalid("solver is not live in this session"))
}

/// Not upstream: the failure `error` of End `failed`'s vertices, where it is a rail that does not
/// meet the end face's surface, and that rail meets the surface nowhere even closed round its
/// axis ([`reach::a_rail_passes_over_the_closed_face`]): the blend refused as too large
/// (`EndPassesOverEndFace`), noted at the End's vertex, with no size. Asked after
/// [`end_passing_over_end_face`], which names the size where it can. `error` as it is otherwise,
/// or where the test fails.
///
/// [`reach::a_rail_passes_over_the_closed_face`]: crate::blend::fillet_corner::topology::nx1_end::reach::a_rail_passes_over_the_closed_face
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the test.
#[allow(clippy::too_many_arguments)] // the session's borrowed object stores
fn end_missing_its_closed_end_face(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    solvers: &[Option<SolverObject>],
    extended_surfaces: &BTreeMap<FaceId, Surface>,
    corners: &[FilletCorner],
    failed: usize,
    executive: &mut FilletExecutive<FilletObject>,
    error: SolidError,
) -> Result<SolidError> {
    use crate::blend::fillet_executive::NoRoomReason;
    use crate::error::blend::BlendFailure;
    let (Some(corner), Some(BlendFailure::RailMissesEndSurface { .. })) =
        (corners.get(failed), error.root_cause().blend_failure())
    else {
        return Ok(error);
    };
    match crate::blend::fillet_corner::topology::nx1_end::reach::a_rail_passes_over_the_closed_face(
        k,
        target,
        pseudo,
        corner,
        |id| approximation_tolerance(solvers, id),
        extended_surfaces,
    ) {
        Ok(true) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(false) | Err(_) => return Ok(error),
    }
    let vertex = corner.filleted_vertex();
    let location = match vertex {
        Some(v) => crate::topology::vertex::point(target, v).ok(),
        None => None,
    };
    executive.error.note_vertex_error(
        vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
        location,
        crate::blend::fillet_geom::p1::FilStatus::Failure,
        crate::blend::fillet_geom::p1::FilletErrorType::NoRoom,
        Some(END_PASSES_OVER_ITS_FACE),
    );
    executive.error.no_room = Some(NoRoomReason::EndPassesOverEndFace);
    let mut failure = crate::error::Failure::new(
        error.operation(),
        BlendFailure::NoRoom(NoRoomReason::EndPassesOverEndFace),
    );
    if let Some(v) = vertex {
        failure = failure.at(EntityRef::Vertex(v));
    }
    Ok(failure.caused_by(error).into_error())
}

/// Not the fork's (SolidCraft #37670): a Mitre Turn whose rail on the side edge's face runs
/// past that edge's far end, onto the faces beyond
/// ([`crate::blend::blend_corner::end::turn_refusal_past_side_edge`]): the round's end there
/// is cut by the side edge's other face and by the faces beyond, and no side face of the mitre
/// holds it. Judged after the Turn's edges are calculated, whether they failed (the side face's
/// cut finds no curve) or built (the cut found one past the side, #41032, and the blend fails
/// at the trim, its faces leaking past the rails). The Turn's two blends are noted in
/// `crossing` as a pair whose bands cross past an end of the side edge
/// ([`FilletSession::bands_crossing_past_ends`]), which the caller can build one after the
/// other: the later round then ends on the earlier one's face and on the faces beyond, as the
/// global merge cuts it. Nothing else changes: a failure is left as it came, so a caller that
/// builds such blends another way (rounds taking a face whole near the fit margin, each built
/// apart) still does, and the list is read only where the filleting fails, so where the rail's
/// end past the edge still builds (a round rolling past a face narrower than it, an overflow
/// trimmed at its crease) the note is not used.
///
/// # Errors
/// A cancellation, and an edge use of the Turn without an edge.
fn note_turn_crossing_past_side_edge(
    k: &mut Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    solvers: &[Option<SolverObject>],
    corners: &[FilletCorner],
    index: usize,
    executive: &FilletExecutive<FilletObject>,
    crossing: &mut Vec<EdgeId>,
) -> Result<()> {
    let Some(corner) = corners.get(index) else {
        return Ok(());
    };
    let Some([first, second]) = corner.solver_eus.as_deref().and_then(|eus| match eus {
        [a, b] => Some([*a, *b]),
        _ => None,
    }) else {
        return Ok(());
    };
    let lookup = SweptSessionSolvers {
        solvers,
        executive: Some(executive),
    };
    match crate::blend::blend_corner::end::turn_refusal_past_side_edge(
        k, target, pseudo, corner, &lookup,
    ) {
        Ok(Some(_)) => {}
        Err(e) if e.is_cancelled() => return Err(e),
        // a judging that fails leaves the note out: the blend stays as it came
        Ok(None) | Err(_) => return Ok(()),
    }
    let pair = [
        crate::topology::edgeuse::p1::edge(target, first)?
            .ok_or_else(|| invalid("turn's edge use has no edge"))?,
        crate::topology::edgeuse::p1::edge(target, second)?
            .ok_or_else(|| invalid("turn's edge use has no edge"))?,
    ];
    if !crossing
        .chunks(2)
        .any(|c| c == pair || c.iter().rev().eq(pair.iter()))
    {
        crossing.extend(pair);
    }
    Ok(())
}

/// Not the fork's (#3465): the failure `error` of End `failed`'s edges, where it is no refusal
/// already and a rail of the End runs past the end of its side edge onto the face its end face
/// runs on into tangentially ([`end_face_runs_on_past_a_side_edge`]), as the refusal of a
/// contact line leaving the face it runs along (`RailLeavesFace`), noted at the End's vertex
/// with no size: the End's rib on its end face alone cannot close the blend there, and it is not
/// one of the ends built across both faces (`nx1_end::run_on`). A smaller blend whose rails end
/// on the side edges builds. `error` as it is otherwise, or where the test fails.
///
/// [`end_face_runs_on_past_a_side_edge`]: crate::blend::blend_corner::end::end_face_runs_on_past_a_side_edge
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the test.
fn end_running_on_past_end_face(
    k: &Kernel,
    target: &mut Brep,
    corners: &[FilletCorner],
    failed: usize,
    executive: &mut FilletExecutive<FilletObject>,
    error: SolidError,
) -> Result<SolidError> {
    use crate::blend::blend_corner::end::{
        end_face_runs_on_past_a_side_edge, END_RUNS_ON_PAST_END_FACE,
    };
    use crate::blend::fillet_executive::NoRoomReason;
    if matches!(
        error.blend_failure(),
        Some(crate::error::blend::BlendFailure::NoRoom(_))
    ) {
        return Ok(error);
    }
    let Some(corner) = corners.get(failed) else {
        return Ok(error);
    };
    match end_face_runs_on_past_a_side_edge(k, target, corner) {
        Ok(true) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(false) | Err(_) => return Ok(error),
    }
    let vertex = corner.filleted_vertex();
    let location = match vertex {
        Some(v) => crate::topology::vertex::point(target, v).ok(),
        None => None,
    };
    executive.error.note_vertex_error(
        vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
        location,
        crate::blend::fillet_geom::p1::FilStatus::Failure,
        crate::blend::fillet_geom::p1::FilletErrorType::NoRoom,
        Some(END_RUNS_ON_PAST_END_FACE),
    );
    executive.error.no_room = Some(NoRoomReason::RailLeavesFace);
    let mut failure = crate::error::Failure::new(
        error.operation(),
        crate::error::blend::BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
    );
    if let Some(v) = vertex {
        failure = failure.at(EntityRef::Vertex(v));
    }
    Ok(failure.caused_by(error).into_error())
}

/// `SmFilletCorner::CalcCornerVertGeom` of the ordinary Nx1, Nx2 (the blend corners, the
/// closed Turn among them) and `NxN`
/// corner `id` over the live session's objects (the corner sits in its slot of
/// `corners`). Not upstream (#2406): at an End that can wait
/// for its rails' rollover (`rolled_end`), a rail end its rail does not reach on the End's
/// plane takes the rail's traced end for now
/// ([`crate::blend::blend_corner::end::place_rolled_rail_end`]).
#[allow(clippy::too_many_arguments)] // the session's borrowed object stores
fn live_corner_vertices_geom(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    solvers: &mut [Option<SolverObject>],
    corners: &[FilletCorner],
    extended_surfaces: &BTreeMap<FaceId, Surface>,
    id: FilletCornerId,
    rolled_end: bool,
) -> Result<()> {
    let corner = corners
        .get(id.0 as usize)
        .ok_or_else(|| invalid("corner is not live"))?;
    // Not the fork's (#17346 / solidcore#2546): a tight-corner Join places its wall vertex at
    // U_i = V_i + R n_F and its base vertex at the exact sharp-corner apex P in closed form.
    if corner
        .blend
        .is_some_and(crate::blend::blend_corner::BlendCorner::is_tight_corner_join)
    {
        let lookup = SweptSessionSolvers {
            solvers: &*solvers,
            executive: None,
        };
        return crate::blend::blend_corner::tight_corner::place_tight_corner_vertices(
            k, target, pseudo, corner, &lookup,
        );
    }
    let mut context = (
        k,
        &mut *target,
        &mut *pseudo,
        &mut *solvers,
        corners,
        extended_surfaces,
    );
    corner.calc_corner_vert_geom_with(
        &mut context,
        |(_, _, pseudo, _, _, _), fv| Ok(pseudo.fillet_vertex(fv)?.is_processed()),
        |(k, target, pseudo, solvers, corners, extended_surfaces), fv| match live_corner_vert_geom(
            k,
            target,
            pseudo,
            solvers,
            corners,
            extended_surfaces,
            fv,
            0,
        ) {
            Err(e) if rolled_end && !e.is_unported_or_cancelled() => {
                if crate::blend::blend_corner::end::place_rolled_rail_end(
                    k, target, pseudo, corner, fv,
                )? {
                    Ok(())
                } else {
                    Err(e)
                }
            }
            result => result,
        },
        |(_, target, pseudo, solvers, _, _), corner, processed| {
            corner.adjust_vertex_law_intervals(pseudo, target, &mut **solvers, processed)
        },
    )?;
    // The fork's (WR-697, 4241a1b): SmBlendCorner::CalcCornerVertGeom places a Ball's
    // contacts in closed form after the base's vertex geometry (PlaceBallContacts)
    if corner
        .blend
        .is_some_and(crate::blend::blend_corner::BlendCorner::is_ball)
    {
        let lookup = SweptSessionSolvers {
            solvers: &*solvers,
            executive: None,
        };
        crate::blend::blend_corner::ball::place_ball_contacts(k, target, pseudo, corner, &lookup)?;
    }
    // Not the fork's (#19089): the support change's vertices at its balls' contacts, after
    // the base's vertex geometry
    if corner
        .blend
        .is_some_and(crate::blend::blend_corner::BlendCorner::is_support_ball)
    {
        let lookup = SweptSessionSolvers {
            solvers: &*solvers,
            executive: None,
        };
        crate::blend::blend_corner::support_ball::place_support_ball_vertices(
            k, pseudo, corner, &lookup,
        )?;
    }
    // WR-716: the chamfer event's vertices at their exact points
    if corner
        .blend
        .is_some_and(crate::blend::blend_corner::BlendCorner::is_chamfer)
    {
        crate::blend::blend_corner::chamfer::place_chamfer_vertices(pseudo, corner)?;
    }
    // The fork's (WR-697, 6fd0411): a Mixed corner places its vertices A, P, Q and B once
    // both blends are traced (CalcMixedVertGeom), after the base's vertex geometry
    if corner
        .blend
        .is_some_and(crate::blend::blend_corner::BlendCorner::is_mixed)
    {
        let lookup = SweptSessionSolvers {
            solvers: &*solvers,
            executive: None,
        };
        crate::blend::blend_corner::mixed::calc_mixed_vert_geom(
            k, target, pseudo, corner, &lookup,
        )?;
    }
    Ok(())
}

/// The live executive's `GetFilletCornerOfVertex` (`m_vVertexCornerMap`) and corner
/// table, with the running corner (out of its slot) when one is, as
/// [`SplitCorners`].
pub(super) struct SessionSplitCorners<'a> {
    pub(super) executive: &'a FilletExecutive<FilletObject>,
    pub(super) corners: &'a mut [FilletCorner],
    pub(super) this: Option<(FilletCornerId, &'a mut FilletCorner)>,
    /// The session's extended surfaces, as [`SessionRollOver`] holds them.
    pub(super) extended: Option<&'a crate::blend::fillet_corner::p3::FilletExecutiveData>,
}

/// `GetFilletCornerOfVertex(vertex)` of the live executive (`None`: `NULL`).
pub(super) fn session_corner_of_vertex(
    executive: &FilletExecutive<FilletObject>,
    vertex: VertexId,
) -> Option<FilletCornerId> {
    let key = Some(FilletObject::Topology(
        FilletBody::Target,
        EntityRef::Vertex(vertex),
    ));
    match executive.vertex_corner_map.get(&key) {
        Some(VertexEntry::Corner(FilletObject::Corner(id))) => Some(*id),
        _ => None,
    }
}

impl SplitCorners for SessionSplitCorners<'_> {
    fn corner_of_vertex(&self, vertex: VertexId) -> Option<FilletCornerId> {
        session_corner_of_vertex(self.executive, vertex)
    }
    fn lookup(&self) -> CornerLookup<'_> {
        CornerLookup {
            table: Some(&*self.corners),
            this: self.this.as_ref().map(|(id, c)| (Some(*id), &**c)),
            // only the extended surfaces: the corners are the table's
            exec: self.extended,
        }
    }
    fn corner_mut(&mut self, id: FilletCornerId) -> Result<&mut FilletCorner> {
        if let Some((this_id, this)) = self.this.as_mut() {
            if *this_id == id {
                return Ok(this);
            }
        }
        self.corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| null_defect(OP, CORNER_OF_ITS_ID))
    }
}

/// Not upstream (T-7073): the offsets of every chamfer among `edgeuses` that is held at each
/// station, set to its station at the corner's vertex `vertex`, its wedge there. An edge has two
/// corners and one solver, whose offsets are otherwise those of the corner or the station it was
/// last set to: a corner read then depends on the order the edges were given in (solidcraft#39098).
/// A chamfer of one offset, and a wedge at which its size has no offsets, are left as they are.
///
/// # Errors
/// Those of the topology queries, a cancellation, and those of the offsets.
fn set_stations_at_corner(
    k: &Kernel,
    target: &mut Brep,
    solvers: &mut [Option<SolverObject>],
    executive: &FilletExecutive<FilletObject>,
    edgeuses: &[EdgeuseId],
    vertex: VertexId,
) -> Result<()> {
    for &edgeuse in edgeuses {
        let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
        let Some(FilletObject::Solver(id)) = executive.fillet_solver_of_edgeuse(object) else {
            continue;
        };
        let Some(solver) = solvers.get_mut(id.0 as usize).and_then(Option::as_mut) else {
            continue;
        };
        let Some(size) = solver.base().station_size() else {
            continue;
        };
        let Some(edge) = crate::topology::edgeuse::p1::edge(target, edgeuse)? else {
            continue;
        };
        let Some(other) = crate::topology::edgeuse::p1::radial(target, edgeuse)? else {
            continue;
        };
        let ivl = target.edge(edge)?.interval;
        // (`edge::vertex` is the primary edge use's, which can run against the edge: the station
        // is then the one at the edge's far end. Rims are built that way that do not close with
        // the near one, so the edge's own start is asked only where that was refused)
        let start = if corner_stations() {
            crate::topology::edge::start_vertex(target, edge)?
        } else {
            crate::topology::edge::vertex(target, edge)?
        };
        let t = if start == Some(vertex) {
            ivl.min()
        } else {
            ivl.max()
        };
        let wedge = match two_offsets::wedge_at(k, target, edgeuse, other, t) {
            Ok(wedge) => wedge,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => continue,
        };
        let p = -crate::math::det::cos(wedge);
        let Ok(scale) = size.scale(p) else {
            continue;
        };
        let base = solver.base_mut();
        base.station_weights = scale.weights;
        crate::blend::fillet_standard_solver::p1::SolverRails::set_offsets(base, scale.radius)?;
    }
    Ok(())
}

fn live_vertex_solvers<'s>(
    pseudo: &FilletBrep,
    solvers: &'s mut [Option<SolverObject>],
    fv: VertexId,
) -> Result<Vec<(FilletSolverId, &'s mut dyn FilletSolverOps)>> {
    let mut ids = Vec::new();
    for geometry in pseudo.vertex_fillet_geoms(fv)? {
        let id = pseudo.geom(geometry)?.solver.ok_or_else(|| {
            SolidError::blend_solver(
                OP,
                crate::error::blend::SolverFailure::FilletGeomWithoutSolver {
                    fillet_geom: geometry,
                },
            )
        })?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let mut live = Vec::new();
    for (index, slot) in solvers.iter_mut().enumerate() {
        let Some(id) = ids.iter().copied().find(|id| id.0 as usize == index) else {
            continue;
        };
        let solver = slot
            .as_mut()
            .ok_or_else(|| invalid("vertex solver is not live"))?;
        live.push((id, live_solver_ops(solver)));
    }
    if live.len() != ids.len() {
        return Err(invalid("vertex solver is not live"));
    }
    Ok(live)
}

/// The live objects `SmFilletNx2Corner::AdjustTopology` reaches.
struct SessionNx2Adjust<'a> {
    k: &'a Kernel,
    target: &'a mut Brep,
    pseudo: &'a mut FilletBrep,
    corner: FilletCornerId,
    solvers: &'a mut [Option<SolverObject>],
    /// The executive's `m_vExtendedSurfacesMap`.
    extended_surfaces: &'a mut BTreeMap<FaceId, Surface>,
}

impl Nx2AdjustContext for SessionNx2Adjust<'_> {
    fn parts(&mut self) -> (&Kernel, &mut Brep, &mut FilletBrep, Option<FilletCornerId>) {
        (
            self.k,
            &mut *self.target,
            &mut *self.pseudo,
            Some(self.corner),
        )
    }
    fn adjust_concave_corner_topology(&mut self, corner: &mut FilletCorner) -> Result<()> {
        corner.adjust_concave_corner_topology_with(
            self.k,
            self.target,
            self.pseudo,
            Some(self.corner),
            self.extended_surfaces,
        )
    }
}

struct SessionGeometryContext<'a> {
    current: FilletSolverId,
    before: &'a [Option<SolverObject>],
    after: &'a [Option<SolverObject>],
    executive: &'a FilletExecutive<FilletObject>,
    corners: &'a mut [FilletCorner],
}

impl crate::blend::fillet_solver::p1::ExtensionCorners for SessionGeometryContext<'_> {
    fn corner_of(&self, vertex: Option<VertexId>) -> Result<&FilletCorner> {
        self.corner(vertex)
    }
}

impl SplitCorners for SessionGeometryContext<'_> {
    fn corner_of_vertex(&self, vertex: VertexId) -> Option<FilletCornerId> {
        session_corner_of_vertex(self.executive, vertex)
    }
    fn lookup(&self) -> CornerLookup<'_> {
        CornerLookup::table(self.corners)
    }
    fn corner_mut(&mut self, id: FilletCornerId) -> Result<&mut FilletCorner> {
        self.corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| null_defect(OP, CORNER_OF_ITS_ID))
    }
}

impl SessionGeometryContext<'_> {
    fn corner(&self, vertex: Option<VertexId>) -> Result<&FilletCorner> {
        let key =
            vertex.map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(id)));
        let Some(VertexEntry::Corner(FilletObject::Corner(id))) =
            self.executive.vertex_corner_map.get(&key)
        else {
            // upstream dereferences the NULL corner
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::FilletVertexWithoutCorner,
            ));
        };
        self.corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live in this session"))
    }
}

impl FilletGeometryContext for SessionGeometryContext<'_> {
    fn set_extension_flags(
        &self,
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &Brep,
    ) -> Result<()> {
        // the virtual SetExtensionFlags (SmVariableRadiusFS extends its edge curve)
        solver.set_extension_flags(k, target, self)
    }

    fn solver<'s>(
        &'s self,
        id: FilletSolverId,
        current: &'s FilletSolver,
    ) -> Result<&'s FilletSolver> {
        if id == self.current {
            return Ok(current);
        }
        let index = id.0 as usize;
        let slot = if index < self.current.0 as usize {
            self.before.get(index)
        } else {
            (self.current.0 as usize)
                .checked_add(1)
                .and_then(|first| index.checked_sub(first))
                .and_then(|index| self.after.get(index))
        };
        slot.and_then(Option::as_ref)
            .map(SolverObject::base)
            .ok_or_else(|| invalid("peer solver is not live in this session"))
    }

    fn corners(&self) -> CornerLookup<'_> {
        CornerLookup::table(self.corners)
    }

    fn split_corners(&mut self) -> &mut dyn SplitCorners {
        self
    }
}

/// A corner's face-error note (`FILEXEC_CORNER_ERR`).
type CornerNote<'n> = &'n mut dyn FnMut(&FilletCorner);

struct SessionEdgeLookup<'a> {
    solvers: &'a mut [Option<SolverObject>],
    extended_surfaces: &'a BTreeMap<FaceId, Surface>,
    /// Not upstream (#39736): the side face of a mitre's gap continued straight, taken in
    /// place of its surface in `extended_surfaces` where [`FilletCorner::straight_gap_side`]
    /// says so.
    straight_side: Option<(FaceId, Surface)>,
}

impl FilletEdgeContext for SessionEdgeLookup<'_> {
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver> {
        self.solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .map(SolverObject::base)
            .ok_or_else(|| invalid("solver is not live in this session"))
    }
    fn extended_surface(&self, _corner: &FilletCorner, face: FaceId) -> Result<Option<&Surface>> {
        Ok(match &self.straight_side {
            Some((side, surface)) if *side == face => Some(surface),
            _ => self.extended_surfaces.get(&face),
        })
    }
    fn solver_pair_ops_mut(
        &mut self,
        id1: FilletSolverId,
        id2: FilletSolverId,
    ) -> Result<(&mut dyn FilletSolverOps, &mut dyn FilletSolverOps)> {
        let (i, j) = (id1.0 as usize, id2.0 as usize);
        if i == j {
            return Err(invalid("one solver for both rails of a rail/rail solve"));
        }
        let (lo, hi) = if i < j { (i, j) } else { (j, i) };
        let (head, tail) = self.solvers.split_at_mut(hi);
        let not_live = || invalid("solver is not live in this session");
        let a = head
            .get_mut(lo)
            .and_then(Option::as_mut)
            .ok_or_else(not_live)?;
        let b = tail
            .first_mut()
            .and_then(Option::as_mut)
            .ok_or_else(not_live)?;
        let (a, b) = (live_solver_ops(a), live_solver_ops(b));
        Ok(if i < j { (a, b) } else { (b, a) })
    }
}

struct SessionCornerEdgeContext<'a> {
    k: &'a mut Kernel,
    target: &'a mut Brep,
    pseudo: &'a mut FilletBrep,
    lookup: SessionEdgeLookup<'a>,
    corner: FilletCornerId,
    do_global_merge: bool,
    /// The executive's `m_sErrorInfo`, for `SmFilletCorner::RecordFilletError`.
    error: &'a mut ErrorInfo<FilletObject>,
}

/// The executive identity of an object the corner code records in an error note: the
/// target and fillet vertices are their topology; the other surfaces keep the corner
/// code's identity.
fn executive_error_object(object: ExecutiveErrorObject) -> FilletObject {
    match object {
        ExecutiveErrorObject::TargetVertex(v) => {
            FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))
        }
        ExecutiveErrorObject::FilletVertex(v) => {
            FilletObject::Topology(FilletBody::Pseudo, EntityRef::Vertex(v))
        }
        other => FilletObject::CornerError(other),
    }
}

/// The executive identity of an object a solver records in an error note: the
/// filleted edge and the rails are their topology; the fillet surfaces and centre
/// lines keep the solver code's identity.
fn executive_solver_error_object(
    object: crate::blend::fillet_solver::p2::SolverErrorObject,
) -> FilletObject {
    use crate::blend::fillet_solver::p2::SolverErrorObject;
    match object {
        SolverErrorObject::FilletedEdge(e) => {
            FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e))
        }
        SolverErrorObject::FilletEdge(e) => {
            FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edge(e))
        }
        other => FilletObject::SolverError(other),
    }
}

/// Replay the solver's error notes (`SmFilletErrorInfo::NoteError` with the
/// intersection overload, made into a fresh record) into the executive's record: the
/// same field writes, with the surfaces, curves and edges added uniquely to the ones
/// already noted.
fn replay_solver_error(
    error: &mut ErrorInfo<FilletObject>,
    note: &ErrorInfo<crate::blend::fillet_solver::p2::SolverErrorObject>,
) {
    if *note == ErrorInfo::default() {
        return;
    }
    let map = |o: Option<crate::blend::fillet_solver::p2::SolverErrorObject>| {
        o.map(executive_solver_error_object)
    };
    error.code = note.code;
    error.status = note.status;
    error.edge_type = note.edge_type;
    // (not upstream) the note's own site, written below, or none of it
    error.no_room_without_site = note.no_room_without_site;
    // (not upstream) a solver's note is not explained by an earlier corner's classification
    error.corner_cause = None;
    error.edge = map(note.edge);
    for (from, to) in [
        (&note.surfaces, &mut error.surfaces),
        (&note.curves, &mut error.curves),
        (&note.edges, &mut error.edges),
    ] {
        for object in from {
            let object = map(*object);
            if !to.contains(&object) {
                to.push(object);
            }
        }
    }
    error.location = note.location;
    error.comment.clone_from(&note.comment);
    // the typed reason of a `NoRoom` the solver noted (the fork's circular section's
    // fold of its balls, WR-685)
    if note.no_room.is_some() {
        error.no_room = note.no_room;
    }
}

/// Replay one corner error note (`SmFilletErrorInfo::NoteError` with the corner
/// overload, made into a fresh record) into the executive's record: the same field
/// writes, with the surfaces added uniquely to the ones already noted.
fn replay_corner_error(
    error: &mut ErrorInfo<FilletObject>,
    note: &ErrorInfo<ExecutiveErrorObject>,
) {
    if *note == ErrorInfo::default() {
        return;
    }
    let map = |o: Option<ExecutiveErrorObject>| o.map(executive_error_object);
    error.code = note.code;
    error.status = note.status;
    error.corner_type = note.corner_type;
    error.vertex = map(note.vertex);
    error.no_room_without_site = false; // (not upstream: it names the vertex)
    error.corner_cause = None; // (not upstream: nor is it an earlier classification's)
    for surface in &note.surfaces {
        let surface = map(*surface);
        if !error.surfaces.contains(&surface) {
            error.surfaces.push(surface);
        }
    }
    error.fillet_vertices = note.fillet_vertices.map(map);
    if note.location.is_some() {
        error.location = note.location;
    }
    error.comment.clone_from(&note.comment);
    error.entity_name.clone_from(&note.entity_name);
}

/// One actual executive and its live target, pseudo-B-rep, solvers and corners.
#[derive(Debug)]
pub struct FilletSession<'target> {
    riser_traced: bool,
    #[cfg(test)]
    ordinary_corners_entered: bool,
    #[cfg(test)]
    pub(crate) riser_trace_times: Vec<std::time::Duration>,
    consumed_riser: Option<crate::blend::paired_riser::ConsumedRiser>,
    consumed_riser_installed: bool,
    executive: FilletExecutive<FilletObject>,
    objects: SessionObjects<'target>,
    /// The fork's `SmFilletExecutive::m_sGnScope` (b8ec238, smlib#109): the blend
    /// operation's scope, for the kernel's memo of equal area thumbweights. Opened first
    /// and declared last, so it ends after the session's own teardown.
    _gn_scope: OperationScope,
}

/// (not upstream) Copies `body`'s own attributes ([`Brep::add_attribute`]) into the
/// session store under the body's issued identities (`serial`). The body keeps its
/// store: the caller empties it only once every body is seeded, so a failed seed leaves
/// each body's attributes where they were.
fn seed_body_attributes(attributes: &mut AttributeStore, body: &Brep, serial: u64) -> Result<()> {
    attributes.absorb(body.attribute_store().clone(), &|key| {
        crate::topology::loopuse::entity_of_notify_key(key)
            .map(|e| crate::topology::brep::p3::topology_ref(serial, e).key)
            .ok_or_else(|| invalid("attribute list names no object"))
    })
}

/// (not upstream) The session store's attributes of the live objects of `body`
/// (issued `serial`), keyed by the body's own identities; the lists of every other
/// object are cleared, as upstream's object destructor does.
fn body_attributes(
    attributes: &AttributeStore,
    body: &Brep,
    serial: u64,
) -> Result<AttributeStore> {
    let mut store = attributes.clone();
    store.retain_rekeyed(&|key| {
        crate::topology::brep::p3::topology_entity(serial, key)
            .filter(|&e| body.is_live_entity(e))
            .map(|e| crate::topology::loopuse::notify_ref(e).key)
    })?;
    // Only this body's attributes: those no object of it lists (the other body's, the
    // session's own) are not carried into its store.
    store.retain_listed();
    Ok(store)
}

/// `~SmFilletExecutive`: `m_pAttributeE` leaves each of its users and is deleted.
/// (not upstream) Then the bodies get their attributes back from the session store.
impl Drop for FilletSession<'_> {
    fn drop(&mut self) {
        if let Some(FilletObject::Attribute(handle)) = self.executive.edge_attribute {
            // a handle the session allocated; nothing to report from a destructor
            let _ = self.objects.attributes.destroy(handle);
        }
        let objects = &mut self.objects;
        let (target_before, second_before) = core::mem::take(&mut objects.attributes_before);
        // (a hand-back that fails puts the body's store from before the session back,
        // rather than leaving it empty)
        let store = body_attributes(&objects.attributes, objects.target, objects.target_serial)
            .unwrap_or(target_before);
        objects.target.set_attributes(store);
        if let Some(second) = &mut objects.second_base {
            let store = body_attributes(&objects.attributes, second.body, second.serial)
                .unwrap_or(second_before);
            second.body.set_attributes(store);
        }
    }
}

impl<'target> FilletSession<'target> {
    /// Construct the native executive-owned objects, with its ordinary defaults.
    ///
    /// # Errors
    /// Context B-rep construction, attribute allocation or identity exhaustion.
    pub fn new(k: &mut Kernel, target: &'target mut Brep) -> Result<Self> {
        Self::with_second_base(k, target, None)
    }

    /// [`Self::new`] for a surface/surface fillet whose second base face lies in
    /// `second_base`, a B-rep other than `target` (upstream the two original surfaces
    /// may come from different B-reps; each rail merges into its base face's B-rep).
    /// Only [`Self::surface_surface_fillet`] reads the second base B-rep.
    ///
    /// # Errors
    /// Those of [`Self::new`].
    pub fn with_second_base(
        k: &mut Kernel,
        target: &'target mut Brep,
        second_base: Option<&'target mut Brep>,
    ) -> Result<Self> {
        let gn_scope = OperationScope::new(k);
        let target_serial = crate::topology::brep::p3::notify_serial(&mut k.context, target)?;
        let mut second_base = match second_base {
            Some(body) => Some(SecondBase {
                serial: crate::topology::brep::p3::notify_serial(&mut k.context, body)?,
                body,
                intersector: None,
            }),
            None => None,
        };
        let mut pseudo = FilletBrep::new();
        // SmFilletBrep derives from SmBrep: use the actual context constructor,
        // including its context tolerances and construction notifications.
        *pseudo.brep_mut() = crate::topology::brep::p3::new_brep(
            k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )?;
        let mut attributes = AttributeStore::new();
        let attribute = attributes.insert(Attribute::new(
            ids::ALL_FILLET_EDGES,
            Behavior::StandaloneReference,
        ))?;
        // (not upstream: upstream the attributes stay on the bodies' objects.) The
        // session's store holds the bodies' own attributes under its identities while it
        // runs, after the executive's own; `Drop` hands them back.
        seed_body_attributes(&mut attributes, target, target_serial)?;
        if let Some(second) = &second_base {
            seed_body_attributes(&mut attributes, &*second.body, second.serial)?;
        }
        // Every seed succeeded: only now do the bodies' own stores move to the session.
        let attributes_before = (
            target.take_attributes(),
            second_base
                .as_mut()
                .map(|second| second.body.take_attributes())
                .unwrap_or_default(),
        );
        let executive = FilletExecutive::new(
            Some(FilletObject::Body(FilletBody::Target)),
            ExecutiveObjects {
                executive: FilletObject::Executive,
                pseudo_brep: FilletObject::Body(FilletBody::Pseudo),
                edge_attribute: FilletObject::Attribute(attribute),
            },
        );
        Ok(Self {
            riser_traced: false,
            #[cfg(test)]
            ordinary_corners_entered: false,
            #[cfg(test)]
            riser_trace_times: Vec::new(),
            consumed_riser: None,
            consumed_riser_installed: false,
            executive,
            objects: SessionObjects {
                target,
                second_base,
                pseudo,
                intermediate: None,
                insertion_curves: insertion::curves::InsertionCurves::default(),
                notification_records: crate::topology::topology::NotifyRecords::new(),
                solvers: Vec::new(),
                corners: Vec::new(),
                generators: Vec::new(),
                laws: Vec::new(),
                cusps: None,
                attributes,
                attributes_before,
                merge_attributes: None,
                cleanup_kept: None,
                target_face_tolerances: Vec::new(),
                cleanup_face_marks: Vec::new(),
                open_input: finish::OpenInput::default(),
                vertices_before: BTreeSet::new(),
                extended_surfaces: BTreeMap::new(),
                edge_caches: BTreeMap::new(),
                target_serial,
                self_intersection_handler: None,
                curve_blend_self_intersection_handler: None,
                turns: crate::blend::blend_corner::TurnChoice::Mitre,
                edge_turns: Vec::new(),
                roll_over_classify: false,
                past_walls: PastWalls::Allowed,
                not_beyond_an_edge: Vec::new(),
                roll_overs: Vec::new(),
                roll_over_ends: Vec::new(),
                point_rides: Vec::new(),
                rail_faces: crate::query::face::p2::FaceClassifyCaches::default(),
                rolled_ends_unbuilt: Vec::new(),
                narrowing_vertex: None,
                narrowing_walls_gap: None,
                auto_turn_asked: false,
                met_a_turn: false,
                roll_over_at_joints: false,
                tubes_left_to_caller: false,
                kept_a_side_at_a_joint: false,
                set_back_vertices: Vec::new(),
                set_back_fills: Vec::new(),
                radius_corner_surfaces: Vec::new(),
                round_faces: Vec::new(),
                setback_refusal: None,
                blend_face_marks: Vec::new(),
                chamfer_corner: None,
                band_cut_cache: None,
                knife_chamfers: Vec::new(),
                open_held_chamfers: Vec::new(),
                own_offset_chamfers: Vec::new(),
                measure: ChamferMeasure::Exact,
                bands_crossing_past_ends: Vec::new(),
                run_ons_along_rails: Vec::new(),
                bands_meeting_at_free_ends: Vec::new(),
            },
            _gn_scope: gn_scope,
        })
    }

    /// Borrow the actual extended surface registered for a target face.
    /// Faces and this owning map belong to this session's target identity domain.
    #[must_use]
    pub fn extended_surface(&self, face: FaceId) -> Option<&Surface> {
        self.objects.extended_surfaces.get(&face)
    }

    /// Retain an actual target-face extension using the native domain-selection rule.
    /// The session owns the selected surface; later producers and readers share this map.
    ///
    /// # Errors
    /// A face absent from the actual target.
    pub fn add_extended_original_surface(&mut self, face: FaceId, surface: Surface) -> Result<()> {
        self.objects.target.face(face)?;
        FilletCorner::add_extended_original_surface_with_map(
            &mut self.objects.extended_surfaces,
            face,
            surface,
        );
        Ok(())
    }

    /// The actual executive, for shared reads.
    #[must_use]
    pub const fn executive(&self) -> &FilletExecutive<FilletObject> {
        &self.executive
    }

    /// The real target (kept exclusively borrowed until the session is dropped).
    #[must_use]
    pub fn target(&self) -> &Brep {
        self.objects.target
    }

    /// The target entity's actual identity issued by the kernel context.
    /// This is the same canonical identity used by context-owned notifications.
    #[must_use]
    pub fn target_identity(&self, entity: EntityRef) -> crate::geom::object::ObjectRef {
        crate::topology::brep::p3::topology_ref(self.objects.target_serial, entity)
    }

    /// The actual pseudo-B-rep that owns the solver geometries.
    #[must_use]
    pub const fn pseudo_brep(&self) -> &FilletBrep {
        &self.objects.pseudo
    }

    /// The actual attribute store, including the executive's fillet-edge attribute.
    #[must_use]
    pub const fn attributes(&self) -> &AttributeStore {
        &self.objects.attributes
    }

    /// Read a retained concrete solver, without copying its base.
    ///
    /// # Errors
    /// An absent or failed-construction solver slot.
    pub fn solver(&self, id: FilletSolverId) -> Result<&SolverObject> {
        self.objects.solver(id)
    }

    /// Read an actual retained corner.
    ///
    /// # Errors
    /// A corner not issued by this session.
    pub fn corner(&self, id: FilletCornerId) -> Result<&FilletCorner> {
        self.objects
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live in this session"))
    }

    /// Retain a real cross-section generator, as the executive takes ownership.
    ///
    /// # Errors
    /// Generator identity exhaustion.
    pub fn add_surface_generator(
        &mut self,
        generator: FilletSurfaceGenerator,
    ) -> Result<FilletObject> {
        let object = self.objects.allocate_generator(generator)?;
        self.executive.add_fillet_surface_generator(object);
        Ok(object)
    }

    /// Construct `SmConstantRadiusFS` on the actual target sector and pseudo-B-rep.
    ///
    /// # Errors
    /// Solver identity exhaustion or the real native constructor's query failures.
    #[allow(clippy::too_many_arguments)] // the native constructor's parameters
    pub fn new_constant_radius_solver(
        &mut self,
        k: &Kernel,
        edgeuse: EdgeuseId,
        radius: f64,
        approx_tol: f64,
        ang_tol_rad: f64,
        tan_tol_rad: f64,
    ) -> Result<FilletSolverId> {
        self.objects.allocate_constant_radius_solver(
            k,
            edgeuse,
            radius,
            approx_tol,
            ang_tol_rad,
            tan_tol_rad,
            None,
        )
    }

    /// [`FilletSession::new_constant_radius_solver`] with `SmConstantRadiusFS`'s
    /// `pdOptSecondRadius`: the offset radius of the second surface (`radius` is the
    /// first's), for the unequal setbacks of a chamfer.
    ///
    /// # Errors
    /// Those of [`FilletSession::new_constant_radius_solver`].
    #[allow(clippy::too_many_arguments)] // the native constructor's parameters
    pub fn new_constant_radius_solver_with_second(
        &mut self,
        k: &Kernel,
        edgeuse: EdgeuseId,
        radius: f64,
        second_radius: f64,
        approx_tol: f64,
        ang_tol_rad: f64,
        tan_tol_rad: f64,
    ) -> Result<FilletSolverId> {
        self.objects.allocate_constant_radius_solver(
            k,
            edgeuse,
            radius,
            approx_tol,
            ang_tol_rad,
            tan_tol_rad,
            Some(second_radius),
        )
    }

    /// Assign a retained generator's descriptor to the actual solver base.
    /// This copies the port's immutable value descriptor; it does not promise native
    /// shared mutable generator-pointer identity.
    ///
    /// # Errors
    /// Unresolved solver or generator identities.
    pub fn set_solver_generator(
        &mut self,
        solver: FilletSolverId,
        generator: FilletObject,
    ) -> Result<()> {
        self.objects.assign_generator(solver, generator)
    }

    /// Run the exact constant-radius `SmApiFilletEdges` setup through
    /// `SetFilletParameters`, before topology/geometry execution.
    ///
    /// Zero selects linear, two blend-curve, every other cross-section code circular.
    /// All four tolerance arguments use the native `-1.0` defaults. The native flag
    /// reset in `SetFilletParameters` is retained after the wrapper's global-merge write.
    ///
    /// # Errors
    /// Native invalid input for an empty edge list; real parameter/constructor/loader errors.
    pub fn prepare_constant_radius_edges(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radius: f64,
        xsect_type: u32,
        continuity: u32,
        thumbweight: f64,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::prepare");
        if edges.is_empty() {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::NoEdgesGiven,
            ));
        }
        let xsect = match xsect_type {
            0 => FilletSurfaceGeneratorType::Linear,
            2 => FilletSurfaceGeneratorType::BlendCurve,
            _ => FilletSurfaceGeneratorType::Circular,
        };
        self.refuse_rounds_too_small(k, edges, &[radius], &[xsect])?;
        let edges = edges
            .iter()
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(*id)))
            .collect::<Vec<_>>();
        self.executive.set_do_global_merge(true);
        let prepared = self.executive.set_fillet_parameters(
            k,
            &mut self.objects,
            &FilletParameters {
                brep: Some(FilletObject::Body(FilletBody::Target)),
                edges: &edges,
                xsect_types: &[xsect],
                radius_types: &[FilletSolverType::ConstRadius],
                radius_values: &[radius],
                var_rad_laws: None,
                approx_tol: -1.0,
                ang_tol_deg: -1.0,
                tan_tol_deg: -1.0,
                xsect_tol: -1.0,
                continuity,
                thumbweight,
                second_radii: None,
            },
        );
        self.typed_unblendable(k, prepared)
    }

    #[cfg(test)]
    pub(crate) fn test_riser_event(
        &mut self,
        event: Option<crate::blend::paired_riser::ConsumedRiser>,
    ) {
        self.riser_traced = true;
        self.consumed_riser = event;
    }

    #[cfg(test)]
    pub(crate) fn test_ordinary_corners_entered(&self) -> bool {
        self.ordinary_corners_entered
    }

    /// Construct a consumed-riser pair after the ordinary blend workflow refuses.
    /// Returns false when the selected solvers do not describe this section event.
    /// Call on a fresh session: the ordinary attempt must leave the input unchanged.
    ///
    /// # Errors
    /// Cancellation, construction and topology errors propagate.
    pub fn consume_riser(&mut self, k: &mut Kernel) -> Result<bool> {
        self.ensure_riser_traced(k)?;
        if self.consumed_riser.is_none() {
            return Ok(false);
        }
        self.do_filleting(k, None)?;
        if !self.consumed_riser_installed {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::Defect {
                    why: "the paired-riser construction was not installed",
                },
            ));
        }
        Ok(true)
    }

    fn ensure_riser_traced(&mut self, k: &Kernel) -> Result<()> {
        if !self.riser_traced {
            #[cfg(test)]
            let start = std::time::Instant::now();
            let result = match self.trace_consumed_riser(k) {
                Err(error) if !error.is_cancelled() => Ok(None),
                result => result,
            };
            #[cfg(test)]
            self.riser_trace_times.push(start.elapsed());
            self.consumed_riser = result?;
            self.riser_traced = true;
        }
        Ok(())
    }

    /// Trace the shared rail when two circular solvers consume a prism riser.
    /// The live solver parameters are authoritative, including programmatic sessions.
    fn trace_consumed_riser(
        &mut self,
        k: &Kernel,
    ) -> Result<Option<crate::blend::paired_riser::ConsumedRiser>> {
        if self.objects.second_base.is_some() {
            return Ok(None);
        }
        let mut edges = Vec::new();
        let mut radii = Vec::new();
        for solver in self.objects.solvers.iter().flatten() {
            let SolverObject::ConstantRadius(round) = solver else {
                return Ok(None);
            };
            if round
                .solver
                .fsg
                .as_ref()
                .map(FilletSurfaceGenerator::fillet_surface_generator_type)
                != Some(FilletSurfaceGeneratorType::Circular)
            {
                return Ok(None);
            }
            let r = round.fillet_radius(0)?;
            if r != round.fillet_radius(1)? {
                return Ok(None);
            }
            let Some(eu) = round.solver.edgeuses.first().copied().flatten() else {
                return Ok(None);
            };
            let Some(edge) = crate::topology::edgeuse::p1::edge(self.objects.target, eu)? else {
                return Ok(None);
            };
            edges.push(edge);
            radii.push(r);
        }
        crate::blend::paired_riser::trace(k, self.objects.target, &edges, &radii)
    }

    /// `SetDoGlobalMerge(TRUE)` then the per-edge `SetFilletParameters` overload
    /// (`SmFilletExecutive.cpp:865`) with constant-radius solvers, as
    /// `SmApiFilletEdgesPerEdge` does: one cross-section type and radius per edge
    /// (or one for all), default tolerances and no laws.
    ///
    /// # Errors
    /// Native invalid input for an empty edge list or mismatched list sizes; real
    /// parameter/constructor/loader errors.
    pub fn prepare_per_edge_constant_radius(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radii: &[f64],
        xsect_types: &[FilletSurfaceGeneratorType],
        continuity: u32,
        thumbweight: f64,
    ) -> Result<()> {
        self.prepare_per_edge(
            k,
            edges,
            radii,
            xsect_types,
            FilletSolverType::ConstRadius,
            continuity,
            thumbweight,
        )
    }

    /// [`FilletSession::prepare_per_edge_constant_radius`] with the fork's
    /// `pOptSecondRadii` (tangency-labs/smlib `f653ac9`): `second_radii` holds one entry
    /// per edge, the offset of the second edge use's surface (`radii` gives the first's).
    /// With a linear cross-section that is a chamfer with setbacks `radii[i]` and
    /// `second_radii[i]`. It runs the same `SetFilletParameters`, so the fork's vertex-fan
    /// split (WR-665) applies to it.
    ///
    /// # Errors
    /// Those of [`FilletSession::prepare_per_edge_constant_radius`]; native invalid input
    /// when `second_radii` does not hold one entry per edge.
    #[allow(clippy::too_many_arguments)] // the native overload's parameters
    pub fn prepare_per_edge_constant_radius_with_second(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radii: &[f64],
        second_radii: &[f64],
        xsect_types: &[FilletSurfaceGeneratorType],
        continuity: u32,
        thumbweight: f64,
    ) -> Result<()> {
        self.prepare_per_edge_with_second(
            k,
            edges,
            radii,
            Some(second_radii),
            xsect_types,
            FilletSolverType::ConstRadius,
            continuity,
            thumbweight,
        )
    }

    /// [`FilletSession::prepare_per_edge_constant_radius`] with constant-distance solvers
    /// (`SM_FS_CONST_DIST`): `distances` are the chords across each blend.
    ///
    /// # Errors
    /// Those of [`FilletSession::prepare_per_edge_constant_radius`].
    pub fn prepare_per_edge_constant_distance(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        distances: &[f64],
        xsect_types: &[FilletSurfaceGeneratorType],
        continuity: u32,
        thumbweight: f64,
    ) -> Result<()> {
        self.prepare_per_edge(
            k,
            edges,
            distances,
            xsect_types,
            FilletSolverType::ConstDist,
            continuity,
            thumbweight,
        )
    }

    /// The per-edge `SetFilletParameters` overload (`SmFilletExecutive.cpp:865`) with a
    /// solver type per edge (`radius_types`, one per edge or one for all): what the
    /// SolidCraft fork's `SmOffsetFacesExecutive` calls on a bare `SmFilletExecutive`
    /// (not upstream's API wrappers: no `SetDoGlobalMerge`), default tolerances and no
    /// laws.
    ///
    /// # Errors
    /// Native invalid input for an empty edge list or mismatched list sizes; real
    /// parameter/constructor/loader errors.
    #[allow(clippy::too_many_arguments)] // the native overload's parameters
    pub fn prepare_per_edge_solvers(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        sizes: &[f64],
        xsect_types: &[FilletSurfaceGeneratorType],
        radius_types: &[FilletSolverType],
        continuity: u32,
        thumbweight: f64,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::prepare");
        if edges.is_empty() {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::NoEdgesGiven,
            ));
        }
        let edges = edges
            .iter()
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(*id)))
            .collect::<Vec<_>>();
        let prepared = self.executive.set_fillet_parameters(
            k,
            &mut self.objects,
            &FilletParameters {
                brep: Some(FilletObject::Body(FilletBody::Target)),
                edges: &edges,
                xsect_types,
                radius_types,
                radius_values: sizes,
                var_rad_laws: None,
                approx_tol: -1.0,
                ang_tol_deg: -1.0,
                tan_tol_deg: -1.0,
                xsect_tol: -1.0,
                continuity,
                thumbweight,
                second_radii: None,
            },
        );
        self.typed_unblendable(k, prepared)
    }

    #[allow(clippy::too_many_arguments)] // the native overload's parameters
    fn prepare_per_edge(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radii: &[f64],
        xsect_types: &[FilletSurfaceGeneratorType],
        radius_type: FilletSolverType,
        continuity: u32,
        thumbweight: f64,
    ) -> Result<()> {
        self.prepare_per_edge_with_second(
            k,
            edges,
            radii,
            None,
            xsect_types,
            radius_type,
            continuity,
            thumbweight,
        )
    }

    #[allow(clippy::too_many_arguments)] // the native overload's parameters
    fn prepare_per_edge_with_second(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radii: &[f64],
        second_radii: Option<&[f64]>,
        xsect_types: &[FilletSurfaceGeneratorType],
        radius_type: FilletSolverType,
        continuity: u32,
        thumbweight: f64,
    ) -> Result<()> {
        if edges.is_empty() {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::NoEdgesGiven,
            ));
        }
        if radius_type == FilletSolverType::ConstRadius && second_radii.is_none() {
            self.refuse_rounds_too_small(k, edges, radii, xsect_types)?;
        }
        let radius_types = vec![radius_type; edges.len()];
        let edges = edges
            .iter()
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(*id)))
            .collect::<Vec<_>>();
        self.executive.set_do_global_merge(true);
        let prepared = self.executive.set_fillet_parameters(
            k,
            &mut self.objects,
            &FilletParameters {
                brep: Some(FilletObject::Body(FilletBody::Target)),
                edges: &edges,
                xsect_types,
                radius_types: &radius_types,
                radius_values: radii,
                var_rad_laws: None,
                approx_tol: -1.0,
                ang_tol_deg: -1.0,
                tan_tol_deg: -1.0,
                xsect_tol: -1.0,
                continuity,
                thumbweight,
                second_radii,
            },
        );
        self.typed_unblendable(k, prepared)
    }

    /// `SetDoGlobalMerge(TRUE)` then the same-parameters `SetFilletParameters`
    /// overload with `SM_FS_VARIABLE_RADIUS`, as `SmApiVariableRadiusFillet` does:
    /// one cross-section type for every edge, `radius` as the (unused) solver
    /// distance, `law` shared by every edge's solver and default tolerances. The
    /// thumbweight is `SetFilletParameters`' default with the G^n section, the fork's
    /// `SM_GN_DEFAULT_THUMBWEIGHT` (upstream's `1.0`, which the G^n section refuses).
    ///
    /// Zero selects linear, two blend-curve, every other cross-section code circular.
    ///
    /// # Errors
    /// Native invalid input for an empty edge list; the refusal of a closed edge whose law
    /// ends at another radius than it starts at, past the body's intersection tolerance
    /// ([`crate::blend::blend_refusal::law_ends_apart`]); real parameter/constructor/loader errors.
    pub fn prepare_variable_radius_edges(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radius: f64,
        law: FilletLaw,
        xsect_type: u32,
        continuity: u32,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::prepare");
        if edges.is_empty() {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::NoEdgesGiven,
            ));
        }
        self.refuse_law_ends_apart(k, edges, std::slice::from_ref(&law))?;
        let law = self.objects.allocate_law(law)?;
        // The same-parameters overload passes the one law to every edge's solver.
        let laws = vec![Some(law); edges.len()];
        self.prepare_variable_radius_with(k, edges, radius, &laws, xsect_type, continuity)
    }

    /// [`FilletSession::prepare_variable_radius_edges`] with each edge's own law, in the
    /// order of `edges`: the laws of one radius running along a tangent chain
    /// ([`FilletLaw::chain_of_radii`]), each edge's solver given its part.
    ///
    /// # Errors
    /// Native invalid input for an empty edge list or one law fewer or more than edges; the
    /// refusal of a closed edge whose law ends at another radius than it starts at, past the
    /// body's intersection tolerance ([`crate::blend::blend_refusal::law_ends_apart`]); real
    /// parameter/constructor/loader errors.
    pub fn prepare_variable_radius_edge_laws(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radius: f64,
        laws: Vec<FilletLaw>,
        xsect_type: u32,
        continuity: u32,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::prepare");
        if edges.is_empty() {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::NoEdgesGiven,
            ));
        }
        if laws.len() != edges.len() {
            return Err(invalid("one variable-radius law per edge"));
        }
        self.refuse_law_ends_apart(k, edges, &laws)?;
        let mut objects = Vec::new();
        for law in laws {
            objects.push(Some(self.objects.allocate_law(law)?));
        }
        self.prepare_variable_radius_with(k, edges, radius, &objects, xsect_type, continuity)
    }

    /// The `SetFilletParameters` call of [`FilletSession::prepare_variable_radius_edges`],
    /// with the laws already retained, one per edge.
    fn prepare_variable_radius_with(
        &mut self,
        k: &mut Kernel,
        edges: &[EdgeId],
        radius: f64,
        laws: &[Option<FilletObject>],
        xsect_type: u32,
        continuity: u32,
    ) -> Result<()> {
        let xsect = match xsect_type {
            0 => FilletSurfaceGeneratorType::Linear,
            2 => FilletSurfaceGeneratorType::BlendCurve,
            _ => FilletSurfaceGeneratorType::Circular,
        };
        let edges = edges
            .iter()
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(*id)))
            .collect::<Vec<_>>();
        self.executive.set_do_global_merge(true);
        let prepared = self.executive.set_fillet_parameters(
            k,
            &mut self.objects,
            &FilletParameters {
                brep: Some(FilletObject::Body(FilletBody::Target)),
                edges: &edges,
                xsect_types: &[xsect],
                radius_types: &[FilletSolverType::VariableRadius],
                radius_values: &[radius],
                var_rad_laws: Some(laws),
                approx_tol: -1.0,
                ang_tol_deg: -1.0,
                tan_tol_deg: -1.0,
                xsect_tol: -1.0,
                continuity,
                // SetFilletParameters' default thumbweight: the fork's
                // SM_GN_DEFAULT_THUMBWEIGHT with its G^n section (WR-685), which refuses
                // upstream's 1.0
                thumbweight: crate::blend::fillet_section::section::GN_DEFAULT_THUMBWEIGHT,
                second_radii: None,
            },
        );
        self.typed_unblendable(k, prepared)
    }

    /// The run-on step pairs among the loaded corners, classified by the same rails and
    /// tangency test as the end-face mitre. No corner topology is built here.
    ///
    /// # Errors
    /// Cancellation, missing loaded solvers or topology, and the rail classifier's errors.
    pub(crate) fn step_end_pairs(&mut self, k: &Kernel) -> Result<Vec<[EdgeId; 2]>> {
        use crate::blend::blend_corner::end_face_mitre::{classify, end_face_ring};
        use crate::error::blend::CornerStep;
        use crate::topology::edgeuse::p1 as eu1;

        let executive = &self.executive;
        let SessionObjects {
            target,
            solvers,
            corners,
            ..
        } = &mut self.objects;
        let mut pairs = Vec::new();
        for corner in corners.iter() {
            k.check_cancelled("blend::session::step_end_pairs")?;
            // Preserve corners that already have a different construction.
            if corner.kind != FilletCornerKind::NByTwo
                || corner.pinch
                || corner.blend.is_some_and(|b| {
                    b.is_ball()
                        || b.is_setback()
                        || b.is_mixed()
                        || b.is_join()
                        || b.is_end()
                        || b.is_swept()
                        || b.is_support_ball()
                })
            {
                continue;
            }
            let (Some(vertex), Some(blended), Some(all)) = (
                corner.vertex,
                corner.solver_eus.as_deref(),
                corner.all_eus.as_deref(),
            ) else {
                continue;
            };
            let Some(ring) = end_face_ring(target, blended, all)? else {
                continue;
            };
            let solver = |eu| {
                let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
                let Some(FilletObject::Solver(id)) = executive.fillet_solver_of_edgeuse(object)
                else {
                    return Err(invalid(
                        "step corner has no solver for its blended edge use",
                    ));
                };
                solvers
                    .get(id.0 as usize)
                    .and_then(Option::as_ref)
                    .map(SolverObject::base)
                    .ok_or_else(|| invalid("step corner solver is not live"))
            };
            let [a, z] = ring.blended;
            if classify(
                k,
                target,
                vertex,
                &ring,
                [solver(a)?, solver(z)?],
                crate::math::rad_to_deg(corner.tangency_tol_radians),
            )? == Some(CornerStep::EndFaceMitreRailsRunOn)
            {
                let edge = |eu| {
                    eu1::edge(target, eu)?
                        .ok_or_else(|| invalid("step corner edge use has no edge"))
                };
                pairs.push([edge(a)?, edge(z)?]);
            }
        }
        Ok(pairs)
    }

    /// Create and retain the actual corners in native executive order.
    ///
    /// # Errors
    /// A missing pending entry, undefined native null-vertex access, a failed factory
    /// query or exhausted corner identities. Earlier successful corners stay stored.
    pub fn create_corners(
        &mut self,
        k: &Kernel,
        error_info: Option<&mut ErrorInfo<FilletObject>>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::create_corners");
        if self.consumed_riser.is_some() {
            return Ok(());
        }
        #[cfg(test)]
        {
            self.ordinary_corners_entered = true;
        }
        // solvers loaded since the last sync (`SetFilletParameters`) read the handler
        // during the corners' traces
        self.sync_self_intersection_handler();
        // (not upstream, #2541, #30466) a lone round's solver takes the rims it ends on, so
        // it keeps the edges past a wall it is bigger than, before the corners trace it
        self.end_round_on_outline(k)?;
        // (not upstream) a round rolls over its faces' smooth far edges, the whole length
        self.roll_over_tangent_edges(k)?;
        let SessionObjects {
            target,
            solvers,
            corners,
            turns,
            edge_turns,
            set_back_vertices,
            chamfer_corner,
            set_back_fills,
            roll_over_classify,
            roll_overs,
            roll_over_ends,
            narrowing_vertex,
            narrowing_walls_gap,
            auto_turn_asked,
            met_a_turn,
            ..
        } = &mut self.objects;
        let turns = *turns;
        let edge_turns = edge_turns.as_slice();
        let roll_over_classify = *roll_over_classify;
        let roll_over_ends = &*roll_over_ends;
        let chamfer_corner = *chamfer_corner;
        let set_back_vertices = &*set_back_vertices;
        let set_back_fills = &*set_back_fills;
        let expected_corners = self.executive.filleted_vertices.len();
        let split_ends_at_notches = self.executive.split_ends_at_notches;
        let mut completed_corners = 0;
        let mut unclassified_roll_over = false;
        let mut roll_over_refusal = None;
        let created = {
            let mut create = |k: &Kernel,
                              executive: &FilletExecutive<FilletObject>,
                              vertex: Option<FilletObject>,
                              edgeuses: &[FilletObject]| {
                let Some(FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(vertex))) =
                    vertex
                else {
                    return Err(invalid(
                        "native corner factory requires an actual target vertex",
                    ));
                };
                let edgeuses = edgeuses
                    .iter()
                    .map(|object| match object {
                        FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(id)) => {
                            Ok(*id)
                        }
                        _ => Err(invalid("corner edge use is not in the target")),
                    })
                    .collect::<Result<Vec<_>>>()?;
                // the faces an earlier pass of this blend made (the fork's 9822462)
                let earlier_pass_faces: Vec<FaceId> = executive
                    .earlier_pass_faces
                    .iter()
                    .filter_map(|face| match face {
                        FilletObject::Topology(FilletBody::Target, EntityRef::Face(face)) => {
                            Some(*face)
                        }
                        _ => None,
                    })
                    .collect();
                // Not upstream (T-7073): a chamfer held at every station meets its corner with
                // the offsets of its station there, not with whatever station its solver's
                // offsets were last set to by its trace: the corner's tests and its end's room
                // (`blend_corner::end`) read the solver's offsets as the blend's reach
                set_stations_at_corner(k, target, solvers, executive, &edgeuses, vertex)?;
                let noted_before = roll_overs.len();
                let made = FilletCorner::create_noting_roll_overs(
                    k,
                    target,
                    vertex,
                    &edgeuses,
                    &earlier_pass_faces,
                    |edgeuse| {
                        let object =
                            FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
                        let Some(FilletObject::Solver(id)) =
                            executive.fillet_solver_of_edgeuse(object)
                        else {
                            return false;
                        };
                        solvers
                            .get(id.0 as usize)
                            .and_then(Option::as_ref)
                            .is_some_and(|s| {
                                // only offsets fixed along the edge are a constant reach
                                // (`OffsetRadiiCanChange`, as the swept corners read it): a
                                // constant-distance solver's offsets are solved per section
                                let can_change = match s {
                                    SolverObject::ConstantRadius(s) => {
                                        FilletSolverOps::offset_radii_can_change(&**s)
                                    }
                                    SolverObject::VariableRadius(s) => {
                                        FilletSolverOps::offset_radii_can_change(&**s)
                                    }
                                    SolverObject::ConstantDistance(s) => {
                                        FilletSolverOps::offset_radii_can_change(&**s)
                                    }
                                    SolverObject::SurfaceSurface(s) => {
                                        FilletSolverOps::offset_radii_can_change(&**s)
                                    }
                                };
                                matches!(can_change, Ok(false))
                            })
                    },
                    |edgeuse| {
                        let object =
                            FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
                        let Some(FilletObject::Solver(id)) =
                            executive.fillet_solver_of_edgeuse(object)
                        else {
                            return Err(invalid("corner edge use has no loaded solver"));
                        };
                        solvers
                            .get(id.0 as usize)
                            .and_then(Option::as_ref)
                            .map(SolverObject::base)
                            .ok_or_else(|| invalid("corner solver is not live"))
                    },
                    roll_over_classify.then_some(&mut *roll_overs),
                );
                let mut made = match made {
                    Err(
                        e @ SolidError::Unsupported {
                            reason: MIXED_CORNER_OF_FOUR_EDGES,
                            ..
                        },
                    ) if roll_over_classify => {
                        // Keep the refusal, but classify the other vertices too: the far end
                        // of the same concave edge may need a different Roll-over check.
                        unclassified_roll_over |= roll_overs.len() == noted_before;
                        if roll_over_refusal.is_none() {
                            roll_over_refusal = Some(e);
                        }
                        return Ok(CornerCreation::Unsupported {
                            location: crate::topology::vertex::point(target, vertex).ok(),
                            cause: None,
                        });
                    }
                    made => made?,
                };
                // Not upstream (#16404): a face beside a blended edge that closes to a point at
                // the vertex (between that edge and one of the other convexity not blended
                // there, or two blended edges of one convexity) leaves no room for a blend of
                // any size. The vertex is noted, and a later failure of the blend that gives no
                // other reason is given as it (the boss's base circle touching the rim of the
                // face it stands on, whose corner builds and then fails to make its topology; a
                // chamfer's tangent chain from a hole's rim on to the bottom edge the hole
                // touches, #1390, whose corner is unsupported). Nothing is refused for the note,
                // so a blend that builds is not refused for it. A round that runs out at the
                // vertex (the degenerate corner) has no width there and builds, so it is not
                // read.
                // Where every edge of the vertex is blended, the corner is the NxN patch
                // between the blends' crossings on its faces (#32171: a pocket's rim touching
                // the plate's side edge, both rounded). On a face that closes to a point the
                // two blends overlap from the vertex to their crossing, so the patch, where the
                // crossing is found, folds back over both: there is no corner.
                let every_edge_blended = made.as_ref().is_some_and(|c| {
                    matches!(
                        c.kind,
                        FilletCornerKind::ConvexNByN | FilletCornerKind::ConcaveNByN
                    )
                });
                // why that vertex has no corner, for the callers that read the refusal's cause
                let mut closed = None;
                if every_edge_blended
                    || (narrowing_vertex.is_none()
                        && !made
                            .as_ref()
                            .is_some_and(|c| c.kind == FilletCornerKind::Degenerate))
                {
                    // the tightest tangency tolerance of the vertex's solvers, as the corner
                    // takes it
                    let mut tangency_tol_radians = f64::INFINITY;
                    for &edgeuse in &edgeuses {
                        let object =
                            FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
                        let Some(FilletObject::Solver(id)) =
                            executive.fillet_solver_of_edgeuse(object)
                        else {
                            continue;
                        };
                        if let Some(s) = solvers.get(id.0 as usize).and_then(Option::as_ref) {
                            tangency_tol_radians =
                                tangency_tol_radians.min(s.base().tangency_tolerance);
                        }
                    }
                    // a walk the test cannot make notes nothing; cancellation stops the step
                    let closes = tangency_tol_radians.is_finite()
                        && match crate::blend::fillet_corner::p3::face_closes_to_a_point(
                            k,
                            target,
                            &edgeuses,
                            tangency_tol_radians,
                        ) {
                            Ok(closes) => closes,
                            Err(e) if e.is_cancelled() => return Err(e),
                            Err(_) => false,
                        };
                    if closes {
                        *narrowing_vertex = crate::topology::vertex::point(target, vertex).ok();
                        // two walls touching along a line pinch that face: how wide it gets
                        // beside the blend, for the refusal's remedy (a walk the test cannot
                        // make notes nothing)
                        *narrowing_walls_gap =
                            match crate::blend::fillet_corner::p3::walls_touch_beside_closing_face(
                                k,
                                target,
                                vertex,
                                &edgeuses,
                                tangency_tol_radians,
                            ) {
                                Ok(gap) => gap,
                                Err(e) if e.is_cancelled() => return Err(e),
                                Err(_) => None,
                            };
                        if every_edge_blended {
                            made = None;
                            let step = crate::error::blend::CornerStep::EndFaceMitreEdgesTurnBack;
                            let failure =
                                crate::error::blend::BlendFailure::CornerUnbuildable(step);
                            closed = Some(SolidError::blend(OP, failure));
                        }
                    }
                }
                let Some(mut corner) = made else {
                    // The vertex's point feeds the opt-in vertex error note, as the
                    // fork's corrected overload reads it from the vertex itself.
                    unclassified_roll_over = true;
                    let location = crate::topology::vertex::point(target, vertex).ok();
                    return Ok(CornerCreation::Unsupported {
                        location,
                        cause: closed,
                    });
                };
                // the Roll-over's second pass (#10876): its corner at V, where the concave
                // chain meets the cliff, looks for rail ends across the cliff's tangent seam;
                // its other corners are made as in any pass
                corner.roll_over = roll_over_ends.contains(&vertex);
                // (#34108) the End split along a notch's line, as the session's caller asked
                corner.split_at_notch = split_ends_at_notches;
                // (tangency-labs/solidcraft#40916) an End on a face that leans away from the edge
                // and that carried on takes the round's whole edge: square to the edge instead
                if let &[edgeuse] = edgeuses.as_slice() {
                    let object =
                        FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
                    let solver = match executive.fillet_solver_of_edgeuse(object) {
                        Some(FilletObject::Solver(id)) => {
                            solvers.get_mut(id.0 as usize).and_then(Option::as_mut)
                        }
                        _ => None,
                    };
                    if let Some(solver) = solver {
                        let blended = |eu| {
                            let object =
                                FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
                            executive.fillet_solver_of_edgeuse(object).is_some()
                        };
                        if square_ends::ends_past_edge(k, target, &corner, solver, &blended)? {
                            corner.kind = FilletCornerKind::NByTwo;
                            if let Some(blend) = corner.blend.as_mut() {
                                blend.end = crate::blend::blend_corner::BlendEnd::Capped;
                            }
                        }
                    }
                }
                // #22151: the Mixed corner of a round is a Coons fill, no rolling ball's
                // surface: refused at its vertex, and noted as the Roll-over's cusp, which the
                // caller builds in two passes, B1 first (`rollover::classify_cusp`). Two
                // chamfers meet their faces G0, and their Coons patches are the corner's
                // faces (`calc_mixed_edge_geom`): they still build.
                let round_at_mixed = corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_mixed)
                    && edgeuses.iter().any(|&edgeuse| {
                        let object =
                            FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
                        let Some(FilletObject::Solver(id)) =
                            executive.fillet_solver_of_edgeuse(object)
                        else {
                            return false;
                        };
                        solvers
                            .get(id.0 as usize)
                            .and_then(Option::as_ref)
                            .and_then(|s| s.base().fillet_surface_generator())
                            .is_some_and(|g| {
                                g.fillet_surface_generator_type()
                                    != FilletSurfaceGeneratorType::Linear
                            })
                    });
                if round_at_mixed {
                    // a classification that fails is no Roll-over: the refusal stands
                    if roll_over_classify {
                        let all_eus = corner.all_eus.clone().unwrap_or_default();
                        match crate::blend::blend_corner::rollover::classify_cusp(
                            k, target, vertex, &edgeuses, &all_eus,
                        ) {
                            Ok(Some(found)) => roll_overs.push(found),
                            Err(e) if e.is_unported_or_cancelled() => return Err(e),
                            Ok(None) | Err(_) => unclassified_roll_over = true,
                        }
                    }
                    let location = crate::topology::vertex::point(target, vertex).ok();
                    return Ok(CornerCreation::Refused {
                        location,
                        error: crate::blend::fillet_geom::p1::FilletErrorType::CornerUnsupported,
                        comment: crate::blend::blend_corner::mixed::MIXED_ROUNDS_NOT_BUILT
                            .to_owned(),
                        fit_edge: None,
                        fit: None,
                        refusal: None,
                    });
                }
                // Not the fork's (WR-716, #2345): chamfers meeting at a vertex where every
                // edge is chamfered are the blend corner's chamfer event, closed by their
                // planes, of the session's corner type; refused where that type does not
                // exist there (with no type asked, the type that exists: see
                // `classify_chamfer`); a corner the event declines (an edge not straight, a face
                // not a plane, a chamfer not of constant width) stays the pinned 3x3 one
                if corner.chamfer && corner.kind == FilletCornerKind::ConvexNByN {
                    use crate::blend::blend_corner::chamfer::{classify_chamfer, ChamferClass};
                    let lookup = SweptSessionSolvers {
                        solvers: solvers.as_slice(),
                        executive: Some(executive),
                    };
                    let all_eus = corner.all_eus.clone().unwrap_or_default();
                    match classify_chamfer(
                        k,
                        target,
                        vertex,
                        &all_eus,
                        chamfer_corner,
                        corner.approx_tol_3d,
                        &lookup,
                    )? {
                        ChamferClass::Event(event) => {
                            corner.blend = Some(crate::blend::blend_corner::BlendCorner {
                                event: crate::blend::blend_corner::BlendCornerEvent::Chamfer,
                                turn: crate::blend::blend_corner::BlendTurn::Mitre,
                                end: crate::blend::blend_corner::BlendEnd::OnEndFace,
                            });
                            corner.chamfer_corner = Some(*event);
                        }
                        ChamferClass::Refused(refusal) => {
                            let location = crate::topology::vertex::point(target, vertex).ok();
                            return Ok(CornerCreation::Refused {
                                location,
                                error: refusal.error,
                                comment: refusal.comment,
                                fit_edge: refusal.fit_edge.map(|e| {
                                    FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e))
                                }),
                                fit: refusal.fit,
                                refusal: None,
                            });
                        }
                        ChamferClass::Declined(_) => {}
                    }
                }
                // The fork's (WR-697, 79d4763): three equal rounds of one convexity, every
                // edge there blended, are the blend corner's Ball
                // (SmBlendCorner::ClassifyBall, in SmFilletCorner::Create's three-solver
                // case before the 3x3 corner); a failed classification builds no corner and
                // its error stays with the note of the vertex.
                // Since smlib#125 (278bf77) four or more rounds that one ball touches are
                // the Ball too (ClassifyBall in the NxN case, before ClassifySetBack, where
                // every edge use is a solver's). A chamfer corner's rounds are not
                // circular, so ClassifyBall finds no Ball there before any test that could
                // fail.
                if matches!(
                    corner.kind,
                    FilletCornerKind::ConvexNByN | FilletCornerKind::ConcaveNByN
                ) && corner.all_eus.as_ref().map_or(0, Vec::len) >= 3
                    && corner.solver_eus.as_ref().map_or(0, Vec::len)
                        == corner.all_eus.as_ref().map_or(0, Vec::len)
                    && !corner.chamfer
                {
                    let lookup = SweptSessionSolvers {
                        solvers: solvers.as_slice(),
                        executive: Some(executive),
                    };
                    let all_eus = corner.all_eus.clone().unwrap_or_default();
                    // a vertex asked to be set back is no Ball, by either door: marked
                    // (AddSetBackVertex, IsSetBackVertex) or asked a fill (SetSetBackFill,
                    // which only the Setback builds; solidcore#2365)
                    let set_back = set_back_vertices.contains(&vertex)
                        || crate::blend::blend_corner::setback::set_back_fill_of(
                            set_back_fills,
                            vertex,
                        )
                        .is_some();
                    let event = crate::blend::blend_corner::ball::classify_ball(
                        k, target, vertex, &edgeuses, &all_eus, set_back, &lookup,
                    );
                    match event {
                        Err(cause) => {
                            unclassified_roll_over = true;
                            return unclassified_corner(target, vertex, cause);
                        }
                        Ok(crate::blend::blend_corner::BlendCornerEvent::Ball) => {
                            let mut ball = FilletCorner::new(
                                FilletCornerKind::NByTwo,
                                corner.vertex,
                                corner.solver_eus.clone(),
                                corner.all_eus.clone(),
                                corner.approx_tol_3d,
                                corner.tangency_tol_radians,
                            );
                            ball.blend = Some(crate::blend::blend_corner::BlendCorner {
                                event: crate::blend::blend_corner::BlendCornerEvent::Ball,
                                turn: crate::blend::blend_corner::BlendTurn::Mitre,
                                end: crate::blend::blend_corner::BlendEnd::OnEndFace,
                            });
                            corner = ball;
                        }
                        Ok(_) => {}
                    }
                }
                // Not the fork's (#19089): a 4x3 vertex whose edge not blended is a tangent
                // seam from a plane into a cylinder, the ball of the round beside the seam
                // rolling on across it onto the cylinder (a torus) to the ball touching the
                // cylinder and the other two rounds' faces (a sphere): the support change.
                // The rails beside the seam on the common face run apart there, so the 4x3
                // corner's crossing does not exist.
                if corner.blend.is_none()
                    && corner.kind == FilletCornerKind::FourByThree
                    && !corner.chamfer
                {
                    let lookup = SweptSessionSolvers {
                        solvers: solvers.as_slice(),
                        executive: Some(executive),
                    };
                    let all_eus = corner.all_eus.clone().unwrap_or_default();
                    let solver_eus = corner.solver_eus.clone().unwrap_or_default();
                    let classified =
                        crate::blend::blend_corner::support_ball::classify_support_ball(
                            k,
                            target,
                            vertex,
                            &solver_eus,
                            &all_eus,
                            corner.tangency_tol_radians,
                            &lookup,
                        );
                    match classified {
                        Err(cause) => {
                            unclassified_roll_over = true;
                            return unclassified_corner(target, vertex, cause);
                        }
                        Ok(Some((ring, geometry))) => {
                            corner =
                                crate::blend::blend_corner::support_ball::support_ball_corner_of(
                                    &corner, ring, &geometry,
                                );
                        }
                        Ok(None) => {}
                    }
                }
                // The fork's (smlib#104 61547af): a corner where every edge is blended,
                // three or more, that the blend corner sets back and fills
                // (SmBlendCorner::ClassifySetBack, in SmFilletCorner::Create's NxN case,
                // after the Ball); a failed classification builds no corner and its error
                // stays with the note of the vertex. The others as before.
                if corner.blend.is_none()
                    && matches!(
                        corner.kind,
                        FilletCornerKind::ConvexNByN | FilletCornerKind::ConcaveNByN
                    )
                    && !corner.chamfer
                {
                    let lookup = SweptSessionSolvers {
                        solvers: solvers.as_slice(),
                        executive: Some(executive),
                    };
                    let all_eus = corner.all_eus.clone().unwrap_or_default();
                    let classified = crate::blend::blend_corner::setback::classify_setback(
                        k,
                        target,
                        vertex,
                        &edgeuses,
                        &all_eus,
                        &lookup,
                        crate::math::rad_to_deg(corner.tangency_tol_radians),
                        set_back_fills,
                    );
                    match classified {
                        Err(cause) => {
                            unclassified_roll_over = true;
                            return unclassified_corner(target, vertex, cause);
                        }
                        Ok(class)
                            if class.event
                                == crate::blend::blend_corner::BlendCornerEvent::Setback =>
                        {
                            corner = crate::blend::blend_corner::setback::setback_corner_of(
                                &corner,
                                class.order,
                            );
                        }
                        Ok(_) => {}
                    }
                }
                // solidcore-native (WR-697 addendum; the fork refuses this only in its capi): a
                // corner asked to be set back (SetSetBackFill) that builds no setback at all
                // (neither the Setback nor an N x N corner) would drop it silently, so it is
                // refused, decided from the request and the classification alone (the second
                // door, SetSetBackDist on the made corner, is refused by `do_filleting` on
                // the same `builds_setback`).
                if crate::blend::blend_corner::setback::set_back_fill_of(set_back_fills, vertex)
                    .is_some()
                    && !crate::blend::blend_corner::setback::builds_setback(&corner)
                {
                    let location = crate::topology::vertex::point(target, vertex).ok();
                    return Ok(CornerCreation::Refused {
                        location,
                        error: crate::blend::fillet_geom::p1::FilletErrorType::CornerUnsupported,
                        comment: crate::blend::blend_corner::setback::SETBACK_NOT_BUILT.to_owned(),
                        fit_edge: None,
                        fit: None,
                        refusal: None,
                    });
                }
                // The fork's (WR-697, e647dac): with GetSweptTurns() a blend corner's
                // Turn is Swept, or refused with its reason (SmBlendCorner::Classify); with
                // Auto (not upstream) it is Swept where that classification builds it and
                // stays Mitred where it does not. With per-edge turn overrides
                // (`set_edge_turns`), each Turn corner takes the choice of whichever blended
                // edge at the vertex carries the highest order.
                // (the turn choice is read here only, and only at a Turn: a session that
                // comes to none makes every corner as it would with any other choice)
                if corner.blend.as_ref().is_some_and(|blend| {
                    blend.event == crate::blend::blend_corner::BlendCornerEvent::Turn
                }) {
                    *met_a_turn = true;
                }
                let corner_turn = resolve_turn_choice(target, vertex, &edgeuses, turns, edge_turns);
                if let Some(blend) = corner.blend.as_mut().filter(|blend| {
                    corner_turn != crate::blend::blend_corner::TurnChoice::Mitre
                        && blend.event == crate::blend::blend_corner::BlendCornerEvent::Turn
                }) {
                    let lookup = SweptSessionSolvers {
                        solvers: solvers.as_slice(),
                        executive: Some(executive),
                    };
                    let refusal = crate::blend::blend_corner::swept::classify_swept(
                        k,
                        target,
                        vertex,
                        &edgeuses,
                        corner.all_eus.as_deref().unwrap_or_default(),
                        crate::math::rad_to_deg(corner.tangency_tol_radians),
                        &lookup,
                    );
                    // T-5606: Auto made this corner other than the Mitre would (swept, or
                    // failing the swept construction), unless it fell back to the Mitre
                    if corner_turn == crate::blend::blend_corner::TurnChoice::Auto
                        && !matches!(refusal, Ok(Some(_)))
                    {
                        *auto_turn_asked = true;
                    }
                    let refusal = refusal?;
                    match refusal {
                        None => blend.turn = crate::blend::blend_corner::BlendTurn::Swept,
                        // Auto: the Turn the Swept construction does not build is Mitred
                        Some(refusal)
                            if corner_turn == crate::blend::blend_corner::TurnChoice::Auto =>
                        {
                            let at = crate::topology::vertex::point(target, vertex).ok();
                            let why = refusal.comment.trim();
                            let why = why
                                .strip_prefix("Fillet Error:")
                                .unwrap_or(why)
                                .trim_start();
                            note_mitred_turn(MitredTurn {
                                at: at.map(|p| [p.x, p.y, p.z]),
                                why: why.to_owned(),
                            });
                        }
                        Some(refusal) => {
                            let location = crate::topology::vertex::point(target, vertex).ok();
                            return Ok(CornerCreation::Refused {
                                location,
                                error: refusal.error,
                                comment: refusal.comment,
                                fit_edge: refusal.fit_edge.map(|e| {
                                    FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e))
                                }),
                                fit: None,
                                refusal: refusal.refusal,
                            });
                        }
                    }
                }
                let id = FilletCornerId(
                    u32::try_from(corners.len()).map_err(|_| invalid("too many corners"))?,
                );
                corners.push(corner);
                Ok(CornerCreation::Created(FilletObject::Corner(id)))
            };
            self.executive
                .create_fillet_corners_recording_vertex_errors(
                    k,
                    |k, executive, vertex, edgeuses| {
                        let made = create(k, executive, vertex, edgeuses);
                        if made.is_ok() {
                            completed_corners += 1;
                        }
                        made
                    },
                    error_info,
                )
        };
        // A partial list must never authorize splitting the blend: a corner not classified
        // as a Roll-over still needs its original refusal, including at an edge's far end.
        if unclassified_roll_over || completed_corners != expected_corners {
            roll_overs.clear();
        }
        if completed_corners == expected_corners {
            if let Some(refusal) = roll_over_refusal {
                return Err(refusal);
            }
        }
        created?;
        // Not the fork's (#17346 / solidcore#2546): upgrade Join pairs flanking a tighter
        // same-convexity vertical cylinder (r < R) to TightCornerJoin once geometric room is
        // proved on the base face, both flanking edges, and both vertical seam edges.
        let SessionObjects {
            target,
            solvers,
            corners,
            ..
        } = &mut self.objects;
        let live: Vec<(FilletSolverId, bool, &FilletSolver)> = solvers
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                let solver = slot.as_ref()?;
                let id_u32 = u32::try_from(index).ok()?;
                let (rolls, law) = ball_regular::rolls_a_ball(solver);
                Some((FilletSolverId(id_u32), rolls && !law, solver.base()))
            })
            .collect();
        crate::blend::blend_corner::tight_corner::classify_tight_corners(
            k, target, &live, corners,
        )?;
        self.plan_end_supports(k)
    }

    /// Build one actual `NByOne` corner's pseudo-topology.
    ///
    /// This is a single-corner operation: the executive interleaves topology and
    /// vertex geometry per corner, so this does not batch-reorder those stages.
    ///
    /// # Errors
    /// Unresolved corner/solver identities or the real concrete topology producer's errors.
    pub fn make_nx1_corner_topology(&mut self, k: &Kernel, id: FilletCornerId) -> Result<()> {
        self.objects
            .make_nx1_corner_topology(k, id, &mut self.executive)
    }

    /// Build one corner's pseudo-topology by its class (`SmFilletCorner::MakeCornerTopology`,
    /// virtual): the dispatch the executive's corner-vertex loop runs per corner, so an
    /// `NByOne` corner builds as [`FilletSession::make_nx1_corner_topology`] and a blend
    /// corner (the closed Turn among them, #2349) by its event.
    ///
    /// # Errors
    /// Unresolved corner/solver identities or the corner's topology producer's errors.
    pub fn make_corner_topology(&mut self, k: &mut Kernel, id: FilletCornerId) -> Result<()> {
        self.objects
            .vertices_make_topology(k, FilletObject::Corner(id), &mut self.executive)
    }

    /// Calculate one ordinary `NByOne` corner's vertices using its retained solver.
    ///
    /// This follows the shared corner loop, actual derived solver operations and
    /// geometry-owned offset surfaces. Variable-law adjustment remains unwired.
    ///
    /// # Errors
    /// Actual topology/solver resolution errors, native calculation failures, or a
    /// genuine unsupported live-context dependency reached by the calculation.
    pub fn calc_nx1_corner_vert_geom(&mut self, k: &Kernel, id: FilletCornerId) -> Result<()> {
        self.objects.calc_nx1_corner_vert_geom(k, id)
    }

    /// Run the actual executive corner-vertex component in native corner order.
    ///
    /// Each corner's topology, calculation flag and vertex geometry complete before
    /// the next corner starts. Ordinary `NByOne`, `NByTwo` and convex `NxN` corners are
    /// supported (a mixed-convexity 4x2, tangent 4x2 or blending Nx2 adjustment stays
    /// unported); other concrete corner context remains unported. Smoothing and later adjustment are separate.
    ///
    /// # Errors
    /// Actual corner operations or lookups, with native failure metadata retained.
    pub fn create_corner_vertices(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive.create_corner_vertices(k, &mut self.objects)
    }

    /// Run post-vertex corner topology adjustment on the actual retained objects.
    ///
    /// Ordinary nondegenerate corners use the inherited native base operation.
    /// Degenerate mutation and other concrete adjustment contexts remain unported.
    ///
    /// # Errors
    /// Actual point/state lookup failures or missing concrete mutation context.
    pub fn adjust_corner_topology(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive.adjust_corner_topology(k, &mut self.objects)
    }

    /// Calculate one retained solver's fillet geometry using its actual context.
    ///
    /// Call after the executive's complete corner-vertex and adjustment stages.
    /// Constant-radius operations use the same owned solver, endpoint corners and
    /// pseudo-B-rep; unsupported concrete operation contexts remain explicit. A solver
    /// with a planned end gets its pieces here as in the executive's stage
    /// ([`Self::calculate_solver_geometry`]), which is why the kernel is taken mutably.
    ///
    /// # Errors
    /// Actual solver/corner resolution, native geometry failures or missing callees.
    pub fn calc_solver_geometry(&mut self, k: &mut Kernel, id: FilletSolverId) -> Result<()> {
        self.objects
            .calc_solver_geometry(k, id, &mut self.executive)
    }

    /// Calculate all actual solver geometries through the shared executive stage.
    ///
    /// # Errors
    /// Actual solver failures with native failure metadata, or missing dependencies.
    pub fn calculate_solver_geometry(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive
            .calculate_solver_geometry(k, &mut self.objects)
    }

    /// Complete every corner's post-surface geometry in native corner order.
    /// Tangent adjustment and repeated vertex calculation precede each edge loop.
    ///
    /// # Errors
    /// Actual geometry failures or unsupported concrete operation contexts.
    pub fn calculate_corner_edges(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive.calculate_corner_edges(k, &mut self.objects)
    }

    /// Trim the actual solvers' rail curves after all corner geometry is complete.
    ///
    /// # Errors
    /// Actual solver/geometry lookup or native trimming failures.
    pub fn trim_solver_rails(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive.trim_solver_rails(k, &mut self.objects)
    }

    /// Run the executive's smooth-sequence prelude on its retained solvers.
    ///
    /// # Errors
    /// Pending corner entries (when `create_corners` has not run yet) or smooth-sequence
    /// curve construction errors.
    pub fn process_smooth_edge_sequences(&mut self, k: &mut Kernel) -> Result<()> {
        self.objects.creation_smooth(k, &mut self.executive)
    }

    /// Classify real solver rails and repair any adjusted corners in native order.
    ///
    /// # Errors
    /// Real classification/recovery failures, or a genuine missing recovery context.
    pub fn classify_solver_rails(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive.classify_solver_rails(k, &mut self.objects)
    }

    /// Classify rails through the same shared stage and return actual adjusted-corner IDs.
    /// The referenced corners remain retained in this session after their repair.
    ///
    /// # Errors
    /// The same operation failures as [`Self::classify_solver_rails`].
    pub fn classify_solver_rails_with_adjusted(
        &mut self,
        k: &mut Kernel,
    ) -> Result<Vec<FilletObject>> {
        self.executive
            .classify_solver_rails_with_adjusted(k, &mut self.objects)
    }

    /// Allocate the actual intermediate B-rep and construct its corner and solver faces.
    ///
    /// # Errors
    /// Native face-construction failures, or a genuine missing corner-patch context.
    pub fn build_fillet_faces(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive
            .build_fillet_faces(k, &mut self.objects)
            .map(|_| ())
    }

    /// The actual intermediate face body, absent until its native allocation stage.
    #[must_use]
    pub fn intermediate_brep(&self) -> Option<&Brep> {
        self.objects.intermediate.as_ref()
    }

    /// Borrow the actual fillet surface from its current owned or face-managed location.
    ///
    /// # Errors
    /// Missing geometry, an unavailable owning body, a foreign issued domain, or a
    /// partial face whose installed surface no longer exists.
    pub fn fillet_surface(
        &self,
        geom: crate::blend::fillet_geom::p1::FilletGeomId,
    ) -> Result<Option<&Surface>> {
        self.objects.fillet_surface(geom)
    }

    /// Resolve topology in the actual intermediate body's issued identity domain.
    ///
    /// # Errors
    /// The intermediate body has not been allocated or has no issued identity.
    pub fn intermediate_identity(
        &self,
        entity: EntityRef,
    ) -> Result<crate::geom::object::ObjectRef> {
        self.objects.intermediate_identity(entity)
    }

    /// Attach the real executive edge attribute and stitch the actual intermediate body.
    /// Successful counts and gaps describe this operation; failures retain prior mutations.
    ///
    /// # Errors
    /// Native stitching failure or a genuine missing mutation-context capability.
    pub fn stitch_fillet_faces(&mut self, k: &mut Kernel) -> Result<StitchAttempt> {
        self.executive
            .stitch_fillet_faces(k, &mut self.objects, FilletObject::IntermediateBrep)
    }

    /// Shrink the actual surface-owner face of each solver's first geometry.
    /// This component does not change the caller's Boolean/fillet context flags.
    ///
    /// # Errors
    /// Missing actual ownership or shrink context; ordinary native shrink errors
    /// are ignored by the shared executive algorithm.
    pub fn shrink_fillet_faces(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive.shrink_fillet_faces(k, &mut self.objects)
    }

    /// Run the complete native intermediate fillet-body construction algorithm
    /// after solver setup and [`Self::create_corners`].
    /// This constructor ends after attribute attachment and stitching; it does not
    /// merge the intermediate body into the target or complete the public fillet API.
    ///
    /// # Errors
    /// The original stage error or genuine missing live capability, retaining its
    /// actual mutation prefix. Optional error information is assigned only on success.
    pub fn create_fillet_brep(
        &mut self,
        k: &mut Kernel,
        error_info: Option<&mut ErrorInfo<FilletObject>>,
    ) -> Result<()> {
        let res = self
            .executive
            .create_fillet_brep(k, &mut self.objects, error_info);
        self.objects.band_cut_cache = None;
        res?;
        self.note_rolled_chamfer_widths(k)
    }

    /// `GetPreviewFilletSurfaces`: `CreateFilletCorners` (its default null error info),
    /// then [`FilletExecutive::preview_fillet_geometry`], then the fillet surface of each
    /// retained solver's fillet geometries in order (`GetFilletGeoms`), `None` for a
    /// geometry without one (upstream adds the null pointer). The surfaces are exact
    /// copies: the session's geometries keep the originals, which upstream hands out
    /// (and never frees).
    ///
    /// # Errors
    /// Those of [`Self::create_corners`] and the preview stages, retaining their
    /// mutations.
    pub fn preview_fillet_surfaces(&mut self, k: &mut Kernel) -> Result<Vec<Option<Surface>>> {
        // NER(m_pTargetBrep) comes first upstream; a session always has its target
        self.create_corners(k, None)?;
        self.executive
            .preview_fillet_geometry(k, &mut self.objects)?;
        let mut surfaces = Vec::new();
        let mut index = 0;
        while let Some(solver) = self.executive.solvers.get(index).copied() {
            let FilletObject::Solver(id) = solver else {
                return Err(invalid("preview solver is not an actual solver"));
            };
            for geom in self.objects.solver(id)?.base().fillet_geoms() {
                let surface = self.objects.fillet_surface(geom)?;
                surfaces.push(surface.map(Surface::clone_for_evaluation).transpose()?);
            }
            index += 1;
        }
        Ok(surfaces)
    }

    /// Map actual pseudo fillet edges to the constructed intermediate body's edges.
    /// The native mapping algorithm reads candidate raw intervals without repairing them.
    ///
    /// # Errors
    /// Native curve-evaluation/mapping errors, preserving prior mappings and error notes.
    pub fn set_fillet_brep_edge_map(&mut self, k: &mut Kernel) -> Result<()> {
        self.executive
            .set_fillet_brep_edge_map(k, &mut self.objects)
    }

    /// Load this actual solver through the native executive algorithm.
    ///
    /// # Errors
    /// The real loader's surface, cache, topology or lifecycle errors; prior writes remain.
    pub fn load_solver(&mut self, k: &Kernel, solver: FilletSolverId) -> Result<()> {
        let result =
            self.executive
                .load_fillet_solver(k, &mut self.objects, FilletObject::Solver(solver));
        self.sync_self_intersection_handler();
        result
    }

    /// `SetSelfIntersectionHandler`: retain `handler` as the executive's handler,
    /// which every loaded solver reads through its executive.
    pub fn set_self_intersection_handler(&mut self, handler: Option<MakeSurfaceBlendSih>) {
        self.objects.self_intersection_handler = handler;
        // the executive holds one handler
        self.objects.curve_blend_self_intersection_handler = None;
        self.executive
            .set_self_intersection_handler(handler.map(|_| FilletObject::SelfIntersectionHandler));
        self.sync_self_intersection_handler();
    }

    /// `SetSelfIntersectionHandler` with an `SmMakeCurveBlendSIH`: retain `handler`
    /// as the executive's (only) handler, replacing a surface-blend one, so every
    /// `FlushCurve` of a loaded solver runs its `SmoothOutIntersection`.
    pub fn set_curve_blend_self_intersection_handler(
        &mut self,
        handler: Option<MakeCurveBlendSih>,
    ) {
        self.objects.self_intersection_handler = None;
        self.objects.curve_blend_self_intersection_handler = handler;
        self.executive
            .set_self_intersection_handler(handler.map(|_| FilletObject::SelfIntersectionHandler));
        self.sync_self_intersection_handler();
    }

    /// The retained self-intersection handler (`m_pSelfIntersectionHandler`).
    #[must_use]
    pub const fn self_intersection_handler(&self) -> Option<MakeSurfaceBlendSih> {
        self.objects.self_intersection_handler
    }

    /// Make every solver with an executive see the retained handler, as upstream
    /// solvers read `m_pExecutive->m_pSelfIntersectionHandler` on each use.
    pub(super) fn sync_self_intersection_handler(&mut self) {
        let algorithm = self
            .objects
            .self_intersection_handler
            .as_ref()
            .map(MakeSurfaceBlendSih::algorithm_type);
        let curve_blend = self.objects.curve_blend_self_intersection_handler;
        let algorithm = algorithm.or_else(|| curve_blend.map(|h| h.algorithm_type()));
        for solver in self.objects.solvers.iter_mut().flatten() {
            let base = solver.base_mut();
            if base.executive.is_some() {
                base.executive_self_intersection_handler = algorithm;
                base.executive_curve_blend_sih = curve_blend;
            }
        }
    }

    /// `GetFilletErrorInfo`: what the executive recorded of its last failure
    /// (`SmFilletErrorInfo`; the code is the `SmFilletErrorType` value, `FilletErrorType::NoRoom` = 8 for the
    /// fork's `SM_FILERR_NO_ROOM`).
    #[must_use]
    pub const fn error_info(&self) -> &ErrorInfo<FilletObject> {
        &self.executive.error
    }

    /// Where the executive noted its last failure, on the caller's body, as the typed failure
    /// record names it ([`crate::error::Site`]): the error info's filleted edge, side face (else
    /// end face) and filleted vertex where each is topology of the target body (an object of
    /// an intermediate body names nothing), and its point. A no-room refusal noted without a
    /// site (`ErrorInfo::no_room_without_site`) names none: the record's site fields are
    /// then an earlier failure's. Reading it changes nothing.
    #[must_use]
    pub fn error_site(&self) -> crate::error::Site {
        use crate::error::{Site, TargetEdge, TargetFace, TargetVertex};
        let info = &self.executive.error;
        // a no-room refusal noted without a site: what the record holds is an earlier
        // failure's
        if info.no_room_without_site
            && info.code == crate::blend::fillet_geom::p1::FilletErrorType::NoRoom as i32
        {
            return Site::default();
        }
        // `Site` is the kernel's and not exhaustive: filled field by field from outside it.
        let mut site = Site::default();
        site.edge = info.edge.as_ref().and_then(TargetEdge::of_fillet_object);
        site.face = info
            .side_face
            .as_ref()
            .and_then(TargetFace::of_fillet_object)
            .or_else(|| {
                info.end_face
                    .as_ref()
                    .and_then(TargetFace::of_fillet_object)
            });
        site.vertex = info
            .vertex
            .as_ref()
            .and_then(TargetVertex::of_fillet_object);
        site.at = info.location;
        site
    }

    /// The fork's `SetSweptTurns` (smlib#79 step 4b; WR-697): a blend corner's Turn (two rounds of one
    /// convexity that turn at a sharp side edge) is Swept, its corner face the rounds' end
    /// section revolved about the side edge (an exact torus), instead of Mitred; a Swept
    /// turn the blend corner does not build is refused with its reason. Set it before
    /// [`Self::do_fillet`] (the corners are made there).
    pub fn set_swept_turns(&mut self, swept: bool) {
        self.set_turns(if swept {
            crate::blend::blend_corner::TurnChoice::Swept
        } else {
            crate::blend::blend_corner::TurnChoice::Mitre
        });
    }

    /// How the blend corners' Turns are made ([`crate::blend::blend_corner::TurnChoice`]):
    /// Mitred (the default), Swept (refused where the Swept construction does not build, as
    /// [`Self::set_swept_turns`]), or Auto, each Turn Swept where it builds and Mitred where
    /// not. Set it before [`Self::do_fillet`] (the corners are made there).
    pub fn set_turns(&mut self, turns: crate::blend::blend_corner::TurnChoice) {
        self.objects.turns = turns;
    }

    /// Not upstream: per-edge (and optionally per-vertex) turn overrides
    /// `(edge, vertex, turn, order)` read when corners are created. An entry with `vertex == None`
    /// applies to both ends of `edge`; `Some(v)` applies only when resolving a `Turn` corner at
    /// `v`. At a two-round `Turn` corner, the corner takes the [`TurnChoice`] of whichever
    /// matching blended edge meeting at its vertex carries the highest `order` (ties broken
    /// deterministically), falling back to [`Self::set_turns`] when none of the corner's edges
    /// is listed. Set before [`Self::create_corners`] / [`Self::do_fillet`].
    pub fn set_edge_turns(
        &mut self,
        edge_turns: Vec<(
            EdgeId,
            Option<VertexId>,
            crate::blend::blend_corner::TurnChoice,
            u32,
        )>,
    ) {
        self.objects.edge_turns = edge_turns;
    }

    /// Not upstream (#10876): note the blend corner's Roll-over corners
    /// ([`crate::blend::blend_corner::rollover::classify_roll_over`]) that the corners step
    /// refuses as a convex and a concave round meeting at four edges; read them with
    /// [`Self::roll_overs`]. The refusal is unchanged: the caller builds the event in two
    /// passes. Off by default. Set it before [`Self::create_corners`].
    pub fn set_roll_over_classify(&mut self, classify: bool) {
        self.objects.roll_over_classify = classify;
    }

    /// Not upstream (SolidCraft #37515): no round or chamfer rolls over a smooth far edge
    /// where its ball touches the face beside it past that face's end, and none onto two sharp
    /// rims that carry its ball only together. For the caller whose
    /// blend failed after one did ([`Self::rolled_past_a_wall`]), to build it again without
    /// and be refused as such a blend is, naming the size that fits. Set it before
    /// [`Self::create_corners`], which rolls the rounds over.
    pub fn withhold_rolls_past_walls(&mut self) {
        self.objects.past_walls = PastWalls::Withheld;
    }

    /// Whether [`Self::create_corners`] rolled a side of a round or chamfer over a smooth far
    /// edge only because its ball was read past the end of the face beside it, or both sides
    /// onto two sharp rims that carry it only together
    /// ([`Self::withhold_rolls_past_walls`]).
    #[must_use]
    pub fn rolled_past_a_wall(&self) -> bool {
        self.objects.past_walls == PastWalls::Taken
    }

    /// Not upstream (solidcraft#43194): a round whose ball rolls over a sharp edge onto `face`, a
    /// face of the target, is refused, its trim noted as a leak, as such rolls were before #40901.
    /// For the caller that builds a blend in turns, `face` made by an earlier one.
    pub fn bar_rolls_onto(&mut self, face: FaceId) {
        self.objects.not_beyond_an_edge.push(face);
    }

    /// Not upstream (#16404): the point of the first vertex where the corners step found a
    /// face beside a blended edge closing to a point, so that no blend of any size fits there;
    /// `None` where it found none.
    #[must_use]
    pub fn narrowing_vertex(&self) -> Option<crate::math::Point3> {
        self.objects.narrowing_vertex
    }

    /// Not upstream (T-5710): where the face closing to a point at [`Self::narrowing_vertex`]
    /// lies between two walls that touch along a line through that vertex, the widest that face
    /// is beside the blend (the far ends of its two edges from the other edge); `None` otherwise.
    #[must_use]
    pub fn narrowing_walls_gap(&self) -> Option<f64> {
        self.objects.narrowing_walls_gap
    }

    /// Not upstream (T-5606): whether the corners step built a Turn corner whose choice was
    /// Auto other than as the Mitre: swept, or stopped by the swept construction's failure.
    /// `false` where every such corner fell back to the Mitre, or there was none: the session
    /// with those turns mitred is this one.
    #[must_use]
    pub fn auto_turn_asked(&self) -> bool {
        self.objects.auto_turn_asked
    }

    /// Not upstream: whether the corners step came to a blend corner whose event is a Turn.
    /// The turn choices ([`Self::set_turns`], [`Self::set_edge_turns`]) are read at such a
    /// corner only, so where it came to none (made every corner, or stopped first) the
    /// session with any other choices is this one, up to where this one stopped.
    #[must_use]
    pub fn met_a_turn(&self) -> bool {
        self.objects.met_a_turn
    }

    /// Not upstream (solidcraft#20018): whether a side whose rail comes onto its own face at a
    /// joint of the blend rolls over all the same, where the sections' ball says so. Off (the
    /// default), it stays on its face. A caller turns it on to build again a blend that was
    /// refused after [`Self::kept_a_side_at_a_joint`]. Set it before
    /// [`Self::create_corners`], which rolls the rounds over.
    pub fn set_roll_over_at_joints(&mut self, roll: bool) {
        self.objects.roll_over_at_joints = roll;
    }

    /// Not upstream: whether a tube in a concave round that can't be kept, because the edges it
    /// cuts the round in end in the open, is taken by the round, bore and all, instead of the
    /// round refused (tangency-labs/solidcraft#39741). For a caller that joins the tube back and
    /// opens its bore again.
    pub fn set_tubes_left_to_caller(&mut self, left: bool) {
        self.objects.tubes_left_to_caller = left;
    }

    /// Not upstream (solidcraft#20018): whether this session kept a side on its own face
    /// because its rail comes onto it at a joint of the blend, whatever the session's outcome.
    #[must_use]
    pub fn kept_a_side_at_a_joint(&self) -> bool {
        self.objects.kept_a_side_at_a_joint
    }

    /// Not upstream (#10876): the Roll-over corners noted by the corners step
    /// ([`Self::set_roll_over_classify`]), in vertex order. Empty if collection stopped
    /// before every vertex was checked or a corner had no classification, so a partial list
    /// cannot authorize splitting the blend.
    #[must_use]
    pub fn roll_overs(&self) -> &[crate::blend::blend_corner::rollover::RollOver] {
        &self.objects.roll_overs
    }

    /// Not upstream (#22798): where the band check refused the blends only because bands
    /// cross past free ends of their edges (two edges that share no vertex and end on a face
    /// beyond, their rails running on past those ends and crossing on the face they share,
    /// as on the top of a block whose corners a sphere trims), the target edges of each such
    /// pair, two by two in the check's order; empty otherwise. Each pair's blends, built one
    /// after the other, meet where their surfaces cross: the later one runs on into the
    /// earlier one's face and the two are trimmed at their mitre there.
    #[must_use]
    pub fn bands_crossing_past_ends(&self) -> &[EdgeId] {
        &self.objects.bands_crossing_past_ends
    }

    /// Not upstream (#19967): where the band check refused the blends only for bands that
    /// overlap near free ends of both their edges, and not near their other ends, or cross past
    /// them: each such pair's target edges, two by two; empty otherwise.
    #[must_use]
    pub fn bands_meeting_at_free_ends(&self) -> &[EdgeId] {
        &self.objects.bands_meeting_at_free_ends
    }

    /// Not upstream (#24996): the pairs of blends, two by two, one of whose rails lies on the
    /// other's run-on (the part its trace extends past a free end of its edge, for the merge to
    /// cut), as on collinear edges either side of a notch rounded at one radius: the two blends
    /// are one surface there. The band check passes them, and most merge as one; where both
    /// run-ons cut the faces at an end along one curve, the merge cannot relate it twice and
    /// the session fails. Neither band reaches the other, so built one after the other they
    /// take off what both together do.
    #[must_use]
    pub fn run_ons_along_rails(&self) -> &[EdgeId] {
        &self.objects.run_ons_along_rails
    }

    /// Not upstream (#10876): the session is the blend corner's Roll-over's second pass, the
    /// concave chain (B2's remainder with B1's end arc on its end face), handed the first
    /// pass's faces, with `ends` its vertices V where the chain meets the cliff
    /// ([`crate::blend::blend_corner::rollover::concave_chain_ends`]). Its blends' concave
    /// overflow across the cliff is accepted, built as a cliff overflow and trimmed at the
    /// creases (with `fixes.fillet_cliff_overflow` and
    /// `fixes.fillet_refuse_rails_leaving_faces`), and its corners at the vertices of `ends`
    /// (only those) look for a rail's end across the cliff's tangent seam. Empty `ends`: not
    /// the second pass (the default). Set it before [`Self::create_corners`].
    pub fn set_roll_over_pass(&mut self, ends: Vec<VertexId>) {
        self.executive.set_roll_over_pass(!ends.is_empty());
        self.objects.roll_over_ends = ends;
    }

    /// Not upstream: the session builds the pieces of edges split where their ball's contact
    /// crosses a tangent seam ([`crate::blend::contact_crossings`]). Only then do its solvers
    /// take the roll-over's and corners' handling of a piece's end on that seam
    /// ([`crate::blend::fillet_solver::p1::FilletSolver::seam_split`]); every other session
    /// rolls over and builds corners as before. Off by default. Set it before
    /// [`Self::create_corners`], which rolls the rounds over.
    pub fn set_seam_split(&mut self, on: bool) {
        self.executive.seam_split = on;
    }

    /// Not upstream (#16948): the pieces whose ball rides an edge up to the point where the face
    /// beside the round closes, of edges split where those rides start
    /// ([`crate::blend::ride_to_point`]). Each is rolled onto its edge's pipe before the corners
    /// trace it, and its corner at the point is the one that runs out. None by default. Set it,
    /// with [`Self::set_seam_split`] on, before [`Self::create_corners`].
    pub fn set_point_rides(&mut self, rides: &[crate::blend::ride_to_point::PointRide]) {
        self.objects.point_rides = rides.to_vec();
    }

    /// Not the fork's (owner 2026-12-06: overflow builds): whether a concave blend (one that
    /// adds material) whose rail runs off its face across convex rims is trimmed by the
    /// planar walls beyond them (keep-surface overflow) instead of refused as a concave
    /// overflow. On by default; the ops blend turns it off only to build again a blend that
    /// took the trim ([`Self::took_concave_overflow_trim`]) and then failed, so it gets the
    /// refusal it had before the trim. Set it before [`Self::do_filleting`].
    pub fn set_concave_overflow_trim(&mut self, on: bool) {
        self.executive.concave_overflow_trim = on;
    }

    /// Not the fork's (#32426): whether an open concave round whose rail leaves its face across
    /// the rim beside the edge's end wall is trimmed by that rim's wall and the end wall
    /// together. Off by default: a caller turns it on only to build again a blend that failed
    /// after [`Self::passed_end_rim`], so every blend that builds without it keeps its faces.
    /// Set it before [`Self::do_filleting`].
    pub fn set_end_rim_trim(&mut self, on: bool) {
        self.executive.end_rim_trim = on;
    }

    /// Whether a rail of this session's blends left its face across a rim that
    /// [`Self::set_end_rim_trim`] would have trimmed it by, whatever the session's outcome.
    #[must_use]
    pub fn passed_end_rim(&self) -> bool {
        self.executive.passed_end_rim
    }

    /// Not upstream (#16948): whether a concave round whose rail leaves its face partway across
    /// a sharp convex edge and comes back across it rides that edge between the two crossings
    /// (`fillet_solver/p5/edge_ride.rs`), instead of being refused as running off its face. Off
    /// by default: a caller turns it on to build again a round that was refused
    /// ([`Self::left_an_edge_ride`]), so every round that builds without it keeps its result.
    /// Set it before [`Self::do_filleting`].
    pub fn set_ride_edges(&mut self, on: bool) {
        self.executive.ride_edges = on;
    }

    /// Whether a rail of this session could ride a sharp edge partway ([`Self::set_ride_edges`])
    /// and was judged as running off its face, the ride being off.
    #[must_use]
    pub fn left_an_edge_ride(&self) -> bool {
        self.executive.left_edge_ride
    }

    /// Whether a lone round bigger than a face beside its edge keeps that face's far edge
    /// (`true`: the ball touches the edge and stays tangent to the other face,
    /// [`crate::blend::fillet_outline`]) or rolls past it on the face continued and is trimmed
    /// at its crease (`false`, the default, how designs saved before #30466 were built, and
    /// what a session nobody asks does: a reblend after a moved face, a sub-session).
    ///
    /// Whether it is on.
    #[must_use]
    pub fn keeps_edges(&self) -> bool {
        self.executive.keep_edges
    }

    /// Sets it. Set it before
    /// [`Self::create_corners`], which decides it.
    pub fn set_keep_edges(&mut self, keep: bool) {
        self.executive.keep_edges = keep;
    }

    /// Not upstream (tangency-labs/solidcraft#41793): whether the round, asked to keep the edges
    /// ([`Self::keeps_edges`]), takes material past a far edge of its faces all the same, no ball
    /// ending on it ([`crate::blend::fillet_outline::RoundEnd::PastRim`]). Decided by
    /// [`Self::create_corners`].
    #[must_use]
    pub fn rolled_past_a_rim(&self) -> bool {
        self.executive.rolled_past_a_rim
    }

    /// Not upstream (tangency-labs/solidcraft#34108): whether an Nx1 End whose two side edges
    /// lie on two faces meeting at the vertex along a straight notch edge is built split along
    /// the notch's line, each part of its cap on its own face. Off (the default): the End keeps
    /// its cap on one face, as every round that builds so is built. A caller turns it on to
    /// build again a round whose first construction left no valid body (the ops blend, after
    /// its pointer check failed). Set it before [`Self::create_corners`], which reads it.
    pub fn set_split_ends_at_notches(&mut self, split: bool) {
        self.executive.split_ends_at_notches = split;
    }

    /// Not upstream (tangency-labs/solidcraft#36577): the tolerance the blends are approximated to
    /// is `factor` times the one worked out from their edges (1, the default). A caller sets
    /// more to build again a blend whose pieces missed each other at a corner by little more
    /// than the tolerance. Set it before preparing the blends.
    pub fn set_tolerance_factor(&mut self, factor: f64) {
        self.executive.tolerance_factor = factor;
    }

    /// Whether chamfers are made as designs saved before their sizes were measured exactly were
    /// built (`on`): a knife edge's chamfer is the chord between the contacts of the ball of
    /// radius its distance, equal distances only. Off (the default), the sizes asked: a knife
    /// edge's distances are measured along its faces from the edge, as on any other edge
    /// ([`crate::blend::chamfer_section::knife`]). Set it before preparing the chamfers.
    pub fn set_chamfers_as_before(&mut self, on: bool) {
        self.objects.measure = if on {
            ChamferMeasure::AsBefore
        } else {
            ChamferMeasure::Exact
        };
    }

    /// Whether this session's blends took the trim of [`Self::set_concave_overflow_trim`]
    /// (a rail's run off its face handed to the walls beyond it), or rode a sharp edge partway
    /// where that is on ([`Self::set_ride_edges`], #16948), whatever the session's
    /// outcome: a blend that took either and failed is built again with the trim off, and gets
    /// main's refusal.
    #[must_use]
    pub fn took_concave_overflow_trim(&self) -> bool {
        self.executive.took_concave_overflow_trim || self.executive.took_edge_ride
    }

    /// Whether a rail of this session's blends crosses a gap in its face that the blend ends at,
    /// or runs on past ([`Self::set_run_on_past_gaps`]), whatever the session's outcome.
    #[must_use]
    pub fn crossed_gap(&self) -> bool {
        self.executive.crossed_gap
    }

    /// How chamfers meeting at a vertex where every edge is chamfered close the corner
    /// (the blend corner's chamfer event, WR-716): the Mitre (the chamfer planes run on to
    /// meet each other) or the Facet (one plane through the rails' crossings), refused
    /// where the asked type does not exist; at four or more chamfers either ask gives the
    /// patch or (crossings in one plane) the Facet, as unset. Unset, the corner is the Mitre where it exists,
    /// at four or more chamfers the patch or (crossings in one plane) the Facet, and
    /// otherwise the pinned corner, never a refusal of the type (`classify_chamfer`). Three
    /// chamfers of both convexities are the exception: the pinned corner builds nothing
    /// there, so where their mitre point is outside the corner they are refused with the fit
    /// whether a type was set or not. It
    /// overrides the corner's bevel flag ([`Self::set_corner_bevel`]) at
    /// such a corner. Set it before [`Self::do_fillet`] (the corners are made there).
    pub fn set_chamfer_corner(&mut self, corner: crate::blend::blend_corner::BlendChamferCorner) {
        self.objects.chamfer_corner = Some(corner);
    }

    /// The fork's `AddSetBackVertex` (smlib#79 step 4c; WR-697): the caller sets
    /// `vertex` back (its corner's setback distance, set after the corners are made), so
    /// no Ball is built there (`IsSetBackVertex`, read by `SmBlendCorner::ClassifyBall`).
    /// Between planes, with a setback set on its corner ([`Self::set_corner_setback`], its
    /// ease with [`Self::set_corner_ease`]), the corner is then the blend corner's Setback,
    /// decided when the corners are filleted and filled as one asked with
    /// [`Self::set_set_back_fill`]; without one it stays the N x N corner (not the fork,
    /// solidcore#2933).
    /// Add it before [`Self::do_fillet`].
    pub fn add_set_back_vertex(&mut self, vertex: VertexId) {
        self.objects.set_back_vertices.push(vertex);
    }

    /// The fork's `SetSetBackFill` (smlib#104 61547af): the corner at `vertex` set back
    /// `setback` along each of its edges, with an ease `ease` before it (0: none): asked
    /// before [`Self::do_fillet`], which then makes that corner the blend corner's Setback
    /// (the vertex is no Ball, as one marked with [`Self::add_set_back_vertex`] is not),
    /// filled by the setback split, where it can.
    /// Left `open`, a G1 corner is the Setback's hole (its spring curves, no fill, ef57570);
    /// only a G2 corner (eased, or curvature-continuous sections) stays the fill's patches
    /// the caller removes. A corner asked for here that is not the Setback is refused
    /// (`CornerUnsupported`), except an N x N corner, which ignores the request as before
    /// (it builds a setback given with [`Self::set_corner_setback`] on its own setback
    /// path). Without the flag it changes nothing.
    pub fn set_set_back_fill(&mut self, vertex: VertexId, setback: f64, ease: f64, open: bool) {
        self.objects
            .set_back_fills
            .push(crate::blend::blend_corner::setback::SetBackFill {
                vertex,
                setback,
                ease,
                open,
            });
    }

    /// Not the fork (solidcore#2933): each N x N corner at a vertex marked set back
    /// ([`Self::add_set_back_vertex`]) with a setback set on it ([`Self::set_corner_setback`],
    /// its ease with [`Self::set_corner_ease`]) is classified where its setback is first read,
    /// before any corner's geometry is made: by `classify_setback` with that setback asked as
    /// its vertex's fill. The setback is not known when [`Self::create_corners`] classifies the
    /// corners: it is set on a made corner, by its identity (the fork's `SetSetBackDist`), and
    /// every caller sets it after the corners are made: `solidcore-ops`' `blend::pass` makes
    /// them and `blend::corners` sets it, SolidCraft's `smlib::core::blend` likewise
    /// (`blend_edges_stopping`, then `corners`), and the goldens runner's
    /// `setback_fillet_edges`. Where the corner is the Setback it takes the N x N
    /// corner's place, with its fill asked as [`Self::set_set_back_fill`] asks one; elsewhere
    /// (a corner `classify_setback` does not take, no setback set) it stays the N x N corner.
    ///
    /// Likewise a corner that is the Setback already (rounds of unequal radii, or
    /// curvature-continuous sections, which [`Self::create_corners`] classifies without being
    /// asked), marked or not, with a setback set on it: that setback, with its ease, is asked
    /// as its vertex's fill, so the corner builds it (or refuses it, naming one that builds:
    /// `make_setback_topology`) instead of the rule's setbacks, which read no setback set on
    /// the made corner (#16408). It is classified again with the fill asked, as the fill's
    /// order follows the ease. The one Setback that cannot take the ask is one beside a curved
    /// face asked an ease (its fill is G1 only, `classify_setback`): that corner is returned,
    /// for the session to refuse rather than build the rule's setbacks without the ask.
    ///
    /// # Errors
    /// Those of the classification.
    pub(super) fn set_back_marked_corners(&mut self, k: &Kernel) -> Result<Option<VertexId>> {
        use crate::blend::blend_corner::setback::{
            classify_setback, set_back_fill_of, setback_corner_of, SetBackFill, SetbackCorner,
        };
        let SessionObjects {
            target,
            solvers,
            corners,
            set_back_vertices,
            set_back_fills,
            ..
        } = &mut self.objects;
        let lookup = SweptSessionSolvers {
            solvers: solvers.as_slice(),
            executive: Some(&self.executive),
        };
        for corner in corners.iter_mut() {
            let Some(vertex) = corner.vertex else {
                continue;
            };
            let setback = corner.set_back_dist;
            // the Setback already (#16408), or an N x N corner a mark keeps from the Ball
            let is_setback = corner
                .blend
                .is_some_and(crate::blend::blend_corner::BlendCorner::is_setback);
            let marked_nxn = matches!(
                corner.kind,
                FilletCornerKind::ConvexNByN | FilletCornerKind::ConcaveNByN
            ) && corner.blend.is_none()
                && set_back_vertices.contains(&vertex);
            if !(is_setback || marked_nxn)
                || corner.chamfer
                || setback.is_nan()
                || setback <= 0.0
                || set_back_fill_of(set_back_fills, vertex).is_some()
            {
                continue;
            }
            let fill = SetBackFill {
                vertex,
                setback,
                ease: if corner.ease_dist > 0.0 {
                    corner.ease_dist
                } else {
                    0.0
                },
                open: false,
            };
            let mut asked = set_back_fills.clone();
            asked.push(fill);
            let class = classify_setback(
                k,
                target,
                vertex,
                corner.solver_eus.as_deref().unwrap_or_default(),
                corner.all_eus.as_deref().unwrap_or_default(),
                &lookup,
                crate::math::rad_to_deg(corner.tangency_tol_radians),
                &asked,
            )?;
            if class.event != crate::blend::blend_corner::BlendCornerEvent::Setback {
                if is_setback {
                    return Ok(Some(vertex));
                }
                continue;
            }
            if is_setback {
                // its fill's order with the ease asked (2 with one, as created without it)
                corner.setback = Some(SetbackCorner::with_order(class.order));
            } else {
                *corner = setback_corner_of(corner, class.order);
            }
            set_back_fills.push(fill);
        }
        Ok(None)
    }

    /// The fork's `GetFitSetBack` (smlib#104 f1d81f4): with a setback corner refused as too
    /// short for a convex fill (`FilletErrorType::NoRoom`), the least setback that builds
    /// one: `> 0`, `0` when none does, `< 0` when not that cause.
    #[must_use]
    pub fn fit_setback(&self) -> f64 {
        self.executive.fit_setback
    }

    /// Not the fork's (SolidCraft #27832): the open bound the fit of [`Self::fit_size`] is the
    /// fit margin under (`FilletExecutive::fit_open_limit`): no size at or past it builds.
    /// `None` where the fit is not such a bound less its margin.
    #[must_use]
    pub fn fit_open_limit(&self) -> Option<f64> {
        self.executive.fit_open_limit()
    }

    /// Not the fork's: where the blend built has a round carried on behind a notch to the one
    /// facing it, the largest radius that builds without that, which the round would have been
    /// refused with, and the middle of its edge as it was: for a caller that finds the result
    /// unusable. `None` where no round was carried on.
    #[must_use]
    pub fn size_carried_past(&self) -> Option<(f64, Option<crate::math::Point3>)> {
        let held = self.executive.held_end.as_ref()?;
        Some((held.refusal.fit, held.at))
    }

    /// Not the fork's: whether the blends were refused for taking polygon faces whole
    /// exactly at their limit ([`FilletExecutive::polygons_at_their_limit`]): every such face
    /// a point or a segment within the edges' tolerance, none taken past it.
    #[must_use]
    pub fn polygons_taken_at_their_limit(&self) -> bool {
        self.executive.polygons_at_their_limit
    }

    /// Not the fork's: whether the blends take some polygon face nearly whole, a strip of it
    /// narrower than the fit margin left, none past its limit
    /// ([`FilletExecutive::polygons_near_their_limit`]).
    #[must_use]
    pub fn polygons_near_their_limit(&self) -> bool {
        self.executive.polygons_near_their_limit
    }

    /// Not the fork's (#10843): the failure behind the session's refusal for want of room, where
    /// that failure was only given a size ([`sized_failure`]). The size helps whoever reads the
    /// refusal; a caller with another way to build a blend that failed still takes it.
    #[must_use]
    pub fn failure_sized(&self) -> Option<SizedFailure> {
        let error = &self.executive.error;
        (error.code == crate::blend::fillet_geom::p1::FilletErrorType::NoRoom as i32)
            .then(|| sized_failure(&error.comment))
            .flatten()
    }

    /// Not the fork's (#10843): whether the session's refusal is a want of room at a blend's end, found
    /// there with no size, that was given the size at which the blend stays on its faces
    /// (`FilletExecutive::refuse_corner_past_its_fit`, which keeps its words). Asked of a refusal
    /// that carries a size: without one, the same words are the refusal as it was found.
    #[must_use]
    pub fn want_of_room_sized(&self) -> bool {
        use crate::blend::blend_corner::end::END_RUNS_ON_PAST_END_FACE;
        use crate::blend::fillet_executive::{p3::END_TAKES_THE_OPEN_TURN, NoRoomReason};
        let error = &self.executive.error;
        error.code == crate::blend::fillet_geom::p1::FilletErrorType::NoRoom as i32
            && error.no_room_reason() == Some(NoRoomReason::RailLeavesFace)
            && [
                END_TAKES_THE_OPEN_TURN,
                END_RUNS_ON_PAST_END_FACE,
                END_PASSES_OVER_ITS_FACE,
            ]
            .contains(&error.comment.as_str())
    }

    /// `GetFitRadius`, `GetFitEdge`, `GetFitKind` (the fork's, tangency-labs/smlib#79
    /// a3d6d81): with a refusal as too large ([`ErrorInfo::no_room_reason`]), the largest
    /// size that builds the refused blend and its edge, computed from the refusal's cause;
    /// `None` when its cause has no size (a radius law) or no refusal noted one.
    #[must_use]
    pub fn fit_size(&self) -> Option<crate::blend::fillet_executive::FitSize<EdgeId>> {
        let fit = self.executive.fit_size()?;
        // the mapping to the caller's body the typed failure record's site uses
        let edge = fit
            .edge
            .as_ref()
            .and_then(TargetEdge::of_fillet_object)
            .map(TargetEdge::id);
        Some(crate::blend::fillet_executive::FitSize {
            size: fit.size,
            edge,
            kind: fit.kind,
        })
    }

    /// The chamfer's first distance (its setback along its first face) at which a chamfer
    /// refused as too large builds: the fit `fit` ([`Self::fit_size`], or a refusal's) read
    /// through the chamfer's definition on its edge ([`FilletSolver::chamfer`]). At the
    /// edge's wedge the offsets are linear in the sizes, `r_1 = (d_2 - d_1 cos a) / sin a`,
    /// `r_2 = (d_1 - d_2 cos a) / sin a` ([`ChamferDefinition`]), so the chamfer whose offsets
    /// are `lambda` times the asked ones is the asked chamfer scaled by `lambda`
    /// ([`ChamferDefinition::scaled`]): exact in the maps, the distance named to the rounding
    /// of the fit and of the offset and distance conversions. A fit of a radius
    /// (`FitKind::Radius`, an equal chamfer's one offset) is `lambda = fit / r_1`; a fit of a
    /// scale on two unequal offsets (`FitKind::Scale`) is `lambda` itself. A knife edge's
    /// chamfer by the ball ([`Self::set_chamfers_as_before`]: equal distances, the chord
    /// between the contacts of the ball of that radius) has offsets equal to its distance and
    /// no definition: a radius fit is its distance. One measured along its faces has none.
    /// `None` for a fit on no edge or a chord, an edge whose solver keeps no chamfer and is no
    /// knife edge chamfered, a scale fit of a knife edge, or a radius fit of a chamfer whose
    /// two offsets differ (the fit is then a scale).
    ///
    /// [`FilletSolver::chamfer`]: crate::blend::fillet_solver::p1::FilletSolver::chamfer
    /// [`ChamferDefinition`]: crate::surface::procedural_blend::chamfer::ChamferDefinition
    /// [`ChamferDefinition::scaled`]: crate::surface::procedural_blend::chamfer::ChamferDefinition::scaled
    #[must_use]
    pub fn chamfer_fit(&self, fit: crate::blend::fillet_executive::FitSize<EdgeId>) -> Option<f64> {
        use crate::blend::fillet_executive::p3::FitKind;
        let edge = fit.edge?;
        let target = self.target();
        let chamfer = self.objects.solvers.iter().flatten().find_map(|solver| {
            let base = solver.base();
            let eu = base.edgeuse(0).ok()??;
            (crate::topology::edgeuse::p1::edge(target, eu).ok()? == Some(edge))
                .then_some(base.chamfer)?
        });
        let Some(chamfer) = chamfer else {
            // a knife edge: its offsets are its distance, so the radius that fits is the
            // distance that fits
            let knife = self.objects.knife_chamfers.contains(&edge);
            return (knife
                && fit.kind == FitKind::Radius
                && fit.size.is_finite()
                && fit.size > 0.0)
                .then_some(fit.size);
        };
        let [r1, _] = chamfer.offsets().ok()?;
        // (T-7073) a chamfer held at every station: the end's checks size it by the setback
        // its ball holds (`blend_corner::end::ball_touching_on`), its own setback's factor
        if let (FitKind::Radius, Some([d, d2])) = (fit.kind, chamfer.station_setbacks()) {
            let lambda = fit.size / d;
            let [s1, _] = chamfer.scaled(lambda).setbacks();
            return (d == d2 && lambda.is_finite() && lambda > 0.0).then_some(s1);
        }
        // a distance and an angle held at every station: its ball's radius follows the wedge, so
        // it sizes nothing, as for two setbacks that differ
        if fit.kind == FitKind::Radius && chamfer.station_size().is_some() {
            return None;
        }
        let lambda = match fit.kind {
            // an equal chamfer's one offset: both offsets are r_1, to the conversion's rounding
            FitKind::Radius if chamfer.holds([r1, r1]) => fit.size / r1,
            FitKind::Scale => fit.size,
            FitKind::Radius | FitKind::Chord => return None,
        };
        let [d1, _] = chamfer.scaled(lambda).setbacks();
        (lambda.is_finite() && lambda > 0.0).then_some(d1)
    }

    /// `SetDoGlobalMerge`.
    pub fn set_do_global_merge(&mut self, do_global_merge: bool) {
        self.executive.set_do_global_merge(do_global_merge);
    }

    /// `SetDoPiecewiseMerge`: `DoFilleting` then merges the intermediate body into the
    /// target one face at a time (`DoPiecewiseMerge`). `SetFilletParameters` resets
    /// it, so set it after preparing the edges.
    pub fn set_do_piecewise_merge(&mut self, do_piecewise_merge: bool) {
        self.executive.options.piecewise_merge = do_piecewise_merge;
    }

    /// Not upstream: whether `DoFilleting` also keeps the pins and holes standing in the band
    /// of a concave round, which fills the corner over them: a pin's own walls cut the round,
    /// and a hole's walls are continued up to it. Without it such a feature is left to the
    /// merge, which may take it out with no error. `SetFilletParameters` resets it, so set it
    /// after preparing the edges.
    pub fn set_keep_features_in_fills(&mut self, keep: bool) {
        self.executive.options.keep_in_fills = keep;
    }

    /// Not upstream: whether a round that a gap in one of its faces cuts across (a groove whose
    /// wall runs on smoothly just below the edge) runs on over the face beyond the gap, instead of
    /// ending at it. Offset Face puts a round back so where it does not go back otherwise.
    /// `SetFilletParameters` resets it, so set it after preparing the edges.
    pub fn set_run_on_past_gaps(&mut self, run_on: bool) {
        self.executive.options.run_on_past_gaps = run_on;
    }

    /// `SmEdge::GetBlendEdgeuse` of a target edge.
    ///
    /// # Errors
    /// Those of [`crate::topology::edge::blend_edgeuse`].
    pub fn blend_edgeuse(&mut self, k: &Kernel, edge: EdgeId) -> Result<Option<EdgeuseId>> {
        crate::topology::edge::blend_edgeuse(k, self.objects.target, edge)
    }

    /// Construct `SmConstantDistanceFS` on the actual target sector and pseudo-B-rep.
    ///
    /// # Errors
    /// Solver identity exhaustion or the real native constructor's query failures.
    pub fn new_constant_distance_solver(
        &mut self,
        k: &Kernel,
        edgeuse: EdgeuseId,
        distance: f64,
        approx_tol: f64,
        ang_tol_rad: f64,
        tan_tol_rad: f64,
    ) -> Result<FilletSolverId> {
        self.objects.allocate_constant_distance_solver(
            k,
            edgeuse,
            distance,
            approx_tol,
            ang_tol_rad,
            tan_tol_rad,
        )
    }

    /// `GetFilletCorners`: the executive's corners in creation order.
    ///
    /// # Errors
    /// A corner list entry that is not a session corner.
    pub fn fillet_corners(&self) -> Result<Vec<FilletCornerId>> {
        self.executive
            .corners
            .iter()
            .map(|object| match object {
                FilletObject::Corner(id) => Ok(*id),
                _ => Err(invalid("executive corner is not a session corner")),
            })
            .collect()
    }

    /// `SmFilletCorner::SetSetBackDist` on one live corner. A setback (`distance > 0`) set on
    /// a corner that builds none (neither the blend corner's Setback nor an N x N corner,
    /// `blend_corner::setback::builds_setback`) is refused by [`Self::do_filleting`]
    /// (`CornerUnsupported`) rather than built without it. On a corner that is the Setback
    /// already it is the corner's asked setback, as one asked with [`Self::set_set_back_fill`]
    /// is (`set_back_marked_corners`).
    ///
    /// # Errors
    /// An unresolved corner identity.
    pub fn set_corner_setback(&mut self, id: FilletCornerId, distance: f64) -> Result<()> {
        self.objects
            .corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live in this session"))?
            .set_back_dist = distance;
        Ok(())
    }

    /// `SmFilletCorner::SetEaseDist` on one live corner (the fork's, tangency-labs/smlib
    /// `e74bbd3`, #1376): over `distance` along each edge before the corner's setback, each
    /// round's cross-section eases from its own into the curvature-continuous one, and the
    /// corner's rail-rail curves meet the rails curvature-continuously. `0.0` (the default)
    /// is none, the pinned behaviour; it acts only with a setback
    /// ([`Self::set_corner_setback`]).
    ///
    /// # Errors
    /// An unresolved corner identity.
    pub fn set_corner_ease(&mut self, id: FilletCornerId, distance: f64) -> Result<()> {
        self.objects
            .corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live in this session"))?
            .ease_dist = distance;
        Ok(())
    }

    /// `SmFilletCorner::SetBevel` on one live corner.
    ///
    /// # Errors
    /// An unresolved corner identity.
    pub fn set_corner_bevel(&mut self, id: FilletCornerId, is_bevel: bool) -> Result<()> {
        self.objects
            .corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live in this session"))?
            .set_bevel(is_bevel);
        Ok(())
    }

    /// `SetBevelCorner(pVertex)`: make the corner of a target vertex a bevel.
    ///
    /// # Errors
    /// Those of [`FilletExecutive::set_bevel_corner`]: `SM_ERR_NULL_POINTER` for a
    /// vertex without an entry, invalid input for one without a created corner.
    pub fn set_bevel_corner(&mut self, vertex: VertexId) -> Result<()> {
        let corners = &mut self.objects.corners;
        self.executive.set_bevel_corner(
            Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Vertex(vertex),
            )),
            |object| {
                let FilletObject::Corner(id) = object else {
                    return Err(invalid("object is not a corner"));
                };
                corners
                    .get_mut(id.0 as usize)
                    .ok_or_else(|| invalid("corner is not live in this session"))?
                    .set_bevel(true);
                Ok(())
            },
        )
    }
}

/// The operation of the fork's `SmFilletExecutive::NoteOpenEnd` (WR-631).
const OP_NOTE_OPEN_END: &str = "blend::fillet_executive::session::note_open_end";

impl CornerEdgeAccess<FilletObject> for SessionObjects<'_> {
    fn edges_reach_rail_ends(&mut self, k: &Kernel) -> Result<bool> {
        let Self {
            target,
            pseudo,
            solvers,
            corners,
            extended_surfaces,
            ..
        } = self;
        // A search that fails keeps the end faces as the topology continued them, as before this
        // step, so it cannot refuse a blend that built without it: only a cancel or an unported
        // path passes through. A blend too large for its end face (`false`) is still refused.
        match crate::blend::fillet_corner::topology::nx1_end::reach::reach_rail_ends(
            k,
            target,
            pseudo,
            corners,
            |id| approximation_tolerance(solvers, id),
            extended_surfaces,
        ) {
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(true),
            reached => reached,
        }
    }
    fn edges_adjust_tangent(
        &mut self,
        _k: &mut Kernel,
        corner: FilletObject,
        _executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        // AdjustTangentCorner is the base class's SM_SUCCESS at every corner: the Nx2
        // override (AdjustTwoBlendTangentCorner) went with the fork's smlib#113 (34288e5),
        // the closed Nx1 corner's with caa67d0, and every two-blend corner is a blend
        // corner, whose events adjust nothing (#2400)
        self.corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        Ok(())
    }
    fn edges_calculate(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            setback_refusal,
            extended_surfaces,
            set_back_fills,
            bands_crossing_past_ends,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        // Not the fork's: the Mitre turn that ends on its end face places Q, where its
        // crease meets that face, once both rounds are traced; its mitre and end ribs are
        // then built between placed ends by their own kinds. A corner whose crease does not
        // end there is refused with the reason
        if corner.end_face_mitre.is_some() {
            if let Some(step) = crate::blend::blend_corner::end_face_mitre::place_crease_end(
                k,
                target,
                pseudo,
                corner,
                extended_surfaces,
            )? {
                note_end_face_mitre_refusal(executive, target, corner.filleted_vertex(), step);
                return Err(crate::blend::blend_corner::end_face_mitre::refused(
                    crate::blend::blend_corner::end_face_mitre::OP_PLACE,
                    step,
                ));
            }
        }
        // The fork's (WR-697, 32fd80a): a blend corner's Mitre turn makes its mitre
        // exact where the rounds' class allows (SmBlendCorner::CalcCornerEdgeGeom), before
        // the edges' own kinds compute the rest
        // (the Mitre turn that ends on its end face is one too, at four edges: its mitre runs
        // to Q, placed above, and takes the same exact conic where its rounds allow)
        if corner.end_face_mitre.is_some()
            || corner
                .blend
                .is_some_and(|blend| blend.is_mitre_turn(corner.all_eus.as_deref()))
        {
            struct Live<'s>(&'s mut [Option<SolverObject>]);
            impl crate::blend::blend_corner::MitreSolvers for Live<'_> {
                fn ops(&mut self, id: FilletSolverId) -> Result<&mut dyn FilletSolverOps> {
                    self.0
                        .get_mut(id.0 as usize)
                        .and_then(Option::as_mut)
                        .map(live_solver_ops)
                        .ok_or_else(|| invalid("mitre solver is not live"))
                }
            }
            let mut live = Live(solvers.as_mut_slice());
            for e in corner.edges.clone() {
                let edge = pseudo.fillet_edge(e)?;
                if edge.fillet_edge_type()
                    != crate::blend::fillet_geom::p1::FilletEdgeType::FilletXFillet
                    || pseudo.brep().edge(e)?.curve.is_some()
                {
                    continue;
                }
                let exact = crate::blend::blend_corner::exact_mitre_curve(
                    k, target, pseudo, corner, e, &mut live,
                )?;
                // Not the fork's (#23151): which construction a mitre takes is read off its
                // two rounds. Cylinders take the plane conic above. Two rounds of one radius
                // on one plane, their other faces square to it, take the mitre section by
                // section, which ends at the rails' crossing, where the rounds touch and a
                // trace is not determined; it is proved or refused. Any other pair is traced.
                if !exact {
                    use crate::blend::blend_corner::section_mitre;
                    if let Some(pair) = section_mitre::section_pair(k, pseudo, e)? {
                        // a G2 pair keeps its trace, as on main, wherever the section mitre
                        // is not made (not proved, or any other failure but a cancel: pseudo
                        // is written only once the mitre is made)
                        let g2 = pair.order() == 2;
                        match section_mitre::section_mitre_curve(k, target, pseudo, corner, e, pair)
                        {
                            Err(err) if g2 && !err.is_cancelled() => {}
                            made => made?,
                        }
                    }
                }
            }
        }
        // The fork's (WR-697, 79d4763): a Ball's patch and its loop
        // (SmBlendCorner::BuildBallSurface, CalcCornerEdgeGeom), before the edges' own
        // kinds compute their curves
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_ball)
        {
            let lookup = SweptSessionSolvers {
                solvers: solvers.as_slice(),
                executive: None,
            };
            crate::blend::blend_corner::ball::ball_corner_edge_geom(
                k, target, pseudo, corner, &lookup,
            )?;
        }
        // Not the fork's (#19089): the support change's torus, its sphere's patch and the
        // edges on them, before the edges' own kinds compute their curves
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_support_ball)
        {
            crate::blend::blend_corner::support_ball::support_ball_edge_geom(
                k, target, pseudo, corner,
            )?;
        }
        // Not the fork's (#17346 / solidcore#2546): a tight-corner Join sets its exact 3D
        // elliptical seam curve and exact 2D UV trim curves before corner edge solving.
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_tight_corner_join)
        {
            let lookup = SweptSessionSolvers {
                solvers: solvers.as_slice(),
                executive: None,
            };
            crate::blend::blend_corner::tight_corner::tight_corner_edge_geom(
                k, pseudo, corner, &lookup,
            )?;
        }
        // WR-716: the chamfer event's edges as exact lines and its facet's plane, before
        // the edges' own kinds would march them
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_chamfer)
        {
            crate::blend::blend_corner::chamfer::chamfer_corner_edge_geom(k, pseudo, corner)?;
        }
        // The fork's (61547af, smlib#104): a Setback's fill, its base points and its spring
        // curves (SmBlendCorner::BuildSetBackFill, CalcCornerEdgeGeom), before the edges' own
        // kinds compute their curves
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_setback)
        {
            let refused = {
                let mut live = SetbackSessionSolvers {
                    solvers: solvers.as_mut_slice(),
                    executive: &*executive,
                    corner: id,
                };
                crate::blend::blend_corner::setback::build_setback_fill(
                    k,
                    target,
                    pseudo,
                    corner,
                    &mut live,
                    set_back_fills,
                )?
            };
            if let Err(refusal) = refused {
                note_setback_refusal(executive, target, corner.filleted_vertex(), &refusal);
                *setback_refusal = refusal.refusal;
                return Err(setback_refused("SmBlendCorner::BuildSetBackFill", &refusal));
            }
        }
        // The fork's (WR-697, 6fd0411, 6e79de5): a Mixed corner's edges and its two faces'
        // surfaces (SmBlendCorner::CalcMixedEdgeGeom), before the base's
        // CalcCornerEdgeGeom; its edges are all precomputed
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_mixed)
        {
            let lookup = SweptSessionSolvers {
                solvers: solvers.as_slice(),
                executive: None,
            };
            crate::blend::blend_corner::mixed::calc_mixed_edge_geom(
                k, target, pseudo, corner, &lookup,
            )?;
        }
        // The fork's (WR-697, e647dac): a Swept turn's torus and its arc A-B
        // (SmBlendCorner::BuildSweptSurface, CalcCornerEdgeGeom), before the edges' own
        // kinds compute the rest
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_swept)
        {
            let lookup = SweptSessionSolvers {
                solvers: solvers.as_slice(),
                executive: None,
            };
            crate::blend::blend_corner::swept::swept_corner_edge_geom(
                k, target, pseudo, corner, &lookup,
            )?;
        }
        // WR-303: the Nx1 corner's end rib hands the round to the global merge; in a
        // cliff overflow (WR-631) the end is left open, noted for the subtraction.
        let cliff_overflow = executive.cliff_overflow;
        // the rails' rollover follows the corners' edges, not in a cliff overflow (#2406)
        let rolls_over = executive.options.classification && !cliff_overflow;
        let mut open_ends = Vec::new();
        let mut end_not_found = false;
        let mut note_open_end = |eu, vertex, end_face, section| -> Result<()> {
            // GetFilletSolverOfEdgeuse(pFilEdgeuse), then NoteOpenEnd
            let solver = executive
                .fillet_solver_of_edgeuse(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Edgeuse(eu),
                ))
                .ok_or_else(|| null_defect(OP_NOTE_OPEN_END, SOLVER_OF_BLENDED_EDGEUSE))?;
            open_ends.push(OpenEnd {
                solver,
                vertex: FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(vertex)),
                end_face: FilletObject::Topology(FilletBody::Target, EntityRef::Face(end_face)),
                section,
            });
            Ok(())
        };
        if corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_end)
        {
            // The fork's SmBlendCorner::CalcEndEdgeGeom (53c47b8, 41a39ec): an End's edges,
            // its rail past its side edge refused naming the radius that reaches it
            let lookup = SweptSessionSolvers {
                solvers: solvers.as_slice(),
                executive: Some(&*executive),
            };
            // Not the fork's (#2406): an End at a smooth vertex whose rail rolls over its
            // side face's tangent edge before the End's plane builds its edges once the
            // rails' rollover has traced the rail on the face beyond (the adjusted
            // corner's pass)
            if crate::blend::blend_corner::end::end_awaits_rollover(
                k, target, pseudo, corner, &lookup, rolls_over,
            )? {
                // in the adjusted corner's pass the rollover has run: an End that would wait
                // again would be left without edges, its cap built on none (#15906). A stage
                // failure with no reason the kernel names (a defect), built on purpose
                if executive.rollover_adjusting {
                    return Err(defect(
                        "SmBlendCorner::CalcEndEdgeGeom",
                        "in the adjusted corner's pass the rollover has run, so no End waits for it again",
                    ));
                }
                return Ok(());
            }
            // Not the fork's (#38477): the rollover did not solve the rail's end this End
            // waited for: the traced end that stood in for it is none, and the rib fails
            for &(waiting, rail_end) in &executive.awaiting_rollover {
                if executive.rollover_adjusting && waiting == FilletObject::Corner(id) {
                    let end = pseudo.fillet_vertex_mut(rail_end)?;
                    if end.stands_in || !end.is_processed() {
                        end.set_status(crate::blend::fillet_geom::p1::FilStatus::NoIntRailEu);
                        end_not_found = true;
                    }
                }
            }
            // Not the fork's (#24779): the rims of the concave overflow trim (not the
            // Roll-over's pass), whose walls continued trim the blends over them
            let concave_rims: Vec<EdgeId> = if cliff_overflow
                && executive.took_concave_overflow_trim
                && !executive.roll_over_pass
            {
                executive
                    .continued_cliffs
                    .values()
                    .flatten()
                    .map(|&(rim, _)| rim)
                    .collect()
            } else {
                Vec::new()
            };
            let refusal = crate::blend::blend_corner::end::calc_end_edge_geom(
                k,
                target,
                pseudo,
                corner,
                &lookup,
                cliff_overflow,
                &concave_rims,
                &mut note_open_end,
            )?;
            executive.open_ends.append(&mut open_ends);
            let refusal = match refusal {
                crate::blend::blend_corner::end::EndEdges::Built => None,
                crate::blend::blend_corner::end::EndEdges::GlobalMerge => {
                    executive.options.global_merge = true;
                    None
                }
                // Not the fork's (#38477): built in the adjusted corner's pass, the rail's
                // traced end standing in until the rollover finds its end. With no rollover
                // to come the rib is computed now, and fails for its missing end
                crate::blend::blend_corner::end::EndEdges::AwaitsRollover(rail_end) => {
                    if rolls_over
                        && !executive.rollover_adjusting
                        && crate::blend::blend_corner::end::place_at_traced_end(
                            k, target, pseudo, corner, rail_end,
                        )?
                    {
                        pseudo.fillet_vertex_mut(rail_end)?.set_stands_in();
                        executive
                            .awaiting_rollover
                            .push((FilletObject::Corner(id), rail_end));
                        return Ok(());
                    }
                    None
                }
                crate::blend::blend_corner::end::EndEdges::Refused(refusal) => Some(refusal),
            };
            let fit_edge = |refusal: &crate::blend::blend_corner::end::EndRefusal| {
                refusal
                    .edge
                    .map(|e| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e)))
            };
            // Not the fork's: the face a refused round is too large to end on, and a point in it;
            // a face without one goes unnamed, a stop asked for while it is looked for is passed on
            let narrow_end =
                |target: &mut Brep, refusal: &crate::blend::blend_corner::end::EndRefusal| {
                    let Some(face) = refusal.narrow_end_face else {
                        return Ok(None);
                    };
                    match crate::topology::face::p2::calculate_an_internal_point(k, target, face) {
                        Ok(at) => {
                            let face = EntityRef::Face(face);
                            Ok(Some((FilletObject::Topology(FilletBody::Target, face), at)))
                        }
                        Err(e) if e.is_unported_or_cancelled() => Err(e),
                        Err(_) => Ok(None),
                    }
                };
            if let Some(held) = corner.refusal_carried_past.take() {
                let edge = fit_edge(&held);
                // the edge's middle; one that cannot be read leaves the size without a point
                let at = held.edge.and_then(|e| {
                    let rec = target.edge(e).ok()?;
                    let t = rec.interval.evaluate(0.5);
                    rec.curve.as_ref()?.evaluate_point(k, t).ok()
                });
                let narrow = narrow_end(target, &held)?;
                executive.hold_end(held, edge, at, narrow);
            }
            if let Some(refusal) = refusal {
                let narrow = narrow_end(target, &refusal)?;
                executive.note_end_refusal(&refusal, fit_edge(&refusal), narrow);
                return Err(SolidError::blend(
                    "SmBlendCorner::CalcEndEdgeGeom",
                    crate::error::blend::BlendFailure::CornerRefused,
                ));
            }
        } else {
            // WR-674: a round's end where its edge runs on tangentially is left open too.
            let dropped =
                corner.drop_end_rib(k, target, pseudo, cliff_overflow, true, &mut note_open_end)?;
            executive.open_ends.append(&mut open_ends);
            if dropped == EndRibDrop::GlobalMerge {
                executive.options.global_merge = true;
            }
        }
        corner.place_run_into_end_face(target, pseudo)?;
        let mut context = SessionCornerEdgeContext {
            k: &mut *k,
            target,
            pseudo,
            lookup: SessionEdgeLookup {
                solvers,
                extended_surfaces,
                straight_side: None,
            },
            corner: id,
            do_global_merge: executive.options.global_merge,
            error: &mut executive.error,
        };
        let built = corner.calc_corner_edge_geom_with(
            &mut context,
            |context, corner, edge| {
                let corners = CornerLookup {
                    table: None,
                    this: Some((Some(context.corner), corner)),
                    exec: None,
                };
                // SmFilletCorner::RecordFilletError -> m_pExecutive->NoteFilletError:
                // the corner code notes into its own identities, replayed into the
                // executive's record.
                let mut note = ErrorInfo::default();
                // Not upstream (#39736): a gap between two mitred rounds is cut, and then
                // patched, on its side face carried on straight where the mitre's end lies on
                // that and off the surface held for the face. Under a global merge the side cut is left as it was.
                if !context.do_global_merge {
                    match corner.straight_gap_side(
                        context.k,
                        context.target,
                        context.pseudo,
                        edge,
                        &context.lookup,
                    ) {
                        Ok(Some(side)) => context.lookup.straight_side = Some(side),
                        Err(e) if e.is_cancelled() => return Err(e),
                        // the cut goes on by the held surface, and says itself what is wrong
                        Ok(None) | Err(_) => {}
                    }
                }
                let result = context
                    .pseudo
                    .calc_corner_edge_geom_with_context_and_error_info(
                        context.k,
                        edge,
                        corners,
                        &mut context.lookup,
                        context.target,
                        Some(&mut note),
                    );
                replay_corner_error(context.error, &note);
                result
            },
            |context| context.do_global_merge,
            |context| &mut *context.pseudo,
            |context, edge| context.pseudo.delete_wire_fillet_edge(context.k, edge),
        );
        // the gap's patch is made on the surface its side cut was
        if let Some((face, surface)) = context.lookup.straight_side.take() {
            extended_surfaces.insert(face, surface);
        }
        match built {
            // an End whose contact line passes over its end face is refused as too large,
            // naming the radius that fits (noted, so the executive keeps it)
            Err(e) if !e.is_unported_or_cancelled() => {
                let e = end_passing_over_end_face(
                    k,
                    target,
                    pseudo,
                    solvers.as_slice(),
                    extended_surfaces,
                    corners.as_slice(),
                    id.0 as usize,
                    false,
                    executive,
                    e,
                )?;
                let e = end_running_on_past_end_face(
                    k,
                    target,
                    corners.as_slice(),
                    id.0 as usize,
                    executive,
                    e,
                )?;
                note_turn_crossing_past_side_edge(
                    k,
                    target,
                    pseudo,
                    solvers.as_slice(),
                    corners.as_slice(),
                    id.0 as usize,
                    executive,
                    bands_crossing_past_ends,
                )?;
                Err(e)
            }
            built => {
                if built.is_ok() {
                    // (#38477) no rib is kept without the end it waited for
                    if end_not_found {
                        return Err(SolidError::blend(
                            "SmBlendCorner::CalcEndEdgeGeom",
                            crate::error::blend::BlendFailure::CornerRefused,
                        ));
                    }
                    // (#37670) a Turn whose side face's cut now finds a curve past the side
                    // (#41032) builds its edges, and the blend fails at the trim instead
                    note_turn_crossing_past_side_edge(
                        k,
                        target,
                        pseudo,
                        solvers.as_slice(),
                        corners.as_slice(),
                        id.0 as usize,
                        executive,
                        bands_crossing_past_ends,
                    )?;
                    if let Some(corner) = corners.get_mut(id.0 as usize) {
                        if corner.end_cap.is_some() {
                            corner.split_smooth_end_at_step_face(k, target, pseudo, id)?;
                        }
                    }
                }
                built
            }
        }
    }
}

impl EdgeMapAccess<FilletObject> for SessionObjects<'_> {
    fn mapping_edges(&self, body: FilletObject) -> Result<Vec<FilletObject>> {
        FaceStitchAccess::stitch_edges(self, body)
    }
    fn mapping_solver_geoms(&self, solver: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("mapping solver is not retained"));
        };
        Ok(self
            .solver(id)?
            .base()
            .fillet_geoms
            .iter()
            .copied()
            .map(FilletObject::Geometry)
            .collect())
    }
    fn mapping_geom_rails(&self, geom: FilletObject) -> Result<Vec<Option<FilletObject>>> {
        let FilletObject::Geometry(id) = geom else {
            return Err(invalid("mapping geometry is not retained"));
        };
        let geom = self.pseudo.geom(id)?;
        Ok(geom
            .rails
            .iter()
            .copied()
            .chain(geom.other_rails1.iter().copied().map(Some))
            .chain(geom.other_rails2.iter().copied().map(Some))
            .map(|edge| {
                edge.map(|edge| FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edge(edge)))
            })
            .collect())
    }
    fn mapping_side_edgeuses(&self, geom: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Geometry(id) = geom else {
            return Err(invalid("mapping geometry is not retained"));
        };
        Ok(self
            .pseudo
            .geom(id)?
            .side_eus
            .iter()
            .copied()
            .map(|eu| FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edgeuse(eu)))
            .collect())
    }
    fn mapping_edgeuse_edge(&self, edgeuse: FilletObject) -> Result<Option<FilletObject>> {
        let FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edgeuse(eu)) = edgeuse else {
            return Err(invalid("mapping edgeuse is not actual pseudo topology"));
        };
        Ok(self
            .pseudo
            .brep()
            .edgeuse(eu)?
            .edge
            .map(|edge| FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edge(edge))))
    }
    fn mapping_original_face(&self, edge: FilletObject) -> Result<Option<FilletObject>> {
        Ok(self
            .mapping_edge(edge)?
            .original_face()
            .map(|face| FilletObject::Topology(FilletBody::Target, EntityRef::Face(face))))
    }
    fn mapping_original_edge(&self, edge: FilletObject) -> Result<Option<FilletObject>> {
        Ok(self
            .mapping_edge(edge)?
            .original_edge()
            .map(|edge| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge))))
    }
    fn mapping_corner_edges(&self, corner: FilletObject) -> Result<Vec<Option<FilletObject>>> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("mapping corner is not retained"));
        };
        let corner = self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("mapping corner is not live"))?;
        Ok(corner
            .edges
            .iter()
            .copied()
            .map(|edge| {
                Some(FilletObject::Topology(
                    FilletBody::Pseudo,
                    EntityRef::Edge(edge),
                ))
            })
            .collect())
    }
    fn mapping_setback(&self, corner: FilletObject) -> Result<f64> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("mapping corner is not retained"));
        };
        Ok(self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("mapping corner is not live"))?
            .set_back_dist())
    }
    fn mapping_note(
        &self,
        edge: FilletObject,
    ) -> Result<(
        Option<&'static str>,
        crate::blend::fillet_geom::p1::FilletEdgeType,
        crate::blend::fillet_geom::p1::FilStatus,
    )> {
        let edge = self.mapping_edge(edge)?;
        Ok((edge.name(), edge.fillet_edge_type(), edge.status()))
    }
    fn mapping_find(
        &mut self,
        k: &mut Kernel,
        edge: FilletObject,
        candidates: &[FilletObject],
        middles: &mut EdgeMiddles,
        multiple: bool,
    ) -> Result<()> {
        let FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edge(edge)) = edge else {
            return Err(invalid("mapping edge is not actual pseudo topology"));
        };
        let candidates = candidates
            .iter()
            .map(|object| {
                let FilletObject::IntermediateTopology(EntityRef::Edge(edge)) = *object else {
                    return Err(invalid(
                        "mapping candidate is not actual intermediate topology",
                    ));
                };
                Ok(edge)
            })
            .collect::<Result<Vec<_>>>()?;
        let body = self
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        self.pseudo
            .find_fillet_brep_edge_with(k, edge, body, &candidates, middles, multiple)
    }
    fn mapping_split_rail(
        &mut self,
        k: &mut Kernel,
        geom: FilletObject,
        rail: FilletObject,
        candidates: &[FilletObject],
        middles: &mut EdgeMiddles,
    ) -> Result<()> {
        let FilletObject::Geometry(g) = geom else {
            return Err(invalid("mapping geometry is not retained"));
        };
        let FilletObject::Topology(FilletBody::Pseudo, EntityRef::Edge(rail)) = rail else {
            return Err(invalid("mapping edge is not actual pseudo topology"));
        };
        let candidates = candidates
            .iter()
            .map(|object| {
                let FilletObject::IntermediateTopology(EntityRef::Edge(edge)) = *object else {
                    return Err(invalid(
                        "mapping candidate is not actual intermediate topology",
                    ));
                };
                Ok(edge)
            })
            .collect::<Result<Vec<_>>>()?;
        if self.pseudo.geom(g)?.rail_side(rail).is_none() {
            return Err(invalid("mapping rail is not the geometry's"));
        }
        // a rail already split (at a cliff, or where another blend's rail touches it) is
        // offered piece by piece: a piece the stitch split again, where another round's rail
        // runs along part of it, is split there too; a piece one edge matches whole is kept
        let body = self
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let Some(pieces) =
            self.pseudo
                .fillet_brep_pieces_along(k, rail, body, &candidates, middles)?
        else {
            return Ok(());
        };
        let pieces = crate::blend::fillet_solver::p1::RetainedRailOwnership::with_context(
            k,
            &mut self.pseudo,
            &mut self.attributes,
            |k, pseudo, ownership| {
                crate::blend::fillet_solver::p1::split_rail_along(
                    k, pseudo, ownership, g, rail, &pieces,
                )
            },
        )?;
        if !self
            .pseudo
            .geom_mut(g)?
            .insert_rail_pieces_after(rail, pieces)
        {
            return Err(invalid("mapping rail is not the geometry's"));
        }
        Ok(())
    }
}

impl crate::blend::fillet_executive::p1::SmoothSequenceAccess<FilletObject> for SessionObjects<'_> {
    fn smooth_edge_edgeuses(&self, edge: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
            return Err(invalid("smooth-sequence edge is not in the target"));
        };
        Ok(
            crate::topology::edge::edgeuses(self.target, id, None, None)?
                .into_iter()
                .map(|eu| FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu)))
                .collect(),
        )
    }

    fn smooth_solver_edge(&self, solver: FilletObject) -> Result<FilletObject> {
        self.vertices_solver_edge(solver)
    }

    fn smooth_solver_corner(
        &self,
        executive: &FilletExecutive<FilletObject>,
        solver: FilletObject,
        index: usize,
    ) -> Result<Option<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let s = self
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("solver is not live"))?;
        let Some(vertex) = s.base().vertex(self.target, index)? else {
            return Ok(None);
        };
        executive.fillet_corner_of_vertex(FilletObject::Topology(
            FilletBody::Target,
            EntityRef::Vertex(vertex),
        ))
    }

    fn smooth_corner_tangent_solver(
        &self,
        k: &Kernel,
        executive: &FilletExecutive<FilletObject>,
        corner: FilletObject,
        solver: FilletObject,
    ) -> Result<Option<FilletObject>> {
        let FilletObject::Solver(sid) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let corner = self.corner_object(corner)?;
        let tangent =
            corner.tangent_fillet_solver_with_lookup(k, self.target, sid, |eu| match executive
                .fillet_solver_of_edgeuse(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Edgeuse(eu),
                )) {
                Some(FilletObject::Solver(id)) => Some(id),
                _ => None,
            })?;
        Ok(tangent.map(FilletObject::Solver))
    }

    fn smooth_solver_edge0_id(&self, solver: FilletObject) -> Result<EdgeId> {
        let edge = self.vertices_solver_edge(solver)?;
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
            return Err(invalid("solver edge is not in the target"));
        };
        Ok(id)
    }

    fn smooth_target_brep(&self) -> Result<&Brep> {
        Ok(&*self.target)
    }

    fn smooth_with_target_mut<T>(
        &mut self,
        edges: &[EdgeId],
        f: impl FnOnce(&mut Brep) -> Result<T>,
    ) -> Result<T> {
        for &edge in edges {
            self.edge_caches.remove(&edge);
        }
        f(self.target)
    }

    fn smooth_set_edge_curve(
        &mut self,
        k: &mut Kernel,
        edge: EdgeId,
        curve: crate::curve::curve::Curve,
    ) -> Result<()> {
        self.edge_caches.remove(&edge);
        let serial = self.target_serial;
        let key_of = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
        crate::topology::brep::p3::seed_records_since(
            &mut self.notification_records,
            self.target,
            &key_of,
        );
        crate::topology::brep::p3::with_lent_context(k, |_k, context| {
            let mut env = crate::topology::edge::NotifyEnv {
                records: &mut self.notification_records,
                attributes: &mut self.attributes,
                context: Some(context),
                key_of: &key_of,
            };
            let _ = crate::topology::edge::set_curve(
                self.target,
                edge,
                Some(curve),
                crate::topology::edge::SetCurveOptions {
                    delete_old_curve: true,
                    dbg_warn_leaks: true,
                    call_notify: true,
                },
                &mut env,
                [None, None],
            )?;
            Ok(())
        })?
    }

    fn smooth_solver_original_curve(
        &self,
        solver: FilletObject,
    ) -> Result<Option<&crate::curve::curve::Curve>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let s = self
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("solver is not live"))?;
        Ok(match s {
            SolverObject::VariableRadius(vr) => vr.curve_based.original_curve(),
            _ => None,
        })
    }

    fn smooth_set_solver_original_curve(
        &mut self,
        solver: FilletObject,
        curve: crate::curve::curve::Curve,
    ) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let s = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live"))?;
        if let SolverObject::VariableRadius(vr) = s {
            vr.curve_based.set_original_curve(Some(curve));
        }
        Ok(())
    }

    fn smooth_set_solver_law_interval(
        &mut self,
        solver: FilletObject,
        interval: crate::geom::extent1d::Extent1d,
    ) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let s = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live"))?;
        if let SolverObject::VariableRadius(vr) = s {
            vr.set_fillet_law_interval(interval);
        }
        Ok(())
    }

    fn smooth_reverse_solver_law(&mut self, solver: FilletObject) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let s = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live"))?;
        if let SolverObject::VariableRadius(vr) = s {
            vr.law_orientation = !vr.law_orientation;
        }
        Ok(())
    }
}

impl BrepCreationAccess<FilletObject> for SessionObjects<'_> {
    fn creation_smooth(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        executive.process_smooth_edge_sequences_narrow(k, self)
    }

    fn creation_extend_trace_to_its_rails(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        trace_reach::extend_trace_to_its_rails(k, self.target, current)
    }

    fn creation_ball_is_regular(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<(ball_regular::BallStation, bool)> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let const_radius = current.solver_type()? == FilletSolverType::ConstRadius;
        let station = ball_regular::ball_is_regular(k, self.target, current)?;
        Ok((station, const_radius))
    }

    fn creation_end_fit_past_side_edges(
        &mut self,
        k: &Kernel,
        corner: FilletObject,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<Option<(f64, FilletObject)>> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let SessionObjects {
            target,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        if corner.blend.is_none() {
            return Ok(None);
        }
        let lookup = SweptSessionSolvers {
            solvers: solvers.as_slice(),
            executive: Some(executive),
        };
        let const_radius = || -> Result<bool> {
            let eu = corner
                .solver_eus
                .as_deref()
                .and_then(|eus| eus.first().copied())
                .ok_or_else(|| invalid("corner without blended edge use"))?;
            let kind = lookup.live(eu)?.solver_type()?;
            Ok(matches!(
                kind,
                FilletSolverType::ConstRadius | FilletSolverType::ConstRadiusAssisted
            ))
        };
        Ok(crate::blend::blend_corner::end::fit_of_end_past_side_edges(
            k,
            target,
            corner,
            &lookup,
            const_radius,
        )?
        .map(|(fit, edge)| {
            (
                fit,
                FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)),
            )
        }))
    }

    fn creation_end_fit_into_the_part(
        &mut self,
        k: &Kernel,
        corner: FilletObject,
        executive: &FilletExecutive<FilletObject>,
        cap: f64,
    ) -> Result<Option<(f64, FilletObject)>> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let SessionObjects {
            target,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        if corner.blend.is_none() {
            return Ok(None);
        }
        let lookup = SweptSessionSolvers {
            solvers: solvers.as_slice(),
            executive: Some(executive),
        };
        Ok(crate::blend::blend_corner::end::fit_of_end_into_the_part(
            k, target, corner, &lookup, cap,
        )?
        .map(|(fit, edge)| {
            (
                fit,
                FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)),
            )
        }))
    }

    fn creation_end_short_of_its_face(
        &mut self,
        k: &Kernel,
        corner: FilletObject,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<Option<(f64, FilletObject)>> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let lookup = SweptSessionSolvers {
            solvers: solvers.as_slice(),
            executive: Some(executive),
        };
        Ok(
            fit_size::end_short_of_its_face(k, target, pseudo, corner, &lookup)?.map(
                |(fit, edge)| {
                    (
                        fit,
                        FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)),
                    )
                },
            ),
        )
    }

    fn creation_merged_ends_run_on(
        &mut self,
        k: &Kernel,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<bool> {
        let mut found = false;
        for &corner in &executive.corners {
            let FilletObject::Corner(id) = corner else {
                return Err(invalid("object is not a corner"));
            };
            let corner = self
                .corners
                .get(id.0 as usize)
                .ok_or_else(|| invalid("corner is not live"))?;
            if crate::blend::blend_corner::end::ends_square_at_a_bend(k, self.target, corner)? {
                return Ok(false);
            }
            // a corner with edges of its own needs no merge
            let (true, &[start, end]) = (corner.edges.is_empty(), corner.vertices.as_slice())
            else {
                continue;
            };
            // the rail ends of a planned end are placed by its plan, not where the rails end
            let mut planned = false;
            for fv in [start, end] {
                planned |= self.pseudo.fillet_vertex(fv)?.fillet_vertex_type()
                    == FilletVertexType::Precomputed;
            }
            let on_end_face = corner
                .blend
                .is_some_and(|b| b.end == crate::blend::blend_corner::BlendEnd::OnEndFace);
            if planned || !on_end_face {
                return Ok(false);
            }
            found = true;
        }
        Ok(found)
    }

    fn creation_solver_fit(
        &self,
        solver: FilletObject,
    ) -> Result<Option<crate::blend::fillet_executive::p3::SolverFit<FilletObject>>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let base = current.base();
        let Some(edgeuse) = base.edgeuse(0)? else {
            return Ok(None);
        };
        let Some(edge) = crate::topology::edgeuse::p1::edge(self.target, edgeuse)? else {
            return Ok(None);
        };
        // FitMargin: a thousand of the blended edge's tolerances
        let tolerance = crate::topology::edge::tolerance(self.target, edge)?;
        let fit_margin = 1000.0 * tolerance;
        let offsets = match (base.surface(0)?, base.surface(1)?) {
            (Some(a), Some(b)) => Some([a.surface.offset_distance(), b.surface.offset_distance()]),
            _ => None,
        };
        let chord = match current {
            SolverObject::ConstantDistance(s) if s.solver.station_size().is_none() => {
                Some(s.distance())
            }
            _ => None,
        };
        Ok(Some(crate::blend::fillet_executive::p3::SolverFit {
            edge: FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)),
            fit_margin,
            tolerance,
            offsets,
            chord,
        }))
    }

    fn creation_band_cuts_the_part(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<Option<crate::blend::fillet_executive::p3::SolverCut<FilletObject>>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        // sm_BlendAddsMaterial: IsConcaveEdge of the solver's edge
        let edgeuse = current
            .base()
            .edgeuse(0)?
            .ok_or_else(|| null_defect(OP, SOLVER_ON_ITS_EDGEUSE))?;
        let edge = crate::topology::edgeuse::p1::edge(self.target, edgeuse)?
            .ok_or_else(|| edgeuse_without_edge(OP, edgeuse))?;
        // a sheet's edge bounds no material: there is no part for the band to cut (not the
        // fork's, whose `sm_BlendAddsMaterial` fails there, and the fillet with it)
        if !crate::blend::fillet_solver::p5::edge_bounds_material(self.target, edge)?
            || crate::blend::fillet_solver::p5::is_concave_edge(k, self.target, edge)?
        {
            return Ok(None);
        }
        let Some(mut sections) =
            band_cuts::band_sections(k, self.target, current, &mut self.band_cut_cache)?
        else {
            return Ok(None);
        };
        // (#21937) a run of cutting sections that reaches an end of the edge is no cut there
        // only where the part runs out: where the band runs on along a blended edge the edge
        // goes on into smoothly, onto sections that keep material, it cuts the part as one
        // with material kept on both sides along the edge would
        let mut beyond = [false; 2];
        for (end, open) in sections.open_ends().into_iter().enumerate() {
            if !open {
                continue;
            }
            for v in [
                crate::topology::edge::start_vertex(self.target, edge)?,
                crate::topology::edge::end_vertex(self.target, edge)?,
            ]
            .into_iter()
            .flatten()
            {
                let at = crate::topology::vertex::point(self.target, v)?;
                if sections.end_at(at) == end && self.band_kept_beyond(k, id.0 as usize, edge, v)? {
                    if let Some(kept) = beyond.get_mut(end) {
                        *kept = true;
                    }
                }
            }
        }
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let Some(cut) = band_cuts::band_cut_of(
            k,
            self.target,
            current,
            &mut self.band_cut_cache,
            &mut sections,
            beyond,
        )?
        else {
            return Ok(None);
        };
        let chamfer = current.base().fsg.as_ref().is_some_and(|fsg| {
            fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear
        });
        Ok(Some(crate::blend::fillet_executive::p3::SolverCut {
            radius: cut.radius,
            setback: cut.setback,
            edge: Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Edge(edge),
            )),
            chamfer,
        }))
    }

    fn creation_band_breaks_through(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<Option<crate::blend::fillet_executive::p3::SolverCut<FilletObject>>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        // a convex blend only (sm_BlendAddsMaterial: IsConcaveEdge of the solver's edge)
        let edgeuse = current
            .base()
            .edgeuse(0)?
            .ok_or_else(|| null_defect(OP, SOLVER_ON_ITS_EDGEUSE))?;
        let edge = crate::topology::edgeuse::p1::edge(self.target, edgeuse)?
            .ok_or_else(|| edgeuse_without_edge(OP, edgeuse))?;
        // a sheet's edge bounds no material: there is no part for the band to cut (not the
        // fork's, whose `sm_BlendAddsMaterial` fails there, and the fillet with it)
        if !crate::blend::fillet_solver::p5::edge_bounds_material(self.target, edge)?
            || crate::blend::fillet_solver::p5::is_concave_edge(k, self.target, edge)?
        {
            return Ok(None);
        }
        // judged against the part alone first: the fills below are built only for a blend
        // that would break through without them
        let Some(alone) = band_cuts::band_breaks_through_the_part_cached(
            k,
            self.target,
            current,
            Vec::new(),
            &mut self.band_cut_cache,
        )?
        else {
            return Ok(None);
        };
        // the material the concave rounds of the same blend add, which the section may run
        // through (the rig's 1668-fillet-both-sides-of-thin-wall-r7). Counted only where
        // the round adds its whole section along its whole edge:
        // - not in the Roll-over's second pass, whose concave overflow across the cliff is
        //   accepted and trimmed flush with the cliff (`choose_cliff_overflow`); anywhere
        //   else a concave round whose rail leaves its face is refused there
        //   (`ConcaveOverflow`), so a fillet that builds has every rail on its face;
        // - not where an end of its edge is a set-back vertex, by either door (marked, or
        //   asked a fill), or meets the edge of another blend of this fillet: a corner or
        //   set-back patch replaces the round there, and its shape is not known yet (the
        //   corners are made after this judgement);
        // - and only where both ends of its edge are closed square (`ConcaveFill::of_round`)
        let mut fills = Vec::new();
        if self.roll_over_ends.is_empty() {
            let mut edges = Vec::new();
            for (index, solver) in self.solvers.iter().enumerate() {
                // only a solver the executive loaded (`LoadFilletSolver` binds it to the
                // executive): one allocated but never loaded is never built, so its round
                // adds nothing
                let Some(solver) = solver
                    .as_ref()
                    .filter(|solver| solver.base().fillet_executive().is_some())
                else {
                    continue;
                };
                if let Some(edge) = solver
                    .base()
                    .edgeuse(0)?
                    .map(|edgeuse| crate::topology::edgeuse::p1::edge(self.target, edgeuse))
                    .transpose()?
                    .flatten()
                {
                    edges.push((index, edge));
                }
            }
            let set_back = |v: VertexId| {
                self.set_back_vertices.contains(&v)
                    || crate::blend::blend_corner::setback::set_back_fill_of(
                        &self.set_back_fills,
                        v,
                    )
                    .is_some()
            };
            let mut candidates = Vec::new();
            for &(index, other_edge) in &edges {
                if index == id.0 as usize
                    || !crate::blend::fillet_solver::p5::is_concave_edge(
                        k,
                        self.target,
                        other_edge,
                    )?
                {
                    continue;
                }
                let (start, end) =
                    crate::topology::edge::start_end_vertices(self.target, other_edge)?;
                let (Some(start), Some(end)) = (start, end) else {
                    continue;
                };
                let mut alone = !set_back(start) && !set_back(end);
                for &(j, edge) in &edges {
                    if !alone || j == index {
                        continue;
                    }
                    let (s, e) = crate::topology::edge::start_end_vertices(self.target, edge)?;
                    alone = ![s, e].iter().flatten().any(|v| *v == start || *v == end);
                }
                if alone {
                    candidates.push(index);
                }
            }
            for index in candidates {
                let Some(other) = self.solvers.get_mut(index).and_then(Option::as_mut) else {
                    continue;
                };
                // a failure to solve the round's section counts no fill (the refusing side)
                if let Some(fill) = crate::error::native_failure(band_cuts::ConcaveFill::of_round(
                    k,
                    self.target,
                    other,
                ))?
                .flatten()
                {
                    fills.push(fill);
                }
            }
        }
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let cut = if fills.is_empty() {
            alone
        } else {
            match band_cuts::band_breaks_through_the_part_cached(
                k,
                self.target,
                current,
                fills,
                &mut self.band_cut_cache,
            )? {
                Some(cut) => cut,
                None => return Ok(None),
            }
        };
        let chamfer = current.base().fsg.as_ref().is_some_and(|fsg| {
            fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear
        });
        Ok(Some(crate::blend::fillet_executive::p3::SolverCut {
            radius: cut.radius,
            setback: cut.setback,
            edge: Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Edge(edge),
            )),
            chamfer,
        }))
    }

    fn creation_largest_size_on_its_faces(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        only: Option<FilletObject>,
    ) -> Result<Option<crate::blend::fillet_executive::p3::FaceFit<FilletObject>>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let only = match only {
            None => None,
            Some(FilletObject::Topology(FilletBody::Target, EntityRef::Face(face))) => Some(face),
            Some(_) => return Err(invalid("the fit's face is not a target face")),
        };
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        Ok(
            fit_size::largest_size_on_its_faces(k, self.target, current, only)?.map(|f| {
                crate::blend::fillet_executive::p3::FaceFit {
                    size: f.size,
                    kind: f.kind,
                    face: f.face.map(|face| {
                        FilletObject::Topology(FilletBody::Target, EntityRef::Face(face))
                    }),
                    at: f.at,
                    smooth_bound: f.smooth_bound,
                }
            }),
        )
    }

    fn creation_unseeded_wall_fit(
        &mut self,
        k: &Kernel,
        solver: FilletObject,
        margin: f64,
    ) -> Result<Option<crate::blend::fillet_executive::p3::FaceFit<FilletObject>>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        Ok(
            fit_size::unseeded_wall_fit(k, self.target, current, margin)?.map(|f| {
                crate::blend::fillet_executive::p3::FaceFit {
                    size: f.size,
                    kind: f.kind,
                    face: f.face.map(|face| {
                        FilletObject::Topology(FilletBody::Target, EntityRef::Face(face))
                    }),
                    at: f.at,
                    smooth_bound: f.smooth_bound,
                }
            }),
        )
    }

    fn creation_corner_leaves_face(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        a: FilletObject,
        b: FilletObject,
    ) -> Result<Option<f64>> {
        let (FilletObject::Corner(c), FilletObject::Solver(ia), FilletObject::Solver(ib)) =
            (corner, a, b)
        else {
            return Err(invalid("the corner's fit takes a corner and two solvers"));
        };
        let vertex = self
            .corners
            .get(c.0 as usize)
            .and_then(|c| c.vertex)
            .ok_or_else(|| invalid("corner without its vertex"))?;
        let (ia, ib) = (ia.0 as usize, ib.0 as usize);
        if ia == ib {
            return Ok(None);
        }
        let (lo, hi) = (ia.min(ib), ia.max(ib));
        let (left, right) = self
            .solvers
            .split_at_mut_checked(hi)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let low = left
            .get_mut(lo)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let high = right
            .get_mut(0)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let (sa, sb) = if ia < ib { (low, high) } else { (high, low) };
        fit_size::corner_leaves_face(k, &*self.target, sa, sb, vertex)
    }

    fn creation_polygons_taken_whole(
        &mut self,
        k: &mut Kernel,
        solvers: &[FilletObject],
    ) -> Result<Vec<(f64, FilletObject, f64)>> {
        // the faces the blends roll on (the fork's map of face pointers, here in face order),
        // each with its blends in the executive's order
        let mut on: BTreeMap<FaceId, Vec<(usize, usize)>> = BTreeMap::new();
        for &solver in solvers {
            let FilletObject::Solver(id) = solver else {
                return Err(invalid("object is not a solver"));
            };
            let index = id.0 as usize;
            let current = self.solver(id)?;
            let (rolls, law) = ball_regular::rolls_a_ball(current);
            if !rolls || law {
                continue;
            }
            for rail in 0..2 {
                if let Some(edgeuse) = current.base().edgeuse(rail)? {
                    if let Some(face) = crate::topology::edgeuse::p1::face(self.target, edgeuse)? {
                        on.entry(face).or_default().push((index, rail));
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (face, blends) in on {
            // each blend's solver taken out for the sizing, put back after
            let mut taken: Vec<(usize, usize, SolverObject)> = Vec::new();
            for &(index, rail) in &blends {
                if let Some(object) = self.solvers.get_mut(index).and_then(Option::take) {
                    taken.push((index, rail, object));
                }
            }
            // a solver on the face twice (both its faces) cannot be held twice: not sized
            let result = if taken.len() == blends.len() {
                let mut views: Vec<fit_size::OnFace<'_>> = taken
                    .iter_mut()
                    .map(|(_, rail, object)| fit_size::OnFace {
                        solver: object,
                        rail: *rail,
                    })
                    .collect();
                fit_size::polygon_fit(k, self.target, face, &mut views)
            } else {
                Ok(None)
            };
            for (index, _, object) in taken {
                if let Some(slot) = self.solvers.get_mut(index) {
                    *slot = Some(object);
                }
            }
            if let (Some(best), Some(&(first, _))) = (result?, blends.first()) {
                // the least of the face's balls (#2401): the face is taken whole once it
                // reaches the face's bound
                let mut least = crate::math::BIG_DOUBLE;
                for &(index, _) in &blends {
                    let id =
                        u32::try_from(index).map_err(|_| invalid("solver index out of range"))?;
                    if let Some(offset) = self.solver(FilletSolverId(id))?.base().surface(0)? {
                        least = least.min(offset.surface.offset_distance().abs());
                    }
                }
                let id = u32::try_from(first).map_err(|_| invalid("solver index out of range"))?;
                out.push((best, FilletObject::Solver(FilletSolverId(id)), least));
            }
        }
        Ok(out)
    }

    fn creation_ball_zone_open(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        radius: Option<f64>,
        at_contacts: bool,
    ) -> Result<Option<crate::blend::fillet_exact::CollapsedOffset>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        // the other blends' edges, where a chain runs on into the next round (#2403's ball
        // triangle)
        let joined = self.other_blends_edges(id)?;
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let (rolls, law) = ball_regular::rolls_a_ball(current);
        if !rolls || law {
            return Ok(None);
        }
        let zone = if at_contacts {
            ball_regular::ball_zone(k, self.target, current, radius, &joined)?
        } else {
            crate::blend::fillet_exact::ball_zone_state(
                ball_regular::ops_of(current),
                k,
                self.target,
                radius,
                &joined,
                &[],
            )?
        };
        Ok(match zone {
            crate::blend::fillet_exact::CollapsedBallZone::Open(open) => Some(open),
            _ => None,
        })
    }

    fn creation_ball_zone_closed_point(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<bool> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let joined = self.other_blends_edges(id)?;
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let (rolls, law) = ball_regular::rolls_a_ball(current);
        if !rolls || law {
            return Ok(false);
        }
        Ok(
            ball_regular::ball_zone(k, self.target, current, None, &joined)?
                == crate::blend::fillet_exact::CollapsedBallZone::ClosedPointBall,
        )
    }

    fn creation_is_tight_corner_bridge(&self, solver: FilletObject) -> Result<bool> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        Ok(self.tight_corner_bridge_for_solver(id).is_some())
    }

    fn creation_clear_tight_corner_bridges(&mut self) {
        self.clear_tight_corner_bridges();
    }

    fn creation_rolled_end_unbuilt(&self, solver: FilletObject) -> Result<Option<f64>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        Ok(self
            .rolled_ends_unbuilt
            .iter()
            .filter(|(s, _)| *s == id)
            .map(|&(_, limit)| limit)
            .reduce(f64::min))
    }

    fn creation_ball_past_an_end(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        radius: Option<f64>,
    ) -> Result<Option<crate::blend::fillet_exact::PastAnEnd>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        // the other blends' edges, where a chain runs on into the next round
        let joined = self.other_blends_edges(id)?;
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let (rolls, law) = ball_regular::rolls_a_ball(current);
        if !rolls || law {
            return Ok(None);
        }
        crate::blend::fillet_exact::ball_past_an_end(
            ball_regular::ops_of(current),
            k,
            self.target,
            radius,
            &joined,
        )
    }

    fn creation_rail_below_resolution(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<Option<crate::blend::fillet_exact::RailBelowResolution>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let (rolls, law) = ball_regular::rolls_a_ball(current);
        if !rolls || law {
            return Ok(None);
        }
        crate::blend::fillet_exact::rail_below_resolution(
            ball_regular::ops_of(current),
            k,
            self.target,
        )
    }

    fn creation_fit_at_part_tolerance(&mut self) -> Result<bool> {
        // the band is for constant-radius rounds, every solver of the blend of circular
        // section, the kind measured in it (#29989); any other keeps the refusal. A chamfer
        // (a linear section, or one with a chamfer's definition) in this band has faces that
        // are cones a few 1e-5 from their apex, whose NURBS form and analytic cone evaluate
        // apart by about the level-2 check's own limit, more or less as the size moves, so
        // whether its body checks is not something to build on
        use crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
        let round = |solver: &SolverObject| {
            let base = solver.base();
            matches!(solver, SolverObject::ConstantRadius(_))
                && base.chamfer.is_none()
                && base.fsg.as_ref().is_some_and(|fsg| {
                    fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
                })
        };
        if !self.solvers.iter().flatten().all(round) {
            return Ok(false);
        }
        let tol = self.target.tolerance();
        let mut coarser = false;
        // every solver of the blend: a rail's ends are its neighbours' ends too, and a
        // neighbour fitted coarser would merge them
        for solver in self.solvers.iter_mut().flatten() {
            let ops = ball_regular::ops_of(solver);
            if ops.solver().approx_tol_3d > tol {
                ops.solver_mut().approx_tol_3d = tol;
                coarser = true;
            }
        }
        Ok(coarser)
    }

    fn creation_circle_tops(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<Vec<(f64, FilletObject)>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let current = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let mut out = Vec::new();
        for (rho, edge) in fit_size::circle_top_fit(k, self.target, current)? {
            // FitMargin: a thousand of the edge's tolerances
            let margin = 1000.0 * crate::topology::edge::tolerance(self.target, edge)?;
            out.push((
                (rho - margin).max(0.0),
                FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)),
            ));
        }
        Ok(out)
    }

    fn creation_bands_meet(
        &mut self,
        k: &mut Kernel,
        solvers: &[FilletObject],
    ) -> Result<Vec<BandFit<FilletObject>>> {
        use crate::blend::fillet_executive::FitKind;
        use crate::topology::edgeuse::p1 as eu;
        let mut blended = Vec::new();
        let mut chamfers = true;
        let mut common_ball = true;
        let mut radius: Option<f64> = None;
        for &object in solvers {
            let FilletObject::Solver(id) = object else {
                return Err(invalid("object is not a solver"));
            };
            let solver = self.solver(id)?;
            chamfers &= solver.base().chamfer.is_some();
            match solver.constant_offsets()? {
                Some(offsets) => {
                    for offset in offsets {
                        let offset = offset.abs();
                        let own = *radius.get_or_insert(offset);
                        common_ball &= offset > 0.0
                            && (offset - own).abs() <= crate::math::EFF_ZERO * (1.0 + own);
                    }
                }
                None => common_ball = false,
            }
            if let Some(edgeuse) = solver.base().edgeuse(0)? {
                if let Some(edge) = eu::edge(self.target, edgeuse)? {
                    blended.push(edge);
                }
            }
        }
        // each blend's own part of its pairs, read once: a blend of many edges has far more pairs
        let mut paired = Vec::new();
        if solvers.len() > 1 {
            for &object in solvers {
                let FilletObject::Solver(id) = object else {
                    return Err(invalid("object is not a solver"));
                };
                paired.extend(PairedBand::of(k, self.target, id, self.solver(id)?)?);
            }
        }
        let mut open_ends = BTreeMap::new();
        let mut out = Vec::new();
        for a in &paired {
            k.check_cancelled(OP)?;
            for b in &paired {
                let (ia, ib, edge) = (a.solver, b.solver, a.edge);
                if ia == ib
                    || edge == b.edge
                    || a.ends.iter().flatten().any(|v| b.ends.contains(&Some(*v)))
                {
                    continue;
                }
                for (ka, fa) in a.faces.into_iter().enumerate() {
                    for (kb, fb) in b.faces.into_iter().enumerate() {
                        let Some(face) = fa.filter(|f| Some(*f) == fb) else {
                            continue;
                        };
                        let open = match open_ends.get(&face) {
                            Some(open) => open,
                            None => open_ends.entry(face).or_insert(ends_of_unblended_edges(
                                self.target,
                                face,
                                &blended,
                            )?),
                        };
                        let places = fit_size::MeetingPlaces {
                            along: !a.apart_from(b),
                            past_an_end: a
                                .ends
                                .iter()
                                .chain(&b.ends)
                                .flatten()
                                .any(|v| open.contains(v)),
                        };
                        if !places.along && !places.past_an_end {
                            continue;
                        }
                        let planar = planar_bands::supports(
                            self.target,
                            self.solver(ia)?,
                            self.solver(ib)?,
                            ka,
                            kb,
                        )?;
                        let mut corners = Vec::new();
                        if planar {
                            for &object in solvers {
                                let FilletObject::Solver(id) = object else {
                                    return Err(invalid("object is not a solver"));
                                };
                                if id == ia || id == ib {
                                    continue;
                                }
                                if let Some(corner) =
                                    planar_bands::corner_band(self.target, self.solver(id)?, face)?
                                {
                                    corners.push(corner);
                                }
                            }
                        }
                        let (Some(mut this), Some(mut other)) = (
                            self.solvers.get_mut(ia.0 as usize).and_then(Option::take),
                            self.solvers.get_mut(ib.0 as usize).and_then(Option::take),
                        ) else {
                            return Err(invalid("solver is not live in this session"));
                        };
                        // Select the construction from the support definitions. A planar
                        // contact query that fails never falls back to a sampled search.
                        let meet = (|| -> Result<Option<BandFit<FilletObject>>> {
                            if planar {
                                return Ok(planar_bands::contact(
                                    k,
                                    self.target,
                                    &this,
                                    &other,
                                    [ka, kb],
                                    &blended,
                                    &corners,
                                    chamfers && !common_ball,
                                )?
                                .map(|fit| BandFit {
                                    size: fit.size,
                                    kind: fit.kind,
                                    edge: FilletObject::Topology(
                                        FilletBody::Target,
                                        EntityRef::Edge(fit.edge),
                                    ),
                                    face: Some(FilletObject::Topology(
                                        FilletBody::Target,
                                        EntityRef::Face(fit.face),
                                    )),
                                    at: Some(fit.at),
                                }));
                            }
                            let meet = fit_size::bands_meet_at(
                                k,
                                self.target,
                                &mut this,
                                &mut other,
                                [ka, kb],
                                &blended,
                                places,
                            )?;
                            Ok(meet.map(|size| BandFit {
                                size,
                                kind: FitKind::Radius,
                                edge: FilletObject::Topology(
                                    FilletBody::Target,
                                    EntityRef::Edge(edge),
                                ),
                                face: Some(FilletObject::Topology(
                                    FilletBody::Target,
                                    EntityRef::Face(face),
                                )),
                                at: None,
                            }))
                        })();
                        if let Some(slot) = self.solvers.get_mut(ia.0 as usize) {
                            *slot = Some(this);
                        }
                        if let Some(slot) = self.solvers.get_mut(ib.0 as usize) {
                            *slot = Some(other);
                        }
                        if let Some(mut meet) = meet? {
                            // Every chamfer in one call scales together. Mixed wedges can
                            // have equal offsets on one pair and unequal ones on another;
                            // compare their common scales, never lengths against factors.
                            if chamfers && !common_ball && meet.kind == FitKind::Radius {
                                let offsets = self
                                    .solver(ia)?
                                    .constant_offsets()?
                                    .ok_or_else(|| invalid("a chamfer's constant offsets"))?;
                                let own = offsets
                                    .first()
                                    .copied()
                                    .map(f64::abs)
                                    .filter(|r| r.is_finite() && *r > 0.0)
                                    .ok_or_else(|| invalid("a chamfer's positive offset"))?;
                                meet.size /= own;
                                meet.kind = FitKind::Scale;
                            }
                            out.push(meet);
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

/// What [`FilletSession::creation_bands_meet`] asks of one blend for each of its pairs.
struct PairedBand {
    solver: FilletSolverId,
    edge: EdgeId,
    /// The edge's end vertices.
    ends: [Option<VertexId>; 2],
    /// The face each rail lies on.
    faces: [Option<FaceId>; 2],
    /// How far its band reaches, where that is known in closed form.
    reach: Option<band_reach::BandReach>,
}

impl PairedBand {
    /// `None` without an edge use: such a blend is in no pair.
    ///
    /// # Errors
    /// Those of the topology lookups; `SM_ERR_NULL_POINTER` for an edge use without its edge.
    fn of(
        k: &Kernel,
        target: &Brep,
        id: FilletSolverId,
        solver: &SolverObject,
    ) -> Result<Option<Self>> {
        use crate::topology::edgeuse::p1 as eu;
        let Some(edgeuse) = solver.base().edgeuse(0)? else {
            return Ok(None);
        };
        let edge = eu::edge(target, edgeuse)?.ok_or_else(|| edgeuse_without_edge(OP, edgeuse))?;
        let (start, end) = crate::topology::edge::start_end_vertices(target, edge)?;
        let mut faces = [None; 2];
        for (rail, face) in faces.iter_mut().enumerate() {
            if let Some(edgeuse) = solver.base().edgeuse(rail)? {
                *face = eu::face(target, edgeuse)?;
            }
        }
        // a chamfer's bands may meet by their own construction (`planar_bands`), not a ball's
        let reach = if solver.base().chamfer.is_none() {
            band_reach::BandReach::of(k, target, solver)?
        } else {
            None
        };
        Ok(Some(Self {
            solver: id,
            edge,
            ends: [start, end],
            faces,
            reach,
        }))
    }

    /// Whether the two bands are proved not to meet abreast of their edges.
    fn apart_from(&self, other: &Self) -> bool {
        matches!((&self.reach, &other.reach), (Some(a), Some(b)) if a.apart_from(b))
    }
}

/// The end vertices of the edges of `face` that are not `blended`: a rail runs on past an end of
/// its edge only onto one of those.
///
/// # Errors
/// Those of the topology lookups.
fn ends_of_unblended_edges(
    target: &Brep,
    face: FaceId,
    blended: &[EdgeId],
) -> Result<BTreeSet<VertexId>> {
    let blended: BTreeSet<EdgeId> = blended.iter().copied().collect();
    let mut ends = BTreeSet::new();
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        if !blended.contains(&e) {
            let (start, end) = crate::topology::edge::start_end_vertices(target, e)?;
            ends.extend(start.into_iter().chain(end));
        }
    }
    Ok(ends)
}

/// One solver's rails for the band check: per rail, the face it rolls on, its curve and its
/// kept interval.
type SolverRails = Vec<(
    FaceId,
    crate::curve::curve::Curve,
    crate::geom::extent1d::Extent1d,
)>;

/// Each solver's rails, its filleted edge with its ends, and the largest solver tolerance:
/// what the band check (`BandsClearOtherRails`) reads.
#[allow(clippy::type_complexity)]
fn band_rails(
    objects: &SessionObjects<'_>,
    k: &Kernel,
    solvers: &[FilletObject],
) -> Result<(
    Vec<SolverRails>,
    Vec<(EdgeId, [Option<VertexId>; 2])>,
    Vec<Vec<FaceId>>,
    f64,
)> {
    use crate::blend::fillet_geom::p1::FilletGeomType;
    use crate::geom::global_solver::SolverOperation;
    use crate::topology::edgeuse::p1 as eu;
    let this = objects;
    // each solver's rails (the face each rolls on and its curve), its filleted edge
    // (with its ends and curve), and the largest solver tolerance
    // (and, with the band between the rail's end vertices, its kept interval)
    let mut rails: Vec<
        Vec<(
            FaceId,
            crate::curve::curve::Curve,
            crate::geom::extent1d::Extent1d,
        )>,
    > = Vec::new();
    let mut edges = Vec::new();
    let mut rolled_off: Vec<Vec<FaceId>> = Vec::new();
    let mut tol = 0.0;
    for &solver in solvers {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let base = this.solver(id)?.base();
        if base.approx_tol_3d > tol {
            tol = base.approx_tol_3d;
        }
        let mut own = Vec::new();
        for geom in base.fillet_geoms() {
            let geom = this.pseudo.geom(geom)?;
            if geom.fillet_geom_type() != FilletGeomType::Default {
                continue;
            }
            for ii in 0..2 {
                let rail = geom
                    .rail(ii)
                    .ok_or_else(|| invalid("geometry without rail"))?;
                let curve = crate::topology::edge::curve(this.pseudo.brep(), rail)?
                    .ok_or_else(|| invalid("rail without curve"))?
                    .clone();
                let Some(face) = this.pseudo.fillet_edge(rail)?.original_face() else {
                    continue;
                };
                // The rail runs on past its ends (the surfaces are not trimmed yet),
                // as far as a mitre at a corner needs and beyond: the band is the
                // rail's part between the vertices that end it, where the corners have
                // placed them, or, at an End at a smooth vertex, where its cap will (any
                // other end no corner has placed is the rail's own; a rail whose ends are
                // one vertex is closed and whole). The fork's tangency-labs/smlib@d548305
                // (WR-649).
                let ivl = curve.natural_interval();
                let pseudo = this.pseudo.brep();
                let prim = eu::primary_edgeuse(pseudo, rail)?
                    .ok_or_else(|| invalid("rail without primary edgeuse"))?;
                let mate =
                    eu::mate(pseudo, prim)?.ok_or_else(|| invalid("rail edgeuse without mate"))?;
                let mut ends = [None; 2];
                for (slot, use_) in ends.iter_mut().zip([prim, mate]) {
                    let vu = eu::vertexuse(pseudo, use_)?
                        .ok_or_else(|| invalid("rail edgeuse without vertexuse"))?;
                    *slot = crate::topology::vertexuse::vertex(pseudo, vu)?;
                }
                let [Some(end0), Some(end1)] = ends else {
                    return Err(invalid("rail end without vertex"));
                };
                let mut t_ends = [ivl.min(), ivl.max()];
                if end0 != end1 {
                    for (t_end, end) in t_ends.iter_mut().zip([end0, end1]) {
                        let fv = this.pseudo.fillet_vertex(end)?;
                        if !fv.is_processed() {
                            // An End at a smooth vertex places its rails' ends on its cap
                            // only in the corners' second pass, after this check. Where the
                            // face a rail rolls on runs on past that vertex, its run-on would
                            // be taken for band: its end is the rail's crossing with the cap
                            // nearest the vertex, as that pass finds it.
                            let Some(id) = fv.fillet_corner() else {
                                continue;
                            };
                            let corner = CornerLookup::table(&this.corners).corner(id)?;
                            let Some(vertex) = corner.filleted_vertex() else {
                                continue;
                            };
                            let near = crate::topology::vertex::point(this.target, vertex)?;
                            // Not the fork's (#18823): a rail that ends where it crosses a
                            // side edge continued past the vertex (an End of mixed
                            // convexity, as where a window's top edge meets its side wall)
                            // has its end placed in that pass too: the rail's crossing
                            // with the side face's surface, the face beside the side edge
                            // that is not the rail's
                            let side_face = match (fv.fillet_vertex_type(), fv.point_class_object())
                            {
                                (
                                    FilletVertexType::RailXExtendedEdgeuse,
                                    Some(EntityRef::Edgeuse(side)),
                                ) => {
                                    let mut across = None;
                                    for u in [Some(side), eu::radial(this.target, side)?]
                                        .into_iter()
                                        .flatten()
                                    {
                                        if let Some(f) = eu::face(this.target, u)? {
                                            if f != face {
                                                across = Some(f);
                                            }
                                        }
                                    }
                                    match across {
                                        // its plane continued past the face, or the side
                                        // face's own surface (e.g. a cylinder wall meeting
                                        // the blended edge at a free end)
                                        Some(f) => match crate::topology::face::p2::surface(
                                            this.target,
                                            f,
                                        )? {
                                            Some(surf) => match surf.kind() {
                                                crate::surface::surface::SurfaceKind::Plane(pl) => {
                                                    let (origin, normal, _) = pl.is_planar();
                                                    Some(Surface::from(
                                                        crate::surface::plane::Plane::from_normal(
                                                            origin, normal,
                                                        ),
                                                    ))
                                                }
                                                _ => Some(surf.clone()),
                                            },
                                            None => None,
                                        },
                                        None => None,
                                    }
                                }
                                _ => None,
                            };
                            let Some(cap) = corner.end_cap.as_ref().or(side_face.as_ref()) else {
                                continue;
                            };
                            if let Some((t, _)) =
                                rail_crossing_nearest(k, &curve, cap, near, base.approx_tol_3d)?
                            {
                                *t_end = t;
                            }
                            continue;
                        }
                        let at = crate::topology::vertex::point(pseudo, end)?;
                        let dropped = curve.drop_point(
                            k,
                            &ivl,
                            at,
                            None,
                            crate::math::BIG_DOUBLE,
                            None,
                            SolverOperation::Minimize,
                        )?;
                        if dropped.success {
                            *t_end = dropped.parameter;
                        }
                    }
                }
                let [t0, t1] = t_ends;
                let kept = crate::geom::extent1d::Extent1d::from_min_max(t0, t1);
                own.push((face, curve, kept));
            }
        }
        rails.push(own);
        // the faces a round rolled off: the face of its edge use on each side it rolled onto
        let mut off = Vec::new();
        for (rolled_on, edgeuse) in base.rolled_faces.iter().zip(base.edgeuses.iter()) {
            if rolled_on.is_none() {
                continue;
            }
            let Some(eu_id) = *edgeuse else {
                return Err(invalid("rolled round without edgeuse"));
            };
            if let Some(face) = eu::face(this.target, eu_id)? {
                off.push(face);
            }
        }
        rolled_off.push(off);
        let fil_eu = base
            .edgeuse(0)?
            .ok_or_else(|| invalid("solver without first edgeuse"))?;
        let edge =
            eu::edge(this.target, fil_eu)?.ok_or_else(|| invalid("solver edgeuse without edge"))?;
        let ends = [
            crate::topology::edge::start_vertex(this.target, edge)?,
            crate::topology::edge::end_vertex(this.target, edge)?,
        ];
        edges.push((edge, ends));
    }
    Ok((rails, edges, rolled_off, tol))
}

impl FaceShrinkAccess<FilletObject> for SessionObjects<'_> {
    fn shrink_geometry_face(&self, geom: FilletObject) -> Result<Option<FilletObject>> {
        use crate::blend::fillet_geom::p1::FilletSurfaceStorage;
        let FilletObject::Geometry(id) = geom else {
            return Err(invalid("shrink geometry is not actually retained"));
        };
        let Some(surface) = self.fillet_surface(id)? else {
            return Ok(None);
        };
        let Some(owner) = surface.owner() else {
            return Ok(None);
        };
        if owner.type_code != crate::topology::face::p2::TYPE {
            return Ok(None);
        }
        if let Some(FilletSurfaceStorage::ManagedFace { face, .. }) =
            self.pseudo.geom(id)?.fillet_surface.as_ref()
        {
            if owner == self.intermediate_identity(EntityRef::Face(*face))? {
                return Ok(Some(FilletObject::IntermediateTopology(EntityRef::Face(
                    *face,
                ))));
            }
        }
        // `GetFilletSurface()->GetFace()`: the face owning the surface, whichever face
        // of the fillet B-rep that is (fillet surfaces only ever become faces there,
        // `MakeFaceBrep(m_pFilletBrep)`).
        if let Some(intermediate) = self.intermediate.as_ref() {
            for face in intermediate.faces().ids() {
                if owner == self.intermediate_identity(EntityRef::Face(face))? {
                    return Ok(Some(FilletObject::IntermediateTopology(EntityRef::Face(
                        face,
                    ))));
                }
            }
        }
        // A face of another B-rep never owns a fillet surface.
        Err(invalid(
            "fillet surface owned by a face outside the fillet B-rep",
        ))
    }
    fn shrink_actual_face(&mut self, k: &mut Kernel, face: FilletObject) -> Result<()> {
        let FilletObject::IntermediateTopology(EntityRef::Face(face)) = face else {
            return Err(invalid("shrink face is not actual intermediate topology"));
        };
        let serial = self
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?
            .notify_serial()
            .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
        let key_of = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
        let body = self
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        crate::topology::brep::p3::seed_records_since(
            &mut self.notification_records,
            body,
            &key_of,
        );
        k.work_counters
            .add_fillet_record_visits(self.notification_records.take_visits());
        crate::topology::brep::p3::with_lent_context(k, |k, context| {
            let mut env = crate::topology::edge::NotifyEnv {
                records: &mut self.notification_records,
                attributes: &mut self.attributes,
                context: Some(context),
                key_of: &key_of,
            };
            crate::topology::face::p1::shrink_geometry_with_notifications(k, body, face, &mut env)
        })?
    }
}

impl FaceStitchAccess<FilletObject> for SessionObjects<'_> {
    fn stitch_edges(&self, body: FilletObject) -> Result<Vec<FilletObject>> {
        if body != FilletObject::IntermediateBrep {
            return Err(invalid("stitch body is not the actual intermediate body"));
        }
        let body = self
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        Ok(crate::topology::brep::p1::edges(body, None)?
            .into_iter()
            .map(|e| FilletObject::IntermediateTopology(EntityRef::Edge(e)))
            .collect())
    }
    fn stitch_attribute(
        &mut self,
        edge: FilletObject,
        attribute: Option<FilletObject>,
    ) -> Result<()> {
        let FilletObject::IntermediateTopology(EntityRef::Edge(edge)) = edge else {
            return Err(invalid("stitch edge is not actual intermediate topology"));
        };
        let Some(attribute) = attribute else {
            return Ok(());
        };
        let FilletObject::Attribute(attribute) = attribute else {
            return Err(invalid(
                "stitch attribute is not retained in the actual store",
            ));
        };
        let body = self
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        body.edge(edge)?;
        let serial = body
            .notify_serial()
            .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
        self.attributes.add_attribute(
            crate::topology::brep::p3::topology_ref(serial, EntityRef::Edge(edge)).key,
            attribute,
        )
    }
    fn stitch_body(
        &mut self,
        k: &mut Kernel,
        body: FilletObject,
        tolerance: f64,
    ) -> Result<StitchAttempt> {
        self.stitch_intermediate(k, body, tolerance, true, &mut DefaultStitchCallback::new())
    }
    fn stitch_body_keeping_fillet_edges(
        &mut self,
        k: &mut Kernel,
        body: FilletObject,
        tolerance: f64,
        corners: &[FilletObject],
    ) -> Result<StitchAttempt> {
        // The patch faces are those MakeFaceBrep made on each corner's surfaces.
        let mut patch_faces = BTreeSet::new();
        for corner in corners {
            // (no corner object: no surfaces)
            let FilletObject::Corner(id) = corner else {
                continue;
            };
            let corner = self
                .corners
                .get(id.0 as usize)
                .ok_or_else(|| invalid("corner is not live in this session"))?;
            patch_faces.extend(corner.surface_faces.iter().copied());
        }
        self.stitch_intermediate(
            k,
            body,
            tolerance,
            true,
            &mut FilletPatchStitchCallback { patch_faces },
        )
    }
}

impl SessionObjects<'_> {
    /// Stitch the intermediate body for surface-surface filleting (no corner
    /// end-caps; keeps laminar sliver removal enabled so sub-tolerance fillet
    /// faces fail as degenerate).
    pub(super) fn stitch_surface_body(
        &mut self,
        k: &mut Kernel,
        body: FilletObject,
        tolerance: f64,
    ) -> Result<StitchAttempt> {
        self.stitch_intermediate(k, body, tolerance, false, &mut DefaultStitchCallback::new())
    }

    /// `m_pFilletBrep->StitchFaces(...)` of the intermediate body with `callback`'s
    /// keep/delete choice for the glued pairs.
    fn stitch_intermediate<C: StitchCallback>(
        &mut self,
        k: &mut Kernel,
        body: FilletObject,
        tolerance: f64,
        preserve_solid_end_caps: bool,
        callback: &mut C,
    ) -> Result<StitchAttempt> {
        if body != FilletObject::IntermediateBrep {
            return Err(invalid("stitch body is not the actual intermediate body"));
        }
        let body = self
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let serial = body
            .notify_serial()
            .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
        let key_of = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
        let keys = |object| match object {
            crate::topology::brep_cache::CacheObject::Brep => {
                key_of(EntityRef::Brep(crate::topology::BrepId::from_index(0)))
            }
            crate::topology::brep_cache::CacheObject::Other(owner) => owner,
            object => crate::topology::brep::p2::caller_cache_key(&key_of, object),
        };
        // This owned body binds curves and surfaces directly to its actual topology.
        // New intermediary geometry cannot enter through the unregistered split seam.
        let owner_of = |_| None;
        let identity = crate::query::brep::BrepIdentity {
            brep_id: crate::topology::BrepId::from_index(
                u32::try_from(serial)
                    .map_err(|_| invalid("intermediate body identity exceeds query domain"))?,
            ),
            keys: &keys,
            owner_of: &owner_of,
        };
        if k.context.issued_brep_serial(body.notify_identity_slot()) != Some(serial) {
            return Err(invalid(
                "stitch body belongs to another notification context",
            ));
        }
        crate::geom::context::Context::with_notification_context(k, |k, context| {
            crate::topology::brep::p3::seed_records(&mut self.notification_records, body, &key_of);
            let mut env = crate::topology::edge::NotifyEnv {
                records: &mut self.notification_records,
                attributes: &mut self.attributes,
                context: Some(context),
                key_of: &key_of,
            };
            let mut edits = crate::heal::stitch::p1::BorrowedStitchEdits {
                env: &mut env,
                curve_identity: crate::topology::brep::p9::CurveIdentity::Actual(
                    &crate::topology::brep::p9::issue_curve_identity,
                ),
            };
            let mut lockit = crate::topology::brep::p1::LockBrepBox::new(k, body)?;
            let body = lockit.brep();
            let mut stitch = crate::heal::stitch::p1::Stitch::new(callback, tolerance, true, true);
            stitch.query_identity = Some(identity);
            stitch.edits = Some(&mut edits);
            stitch.fast_edge_compare = true;
            stitch.ignore_problems = true;
            stitch.squeeze_small_edges = true;
            stitch.making_manifold_solid = true;
            let res = if preserve_solid_end_caps {
                // Every face built into the solid-fillet intermediate B-rep
                // (fillet faces, corner patches, and concave end-caps) is
                // intentional geometry whose edges are mapped back by
                // `set_fillet_brep_edge_map`; a shallow concave end-cap can be
                // thinner than `zone_tol3d(tol / 2)` without being degenerate,
                // so never drop lamina faces here.
                stitch.remove_laminar_slivers = false;
                // Stitch matching endpoints and full edges before splitting
                // lamina edges against nearby vertices. On a shallow concave
                // end-cap, the crease corner vertex can lie within vertex+edge
                // tolerance of the opposite fillet arc; gluing the fillet face
                // and end-cap along that arc first makes it manifold so the
                // second pass leaves it intact while still splitting T-junctions
                // on remaining lamina edges.
                stitch.split_edges_with_vertices = false;
                match stitch.do_stitching(
                    k,
                    body,
                    None,
                    None,
                    crate::heal::stitch::p2::MinGapRequest::default(),
                ) {
                    Ok(first) if first.lamina_edges == 0 => Ok(first),
                    Ok(first) => {
                        stitch.split_edges_with_vertices = true;
                        stitch
                            .do_stitching(
                                k,
                                body,
                                None,
                                None,
                                crate::heal::stitch::p2::MinGapRequest::default(),
                            )
                            .map(|second| crate::heal::stitch::p2::Stitching {
                                stitched_edges: first.stitched_edges + second.stitched_edges,
                                lamina_edges: second.lamina_edges,
                                max_vertex_gap: first.max_vertex_gap.max(second.max_vertex_gap),
                                max_edge_gap: first.max_edge_gap.max(second.max_edge_gap),
                                min_unstitched_vert_gap: second.min_unstitched_vert_gap,
                                min_unstitched_edge_gap: second.min_unstitched_edge_gap,
                            })
                    }
                    Err(error) => Err(error),
                }
            } else {
                stitch.remove_laminar_slivers = true;
                stitch.do_stitching(
                    k,
                    body,
                    None,
                    None,
                    crate::heal::stitch::p2::MinGapRequest::default(),
                )
            };
            match res {
                Ok(done) => Ok(StitchAttempt {
                    status: None,
                    stitched: done.stitched_edges,
                    lamina: done.lamina_edges,
                    max_vertex_gap: done.max_vertex_gap,
                    max_edge_gap: done.max_edge_gap,
                }),
                Err(error) if error.is_unported_or_cancelled() => Err(error),
                Err(error) => Ok(StitchAttempt {
                    status: Some(error),
                    stitched: 0,
                    lamina: 0,
                    max_vertex_gap: 0.0,
                    max_edge_gap: 0.0,
                }),
            }
        })?
    }
}

/// The fork's `SmFilletPatchStitchCallback` (tangency-labs/smlib@1072d1b, behind
/// [`crate::kernel::UpstreamFixes::fillet_patch_keeps_fillet_edges`]; WR-546, #1377):
/// the stitch of the fillet body keeps a fillet's own edge where a corner's patch meets
/// it. An N-sided patch's faces are bounded by their surfaces' isoparametric curves,
/// the approximations the patch was fitted to, as far from the fillet's surface as the
/// fillet's exact edge is from the patch; `SmStitchCallback`'s choice between the two
/// is no choice at all. Every other pair takes that choice.
struct FilletPatchStitchCallback {
    /// The corner patch faces of the fillet body.
    patch_faces: BTreeSet<FaceId>,
}

/// Whether an edge's faces are all corner patches, none, or some of each (or it has
/// none at all).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatchSide {
    NoPatch,
    PatchOnly,
    Mixed,
}

impl FilletPatchStitchCallback {
    /// `SideOf`.
    fn side_of(&self, b: &Brep, e: EdgeId) -> Result<PatchSide> {
        let faces = crate::topology::edge::faces(b, e, None)?;
        let patches = faces
            .iter()
            .filter(|&&f| self.patch_faces.contains(&f))
            .count();
        if faces.is_empty() || (patches > 0 && patches < faces.len()) {
            return Ok(PatchSide::Mixed);
        }
        Ok(if patches == 0 {
            PatchSide::NoPatch
        } else {
            PatchSide::PatchOnly
        })
    }
}

impl StitchCallback for FilletPatchStitchCallback {
    fn select_topology_to_keep(
        &mut self,
        k: &Kernel,
        b: &Brep,
        first: EntityRef,
        second: EntityRef,
        dist_between: f64,
    ) -> Result<KeepChoice> {
        let choice = select_topology_to_keep(self, k, b, first, second, dist_between)?;
        let (EntityRef::Edge(edge1), EntityRef::Edge(edge2)) = (first, second) else {
            return Ok(choice);
        };
        let (keep, drop) = match (self.side_of(b, edge1)?, self.side_of(b, edge2)?) {
            (PatchSide::PatchOnly, PatchSide::NoPatch) => (edge2, edge1),
            (PatchSide::NoPatch, PatchSide::PatchOnly) => (edge1, edge2),
            _ => return Ok(choice),
        };

        // How far the kept edge is from the faces of the one it replaces, measured as
        // the default choice measures it.
        let null = || {
            null_defect(
                OP,
                "the stitched intermediate body's edges carry curves and its faces surfaces, as the default choice measured them",
            )
        };
        let keep_curve = crate::topology::edge::curve(b, keep)?.ok_or_else(null)?;
        let keep_interval = crate::topology::edge::interval(b, keep)?;
        let mut max_distance = dist_between;
        for face in crate::topology::edge::faces(b, drop, None)? {
            let surface = crate::topology::face::p2::surface(b, face)?.ok_or_else(null)?;
            let dist = keep_curve
                .surface_max_distance_between(
                    k,
                    &keep_interval,
                    surface,
                    &crate::topology::face::p2::uv_domain(b, face)?,
                    0,
                    None,
                )?
                .max_distance;
            // smos_Max
            if dist > max_distance {
                max_distance = dist;
            }
        }
        Ok(KeepChoice {
            max_distance,
            keep_first: keep == edge1,
        })
    }
}

impl FaceConstructionAccess<FilletObject> for SessionObjects<'_> {
    fn faces_split_touching_rails(
        &mut self,
        k: &mut Kernel,
        solvers: &[FilletObject],
    ) -> Result<()> {
        self.split_touching_rails(k, solvers)
    }
    fn faces_new_brep(&mut self, k: &mut Kernel) -> Result<FilletObject> {
        let mut body = crate::topology::brep::p3::new_brep(
            k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )?;
        let serial = body
            .notify_serial()
            .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
        body.set_key(
            crate::topology::brep::p3::topology_ref(
                serial,
                EntityRef::Brep(crate::topology::BrepId::from_index(0)),
            )
            .key,
        );
        let key_of = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
        crate::topology::brep::p3::seed_records(&mut self.notification_records, &body, &key_of);
        self.intermediate = Some(body);
        Ok(FilletObject::IntermediateBrep)
    }
    fn faces_tolerance(&self, _k: &Kernel, body: FilletObject) -> Result<f64> {
        match body {
            FilletObject::Body(FilletBody::Target) => Ok(self.target.tolerance()),
            FilletObject::IntermediateBrep => self
                .intermediate
                .as_ref()
                .map(Brep::tolerance)
                .ok_or_else(|| invalid("intermediate body is not allocated")),
            _ => Err(invalid("face tolerance object is not an actual body")),
        }
    }
    fn faces_set_tolerance(
        &mut self,
        k: &mut Kernel,
        body: FilletObject,
        tolerance: f64,
    ) -> Result<()> {
        if body != FilletObject::IntermediateBrep {
            return Err(invalid(
                "face tolerance destination is not the intermediate body",
            ));
        }
        let body = self
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        crate::topology::brep::p2::set_tolerance(k, body, tolerance, true, true)
    }
    fn faces_enable_editing(&mut self, body: FilletObject) -> Result<()> {
        if body != FilletObject::IntermediateBrep {
            return Err(invalid(
                "face editing destination is not the intermediate body",
            ));
        }
        self.intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?
            .set_editing_enabled(true);
        Ok(())
    }
    fn faces_corner_geometry(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("corner patch object is not an actual corner"));
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            intermediate,
            notification_records,
            attributes,
            extended_surfaces,
            ..
        } = self;
        // Not the fork's (#32020): an End that ends on the blend facing it has no patch
        if corners
            .get(id.0 as usize)
            .and_then(|corner| corner.blend)
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_met_end)
        {
            crate::blend::blend_corner::end::blends_meet(corners, id)?;
        }
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner patch is not live"))?;
        // the chamfer event's mitre of both convexities: the rails are trimmed, so the
        // chamfers' surfaces are continued to their mitre point before the faces are made
        crate::blend::blend_corner::chamfer::continue_chamfer_surfaces(k, pseudo, corner)?;
        corner.calc_corner_geom_with(&mut (), |corner, ()| {
            // SmFilletCorner::CreateCornerPatch, building into m_pFilletBrep.
            let body = intermediate
                .as_mut()
                .ok_or_else(|| invalid("intermediate body is not allocated"))?;
            let serial = body
                .notify_serial()
                .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
            let key_of = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
            crate::topology::brep::p3::seed_records_since(notification_records, body, &key_of);
            let store = SessionSolvers(solvers);
            crate::topology::brep::p3::with_lent_context(k, |k, context| {
                let mut fillet = CornerFilletBrep {
                    brep: body,
                    notify: crate::topology::edge::NotifyEnv {
                        records: notification_records,
                        attributes,
                        context: Some(context),
                        key_of: &key_of,
                    },
                };
                // SmFilletNx1Corner::CreateCornerPatch builds an end patch
                // (CreateEndPatch), whose failure note names the end face.
                let nx1 = matches!(
                    corner.kind,
                    FilletCornerKind::NByOne | FilletCornerKind::Open
                );
                let end_patch = nx1
                    && (corner.edges.len() == 3 || corner.wide_cap())
                    && corner.extended_surface_patch;
                // The fork's (WR-697, 79d4763): a Ball's patch is its sphere's
                // (SmBlendCorner::CreateBallPatch)
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_ball)
                {
                    let mut no_note = |_: &FilletCorner| {};
                    let mut env = CornerPatchEnv {
                        k,
                        target,
                        pseudo,
                        solvers: &store,
                        fillet: Some(&mut fillet),
                        note_face_error: &mut no_note,
                    };
                    return crate::blend::blend_corner::ball::create_ball_patch(corner, &mut env);
                }
                // Not the fork's (#19089): the support change's two faces
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_support_ball)
                {
                    let mut no_note = |_: &FilletCorner| {};
                    let mut env = CornerPatchEnv {
                        k,
                        target,
                        pseudo,
                        solvers: &store,
                        fillet: Some(&mut fillet),
                        note_face_error: &mut no_note,
                    };
                    return crate::blend::blend_corner::support_ball::create_support_ball_patches(
                        corner, &mut env,
                    );
                }
                // The fork's (61547af, smlib#104): a Setback's patches are its fill's
                // (SmBlendCorner::CreateSetBackPatches)
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_setback)
                {
                    let mut no_note = |_: &FilletCorner| {};
                    let mut env = CornerPatchEnv {
                        k,
                        target,
                        pseudo,
                        solvers: &store,
                        fillet: Some(&mut fillet),
                        note_face_error: &mut no_note,
                    };
                    return crate::blend::blend_corner::setback::create_setback_patches(
                        corner, &mut env,
                    );
                }
                // The fork's (WR-697, 6fd0411): a Mixed corner's two faces are its patches
                // (SmBlendCorner::CreateMixedPatches)
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_mixed)
                {
                    let mut no_note = |_: &FilletCorner| {};
                    let mut env = CornerPatchEnv {
                        k,
                        target,
                        pseudo,
                        solvers: &store,
                        fillet: Some(&mut fillet),
                        note_face_error: &mut no_note,
                    };
                    return crate::blend::blend_corner::mixed::create_mixed_patches(
                        corner, &mut env,
                    );
                }
                // The fork's (WR-697, e647dac): a Swept turn's patch is its torus
                // (SmBlendCorner::CreateSweptPatch)
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_swept)
                {
                    let mut no_note = |_: &FilletCorner| {};
                    let mut env = CornerPatchEnv {
                        k,
                        target,
                        pseudo,
                        solvers: &store,
                        fillet: Some(&mut fillet),
                        note_face_error: &mut no_note,
                    };
                    return crate::blend::blend_corner::swept::create_swept_patch(corner, &mut env);
                }
                // WR-716: the chamfer event's facet is its plane
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_chamfer)
                {
                    let mut no_note = |_: &FilletCorner| {};
                    let mut env = CornerPatchEnv {
                        k,
                        target,
                        pseudo,
                        solvers: &store,
                        fillet: Some(&mut fillet),
                        note_face_error: &mut no_note,
                    };
                    return crate::blend::blend_corner::chamfer::create_chamfer_patch(
                        corner, &mut env,
                    );
                }
                // The fork's (WR-697, 543d25a): a Join has no patch of its own
                // (SmBlendCorner::CreateCornerPatch)
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_join)
                {
                    return Ok(());
                }
                // The fork's (smlib 41a39ec): an End at a smooth vertex's patch is its cap
                // (SmBlendCorner::CreateEndPatchOfEnd); so is a capped End's whose rail never
                // reaches its side edge
                if corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::has_end_cap)
                {
                    let mut no_note = |_: &FilletCorner| {};
                    let built = {
                        let mut env = CornerPatchEnv {
                            k,
                            target,
                            pseudo,
                            solvers: &store,
                            fillet: Some(&mut fillet),
                            note_face_error: &mut no_note,
                        };
                        crate::blend::blend_corner::end::create_end_cap_patch(corner, &mut env)?
                    };
                    if !built {
                        executive.error.note_corner_error(
                            crate::blend::fillet_geom::p1::FilletErrorType::VertexProblem,
                            corner.corner_type(),
                            crate::blend::fillet_geom::p1::FilStatus::Failure,
                            Some(corner.kind.name()),
                            corner.filleted_vertex().map(|v| {
                                FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))
                            }),
                            [None, None],
                            [None, None],
                            Some(crate::blend::blend_corner::end::SMOOTH_END_CAP_FAILED),
                        );
                        return Err(SolidError::blend(
                            "SmBlendCorner::CreateEndPatchOfEnd",
                            crate::error::blend::BlendFailure::CornerRefused,
                        ));
                    }
                    return Ok(());
                }
                let comment = if end_patch {
                    "Fillet Corner Error: Corner End Face Creation Error"
                } else {
                    "Fillet Corner Error: Corner Face Creation Error"
                };
                if corner.kind == FilletCornerKind::NByTwo {
                    // SmFilletNx2Corner::CreateCornerPatch: an end patch (CreateEndPatch,
                    // noting the end face) and the default patch (noting the corner
                    // face). A failed note returns at once, so at most one fires; it
                    // is replayed into the executive's record.
                    type Noted = (FilletCornerType, &'static str, Option<VertexId>);
                    let record =
                        |c: &FilletCorner| (c.corner_type(), c.kind.name(), c.filleted_vertex());
                    let mut face_noted: Option<Noted> = None;
                    let mut end_noted: Option<Noted> = None;
                    let result = {
                        let mut face_note = |c: &FilletCorner| face_noted = Some(record(c));
                        let mut end_note = |c: &FilletCorner| end_noted = Some(record(c));
                        let mut env = CornerPatchEnv {
                            k,
                            target,
                            pseudo,
                            solvers: &store,
                            fillet: Some(&mut fillet),
                            note_face_error: &mut face_note,
                        };
                        corner.create_corner_patch_nx2_with(
                            &mut env,
                            |face| extended_surfaces.get(&face).cloned(),
                            &mut end_note,
                        )
                    };
                    for (noted, comment) in [
                        (
                            end_noted,
                            "Fillet Corner Error: Corner End Face Creation Error",
                        ),
                        (
                            face_noted,
                            "Fillet Corner Error: Corner Face Creation Error",
                        ),
                    ] {
                        let Some((corner_type, name, vertex)) = noted else {
                            continue;
                        };
                        executive.error.note_corner_error(
                            crate::blend::fillet_geom::p1::FilletErrorType::VertexProblem,
                            corner_type,
                            crate::blend::fillet_geom::p1::FilStatus::Failure,
                            Some(name),
                            vertex.map(|v| {
                                FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))
                            }),
                            [None, None], // For now, we don't generally have just two surfaces.
                            [None, None], // For now, we don't generally have just two edgeuses.
                            Some(comment),
                        );
                    }
                    return result;
                }
                let mut note = |corner: &FilletCorner| {
                    executive.error.note_corner_error(
                        crate::blend::fillet_geom::p1::FilletErrorType::VertexProblem,
                        corner.corner_type(),
                        crate::blend::fillet_geom::p1::FilStatus::Failure,
                        Some(corner.kind.name()),
                        corner.filleted_vertex().map(|v| {
                            FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))
                        }),
                        [None, None], // For now, we don't generally have just two surfaces.
                        [None, None], // For now, we don't generally have just two edgeuses.
                        Some(comment),
                    );
                };
                if nx1 {
                    let mut no_note = |_: &FilletCorner| {};
                    let (face_note, end_note): (CornerNote<'_>, CornerNote<'_>) = if end_patch {
                        (&mut no_note, &mut note)
                    } else {
                        (&mut note, &mut no_note)
                    };
                    let mut env = CornerPatchEnv {
                        k,
                        target,
                        pseudo,
                        solvers: &store,
                        fillet: Some(&mut fillet),
                        note_face_error: face_note,
                    };
                    return corner.create_corner_patch_nx1_with(
                        &mut env,
                        |face| extended_surfaces.get(&face).cloned(),
                        end_note,
                    );
                }
                let mut env = CornerPatchEnv {
                    k,
                    target,
                    pseudo,
                    solvers: &store,
                    fillet: Some(&mut fillet),
                    note_face_error: &mut note,
                };
                if corner.kind == FilletCornerKind::ThreeByTwoMixed {
                    return corner.create_corner_patch_3x2_with(&mut env);
                }
                corner.create_corner_patch_default_with(&mut env)
            })?
        })
    }
    fn faces_solver_tolerance(&self, solver: FilletObject) -> Result<f64> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("face solver is not an actual solver"));
        };
        Ok(self.solver(id)?.base().approx_tol_3d)
    }
    fn faces_bevel_gap_tolerance_cap(
        &self,
        k: &Kernel,
        corners: &[FilletObject],
    ) -> Result<Option<f64>> {
        let mut min_len: Option<f64> = None;
        for corner in corners {
            let FilletObject::Corner(id) = corner else {
                continue;
            };
            let Some(corner) = self.corners.get(id.0 as usize) else {
                continue;
            };
            if !corner.bevel_gap_patch {
                continue;
            }
            for &edge in &corner.edges {
                let Ok(fe) = self.pseudo.fillet_edge(edge) else {
                    continue;
                };
                if fe.fillet_edge_type() != crate::blend::fillet_geom::p1::FilletEdgeType::OnEdge {
                    continue;
                }
                let edge_rec = self.pseudo.brep().edge(edge)?;
                let Some(curve) = edge_rec.curve.as_ref() else {
                    continue;
                };
                let ivl = if edge_rec.interval.length() > 0.0 {
                    edge_rec.interval
                } else {
                    curve.natural_interval()
                };
                let dist = curve
                    .evaluate_point(k, ivl.min())?
                    .distance(curve.evaluate_point(k, ivl.max())?);
                if dist.is_finite() && dist > 0.0 {
                    min_len = Some(min_len.map_or(dist, |cur| cur.min(dist)));
                }
            }
        }
        Ok(min_len.map(|len| 0.4 * len))
    }
    fn faces_solver_geom(
        &self,
        solver: FilletObject,
        index: usize,
    ) -> Result<Option<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("face solver is not an actual solver"));
        };
        Ok(self
            .solver(id)?
            .base()
            .fillet_geoms
            .get(index)
            .copied()
            .map(FilletObject::Geometry))
    }
    fn faces_bound_open_ends(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        self.bound_open_fillet_ends(k, executive)
    }
    fn faces_make_face(
        &mut self,
        k: &mut Kernel,
        geom: FilletObject,
        body: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Geometry(id) = geom else {
            return Err(invalid("face geometry is not actually retained"));
        };
        if body != FilletObject::IntermediateBrep {
            return Err(invalid("face destination is not the intermediate body"));
        }
        let made = self.make_solver_face(k, id);
        let error = match made {
            Err(e) if !e.is_unported_or_cancelled() => e,
            made => return made,
        };
        // an End of this blend whose contact line passes over its end face takes all of the
        // blend at the size where its rail only just ends on that face: the face then has no
        // extent. Refused as too large, naming the radius that fits (noted, so the executive
        // keeps it)
        // (a lookup that fails, or a geometry without a live solver, shows no such End: the
        // face's failure stands)
        let ends = || -> Result<[Option<VertexId>; 2]> {
            let Some(sid) = self.pseudo.geom(id)?.fillet_solver() else {
                return Ok([None, None]);
            };
            let Some(solver) = self.solvers.get(sid.0 as usize).and_then(Option::as_ref) else {
                return Ok([None, None]);
            };
            let Some(eu) = solver.base().edgeuse(0)? else {
                return Ok([None, None]);
            };
            let Some(e) = crate::topology::edgeuse::p1::edge(self.target, eu)? else {
                return Ok([None, None]);
            };
            Ok([
                crate::topology::edge::start_vertex(self.target, e)?,
                crate::topology::edge::end_vertex(self.target, e)?,
            ])
        };
        let ends = match ends() {
            Ok(ends) => ends,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Err(error),
        };
        let mut error = error;
        for v in ends.into_iter().flatten() {
            let Some(corner) = session_corner_of_vertex(executive, v) else {
                continue;
            };
            let SessionObjects {
                target,
                pseudo,
                solvers,
                corners,
                extended_surfaces,
                ..
            } = self;
            error = end_passing_over_end_face(
                k,
                target,
                pseudo,
                solvers.as_slice(),
                extended_surfaces,
                corners.as_slice(),
                corner.0 as usize,
                false,
                executive,
                error,
            )?;
            if executive.error.no_room_reason()
                == Some(crate::blend::fillet_executive::NoRoomReason::EndPassesOverEndFace)
            {
                break;
            }
        }
        Err(error)
    }
}

impl SessionObjects<'_> {
    /// The face of fillet geometry `id` in the intermediate body
    /// (`SmFilletGeom::MakeFaceBrep`), with its solver.
    fn make_solver_face(
        &mut self,
        k: &mut Kernel,
        id: crate::blend::fillet_geom::p1::FilletGeomId,
    ) -> Result<()> {
        let sid = self.pseudo.geom(id)?.fillet_solver().ok_or_else(|| {
            SolidError::blend_solver(
                OP,
                crate::error::blend::SolverFailure::FilletGeomWithoutSolver { fillet_geom: id },
            )
        })?;
        let solver = self
            .solvers
            .get(sid.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("face geometry solver is not live"))?
            .base();
        let body = self
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let serial = body
            .notify_serial()
            .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
        let key_of = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
        crate::topology::brep::p3::seed_records_since(
            &mut self.notification_records,
            body,
            &key_of,
        );
        k.work_counters
            .add_fillet_record_visits(self.notification_records.take_visits());
        crate::topology::brep::p3::with_lent_context(k, |k, context| {
            let mut env = crate::topology::edge::NotifyEnv {
                records: &mut self.notification_records,
                attributes: &mut self.attributes,
                context: Some(context),
                key_of: &key_of,
            };
            self.pseudo
                .make_face_brep_with_solver(k, id, sid, solver, body, &mut env)
        })?
    }
}

/// The live rollover context: the retained classification context over the corner
/// table, and the executive's corners as `ProcessRollOver`'s `TopologySplit` changes
/// them.
struct SessionRollOver<'a> {
    corners: &'a mut [FilletCorner],
    /// What the rails' classifications keep of the target's faces ([`classification::classify_rail`]).
    faces: &'a mut crate::query::face::p2::FaceClassifyCaches,
    executive: &'a FilletExecutive<FilletObject>,
    /// Not upstream (#29742): the session's extended surfaces of the original faces, for the
    /// corners the rollover's recovery reads (an End's rail end found again on its end
    /// face's surface continued past its side edge); `None` where no corner is read.
    extended: Option<&'a crate::blend::fillet_corner::p3::FilletExecutiveData>,
}

impl SessionRollOver<'_> {
    fn classification(&self) -> classification::Context<'_> {
        classification::Context {
            corners: self.corners,
        }
    }
}

impl crate::blend::fillet_solver::p5::RailClassificationContext for SessionRollOver<'_> {
    fn rail_curve(&self, edge: EdgeId) -> crate::blend::fillet_classification::FilletClassObject {
        self.classification().rail_curve(edge)
    }
    fn rail_mate_uv_curve(
        &self,
        pseudo: &Brep,
        mate: EdgeuseId,
    ) -> Option<crate::blend::fillet_classification::FilletClassObject> {
        self.classification().rail_mate_uv_curve(pseudo, mate)
    }
    fn classify(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        pseudo: &Brep,
        face: FaceId,
        class: &mut crate::intersect::curve_class::p1::CurveClassification<
            crate::blend::fillet_classification::FilletClassObject,
        >,
    ) -> Result<()> {
        classification::classify_rail(k, target, pseudo, face, class, self.faces)
    }
    fn trims_concave_overflow(&self) -> bool {
        self.executive.concave_overflow_trim
    }
    fn trims_end_rims(&self) -> bool {
        self.executive.end_rim_trim
    }
    fn rides_edges(&self) -> bool {
        self.executive.ride_edges
    }
    fn runs_on_past_gaps(&self) -> bool {
        self.executive.options.run_on_past_gaps
    }
    fn continued_cliff(&self, vertex: VertexId, edge: EdgeId) -> Option<FaceId> {
        use crate::blend::blend_corner::BlendCornerEvent;
        let corner = session_corner_of_vertex(self.executive, vertex)?;
        match self.corners.get(corner.0 as usize)?.blend?.event {
            BlendCornerEvent::CliffJoin { rim, cliff } => rim
                .iter()
                .position(|r| *r == edge)
                .and_then(|i| cliff.get(i).copied()),
            _ => None,
        }
    }

    fn corner_type(&self, corner: FilletCornerId) -> Result<FilletCornerType> {
        self.classification().corner_type(corner)
    }
    fn corner_blend_tests(&self, corner: FilletCornerId) -> Result<(bool, bool)> {
        self.classification().corner_blend_tests(corner)
    }
    fn corner_of_vertex(&self, vertex: VertexId) -> Result<Option<FilletCornerId>> {
        Ok(session_corner_of_vertex(self.executive, vertex))
    }
    #[allow(clippy::too_many_arguments)]
    fn classify_free_curve(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        pseudo: &Brep,
        face: FaceId,
        curve: &crate::curve::curve::Curve,
        interval: crate::geom::extent1d::Extent1d,
        uv_curve: Option<&crate::curve::curve::Curve>,
        zone_tol_3d: f64,
    ) -> Result<
        Vec<
            crate::intersect::curve_class::p1::CurveInterval<
                crate::blend::fillet_classification::FilletClassObject,
            >,
        >,
    > {
        self.classification().classify_free_curve(
            k,
            target,
            pseudo,
            face,
            curve,
            interval,
            uv_curve,
            zone_tol_3d,
        )
    }
    fn corners(&self) -> CornerLookup<'_> {
        CornerLookup::table(self.corners)
    }
    fn with_split_corners(
        &mut self,
        f: &mut dyn FnMut(&mut dyn SplitCorners) -> Result<()>,
    ) -> Result<()> {
        f(&mut SessionSplitCorners {
            executive: self.executive,
            corners: self.corners,
            this: None,
            extended: self.extended,
        })
    }
}

impl RailClassificationAccess<FilletObject> for SessionObjects<'_> {
    fn rails_classify(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        adjusted: &mut Vec<FilletObject>,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("rollover object is not an actual solver"));
        };
        let serial = self
            .pseudo
            .brep()
            .notify_serial()
            .ok_or_else(|| invalid("pseudo B-rep has no kernel identity"))?;
        if k.context
            .issued_brep_serial(self.pseudo.brep().notify_identity())
            != Some(serial)
        {
            return Err(invalid("rollover pseudo B-rep belongs to another context"));
        }
        let solver = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("rollover solver is not live"))?;
        // the recovery finds an End's rail end again on its end face continued (#29742)
        let extended = (!self.extended_surfaces.is_empty()).then(|| {
            crate::blend::fillet_corner::p3::FilletExecutiveData {
                extended_surfaces_map: self.extended_surfaces.clone(),
                ..Default::default()
            }
        });
        let mut context = SessionRollOver {
            corners: &mut self.corners,
            faces: &mut self.rail_faces,
            executive,
            extended: extended.as_ref(),
        };
        let mut actual_adjusted = Vec::new();
        let result = crate::blend::fillet_solver::p1::RetainedRailOwnership::with_context(
            k,
            &mut self.pseudo,
            &mut self.attributes,
            |k, pseudo, ownership| {
                FilletSolver::test_roll_over_with_ops(
                    live_solver_ops(solver),
                    k,
                    self.target,
                    pseudo,
                    &mut context,
                    &mut actual_adjusted,
                    ownership,
                )
            },
        );
        // Retain append-only adjusted-corner output even if a later rail fails.
        adjusted.extend(actual_adjusted.into_iter().map(FilletObject::Corner));
        result
    }
    fn rails_reinitialize_corner(
        &mut self,
        _k: &mut Kernel,
        corner: FilletObject,
        _executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("adjusted object is not an actual corner"));
        };
        let corner = self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("adjusted corner is not live"))?;
        corner.re_initialize_corner_edges(&mut self.pseudo)
    }
}

impl RailTrimAccess<FilletObject> for SessionObjects<'_> {
    fn rails_trim(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            ..
        } = self;
        let object = solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let trimmed = object.base().trim_rails_with(|geometry, actual_solver| {
            pseudo.trim_rail_curves_with_solver(k, geometry, id, actual_solver, target)
        });
        // (not upstream, solidcraft#25137) the corners cut the rail back past each other:
        // the largest radius that keeps some of it, where it follows from the corners
        if let Err(e) = &trimmed {
            if let Some(&crate::error::blend::BlendFailure::RailEndsCross { overlap }) =
                e.blend_failure()
            {
                if let Some((fit, edge)) =
                    fit_size::rail_ends_cross_fit(k, target, object, overlap)?
                {
                    executive.note_fit_radius(
                        fit,
                        Some(FilletObject::Topology(
                            FilletBody::Target,
                            EntityRef::Edge(edge),
                        )),
                        crate::blend::fillet_executive::FitKind::Radius,
                    );
                }
            }
        }
        trimmed
    }
    fn rails_rolled_on_their_faces(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        _executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<bool> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        self.rolled_rails_on_their_faces(k, id)
    }
}

impl SolverGeometryAccess<FilletObject> for SessionObjects<'_> {
    fn geometry_calculate(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        self.calc_solver_geometry(k, id, executive)
    }
    fn geometry_edge(&self, solver: FilletObject) -> Result<FilletObject> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let edgeuse = self
            .solver(id)?
            .base()
            .edgeuse(0)?
            .ok_or_else(|| invalid("solver without first edgeuse"))?;
        let edge = crate::topology::edgeuse::p1::edge(self.target, edgeuse)?
            .ok_or_else(|| invalid("solver edgeuse without edge"))?;
        Ok(FilletObject::Topology(
            FilletBody::Target,
            EntityRef::Edge(edge),
        ))
    }
    fn geometry_overflow_edge(&self, solver: FilletObject) -> Result<Option<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        // the fork adds the edge only when the solver has a first edge use
        let Some(edgeuse) = self.solver(id)?.base().edgeuse(0)? else {
            return Ok(None);
        };
        let edge = crate::topology::edgeuse::p1::edge(self.target, edgeuse)?
            .ok_or_else(|| invalid("solver edgeuse without edge"))?;
        Ok(Some(FilletObject::Topology(
            FilletBody::Target,
            EntityRef::Edge(edge),
        )))
    }
    fn geometry_overflows_at_roll_over(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        left_across: &[Option<EdgeId>],
    ) -> Result<bool> {
        if self.roll_over_ends.is_empty() || left_across.is_empty() {
            return Ok(false);
        }
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)) =
            self.geometry_edge(solver)?
        else {
            return Err(invalid("solver edge is not a target edge"));
        };
        let ends = [
            crate::topology::edge::start_vertex(self.target, edge)?,
            crate::topology::edge::end_vertex(self.target, edge)?,
        ];
        let at: Vec<VertexId> = ends
            .iter()
            .flatten()
            .copied()
            .filter(|v| self.roll_over_ends.contains(v))
            .collect();
        let mut rim = Vec::new();
        for v in at {
            rim.extend(crate::blend::blend_corner::rollover::cliff_rim(
                k,
                self.target,
                v,
                edge,
            )?);
        }
        Ok(left_across
            .iter()
            .all(|side| side.is_some_and(|e| rim.contains(&e))))
    }
    fn geometry_overflows_into_material(
        &mut self,
        _k: &mut Kernel,
        solver: FilletObject,
        left_across: &[Option<EdgeId>],
        return_across: &[Option<EdgeId>],
        wraps: bool,
        boundaries_into_material: bool,
    ) -> Result<bool> {
        use crate::blend::fillet_solver::p5::edge_bounds_material;
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        if self.solver(id)?.constant_offsets()?.is_none()
            || left_across.is_empty()
            || !boundaries_into_material
        {
            return Ok(false);
        }
        if wraps {
            let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)) =
                self.geometry_edge(solver)?
            else {
                return Err(invalid("solver edge is not a target edge"));
            };
            if !crate::topology::edge::is_closed(self.target, edge)? {
                return Ok(false);
            }
        }
        for &side in left_across.iter().chain(return_across) {
            let Some(edge) = side else {
                return Ok(false);
            };
            if !crate::topology::edge::is_manifold(self.target, edge)?
                || !edge_bounds_material(self.target, edge)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn geometry_coupled_corner_edges(
        &self,
        k: &Kernel,
        corner: FilletObject,
        fitting: &[FilletObject],
    ) -> Result<Vec<[FilletObject; 2]>> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let Some(corner) = self.corners.get(id.0 as usize) else {
            return Ok(Vec::new());
        };
        // Equal-radius multi-edge vertex corners (`Ball` and `SupportBall`) require all their
        // blended edges together in one pass: splitting them across passes replaces the corner
        // ball with a mitre plus an ending cylinder (missing sphere patch and extra material), or
        // destroys the vertex before the remaining edges run.
        if corner
            .blend
            .is_some_and(|blend| blend.is_ball() || blend.is_support_ball())
        {
            if !fitting.is_empty() {
                return Ok(Vec::new());
            }
            let blended = self.geometry_corner_blended_edges(FilletObject::Corner(id))?;
            let Some(&first) = blended.first() else {
                return Ok(Vec::new());
            };
            return Ok(blended
                .iter()
                .skip(1)
                .map(|&other| [first, other])
                .collect());
        }
        // Mitres, swept turns and tight bridges require a shared construction in both tries.
        // With no fitting edges, report only those mandatory pairs. Fitting
        // tangent joins with tilted side seams are additional retry candidates:
        // their untrimmed rails do not prove the joined construction will build.
        let coupled = corner.tight_corner.is_some()
            || (corner.corner_type() == FilletCornerType::NByTwo
                && (corner.is_mitre()
                    || corner
                        .blend
                        .is_some_and(crate::blend::blend_corner::BlendCorner::is_swept)));
        if !coupled && (fitting.is_empty() || !corner.is_tangent_corner()) {
            return Ok(Vec::new());
        }
        let (first, second) = corner.filleted_edgeuses()?;
        let edge = |edgeuse| -> Result<FilletObject> {
            let edge = crate::topology::edgeuse::p1::edge(self.target, edgeuse)?
                .ok_or_else(|| invalid("corner edgeuse without edge"))?;
            Ok(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Edge(edge),
            ))
        };
        let pair = [edge(first)?, edge(second)?];
        if coupled {
            return Ok(vec![pair]);
        }
        if !fitting.contains(&pair[0]) || !fitting.contains(&pair[1]) {
            return Ok(Vec::new());
        }
        Ok(if corner.join_has_square_side_seams(k, self.target)? {
            Vec::new()
        } else {
            vec![pair]
        })
    }
    fn geometry_corner_blended_edges(&self, corner: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let Some(corner) = self.corners.get(id.0 as usize) else {
            return Ok(Vec::new());
        };
        let mut edges = Vec::new();
        for &edgeuse in corner.solver_eus.as_deref().unwrap_or(&[]) {
            let Some(edge) = crate::topology::edgeuse::p1::edge(self.target, edgeuse)? else {
                continue;
            };
            let edge = FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge));
            if !edges.contains(&edge) {
                edges.push(edge);
            }
        }
        Ok(edges)
    }
    fn geometry_rails_fit_judged(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<crate::blend::fillet_solver::p5::RailsFit> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let solver = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let mut context = SessionRollOver {
            corners: &mut self.corners,
            faces: &mut self.rail_faces,
            executive,
            extended: None,
        };
        FilletSolver::rails_fit_their_faces_judged_with_ops(
            live_solver_ops(solver),
            k,
            self.target,
            &mut self.pseudo,
            &mut context,
            true,
        )
    }
    fn geometry_mixed_end_run(
        &mut self,
        k: &mut Kernel,
        object: FilletObject,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<Option<crate::blend::fillet_executive::p3::EndRun<FilletObject>>> {
        use crate::blend::fillet_executive::p3::{EndRun, FaceFit};

        let FilletObject::Solver(id) = object else {
            return Err(invalid("object is not a solver"));
        };
        let solver = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let mut context = SessionRollOver {
            corners: &mut self.corners,
            faces: &mut self.rail_faces,
            executive,
            extended: None,
        };
        let runs = FilletSolver::mixed_end_runs_with_ops(
            live_solver_ops(solver),
            k,
            self.target,
            &mut self.pseudo,
            &mut context,
        )?;
        // of several, a run clear into the material first, then one into the material, and
        // the least size
        let rank = |clear: bool, into_material: bool| u8::from(into_material) * 2 + u8::from(clear);
        let mut found: Option<EndRun<FilletObject>> = None;
        for run in runs {
            let fit = fit_size::size_reaching(k, self.target, solver, run.face, run.past)?.map(
                |(size, kind)| FaceFit {
                    size,
                    kind,
                    face: Some(FilletObject::Topology(
                        FilletBody::Target,
                        EntityRef::Face(run.face),
                    )),
                    at: Some(run.past),
                    smooth_bound: false,
                },
            );
            let size = |fit: &Option<FaceFit<FilletObject>>| fit.map_or(f64::INFINITY, |f| f.size);
            let better = found.as_ref().is_none_or(|best| {
                let (mine, theirs) = (
                    rank(run.clear, run.into_material),
                    rank(best.clear, best.into_material),
                );
                mine > theirs || (mine == theirs && size(&fit) < size(&best.fit))
            });
            if better {
                found = Some(EndRun {
                    clear: run.clear,
                    into_material: run.into_material,
                    fit,
                });
            }
        }
        Ok(found)
    }
    fn geometry_end_sections_fit(
        &mut self,
        k: &mut Kernel,
        object: FilletObject,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<(bool, Option<FilletObject>)> {
        use crate::topology::{edge, vertex};

        let FilletObject::Solver(id) = object else {
            return Err(invalid("object is not a solver"));
        };
        let solver = self
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        let mut context = SessionRollOver {
            corners: &mut self.corners,
            faces: &mut self.rail_faces,
            executive,
            extended: None,
        };
        let (fit, past_corner) = FilletSolver::end_sections_fit_their_faces_with_ops(
            live_solver_ops(solver),
            k,
            self.target,
            &mut self.pseudo,
            &mut context,
        )?;
        let Some((at, support)) = past_corner.filter(|_| executive.overflow_first) else {
            return Ok((fit, None));
        };
        let incident = vertex::edges(self.target, at, None)?;
        let mut partner = None;
        for &other in executive.solvers.iter().filter(|&&other| other != object) {
            // a solver without a first edge use has no edge to pair, as in the overflow list
            let Some(candidate) = self.geometry_overflow_edge(other)? else {
                continue;
            };
            let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e)) = candidate else {
                continue;
            };
            if incident.contains(&e)
                && edge::faces(self.target, e, None)?.contains(&support)
                && partner.replace(candidate).is_some()
            {
                return Ok((fit, None));
            }
        }
        Ok((fit, partner))
    }
    fn geometry_blend_adds_material(
        &mut self,
        k: &mut Kernel,
        solver: FilletObject,
    ) -> Result<bool> {
        // sm_BlendAddsMaterial: IsConcaveEdge of the solver's edge
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)) =
            self.geometry_edge(solver)?
        else {
            return Err(invalid("solver edge is not a target edge"));
        };
        // a sheet's edge bounds no material: its blend adds none (not the fork's, whose
        // `IsConcaveEdge` fails there)
        if !crate::blend::fillet_solver::p5::edge_bounds_material(self.target, edge)? {
            return Ok(false);
        }
        crate::blend::fillet_solver::p5::is_concave_edge(k, self.target, edge)
    }
    fn geometry_generator_is_linear(&self, solver: FilletObject) -> Result<bool> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let solver = self
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("solver is not live in this session"))?;
        Ok(solver.base().fsg.as_ref().is_some_and(|fsg| {
            fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear
        }))
    }
    fn geometry_faces_outlast(&mut self, k: &mut Kernel, solvers: &[FilletObject]) -> Result<bool> {
        use crate::blend::fillet_geom::p1::FilletGeomType;
        use crate::topology::{edgeuse::p1 as eu, loopuse};
        // Each face and blended edge whose blend's rail on that face is a point, and
        // whether that blend's cross section meets the face tangentially.
        let mut point_rails: Vec<(FaceId, EdgeId, bool)> = Vec::new();
        for &solver in solvers {
            let FilletObject::Solver(id) = solver else {
                return Err(invalid("object is not a solver"));
            };
            let base = self.solver(id)?.base();
            let fil_eu = base
                .edgeuse(0)?
                .ok_or_else(|| invalid("solver without first edgeuse"))?;
            let fil_edge = eu::edge(self.target, fil_eu)?
                .ok_or_else(|| invalid("solver edgeuse without edge"))?;
            let tangent = base
                .fillet_surface_generator()
                .ok_or_else(|| invalid("solver without surface generator"))?
                .meets_its_faces_tangentially();
            for geom in base.fillet_geoms() {
                let geom = self.pseudo.geom(geom)?;
                if geom.fillet_geom_type() != FilletGeomType::Default {
                    continue;
                }
                for ii in 0..2 {
                    let rail = geom
                        .rail(ii)
                        .ok_or_else(|| invalid("geometry without rail"))?;
                    let curve = crate::topology::edge::curve(self.pseudo.brep(), rail)?
                        .ok_or_else(|| invalid("rail without curve"))?;
                    if curve.is_degenerate(k, base.approx_tol_3d, None)? {
                        let face = self
                            .pseudo
                            .fillet_edge(rail)?
                            .original_face()
                            .ok_or_else(|| invalid("rail without original face"))?;
                        point_rails.push((face, fil_edge, tangent));
                    }
                }
            }
        }
        for &(face, _, _) in &point_rails {
            let Some(fu) = self.target.face(face)?.faceuse else {
                continue;
            };
            // a plane face, whose one closed edge's blend closing to a point is a cone
            // with its apex on the face (#17198)
            let planar = crate::topology::face::p2::surface(self.target, face)?.is_some_and(|s| {
                matches!(s.kind(), crate::surface::surface::SurfaceKind::Plane(_))
            });
            for lu in eu::faceuse_loopuses(self.target, fu, false, None)? {
                // The loop closes to a point when every edge of it has a point rail on
                // the face; it ends in that point when some blend there meets the face
                // at an angle.
                let edges = loopuse::edges(self.target, lu, None)?;
                // Not the fork's (#17198): a plane face bounded by one closed edge (a
                // cylinder's top) whose blend's rail on it is a point, by the same
                // test as a round's (the dome's), is taken whole by a cone whose apex
                // is that point: the blend meets the face there in a point, not along
                // an edge, so nothing of the face is left to meet at an angle
                let one_closed_edge = planar
                    && edges.len() == 1
                    && match edges.first().copied().flatten() {
                        Some(e) => crate::topology::edge::is_closed(self.target, e)?,
                        None => false,
                    };
                let mut closes_to_a_point = !edges.is_empty();
                let mut all_tangent = true;
                for edge in edges {
                    closes_to_a_point = false;
                    for &(f, e, tangent) in &point_rails {
                        if f == face && Some(e) == edge {
                            closes_to_a_point = true;
                            all_tangent &= tangent;
                        }
                    }
                    if !closes_to_a_point {
                        break;
                    }
                }
                if closes_to_a_point && !all_tangent && !one_closed_edge {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
    fn geometry_ease_set_back_sections(
        &mut self,
        k: &mut Kernel,
        corners: &[FilletObject],
    ) -> Result<()> {
        self.ease_set_back_sections(k, corners)
    }
    fn geometry_bands_clear_other_rails(
        &mut self,
        k: &mut Kernel,
        solvers: &[FilletObject],
    ) -> Result<bool> {
        use crate::geom::global_solver::SolverOperation;
        // a band's run: the run's edges with which of their ends are its ends, and its box
        type Run = (Vec<(usize, [bool; 2])>, Option<Extent3d>);
        struct RailBounds {
            ends: [crate::math::Point3; 2],
            has_ends: bool,
            kept_box: Option<Extent3d>,
            full_box: Option<Extent3d>,
            active_box: Option<Extent3d>,
            /// `(rail_reach, w_end)` where any sample beside `run` lies within `rail_reach`
            /// (`sqrt(2) * w_rail`) of `active_box`, and any sample past `edge_ends[i]` lies
            /// within `w_end[i]` of `edge_ends[i]`.
            active_reach: Option<(f64, [f64; 2])>,
        }
        self.bands_crossing_past_ends.clear();
        self.bands_meeting_at_free_ends.clear();
        self.run_ons_along_rails.clear();
        let (rails, edges, rolled_off, tol) = band_rails(self, k, solvers)?;
        let apart = 10.0 * tol;
        // Not the fork's (#22798): the pairs whose bands cross only past a free end of the
        // band's own edge (below), two by two; refused only once every other test passed,
        // and noted for the caller, which can build such a pair one blend after the other
        let mut crossing: Vec<EdgeId> = Vec::new();
        let mut near_ends: Vec<EdgeId> = Vec::new();
        // (#24996) the pairs whose rails lie on each other's run-ons, noted for the caller
        let mut run_ons: Vec<EdgeId> = Vec::new();
        // Not the fork's (#18823): a band lies beside its edge and, past the edge's ends, beside
        // the edges its edge runs on into tangentially, up to the sections its corners placed.
        // Where a tangent chain's blends meet, their shared section crosses the chain where a
        // rail crosses the seam between the faces, which can lie well before the edges'
        // common vertex, so the next blend's band starts beside the end of this blend's edge.
        // So each band is judged against its edge's run: the blended edges on its tangent
        // chain (`chains_among`), its ends being the run's, and it ends where its rail's kept
        // part ends.
        let edge_ids: Vec<EdgeId> = edges.iter().map(|&(e, _)| e).collect();
        let chains = crate::blend::blend_refusal::chains_among(
            k,
            self.target,
            &edge_ids,
            BAND_CHAIN_TANGENCY,
        )?;
        let mut edge_curves = Vec::new();
        for &e in &edge_ids {
            let edge = self.target.edge(e)?;
            let ivl = edge.interval;
            let curve = edge
                .curve
                .clone()
                .ok_or_else(|| invalid("filleted edge without curve"))?;
            let ends = [
                curve.evaluate_point(k, ivl.min())?,
                curve.evaluate_point(k, ivl.max())?,
            ];
            edge_curves.push((curve, ivl, ends));
        }
        // each blended edge's ends that other blended edges share (corners, #21749): the end
        // of the edge's curve nearest the vertex, and the indices of those other edges
        let mut corner_ends: Vec<Vec<(crate::math::Point3, Vec<usize>)>> = Vec::new();
        for (b, &(edge_b, ends_b)) in edges.iter().enumerate() {
            let mut at = Vec::new();
            for v in ends_b.into_iter().flatten() {
                let others: Vec<usize> = (0..edges.len())
                    .filter(|&j| {
                        edges.get(j).is_some_and(|&(edge_j, ends_j)| {
                            edge_j != edge_b && ends_j.contains(&Some(v))
                        })
                    })
                    .collect();
                let Some((_, _, [q0, q1])) = edge_curves.get(b) else {
                    continue;
                };
                if others.is_empty() {
                    continue;
                }
                let at_v = crate::topology::vertex::point(self.target, v)?;
                let end = if (at_v - *q0).length() <= (at_v - *q1).length() {
                    *q0
                } else {
                    *q1
                };
                at.push((end, others));
            }
            corner_ends.push(at);
        }
        // Pruning by boxes (#16645: the pair loop is quadratic in the blends). A pair
        // `(a, b)` can refuse only through a sample `p` of rail `a`'s kept part for which,
        // with `e` on edge `b` and `r` on rail `b`, `|p - e| < |e - r|`. So `p` lies
        // within `|e - r|` of `e`, and `|e - r|` is at most the diagonal of the union of
        // a box holding edge `b` and a box holding rail `b`. A box holding rail `a`
        // (so `p`) that is separated from edge `b`'s box grown by that diagonal (plus a
        // margin) on some axis leaves every `p` farther than the diagonal from every
        // `e`, so no sample of the pair can pass the band test. The boxes are
        // guaranteed bounds, never sampled extremes: the control polygon's box of a
        // B-spline (or line) with positive weights holds the whole curve (the convex
        // hull property), and a curve of any other kind is not pruned. An edge is boxed
        // over its own interval (#22590), since its foot `e` is found on that part only.
        let margin = 100.0 * tol + apart;
        let mut edge_boxes: Vec<Option<Extent3d>> = Vec::new();
        for &(edge, _) in &edges {
            let e = self.target.edge(edge)?;
            edge_boxes.push(
                e.curve
                    .as_ref()
                    .and_then(|curve| edge_hull_box(k, curve, &e.interval)),
            );
        }
        // Precompute per-rail endpoints, kept/full/active convex-hull boxes, and guaranteed
        // band reach bounds once before the quadratic pair loop. Open kept rails only match
        // interior-band samples with `on_rail.parameter` strictly inside `kept`, so their
        // active interval is `kept`; closed rails (`!has_ends`) may drop anywhere on their
        // natural interval. `full_box` is kept separately to preserve `#24996` run-on checks
        // past open ends.
        let mut rail_bounds: Vec<Vec<RailBounds>> = Vec::new();
        for (b, own) in rails.iter().enumerate() {
            let edge_entry = edge_curves.get(b);
            let mut row = Vec::new();
            for (_, curve, kept) in own {
                let ends = [
                    curve.evaluate_point(k, kept.min())?,
                    curve.evaluate_point(k, kept.max())?,
                ];
                let has_ends = (ends[0] - ends[1]).length() > tol;
                let nat_ivl = curve.natural_interval();
                let active_ivl = if has_ends { *kept } else { nat_ivl };
                let full_box = piece_hull_box(curve, &nat_ivl).or_else(|| band_hull_box(k, curve));
                let kept_box = piece_hull_box(curve, kept).or(full_box);
                let active_box = if has_ends { kept_box } else { full_box };
                let active_reach = edge_entry.and_then(|(e_curve, e_ivl, e_ends)| {
                    band_reach_bound(k, curve, &active_ivl, kept, e_curve, e_ivl, *e_ends)
                });
                row.push(RailBounds {
                    ends,
                    has_ends,
                    kept_box,
                    full_box,
                    active_box,
                    active_reach,
                });
            }
            rail_bounds.push(row);
        }
        // faces whose guards main runs at their first sample, kept as it ran them
        let mut guarded: BTreeSet<FaceId> = BTreeSet::new();
        // straight planar bands prepared once per `(solver_index, face)` so
        // candidate filtering across all pairs does O(1) stack arithmetic
        let mut prepared_straight: BTreeMap<(usize, FaceId), Option<planar_bands::PreparedBand>> =
            BTreeMap::new();
        // (#13611) a pair is judged only through a face both blends' rails lie on, or one
        // blend's rail on a face the other rolled off: the blends with a rail on, or rolled
        // off, each face
        let mut on_face: BTreeMap<FaceId, BTreeSet<usize>> = BTreeMap::new();
        for (j, own) in rails.iter().enumerate() {
            for (face, _, _) in own {
                on_face.entry(*face).or_default().insert(j);
            }
        }
        for (j, faces) in rolled_off.iter().enumerate() {
            for face in faces {
                on_face.entry(*face).or_default().insert(j);
            }
        }
        // band `b`'s run's ends and box, found once per band, not once per pair (#13611)
        let mut runs: Vec<Option<Run>> = vec![None; edges.len()];
        for (a, &(edge_a, ends_a)) in edges.iter().enumerate() {
            let mut candidates: BTreeSet<usize> = BTreeSet::new();
            for (face, _, _) in rails.get(a).map_or(&[][..], Vec::as_slice) {
                if let Some(on) = on_face.get(face) {
                    candidates.extend(on);
                }
            }
            for b in candidates {
                let Some(&(edge_b, ends_b)) = edges.get(b) else {
                    continue;
                };
                if a == b || edge_a == edge_b {
                    continue;
                }
                if ends_a.iter().any(|v| ends_b.contains(v)) {
                    continue; // a corner trims them where they meet
                }
                let (Some(rails_a), Some(rails_b)) = (rails.get(a), rails.get(b)) else {
                    continue;
                };
                // a face a round rolled off is taken whole beside its edge: another round's rail
                // on it beside the edge's interior is inside its band
                for &face in rolled_off.get(b).map_or(&[][..], Vec::as_slice) {
                    for (face_a, curve_a, kept_a) in rails_a.iter().filter(|(fa, _, _)| *fa == face)
                    {
                        let Some((curve_b, ivl_b, [q0, q1])) = edge_curves.get(b) else {
                            continue;
                        };
                        for s in 1..16_u32 {
                            let p =
                                curve_a.evaluate_point(k, kept_a.evaluate(f64::from(s) / 16.0))?;
                            let on = drop_onto_edge(k, curve_b, ivl_b, p)?;
                            if !on.success
                                || on.parameter <= ivl_b.min()
                                || on.parameter >= ivl_b.max()
                            {
                                continue;
                            }
                            let e = curve_b.evaluate_point(k, on.parameter)?;
                            if (e - *q0).length() <= tol || (e - *q1).length() <= tol {
                                continue;
                            }
                            if !sample_off_face(k, self.target, *face_a, p)? {
                                return Ok(false);
                            }
                        }
                    }
                }
                // only rails on a face the two blends share can refuse
                if !rails_a
                    .iter()
                    .any(|(fa, _, _)| rails_b.iter().any(|(fb, _, _)| fa == fb))
                {
                    continue;
                }
                // band `b`'s run: its edge and the edges of its tangent chain that it meets
                // (its band reaches past its ends only as far as the sections its corners
                // placed; edge `a`, sharing no vertex with it, is not one); an end of an edge
                // of the run that no other edge of the run shares is an end of the run
                if runs.get(b).is_some_and(Option::is_none) {
                    let run: Vec<usize> = (0..edges.len())
                        .filter(|&j| {
                            j == b
                                || (chains.get(j).is_some()
                                    && chains.get(j) == chains.get(b)
                                    && edges.get(j).is_some_and(|&(_, ends_j)| {
                                        ends_j.iter().flatten().any(|v| ends_b.contains(&Some(*v)))
                                    }))
                        })
                        .collect();
                    let mut run_ends: Vec<(usize, [bool; 2])> = Vec::new();
                    for &j in &run {
                        let Some(&(_, ends_j)) = edges.get(j) else {
                            continue;
                        };
                        let mut at_end = [true, true];
                        for (slot, v) in at_end.iter_mut().zip(ends_j) {
                            *slot = v.is_none()
                                || !run.iter().any(|&o| {
                                    o != j
                                        && edges
                                            .get(o)
                                            .is_some_and(|&(_, ends_o)| ends_o.contains(&v))
                                });
                        }
                        run_ends.push((j, at_end));
                    }
                    // the run's box, where every edge of it has one
                    let mut run_box: Option<Extent3d> = None;
                    let mut every_box = true;
                    for &j in &run {
                        match edge_boxes.get(j).and_then(|x| x.as_ref()) {
                            Some(bx) => {
                                run_box = Some(match run_box {
                                    Some(acc) => acc.union(bx),
                                    None => *bx,
                                });
                            }
                            None => every_box = false,
                        }
                    }
                    if let Some(slot) = runs.get_mut(b) {
                        *slot = Some((run_ends, if every_box { run_box } else { None }));
                    }
                }
                let Some((run_ends, edge_box_b)) = runs.get(b).and_then(Option::as_ref) else {
                    continue;
                };
                let edge_box_b = edge_box_b.as_ref();
                let corners_b = corner_ends.get(b).map_or(&[][..], Vec::as_slice);
                for (ia, (face_a, curve_a, kept_a)) in rails_a.iter().enumerate() {
                    for (ib, (face_b, curve_b, kept_b)) in rails_b.iter().enumerate() {
                        if face_a != face_b {
                            continue;
                        }
                        if guarded.insert(*face_a) {
                            // what main's first classification of a sample on this face
                            // refuses before it looks at the sample: the face's own
                            // hostile-coordinate check and its tolerance
                            crate::query::face::p3::check_face_coordinates(
                                k,
                                self.target,
                                *face_a,
                                "query::face::p1::point_3d_classify",
                            )?;
                            crate::topology::face::p2::tolerance(self.target, *face_a)?;
                        }
                        let (Some(&solver_a), Some(&solver_b)) = (solvers.get(a), solvers.get(b))
                        else {
                            return Err(invalid("band without its solver"));
                        };
                        let prep_a = if let Some(cached) = prepared_straight.get(&(a, *face_a)) {
                            *cached
                        } else {
                            let FilletObject::Solver(id_a) = solver_a else {
                                return Err(invalid("object is not a solver"));
                            };
                            let built = planar_bands::prepare_straight_band(
                                k,
                                self.target,
                                self.solver(id_a)?,
                                *face_a,
                                &edge_ids,
                            )?;
                            prepared_straight.insert((a, *face_a), built);
                            built
                        };
                        let prep_b = if let Some(cached) = prepared_straight.get(&(b, *face_a)) {
                            *cached
                        } else {
                            let FilletObject::Solver(id_b) = solver_b else {
                                return Err(invalid("object is not a solver"));
                            };
                            let built = planar_bands::prepare_straight_band(
                                k,
                                self.target,
                                self.solver(id_b)?,
                                *face_a,
                                &edge_ids,
                            )?;
                            prepared_straight.insert((b, *face_a), built);
                            built
                        };
                        if let (Some(pa), Some(pb)) = (prep_a, prep_b) {
                            if planar_bands::overlap_candidate(&pa, &pb)?
                                && self.planar_bands_overlap(
                                    k,
                                    [solver_a, solver_b],
                                    *face_a,
                                    &edge_ids,
                                    solvers,
                                )?
                            {
                                return Ok(false);
                            }
                        }
                        let rb_a = rail_bounds.get(a).and_then(|r| r.get(ia));
                        let rb_b = rail_bounds.get(b).and_then(|r| r.get(ib));
                        let box_a_opt = rb_a.and_then(|r| r.kept_box);
                        let box_b_opt = rb_b.and_then(|r| r.active_box);
                        let box_b_kept_opt = rb_b.and_then(|r| r.kept_box);
                        let box_b_full_opt = rb_b.and_then(|r| r.full_box);
                        if let (Some(box_a), Some(box_b)) = (box_a_opt, box_b_opt) {
                            if let Some((rail_reach, w_end)) = rb_b.and_then(|r| r.active_reach) {
                                use crate::geom::certified::next_up;
                                // Any sample `p` beside `run` satisfies `0 < (p - r)·chord < width`
                                // and `|p - e| < width`, whence `|p - r| < sqrt(2) * width <= rail_reach`.
                                // Any sample `p` past an open end `q_i` of `edge_b` satisfies either
                                // `|p - q_i| < w_end[i] + 2 tol` (past-end band) or `|p - r| <= tol`
                                // on the extended rail (`#24996` run-on). If `box_a` clears all
                                // three in Euclidean distance, no sample of rail `a` can trigger
                                // a band refusal, crossing, or run-on.
                                let rail_clear = aabb_distance_lower(&box_a, &box_b)
                                    > next_up(rail_reach + margin);
                                let ends_clear = if !rb_b.is_some_and(|r| r.has_ends) {
                                    true
                                } else if let Some((_, _, [q0, q1])) = edge_curves.get(b) {
                                    (*q0 - *q1).length() <= tol
                                        || (aabb_point_distance_lower(&box_a, *q0)
                                            > next_up(w_end[0] + margin)
                                            && aabb_point_distance_lower(&box_a, *q1)
                                                > next_up(w_end[1] + margin)
                                            && box_b_full_opt.is_some_and(|fb| {
                                                aabb_distance_lower(&box_a, &fb)
                                                    > next_up(tol + margin)
                                            }))
                                } else {
                                    false
                                };
                                if rail_clear && ends_clear {
                                    continue;
                                }
                            }
                            if let Some(eb) = edge_box_b {
                                let reach = eb.union(&box_b).size().length() + margin;
                                let mut grown = *eb;
                                grown.expand_absolute(reach);
                                if box_a.are_disjoint(&grown, 0.0) {
                                    // no sample can fall inside the band, and the rails cannot
                                    // cross: `grown` holds rail `b`'s box
                                    continue;
                                }
                            }
                        }
                        k.work_counters.add_band_pair_sampled();
                        let ivl_a = *kept_a;
                        let ivl_b = curve_b.natural_interval();
                        // Not the fork's (#18823): rail `b`'s band ends where its kept part
                        // ends, at the sections its corners placed, not at its edge's ends.
                        // Where a tangent chain's blends meet, the shared section crosses the
                        // chain where the rail crosses the seam between the faces, which can
                        // lie well before the edges' common vertex: the next blend's band
                        // then runs on beside the end of this blend's edge. A sample whose
                        // nearest point of rail `b` is an end of its kept part lies past that
                        // section, beside the band. A closed rail (both ends one point) has
                        // no such end.
                        let (band_ends_b, band_has_ends) = if let Some(rb) = rb_b {
                            (rb.ends, rb.has_ends)
                        } else {
                            let ends = [
                                curve_b.evaluate_point(k, kept_b.min())?,
                                curve_b.evaluate_point(k, kept_b.max())?,
                            ];
                            (ends, (ends[0] - ends[1]).length() > tol)
                        };
                        // a rail whose kept part is one point (a round as wide as the
                        // corner it turns, its rail on the face collapsed onto the corner's
                        // centre) takes no band off this face
                        let middle_b = curve_b.evaluate_point(k, kept_b.evaluate(0.5))?;
                        if !band_has_ends && (middle_b - band_ends_b[0]).length() <= tol {
                            continue;
                        }
                        // Not the fork's (#18178): where the kept rails cross on the face they
                        // share. The samples alone can step over a short overlap (two chamfers
                        // at a narrow place, where one's corner mitre reaches a few hundredths
                        // past the other's rail). The crossings, found exactly by the curves'
                        // intersection within the solvers' tolerance, cut rail `a` into pieces
                        // that each lie wholly on one side of rail `b`, so the middle of each
                        // piece is judged too, by the same band test as the samples: a piece
                        // inside the band by more than the solvers' tolerance refuses, and rails
                        // that only touch (bands meeting at their fit, within that tolerance) do
                        // not.
                        let mut at: Vec<f64> = (1..16_u32)
                            .map(|s| ivl_a.evaluate(f64::from(s) / 16.0))
                            .collect();
                        let crossings = if box_a_opt
                            .zip(box_b_kept_opt)
                            .is_some_and(|(ba, bb)| ba.are_disjoint(&bb, tol + margin))
                        {
                            Vec::new()
                        } else {
                            crate::intersect::api_intersectors::curve_crossings(
                                k, curve_a, kept_a, curve_b, kept_b, None, tol,
                            )?
                        };
                        if !crossings.is_empty() {
                            let mut cuts = vec![ivl_a.min()];
                            cuts.extend(crossings.iter().map(|&(t, _)| t));
                            cuts.push(ivl_a.max());
                            at.extend(cuts.windows(2).filter_map(|w| match w {
                                [lo, hi] if lo < hi => Some(0.5 * (lo + hi)),
                                _ => None,
                            }));
                        }
                        for t_a in at {
                            let p = curve_a.evaluate_point(k, t_a)?;
                            // Main classifies the sample first and drops a sample off its
                            // face before any of the geometry below. The classification is
                            // the costly step, so the geometry runs first; where it fails
                            // (an error main would only reach for a sample on the face),
                            // the sample is classified at once, as main did: off the face
                            // it is dropped, on it the error is main's.
                            // the sample's foot on band `b`'s run: the nearest of its edges'.
                            // Where it cannot be found on an edge of the run (an evaluation
                            // fails, or the drop finds no point), the sample is classified at
                            // once (#19243).
                            let run_p = run_ends.iter().map(|&(j, ends)| {
                                edge_curves
                                    .get(j)
                                    .map(|edge| (edge, ends))
                                    .ok_or_else(|| band_defect(RUN_EDGE_GATHERED))
                            });
                            let foot = foot_on_run(
                                p,
                                run_p,
                                |&((curve_j, ivl_j, _), _), q| drop_onto_edge(k, curve_j, ivl_j, q),
                                |&((curve_j, _, _), _), t| curve_j.evaluate_point(k, t),
                                || sample_off_face(k, self.target, *face_a, p),
                            )?;
                            let FootOnRun::Found {
                                edge: ((_, ivl_j, [start_j, stop_j]), [end0, end1]),
                                parameter: t,
                                point: e,
                            } = foot
                            else {
                                continue;
                            };
                            let foot_p = e;
                            let run_free_ends = [
                                end0.then_some((*start_j, *stop_j)),
                                end1.then_some((*stop_j, *start_j)),
                            ];
                            // A constrained closest point can return an endpoint one
                            // parameter ulp inside the interval. Use the existing solver
                            // tolerance in geometric space, independent of the edge curve's
                            // parameterization. An end the run's next edge continues from is
                            // no end of the band.
                            let at_run_end = (end0
                                && (t <= ivl_j.min() || (e - *start_j).length() <= tol))
                                || (end1 && (t >= ivl_j.max() || (e - *stop_j).length() <= tol));
                            // Not the fork's (#18563): a sample past the run's end is judged
                            // only where that end is an end of edge `b` itself (below);
                            // otherwise it is beside the band: testing only t would extend the
                            // band's chord across the face and falsely catch a distant rail
                            // (#2903), and an end on another edge of the run (a tangent
                            // chain's) says nothing of band `b`'s width. A closed edge (both
                            // ends one point) has no end to run on past.
                            let own_end_b = edge_curves
                                .get(b)
                                .map(|(_, _, ends)| *ends)
                                .filter(|[q0, q1]| (*q0 - *q1).length() > tol)
                                .filter(|ends| ends.iter().any(|&q| (e - q).length() <= tol));
                            let past_end = match own_end_b {
                                Some(ends) if at_run_end && band_has_ends => Some(ends),
                                _ => None,
                            };
                            if at_run_end && past_end.is_none() && box_b_opt.is_some() {
                                continue; // beside the band, not across it
                            }
                            let on_rail = match curve_b.drop_point(
                                k,
                                &ivl_b,
                                p,
                                None,
                                crate::math::BIG_DOUBLE,
                                None,
                                SolverOperation::Minimize,
                            ) {
                                Ok(v) => v,
                                Err(error) => {
                                    if sample_off_face(k, self.target, *face_a, p)? {
                                        continue;
                                    }
                                    return Err(error);
                                }
                            };
                            if (at_run_end && past_end.is_none()) || !on_rail.success {
                                continue; // beside the band, not across it
                            }
                            let r = match curve_b.evaluate_point(k, on_rail.parameter) {
                                Ok(r) => r,
                                Err(error) => {
                                    if sample_off_face(k, self.target, *face_a, p)? {
                                        continue;
                                    }
                                    return Err(error);
                                }
                            };
                            if band_has_ends
                                && (on_rail.parameter <= kept_b.min()
                                    || on_rail.parameter >= kept_b.max()
                                    || band_ends_b.iter().any(|&q| (r - q).length() <= tol))
                            {
                                // Not the fork's (#24996): past a free end of edge `b`, rail
                                // `a`'s kept part lies on rail `b`'s run-on, the part the trace
                                // extends past the edge's end for the merge to cut. The two
                                // blends are one surface there (two rounds of one radius on
                                // collinear edges, as either side of a notch in one edge): in
                                // one merge, blend `b`'s extended face overlaps blend `a`'s, and
                                // both cut the faces at `a`'s end along one curve, which the
                                // merge cannot relate twice. Neither band reaches the other, so
                                // the two built one after the other take off what both together
                                // do: noted for the caller, which builds them so where the merge
                                // fails; not refused, as most such pairs merge as one.
                                if past_end.is_some()
                                    && (r - p).length() <= tol
                                    && matches!(
                                        past_free_end(
                                            k,
                                            edge_curves.get(b),
                                            corner_ends.get(b).map_or(&[][..], Vec::as_slice),
                                            p,
                                            tol,
                                        ),
                                        Ok(true)
                                    )
                                {
                                    let pair = [edge_a, edge_b];
                                    let noted = run_ons
                                        .chunks(2)
                                        .any(|c| c == pair || c == [edge_b, edge_a]);
                                    if !noted {
                                        run_ons.extend(pair);
                                    }
                                }
                                continue; // past the section that ends the band
                            }
                            if let Some([q0, q1]) = past_end {
                                // Not the fork's (#18563): `p` lies past an end of edge `b`,
                                // beside rail `b`'s kept part. Where that part runs on past
                                // the edge's end (a round running out onto a face beyond it,
                                // as onto the sphere that trims a block's corner), the band
                                // runs on with it: a sample in it refuses as one beside the
                                // edge does. Where the judgement cannot be made (an
                                // evaluation fails), the sample is classified as for its own
                                // evaluations: off the face it is dropped, on it the failure
                                // is returned (#19243).
                                let other_end = if (e - q0).length() <= (e - q1).length() {
                                    q1
                                } else {
                                    q0
                                };
                                let inside = match inside_band_past_run_end(
                                    k,
                                    curve_b,
                                    &ivl_b,
                                    PastRunEnd {
                                        end: e,
                                        other_end,
                                        sample: p,
                                        on_rail: (on_rail.parameter, r),
                                        kept: [kept_b.min(), kept_b.max()],
                                    },
                                    tol,
                                    apart,
                                ) {
                                    Ok(inside) => inside,
                                    Err(error) => {
                                        if sample_off_face(k, self.target, *face_a, p)? {
                                            continue;
                                        }
                                        return Err(error);
                                    }
                                };
                                if inside && !sample_off_face(k, self.target, *face_a, p)? {
                                    // Not the fork's (#21749): past a corner, where other
                                    // blended edges meet edge `b` at this end, the blends take
                                    // off only what neither side of the face keeps: the sample
                                    // is in the band where it also lies on the edge's side of
                                    // the rail of the edge that meets `b` there on this face
                                    // (`inside_corner_wedge`).
                                    if let Some((_, others)) =
                                        corners_b.iter().find(|(q, _)| (e - *q).length() <= tol)
                                    {
                                        if !inside_corner_wedge(
                                            k,
                                            &CornerWedge {
                                                rails: &rails,
                                                edge_curves: &edge_curves,
                                                others,
                                                face: *face_a,
                                            },
                                            e,
                                            p,
                                            tol,
                                            apart,
                                        )? {
                                            continue;
                                        }
                                        return Ok(false);
                                    }
                                    // Not the fork's (#22798): past a free end of edge `b`
                                    // (no other blended edge meets it there), and past one
                                    // of edge `a` too, the two bands cross on the face beyond
                                    // both edges' ends, where neither blend's ball, along its
                                    // own edge, rolls on what the other takes off; the two
                                    // blends built one after the other mitre there. Noted,
                                    // and refused only once the other pairs are judged. A
                                    // sample beside edge `a`, or past an end of it that another
                                    // blended edge meets, refuses as before.
                                    let past_a = past_free_end(
                                        k,
                                        edge_curves.get(a),
                                        corner_ends.get(a).map_or(&[][..], Vec::as_slice),
                                        p,
                                        tol,
                                    );
                                    if !matches!(past_a, Ok(true)) {
                                        return Ok(false);
                                    }
                                    let pair = [edge_a, edge_b];
                                    let noted = crossing
                                        .chunks(2)
                                        .any(|c| c == pair || c == [edge_b, edge_a]);
                                    if !noted {
                                        crossing.extend(pair);
                                    }
                                }
                                continue;
                            }
                            // `e` is the closest point on `run` to `p` (`|p - e| <= |p - e_r|`)
                            // and `e_r` is the closest point on `run` to `r` (`width = |e_r - r|
                            // <= |e - r|`). If `|p - e| >= |e - r| + apart`, then
                            // `|p - e_r| >= |p - e| > |e - r| >= width`, so `|p - e_r| < width`
                            // below cannot hold.
                            if (p - e).length() >= (e - r).length() + apart {
                                continue;
                            }
                            // Not the fork's (#18823): the band's section through `r` reaches
                            // the run at `r`'s own foot there, which is `p`'s where `p` lies in
                            // the band. On a run of several edges `p`'s foot can lie on another
                            // edge of it, across the face from the band (a tube's joint), so the
                            // chord is taken to `r`'s foot. Where `r`'s foot on an edge of the
                            // run cannot be found (an evaluation fails, or the drop finds no
                            // point), the sample is classified as for its own evaluations: off
                            // the face it is dropped, on it the failure is returned. No other
                            // point stands in for that foot (#19243).
                            let run_r = run_ends.iter().map(|&(j, _)| {
                                edge_curves
                                    .get(j)
                                    .ok_or_else(|| band_defect(RUN_EDGE_GATHERED))
                            });
                            let foot_r = foot_on_run(
                                r,
                                run_r,
                                |&(curve_j, ivl_j, _), q| drop_onto_edge(k, curve_j, ivl_j, q),
                                |&(curve_j, _, _), t| curve_j.evaluate_point(k, t),
                                || sample_off_face(k, self.target, *face_a, p),
                            )?;
                            let FootOnRun::Found { point: e, .. } = foot_r else {
                                continue;
                            };
                            let mut chord = e - r;
                            let width = chord.length();
                            // Not the fork's (#16654): the rail's point nearest `p` is the
                            // band's across from `e` only where it is near the rail's point
                            // across from `e` itself; a rail run on past an end where its
                            // blend shrinks to a vertex (two tubes of one radius) comes back
                            // round the far side, and its point there spans no band.
                            let across = curve_b.drop_point(
                                k,
                                &ivl_b,
                                e,
                                None,
                                crate::math::BIG_DOUBLE,
                                None,
                                SolverOperation::Minimize,
                            )?;
                            if across.success {
                                let band =
                                    (curve_b.evaluate_point(k, across.parameter)? - e).length();
                                // A sample inside the band at `e` is within `band` of `e`, and
                                // within `band` of the rail's point across from `e`; the
                                // rail's point nearest it is no further from it than that
                                // one. So the chord from `e` to that nearest point is at most
                                // `band + band` long, by the triangle through the sample: a
                                // longer one (past the margin) is to a point of the rail's
                                // run on, not across this band.
                                if width > 2.0 * band + apart {
                                    continue;
                                }
                            }
                            if !matches!(
                                width.partial_cmp(&(2.0 * apart)),
                                Some(core::cmp::Ordering::Greater)
                            ) {
                                continue;
                            }
                            chord *= 1.0 / width;
                            // in the band: between rail and edge along the chord, and no
                            // further from the edge than the band is wide (the chord's
                            // direction alone also takes a point far off across a curved
                            // face, whose offset happens to fall inside it: #2907)
                            let from_rail = (p - r).dot(chord);
                            // Not the fork's (#18823): a rail inside the band by more than
                            // the solvers' tolerance refuses. Bands overlapping by less than
                            // `apart` (ten tolerances) are not bands that only touch: the
                            // trim of their faces leaks there, so only an overlap within the
                            // tolerance passes. A sample within `apart` of band `b`'s run is
                            // rail `a` running along it: band `a` then covers band `b` across its
                            // whole width (#20532).
                            let at_edge_b = (p - foot_p).length() <= apart;
                            if from_rail > tol
                                && (at_edge_b || from_rail < width - apart)
                                && (p - e).length() < width
                                && !sample_off_face(k, self.target, *face_a, p)?
                            {
                                let is_corner = |q: crate::math::Point3| {
                                    corner_ends
                                        .iter()
                                        .flatten()
                                        .any(|(c, _)| (q - *c).length() <= tol)
                                };
                                let reach = width + apart;
                                let near_b =
                                    run_free_ends.into_iter().flatten().any(|(q, other)| {
                                        !is_corner(q)
                                            && (foot_p - q).length() <= reach
                                            && (foot_p - other).length() > reach
                                    });
                                let near_a = near_b
                                    && matches!(
                                        near_free_end(
                                            k,
                                            edge_curves.get(a),
                                            corner_ends.get(a).map_or(&[][..], Vec::as_slice),
                                            p,
                                            tol,
                                            apart,
                                        ),
                                        Ok(true)
                                    );
                                if !near_a {
                                    return Ok(false);
                                }
                                let pair = [edge_a, edge_b];
                                if !near_ends
                                    .chunks(2)
                                    .any(|c| c == pair || c == [edge_b, edge_a])
                                {
                                    near_ends.extend(pair);
                                }
                            }
                        }
                    }
                }
            }
        }
        if !near_ends.is_empty() {
            for pair in crossing.chunks(2) {
                if !near_ends
                    .chunks(2)
                    .any(|c| c == pair || c.iter().rev().eq(pair.iter()))
                {
                    near_ends.extend_from_slice(pair);
                }
            }
            self.bands_meeting_at_free_ends = near_ends;
            return Ok(false);
        }
        self.run_ons_along_rails = run_ons;
        if crossing.is_empty() {
            return Ok(true);
        }
        self.bands_meeting_at_free_ends = crossing.clone();
        self.bands_crossing_past_ends = crossing;
        Ok(false)
    }
}

/// A sample of the band check whose foot on a band's run is an end of the band's own edge
/// ([`inside_band_past_run_end`]).
#[derive(Clone, Copy)]
struct PastRunEnd {
    /// The edge's end: the sample's foot on the run.
    end: crate::math::Point3,
    /// The edge's other end.
    other_end: crate::math::Point3,
    /// The sample.
    sample: crate::math::Point3,
    /// The point of the band's rail nearest the sample, by its parameter, inside the rail's
    /// kept part.
    on_rail: (f64, crate::math::Point3),
    /// The parameters of the ends of the rail's kept part.
    kept: [f64; 2],
}

/// The band check past an end of a band's own edge (#18563): whether the sample lies in the
/// band's run-on, the part of the band beside the rail's kept part past the edge's end. The
/// band's section at that end goes from the rail's point across from the end to the end. The
/// run-on is the rail's part from that point to the end of its kept part on the side away from
/// the edge (the side the point across from the edge's other end does not lie on). The sample
/// is in the run-on's band where its nearest point of the rail lies strictly within the
/// run-on, and it lies on the end's side of the rail in the end section's direction, further
/// than `tol` from the rail and short of that section's width by more than `apart`, as the
/// check beside the edge judges a sample. The section's direction is the end's, not the rail's
/// at the sample's nearest point: the two agree where the run-on is straight and stays on a
/// plane. A rail without a point across from either end, or a section no wider than `2 apart`,
/// takes no band there.
///
/// # Errors
/// Those of the drops onto the rail and its evaluation.
fn inside_band_past_run_end(
    k: &Kernel,
    rail: &crate::curve::curve::Curve,
    ivl: &crate::geom::extent1d::Extent1d,
    at: PastRunEnd,
    tol: f64,
    apart: f64,
) -> Result<bool> {
    use crate::geom::global_solver::SolverOperation;
    let PastRunEnd {
        end,
        other_end,
        sample,
        on_rail: (t, r),
        kept: [t0, t1],
    } = at;
    let drop = |q| {
        rail.drop_point(
            k,
            ivl,
            q,
            None,
            crate::math::BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )
    };
    let across = drop(end)?;
    let across_other = drop(other_end)?;
    if !across.success || !across_other.success {
        return Ok(false);
    }
    let across_pt = rail.evaluate_point(k, across.parameter)?;
    // the run-on: from the point across from the end to the kept end on the side away from
    // the point across from the edge's other end. Because the caller classifies any foot
    // within `tol` of `end` as `at_run_end` (skipping the interior band test), a sample right
    // on the end section — or up to `tol` on its interior side (e.g. a round equal to an
    // adjacent chamfer, SolidCraft #35578) — lands at or within `tol` of `across_pt` while
    // `across` still lies strictly inside the kept rail `(t0, t1)`.
    let on_run_on = if across_other.parameter <= across.parameter {
        t >= across.parameter && t < t1
    } else {
        t > t0 && t <= across.parameter
    };
    let on_end_section =
        t0 < across.parameter && across.parameter < t1 && (r - across_pt).length() <= tol;
    if !(on_run_on || on_end_section) {
        return Ok(false);
    }
    let section = end - across_pt;
    let width = section.length();
    if !matches!(
        width.partial_cmp(&(2.0 * apart)),
        Some(core::cmp::Ordering::Greater)
    ) {
        return Ok(false);
    }
    let from_rail = (sample - r).dot(section * (1.0 / width));
    Ok(from_rail > tol && from_rail < width - apart && (sample - r).length() < width)
}

/// Whether `p`'s foot on an edge (`edge`: its curve, its interval and the ends of its curve)
/// is an end of the edge that no other blended edge meets (`corners`: the edge's ends that
/// other blended edges share, the band check's `corner_ends`), within `tol`: `p` lies past a
/// free end of the edge (#22798). A closed edge (both ends one point) has no end, and an edge
/// not gathered none either.
///
/// # Errors
/// Those of the drop onto the edge and its evaluation.
fn past_free_end(
    k: &Kernel,
    edge: Option<&(
        crate::curve::curve::Curve,
        crate::geom::extent1d::Extent1d,
        [crate::math::Point3; 2],
    )>,
    corners: &[(crate::math::Point3, Vec<usize>)],
    p: crate::math::Point3,
    tol: f64,
) -> Result<bool> {
    let Some((curve, ivl, [q0, q1])) = edge else {
        return Ok(false);
    };
    if (*q0 - *q1).length() <= tol {
        return Ok(false);
    }
    let dropped = drop_onto_edge(k, curve, ivl, p)?;
    if !dropped.success {
        return Ok(false);
    }
    let foot = curve.evaluate_point(k, dropped.parameter)?;
    let at_end = dropped.parameter <= ivl.min()
        || dropped.parameter >= ivl.max()
        || [*q0, *q1].iter().any(|&q| (foot - q).length() <= tol);
    let at_corner = corners.iter().any(|(q, _)| (foot - *q).length() <= tol);
    Ok(at_end && !at_corner)
}

/// Whether `p`'s foot on an edge (as for [`past_free_end`]) lies within `|p - foot|` (plus
/// `apart`) of an end that no other blended edge meets, and farther than that from the other end
/// (#19967).
///
/// # Errors
/// Those of the drop onto the edge and its evaluation.
fn near_free_end(
    k: &Kernel,
    edge: Option<&(
        crate::curve::curve::Curve,
        crate::geom::extent1d::Extent1d,
        [crate::math::Point3; 2],
    )>,
    corners: &[(crate::math::Point3, Vec<usize>)],
    p: crate::math::Point3,
    tol: f64,
    apart: f64,
) -> Result<bool> {
    let Some((curve, ivl, [q0, q1])) = edge else {
        return Ok(false);
    };
    if (*q0 - *q1).length() <= tol {
        return Ok(false);
    }
    let dropped = drop_onto_edge(k, curve, ivl, p)?;
    if !dropped.success {
        return Ok(false);
    }
    let foot = curve.evaluate_point(k, dropped.parameter)?;
    let reach = (p - foot).length() + apart;
    Ok([(*q0, *q1), (*q1, *q0)].into_iter().any(|(q, other)| {
        (foot - q).length() <= reach
            && (foot - other).length() > reach
            && !corners.iter().any(|(c, _)| (q - *c).length() <= tol)
    }))
}

/// The blends that meet a band's edge at a corner, as [`inside_corner_wedge`] reads them.
struct CornerWedge<'a> {
    /// Every blend's rails, with the face each rolls on and its kept interval.
    rails: &'a [SolverRails],
    /// Every blended edge's curve, its interval and the ends of the curve.
    edge_curves: &'a [(
        crate::curve::curve::Curve,
        crate::geom::extent1d::Extent1d,
        [crate::math::Point3; 2],
    )],
    /// The indices of the other blended edges at the corner.
    others: &'a [usize],
    /// The face the sample lies on.
    face: FaceId,
}

/// Whether a sample past a band's edge's end at a corner (#21749), already inside that band's
/// run-on ([`inside_band_past_run_end`]), lies in the material the corner takes off. Past a
/// corner where two edges meet on the face, each of the face's two sides keeps what lies
/// beyond its blend's rail; the blends run on past the corner to their mitre and take off what
/// neither side keeps. So the sample is inside where it also lies on the edge's side of the
/// rail of another edge at the corner with a rail on `face`, that rail run on past the corner:
/// further than `tol` from it in the direction of that band's section at `end`, however far
/// (past that edge's line too). Where no edge at the corner has a rail on `face` (a blended
/// side edge, whose blend rolls on other faces), or only a closed one, the end is judged as a
/// free one: inside.
///
/// # Errors
/// Those of the drops onto the rails and their evaluation; a drop that finds no point on a
/// rail, which a bounded curve always has, is a defect ([`band_defect`]).
fn inside_corner_wedge(
    k: &Kernel,
    wedge: &CornerWedge<'_>,
    end: crate::math::Point3,
    sample: crate::math::Point3,
    tol: f64,
    apart: f64,
) -> Result<bool> {
    use crate::geom::global_solver::SolverOperation;
    let mut on_face = false;
    for &c in wedge.others {
        let Some((_, _, [c0, c1])) = wedge.edge_curves.get(c) else {
            continue;
        };
        // a closed edge has no end at the corner to run on past
        if (*c0 - *c1).length() <= tol {
            continue;
        }
        let Some(own) = wedge.rails.get(c) else {
            continue;
        };
        for (_, rail, _) in own.iter().filter(|(f, _, _)| *f == wedge.face) {
            let ivl = rail.natural_interval();
            let drop = |q| {
                rail.drop_point(
                    k,
                    &ivl,
                    q,
                    None,
                    crate::math::BIG_DOUBLE,
                    None,
                    SolverOperation::Minimize,
                )
            };
            let across = drop(end)?;
            let on_rail = drop(sample)?;
            if !across.success || !on_rail.success {
                return Err(band_defect("a bounded curve always has a closest point"));
            }
            let section = end - rail.evaluate_point(k, across.parameter)?;
            let width = section.length();
            // a rail on the corner itself takes no band there
            if width <= 2.0 * apart {
                continue;
            }
            on_face = true;
            let r = rail.evaluate_point(k, on_rail.parameter)?;
            if (sample - r).dot(section * (1.0 / width)) > tol {
                return Ok(true);
            }
        }
    }
    Ok(!on_face)
}

/// A step of the band check that found nothing where a point always exists (a drop onto a
/// run edge that returns no point, a run without its band's edge): a reviewed
/// [`crate::error::blend::BlendFailure::Defect`], `why` saying why the point exists, since a
/// search that stops proves nothing about the geometry. Status `SM_ERR`; its origin is the
/// caller's line.
#[track_caller]
fn band_defect(why: &'static str) -> SolidError {
    defect("SmFilletExecutive::BandsClearOtherRails (fork)", why)
}

/// Why a band's run holds each edge it names: the run is built from its band's edges, whose
/// curves the check gathers before it walks the run.
const RUN_EDGE_GATHERED: &str =
    "a band's run is built from its band's edges, whose curves the check gathers first";

/// A point's foot on a band's run, as the band check finds it ([`foot_on_run`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum FootOnRun<E> {
    /// The nearest of the point's feet on the run's edges: the edge it lies on, its
    /// parameter there and the foot.
    Found {
        edge: E,
        parameter: f64,
        point: crate::math::Point3,
    },
    /// A foot could not be found on an edge of the run, and the band check's sample lies
    /// off its face: the sample is dropped.
    SampleOffFace,
}

/// The band check's search for `point`'s foot on a band's run (`run`, one entry per edge):
/// on each edge, the closest point (`drop_onto`) evaluated at its parameter (`evaluate`),
/// and the nearest of those.
///
/// Where a foot cannot be found on an edge (a missing edge, a drop or an evaluation that
/// fails, or a drop that finds no point), nothing stands in for it, neither another edge's
/// foot nor another point (#19243). The sample is classified as for its other evaluations
/// (`off_face`): off its face it is dropped ([`FootOnRun::SampleOffFace`]), on it the failure
/// is returned. A drop that finds no point, and a run without edges, are a
/// [`band_defect`]: a bounded curve always has a closest point, and the run
/// always holds its band's edge.
///
/// # Errors
/// Those of `run`, `drop_onto`, `evaluate` and `off_face`, for a sample on its face.
fn foot_on_run<E>(
    point: crate::math::Point3,
    run: impl IntoIterator<Item = Result<E>>,
    mut drop_onto: impl FnMut(&E, crate::math::Point3) -> Result<crate::curve::curve::p6::DroppedPoint>,
    mut evaluate: impl FnMut(&E, f64) -> Result<crate::math::Point3>,
    off_face: impl FnOnce() -> Result<bool>,
) -> Result<FootOnRun<E>> {
    let mut nearest: Option<(f64, E, f64, crate::math::Point3)> = None;
    for edge in run {
        let foot_on_edge = || -> Result<(E, f64, crate::math::Point3)> {
            let edge = edge?;
            let on = drop_onto(&edge, point)?;
            if !on.success {
                return Err(band_defect("a bounded curve always has a closest point"));
            }
            let q = evaluate(&edge, on.parameter)?;
            Ok((edge, on.parameter, q))
        };
        match foot_on_edge() {
            Ok((edge, parameter, q)) => {
                let dist = (point - q).length();
                if nearest.as_ref().is_none_or(|&(best, ..)| dist < best) {
                    nearest = Some((dist, edge, parameter, q));
                }
            }
            Err(error) => {
                if off_face()? {
                    return Ok(FootOnRun::SampleOffFace);
                }
                return Err(error);
            }
        }
    }
    match nearest {
        Some((_, edge, parameter, point)) => Ok(FootOnRun::Found {
            edge,
            parameter,
            point,
        }),
        None => Err(band_defect("a band's run always holds its band's edge")),
    }
}

/// The closest point to `point` of a band run's edge curve over `interval` (the band check's
/// drop).
fn drop_onto_edge(
    k: &Kernel,
    curve: &crate::curve::curve::Curve,
    interval: &crate::geom::extent1d::Extent1d,
    point: crate::math::Point3,
) -> Result<crate::curve::curve::p6::DroppedPoint> {
    curve.drop_point(
        k,
        interval,
        point,
        None,
        crate::math::BIG_DOUBLE,
        None,
        crate::geom::global_solver::SolverOperation::Minimize,
    )
}

/// Whether `p` lies off `face` (the band check's classification of a sample).
fn sample_off_face(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    p: crate::math::Point3,
) -> Result<bool> {
    use crate::intersect::point_class::{PointClassType, PointClassification};
    let face_tol =
        crate::geom::tol::zone_tol3d(k, crate::topology::face::p2::tolerance(target, face)?);
    let mut on = PointClassification::<EntityRef>::new(face_tol);
    crate::query::face::p1::point_3d_classify(
        k,
        target,
        face,
        p,
        face_tol,
        true,
        &mut on,
        crate::query::face::p1::Point3dClassifyOptions::default(),
    )?;
    Ok(on.point_class() == PointClassType::Unknown)
}

/// The box of a curve's control polygon when that holds the whole curve for certain: a
/// B-spline or line whose points are finite and whose weights, if rational, are positive
/// (the convex hull property). Any other curve has none.
fn control_hull_box(curve: &crate::curve::curve::Curve) -> Option<Extent3d> {
    use crate::curve::curve::CurveKind;
    let (points, weights) = match curve.kind() {
        CurveKind::BSpline(c) => c.control_polygon().ok()?,
        CurveKind::Line(l) => l.base_with_nurb().ok()?.control_polygon().ok()?,
        _ => return None,
    };
    hull_of(&points, &weights)
}

/// The band check's box of a curve: [`control_hull_box`]'s, and for an ellipse (a hole's
/// rim, #13611) the box of its rational B-spline's control polygon, which holds it as a
/// B-spline's does.
fn band_hull_box(k: &Kernel, curve: &crate::curve::curve::Curve) -> Option<Extent3d> {
    use crate::curve::curve::CurveKind;
    if !matches!(curve.kind(), CurveKind::Ellipse(_)) {
        return control_hull_box(curve);
    }
    let (points, weights) = curve.bspline_part(k).ok()??.control_polygon().ok()?;
    hull_of(&points, &weights)
}

/// Outward-rounded upper bound on `|A - B|` given approximations `(a, b)` with per-coordinate
/// error bounds `(ea, eb)` (`|A - a| <= sqrt(3) * ea < 2 * ea`), using Higham's `gamma` and
/// `next_up` in the pair's own frame (`docs/definitions-and-certificates.md` §7).
fn distance_upper(a: crate::math::Point3, b: crate::math::Point3, ea: f64, eb: f64) -> Option<f64> {
    use crate::geom::certified::{distance, gamma, next_up, UNDERFLOW_ROOT};
    if !(a.x.is_finite()
        && a.y.is_finite()
        && a.z.is_finite()
        && b.x.is_finite()
        && b.y.is_finite()
        && b.z.is_finite()
        && ea.is_finite()
        && eb.is_finite()
        && ea >= 0.0
        && eb >= 0.0)
    {
        return None;
    }
    let d = distance(a, b);
    // `distance` rounds at most 5 times (`gamma(5) * |a - b| + UNDERFLOW_ROOT`); `gamma(6)`
    // covers the `gamma(5) / (1 - gamma(5))` amplification of using `d.value` plus the
    // multiplication's own rounding.
    let d_err = next_up(next_up(gamma(6) * d.value) + UNDERFLOW_ROOT);
    let pt_err = next_up(2.0 * ea + 2.0 * eb);
    let hi = next_up(d.value + next_up(d_err + pt_err));
    hi.is_finite().then_some(hi)
}

/// Certified outward-rounded box of the control hull of `curve` over `interval` using
/// [`Curve::piece_hull_points`](crate::curve::curve::Curve::piece_hull_points) (exact de Boor
/// split + derived `piece_slack` coordinate error bounds for lines, B-splines, and conics).
fn piece_hull_box(
    curve: &crate::curve::curve::Curve,
    interval: &crate::geom::extent1d::Extent1d,
) -> Option<Extent3d> {
    use crate::geom::certified::{next_down, next_up};
    let hull = curve.piece_hull_points(interval)?;
    let mut it = hull.into_iter();
    let (first, first_err) = it.next()?;
    if !(first.x.is_finite()
        && first.y.is_finite()
        && first.z.is_finite()
        && first_err.is_finite()
        && first_err >= 0.0)
    {
        return None;
    }
    let mut min_x = next_down(first.x - first_err);
    let mut min_y = next_down(first.y - first_err);
    let mut min_z = next_down(first.z - first_err);
    let mut max_x = next_up(first.x + first_err);
    let mut max_y = next_up(first.y + first_err);
    let mut max_z = next_up(first.z + first_err);
    for (p, err) in it {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && err.is_finite() && err >= 0.0)
        {
            return None;
        }
        min_x = min_x.min(next_down(p.x - err));
        min_y = min_y.min(next_down(p.y - err));
        min_z = min_z.min(next_down(p.z - err));
        max_x = max_x.max(next_up(p.x + err));
        max_y = max_y.max(next_up(p.y + err));
        max_z = max_z.max(next_up(p.z + err));
    }
    if !(min_x.is_finite()
        && min_y.is_finite()
        && min_z.is_finite()
        && max_x.is_finite()
        && max_y.is_finite()
        && max_z.is_finite())
    {
        return None;
    }
    let mut bx = Extent3d::from_point(crate::math::Point3::new(min_x, min_y, min_z));
    bx.add_point(crate::math::Point3::new(max_x, max_y, max_z));
    Some(bx)
}

/// Guaranteed downward-rounded lower bound on the Euclidean distance between two axis-aligned
/// bounding boxes `a` and `b` (`docs/definitions-and-certificates.md` §7).
fn aabb_distance_lower(a: &Extent3d, b: &Extent3d) -> f64 {
    use crate::geom::certified::next_down;
    let axis_gap = |a_min: f64, a_max: f64, b_min: f64, b_max: f64| -> f64 {
        if a_max < b_min {
            next_down(b_min - a_max).max(0.0)
        } else if b_max < a_min {
            next_down(a_min - b_max).max(0.0)
        } else {
            0.0
        }
    };
    let dx = axis_gap(a.min.x, a.max.x, b.min.x, b.max.x);
    let dy = axis_gap(a.min.y, a.max.y, b.min.y, b.max.y);
    let dz = axis_gap(a.min.z, a.max.z, b.min.z, b.max.z);
    let sq = |v: f64| next_down(v * v).max(0.0);
    let sum_sq = next_down(next_down(sq(dx) + sq(dy)) + sq(dz)).max(0.0);
    if sum_sq == 0.0 {
        0.0
    } else {
        next_down(sum_sq.sqrt()).max(0.0)
    }
}

/// Guaranteed downward-rounded lower bound on the Euclidean distance from `a` to point `p`.
fn aabb_point_distance_lower(a: &Extent3d, p: crate::math::Point3) -> f64 {
    aabb_distance_lower(a, &Extent3d::from_point(p))
}

/// Whether `curve` is an exact mathematical straight line segment (a convex set):
/// either `CurveKind::Line` or a degree-1 B-spline with 2 finite positive-weight control points.
fn is_exact_line_segment(curve: &crate::curve::curve::Curve) -> bool {
    use crate::curve::curve::CurveKind;
    match curve.kind() {
        CurveKind::Line(_) => true,
        CurveKind::BSpline(c) => {
            if c.degree().ok() != Some(1) {
                return false;
            }
            let Ok((pts, wts)) = c.control_polygon() else {
                return false;
            };
            pts.len() == 2
                && wts.iter().all(|w| *w > 0.0 && w.is_finite())
                && pts
                    .iter()
                    .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        }
        _ => false,
    }
}

/// Guaranteed outward-rounded band reach bounds `(rail_reach, [w_end0, w_end1])` for `rail`
/// alongside `edge`:
/// - `rail_reach = sqrt(2) * w_rail` bounds `|p - r|` for any sample `p` inside the band
///   beside `run` (`0 < (p - r)·chord < width` and `|p - e| < width` imply
///   `|p - r| < sqrt(2) * width`).
/// - `w_end[i]` bounds `dist(edge_ends[i], rail(kept))`, bounding `|p - edge_ends[i]|` for any
///   sample `p` inside the band past an open end of `edge`.
///
/// Uses the certified de Boor piece hull of `rail` over `active_ivl` against certified samples
/// on `edge`, plus certified samples of `rail` over `kept` against `edge`'s endpoints, with
/// every rounding accounted for via `nurbs::math::gamma` and `next_up` in the rail/edge pair's
/// own frame (`docs/definitions-and-certificates.md` §7).
fn band_reach_bound(
    k: &Kernel,
    rail: &crate::curve::curve::Curve,
    active_ivl: &crate::geom::extent1d::Extent1d,
    kept: &crate::geom::extent1d::Extent1d,
    edge: &crate::curve::curve::Curve,
    edge_ivl: &crate::geom::extent1d::Extent1d,
    edge_ends: [crate::math::Point3; 2],
) -> Option<(f64, [f64; 2])> {
    const RAIL_SUBDIV: usize = 32;
    const EDGE_SAMPLES: usize = 32;
    const RAIL_SAMPLES: usize = 16;
    let mut hull = rail.piece_hull_points(active_ivl)?;
    let deg = rail.degree().ok()?.max(1);
    if hull.is_empty()
        || hull.iter().any(|(p, e)| {
            !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && e.is_finite() && *e >= 0.0)
        })
    {
        return None;
    }
    let straight_edge = is_exact_line_segment(edge);
    // If the rail is a straight line segment beside a curved edge, subdivide it into
    // certified linear sub-segments along `active_ivl` so a single long chord does not
    // force a huge half-length distance to one midpoint edge witness.
    if !straight_edge && is_exact_line_segment(rail) && hull.len() == 2 {
        let mut subdiv = Vec::new();
        for idx in 0..=RAIL_SUBDIV {
            let t = active_ivl.evaluate(idx as f64 / RAIL_SUBDIV as f64);
            let p = rail.evaluate_point(k, t).ok()?;
            let err = rail.point_error_bound(t)?;
            if !(p.x.is_finite()
                && p.y.is_finite()
                && p.z.is_finite()
                && err.is_finite()
                && err >= 0.0)
            {
                return None;
            }
            subdiv.push((p, err));
        }
        hull = subdiv;
    }
    // 1. Guaranteed outward upper bound W_rail on max_{r in rail(active_ivl)} dist(r, edge):
    //    - When `edge` is an exact straight segment (convex set), `x -> dist(x, edge)` is
    //      convex on R^3, so every hull point `p` may pick its own nearest witness `q` on `edge`.
    //    - For a curved `edge`, every span of the split piece lies in the convex hull of
    //      `deg + 1` consecutive control points, and `x -> |x - Q|` is convex for any single
    //      exact witness point `Q` on `edge`.
    let mut e_pts = [(crate::math::Point3::new(0.0, 0.0, 0.0), 0.0_f64); EDGE_SAMPLES + 1];
    for (idx, slot) in e_pts.iter_mut().enumerate() {
        let t = edge_ivl.evaluate(idx as f64 / EDGE_SAMPLES as f64);
        let q = edge.evaluate_point(k, t).ok()?;
        let q_err = edge.point_error_bound(t)?;
        if !(q.x.is_finite()
            && q.y.is_finite()
            && q.z.is_finite()
            && q_err.is_finite()
            && q_err >= 0.0)
        {
            return None;
        }
        *slot = (q, q_err);
    }
    let &(first_q, first_q_err) = e_pts.first()?;
    let mut w_rail = 0.0_f64;
    if straight_edge {
        for &(p, p_err) in &hull {
            let mut best_q = first_q;
            let mut best_q_err = first_q_err;
            let mut best_d2 = (p - best_q).length_squared();
            for &(q, q_err) in e_pts.iter().skip(1) {
                let d2 = (p - q).length_squared();
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_q = q;
                    best_q_err = q_err;
                }
            }
            let d = distance_upper(p, best_q, p_err, best_q_err)?;
            if d > w_rail {
                w_rail = d;
            }
        }
    } else {
        let span_len = (deg + 1).min(hull.len());
        let inv = 1.0 / f64::from(u32::try_from(span_len).ok()?);
        for start in 0..=hull.len().saturating_sub(span_len) {
            let Some(win) = hull.get(start..start + span_len) else {
                continue;
            };
            let mut cx = 0.0;
            let mut cy = 0.0;
            let mut cz = 0.0;
            for (p, _) in win {
                cx += p.x;
                cy += p.y;
                cz += p.z;
            }
            let center = crate::math::Point3::new(cx * inv, cy * inv, cz * inv);
            let mut best_q = first_q;
            let mut best_q_err = first_q_err;
            let mut best_d2 = (center - best_q).length_squared();
            for &(q, q_err) in e_pts.iter().skip(1) {
                let d2 = (center - q).length_squared();
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_q = q;
                    best_q_err = q_err;
                }
            }
            for &(p, p_err) in win {
                let d = distance_upper(p, best_q, p_err, best_q_err)?;
                if d > w_rail {
                    w_rail = d;
                }
            }
        }
    }
    // 2. Guaranteed outward upper bound W_edge on max_{end in edge_ends} dist(end, rail(kept)):
    //    for any sampled point r on `rail(kept)` with error bound r_err,
    //    dist(end, rail) <= |end - R_true| <= distance_upper(end, r, 0, r_err).
    let mut w_end = [f64::INFINITY; 2];
    for idx in 0..=RAIL_SAMPLES {
        let t = kept.evaluate(idx as f64 / RAIL_SAMPLES as f64);
        let r = rail.evaluate_point(k, t).ok()?;
        let r_err = rail.point_error_bound(t)?;
        if !(r.x.is_finite()
            && r.y.is_finite()
            && r.z.is_finite()
            && r_err.is_finite()
            && r_err >= 0.0)
        {
            return None;
        }
        for (slot, &end) in w_end.iter_mut().zip(&edge_ends) {
            let d = distance_upper(end, r, 0.0, r_err)?;
            if d < *slot {
                *slot = d;
            }
        }
    }
    let sqrt2_hi = crate::geom::certified::next_up(std::f64::consts::SQRT_2);
    let rail_reach = crate::geom::certified::next_up(sqrt2_hi * w_rail);
    (rail_reach.is_finite() && w_end[0].is_finite() && w_end[1].is_finite())
        .then_some((rail_reach, w_end))
}

/// The box of control points `points` with `weights`, widened by rational division rounding
/// when rational: `None` where a weight is not positive or a point not finite.
fn hull_of(points: &[crate::math::Point3], weights: &[f64]) -> Option<Extent3d> {
    use crate::geom::certified::{gamma, next_down, next_up};
    if weights.iter().any(|w| !(*w > 0.0 && w.is_finite())) {
        return None;
    }
    let rational = !weights.is_empty();
    let mut it = points.iter();
    let first = *it.next()?;
    let mut hull = Extent3d::from_point(first);
    for &p in std::iter::once(&first).chain(it) {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return None;
        }
        if rational {
            let e = next_up(gamma(2) * p.x.abs().max(p.y.abs()).max(p.z.abs()));
            hull.add_point(crate::math::Point3::new(
                next_down(p.x - e),
                next_down(p.y - e),
                next_down(p.z - e),
            ));
            hull.add_point(crate::math::Point3::new(
                next_up(p.x + e),
                next_up(p.y + e),
                next_up(p.z + e),
            ));
        } else {
            hull.add_point(p);
        }
    }
    Some(hull)
}

/// The band check's box of an edge: a box holding the part of `curve` over the edge's
/// `interval`, for the curves [`band_hull_box`] bounds: the box of the control points of the spans that part covers
/// ([`crate::curve::curve::Curve::calculate_bounding_box`]). Those control points hold the
/// curve over those spans (the convex hull property, span by span), so the box is a
/// guaranteed bound as [`control_hull_box`]'s is. It is the box of an edge's own part of a
/// longer curve: the edges a loft leaves on one curve of many spans, each on its span, are
/// boxed round that span, not round the whole curve (#22590, where every one of 426 rim
/// edges had the 538 mm box of the whole rim and no pair was pruned). `None` where
/// [`band_hull_box`] gives none, or the box cannot be computed: that edge is not pruned.
fn edge_hull_box(
    k: &Kernel,
    curve: &crate::curve::curve::Curve,
    interval: &crate::geom::extent1d::Extent1d,
) -> Option<Extent3d> {
    band_hull_box(k, curve)?;
    let req = crate::nurbs::b_spline_curve::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let bx = curve
        .calculate_bounding_box(k, interval, req, false)
        .ok()?
        .normal?;
    let finite = (0..3).all(|i| bx.min_at(i).is_finite() && bx.max_at(i).is_finite());
    (bx.is_defined() && finite).then_some(bx)
}

impl SolverLoadingAccess<FilletObject> for SessionObjects<'_> {
    fn load_solver_base_mut(&mut self, solver: FilletObject) -> Result<&mut FilletSolver> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        Ok(self.solver_mut(id)?.base_mut())
    }
    fn load_solver_has_surface(&self, solver: FilletObject, rail: usize) -> Result<bool> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let base = self.solver(id)?.base();
        if let Some(geom) = base.fg_for_surfaces {
            Ok(self
                .pseudo
                .geom(geom)?
                .offset_surface(rail, Some(base))?
                .is_some())
        } else {
            Ok(base.surface(rail)?.is_some())
        }
    }
    fn load_edge_g1_knots(&mut self, k: &Kernel, edge: FilletObject) -> Result<Vec<f64>> {
        const LOADER: &str = "SmFilletExecutive::LoadFilletSolver";
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
            return Err(invalid("solver edge is not in the target"));
        };
        let curve = self
            .target
            .edge(id)?
            .curve
            .as_ref()
            .ok_or_else(|| edge_without_curve(LOADER, id))?;
        let knots = curve.knots(k, None)?.0;
        if let std::collections::btree_map::Entry::Vacant(entry) = self.edge_caches.entry(id) {
            // the cache is the edge curve's own: its tolerance is the edge's
            let cache = crate::curve::curve::p5::make_curve_cache_with_zone_tol(
                k,
                curve,
                Some(FilletObject::Curve(FilletBody::Target, id)),
                Some(crate::topology::edge::tolerance(self.target, id)?),
            )
            .map_err(|error| {
                if error.is_unported_or_cancelled() {
                    error
                } else {
                    crate::error::Failure::new(
                        LOADER,
                        crate::error::blend::BlendFailure::Solver(
                            crate::error::blend::SolverFailure::EdgeCurveCacheNotBuilt { edge: id },
                        ),
                    )
                    .caused_by(error)
                    .into_error()
                }
            })?;
            entry.insert(cache);
        }
        self.edge_caches
            .get(&id)
            .ok_or_else(|| invalid("curve cache not retained"))?
            .continuities()
            .iter()
            .enumerate()
            .filter(|(_, continuity)| **continuity == ContinuityType::G1)
            .map(|(index, _)| {
                knots
                    .get(index)
                    .copied()
                    .ok_or_else(|| invalid("curve knot/cache count mismatch"))
            })
            .collect()
    }
    fn load_solver_edgeuse(
        &self,
        solver: FilletObject,
        rail: usize,
    ) -> Result<Option<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        Ok(self
            .solver(id)?
            .base()
            .edgeuse(rail)?
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(id))))
    }
    fn load_edgeuse_edge(&self, edgeuse: FilletObject) -> Result<Option<FilletObject>> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(id)) = edgeuse else {
            return Err(invalid("edge use is not in the target"));
        };
        Ok(self
            .target
            .edgeuse(id)?
            .edge
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id))))
    }
    fn load_edgeuse_vertex(&self, edgeuse: FilletObject) -> Result<Option<FilletObject>> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(id)) = edgeuse else {
            return Err(invalid("edge use is not in the target"));
        };
        let vertexuse = self
            .target
            .edgeuse(id)?
            .vertexuse
            .ok_or_else(|| invalid("edge use has no vertex use"))?;
        Ok(self
            .target
            .vertexuse(vertexuse)?
            .vertex
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(id))))
    }
}

impl SessionObjects<'_> {
    /// Not upstream: from the first solver of a concave knife edge on, this session reads knife
    /// edges by how their faces curve ([`crate::blend::fillet_solver::p5::concave_cusp`]). A session
    /// that blends none reads them as before, also where one ends at the end of an edge it blends.
    fn blend_cusp(&mut self, k: &Kernel, edgeuse: EdgeuseId, tan_tol_rad: f64) -> Result<()> {
        if self.cusps.is_none() {
            if let Some(edge) = crate::topology::edgeuse::p1::edge(self.target, edgeuse)? {
                let concave = crate::blend::fillet_solver::p5::concave_cusp;
                self.cusps = concave(k, self.target, edge, tan_tol_rad)?;
            }
        }
        Ok(())
    }
    fn allocate_generator(&mut self, generator: FilletSurfaceGenerator) -> Result<FilletObject> {
        let id =
            u32::try_from(self.generators.len()).map_err(|_| invalid("too many generators"))?;
        self.generators.push(generator);
        Ok(FilletObject::Generator(id))
    }
    #[allow(clippy::too_many_arguments)] // the native constructor's parameters
    fn allocate_constant_radius_solver(
        &mut self,
        k: &Kernel,
        edgeuse: EdgeuseId,
        radius: f64,
        approx_tol: f64,
        ang_tol_rad: f64,
        tan_tol_rad: f64,
        second_radius: Option<f64>,
    ) -> Result<FilletSolverId> {
        let id = FilletSolverId(
            u32::try_from(self.solvers.len()).map_err(|_| invalid("too many solvers"))?,
        );
        self.blend_cusp(k, edgeuse, tan_tol_rad)?;
        // Reserve the identity before construction writes a geometry pointing at it;
        // a later constructor failure must not let another solver reuse that id.
        self.solvers.push(None);
        let mut solver = constant_radius_from_edgeuse(
            k,
            self.target,
            &mut self.pseudo,
            id,
            approx_tol,
            ang_tol_rad,
            tan_tol_rad,
            radius,
            edgeuse,
            second_radius,
        )?;
        // `new SmConstantRadiusFS(..)`: the plain solver, not the assisted one
        solver.plain = true;
        *self
            .solvers
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("lost solver slot"))? =
            Some(SolverObject::ConstantRadius(Box::new(solver)));
        Ok(id)
    }
    #[allow(clippy::too_many_arguments)] // the native constructor's parameters
    fn allocate_constant_distance_solver(
        &mut self,
        k: &Kernel,
        edgeuse: EdgeuseId,
        distance: f64,
        approx_tol: f64,
        ang_tol_rad: f64,
        tan_tol_rad: f64,
    ) -> Result<FilletSolverId> {
        let id = FilletSolverId(
            u32::try_from(self.solvers.len()).map_err(|_| invalid("too many solvers"))?,
        );
        self.blend_cusp(k, edgeuse, tan_tol_rad)?;
        // As for the constant-radius solver: reserve the identity first.
        self.solvers.push(None);
        let solver = ConstantDistanceFs::from_edgeuse(
            k,
            self.target,
            &mut self.pseudo,
            id,
            approx_tol,
            ang_tol_rad,
            tan_tol_rad,
            distance,
            edgeuse,
        )?;
        *self
            .solvers
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("lost solver slot"))? =
            Some(SolverObject::ConstantDistance(Box::new(solver)));
        Ok(id)
    }
    fn allocate_law(&mut self, law: FilletLaw) -> Result<FilletObject> {
        let id = u32::try_from(self.laws.len()).map_err(|_| invalid("too many laws"))?;
        self.laws.push(law);
        Ok(FilletObject::Law(id))
    }
    #[allow(clippy::too_many_arguments)] // the native constructor's parameters
    fn allocate_variable_radius_solver(
        &mut self,
        k: &Kernel,
        edgeuse: EdgeuseId,
        radius: f64,
        approx_tol: f64,
        ang_tol_rad: f64,
        tan_tol_rad: f64,
        law: FilletObject,
        reverse: bool,
        ratio: Option<OffsetRatio>,
    ) -> Result<FilletSolverId> {
        let FilletObject::Law(law) = law else {
            return Err(invalid("object is not a law"));
        };
        let law = self
            .laws
            .get(law as usize)
            .cloned()
            .ok_or_else(|| invalid("law is not live"))?;
        let id = FilletSolverId(
            u32::try_from(self.solvers.len()).map_err(|_| invalid("too many solvers"))?,
        );
        self.blend_cusp(k, edgeuse, tan_tol_rad)?;
        // As for the constant-radius solver: reserve the identity first.
        self.solvers.push(None);
        let mut solver = VariableRadiusFs::from_edgeuse(
            k,
            self.target,
            &mut self.pseudo,
            id,
            approx_tol,
            ang_tol_rad,
            tan_tol_rad,
            radius,
            edgeuse,
            law,
            reverse,
        )?;
        // not upstream: the trace runs on past the edge no further than the round can use
        solver.cap_run_on(k)?;
        solver.ratio = ratio;
        *self
            .solvers
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("lost solver slot"))? =
            Some(SolverObject::VariableRadius(Box::new(solver)));
        Ok(id)
    }
    fn assign_generator(&mut self, solver: FilletSolverId, generator: FilletObject) -> Result<()> {
        let FilletObject::Generator(id) = generator else {
            return Err(invalid("object is not a generator"));
        };
        let generator = *self
            .generators
            .get(id as usize)
            .ok_or_else(|| invalid("generator is not live"))?;
        self.solver_mut(solver)?.base_mut().fsg = Some(generator);
        Ok(())
    }
}

impl FilletParametersAccess<FilletObject> for SessionObjects<'_> {
    fn parameters_tolerance(&self, k: &Kernel, brep: FilletObject, approx: bool) -> Result<f64> {
        let body = match brep {
            FilletObject::Body(FilletBody::Target) => &*self.target,
            FilletObject::Body(FilletBody::Pseudo) => self.pseudo.brep(),
            _ => return Err(invalid("object is not a session body")),
        };
        Ok(if approx {
            crate::geom::tol::approx_tol3d(k, 0.5 * body.tolerance())
        } else {
            body.tolerance()
        })
    }
    fn parameters_new_generator(
        &mut self,
        _k: &mut Kernel,
        generator: FilletSurfaceGenerator,
    ) -> Result<FilletObject> {
        self.allocate_generator(generator)
    }
    fn parameters_blend_edgeuse(
        &mut self,
        k: &mut Kernel,
        edge: FilletObject,
    ) -> Result<Option<FilletObject>> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
            return Err(invalid("edge is not in the target"));
        };
        Ok(crate::topology::edge::blend_edgeuse(k, self.target, id)?
            .map(|id| FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(id))))
    }
    fn parameters_edge_tolerance(&mut self, k: &Kernel, edge: FilletObject) -> Result<f64> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
            return Err(invalid("edge is not in the target"));
        };
        // not upstream: the fit tolerance (the edge tolerance unless that only covers the
        // edge's edge/face gap)
        crate::topology::edgeuse::p3::fit_tolerance(k, self.target, id)
    }
    fn parameters_edge_gap(&mut self, k: &Kernel, edge: FilletObject) -> Result<f64> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
            return Err(invalid("edge is not in the target"));
        };
        let mut gap = None::<f64>;
        // The gap only decides a tolerance at the B-rep's scale: a face that is a blend by its
        // definition is measured on its certified net wherever the net's bound is far inside
        // that (a reopened round's definition is otherwise evaluated at every sample, as no
        // scope is open yet).
        let _scope =
            crate::surface::procedural_blend::NetScope::within(k, 0.1 * self.target.tolerance());
        for eu in self.target.edge(id)?.edgeuses.clone() {
            let measured =
                crate::topology::edgeuse::p1::max_edge_face_gap(k, self.target, eu, false)?;
            if let Some(g) = measured.filter(|g| g.gap_3d >= 0.0) {
                gap = Some(gap.map_or(g.gap_3d, |m| m.max(g.gap_3d)));
            }
        }
        match gap {
            Some(gap) => Ok(gap),
            None => crate::topology::edge::tolerance(self.target, id),
        }
    }
    fn parameters_new_solver(
        &mut self,
        k: &mut Kernel,
        spec: &SolverSpec<'_, FilletObject>,
    ) -> Result<FilletObject> {
        let target_edgeuse = |edgeuse| match edgeuse {
            FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse)) => Ok(edgeuse),
            _ => Err(invalid("solver edge use is not in the target")),
        };
        match *spec {
            SolverSpec::ConstantRadius {
                approx_tol,
                ang_tol_rad,
                tan_tol_rad,
                radius,
                edgeuse,
                second_radius,
            } => self.allocate_constant_radius_solver(
                k,
                target_edgeuse(edgeuse)?,
                radius,
                approx_tol,
                ang_tol_rad,
                tan_tol_rad,
                second_radius,
            ),
            SolverSpec::ConstantDistance {
                approx_tol,
                ang_tol_rad,
                tan_tol_rad,
                radius,
                edgeuse,
            } => self.allocate_constant_distance_solver(
                k,
                target_edgeuse(edgeuse)?,
                radius,
                approx_tol,
                ang_tol_rad,
                tan_tol_rad,
            ),
            SolverSpec::VariableRadius {
                approx_tol,
                ang_tol_rad,
                tan_tol_rad,
                radius,
                edgeuse,
                law,
                reverse,
            } => self.allocate_variable_radius_solver(
                k,
                target_edgeuse(edgeuse)?,
                radius,
                approx_tol,
                ang_tol_rad,
                tan_tol_rad,
                law,
                reverse,
                None,
            ),
            SolverSpec::SurfaceSurface { .. } => Err(invalid(
                "this session constructor supports edge-use solvers only",
            )),
        }
        .map(FilletObject::Solver)
    }
    fn parameters_set_generator(
        &mut self,
        solver: FilletObject,
        generator: FilletObject,
    ) -> Result<()> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        self.assign_generator(id, generator)
    }
    fn parameters_edge_is_live(&self, brep: FilletObject, edge: FilletObject) -> Result<bool> {
        let (which, body) = match brep {
            FilletObject::Body(FilletBody::Target) => (FilletBody::Target, &*self.target),
            FilletObject::Body(FilletBody::Pseudo) => (FilletBody::Pseudo, self.pseudo.brep()),
            _ => return Err(invalid("object is not a session body")),
        };
        // (an edge of another body, or not an edge, is not on this body's edge list)
        let FilletObject::Topology(owner, EntityRef::Edge(id)) = edge else {
            return Ok(false);
        };
        Ok(owner == which
            && crate::topology::brep::p1::is_live_topology_member(body, Some(EntityRef::Edge(id))))
    }
    fn parameters_split_blended_vertex_fans(
        &mut self,
        _k: &Kernel,
        brep: FilletObject,
        edges: &[FilletObject],
    ) -> Result<Vec<crate::math::Point3>> {
        // SplitBlendedVertexFans (the fork's, tangency-labs/smlib@e418750): the target only
        let FilletObject::Body(FilletBody::Target) = brep else {
            return Err(invalid("fan split outside the target"));
        };
        let mut done = BTreeSet::new();
        let mut points = Vec::new();
        for &edge in edges {
            let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
                return Err(invalid("edge is not in the target"));
            };
            let (start, end) = crate::topology::vertex::edge_vertex_pair(self.target, id)?;
            for v in [start, end] {
                let v = v.ok_or_else(|| {
                    SolidError::blend_solver(
                        OP,
                        crate::error::blend::SolverFailure::EdgeWithoutVertex { edge: id },
                    )
                })?;
                if !done.insert(v) {
                    continue;
                }
                let made =
                    crate::topology::brep::vertex_fans::split_vertex_by_fans(self.target, v)?;
                if !made.is_empty() {
                    points.push(crate::topology::vertex::point(self.target, v)?);
                }
                done.extend(made);
            }
        }
        Ok(points)
    }
    fn parameters_runs_on_across_seams(
        &mut self,
        k: &Kernel,
        edges: &[FilletObject],
        ang_tol_deg: f64,
    ) -> Result<Vec<RunOn<FilletObject>>> {
        let mut ids = Vec::new();
        for &edge in edges {
            match edge {
                FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) => ids.push(id),
                _ => return Err(invalid("edge is not in the target")),
            }
        }
        let run_ons = runs_on_across_seams(k, self.target, &ids, ang_tol_deg)?;
        if !self.edge_turns.is_empty() {
            let mut added = Vec::new();
            let mut last_for_source: Option<(
                usize,
                EdgeId,
                crate::blend::blend_corner::TurnChoice,
                u32,
            )> = None;
            for run_on in &run_ons {
                if self.edge_turns.iter().any(|&(e, _, _, _)| e == run_on.edge) {
                    continue;
                }
                let Some(&src_edge) = ids.get(run_on.source) else {
                    continue;
                };
                let run_ends =
                    crate::topology::edge::start_end_vertices(self.target, run_on.edge).ok();
                let mut inherited = None;
                for &(_, at_v, choice, order) in self
                    .edge_turns
                    .iter()
                    .filter(|&&(e, _, _, _)| e == src_edge)
                {
                    let matches =
                        at_v.is_none() || run_ends.is_some_and(|(s, z)| s == at_v || z == at_v);
                    if matches {
                        inherited = Some((choice, order));
                        break;
                    }
                    if inherited.is_none() {
                        inherited = Some((choice, order));
                    }
                }
                if let Some((prev_src, prev_edge, prev_choice, prev_order)) = last_for_source {
                    if prev_src == run_on.source {
                        let prev_ends =
                            crate::topology::edge::start_end_vertices(self.target, prev_edge).ok();
                        let touches_prev = matches!(
                            (run_ends, prev_ends),
                            (Some((rs, rz)), Some((ps, pz)))
                                if (rs.is_some() && (rs == ps || rs == pz))
                                    || (rz.is_some() && (rz == ps || rz == pz))
                        );
                        if touches_prev {
                            inherited = Some((prev_choice, prev_order));
                        }
                    }
                }
                if let Some((choice, order)) = inherited {
                    added.push((run_on.edge, None, choice, order));
                    last_for_source = Some((run_on.source, run_on.edge, choice, order));
                }
            }
            self.edge_turns.extend(added);
        }
        Ok(run_ons
            .into_iter()
            .map(|run_on| RunOn {
                source: run_on.source,
                edge: FilletObject::Topology(FilletBody::Target, EntityRef::Edge(run_on.edge)),
                flipped: run_on.flipped,
            })
            .collect())
    }
}

/// The edges of `target` that continue `edges` across seams' vertices
/// ([`FilletParametersAccess::parameters_runs_on_across_seams`]): from each end of each
/// picked edge, each next piece of its curve while a seam's vertex splits it, up to
/// `SIDE_EDGE_CHAIN_STEPS` pieces, each named once and none of them picked.
///
/// # Errors
/// Those of the topology walks and the seam and tangency tests.
pub fn runs_on_across_seams(
    k: &Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    ang_tol_deg: f64,
) -> Result<Vec<RunOn<EdgeId>>> {
    use crate::blend::blend_corner::end::{side_edgeuse_across_seam_vertex, SIDE_EDGE_CHAIN_STEPS};
    use crate::topology::edgeuse::p1 as eu1;
    let mut taken: BTreeSet<EdgeId> = edges.iter().copied().collect();
    let mut run_ons = Vec::new();
    for (source, &id) in edges.iter().enumerate() {
        // any of its edge uses walks the curve (the blend edge use, which evaluates the
        // faces, is chosen only for an edge that runs on)
        let Some(&eu) = crate::topology::edge::edgeuses(target, id, None, None)?.first() else {
            continue;
        };
        let mut face = None;
        let (start, end) = crate::topology::vertex::edge_vertex_pair(target, id)?;
        for at in [start, end].into_iter().flatten() {
            // along the curve from `at`: each next piece while a seam's vertex splits it
            let (mut curr, mut at) = (eu, at);
            for _ in 0..SIDE_EDGE_CHAIN_STEPS {
                let Some(next) = side_edgeuse_across_seam_vertex(k, target, curr, at, ang_tol_deg)?
                else {
                    break;
                };
                let next_edge =
                    eu1::edge(target, next)?.ok_or_else(|| invalid("edge use without edge"))?;
                if !taken.insert(next_edge) {
                    break;
                }
                // the faces each blend edge use lies on; an edge with none is refused when
                // its solver is made
                if face.is_none() {
                    face = match crate::topology::edge::blend_edgeuse(k, target, id)? {
                        Some(u) => Some(eu1::face(target, u)?),
                        None => Some(None),
                    };
                }
                let blended = crate::topology::edge::blend_edgeuse(k, target, next_edge)?;
                let flipped = match (blended, face.flatten()) {
                    (Some(u), Some(f)) => eu1::face(target, u)? != Some(f),
                    _ => false,
                };
                run_ons.push(RunOn {
                    source,
                    edge: next_edge,
                    flipped,
                });
                let (s, e) = crate::topology::vertex::edge_vertex_pair(target, next_edge)?;
                let Some(far) = (if s == Some(at) { e } else { s }) else {
                    break;
                };
                (curr, at) = (next, far);
            }
        }
    }
    Ok(run_ons)
}

impl SessionObjects<'_> {
    fn make_nx1_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let edgeuse = self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.solver_eus.as_deref())
            .and_then(|edgeuses| edgeuses.first())
            .copied()
            .ok_or_else(|| invalid("corner has no actual solver edge use"))?;
        let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
        let Some(FilletObject::Solver(solver)) = executive.fillet_solver_of_edgeuse(object) else {
            return Err(null_defect(
                "SmFilletNx1Corner::MakeCornerTopology",
                SOLVER_OF_BLENDED_EDGEUSE,
            ));
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            extended_surfaces,
            ..
        } = self;
        // Not upstream: at a cusp the band can run off its face before the vertex. Where the
        // topology then fails ("Unable to Make Topology"), that is given as no room. Read before
        // the topology is made and used only when it fails, so a corner that builds is never refused.
        let cusp = {
            let corner = corners
                .get(id.0 as usize)
                .ok_or_else(|| invalid("corner is not live"))?;
            // Infallible: a lookup that fails here only means no cusp note, never a refusal.
            if crate::blend::fillet_corner::topology::cusp_side_edge(k, target, corner)
                .ok()
                .flatten()
                .is_some()
            {
                let vertex = corner.vertex;
                let location = vertex.and_then(|v| crate::topology::vertex::point(target, v).ok());
                let edge = crate::topology::edgeuse::p1::edge(target, edgeuse)
                    .ok()
                    .flatten();
                Some((vertex, location, edge))
            } else {
                None
            }
        };
        let solver = solvers
            .get_mut(solver.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("corner solver is not live"))?;
        // Not upstream: the End of a planned end holds its two rail ends only, which the plan
        // places after the trace (`planned_end`); the end face cuts the round in the merge
        let corner_vertex = corners.get(id.0 as usize).and_then(|c| c.vertex);
        if solver
            .base()
            .end_plans
            .iter()
            .flatten()
            .any(|plan| Some(plan.at) == corner_vertex)
        {
            let base = solver.base();
            let corner = corners
                .get_mut(id.0 as usize)
                .ok_or_else(|| invalid("corner is not live"))?;
            let geometry = base.first_fillet_geom()?;
            for rail in 0..2 {
                let fv = crate::blend::fillet_corner::topology::new_corner_vertex(k, pseudo, id)?;
                corner.vertices.push(fv);
                pseudo
                    .fillet_vertex_mut(fv)?
                    .set_fillet_vertex_type(FilletVertexType::Precomputed);
                pseudo.make_rail_edgeuse_on(
                    geometry,
                    rail,
                    Some(fv),
                    crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Unknown,
                    None,
                    CornerLookup {
                        this: Some((Some(id), corner)),
                        ..Default::default()
                    },
                    base,
                    target,
                )?;
            }
            executive.options.global_merge = true;
            return Ok(());
        }
        // A chamfer of unequal offsets is sized by a scale, any other blend by a radius.
        let fit_kind = match solver.base().chamfer {
            Some(chamfer)
                if chamfer
                    .offsets()
                    .is_ok_and(|[r1, _]| !chamfer.holds([r1, r1])) =>
            {
                crate::blend::fillet_executive::p3::FitKind::Scale
            }
            _ => crate::blend::fillet_executive::p3::FitKind::Radius,
        };
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let env = crate::blend::fillet_corner::topology::Nx1TopologyEnv {
            k,
            target,
            pseudo,
            corner: id,
            solver,
            do_global_merge: &mut executive.options.global_merge,
            extended_surfaces,
            topo_edges: &mut executive.topo_edges,
        };
        // On a cusp corner, a failure of the topology or of its end-gap checks (where the
        // cusp case fails) is given as the cusp.
        let made = match corner.make_nx1_corner_topology(env) {
            Ok(Some(gaps)) => self.nx1_end_gap_checks(k, id, gaps, executive),
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        };
        match (made, cusp) {
            (Err(e), _) if e.is_unported_or_cancelled() => Err(e),
            (Err(cause), Some((vertex, location, edge))) => {
                executive.error.note_vertex_error(
                    vertex
                        .map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
                    location,
                    crate::blend::fillet_geom::p1::FilStatus::Failure,
                    crate::blend::fillet_geom::p1::FilletErrorType::NoRoom,
                    Some(NX1_CUSP_SIDE_EDGE),
                );
                executive.error.no_room =
                    Some(crate::blend::fillet_executive::NoRoomReason::RailLeavesFace);
                executive.note_fit_radius(
                    0.0,
                    edge.map(|e| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e))),
                    fit_kind,
                );
                Err(crate::error::Failure::new(
                    "SmFilletNx1Corner::MakeCornerTopology",
                    crate::error::blend::BlendFailure::NoRoom(
                        crate::blend::fillet_executive::NoRoomReason::RailLeavesFace,
                    ),
                )
                .caused_by(cause)
                .into_error())
            }
            (made, _) => made,
        }
    }

    /// The closed Turn's topology (#2349) with the solver of its one filleted edge use.
    fn make_closed_turn_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<()> {
        const OP_TURN: &str = "blend::fillet_corner::topology::make_closed_turn_topology";
        let edgeuse = self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.solver_eus.as_deref())
            .and_then(|edgeuses| edgeuses.first())
            .copied()
            .ok_or_else(|| invalid("corner has no actual solver edge use"))?;
        let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
        let Some(FilletObject::Solver(solver)) = executive.fillet_solver_of_edgeuse(object) else {
            return Err(null_defect(OP_TURN, SOLVER_OF_BLENDED_EDGEUSE));
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let solver = solvers
            .get_mut(solver.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid("corner solver is not live"))?;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        corner.make_closed_turn_topology(
            crate::blend::fillet_corner::topology::closed_turn::ClosedTurnTopologyEnv {
                k,
                target,
                pseudo,
                corner: id,
                solver,
            },
        )
    }
    /// The end of `SmFilletNx1Corner::MakeCornerTopology` for a mixed-convexity end
    /// face spanning several faces: the corner's vertex geometry and the two new side
    /// edges' geometry (statuses ignored, as upstream), then the coincidence of the
    /// kept extended end surface with the end cap's piece of the other side edge (none
    /// where the cap has no edge along it).
    fn nx1_end_gap_checks(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        gaps: crate::blend::fillet_corner::topology::nx1_end::Nx1GapCheck,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        // in this case we can set FilletVertex and SideFilletEdge shapes
        // without having the filletSurface - do so

        // set filletVertex->Positions (fork 66b02de passes this on: SER)
        self.calc_nx1_corner_vert_geom(k, id)?;

        // set FilletSideEdge->Curves
        for edge in [gaps.edge1, gaps.edge2] {
            // (not upstream) A cap edge along the extended side edge from a rail's end on the
            // end face's surface waits for the blend's trace, which places that end
            // (`calc_rail_int_end_surface`, the fork's WR-697); the corner's edges are computed
            // again after it. Computing it now refused the corner ("an end vertex of the edge
            // is not processed"): a chamfer on a slanted side's edge ending where an upright
            // meets it. Left without a curve, the coincidence test below takes the whole edge,
            // as upstream.
            if self.pseudo.extended_edge_awaits_rail(edge)? {
                continue;
            }
            let SessionObjects {
                target,
                pseudo,
                solvers,
                corners,
                extended_surfaces,
                ..
            } = &mut *self;
            let corner = corners
                .get(id.0 as usize)
                .ok_or_else(|| invalid("corner is not live"))?;
            let mut lookup = SessionEdgeLookup {
                solvers,
                extended_surfaces,
                straight_side: None,
            };
            let corner_lookup = CornerLookup {
                table: None,
                this: Some((Some(id), corner)),
                exec: None,
            };
            let mut note = ErrorInfo::default();
            let result = pseudo.calc_corner_edge_geom_with_context_and_error_info(
                k,
                edge,
                corner_lookup,
                &mut lookup,
                target,
                Some(&mut note),
            );
            replay_corner_error(&mut executive.error, &note);
            // fork 66b02de passes this on (SER)
            result?;
        }

        // When proposing an extended surface
        let Some(face) = gaps.extended_face else {
            return Ok(());
        };
        let other = gaps.other_side_edgeuse.ok_or_else(|| {
            null_defect(
                "SmFilletNx1Corner::MakeCornerTopology",
                GAP_EXTENSION_SET_TOGETHER,
            )
        })?;
        let other_edge = crate::topology::edgeuse::p1::edge(self.target, other)?
            .ok_or_else(|| edgeuse_without_edge("SmFilletNx1Corner::MakeCornerTopology", other))?;
        let mut curve =
            crate::topology::edge::curve(self.target, other_edge)?.ok_or_else(|| {
                edge_without_curve("SmFilletNx1Corner::MakeCornerTopology", other_edge)
            })?;
        let mut interval = crate::topology::edge::interval(self.target, other_edge)?;
        // (not upstream, #15505) The end cap meets OtherSideEdge only along its own edge
        // there, from the vertex to the rail's crossing, whose curve the loop above set:
        // that piece must lie on the extended surface, not the whole edge (upstream tests
        // the whole edge, so an edge running on past the extension gets a G0 corner patch
        // although the cap lies on the extended surface). Where that edge got no curve
        // (its geometry's status is ignored above) the whole edge is tested, as upstream.
        // (not upstream, solidcore#3330) Where neither of the cap's edges has OtherSideEdge as
        // its edge, the cap meets that side edge only at the vertex: the cap edge on that side is
        // `OnExtendEdge` along the picked edge (its rail made to end on the end face's extended
        // surface by `rail_ends_on_end_face`, or a tangent side), computed on the extended
        // surface by `calc_edge_on_extended_edge` once the trace has placed its rail end, and
        // the other is `OnEdge` along the picked edge, which the end face holds. Nothing is left
        // to test, as at a side edge of the blend's convexity (`finish_nx1_end`). Testing the
        // whole edge (a tapered block's corner edge, which leaves the end face's plane at the
        // vertex) dropped the extended surface and the end was refused.
        let mut along = false;
        for edge in [gaps.edge1, gaps.edge2] {
            if self.pseudo.fillet_edge(edge)?.original_edge() != Some(other_edge) {
                continue;
            }
            along = true;
            if let Some(piece) = crate::topology::edge::curve(self.pseudo.brep(), edge)? {
                curve = piece;
                interval = piece.natural_interval();
            }
        }
        if !along {
            return Ok(());
        }
        let surface = self.extended_surfaces.get(&face).ok_or_else(|| {
            null_defect(
                "SmFilletNx1Corner::MakeCornerTopology",
                GAP_EXTENSION_SET_TOGETHER,
            )
        })?;
        let corner = self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        // get extendedSurface/OtherSideEdge coincidence to within tolerance (fork
        // 66b02de passes this on: SER)
        let found = surface
            .simple_coincidence_checker::<crate::topology::ObjectHandle>(
                k,
                &surface.natural_uv_domain_with_nurb(k)?,
                curve,
                &interval,
                corner.approx_tol_3d,
                false,
                [None, None],
            )?
            .is_some();
        // when extendedSurface/OtherSideEdge are not coincident
        if !found {
            // can't define endFace->Surface as a sideFace->ExtendedSurface
            self.corners
                .get_mut(id.0 as usize)
                .ok_or_else(|| invalid("corner is not live"))?
                .extended_surface_patch = false;
        }
        Ok(())
    }
    fn make_nx2_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        // The fork's (WR-697, 79d4763): SmBlendCorner::MakeCornerTopology builds a Ball
        // its own way (MakeBallTopology), with the solver of each ring edge use (or of
        // its mate)
        if self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.blend)
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_ball)
        {
            return self.make_ball_corner_topology(k, id, executive);
        }
        // Not the fork's (#19089): the support change builds its own topology, with the
        // solvers its classification found
        if self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.blend)
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_support_ball)
        {
            return self.make_support_ball_corner_topology(k, id);
        }
        // The fork's (61547af, smlib#104): SmBlendCorner::MakeCornerTopology builds a
        // Setback its own way (MakeSetBackTopology)
        if self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.blend)
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_setback)
        {
            return self.make_setback_corner_topology(k, id, executive);
        }
        // The fork's (WR-697, 543d25a): SmBlendCorner::MakeCornerTopology builds a Join on
        // its shared section (MakeJoinTopology)
        if self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.blend)
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_join)
        {
            return self.make_join_corner_topology(k, id, executive);
        }
        // Not the fork's (#2349): a closed edge meeting itself at an angle is a Turn of its
        // one blend, Mitred, with its one solver
        if self
            .corners
            .get(id.0 as usize)
            .is_some_and(FilletCorner::is_closed_turn)
        {
            return self.make_closed_turn_corner_topology(k, id, executive);
        }
        // The fork's (smlib 41a39ec): SmBlendCorner::MakeCornerTopology builds a capped End
        // on the plane through its vertex (MakeEndAtSmoothVertex)
        if self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.blend)
            .is_some_and(crate::blend::blend_corner::BlendCorner::has_end_cap)
        {
            return self.make_end_at_smooth_corner_topology(k, id, executive);
        }
        let edgeuses = self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.solver_eus.as_deref())
            .ok_or_else(|| invalid("corner has no actual solver edge uses"))?;
        let mut solver_ids = [FilletSolverId(0); 2];
        for (slot, index) in solver_ids.iter_mut().zip(0..2) {
            let edgeuse = edgeuses
                .get(index)
                .copied()
                .ok_or_else(|| invalid("corner has fewer than two solver edge uses"))?;
            let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
            let Some(FilletObject::Solver(solver)) = executive.fillet_solver_of_edgeuse(object)
            else {
                return Err(null_defect(
                    "SmFilletNx2Corner::MakeCornerTopology",
                    SOLVER_OF_BLENDED_EDGEUSE,
                ));
            };
            *slot = solver;
        }
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let live = |solver: FilletSolverId| {
            solvers
                .get(solver.0 as usize)
                .and_then(Option::as_ref)
                .map(SolverObject::base)
                .ok_or_else(|| invalid("corner solver is not live"))
        };
        let [first, second] = solver_ids;
        let solvers = [live(first)?, live(second)?];
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let built = corner.make_nx2_corner_topology(
            crate::blend::fillet_corner::topology::Nx2TopologyEnv {
                k,
                target,
                pseudo,
                corner: id,
                solvers,
            },
        );
        // Not the fork's: two rounds next to each other round a vertex of four edges that
        // are not mitred onto their end face are refused with the reason, in words
        if let Some(step) = built
            .as_ref()
            .err()
            .and_then(crate::blend::blend_corner::end_face_mitre::refusal_of)
        {
            note_end_face_mitre_refusal(executive, target, corner.filleted_vertex(), step);
        }
        built
    }
    /// The support change's topology (#19089) with the solvers of its three rounds, as its
    /// classification found them.
    fn make_support_ball_corner_topology(&mut self, k: &Kernel, id: FilletCornerId) -> Result<()> {
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let ids = corners
            .get(id.0 as usize)
            .and_then(|corner| corner.support_ball.as_ref())
            .map(|sb| sb.ring.solvers)
            .ok_or_else(|| invalid("support change corner without its ring"))?;
        let live = |solver: FilletSolverId| {
            solvers
                .get(solver.0 as usize)
                .and_then(Option::as_ref)
                .map(SolverObject::base)
                .ok_or_else(|| invalid("corner solver is not live"))
        };
        let [s_w, s_g, s_y] = ids;
        let solvers = [live(s_w)?, live(s_g)?, live(s_y)?];
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        corner.make_support_ball_topology(
            crate::blend::blend_corner::support_ball::SupportBallTopologyEnv {
                k,
                target,
                pseudo,
                corner: id,
                solvers,
            },
        )
    }
    /// The fork's `SmBlendCorner::MakeBallTopology` (WR-697) with the solver of each of
    /// the corner's ring edge uses, else of its mate (`GetFilletSolverOfEdgeuse`).
    fn make_ball_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let all = self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.all_eus.clone())
            .ok_or_else(|| {
                null_defect(
                    "SmBlendCorner::MakeBallTopology",
                    "a ball corner's edge uses are set when the corner is classified, before its topology is made",
                )
            })?;
        let mut solver_ids = vec![FilletSolverId(0); all.len()];
        for (slot, index) in solver_ids.iter_mut().zip(0..) {
            let eu = all.get(index).copied().ok_or_else(|| {
                defect(
                    "SmBlendCorner::MakeBallTopology",
                    "the index runs over the corner's edge uses",
                )
            })?;
            let of = |eu: EdgeuseId| {
                let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
                match executive.fillet_solver_of_edgeuse(object) {
                    Some(FilletObject::Solver(solver)) => Some(solver),
                    _ => None,
                }
            };
            let found = match of(eu) {
                Some(solver) => Some(solver),
                None => crate::topology::edgeuse::p1::mate(self.target, eu)?.and_then(of),
            };
            *slot = found.ok_or_else(|| {
                null_defect("SmBlendCorner::MakeBallTopology", SOLVER_OF_BLENDED_EDGEUSE)
            })?;
        }
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let live = |solver: FilletSolverId| {
            solvers
                .get(solver.0 as usize)
                .and_then(Option::as_ref)
                .map(SolverObject::base)
                .ok_or_else(|| invalid("corner solver is not live"))
        };
        let solvers = solver_ids
            .iter()
            .map(|&id| live(id))
            .collect::<Result<Vec<_>>>()?;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        corner.make_ball_topology(crate::blend::fillet_corner::topology::BallTopologyEnv {
            k,
            target,
            pseudo,
            corner: id,
            solvers,
        })
    }
    /// The fork's `SmBlendCorner::MakeJoinTopology` (WR-697, 543d25a) with the solvers of
    /// the corner's blended edge uses (`GetFilletSolverOfEdgeuse`) resolved first; its
    /// refusal noted at the vertex (`SM_FIL_FAILURE`, `SM_FILERR_NO_ROOM` with the fit 0,
    /// 41a39ec).
    fn make_join_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        use crate::blend::fillet_corner::topology::join::{
            JoinTopology, JoinTopologyEnv, JOIN_ACROSS_EDGES, JOIN_UNEQUAL_OFFSETS,
        };
        let corner = self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let mut solver_eu_solvers = Vec::new();
        for &eu in corner.solver_eus.as_deref().unwrap_or_default() {
            let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
            solver_eu_solvers.push(match executive.fillet_solver_of_edgeuse(object) {
                Some(FilletObject::Solver(solver)) => Some(solver),
                None => None,
                Some(_) => return Err(invalid("edge use does not name an actual solver")),
            });
        }
        let vertex = corner.filleted_vertex();
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let built = corner.make_join_topology(JoinTopologyEnv {
            k,
            target,
            pseudo,
            corner: id,
            solvers,
            solver_eu_solvers,
        })?;
        if built == JoinTopology::RefusedAcrossEdges {
            let location = match vertex {
                Some(v) => crate::topology::vertex::point(target, v).ok(),
                None => None,
            };
            // No size builds it: the edges between the blends do not change with it.
            // Refused as too large with no size that builds (41a39ec).
            executive.error.note_vertex_error(
                vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
                location,
                crate::blend::fillet_geom::p1::FilStatus::Failure,
                crate::blend::fillet_geom::p1::FilletErrorType::NoRoom,
                Some(JOIN_ACROSS_EDGES),
            );
            let first = corners
                .get(id.0 as usize)
                .and_then(|c| c.solver_eus.as_deref())
                .and_then(|eus| eus.first().copied())
                .ok_or_else(|| null_defect("SmBlendCorner::MakeJoinTopology", JOIN_EDGEUSES))?;
            let edge = crate::topology::edgeuse::p1::edge(target, first)?;
            executive.note_fit_radius(
                0.0,
                edge.map(|e| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e))),
                crate::blend::fillet_executive::p3::FitKind::Radius,
            );
            return Err(SolidError::blend(
                "SmBlendCorner::MakeJoinTopology",
                crate::error::blend::BlendFailure::CornerRefused,
            ));
        }
        // (#2905) the size that builds: the other blend's offset, on the wider one's edge
        if let JoinTopology::RefusedUnequalOffsets {
            blend,
            builds,
            kind,
        } = built
        {
            let location = match vertex {
                Some(v) => crate::topology::vertex::point(target, v).ok(),
                None => None,
            };
            executive.error.note_vertex_error(
                vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
                location,
                crate::blend::fillet_geom::p1::FilStatus::Failure,
                crate::blend::fillet_geom::p1::FilletErrorType::NoRoom,
                Some(JOIN_UNEQUAL_OFFSETS),
            );
            executive.error.no_room =
                Some(crate::blend::fillet_executive::NoRoomReason::JoinOffsetsDiffer);
            let wider = corners
                .get(id.0 as usize)
                .and_then(|c| c.solver_eus.as_deref())
                .and_then(|eus| eus.get(blend).copied())
                .ok_or_else(|| null_defect("SmBlendCorner::MakeJoinTopology", JOIN_EDGEUSES))?;
            let edge = crate::topology::edgeuse::p1::edge(target, wider)?;
            executive.note_fit_radius(
                builds,
                edge.map(|e| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e))),
                kind,
            );
            return Err(SolidError::blend(
                "SmBlendCorner::MakeJoinTopology",
                crate::error::blend::BlendFailure::NoRoom(
                    crate::blend::fillet_executive::NoRoomReason::JoinOffsetsDiffer,
                ),
            ));
        }
        Ok(())
    }

    /// Not the fork's (#17224): the vertex geometry of corner `id` failed with `error`. Where
    /// it is a Join whose round's contact line never reaches the edge between its faces
    /// ([`FilletCorner::join_rail_misses_side_edge`]), the round is refused as too large:
    /// `SM_FILERR_NO_ROOM` noted at the vertex
    /// ([`crate::blend::fillet_corner::topology::join::JOIN_RAIL_MISSES_SIDE_EDGE`]), the
    /// fit on the first blend's edge (the largest ball touching the side edge, less the fork's
    /// `FitMargin`, a thousand of that edge's tolerances, as the other open fits: at that
    /// radius the contact line only touches the edge), and the returned error the typed
    /// [`crate::error::blend::BlendFailure::NoRoom`]
    /// ([`super::NoRoomReason::JoinRailMissesSideEdge`]) carrying that fit. When the missed
    /// side edge is a closed round's seam on a perpendicular extrusion, the rail exceeds the
    /// wall height, the closed fit bound. Asked only after the failure, so it never refuses
    /// a Join that builds.
    ///
    /// # Errors
    /// Those of the side-edge check and of the topology queries.
    fn join_rail_missing_side_edge(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
        error: SolidError,
    ) -> Result<SolidError> {
        use crate::blend::fillet_corner::topology::join::JOIN_RAIL_MISSES_SIDE_EDGE;
        use crate::blend::fillet_executive::NoRoomReason;
        use crate::error::blend::BlendFailure;
        const OP_JOIN: &str = "SmBlendCorner::CalcCornerVertGeom";
        const CLOSED_WALL_RAIL: &str =
            "Fillet Error: the round's contact line on the wall lies past its cap rim";
        let Some(corner) = self.corners.get(id.0 as usize) else {
            return Ok(error);
        };
        if !corner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_join)
        {
            return Ok(error);
        }
        let mut solver_eu_solvers = Vec::new();
        for &eu in corner.solver_eus.as_deref().unwrap_or_default() {
            let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
            solver_eu_solvers.push(match executive.fillet_solver_of_edgeuse(object) {
                Some(FilletObject::Solver(solver)) => Some(solver),
                _ => None,
            });
        }
        let Some(first) = corner
            .solver_eus
            .as_deref()
            .and_then(|eus| eus.first().copied())
        else {
            return Ok(error);
        };
        let closed_solver = match (
            solver_eu_solvers.as_slice(),
            error.root_cause().blend_failure(),
        ) {
            ([Some(id)], Some(BlendFailure::RailEndMissesSideEdge { edge: seam })) => self
                .solvers
                .get(id.0 as usize)
                .and_then(Option::as_ref)
                .map(|solver| (solver, *seam)),
            _ => None,
        };
        let closed_fit = if let Some((solver, seam)) = closed_solver {
            match fit_size::closed_wall_seam_fit(k, self.target, solver, seam) {
                Ok(fit) => fit,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => None,
            }
        } else {
            None
        };
        let (fit, reason, comment) = if let Some(height) = closed_fit {
            (height, NoRoomReason::RailLeavesFace, CLOSED_WALL_RAIL)
        } else {
            let Some(builds) = corner.join_rail_misses_side_edge(
                k,
                self.target,
                &self.solvers,
                &solver_eu_solvers,
            )?
            else {
                return Ok(error);
            };
            (
                builds,
                NoRoomReason::JoinRailMissesSideEdge,
                JOIN_RAIL_MISSES_SIDE_EDGE,
            )
        };
        let edge = crate::topology::edgeuse::p1::edge(self.target, first)?;
        let fit = if reason == NoRoomReason::JoinRailMissesSideEdge {
            let margin = match edge {
                Some(e) => 1000.0 * crate::topology::edge::tolerance(self.target, e)?,
                None => 0.0,
            };
            (fit - margin).max(0.0)
        } else {
            fit
        };
        let vertex = corner.filleted_vertex();
        let location = match vertex {
            Some(v) => crate::topology::vertex::point(self.target, v).ok(),
            None => None,
        };
        executive.error.note_vertex_error(
            vertex.map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
            location,
            crate::blend::fillet_geom::p1::FilStatus::Failure,
            crate::blend::fillet_geom::p1::FilletErrorType::NoRoom,
            Some(comment),
        );
        executive.error.no_room = Some(reason);
        let edge_object =
            edge.map(|e| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(e)));
        executive.note_fit_radius(
            fit,
            edge_object,
            crate::blend::fillet_executive::p3::FitKind::Radius,
        );
        let mut failure = crate::error::Failure::new(OP_JOIN, BlendFailure::NoRoom(reason))
            .with_fit(crate::error::Fit::closed(
                fit,
                crate::error::FitMeasure::Radius,
                crate::error::Bound::AtMost,
                edge_object.as_ref().and_then(TargetEdge::of_fillet_object),
            ));
        if let Some(v) = vertex {
            failure = failure.at(EntityRef::Vertex(v));
        }
        Ok(failure.into_error())
    }

    /// The fork's `SmBlendCorner::MakeEndAtSmoothVertex` (41a39ec) with the solver of the
    /// blended edge use (`GetFilletSolverOfEdgeuse`) resolved first.
    fn make_end_at_smooth_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        use crate::blend::fillet_corner::topology::end_smooth::EndAtSmoothTopologyEnv;
        let corner = self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let solver_eu_solver = match corner.solver_eus.as_deref().and_then(|eus| eus.first()) {
            Some(&eu) => {
                let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
                match executive.fillet_solver_of_edgeuse(object) {
                    Some(FilletObject::Solver(solver)) => Some(solver),
                    None => None,
                    Some(_) => return Err(invalid("edge use does not name an actual solver")),
                }
            }
            None => None,
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        corner.make_end_at_smooth_vertex(EndAtSmoothTopologyEnv {
            k,
            target,
            pseudo,
            corner: id,
            solvers,
            solver_eu_solver,
        })
    }

    /// The fork's `SmBlendCorner::MakeSetBackTopology` (61547af, smlib#104) with the solver
    /// of each of the corner's ring edge uses, else of its mate.
    fn make_setback_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            set_back_fills,
            setback_refusal,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let refused = {
            let lookup = SweptSessionSolvers {
                solvers: solvers.as_slice(),
                executive: Some(&*executive),
            };
            crate::blend::blend_corner::setback::make_setback_topology(
                corner,
                crate::blend::blend_corner::setback::SetbackTopologyEnv {
                    k,
                    target,
                    pseudo,
                    corner: id,
                    solvers: &lookup,
                    fills: set_back_fills,
                },
            )?
        };
        if let Err(refusal) = refused {
            note_setback_refusal(executive, target, corner.filleted_vertex(), &refusal);
            *setback_refusal = refusal.refusal;
            return Err(setback_refused(
                "SmBlendCorner::MakeSetBackTopology",
                &refusal,
            ));
        }
        Ok(())
    }
    /// `MakeCornerTopology` of a 4x3, open or degenerate corner, with the
    /// solvers of its edge uses (`GetFilletSolverOfEdgeuse`) resolved first.
    fn make_end_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let corner = self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let solver_of = |eu: EdgeuseId| {
            let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
            match executive.fillet_solver_of_edgeuse(object) {
                Some(FilletObject::Solver(solver)) => Ok(Some(solver)),
                None => Ok(None),
                Some(_) => Err(invalid("edge use does not name an actual solver")),
            }
        };
        let resolve = |eus: Option<&[EdgeuseId]>| -> Result<Vec<Option<FilletSolverId>>> {
            eus.unwrap_or_default()
                .iter()
                .map(|&eu| solver_of(eu))
                .collect()
        };
        let solver_eu_solvers = resolve(corner.solver_eus.as_deref())?;
        let all_eu_solvers = if corner.kind.corner_type() == FilletCornerType::FourByThree {
            resolve(corner.all_eus.as_deref())?
        } else {
            Vec::new()
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let env = crate::blend::fillet_corner::topology::end_corners::EndCornerTopologyEnv {
            k,
            target,
            pseudo,
            corner: id,
            solvers,
            solver_eu_solvers,
            all_eu_solvers,
        };
        match corner.kind.corner_type() {
            FilletCornerType::FourByThree => corner.make_4x3_corner_topology(env),
            FilletCornerType::Open => corner.make_open_corner_topology(env),
            FilletCornerType::Degenerate => corner.make_degenerate_corner_topology(env),
            _ => Err(invalid("not a 4x3, open or degenerate corner")),
        }
    }
    fn make_3x2_mixed_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let edgeuses = self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.solver_eus.as_deref())
            .ok_or_else(|| invalid("corner has no actual solver edge uses"))?;
        let mut solver_ids = [FilletSolverId(0); 2];
        for (slot, index) in solver_ids.iter_mut().zip(0..2) {
            let edgeuse = edgeuses
                .get(index)
                .copied()
                .ok_or_else(|| invalid("corner has fewer than two solver edge uses"))?;
            let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(edgeuse));
            let Some(FilletObject::Solver(solver)) = executive.fillet_solver_of_edgeuse(object)
            else {
                return Err(null_defect(
                    "SmFillet3x2MixedConvexityCorner::MakeCornerTopology",
                    SOLVER_OF_BLENDED_EDGEUSE,
                ));
            };
            *slot = solver;
        }
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            extended_surfaces,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        corner.make_3x2_mixed_corner_topology(
            crate::blend::fillet_corner::topology::mixed_3x2::Mixed3x2TopologyEnv {
                k,
                target,
                pseudo,
                corner: id,
                solvers,
                solver_ids,
                extended_surfaces,
            },
        )
    }
    fn make_convex_nxn_corner_topology(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        const NATIVE: &str = "SmFilletConvexNxNCorner::MakeCornerTopology";
        // WR-716: the chamfer event's Mitre is the bevel's topology (the crossings, the
        // centre M, the edges to it), its Facet and its corner patch the ring's (the
        // crossings and the sides between them), whatever the caller set
        if let Some(corner) = self.corners.get_mut(id.0 as usize) {
            if let Some(event) = corner.chamfer_corner.as_ref() {
                corner.bevel = event.definition.is_mitre();
            } else if corner.pinch {
                // #37786: chamfers that all shrink to the vertex meet there in no mitre
                corner.bevel = false;
            }
        }
        let edgeuses = self
            .corners
            .get(id.0 as usize)
            .and_then(|corner| corner.all_eus.as_deref())
            .ok_or_else(|| invalid("corner has no outward edge uses"))?;
        let lookup = |eu: EdgeuseId| {
            let object = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
            match executive.fillet_solver_of_edgeuse(object) {
                Some(FilletObject::Solver(solver)) => Ok(Some(solver)),
                None => Ok(None),
                Some(_) => Err(invalid("edge use does not name an actual solver")),
            }
        };
        // The last edge use's solver is looked up without the mate fallback.
        let last = edgeuses
            .last()
            .copied()
            .ok_or_else(|| invalid("corner without edge uses"))?;
        if lookup(last)?.is_none() {
            return Err(null_defect(NATIVE, SOLVER_OF_BLENDED_EDGEUSE));
        }
        let mut solver_ids = Vec::new();
        for &eu in edgeuses {
            let solver = if let Some(solver) = lookup(eu)? {
                solver
            } else {
                let mate =
                    crate::topology::edgeuse::p1::mate(self.target, eu)?.ok_or_else(|| {
                        SolidError::blend_solver(
                            NATIVE,
                            crate::error::blend::SolverFailure::EdgeUseWithoutMate,
                        )
                    })?;
                lookup(mate)?.ok_or_else(|| null_defect(NATIVE, SOLVER_OF_BLENDED_EDGEUSE))?
            };
            solver_ids.push(solver);
        }
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let solvers = solver_ids
            .into_iter()
            .map(|solver| {
                solvers
                    .get(solver.0 as usize)
                    .and_then(Option::as_ref)
                    .map(SolverObject::base)
                    .ok_or_else(|| invalid("corner solver is not live"))
            })
            .collect::<Result<Vec<_>>>()?;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        corner.make_convex_nxn_corner_topology(
            crate::blend::fillet_corner::topology::NxNTopologyEnv {
                k,
                target,
                pseudo,
                corner: id,
                solvers,
            },
        )
    }
    fn calc_nx1_corner_vert_geom(&mut self, k: &Kernel, id: FilletCornerId) -> Result<()> {
        self.calc_nx1_corner_vert_geom_rolling(k, id, false)
    }

    /// [`Self::calc_nx1_corner_vert_geom`]; `rolled_end` as [`live_corner_vertices_geom`]'s.
    fn calc_nx1_corner_vert_geom_rolling(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        rolled_end: bool,
    ) -> Result<()> {
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            extended_surfaces,
            ..
        } = self;
        live_corner_vertices_geom(
            k,
            target,
            pseudo,
            solvers,
            corners,
            extended_surfaces,
            id,
            rolled_end,
        )
    }

    /// [`set_stations_at_corner`] of the corner `id`'s blended edges, at its vertex, in
    /// [`with_corner_stations`].
    fn set_corner_stations(
        &mut self,
        k: &Kernel,
        id: FilletCornerId,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<()> {
        if !corner_stations() {
            return Ok(());
        }
        let SessionObjects {
            target,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let (Some(vertex), Some(edgeuses)) =
            (corner.filleted_vertex(), corner.solver_eus.as_deref())
        else {
            return Ok(());
        };
        set_stations_at_corner(k, target, solvers, executive, edgeuses, vertex)
    }

    fn corner_object(&self, object: FilletObject) -> Result<&FilletCorner> {
        let FilletObject::Corner(id) = object else {
            return Err(invalid("object is not a corner"));
        };
        self.corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))
    }
}

/// The Nx1 corner refused at a cusp (solidcraft#13156).
const NX1_CUSP_SIDE_EDGE: &str = "Fillet Error: the blend's band runs off its face, which comes to a point at the vertex (a side edge leaves it along the blended edge)";

impl CornerVertexAccess<FilletObject> for SessionObjects<'_> {
    fn vertices_make_topology(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        // Not upstream (solidcraft#39098): the corners were all made before any of them is
        // built, so each held chamfer stands at the last one's station, or at the one the
        // corner before this left it at
        self.set_corner_stations(k, id, executive)?;
        // by the corner's construction (its class): a blend corner's End builds the Nx1,
        // open or degenerate corner's moved code (the fork's 53c47b8), a Join is dispatched
        // in the Nx2 corner's (WR-697)
        match self.corner_object(corner)?.kind.corner_type() {
            FilletCornerType::NByOne => self.make_nx1_corner_topology(k, id, executive),
            FilletCornerType::NByTwo => self.make_nx2_corner_topology(k, id, executive),
            FilletCornerType::NByNConvex => self.make_convex_nxn_corner_topology(k, id, executive),
            FilletCornerType::NByNConcave => {
                self.make_concave_nxn_corner_topology(k, id, executive)
            }
            FilletCornerType::ThreeByTwoMixed => {
                self.make_3x2_mixed_corner_topology(k, id, executive)
            }
            FilletCornerType::FourByThree
            | FilletCornerType::Open
            | FilletCornerType::Degenerate => self.make_end_corner_topology(k, id, executive),
            // Abstract upstream (pure virtual): no corner object has these types; nor the 1x1
            // and 2x2 corners', whose classes the blend corner's Join replaced (#2400), nor
            // the closed Nx1 corner's, which its Join and closed Turn replaced (#2349).
            FilletCornerType::NByOneClosed
            | FilletCornerType::Unknown
            | FilletCornerType::NByN
            | FilletCornerType::OneByOne
            | FilletCornerType::TwoByTwo => Err(invalid("no corner object has this type")),
        }
    }
    fn vertices_error_info(
        &self,
        corner: FilletObject,
        _executive: &FilletExecutive<FilletObject>,
    ) -> Result<CornerView<FilletObject>> {
        let corner = self.corner_object(corner)?;
        Ok(CornerView {
            vertex: corner
                .filleted_vertex()
                .map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))),
            corner_type: corner.corner_type(),
            name: corner.kind.name().into(),
        })
    }
    fn vertices_is_blending(&self, corner: FilletObject) -> Result<bool> {
        Ok(self.corner_object(corner)?.is_blending_corner())
    }
    fn vertices_is_tangent(&self, corner: FilletObject) -> Result<bool> {
        Ok(self.corner_object(corner)?.is_tangent_corner())
    }
    fn vertices_solvers(
        &self,
        corner: FilletObject,
        executive: &FilletExecutive<FilletObject>,
    ) -> Result<Vec<FilletObject>> {
        self.corner_object(corner)?
            .fillet_solvers_with_lookup(|eu| {
                match executive.fillet_solver_of_edgeuse(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Edgeuse(eu),
                )) {
                    Some(FilletObject::Solver(id)) => Ok(Some(id)),
                    None => Ok(None),
                    _ => Err(invalid("edge use does not name an actual solver")),
                }
            })?
            .into_iter()
            .map(|id| {
                id.map(FilletObject::Solver)
                    .ok_or_else(|| null_defect(OP, SOLVER_OF_BLENDED_EDGEUSE))
            })
            .collect()
    }
    fn vertices_solver_edge(&self, solver: FilletObject) -> Result<FilletObject> {
        let eu = self
            .load_solver_edgeuse(solver, 0)?
            .ok_or_else(|| null_defect(OP, SOLVER_ON_ITS_EDGEUSE))?;
        self.load_edgeuse_edge(eu)?.ok_or_else(|| match eu {
            FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(id)) => {
                edgeuse_without_edge(OP, id)
            }
            _ => SolidError::blend(OP, crate::error::blend::BlendFailure::EdgeUseWithoutEdge),
        })
    }
    fn vertices_curve_ends(
        &self,
        k: &Kernel,
        edge: FilletObject,
    ) -> Result<(crate::math::Point3, crate::math::Point3)> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)) = edge else {
            return Err(invalid("edge is not in the target"));
        };
        let curve = self
            .target
            .edge(id)?
            .curve
            .as_ref()
            .ok_or_else(|| edge_without_curve(OP, id))?;
        let ends = curve.ends(k)?;
        Ok((ends.start, ends.end))
    }
    fn vertices_corner_vertex(&self, corner: FilletObject) -> Result<Option<FilletObject>> {
        Ok(self
            .corner_object(corner)?
            .filleted_vertex()
            .map(|v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v))))
    }
    fn vertices_point(&self, vertex: FilletObject) -> Result<crate::math::Point3> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(id)) = vertex else {
            return Err(invalid("vertex is not in the target"));
        };
        Ok(self.target.vertex(id)?.point)
    }
    fn vertices_approx_tolerance(&self, corner: FilletObject) -> Result<f64> {
        Ok(self.corner_object(corner)?.this_approx_tol_3d())
    }
    fn vertices_set_constant(&mut self, corner: FilletObject, value: bool) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        self.corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?
            .set_calc_as_const_rad(value);
        Ok(())
    }
    fn vertices_calculate(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        // Not upstream (solidcraft#39098): the vertices' solves start from the offsets the
        // solvers stand at. Where two rails touch and run on in each other, as at the foot of a
        // loft from a circle, a start off the rails need not lead to where they meet
        self.set_corner_stations(k, id, executive)?;
        // Not the fork's (#2406): an End at a smooth vertex that can wait for its rails'
        // rollover (the rollover follows the corners' edges, not in a cliff overflow)
        let rolled_end = {
            let rolls_over = executive.options.classification && !executive.cliff_overflow;
            let SessionObjects {
                target,
                pseudo,
                solvers,
                corners,
                ..
            } = self;
            let corner = corners
                .get(id.0 as usize)
                .ok_or_else(|| invalid("corner is not live"))?;
            corner
                .blend
                .is_some_and(crate::blend::blend_corner::BlendCorner::is_end)
                && crate::blend::blend_corner::end::end_can_await_rollover(
                    k,
                    target,
                    pseudo,
                    corner,
                    &SweptSessionSolvers {
                        solvers: solvers.as_slice(),
                        executive: Some(&*executive),
                    },
                    rolls_over,
                )?
        };
        match self.calc_nx1_corner_vert_geom_rolling(k, id, rolled_end) {
            Err(e) if !e.is_unported_or_cancelled() => {
                let e = self.join_rail_missing_side_edge(k, id, executive, e)?;
                let SessionObjects {
                    target,
                    pseudo,
                    solvers,
                    corners,
                    extended_surfaces,
                    ..
                } = self;
                let e = end_passing_over_end_face(
                    k,
                    target,
                    pseudo,
                    solvers.as_slice(),
                    extended_surfaces,
                    corners.as_slice(),
                    id.0 as usize,
                    true,
                    executive,
                    e,
                )?;
                Err(end_missing_its_closed_end_face(
                    k,
                    target,
                    pseudo,
                    solvers.as_slice(),
                    extended_surfaces,
                    corners.as_slice(),
                    id.0 as usize,
                    executive,
                    e,
                )?)
            }
            result => result,
        }
    }
}

impl CornerAdjustmentAccess<FilletObject> for SessionObjects<'_> {
    fn adjustment_check_degeneracy(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<bool> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let SessionObjects {
            target,
            pseudo,
            solvers,
            corners,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        let solvers = &**solvers;
        corner.check_and_fix_degeneracy_with(
            k,
            target,
            pseudo,
            |e| {
                executive.remove_from_topo_edges(Some(FilletObject::Topology(
                    FilletBody::Pseudo,
                    EntityRef::Edge(e),
                )));
            },
            |solver| {
                solvers
                    .get(solver.0 as usize)
                    .and_then(Option::as_ref)
                    .map(SolverObject::base)
                    .ok_or_else(|| invalid("corner solver is not live"))
            },
        )
    }
    fn adjustment_topology(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        _executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("object is not a corner"));
        };
        let SessionObjects {
            target,
            pseudo,
            corners,
            solvers,
            extended_surfaces,
            ..
        } = self;
        let corner = corners
            .get_mut(id.0 as usize)
            .ok_or_else(|| invalid("corner is not live"))?;
        // Not the fork's: where the crease of the Mitre turn that ends on its end face leaves a
        // round before that face, the round's rail ends there, placed from the rails' crossing
        // and the other, which runs on alone, is traced as far as it then goes
        let runs_on = crate::blend::blend_corner::end_face_mitre::place_run_on(
            k,
            pseudo,
            corner,
            &SweptSessionSolvers {
                solvers: solvers.as_slice(),
                executive: None,
            },
        )?;
        if let Some((solver, reach)) = runs_on {
            let base = solvers
                .get_mut(solver.0 as usize)
                .and_then(Option::as_mut)
                .ok_or_else(|| invalid("corner solver is not live"))?
                .base_mut();
            if base.trace_reach_along < reach {
                // (the directions are kept where an oblique side edge set them already)
                let along = if base.trace_reach_along > 0.0 {
                    base.trace_along
                } else {
                    [[true; 2]; 2]
                };
                base.set_trace_reach_along(reach, along);
            }
        }
        let mut context = SessionNx2Adjust {
            k,
            target,
            pseudo,
            corner: id,
            solvers: solvers.as_mut_slice(),
            extended_surfaces,
        };
        corner.adjust_topology_with(
            &mut context,
            FilletCorner::adjust_topology_nx2_with,
            // SmFilletConcaveNxNCorner inherits SmFilletConvexNxNCorner::AdjustTopology.
            |corner, context| {
                let solvers = &*context.solvers;
                corner.adjust_topology_convex_nxn_with(
                    context.k,
                    context.target,
                    context.pseudo,
                    Some(context.corner),
                    &|solver: FilletSolverId| {
                        solvers
                            .get(solver.0 as usize)
                            .and_then(Option::as_ref)
                            .map(SolverObject::base)
                            .ok_or_else(|| invalid("corner solver is not live"))
                    },
                )
            },
        )
    }
}

/// What a corner whose blend classification failed with `cause` at `vertex` of `target` gives
/// (`classify_ball`, `classify_setback`): an unsupported corner that keeps the classification's
/// error (#19803), except for a cancellation, an unported call or a certificate out of its work
/// budget (`is_unported_or_cancelled`), which is passed on as it is, as [`super::p3::caught`] and
/// the setback-request classification do (#20216): work given up is never reported as a corner
/// the kernel does not support.
///
/// # Errors
///
/// `cause`, where it is unported, cancelled or not certified.
fn unclassified_corner<O>(
    target: &Brep,
    vertex: VertexId,
    cause: SolidError,
) -> Result<CornerCreation<O>> {
    if cause.is_unported_or_cancelled() {
        return Err(cause);
    }
    let location = crate::topology::vertex::point(target, vertex).ok();
    Ok(CornerCreation::Unsupported {
        location,
        cause: Some(cause),
    })
}

/// Resolves the [`crate::blend::blend_corner::TurnChoice`] for a single `BlendCornerEvent::Turn`
/// corner at `vertex` from optional per-edge (and optionally per-vertex) overrides
/// `(edge, at_vertex, choice, order)`, taking the choice with the highest `order` (ties broken
/// deterministically by `Mitre < Auto < Swept`) and falling back to the session default
/// `default_turns` when no edge at the corner is overridden.
fn resolve_turn_choice(
    target: &Brep,
    vertex: VertexId,
    edgeuses: &[EdgeuseId],
    default_turns: crate::blend::blend_corner::TurnChoice,
    edge_turns: &[(
        EdgeId,
        Option<VertexId>,
        crate::blend::blend_corner::TurnChoice,
        u32,
    )],
) -> crate::blend::blend_corner::TurnChoice {
    use crate::blend::blend_corner::TurnChoice;
    if edge_turns.is_empty() {
        return default_turns;
    }
    let rank = |c: TurnChoice| -> u8 {
        match c {
            TurnChoice::Mitre => 0,
            TurnChoice::Auto => 1,
            TurnChoice::Swept => 2,
        }
    };
    let mut best: Option<(u32, u8, TurnChoice)> = None;
    for &eu in edgeuses {
        let Some(edge) = target.edgeuse(eu).ok().and_then(|u| u.edge) else {
            continue;
        };
        for &(_, _, choice, order) in edge_turns
            .iter()
            .filter(|&&(e, v, _, _)| e == edge && v.is_none_or(|v| v == vertex))
        {
            let key = (order, rank(choice));
            if best.is_none_or(|(bo, br, _)| key > (bo, br)) {
                best = Some((order, rank(choice), choice));
            }
        }
    }
    best.map_or(default_turns, |(_, _, choice)| choice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_geom::p1::{FilStatus, FilletErrorType};
    use crate::curve::curve::Curve;
    use crate::curve::line::Line;
    use crate::geom::tol::USE_DEFAULT;
    use crate::math::det;
    use crate::math::Point3;
    use crate::topology::brep::p2::ArenaNotifyState;
    use crate::topology::brep::p8::{create_planar_face_with_3d_curves, FaceBuildEnv};
    use crate::topology::loopuse;
    use crate::topology::topology_traverser::Marks;

    /// #22590: the band check boxes an edge round its own part of its curve, not round the
    /// whole curve. The 426 rim edges a loft left on one spline of many spans each had the
    /// 538 mm box of the whole rim, so the check pruned none of their pairs and a round of the
    /// rim did not finish in 25 minutes. An edge on a sixteenth of a circle of radius 100 and
    /// one on a tenth of a 100 mm line: each box holds its part and is far smaller than the
    /// curve's.
    #[test]
    fn the_band_check_boxes_an_edge_round_its_own_part_of_a_long_curve() {
        use crate::primitive::api_curves::{create_circle, create_line_segment};
        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        let circle = Curve::from(create_circle(Point3::new(0.0, 0.0, 0.0), 100.0).unwrap());
        let line = Curve::from(
            create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(100.0, 0.0, 0.0)).unwrap(),
        );
        for (curve, from, to) in [(&circle, 0.30, 0.3625), (&line, 0.45, 0.55)] {
            let all = curve.natural_interval();
            let part =
                crate::geom::extent1d::Extent1d::from_min_max(all.evaluate(from), all.evaluate(to));
            let whole = control_hull_box(curve).unwrap().size().length();
            let own = edge_hull_box(&k, curve, &part).unwrap();
            for s in 0..=32 {
                let p = curve
                    .evaluate_point(&k, part.evaluate(f64::from(s) / 32.0))
                    .unwrap();
                assert!(own.contains_point(p, 1e-9), "{p:?} outside {own:?}");
            }
            let size = own.size().length();
            assert!(
                size < 0.5 * whole,
                "the edge's box {size} against the curve's {whole}"
            );
        }
    }

    /// The reported rim size, on one shared multi-span spline. Count box candidates,
    /// rather than elapsed time: giving every edge the whole curve's hull retains all
    /// 426² ordered pairs. Local span hulls must discard at least nine tenths of them.
    #[test]
    fn a_426_span_rims_edge_boxes_prune_distant_pairs() {
        use crate::geom::extent1d::Extent1d;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        let spans = 426_u32;
        // A clamped cubic with 429 control points has 426 nonzero knot spans.
        // Its control polygon follows a radius-269 ring (538 mm overall).
        let points: Vec<CPoint> = (0..=spans + 2)
            .map(|i| {
                let a = 2.0 * std::f64::consts::PI * f64::from(i) / f64::from(spans + 2);
                CPoint::new(269.0 * det::cos(a), 269.0 * det::sin(a), 0.0, 1.0)
            })
            .collect();
        let mut knots = vec![0.0; 4];
        knots.extend((1..spans).map(f64::from));
        knots.extend([f64::from(spans); 4]);
        let curve = Curve::from(
            BSplineCurve::from_data(3, points.len() - 1, knots.len() - 1, 3, &points, &knots)
                .unwrap(),
        );
        let boxes: Vec<_> = (0..spans)
            .map(|i| {
                let interval = Extent1d::from_min_max(f64::from(i), f64::from(i + 1));
                let bounds = edge_hull_box(&k, &curve, &interval).unwrap();
                for j in 0..=4 {
                    let p = curve
                        .evaluate_point(&k, interval.evaluate(f64::from(j) / 4.0))
                        .unwrap();
                    assert!(bounds.contains_point(p, 1e-9));
                }
                bounds
            })
            .collect();
        let candidates = boxes
            .iter()
            .flat_map(|a| boxes.iter().map(move |b| (a, b)))
            .filter(|(a, b)| !a.are_disjoint(b, 0.0))
            .count();
        // Each cubic span lies in four neighbouring control points' hull. Even
        // including the spans at its knot endpoints, that angular footprint is
        // below 0.1 radians; distant portions of the ring have disjoint boxes.
        assert!(
            candidates < boxes.len() * boxes.len() / 10,
            "{candidates} candidates"
        );
    }

    /// The per-rail band reach bound stays close to the true band width (instead of the whole
    /// edge diagonal) while remaining a guaranteed upper bound on every point of the rail and
    /// on both endpoints of the edge.
    #[test]
    fn the_band_reach_bound_tracks_band_width_not_edge_length() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::CPoint;
        use crate::primitive::api_curves::create_line_segment;
        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        // A 100 mm straight edge paired with a rail offset 1.5 mm off it.
        let line_edge = Curve::from(
            create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(100.0, 0.0, 0.0)).unwrap(),
        );
        let line_rail = Curve::from(
            create_line_segment(Point3::new(0.0, 1.5, 0.0), Point3::new(100.0, 1.5, 0.0)).unwrap(),
        );
        let le_ivl = line_edge.natural_interval();
        let lr_ivl = line_rail.natural_interval();
        let le_ends = [
            line_edge.evaluate_point(&k, le_ivl.min()).unwrap(),
            line_edge.evaluate_point(&k, le_ivl.max()).unwrap(),
        ];
        let (line_reach, line_w_end) = band_reach_bound(
            &k, &line_rail, &lr_ivl, &lr_ivl, &line_edge, &le_ivl, le_ends,
        )
        .unwrap();
        let exact_line_reach = std::f64::consts::SQRT_2 * 1.5;
        assert!(
            line_reach > exact_line_reach && line_reach < exact_line_reach + 1.0e-7,
            "line reach {line_reach} must tightly exceed sqrt(2) * 1.5 mm ({exact_line_reach})"
        );
        for (i, &w) in line_w_end.iter().enumerate() {
            assert!(
                w > 1.5 && w < 1.5 + 1.0e-7,
                "line w_end[{i}] = {w} must tightly exceed 1.5 mm"
            );
        }

        // A 100 mm multi-span cubic B-spline rail offset 1.5 mm from a curved edge: each
        // span's convex hull is only a few mm wide, so the guaranteed upper bound tracks the
        // band width (~5-15 mm) instead of the ~100 mm diagonal of the whole edge+rail box.
        let make_spline = |r: f64| -> Curve {
            let n = 16usize;
            let pts: Vec<CPoint> = (0..=n)
                .map(|i| {
                    let t =
                        f64::from(u32::try_from(i).unwrap()) / f64::from(u32::try_from(n).unwrap());
                    let a = t * 1.5;
                    CPoint::new(r * det::cos(a), r * det::sin(a), 0.0, 1.0)
                })
                .collect();
            let mut knots = vec![0.0, 0.0, 0.0, 0.0];
            for i in 1..(n - 2) {
                knots.push(f64::from(u32::try_from(i).unwrap()));
            }
            let end = f64::from(u32::try_from(n - 2).unwrap());
            knots.extend([end, end, end, end]);
            Curve::from(
                BSplineCurve::from_data(3, pts.len() - 1, knots.len() - 1, 3, &pts, &knots)
                    .unwrap(),
            )
        };
        let outer = make_spline(100.0);
        let inner = make_spline(98.5);
        let o_ivl = outer.natural_interval();
        let i_ivl = inner.natural_interval();
        let o_ends = [
            outer.evaluate_point(&k, o_ivl.min()).unwrap(),
            outer.evaluate_point(&k, o_ivl.max()).unwrap(),
        ];
        let (reach, w_end) =
            band_reach_bound(&k, &inner, &i_ivl, &i_ivl, &outer, &o_ivl, o_ends).unwrap();
        let diag = edge_hull_box(&k, &outer, &o_ivl)
            .unwrap()
            .union(&band_hull_box(&k, &inner).unwrap())
            .size()
            .length();
        assert!(
            reach > exact_line_reach,
            "spline reach {reach} must exceed sqrt(2) * 1.5 mm ({exact_line_reach})"
        );
        assert!(
            reach < 0.25 * diag,
            "spline reach {reach} should be far tighter than diagonal {diag}"
        );
        assert!(
            w_end[0] > 1.5 && w_end[1] > 1.5,
            "spline w_end {w_end:?} must exceed 1.5 mm"
        );
    }

    /// Only the constant-radius solvers have fixed offsets an End's rail end can be solved
    /// with (#15906): a constant-distance solver solves its offset at each section and a
    /// variable-radius one takes it from its law.
    #[test]
    fn only_constant_radius_solvers_have_constant_offsets() {
        use crate::blend::fillet_standard_solver::p1::{
            CurveBasedFs, FilletLawKind, VariableRadiusFs,
        };
        let constant_distance = SolverObject::ConstantDistance(Box::new(ConstantDistanceFs {
            solver: FilletSolver::new(1e-6, 0.5, 0.03),
            distance: 2.0,
        }));
        assert_eq!(constant_distance.constant_offsets().unwrap(), None);
        let variable = SolverObject::VariableRadius(Box::new(VariableRadiusFs {
            curve_based: CurveBasedFs::new(1e-6, 0.5, 0.03),
            law: FilletLaw::new(FilletLawKind::Linear {
                start_radius: 1.0,
                end_radius: 2.0,
            }),
            law_orientation: false,
            law_interval: crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0),
            ratio: None,
        }));
        assert_eq!(variable.constant_offsets().unwrap(), None);
    }

    /// An empty edge list is the named cause `NoEdgesGiven`, a refusal of the input, with the
    /// status of the bare `SM_ERR_INVALID_INPUT` it replaced (#13790), for every prepare that
    /// checks it.
    #[test]
    fn an_empty_edge_list_is_a_typed_invalid_value() {
        let mut k = Kernel::default();
        let mut body = pentagonal_pyramid(&mut k);
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        let errors = [
            session
                .prepare_constant_radius_edges(&mut k, &[], 0.5, 1, 1, 1.0)
                .unwrap_err(),
            session
                .prepare_per_edge_constant_radius(&mut k, &[], &[], &[], 1, 1.0)
                .unwrap_err(),
        ];
        for e in errors {
            assert_eq!(
                e.blend_failure(),
                Some(&crate::error::blend::BlendFailure::NoEdgesGiven),
                "{e:?}"
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert_eq!(
                e.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT)
            );
            assert_eq!(e.operation(), OP);
            assert_eq!(e.entity(), None);
        }
    }

    /// A pentagonal pyramid: its apex has five edges, so filleting three of them is a
    /// corner `SmFilletCorner::Create` has no type for (three of five, not the 3x2 or
    /// 4x3 cases).
    fn pentagonal_pyramid(k: &mut Kernel) -> Brep {
        let mut brep = crate::topology::brep::p3::new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let region = brep.infinite_region();
        let mut state = ArenaNotifyState::new(&brep);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let this_face = |face: FaceId| loopuse::notify_ref(EntityRef::Face(face));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        let base: Vec<Point3> = (0..5)
            .map(|ii| {
                let angle = std::f64::consts::TAU * f64::from(ii) / 5.0;
                Point3::new(10.0 * det::cos(angle), 10.0 * det::sin(angle), 0.0)
            })
            .collect();
        let apex = Point3::new(0.0, 0.0, 15.0);
        let line =
            |a: Point3, b: Point3| Curve::from(Line::create_line_segment(3, a, b, None).unwrap());

        let mut base_curves = Vec::new();
        for ii in 0..base.len() {
            base_curves.push(line(base[ii], base[(ii + 1) % base.len()]));
        }
        create_planar_face_with_3d_curves(k, &mut brep, region, &base_curves, 1.0e-5, &mut fenv)
            .unwrap();
        for ii in 0..base.len() {
            let p0 = base[ii];
            let p1 = base[(ii + 1) % base.len()];
            let side = vec![line(p0, p1), line(p1, apex), line(apex, p0)];
            create_planar_face_with_3d_curves(k, &mut brep, region, &side, 1.0e-5, &mut fenv)
                .unwrap();
        }
        crate::topology::brep::p5::stitch_and_orient(
            k,
            &mut brep,
            &crate::topology::brep::p5::StitchAndOrientOptions::default(),
        )
        .unwrap();
        brep.refresh_cached_topology();
        brep
    }

    #[test]
    fn create_corners_notes_the_unsupported_vertex() {
        let mut k = Kernel::default();
        let mut body = pentagonal_pyramid(&mut k);
        let apex = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .find(|vertex| crate::topology::vertex::point(&body, *vertex).unwrap().z > 1.0)
            .unwrap();
        let side_edges = crate::topology::brep::p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .filter(|edge| {
                crate::topology::edge::vertices(&body, *edge, None)
                    .unwrap()
                    .iter()
                    .flatten()
                    .any(|vertex| *vertex == apex)
            })
            .collect::<Vec<_>>();
        assert_eq!(side_edges.len(), 5);
        let apex_point = crate::topology::vertex::point(&body, apex).unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &side_edges[..3], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        // The three base corners are made; the apex keeps its pending entry.
        assert_eq!(session.fillet_corners().unwrap().len(), 3);
        let error = session.error_info();
        assert_eq!(error.code, FilletErrorType::CornerUnsupported as i32);
        assert_eq!(error.status, FilStatus::Failure as i32);
        assert_eq!(error.comment, "Corner case not implemented");
        assert_eq!(
            error.vertex,
            Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Vertex(apex)
            ))
        );
        assert_eq!(error.location, Some(apex_point));
    }

    #[test]
    fn do_fillet_keeps_the_missing_corner_note_through_the_later_failure() {
        let mut k = Kernel::default();
        let mut body = pentagonal_pyramid(&mut k);
        let apex = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .find(|vertex| crate::topology::vertex::point(&body, *vertex).unwrap().z > 1.0)
            .unwrap();
        let side_edges = crate::topology::brep::p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .filter(|edge| {
                crate::topology::edge::vertices(&body, *edge, None)
                    .unwrap()
                    .iter()
                    .flatten()
                    .any(|vertex| *vertex == apex)
            })
            .collect::<Vec<_>>();
        let apex_point = crate::topology::vertex::point(&body, apex).unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &side_edges[..3], 0.5, 1, 1, 1.0)
            .unwrap();
        let result = session.do_fillet(&mut k);
        // The later stage's own failure is returned.
        assert_eq!(
            result.as_ref().err().and_then(SolidError::upstream_status),
            Some(1001),
            "{result:?}"
        );
        let error = session.error_info();
        assert_eq!(error.code, FilletErrorType::CornerUnsupported as i32);
        assert_eq!(error.status, FilStatus::Failure as i32);
        assert_eq!(error.comment, "Corner case not implemented");
        assert_eq!(
            error.vertex,
            Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Vertex(apex)
            ))
        );
        assert_eq!(error.location, Some(apex_point));
    }

    /// A missing-corner note left on the session before `do_fillet` is not this call's:
    /// a later failure of a fillet with no unsupported corner reports exactly the error
    /// info it reports without the stale note. The case's failure is not a no-room
    /// refusal, so the snapshot of the note (not the no-room guard) is what keeps the
    /// stale note out: a constant-distance blend, which rolls no ball, so a trace with no
    /// point to start from is not judged as a round off its faces (#18506).
    #[test]
    fn do_fillet_does_not_keep_a_stale_missing_corner_note() {
        let run = |stale: bool| {
            let mut k = Kernel::default();
            let mut body =
                crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                    .unwrap();
            let edge = crate::topology::brep::p1::edges(&body, None).unwrap()[0];
            let mut session = FilletSession::new(&mut k, &mut body).unwrap();
            session
                .prepare_per_edge_constant_distance(
                    &mut k,
                    &[edge],
                    &[STALE_CASE_RADIUS],
                    &[FilletSurfaceGeneratorType::Circular],
                    1,
                    1.0,
                )
                .unwrap();
            if stale {
                session.executive.error.code = FilletErrorType::CornerUnsupported as i32;
                session.executive.error.comment = "a stale note".into();
            }
            let result = session.do_fillet(&mut k);
            assert!(result.is_err(), "stale {stale}: {result:?}");
            let e = session.error_info();
            (e.code, e.comment.clone(), e.no_room, e.vertex)
        };
        let baseline = run(false);
        // the fillet surface computation failure (code 4): neither a no-room refusal nor
        // an unsupported corner
        assert_eq!(baseline.0, 4, "{baseline:?}");
        assert_eq!(baseline.2, None, "{baseline:?}");
        assert_eq!(run(true), baseline);
    }

    /// The distance of [`do_fillet_does_not_keep_a_stale_missing_corner_note`]'s blend on one
    /// edge of the unit cube: five times the faces, so the fillet surface fails (code 4,
    /// not a no-room refusal) and the edge has no corner to note.
    const STALE_CASE_RADIUS: f64 = 5.0;

    /// A round on an edge of a box larger than both faces beside it: the edge along x at
    /// y = z = 0 of a 4 x `w` x `h` box, between the face `w` wide and the face `h` tall. In
    /// each section square to the edge the ball of radius r touches each face at distance r
    /// from the edge, so at r 5 both contacts lie off both faces all along the edge, its trace
    /// finds no point to start from, and the round is refused as larger than its faces. A ball
    /// still touching a face at a point of its side edges touches it at most `w` (or `h`) from
    /// the edge: r = 1 on the 1 wide face, r = 2 on the 2 tall one, so no size above the lesser,
    /// less the fit margin (1000 x the edge's tolerance), may be named, whichever face is the
    /// narrow one (#18506). (Here the side edges lie in the box's end faces, so each such ball
    /// is centred at an end of the edge, which [`super::fit_size::ball_through`] does not count:
    /// the refusal may name no size.)
    #[test]
    fn a_round_off_both_its_faces_names_no_more_than_the_narrower_face_allows() {
        for (w, h) in [(1.0, 2.0), (2.0, 1.0)] {
            let mut k = Kernel::default();
            let mut body =
                crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 4.0, w, h)
                    .unwrap();
            let on_x_axis = |v: Option<VertexId>| {
                v.is_some_and(|v| {
                    let p = crate::topology::vertex::point(&body, v).unwrap();
                    p.y == 0.0 && p.z == 0.0
                })
            };
            let edge = crate::topology::brep::p1::edges(&body, None)
                .unwrap()
                .into_iter()
                .find(|e| {
                    crate::topology::edge::vertices(&body, *e, None)
                        .unwrap()
                        .iter()
                        .all(|&v| on_x_axis(v))
                })
                .unwrap();
            let margin = 1000.0 * crate::topology::edge::tolerance(&body, edge).unwrap();
            let mut session = FilletSession::new(&mut k, &mut body).unwrap();
            session
                .prepare_constant_radius_edges(&mut k, &[edge], 5.0, 1, 1, 1.0)
                .unwrap();
            let result = session.do_fillet(&mut k);
            assert!(result.is_err(), "{w} x {h}: {result:?}");
            let e = session.error_info();
            assert_eq!(e.code, FilletErrorType::NoRoom as i32, "{w} x {h}: {e:?}");
            assert_eq!(
                e.no_room,
                Some(crate::blend::fillet_executive::NoRoomReason::RailLeavesFace),
                "{w} x {h}"
            );
            let fit = session.fit_size().map(|f| f.size);
            assert!(
                fit.is_none_or(|f| f > 0.0 && f <= 1.0 - margin + 1e-9),
                "{w} x {h}: {fit:?}, margin {margin}"
            );
        }
    }

    /// What a fillet of the three edges at the unit cube's corner at the origin, rounded by
    /// 0.2, reports when `spoil` is done to its session once it is prepared: the returned
    /// error of `do_fillet`, the session's error info after it, and the corner's vertex and
    /// point.
    fn spoiled_cube_corner(
        spoil: impl FnOnce(&mut FilletSession<'_>, VertexId),
    ) -> (
        Result<()>,
        ErrorInfo<FilletObject>,
        Option<FilletObject>,
        Option<Point3>,
    ) {
        let mut k = Kernel::default();
        let mut body =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let corner = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .find(|v| crate::topology::vertex::point(&body, *v).unwrap() == Point3::ZERO)
            .unwrap();
        let edges = crate::topology::brep::p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .filter(|e| {
                crate::topology::edge::vertices(&body, *e, None)
                    .unwrap()
                    .contains(&Some(corner))
            })
            .collect::<Vec<_>>();
        assert_eq!(edges.len(), 3);
        let at = crate::topology::vertex::point(&body, corner).ok();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges, 0.2, 1, 1, 1.0)
            .unwrap();
        spoil(&mut session, corner);
        let result = session.do_fillet(&mut k);
        let vertex = FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(corner));
        (result, session.error_info().clone(), Some(vertex), at)
    }

    /// [`spoiled_cube_corner`] with the surface of one face at the corner taken away, so
    /// the classification of the corner fails where it tests the convexity of the corner's
    /// edges; with `set_back`, the corner is marked set back, which is no Ball, so the
    /// Ball's classification passes it by and the Setback's is the one that fails.
    fn cube_corner_with_a_face_without_surface(
        set_back: bool,
    ) -> (
        Result<()>,
        ErrorInfo<FilletObject>,
        Option<FilletObject>,
        Option<Point3>,
    ) {
        spoiled_cube_corner(|session, corner| {
            if set_back {
                session.add_set_back_vertex(corner);
            }
            let target = &mut *session.objects.target;
            let face = crate::topology::vertex::faces(target, corner).unwrap()[0];
            target.face_mut(face).unwrap().surface = None;
        })
    }

    /// The error the classification of [`cube_corner_with_a_face_without_surface`] fails
    /// with.
    fn face_without_surface() -> SolidError {
        SolidError::InvalidInput {
            operation: "topology::edgeuse::p3",
            reason: "EvaluateBinormal: face without surface",
        }
    }

    /// The note of the corner whose classification failed, as before (#19803): unsupported,
    /// a failure, the fork's comment, at the corner's vertex and point; and the filleting's
    /// own failure returned, its operation, status and cause unchanged.
    fn assert_noted_as_before(
        (result, error, vertex, at): &(
            Result<()>,
            ErrorInfo<FilletObject>,
            Option<FilletObject>,
            Option<Point3>,
        ),
    ) {
        assert_eq!(error.code, FilletErrorType::CornerUnsupported as i32);
        assert_eq!(error.status, FilStatus::Failure as i32);
        assert_eq!(error.comment, "Corner case not implemented");
        assert_eq!(error.vertex, *vertex);
        assert_eq!(error.location, *at);
        let e = result.as_ref().unwrap_err();
        assert_eq!(e.operation(), "blend::fillet_executive::session::finish");
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR), "{e:?}");
        // the stage's error here is not a record that can keep a cause, so the
        // classification's error is not chained onto it: the chain is as it was
        assert_eq!(e.cause(), Some(&face_without_surface()), "{e:?}");
    }

    #[test]
    fn a_failed_ball_classification_is_kept_with_the_unsupported_corner() {
        let run = cube_corner_with_a_face_without_surface(false);
        assert_noted_as_before(&run);
        assert_eq!(
            run.1.unsupported_corner_cause(),
            Some(&face_without_surface())
        );
    }

    #[test]
    fn a_failed_setback_classification_is_kept_with_the_unsupported_corner() {
        let run = cube_corner_with_a_face_without_surface(true);
        assert_noted_as_before(&run);
        assert_eq!(
            run.1.unsupported_corner_cause(),
            Some(&face_without_surface())
        );
    }

    /// Without the spoil the cube's corner is the Ball and the fillet builds: the spoil, not
    /// the case, is what fails the classifications above.
    /// #20216: a corner classification that fails with a cancellation, an unported call or a
    /// certificate out of its budget passes that error on, not an unsupported corner; any other
    /// failure (the face without a surface of #19803) is the unsupported corner keeping it. No
    /// model reaches the arms with the first kind today (no cancellation is polled under the
    /// classifications, and nothing under them makes an unported or not-certified error), so the
    /// errors are given to the arms' function as the classification would return them.
    #[test]
    fn a_classification_cancelled_or_unported_is_passed_on_not_an_unsupported_corner() {
        let mut k = Kernel::default();
        let body =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let vertex = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .find(|v| crate::topology::vertex::point(&body, *v).unwrap() == Point3::ZERO)
            .unwrap();
        let not_certified = SolidError::blend(
            "blend::fillet_geom::tangent_end_rib",
            crate::error::blend::BlendFailure::NotCertified {
                halvings: 3,
                stations: 9,
            },
        );
        for given in [
            SolidError::cancelled("blend::blend_corner::ball"),
            SolidError::unported("evaluate_binormal", "unit"),
            not_certified,
        ] {
            match unclassified_corner::<FilletObject>(&body, vertex, given.clone()) {
                Err(e) => assert_eq!(e, given),
                Ok(made) => panic!("{given:?} became {made:?}"),
            }
        }
        match unclassified_corner::<FilletObject>(&body, vertex, face_without_surface()) {
            Ok(CornerCreation::Unsupported { location, cause }) => {
                assert_eq!(location, Some(Point3::ZERO));
                assert_eq!(cause, Some(face_without_surface()));
            }
            other => panic!("{other:?}"),
        }
    }

    /// Which of the three edges at a corner of [`box_in_torus`] are rounded: the box's upright
    /// edge `x|y` (x = y = 1) and the edges where the box's +x and +y faces meet the torus.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum TorusCornerEdge {
        XY,
        XTorus,
        YTorus,
    }

    /// What rounding some edges of a corner of [`box_in_torus`] gives.
    #[derive(Debug)]
    enum TorusCornerFillet {
        /// Built: whether the body passes the level-2 check.
        Built(bool),
        /// Refused as too large: its reason and the size it names.
        Refused(
            Option<crate::blend::fillet_executive::NoRoomReason>,
            Option<f64>,
        ),
        /// Failed otherwise.
        Failed(SolidError),
    }

    /// The unit box intersected with the torus about Z through (0, 0, 0.5), radii 1.0 and
    /// 0.6 (#20314): its corners where the +x and +y faces meet the torus are at
    /// (1, 1, 0.0659) and (1, 1, 0.934); the torus face ends on the box's bottom and top.
    fn box_in_torus(k: &mut Kernel) -> Brep {
        let bx =
            crate::primitive::api_primitives::create_box(k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let torus =
            crate::primitive::api_primitives::create_torus(k, Point3::new(0.0, 0.0, 0.5), 1.0, 0.6)
                .unwrap();
        crate::boolean::api_brep::boolean_intersection(k, bx, torus).unwrap()
    }

    /// The tolerances of the edges where the box's +x and +y faces meet the torus at the corner
    /// of [`box_in_torus`] nearest `near`: a refusal's fit margin is a thousand of the blended
    /// edge's tolerances (`FitMargin`).
    fn torus_corner_edge_tolerances(near: Point3) -> Vec<f64> {
        let mut k = Kernel::default();
        let body = box_in_torus(&mut k);
        let corner = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .min_by(|a, b| {
                let d = |v| (crate::topology::vertex::point(&body, v).unwrap() - near).length();
                d(*a).total_cmp(&d(*b))
            })
            .unwrap();
        let mut out = Vec::new();
        for e in crate::topology::brep::p1::edges(&body, None).unwrap() {
            let ends = crate::topology::edge::vertices(&body, e, None).unwrap();
            if !ends.contains(&Some(corner)) {
                continue;
            }
            let other = ends
                .iter()
                .flatten()
                .find(|v| **v != corner)
                .copied()
                .unwrap();
            let o = crate::topology::vertex::point(&body, other).unwrap();
            if (o.x - 1.0).abs() < 1e-9 && (o.y - 1.0).abs() < 1e-9 {
                continue; // the upright edge x|y
            }
            out.push(crate::topology::edge::tolerance(&body, e).unwrap());
        }
        out
    }

    /// Round `which` edges at the corner of [`box_in_torus`] nearest `near` by `radius`.
    fn round_torus_corner(
        near: Point3,
        which: &[TorusCornerEdge],
        radius: f64,
    ) -> TorusCornerFillet {
        let mut k = Kernel::default();
        let mut body = box_in_torus(&mut k);
        let corner = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .min_by(|a, b| {
                let d = |v| (crate::topology::vertex::point(&body, v).unwrap() - near).length();
                d(*a).total_cmp(&d(*b))
            })
            .unwrap();
        let at = crate::topology::vertex::point(&body, corner).unwrap();
        assert!((at - near).length() < 1e-3, "{at:?}");
        let mut edges = Vec::new();
        for e in crate::topology::brep::p1::edges(&body, None).unwrap() {
            let ends = crate::topology::edge::vertices(&body, e, None).unwrap();
            if !ends.contains(&Some(corner)) {
                continue;
            }
            let other = ends
                .iter()
                .flatten()
                .find(|v| **v != corner)
                .copied()
                .unwrap();
            let o = crate::topology::vertex::point(&body, other).unwrap();
            let kind = if (o.x - 1.0).abs() < 1e-9 && (o.y - 1.0).abs() < 1e-9 {
                TorusCornerEdge::XY
            } else if (o.x - 1.0).abs() < 1e-9 {
                TorusCornerEdge::XTorus
            } else {
                TorusCornerEdge::YTorus
            };
            if which.contains(&kind) {
                edges.push(e);
            }
        }
        assert_eq!(edges.len(), which.len(), "{which:?} at {at:?}");
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges, radius, 1, 1, 1.0)
            .unwrap();
        match session.do_fillet(&mut k) {
            Ok(()) => {
                drop(session);
                let check = crate::topology::brep::validation::check_brep(
                    &mut k,
                    &mut body,
                    crate::topology::brep::validation::CheckLevel::Level2,
                )
                .unwrap();
                TorusCornerFillet::Built(check.lines().is_empty())
            }
            Err(e) => match session.error_info().no_room_reason() {
                Some(reason) => {
                    TorusCornerFillet::Refused(Some(reason), session.fit_size().map(|f| f.size))
                }
                None => TorusCornerFillet::Failed(e),
            },
        }
    }

    /// #20314: two rounds whose rails leave the torus face across its rim (the box's bottom or
    /// top) meet at a corner of the box cut by a torus. From r* = 0.0958289 (closed form: the
    /// ball touching the +x and +y faces and the torus has its contact on the torus at the rim)
    /// both rails overflow; the overflow is not built where two overflowing rounds meet, so
    /// the blend is refused as leaving its face, naming r* less the fit margin. It failed in
    /// the rails' trim (a reversed interval) and at 0.0958 returned an invalid body. One
    /// overflowing round, alone or with the upright edge, still builds.
    #[test]
    fn two_overflowing_rounds_meeting_at_a_corner_are_refused_naming_where_the_corner_leaves_the_face(
    ) {
        use TorusCornerEdge::{XTorus, YTorus, XY};
        let r_star = 0.095_828_866_164_137_94;
        let low = Point3::new(1.0, 1.0, 0.0659);
        let high = Point3::new(1.0, 1.0, 0.934);
        let refused_or_built =
            |near: Point3, which: &[TorusCornerEdge], radius: f64| -> Option<f64> {
                match round_torus_corner(near, which, radius) {
                    TorusCornerFillet::Built(valid) => {
                        assert!(valid, "{which:?} at {near:?} r {radius}: built but invalid");
                        None
                    }
                    TorusCornerFillet::Refused(reason, fit) => {
                        assert_eq!(
                            reason,
                            Some(crate::blend::fillet_executive::NoRoomReason::RailLeavesFace),
                            "{which:?} at {near:?} r {radius}"
                        );
                        let fit = fit.unwrap_or_else(|| {
                            panic!("{which:?} at {near:?} r {radius}: refused naming no size")
                        });
                        // the bound is open: r* less the fit margin of the edge it is noted on,
                        // to the bisection's and the balls' solve accuracy (1e-6)
                        let margins = torus_corner_edge_tolerances(near);
                        assert!(
                            margins
                                .iter()
                                .any(|tol| (fit - (r_star - 1000.0 * tol)).abs() < 1e-6),
                            "{which:?} at {near:?} r {radius}: fit {fit}, r* {r_star}"
                        );
                        Some(fit)
                    }
                    TorusCornerFillet::Failed(e) => panic!("{which:?} at {near:?} r {radius}: {e}"),
                }
            };
        for near in [low, high] {
            // the x|torus + y|torus pair alone is another event: its rails are judged to fit
            // their faces (no overflow), and the corner where the two rounds meet leaves the
            // torus face; not this refusal's (#20359)
            let which = &[XY, XTorus, YTorus][..];
            if let Some(fit) = refused_or_built(near, which, 0.1) {
                assert!(
                    matches!(
                        round_torus_corner(near, which, fit),
                        TorusCornerFillet::Built(true)
                    ),
                    "{which:?} at {near:?} at its fit {fit}"
                );
            }
            refused_or_built(near, which, 0.0959);
            for radius in [0.09, 0.095] {
                assert!(
                    matches!(
                        round_torus_corner(near, &[XY, XTorus, YTorus], radius),
                        TorusCornerFillet::Built(true)
                    ),
                    "{near:?} r {radius}"
                );
            }
            refused_or_built(near, &[XY, XTorus, YTorus], 0.0958);
            for which in [&[XTorus][..], &[XTorus, XY][..]] {
                assert!(
                    matches!(
                        round_torus_corner(near, which, 0.1),
                        TorusCornerFillet::Built(true)
                    ),
                    "{which:?} at {near:?} r 0.1"
                );
            }
        }
    }

    /// #20359: the x|torus + y|torus pair alone at a corner of the box cut by a torus (the
    /// upright edge x|y left sharp). The rails are judged to fit their faces (their runs off
    /// the torus face lie past the edges' ends), so no overflow is chosen; but the corner where
    /// the two rounds meet, the ball touching the +x and +y faces and the torus, has its
    /// contact on the torus at z = 0.5 - d*0.6/(0.6 - r) (d = sqrt((0.6 - r)^2 - (rho - 1)^2),
    /// rho = sqrt(2)*(1 - r)), past the torus face's rim from r* = 0.0958289 up, while each
    /// round's End lies where its rail crosses that rim: at 0.1 the End (ball centre
    /// y = 0.90508) lies past the corner (y = 0.9), so the round has no length on the face. It
    /// failed in the rails' trim (a reversed interval); it is refused as leaving its face,
    /// naming r* less the fit margin (the size #20314's refusal names), and builds valid at
    /// that size and below.
    #[test]
    fn two_rounds_meeting_past_their_shared_face_s_rim_are_refused_naming_where_the_corner_leaves_it(
    ) {
        use TorusCornerEdge::{XTorus, YTorus};
        let r_star = 0.095_828_866_164_137_94;
        let which = &[XTorus, YTorus][..];
        for near in [Point3::new(1.0, 1.0, 0.0659), Point3::new(1.0, 1.0, 0.934)] {
            let margins = torus_corner_edge_tolerances(near);
            for radius in [0.1, 0.0959] {
                let TorusCornerFillet::Refused(reason, fit) =
                    round_torus_corner(near, which, radius)
                else {
                    panic!("{near:?} r {radius}: not refused");
                };
                assert_eq!(
                    reason,
                    Some(crate::blend::fillet_executive::NoRoomReason::RailLeavesFace),
                    "{near:?} r {radius}"
                );
                let fit = fit.unwrap_or_else(|| panic!("{near:?} r {radius}: no size named"));
                // open: r* less the fit margin (a thousand of the edge's tolerances), to the
                // bisection's and the balls' solve accuracy
                assert!(
                    margins
                        .iter()
                        .any(|tol| (fit - (r_star - 1000.0 * tol)).abs() < 1e-6),
                    "{near:?} r {radius}: fit {fit}, r* {r_star}"
                );
                assert!(
                    matches!(
                        round_torus_corner(near, which, fit),
                        TorusCornerFillet::Built(true)
                    ),
                    "{near:?} at its fit {fit}"
                );
            }
            for radius in [0.09, 0.095] {
                assert!(
                    matches!(
                        round_torus_corner(near, which, radius),
                        TorusCornerFillet::Built(true)
                    ),
                    "{near:?} r {radius}"
                );
            }
        }
    }

    #[test]
    fn the_unspoiled_cube_corner_builds() {
        let (result, error, _, _) = spoiled_cube_corner(|_, _| {});
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(error.unsupported_corner_cause(), None);
    }

    /// The pentagonal pyramid with three of its five apex edges rounded by 0.5:
    /// `do_fillet`'s result and the error info after it.
    fn pyramid_apex() -> (Result<()>, ErrorInfo<FilletObject>) {
        let mut k = Kernel::default();
        let mut body = pentagonal_pyramid(&mut k);
        let apex = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .find(|vertex| crate::topology::vertex::point(&body, *vertex).unwrap().z > 1.0)
            .unwrap();
        let side_edges = crate::topology::brep::p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .filter(|edge| {
                crate::topology::edge::vertices(&body, *edge, None)
                    .unwrap()
                    .contains(&Some(apex))
            })
            .collect::<Vec<_>>();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &side_edges[..3], 0.5, 1, 1, 1.0)
            .unwrap();
        let result = session.do_fillet(&mut k);
        (result, session.error_info().clone())
    }

    /// #19803: the failure a missing corner produces is the one `do_fillet`'s chain keeps a
    /// failed classification's error under (`finish::is_missing_corner`): the pyramid's apex,
    /// unsupported by its kind, gives it as the root of the later failure. Its corner made
    /// no classification, so nothing is kept under it and the chain is as before.
    #[test]
    fn the_missing_corner_is_the_root_a_classification_error_goes_under() {
        let (result, error) = pyramid_apex();
        let e = result.unwrap_err();
        assert!(finish::is_missing_corner(e.root_cause()), "{e:?}");
        assert_eq!(error.code, FilletErrorType::CornerUnsupported as i32);
        assert_eq!(error.unsupported_corner_cause(), None);
    }

    #[test]
    fn a_no_room_refusal_after_an_unsupported_corner_names_no_stale_site() {
        let mut k = Kernel::default();
        let mut body = pentagonal_pyramid(&mut k);
        let apex = crate::topology::brep::p1::vertices(&body, None)
            .unwrap()
            .into_iter()
            .find(|vertex| crate::topology::vertex::point(&body, *vertex).unwrap().z > 1.0)
            .unwrap();
        let side_edges = crate::topology::brep::p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .filter(|edge| {
                crate::topology::edge::vertices(&body, *edge, None)
                    .unwrap()
                    .iter()
                    .flatten()
                    .any(|vertex| *vertex == apex)
            })
            .collect::<Vec<_>>();
        let apex_point = crate::topology::vertex::point(&body, apex).unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &side_edges[..3], 0.5, 1, 1, 1.0)
            .unwrap();
        // step by step: the apex corner is noted unsupported, at the apex
        session.create_corners(&k, None).unwrap();
        let site = session.error_site();
        assert_eq!(
            (site.vertex.map(TargetVertex::id), site.at),
            (Some(apex), Some(apex_point))
        );
        // a later no-room refusal noted without a site does not name the apex
        assert!(session
            .executive
            .record_no_room(
                crate::blend::fillet_executive::NoRoomReason::RailLeavesFace,
                "no room"
            )
            .is_err());
        assert_eq!(session.error_info().code, FilletErrorType::NoRoom as i32);
        // (the record itself keeps the earlier fields, as upstream's overload does)
        assert_eq!(session.error_info().location, Some(apex_point));
        assert_eq!(session.error_site(), crate::error::Site::default());
        // a no-room refusal noted at a vertex names it again
        session.executive.error.note_vertex_error(
            Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Vertex(apex),
            )),
            Some(apex_point),
            FilStatus::Failure,
            FilletErrorType::NoRoom,
            Some("no room at the corner"),
        );
        let site = session.error_site();
        assert_eq!(
            (site.vertex.map(TargetVertex::id), site.at),
            (Some(apex), Some(apex_point))
        );
    }

    /// The band check's search for a point's foot on a band's run (#19243). Every way the
    /// foot on one edge can fail (a drop that fails, a drop that finds no point, an
    /// evaluation that fails), before, between or after edges whose feet are found, returns
    /// the failure for a sample on its face and drops a sample off it; no other edge's foot
    /// stands in for it. With every foot found, the nearest is kept and the sample is not
    /// classified.
    #[test]
    fn a_foot_that_cannot_be_found_on_the_run_is_not_replaced() {
        use crate::curve::curve::p6::DroppedPoint;
        use std::cell::Cell;
        /// How a test edge's foot comes out.
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Edge {
            /// Its foot is found, here.
            At(Point3),
            /// Its drop fails.
            DropFails,
            /// Its drop finds no point.
            NoPoint,
            /// Its drop finds a point whose evaluation fails.
            EvaluationFails,
        }
        fn failure() -> SolidError {
            SolidError::invalid_input("test", "injected failure")
        }
        let point = Point3::new(0.0, 0.0, 0.0);
        let near = Point3::new(1.0, 0.0, 0.0);
        let far = Point3::new(0.0, 5.0, 0.0);
        let classified = Cell::new(0);
        let search = |run: &[Edge], off_face: bool| {
            let foot = foot_on_run(
                point,
                run.iter().map(|&edge| Ok(edge)),
                |&edge, _| match edge {
                    Edge::DropFails => Err(failure()),
                    Edge::NoPoint => Ok(DroppedPoint::default()),
                    Edge::At(_) | Edge::EvaluationFails => Ok(DroppedPoint {
                        success: true,
                        parameter: 0.5,
                        distance: 0.0,
                    }),
                },
                |&edge, _| match edge {
                    Edge::At(q) => Ok(q),
                    _ => Err(failure()),
                },
                || {
                    classified.set(classified.get() + 1);
                    Ok(off_face)
                },
            );
            foot.map(|f| match f {
                FootOnRun::Found { edge, point, .. } => Some((edge, point)),
                FootOnRun::SampleOffFace => None,
            })
        };
        // every foot found: the nearest, and the sample is not classified
        let found = search(&[Edge::At(far), Edge::At(near)], false).unwrap();
        assert_eq!(found, Some((Edge::At(near), near)));
        assert_eq!(classified.get(), 0);
        // a run without edges is a defect, not a point
        assert_eq!(
            search(&[], false).unwrap_err().kind(),
            band_defect(RUN_EDGE_GATHERED).kind()
        );
        for failing in [Edge::DropFails, Edge::NoPoint, Edge::EvaluationFails] {
            for run in [
                vec![failing, Edge::At(far)],
                vec![Edge::At(far), failing, Edge::At(near)],
                vec![Edge::At(near), failing],
                vec![failing],
            ] {
                classified.set(0);
                let on_face = search(&run, false);
                let kind = if failing == Edge::NoPoint {
                    band_defect(RUN_EDGE_GATHERED).kind()
                } else {
                    failure().kind()
                };
                assert_eq!(
                    on_face.as_ref().map_err(SolidError::kind),
                    Err(kind),
                    "a sample on its face gets the failure"
                );
                assert_eq!(
                    search(&run, true).unwrap(),
                    None,
                    "a sample off its face is dropped"
                );
                assert_eq!(
                    classified.get(),
                    2,
                    "the sample is classified once per search"
                );
            }
        }
    }
}

#[cfg(test)]
mod attribute_seed_tests {
    use super::*;
    use crate::geom::attribute::ObjectKey;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    /// A second base whose seed fails (an attribute list naming no object) fails the
    /// session's construction and leaves both bodies' attributes where they were: the
    /// target's were not taken before every seed succeeded.
    #[test]
    fn failed_seed_leaves_both_bodies_attributes() {
        let mut k = Kernel::default();
        let mut target = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let face = crate::topology::brep::p1::faces(&target, None)
            .unwrap()
            .first()
            .copied()
            .unwrap();
        target
            .add_attribute(
                EntityRef::Face(face),
                Attribute::long(10_007, 7, Behavior::Copy),
            )
            .unwrap();
        let mut second = create_box(&mut k, Point3::new(5.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let mut store = AttributeStore::new();
        let handle = store
            .insert(Attribute::long(10_008, 8, Behavior::Copy))
            .unwrap();
        // key 0 names no object (`loopuse::entity_of_notify_key`)
        store.add_attribute(ObjectKey(0), handle).unwrap();
        second.set_attributes(store);
        let target_before = target.attribute_store().clone();
        let second_before = second.attribute_store().clone();

        assert!(FilletSession::with_second_base(&mut k, &mut target, Some(&mut second)).is_err());
        assert_eq!(target.attribute_store(), &target_before);
        assert_eq!(second.attribute_store(), &second_before);
        assert_eq!(target.entity_attributes(EntityRef::Face(face)).len(), 1);
    }

    /// A hand-back that fails (the session store lists an attribute that was deleted,
    /// so `body_attributes` errors) puts each body's store from before the session
    /// back, rather than leaving the bodies with no attributes.
    #[test]
    fn failed_hand_back_restores_both_bodies_attributes() {
        let mut k = Kernel::default();
        let mut target = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let face = crate::topology::brep::p1::faces(&target, None)
            .unwrap()
            .first()
            .copied()
            .unwrap();
        target
            .add_attribute(
                EntityRef::Face(face),
                Attribute::long(10_007, 7, Behavior::Copy),
            )
            .unwrap();
        let mut second = create_box(&mut k, Point3::new(5.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let second_face = crate::topology::brep::p1::faces(&second, None)
            .unwrap()
            .first()
            .copied()
            .unwrap();
        second
            .add_attribute(
                EntityRef::Face(second_face),
                Attribute::long(10_008, 8, Behavior::Copy),
            )
            .unwrap();
        let target_before = target.attribute_store().clone();
        let second_before = second.attribute_store().clone();

        {
            let mut session =
                FilletSession::with_second_base(&mut k, &mut target, Some(&mut second)).unwrap();
            let store = &mut session.objects.attributes;
            let planted = store
                .insert(Attribute::long(10_009, 9, Behavior::Copy))
                .unwrap();
            // key 0 names no object (`loopuse::entity_of_notify_key`), so the hand-back
            // clears its list; dropping its only user deletes the attribute but leaves
            // the list naming it, and clearing that list then fails.
            store.add_attribute(ObjectKey(0), planted).unwrap();
            assert!(store.remove_user(planted, ObjectKey(0), false).unwrap());
            assert!(
                body_attributes(store, session.objects.target, session.objects.target_serial)
                    .is_err()
            );
        }
        assert_eq!(target.attribute_store(), &target_before);
        assert_eq!(second.attribute_store(), &second_before);
        assert_eq!(target.entity_attributes(EntityRef::Face(face)).len(), 1);
        assert_eq!(
            second.entity_attributes(EntityRef::Face(second_face)).len(),
            1
        );
    }
}

#[cfg(test)]
mod rails_fit_seam_tests {
    //! tangency-labs/solidcraft#17646: the rails check on the #2175 chamfer, through the
    //! session's own steps.
    use super::*;
    use crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
    use crate::blend::fillet_solver::p5::{PassedCrossing, RailsFit};
    use crate::boolean::api_brep::boolean_difference;
    use crate::curve::curve::Curve;
    use crate::kernel::{KernelOptions, UpstreamFixes};
    use crate::math::det;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::primitive::api_primitives::create_sphere;
    use crate::query::api_queries::edge_closest_point;
    use crate::sweep::api_brep::create_linear_sweep;
    use std::f64::consts::PI;

    /// SolidCraft's fixes: every `UpstreamFixes` field on.
    fn solidcraft_kernel() -> Kernel {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut f = UpstreamFixes::default();
        for &name in UpstreamFixes::NAMES {
            *f.flag_mut(name).unwrap() = true;
        }
        k.fixes = f;
        k
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Curve {
        Curve::from(
            create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap(),
        )
    }

    /// #2175's body: a block with an arc side (17.5 high) less a ball r 5 at (2.5, 22.5, 5)
    /// (`tests/issue_2175_chamfer_rail_past_tangent_rim_end.rs` builds the same).
    fn body(k: &mut Kernel) -> Brep {
        let (c, r) = ((24.0625, 11.25), 26.5625);
        let a = |p: (f64, f64)| det::atan2(p.1 - c.1, p.0 - c.0);
        let (s, mut e) = (a((0.0, 22.5)), a((0.0, 0.0)));
        while e < s {
            e += 2.0 * PI;
        }
        let curves = [
            line((0.0, 0.0), (47.5, 0.0)),
            line((47.5, 0.0), (47.5, 22.5)),
            line((47.5, 22.5), (27.5, 22.5)),
            line((27.5, 22.5), (27.5, 12.5)),
            line((27.5, 12.5), (15.0, 12.5)),
            line((15.0, 12.5), (15.0, 22.5)),
            line((15.0, 22.5), (0.0, 22.5)),
            Curve::from(
                create_arc(Vec3::new(c.0, c.1, 0.0), r, s.to_degrees(), e.to_degrees()).unwrap(),
            ),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let block = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 17.5, true).unwrap();
        let ball = create_sphere(k, Point3::new(2.5, 22.5, 5.0), 5.0).unwrap();
        boolean_difference(k, block, ball).unwrap()
    }

    /// The rim edge from (2.5, 22.5, 10) round to (2.5, 22.5, 0).
    fn rim(k: &Kernel, b: &Brep) -> EdgeId {
        let q = Point3::new(3.152_630_987_392_417, 22.5, 0.042_775_695_948_521_88);
        let mut best = (f64::INFINITY, None);
        for &e in b.edge_list() {
            if let Ok(c) = edge_closest_point(k, b, e, q) {
                if c.closest.distance < best.0 {
                    best = (c.closest.distance, Some(e));
                }
            }
        }
        best.1.unwrap()
    }

    /// A session for `edges` blended `radius` with `generator`, its corners bevelled when
    /// `bevel`, driven in the executive's order (`FilletExecutive::create_fillet_brep`) to
    /// the rails check. The refusal checks before the corners are left out: they judge and
    /// build nothing the check reads. `rotate` may move a rail's start first. The first
    /// solver's judgement, the crossings it passed and its 3D tolerance.
    #[allow(clippy::too_many_arguments)] // the blend asked, as the session takes it
    fn judged(
        k: &mut Kernel,
        b: &mut Brep,
        edges: &[EdgeId],
        radius: f64,
        generator: FilletSurfaceGeneratorType,
        bevel: bool,
        rotate: &mut dyn FnMut(&Kernel, &mut FilletBrep, &[EdgeId]),
    ) -> (RailsFit, Vec<PassedCrossing>, f64) {
        let mut s = FilletSession::new(k, b).unwrap();
        let radii = vec![radius; edges.len()];
        let generators = vec![generator; edges.len()];
        s.prepare_per_edge_constant_radius_with_second(
            k,
            edges,
            &radii,
            &radii,
            &generators,
            1,
            1.0,
        )
        .unwrap();
        s.create_corners(k, None).unwrap();
        if bevel {
            for id in s.fillet_corners().unwrap() {
                s.set_corner_bevel(id, true).unwrap();
            }
        }
        s.with_filleting_context(k, |s, k| {
            s.objects.creation_smooth(k, &mut s.executive)?;
            if k.fixes.fillet_trace_reaches_rails {
                for solver in s.executive.solvers.clone() {
                    s.objects.creation_extend_trace_to_its_rails(k, solver)?;
                }
            }
            s.executive.create_corner_vertices(k, &mut s.objects)?;
            s.executive.adjust_corner_topology(k, &mut s.objects)?;
            s.executive.calculate_solver_geometry(k, &mut s.objects)?;
            let Some(&FilletObject::Solver(id)) = s.executive.solvers.first() else {
                panic!("no solver");
            };
            let objects = &mut s.objects;
            let live = objects
                .solvers
                .get_mut(id.0 as usize)
                .and_then(Option::as_mut)
                .unwrap();
            let mut rails = Vec::new();
            for g in live_solver_ops(live).solver().fillet_geoms() {
                for side in 0..2 {
                    rails.push(objects.pseudo.geom(g)?.rail(side).unwrap());
                }
            }
            rotate(k, &mut objects.pseudo, &rails);
            let tolerance = live_solver_ops(live).solver().approx_tol_3d;
            let mut context = SessionRollOver {
                corners: &mut objects.corners,
                faces: &mut objects.rail_faces,
                executive: &s.executive,
                extended: None,
            };
            let (fit, crossings) = FilletSolver::rails_fit_their_faces_with_crossings_with_ops(
                live_solver_ops(live),
                k,
                objects.target,
                &mut objects.pseudo,
                &mut context,
                true,
            )?;
            Ok((fit, crossings, tolerance))
        })
        .unwrap()
    }

    /// The #2175 chamfer (0.5, bevelled corners) judged, its back-face rail (the one on the
    /// plane y = 22.5) started `turn` of the way along its own parameter from where it
    /// starts.
    fn chamfer_judged(k: &mut Kernel, turn: f64) -> (RailsFit, Vec<PassedCrossing>, f64) {
        let mut b = body(k);
        let e = rim(k, &b);
        let mut rotate = |k: &Kernel, pseudo: &mut FilletBrep, rails: &[EdgeId]| {
            if turn == 0.0 {
                return;
            }
            let back = *rails
                .iter()
                .find(|&&r| {
                    let c = crate::topology::edge::curve(pseudo.brep(), r)
                        .unwrap()
                        .unwrap();
                    (c.evaluate_point(k, 0.25).unwrap().y - 22.5).abs() < 1e-9
                })
                .unwrap();
            start_rail_at(k, pseudo, back, turn);
        };
        judged(
            k,
            &mut b,
            &[e],
            0.5,
            FilletSurfaceGeneratorType::Linear,
            true,
            &mut rotate,
        )
    }

    /// Move the start of the closed circular rail `rail` to its point `turn` of the way
    /// along its parameter: the circle turned about its own axis (the same point set), and
    /// the rail edge's vertices moved with it. The rail carries no UV trim curve on its mate
    /// here, so there is none to move with it.
    fn start_rail_at(k: &Kernel, pseudo: &mut FilletBrep, rail: EdgeId, turn: f64) {
        let brep = pseudo.brep_mut();
        let primary = crate::topology::edgeuse::p1::primary_edgeuse(brep, rail)
            .unwrap()
            .unwrap();
        let mate = crate::topology::edgeuse::p1::mate(brep, primary)
            .unwrap()
            .unwrap();
        assert!(crate::topology::edgeuse::p1::uv_trim_curve(brep, mate)
            .unwrap()
            .0
            .is_none());
        let mut curve = crate::topology::edge::curve(brep, rail)
            .unwrap()
            .unwrap()
            .clone();
        let at = |c: &Curve, t: f64| c.evaluate_point(k, t).unwrap();
        let (p0, p1, p2) = (
            at(&curve, 0.0),
            at(&curve, 1.0 / 3.0),
            at(&curve, 2.0 / 3.0),
        );
        // the circle's centre and axis: the circumcentre of three of its points,
        // p0 + (|a|^2 (b x n) + |b|^2 (n x a)) / (2 |n|^2)
        let (a, b) = (p1 - p0, p2 - p0);
        let n = a.cross(b);
        let centre = p0 + (b.cross(n) * a.dot(a) + n.cross(a) * b.dot(b)) * (0.5 / n.dot(n));
        let axis = n.unitize().unwrap();
        let q = at(&curve, turn);
        let (u, v) = (p0 - centre, q - centre);
        let angle = det::atan2(axis.dot(u.cross(v)), u.dot(v));
        let mut turned = crate::geom::axis2_placement::Axis2Placement::default();
        turned.init();
        turned.rotate_about_axis_at_point(angle, centre, axis);
        curve.transform(k, &turned, None).unwrap();
        let start = at(&curve, 0.0);
        assert!(start.distance(q) < 1e-9, "{start:?} for {q:?}");
        let radius = u.length();
        for i in 0..8 {
            let p = at(&curve, f64::from(i) / 8.0);
            assert!(((p - centre).length() - radius).abs() < 1e-9);
            assert!(axis.dot(p - centre).abs() < 1e-9);
        }
        brep.edge_mut(rail).unwrap().curve = Some(curve);
        let (first, last) = crate::topology::edge::start_end_vertices(brep, rail).unwrap();
        for vertex in [first, last].into_iter().flatten() {
            brep.vertex_mut(vertex).unwrap().point = q;
        }
    }

    /// tangency-labs/solidcraft#17646: the #2175 chamfer's back-face rail started inside its
    /// run off the face round the far side (where it starts on SolidCraft's kernel) and on
    /// the face: the rails check finds the same of the rails either way. Before, that run
    /// was two pieces at the first start, each passed over as past an end, and one run at
    /// the second, judged off its face (`left_across` and `return_across` one entry longer).
    #[test]
    fn the_back_face_rail_is_judged_the_same_wherever_it_starts() {
        let mut k = solidcraft_kernel();
        let (inside_run, _, _) = chamfer_judged(&mut k, 0.0);
        let mut k = solidcraft_kernel();
        let (on_face, _, _) = chamfer_judged(&mut k, 0.68);
        assert_eq!(inside_run, on_face);
    }

    /// tangency-labs/solidcraft#17646: the one crossing the #2175 chamfer's rails check
    /// passes is the back-face rail's crossing of the bottom face's edge, at
    /// (4.736, 22.5, 0), passed to the bottom end of the rim, (2.5, 22.5, 0). The End there
    /// is at a smooth vertex: it judges the rail on to its end on the cap plane, and refuses
    /// the chamfer (`tests/issue_2175_chamfer_rail_past_tangent_rim_end.rs`), on both kernels.
    #[test]
    fn the_chamfer_s_crossing_is_passed_to_the_bottom_end() {
        for kernel in [solidcraft_kernel, Kernel::default] {
            let mut k = kernel();
            let (fit, crossings, _) = chamfer_judged(&mut k, 0.0);
            assert!(fit.fit && !fit.wraps_past_both_ends, "{fit:?}");
            let [crossing] = crossings.as_slice() else {
                panic!("{crossings:?}");
            };
            assert!(crossing.point.distance(Point3::new(4.736, 22.5, 0.0)) < 1e-3);
            let b = body(&mut k);
            let e = rim(&k, &b);
            let ivl = b.edge(e).unwrap().interval;
            let t = if crossing.end == 0 {
                ivl.min()
            } else {
                ivl.max()
            };
            let end = crate::topology::edge::curve(&b, e)
                .unwrap()
                .unwrap()
                .evaluate_point(&k, t)
                .unwrap();
            assert!(end.distance(Point3::new(2.5, 22.5, 0.0)) < 1e-9, "{end:?}");
        }
    }

    /// #36093 review: a 40 mm strip, 30 high, whose far side is one spline 10 off the picked edge
    /// with two waves in it: a wide one 8 off and a narrow one about 6 off, whose bottom lies
    /// between two of the 32 even steps the size search takes along an edge. The round stays on the
    /// top face up to the narrow wave, found here by reading the spline at 200,000 places. The code
    /// before answered the wide wave's 8, a size whose rail runs off the face at the narrow one.
    #[test]
    fn a_round_beside_a_wavy_edge_is_sized_by_its_deepest_wave() {
        const N: usize = 121;
        let mut k = solidcraft_kernel();
        let p = Point3::new;
        let far = |j: usize| match j {
            20..=30 => 8.0,
            85 => 4.0,
            _ => 10.0,
        };
        let along: Vec<Point3> = (0..N)
            .map(|j| p(40.0 - 40.0 * j as f64 / (N - 1) as f64, far(j), 0.0))
            .collect();
        let spline = Curve::from(crate::primitive::api_curves::create_curve(&along).unwrap());
        let whole = spline.natural_interval();
        let y = |t: f64| {
            let at = whole.min() + t * (whole.max() - whole.min());
            spline.evaluate_point(&k, at).unwrap().y
        };
        let want = (0..=200_000)
            .map(|j| y(f64::from(j) / 200_000.0))
            .fold(f64::MAX, f64::min);
        let steps = (0..=32)
            .map(|j| y(f64::from(j) / 32.0))
            .fold(f64::MAX, f64::min);
        assert!(
            want < 6.1 && steps > 7.9,
            "the case: {want}, at the steps {steps}"
        );
        let seg = |a: Point3, b: Point3| Curve::from(create_line_segment(a, b).unwrap());
        let sides = [
            seg(p(0.0, 0.0, 0.0), p(40.0, 0.0, 0.0)),
            seg(p(40.0, 0.0, 0.0), p(40.0, 10.0, 0.0)),
            spline,
            seg(p(0.0, 10.0, 0.0), p(0.0, 0.0, 0.0)),
        ];
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let mut b =
            create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 30.0, true).unwrap();
        let middle = p(20.0, 0.0, 30.0);
        let edge = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                let near = edge_closest_point(&k, &b, e, middle).unwrap();
                near.closest.distance < 1e-9
            })
            .unwrap();
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_constant_radius_edges(&mut k, &[edge], 9.0, 1, 1, 1.0)
            .unwrap();
        let solver = s.executive.solvers[0];
        let fit = s
            .objects
            .creation_largest_size_on_its_faces(&mut k, solver, None)
            .unwrap()
            .unwrap();
        assert!((fit.size - want).abs() < 1e-6, "{} vs {want}", fit.size);
    }

    /// The fork's tangent-end peg (`tests/fork_856b54e_tangent_end.rs` builds the same): a bar
    /// 40 x 16 x 10 whose far end is a half disc R 8 about (40, 8), with a disc R 8 standing
    /// 10 on its top about the same axis.
    fn peg(k: &mut Kernel) -> Brep {
        let p = Point3::new;
        let seg = |a: Point3, b: Point3| Curve::from(create_line_segment(a, b).unwrap());
        let bar = [
            seg(p(0.0, 0.0, 0.0), p(40.0, 0.0, 0.0)),
            Curve::from(create_arc(p(40.0, 8.0, 0.0), 8.0, -90.0, 90.0).unwrap()),
            seg(p(40.0, 16.0, 0.0), p(0.0, 16.0, 0.0)),
            seg(p(0.0, 16.0, 0.0), p(0.0, 0.0, 0.0)),
        ];
        let refs: Vec<Option<&Curve>> = bar.iter().map(Some).collect();
        let bar = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, true).unwrap();
        let disc = [Curve::from(
            crate::primitive::api_curves::create_circle(p(40.0, 8.0, 10.0), 8.0).unwrap(),
        )];
        let refs: Vec<Option<&Curve>> = disc.iter().map(Some).collect();
        let disc = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, true).unwrap();
        crate::boolean::api_brep::boolean_union(k, bar, disc).unwrap()
    }

    /// The peg's front top edge, (0, 0, 10) to (40, 0, 10).
    fn front_top(b: &Brep) -> EdgeId {
        let found: Vec<EdgeId> = b
            .edge_list()
            .iter()
            .copied()
            .filter(|&e| {
                let (s, t) = crate::topology::edge::start_end_vertices(b, e).unwrap();
                let s = b.vertex(s.unwrap()).unwrap().point;
                let t = b.vertex(t.unwrap()).unwrap().point;
                (s.z - 10.0).abs() < 1e-9
                    && (t.z - 10.0).abs() < 1e-9
                    && s.y.abs() < 1e-9
                    && t.y.abs() < 1e-9
                    && (s.x - t.x).abs() > 30.0
            })
            .collect();
        let [e] = found.as_slice() else {
            panic!("{found:?}");
        };
        *e
    }

    /// The peg's kernel (`tests/fork_856b54e_tangent_end.rs`).
    fn peg_kernel() -> Kernel {
        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = true;
        k.fixes.fillet_chamfer_cone_on_arc = true;
        k
    }

    /// tangency-labs/solidcraft#17646: the peg's front round (2) ends at a tangent end
    /// (`generic-blend.md` §3.1): the front face runs tangent into the end cylinder across the
    /// seam T at x = 40. The rails check passes the front-face rail's crossing of T at
    /// (40, 0, 8), in span, heading out past the edge's end (40, 0, 10). The End builds its
    /// end curve outward from that event: in the round built, its rail end on T is that
    /// crossing, within the solver's 3D tolerance.
    #[test]
    fn the_front_round_s_crossing_is_its_tangent_end_s_rail_end() {
        let mut k = peg_kernel();
        let mut b = peg(&mut k);
        let e = front_top(&b);
        let (fit, crossings, tolerance) = judged(
            &mut k,
            &mut b,
            &[e],
            2.0,
            FilletSurfaceGeneratorType::Circular,
            false,
            &mut |_, _, _| {},
        );
        assert!(fit.fit, "{fit:?}");
        let at_t: Vec<&PassedCrossing> = crossings
            .iter()
            .filter(|c| c.point.distance(Point3::new(40.0, 0.0, 8.0)) < 1e-3)
            .collect();
        assert_eq!(at_t.len(), 1, "{crossings:?}");
        // the round built: the result's vertices on T (x = 40 on the front face y = 0)
        let mut k = peg_kernel();
        let mut b = peg(&mut k);
        let e = front_top(&b);
        {
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_constant_radius_edges(&mut k, &[e], 2.0, 1, 1, 1.0)
                .unwrap();
            s.do_fillet(&mut k).unwrap();
        }
        let on_t: Vec<Point3> = crate::topology::brep::p1::vertices(&b, None)
            .unwrap()
            .into_iter()
            .map(|v| b.vertex(v).unwrap().point)
            .filter(|p| (p.x - 40.0).abs() < 1e-6 && p.y.abs() < 1e-6)
            .collect();
        for crossing in at_t {
            assert!(
                on_t.iter().any(|p| p.distance(crossing.point) <= tolerance),
                "{crossing:?} against {on_t:?} (tolerance {tolerance:e})"
            );
        }
    }

    /// If a corner matches [`BlendCornerEvent::TightCornerJoin`] during `create_corners` and
    /// then fails to build during `create_fillet_brep`, the executive disarms the tight-corner
    /// bridges and falls back cleanly to today's rolling-ball `NoRoom` (`BallDoesNotFit`) refusal
    /// naming the tight cylinder's radius `r`.
    #[test]
    fn tight_corner_post_match_build_failure_falls_back_to_ball_does_not_fit() {
        use crate::blend::blend_corner::BlendCornerEvent;
        use crate::blend::fillet_executive::p3::NoRoomReason;
        use crate::blend::fillet_geom::p1::FilletErrorType;
        use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p1::edges as brep_edges;
        use crate::topology::edge;

        let mut k = Kernel::default();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();

        let pick_edge = |k: &Kernel, b: &Brep, target: [f64; 3]| -> EdgeId {
            let pt = Point3::new(target[0], target[1], target[2]);
            brep_edges(b, None)
                .unwrap()
                .into_iter()
                .min_by(|&a, &c| {
                    let dist = |e: EdgeId| {
                        let crv = edge::curve(b, e).unwrap().unwrap();
                        let ivl = edge::interval(b, e).unwrap();
                        crv.evaluate_point(k, ivl.evaluate(0.5))
                            .unwrap()
                            .distance(pt)
                    };
                    dist(a).total_cmp(&dist(c))
                })
                .unwrap()
        };

        let v_edges = [
            pick_edge(&k, &b, [10.0, 10.0, 15.0]),
            pick_edge(&k, &b, [30.0, 10.0, 15.0]),
        ];
        {
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_constant_radius_edges(&mut k, &v_edges, 2.0, 1, 1, 1.0)
                .unwrap();
            s.do_fillet(&mut k).unwrap();
        }

        let mut floor_edges = Vec::new();
        for e in brep_edges(&b, None).unwrap() {
            let Some(c) = edge::curve(&b, e).unwrap() else {
                continue;
            };
            let ivl = edge::interval(&b, e).unwrap();
            let on_floor = [0.0, 0.5, 1.0]
                .iter()
                .all(|&t| (c.evaluate_point(&k, ivl.evaluate(t)).unwrap().z - 10.0).abs() < 1e-4);
            if on_floor
                && edge_bounds_material(&b, e).unwrap()
                && is_concave_edge(&k, &mut b, e).unwrap()
            {
                floor_edges.push(e);
            }
        }
        assert_eq!(floor_edges.len(), 5);

        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        let radii = vec![5.0_f64; floor_edges.len()];
        let xs = vec![FilletSurfaceGeneratorType::Circular; floor_edges.len()];
        s.prepare_per_edge_constant_radius(&mut k, &floor_edges, &radii, &xs, 1, 1.0)
            .unwrap();
        s.create_corners(&k, None).unwrap();

        let matched: Vec<usize> = s
            .objects
            .corners
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                c.blend
                    .is_some_and(|bl| bl.event == BlendCornerEvent::TightCornerJoin)
                    .then_some(i)
            })
            .collect();
        assert_eq!(matched.len(), 4, "two tight corners have 4 Join endpoints");

        // Induce a post-match corner build failure by dropping one corner's bridge payload
        // while keeping its TightCornerJoin event.
        s.objects.corners[matched[0]].tight_corner = None;
        let err = s.create_fillet_brep(&mut k, None);
        assert!(err.is_err(), "broken tight corner must fail");

        let info = s.error_info();
        assert_eq!(
            info.code,
            FilletErrorType::NoRoom as i32,
            "unexpected error code: {}",
            info.comment
        );
        assert_eq!(
            info.no_room_reason(),
            Some(NoRoomReason::BallDoesNotFit),
            "unexpected no_room reason: {}",
            info.comment
        );
        assert!(
            info.comment
                .contains("curves tighter than the rolling ball of radius 5")
                && info.comment.contains("a radius below 2 fits"),
            "unexpected fallback message: {}",
            info.comment
        );
        assert!(
            (s.executive.fit_radius - 2.0).abs() < 1e-9,
            "unexpected fit radius: {}",
            s.executive.fit_radius
        );
    }

    /// #33590's plate, 10 wide (y = 0 to 10), 25 high and up to x = 35, its left side the arc
    /// through (0, 10), (-7.5, 5) and (0, 0), which leaves 134.76 degrees of its circle open
    /// (`solidcore-ops`' `blend` tests build the same); with its bottom edge along y = z = 0, which
    /// ends on that arc, and its vertex at (35, 10, 25), which no blend of that edge reaches.
    fn plate_with_an_arc_turning_back(k: &mut Kernel) -> (Brep, EdgeId, VertexId) {
        let (x, r) = (-25.0 / 12.0, 65.0 / 12.0);
        let end = det::atan2(5.0, -x).to_degrees();
        let curves = [
            line((0.0, 0.0), (35.0, 0.0)),
            line((35.0, 0.0), (35.0, 10.0)),
            line((35.0, 10.0), (0.0, 10.0)),
            Curve::from(create_arc(Vec3::new(x, 5.0, 0.0), r, end, 360.0 - end).unwrap()),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let b = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 25.0, true).unwrap();
        let at = |v: Option<VertexId>| b.vertex(v.unwrap()).unwrap().point;
        let along_the_bottom = |e: &EdgeId| {
            let (s, t) = crate::topology::edge::start_end_vertices(&b, *e).unwrap();
            [at(s), at(t)]
                .iter()
                .all(|p| p.y.abs() < 1e-9 && p.z.abs() < 1e-9)
        };
        let edge = b.edge_list().iter().copied().find(along_the_bottom);
        let away = |v: &VertexId| at(Some(*v)).distance(Point3::new(35.0, 10.0, 25.0)) < 1e-9;
        let vertex = b.vertex_list().iter().copied().find(away);
        let (edge, vertex) = (edge.unwrap(), vertex.unwrap());
        (b, edge, vertex)
    }

    /// #36093 review: a round whose ends take all of the turn its end face leaves open is refused
    /// at no corner, so it is sized over the rounds of every corner, whatever vertex the error info
    /// holds from an earlier note. The round of 10.2 on the plate's bottom, 10 wide, is refused so
    /// and names 10 less the fit margin; with a note at another vertex left on the session before
    /// the call, it names the same size on the same edge. Read as the refusal's own, that vertex
    /// had no round to ask, and no size was named.
    #[test]
    fn the_refusal_for_the_open_turn_names_its_size_whatever_vertex_was_noted_before() {
        use crate::blend::fillet_geom::p1::{FilStatus, FilletErrorType};
        let named = |noted_before: bool| {
            let mut k = solidcraft_kernel();
            let (mut b, edge, away) = plate_with_an_arc_turning_back(&mut k);
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_constant_radius_edges(&mut k, &[edge], 10.2, 1, 1, 1.0)
                .unwrap();
            if noted_before {
                s.executive.error.note_vertex_error(
                    Some(FilletObject::Topology(
                        FilletBody::Target,
                        EntityRef::Vertex(away),
                    )),
                    None,
                    FilStatus::Failure,
                    FilletErrorType::VertexProblem,
                    Some("an earlier note"),
                );
            }
            let result = with_failures_sized(|| s.do_fillet(&mut k));
            assert!(result.is_err(), "{result:?}");
            let refusal = &s.error_info().comment;
            assert!(
                refusal.contains("all of the turn that face leaves open"),
                "another refusal: {refusal}"
            );
            s.fit_size().map(|fit| (fit.size, fit.edge == Some(edge)))
        };
        let (size, on_the_edge) = named(false).unwrap();
        assert!(9.98 < size && size < 10.0 && on_the_edge, "{size}");
        assert_eq!(named(true), Some((size, true)), "after an earlier note");
    }

    #[test]
    fn band_reach_bound_includes_outward_rounding_and_tightens_straight_rail() {
        use crate::geom::extent1d::Extent1d;
        use crate::primitive::api_curves::create_line_segment;
        let k = Kernel::new(&KernelOptions::default());
        // Offset by 1e6 so any origin-frame rounding term would be 1e6x larger than own-frame.
        let shift = Vec3::new(1.0e6, -2.0e6, 5.0e5);
        let width = 2.0_f64;
        let len = 100.0_f64;
        let e0 = Point3::new(0.0, 0.0, 0.0) + shift;
        let e1 = Point3::new(len, 0.0, 0.0) + shift;
        let r0 = Point3::new(0.0, width, 0.0) + shift;
        let r1 = Point3::new(len, width, 0.0) + shift;
        let edge = Curve::from(create_line_segment(e0, e1).unwrap());
        let rail = Curve::from(create_line_segment(r0, r1).unwrap());
        let e_ivl = edge.natural_interval();
        let r_ivl = rail.natural_interval();
        let (rail_reach, w_end) =
            band_reach_bound(&k, &rail, &r_ivl, &r_ivl, &edge, &e_ivl, [e0, e1]).unwrap();
        let exact_reach = std::f64::consts::SQRT_2 * width;
        assert!(
            rail_reach > exact_reach,
            "rail_reach {rail_reach} must strictly exceed sqrt(2)*width {exact_reach} (outward rounding)"
        );
        assert!(
            rail_reach < exact_reach + 1.0e-7,
            "straight-edge reach {rail_reach} must stay near sqrt(2)*width {exact_reach}, not edge length {len}"
        );
        for (i, &w) in w_end.iter().enumerate() {
            assert!(
                w > width && w < width + 1.0e-7,
                "w_end[{i}] = {w} must tightly bound {width} from above"
            );
        }
        // Disjoint AABB distance lower bound must never exceed exact Euclidean distance.
        let mut a = Extent3d::from_point(Point3::new(0.0, 0.0, 0.0));
        a.add_point(Point3::new(1.0, 1.0, 1.0));
        let mut b = Extent3d::from_point(Point3::new(4.0, 5.0, 1.0));
        b.add_point(Point3::new(6.0, 7.0, 2.0));
        let lo = aabb_distance_lower(&a, &b);
        assert!(
            lo <= 5.0 && lo > 5.0 - 1.0e-12,
            "unexpected aabb_distance_lower: {lo}"
        );
        let mut ivl_bad = Extent1d::new();
        let _ = ivl_bad.set_min_max(f64::NAN, 1.0);
        assert!(distance_upper(e0, e1, f64::NAN, 0.0).is_none());
    }
}
