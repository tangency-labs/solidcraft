//! Fillets and chamfers: each a sequence of the kernel's fillet session calls on edges, and
//! corners, taken by their record index.
//!
//! - [`blend`]: edges rounded (circular, curvature-continuous or chord-sized) or chamfered at
//!   equal distances, with the corners named set back, filled or left open; when some rounds
//!   overflow their faces across cliffs and others fit, the overflowing ones go first. With
//!   record picks ([`blend_ordered`]), two rounds that meet at a sharp side edge are mitred or
//!   swept there ([`Turn`]).
//! - [`chamfer_sides`]: edges chamfered with a distance along a face each, and a second
//!   distance or an angle on the other; [`chamfer_sides_facing`] takes the face of each edge
//!   that faces a direction most.
//! - [`fillet_variable`]: one edge rounded with a radius law, from one of its vertices or
//!   ([`fillet_variable_from`]) from its end nearest a point; [`fillet_variable_chain_from`]
//!   a tangent chain with one law along it.
//! - [`edge_faces_along`]: the two faces of an edge with how far each faces a direction, for an
//!   application choosing the face a chamfer's first distance is along.
//! - [`edges_share_wedge`]: whether the faces of some edges all meet at one angle, for an
//!   application grouping the edges of a curvature-continuous blend.
//! - [`tangent_chain`]: the edges a blend of some edges runs on into tangentially, on the
//!   kernel's measures.
//! - [`delete_fillet_chain`]: a round, or a chain of adjacent rounds, removed together, on a copy.
//!
//! The kernel's session is driven as the C API's `round_edges` drove SMLib's executive:
//! the turn, parameters, the set-back vertices, the corners (setbacks set, a chamfer's
//! bevelled), the filleting, then `StitchAndOrient`. The geometry (sizes to offsets, the wedge,
//! the law's curve and its corners, the room) is the kernel's; ops chooses, sequences and maps
//! refusals.
//!
//! Each changes the body it is given, as the kernel does; a refused or failed one leaves it as
//! it came in ([`crate::session`]'s edit wrapper).
//!
//! **The result.** Each runs under a [`Contract`], [`Contract::Closed`] unless asked: a
//! result has faces, and a closed manifold body gives a closed manifold body, by the topology
//! test alone. [`blend_with`] and [`blend_ordered`] take the contract in their options, and
//! under [`Contract::Proved`] prove the body before and the result after; the chamfers by
//! sides and the variable rounds take it in their `_with` forms. The blend corner's Roll-over takes the proof
//! under either contract, once its passes have built: there the proof chooses between two
//! constructions. Proved, a blend also refuses rounds that leave a face whose boundary crosses
//! itself ([`Error::RoundsCross`]); closed, it tests the result as topology only. Under either,
//! a result must pass the validity check at level 2 where the body it was given is a solid that
//! does (`Expect::with_valid`); a corner opened into holes is a sheet and is not held to it.

use std::collections::{HashMap, HashSet};

use solidcore::blend::blend_corner::crossing_ends::{plan as crossing_end_plan, CrossingEndPlan};
use solidcore::blend::blend_corner::join_gap;
use solidcore::blend::blend_corner::mixed_saddle::{
    curved_rim_plan, leaning_rim_plan, mixed_saddle_plan, MixedSaddlePlan,
};
use solidcore::blend::blend_corner::rollover::{
    chain_off_seams, concave_chain, concave_chain_ends, has_end_arc, is_concave_chain,
    notch_chain_rolls_over, RollOver, RollOverKind,
};
use solidcore::blend::blend_corner::separate_ends::{
    plan as separate_end_plan, SectionKind, SeparateEndPlan,
};
use solidcore::blend::blend_corner::{BlendCornerEvent, TurnChoice};
use solidcore::blend::blend_refusal::{
    chain_continuation, chains_among, chord_round_at_tangent_end, corner_touches,
    law_corner_where_it_closes, swallowed_tangent_bridges, BlendRefusal, CornerTouches,
    NotBlendable, SetbackTooShortWhy,
};
use solidcore::blend::blend_setback::keep_curved_fills;
use solidcore::blend::chain_seams::{
    seam_ends_at_a_corner, seam_turns_for_open_round, seam_turns_off_chain,
    seam_turns_off_chain_ends, seam_turns_off_contacts, seam_turns_off_rolled_joins, seams_back,
    sphere_seam_turns_off_chain, sphere_seam_turns_off_corners, sphere_seam_turns_onto_pole_edges,
    turn_seams, turn_seams_for_good, TurnedSeam,
};
use solidcore::blend::chain_touches::{split_smooth_touches, touches_smooth_edges};
use solidcore::blend::chamfer_side::{
    faces_along, faces_along_steady, sides_kept_along_chains, sides_kept_along_chains_tied,
    wedge_at_middle,
};
use solidcore::blend::closed_rim::{turn_rim, RadiiLaw};
use solidcore::blend::contact_crossings::{
    may_cross_seams, rolled_faces, split_at_contact_crossings, split_at_junction_crossings,
    SeamSplit as Split,
};
use solidcore::blend::cut_apart::{only_cut_apart, strip_by_angle, takes_too_much};
use solidcore::blend::definition_check::{BlendFaceKind, BlendFaceLog, MadeBlendFace};
use solidcore::blend::fillet_exact::{BlendQuadric, QuadricKind};
use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::blend::fillet_executive::p3::{
    ErrorInfo, FitKind as KernelFit, FitSize as KernelFitSize, NoRoomReason,
};
use solidcore::blend::fillet_executive::session::{
    is_lone_round, not_noting_narrow_rims, runs_on_across_seams, FilletObject, FilletSession,
    SizedFailure, BAND_CHAIN_TANGENCY,
};
pub use solidcore::blend::fillet_executive::session::{
    take_narrow_rim_chamfer, with_failures_sized,
};
use solidcore::blend::fillet_executive::FilletLaw;
use solidcore::blend::fillet_geom::p1::{FilletCornerType, FilletErrorType};
pub use solidcore::blend::fillet_law::RoundSection;
use solidcore::blend::fillet_law::{ProofWork, RoundingLetBy, RunOn};
use solidcore::blend::fillet_section::section::GN_THUMBWEIGHT_EQUAL_AREA;
use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::blend::fillet_standard_solver::p2::curve_other_run_ons;
use solidcore::blend::fillet_standard_solver::touch_circle::smooth_law_knots_found;
use solidcore::blend::fillet_tangent_rollover::rolled_chord_radius;
use solidcore::blend::foot_touching_rim::{lying_on, middles, plan as touching_rim_plan};
use solidcore::blend::pinched_wall::{
    plan as pinched_wall_plan, plan_run_on as run_on_step_plan, PinchedWall,
};
use solidcore::blend::ride_to_point::{may_ride_to_a_point, split_at_rides, PointRide};
use solidcore::blend::round_room::rounds_cross;
use solidcore::blend::rounds_run_into::rounds_run_into;
use solidcore::blend::seam_pieces::{
    band_seams_asked, chain_off_short_seam_pieces, poles_asked, seam_turns, short_seam_piece_faces,
    swept_walls, watching_poles, watching_seams_to_clear, with_band_seams, with_poles_off,
    with_seam_turns, with_seams_cleared, with_swept_walls, PieceLength, SeamTurns,
};
use solidcore::blend::short_piece::{loosest_vertex, no_piece, told_apart, BlendSize, WorkedFiner};
use solidcore::blend::touching_faces::{plan as touching_plan, round_face, TouchingRound};
use solidcore::error::blend::BlendFailure;
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::intersect::surface_intersector::p3::{noting_knot_stops, without_knot_stops};
use solidcore::kernel::DifferencedSpans;
use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore::query::api_queries::point_distance;
use solidcore::query::edge::edge_faces;
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::surface::procedural_blend::convert::{definition_surface_afresh, face_definition};
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::brep::p2::{is_manifold_solid, ArenaNotifyState};
use solidcore::topology::brep::p3::{brep_copy, brep_copy_mapped, delete_face, DeleteFaceOptions};
use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use solidcore::topology::brep::seam_turn::{join_across_seam, swept_ruling_split};
use solidcore::topology::brep::validation::{check_brep_local, CheckLevel as KernelCheckLevel};
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::face::p2::interior_line_samples;
use solidcore::topology::face::p2::outer_faceuse;
use solidcore::topology::face::p4 as face4;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use solidcore::topology::{NamingScheme, Snapshot};
use solidcore::{Brep, EntityRef, Kernel, SolidError, Vec3};
use solidcore_convert::brep::{to_kernel_unchecked, to_record, Unsupported};

use crate::body::{
    finish, finish_under, judged_between_calls, Body, Contract, Expect, FinishJudge, Proof,
};
use crate::error::{reads_alike, status};
use crate::session::{
    answer, ask_body, measure_body, measure_body_taken, read_body, read_held, with_body,
};
use crate::tangent::Chain;
use crate::{Error, FitKind, RefusedAt, Result, RoomReason, Unblendable, UncertifiedWhy};

mod apex_cone;
mod attempt_features;
mod ball_filled;
mod band_features;
mod bore_cone;
mod carry_on;
mod consume;
mod exact_round;
mod fill_past_flat;
mod fill_to_mitre;
mod flared_mouths;
mod joint_corner;
mod past_opening;
mod past_voids;
mod recess_rim;
mod resize;
mod rim_cone;
mod rim_round;
mod room;
mod round_into_wall;
mod sized_cut;
mod strip_under_round;
mod taken_whole;
mod wall_carried_down;
pub use band_features::{lost_beside, with_bores_unread, BandFeatureKind};
pub use bore_cone::chamfer_size_estimate;
pub use carry_on::{
    blend_over_holes, carry_on, carry_on_loop, fill_past_rim, roll_on_end, Carried, CarryOnBool,
    CarryOnOps, Lids, OverHoles, PastTurn, StepCause, StepFailure,
};
pub use flared_mouths::{chamfer_reaches, flares_run_on, may_have_cones};
pub use past_voids::with_voids_kept;
pub use resize::{
    remove_blends, resize_blend, NotABlendWhy, RemovedBlends, ResizeRefusal, Resized,
};
pub use rim_cone::chamfer_end_by_cone;
pub use room::{band_room, face_widths_ordered, BandRoom, EndRoom, Room};
pub use solidcore::blend::carried_face::EndRound;
pub use solidcore::blend::fit_search::{
    candidate_under, fit_step, largest_that_fits, largest_that_fits_beside, largest_that_fits_near,
    largest_that_serves, largest_that_serves_beside, FitRefusal, FitSearch, FIT_CANDIDATES,
};

/// A fillet chain removed from a copy, with the input record entities that survive the edit.
#[derive(Debug)]
pub struct RemovedFilletChain {
    /// The rebuilt body's record, in canonical order.
    pub record: solidcore_record::brep::Brep,
    /// Each result face's input record index. Removing a chain never creates a face.
    pub face_sources: Vec<usize>,
    /// Each result edge's input record index when its kernel identity has one unambiguous source.
    pub edge_sources: Vec<Option<usize>>,
}

/// Remove the selected round, or chain of rounds, as one edit. `faces` names faces in the
/// input record's `order`. An empty selection gives `None` before index validation; otherwise
/// `None` if the kernel does not recognize a removable fillet. The edit uses a copy.
///
/// # Errors
/// [`Error::Argument`] for an invalid or repeated index.
/// Copying, removal, the solid check and record conversion can also return errors.
pub fn delete_fillet_chain(
    body: &Body,
    order: &crate::Order,
    faces: &[usize],
) -> Result<Option<RemovedFilletChain>> {
    if faces.is_empty() {
        return Ok(None);
    }
    let (copy, input) = body.copy_with_order(order)?;
    let selected = each_once(&input.faces, faces)?;
    let mut brep = copy.into_inner();
    // the faces beside the selected ones: a cap across a round's end that the removal leaves
    // with no area goes with the round
    let mut beside = HashSet::new();
    let made = crate::session::run_on("delete_fillet_chain", &[("brep", body)], |k| {
        for &f in &selected {
            for e in face4::edges(&brep, f, None, false, None)? {
                beside.extend(edge::faces(&brep, e, None)?);
            }
        }
        let expect = Expect::under(k, &mut brep, Proof::default(), Contract::Closed)?;
        let editing = brep.editing_enabled();
        brep.set_editing_enabled(true);
        let removed =
            solidcore::blend::fillet_removal::delete_fillet_faces(k, &mut brep, &selected, None);
        brep.set_editing_enabled(editing);
        match removed {
            Ok(()) => Ok(finish_under(k, brep, expect, Contract::Closed)?.map(|(b, _)| Some(b))),
            Err(e) if e.kind() == solidcore::error::ErrorKind::NotARemovableFillet => Ok(Ok(None)),
            Err(e) => match failure(&e) {
                Some(why) => Ok(Err(crate::session::noted(&e, why))),
                None => Err(e),
            },
        }
    })??;
    let Some(made) = made else { return Ok(None) };
    let (record, output) = Body::new(made).to_record()?;
    // Both orders describe the very same copy, before and after the edit. Only the selected
    // faces, and faces beside them, may have gone; every remaining face must be one that was
    // there before.
    let mut originals = input.record_faces();
    for face in selected {
        originals.remove(&face);
    }
    let face_sources = output
        .faces
        .iter()
        .map(|f| originals.remove(f).map(|i| i as usize))
        .collect::<Option<Vec<_>>>()
        .ok_or(Error::Exception)?;
    if originals.keys().any(|f| !beside.contains(f)) {
        return Err(Error::Exception);
    }
    // More than one record edge can represent one kernel edge where solids touch. Its
    // identity alone cannot tell which piece survived in the output record.
    let mut edges = HashMap::new();
    for (i, edge) in input.edges.iter().enumerate() {
        edges
            .entry(*edge)
            .and_modify(|source| *source = None)
            .or_insert(Some(i));
    }
    let edge_sources = output
        .edges
        .iter()
        .map(|e| edges.get(e).copied().flatten())
        .collect();
    Ok(Some(RemovedFilletChain {
        record,
        face_sources,
        edge_sources,
    }))
}

/// The largest size, setback or radius the operations take.
pub const MAX_SIZE: f64 = 1e6;

/// The most control radii a radius law takes.
pub const MAX_LAW_RADII: usize = 100;

/// What [`blend`] makes along each edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// A rolling ball's round (circular section), the size its radius.
    Round,
    /// The curvature-continuous round: the Gⁿ section of order 2 at the equal-area thumbweight,
    /// the size the radius of the ball whose area it takes off.
    Curvature,
    /// A circular round sized by the width of its chord.
    Chord,
    /// A chamfer at equal distances from the edge along both faces, the size the distance; its
    /// corners are bevelled.
    Chamfer,
}

/// What [`blend`] does with the corners it sets back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corners {
    /// Filled, as the kernel builds them.
    Filled,
    /// Removed: each set-back corner's patch taken off, its hole returned ([`Hole`]).
    Open,
}

/// How two rounds of [`blend_ordered`] turn where they meet at a sharp side edge on a face
/// they share (a boss's base at its upright edges, a pocket's floor at its corners): the blend
/// corner's Turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    /// The rounds run on to where they cross and meet there in a crease.
    #[default]
    Mitre,
    /// Each round ends on its section through the side edge, and the corner's face is that
    /// section revolved about the side edge, tangent to both rounds: between planes at a
    /// straight side edge, a torus. For [`Blend::Round`] only.
    Swept,
    /// Each turn is [`Turn::Swept`] where the kernel builds it (the rolling ball can pass the
    /// side edge: it and the rounds differ in convexity, and the rounds are constant, of one
    /// radius, at a straight side edge square to them) and [`Turn::Mitre`] where it does not.
    /// Decided per corner before anything is built; where the blend with those turns does not
    /// build (a swept turn that leaves a round no room beside another of its corners), the
    /// blend is mitred, so it is never refused where the mitre would have been made. Chamfers,
    /// which have no swept turn, are mitred.
    Auto,
    /// Every turn [`Turn::Mitre`]; only where that blend does not build (its rounds' mitre is
    /// refused or fails, a size too large included) is it built again with [`Turn::Auto`]'s turns,
    /// so it is never refused where Auto builds. Where neither builds, the refusal is the mitre's,
    /// or of two size refusals the one with the larger largest fit. Where the mitre builds this is
    /// the mitre, as fast. Blends other than [`Blend::Round`], which have no swept turn, are
    /// mitred.
    MitreFirst,
}

/// Per-edge turn rule when one blend re-runs edges from several earlier operations together
/// ([`blend_with_turns`], [`blend_ordered_with_turns`]): at a two-round sharp-side-edge Turn
/// corner, the corner takes the [`Turn`] of whichever blended edge meeting there carries the
/// highest `group` (so earlier rounds keep their own turn choice at corners they already
/// formed, while corners formed by or meeting a later group take the later group's choice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeTurn {
    /// How turns owned by this edge's group close.
    pub turn: Turn,
    /// Chronological precedence group (higher wins where two groups meet at one Turn corner).
    pub group: u32,
}

/// Per-edge turn rule at an edge's start and end vertices. Unmerged edges carry the same
/// [`EdgeTurn`] at both ends; when a cleanup merges collinear picks with different turns across a
/// removed split or seam vertex, each surviving outer endpoint keeps its owning pick's rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EdgeEndTurns {
    start: EdgeTurn,
    end: EdgeTurn,
}

impl EdgeEndTurns {
    fn uniform(turn: EdgeTurn) -> Self {
        Self {
            start: turn,
            end: turn,
        }
    }

    fn has_swept(self) -> bool {
        self.start.turn == Turn::Swept || self.end.turn == Turn::Swept
    }

    fn max_turn(self) -> EdgeTurn {
        let rank = |t: Turn| match t {
            Turn::Mitre => 0_u8,
            Turn::MitreFirst => 1,
            Turn::Auto => 2,
            Turn::Swept => 3,
        };
        if (self.end.group, rank(self.end.turn)) > (self.start.group, rank(self.start.turn)) {
            self.end
        } else {
            self.start
        }
    }
}

fn any_swept(turn: Turn, edge_turns: &[EdgeTurn]) -> bool {
    if edge_turns.is_empty() {
        turn == Turn::Swept
    } else {
        edge_turns.iter().any(|t| t.turn == Turn::Swept)
    }
}

fn any_mitre_first(turn: Turn, edge_turns: &[EdgeTurn]) -> bool {
    if edge_turns.is_empty() {
        turn == Turn::MitreFirst
    } else {
        edge_turns.iter().any(|t| t.turn == Turn::MitreFirst)
    }
}

/// Of a mitre's refusal and a swept turn's, the one to report: the size refusal whose largest
/// fit is larger when both are size refusals, else the mitre's.
fn larger_fit(mitred: Error, swept: Error) -> Error {
    match (&mitred, &swept) {
        (Error::TooLarge { size: m, .. }, Error::TooLarge { size: s, .. }) if s > m => swept,
        _ => mitred,
    }
}

/// `turn` and `edge_turns` with each [`Turn::MitreFirst`] made `to`.
fn mitre_first_as(turn: Turn, edge_turns: &[EdgeTurn], to: Turn) -> (Turn, Vec<EdgeTurn>) {
    let swap = |t: Turn| if t == Turn::MitreFirst { to } else { t };
    (
        swap(turn),
        edge_turns
            .iter()
            .map(|&et| EdgeTurn {
                turn: swap(et.turn),
                group: et.group,
            })
            .collect(),
    )
}

fn any_auto(turn: Turn, edge_turns: &[EdgeTurn]) -> bool {
    if edge_turns.is_empty() {
        turn == Turn::Auto
    } else {
        edge_turns.iter().any(|t| t.turn == Turn::Auto)
    }
}

/// How chamfers close a corner where every edge at a vertex is chamfered between planes (the
/// kernel's blend corner, `solidcore::blend::blend_corner::chamfer`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChamferCorner {
    /// The chamfer planes run on until they meet: the default, so a design saved without a
    /// corner type keeps its corners. Refused where no mitre exists (with the too wide
    /// chamfer's fit at three chamfers). Four or more chamfers close as [`Self::Facet`]
    /// does (the mitre of four or more is not designed).
    #[default]
    Mitre,
    /// The corner is cut off by the plane through the points where the chamfers' rails cross:
    /// a flat facet, a triangle where three chamfers meet. Four or more whose crossings are not
    /// in one plane close as the kernel's corner patch.
    Facet,
}

/// How [`blend_ordered`]'s blends close where they meet; the default is what ops builds without
/// asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlendOptions {
    /// How two rounds turn where they meet at a sharp side edge on a face they share.
    pub turn: Turn,
    /// How chamfers close a corner where every edge is chamfered (for [`Blend::Chamfer`]).
    pub chamfer_corner: ChamferCorner,
    /// What is tested of the body and required of the result ([`Contract::Closed`] unless
    /// asked).
    pub contract: Contract,
    /// Who judges that the result of a blend of a solid that passes the validity check at
    /// level 2 passes it too: the caller's [`FinishJudge`], on the body it keeps of the result,
    /// in place of the level-2 check of the result (which still decides where the judge does
    /// not pass it). `None` (the default): the level-2 check alone.
    pub judge: Option<FinishJudge>,
    /// What a round bigger than a face beside its edge does at that face's far edge
    /// ([`EdgeOverflow::KeepEdges`] unless asked).
    pub edge_overflow: EdgeOverflow,
    /// The caller's own check of the body it hands in found it valid at level 2 (the same
    /// check of the same body: an application that checked the body when it kept it), so the
    /// blend takes that body as checked instead of checking it again for [`Expect::with_valid`].
    /// Only a pass is told: an input the caller has not checked, or that failed, is checked
    /// here as before. Taken once, for the body as it comes in and only while nothing has
    /// written to it ([`Brep::write_stamps`]); a blend of any other body, or of this one once
    /// changed (a second pass, an end piece), checks its own input. `false` (the default):
    /// the input is checked.
    pub input_checked: bool,
    /// Build only a pair of equal rounds that consumes the riser between their treads
    /// (`docs/generic-blend.md`), and refuse anything else with [`Error::NoRoom`]. The pair
    /// places a round elsewhere than the ordinary blend does, so a caller asks for it only once
    /// every ordinary way it has, its own retries included, has refused. `false` (the default):
    /// the ordinary blend.
    pub paired_riser: bool,
    /// (tangency-labs/solidcore#3466) Build a convex blend refused as running into an open run
    /// of walls all square to its face, that its edge runs into at its end, cut off by those
    /// walls carried on ([`round_into_wall::blend_into_walls`]), as the last answer to the
    /// refusal. For a caller's own last try, once its other answers to the refusal (a blend of
    /// the edges one at a time, a face carried on) refuse too. `false` (the default): refused,
    /// as before, and counted ([`square_wall_refusals`]).
    pub square_wall_runs: bool,
}

/// [`square_wall_refusals`].
static SQUARE_WALL_REFUSALS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many times a blend asked without [`BlendOptions::square_wall_runs`] came to a refusal the
/// option answers, on any thread of this process since it started. Up to the first of them a
/// blend asked with the option does what one asked without it does, so a caller whose blend was
/// refused while this did not change has its last try's answer already: the same refusal. (A
/// blend on another thread can only change it needlessly, for one more try.)
#[must_use]
pub fn square_wall_refusals() -> u64 {
    SQUARE_WALL_REFUSALS.load(std::sync::atomic::Ordering::SeqCst)
}

/// What a lone constant round bigger than a face beside its edge does at that face's far
/// edge (#30466, `docs/generic-blend.md` section 3.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EdgeOverflow {
    /// The round keeps the far edge: the ball stays tangent to the other face and passes
    /// through the edge, so the edge and the face beyond it stay where they are.
    #[default]
    KeepEdges,
    /// The round rolls past the far edge on the face continued and is trimmed at its crease
    /// with the face beyond, swallowing the edge (how designs saved before #30466 were built).
    RollPast,
    /// As [`Self::KeepEdges`], and a concave round, alone or of several edges, whose contact line
    /// leaves its face partway across a sharp convex edge and comes back across it rolls on that
    /// edge between the two crossings, where it is refused without (#16948). So does one whose
    /// face closes to a point at the end of the picked edges, the face's sharp edge there tangent
    /// to them: from where its contact line reaches that edge up to the point, where the round
    /// fades out. Asked only to build again a round that was refused and left such a ride out
    /// ([`edge_rides_left`]): a round that builds without it keeps its result.
    RideEdges,
}

impl EdgeOverflow {
    /// Whether a lone round keeps the far edge of a face it is bigger than.
    fn keeps_edges(self) -> bool {
        self != Self::RollPast
    }
}

/// A corner set back: its vertex and the setback along each of its edges.
/// The vertex indexes the native list for [`blend`], or the supplied record order for
/// [`blend_ordered`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetBack {
    /// The corner's vertex.
    pub vertex: usize,
    /// How far back along each of its edges the rounds stop.
    pub distance: f64,
}

/// One edge round an opened corner's hole: the face beside it outside the hole, and whether
/// that face's boundary, run counter-clockwise about its outward normal, runs the edge from
/// its start vertex to its end. Indices are the result's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoleEdge {
    /// The edge.
    pub edge: usize,
    /// The face beside it, outside the hole.
    pub face: usize,
    /// Whether that face runs the edge from its start to its end.
    pub forward: bool,
}

/// An opened corner's hole: its edges in order, each starting where the one before ends.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Hole {
    /// The edges round the hole.
    pub edges: Vec<HoleEdge>,
}

/// What [`blend`] reports besides the blended body.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Blended {
    /// Per edge asked, whether a larger round that overflowed its faces and went first removed
    /// it whole (nothing of it was left to round). An asked edge that the blend joined into
    /// another before rounding (a short seam piece, or a pick through a vertex where only splits
    /// meet) reports `false`: the edge it joined carries the flag.
    pub dropped: Vec<bool>,
    /// With [`Corners::Open`], each set-back corner's hole, in the setbacks' order (none
    /// otherwise).
    pub holes: Vec<Hole>,
    /// The faces the blend made, by index in the result's native face list. These
    /// include the rounds, chamfers, corners and flat ends of stopped run-outs.
    /// Other faces belong to the body, kept or cut back.
    pub made: Vec<usize>,
}

/// The second size of [`chamfer_sides`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChamferSecond {
    /// The distance back along the other face.
    Distance(f64),
    /// The chamfer's angle to the first face, in radians, between 0 and pi.
    Angle(f64),
}

/// A size, setback or radius: finite, positive, at most [`MAX_SIZE`].
fn size_ok(x: f64) -> bool {
    x.is_finite() && x > 0.0 && x <= MAX_SIZE
}

/// Whether an index of `edges` is there more than once.
fn index_repeated(edges: &[usize]) -> bool {
    edges
        .iter()
        .enumerate()
        .any(|(i, e)| edges.iter().take(i).any(|x| x == e))
}

/// The entity of `list` that record index `i` names, each once in `out`. The kernel's own
/// order until the record's canonical order (the conversion's `Order`) takes its place.
pub(crate) fn each_once<T: Copy + PartialEq>(list: &[T], indices: &[usize]) -> Result<Vec<T>> {
    let mut out: Vec<T> = Vec::new();
    for &i in indices {
        let x = list.get(i).copied().ok_or(Error::Argument)?;
        if out.contains(&x) {
            return Err(Error::Argument);
        }
        out.push(x);
    }
    Ok(out)
}

/// A refusal of the session, or of one set-back corner it does not set back (its index among
/// the setbacks).
#[derive(Debug)]
enum Refused {
    Corner(usize),
    Error(Error),
}

impl From<Error> for Refused {
    fn from(e: Error) -> Refused {
        Refused::Error(e)
    }
}

/// What the session makes along the edges, with each edge's size.
#[derive(Clone, Copy)]
enum Section<'a> {
    Round(&'a [f64]),
    Curvature(&'a [f64]),
    Chord(&'a [f64]),
    /// A radius law; the size is its larger end radius.
    Variable(f64),
    /// A tangent conic between rails at the two setbacks.
    Conic {
        sizes: &'a [ChamferSize],
        along: &'a [FaceId],
    },
    /// Chamfers by their sizes, each first size along the face named (empty: the blend edge
    /// use's).
    Chamfer {
        sizes: &'a [ChamferSize],
        along: &'a [FaceId],
    },
}

impl Section<'_> {
    const fn chamfer(self) -> bool {
        matches!(self, Section::Chamfer { .. })
    }

    /// Whether a refusal is not tried again with the vertices of smooth touching edges set
    /// apart ([`pass_or_touches_apart`]): a chamfer, or a curvature round (#42324).
    const fn skips_touches_apart(self) -> bool {
        matches!(self, Section::Chamfer { .. } | Section::Curvature(_))
    }

    /// The size along each of `edges`; `None` for a radius law.
    fn sizes(self, edges: &[EdgeId]) -> Vec<Option<BlendSize>> {
        let at = |i: usize| match self {
            Section::Round(radii) | Section::Curvature(radii) => {
                radii.get(i).map(|&r| BlendSize::Ball(r))
            }
            Section::Chord(chords) => chords.get(i).map(|&c| BlendSize::Chord(c)),
            Section::Variable(_) => None,
            Section::Conic { sizes, along } | Section::Chamfer { sizes, along } => {
                sizes.get(i).map(|&size| BlendSize::Setbacks {
                    size,
                    along: along.get(i).copied(),
                })
            }
        };
        (0..edges.len()).map(at).collect()
    }
}

/// The session's overflow-first switches ([`blend_edges`]): with them it stops, nothing
/// built, when blends of several edges overflow their faces across cliffs (or, `classify_only`,
/// always), and reports the overflowing edges and the pairs that stay together.
#[derive(Clone, Copy)]
struct Overflow {
    classify_only: bool,
}

/// Why a stopped overflow-first call stopped.
#[derive(Clone, Default)]
struct Stopped {
    /// The edges whose blends overflow, when the session stopped for them.
    overflow: Option<Vec<EdgeId>>,
    /// Pairs that must stay in the same pass, at a mitre or at an overflowing end.
    coupled: Vec<[EdgeId; 2]>,
    /// Additional tangent pairs, used only if the original overflow split refuses.
    tangent: Vec<[EdgeId; 2]>,
    /// The Roll-over corners the corners step refused, with [`RollOverStep::Classify`].
    roll_overs: Vec<RollOver>,
    /// The edges of each two blends whose bands cross only past free ends of their edges, two
    /// by two, where that was the band check's only refusal (the kernel's
    /// `FilletSession::bands_crossing_past_ends`, #22798); and of each two whose rails lie on
    /// each other's run-ons past free ends, where the session then failed
    /// (`FilletSession::run_ons_along_rails`, #24996). Built in turns either way.
    crossing: Vec<EdgeId>,
    /// The kernel's `FilletSession::bands_meeting_at_free_ends` (#19967), for chamfers.
    meeting: Vec<EdgeId>,
}

/// The kernel's reason for a blend too large, as ops names it; `None` for the reasons it does
/// not name (the cliff overflow's own refusals).
fn room_reason(r: NoRoomReason) -> Option<RoomReason> {
    use RoomReason as R;
    Some(match r {
        NoRoomReason::BallDoesNotFit => R::BallDoesNotFit,
        // the crease trim's refusal: the blend runs off its face across a tangent edge onto
        // the face beyond, which would need a crease
        NoRoomReason::RailLeavesFace
        | NoRoomReason::CreaseAcrossTangentEdge
        | NoRoomReason::ConcaveOverflow
        | NoRoomReason::OverflowWithConcaveBlend
        | NoRoomReason::OverflowWithRollover
        | NoRoomReason::OverflowWithGlobalMerge => R::RailLeavesFace,
        NoRoomReason::ChamferOffsetsUnavailable => R::ChamferOffsetsUnavailable,
        NoRoomReason::FaceConsumed => R::FaceConsumed,
        NoRoomReason::BandsOverlap => R::BandsOverlap,
        NoRoomReason::BallsFold => R::BallsFold,
        NoRoomReason::OffsetFolds => R::OffsetFolds,
        NoRoomReason::CutsThePart => R::CutsThePart,
        NoRoomReason::BreaksThrough => R::BreaksThrough,
        NoRoomReason::OffsetCollapses => R::OffsetCollapses,
        NoRoomReason::CornersTakeWholeEdge => R::CornersTakeWholeEdge,
        NoRoomReason::OverflowKeepsNothing => R::OverflowKeepsNothing,
        NoRoomReason::EndPassesOverEndFace => R::EndPassesOverEndFace,
        NoRoomReason::EndOverflowsSideEdge => R::EndOverflowsSideEdge,
        NoRoomReason::RoundIntoMaterial | NoRoomReason::RailRunsPastFaceIntoMaterial => {
            R::RunsIntoMaterial
        }
        NoRoomReason::RailRunsPastUnboundedFace | NoRoomReason::CliffSectionEndNotCut => {
            R::PastFaces
        }
        _ => return None,
    })
}

/// What a fillet session was doing when it failed, for [`session_refusal`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionCall {
    /// The corners step noted a vertex no corner kind handles (`SM_FILERR_CORNER_UNSUPPORTED`
    /// in the session's error info after `create_corners` succeeded): the corner it could not
    /// make stands for a later step's failure, other than one the kernel itself types as not
    /// supported or not ported (which is its own cause).
    pub corner: bool,
    /// The session marks the set-back corners' patches for another patch to replace
    /// (`set_mark_corner_patches`): the kernel's fill is then not the corner, so a setback it
    /// names is not one shown to build.
    pub patches: bool,
    /// The session blends chamfers: a fit of an equal chamfer's offset is given as its distance.
    pub chamfer: bool,
}

/// A refusal of a fillet session ([`session_refusal`]): exactly the refusals it gives, each
/// the [`Error`] variant of the same name and fields ([`From`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// [`Error::TooLarge`]: the largest size that builds, what it sizes, a point at the
    /// middle of the edge it was found for, a point on the limiting face, and why there is no room.
    TooLarge {
        /// The largest size that builds it.
        size: f64,
        /// What the size sizes.
        kind: FitKind,
        /// A point at the middle of the edge it was found for.
        at: Option<[f64; 3]>,
        /// An exact point on the face that limits the size, when the kernel names it.
        face: Option<[f64; 3]>,
        /// Why there is no room.
        why: Option<RoomReason>,
        /// [`Error::TooLarge::below`].
        below: Option<f64>,
    },
    /// [`Error::SetbackTooShort`].
    SetbackTooShort {
        /// The corner's vertex index; `None` where the vertex is no longer the body's.
        vertex: Option<usize>,
        /// The least setback.
        least: f64,
        /// The corner's point, where the kernel's session notes it.
        at: Option<[f64; 3]>,
        /// Whether a setback of `least` builds the corner.
        builds: bool,
        /// [`Error::SetbackTooShort::rails_cross`].
        rails_cross: Option<f64>,
    },
    /// [`Error::NoRoom`]: larger than its faces allow, unsized.
    NoRoom,
    /// [`Error::SetbackUncertified`]: a corner no setback is certified to build.
    SetbackUncertified {
        /// The corner's vertex index; `None` where the vertex is no longer the body's.
        vertex: Option<usize>,
        /// The corner's point, where the kernel's session notes it.
        at: Option<[f64; 3]>,
        /// Which test ruled the setbacks out.
        why: UncertifiedWhy,
    },
    /// [`Error::NoRoomBecause`]: larger than its faces allow, unsized, with the kernel's reason
    /// and its statement of it, and where it was refused.
    NoRoomBecause {
        /// What the blend's size measures.
        kind: FitKind,
        /// Why there is no room.
        why: RoomReason,
        /// The kernel's statement of the refusal.
        said: Option<String>,
        /// Where it was refused.
        at: Option<RefusedAt>,
        /// An exact point on the face that limits it, when the kernel names it.
        face: Option<[f64; 3]>,
    },
    /// [`Error::CornerUnsupported`]: a vertex no corner kind handles, with the kernel's reason
    /// and the vertex's point where its session notes them.
    CornerUnsupported {
        /// The kernel's reason.
        why: Option<String>,
        /// The vertex's point.
        at: Option<[f64; 3]>,
    },
}

impl From<Refusal> for Error {
    fn from(r: Refusal) -> Error {
        match r {
            Refusal::TooLarge {
                size,
                kind,
                at,
                face,
                why,
                below,
            } => Error::TooLarge {
                size,
                kind,
                at,
                face,
                why,
                builds: false,
                below,
            },
            Refusal::SetbackTooShort {
                vertex,
                least,
                at,
                builds,
                rails_cross,
            } => Error::SetbackTooShort {
                vertex,
                least,
                at,
                builds,
                rails_cross,
            },
            Refusal::NoRoom => Error::NoRoom,
            Refusal::SetbackUncertified { vertex, at, why } => {
                Error::SetbackUncertified { vertex, at, why }
            }
            Refusal::NoRoomBecause {
                kind,
                why,
                said,
                at,
                face,
            } => Error::NoRoomBecause {
                kind,
                why,
                said,
                at,
                face,
            },
            Refusal::CornerUnsupported { why, at } => Error::CornerUnsupported { why, at },
        }
    }
}

/// A refusal of a fillet session ([`session_refusal`]), with the edge a sized refusal was
/// found for (or an unsized one with its reason was refused on), until
/// [`SessionRefusal::on`] reads that edge's point.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRefusal {
    refusal: Refusal,
    edge: Option<EdgeId>,
}

impl SessionRefusal {
    /// The refusal, a [`Refusal::TooLarge`] given the point at the middle of the edge its size
    /// was found for (a [`Refusal::NoRoomBecause`], of the edge it was refused on), read on `b`
    /// once the session has let it go. An edge or point that cannot be read leaves the refusal
    /// without a point.
    ///
    /// # Errors
    /// The kernel's failure to evaluate the edge's curve.
    pub fn on(self, k: &Kernel, b: &Brep) -> solidcore::Result<Refusal> {
        Ok(match (self.refusal, self.edge) {
            (
                Refusal::TooLarge {
                    size,
                    kind,
                    face,
                    why,
                    below,
                    ..
                },
                Some(edge),
            ) => Refusal::TooLarge {
                size,
                kind,
                at: edge_point(k, b, edge)?,
                face,
                why,
                below,
            },
            (
                Refusal::NoRoomBecause {
                    kind,
                    why,
                    said,
                    face,
                    ..
                },
                Some(edge),
            ) => Refusal::NoRoomBecause {
                kind,
                why,
                said,
                at: edge_point(k, b, edge)?.map(RefusedAt::Edge),
                face,
            },
            (r, _) => r,
        })
    }
}

/// A failure `e` of the kernel's fillet session `s` (its preparation, corners or filleting) as
/// the refusal it stands for, for an application that drives the session itself: one
/// implementation of the refusal for ops and its callers.
///
/// - A setback too short (the kernel's `BlendRefusal::SetbackTooShort`) is
///   [`Error::SetbackTooShort`] with the least setback, the corner's vertex and point, and
///   whether that setback builds: only where the corner fill's convex or concave test named
///   it and no other patch replaces the fill (`call.patches`). A setback short of where the
///   rails cross names one that passes that test only, so it does not build.
/// - A failure the kernel itself types as not supported or not ported
///   (`SolidError::Unsupported`, `SolidError::Unported`) is its own cause: it is given back
///   (below), whatever an earlier step of the session noted (no room, a fit, an unsupported
///   vertex), since a size or corner noted before it is not what failed.
/// - A blend too large that the kernel sizes (`SolidError::FilletRefused`, or the session's
///   fit under `SM_FILERR_NO_ROOM`) is [`Error::TooLarge`] with the size, what it sizes, and
///   the kernel's reason ([`RoomReason`]), unless the corners step noted an unsupported
///   vertex; a chamfer's fit by radius whose offsets are equal as its
///   distance ([`FilletSession::chamfer_fit`]), or an unsized refusal (below) where it
///   cannot be read so.
/// - Otherwise, a vertex no corner kind handles (noted by the corners step, `call.corner`, or
///   by the failing step) is [`Error::CornerUnsupported`]; a corner no setback is certified to
///   build (the kernel's `BlendRefusal::SetbackUncertified` or `SetbackUncertifiedWithinRails`)
///   is [`Error::SetbackUncertified`] with its vertex, its point and the cause; any other blend
///   too large is [`Error::NoRoomBecause`] where the kernel gives its reason (with a round's note of it in
///   the kernel's words, unless the size the session noted is not a number, and the edge the
///   session noted the refusal on, a point on the limiting face, else the point it noted, where
///   it notes them), else [`Error::NoRoom`] (solidcraft#32866).
///
/// # Errors
/// `e` back, for a failure that is no refusal of the blend's size or corners: a kernel failure
/// (`SolidError::Unsupported`, `SolidError::Unported`, or a status other than
/// `SM_FILERR_NO_ROOM`), which the caller maps as it maps the kernel's failures.
pub fn session_refusal(
    s: &FilletSession<'_>,
    e: SolidError,
    call: SessionCall,
) -> std::result::Result<SessionRefusal, SolidError> {
    session_refusal_in(s, e, call, Names::of(s.target()))
}

/// [`session_refusal`] with its vertex named by its place in `names`.
fn session_refusal_in(
    s: &FilletSession<'_>,
    e: SolidError,
    call: SessionCall,
    names: Names<'_>,
) -> std::result::Result<SessionRefusal, SolidError> {
    let info = s.error_info();
    if let SolidError::BlendRefused {
        refusal: BlendRefusal::SetbackTooShort { vertex, least, why },
        ..
    } = e
    {
        let fill = matches!(
            why,
            SetbackTooShortWhy::ConvexFill | SetbackTooShortWhy::ConcaveFill
        );
        let vertex = names.vertex(vertex);
        let refusal = Refusal::SetbackTooShort {
            vertex,
            least,
            at: info.location.map(|p| [p.x, p.y, p.z]),
            builds: fill && !call.patches,
            rails_cross: (why == SetbackTooShortWhy::RailsCross).then_some(least),
        };
        return Ok(SessionRefusal {
            refusal,
            edge: None,
        });
    }
    let (fit, reason) = match &e {
        SolidError::FilletRefused { fit, reason, .. } => {
            (Some(*fit), reason.or(info.no_room_reason()))
        }
        _ if info.code == FilletErrorType::NoRoom as i32 => (s.fit_size(), info.no_room_reason()),
        _ => (None, None),
    };
    if matches!(
        e,
        SolidError::Unsupported { .. } | SolidError::Unported { .. }
    ) || matches!(e.blend_failure(), Some(BlendFailure::NotCertified { .. }))
    {
        return Err(e);
    }
    if let Some(fit) = fit {
        if !call.corner
            && fit.size.is_finite()
            && (fit.size > 0.0 || (fit.size == 0.0 && s.fit_open_limit().is_some()))
        {
            let kind = match fit.kind {
                KernelFit::Radius => FitKind::Radius,
                KernelFit::Scale => FitKind::Scale,
                KernelFit::Chord => FitKind::Chord,
            };
            let why = match s.failure_sized() {
                Some(SizedFailure::Trim) => Some(RoomReason::PastFacesNotBuilt),
                Some(SizedFailure::CornerVertex) => Some(RoomReason::PastFacesCornerNotBuilt),
                Some(SizedFailure::SideFace) => Some(RoomReason::PastFacesEndNotBuilt),
                None if s.want_of_room_sized() => Some(RoomReason::RailLeavesFaceAtEnd),
                None => reason.and_then(room_reason),
            };
            let site = s.error_site();
            let face = site.face.and(site.at).map(|p| [p.x, p.y, p.z]);
            // the open bound of the fit the session noted, which is not always the fit a
            // typed refusal carries
            let below = s
                .fit_open_limit()
                .filter(|_| s.fit_size().is_some_and(|noted| noted.size == fit.size));
            let refusal = Refusal::TooLarge {
                size: fit.size,
                kind,
                at: None,
                face,
                why,
                below,
            };
            return Ok(SessionRefusal {
                refusal: chamfer_sized(s, call.chamfer, fit.edge, refusal),
                edge: fit.edge,
            });
        }
    }
    let uncertified = uncertified_corner(names, &e);
    let at = info.location.map(|p| [p.x, p.y, p.z]);
    match (
        blend_failure_unsized(info, e, call.corner)?,
        uncertified,
        reason.and_then(room_reason),
    ) {
        // the corner and the cause, which the kernel types
        (Refusal::NoRoom, Some((vertex, why)), _) => Ok(SessionRefusal {
            refusal: Refusal::SetbackUncertified { vertex, at, why },
            edge: None,
        }),
        // the kernel's reason, worded for what the blend's size measures, and where the
        // session noted the refusal (nothing where it noted none, `no_room_without_site`)
        (Refusal::NoRoom, None, Some(why)) => {
            let site = s.error_site();
            let noted_at = site.at.map(|p| [p.x, p.y, p.z]);
            Ok(SessionRefusal {
                refusal: Refusal::NoRoomBecause {
                    kind: if call.chamfer {
                        FitKind::Distance
                    } else {
                        FitKind::Radius
                    },
                    why,
                    // the note's own words, more particular than the reason (every place that
                    // notes no room words it): a round's only, as the notes speak of a rolling
                    // ball. A size the session noted here is none that builds (none above zero,
                    // above), which its words may name: kept where that size is a number
                    said: noted(info)
                        .filter(|_| !call.chamfer && fit.is_none_or(|f| f.size.is_finite()))
                        .map(str::to_owned),
                    // the edge's point once the session lets it go (`SessionRefusal::on`)
                    at: noted_at
                        .filter(|_| site.face.is_none() && site.edge.is_none())
                        .map(RefusedAt::Point),
                    face: noted_at.filter(|_| site.face.is_some()),
                },
                edge: site.edge.map(solidcore::error::TargetEdge::id),
            })
        }
        (refusal, ..) => Ok(SessionRefusal {
            refusal,
            edge: None,
        }),
    }
}

/// The kernel's typed refusal of a corner no setback is certified to build: its vertex by its
/// place in `names` (`None` for one the lists do not hold) and the cause. `None` for any other
/// failure, and for a cause ops has no name for yet.
fn uncertified_corner(names: Names<'_>, e: &SolidError) -> Option<(Option<usize>, UncertifiedWhy)> {
    use solidcore::blend::blend_refusal::SetbackUncertifiedWhy;
    let SolidError::BlendRefused { refusal, .. } = e else {
        return None;
    };
    let (vertex, why) = match *refusal {
        BlendRefusal::SetbackUncertified { vertex, why } => {
            let why = match why {
                SetbackUncertifiedWhy::ConcaveFill => UncertifiedWhy::ConcaveFill,
                SetbackUncertifiedWhy::ConvexFill => UncertifiedWhy::ConvexFill,
                SetbackUncertifiedWhy::PastRoom => UncertifiedWhy::PastRoom,
                SetbackUncertifiedWhy::PieceHoldsEdge => UncertifiedWhy::PieceHoldsEdge,
                SetbackUncertifiedWhy::SpringLeaves => UncertifiedWhy::SpringLeaves,
                _ => return None,
            };
            (vertex, why)
        }
        BlendRefusal::SetbackUncertifiedWithinRails { vertex, reach } => {
            (vertex, UncertifiedWhy::RailsReach { reach })
        }
        _ => return None,
    };
    Some((names.vertex(vertex), why))
}

/// A failure of the session as the operation's: the kernel's refusal of an edge, or of a
/// corner's setback as too long, by its entity's index ([`refused`]), else
/// [`session_refusal`]'s; a failure the kernel states in words ([`failure`]: its typed
/// `BlendFailure`) keeps its class and statement, and only the kernel's other failures are
/// mapped by [`status`].
fn blend_failure(
    s: &FilletSession<'_>,
    e: SolidError,
    call: SessionCall,
    names: Names<'_>,
) -> (Error, Option<EdgeId>) {
    if let SolidError::BlendRefused { refusal, .. } = &e {
        if let Some(error) = refused(names, refusal) {
            return (crate::session::noted(&e, error), None);
        }
    }
    let (kind, operation, class) = (e.kind().code(), e.operation(), e.class());
    let (error, edge) = match session_refusal_in(s, e, call, names) {
        Ok(r) => (r.refusal.into(), r.edge),
        // a failure the kernel states in words says what the session noted of the step too
        Err(e) => (session_failure(s, &e).unwrap_or_else(|| status(e)), None),
    };
    let error = narrowed(s, error);
    (
        crate::session::noted_as(kind, operation, class, error),
        edge,
    )
}

/// Not upstream (#16404): a failure that gives no other reason (an unsupported corner or step,
/// a step of the executive failing, a bare status) where the corners step found a face beside a blended edge closing to a point
/// is that face: no blend of any size fits there. A refusal that names its own reason (a blend
/// too large, no room, a setback too short, a corner no setback builds, or the picked chain's
/// Mixed corner) keeps it.
fn narrowed(s: &FilletSession<'_>, error: Error) -> Error {
    // The picked chain's zero-width cusp (#22151) takes precedence over a face
    // narrowing noted at another endpoint (#16404). Keep its reason and location;
    // generic unsupported corners (including the hole-rim chamfer) still use the
    // face diagnosis below. The corner check has already run in create_corners.
    if matches!(&error, Error::CornerUnsupported { .. })
        && s.error_info().comment == solidcore::blend::blend_corner::mixed::MIXED_ROUNDS_NOT_BUILT
    {
        return error;
    }
    match (s.narrowing_vertex(), &error) {
        (Some(p), e)
            if e.is_generic_kernel_failure()
                || matches!(
                    e,
                    Error::BlendFailed { .. }
                        | Error::Unsupported(..)
                        | Error::CornerUnsupported { .. }
                ) =>
        {
            Error::FaceClosesToPoint {
                at: Some([p.x, p.y, p.z]),
                walls_gap: s.narrowing_walls_gap(),
            }
        }
        _ => error,
    }
}

/// The refusal of a swept turn the corners step noted at its vertex (the blend corner's
/// classification with swept turns on): [`Error::TurnRefused`] with the kernel's reason, without
/// the "Fillet Error:" that says only whose it is, and where it is, and, where the corners
/// step's failure `e` is the kernel's typed refusal of a sharp side edge, that edge's index and
/// the radius it is rounded at first; `None` for a note of another kind, one that gives no
/// reason, or a failure `e` that is not the corners step's refusal (a later vertex's own
/// failure, which an earlier vertex's note does not explain).
fn turn_refusal(s: &FilletSession<'_>, e: &SolidError, names: Names<'_>) -> Option<Error> {
    if !matches!(
        e,
        SolidError::BlendRefused {
            refusal: BlendRefusal::SweptTurnPastSharpEdge { .. },
            ..
        }
    ) && !matches!(e.blend_failure(), Some(BlendFailure::CornerRefused))
    {
        return None;
    }
    let info = s.error_info();
    let room = match info.code {
        c if c == FilletErrorType::NoRoom as i32 => true,
        c if c == FilletErrorType::CornerUnsupported as i32 => false,
        _ => return None,
    };
    let why = info.comment.trim();
    if why.is_empty() {
        return None;
    }
    let why = why
        .strip_prefix("Fillet Error:")
        .map_or(why, str::trim_start)
        .to_owned();
    let (side_edge, least_radius) = match *e {
        SolidError::BlendRefused {
            refusal:
                BlendRefusal::SweptTurnPastSharpEdge {
                    side_edge,
                    least_radius,
                    ..
                },
            ..
        } => (names.edge(side_edge), Some(least_radius)),
        _ => (None, None),
    };
    Some(Error::TurnRefused {
        room,
        why,
        at: info.location.map(|p| [p.x, p.y, p.z]),
        side_edge,
        least_radius,
    })
}

/// The lists a refusal names a body's edges and vertices by: each entity by its place.
#[derive(Clone, Copy)]
struct Names<'a> {
    edges: &'a [EdgeId],
    vertices: &'a [VertexId],
}

impl<'a> Names<'a> {
    /// `b`'s own lists.
    fn of(b: &'a Brep) -> Self {
        Self {
            edges: b.edge_list(),
            vertices: b.vertex_list(),
        }
    }

    /// `e`'s place; `None` for an edge the lists do not hold.
    fn edge(self, e: EdgeId) -> Option<usize> {
        self.edges.iter().position(|&x| x == e)
    }

    /// `v`'s place; `None` for a vertex the lists do not hold.
    fn vertex(self, v: VertexId) -> Option<usize> {
        self.vertices.iter().position(|&x| x == v)
    }
}

/// The kernel's refusal of an edge, or of a corner's setback as too long, as the operation's,
/// its entities by their places in `names` (the session's body, or the body a pass with a seam
/// turn was given); `None` for an entity the lists do not hold, and for a setback too short
/// ([`session_refusal`]'s).
fn refused(names: Names<'_>, refusal: &BlendRefusal) -> Option<Error> {
    let edge = |e: EdgeId| names.edge(e);
    let vertex = |v: VertexId| names.vertex(v);
    Some(match *refusal {
        BlendRefusal::EdgeNotBlendable { edge: e, reason } => Error::EdgeNotBlendable {
            edge: edge(e)?,
            reason: match reason {
                NotBlendable::Smooth => Unblendable::Smooth,
                NotBlendable::NotTwoFaces => Unblendable::NotTwoFaces,
                NotBlendable::Tangent => Unblendable::Tangent,
                NotBlendable::Ambiguous => Unblendable::Ambiguous,
            },
        },
        BlendRefusal::ContinuesInto {
            edge: e,
            continues_into,
            ..
        } => Error::ContinuesInto {
            edge: edge(e)?,
            continues_into: edge(continues_into)?,
        },
        BlendRefusal::RoundTooSmall {
            edge: e,
            turn,
            tolerance,
            smallest_radius,
        } => Error::RoundTooSmall {
            edge: edge(e)?,
            turn,
            tolerance,
            smallest: smallest_radius,
        },
        BlendRefusal::SetbackTooLong {
            vertex: v, largest, ..
        } => Error::SetbackTooLong {
            vertex: vertex(v)?,
            largest,
        },
        BlendRefusal::ChamferAngleTooLarge {
            edge: e,
            angle,
            largest,
        } => Error::ChamferAngleTooLarge {
            edge: edge(e)?,
            angle,
            largest,
        },
        BlendRefusal::LawEndsApart { .. } => Error::Unsupported(
            "a radius law that ends at another radius than it starts at, on a closed edge \
             (give both ends one radius)",
        ),
        _ => return None,
    })
}

/// [`session_refusal`] where the kernel gives no size; `e` back for a failure that is not
/// the blend's.
fn blend_failure_unsized(
    info: &ErrorInfo<FilletObject>,
    e: SolidError,
    corner: bool,
) -> std::result::Result<Refusal, SolidError> {
    if corner || info.code == FilletErrorType::CornerUnsupported as i32 {
        // the reason and the point are the session's note of the vertex; a later step's note
        // over it (`corner` alone) is not the vertex's
        let noted_here = info.code == FilletErrorType::CornerUnsupported as i32;
        Ok(Refusal::CornerUnsupported {
            why: if noted_here {
                noted(info).map(str::to_owned)
            } else {
                None
            },
            at: if noted_here {
                info.location.map(|p| [p.x, p.y, p.z])
            } else {
                None
            },
        })
    } else if info.code != FilletErrorType::NoRoom as i32 {
        Err(e)
    } else {
        Ok(Refusal::NoRoom)
    }
}

/// A chamfer's fit by radius ([`FitKind::Radius`], an equal chamfer's one offset) as the
/// distance that builds, which the kernel reads through the chamfer's definition
/// ([`FilletSession::chamfer_fit`]); one it cannot read so is unsized: [`Refusal::NoRoomBecause`]
/// with the fit's reason and face, where it has a reason, else [`Refusal::NoRoom`]. Any other
/// fit, or a blend that is no chamfer, as it is.
fn chamfer_sized(
    s: &FilletSession<'_>,
    chamfer: bool,
    edge: Option<EdgeId>,
    e: Refusal,
) -> Refusal {
    match e {
        // (the bound is the offset's, not the distance's: not carried)
        Refusal::TooLarge {
            size,
            kind: FitKind::Radius,
            at,
            face,
            why,
            below: _,
        } if chamfer => {
            let fit = KernelFitSize {
                size,
                edge,
                kind: KernelFit::Radius,
            };
            match s.chamfer_fit(fit) {
                Some(size) => Refusal::TooLarge {
                    size,
                    kind: FitKind::Distance,
                    at,
                    face,
                    why,
                    below: None,
                },
                None => match why {
                    Some(why) => Refusal::NoRoomBecause {
                        kind: FitKind::Distance,
                        why,
                        said: None,
                        at: at.map(RefusedAt::Edge),
                        face,
                    },
                    None => Refusal::NoRoom,
                },
            }
        }
        e => e,
    }
}

/// `e` ([`Error::TooLarge`]) with the point at the middle of `edge`, the edge its size was
/// found for ([`Error::NoRoomBecause`]: the edge it was refused on). An edge or point that
/// cannot be read leaves the refusal without a point.
pub fn sized_on(k: &Kernel, b: &Brep, edge: Option<EdgeId>, e: Error) -> solidcore::Result<Error> {
    let Some(edge) = edge else {
        return Ok(e);
    };
    Ok(match e {
        Error::TooLarge {
            size,
            kind,
            face,
            why,
            builds,
            below,
            ..
        } => Error::TooLarge {
            size,
            kind,
            at: edge_point(k, b, edge)?,
            face,
            why,
            builds,
            below,
        },
        Error::NoRoomBecause {
            kind,
            why,
            said,
            face,
            ..
        } => Error::NoRoomBecause {
            kind,
            why,
            said,
            at: edge_point(k, b, edge)?.map(RefusedAt::Edge),
            face,
        },
        e => e,
    })
}

/// The point at the middle of `edge` of `b` (`half_way` along its interval); `None` for an
/// edge or curve that cannot be read.
fn edge_point(k: &Kernel, b: &Brep, edge: EdgeId) -> solidcore::Result<Option<[f64; 3]>> {
    Ok(match b.edge(edge) {
        Ok(rec) => match rec.curve.as_ref() {
            Some(c) => {
                answer(c.evaluate_point(k, half_way(rec.interval.min(), rec.interval.max())))?
                    .map(|p| [p.x, p.y, p.z])
            }
            None => None,
        },
        Err(_) => None,
    })
}

/// The parameter half way between `lo` and `hi`: the sample position ops chooses.
#[allow(
    clippy::float_arithmetic,
    reason = "a sample parameter ops chooses, not a geometric quantity (docs/layers.md)"
)]
pub(crate) fn middle(lo: f64, hi: f64) -> f64 {
    0.5 * (lo + hi)
}

/// The parameter half way along `[lo, hi]` as the kernel's interval evaluates it
/// (`Extent1d::evaluate(0.5)`: `lo + 0.5 (hi - lo)`), the point a sized refusal names, as
/// SolidCraft named it before its refusals were ops'.
#[allow(
    clippy::float_arithmetic,
    reason = "a sample parameter ops chooses, not a geometric quantity (docs/layers.md)"
)]
fn half_way(lo: f64, hi: f64) -> f64 {
    lo + 0.5 * (hi - lo)
}

/// The faces of `b`.
fn face_set(b: &Brep) -> HashSet<FaceId> {
    b.face_list().iter().copied().collect()
}

/// Session preparation: the edges' sections and sizes (`SetFilletParameters`), as the C API's
/// `round_edges` and `chamfer_offsets` set them.
fn prepare(
    k: &mut Kernel,
    s: &mut FilletSession<'_>,
    edges: &[EdgeId],
    section: Section<'_>,
    laws: Vec<FilletLaw>,
) -> solidcore::Result<()> {
    let circular = [FilletSurfaceGeneratorType::Circular];
    match (section, laws) {
        (Section::Round(sizes), _) => {
            s.prepare_per_edge_constant_radius(k, edges, sizes, &circular, 1, 1.0)
        }
        (Section::Variable(_), laws) if laws.is_empty() => Err(SolidError::invalid_input(
            "solidcore-ops blend",
            "a variable round needs its law",
        )),
        (Section::Variable(size), laws) => {
            s.prepare_variable_radius_edge_laws(k, edges, size, laws, 1, 1)
        }
        // the equal-area thumbweight by the kernel's name, never its value
        (Section::Curvature(sizes), _) => s.prepare_per_edge_constant_radius(
            k,
            edges,
            sizes,
            &[FilletSurfaceGeneratorType::BlendCurve],
            2,
            GN_THUMBWEIGHT_EQUAL_AREA,
        ),
        (Section::Chord(sizes), _) => {
            s.prepare_per_edge_constant_distance(k, edges, sizes, &circular, 1, 1.0)
        }
        (Section::Conic { sizes, along }, _) => s.prepare_conics_along(k, edges, sizes, along),
        (Section::Chamfer { sizes, along }, _) => {
            s.prepare_chamfers_along(k, edges, sizes, along).map(|_| ())
        }
    }
}

/// The corners' step: a chamfer's corners bevelled; each setback set on its vertex's corner,
/// which must be the same-convexity N x N corner or a blend corner whose event is the setback
/// (else that setback's index is refused). The set-back corners' indices among the session's
/// corners, in the setbacks' order.
fn corners(
    s: &mut FilletSession<'_>,
    section: Section<'_>,
    setbacks: &[(VertexId, f64)],
) -> solidcore::Result<std::result::Result<Vec<usize>, Refused>> {
    let ids = s.fillet_corners()?;
    if section.chamfer() {
        for id in ids {
            s.set_corner_bevel(id, true)?;
        }
        return Ok(Ok(Vec::new()));
    }
    let mut set_back = Vec::new();
    for (j, &(v, distance)) in setbacks.iter().enumerate() {
        let mut found = None;
        for (i, &id) in ids.iter().enumerate() {
            if s.corner(id)?.vertex == Some(v) {
                found = Some((i, id));
                break;
            }
        }
        let Some((i, id)) = found else {
            return Ok(Err(Refused::Corner(j)));
        };
        let corner = s.corner(id)?;
        let setback_blend = corner
            .blend
            .is_some_and(|b| b.event == BlendCornerEvent::Setback);
        if corner.corner_type() != FilletCornerType::NByNConvex && !setback_blend {
            return Ok(Err(Refused::Corner(j)));
        }
        s.set_corner_setback(id, distance)?;
        set_back.push(i);
    }
    Ok(Ok(set_back))
}

/// What one pass of the session was asked.
#[derive(Clone)]
struct Pass<'a> {
    edges: &'a [EdgeId],
    section: Section<'a>,
    /// A variable round's radius laws, one per edge (empty for every other section).
    laws: Vec<FilletLaw>,
    setbacks: &'a [(VertexId, f64)],
    /// Faces an earlier pass of the same blend made ([`FilletSession::add_earlier_pass_face`]).
    earlier: &'a [FaceId],
    /// Mark the set-back corners' patches and return them.
    patches: bool,
    overflow: Option<Overflow>,
    /// How two rounds turn at a sharp side edge, set before the corners are made.
    turn: Turn,
    /// Optional per-edge turn overrides keyed by edge (empty: `turn` applies to every edge; any
    /// edge absent from this slice falls back to `turn`).
    edge_turns: &'a [(EdgeId, EdgeEndTurns)],
    /// How chamfers close their corners, set before the corners are made.
    chamfer_corner: ChamferCorner,
    /// The blend corner's Roll-over step of the pass (#10876).
    roll_over: RollOverStep<'a>,
    /// The call's contract: under [`Contract::Proved`] the pass refuses rounds that leave a
    /// face whose boundary crosses itself.
    contract: Contract,
    /// The blend's concave-overflow trim: set on the session, and noted where it took it.
    trim: &'a ConcaveTrim,
    /// The pass builds the pieces of edges split where their ball's contact crosses a tangent
    /// seam ([`pass_split_at_contact_crossings`]): set on the session
    /// (`FilletSession::set_seam_split`), so only that pass rolls over and builds its corners
    /// for those pieces' ends. `false` for every other pass.
    seam_split: bool,
    /// The pieces that ride an edge up to a point, of edges split where those rides start
    /// ([`SplitAt::Rides`]): set on the session (`FilletSession::set_point_rides`). Empty for
    /// every other pass.
    point_rides: &'a [PointRide],
}

/// A blend's concave-overflow trim (owner 2026-12-06: overflow builds, never a new refusal):
/// whether its sessions trim a concave blend whose rail runs off its face across convex rims
/// by the continued walls beyond them ([`FilletSession::set_concave_overflow_trim`]), and whether
/// a session took that trim ([`FilletSession::took_concave_overflow_trim`]), as each session
/// reports it. Both [`blend_session`] and single-pass blends ([`ConcaveTrim::run_or_retry`])
/// build a blend that took it and failed again with it off on the untouched body.
/// Its sessions also report here whether an Auto turn was built other than as the Mitre
/// ([`FilletSession::auto_turn_asked`]).
struct ConcaveTrim {
    /// The trim is on.
    on: bool,
    /// A session of the blend took the trim (what its sessions reported).
    taken: std::cell::Cell<bool>,
    /// A session of the blend built a Turn corner whose choice was Auto other than as the
    /// Mitre (T-5606).
    auto_turn_asked: std::cell::Cell<bool>,
    /// A session of the blend came to a Turn corner ([`FilletSession::met_a_turn`]).
    met_a_turn: std::cell::Cell<bool>,
    /// A session failed to map a generated edge into the fillet body.
    unmapped_edge: std::cell::Cell<bool>,
    /// What a session of the blend noted of polygon faces its blends take whole
    /// ([`PolygonLimit`]).
    limit: std::cell::Cell<PolygonLimit>,
    /// The asked edges a larger blend went first over and left without their own
    /// ([`taken_whole::with_taken_edges`]).
    left_without: std::cell::RefCell<Option<LeftWithout>>,
    /// The untouched body and native edge indices when an overflowing pass left an asked round
    /// out, so overlapping rounds can be cut together if `with_taken_edges` still leaves one out.
    dropped_input: std::cell::RefCell<Option<DroppedInput>>,
    /// Lone rounds keep the far edges of faces they are bigger than ([`EdgeOverflow`]).
    keep_edges: std::cell::Cell<bool>,
    /// The pieces of the chain taken off the seams between them ([`off_short_seam_pieces`]).
    pieces: PieceLength,
    /// Its concave rounds ride a sharp edge partway ([`EdgeOverflow::RideEdges`]).
    ride_edges: bool,
    /// Its sessions' sides at a joint of the blend (#20018).
    at_joints: JointSides,
    /// A session of the blend kept a side on its own face at a joint
    /// ([`FilletSession::kept_a_side_at_a_joint`]).
    kept_at_a_joint: std::cell::Cell<bool>,
}

/// (solidcraft#20018) What a blend's fillet sessions do with a side whose rail comes onto its
/// own face at a joint with another round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JointSides {
    /// It stays on its face.
    Kept,
    /// It rolls over as the ball's sections say ([`FilletSession::set_roll_over_at_joints`]):
    /// only the second try of a blend refused with a side kept ([`with_joint_sides`]).
    RolledOver,
}

/// (solidcraft#20018) `run` with the sides at joints kept on their faces. Where it refuses (other
/// than by cancellation or fuel exhaustion) having kept one, `run` again with those rolled over,
/// whose result or refusal is the answer: some rounds that touch their own face at a joint have
/// to roll onto the next face all the same. `run` says whether it kept one, and builds on the
/// untouched body each time.
fn with_joint_sides<T>(mut run: impl FnMut(JointSides) -> (Result<T>, bool)) -> Result<T> {
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    match run(JointSides::Kept) {
        (Err(e), true)
            if !in_a_last_try() && !matches!(e, Error::Cancelled | Error::OutOfFuel { .. }) =>
        {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            crate::attempts::run("ops.blend.roll_over_at_joints", || {
                run(JointSides::RolledOver).0
            })
        }
        (made, _) => made,
    }
}

/// The asked edges that an overflowing blend, going first ([`overflow_first`]), took off whole though
/// their own blends take off material it leaves ([`own_blend_missing`]).
struct LeftWithout {
    /// The body before any of the blends.
    input: Brep,
    /// Each such edge: its place among the asked edges, its place in `input`'s list, its size.
    edges: Vec<(usize, usize, f64)>,
    /// The asked edges blended together in the pass that left those out, where they are two or
    /// more: each one's place in `input`'s list, its size.
    together: Vec<(usize, f64)>,
    /// The middle of one of `edges` that no blend beside it runs past
    /// ([`rounds_end_within`](solidcore::blend::run_out::rounds_end_within)): a part without its
    /// round is wrong, not one where a larger round took the edge along, and is refused.
    must_have: Option<Vec3>,
}

/// A blend that is a refusal without the edges of its [`LeftWithout`]: what was made, on a copy.
struct Unfinished {
    /// The body as blended without them.
    body: Brep,
    /// That blend.
    made: Blended,
    /// The refusal where they cannot be added.
    refusal: Error,
}

/// The untouched body before an overflowing pass left an asked round out, for cutting
/// overlapping rounds together when today's steps still drop a pick.
struct DroppedInput {
    input: Brep,
    edges: Vec<usize>,
    sizes: Vec<f64>,
    places: Vec<usize>,
}

/// What the sessions of a blend noted of the polygon faces its blends take whole
/// ([`taken_whole::at_limit_apart`]).
#[derive(Clone, Copy, Default)]
struct PolygonLimit {
    /// Refused for taking them whole exactly at their limit, within the edges' tolerance
    /// ([`FilletSession::polygons_taken_at_their_limit`]).
    at: bool,
    /// Some taken nearly whole, within the fit margin of the limit
    /// ([`FilletSession::polygons_near_their_limit`]).
    near: bool,
}

impl ConcaveTrim {
    /// What the blend's sessions have noted so far: taken, auto turn asked, met a turn.
    fn noted(&self) -> [bool; 3] {
        [
            self.taken.get(),
            self.auto_turn_asked.get(),
            self.met_a_turn.get(),
        ]
    }

    /// Puts back what [`Self::noted`] gave, after a pass whose result was discarded.
    fn note_back(&self, [taken, auto_turn_asked, met_a_turn]: [bool; 3]) {
        self.taken.set(taken);
        self.auto_turn_asked.set(auto_turn_asked);
        self.met_a_turn.set(met_a_turn);
    }

    /// The trim on (every blend but [`blend_session`]'s retry), not taken yet.
    fn on() -> Self {
        Self::with(true)
    }

    /// The trim `on` or off, not taken yet.
    fn with(on: bool) -> Self {
        Self {
            on,
            taken: std::cell::Cell::new(false),
            auto_turn_asked: std::cell::Cell::new(false),
            met_a_turn: std::cell::Cell::new(false),
            unmapped_edge: std::cell::Cell::new(false),
            limit: std::cell::Cell::new(PolygonLimit::default()),
            left_without: std::cell::RefCell::new(None),
            dropped_input: std::cell::RefCell::new(None),
            keep_edges: std::cell::Cell::new(true),
            pieces: PieceLength::Short,
            ride_edges: false,
            at_joints: JointSides::Kept,
            kept_at_a_joint: std::cell::Cell::new(false),
        }
    }

    /// This trim, its sessions' sides at joints as `sides` says.
    fn joining(mut self, sides: JointSides) -> Self {
        self.at_joints = sides;
        self
    }

    /// This trim, its rounds riding edges where `overflow` asks for it.
    fn riding(mut self, overflow: EdgeOverflow) -> Self {
        self.ride_edges = overflow == EdgeOverflow::RideEdges;
        self
    }

    /// This trim, its rounds keeping edges as `overflow` says.
    fn overflowing(self, overflow: EdgeOverflow) -> Self {
        self.keep_edges.set(overflow.keeps_edges());
        self
    }

    /// This trim, its blend's concave edges each one edge across the seams that split them.
    fn off_seams(mut self) -> Self {
        self.pieces = PieceLength::AnyConcave;
        self
    }

    /// Runs `f` with the concave-overflow trim on; if a session took that trim and then failed
    /// (other than cancellation or fuel exhaustion), runs `f` again with the trim off on the
    /// untouched body so the caller gets the pre-trim refusal (a named size, not a bare corner
    /// failure). All of it with the sides at joints as [`with_joint_sides`] says, and once more
    /// at a looser tolerance where that is what is left to try ([`or_at_a_looser_tolerance`]).
    fn run_or_retry<T>(f: impl Fn(&Self) -> Result<T>) -> Result<T> {
        then_at_end_rims(
            || {
                or_at_a_looser_tolerance(|| {
                    with_joint_sides(|sides| {
                        let trim = Self::on().joining(sides);
                        let mut kept = false;
                        let made = match f(&trim) {
                            Err(e)
                                if trim.taken.get()
                                    && !matches!(e, Error::Cancelled | Error::OutOfFuel { .. }) =>
                            {
                                let untrimmed = Self::with(false).joining(sides);
                                let made = f(&untrimmed);
                                kept = untrimmed.kept_at_a_joint.get();
                                made
                            }
                            other => other,
                        };
                        (made, kept || trim.kept_at_a_joint.get())
                    })
                })
            },
            ends_the_work,
        )
    }
}

/// Whether a try of a round of varying radius runs it on past its ends to the curved sides that
/// come back there, and whether a pass of it was run on so ([`or_without_rim_reach`]).
struct RimReach {
    on: bool,
    taken: std::cell::Cell<bool>,
}

impl RimReach {
    /// Runs `f` in this mode, noting whether it ran a round on so.
    fn run<T>(&self, k: &mut Kernel, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let (out, taken) = k.with_rim_reach(self.on, f);
        self.taken.set(self.taken.get() || taken);
        out
    }
}

/// `run`, and once more on the untouched body with no round run on to a curved side at its ends
/// ([`Kernel::with_rim_reach`]), where the first run took that and was refused: a round of
/// varying radius can build only without it, as 0.70.0 built it (tangency-labs/solidcraft#38310).
/// When the second is refused too, the first refusal stands. One that builds is built as before.
fn or_without_rim_reach<T>(run: impl Fn(&RimReach) -> Result<T>) -> Result<T> {
    let mode = |on| RimReach {
        on,
        taken: std::cell::Cell::new(false),
    };
    let first = mode(true);
    if crate::session::is_differenced_otherwise() {
        return run(&first);
    }
    let refused = match run(&first) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        Err(e) if first.taken.get() => e,
        other => return other,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    match crate::attempts::run("ops.blend.without_rim_reach", || run(&mode(false))) {
        Ok(made) => Ok(made),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

/// A pass's part in the blend corner's Roll-over (#10876,
/// `solidcore::blend::blend_corner::rollover`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum RollOverStep<'a> {
    /// None.
    No,
    /// Note the Roll-over corners the corners step refuses ([`Stopped::roll_overs`]).
    Classify,
    /// The Roll-over's second pass: the concave chain, with its vertices V where it meets the
    /// cliff ([`concave_chain_ends`], never empty).
    Concave(&'a [VertexId]),
}

/// What one pass made: the faces new after it, and each set-back corner's patch.
struct Made {
    faces: Vec<FaceId>,
    patches: Vec<Vec<FaceId>>,
}

/// One pass of the session on `b`: the turn set, prepared, the set-back vertices named, the
/// earlier pass's faces handed on, the corners made and set, the filleting, then
/// `StitchAndOrient`. A pass that made no face is [`Error::NoEffect`]; a set-back corner whose
/// patch has no face is [`Error::Unsupported`]. With `overflow`, a stop for overflowing blends
/// fills `stopped`.
///
/// A single open round beside a cylinder seam whose boundary meets the selection at an end runs
/// first on `b` as it is, kept only when it builds; when it is refused, the seam is placed
/// ([`seam_turns_for_open_round`], #24782) and the round built in that chart once. The turned
/// chart can break a face whose loop meets the selection (#20532), so it is the fallback.
///
/// Otherwise, a pass beside a cylinder whose seam may lie in the band the blend covers (solidcore#3459)
/// runs first on `b` as it is, exactly as one with no such cylinder. Only when that pass fails
/// as a rail across the seam fails ([`seam_crossing`]: status 1006, or the closed round's
/// "Corner Edge Computation Failure") are the seams of the cylinders beside the chain none of
/// whose other edges meets it turned into the widest gap the chain leaves
/// ([`seam_turns_off_chain`]), and the pass run again once; they are put back once it is
/// stitched ([`seams_back`]). A blend that builds without the turn so builds on the body's own
/// parameterisation, and pays nothing for it. The first pass runs under
/// [`Brep::with_rollback`], kept unless it fails so; the turn and the second pass under another,
/// kept only when it builds: a pass with a turn that is refused or fails leaves `b` as it was
/// given (its topology, geometry and identities; its caches start again), and gives the second
/// pass's refusal, as the same solid with its seam in the gap gives. Its refusals name entities by their places in that body: an
/// entity only the turn made (a piece of an edge the turned seam split, away from the chain) is
/// named by none, as any entity the body does not hold. `stopped` keeps what the pass whose
/// result is given noted (the first pass's notes are dropped with it): the chain's edges and vertices, whose identities the turn keeps. Only
/// cylinders are turned so: see `chain_seams`. A sphere is turned only where a round ends on it
/// across its seam, after the first pass fails so ([`side_face_across_seam`], #25576), and that
/// pass is kept only where its result is as sound as the body it was given
/// ([`pass_turning_seams_sound`]); else the first pass's refusal is given.
///
/// Before all that (T-7759), a round whose chain has a corner on a sphere's seam (a box set
/// into it on the seam's meridian) is built with the sphere turned about its axis so the seam
/// leaves the corner ([`sphere_seam_turns_off_corners`], [`pass_turning_sphere_seams_first`]): on the
/// seam, the corner is built lopsided. That pass is kept only where its result is as sound as
/// the body it was given; otherwise the pass runs as below on `b` as it was.
///
/// And before that (solidcraft#36945), a sphere whose seam is one more edge at a pole the chain
/// reaches, or runs along an unrounded edge there, is turned so its seam runs along an edge of
/// the chain there
/// ([`sphere_seam_turns_onto_pole_edges`]), and the rest of this ladder runs on the turned body,
/// kept on the same terms.
///
/// Its traces end as the try of the blend it is in asks ([`or_with_trace_ends_closed`]).
fn pass(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    as_this_try_asks(k, |k| {
        Ok(match pass_as_asked(k, b, p, stopped)? {
            Ok(made) => Ok(Made {
                faces: solidcore::blend::end_past_corner::carry_on_past_corners(k, b, &made.faces)?,
                ..made
            }),
            refused => refused,
        })
    })
}

/// [`pass`], with the kernel's traces set.
fn pass_as_asked(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    let one_size_an_edge =
        matches!(p.section, Section::Round(sizes) if sizes.len() == p.edges.len());
    let poles = if one_size_an_edge && p.laws.is_empty() {
        sphere_seam_turns_onto_pole_edges(k, b, p.edges)?
    } else {
        Vec::new()
    };
    if !poles.is_empty() {
        let trim = p.trim;
        let kept = kept_or_put_back(k, stopped, trim, |k, stopped| {
            crate::attempts::run_nested("ops.pass.turning_pole_sphere_seams", || {
                pass_turning_sphere_seams_first(k, b, p.clone(), stopped, poles, AfterTurn::Ladder)
            })
        })?;
        if let Some(made) = kept {
            return Ok(Ok(made));
        }
        // the turned pass refused or failed: the pass as below, on `b` as it was
    }
    pass_or_touches_apart(k, b, p, stopped)
}

#[cfg(test)]
thread_local! {
    /// How many times [`pass_touches_apart`] has run on this thread (unit tests only).
    static TOUCHES_APART_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Takes the count of [`pass_touches_apart`] runs since the last call (unit tests only).
#[cfg(test)]
fn take_touches_apart_runs() -> usize {
    TOUCHES_APART_RUNS.with(|runs| runs.replace(0))
}

/// (solidcraft#41861) [`pass_from_seam`] and, where it is refused and a smooth edge touches the
/// chain at one of its vertices ([`solidcore::blend::chain_touches`]), the pass again on `b` as it
/// was given with that edge on a vertex of its own there: the chain runs on through the point,
/// where the one vertex asks for a corner of more edges than any kind builds. A round of one
/// radius an edge takes the other pieces of its creases with it, each at the radius of the edge it
/// follows; another section is tried only where the chain has them all, and a chamfer or a
/// curvature round not at all (#42324: the second try never built a curvature round in 41 parts,
/// and doubled the time to refuse). The second pass is kept only where it builds; otherwise the
/// first refusal stands, and the body as it left it.
fn pass_or_touches_apart(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    // (the question only decides whether a refusal is tried again: where it cannot be answered
    // the pass runs as without it)
    if p.section.skips_touches_apart() {
        return pass_from_seam(k, b, p, stopped);
    }
    let touched = match touches_smooth_edges(k, b, p.edges, SMOOTH_TOUCH_DEG) {
        Ok(touched) => touched,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => false,
    };
    let given = if touched { b.snapshot().ok() } else { None };
    let Some(given) = given else {
        return pass_from_seam(k, b, p, stopped);
    };
    let log = k.blend_face_log.clone();
    let first = pass_from_seam(k, b, p.clone(), stopped);
    match &first {
        Ok(Ok(_)) => return first,
        Err(e) if e.is_cancelled() => return first,
        // stopped for blends that go first, not refused
        Ok(Err(_)) if !stopped.roll_overs.is_empty() || stopped.overflow.is_some() => return first,
        Ok(Err(_)) | Err(_) => {}
    }
    let Ok(failed) = b.snapshot() else {
        return first;
    };
    b.restore(given);
    let log_failed = std::mem::replace(&mut k.blend_face_log, log);
    let trim = p.trim;
    let kept = kept_or_put_back(k, stopped, trim, |k, stopped| {
        crate::attempts::run_nested("ops.pass.touches_apart", || {
            pass_touches_apart(k, b, p, stopped)
        })
    })?;
    if let Some(made) = kept {
        return Ok(Ok(made));
    }
    b.restore(failed);
    k.blend_face_log = log_failed;
    first
}

/// The second pass of [`pass_or_touches_apart`], kept only where its result is as sound as the
/// body it was given ([`validation::standing`](solidcore::topology::brep::validation::standing)).
/// Refused as having no effect where no vertex comes apart, where two picked edges between the
/// same two faces have different radii, or where a section that is not one radius an edge lacks a
/// piece of its crease.
fn pass_touches_apart(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    use solidcore::topology::brep::validation;
    #[cfg(test)]
    TOUCHES_APART_RUNS.with(|runs| runs.set(runs.get() + 1));
    let none = || Ok(Err(Refused::Error(Error::NoEffect)));
    let input = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    let same;
    let same: Option<&dyn Fn(usize, usize) -> bool> = match p.section {
        Section::Round(radii) if p.laws.is_empty() => {
            same = move |i: usize, j: usize| radii.get(i) == radii.get(j);
            Some(&same)
        }
        _ => None,
    };
    let Some(apart) = split_smooth_touches(k, b, p.edges, SMOOTH_TOUCH_DEG, same)? else {
        return none();
    };
    *stopped = Stopped::default();
    let edges: Vec<EdgeId> = apart.edges.iter().map(|&(e, _)| e).collect();
    let (mut sizes, mut turns) = (Vec::new(), Vec::new());
    let whole = if edges.len() == p.edges.len() && edges.iter().all(|e| p.edges.contains(e)) {
        p
    } else {
        let Section::Round(radii) = p.section else {
            return none();
        };
        if radii.len() != p.edges.len() || !p.laws.is_empty() {
            return none();
        }
        for &(e, from) in &apart.edges {
            let (Some(&radius), Some(picked)) = (radii.get(from), p.edges.get(from)) else {
                return none();
            };
            sizes.push(radius);
            if let Some(&(_, turn)) = p.edge_turns.iter().find(|(x, _)| x == picked) {
                turns.push((e, turn));
            }
        }
        Pass {
            edges: &edges,
            section: Section::Round(&sizes),
            edge_turns: &turns,
            ..p
        }
    };
    let made = pass_or_split_at_crossings(k, b, &whole, stopped)?;
    if made.is_err() {
        return Ok(made);
    }
    let sound = |k: &mut Kernel, b: &Brep| -> solidcore::Result<bool> {
        let now = validation::standing(k, &mut b.clone_standing_for_self()?)?;
        Ok(now.check.failures_beyond(&input.check).is_empty() && (now.manifold || !input.manifold))
    };
    if !apart.turned.is_empty() {
        // the seams as they were, unless one now lies where the round cannot take it
        let turned = b.snapshot()?;
        match seams_back(k, b, &apart.turned).and_then(|()| sound(k, b)) {
            Ok(true) => return Ok(made),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(false) | Err(_) => b.restore(turned),
        }
    }
    if !sound(k, b)? {
        return none();
    }
    Ok(made)
}

/// [`pass_from_seam`] and, where it is refused, the pass again with the chain split where its
/// ball's contact crosses a smooth edge ([`pass_split_at_contact_crossings`]): beside a touch the
/// contact lies past the smooth edge that touches the chain, on the face beyond.
fn pass_or_split_at_crossings(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
    stopped: &mut Stopped,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    let first = b.with_rollback(
        |b| pass_from_seam(k, b, p.clone(), stopped),
        |r| matches!(r, Ok(Ok(_))),
    )?;
    if first.is_ok() || p.seam_split {
        return Ok(first);
    }
    for split in [split_at_contact_crossings, split_at_junction_crossings] {
        if let Some(Ok(made)) = pass_split_at_contact_crossings(k, b, p, split)? {
            *stopped = Stopped::default();
            return Ok(Ok(made));
        }
    }
    Ok(first)
}

/// How far from tangent, in degrees, the faces beside an edge may meet for it to be one that only
/// touches a chain ([`pass_or_touches_apart`]): the angle up to which a round rolls over an edge
/// onto the next face.
const SMOOTH_TOUCH_DEG: f64 = 1.0;

/// [`pass`] on `b` with no seam turned off a pole.
fn pass_from_seam(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    let one_size_an_edge =
        matches!(p.section, Section::Round(sizes) if sizes.len() == p.edges.len());
    let corners = if one_size_an_edge && p.laws.is_empty() {
        sphere_seam_turns_off_corners(k, b, p.edges)?
    } else {
        Vec::new()
    };
    if !corners.is_empty() && turned_corner_test() != TurnedCornerTest::NotTried {
        let trim = p.trim;
        let kept = kept_or_put_back(k, stopped, trim, |k, stopped| {
            crate::attempts::run_nested("ops.pass.turning_corner_sphere_seams", || {
                pass_turning_sphere_seams_first(k, b, p.clone(), stopped, corners, AfterTurn::Once)
            })
        })?;
        if let Some(made) = kept {
            return Ok(Ok(made));
        }
        // the turned pass refused or failed: the pass as below, on `b` as it was
    }
    if let [selected] = p.edges {
        if matches!(p.section, Section::Round(_))
            && p.overflow.is_none()
            && p.roll_over == RollOverStep::No
            && p.setbacks.is_empty()
            && !edge::is_closed(b, *selected)?
        {
            let turns = seam_turns_for_open_round(k, b, p.edges)?;
            if !turns.is_empty() {
                let (given, note) = (stopped.clone(), crate::session::note());
                let first = crate::attempts::run_nested("ops.pass.before_seam_turns", || {
                    b.with_rollback(
                        |b| pass_on(k, b, p.clone(), stopped, &[], None),
                        |r| matches!(r, Ok(Ok(_))),
                    )
                })?;
                if first.is_ok() {
                    return Ok(first);
                }
                *stopped = given;
                crate::session::note_back(note);
                return crate::attempts::run_nested("ops.pass.turning_seams", || {
                    pass_turning_seams(k, b, p, stopped, turns)
                });
            }
        }
    }
    let turns = seam_turns_off_chain(k, b, p.edges)?;
    let spheres = sphere_seam_turns_off_chain(k, b, p.edges)?;
    if turns.is_empty() && spheres.is_empty() {
        return crate::attempts::run_nested("ops.pass", || pass_on(k, b, p, stopped, &[], None));
    }
    // the failures a turn answers: a rail across a cylinder's seam (with cylinders to turn), or
    // (#25576) a round's end on a sphere across its seam (with spheres to turn)
    let answered = |e: &Error| {
        (!turns.is_empty() && seam_crossing(e)) || (!spheres.is_empty() && side_face_across_seam(e))
    };
    let (given, note) = (stopped.clone(), crate::session::note());
    let first = crate::attempts::run_nested("ops.pass.before_chain_seam_turns", || {
        b.with_rollback(
            |b| pass_on(k, b, p.clone(), stopped, &[], None),
            |r| !matches!(r, Ok(Err(Refused::Error(e))) if answered(e)),
        )
    })?;
    let failed = match &first {
        Err(Refused::Error(e)) if answered(e) => e.clone(),
        _ => return Ok(first),
    };
    *stopped = given;
    crate::session::note_back(note);
    if !turns.is_empty() && seam_crossing(&failed) {
        return crate::attempts::run_nested("ops.pass.turning_chain_seams", || {
            pass_turning_seams(k, b, p, stopped, turns)
        });
    }
    // a sphere turned for a round ending on it: kept only where the result is as sound as the
    // body it was given; otherwise the first pass's refusal stands, the body as it was
    let (given, note) = (stopped.clone(), crate::session::note());
    if let Ok(made) = crate::attempts::run_nested("ops.pass.turning_sphere_seams", || {
        pass_turning_seams_sound(k, b, p, stopped, spheres)
    })? {
        return Ok(Ok(made));
    }
    *stopped = given;
    crate::session::note_back(note);
    Ok(Err(Refused::Error(failed)))
}

/// What runs on the body once [`pass_turning_sphere_seams_first`] has turned it.
#[derive(Clone, Copy)]
enum AfterTurn {
    /// One session pass ([`pass_on`]).
    Once,
    /// The pass with its own seam turns ([`pass_from_seam`]).
    Ladder,
}

/// (T-7759) The pass with the spheres `turns` turned about their own axes first, so their seams
/// leave a chain's corner ([`sphere_seam_turns_off_corners`]) or a pole
/// ([`sphere_seam_turns_onto_pole_edges`]): the turned seam may cross chain edges
/// between their vertices and splits them ([`turn_seams`]); each piece split off joins the
/// chain at its edge's size. Kept only where the result is as sound as the body it was given,
/// as [`pass_turning_seams_sound`]; refused (`SM_ERR`) for a section without one round size an
/// edge, which the caller does not turn.
#[allow(deprecated)] // an unsound pass is the kernel's bare `SM_ERR`
fn pass_turning_sphere_seams_first(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
    turns: Vec<(FaceId, TurnedSeam)>,
    after: AfterTurn,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    use solidcore::topology::brep::validation;
    let Section::Round(sizes) = p.section else {
        return Ok(Err(Refused::Error(Error::Status(1001))));
    };
    if sizes.len() != p.edges.len() || !p.laws.is_empty() {
        return Ok(Err(Refused::Error(Error::Status(1001))));
    }
    let input = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    let edges = b.edge_list().to_vec();
    let vertices = b.vertex_list().to_vec();
    let names = Names {
        edges: &edges,
        vertices: &vertices,
    };
    b.with_rollback(
        |b| {
            let mut pairs = Vec::with_capacity(p.edges.len());
            for &e in p.edges {
                let mut f = edge::faces(b, e, None)?;
                f.sort();
                pairs.push(f);
            }
            let turned = turn_seams(k, b, turns)?;
            let (mut chain, mut chain_sizes) = (p.edges.to_vec(), sizes.to_vec());
            for e in b.edge_list().to_vec() {
                if edges.contains(&e) {
                    continue;
                }
                let mut f = edge::faces(b, e, None)?;
                f.sort();
                if f.len() != 2 {
                    continue;
                }
                if let Some(&size) = pairs
                    .iter()
                    .zip(sizes)
                    .find_map(|(q, s)| (*q == f).then_some(s))
                {
                    chain.push(e);
                    chain_sizes.push(size);
                }
            }
            let q = Pass {
                edges: &chain,
                section: Section::Round(&chain_sizes),
                ..p
            };
            let made = match after {
                AfterTurn::Once => pass_on(k, b, q, stopped, &turned, Some(names))?,
                // a refusal here is dropped by the caller, its names with it
                AfterTurn::Ladder => pass_from_seam(k, b, q, stopped)?,
            };
            if made.is_ok() && turned_corner_test() == TurnedCornerTest::Discarded {
                return Ok(Err(Refused::Error(Error::Status(1001))));
            }
            if made.is_ok() {
                let now = validation::standing(k, &mut b.clone_standing_for_self()?)?;
                if !now.check.failures_beyond(&input.check).is_empty()
                    || (input.manifold && !now.manifold)
                {
                    return Ok(Err(Refused::Error(Error::Status(1001))));
                }
            }
            Ok(made)
        },
        |r| matches!(r, Ok(Ok(_))),
    )
}

/// (T-7759) `attempt`'s result where it built; otherwise (it refused or failed, other than by
/// cancellation) `None`, with everything an attempt may leave behind besides the body (which it
/// rolls back itself) put back as it was before it: what stopped, the session note, the faces
/// the kernel logged as made ([`with_made_faces`] reads them) and the trim's notes (a discarded
/// `taken` would send a later failure to the untrimmed retry). A discarded attempt leaves none of
/// it to the pass after it.
fn kept_or_put_back<T, R>(
    k: &mut Kernel,
    stopped: &mut Stopped,
    trim: &ConcaveTrim,
    attempt: impl FnOnce(&mut Kernel, &mut Stopped) -> solidcore::Result<std::result::Result<T, R>>,
) -> solidcore::Result<Option<T>> {
    let (given, note) = (stopped.clone(), crate::session::note());
    let (log, noted) = (k.blend_face_log.clone(), trim.noted());
    let unmapped = trim.unmapped_edge.get();
    match attempt(k, stopped) {
        Ok(Ok(made)) => return Ok(Some(made)),
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(Err(_)) | Err(_) => {}
    }
    *stopped = given;
    crate::session::note_back(note);
    k.blend_face_log = log;
    trim.note_back(noted);
    trim.unmapped_edge.set(unmapped);
    Ok(None)
}

/// How this crate's unit tests run [`pass_turning_sphere_seams_first`]: as it is, discarded after it
/// built (as an unsound result is), or not tried at all (the pass as before T-7759).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // set by the unit tests only
enum TurnedCornerTest {
    AsItIs,
    Discarded,
    NotTried,
}

#[cfg(test)]
thread_local! {
    /// [`TurnedCornerTest`] on this thread (unit tests only).
    static TURNED_CORNER_TEST: std::cell::Cell<TurnedCornerTest> =
        const { std::cell::Cell::new(TurnedCornerTest::AsItIs) };
}

/// [`TurnedCornerTest`] on this thread: always [`TurnedCornerTest::AsItIs`] outside unit tests.
fn turned_corner_test() -> TurnedCornerTest {
    #[cfg(test)]
    {
        TURNED_CORNER_TEST.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        TurnedCornerTest::AsItIs
    }
}

/// (solidcraft#25576) [`pass_turning_seams`] with the spheres `turns` (a round ending on one
/// across its seam, [`sphere_seam_turns_off_chain`]), kept only where the result is as sound as
/// the body it was given: no failure of the kernel's check at its full level that `b`'s check
/// did not have, and a manifold solid where `b` was one ([`validation::standing`]). Turned so, a
/// closed chain round a hole through a sphere builds an invalid blend (`chain_seams`); that pass
/// is undone. An unsound pass is [`Refused::Error`] (`SM_ERR`), `b` as it was given.
///
/// # Errors
/// Those of [`pass_turning_seams`] and of the checks.
#[allow(deprecated)] // an unsound pass is the kernel's bare `SM_ERR`
fn pass_turning_seams_sound(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
    turns: Vec<(FaceId, TurnedSeam)>,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    use solidcore::topology::brep::validation;
    let input = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    let edges = b.edge_list().to_vec();
    let vertices = b.vertex_list().to_vec();
    let names = Names {
        edges: &edges,
        vertices: &vertices,
    };
    b.with_rollback(
        |b| {
            let turned = turn_seams(k, b, turns)?;
            let made = pass_on(k, b, p, stopped, &turned, Some(names))?;
            if made.is_ok() {
                let now = validation::standing(k, &mut b.clone_standing_for_self()?)?;
                if !now.check.failures_beyond(&input.check).is_empty()
                    || (input.manifold && !now.manifold)
                {
                    return Ok(Err(Refused::Error(Error::Status(1001))));
                }
            }
            Ok(made)
        },
        |r| matches!(r, Ok(Ok(_))),
    )
}

/// Where a round's edges are split for a pass again ([`pass_split`]).
#[derive(Clone, Copy)]
enum SplitAt {
    /// Where the ball's contact crosses a tangent seam, away from the edges' junctions
    /// ([`split_at_contact_crossings`]).
    Crossings,
    /// Where it crosses one by a junction too ([`split_at_junction_crossings`]).
    JunctionCrossings,
    /// Where the ball starts to ride a sharp edge up to the point the face beside the round
    /// closes to ([`solidcore::blend::ride_to_point`], #16948).
    Rides,
}

impl SplitAt {
    /// The splits where a contact crosses a seam, in the order they are tried.
    const SEAMS: [Self; 2] = [Self::Crossings, Self::JunctionCrossings];
}

/// The split passes `ways` ([`pass_split`]), in order, run from the body as it was before
/// the first pass (`saved`), the faces the sessions logged before that pass put back first:
/// what it made, where it builds; otherwise `None`, with the body, the face log and the
/// kernel error noted as this call found them. For the seams ([`SplitAt::SEAMS`]): where the pass
/// split off the edges' junctions does not build, it is run once more split at the crossings
/// there too (solidcraft#20018), and where neither builds, the pass runs last with the seams its
/// contacts cross turned instead ([`pass_turning_rolled_seams`]).
///
/// # Errors
///
/// A cancelled pass's error; the body is then left as the pass left it.
fn split_from_before(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
    ways: &[SplitAt],
    saved: Snapshot,
    log_before: Option<&BlendFaceLog>,
) -> solidcore::Result<Option<Made>> {
    let Ok(failed) = b.snapshot() else {
        return Ok(None);
    };
    let log_failed = k.blend_face_log.take();
    let note = crate::session::note();
    b.restore(saved);
    for &at in ways {
        k.blend_face_log = log_before.cloned();
        match pass_split(k, b, p, at) {
            Ok(Some(Ok(made))) => return Ok(Some(made)),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    // (a ride to a point is tried after the seams, whose turns had their try then)
    if !matches!(ways, [SplitAt::Rides]) {
        k.blend_face_log = log_before.cloned();
        match pass_turning_rolled_seams(k, b, p) {
            Ok(Some(Ok(made))) => return Ok(Some(made)),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    b.restore(failed);
    k.blend_face_log = log_failed;
    crate::session::note_back(note);
    Ok(None)
}

/// The pass `p`, a constant round, run again with its edges split as `at` says; kept only where it
/// builds, and `None`, `b` as it came in, where no edge is split or the pass does not build.
///
/// # Errors
/// Those of the search, the split and the pass.
fn pass_split(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
    at: SplitAt,
) -> solidcore::Result<Option<std::result::Result<Made, Refused>>> {
    match at {
        SplitAt::Crossings => pass_split_at_contact_crossings(k, b, p, split_at_contact_crossings),
        SplitAt::JunctionCrossings => {
            pass_split_at_contact_crossings(k, b, p, split_at_junction_crossings)
        }
        SplitAt::Rides => pass_split_at_rides(k, b, p),
    }
}

/// The pass `p`, a constant round, run again with its edges split where its balls start to ride a
/// sharp edge up to a point ([`solidcore::blend::ride_to_point`]): a vertex on the edge there, no
/// geometry changed. The pieces before roll on their faces, those after ride the edge to the
/// point where the round fades out, and the two meet on the one ball that does both (a Join).
/// The pass builds, or refuses: it does not stop for overflowing rounds to go first, nor to
/// classify a corner, which the passes before it did.
///
/// # Errors
/// Those of the search, the split and the pass.
fn pass_split_at_rides(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
) -> solidcore::Result<Option<std::result::Result<Made, Refused>>> {
    let Section::Round(radii) = p.section else {
        return Ok(None);
    };
    if radii.len() != p.edges.len() || !p.laws.is_empty() || !p.setbacks.is_empty() {
        return Ok(None);
    }
    b.with_rollback(
        |b| {
            let Some(split) = split_at_rides(k, b, p.edges, radii)? else {
                return Ok(None);
            };
            let (edges, sizes, turns) = pieces_asked(&split.pieces, radii, p);
            let again = Pass {
                edges: &edges,
                section: Section::Round(&sizes),
                edge_turns: &turns,
                overflow: None,
                roll_over: RollOverStep::No,
                seam_split: true,
                point_rides: &split.rides,
                ..p.clone()
            };
            Ok(Some(pass(k, b, again, &mut Stopped::default())?))
        },
        |r| matches!(r, Ok(Some(Ok(_)))),
    )
}

/// The last answer to a round every other way refused, `p` its first pass (#16948): built with its
/// ball riding a sharp edge up to a point ([`pass_split_at_rides`]) from the body as it was before
/// that pass (`from`), where the caller asks for rides ([`EdgeOverflow::RideEdges`]). Whether it
/// is built, and its result passes the checks every blend's does ([`done`]); where not, the
/// refusal stands. Where the caller does not ask, a round that `may` ride so is only counted
/// ([`edge_rides_left`]).
///
/// # Errors
/// A cancelled pass's error; those of the result's checks.
fn ride_to_a_point(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
    may: bool,
    from: Option<(Snapshot, Option<BlendFaceLog>)>,
    expect: Expect,
) -> solidcore::Result<bool> {
    let Some((saved, log)) = from else {
        if may && !p.trim.ride_edges {
            RIDES_LEFT.with(|n| n.set(n.get().wrapping_add(1)));
        }
        return Ok(false);
    };
    let note = crate::session::note();
    if split_from_before(k, b, p, &[SplitAt::Rides], saved, log.as_ref())?.is_some()
        && done(k, b, expect, p.contract)?.is_ok()
    {
        return Ok(true);
    }
    crate::session::note_back(note);
    Ok(false)
}

/// What a pass again asks of the `pieces` of `p`'s edges, each edge's of its radius in `radii`:
/// the pieces, their radii and their turns.
fn pieces_asked(
    pieces: &[Vec<EdgeId>],
    radii: &[f64],
    p: &Pass<'_>,
) -> (Vec<EdgeId>, Vec<f64>, Vec<(EdgeId, EdgeEndTurns)>) {
    let mut edges = Vec::new();
    let mut sizes = Vec::new();
    let mut turns = Vec::new();
    for ((each, &radius), &e) in pieces.iter().zip(radii).zip(p.edges) {
        let turn = p.edge_turns.iter().find(|(x, _)| *x == e).map(|&(_, t)| t);
        for &piece in each {
            edges.push(piece);
            sizes.push(radius);
            if let Some(t) = turn {
                turns.push((piece, t));
            }
        }
    }
    (edges, sizes, turns)
}

/// How a split pass splits a body's edges for their radii: one of
/// [`split_at_contact_crossings`] and [`split_at_junction_crossings`].
type SplitEdges = fn(&mut Kernel, &mut Brep, &[EdgeId], &[f64]) -> solidcore::Result<Option<Split>>;

/// The pass `p`, a constant round, with the seams its ball's contacts cross turned out of their way
/// (solidcraft#41240): those of the faces beyond its own that the ball rolls on to
/// ([`seam_turns_off_contacts`]), and, for a round of one size, those of its own faces that split
/// its edges where the ball has rolled off them ([`seam_turns_off_rolled_joins`]). `None`, `b` as
/// it came in, where no such seam is in the way.
///
/// # Errors
/// Those of the walk along the edges, the turns and the pass.
fn pass_turning_rolled_seams(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
) -> solidcore::Result<Option<std::result::Result<Made, Refused>>> {
    let Section::Round(radii) = p.section else {
        return Ok(None);
    };
    if radii.len() != p.edges.len() || !p.laws.is_empty() || !p.setbacks.is_empty() {
        return Ok(None);
    }
    let rolled = rolled_faces(k, b, p.edges, radii)?;
    let turns = seam_turns_off_contacts(k, b, p.edges, &rolled.onto)?;
    let one_size = radii.first().filter(|&r| radii.iter().all(|s| s == r));
    let joins = match one_size {
        Some(&size)
            if p.edge_turns.is_empty() && !leaves_an_edge_between_its_faces(b, p.edges)? =>
        {
            Some((
                size,
                seam_turns_off_rolled_joins(k, b, p.edges, &rolled.beside)?,
            ))
        }
        _ => None,
    }
    .filter(|(_, joins)| !joins.is_empty());
    if turns.is_empty() && joins.is_none() {
        return Ok(None);
    }
    crate::attempts::run_nested("ops.pass.turning_rolled_seams", || {
        as_this_try_asks(k, |k| match joins {
            Some((size, joins)) => pass_with_joins_moved(k, b, p, size, turns, joins),
            None => pass_turning_seams(k, b, p.clone(), &mut Stopped::default(), turns),
        })
    })
    .map(Some)
}

/// The faces of edge `e`, in order.
///
/// # Errors
/// Those of the topology walk.
fn faces_in_order(b: &Brep, e: EdgeId) -> solidcore::Result<Vec<FaceId>> {
    let mut faces = edge::faces(b, e, None)?;
    faces.sort();
    Ok(faces)
}

/// Whether an edge of `b` that is not of `edges` lies between the two faces of one that is (the far
/// rim of a bore through a cylinder's wall): after a turn of those faces' seams its pieces are not
/// told from the pieces of `edges` by their faces.
///
/// # Errors
/// Those of the topology walks.
fn leaves_an_edge_between_its_faces(b: &Brep, edges: &[EdgeId]) -> solidcore::Result<bool> {
    let mut pairs = Vec::with_capacity(edges.len());
    for &e in edges {
        pairs.push(faces_in_order(b, e)?);
    }
    for &e in b.edge_list() {
        if !edges.contains(&e) && pairs.contains(&faces_in_order(b, e)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The pass `p`, a round of the one size `size`, on `b` with the seams `turns` and `joins` turned
/// first. A seam of `joins` ends on the pass's edges: the pieces it split are one edge again and
/// the seam splits them elsewhere, so the pass runs along the edges between the same faces, which
/// are its own pieces only ([`leaves_an_edge_between_its_faces`]). Those seams are not put back:
/// put back, they would split the round where the pieces did not join.
///
/// # Errors
/// Those of the turns and the pass.
fn pass_with_joins_moved(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
    size: f64,
    turns: Vec<(FaceId, TurnedSeam)>,
    joins: Vec<(FaceId, TurnedSeam)>,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    let before = b.edge_list().to_vec();
    let vertices = b.vertex_list().to_vec();
    let names = Names {
        edges: &before,
        vertices: &vertices,
    };
    b.with_rollback(
        |b| {
            let mut pairs = Vec::with_capacity(p.edges.len());
            for &e in p.edges {
                pairs.push(faces_in_order(b, e)?);
            }
            turn_seams(k, b, joins)?;
            let turned = turn_seams(k, b, turns)?;
            let mut chain = Vec::new();
            for &e in b.edge_list() {
                if pairs.contains(&faces_in_order(b, e)?) {
                    chain.push(e);
                }
            }
            let sizes = vec![size; chain.len()];
            let q = Pass {
                edges: &chain,
                section: Section::Round(&sizes),
                ..p.clone()
            };
            pass_on(k, b, q, &mut Stopped::default(), &turned, Some(names))
        },
        |r| matches!(r, Ok(Ok(_))),
    )
}

/// The pass `p`, a constant round, run again with each of its edges split where its ball's
/// contact crosses a tangent seam of the faces it rolls on, as `split_edges` finds them
/// ([`solidcore::blend::contact_crossings`]): a vertex on the edge there, no geometry changed.
/// Each piece rolls over whole onto the faces its contacts lie on, and the pieces meet on the
/// ball's section through the seam, where the two faces have one normal (a Join). The split and
/// the pass are kept only where the pass builds; `None`, `b` as it came in, where no edge is
/// split or the pass does not build.
///
/// # Errors
/// Those of the crossings, the split and the pass.
fn pass_split_at_contact_crossings(
    k: &mut Kernel,
    b: &mut Brep,
    p: &Pass<'_>,
    split_edges: SplitEdges,
) -> solidcore::Result<Option<std::result::Result<Made, Refused>>> {
    let Section::Round(radii) = p.section else {
        return Ok(None);
    };
    if radii.len() != p.edges.len() || !p.laws.is_empty() || !p.setbacks.is_empty() {
        return Ok(None);
    }
    b.with_rollback(
        |b| {
            let Some(split) = split_edges(k, b, p.edges, radii)? else {
                return Ok(None);
            };
            let pieces = split.pieces;
            // a crossing the edit made no vertex at (within an end vertex's tolerance) splits
            // nothing: no pass again
            if pieces.iter().all(|each| each.len() < 2) {
                return Ok(None);
            }
            let (edges, sizes, turns) = pieces_asked(&pieces, radii, p);
            let again = Pass {
                edges: &edges,
                section: Section::Round(&sizes),
                edge_turns: &turns,
                seam_split: true,
                ..p.clone()
            };
            let mut stopped = Stopped::default();
            // the creases the pieces roll over, their contacts lying past them, taken as tangent
            // by the roll-over for this pass alone (`Kernel::rolled_creases`)
            let before = std::mem::replace(&mut k.rolled_creases, split.rolled_creases);
            let made = pass(k, b, again, &mut stopped);
            k.rolled_creases = before;
            Ok(Some(made?))
        },
        |r| matches!(r, Ok(Some(Ok(_)))),
    )
}

/// (solidcraft#25576) Whether `e` is how a pass fails when a round's end on a sphere crosses the
/// sphere's seam: its end curve there, the fillet surface's intersection with the sphere, has no
/// one piece through both its ends ("failure to calculate intersection of fillet surface with
/// side face", status 1001), or that failure given a size, for a round past its faces besides
/// (#10843, [`RoomReason::PastFacesEndNotBuilt`]).
fn side_face_across_seam(e: &Error) -> bool {
    match e {
        Error::BlendFailed {
            status: 1001,
            phrase,
            ..
        } => phrase.contains("intersection of fillet surface with side face"),
        Error::TooLarge { why, .. } => *why == Some(RoomReason::PastFacesEndNotBuilt),
        _ => false,
    }
}

fn pass_turning_seams(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
    turns: Vec<(FaceId, TurnedSeam)>,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    // a refusal names its entities by their places in the body as it was given, the one the
    // caller has back, not in the turned one
    let edges = b.edge_list().to_vec();
    let vertices = b.vertex_list().to_vec();
    let names = Names {
        edges: &edges,
        vertices: &vertices,
    };
    b.with_rollback(
        |b| {
            let turned = turn_seams(k, b, turns)?;
            pass_on(k, b, p, stopped, &turned, Some(names))
        },
        |r| matches!(r, Ok(Ok(_))),
    )
}

/// Whether `e` is how a pass fails when the rail crosses a closed face's seam in the band
/// (solidcore#3459): insertion finds no vertex sector for the rail's piece one period off
/// (status 1006), or a closed round's end row misses its start at the Join, which the corners
/// step reports as "Corner Edge Computation Failure" (status 1001).
#[allow(deprecated)] // the statuses the seam crossing reports
fn seam_crossing(e: &Error) -> bool {
    match e {
        Error::Status(1006) => true,
        Error::BlendFailed { status, phrase, .. } => {
            *status == 1006
                || (*status == 1001 && phrase.contains("Corner Edge Computation Failure"))
        }
        _ => false,
    }
}

/// [`pass`] on `b` as it is, with the seams `turned` (none, or [`turn_seams`]'s) put back once
/// the pass is stitched, and a refusal's entities named by their places in `names` (the body
/// as [`pass`] was given it), or with none, in the session's body.
fn pass_on(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
    turned: &[TurnedSeam],
    names: Option<Names<'_>>,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    const LEFT_OUT: Error =
        Error::Unsupported("a blend that leaves out a short piece of a face's outline");
    // a contact line that passes a corner by little more than the body's tolerance (#41706)
    match tolerance_try() {
        // the blend is refused already: its passes run again in the next try
        ToleranceTry::First(ShortPiece::LeftOut) => {
            return Ok(Err(Refused::Error(LEFT_OUT)));
        }
        ToleranceTry::First(_) => {
            // a part that can't be measured so is left to the pass, which says what it makes of it
            let met = told_apart(k, b, p.edges, &p.section.sizes(p.edges))
                .and_then(|piece| piece.map(|_| loosest_vertex(k, b)).transpose());
            let before = match met {
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(Some(before)) => before,
                Ok(None) | Err(_) => {
                    return pass_at_its_tolerance(k, b, p, stopped, turned, names);
                }
            };
            note_short_piece(ShortPiece::Met);
            let made = pass_at_its_tolerance(k, b, p, stopped, turned, names)?;
            if made.is_ok() && loosest_vertex(k, b)? > before.max(no_piece(k, b)) {
                note_short_piece(ShortPiece::LeftOut);
                return Ok(Err(Refused::Error(LEFT_OUT)));
            }
            return Ok(made);
        }
        ToleranceTry::Finer => {
            if let Some(finer) = WorkedFiner::on(k, b, p.edges, &p.section.sizes(p.edges))? {
                let made = pass_at_its_tolerance(k, b, p, stopped, turned, names);
                finer.put_back(b, matches!(made, Ok(Ok(_))))?;
                return made;
            }
        }
        _ => {}
    }
    pass_at_its_tolerance(k, b, p, stopped, turned, names)
}

/// [`pass_on`] with the tolerances that `b` has.
fn pass_at_its_tolerance(
    k: &mut Kernel,
    b: &mut Brep,
    p: Pass<'_>,
    stopped: &mut Stopped,
    turned: &[TurnedSeam],
    names: Option<Names<'_>>,
) -> solidcore::Result<std::result::Result<Made, Refused>> {
    p.trim.unmapped_edge.set(false);
    let before = face_set(b);
    let mut fit_edge = None;
    let barred = faces_not_rolled_onto(b);
    let done = {
        let mut s = FilletSession::new(k, b)?;
        // read as the corners are made: a lone round's rims (#30466)
        s.set_keep_edges(p.trim.keep_edges.get());
        // read as the corners are made: every side rolls over, only on a blend's second try
        // (#20018, [`with_joint_sides`])
        s.set_roll_over_at_joints(p.trim.at_joints == JointSides::RolledOver);
        // read as the features in the bands are kept: the caller joins a tube back (#39741)
        s.set_tubes_left_to_caller(band_features::bores_unread());
        // read as the blends are prepared
        if in_looser_try() {
            s.set_tolerance_factor(LOOSER);
        }
        // read as the corners are made
        if wall_rolls() == WallRolls::Withheld {
            s.withhold_rolls_past_walls();
        }
        // read as the faces are trimmed
        for &f in &barred {
            s.bar_rolls_onto(f);
        }
        // read as the chamfers are prepared
        s.set_chamfers_as_before(CHAMFERS_AS_BEFORE.with(std::cell::Cell::get));
        // read as the corners are made
        s.set_turns(match p.turn {
            // (`MitreFirst` is made Mitre or Auto before a pass: see `blend_impl_in`)
            Turn::Mitre | Turn::MitreFirst => TurnChoice::Mitre,
            Turn::Swept => TurnChoice::Swept,
            Turn::Auto if p.section.chamfer() => TurnChoice::Mitre,
            Turn::Auto => TurnChoice::Auto,
        });
        if !p.edge_turns.is_empty() && !p.section.chamfer() {
            let to_choice = |t: Turn| match t {
                Turn::Mitre | Turn::MitreFirst => TurnChoice::Mitre,
                Turn::Swept => TurnChoice::Swept,
                Turn::Auto => TurnChoice::Auto,
            };
            let mut mapped = Vec::new();
            for &(e, et) in p.edge_turns {
                if et.start == et.end {
                    mapped.push((e, None, to_choice(et.start.turn), et.start.group));
                } else {
                    let (start_v, end_v) = edge::start_end_vertices(s.target(), e)?;
                    if let Some(v) = start_v {
                        mapped.push((e, Some(v), to_choice(et.start.turn), et.start.group));
                    }
                    if let Some(v) = end_v {
                        mapped.push((e, Some(v), to_choice(et.end.turn), et.end.group));
                    }
                }
            }
            s.set_edge_turns(mapped);
        }
        // the corner type the caller chose, always asked: a type refused where it does not
        // exist, with its fit (the kernel picks a type itself only where none is asked)
        s.set_chamfer_corner(match p.chamfer_corner {
            ChamferCorner::Mitre => solidcore::blend::blend_corner::BlendChamferCorner::Mitre,
            ChamferCorner::Facet => solidcore::blend::blend_corner::BlendChamferCorner::Facet,
        });
        let prepared = prepare(k, &mut s, p.edges, p.section, p.laws);
        let prepared_ok = prepared.is_ok();
        // a set-back vertex is no Ball: its corner is the one the setback is set on
        if !p.section.chamfer() {
            for &(v, _) in p.setbacks {
                s.add_set_back_vertex(v);
            }
        }
        for &f in p.earlier {
            s.add_earlier_pass_face(f);
        }
        s.set_roll_over_classify(p.roll_over == RollOverStep::Classify);
        s.set_roll_over_pass(match p.roll_over {
            RollOverStep::Concave(ends) => ends.to_vec(),
            RollOverStep::No | RollOverStep::Classify => Vec::new(),
        });
        s.set_seam_split(p.seam_split);
        s.set_point_rides(p.point_rides);
        let mut step = prepared
            .and_then(|()| s.create_corners(k, None))
            .map(|()| Ok(Vec::new()));
        if s.rolled_past_a_wall() {
            note_wall_roll();
        }
        // a swept turn the corners step refused, with the kernel's reason
        let pass_has_swept =
            p.turn == Turn::Swept || p.edge_turns.iter().any(|(_, et)| et.has_swept());
        let refused_turn = match &step {
            Err(e) if pass_has_swept && prepared_ok => {
                turn_refusal(&s, e, names.unwrap_or_else(|| Names::of(s.target())))
            }
            _ => None,
        };
        stopped.roll_overs = s.roll_overs().to_vec();
        // a vertex the corners step made no corner for, noted before a later step notes its
        // own failure over it
        let corner =
            step.is_ok() && s.error_info().code == FilletErrorType::CornerUnsupported as i32;
        s.set_overflow_first(p.overflow.is_some());
        s.set_classify_only(p.overflow.is_some_and(|o| o.classify_only));
        if let Ok(Ok(_)) = step {
            step = corners(&mut s, p.section, p.setbacks);
        }
        if s.keeps_edges() {
            PAST_A_RIM.with(|c| c.set(s.rolled_past_a_rim()));
        }
        s.set_mark_corner_patches(p.patches);
        s.set_concave_overflow_trim(p.trim.on);
        s.set_end_rim_trim(END_RIMS.with(std::cell::Cell::get) == EndRims::Trimmed);
        s.set_ride_edges(p.trim.ride_edges);
        let call = SessionCall {
            corner,
            patches: p.patches,
            chamfer: p.section.chamfer(),
        };
        let ran = match step {
            // the marks go with the session: read them before it drops
            Ok(Ok(set_back)) => match s.do_filleting(k, None) {
                Ok(()) => {
                    note_carried_past(s.size_carried_past());
                    s.corner_patch_faces().map(|marked| Ok((set_back, marked)))
                }
                Err(e) => {
                    if p.overflow.is_some()
                        && s.error_info().code == FilletErrorType::OverflowFirst as i32
                    {
                        stopped.overflow = Some(s.overflow_edges());
                        stopped.coupled = s.overflow_end_pairs();
                        stopped.tangent = s.tangent_join_edges();
                        stopped
                            .coupled
                            .extend_from_slice(s.mitred_edges().as_chunks::<2>().0);
                    }
                    stopped.crossing = s.bands_crossing_past_ends().to_vec();
                    stopped.meeting = s.bands_meeting_at_free_ends().to_vec();
                    // (#24996) rounds on one surface whose run-ons the merge could not take
                    // together, built in turns as crossing bands are
                    for pair in s.run_ons_along_rails().chunks(2) {
                        let noted = stopped
                            .crossing
                            .chunks(2)
                            .any(|c| c == pair || c.iter().rev().eq(pair.iter()));
                        if !noted {
                            stopped.crossing.extend_from_slice(pair);
                        }
                    }
                    let names = names.unwrap_or_else(|| Names::of(s.target()));
                    p.trim.unmapped_edge.set(matches!(
                        e.blend_failure(),
                        Some(BlendFailure::FilletEdgeMatchesNoBrepEdge { .. })
                    ));
                    let (error, edge) = blend_failure(&s, e, call, names);
                    fit_edge = edge;
                    Ok(Err(Refused::Error(error)))
                }
            },
            Ok(Err(refusal)) => Ok(Err(refusal)),
            Err(e) => {
                if let Some(why) = refused_turn {
                    Ok(Err(Refused::Error(crate::session::noted(&e, why))))
                } else {
                    let names = names.unwrap_or_else(|| Names::of(s.target()));
                    p.trim.unmapped_edge.set(matches!(
                        e.blend_failure(),
                        Some(BlendFailure::FilletEdgeMatchesNoBrepEdge { .. })
                    ));
                    let (error, edge) = blend_failure(&s, e, call, names);
                    fit_edge = edge;
                    Ok(Err(Refused::Error(error)))
                }
            }
        };
        // what the session reports of the blend's concave-overflow trim, kept for
        // [`blend_session`]'s retry
        if s.took_concave_overflow_trim() {
            p.trim.taken.set(true);
        }
        if s.passed_end_rim() && END_RIMS.with(std::cell::Cell::get) != EndRims::Off {
            END_RIMS.with(|c| c.set(EndRims::Watching(true)));
        }
        if s.left_an_edge_ride() {
            RIDES_LEFT.with(|n| n.set(n.get().wrapping_add(1)));
        }
        if s.auto_turn_asked() {
            p.trim.auto_turn_asked.set(true);
        }
        if s.met_a_turn() {
            p.trim.met_a_turn.set(true);
        }
        if s.kept_a_side_at_a_joint() {
            p.trim.kept_at_a_joint.set(true);
        }
        let mut limit = p.trim.limit.get();
        limit.at |= s.polygons_taken_at_their_limit();
        limit.near |= s.polygons_near_their_limit();
        p.trim.limit.set(limit);
        ran
    };
    let (set_back, marked) = match done? {
        Ok(d) => d,
        Err(refusal) => {
            b.refresh_cached_topology();
            return Ok(Err(match refusal {
                // the edge the size was found for, or the unsized refusal was refused on
                Refused::Error(e @ (Error::TooLarge { .. } | Error::NoRoomBecause { .. })) => {
                    Refused::Error(sized_on(k, b, fit_edge, e)?)
                }
                r => r,
            }));
        }
    };
    let stitched = stitch_and_orient(k, b, &StitchAndOrientOptions::default());
    // the cached topology, true again for what reads the body next
    b.refresh_cached_topology();
    if let Err(e) = stitched {
        return Ok(Err(Refused::Error(status(e))));
    }
    if !turned.is_empty() {
        seams_back(k, b, turned)?;
        b.refresh_cached_topology();
    }
    let faces: Vec<FaceId> = b
        .face_list()
        .iter()
        .copied()
        .filter(|f| !before.contains(f))
        .collect();
    if faces.is_empty() {
        return Ok(Err(Refused::Error(Error::NoEffect)));
    }
    // proved, the rounds' faces and their neighbours are checked: none may cross its own
    // boundary. Closed, a result is tested as topology only ([`Contract::Closed`])
    if p.contract == Contract::Proved {
        match rounds_cross(k, b, &faces) {
            Ok(()) => {}
            Err(e @ SolidError::RoundRefused { .. }) => {
                return Ok(Err(Refused::Error(room::refusal(b, e, false))));
            }
            Err(e) => return Err(e),
        }
    }
    let mut patches = Vec::new();
    if p.patches {
        // the stitch keeps the faces filleting made: a corner's patch is the faces marked
        // with its index
        let live = b.face_list().to_vec();
        let marked: HashMap<FaceId, usize> = marked.into_iter().map(|(i, f)| (f, i)).collect();
        for &index in &set_back {
            let patch: Vec<FaceId> = live
                .iter()
                .copied()
                .filter(|f| marked.get(f) == Some(&index))
                .collect();
            if patch.is_empty() {
                return Ok(Err(Refused::Error(Error::Unsupported(
                    "a set-back corner whose patch has no face",
                ))));
            }
            patches.push(patch);
        }
        // the marks are the session's: none is left on the body's faces
        for f in live {
            let at = EntityRef::Face(f);
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(at)
                .into_iter()
                .filter(|(_, a)| a.attribute_id() == ids::FILLET_CORNER_FACE)
                .map(|(h, _)| h)
                .collect();
            for h in marks {
                b.remove_attribute(at, h)?;
            }
        }
    }
    Ok(Ok(Made { faces, patches }))
}

/// [`pass`] whose refusals are the operation's (a corner refused is [`Error::CornerRefused`]).
fn pass_or_refuse(k: &mut Kernel, b: &mut Brep, p: Pass<'_>) -> solidcore::Result<Result<Made>> {
    Ok(match pass(k, b, p, &mut Stopped::default())? {
        Ok(made) => Ok(made),
        Err(Refused::Corner(corner)) => Err(Error::CornerRefused { corner }),
        Err(Refused::Error(e)) => Err(e),
    })
}

/// A plain pass of `edges` with `section`, turning as `turn` (or per-edge `edge_turns`), handed
/// `earlier`'s faces.
fn together<'a>(
    edges: &'a [EdgeId],
    section: Section<'a>,
    turn: Turn,
    edge_turns: &'a [(EdgeId, EdgeEndTurns)],
    earlier: &'a [FaceId],
    contract: Contract,
    trim: &'a ConcaveTrim,
) -> Pass<'a> {
    Pass {
        edges,
        section,
        laws: Vec::new(),
        setbacks: &[],
        earlier,
        patches: false,
        overflow: None,
        turn,
        edge_turns,
        chamfer_corner: ChamferCorner::Mitre,
        roll_over: RollOverStep::No,
        contract,
        trim,
        seam_split: false,
        point_rides: &[],
    }
}

/// Whether the rounds that overflow go first ([`overflow_first`]).
const OVERFLOW_GOES_FIRST: bool = true;

/// The attribute id of [`Picked`]: ops' own, below the applications' (`ids::USER_1` and up,
/// [`crate::provenance::FIRST_ID`]) and above the kernel's.
const PICKED_ID: u64 = ids::USER_1 - 1;

/// The attribute id of [`InputEdge`]: ops' own, below `ids::USER_1` (`-1..=-7` are used).
const INPUT_EDGE_ID: u64 = ids::USER_1 - 8;

/// The attribute id of [`Picked`] inside one blend session's two passes ([`overflow_first`],
/// [`roll_over`]), apart from [`PICKED_ID`]. Such a session may be one turn of a blend built in
/// turns ([`in_turns`]), whose picks still carry the turns' tags, numbered over every turn's
/// picks. Under one id the session would read those tags in place of its own (the first
/// attribute of an id is the one found) and leave picks sharp, and would take off tags the
/// later turns find their edges by.
const PASS_PICKED_ID: u64 = ids::USER_1 - 11;

/// An edge of the Roll-over's input that was not asked, put on before its first pass and
/// handed on through every split and copy ([`roll_over`]).
#[derive(Debug, Clone, PartialEq)]
struct InputEdge;

impl AttributeHandlers for InputEdge {}

/// Which asked edge an edge stands for, put on the asked edges before an overflowing blend
/// goes first and handed on through every split and copy, so afterwards the edges carrying it
/// are what the overflow left of that edge (none: it removed the edge whole).
#[derive(Debug, Clone, PartialEq)]
struct Picked(usize);

impl AttributeHandlers for Picked {}

/// The attribute id of [`Picked`] through the turns of [`sides_in_turns`], apart from
/// [`PICKED_ID`]: a turn's overflowing rounds tag their edges by their places among that turn's
/// picks ([`overflow_first`]) and read the first such tag, so under one id they would read the
/// turns' places instead and leave picks sharp.
const SIDE_PICKED_ID: u64 = ids::USER_1 - 10;

/// The attribute [`Picked`] on `e`, with its handle.
fn picked_on(b: &Brep, e: EdgeId) -> Option<(AttributeHandle, usize)> {
    picked_under(b, e, PICKED_ID)
}

/// The attribute [`Picked`] under the id `tag` on `e`, with its handle.
fn picked_under(b: &Brep, e: EdgeId, tag: u64) -> Option<(AttributeHandle, usize)> {
    let (h, a) = b
        .entity_attributes(EntityRef::Edge(e))
        .into_iter()
        .find(|(_, a)| a.attribute_id() == tag)?;
    a.application_value::<Picked>().map(|p| (h, p.0))
}

/// `b` with [`Picked`] off its edges.
fn untagged(b: &mut Brep) -> solidcore::Result<()> {
    untagged_under(b, PICKED_ID)
}

/// `b` with [`Picked`] under the id `tag` off its edges.
fn untagged_under(b: &mut Brep, tag: u64) -> solidcore::Result<()> {
    for e in b.edge_list().to_vec() {
        if let Some((h, _)) = picked_under(b, e, tag) {
            b.remove_attribute(EntityRef::Edge(e), h)?;
        }
    }
    Ok(())
}

/// Apply the kernel's separate-End plan with the ordinary ops blend passes.
fn separated_end_passes(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    kind: Blend,
    contract: Contract,
    trim: &ConcaveTrim,
) -> solidcore::Result<Option<Result<()>>> {
    let section = if kind == Blend::Chamfer {
        SectionKind::Chamfer
    } else {
        SectionKind::Round
    };
    let groups = match separate_end_plan(k, b, picked, sizes, section) {
        Ok(SeparateEndPlan::NotApplicable) => return Ok(None),
        Ok(SeparateEndPlan::Limited { size, edge }) => {
            let kind = if section == SectionKind::Chamfer {
                FitKind::Distance
            } else {
                FitKind::Radius
            };
            return Ok(Some(Err(Error::TooLarge {
                size,
                kind,
                at: edge_point(k, b, edge)?,
                face: None,
                why: Some(RoomReason::RailLeavesFace),
                builds: false,
                below: None,
            })));
        }
        Ok(SeparateEndPlan::Ends(groups)) => groups,
        Err(e) => {
            let error = match &e {
                SolidError::BlendRefused { refusal, .. } => refused(Names::of(b), refusal),
                _ => failure(&e),
            };
            return match error {
                Some(error) => Ok(Some(Err(crate::session::noted(&e, error)))),
                None => Err(e),
            };
        }
    };
    let pass_group = |k: &mut Kernel, b: &mut Brep, edges: &[EdgeId], sizes: &[f64]| {
        let chamfers: Vec<_> = if kind == Blend::Chamfer {
            sizes
                .iter()
                .map(|&d| ChamferSize::Distances([d, d]))
                .collect()
        } else {
            Vec::new()
        };
        let section = if kind == Blend::Chamfer {
            Section::Chamfer {
                sizes: &chamfers,
                along: &[],
            }
        } else {
            Section::Round(sizes)
        };
        pass_or_refuse(
            k,
            b,
            together(edges, section, Turn::Mitre, &[], &[], contract, trim),
        )
        .map(|result| result.map(|_| ()))
    };
    groups.build(k, b, pass_group).map(Some)
}

/// Chamfers whose Ends meet across an unblended edge, built in the kernel's passes
/// ([`solidcore::blend::blend_corner::crossing_ends`]), each the ordinary chamfer pass;
/// `None` where the kernel plans no passes.
fn crossing_end_passes(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    turn: Turn,
    chamfer_corner: ChamferCorner,
    contract: Contract,
    trim: &ConcaveTrim,
) -> solidcore::Result<Option<Result<()>>> {
    let facet = chamfer_corner == ChamferCorner::Facet;
    let CrossingEndPlan::Passes(passes) = crossing_end_plan(k, b, picked, sizes, facet)? else {
        return Ok(None);
    };
    let pass_group = |k: &mut Kernel, b: &mut Brep, edges: &[EdgeId], sizes: &[f64]| {
        let chamfers: Vec<_> = sizes
            .iter()
            .map(|&d| ChamferSize::Distances([d, d]))
            .collect();
        let p = Pass {
            edges,
            section: Section::Chamfer {
                sizes: &chamfers,
                along: &[],
            },
            laws: Vec::new(),
            setbacks: &[],
            earlier: &[],
            patches: false,
            overflow: None,
            turn,
            edge_turns: &[],
            chamfer_corner,
            roll_over: RollOverStep::No,
            contract,
            trim,
            seam_split: false,
            point_rides: &[],
        };
        pass_or_refuse(k, b, p).map(|result| result.map(|_| ()))
    };
    passes.build(k, b, pass_group).map(Some)
}

/// The attribute id of [`FirstPassFace`]: ops' own, below `ids::USER_1` (`-1..=-6` are used by
/// `Picked`, `separate_ends`, `crossing_ends`/`TurnMade`, `AlongOf`, and `mixed_saddle`).
const FIRST_PASS_FACE_ID: u64 = ids::USER_1 - 7;

/// A face created by pass 1 of [`mixed_saddle_passes`], carrying its [`BlendFaceKind`] through
/// any body copy or split cleanup that pass 2 performs so `k.blend_face_log` and
/// [`Blended::made`] report the surviving faces by their final [`FaceId`] on the returned body.
#[derive(Debug, Clone, PartialEq)]
struct FirstPassFace(BlendFaceKind);

impl AttributeHandlers for FirstPassFace {}

/// Attach [`FirstPassFace`] attributes for every face recorded in `log` that is live on `b`.
fn tag_first_pass_faces(b: &mut Brep, log: Option<&BlendFaceLog>) -> solidcore::Result<()> {
    let Some(log) = log else {
        return Ok(());
    };
    let mut tagged = HashSet::new();
    for m in log.sessions.iter().flatten() {
        if tagged.insert(m.face) && b.face(m.face).is_ok() {
            b.add_attribute(
                EntityRef::Face(m.face),
                Attribute::application(FIRST_PASS_FACE_ID, Behavior::Copy, FirstPassFace(m.kind)),
            )?;
        }
    }
    Ok(())
}

/// Remove every [`FirstPassFace`] attribute from `b` and return the surviving faces in `b`'s
/// face order.
fn take_first_pass_faces(b: &mut Brep) -> solidcore::Result<Vec<MadeBlendFace>> {
    let mut found = Vec::new();
    let mut handles = Vec::new();
    for &face in b.face_list() {
        let mut kind = None;
        for (handle, attr) in b.entity_attributes(EntityRef::Face(face)) {
            if attr.attribute_id() != FIRST_PASS_FACE_ID {
                continue;
            }
            if let Some(FirstPassFace(k)) = attr.application_value::<FirstPassFace>() {
                if kind.is_none() {
                    kind = Some(*k);
                }
            }
            handles.push((face, handle));
        }
        if let Some(kind) = kind {
            found.push(MadeBlendFace { face, kind });
        }
    }
    for (face, handle) in handles {
        b.remove_attribute(EntityRef::Face(face), handle)?;
    }
    Ok(found)
}

/// A planner of [`mixed_saddle_passes`]: [`mixed_saddle_plan`], then [`leaning_rim_plan`]
/// before the single pass, [`curved_rim_plan`] after every other
/// route refused ([`curved_rim_in_passes`]).
type SaddlePlanner =
    fn(&Kernel, &mut Brep, &[EdgeId], &[f64]) -> solidcore::Result<MixedSaddlePlan>;

/// Two-pass corners of constant-radius rounds ([`solidcore::blend::blend_corner::mixed_saddle`]),
/// as `planner` plans them. The first pass leaves either arcs joining the second pass's rim
/// edges or mitres continuing its wall edges. A rim built first keeps the caller's turns at
/// its other corners; with a swept turn asked anywhere a mitre plan is not taken (`None`), as
/// a swept rim corner at a picked wall leaves no mitre to continue. Arc plans mitre their
/// isolated first edges. A rim between leaning walls is a blend of its own, built with every
/// route one asked alone has ([`blend_on_body_inner`]).
#[allow(clippy::too_many_arguments)]
fn mixed_saddle_passes(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    options: BlendOptions,
    expect: Expect,
    dropped: &mut [bool],
    crossing: &mut Vec<[usize; 2]>,
    trim: &ConcaveTrim,
    planner: SaddlePlanner,
) -> solidcore::Result<Option<Result<Blended>>> {
    let MixedSaddlePlan::Passes(plan) = planner(k, b, picked, sizes)? else {
        return Ok(None);
    };
    let mitres = plan.continues_mitres();
    if mitres && any_swept(options.turn, edge_turns) {
        return Ok(None);
    }
    plan.tag_before_first(k, b)?;
    let (first_edges, first_sizes) = plan.first_pass();
    let (first_turn, first_turns) = if mitres {
        let turns: Vec<_> = picked
            .iter()
            .zip(edge_turns)
            .filter(|(e, _)| first_edges.contains(e))
            .map(|(&e, &t)| (e, EdgeEndTurns::uniform(t)))
            .collect();
        (options.turn, turns)
    } else {
        (Turn::Mitre, Vec::new())
    };
    let outer_log = k.blend_face_log.take();
    if outer_log.is_some() || plan.first_alone() {
        k.blend_face_log = Some(BlendFaceLog::default());
    }
    let first_res = if plan.first_alone() {
        let first_picks = plan.first_picks();
        let list = b.edge_list();
        let at: Vec<usize> = first_edges
            .iter()
            .filter_map(|e| list.iter().position(|x| x == e))
            .collect();
        let turns: Vec<EdgeTurn> = first_picks
            .iter()
            .filter_map(|&i| edge_turns.get(i).copied())
            .collect();
        let mut first_crossing = Vec::new();
        let rim = blend_on_body_inner(
            k,
            b,
            None,
            Blend::Round,
            &at,
            &first_sizes,
            &turns,
            &[],
            Corners::Filled,
            options,
            &mut first_crossing,
            Some(expect),
            false,
            trim,
        );
        for [a, z] in first_crossing {
            if let (Some(&oa), Some(&oz)) = (first_picks.get(a), first_picks.get(z)) {
                crossing.push([oa, oz]);
            }
        }
        rim.map(|rim| {
            rim.map(|rim| {
                for (&pick, was_dropped) in first_picks.iter().zip(rim.dropped) {
                    if let (true, Some(flag)) = (was_dropped, dropped.get_mut(pick)) {
                        *flag = true;
                    }
                }
                k.blend_face_log
                    .iter()
                    .flat_map(|log| log.sessions.iter().flatten())
                    .map(|made| made.face)
                    .collect::<Vec<FaceId>>()
            })
        })
    } else {
        pass_or_refuse(
            k,
            b,
            together(
                &first_edges,
                Section::Round(&first_sizes),
                first_turn,
                &first_turns,
                &[],
                options.contract,
                trim,
            ),
        )
        .map(|made| made.map(|made| made.faces))
    };
    let logged = outer_log.is_some();
    let first_log = std::mem::replace(&mut k.blend_face_log, outer_log).filter(|_| logged);
    let first_made = match first_res? {
        Ok(faces) => faces,
        Err(e) => return Ok(Some(Err(e))),
    };
    let Some(second) = plan.prepare_second_pass(k, b, &first_made)? else {
        return Ok(Some(Err(Error::NoRoom)));
    };
    for pick_idx in second.dropped_picks {
        if let Some(flag) = dropped.get_mut(pick_idx) {
            *flag = true;
        }
    }
    let edge_list = b.edge_list();
    let mut pass2_indices = Vec::new();
    let mut pass2_sizes = Vec::new();
    let mut pass2_origin = Vec::new();
    let mut pass2_turns = Vec::new();
    let mut pass2_continues = Vec::new();
    for ((((&e, &size), &origin), &turn_src), &continues) in second
        .edges
        .iter()
        .zip(&second.sizes)
        .zip(&second.origin_pick)
        .zip(&second.turn_pick)
        .zip(&second.continues_pick)
    {
        let Some(pos) = edge_list.iter().position(|&x| x == e) else {
            return Ok(Some(Err(Error::Exception)));
        };
        pass2_indices.push(pos);
        pass2_sizes.push(size);
        pass2_origin.push(origin);
        pass2_continues.push(continues);
        if !edge_turns.is_empty() {
            if let Some(&et) = edge_turns.get(turn_src) {
                pass2_turns.push(et);
            }
        }
    }
    if pass2_indices.is_empty() {
        return Ok(Some(done(k, b, expect, options.contract)?.map(|()| {
            if let (Some(log), Some(first)) = (k.blend_face_log.as_mut(), first_log) {
                log.sessions.extend(first.sessions);
            }
            Blended {
                dropped: dropped.to_vec(),
                holes: Vec::new(),
                made: Vec::new(),
            }
        })));
    }
    tag_first_pass_faces(b, first_log.as_ref())?;
    let outer_log = k.blend_face_log.take();
    if outer_log.is_some() {
        k.blend_face_log = Some(BlendFaceLog::default());
    }
    let mut pass2_crossing = Vec::new();
    let pass2_res = blend_on_body_inner(
        k,
        b,
        None,
        Blend::Round,
        &pass2_indices,
        &pass2_sizes,
        &pass2_turns,
        &[],
        Corners::Filled,
        options,
        &mut pass2_crossing,
        Some(expect),
        false,
        trim,
    );
    let pass2_log = std::mem::replace(&mut k.blend_face_log, outer_log);
    let pass2 = pass2_res?;
    let surviving_first = take_first_pass_faces(b)?;
    for [a, z] in pass2_crossing {
        if let (Some(Some(oa)), Some(Some(oz))) =
            (pass2_origin.get(a).copied(), pass2_origin.get(z).copied())
        {
            crossing.push([oa, oz]);
        }
    }
    let pass2_blended = match pass2 {
        Ok(blended) => blended,
        Err(e) => return Ok(Some(Err(e))),
    };
    if let Some(log) = k.blend_face_log.as_mut() {
        if !surviving_first.is_empty() {
            log.sessions.push(surviving_first);
        }
        if let Some(p2) = pass2_log {
            log.sessions.extend(p2.sessions);
        }
    }
    for ((&was_dropped, &origin), &continues) in pass2_blended
        .dropped
        .iter()
        .zip(&pass2_origin)
        .zip(&pass2_continues)
    {
        if was_dropped {
            // A wall round that stops short of its mitre is not whole either.
            if let Some(pick_idx) = origin.or(continues) {
                if let Some(flag) = dropped.get_mut(pick_idx) {
                    *flag = true;
                }
            }
        }
    }
    Ok(Some(Ok(Blended {
        dropped: dropped.to_vec(),
        holes: Vec::new(),
        made: Vec::new(),
    })))
}

/// Whether `e` is on a tangent chain of `edges` with one of `others` ([`chains_among`]).
fn chained_to_one_of(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    e: EdgeId,
    others: &[EdgeId],
) -> solidcore::Result<bool> {
    let chains = chains_among(k, b, edges, BAND_CHAIN_TANGENCY)?;
    let chain_of = |e: EdgeId| edges.iter().zip(&chains).find(|(x, _)| **x == e);
    let Some((_, own)) = chain_of(e) else {
        return Ok(false);
    };
    Ok(others
        .iter()
        .any(|&o| chain_of(o).is_some_and(|(_, chain)| chain == own)))
}

/// The pairs of `edges` that must be built in one pass for the ball at a corner of `b`. A ball closes
/// a corner where three or more edges meet, every one of them is in `edges` with one radius (`sizes`,
/// one per edge), and all are convex or all concave. The pairs are each two edges at that corner. An
/// asked edge that ends at one of these edges belongs to them too, and so on along the chain: built
/// later, it would not meet the first rounds at an inside corner.
///
/// # Errors
/// The kernel's errors from the topology walks.
fn ball_pairs(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    sizes: &[f64],
) -> solidcore::Result<Vec<[EdgeId; 2]>> {
    let size = |e: EdgeId| {
        edges
            .iter()
            .position(|&x| x == e)
            .and_then(|i| sizes.get(i))
    };
    let mut corners: Vec<(Vec<EdgeId>, bool)> = Vec::new();
    let mut seen = Vec::new();
    for &e in edges {
        for v in edge::vertices(b, e, None)?.into_iter().flatten() {
            if seen.contains(&v) {
                continue;
            }
            seen.push(v);
            let at = vertex::edges(b, v, None)?;
            let picked: Vec<EdgeId> = at.iter().copied().filter(|x| edges.contains(x)).collect();
            let mut ball = at.len() > 2
                && picked.len() == at.len()
                && picked
                    .iter()
                    .all(|&x| size(x).is_some() && size(x) == size(e));
            if ball {
                // an edge whose side cannot be told makes no ball here, and refuses nothing
                let side = is_concave_edge(k, b, e).ok();
                for &x in &picked {
                    ball = ball && side.is_some() && is_concave_edge(k, b, x).ok() == side;
                }
            }
            corners.push((picked, ball));
        }
    }
    let mut kept: Vec<EdgeId> = Vec::new();
    let mut pairs = Vec::new();
    while let Some(i) = corners
        .iter()
        .position(|(picked, ball)| *ball || picked.iter().any(|e| kept.contains(e)))
    {
        let (picked, _) = corners.swap_remove(i);
        pairs.extend(
            picked
                .windows(2)
                .filter_map(|w| <[EdgeId; 2]>::try_from(w).ok()),
        );
        kept.extend(picked);
    }
    Ok(pairs)
}

/// The split of [`overflow_first_split`], tried in this order. First the rounds that share a
/// corner's ball are kept together ([`ball_pairs`]), where there is such a corner. Then
/// the original overflow split, then, only if refused, the same construction
/// with fitting tangent joins coupled too. Both attempts keep mandatory pairs.
/// A saved untouched input supplies the retry; a successful first result is returned
/// immediately, and two refusals keep the first one's message and session notes.
#[allow(clippy::too_many_arguments)] // the C API's overflow_first, with retry pairs
fn overflow_first(
    k: &mut Kernel,
    b: &mut Brep,
    fresh: Brep,
    edges: &[EdgeId],
    sizes: &[f64],
    section: fn(&[f64]) -> Section<'_>,
    turn: Turn,
    edge_turns: &[EdgeEndTurns],
    overflowing: &[EdgeId],
    coupled: &[[EdgeId; 2]],
    tangent: &[[EdgeId; 2]],
    split_from: Option<(Snapshot, Option<BlendFaceLog>)>,
    pass: &Pass<'_>,
    dropped: &mut [bool],
    expect: Expect,
    contract: Contract,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Brep>> {
    // Snapshot failure only disables the optional retry; it cannot refuse a main result.
    let saved = if tangent.is_empty() {
        None
    } else {
        fresh.snapshot().ok().zip(b.snapshot().ok())
    };
    let notes = || {
        (
            trim.noted(),
            trim.unmapped_edge.get(),
            trim.limit.get(),
            trim.kept_at_a_joint.get(),
        )
    };
    let restore_notes = |(noted, unmapped, limit, kept)| {
        trim.note_back(noted);
        trim.unmapped_edge.set(unmapped);
        trim.limit.set(limit);
        trim.kept_at_a_joint.set(kept);
    };
    let log = k.blend_face_log.clone();
    let note = crate::session::note();
    let failure = crate::session::failed_so_far();
    let noted = notes();
    let dropped_before = dropped.to_vec();
    let run = |k: &mut Kernel,
               b: &mut Brep,
               fresh,
               pairs: &[[EdgeId; 2]],
               dropped: &mut [bool]|
     -> solidcore::Result<Result<Brep>> {
        match overflow_first_split(
            k,
            b,
            fresh,
            edges,
            sizes,
            section,
            turn,
            edge_turns,
            overflowing,
            pairs,
            dropped,
            expect,
            contract,
            trim,
        )? {
            Ok(made) => Ok(finish_under(k, made, expect, contract)?.map(|(made, _)| made)),
            Err(e) => Ok(Err(e)),
        }
    };
    // A round that goes first alone leaves the others no corner to close with a ball
    // (tangency-labs/solidcraft#44355), so the rounds of a ball first go together. Where that does
    // not build, everything below runs as it does without a ball.
    let balls = if matches!(section(sizes), Section::Round(_)) {
        ball_pairs(k, b, edges, sizes)?
    } else {
        Vec::new()
    };
    let before = if balls.is_empty() {
        None
    } else {
        fresh.snapshot().ok().zip(b.snapshot().ok())
    };
    let fresh = if let Some((untouched, classified)) = before {
        let mut joined = coupled.to_vec();
        joined.extend(balls);
        let kept = crate::attempts::run_nested("ops.session.overflow_with_balls", || {
            run(k, b, fresh, &joined, dropped)
        });
        match kept {
            Ok(Ok(made)) => return Ok(Ok(made)),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => return Ok(Err(e)),
            Ok(Err(_)) | Err(_) => {}
        }
        k.blend_face_log.clone_from(&log);
        crate::session::note_back(note);
        crate::session::failure_back(failure.clone());
        restore_notes(noted);
        dropped.copy_from_slice(&dropped_before);
        let mut again = Brep::default();
        again.restore(untouched);
        b.restore(classified);
        again
    } else {
        fresh
    };
    let first = run(k, b, fresh, coupled, dropped);
    match &first {
        Err(e) if e.is_cancelled() => return first,
        Ok(Ok(_) | Err(Error::Cancelled | Error::OutOfFuel { .. })) => return first,
        Ok(Err(_)) | Err(_) => {}
    }
    let failed_log = k.blend_face_log.clone();
    let failed_note = crate::session::note();
    let failed_failure = crate::session::failed_so_far();
    let failed_notes = notes();
    let failed_dropped = dropped.to_vec();
    // This recovery is part of the original construction too. If it builds,
    // keep its result before considering any additional tangent constraints.
    if let Some((saved, log)) = split_from {
        if split_from_before(k, b, pass, &SplitAt::SEAMS, saved, log.as_ref())?.is_some()
            && done(k, b, expect, contract)?.is_ok()
        {
            for (to, from) in dropped.iter_mut().zip(dropped_before) {
                *to = from;
            }
            return Ok(Ok(std::mem::take(b)));
        }
    }
    let Some((saved, classified)) = saved else {
        k.blend_face_log = failed_log;
        crate::session::note_back(failed_note);
        crate::session::failure_back(failed_failure);
        restore_notes(failed_notes);
        return first;
    };
    k.blend_face_log = log;
    crate::session::note_back(note);
    crate::session::failure_back(failure);
    restore_notes(noted);
    for (to, from) in dropped.iter_mut().zip(dropped_before) {
        *to = from;
    }
    let mut fresh = Brep::default();
    fresh.restore(saved);
    b.restore(classified);
    let mut joined = coupled.to_vec();
    joined.extend_from_slice(tangent);
    let retry = crate::attempts::run_nested("ops.session.overflow_tangent_joins", || {
        run(k, b, fresh, &joined, dropped)
    });
    match retry {
        Ok(Ok(made)) => return Ok(Ok(made)),
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => return Ok(Err(e)),
        Ok(Err(_)) | Err(_) => {}
    }
    k.blend_face_log = failed_log;
    crate::session::note_back(failed_note);
    crate::session::failure_back(failed_failure);
    restore_notes(failed_notes);
    for (to, from) in dropped.iter_mut().zip(failed_dropped) {
        *to = from;
    }
    first
}

/// The rounds of [`blend`] when blends of several edges overflow their faces (the first call
/// stopped in `b`, `edges` its edges, `sizes` theirs, `overflowing` the edges whose blends it
/// found to overflow, `coupled` the pairs it must keep together): blends that overflow on their own
/// (each edge's alone, classified in `b`, where nothing was built) and in the first call go
/// first on `fresh` (the untouched input, copied before the first call; a copy keeps the order,
/// so the edge at index i of `b` is at index i of `fresh`), the asked edges tagged ([`Picked`]).
/// A blend whose classification alone fails (not a refusal: the kernel builds no geometry for
/// it alone) goes as the first call found it, which blended it with the others (#10843). A
/// blend refused alone is refused, but for one that does not overflow and is too large only alone, on
/// a chain with one that overflows ([`chained_to_one_of`]).
/// A blend that overflows alone but not with the other asked blends (#22796: a round that
/// alone runs on past its end into a notch, where with the round of the notch's side edge it
/// turns the corner) stays with the others: going first, it would be built past its corner
/// before the round it meets there. Each other asked edge is then what is left of it, the
/// edges carrying its tag, rounded at its size in a second pass that is handed the faces the
/// first made, so it meets the first rounds as one blend. An asked edge with nothing left is
/// `dropped`. Where a first round took one whole that it runs on into, or is refused beside one,
/// all are first tried in one pass, which leaves none sharp ([`chain_as_one`]). Two rounds coupled
/// at a mitre or an overflowing end go first together. Where none goes first, or all do, the edges
/// are rounded together as before. Every pass turns as `turn`. The result is `fresh`, untagged.
#[allow(clippy::too_many_arguments)] // the C API's overflow_first
fn overflow_first_split(
    k: &mut Kernel,
    b: &mut Brep,
    mut fresh: Brep,
    edges: &[EdgeId],
    sizes: &[f64],
    section: fn(&[f64]) -> Section<'_>,
    turn: Turn,
    edge_turns: &[EdgeEndTurns],
    overflowing: &[EdgeId],
    coupled: &[[EdgeId; 2]],
    dropped: &mut [bool],
    expect: Expect,
    contract: Contract,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Brep>> {
    let order = b.edge_list().to_vec();
    let fresh_list = fresh.edge_list().to_vec();
    let mut again = Vec::new();
    for e in edges {
        let at = order.iter().position(|x| x == e);
        match at.and_then(|i| fresh_list.get(i)) {
            Some(&to) => again.push(to),
            None => return Ok(Err(Error::Exception)),
        }
    }
    let mut goes_first = vec![false; edges.len()];
    for (i, ((&e, &to), &size)) in edges.iter().zip(&again).zip(sizes).enumerate() {
        fresh.add_attribute(
            EntityRef::Edge(to),
            Attribute::application(PASS_PICKED_ID, Behavior::Copy, Picked(i)),
        )?;
        // A non-overflowing edge coupled to another edge (e.g., a TightCorner bridge arc whose
        // radius only builds together with its flanking straight rounds) cannot go first on its
        // own and must not be probed alone without its coupled neighbours.
        if !overflowing.contains(&e) && coupled.iter().any(|[a, z]| *a == e || *z == e) {
            continue;
        }
        let mut stopped = Stopped::default();
        let alone = Pass {
            edges: &[e],
            section: section(std::slice::from_ref(&size)),
            laws: Vec::new(),
            setbacks: &[],
            earlier: &[],
            patches: false,
            overflow: Some(Overflow {
                classify_only: true,
            }),
            turn: edge_turns.get(i).map_or(turn, |et| et.max_turn().turn),
            edge_turns: &[],
            chamfer_corner: ChamferCorner::Mitre,
            roll_over: RollOverStep::No,
            contract,
            trim,
            seam_split: false,
            point_rides: &[],
        };
        // (#10843) an edge whose blend alone fails (a corner arc of a plate's outline, whose
        // trace alone has no section where it runs on into unblended sides) is not classified:
        // it goes as the first call, which blended it with the others, found it. A failure that
        // was only given a size is one too
        let mut unclassified = false;
        let classification =
            b.with_rollback_untouched(|probe| pass(k, probe, alone, &mut stopped), |_| false)?;
        match classification {
            Err(Refused::Error(why))
                if stopped.overflow.is_none()
                    && (why.is_a_failure_given_a_size()
                        || matches!(&why, Error::BlendFailed { class, .. } if !class.is_refusal())) =>
            {
                unclassified = true;
            }
            // too large alone, but one that overflows runs on into it: its round there ends on
            // that one's, not on the faces it does not fit beside alone
            Err(Refused::Error(
                Error::NoRoom | Error::NoRoomBecause { .. } | Error::TooLarge { .. },
            )) if stopped.overflow.is_none()
                && !overflowing.contains(&e)
                && chained_to_one_of(k, b, edges, e, overflowing)? => {}
            Err(Refused::Error(why)) if stopped.overflow.is_none() => return Ok(Err(why)),
            Err(Refused::Corner(_)) => {
                return Ok(Err(Error::Unsupported(
                    "an overflowing round refused at a corner it was not asked to set back",
                )));
            }
            // a classification builds nothing: a built one is the kernel's inconsistency
            Ok(_) => return Ok(Err(Error::Exception)),
            Err(Refused::Error(_)) => {}
        }
        if let Some(flag) = goes_first.get_mut(i) {
            *flag = (unclassified || stopped.overflow.is_some_and(|over| !over.is_empty()))
                && overflowing.contains(&e);
        }
    }
    // a round coupled to one that goes first goes with it, through every pair
    let place = |e: &EdgeId| edges.iter().position(|p| p == e);
    let pairs: Vec<(usize, usize)> = coupled
        .iter()
        .filter_map(|[a, b]| Some((place(a)?, place(b)?)))
        .collect();
    let mut grew = true;
    while grew {
        grew = false;
        for &(a, b) in &pairs {
            if goes_first.get(a) != goes_first.get(b) {
                for i in [a, b] {
                    if let Some(flag) = goes_first.get_mut(i) {
                        *flag = true;
                    }
                }
                grew = true;
            }
        }
    }
    let (mut lead, mut lead_sizes, mut lead_turns, mut rest) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, ((&to, &size), &first)) in again.iter().zip(sizes).zip(&goes_first).enumerate() {
        if first {
            lead.push(to);
            lead_sizes.push(size);
            if let Some(&et) = edge_turns.get(i) {
                lead_turns.push((to, et));
            }
        } else {
            rest.push(i);
        }
    }
    if lead.is_empty() || rest.is_empty() {
        // a single pass: its rounds go together
        let sizes: Vec<f64> = sizes.to_vec();
        let all_turns: Vec<(EdgeId, EdgeEndTurns)> = again
            .iter()
            .copied()
            .zip(edge_turns.iter().copied())
            .collect();
        let one = pass_or_refuse(
            k,
            &mut fresh,
            together(
                &again,
                section(&sizes),
                turn,
                &all_turns,
                &[],
                contract,
                trim,
            ),
        )?;
        if let Err(e) = one {
            return Ok(Err(e));
        }
        untagged_under(&mut fresh, PASS_PICKED_ID)?;
        return Ok(Ok(fresh));
    }
    // the picks a round of a lead edge runs on into, and the input for them all in one pass where
    // it takes one of them whole. Failing to tell is none, a cancel aside
    let run_on = match rounds_run_into(k, &mut fresh, &again, sizes, &goes_first) {
        Err(e) if e.is_cancelled() => return Err(e),
        run_on => run_on.unwrap_or_default(),
    };
    // Any non-lead edge sharing a vertex of degree >= 3 among the picked edges with a lead edge
    // (such as a Setback corner whose top edges overflow holes while the upright edge does not).
    // Splitting such a corner is only valid if the first pass consumes those non-lead edges; if
    // any survives into the second pass, the corner vertex was already destroyed and the second
    // pass cannot build the true multi-edge corner (solidcraft#43975).
    let mut at_vertex: std::collections::BTreeMap<VertexId, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (i, &e) in edges.iter().enumerate() {
        if let Some(v) = edge::start_vertex(b, e)? {
            at_vertex.entry(v).or_default().push(i);
        }
        if let Some(v) = edge::end_vertex(b, e)? {
            let list = at_vertex.entry(v).or_default();
            if !list.contains(&i) {
                list.push(i);
            }
        }
    }
    let mut split_corners: Vec<(usize, bool)> = Vec::new();
    for indices in at_vertex.values() {
        let lead_count = indices
            .iter()
            .filter(|&&i| goes_first.get(i).copied().unwrap_or(false))
            .count();
        if indices.len() >= 3 && lead_count >= 1 {
            // When two or more edges of the same corner went in pass 1, pass 1 already built a
            // partial mitre across them; continuing with pass 2 onto that mitre omits the
            // 3-edge corner patch, so a single-pass refusal must not fall back to pass 2. When
            // only one edge went in pass 1 (e.g. a wide upright cliff round beside two small
            // top rounds), pass 1 made a single smooth round, so falling back to pass 2 stays
            // valid if the single pass refuses.
            let mitred_lead = lead_count >= 2;
            for &i in indices {
                if !goes_first.get(i).copied().unwrap_or(false) {
                    if let Some(entry) = split_corners.iter_mut().find(|(idx, _)| *idx == i) {
                        entry.1 |= mitred_lead;
                    } else {
                        split_corners.push((i, mitred_lead));
                    }
                }
            }
        }
    }
    let mut whole = if run_on.is_empty() && split_corners.is_empty() {
        None
    } else {
        match brep_copy(k, &fresh) {
            Err(e) if e.is_cancelled() => return Err(e),
            copy => copy.ok().map(|copy| (copy, k.blend_face_log.clone())),
        }
    };
    let lead_pass = together(
        &lead,
        section(&lead_sizes),
        turn,
        &lead_turns,
        &[],
        contract,
        trim,
    );
    let first = match pass_or_refuse(k, &mut fresh, lead_pass)? {
        Ok(made) => made.faces,
        // carried on straight past its end, the round going first can miss the face it is to end
        // on, where the pick it runs on into turns away: the ball rolled along both does not.
        // That refusal can have been given a size since (#10843)
        Err(no_room)
            if matches!(no_room, Error::NoRoom | Error::NoRoomBecause { .. })
                || no_room.is_no_room_given_a_size() =>
        {
            let Some((whole, log)) = whole else {
                return Ok(Err(no_room));
            };
            let all = (edges, sizes, edge_turns);
            let mut ended = None;
            let kept = kept_or_put_back(k, &mut Stopped::default(), trim, |k, _| {
                k.blend_face_log = log;
                let one = chain_as_one(k, b, whole, all, section, turn, expect, contract, trim)?;
                Ok(match one {
                    Ok(Some(made)) => Ok(made),
                    Ok(None) => Err(()),
                    Err(e) => {
                        ended = Some(e);
                        Err(())
                    }
                })
            })?;
            return Ok(kept.ok_or_else(|| ended.unwrap_or(no_room)));
        }
        Err(e) => return Ok(Err(e)),
    };
    let (mut rest_edges, mut rest_sizes, mut rest_turns, mut rest_survived, mut rest_dropped) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in rest {
        let mut left = false;
        for e in fresh.edge_list().to_vec() {
            if picked_under(&fresh, e, PASS_PICKED_ID).is_some_and(|(_, p)| p == i) {
                rest_edges.push(e);
                rest_sizes.push(sizes.get(i).copied().unwrap_or(0.0));
                if let Some(&et) = edge_turns.get(i) {
                    rest_turns.push((e, et));
                }
                left = true;
            }
        }
        if left {
            rest_survived.push(i);
        } else {
            rest_dropped.push(i);
        }
    }
    let split_survived: Vec<(usize, bool)> = split_corners
        .iter()
        .copied()
        .filter(|(i, _)| rest_survived.contains(i))
        .collect();
    if !split_survived.is_empty() {
        let must_not_fall_back = split_survived.iter().any(|&(_, mitred_lead)| mitred_lead);
        // A multi-edge corner was split across the two passes without the first pass consuming
        // its remaining edges: try running every picked edge in one pass instead of building a
        // second pass onto the already-altered corner (which drops the corner patch or fails).
        // If that single pass is refused and pass 1 only rounded a single edge at each split
        // corner, put the first pass's log and note back and continue with the two passes.
        if let Some((mut whole, log)) = whole.take() {
            let (order, copied) = (b.edge_list(), whole.edge_list());
            if let Some(all_again) = edges
                .iter()
                .map(|e| {
                    let at = order.iter().position(|x| x == e)?;
                    copied.get(at).copied()
                })
                .collect::<Option<Vec<EdgeId>>>()
            {
                let first_log = std::mem::replace(&mut k.blend_face_log, log);
                let note = crate::session::note();
                let all_turns: Vec<(EdgeId, EdgeEndTurns)> = all_again
                    .iter()
                    .copied()
                    .zip(edge_turns.iter().copied())
                    .collect();
                let one = together(
                    &all_again,
                    section(sizes),
                    turn,
                    &all_turns,
                    &[],
                    contract,
                    trim,
                );
                match pass_or_refuse(k, &mut whole, one)? {
                    Ok(_) => {
                        untagged_under(&mut whole, PASS_PICKED_ID)?;
                        dropped.fill(false);
                        return Ok(Ok(whole));
                    }
                    Err(e) if must_not_fall_back => return Ok(Err(e)),
                    Err(_) => {
                        k.blend_face_log = first_log;
                        crate::session::note_back(note);
                    }
                }
            } else if must_not_fall_back {
                return Ok(Err(Error::Exception));
            }
        } else if must_not_fall_back {
            return Ok(Err(Error::Exception));
        }
    }
    for i in rest_dropped {
        let taken = if run_on.contains(&i) {
            whole.take()
        } else {
            None
        };
        if let Some((whole, log)) = taken {
            // the faces logged so far are the first round's, given up if the one pass builds
            let first_log = std::mem::replace(&mut k.blend_face_log, log);
            let note = crate::session::note();
            let all = (edges, sizes, edge_turns);
            match chain_as_one(k, b, whole, all, section, turn, expect, contract, trim)? {
                Ok(Some(made)) => {
                    dropped.fill(false);
                    return Ok(Ok(made));
                }
                Ok(None) => {}
                Err(e) => return Ok(Err(e)),
            }
            k.blend_face_log = first_log;
            crate::session::note_back(note);
        }
        if let Some(flag) = dropped.get_mut(i) {
            *flag = true;
        }
    }
    if !rest_edges.is_empty() {
        // the second pass meets the first rounds as one blend: it is handed their faces
        let second = together(
            &rest_edges,
            section(&rest_sizes),
            turn,
            &rest_turns,
            &first,
            contract,
            trim,
        );
        if let Err(e) = pass_or_refuse(k, &mut fresh, second)? {
            return Ok(Err(e));
        }
    }
    // only of rounds that are built: a refusal above keeps its own reason, which other
    // constructions of the blend are tried for
    if dropped.contains(&true) {
        let sharp = solidcore::blend::run_out::leaves_sharp(k, b, edges, sizes, dropped)?;
        if let Some(&e) = sharp.and_then(|i| edges.get(i)) {
            let at = edge_end_points(b, e)?.map(|[p, q]| {
                let mid = p + (q - p) * 0.5;
                [mid.x, mid.y, mid.z]
            });
            return Ok(Err(Error::StripEdgeLeftSharp { at }));
        }
    }
    untagged_under(&mut fresh, PASS_PICKED_ID)?;
    Ok(Ok(fresh))
}

/// What a step beside a blend already made gave; none where it failed, so that the blend stands.
///
/// # Errors
/// A cancellation, or the fuel run out.
fn or_nothing<T>(step: solidcore::Result<T>) -> solidcore::Result<Option<T>> {
    match step {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The middle of the first of `asked` (the places of edges in `input`'s list `order`, each with its
/// round's radius), where the rounds of the others that meet it stop within it
/// ([`rounds_end_within`](solidcore::blend::run_out::rounds_end_within)).
///
/// # Errors
/// A cancellation, or the fuel run out.
fn stopped_within(
    k: &mut Kernel,
    input: &mut Brep,
    order: &[EdgeId],
    asked: impl Iterator<Item = (usize, f64)>,
) -> solidcore::Result<Option<Vec3>> {
    let (places, sizes): (Vec<usize>, Vec<f64>) = asked.unzip();
    let edges: Option<Vec<EdgeId>> = places.iter().map(|&at| order.get(at).copied()).collect();
    let Some(edges) = edges else {
        return Ok(None);
    };
    let within = solidcore::blend::run_out::rounds_end_within(k, input, &edges, &sizes);
    match (or_nothing(within)?, edges.first()) {
        (Some(true), Some(&e)) => Ok(edge_end_points(input, e)?.map(|[p, q]| p + (q - p) * 0.5)),
        _ => Ok(None),
    }
}

/// Where [`own_blend_missing`] reads each line across a face, as fractions of the line: close to its
/// ends too, as the larger blend may leave no more of the smaller one's than a corner at its end.
const OWN_BLEND_SAMPLES: [f64; 7] = [0.5, 0.005, 0.995, 0.05, 0.95, 0.25, 0.75];

/// How near the boundary a point of a blend of `size` counts as on it ([`own_blend_missing`]).
#[allow(
    clippy::float_arithmetic,
    reason = "a tolerance ops chooses, not a geometric quantity (docs/layers.md)"
)]
fn on_the_boundary(size: f64) -> f64 {
    size.abs() * 1e-4
}

/// Whether the body `made`, blended without the edge at `place` in `input`'s list, lacks that edge's
/// blend at `size`: built `alone` (a pass of that edge, whichever ids it holds: a copy's ids are its
/// own, its order is `input`'s) on a copy of `input`, its faces run through material that
/// `made` still has, or on a concave edge through room that `made` leaves empty. Where the larger
/// blend took all that this one would (the other piece of one rim, rounded by the same ball), they
/// lie on `made`'s own faces or clear of it, and nothing is missing. Read at the points of
/// [`interior_line_samples`] on each face; one nearer `made`'s boundary than a ten-thousandth of
/// `size` is on it. A blend that does not build alone says nothing: `None`.
///
/// # Errors
/// A cancellation, or the fuel run out.
fn own_blend_missing(
    k: &mut Kernel,
    input: &Brep,
    made: &Brep,
    alone: Pass<'_>,
    place: usize,
    size: f64,
) -> solidcore::Result<Option<bool>> {
    // the faces logged and the refusal noted are the body's that is returned, not this copy's
    let log = k.blend_face_log.clone();
    let note = crate::session::note();
    let build = |k: &mut Kernel| -> solidcore::Result<Option<(bool, Vec<[f64; 3]>)>> {
        let mut copy = brep_copy(k, input)?;
        let Some(own) = copy.edge_list().get(place).copied() else {
            return Ok(None);
        };
        let concave = is_concave_edge(k, &mut copy, own)?;
        let one = Pass {
            edges: std::slice::from_ref(&own),
            ..alone
        };
        let Ok(built) = pass_or_refuse(k, &mut copy, one)? else {
            return Ok(None);
        };
        let mut points = Vec::new();
        for f in built.faces {
            for at in OWN_BLEND_SAMPLES {
                for p in interior_line_samples(k, &mut copy, f, at)? {
                    points.push([p.x, p.y, p.z]);
                }
            }
        }
        Ok(Some((concave, points)))
    };
    let built = build(k);
    k.blend_face_log = log;
    crate::session::note_back(note);
    let (concave, points) = match built {
        Ok(Some(built)) => built,
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let near = on_the_boundary(size);
    let points: Vec<([f64; 3], f64)> = points.into_iter().map(|p| (p, near)).collect();
    let placed = crate::measure::locate_points_with_tolerances(k, made, &points);
    Ok(Some(placed.into_iter().any(|at| {
        matches!(
            at,
            Ok(crate::measure::Located::InRegion { material: Some(material), .. }) if material != concave
        )
    })))
}

/// The picks `all` (edges of `b`, sizes, turns) in one pass on `whole` (the untouched input, a
/// copy in `b`'s order), where the round going first took a pick whole that it runs on into
/// ([`rounds_run_into`]): a ball rolled along both leaves neither sharp (#37198). The result is
/// untagged and has passed the operation's own check. `None` where the pass or that check fails.
///
/// # Errors
/// A cancellation, or the fuel run out.
#[allow(clippy::too_many_arguments)] // as overflow_first
fn chain_as_one(
    k: &mut Kernel,
    b: &Brep,
    mut whole: Brep,
    all: (&[EdgeId], &[f64], &[EdgeEndTurns]),
    section: fn(&[f64]) -> Section<'_>,
    turn: Turn,
    expect: Expect,
    contract: Contract,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Option<Brep>>> {
    let (edges, sizes, edge_turns) = all;
    let (order, copied) = (b.edge_list(), whole.edge_list());
    let again: Option<Vec<EdgeId>> = edges
        .iter()
        .map(|e| {
            let at = order.iter().position(|x| x == e)?;
            copied.get(at).copied()
        })
        .collect();
    let Some(again) = again else {
        return Ok(Ok(None));
    };
    let turns: Vec<(EdgeId, EdgeEndTurns)> = again
        .iter()
        .copied()
        .zip(edge_turns.iter().copied())
        .collect();
    let build = || {
        let proved = proved_as_given(k, &whole, expect, contract)?;
        let one = together(&again, section(sizes), turn, &turns, &[], contract, trim);
        if let Err(e) = pass_or_refuse(k, &mut whole, one)? {
            return Ok(Err(e));
        }
        untagged_under(&mut whole, PASS_PICKED_ID)?;
        finish(k, whole, proved)
    };
    match build() {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => Ok(Err(e)),
        Ok(Ok(made)) => Ok(Ok(Some(made))),
        Ok(Err(_)) | Err(_) => Ok(Ok(None)),
    }
}

/// What the Roll-over's second pass asked on its own is asked ([`chain_alone`]).
#[derive(Clone, Copy)]
struct Alone<'a> {
    /// The concave chain.
    chain: &'a [EdgeId],
    /// Its sizes, one an edge.
    sizes: &'a [f64],
    /// Its vertices V ([`concave_chain_ends`], never empty).
    ends: &'a [VertexId],
    section: fn(&[f64]) -> Section<'_>,
    turn: Turn,
    edge_turns: &'a [EdgeEndTurns],
}

/// The Roll-over's second pass asked on its own (#10876, #19476), on `copy`, a copy of the
/// untouched `input`: the chain is taken off its cylinders' seams where the round has no whole
/// section at a seam's vertex ([`chain_off_seams`], #19505), the pass is run on what is then
/// the chain, the seams are put back ([`seams_back`]) and the body is finished, taken only
/// where it is proved a solid as the input is.
fn chain_alone(
    k: &mut Kernel,
    mut copy: Brep,
    input: &Brep,
    alone: Alone<'_>,
    expect: Expect,
    contract: Contract,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Brep>> {
    let (chain, sizes, ends, turned, chain_turns) =
        if let Some(off) = chain_off_seams(k, &mut copy, alone.chain, alone.sizes)? {
            let ends = concave_chain_ends(k, &mut copy, &off.edges)?;
            let chain_turns: Vec<(EdgeId, EdgeEndTurns)> = if alone.edge_turns.is_empty() {
                Vec::new()
            } else {
                off.edges
                    .iter()
                    .zip(&off.end_sources)
                    .filter_map(|(&e, &(s_src, e_src))| {
                        let s_et = alone.edge_turns.get(s_src).copied()?;
                        let e_et = alone.edge_turns.get(e_src).copied()?;
                        let et = if s_src == e_src {
                            s_et
                        } else {
                            EdgeEndTurns {
                                start: s_et.max_turn(),
                                end: e_et.max_turn(),
                            }
                        };
                        Some((e, et))
                    })
                    .collect()
            };
            (off.edges, off.sizes, ends, off.turned, chain_turns)
        } else {
            let chain_turns: Vec<(EdgeId, EdgeEndTurns)> = alone
                .chain
                .iter()
                .copied()
                .zip(alone.edge_turns.iter().copied())
                .collect();
            (
                alone.chain.to_vec(),
                alone.sizes.to_vec(),
                alone.ends.to_vec(),
                Vec::new(),
                chain_turns,
            )
        };
    if ends.is_empty() {
        return Ok(Err(Error::Unsupported(
            "a roll-over's concave chain that does not meet the cliff",
        )));
    }
    let section = alone.section;
    let p = Pass {
        roll_over: RollOverStep::Concave(&ends),
        ..together(
            &chain,
            section(&sizes),
            alone.turn,
            &chain_turns,
            &[],
            contract,
            trim,
        )
    };
    if let Err(e) = pass_or_refuse(k, &mut copy, p)? {
        return Ok(Err(e));
    }
    seams_back(k, &mut copy, &turned)?;
    let proved = proved_as_given(k, input, expect, contract)?;
    finish(k, copy, proved)
}

/// Whether every face of `b` whose surface carries a definition the body's record keeps
/// (`face_definition`) has that definition, rebuilt as a reader of the record rebuilds it,
/// certify the face's net again, proved now as a reader on another kernel proves it
/// (`definition_surface_afresh`): what a Roll-over's result must pass before it is taken
/// (#23148), so a body that would not read back is never made. A definition that cannot be
/// written or rebuilt does not certify. A face built with "Certify geometry" off (a marked blend
/// or offset sheet, a weld bead's face in a shaped end's zone) is not asked: its bound is stated,
/// its reader is told so and takes it as stated, and it is never refused for want of a proof
/// (docs/definitions-and-certificates.md §4.7).
///
/// # Errors
/// A cancel; the topology reads.
fn definitions_certify(k: &Kernel, b: &Brep) -> solidcore::Result<bool> {
    for &f in b.face_list() {
        if crate::blend_definition::is_unchecked(b, f)? {
            continue;
        }
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        let definition = match face_definition(k, surface) {
            Ok(Some(d)) => d,
            Ok(None) => continue,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        match definition_surface_afresh(k, &definition, surface) {
            Ok(Ok(_)) => {}
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(Err(_)) | Err(_) => return Ok(false),
        }
    }
    Ok(true)
}

/// At a cusp, cut the picked edges at the cusp vertices. A component on the
/// concave side (B2) belongs together in the second pass. Splitting it at a
/// tangent join leaves a corner in the middle of the round. Splitting it at
/// a sharp turn can fold the round against the first pass's corner (#3750).
///
/// The second pass takes one size. A component reaching a convex side (B1)
/// by another route cannot move as a whole either. In both cases only the
/// actual B2 edges are reserved, as for ledges and notches.
fn cusp_companions(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    section: Section<'_>,
    roll_overs: &[RollOver],
) -> solidcore::Result<HashSet<EdgeId>> {
    const OP: &str = "blend::cusp_companions";
    k.check_cancelled(OP)?;
    let mut companions = HashSet::new();
    if roll_overs.iter().any(|r| r.kind != RollOverKind::Cusp)
        || !matches!(section, Section::Round(sizes) if one_radius(Blend::Round, sizes))
    {
        return Ok(companions);
    }
    let cusps: HashSet<_> = roll_overs.iter().map(|r| r.vertex).collect();
    let convex: HashSet<_> = roll_overs.iter().map(|r| r.convex).collect();
    let mut unseen: HashSet<_> = edges.iter().copied().collect();
    for r in roll_overs {
        k.check_cancelled(OP)?;
        if !unseen.remove(&r.concave) {
            continue;
        }
        let mut component = Vec::new();
        let mut stack = vec![r.concave];
        while let Some(e) = stack.pop() {
            k.check_cancelled(OP)?;
            component.push(e);
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                if cusps.contains(&v) {
                    continue;
                }
                for next in vertex::edges(b, v, None)? {
                    k.check_cancelled(OP)?;
                    if unseen.remove(&next) {
                        stack.push(next);
                    }
                }
            }
        }
        if !component.iter().any(|e| convex.contains(e)) {
            companions.extend(component);
        }
    }
    for r in roll_overs {
        companions.remove(&r.concave);
    }
    Ok(companions)
}

/// The blend corner's Roll-over (#10876, `solidcore::blend::blend_corner::rollover`), which the
/// first call's corners step refused in `b` at the vertices of `roll_overs` (`edges` the asked
/// edges, `sizes` theirs): on `fresh` (the untouched input, a copy in `b`'s order), every asked
/// edge but the concave rounds' (B2) and their [companions](cusp_companions) goes first,
/// the asked edges tagged ([`Picked`]). What is left of each B2 is then rounded with the end
/// arcs the first pass left on B2's end face ([`concave_chain`]), in a second pass that is the
/// Roll-over's ([`RollOverStep::Concave`]) and is handed the faces the first made. An asked edge
/// with nothing left is `dropped`. Every pass turns as `turn`. The result is `fresh`, untagged.
#[allow(clippy::too_many_arguments)] // as overflow_first
fn roll_over(
    k: &mut Kernel,
    b: &Brep,
    mut fresh: Brep,
    edges: &[EdgeId],
    sizes: &[f64],
    section: fn(&[f64]) -> Section<'_>,
    turn: Turn,
    edge_turns: &[EdgeEndTurns],
    roll_overs: &[RollOver],
    dropped: &mut [bool],
    contract: Contract,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Brep>> {
    let order = b.edge_list().to_vec();
    let fresh_list = fresh.edge_list().to_vec();
    let mut again = Vec::new();
    for e in edges {
        let at = order.iter().position(|x| x == e);
        match at.and_then(|i| fresh_list.get(i)) {
            Some(&to) => again.push(to),
            None => return Ok(Err(Error::Exception)),
        }
    }
    let companions = cusp_companions(k, b, edges, section(sizes), roll_overs)?;
    let (mut lead, mut lead_sizes, mut lead_turns, mut rest) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, ((&e, &to), &size)) in edges.iter().zip(&again).zip(sizes).enumerate() {
        fresh.add_attribute(
            EntityRef::Edge(to),
            Attribute::application(PASS_PICKED_ID, Behavior::Copy, Picked(i)),
        )?;
        let companion = companions.contains(&e);
        if companion || roll_overs.iter().any(|r| r.concave == e) {
            rest.push((i, companion));
        } else {
            lead.push(to);
            lead_sizes.push(size);
            if let Some(&et) = edge_turns.get(i) {
                lead_turns.push((to, et));
            }
        }
    }
    // A cusp's end face split along a line through the cusp, its two pieces on one surface (a
    // boss joined onto a plate leaves its cone in two halves; #23441), gives the corner a
    // fourth edge, where the first pass leaves the convex round's end in an extra piece and
    // the second pass's corner beside it does not compute. The pieces are one face: the splits
    // at the cusps are taken out first (only an edge between two pieces of one surface comes
    // out), so each cusp is the corner of three edges. A ledge's corner is left as it is.
    let vertex_order = b.vertex_list().to_vec();
    let fresh_vertices = fresh.vertex_list().to_vec();
    let mut splits = Vec::new();
    for r in roll_overs.iter().filter(|r| r.kind == RollOverKind::Cusp) {
        let at = vertex_order.iter().position(|&v| v == r.vertex);
        if let Some(&v) = at.and_then(|i| fresh_vertices.get(i)) {
            for e in vertex::edges(&fresh, v, None)? {
                if !again.contains(&e) && !splits.contains(&e) {
                    splits.push(e);
                }
            }
        }
    }
    if !splits.is_empty() {
        let keep: Vec<EdgeId> = fresh
            .edge_list()
            .iter()
            .copied()
            .filter(|e| !splits.contains(e))
            .collect();
        solidcore::topology::brep::p5::remove_splits_of_one_sweep(
            k,
            &mut fresh,
            Some(&keep),
            Some(&fresh_vertices),
        )?;
        fresh.refresh_cached_topology();
    }
    // the input's own edges, marked through the first pass's splits: the second pass's chain
    // grows into edges the first pass made (B1's end arcs), into one of these only as a run-on
    // of a chain edge's curve across a seam's vertex ([`concave_chain`]). Which
    // faces the first pass gives new ids depends on the body's orientation: at a notch (#23148)
    // the seam lies on such a face as often as not, and it continues B1's end arc G1 on E.
    for e in fresh.edge_list().to_vec() {
        if !again.contains(&e) {
            fresh.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(INPUT_EDGE_ID, Behavior::Copy, InputEdge),
            )?;
        }
    }
    let first = match pass_or_refuse(
        k,
        &mut fresh,
        together(
            &lead,
            section(&lead_sizes),
            turn,
            &lead_turns,
            &[],
            contract,
            trim,
        ),
    )? {
        Ok(made) => made.faces,
        Err(e) => return Ok(Err(e)),
    };
    let mut input = Vec::new();
    for e in fresh.edge_list().to_vec() {
        let marks: Vec<AttributeHandle> = fresh
            .entity_attributes(EntityRef::Edge(e))
            .into_iter()
            .filter(|(_, a)| a.attribute_id() == INPUT_EDGE_ID)
            .map(|(h, _)| h)
            .collect();
        if !marks.is_empty() {
            input.push(e);
        }
        for h in marks {
            fresh.remove_attribute(EntityRef::Edge(e), h)?;
        }
    }
    let (mut remnants, mut size_of, mut remnant_turns) = (Vec::new(), Vec::new(), Vec::new());
    let mut remnants_of: Vec<(usize, Vec<EdgeId>)> = Vec::new();
    for (i, companion) in rest {
        let mut left = false;
        let mut pieces = Vec::new();
        for e in fresh.edge_list().to_vec() {
            // a piece the first pass left smooth or convex has nothing to round: at a cusp
            // (#22151), B2's piece between the rails' crossing and V, which the second pass's
            // corner covers. This applies only to B2 itself. Its companions
            // can include convex edges at the far end of the chain.
            if picked_under(&fresh, e, PASS_PICKED_ID).is_some_and(|(_, p)| p == i)
                && (companion || is_concave_edge(k, &mut fresh, e)?)
            {
                remnants.push(e);
                pieces.push(e);
                size_of.push(sizes.get(i).copied().unwrap_or(0.0));
                if let Some(&et) = edge_turns.get(i) {
                    remnant_turns.push((e, et));
                }
                left = true;
            }
        }
        if left {
            remnants_of.push((i, pieces));
        } else if let Some(flag) = dropped.get_mut(i) {
            *flag = true;
        }
    }
    if !remnants.is_empty() {
        let chain = concave_chain(k, &mut fresh, &remnants, &first, &input)?;
        // A non-collinear notch corner (`RollOverKind::Notch`, B1 and B2 sharp at V) must grow
        // onto B1's end arc on E and terminate at a smooth seam of B1's face (where F1 survived):
        // without an end arc, B1 ended on F3 and Pass 2 would cap B2 against an extended F3 wall;
        // without a smooth seam, B1 consumed F1 and Pass 2's end-face fallback can slice F3
        // through the overhang. End-to-end collinear notches (`EndToEndNotch`) meet on F3 directly.
        for r in roll_overs.iter().filter(|r| r.kind == RollOverKind::Notch) {
            let Some(pick) = edges.iter().position(|&e| e == r.concave) else {
                continue;
            };
            let Some((_, pieces)) = remnants_of.iter().find(|&&(i, _)| i == pick) else {
                continue;
            };
            if !notch_chain_rolls_over(k, b, r, &mut fresh, pieces, &remnants, &chain)? {
                // Give up this copy; the caller retains the original four-edge refusal.
                return Ok(Err(Error::Unsupported(
                    solidcore::blend::fillet_corner::p3::MIXED_CORNER_OF_FOUR_EDGES,
                )));
            }
        }
        // the chain's V, where it meets the cliff: none, and it is not the ledge's. The cusp's
        // (#22151) has no cliff: its ball rolls off the common face onto B1's surface and down
        // to the tangent seam, a plain pass of the chain, handed the first pass's faces. The
        // notch's (#23148) has none either: its ball rolls over B1 down to the notch's seam.
        let ends = concave_chain_ends(k, &mut fresh, &chain)?;
        let no_cliff = roll_overs.iter().all(|r| {
            matches!(
                r.kind,
                RollOverKind::Cusp | RollOverKind::Notch | RollOverKind::EndToEndNotch
            )
        });
        if ends.is_empty() && !no_cliff {
            return Ok(Err(Error::Unsupported(
                "a roll-over's concave chain that does not meet the cliff",
            )));
        }
        // an end arc takes the size of the remnant it continues: the chain's own (one size
        // when the Roll-overs' concave rounds share it, which the second pass needs to be one
        // blend)
        let Some(&size) = size_of.first() else {
            return Ok(Err(Error::Exception));
        };
        if size_of.iter().any(|s| s.to_bits() != size.to_bits()) {
            return Ok(Err(Error::Unsupported(
                "a roll-over's concave rounds of different sizes",
            )));
        }
        let chain_sizes = vec![size; chain.len()];
        // Each remnant keeps its own per-edge turn override while run-on end arcs without an
        // owning remnant fall back to the pass default `turn`.
        let p = Pass {
            roll_over: if ends.is_empty() {
                RollOverStep::No
            } else {
                RollOverStep::Concave(&ends)
            },
            ..together(
                &chain,
                section(&chain_sizes),
                turn,
                &remnant_turns,
                &first,
                contract,
                trim,
            )
        };
        if let Err(e) = pass_or_refuse(k, &mut fresh, p)? {
            return Ok(Err(e));
        }
    }
    untagged_under(&mut fresh, PASS_PICKED_ID)?;
    Ok(Ok(fresh))
}

/// A kernel error as ops' blend failure, for a caller that runs the kernel's blend itself: a
/// failure the kernel states in words where it replaced a bare status (its `BlendFailure`), as
/// [`Error::BlendFailed`] with its class, its status and the kernel's statement; a surface not
/// certified within its tolerance in its certificate's work budget as
/// [`Error::BlendNotCertified`], the refusal [`status`] gives it; `None` for any other error.
#[must_use]
pub fn failure(e: &SolidError) -> Option<Error> {
    let b = e.blend_failure().filter(|b| b.replaces_upstream_status())?;
    if let BlendFailure::NotCertified { halvings, stations } = *b {
        return Some(Error::BlendNotCertified { halvings, stations });
    }
    Some(Error::BlendFailed {
        class: b.class(),
        status: e.sm_status().unwrap_or(solidcore::error::SM_ERR),
        phrase: b.to_string(),
    })
}

/// [`failure`] for a failure of the session `s`, where a step of the session failed: the
/// kernel's statement followed by what the session noted of that step ([`noted`]), so two
/// failures the kernel states alike ("a step of the fillet executive failed") say which step failed
/// and why. A session that noted nothing gives [`failure`]'s; `None` as [`failure`].
#[must_use]
pub fn session_failure(s: &FilletSession<'_>, e: &SolidError) -> Option<Error> {
    noted_failure(s.error_info(), e)
}

/// [`session_failure`] on the session's error info.
fn noted_failure(info: &ErrorInfo<FilletObject>, e: &SolidError) -> Option<Error> {
    use std::fmt::Write as _;

    let mut failed = failure(e)?;
    if let Error::BlendFailed { ref mut phrase, .. } = failed {
        if let Some(why) = noted(info) {
            *phrase = format!("{phrase}: {why}");
        }
        if !phrase.contains("at (")
            && info.code != FilletErrorType::Ok as i32
            && !(info.no_room_without_site && info.code == FilletErrorType::NoRoom as i32)
        {
            if let Some(p) = info
                .location
                .filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
            {
                let _ = write!(
                    phrase,
                    ", at the edge at ({:.3}, {:.3}, {:.3})",
                    p.x, p.y, p.z
                );
            }
        }
    }
    Some(failed)
}

/// What the session noted of its last failure, in the kernel's words: its error info's
/// comment, without the "Fillet Error:" that says only whose it is. `None` where the session
/// noted no failure (no code) or said nothing of it (the comment an error info starts with).
fn noted(info: &ErrorInfo<FilletObject>) -> Option<&str> {
    if info.code == FilletErrorType::Ok as i32 {
        return None;
    }
    let why = info.comment.trim();
    let why = why
        .strip_prefix("Fillet Error:")
        .map_or(why, str::trim_start);
    (!why.is_empty() && why != NO_COMMENT).then_some(why)
}

/// The comment of an error info that says nothing (`SmFilletErrorInfo`'s initial comment,
/// trimmed).
const NO_COMMENT: &str = "<no comment>";

/// The edges of `body` at native-list indices `edges` blended by `kind`, edge i at `sizes[i]` (or
/// `sizes[0]` for every edge), the corners at `setbacks` set back (not for a chamfer, whose
/// corners are bevelled) and, with [`Corners::Open`], left open. When some of the rounds
/// overflow their faces across cliffs and others fit (more than one edge, no setbacks, corners
/// filled), the overflowing ones go first and the others then round what is left of their
/// edges, meeting them as one blend; an edge the overflow removed whole is reported dropped.
/// A closed manifold body gives one. Two rounds that meet at a sharp side edge on a face they share turn
/// mitred ([`blend_ordered`] takes the [`Turn`]). Rounds whose bands cross only past free ends
/// of their edges (neighbouring edges that share no vertex and end on a face beyond, such as a
/// block's top edges where a sphere trims its corners) are built in turns and mitred where they
/// cross; so are rounds whose rails lie on each other's run-ons past free ends of their edges
/// (rounds of one radius either side of a notch in one edge, on one surface), where built
/// together they fail. An equal chamfer of one rim of a bore or a boss that a modelled
/// thread's groove crosses, which the kernel refuses, is the cut by the chamfer's cone
/// ([`solidcore::blend::rim_cone`]): it takes the whole rim, whichever of its edges are
/// picked, and its distance runs from the crest's circle (the bore or the shaft as the thread
/// left it) along the flat face and down the crest's wall.
///
/// # Errors
/// [`Error::Argument`] for no edges, an index past its list or repeated, sizes neither one nor
/// one per edge, a size or setback not finite, positive and at most [`MAX_SIZE`];
/// [`Error::Unsupported`] for setbacks on a chamfer; [`Error::SetbackTooLong`] for a setback that
/// does not fit its corner's edges (the kernel's, naming the largest that does);
/// [`Error::SetbackUncertified`] for a corner that no setback is certified to build, with the
/// cause; [`Error::NoRoom`] for a blend larger than its faces allow otherwise; [`Error::TooLarge`] with the
/// largest size that builds, where the kernel finds it (a chamfer's as its distance);
/// [`Error::CornerRefused`] for a setback at a vertex the kernel does not set back (its index
/// among `setbacks`);
/// [`Error::CornerUnsupported`] for a vertex no corner kind handles; [`Error::EdgeNotBlendable`]
/// for an edge with no blend; [`Error::RoundTooSmall`] for a round within its edge's tolerance;
/// [`Error::ContinuesInto`] for a blend that cannot end where its edge runs on tangentially;
/// [`Error::NoEffect`] for a blend that made no face; under [`Contract::Proved`],
/// [`Error::RoundsCross`] for blends that
/// leave a face whose boundary crosses itself (the kernel's `rounds_cross`, on the blends' faces
/// and their neighbours); with [`Corners::Open`], [`Error::NotSolid`] for a body that is no
/// closed solid once blended and [`Error::Unsupported`] for a corner patch that is not a disc
/// between faces outside every patch; the kernel's other refusals; [`Error::Empty`]
/// and [`Error::NotSolidBecause`] as the result contract gives them.
pub fn blend(
    body: &Body,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    setbacks: &[SetBack],
    corners: Corners,
) -> Result<Blended> {
    blend_impl(
        body,
        None,
        kind,
        edges,
        sizes,
        &[],
        setbacks,
        corners,
        BlendOptions::default(),
    )
}

/// Blend edges and setback vertices selected through the input record's [`crate::Order`].
///
/// `edges` indexes `order.edges`; each [`SetBack::vertex`] indexes `order.vertices`.
/// The order must belong to `body` (or have been mapped through its copy). Construction,
/// sizes, corner handling and refusals are those of [`blend`]; two rounds that meet at a sharp
/// side edge on a face they share turn as `options.turn` says, and chamfers close a corner
/// where every edge is chamfered as `options.chamfer_corner` says. Returned hole indices, when
/// corners are open, refer to the result's native lists, as in [`blend`].
///
/// # Errors
/// The errors of [`blend`], including [`Error::Argument`] for an absent index or an entity
/// in the supplied order that does not belong to the body, for [`Turn::Swept`] with a blend
/// other than [`Blend::Round`], and for [`ChamferCorner::Facet`] with one other than
/// [`Blend::Chamfer`]. A swept turn the kernel does not build is
/// [`Error::TurnRefused`] with the kernel's reason and the corner's point: `room` at a sharp
/// concave side edge (no radius of the rounds passes it, with that edge and the radius it is
/// rounded at first for the turn to pass), else where the blend corner does not
/// build one yet. A refusal the kernel gives no reason for is as it classifies it
/// ([`Error::NoRoom`], [`Error::CornerUnsupported`]).
pub fn blend_ordered(
    body: &Body,
    order: &crate::Order,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
) -> Result<Blended> {
    blend_impl(
        body,
        Some(order),
        kind,
        edges,
        sizes,
        &[],
        setbacks,
        corners,
        options,
    )
}

/// [`blend_ordered`] with per-edge turn overrides ([`EdgeTurn`]), one per entry of `edges`
/// (or empty to use `options.turn` for every edge).
///
/// # Errors
/// The errors of [`blend_ordered`], plus [`Error::Argument`] when `edge_turns` is neither
/// empty nor the length of `edges`, or names [`Turn::Swept`] for a blend other than
/// [`Blend::Round`].
#[allow(clippy::too_many_arguments)]
pub fn blend_ordered_with_turns(
    body: &Body,
    order: &crate::Order,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
) -> Result<Blended> {
    blend_impl(
        body,
        Some(order),
        kind,
        edges,
        sizes,
        edge_turns,
        setbacks,
        corners,
        options,
    )
}

/// [`blend`] with the rounds turning and the chamfers closing as `options` says, as
/// [`blend_ordered`] takes them: `edges` and each [`SetBack::vertex`] index the body's native
/// lists.
///
/// # Errors
/// The errors of [`blend`]; [`Error::Argument`] for [`Turn::Swept`] with a blend other than
/// [`Blend::Round`] and for [`ChamferCorner::Facet`] with one other than [`Blend::Chamfer`];
/// [`Error::TurnRefused`] for a swept turn the kernel does not build.
pub fn blend_with(
    body: &Body,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
) -> Result<Blended> {
    blend_impl(
        body,
        None,
        kind,
        edges,
        sizes,
        &[],
        setbacks,
        corners,
        options,
    )
}

/// [`blend_with`] with per-edge turn overrides ([`EdgeTurn`]), one per entry of `edges`
/// (or empty to use `options.turn` for every edge).
///
/// # Errors
/// The errors of [`blend_with`], plus [`Error::Argument`] when `edge_turns` is neither empty
/// nor the length of `edges`, or names [`Turn::Swept`] for a blend other than [`Blend::Round`].
#[allow(clippy::too_many_arguments)]
pub fn blend_with_turns(
    body: &Body,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
) -> Result<Blended> {
    blend_impl(
        body, None, kind, edges, sizes, edge_turns, setbacks, corners, options,
    )
}

/// [`blend`] and [`blend_ordered`]: the edges and setback vertices picked natively or through
/// `order`, blended with every pass turning and chamfers closing as `options` says (or per-edge
/// `edge_turns` when non-empty). A blend of one size refused as too large names the kernel's
/// estimate of the largest that fits only where the blend builds at it, built once with the
/// same `options` (its contract: the rigor the blend asked is built at); else it names none
/// (size 0). [`with_estimated_sizes`] skips that build.
#[allow(clippy::too_many_arguments)]
fn blend_impl(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
) -> Result<Blended> {
    let mut op = crate::attempts::begin("ops.blend");
    if crate::attempts::enabled() {
        attempt_features::note_blend_features(
            &mut op, body, order, kind, edges, sizes, edge_turns, setbacks, corners,
        );
    }
    // asked before the blend changes the body
    let wider = match (kind, edges, sizes) {
        (Blend::Chamfer, &[edge], &[d])
            if options.edge_overflow.keeps_edges() && setbacks.is_empty() =>
        {
            wider_than_a_face(body, order, edge, d)
        }
        _ => false,
    };
    PAST_A_RIM.with(|c| c.set(false));
    // what the picks name as the blend is asked for: they are indices into the body's lists
    let named = NamedEdge::all(body, order, edges);
    // counted from the start of the try that made the blend
    let kept_at = std::cell::Cell::new(0);
    let tried = || {
        let made = or_with_trace_ends_closed(|| {
            kept_at.set(FAR_EDGES_KEPT.with(std::cell::Cell::get));
            blend_impl_tried(
                body, order, kind, edges, sizes, edge_turns, setbacks, corners, options,
            )
        });
        let refused = match made {
            Err(refused)
                if setbacks.is_empty() && a_seam_can_refuse(&refused) && !in_a_last_try() =>
            {
                refused
            }
            made => return made,
        };
        let asked = AskedPieces {
            edges,
            sizes,
            edge_turns,
        };
        // the caller's check was of the body before its seams were turned
        let options = BlendOptions {
            input_checked: false,
            ..options
        };
        with_end_seams_turned(
            (body, order, named.as_deref()),
            refused,
            asked,
            options.judge,
            |body, asked| {
                or_with_trace_ends_closed(|| {
                    kept_at.set(FAR_EDGES_KEPT.with(std::cell::Cell::get));
                    blend_impl_tried(
                        body,
                        None,
                        kind,
                        asked.edges,
                        asked.sizes,
                        asked.edge_turns,
                        setbacks,
                        corners,
                        options,
                    )
                })
            },
        )
    };
    let made = if kind == Blend::Chamfer {
        // a chamfer beside a sliver of a spline face's knots, refused in all these ways: some build
        // only with that face's derivatives from the basis functions there too
        // (tangency-labs/solidcraft#40024)
        or_differenced_otherwise(
            body,
            DifferencedSpans::None,
            |_, sliver| sliver,
            || then_at_end_rims(tried, ends_the_work),
        )
    } else {
        then_at_end_rims(tried, ends_the_work)
    };
    if wider && made.is_ok() && FAR_EDGES_KEPT.with(std::cell::Cell::get) == kept_at.get() {
        CHAMFERS_CUT_PAST.with(|n| n.set(n.get().wrapping_add(1)));
    }
    if made.is_ok() && PAST_A_RIM.with(std::cell::Cell::get) {
        ROUNDS_ROLLED_PAST.with(|n| n.set(n.get().wrapping_add(1)));
    }
    op.end(&made);
    made
}

/// The edges a blend is asked for, by index, with its sizes and turns: one for all or one an edge,
/// and none or one an edge.
#[derive(Clone, Copy)]
struct AskedPieces<'a> {
    edges: &'a [usize],
    sizes: &'a [f64],
    edge_turns: &'a [EdgeTurn],
}

/// What a pick names in a body: how often the body has been open to change does not say whether it
/// still names the same, since the reads of a refused blend count too.
#[derive(Clone, Debug, PartialEq)]
struct NamedEdge {
    /// Its place in the body's own edge list.
    place: usize,
    edge: EdgeId,
    ends: [Option<solidcore::Point3>; 2],
}

impl NamedEdge {
    /// What each of `edges` names in `body`, read under one lock: record indices through `order`,
    /// or places in the body's own list. `None` where one names nothing.
    fn all(body: &Body, order: Option<&crate::Order>, edges: &[usize]) -> Option<Vec<Self>> {
        crate::session::read_locked(body, |b| {
            let native = b.edge_list();
            let list = order.map_or(native, |o| o.edges.as_slice());
            edges
                .iter()
                .map(|&i| {
                    let &edge = list.get(i)?;
                    let place = match native.get(i) {
                        Some(&here) if here == edge => i,
                        _ => native.iter().position(|&n| n == edge)?,
                    };
                    let (s, z) = edge::start_end_vertices(b, edge).ok()?;
                    let at = |v: Option<_>| v.and_then(|v| Some(b.vertex(v).ok()?.point));
                    Some(Self {
                        place,
                        edge,
                        ends: [at(s), at(z)],
                    })
                })
                .collect()
        })
    }
}

/// Whether a seam in the way of a blend can be behind its refusal `refused`
/// ([`with_end_seams_turned`]): a size said not to fit where a contact line or a corner was not
/// found, a step that failed, or a result that is no solid. A corner refused without a reason is
/// one too, where a seam ends at a corner ([`turn_end_seams`]). A refusal that names what is wrong
/// with the shape itself is not one: a hole or boss in the band, bands that overlap, a round that
/// fades to nothing or anything else the kernel says it does not build.
fn a_seam_can_refuse(refused: &Error) -> bool {
    match refused {
        Error::BlendFailed {
            class: solidcore::error::ErrorKind::Unsupported,
            ..
        } => false,
        Error::NotSolid | Error::NotSolidBecause(..) => true,
        Error::CornerUnsupported { why, .. } => why.is_none(),
        Error::TooLarge { why, .. } => matches!(
            why,
            None | Some(
                RoomReason::RailLeavesFace
                    | RoomReason::CornerNotBuilt
                    | RoomReason::EndOverflowsSideEdge
            )
        ),
        failed => failed.is_failed_operation(),
    }
}

/// (solidcraft#41231) A blend refused as `refused` made by `build` on a copy of `body` whose
/// cylinders have their seams turned as far from the ends of the edges asked for as they go
/// ([`seam_turns_off_chain_ends`]); `body` takes the result. `refused`, `body` untouched, where
/// no seam is to be turned or `build` refuses that too.
///
/// A seam is no part of the solid, but it puts a vertex on every edge it meets. Where it lies in
/// the stretch the ball covers past an end of the edges asked for, the round's contact line or its
/// end row meets an edge that is in two pieces there, and the refusal says anything: that the
/// round is too large, that a face could not be made, or that a loop of the finished body is
/// turned over ([`a_seam_can_refuse`]). The whole blend runs on the turned copy,
/// with every route and check it has, since some of its routes take the edges one at a time. The
/// seams stay where they were turned: put back, they would split the blend where they did not
/// before.
///
/// (solidcraft#43145) A result the caller would not keep (`judge`, [`fails_as_kept`]) is refused
/// here too. The blend leaves a judge's fail to its own check, which passes some results whose
/// record fails the caller's; taken, such a result would stand in for a refusal the caller answers
/// (a smaller size that fits), and be refused by the caller's check after that.
///
/// # Errors
/// `refused`; a cancellation, or the fuel run out; [`Error::ChangedMeanwhile`] where another call
/// changed `body` while the copy was blended, or before that so that the picks name other edges
/// than `named`, what they named as the blend was asked for.
fn with_end_seams_turned(
    (body, order, named): (&Body, Option<&crate::Order>, Option<&[NamedEdge]>),
    refused: Error,
    asked: AskedPieces<'_>,
    judge: Option<FinishJudge>,
    build: impl FnOnce(&Body, AskedPieces<'_>) -> Result<Blended>,
) -> Result<Blended> {
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let made = crate::attempts::run("ops.blend.end_seams_turned", || {
        let Some(named) = named else {
            return Ok(None);
        };
        // the copy keeps the places; an edit after it is made is caught as the result goes in
        let (copy, seen) = body.copy_counted()?;
        if NamedEdge::all(body, order, asked.edges).as_deref() != Some(named) {
            return Err(Error::ChangedMeanwhile);
        }
        let places: Vec<usize> = named.iter().map(|edge| edge.place).collect();
        let at_a_corner = matches!(refused, Error::CornerUnsupported { .. });
        let Some(pieces) = turn_end_seams(&copy, &places, asked, at_a_corner)? else {
            return Ok(None);
        };
        let made = build(
            &copy,
            AskedPieces {
                edges: &pieces.edges,
                sizes: &pieces.sizes,
                edge_turns: &pieces.edge_turns,
            },
        )?;
        if let Some(judge) = judge {
            if fails_as_kept(body, &copy, judge)? {
                return Ok(None);
            }
        }
        if !body.take_from_unchanged(&copy, seen) {
            return Err(Error::ChangedMeanwhile);
        }
        // an edge is gone where every piece of it is
        let dropped = (0..asked.edges.len())
            .map(|i| {
                let mut of = made
                    .dropped
                    .iter()
                    .zip(&pieces.of)
                    .filter(|(_, of)| of.contains(&i))
                    .map(|(&dropped, _)| dropped)
                    .peekable();
                of.peek().is_some() && of.all(|dropped| dropped)
            })
            .collect();
        Ok(Some(Blended { dropped, ..made }))
    });
    match made {
        Ok(Some(made)) => Ok(made),
        Err(e) if ends_the_work(&e) => Err(e),
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

/// Whether `judge` fails `made`, a blend of `body`, and does not fail `body` itself: what a blend
/// carries over from a body that fails already is its caller's to judge.
///
/// # Errors
/// A copy's; [`Error::Cancelled`].
fn fails_as_kept(body: &Body, made: &Body, judge: FinishJudge) -> Result<bool> {
    let fails =
        |b: &Body| -> Result<bool> { Ok(judged_between_calls(b.copy()?, judge)? == Some(false)) };
    Ok(fails(made)? && !fails(body)?)
}

/// The edges of a body whose seams were turned ([`turn_end_seams`]) that the edges asked for lie
/// on now, by index, with the sizes and turns of a blend of them and which of the asked each is
/// (a piece of).
struct TurnedPieces {
    edges: Vec<usize>,
    sizes: Vec<f64>,
    edge_turns: Vec<EdgeTurn>,
    of: Vec<Vec<usize>>,
}

/// Turns the seams of `copy` near the ends of its edges at `places`, the edges of `asked`, out of
/// their way ([`seam_turns_off_chain_ends`]). `None` where there are none, or where two edges asked
/// for between the same two faces ask for different blends: after the turn their pieces are told by
/// their faces. `None` too where the blend was refused for a corner (`at_a_corner`) and no seam
/// ends at one ([`seam_ends_at_a_corner`]): a seam elsewhere is not what a corner is refused for.
///
/// # Errors
/// Those of the turns.
fn turn_end_seams(
    copy: &Body,
    places: &[usize],
    asked: AskedPieces<'_>,
    at_a_corner: bool,
) -> Result<Option<TurnedPieces>> {
    let faces_of = |b: &Brep, e: EdgeId| {
        let mut faces = edge::faces(b, e, None)?;
        faces.sort();
        Ok::<_, SolidError>(faces)
    };
    let one_size = asked.sizes.len() == 1;
    let size = |i: usize| asked.sizes.get(if one_size { 0 } else { i }).copied();
    with_body("turn_end_seams", copy, |k, b| {
        let before = b.edge_list().to_vec();
        let mut chain = Vec::new();
        let mut between = Vec::new();
        for &place in places {
            let Some(&e) = before.get(place) else {
                return Ok(Ok::<_, Error>(None));
            };
            chain.push(e);
            between.push(faces_of(b, e)?);
        }
        if at_a_corner && !seam_ends_at_a_corner(k, b, &chain)? {
            return Ok(Ok(None));
        }
        let turns = seam_turns_off_chain_ends(k, b, &chain)?;
        if turns.is_empty() {
            return Ok(Ok(None));
        }
        turn_seams_for_good(k, b, turns)?;
        // a turn that joins two pieces may keep either one's edge for both
        let gone: Vec<usize> = (0..chain.len())
            .filter(|&i| chain.get(i).is_some_and(|e| !b.edge_list().contains(e)))
            .collect();
        let mut pieces = TurnedPieces {
            edges: Vec::new(),
            sizes: Vec::new(),
            edge_turns: Vec::new(),
            of: Vec::new(),
        };
        for (place, &e) in b.edge_list().iter().enumerate() {
            // an edge the turn left is itself, and may hold those gone from between its faces;
            // one it made, a piece of those between its faces
            let of: Vec<usize> = match chain.iter().position(|&c| c == e) {
                Some(i) => std::iter::once(i)
                    .chain(
                        gone.iter()
                            .copied()
                            .filter(|&j| between.get(j) == between.get(i)),
                    )
                    .collect(),
                None if before.contains(&e) => continue,
                None => {
                    let faces = faces_of(b, e)?;
                    (0..between.len())
                        .filter(|&i| between.get(i) == Some(&faces))
                        .collect()
                }
            };
            let Some(&first) = of.first() else {
                continue;
            };
            if of.iter().any(|&i| {
                size(i) != size(first) || asked.edge_turns.get(i) != asked.edge_turns.get(first)
            }) {
                return Ok(Ok(None));
            }
            pieces.edges.push(place);
            if !one_size {
                pieces.sizes.extend(size(first));
            }
            pieces
                .edge_turns
                .extend(asked.edge_turns.get(first).copied());
            pieces.of.push(of);
        }
        if one_size {
            pieces.sizes.extend(size(0));
        }
        Ok(Ok(Some(pieces)))
    })?
}

/// What `run` makes. Where it is refused and the curve of two surfaces was stopped on a `C0` knot
/// line in it, what it makes without such stops ([`without_knot_stops`], #37198): a stop beside a
/// round's rail can leave a curve that later steps do not get on with. Where that is refused
/// too, the first refusal stands.
fn or_without_knot_stops(run: impl Fn() -> Result<Blended>) -> Result<Blended> {
    let ends = |e: &Error| {
        matches!(
            e,
            Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
        )
    };
    match noting_knot_stops(&run) {
        (Err(refused), true) if !ends(&refused) && !in_a_last_try() => {
            match without_knot_stops(&run) {
                Err(e) if !ends(&e) => Err(refused),
                made => made,
            }
        }
        (made, _) => made,
    }
}

/// `blended` with what `join` adds to it, tried as `path`; as it was made where that is nothing or
/// fails, what it failed with forgotten.
///
/// # Errors
/// A stop of `join`, or [`Error::ChangedMeanwhile`].
fn filled_or_as_made(
    blended: Blended,
    path: &'static str,
    join: impl FnOnce(&Blended) -> Result<Option<Blended>>,
) -> Result<Blended> {
    let failed = crate::session::failed_so_far();
    match crate::attempts::run_opt(path, || join(&blended)) {
        Ok(Some(filled)) => Ok(filled),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => {
            crate::session::failure_back(failed);
            Ok(blended)
        }
    }
}

/// [`blend_impl`], each path it tries recorded ([`crate::attempts`]).
#[allow(clippy::too_many_arguments)]
fn blend_impl_tried(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
) -> Result<Blended> {
    // the caller's pass of the body as it comes in, taken once by its level-2 check
    // ([`blend_expect`]) and never forwarded to a blend of another body
    let _checked = EntryChecked::of(
        options
            .input_checked
            .then(|| crate::session::read_locked(body, |b| b.write_stamps())),
    );
    let options = BlendOptions {
        input_checked: false,
        ..options
    };
    if options.paired_riser {
        let round = one_radius(kind, sizes)
            && corners == Corners::Filled
            && setbacks.is_empty()
            && edge_turns.is_empty()
            && !any_swept(options.turn, edge_turns);
        return if round {
            paired_riser(body, order, edges, sizes, options)
        } else {
            Err(Error::NoRoom)
        };
    }
    // (not upstream, #38112) mitred equal chamfers of a corner whose third edge was chamfered
    // before: what the concave one's fill lacks past that earlier flat, planned on the body as
    // it is now and joined on once they are made ([`fill_past_flat`]); and (#41953) what the fill
    // of a round or chamfer lacks under a face that rises beside its end. With such a fill both are
    // made on a copy, installed at the end: a stop between them leaves `body` as it came in
    let sought = match kind {
        Blend::Round => Some(fill_past_flat::Sought::Rounds),
        Blend::Chamfer => Some(fill_past_flat::Sought::Chamfers {
            mitred: options.chamfer_corner == ChamferCorner::Mitre,
        }),
        _ => None,
    };
    let past_flats = match sought {
        Some(sought) if corners == Corners::Filled && setbacks.is_empty() => {
            fill_past_flat::plan(body, order, edges, sizes, sought)?
        }
        _ => None,
    };
    // (not upstream, #41764) constant rounds of an inside corner's edge that ends on two flats,
    // one at each wall's foot: what each round lacks between the flat it is made to end on and
    // the other, planned and joined on the same way ([`fill_to_mitre`])
    let to_mitres = if kind == Blend::Round
        && corners == Corners::Filled
        && setbacks.is_empty()
        && !any_swept(options.turn, edge_turns)
    {
        fill_to_mitre::plan(body, order, edges, sizes, &[])?
    } else {
        None
    };
    let given = body;
    let (body, order) = match (&past_flats, &to_mitres) {
        (Some(planned), _) => (&planned.body, planned.order.as_ref()),
        (None, Some(planned)) => (&planned.body, planned.order.as_ref()),
        (None, None) => (body, order),
    };
    let build = |body: &Body, order: Option<&crate::Order>, sizes: &[f64]| {
        or_without_knot_stops(|| {
            or_with_swept_walls(body, order, edges, || {
                blend_impl_in(
                    body,
                    order,
                    kind,
                    edges,
                    sizes,
                    edge_turns,
                    setbacks,
                    corners,
                    options,
                    InTurn::No,
                )
            })
        })
    };
    // an equal chamfer whose two ends run into each other ([`rim_round`], #38749)
    let round_the_rim = |body: &Body, order: Option<&crate::Order>, sizes: &[f64]| {
        let &[size, ref others @ ..] = sizes else {
            return Ok(None);
        };
        if kind != Blend::Chamfer
            || corners != Corners::Filled
            || !setbacks.is_empty()
            || any_swept(options.turn, edge_turns)
            || others.iter().any(|&s| s != size)
        {
            return Ok(None);
        }
        let made = rim_round::chamfer_round_the_rim(
            body,
            order,
            edges,
            apex_cone::Sizes::Equal(size),
            options.contract,
            options.judge,
        )?;
        Ok(made.map(|made| Blended {
            dropped: vec![false; edges.len()],
            holes: Vec::new(),
            made,
        }))
    };
    // a round (or concave chamfer, solidcraft#43467) over a hole or boss inside its band:
    // refused where it would lose a hole, and restores a boss protruding from a fill
    // ([`band_features`], solidcraft#33635-#33637, #36692, #43467)
    let over = || {
        if matches!(
            kind,
            Blend::Round | Blend::Curvature | Blend::Chord | Blend::Chamfer
        ) && setbacks.is_empty()
            && edge_turns.is_empty()
            && sizes.iter().all(|&s| s.is_finite() && s > 0.0)
        {
            // the same split-rim retry as the plain path ([`or_with_swept_walls`], #32012): the
            // guard leaves `edge_turns` and `setbacks` empty, so `build` passes what main did
            band_features::round_over(
                body,
                order,
                kind,
                edges,
                sizes,
                options,
                |copy, copy_order| {
                    if kind == Blend::Chamfer {
                        held_or_one_offset(
                            kind,
                            copy,
                            !options.square_wall_runs,
                            |size| builds_at(copy, Some(copy_order), sizes, size, build),
                            || build(copy, Some(copy_order), sizes),
                            || round_the_rim(copy, Some(copy_order), sizes),
                        )
                    } else {
                        build(copy, Some(copy_order), sizes)
                    }
                },
            )
        } else {
            Ok(None)
        }
    };
    // (not upstream, solidcraft#40536) mitred equal chamfers, one of them wider than a side beside
    // its edge that the next side turns from only slightly: the executives roll it over the crease
    // as a round and build another flat than the one asked for, or refuse it, so the chamfers are
    // cut as their half-spaces first
    let past_slight_turn = || {
        if kind != Blend::Chamfer
            || edges.len() < 2
            || corners != Corners::Filled
            || !setbacks.is_empty()
            || !edge_turns.is_empty()
            || options.chamfer_corner != ChamferCorner::Mitre
            || any_swept(options.turn, edge_turns)
            || (sizes.len() != 1 && sizes.len() != edges.len())
            || !sizes.iter().all(|&s| size_ok(s))
            || index_repeated(edges)
        {
            // (what is no valid argument the ordinary way refuses)
            return Ok(None);
        }
        let each: Vec<f64> = (0..edges.len())
            .filter_map(|i| sizes.get(i).or_else(|| sizes.first()).copied())
            .collect();
        let note = crate::session::note();
        let code = crate::session::code_now();
        match crate::attempts::run_opt("ops.blend.chamfer_cut_past_slight_turn", || {
            blend_running_out(
                body,
                order,
                kind,
                edges,
                &each,
                options.contract,
                options.judge,
                RunOutPlan::ChamferCutPastSides { slight: true },
            )
        }) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                Err(e)
            }
            Ok(Some(made)) => Ok(Some(made)),
            Ok(None) | Err(_) => {
                crate::session::note_back(note);
                crate::session::code_back(code);
                Ok(None)
            }
        }
    };
    let turns = TurnsNoted::from_here();
    let made = or_size_carried_past(|| {
        if let Some(made) = past_slight_turn()? {
            return Ok(made);
        }
        match over() {
            Ok(Some(made)) => Ok(made),
            Err(e) => Err(e),
            Ok(None) => held_or_one_offset(
                kind,
                body,
                !options.square_wall_runs,
                |size| builds_at(body, order, sizes, size, build),
                || build(body, order, sizes),
                || round_the_rim(body, order, sizes),
            ),
        }
    });
    // (not upstream) an equal chamfer refused by all of that: the half-space it takes
    let made = match made {
        Err(refused)
            if kind == Blend::Chamfer
                && setbacks.is_empty()
                && !any_swept(options.turn, edge_turns) =>
        {
            // one size for all, or one an edge (checked: the refusal is not of the arguments)
            let each: Vec<f64> = (0..edges.len())
                .filter_map(|i| sizes.get(i).or_else(|| sizes.first()).copied())
                .collect();
            let size = each.first().copied().unwrap_or_default();
            let too_large = matches!(refused, Error::TooLarge { .. }) || refused.is_no_room();
            let (sized, refused) =
                if too_large && each.iter().all(|other| other.to_bits() == size.to_bits()) {
                    let asked = sized_cut::Asked {
                        body,
                        order,
                        edges,
                        // (one distance on both faces: either is the first)
                        along: Along::Facing([1.0, 0.0, 0.0]),
                        size: ChamferSize::Distances([size; 2]),
                        contract: options.contract,
                    };
                    (
                        sized_cut::where_refused(asked)?,
                        sized_cut::why_refused(asked, refused)?,
                    )
                } else {
                    (None, refused)
                };
            match sized {
                Some(made) => Ok(made),
                None => cut_where_refused(
                    body,
                    order,
                    edges,
                    &each,
                    options.contract,
                    options.judge,
                    corners == Corners::Filled
                        && edge_turns.is_empty()
                        && options.chamfer_corner == ChamferCorner::Mitre,
                    refused,
                ),
            }
            .map(|made| Blended {
                dropped: vec![false; edges.len()],
                holes: Vec::new(),
                made,
            })
        }
        made => made,
    };
    let made = turns.or_refused_as_its_turns(made);
    let made = match made {
        // a round of one radius whose corner could not be built: refused as too large, naming
        // no size, so a caller that fits the size (a fillet's `fit: reduce`) looks for one that
        // builds (#851: r 1000 at a ball vertex builds at 9)
        Err(e) if corner_not_computed(&e) && one_radius(kind, sizes) => Err(Error::TooLarge {
            size: 0.0,
            kind: FitKind::Radius,
            at: None,
            face: None,
            why: Some(RoomReason::CornerNotBuilt),
            builds: false,
            below: None,
        }),
        made => made,
    };
    // (not upstream, solidcraft#38792) a chord round of one edge whose ball rolls on over a smooth
    // far edge of a face beside it, as a constant round's does: that constant round
    let made = match made {
        Err(refused)
            if kind == Blend::Chord
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && !stops_the_work(&refused) =>
        {
            match rolled_chord(body, order, edges, sizes) {
                Some(radius) => {
                    let failed = crate::session::failed_so_far();
                    // no size is named by a refusal that is dropped here
                    let rolled = with_estimated_sizes(|| {
                        let kind = Blend::Round;
                        blend_impl(
                            body,
                            order,
                            kind,
                            edges,
                            &[radius],
                            &[],
                            &[],
                            corners,
                            options,
                        )
                    });
                    match rolled {
                        Err(e) if !stops_the_work(&e) => {
                            crate::session::failure_back(failed);
                            Err(refused)
                        }
                        made => made,
                    }
                }
                None => Err(refused),
            }
        }
        made => made,
    };
    // a chord round the kernel failed without a reason, with an end where the faces turn
    // tangent: it flattens out there, which the kernel does not build yet (#37786)
    let made = match made {
        Err(
            e @ Error::BlendFailed {
                class: solidcore::error::ErrorKind::Failed,
                ..
            },
        ) if kind == Blend::Chord => Err(match chord_at_tangent_end(body, order, edges) {
            Some(at) => Error::CornerUnsupported {
                why: Some(CHORD_AT_TANGENT_END.to_owned()),
                at: Some(at),
            },
            None => e,
        }),
        made => made,
    };
    // a failure the kernel gave no reason for (its bare step failure, class `Failed`), of edges
    // whose tangent chain runs on past an end of theirs: the blend cannot end there (the kernel
    // builds such an end only for a round alone, WR-674), so it is refused naming that end, not
    // the step that failed past it. A failure of any other class keeps its class, status and
    // statement.
    let made = match made {
        Err(
            e @ Error::BlendFailed {
                class: solidcore::error::ErrorKind::Failed,
                ..
            },
        ) => match chain_runs_on(body, order, edges) {
            Some((edge, continues_into)) => Err(Error::ContinuesInto {
                edge,
                continues_into,
            }),
            None => Err(e),
        },
        made => made,
    };
    if past_flats.is_some() || to_mitres.is_some() {
        if let Ok(blended) = &made {
            let mut blended = blended.clone();
            if let Some(planned) = &past_flats {
                blended = filled_or_as_made(blended, "ops.blend.fill_past_flat", |blended| {
                    fill_past_flat::join(body, blended, &planned.fills, options)
                })?;
            }
            if let Some(planned) = &to_mitres {
                blended = planned.filled_on(body, given, blended, options)?;
            }
            // (one pick may lack both: all is made on the first one's copy)
            match (&past_flats, &to_mitres) {
                (Some(planned), _) => planned.install(given)?,
                (None, Some(planned)) => planned.install(given)?,
                (None, None) => {}
            }
            return Ok(blended);
        }
    }
    // (not upstream, tangency-labs/solidcraft#38459) rounds of one chord length that the kernel
    // fails to build, where they are a rolling ball's: the ball's
    let made = match made {
        Err(refused)
            if kind == Blend::Chord
                && setbacks.is_empty()
                && (refused.is_generic_kernel_failure()
                    || refused.is_a_failure_given_a_size()
                    || matches!(
                        refused,
                        Error::BlendFailed { .. } | Error::NotSolidBecause(..) | Error::NotSolid
                    )) =>
        {
            // the refusal stands as it was, its failure code too, where the question itself failed
            let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
            if let Some(radii) = ball_radii(body, order, edges, sizes)? {
                chords_as_balls(body, order, edges, &radii, options, refused)
            } else {
                crate::session::note_back(note);
                crate::session::failure_back(failed);
                Err(refused)
            }
        }
        made => made,
    };
    let Err(Error::TooLarge {
        size: estimate,
        kind: fit,
        at,
        face,
        why,
        builds: false,
        below,
    }) = made
    else {
        return made;
    };
    // a round over both floor edges of a groove that would cover a hole or a boss says so
    // ([`consume::covered_in_groove`], #22150); the refusal stays one a smaller size answers
    let why = if kind == Blend::Round && setbacks.is_empty() && !any_swept(options.turn, edge_turns)
    {
        match consume::covered_in_groove(body, order, edges, sizes)? {
            Some(true) => Some(RoomReason::BossInBand),
            Some(false) => Some(RoomReason::HoleInBand),
            None => why,
        }
    } else {
        why
    };
    // (#10843) a trim past the faces that failed, of edges whose chain runs on past an end: with no
    // size shown to build, that end is the refusal, as for the failure without a size above
    let runs_on = (why == Some(RoomReason::PastFacesNotBuilt))
        .then(|| chain_runs_on(body, order, edges))
        .flatten();
    let too_large = |size: f64, builds: bool| match runs_on.filter(|_| !builds) {
        Some((edge, continues_into)) => Error::ContinuesInto {
            edge,
            continues_into,
        },
        None => Error::TooLarge {
            size,
            kind: fit,
            at,
            face,
            why,
            builds,
            below,
        },
    };
    // one size for every edge, and a size the blend's own size is (a two-sided chamfer's scale,
    // a bead's leg, are not)
    let asked = sizes
        .first()
        .copied()
        .filter(|s| sizes.iter().all(|x| x == s));
    let sized = matches!(
        (kind, fit),
        (Blend::Round | Blend::Curvature, FitKind::Radius)
            | (Blend::Chord, FitKind::Chord)
            | (Blend::Chamfer, FitKind::Distance)
    );
    let Some(asked) = asked.filter(|_| sized && !estimated_sizes()) else {
        return Err(too_large(estimate, false));
    };
    // The kernel's estimate, built once at the rigor of the blend asked (its contract): named
    // where it builds, else no size at all. One blend more for a refusal, never a search.
    if !(estimate.is_finite() && estimate > 0.0 && estimate < asked) {
        return Err(too_large(estimate, false));
    }
    // (not upstream, #27832) The estimate is the kernel's open bound less its fit margin (0.01
    // at the default tolerance), and a caller that reduces the size to fit searches the sizes of
    // three significant digits of the size asked ([`largest_that_fits`]), which lie closer than
    // that margin: it starts from the estimate and climbs past it, so the refusal named
    // 0.994347 (the bound 1.004347 less 0.01) where the reduced round was then built at 1.004.
    // Where the refusal carries the bound, the size built first is the search's own next under
    // it, the size that search ends on where every size under the bound builds; the estimate is
    // built only where that one is not. Never a search.
    // Where the rounds take a face whole, the bound itself comes first: rounds of a plate, a bar
    // or a cube at half its width across are its full round, capsule or ball, which build at the
    // bound and nowhere past it. It is built, and named, as a refusal shows it: at six decimals,
    // rounded down, so the size read off the refusal is the size that built (a third of 20 shown
    // as 6.666667 is past the bound). One blend more again, and none for a caller that searches
    // on from the size named ([`with_searched_sizes`]).
    let round_bound = below.filter(|_| kind == Blend::Round && fit == FitKind::Radius);
    let at_the_bound = round_bound
        .filter(|_| {
            why == Some(RoomReason::FaceConsumed) && corners == Corners::Filled && !searched_sizes()
        })
        .and_then(shown_below)
        .filter(|&size| size > estimate && size < asked);
    let under_the_bound = round_bound.and_then(|bound| candidate_under(bound, asked, estimate));
    // (#31451) and, once the caller's own check has refused one of those builds, the search's
    // grid point next under the estimate: that check can refuse a knife-edge just under the
    // bound (a corner piece thinner than about 1e-4) where the next grid size passes it. Four
    // blends more for a refusal at most, never a search.
    // A size that reads as the size asked to six decimals, which is how an application words it
    // ("5" for 4.9999999), would offer the size just refused: it is not named, and where neither
    // is any other the grid point next under the size asked is built instead.
    let is_smaller = |size: &f64| *size < asked && !reads_alike(*size, asked);
    let mut sizes_tried: Vec<f64> = at_the_bound
        .into_iter()
        .chain(under_the_bound)
        .chain([estimate])
        .filter(is_smaller)
        .collect();
    if sizes_tried.is_empty() {
        sizes_tried.extend(candidate_under(asked, asked, 0.0).filter(is_smaller));
    }
    let mut kept_refused = false;
    let mut next = 0;
    while let Some(&size) = sizes_tried.get(next) {
        next += 1;
        // on a copy: a blend that builds changes the body it is given
        let copied = match order {
            Some(o) => body.copy_with_order(o).map(|(c, m)| (c, Some(m))),
            None => body.copy().map(|c| (c, None)),
        };
        let Ok((copy, mapped)) = copied else {
            // a copy the kernel could not make: the refusal as the kernel gave it
            return Err(too_large(estimate, false));
        };
        let each = vec![size; sizes.len()];
        let mut tried = crate::attempts::begin("ops.blend.estimate_verify");
        tried.note("size", &size);
        // as the blend asked was built, its retry with one offset included: a size that builds
        // only so is one that builds. How narrow it came out is not noted: the copy is dropped
        let verified = with_estimated_sizes(|| {
            not_noting_narrow_rims(|| {
                held_or_one_offset(
                    kind,
                    &copy,
                    false,
                    |_| Ok(false),
                    || build(&copy, mapped.as_ref(), &each),
                    || Ok(None),
                )
            })
        });
        tried.end(&verified);
        match verified {
            // A size named is one the caller keeps: where it judges a result as it keeps it
            // (`BlendOptions::judge`), its verdict on this build decides too. The blend itself
            // takes a judge's pass and leaves a fail to the level-2 check, so a size whose
            // build the caller's own check refuses would otherwise be named (#31451: 4.999943
            // offered, then refused by the application's check). It is asked apart from this
            // thread, as the blend asks it: its own calls would take the refusal's code.
            Ok(_) => {
                let kept_fails = match options.judge {
                    Some(judge) => judged_between_calls(copy, judge)? == Some(false),
                    None => false,
                };
                if !kept_fails {
                    return Err(too_large(size, true));
                }
                if !kept_refused {
                    kept_refused = true;
                    if let Some(under) =
                        candidate_under(estimate, asked, 0.0).filter(|c| !sizes_tried.contains(c))
                    {
                        sizes_tried.push(under);
                    }
                }
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            // not built at this size: the next, or no size
            Err(_) => {}
        }
    }
    // the estimate does not build: the refusal keeps where and why, and names no size (0)
    // rather than one not shown to build
    Err(too_large(0.0, false))
}

/// (tangency-labs/solidcraft#38459) The radii of the rolling ball whose rounds are those of
/// chord lengths `sizes` on the edges of `body` at `edges` (through `order`, or the body's own
/// edge order), the kernel's ([`join_gap::chords_as_balls`]); `None` where they are not proved
/// a ball's or the question cannot be asked: asked only of a blend that has failed, whose
/// refusal then stands.
///
/// # Errors
/// A cancellation, or the fuel run out.
fn ball_radii(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
) -> Result<Option<Vec<f64>>> {
    let run = |k: &mut Kernel, b: &mut Brep, list: &[EdgeId]| {
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| list.get(i).copied()).collect();
        picked.map_or(Ok(None), |picked| {
            join_gap::chords_as_balls(k, b, &picked, sizes)
        })
    };
    let asked = match order {
        Some(order) => body.copy_with_order(order).and_then(|(copy, mapped)| {
            with_body("ball_radii", &copy, |k, b| run(k, b, &mapped.edges))
        }),
        None => measure_body("ball_radii", body, |k, b| {
            let list = b.edge_list().to_vec();
            run(k, b, &list)
        }),
    };
    match asked {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        asked => Ok(asked.unwrap_or(None)),
    }
}

/// (tangency-labs/solidcraft#38459) The rounds of one chord length, `refused` though they are a
/// rolling ball's of `radii` ([`ball_radii`]), built as the ball's.
///
/// A chord's solver solves for the radius too, so its rounds share no section where two edges
/// meet a hair off smoothly: they are mitred there, at a sliver of an angle, and that can fail
/// in ways a ball's do not. The crossing of the rails is sought from offsets an earlier solve
/// left at 0; the mitre's section is not found; and on a spline wall the traced skin, whose
/// radius may vary, cannot be proved on the hair it runs past the wall's end. The ball's radius
/// is given, so it is held to none of these.
///
/// The plain session alone builds them, on a copy, once more at a looser tolerance as every
/// blend ([`or_at_a_looser_tolerance`]) but by none of the routes a round takes past what does
/// not fit; the result is `body`'s only where every face is left and each round lies between
/// the two faces of its edge ([`RoundsBeside`]).
///
/// # Errors
/// The ball's cancellation, the session running out of fuel or `body` changing meanwhile; else
/// `refused`, where the ball does not build so either.
fn chords_as_balls(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    radii: &[f64],
    options: BlendOptions,
    refused: Error,
) -> Result<Blended> {
    // a chord's rounds are mitred, whatever turn a ball's are asked
    let options = BlendOptions {
        turn: Turn::Mitre,
        ..options
    };
    let each: Vec<f64> = (0..edges.len())
        .filter_map(|i| radii.get(i).or_else(|| radii.first()).copied())
        .collect();
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let built = crate::attempts::run_opt("ops.blend.chord_as_ball", || {
        let order = order.cloned().unwrap_or_else(|| body.own_order());
        let (copy, order, seen) = body.copy_counted_with_order(&order)?;
        let picked = each_once(&order.edges, edges)?;
        let want = read_body("rounds_beside", &copy, |_, b| {
            RoundsBeside::asked(b, &picked)
        })?;
        let made = or_at_a_looser_tolerance(|| {
            blend_session(
                &copy,
                Some(&order),
                Blend::Round,
                edges,
                &each,
                &[],
                &[],
                Corners::Filled,
                options,
                &mut Vec::new(),
                &std::cell::Cell::new(false),
                &std::cell::Cell::new(false),
                &std::cell::Cell::new(false),
                &std::cell::Cell::new(PolygonLimit::default()),
            )
        })?;
        let found = read_body("rounds_beside", &copy, |_, b| {
            RoundsBeside::built(b, &made.made)
        })?;
        if found != want || made.dropped.contains(&true) {
            return Ok(None);
        }
        if !body.take_from_unchanged(&copy, seen) {
            return Err(Error::ChangedMeanwhile);
        }
        Ok(Some(made))
    });
    match built {
        Ok(Some(made)) => Ok(made),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

/// How rounds lie on a body where each touches just the two faces of its edge all along
/// ([`chords_as_balls`]): a round that swallowed a face, rolled past one onto the next or left a
/// corner's patch changes one of the counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RoundsBeside {
    /// The rounds, one an edge.
    rounds: usize,
    /// The body's other faces, all of them left.
    others: usize,
    /// Pairs of a round and another face beside it: the two of its edge, and at an end where no
    /// other picked edge goes on the face it ends on.
    beside: usize,
    /// Pairs of rounds side by side: those of edges that meet.
    joined: usize,
}

impl crate::session::Answer for RoundsBeside {}

impl RoundsBeside {
    /// What rounds of `picked` on `b` are to come to.
    fn asked(b: &Brep, picked: &[EdgeId]) -> solidcore::Result<Self> {
        let mut at: HashMap<VertexId, Vec<usize>> = HashMap::new();
        for (i, &e) in picked.iter().enumerate() {
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                at.entry(v).or_default().push(i);
            }
        }
        let joined: HashSet<[usize; 2]> = at
            .values()
            .filter_map(|ends| match ends.as_slice() {
                [x, y] if x != y => Some([*x.min(y), *x.max(y)]),
                _ => None,
            })
            .collect();
        let free = at.values().filter(|ends| ends.len() == 1).count();
        Ok(Self {
            rounds: picked.len(),
            others: b.face_list().len(),
            beside: 2 * picked.len() + free,
            joined: joined.len(),
        })
    }

    /// What the faces `made` of `b`, by index in its face list, come to.
    fn built(b: &Brep, made: &[usize]) -> solidcore::Result<Self> {
        let rounds: HashSet<FaceId> = made
            .iter()
            .filter_map(|&i| b.face_list().get(i).copied())
            .collect();
        let (mut beside, mut joined) = (HashSet::new(), HashSet::new());
        for &e in b.edge_list() {
            let faces = edge::faces(b, e, None)?;
            let [x, y] = faces.as_slice() else {
                continue;
            };
            match (rounds.contains(x), rounds.contains(y)) {
                (true, true) => {
                    joined.insert(if x < y { [*x, *y] } else { [*y, *x] });
                }
                (true, false) => {
                    beside.insert([*x, *y]);
                }
                (false, true) => {
                    beside.insert([*y, *x]);
                }
                (false, false) => {}
            }
        }
        Ok(Self {
            rounds: rounds.len(),
            others: b.face_list().len().saturating_sub(rounds.len()),
            beside: beside.len(),
            joined: joined.len(),
        })
    }
}

/// Not the kernel's: where one of the edges of `body` at record indices `edges` (through
/// `order`, or the body's own edge order) runs on tangentially at its end into an edge with a
/// blend that is not among them, as a tangent chain takes it on
/// ([`chain_continuation`], at [`BAND_CHAIN_TANGENCY`], the executive's 10 degrees): that edge's
/// index and the index of the edge it runs on into. `None` where none does, or where the
/// question cannot be asked (a copy the kernel cannot make, a query that fails): asked only of a
/// blend that has failed, it decides nothing but the refusal's reason.
fn chain_runs_on(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Option<(usize, usize)> {
    asked_of_picked("chain_runs_on", body, order, edges, |k, b, list, picked| {
        let Some((e, _, f)) = chain_continuation(k, b, picked, BAND_CHAIN_TANGENCY)? else {
            return Ok(None);
        };
        let at = |x: EdgeId| list.iter().position(|&y| y == x);
        Ok(at(e).zip(at(f)))
    })
}

/// Why a chord round is refused at [`chord_at_tangent_end`].
const CHORD_AT_TANGENT_END: &str = "the two faces of the edge turn tangent here, and a chord \
    round keeps its width, so it flattens out towards this point and the radius of its ball \
    grows without limit; the kernel builds a chord round from the centre of its ball and cannot \
    build one that flattens out yet";

/// Where one of the edges of `body` at record indices `edges` ends with its two faces tangent,
/// where a chord round flattens out ([`chord_round_at_tangent_end`], #37786). Asked only of a
/// blend that has failed, as [`chain_runs_on`].
fn chord_at_tangent_end(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Option<[f64; 3]> {
    asked_of_picked(
        "chord_at_tangent_end",
        body,
        order,
        edges,
        |k, b, _, picked| Ok(chord_round_at_tangent_end(k, b, picked)?.map(|p| [p.x, p.y, p.z])),
    )
}

/// The radius of the constant round that is the chord round of the one edge at `edges`, where its
/// ball rolls on over a smooth far edge ([`rolled_chord_radius`]). Asked only of a blend that has
/// failed, as [`chain_runs_on`].
fn rolled_chord(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
) -> Option<f64> {
    let (&[_], &[chord]) = (edges, sizes) else {
        return None;
    };
    asked_of_picked("rolled_chord", body, order, edges, |k, b, _, picked| {
        let &[edge] = picked else {
            return Ok(None);
        };
        rolled_chord_radius(k, b, edge, chord, BAND_CHAIN_TANGENCY)
    })
}

/// Whether `e` ends the work, so that nothing else is tried after it.
const fn stops_the_work(e: &Error) -> bool {
    matches!(
        e,
        Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
    )
}

/// `ask` of a copy of `body`, its edge list and the edges of it at record indices `edges`
/// (through `order`, or the body's own edge order); `None` where the question cannot be asked.
fn asked_of_picked<T>(
    call: &'static str,
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    ask: impl FnOnce(&mut Kernel, &mut Brep, &[EdgeId], &[EdgeId]) -> solidcore::Result<Option<T>>,
) -> Option<T>
where
    Option<T>: crate::session::Answer,
{
    let run = |k: &mut Kernel, b: &mut Brep, list: &[EdgeId]| {
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| list.get(i).copied()).collect();
        match picked {
            Some(picked) => ask(k, b, list, &picked),
            None => Ok(None),
        }
    };
    match order {
        Some(order) => {
            let (copy, mapped) = body.copy_with_order(order).ok()?;
            with_body(call, &copy, |k, b| run(k, b, &mapped.edges))
                .ok()
                .flatten()
        }
        None => measure_body(call, body, |k, b| {
            let list = b.edge_list().to_vec();
            run(k, b, &list)
        })
        .ok()
        .flatten(),
    }
}

/// What `build` makes of the blend of `edges` of `body`, and where it is refused and a wall beside
/// them is two faces that each have their own part of the turn ([`beside_swept_walls`]), what it
/// makes with such walls joined ([`with_swept_walls`], #32012). Refused both times: the first
/// refusal, or of two size refusals the one whose largest fit is larger.
fn or_with_swept_walls<T>(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    build: impl Fn() -> Result<T>,
) -> Result<T> {
    let refused = match build() {
        Err(
            e @ (Error::Argument
            | Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile),
        ) => return Err(e),
        Err(e) if !swept_walls() && beside_swept_walls(body, order, edges)? => e,
        made => return made,
    };
    match with_swept_walls(build) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(e) => Err(larger_fit(refused, e)),
        made => made,
    }
}

/// What `build` makes of a blend of `body`, and where it is refused with a seam moved off the
/// chain that only the rules of solidcraft#35655 move ([`SeamTurns`]), what it makes with those
/// seams left where they are. Two rounds at a corner of a slot may cross a face's seam between
/// them, and be built there, where the one round over the joined pieces finds no corner. A seam
/// is only the surface's parameterisation: both are asked for the same blend of the same shape,
/// and each result passes the same checks. Refused both times: the first refusal, or of two size
/// refusals the one whose largest fit is larger. A refusal without such a seam is not built
/// again. Inside a blend's last try ([`in_a_last_try`]) there is one build, with those seams
/// left.
fn or_with_seams_left<T>(body: &Body, build: impl Fn() -> Result<T>) -> Result<T> {
    if seam_turns() != SeamTurns::Moved {
        return build();
    }
    if in_a_last_try() {
        return with_seam_turns(SeamTurns::Left, build).0;
    }
    let edits = body.edits_now();
    let refused = match with_seam_turns(SeamTurns::Watched(false), &build) {
        (Err(e), SeamTurns::Watched(true))
            if !matches!(
                e,
                Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
            ) =>
        {
            e
        }
        (made, _) => return made,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let again = || {
        crate::attempts::run("ops.blend.seams_left", || {
            with_seam_turns(SeamTurns::Left, &build).0
        })
    };
    match crate::body::expecting_unchanged(body, edits, again) {
        Ok(made) => Ok(made),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(e) => match (&refused, &e) {
            (Error::TooLarge { size: moved, .. }, Error::TooLarge { size: left, .. })
                if left > moved =>
            {
                Err(e)
            }
            _ => {
                crate::session::note_back(note);
                crate::session::failure_back(failed);
                Err(refused)
            }
        },
    }
}

/// Whether an edge at an end of one of `edges` splits a wall whose two faces each have their own
/// part of the turn ([`swept_ruling_split`]). `false` where the question cannot be asked: asked
/// only of a blend that has been refused, it decides whether that is built once more, and the
/// refusal stands.
///
/// # Errors
/// A cancellation, or the fuel run out.
fn beside_swept_walls(body: &Body, order: Option<&crate::Order>, edges: &[usize]) -> Result<bool> {
    let run = |k: &mut Kernel, b: &mut Brep, list: &[EdgeId]| {
        let picked: Vec<EdgeId> = edges.iter().filter_map(|&i| list.get(i).copied()).collect();
        for &e in &picked {
            let (s, z) = edge::start_end_vertices(b, e)?;
            for v in [s, z].into_iter().flatten() {
                for x in vertex::edges(b, v, None)? {
                    if !picked.contains(&x) && swept_ruling_split(k, b, x)?.is_some() {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    };
    let asked = match order {
        Some(order) => body.copy_with_order(order).and_then(|(copy, mapped)| {
            with_body("beside_swept_walls", &copy, |k, b| run(k, b, &mapped.edges))
        }),
        None => measure_body("beside_swept_walls", body, |k, b| {
            let list = b.edge_list().to_vec();
            run(k, b, &list)
        }),
    };
    match asked {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        asked => Ok(asked.unwrap_or(false)),
    }
}

/// Whether `e` is the fillet executive's corner failure "Fillet Corner Error: Unable to Compute
/// Geometry" (status 1001): no geometry was found for a corner where the rounds meet.
#[allow(deprecated)] // the status the corner step reports
fn corner_not_computed(e: &Error) -> bool {
    matches!(e, Error::BlendFailed { status: 1001, phrase, .. }
        if phrase.contains("Fillet Corner Error: Unable to Compute Geometry"))
}

/// Whether `kind` and `sizes` are rounds of one radius on every edge.
fn one_radius(kind: Blend, sizes: &[f64]) -> bool {
    matches!(kind, Blend::Round)
        && sizes
            .first()
            .is_some_and(|s| s.is_finite() && *s > 0.0 && sizes.iter().all(|x| x == s))
}

/// When an equal chamfer whose two ends run into each other is taken round the whole rim
/// ([`with_rim_chamfers`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RimChamfers {
    /// Where no chamfer that ends on the rim's ends holds the size, as for a size asked.
    Last,
    /// No other chamfer is tried.
    Only,
    /// None is.
    Never,
    /// Nothing is built: the rim only says how far the sizes can grow ([`rim_chamfer_scales`]).
    Asked,
}

thread_local! {
    /// The [`with_rim_chamfers`] running on this thread.
    static RIM_CHAMFERS: std::cell::Cell<RimChamfers> = const { std::cell::Cell::new(RimChamfers::Last) };
    /// What the rim said last ([`RimChamfers::Asked`]).
    static RIM_SCALES: std::cell::Cell<Option<[f64; 2]>> = const { std::cell::Cell::new(None) };
}

/// The [`with_rim_chamfers`] running on this thread.
fn rim_chamfers() -> RimChamfers {
    RIM_CHAMFERS.with(std::cell::Cell::get)
}

/// `f`, with the chamfers it makes on this thread taken round a whole rim as `when` says: for a
/// search for the largest size that fits. The largest one round a rim is known from the rim
/// ([`rim_chamfer_scales`]) and is tried once; at every other size of the search it would take
/// seconds more, for the same answer (solidcraft#38749).
pub fn with_rim_chamfers<T>(when: RimChamfers, f: impl FnOnce() -> T) -> T {
    struct Restore(RimChamfers);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            RIM_CHAMFERS.with(|c| c.set(before));
        }
    }
    let _restore = Restore(RIM_CHAMFERS.with(|c| c.replace(when)));
    f()
}

/// What the distances of the chamfer `f` makes on this thread are multiplied by for the largest
/// one its rim has room for, where its edges are pieces of a slanted flat face's rim on a boss:
/// the largest that may still end on the rim's ends, then the smaller one that goes round the
/// whole rim ([`with_rim_chamfers`]). Nothing is built, and `f` is refused. `None` for any other
/// edges, a hole's rim among them, whose wall bounds no such chamfer.
pub fn rim_chamfer_scales<T>(f: impl FnOnce() -> T) -> Option<[f64; 2]> {
    RIM_SCALES.with(|c| c.set(None));
    with_rim_chamfers(RimChamfers::Asked, f);
    RIM_SCALES.with(std::cell::Cell::take)
}

thread_local! {
    /// [`with_estimated_sizes`] is running on this thread.
    static ESTIMATED_SIZES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether [`with_estimated_sizes`] is running on this thread.
#[must_use]
pub fn estimated_sizes() -> bool {
    ESTIMATED_SIZES.with(std::cell::Cell::get)
}

/// `f`, with the blends it makes on this thread refused as too large naming the kernel's
/// estimate of the largest size that fits ([`Error::TooLarge`] with `builds` false), as
/// before any size is tried: for a caller that searches the sizes itself and reads the
/// refusals only for where to look next, which would otherwise pay a blend more for each size
/// it tries. Rounds that overrun each other are not tried one side first there either: that is
/// for the size asked.
pub fn with_estimated_sizes<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            ESTIMATED_SIZES.with(|c| c.set(before));
        }
    }
    let _restore = Restore(ESTIMATED_SIZES.with(|c| c.replace(true)));
    f()
}

/// `size` rounded down to the six decimals a refusal shows it with: the largest number of six
/// decimals not past it, but for the rounding `size` was computed with (half of 20 comes as
/// 9.999999999999998, and is 10). `None` where that is not a positive number.
#[expect(
    clippy::float_arithmetic,
    reason = "a size as it is written, not geometry"
)]
fn shown_below(size: f64) -> Option<f64> {
    let nearest: f64 = format!("{size:.6}").parse().ok()?;
    let shown = if nearest - size > 1e-9 {
        format!("{:.6}", nearest - 1e-6).parse().ok()?
    } else {
        nearest
    };
    (shown.is_finite() && shown > 0.0).then_some(shown)
}

thread_local! {
    /// [`with_searched_sizes`] is running on this thread.
    static SEARCHED_SIZES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether [`with_searched_sizes`] is running on this thread.
#[must_use]
pub fn searched_sizes() -> bool {
    SEARCHED_SIZES.with(std::cell::Cell::get)
}

/// `f`, with a round it makes on this thread refused as too large naming the size a search for
/// the largest that fits starts from and ends on ([`largest_that_fits`]: the next of its sizes
/// under the bound, or the kernel's estimate), never the bound itself: for a caller that reduces
/// a round to fit from the size its refusal names, whose result is saved with designs and so
/// must not follow what a refusal suggests to a reader.
pub fn with_searched_sizes<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            SEARCHED_SIZES.with(|c| c.set(before));
        }
    }
    let _restore = Restore(SEARCHED_SIZES.with(|c| c.replace(true)));
    f()
}

thread_local! {
    /// How many blends this thread has run keeping edges ([`edges_kept`]).
    static EDGES_KEPT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// How many chamfers this thread has ended on the far edge of a face they are wider than.
    static FAR_EDGES_KEPT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many this thread has cut past one it was to keep ([`chamfers_cut_past`]).
    static CHAMFERS_CUT_PAST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// Whether the last round this thread's blend ran keeping edges takes material past a far
    /// edge of its faces all the same ([`FilletSession::rolled_past_a_rim`]).
    static PAST_A_RIM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many rounds this thread has rolled past an edge they were to keep
    /// ([`rounds_rolled_past`]).
    static ROUNDS_ROLLED_PAST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many blends this thread has made as a lone round asked to keep edges
/// ([`EdgeOverflow::KeepEdges`]) that took material past a far edge of its faces after all (a
/// count that only grows): one wider than both of them, most often. A round that fits its
/// faces, or ends on the far edge, is not counted.
#[must_use]
pub fn rounds_rolled_past() -> u64 {
    ROUNDS_ROLLED_PAST.with(std::cell::Cell::get)
}

/// How many blends this thread has made as a chamfer of one edge asked to keep edges
/// ([`EdgeOverflow::KeepEdges`]), wider than a flat face beside it, that cut past that face's far
/// edge after all (a count that only grows). A chamfer that fits its faces, or ends on the far
/// edge, is not counted.
#[must_use]
pub fn chamfers_cut_past() -> u64 {
    CHAMFERS_CUT_PAST.with(std::cell::Cell::get)
}

/// Whether the chamfer `d` of `edge` (picked through `order`, or in the body's own edge order) is
/// wider than a face beside it ([`solidcore::blend::run_out::chamfer_wider_than_a_face`]), read
/// on a copy of `body`. `false` where that cannot be read: the blend itself reports why.
fn wider_than_a_face(body: &Body, order: Option<&crate::Order>, edge: usize, d: f64) -> bool {
    let read = || -> Result<bool> {
        let (copy, mapped) = if let Some(o) = order {
            let (copy, mapped, _) = body.copy_counted_with_order(o)?;
            (copy, Some(mapped))
        } else {
            (body.copy_counted()?.0, None)
        };
        with_body("chamfer_wider_than_a_face", &copy, |k, b| {
            let picked = mapped
                .as_ref()
                .map_or_else(|| b.edge_list(), |o| o.edges.as_slice())
                .get(edge)
                .copied();
            let Some(e) = picked.filter(|e| b.edge_list().contains(e)) else {
                return Ok(Ok(false));
            };
            Ok(Ok::<_, Error>(
                solidcore::blend::run_out::chamfer_wider_than_a_face(k, b, e, d)?,
            ))
        })?
    };
    read().unwrap_or(false)
}

thread_local! {
    /// The least size the sessions of this thread's blend built past by carrying a round on
    /// behind a notch (`FilletSession::size_carried_past`), with a point on its edge.
    static CARRIED_PAST: std::cell::Cell<Option<(f64, Option<Vec3>)>> =
        const { std::cell::Cell::new(None) };
}

/// Notes `size` in [`CARRIED_PAST`] where it is the least so far.
fn note_carried_past(size: Option<(f64, Option<Vec3>)>) {
    if let Some(size) = size {
        CARRIED_PAST.with(|c| {
            if c.get().is_none_or(|least| size.0 < least.0) {
                c.set(Some(size));
            }
        });
    }
}

/// `run`; where it fails without naming a size, though a session of it built a blend with a
/// round carried on behind a notch (its result was then found unusable, or a hole lost), the
/// refusal for its size that round would have had without that: too large, with the kernel's
/// estimate.
fn or_size_carried_past(run: impl FnOnce() -> Result<Blended>) -> Result<Blended> {
    let was = CARRIED_PAST.with(|c| c.replace(None));
    let made = run();
    let size = CARRIED_PAST.with(|c| c.replace(was));
    let sized = matches!(made, Err(Error::TooLarge { size, .. }) if size > 0.0);
    match (made, size) {
        (Err(e), Some((size, at)))
            if !sized
                && !matches!(
                    e,
                    Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
                ) =>
        {
            Err(Error::TooLarge {
                size,
                kind: FitKind::Radius,
                at: at.map(|p| [p.x, p.y, p.z]),
                face: None,
                why: None,
                builds: false,
                below: None,
            })
        }
        (Ok(made), size) => {
            // a blend that is a step of another one: what it carried on is that one's too
            note_carried_past(size);
            Ok(made)
        }
        (made, _) => made,
    }
}

/// A turn of [`in_turns`] that was refused: its refusal, whether turns were built before it, and
/// the failure the session held for it then ([`crate::session::note`],
/// [`crate::session::failed_so_far`]).
struct TurnRefused {
    refusal: Error,
    later: bool,
    note: crate::session::Note,
    failed: crate::session::Failed,
}

/// How the turns of [`turned_over_in_turns`] and [`sides_turned_over_in_turns`] ended, over
/// every try of one chamfer that did not build in them.
enum TurnsEnded {
    /// Each time a turn was refused for want of room: the first such refusal.
    ForWantOfRoom(Box<TurnRefused>),
    /// Some other way, at least once: a turn refused for another reason, an edge not found.
    Otherwise,
}

thread_local! {
    /// How the turns of this thread's chamfer ended ([`note_turns_ended`]), for
    /// [`TurnsNoted`]. Nothing while no chamfer's turns have ended unbuilt.
    static TURNS_ENDED: std::cell::Cell<Option<TurnsEnded>> = const { std::cell::Cell::new(None) };
}

/// Notes in [`TURNS_ENDED`] that the turns of a chamfer ended unbuilt, `refused` the turn that was
/// refused, if one was.
///
/// A refusal for want of room is kept as the chamfer's. From the first turn it is that of some of
/// the asked edges on the body as given, so its size bounds the size that fits, not shown to
/// build. From a later turn it names no size and no limiting face: its fit is of that turn's
/// edges beside the earlier turns' chamfers at the size asked, not of the chamfers at one size
/// together, and its limiting face is one an earlier turn made.
fn note_turns_ended(refused: Option<TurnRefused>) {
    let ended = match refused {
        Some(TurnRefused {
            refusal:
                Error::TooLarge {
                    size,
                    kind,
                    at,
                    face,
                    why,
                    below,
                    ..
                },
            later,
            note,
            failed,
        }) => TurnsEnded::ForWantOfRoom(Box::new(TurnRefused {
            refusal: Error::TooLarge {
                size: if later { 0.0 } else { size },
                kind,
                at,
                face: if later { None } else { face },
                why,
                builds: false,
                below: if later { None } else { below },
            },
            later,
            note,
            failed,
        })),
        // the same refusal with its reason, which stays
        Some(TurnRefused {
            refusal:
                Error::NoRoomBecause {
                    kind,
                    why,
                    said,
                    at,
                    face,
                },
            later,
            note,
            failed,
        }) => TurnsEnded::ForWantOfRoom(Box::new(TurnRefused {
            refusal: Error::NoRoomBecause {
                kind,
                why,
                said,
                at,
                face: if later { None } else { face },
            },
            later,
            note,
            failed,
        })),
        Some(turn) if turn.refusal.is_no_room() => TurnsEnded::ForWantOfRoom(Box::new(turn)),
        _ => TurnsEnded::Otherwise,
    };
    TURNS_ENDED.with(|c| {
        let all = match (c.take(), ended) {
            (None, ended) => ended,
            (Some(first @ TurnsEnded::ForWantOfRoom(_)), TurnsEnded::ForWantOfRoom(_)) => first,
            _ => TurnsEnded::Otherwise,
        };
        c.set(Some(all));
    });
}

/// (tangency-labs/solidcore#3794) What the turns of one chamfer note ([`note_turns_ended`]),
/// from where this is made to where it is read or dropped; what an enclosing chamfer noted is
/// put back then.
struct TurnsNoted {
    /// What was noted before.
    before: Option<TurnsEnded>,
    /// Whether it is still to be put back.
    open: bool,
}

impl TurnsNoted {
    /// Nothing noted yet for the chamfer that starts here.
    fn from_here() -> Self {
        Self {
            before: TURNS_ENDED.with(|c| c.replace(None)),
            open: true,
        }
    }

    /// What the chamfer's turns noted, the note before it put back.
    fn ended(&mut self) -> Option<TurnsEnded> {
        if !self.open {
            return None;
        }
        self.open = false;
        let before = self.before.take();
        // (a thread being torn down keeps nothing)
        TURNS_ENDED.try_with(|c| c.replace(before)).ok().flatten()
    }

    /// `made`, what everything the chamfer tries made. Chamfers whose edges turn over are built
    /// in turns, and where the turns do not build them they are built together. Where that
    /// fails because the chamfers miss each other at a corner ([`apart_at_a_corner`]: no
    /// reason), though in every try a turn was refused for want of room, what refused the turn
    /// is why the chamfers are not built: that refusal, with the failure code and words the
    /// session held for it. Whatever builds stands, and so does any refusal that says why.
    fn or_refused_as_its_turns<T>(mut self, made: Result<T>) -> Result<T> {
        match (made, self.ended()) {
            (Err(e), Some(TurnsEnded::ForWantOfRoom(turn))) if apart_at_a_corner(&e) => {
                let turn = *turn;
                crate::session::note_back(turn.note);
                crate::session::failure_back(turn.failed);
                Err(turn.refusal)
            }
            (made, _) => made,
        }
    }
}

impl Drop for TurnsNoted {
    fn drop(&mut self) {
        let _ = self.ended();
    }
}

thread_local! {
    /// How many fillet sessions of this thread left a ride out ([`edge_rides_left`]).
    static RIDES_LEFT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// This thread's knife-edge chamfers are by the ball ([`chamfers_as_before`]).
    static CHAMFERS_AS_BEFORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What [`chamfers_as_before`] holds: this thread's chamfers are made so until it is dropped,
/// when the setting before it comes back.
#[derive(Debug)]
#[must_use = "the setting holds only while the scope is kept"]
pub struct ChamfersAsBeforeScope {
    before: bool,
}

impl Drop for ChamfersAsBeforeScope {
    fn drop(&mut self) {
        CHAMFERS_AS_BEFORE.with(|c| c.set(self.before));
    }
}

/// Every chamfer this thread makes until the returned scope is dropped is made as chamfers saved
/// before their sizes were measured exactly were built, where `as_before`
/// (`FilletSession::set_chamfers_as_before`): a knife edge (two faces tangent along it, folded
/// back on each other) takes equal distances only, as the chord between the contacts of the
/// ball of radius the distance. With none held, or `false`, its sizes are the ones asked: a knife
/// edge's distances are measured along its faces from the edge, as on any other edge.
pub fn chamfers_as_before(as_before: bool) -> ChamfersAsBeforeScope {
    ChamfersAsBeforeScope {
        before: CHAMFERS_AS_BEFORE.with(|c| c.replace(as_before)),
    }
}

thread_local! {
    /// This thread's variable rounds have no other run-ons ([`no_other_run_ons`]).
    static NO_OTHER_RUN_ONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What [`no_other_run_ons`] holds: this thread's variable rounds are made so until it is
/// dropped, when the setting before it comes back.
#[derive(Debug)]
#[must_use = "the setting holds only while the scope is kept"]
pub struct NoOtherRunOnsScope {
    before: bool,
}

impl Drop for NoOtherRunOnsScope {
    fn drop(&mut self) {
        NO_OTHER_RUN_ONS.with(|c| c.set(self.before));
    }
}

/// Every variable round this thread makes until the returned scope is dropped runs on past its
/// edges' ends as [`RunOn::Held`] says only, and is refused where that does not build: a rim that
/// nearly closes gets none of the shorter ways ([`other_run_ons`], #29650). For a caller to whom
/// the refusal says more than such a round would.
pub fn no_other_run_ons() -> NoOtherRunOnsScope {
    NoOtherRunOnsScope {
        before: NO_OTHER_RUN_ONS.with(|c| c.replace(true)),
    }
}

thread_local! {
    /// This thread's variable rounds share their law out by the edges' parameters
    /// ([`with_law_by_parameter`]).
    static LAW_BY_PARAMETER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with each variable round this thread makes sharing its law out by its edges' parameters
/// at once, without the try by their lengths before it (solidcraft#44624). The setting before it is
/// back afterwards, also when `f` panics. For the round of one edge of a chain that was refused both
/// ways: the same two tries again would double the time of the refusal.
pub fn with_law_by_parameter<R>(f: impl FnOnce() -> R) -> R {
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            LAW_BY_PARAMETER.with(|c| c.set(self.0));
        }
    }
    let _before = Before(LAW_BY_PARAMETER.with(|c| c.replace(true)));
    f()
}

/// How many blends this thread has run with [`EdgeOverflow::KeepEdges`] taken (a count that
/// only grows). [`BlendOptions::edge_overflow`] is read in one place, where a blend of one edge
/// takes it and a blend of several edges rolls past; that place counts here each blend that
/// takes [`EdgeOverflow::KeepEdges`]. A caller that asked for it and sees the count unchanged
/// across its blends knows each of them ran as [`EdgeOverflow::RollPast`] would run it, step
/// for step, so the same blends asked to roll past give the same answers.
#[must_use]
pub fn edges_kept() -> u64 {
    EDGES_KEPT.with(std::cell::Cell::get)
}

/// How many of this thread's fillet sessions judged a concave round's contact line as running
/// off its face where [`EdgeOverflow::RideEdges`] may roll the ball on the edge it leaves across
/// (a count that only grows). A caller whose blend was refused and sees the count unchanged knows
/// that asking for [`EdgeOverflow::RideEdges`] gives the same refusal.
#[must_use]
pub fn edge_rides_left() -> u64 {
    RIDES_LEFT.with(std::cell::Cell::get)
}

/// Whether [`blend_impl_in`] builds one turn of [`crossing_in_turns`] or
/// [`turned_over_in_turns`] (or [`chamfer_sides_impl`] one of [`sides_turned_over_in_turns`]),
/// which is never itself built in turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InTurn {
    No,
    Yes,
}

/// Where the split pass ([`pass_split_at_contact_crossings`]) may run, per thread: only once
/// every route [`blend_impl_in`] has for a refusal has refused, so a blend that any of them
/// builds keeps that result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeamSplit {
    /// Outside [`blend_impl_in`]: no split.
    Off,
    /// The routes run as they would without the split; `true` once a session found a round
    /// whose ball's contact may cross a seam ([`may_cross_seams`]).
    Watching(bool),
    /// Every route refused and a session saw such a round: the blend runs again, a refused
    /// first pass taking the split.
    Armed,
}

thread_local! {
    static SEAM_SPLIT: std::cell::Cell<SeamSplit> = const { std::cell::Cell::new(SeamSplit::Off) };
}

fn seam_split() -> SeamSplit {
    SEAM_SPLIT
        .try_with(std::cell::Cell::get)
        .unwrap_or(SeamSplit::Off)
}

/// `run` with the split state `state`, put back as it was afterwards; the state `run` left.
fn with_seam_split<T>(state: SeamSplit, run: impl FnOnce() -> T) -> (T, SeamSplit) {
    let was = SEAM_SPLIT
        .try_with(|c| c.replace(state))
        .unwrap_or(SeamSplit::Off);
    let made = run();
    let left = SEAM_SPLIT
        .try_with(|c| c.replace(was))
        .unwrap_or(SeamSplit::Off);
    (made, left)
}

/// (not upstream, #32426) Whether this thread's blends trim an open concave round by the rim
/// beside its end wall ([`FilletSession::set_end_rim_trim`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EndRims {
    /// Outside [`then_at_end_rims`]: no.
    Off,
    /// No, on the first try; `true` once a session's rail left its face across such a rim
    /// ([`FilletSession::passed_end_rim`]).
    Watching(bool),
    /// Yes: the second try.
    Trimmed,
}

thread_local! {
    static END_RIMS: std::cell::Cell<EndRims> = const { std::cell::Cell::new(EndRims::Off) };
}

/// `run` as it is without the end-rim trim; only where all of it is refused, and a rail left
/// its face across a rim beside an end wall, `run` again with the trim. Where that does not
/// build either, the first refusal stands. So the trim changes no blend that builds without it:
/// a caller with ways of its own past a blend's refusal runs them all inside this, since inside
/// it a blend refused is refused at once, and tries no trim itself. `stops`: whether an error is
/// no refusal but the end of the work (a cancellation).
///
/// # Errors
/// `run`'s.
pub fn then_at_end_rims<T, E>(
    run: impl Fn() -> std::result::Result<T, E>,
    stops: impl Fn(&E) -> bool,
) -> std::result::Result<T, E> {
    struct Restore(EndRims);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            let _ = END_RIMS.try_with(|c| c.set(before));
        }
    }
    if END_RIMS.with(std::cell::Cell::get) != EndRims::Off || in_a_last_try() {
        return run();
    }
    let _restore = Restore(EndRims::Off);
    END_RIMS.with(|c| c.set(EndRims::Watching(false)));
    let refused = match run() {
        Err(e) if !stops(&e) => e,
        done => return done,
    };
    if END_RIMS.with(std::cell::Cell::get) != EndRims::Watching(true) {
        return Err(refused);
    }
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    END_RIMS.with(|c| c.set(EndRims::Trimmed));
    match run() {
        Err(e) if !stops(&e) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
        done => done,
    }
}

/// Whether `e` ends a blend's work rather than refusing it.
const fn ends_the_work(e: &Error) -> bool {
    matches!(
        e,
        Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
    )
}

/// Whether this is the second try of [`then_at_end_rims`] or of [`or_differenced_otherwise`]: a
/// blend's other second tries are not made inside either, so that no two of them multiply.
fn in_a_last_try() -> bool {
    trimming_at_end_rims() || crate::session::is_differenced_otherwise()
}

/// Whether this is the second try of [`then_at_end_rims`].
fn trimming_at_end_rims() -> bool {
    END_RIMS
        .try_with(std::cell::Cell::get)
        .is_ok_and(|state| state == EndRims::Trimmed)
}

/// Which try at a blend this thread is in ([`or_with_trace_ends_closed`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TraceTry {
    /// None yet: outside the blend.
    Outside,
    /// The first: a trace that stops just short of its boundary end point is left so.
    First,
    /// The first, where a trace was left short.
    LeftShort,
    /// The second: such a trace is closed onto its end point.
    Closed,
}

thread_local! {
    static TRACE_TRY: std::cell::Cell<TraceTry> = const { std::cell::Cell::new(TraceTry::Outside) };
}

/// `run` with the kernel's traces ending as the try this thread is in asks, and noted in it
/// where one was left short.
fn as_this_try_asks<T>(k: &mut Kernel, run: impl FnOnce(&mut Kernel) -> T) -> T {
    let (made, left_short) = k.with_trace_ends_closed(trace_try() == TraceTry::Closed, run);
    if left_short && trace_try() == TraceTry::First {
        let _ = TRACE_TRY.try_with(|c| c.set(TraceTry::LeftShort));
    }
    made
}

fn trace_try() -> TraceTry {
    TRACE_TRY
        .try_with(std::cell::Cell::get)
        .unwrap_or(TraceTry::Outside)
}

/// `run` in the try `state`, the state before put back after it; the state `run` left.
fn in_trace_try<T>(state: TraceTry, run: impl FnOnce() -> T) -> (T, TraceTry) {
    let was = TRACE_TRY
        .try_with(|c| c.replace(state))
        .unwrap_or(TraceTry::Outside);
    let made = run();
    let left = TRACE_TRY
        .try_with(|c| c.replace(was))
        .unwrap_or(TraceTry::Outside);
    (made, left)
}

/// (not upstream, tangency-labs/solidcraft#36057) `run`, a whole blend with all it tries; where it
/// is refused and one of its traces was left just short of the boundary point it was to end on,
/// once more with such a trace closed onto it ([`Kernel::with_trace_ends_closed`]). Rounds beside
/// a chamfer on a drafted tray meet in such traces, and left short they do not close the solid.
/// Closed, a round that builds without gets edges up to 5e-4 mm away, which a later Shell can fail
/// on, so only a refused blend comes to it. The same holds for the larger tolerance the corners
/// a blend makes take to cover their own distance to their faces and edges (#33644): the second
/// try gives it to every corner, the first only to those of a blend that ends past the start of
/// a foot round. The second try's result passes the checks every blend's does, and where it does
/// not build the first refusal stands. A blend inside a blend is part of its try.
fn or_with_trace_ends_closed<T>(run: impl Fn() -> Result<T>) -> Result<T> {
    if trace_try() != TraceTry::Outside || in_a_last_try() {
        return run();
    }
    let refused = match in_trace_try(TraceTry::First, &run) {
        (Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)), _) => {
            return Err(e)
        }
        (Err(e), TraceTry::LeftShort) => e,
        (made, _) => return made,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let again = in_trace_try(TraceTry::Closed, || {
        crate::attempts::run("ops.blend.trace_ends_closed", &run)
    });
    match again.0 {
        Ok(made) => Ok(made),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

/// Whether this thread's sessions may roll a round past the end of the wall beside it
/// ([`FilletSession::withhold_rolls_past_walls`], [`or_refused_at_the_wall`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WallRolls {
    /// Outside [`or_refused_at_the_wall`]: they may.
    Outside,
    /// The first try: they may; `true` once one has.
    Watching(bool),
    /// The second try: none may.
    Withheld,
}

thread_local! {
    static WALL_ROLLS: std::cell::Cell<WallRolls> =
        const { std::cell::Cell::new(WallRolls::Outside) };
}

fn wall_rolls() -> WallRolls {
    WALL_ROLLS
        .try_with(std::cell::Cell::get)
        .unwrap_or(WallRolls::Outside)
}

/// Notes that a session of this try rolled a round past the end of its wall.
fn note_wall_roll() {
    if wall_rolls() == WallRolls::Watching(false) {
        let _ = WALL_ROLLS.try_with(|c| c.set(WallRolls::Watching(true)));
    }
}

/// `run` with the state `state`, put back as it was afterwards; the state `run` left.
fn with_wall_rolls<T>(state: WallRolls, run: impl FnOnce() -> T) -> (T, WallRolls) {
    let was = WALL_ROLLS
        .try_with(|c| c.replace(state))
        .unwrap_or(WallRolls::Outside);
    let made = run();
    let left = WALL_ROLLS
        .try_with(|c| c.replace(was))
        .unwrap_or(WallRolls::Outside);
    (made, left)
}

/// (SolidCraft #37515) `run`, a whole blend; where it fails after a round rolled past the end
/// of its wall, `run` again with none doing so, and that result: a blend the roll cannot build
/// is refused as it is without the roll, as too large with the size that fits where that is why.
/// A later step than the roll's own proposal can fail (the corners' edges, the trim, the last
/// check), and the refusal is only known by building without the roll, so the whole blend is run
/// again: one blend more for such a failure, none otherwise. A blend inside a blend is part of
/// its try.
fn or_refused_at_the_wall<T>(run: impl Fn() -> Result<T>) -> Result<T> {
    if wall_rolls() != WallRolls::Outside || in_a_last_try() {
        return run();
    }
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    match with_wall_rolls(WallRolls::Watching(false), &run) {
        (Err(e), WallRolls::Watching(true))
            if !matches!(
                e,
                Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
            ) =>
        {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            with_wall_rolls(WallRolls::Withheld, || {
                crate::attempts::run("ops.blend.without_wall_rolls", &run)
            })
            .0
        }
        (made, _) => made,
    }
}

/// Which try at a blend this thread is in ([`or_at_a_looser_tolerance`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToleranceTry {
    /// None yet: outside the blend.
    Outside,
    /// The first, at the tolerance worked out from the edges.
    First(ShortPiece),
    /// The second after a [`ShortPiece`], at the tolerance that tells the piece from none.
    Finer,
    /// The first once more, where the finer try does not build either: a pass that leaves a
    /// short piece out stands.
    AsItIs,
    /// The last, at [`LOOSER`] times the first's.
    Looser,
}

/// Whether a contact line of the blend's passes so far runs past a corner by a piece too short for
/// their tolerance (`solidcore::blend::short_piece`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortPiece {
    /// None does.
    None,
    /// One does.
    Met,
    /// One does, and a pass built without it, which refuses the blend for the next try: the
    /// piece's two ends are one vertex, further off the edges that meet there than
    /// [`no_piece`], and the outline of the face can run across itself.
    LeftOut,
}

/// How much looser the last try of [`or_at_a_looser_tolerance`] is: the factor the first
/// already has over how accurately the edges are known (`TOL_FACTOR`), once more. The edges and
/// vertices it leaves stay some 16 times the body's tolerance, far inside the check's bound on
/// them (1000 times).
const LOOSER: f64 = 4.0;

thread_local! {
    static TOLERANCE_TRY: std::cell::Cell<ToleranceTry> =
        const { std::cell::Cell::new(ToleranceTry::Outside) };
}

fn tolerance_try() -> ToleranceTry {
    TOLERANCE_TRY
        .try_with(std::cell::Cell::get)
        .unwrap_or(ToleranceTry::First(ShortPiece::None))
}

/// Notes `found` in the first try a pass is in.
fn note_short_piece(found: ShortPiece) {
    let _ = TOLERANCE_TRY.try_with(|c| c.set(ToleranceTry::First(found)));
}

/// Whether this thread is in a blend's looser try, which builds as the releases up to 0.70.0 did:
/// trims that miss each other at a vertex meet at its UV point, whatever that raises
/// (tangency-labs/solidcraft#38397). Some blends the first try refuses build only so: a pocket 80 m
/// long, where the rounds of a corner miss each other by more than the tolerance.
pub(crate) fn in_looser_try() -> bool {
    tolerance_try() == ToleranceTry::Looser
}

/// `run` in the try `state`, the state before put back after it.
fn in_tolerance_try<T>(state: ToleranceTry, run: impl FnOnce() -> T) -> T {
    let was = TOLERANCE_TRY.try_with(|c| c.replace(state));
    let made = run();
    if let Ok(was) = was {
        let _ = TOLERANCE_TRY.try_with(|c| c.set(was));
    }
    made
}

/// Whether `e` is how a blend is refused whose pieces miss each other at a corner: the corner's
/// edges are not made, or the body they leave is not closed or not valid.
fn apart_at_a_corner(e: &Error) -> bool {
    matches!(
        e,
        Error::BlendFailed {
            class: solidcore::error::ErrorKind::CornerEdgesNotComputed,
            ..
        } | Error::NotSolid
            | Error::NotSolidBecause(
                crate::SolidTest::PointersInvalid | crate::SolidTest::Invalid,
                _
            )
    )
}

/// (not upstream, tangency-labs/solidcraft#36577) `run`, a whole blend; where it is refused
/// because its pieces miss each other at a corner ([`apart_at_a_corner`]), once more with its
/// blends approximated to [`LOOSER`] times the tolerance. Two edges of a body meet to within
/// their own tolerances only, and their blends' ends miss each other by several times that: on
/// the rim of a thickened loft split along its sides, by 8.3e-5 mm where 7.4e-5 mm is allowed.
/// Only a refused blend comes to it, its result passes the checks every blend's does, and where
/// it does not build the first refusal stands. A blend inside a blend is part of its try.
///
/// A failure after a round rolled past the end of its wall is refused as without that roll, both
/// tries included ([`or_refused_at_the_wall`]).
fn or_at_a_looser_tolerance<T>(run: impl Fn() -> Result<T>) -> Result<T> {
    or_refused_at_the_wall(|| tight_then_looser(&run))
}

/// The tries of [`or_at_a_looser_tolerance`], and between them, where a contact line of the first
/// runs past a corner by a piece too short for its tolerance ([`ShortPiece`]) and it is refused or
/// leaves the piece out, one at the tolerance that tells the piece from none (`solidcore::blend::short_piece`,
/// tangency-labs/solidcraft#41706). Where that does not build, what the first makes stands, the
/// piece left out.
///
/// The finer tolerance is known before the blend, but can't be all it is worked at: it holds for the
/// whole body, and what else is picked with the edge that passes the corner (a boss's foot, an edge
/// it meets there) may build at the body's own tolerance only.
fn tight_then_looser<T>(run: impl Fn() -> Result<T>) -> Result<T> {
    if tolerance_try() != ToleranceTry::Outside || in_a_last_try() {
        return run();
    }
    let (first, state) = in_tolerance_try(ToleranceTry::First(ShortPiece::None), || {
        (run(), tolerance_try())
    });
    let mut refused = match first {
        Err(e) if !ends_the_work(&e) => e,
        other => return other,
    };
    let left_out = state == ToleranceTry::First(ShortPiece::LeftOut);
    // a blend that runs into material is refused as that: its caller has a last try of its own
    // for it (`BlendOptions::square_wall_runs`)
    let into_material = matches!(
        refused,
        Error::TooLarge {
            why: Some(RoomReason::RunsIntoMaterial),
            ..
        }
    );
    let met = left_out || (state == ToleranceTry::First(ShortPiece::Met) && !into_material);
    for (try_, name) in [
        (ToleranceTry::Finer, "ops.blend.finer_tolerance"),
        (ToleranceTry::AsItIs, "ops.blend.as_it_is"),
        (ToleranceTry::Looser, "ops.blend.looser_tolerance"),
    ] {
        let asked = match try_ {
            ToleranceTry::Finer => met,
            ToleranceTry::AsItIs => left_out,
            _ => apart_at_a_corner(&refused),
        };
        if !asked {
            continue;
        }
        let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
        match in_tolerance_try(try_, || crate::attempts::run(name, &run)) {
            // what the first try refuses with, once it is run as it is
            Err(e) if try_ == ToleranceTry::AsItIs && !ends_the_work(&e) => refused = e,
            Err(e) if !ends_the_work(&e) => {
                crate::session::note_back(note);
                crate::session::failure_back(failed);
            }
            other => return other,
        }
    }
    Err(refused)
}

/// [`blend_impl`], `in_turn` saying whether it builds a turn of [`crossing_in_turns`]. Every
/// route of [`blend_routes`] runs first as it does without the split; only where they all
/// refuse and a session saw a round whose contact may cross a seam does the blend run again
/// with the split as the last thing tried. Where that does not build either, the first
/// refusal stands. All of it once more with a seam left where it is, where the blend is refused
/// with that seam moved ([`or_with_seams_left`]), and the whole of that may be tried once more
/// at a looser tolerance ([`or_at_a_looser_tolerance`]).
///
/// All of that runs with a cylinder's seam that lies inside the blend's band left where it is, as
/// every release has built it. Where it is refused and there was such a seam, all of it runs once
/// more with the seam taken off the chain ([`with_band_seams`], #34107). Refused both times: the
/// first refusal, or of two size refusals the one whose largest fit is larger. Refused still, and
/// beside a ball whose poles can lie farther off: all of it once more on the ball placed so
/// ([`or_with_poles_off`]).
#[allow(clippy::too_many_arguments)]
fn blend_impl_in(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
    in_turn: InTurn,
) -> Result<Blended> {
    let every_way = |body: &Body, order: Option<&crate::Order>, sizes: &[f64]| {
        let run = || {
            blend_routes(
                body, order, kind, edges, sizes, edge_turns, setbacks, corners, options, in_turn,
            )
        };
        if band_seams_asked() {
            return or_split_at_crossings(body, run);
        }
        match with_band_seams(false, || or_split_at_crossings(body, run)) {
            (Err(refused), true) if !stops(&refused) => {
                match with_band_seams(true, || or_split_at_crossings(body, run)).0 {
                    Err(e) if !stops(&e) => Err(larger_fit(refused, e)),
                    made => made,
                }
            }
            (made, _) => made,
        }
    };
    if band_seams_asked() {
        return every_way(body, order, sizes);
    }
    let asked = SecondRun::Edges(body, edges, picked_ends(body, edges));
    let builds = |size| builds_at(body, order, sizes, size, every_way);
    or_with_poles_off(&asked, builds, || every_way(body, order, sizes))
}

/// Whether `e` ends a blend at once: no other way is tried after it.
fn stops(e: &Error) -> bool {
    matches!(
        e,
        Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
    )
}

/// What `run` makes, and where it is refused beside a ball whose poles can lie farther off the
/// blend's chain, what it makes on the ball placed so ([`with_poles_off`]): a ball's pole is only
/// its parameterisation, and refuses a blend at any size past it. Refused both times: the first
/// refusal, or of two size refusals the second where its largest fit is larger and `builds` says
/// that a blend of that size builds on the ball placed so (or the first names no size). The fit a
/// session names is an estimate: in place of the smaller one that does build, one that does not
/// would leave the refusal with no size to name.
///
/// The second run blends only the body the first was asked for (`asked`), and a refusal is
/// returned with its own note, code and words.
fn or_with_poles_off<T>(
    asked: &SecondRun,
    builds: impl Fn(f64) -> Result<bool>,
    run: impl Fn() -> Result<T>,
) -> Result<T> {
    if poles_asked() {
        return run();
    }
    let (first, pole) = watching_poles(&run);
    let refused = match first {
        Err(refused) if pole && !stops(&refused) => refused,
        made => return made,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let again = || with_poles_off(run);
    let made = match *asked {
        SecondRun::Body(body, edits) => crate::body::expecting_unchanged(body, edits, again),
        SecondRun::Edges(body, edges, ref ends) => {
            if picked_ends(body, edges) != *ends {
                return Err(Error::ChangedMeanwhile);
            }
            again()
        }
    };
    match made {
        Err(e) if !stops(&e) => {
            let second = (crate::session::note(), crate::session::failed_so_far());
            let more = match (&refused, &e) {
                (Error::TooLarge { size: a, .. }, Error::TooLarge { size: b, .. }) if b > a => {
                    *a <= 0.0 || with_poles_off(|| builds(*b))?
                }
                _ => false,
            };
            let (stands, (note, failed)) = if more {
                (e, second)
            } else {
                (refused, (note, failed))
            };
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(stands)
        }
        made => made,
    }
}

/// Whether `build` builds with `size` in place of each of `sizes`, on a copy of `body`: asked
/// only of sizes that are all one and larger than `size`, and not for a size that is itself only
/// tried ([`with_estimated_sizes`]).
///
/// # Errors
/// A cancellation, or the fuel run out.
fn builds_at<T>(
    body: &Body,
    order: Option<&crate::Order>,
    sizes: &[f64],
    size: f64,
    build: impl Fn(&Body, Option<&crate::Order>, &[f64]) -> Result<T>,
) -> Result<bool> {
    let smaller = sizes
        .first()
        .is_some_and(|s| size > 0.0 && size < *s && sizes.iter().all(|x| x == s));
    if !smaller || estimated_sizes() {
        return Ok(false);
    }
    let copied = match order {
        Some(o) => body.copy_with_order(o).map(|(c, m)| (c, Some(m))),
        None => body.copy().map(|c| (c, None)),
    };
    let Ok((copy, mapped)) = copied else {
        return Ok(false);
    };
    let each = vec![size; sizes.len()];
    let mut tried = crate::attempts::begin("ops.blend.pole_fit_verify");
    tried.note("size", &size);
    let made = with_estimated_sizes(|| {
        not_noting_narrow_rims(|| build(&copy, mapped.as_ref(), &each).map(|_| ()))
    });
    tried.end(&made);
    match made {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        made => Ok(made.is_ok()),
    }
}

/// What a second run of a blend must find as the first did ([`or_with_poles_off`]).
enum SecondRun<'a> {
    /// The body, and how many times it had been open to change: a refused run leaves that count.
    Body(&'a Body, u64),
    /// The body's picked edges, for a blend whose refused run doesn't leave the count (a round
    /// fires rays at the body): each still the edge it was ([`picked_ends`]).
    Edges(&'a Body, &'a [usize], PickedEnds),
}

/// The numbers of a body's faces and edges, and each picked edge with the points it ends at.
type PickedEnds = (usize, usize, Vec<Option<(EdgeId, [Option<[f64; 3]>; 2])>>);

/// Which edges the indices `edges` name in `body`'s list as it is now: another call that changes
/// the body can leave an index on another edge.
fn picked_ends(body: &Body, edges: &[usize]) -> PickedEnds {
    let b = body.lock();
    let at = |v: solidcore::Result<Option<VertexId>>| {
        let p = b.vertex(v.ok()??).ok()?.point;
        Some([p.x, p.y, p.z])
    };
    let picks = edges.iter().map(|&i| {
        let e = *b.edge_list().get(i)?;
        Some((
            e,
            [at(edge::start_vertex(&b, e)), at(edge::end_vertex(&b, e))],
        ))
    });
    (b.face_list().len(), b.edge_list().len(), picks.collect())
}

/// What `run` ([`blend_routes`]) makes, and where it is refused and a session saw a round whose
/// contact may cross a seam, what it makes with the split ([`blend_impl_in`]); all of it perhaps
/// once more with a seam left where it is ([`or_with_seams_left`]), and the whole of that at a
/// looser tolerance ([`or_at_a_looser_tolerance`]).
fn or_split_at_crossings(body: &Body, run: impl Fn() -> Result<Blended>) -> Result<Blended> {
    or_at_a_looser_tolerance(|| {
        if seam_split() != SeamSplit::Off {
            return run();
        }
        or_with_seams_left(body, || {
            match with_seam_split(SeamSplit::Watching(false), &run) {
                (Err(refused), SeamSplit::Watching(true))
                    if !matches!(
                        refused,
                        Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
                    ) =>
                {
                    match with_seam_split(SeamSplit::Armed, &run).0 {
                        Ok(made) => Ok(made),
                        Err(
                            e @ (Error::Cancelled
                            | Error::OutOfFuel { .. }
                            | Error::ChangedMeanwhile),
                        ) => Err(e),
                        Err(_) => Err(refused),
                    }
                }
                (made, _) => made,
            }
        })
    })
}

/// Whether any vertex of the picked edges has three or more incident edges, all of which are
/// picked. Only such a corner differs between `ChamferCorner::Mitre` and `ChamferCorner::Facet`.
fn has_all_picked_corner(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Result<bool> {
    read_body("has_all_picked_corner", body, |_, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            if let Some(&e) = edge_order.get(i) {
                if b.edge_list().contains(&e) {
                    picked.push(e);
                }
            }
        }
        let mut seen_vertices = Vec::new();
        for &e in &picked {
            for v in edge::vertices(b, e, None)?.into_iter().flatten() {
                if seen_vertices.contains(&v) {
                    continue;
                }
                seen_vertices.push(v);
                let incident = vertex::edges(b, v, None)?;
                if incident.len() >= 3 && incident.iter().all(|inc| picked.contains(inc)) {
                    return Ok(Ok::<_, Error>(true));
                }
            }
        }
        Ok(Ok(false))
    })?
}

/// The routes of [`blend_impl_in`], without the split's last try.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn blend_routes(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
    in_turn: InTurn,
) -> Result<Blended> {
    let turn = options.turn;
    let one_size = sizes.len() == 1;
    // an index repeated is refused here, before any early construction (the threaded rim's
    // cone, the turns) that does not go through `each_once`
    if edges.is_empty()
        || index_repeated(edges)
        || !(one_size || sizes.len() == edges.len())
        || !(edge_turns.is_empty() || edge_turns.len() == edges.len())
        || !sizes.iter().all(|&s| size_ok(s))
        || !setbacks.iter().all(|s| size_ok(s.distance))
        || (any_swept(turn, edge_turns) && kind != Blend::Round)
        || (options.chamfer_corner == ChamferCorner::Facet && kind != Blend::Chamfer)
    {
        return Err(Error::Argument);
    }
    if kind == Blend::Chamfer && !setbacks.is_empty() {
        return Err(Error::Unsupported(
            "a chamfer's corners are bevelled: they take no setback",
        ));
    }
    let mut options = options;
    if kind == Blend::Chamfer
        && options.chamfer_corner == ChamferCorner::Facet
        && !has_all_picked_corner(body, order, edges)?
    {
        options.chamfer_corner = ChamferCorner::Mitre;
    }
    let each: Vec<f64> = (0..edges.len())
        .map(|i| {
            sizes
                .get(if one_size { 0 } else { i })
                .copied()
                .unwrap_or(0.0)
        })
        .collect();
    // where picks by place end, for the last try below to know them again
    let picked_ends = if order.is_none() && in_turn == InTurn::No && edges.len() >= 2 {
        taken_whole::picked_ends(body, edges).ok().flatten()
    } else {
        None
    };
    // A band overlap on a planar wall can be a dependency, rather than a lack of room:
    // the smaller round rolls on the larger one. Decide this before tracing both on the
    // original wall; a hole crossing a rail must not be needed to trigger overflow-first.
    if in_turn == InTurn::No
        && kind == Blend::Round
        && edges.len() == 2
        && each.first() != each.last()
        && edge_turns.is_empty()
        && corners == Corners::Filled
        && setbacks.is_empty()
        && !any_swept(turn, edge_turns)
    {
        let asked = Asked {
            order,
            edges,
            each: &each,
            edge_turns,
        };
        if let Some(made) = crate::attempts::run_opt("ops.blend.rolling_wall_rounds", || {
            rolling_wall_rounds(body, asked, options)
        })? {
            return Ok(made);
        }
    }
    if in_turn == InTurn::No
        && corners == Corners::Filled
        && setbacks.is_empty()
        && matches!(kind, Blend::Round | Blend::Chamfer)
        && !any_swept(turn, edge_turns)
    {
        let asked = Asked {
            order,
            edges,
            each: &each,
            edge_turns,
        };
        match crate::attempts::run_opt("ops.blend.step_ends", || {
            step_ends_on_original(body, asked, kind, options)
        }) {
            Ok(Some(made)) => return Ok(made),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e)
            }
            Ok(None) | Err(_) => {}
        }
    }
    // (#24060) chamfers whose convex and concave edges meet tangentially, folding back: the
    // convex edges first, then the concave ones on what they left
    if kind == Blend::Chamfer && in_turn == InTurn::No && corners == Corners::Filled {
        let asked = Asked {
            order,
            edges,
            each: &each,
            edge_turns,
        };
        if let Some(made) = crate::attempts::run_opt("ops.blend.turned_over_in_turns", || {
            turned_over_in_turns(body, asked, options)
        })? {
            return Ok(made);
        }
        // (not upstream, #12993) an equal chamfer of a bore's rim (or a boss's) that a modelled
        // thread's groove crosses, an event of the geometry ([`rim_cone::chamfer_by_cone`]: the
        // kernel's plan). The executives refuse every such rim, where the flat face narrows to
        // a point beside the groove, so there the chamfer is the cut by its cone and nothing
        // else is tried; on any other edge the plan does not apply and the blend goes on as
        // before
        if let Some(made) = crate::attempts::run_opt("ops.blend.chamfer_by_cone", || {
            rim_cone::chamfer_by_cone(body, order, edges, &each, options.contract, options.judge)
        })? {
            return Ok(Blended {
                dropped: vec![false; edges.len()],
                holes: Vec::new(),
                made,
            });
        }
        // (not upstream) an equal chamfer of a ball's flat face's whole rim by that face's
        // radius, which takes the face to a point: the executives refuse it at its corner (the
        // offsets meet in that one point), so there the chamfer is the cut by its cone with its
        // apex at the face's centre ([`apex_cone::chamfer_to_apex`]); on any other edges the
        // plan does not apply and the blend goes on as before
        if let [d, rest @ ..] = each.as_slice() {
            if rest.iter().all(|x| x == d) {
                if let Some(made) = apex_cone::chamfer_to_apex(
                    body,
                    order,
                    edges,
                    apex_cone::Sizes::Equal(*d),
                    options.contract,
                    options.judge,
                )? {
                    return Ok(Blended {
                        dropped: vec![false; edges.len()],
                        holes: Vec::new(),
                        made,
                    });
                }
                match crate::attempts::run_opt("ops.blend.through_bore", || {
                    bore_cone::chamfer_through_bore(
                        body,
                        order,
                        edges,
                        bore_cone::Sizes::Equal(*d),
                        options.contract,
                    )
                }) {
                    Ok(Some(made)) => {
                        return Ok(Blended {
                            dropped: vec![false; edges.len()],
                            holes: Vec::new(),
                            made,
                        });
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => {
                        return Err(e);
                    }
                    Ok(None) | Err(_) => {}
                }
            }
        }
    }
    // (#26813) rounds whose chain passes a vertex where two plane faces only touch: the round
    // between those faces first, then the chain on what it left
    if kind == Blend::Round
        && in_turn == InTurn::No
        && corners == Corners::Filled
        && setbacks.is_empty()
        && !any_swept(turn, edge_turns)
    {
        let asked = Asked {
            order,
            edges,
            each: &each,
            edge_turns,
        };
        // (not upstream) a tangent chain of lines and arcs round a plane cap first, its rounds
        // put together in closed form ([`exact_round::chain`]); any other round goes on as
        // before, the body untouched
        let one_radius = each
            .first()
            .filter(|first| each.iter().all(|s| s.to_bits() == first.to_bits()));
        if let (true, Some(&radius)) = (edge_turns.is_empty(), one_radius) {
            if let Some(made) = crate::attempts::run_opt("ops.blend.exact_chain", || {
                exact_round::chain::try_chain(
                    body,
                    order,
                    edges,
                    radius,
                    options.contract,
                    options.judge,
                )
            })? {
                return Ok(Blended {
                    dropped: vec![false; edges.len()],
                    holes: Vec::new(),
                    made,
                });
            }
        }
        if let Some(made) = crate::attempts::run_opt("ops.blend.touching_faces_first", || {
            touching_faces_first(body, asked, options)
        })? {
            return Ok(made);
        }
        // (not upstream) a convex rim that touches the foot of a wall on its face and runs on past
        // it, both rounded: the rims first, then the foot on what they left
        if let Some(made) = crate::attempts::run_opt("ops.blend.rims_before_feet", || {
            rims_before_feet(body, asked, options)
        })? {
            return Ok(made);
        }
        // (not upstream, #29160) a constant round whose edges run tangentially into the foot of
        // a taller wall, the contact line still under the wall past the edge that touches it,
        // an event of the geometry ([`wall_carried_down::blend_ending_under_a_wall`]: the
        // kernel's plan). The executives refuse every such round, where the next edge's contact
        // line runs into the wall's material, so there the round is kept at its radius and
        // trimmed by the wall carried down, the touch points built with their tangent ends on
        // local models, and nothing else is tried; on any other edges the plan does not apply
        // and the blend goes on as before
        if let Some(made) = crate::attempts::run_opt("ops.blend.round_ending_under_a_wall", || {
            wall_carried_down::blend_ending_under_a_wall(
                body,
                asked,
                Blend::Round,
                options,
                wall_carried_down::When::First,
            )
        })? {
            return Ok(made);
        }
        // (not upstream) constant rounds of two chains that meet at a vertex where their
        // corner's ball rests on a face beyond the vertex's own, past a smooth joint of the
        // side both roll on, an event of the geometry
        // ([`joint_corner::rounds_meeting_past_a_joint`]: the kernel's plan). The executives
        // pair the round pieces that meet at the vertex, which are not the ones that cross
        // there, so each chain is rounded alone and the two results are intersected, and
        // nothing else is tried; on any other edges the plan does not apply and the blend
        // goes on as before
        if let Some(made) = crate::attempts::run_opt("ops.blend.rounds_past_a_joint", || {
            joint_corner::rounds_meeting_past_a_joint(body, asked, options)
        })? {
            return Ok(made);
        }
        // (not upstream, #40562) rounds of one radius where one rolls right across a flat strip
        // whose own short edge is rounded too, an event of the geometry
        // ([`strip_under_round::rounds_without_strips`]: the kernel's plan). The executives have
        // no corner there, so the strip is taken out first and the rounds are built on that, and
        // nothing else is tried; on any other edges the plan does not apply and the blend goes
        // on as before
        if let Some(made) = crate::attempts::run_opt("ops.blend.rounds_without_strips", || {
            strip_under_round::rounds_without_strips(body, asked, options)
        })? {
            return Ok(made);
        }
    }
    // (not upstream) an equal chamfer or single inside round ending on a narrow flat face
    // that turns into a curved one: the executives would cap it with a wall in that face's
    // plane, so it is carried on past the face first ([`blend_running_out`])
    let mitred_chamfer = kind == Blend::Chamfer && options.chamfer_corner == ChamferCorner::Mitre;
    let single_round = kind == Blend::Round
        && edges.len() == 1
        && corners == Corners::Filled
        && !any_swept(turn, edge_turns);
    if (mitred_chamfer || single_round) && in_turn == InTurn::No && setbacks.is_empty() {
        match crate::attempts::run_opt("ops.blend.running_out_narrow", || {
            let which = RunOutPlan::PastNarrowEnds;
            let planned = planned_run_out(body, order, kind, edges, &each, which);
            run_out_if_planned(planned, |plan| {
                build_run_out(body, plan, kind, options.contract, options.judge, which)
            })
        }) {
            Ok(Some(made)) => {
                return Ok(made);
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            // The single round is decided by the seam crossing. Once selected,
            // its build or contract failure is the answer. Where the build gives nothing at all
            // (a hole or a boss in the band can leave no piece of it), there is no failure to
            // tell, and the executives go on: their refusal says what is in the way.
            Err(e) if single_round && !matches!(e, Error::Empty) => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    // (not upstream) a lone chamfer wider than a face beside its edge whose far edge is concave
    // (a low step's top edge), asked to keep edges: it runs from its distance on the wider face
    // to that far edge, before the executives carry the narrow face on under it (#27668's
    // shelf, which a chamfer rolled past keeps); a straight edge's only: a rim's chamfer is the
    // executives' where they build it, and planned past its narrow side only once they refuse
    if kind == Blend::Chamfer
        && edges.len() == 1
        && options.edge_overflow.keeps_edges()
        && in_turn == InTurn::No
        && setbacks.is_empty()
        && corners == Corners::Filled
    {
        match crate::attempts::run_opt("ops.blend.chamfer_keeping_far_edge", || {
            blend_running_out(
                body,
                order,
                kind,
                edges,
                &each,
                options.contract,
                options.judge,
                RunOutPlan::PastNarrowSide {
                    keep_edges: true,
                    rims: false,
                },
            )
        }) {
            Ok(Some(made)) => {
                EDGES_KEPT.with(|n| n.set(n.get().wrapping_add(1)));
                FAR_EDGES_KEPT.with(|n| n.set(n.get().wrapping_add(1)));
                return Ok(made);
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e)
            }
            Ok(None) | Err(_) => {}
        }
    }
    // (not upstream) a convex chain of straight edges between flat faces whose mitred bands
    // swallow a short edge of it: the corners of a chain do not build the neighbours' bands
    // meeting across it, so the chain's prisms are cut together first ([`blend_running_out`])
    // (a swept turn is not a mitre: those rounds are the executives' to build or refuse)
    if matches!(kind, Blend::Chamfer | Blend::Round)
        && (kind != Blend::Chamfer || options.chamfer_corner == ChamferCorner::Mitre)
        && in_turn == InTurn::No
        && setbacks.is_empty()
        && corners == Corners::Filled
        && !any_swept(turn, edge_turns)
    {
        match crate::attempts::run_opt("ops.blend.running_out_swallowed", || {
            blend_running_out(
                body,
                order,
                kind,
                edges,
                &each,
                options.contract,
                options.judge,
                RunOutPlan::PastSwallowedEdges,
            )
        }) {
            Ok(Some(made)) => {
                return Ok(made);
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            Ok(None) | Err(_) => {}
        }
        // two rounds on the long edges of a narrow flat strip, wider than it, where what they take
        // off is known. Before the executives, which can build a strip between uneven corners
        // with one of the two edges left as it was and say nothing (tangency-labs/solidcraft#36478)
        if kind == Blend::Round {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            if let Some(blended) = blend_swallowed_strips(body, asked, kind, options)? {
                return Ok(blended);
            }
            if let Some(blended) = round_strips_without_splits(body, asked, options)? {
                return Ok(blended);
            }
        }
    }
    // (not upstream, tangency-labs/solidcraft#34350) a convex chamfer or round on open circular
    // end arc(s) of a rod where the blend reaches or runs past a flat cut at the arc ends: decided
    // from the input geometry before the session runs and built as a revolved run-out cutter.
    if matches!(kind, Blend::Chamfer | Blend::Round) && in_turn == InTurn::No && setbacks.is_empty()
    {
        match crate::attempts::run_opt("ops.blend.running_out_revolved", || {
            blend_revolved_running_out(
                body,
                order,
                kind,
                edges,
                &each,
                options.contract,
                options.judge,
            )
        }) {
            Ok(Some(made)) => {
                return Ok(Blended {
                    dropped: vec![false; edges.len()],
                    holes: Vec::new(),
                    made,
                });
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            Ok(None) | Err(_) => {}
        }
    }
    let mut crossing = Vec::new();
    // whether a session built an Auto turn other than as the Mitre: where none did, the blend
    // with Auto's turns mitred is the one already refused, and is not built again (T-5606)
    let auto_turn_asked = std::cell::Cell::new(false);
    // whether a session came to a Turn corner, the one corner whose making reads the turns
    // ([`FilletSession::met_a_turn`])
    let met_a_turn = std::cell::Cell::new(false);
    let unmapped_edge = std::cell::Cell::new(false);
    // whether a session refused the blend for taking polygon faces whole exactly at their
    // limit ([`taken_whole::at_limit_apart`])
    let limit = std::cell::Cell::new(PolygonLimit::default());
    // a corner no turn comes to is filled once for the mitre and for Auto's turns
    let kept = (kind == Blend::Round && any_mitre_first(turn, edge_turns)).then(keep_curved_fills);
    let first = crate::attempts::run("ops.blend.session", || {
        blend_session(
            body,
            order,
            kind,
            edges,
            &each,
            edge_turns,
            setbacks,
            corners,
            options,
            &mut crossing,
            &auto_turn_asked,
            &met_a_turn,
            &unmapped_edge,
            &limit,
        )
    });
    // (not upstream) a narrow strip's two long edges rounded with an end edge of it, which the
    // executives build only with a long edge left sharp: the long edges' rounds alone, where they
    // leave nothing of the end edge's own ([`strips_without_their_ends`])
    let first = match first {
        Err(refused @ Error::StripEdgeLeftSharp { .. })
            if kind == Blend::Round
                && in_turn == InTurn::No
                && edges.len() > 2
                && setbacks.is_empty()
                && corners == Corners::Filled
                && !any_swept(turn, edge_turns) =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            let note = crate::session::note();
            let code = crate::session::code_now();
            match crate::attempts::run_opt("ops.blend.strips_without_their_ends", || {
                strips_without_their_ends(body, asked, options)
            }) {
                Ok(Some(StripsAlone::Built(made))) => {
                    return Ok(Blended {
                        dropped: vec![false; edges.len()],
                        holes: Vec::new(),
                        made,
                    });
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e);
                }
                kept => {
                    crate::session::note_back(note);
                    crate::session::code_back(code);
                    match kept {
                        Ok(Some(StripsAlone::LeavesOf(at))) => Err(Error::StripEndLeftOver { at }),
                        _ => Err(refused),
                    }
                }
            }
        }
        other => other,
    };
    // MitreFirst: the blend with every turn mitred ([`pass_on`] reads it as the mitre); where
    // that does not build, for any reason but a cancel (a size too large included: a swept turn
    // can leave a round more room than the mitre does), Auto's turns on the untouched `body`.
    // Refused only where both are: with the mitre's refusal, or of two size refusals the one
    // whose largest fit is larger. The run-out below follows as for any refusal.
    // Where no session of the mitred blend came to a Turn corner, Auto's turns are the blend
    // already refused: the sessions read the turns at a Turn corner only, and nothing else
    // here tells Auto from the mitre, so Auto's sessions would run as the mitre's, stop where
    // they stopped, with the same refusal, crossings and Auto turns asked (none). Its refusal
    // stands as it is, not built again.
    let first = match first {
        Err(mitred)
            if kind == Blend::Round
                && any_mitre_first(turn, edge_turns)
                && met_a_turn.get()
                && !matches!(mitred, Error::Cancelled | Error::OutOfFuel { .. }) =>
        {
            let (auto, auto_edges) = mitre_first_as(turn, edge_turns, Turn::Auto);
            let mitre_crossing = std::mem::take(&mut crossing);
            let mitre_unmapped_edge = unmapped_edge.get();
            match crate::attempts::run("ops.blend.mitre_first_to_auto", || {
                blend_session(
                    body,
                    order,
                    kind,
                    edges,
                    &each,
                    &auto_edges,
                    setbacks,
                    corners,
                    BlendOptions {
                        turn: auto,
                        ..options
                    },
                    &mut crossing,
                    &auto_turn_asked,
                    &met_a_turn,
                    &unmapped_edge,
                    &limit,
                )
            }) {
                Ok(made) => Ok(made),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
                Err(swept) => {
                    crossing = mitre_crossing;
                    unmapped_edge.set(mitre_unmapped_edge);
                    Err(larger_fit(mitred, swept))
                }
            }
        }
        other => other,
    };
    drop(kept);
    let blended = match first {
        // Auto never refuses a blend the mitre builds: its swept turns are chosen per corner
        // ([`TurnChoice::Auto`]), each one the blend corner builds on its own, but a swept turn
        // can still leave a round no room beside another corner of it (a round shorter than its
        // radius between a swept turn and a mitre: its rail trimmed past the swept turn's
        // section). Where the blend with Auto's turns does not build, only Auto turns fall back
        // to Mitre on the untouched `body` (explicit Swept edges stay Swept); the retry's
        // refusal is the answer where that does not build either.
        Err(e)
            if any_auto(turn, edge_turns)
                && auto_turn_asked.get()
                && !matches!(e, Error::Cancelled | Error::OutOfFuel { .. }) =>
        {
            // Step down Auto -> Mitre from newest chronological group to oldest so a failing
            // later Auto corner never silently rewrites an untouched earlier Auto corner to Mitre
            // (at most 3 individual group steps before demoting all remaining Auto edges).
            let mut auto_groups: Vec<u32> = edge_turns
                .iter()
                .filter(|et| et.turn == Turn::Auto)
                .map(|et| et.group)
                .collect();
            auto_groups.sort_unstable();
            auto_groups.dedup();
            auto_groups.reverse();
            let mut cutoffs: Vec<Option<u32>> = Vec::new();
            for &g in auto_groups.iter().take(3) {
                if auto_groups.last().is_some_and(|&min_g| g > min_g) {
                    cutoffs.push(Some(g));
                }
            }
            cutoffs.push(None);
            let mut last = Err(e);
            for cutoff in cutoffs {
                let mitred = BlendOptions {
                    turn: if turn == Turn::Auto {
                        Turn::Mitre
                    } else {
                        turn
                    },
                    ..options
                };
                let mitred_edges: Vec<EdgeTurn> = edge_turns
                    .iter()
                    .map(|&et| EdgeTurn {
                        turn: if et.turn == Turn::Auto
                            && cutoff.is_none_or(|min_demoted| et.group >= min_demoted)
                        {
                            Turn::Mitre
                        } else {
                            et.turn
                        },
                        group: et.group,
                    })
                    .collect();
                crossing.clear();
                let mut tried = crate::attempts::begin("ops.blend.auto_to_mitre");
                tried.note("cutoff", &format_args!("{cutoff:?}"));
                let session = blend_session(
                    body,
                    order,
                    kind,
                    edges,
                    &each,
                    &mitred_edges,
                    setbacks,
                    corners,
                    mitred,
                    &mut crossing,
                    &std::cell::Cell::new(false),
                    &std::cell::Cell::new(false),
                    &unmapped_edge,
                    &limit,
                );
                tried.end(&session);
                match session {
                    ok @ Ok(_) => {
                        last = ok;
                        break;
                    }
                    err @ Err(Error::Cancelled | Error::OutOfFuel { .. }) => {
                        last = err;
                        break;
                    }
                    err @ Err(_) => {
                        last = err;
                    }
                }
            }
            last
        }
        other => other,
    };
    // the refusal of a round under a wall, where that construction does not build either
    let mut under_a_wall = None;
    let blended = match blended {
        // (not upstream, #29160) a round refused whose contact point is off its face past the
        // edge that touches a taller wall, though not under the wall's face at the touch point:
        // it may be under the face that carries that wall on, so the round is trimmed by the wall
        // carried down, as where that is certain ([`wall_carried_down::When`]). Before the
        // attempts below, which know nothing of that wall
        Err(refused)
            if kind == Blend::Round
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && !any_swept(turn, edge_turns)
                && !matches!(
                    refused,
                    Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
                ) =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            match crate::attempts::run_opt("ops.blend.round_off_its_face_at_a_wall", || {
                wall_carried_down::blend_ending_under_a_wall(
                    body,
                    asked,
                    Blend::Round,
                    options,
                    wall_carried_down::When::BlendRefused,
                )
            }) {
                Ok(Some(made)) => return Ok(made),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e)
                }
                Err(under) => {
                    crate::session::note_back(note);
                    crate::session::failure_back(failed);
                    under_a_wall = Some(under);
                    Err(refused)
                }
                Ok(None) => Err(refused),
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream, #27832) rounds refused for a vertex no corner kind builds, where their
        // chain passes a vertex at which its side wall has no height: the rounds either side
        // of the vertex in turns, each ending there on the face that stands in its way
        Err(refused @ Error::CornerUnsupported { .. })
            if kind == Blend::Round
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && !any_swept(turn, edge_turns) =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            match crate::attempts::run_opt("ops.blend.pinched_wall_in_turns", || {
                pinched_wall_in_turns(body, asked, options)
            }) {
                Ok(Some(made)) => return made,
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e);
                }
                // a vertex whose plan cannot be read: the kernel's refusal stands
                Ok(None) | Err(_) => Err(refused),
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream, tangency-labs/solidcraft#34666) a blend refused because its band would
        // break through into a void (a closed hollow inside the part): the blend on the part
        // with its voids filled, the voids cut again ([`past_voids::blend_past_voids`])
        Err(
            refused @ Error::TooLarge {
                why: Some(RoomReason::BreaksThrough),
                ..
            },
        ) if matches!(kind, Blend::Round | Blend::Chamfer)
            && in_turn == InTurn::No
            && corners == Corners::Filled
            && setbacks.is_empty()
            && edge_turns.is_empty()
            && !past_voids::voids_kept() =>
        {
            let note = crate::session::note();
            match past_voids::blend_past_voids(body, order, kind, edges, &each, options) {
                Ok(Some(made)) => {
                    return Ok(Blended {
                        dropped: vec![false; edges.len()],
                        holes: Vec::new(),
                        made,
                    });
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e)
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    // whether the blend beside a wall was refused with pieces of its edges left to join (#39360)
    let pieces_missed = std::cell::Cell::new(false);
    // (the second is the first given a size, #10843)
    let no_room = blended
        .as_ref()
        .is_err_and(|refused| refused.is_no_room() || refused.is_no_room_given_a_size());
    let blended = match blended {
        // (not upstream, tangency-labs/solidcore#3466) a convex blend refused because its
        // contact line on a flat face runs off it into a wall standing on that face, or because
        // the face narrows to a point where the wall's foot touches the edge: the blend on the
        // part without the wall's solid, the part's material within the wall carried on
        // through the face given back ([`round_into_wall::blend_into_walls`]).
        // A blend refused as having no room on that face is taken here too, but built only
        // where the kernel plans a wall that leaves none at any size: (T-7242) a wall leaning
        // over the face, or (tangency-labs/solidcraft#18424) a wall whose foot is left open,
        // ending on the picked edge where the face narrows to a point (the edge of the
        // narrowing face picked alone is refused so).
        // (#41081) A chamfer over a post is refused as past its faces with none of its edge kept,
        // where the post stands between its contact line and the edge: that is so of the part
        // with the post only. One too wide for the part itself has no wall planned.
        Err(refused)
            if matches!(kind, Blend::Round | Blend::Chamfer)
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && (refused.is_no_room()
                    || refused.is_no_room_given_a_size()
                    || matches!(
                        refused,
                        Error::FaceClosesToPoint { .. }
                            | Error::TooLarge {
                                why: Some(
                                    RoomReason::RunsIntoMaterial | RoomReason::OverflowKeepsNothing
                                ),
                                ..
                            }
                    )) =>
        {
            let note = crate::session::note();
            match round_into_wall::blend_into_walls(
                body,
                order,
                kind,
                edges,
                &each,
                options,
                no_room,
                round_into_wall::LastWalls::No,
                round_into_wall::Pieces::WhereSharp(&pieces_missed),
            ) {
                Ok(Some(round_into_wall::IntoWalls::Made(made))) => {
                    return Ok(Blended {
                        dropped: vec![false; edges.len()],
                        holes: Vec::new(),
                        made,
                    });
                }
                // a foot left open and the step not built at this size (one of its blends
                // too large, or none left of one built without the walls), or a picked edge
                // left sharp by the walls given back: too large, and no
                // size named (the kernel's refusal says no size fits, or estimates one for
                // the face without its narrowing)
                Ok(Some(round_into_wall::IntoWalls::TooLarge { at, why })) => {
                    crate::session::note_back(note);
                    Err(Error::TooLarge {
                        size: 0.0,
                        kind: if kind == Blend::Round {
                            FitKind::Radius
                        } else {
                            FitKind::Distance
                        },
                        at: Some(at),
                        face: None,
                        why,
                        builds: false,
                        below: None,
                    })
                }
                // a foot left open and a step of the construction failed (a sweep, a boolean,
                // the check of the body built): no refusal of the size, and not the kernel's
                // refusal of the blend without the step either, so the step's own error
                Ok(Some(round_into_wall::IntoWalls::Failed(e))) => {
                    crate::session::note_back(note);
                    Err(e)
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e);
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    // (not upstream) blends that take a polygon face nearly whole, a strip of it narrower than
    // the fit margin left, which the traced build failed to make: each blend alone, the bodies
    // intersected, which keeps the strip ([`taken_whole::at_limit_apart`]). Refusals are not
    // this: they say what to change. A failure that was only given a size (#10843) is: the
    // rounds of a block lower than their radius fail at its corners, and are built here. Its
    // reason says so ([`RoomReason::PastFacesNotBuilt`]), so a failure of a try that was given
    // up does not count for the refusal of another (#36093 review)
    let blended = match blended {
        Err(failed)
            if in_turn == InTurn::No
                && limit.get().near
                && matches!(kind, Blend::Round | Blend::Chamfer)
                && (kind != Blend::Chamfer || options.chamfer_corner == ChamferCorner::Mitre)
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && !any_swept(turn, edge_turns)
                && !failed.is_no_room()
                && !matches!(
                    failed,
                    Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
                )
                && (failed.is_a_failure_given_a_size()
                    || !matches!(failed, Error::TooLarge { .. })) =>
        {
            let note = crate::session::note();
            match crate::attempts::run_opt("ops.blend.taken_whole_near_limit", || {
                taken_whole::at_limit_apart(body, order, kind, edges, &each, options)
            }) {
                Ok(Some(made)) => {
                    return Ok(Blended {
                        dropped: vec![false; edges.len()],
                        holes: Vec::new(),
                        made,
                    });
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e)
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    Err(failed)
                }
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream, tangency-labs/solidcraft#42295) rounds of a recess's rim with no room on
        // the flat face beside an edge, or no corner between them: where the recess is convex
        // and its walls are flat, each edge's round alone on a block cut straight along it, the
        // blocks joined ([`recess_rim::rounded_side_by_side`])
        Err(refused)
            if kind == Blend::Round
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && one_radius(kind, &each)
                && !any_swept(turn, edge_turns)
                && (corner_not_computed(&refused)
                    || matches!(refused, Error::NoRoom | Error::TooLarge { .. })) =>
        {
            let note = crate::session::note();
            let size = each.first().copied().unwrap_or_default();
            match crate::attempts::run_opt("ops.blend.recess_rim", || {
                recess_rim::rounded_side_by_side(body, order, edges, size, options)
            }) {
                Ok(Some(made)) => {
                    return Ok(Blended {
                        dropped: vec![false; edges.len()],
                        holes: Vec::new(),
                        made,
                    });
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e);
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream) An equal chamfer or a constant round the kernel refuses as too large
        // for a face beside an edge or fails to build: where every picked edge is straight
        // between flat faces and the part falls away past its ends, the blend is carried on
        // past them until it leaves the part ([`blend_running_out`]).
        Err(refused)
            if (refused.is_generic_kernel_failure()
                || refused.is_no_room()
                || matches!(refused, Error::TooLarge { .. } | Error::BlendFailed { .. }))
                && matches!(kind, Blend::Chamfer | Blend::Round)
                && (kind != Blend::Chamfer || options.chamfer_corner == ChamferCorner::Mitre)
                && setbacks.is_empty() =>
        {
            // a run-out that cannot be built (`body` untouched) leaves the kernel's refusal,
            // which says what to change, the answer
            match crate::attempts::run_opt("ops.blend.running_out", || {
                blend_running_out(
                    body,
                    order,
                    kind,
                    edges,
                    &each,
                    options.contract,
                    options.judge,
                    RunOutPlan::Refused,
                )
            }) {
                Ok(Some(made)) => {
                    return Ok(made);
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e);
                }
                Ok(None) | Err(_) => {}
            }
            // (not upstream) a convex round that ends partly under a face and partly past that
            // face's side, on one in the same plane (a slab on part of a block's top): the round
            // stops at that plane. The executives end a round on one face
            if kind == Blend::Round && in_turn == InTurn::No && !any_swept(turn, edge_turns) {
                let note = crate::session::note();
                let failed = crate::session::failed_so_far();
                match crate::attempts::run_opt("ops.blend.square_ends", || {
                    blend_running_out(
                        body,
                        order,
                        kind,
                        edges,
                        &each,
                        options.contract,
                        options.judge,
                        RunOutPlan::SquareEnds,
                    )
                }) {
                    Ok(Some(made)) => {
                        return Ok(made);
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => {
                        return Err(e);
                    }
                    Ok(None) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::failure_back(failed);
                    }
                }
            }
            // (not upstream) two chamfers on the long edges of a narrow flat strip, wider than it:
            // they meet in a crease along it, where what that takes off is known
            // (tangency-labs/solidcraft#36478). Only here, so that chamfers that build keep their
            // result; the rounds were tried before the executives
            if kind == Blend::Chamfer
                && options.chamfer_corner == ChamferCorner::Mitre
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && !any_swept(turn, edge_turns)
            {
                let asked = Asked {
                    order,
                    edges,
                    each: &each,
                    edge_turns,
                };
                if let Some(blended) = blend_swallowed_strips(body, asked, kind, options)? {
                    return Ok(blended);
                }
            }
            // (not upstream) a round whose bands swallow a face with two or more of its edges:
            // the round of the part with that face taken out and its neighbours extended to
            // meet, where that lies within the part, or for a round on a strip's two concave
            // edges holds it ([`consume::blend_consuming_faces`])
            if in_turn == InTurn::No
                && corners == Corners::Filled
                && edge_turns.is_empty()
                && !any_swept(turn, edge_turns)
            {
                // the kernel error noted so far (the refusal's) put back where this gives up: the
                // heal's own failures are not the blend's
                let note = crate::session::note();
                let code = crate::session::code_now();
                match crate::attempts::run_opt("ops.blend.consuming_faces", || {
                    consume::blend_consuming_faces(body, order, kind, edges, &each, options)
                }) {
                    Ok(Some(made)) => {
                        return Ok(Blended {
                            dropped: vec![false; edges.len()],
                            holes: Vec::new(),
                            made,
                        });
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => {
                        return Err(e);
                    }
                    Ok(None) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::code_back(code);
                    }
                }
            }
            // (not upstream) a convex round wider than a face beside its edge whose far edge is
            // concave (a low step's top edge): the round keeps that edge, or rolled past it is
            // trimmed at its crease with the floor's plane, as a round wider than its wall is
            // asked to ([`EdgeOverflow`]: a lone round's choice, rounds of several roll past);
            // a whole circular rim's round or chamfer likewise, its section turned about the
            // rim's axis ([`solidcore::blend::rim_run_out`]); and, rolled past, the round of the
            // arc round a boss's top that sticks out of a wall by less than the radius (#22150)
            if matches!(kind, Blend::Round | Blend::Chamfer)
                && (kind != Blend::Chamfer || options.chamfer_corner == ChamferCorner::Mitre)
                && in_turn == InTurn::No
                && !any_swept(turn, edge_turns)
            {
                let keep_edges = edges.len() == 1 && options.edge_overflow.keeps_edges();
                let note = crate::session::note();
                let code = crate::session::code_now();
                match crate::attempts::run_opt("ops.blend.past_narrow_side", || {
                    blend_running_out(
                        body,
                        order,
                        kind,
                        edges,
                        &each,
                        options.contract,
                        options.judge,
                        RunOutPlan::PastNarrowSide {
                            keep_edges,
                            rims: true,
                        },
                    )
                }) {
                    Ok(Some(made)) => {
                        return Ok(made);
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => {
                        return Err(e);
                    }
                    Ok(None) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::code_back(code);
                    }
                }
            }
            // (#22798) rounds refused only for bands that cross past free ends of their edges,
            // and (#19967) chamfers for bands that meet near them, built in turns; where they
            // do not build, the refusal goes on to the attempts below
            let in_turns = in_turn == InTurn::No
                && matches!(kind, Blend::Round | Blend::Chamfer)
                && corners == Corners::Filled
                && !crossing.is_empty();
            if in_turns {
                let asked = Asked {
                    order,
                    edges,
                    each: &each,
                    edge_turns,
                };
                match crate::attempts::run_opt("ops.blend.crossing_in_turns", || {
                    crossing_in_turns(body, asked, kind, options, &crossing, None)
                }) {
                    Ok(Some(made)) => return Ok(made),
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => {}
                }
            }
            // (#20515) a concave round whose end on an opening's wall overflows the edge where
            // one of its faces meets that wall: the round on the part before the opening was
            // cut, the opening then cut through it ([`past_opening::round_past_opening`]). Tried
            // after the rounds in turns above, main's only answer to this refusal, so a round
            // that built in turns there keeps that result
            // (T-7369) or the vertex an opening's rim touches the chain at, which no corner
            // builds (the floor touching itself there)
            let past_opening = in_turn == InTurn::No
                && kind == Blend::Round
                && corners == Corners::Filled
                && edge_turns.is_empty()
                && matches!(
                    refused,
                    Error::TooLarge {
                        why: Some(RoomReason::EndOverflowsSideEdge | RoomReason::PastFacesNotBuilt),
                        ..
                    } | Error::BlendFailed {
                        class: solidcore::error::ErrorKind::Unsupported,
                        ..
                    }
                );
            if past_opening {
                // the kernel error noted so far (the refusal's, or what the rounds in turns
                // above left, as on main), put back where the attempt is given up: the refusal
                // stands, with that note
                let note = crate::session::note();
                match crate::attempts::run_opt("ops.blend.round_past_opening", || {
                    past_opening::round_past_opening(body, order, edges, &each, options)
                }) {
                    Ok(Some(made)) => {
                        return Ok(Blended {
                            dropped: vec![false; edges.len()],
                            holes: Vec::new(),
                            made,
                        });
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => crate::session::note_back(note),
                }
            }
            // a polygon face its blends take whole exactly at its limit (a point or a segment
            // within the edges' tolerance): each blend alone, the bodies intersected, which
            // builds the face's limiting topology (a roof's ridge, a pyramid's apex)
            // ([`taken_whole::at_limit_apart`])
            let taken_at_limit = in_turn == InTurn::No
                && limit.get().at
                && (kind != Blend::Chamfer || options.chamfer_corner == ChamferCorner::Mitre)
                && corners == Corners::Filled
                && edge_turns.is_empty()
                && !any_swept(turn, edge_turns)
                && matches!(
                    refused,
                    Error::TooLarge {
                        why: Some(RoomReason::FaceConsumed),
                        ..
                    }
                );
            if taken_at_limit {
                // a round within the tolerance of the limit is built at it, the radius the
                // kernel's bound names (`below`): one coincidence, the faces' rims then one
                // edge, as at the limit itself, not two surfaces a tolerance apart that the
                // intersection would have to tell from one. A chamfer's bound is its offset's,
                // not its distance's: chamfers are built at their own size, their planes meeting
                // in one line either way. Edges of several radii keep their own: the bound is
                // one face's, and is no radius for the others
                let one_size = each.iter().all(|r| each.first() == Some(r));
                let at = match (&refused, kind) {
                    (
                        Error::TooLarge {
                            below: Some(bound), ..
                        },
                        Blend::Round,
                    ) if one_size && bound.is_finite() && *bound > 0.0 => {
                        vec![*bound; each.len()]
                    }
                    _ => each.clone(),
                };
                let note = crate::session::note();
                match crate::attempts::run_opt("ops.blend.taken_whole_at_limit", || {
                    taken_whole::at_limit_apart(body, order, kind, edges, &at, options)
                }) {
                    Ok(Some(made)) => {
                        return Ok(Blended {
                            dropped: vec![false; edges.len()],
                            holes: Vec::new(),
                            made,
                        });
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => crate::session::note_back(note),
                }
            }
            let full_round = in_turn == InTurn::No
                && kind == Blend::Round
                && corners == Corners::Filled
                && !any_swept(turn, edge_turns)
                && matches!(
                    refused,
                    Error::TooLarge {
                        why: Some(RoomReason::FaceConsumed),
                        ..
                    }
                );
            if full_round {
                let asked = Asked {
                    order,
                    edges,
                    each: &each,
                    edge_turns,
                };
                match crate::attempts::run_opt("ops.blend.full_round_in_turns", || {
                    full_round_in_turns(body, asked, options)
                }) {
                    Ok(Some(made)) => return Ok(made),
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => {}
                }
            }
            // (not upstream) every edge of a convex part of planes rounded where the ball fills
            // it across (a cube at half its side, a square bar at half its width): the ball or
            // the capsule the rounds leave ([`ball_filled::ball_filled`])
            let filled = in_turn == InTurn::No
                && kind == Blend::Round
                && corners == Corners::Filled
                && edge_turns.is_empty()
                && !any_swept(turn, edge_turns)
                && matches!(
                    refused,
                    Error::TooLarge {
                        why: Some(RoomReason::FaceConsumed),
                        ..
                    }
                );
            if filled {
                let note = crate::session::note();
                match crate::attempts::run_opt("ops.blend.ball_filled", || {
                    ball_filled::ball_filled(body, order, kind, edges, &each, options)
                }) {
                    Ok(Some(made)) => {
                        return Ok(Blended {
                            dropped: vec![false; edges.len()],
                            holes: Vec::new(),
                            made,
                        });
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => crate::session::note_back(note),
                }
            }
            // (tangency-labs/solidcore#3466) last, a blend running into an open run of walls
            // all square to its face, cut off by them ([`round_into_wall::blend_into_walls`]):
            // after every other answer, which it would otherwise take the place of. Beside
            // such a wall that runs out into a foot round, the contact line leaves the face
            // across that round's edge, or the blend fails at the wall (a failure given a size
            // is one, #10843)
            let beside = refused.is_a_failure_given_a_size()
                || matches!(
                    refused,
                    Error::TooLarge {
                        why: Some(RoomReason::RailLeavesFace),
                        ..
                    } | Error::BlendFailed {
                        class: solidcore::error::ErrorKind::Failed,
                        ..
                    }
                );
            let square_runs = matches!(kind, Blend::Round | Blend::Chamfer)
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && (beside
                    || matches!(
                        refused,
                        Error::FaceClosesToPoint { .. }
                            | Error::TooLarge {
                                why: Some(RoomReason::RunsIntoMaterial),
                                ..
                            }
                    ));
            if square_runs && !options.square_wall_runs {
                // counted only where such walls are planned: where none is, the caller's last
                // try would only repeat every answer above
                let note = crate::session::note();
                let failed = crate::session::failed_so_far();
                match round_into_wall::plans_square_runs(body, order, edges, &each) {
                    Ok(true) => {
                        SQUARE_WALL_REFUSALS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                    Ok(false) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::failure_back(failed);
                    }
                }
            } else if square_runs {
                let note = crate::session::note();
                let failed = crate::session::failed_so_far();
                let asked = Asked {
                    order,
                    edges,
                    each: &each,
                    edge_turns,
                };
                match crate::attempts::run_opt("ops.blend.into_square_walls", || {
                    square_walls(body, asked, kind, options, beside)
                }) {
                    Ok(Some(made)) => return Ok(made),
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::failure_back(failed);
                    }
                }
            }
            // (tangency-labs/solidcraft#39360) after every other answer too, the blend beside a
            // wall on the edges' pieces joined, where the cut that took the wall away parted them
            if pieces_missed.get() {
                let note = crate::session::note();
                match crate::attempts::run_opt("ops.blend.into_wall_joined", || {
                    Ok(
                        match round_into_wall::blend_into_walls(
                            body,
                            order,
                            kind,
                            edges,
                            &each,
                            options,
                            no_room,
                            round_into_wall::LastWalls::No,
                            round_into_wall::Pieces::All,
                        )? {
                            Some(round_into_wall::IntoWalls::Made(made)) => Some(made),
                            _ => None,
                        },
                    )
                }) {
                    Ok(Some(made)) => {
                        return Ok(Blended {
                            dropped: vec![false; edges.len()],
                            holes: Vec::new(),
                            made,
                        });
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => crate::session::note_back(note),
                }
            }
            // (not upstream) after every other answer too, a blend running into a round wall
            // whose axis lies along its face (a hub), cut off by the whole cylinder: whatever
            // builds without it keeps its result
            if matches!(kind, Blend::Round | Blend::Chamfer)
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && matches!(
                    refused,
                    Error::FaceClosesToPoint { .. }
                        | Error::TooLarge {
                            why: Some(RoomReason::RunsIntoMaterial),
                            ..
                        }
                )
            {
                let note = crate::session::note();
                let failed = crate::session::failed_so_far();
                match crate::attempts::run_opt("ops.blend.into_round_walls", || {
                    Ok(
                        match round_into_wall::blend_into_walls(
                            body,
                            order,
                            kind,
                            edges,
                            &each,
                            options,
                            false,
                            round_into_wall::LastWalls::Round,
                            round_into_wall::Pieces::Either,
                        )? {
                            Some(round_into_wall::IntoWalls::Made(made)) => Some(made),
                            _ => None,
                        },
                    )
                }) {
                    Ok(Some(made)) => {
                        return Ok(Blended {
                            dropped: vec![false; edges.len()],
                            holes: Vec::new(),
                            made,
                        });
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Ok(None) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::failure_back(failed);
                    }
                }
            }
            Err(refused)
        }
        // the chamfers of such strips where the kernel's own came out as no closed solid, or were
        // refused for anything else but the picks: nothing above is tried for those
        Err(refused)
            if kind == Blend::Chamfer
                && options.chamfer_corner == ChamferCorner::Mitre
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && !any_swept(turn, edge_turns)
                && !matches!(
                    refused,
                    Error::Cancelled
                        | Error::OutOfFuel { .. }
                        | Error::ChangedMeanwhile
                        | Error::Argument
                        | Error::EdgeNotBlendable { .. }
                ) =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            match blend_swallowed_strips(body, asked, kind, options)? {
                Some(blended) => return Ok(blended),
                None => Err(refused),
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream, solidcore#3742) a planar face's whole rim rounded with smaller rounds
        // on the walls between cylinders square to it, refused for a corner no route builds (the
        // setback corner, its setback cut off by a neighbouring mitre of the rim): the rim
        // first, the walls' rounds then running on along its mitres ([`curved_rim_in_passes`]).
        // Tried after every route above, so whatever one of them builds keeps its result; where
        // the passes do not build either, the refusal stands
        Err(refused @ Error::CornerUnsupported { .. })
            if kind == Blend::Round
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edges.len() >= 3 =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            match crate::attempts::run_opt("ops.blend.curved_rim_in_passes", || {
                curved_rim_in_passes(body, asked, options)
            }) {
                Ok(Some(made)) => Ok(made),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    Err(e)
                }
                Ok(None) | Err(_) => Err(refused),
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream) an outside and an inside round that overrun each other, one side
        // first. Bands that overlap on the wall between two edges closed on themselves (a low
        // round step's top edge and its foot) have no free ends to cross past, so
        // [`crossing_in_turns`] never takes them: the outside round first, then the foot's on
        // it, as a straight step's build. An outside round that reaches past the end of an
        // inside one beside it (no edge for one of its rails): the inside round first, provided
        // the outside round does not roll onto or touch the inside round's faces. With an
        // opening beside them too, the refusal is of the rail that leaves its face there: try
        // the outside round first (so a low step beside a hole still builds outside-first,
        // #40031), then the inside round first (for a bar edge beside a ring foot, #36762,
        // still refusing if the convex turn touches the concave turn's faces), each turn with
        // the routes a round asked alone has (keeping `RollPast` overflow for multi-edge asks).
        Err(refused)
            if ((unmapped_edge.get()
                && (matches!(refused, Error::BlendFailed { .. })
                    || refused.is_a_failure_given_a_size()))
                || matches!(
                    refused,
                    Error::TooLarge {
                        why: Some(RoomReason::BandsOverlap | RoomReason::RailLeavesFace),
                        ..
                    }
                ))
                && kind == Blend::Round
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && !any_swept(turn, edge_turns)
                // a size only tried to see what fits: two builds more for each would make a
                // refusal wait seconds for its answer
                && !estimated_sizes() =>
        {
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            let refused_for = |reason: RoomReason| matches!(&refused, Error::TooLarge { why: Some(why), .. } if *why == reason);
            let alone = refused_for(RoomReason::RailLeavesFace);
            let mut turn_options = options;
            // the turns roll past edges the caller asked to keep, a lone round's too
            let onto_earlier = if alone && options.edge_overflow.keeps_edges() {
                OntoEarlier::Barred
            } else {
                OntoEarlier::Allowed
            };
            if alone {
                turn_options.edge_overflow = EdgeOverflow::RollPast;
            }
            let orders: &[(&str, [Side; 2])] = if refused_for(RoomReason::BandsOverlap) {
                &[(
                    "ops.blend.convex_first_in_turns",
                    [Side::Convex, Side::Concave],
                )]
            } else if refused_for(RoomReason::RailLeavesFace) {
                &[
                    (
                        "ops.blend.convex_first_in_turns",
                        [Side::Convex, Side::Concave],
                    ),
                    (
                        "ops.blend.concave_first_in_turns",
                        [Side::Concave, Side::Convex],
                    ),
                ]
            } else {
                &[(
                    "ops.blend.concave_first_in_turns",
                    [Side::Concave, Side::Convex],
                )]
            };
            let mut built = Ok(None);
            for &(name, sides) in orders {
                match crate::attempts::run_opt(name, || {
                    sides_in_turns(body, asked, turn_options, sides, alone, onto_earlier)
                }) {
                    Ok(Some(made)) => {
                        built = Ok(Some(made));
                        break;
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => {
                        built = Err(e);
                        break;
                    }
                    Ok(None) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::failure_back(failed.clone());
                    }
                }
            }
            match built {
                Ok(Some(made)) => Ok(made),
                Err(e) => Err(e),
                Ok(None) => Err(refused),
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream, #15082) an equal chamfer whose edges run tangentially into the foot of
        // a taller wall, the contact line still under the wall past the edge that touches it:
        // the rounds' construction for that event
        // ([`wall_carried_down::blend_ending_under_a_wall`]). Tried after every route above,
        // so whatever one of them builds keeps its result; where it does not build either, the
        // refusal stands
        Err(refused)
            if kind == Blend::Chamfer
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && (refused.is_generic_kernel_failure()
                    || refused.is_no_room()
                    || matches!(
                        refused,
                        Error::TooLarge { .. }
                            | Error::BlendFailed { .. }
                            | Error::FaceClosesToPoint { .. }
                            | Error::BlendNotCertified { .. }
                    )) =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            // the refusal's note, code and words, put back where this gives up
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            match crate::attempts::run_opt("ops.blend.chamfer_ending_under_a_wall", || {
                wall_carried_down::blend_ending_under_a_wall(
                    body,
                    asked,
                    kind,
                    options,
                    wall_carried_down::When::First,
                )
            }) {
                Ok(Some(made)) => Ok(made),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    Err(e)
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    crate::session::failure_back(failed);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream, tangency-labs/solidcraft#42477) rounds of one side whose edges end at one
        // corner opposite each other, with no face between them, where the corner of the two
        // could not be solved: they share no wall there, so one after the other, each ending as
        // it does alone. Two chamfers of one side are not turned: which goes first moves the
        // other's bevel. Tried after every route above, so whatever one of them builds keeps its result.
        // (tangency-labs/solidcraft#43494) The same for an inside edge opposite an outside one,
        // which the corner refuses by name before it is solved: the outside one goes first
        // (tangency-labs/solidcraft#12925) and for an inside and an outside chamfer, where both
        // orders make the same part ([`crossing_in_turns`])
        Err(refused)
            if (kind == Blend::Round
                || (kind == Blend::Chamfer && refused_as_mixed_corner(&refused)))
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edges.len() > 1
                && (refused.is_generic_kernel_failure()
                    || matches!(refused, Error::BlendFailed { .. })
                    || refused.is_a_failure_given_a_size()
                    || refused_as_mixed_corner(&refused))
                && !estimated_sizes() =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            // the refusal's note, code and words, put back where this gives up
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            match crate::attempts::run_opt("ops.blend.touching_in_turns", || {
                let mixed = refused_as_mixed_corner(&refused);
                match touching_at_corners(body, order, edges, kind, mixed)? {
                    Some((CornerTouches { pairs, group }, inside)) => {
                        let touching = Touching { group, inside };
                        crossing_in_turns(body, asked, kind, options, &pairs, Some(touching))
                    }
                    None => Ok(None),
                }
            }) {
                Ok(Some(made)) => Ok(made),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    Err(e)
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    crate::session::failure_back(failed);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    let blended = match blended {
        // (not upstream, tangency-labs/solidcraft#41982) blends that take a polygon face whole at
        // its limit, or nearly, though some of its sides stay sharp (a rib's long top edges and the
        // one at its end, at half its width): each blend alone, the bodies intersected
        // ([`taken_whole::at_open_limit`]). After every route above, so whatever one of them builds
        // keeps its result
        Err(refused)
            if in_turn == InTurn::No
                && edges.len() >= 2
                && matches!(kind, Blend::Round | Blend::Chamfer)
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && !any_swept(turn, edge_turns)
                && (order.is_some() || picked_ends.is_some())
                && !ends_the_work(&refused) =>
        {
            let too_large = matches!(refused, Error::TooLarge { .. } | Error::NoRoom);
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            match crate::attempts::run_opt("ops.blend.taken_whole_at_open_limit", || {
                let asked = taken_whole::OpenLimitAsked {
                    too_large,
                    ends: picked_ends.as_ref(),
                };
                taken_whole::at_open_limit(body, order, kind, edges, &each, options, asked)
            }) {
                Ok(Some(made)) => Ok(Blended {
                    dropped: vec![false; edges.len()],
                    holes: Vec::new(),
                    made,
                }),
                Err(e) if ends_the_work(&e) => Err(e),
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    crate::session::failure_back(failed);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    let blended = match blended {
        // a round refused as running into the material where the face that limits it is an
        // earlier round of the body beside the asked edges' faces (the earlier round ends in a
        // cap on one of those faces, and the asked round's rail runs off that cap into it), or
        // refused unsized (the cap and the face are one, and so are their edges): the earlier
        // round taken off and built again with the asked edges, as one blend
        // ([`with_earlier_round`]). Tried after every route above; where it does not build,
        // the refusal stands
        Err(refused)
            if kind == Blend::Round
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && edge_turns.is_empty()
                && (refused.is_no_room()
                    || matches!(
                        refused,
                        Error::TooLarge {
                            why: Some(RoomReason::RunsIntoMaterial),
                            face: Some(_),
                            ..
                        }
                    )) =>
        {
            let asked = Asked {
                order,
                edges,
                each: &each,
                edge_turns,
            };
            let limit = match &refused {
                Error::TooLarge { face, .. } => *face,
                _ => None,
            };
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            match crate::attempts::run_opt("ops.blend.with_earlier_round", || {
                with_earlier_round(body, asked, options, limit)
            }) {
                Ok(Some(made)) => Ok(made),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    Err(e)
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    crate::session::failure_back(failed);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    let blended = match blended {
        // Interacting rounds whose faces overflow and cross: cut from the original body only
        // when today's steps refuse, so rounds that join smoothly today keep that shape and
        // refusals keep their original reason and size estimate when cutting together fails.
        Err(refused)
            if kind == Blend::Round
                && edges.len() > 1
                && in_turn == InTurn::No
                && corners == Corners::Filled
                && setbacks.is_empty()
                && !any_swept(turn, edge_turns)
                && !estimated_sizes()
                && !matches!(
                    refused,
                    Error::Cancelled
                        | Error::OutOfFuel { .. }
                        | Error::ChangedMeanwhile
                        | Error::Argument
                        | Error::EdgeNotBlendable { .. }
                ) =>
        {
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            match crate::attempts::run_opt("ops.blend.overlapping_rounds", || {
                blend_running_out(
                    body,
                    order,
                    kind,
                    edges,
                    &each,
                    options.contract,
                    options.judge,
                    RunOutPlan::OverlappingRounds,
                )
            }) {
                Ok(Some(made)) => Ok(made),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    Err(e)
                }
                Ok(None) | Err(_) => {
                    crate::session::note_back(note);
                    crate::session::failure_back(failed);
                    Err(refused)
                }
            }
        }
        other => other,
    };
    match (blended, under_a_wall) {
        // refused as too large, so that a caller that reduces the size looks for one that fits
        (Err(refused), Some(under))
            if !matches!(
                refused,
                Error::TooLarge { .. }
                    | Error::Cancelled
                    | Error::OutOfFuel { .. }
                    | Error::ChangedMeanwhile
            ) =>
        {
            Err(under)
        }
        (blended, _) => blended,
    }
}

/// The rounds of [`BlendOptions::paired_riser`].
fn paired_riser(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    radii: &[f64],
    options: BlendOptions,
) -> Result<Blended> {
    with_body("paired_riser", body, |k, b| {
        // (its session is no [`pass`])
        as_this_try_asks(k, |k| {
            with_made_faces(k, b, |k, b| {
                let Some(picked) = asked_edges_on(b, order, edges) else {
                    return Ok(Err(Error::Argument));
                };
                let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
                {
                    let mut session = FilletSession::new(k, b)?;
                    session.prepare_per_edge_constant_radius(
                        k,
                        &picked,
                        radii,
                        &[FilletSurfaceGeneratorType::Circular],
                        1,
                        0.5,
                    )?;
                    if !session.consume_riser(k)? {
                        return Ok(Err(Error::NoRoom));
                    }
                }
                Ok(
                    finish_under(k, std::mem::take(b), expect, options.contract)?.map(
                        |(made, _)| {
                            *b = made;
                            Blended {
                                dropped: vec![false; edges.len()],
                                holes: Vec::new(),
                                made: Vec::new(),
                            }
                        },
                    ),
                )
            })
        })
    })?
}

/// The rounds of `asked`, refused as running into the material at `limit`, built together
/// with the earlier round that holds `limit` (without one, that an asked edge ends on): a
/// constant round ([`solidcore::blend::round_chain::round_chain`]) that shares an edge with a
/// face beside an asked edge. A round that ends against a curved face closes its end with that face carried
/// on (its cap), and the cap's edge with the round's other support runs on tangentially from
/// that face's edge with the same support. A later round of that edge takes the cap's edge
/// into its tangent chain, and its rail on the cap runs off the cap into the earlier round,
/// where it is refused. Built in one blend, the two rounds meet in their corner as the corner
/// builds them.
///
/// On a copy of `body`: the asked edges are tagged ([`Picked`]), the earlier round is taken
/// off (`delete_fillet_faces`, its supports run on to their sharp edge) and the sharp edges
/// it leaves are blended at its radius with what the removal left of the asked edges, each at
/// its own size. `body` takes the result. An asked edge the removal took away (the cap's
/// edge) is not blended, and is reported `dropped` only where a face the blend did not make
/// still holds a point of it ([`left_unrounded`]). `None`, `body` untouched, where no such
/// round holds `limit`, the removal is refused, no asked edge or sharp edge is left, the
/// earlier round built again alone does not give `body` back ([`same_solid`]: the removal took
/// something else with it), or the blend is refused.
///
/// # Errors
/// The kernel's errors from tagging and reading the copy; a cancellation, the session running
/// out of fuel, and [`Error::ChangedMeanwhile`] where `body` changed while this was built.
fn with_earlier_round(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
    limit: Option<[f64; 3]>,
) -> Result<Option<Blended>> {
    let Asked {
        order, edges, each, ..
    } = asked;
    let (out, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let Some(places) = native_places(&out, copied_order.as_ref(), edges)? else {
        return Ok(None);
    };
    // `body` as it was, to judge by: measuring `body` itself would count as a change to it
    let before = out.copy()?;
    let planned = with_body("blend_with_earlier_round", &out, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(None));
        };
        let mut beside: Vec<FaceId> = Vec::new();
        for &e in &picked {
            for f in edge_faces(b, e)? {
                if !beside.contains(&f) {
                    beside.push(f);
                }
            }
        }
        let limit = limit.map(|p| solidcore::Point3::new(p[0], p[1], p[2]));
        let mut ends = Vec::new();
        for &e in &picked {
            ends.extend(edge::start_vertex(b, e)?);
            ends.extend(edge::end_vertex(b, e)?);
        }
        let mut next: Vec<FaceId> = Vec::new();
        for &f in &beside {
            for e in solidcore::topology::face::p4::edges(b, f, None, false, None)? {
                for g in edge_faces(b, e)? {
                    if !beside.contains(&g) && !next.contains(&g) {
                        next.push(g);
                    }
                }
            }
        }
        let mut holder = None;
        for f in next {
            let holds = match limit {
                Some(p) => {
                    solidcore::query::face::p1::point_on_face(k, b, f, p, EARLIER_ROUND_NEAR)?
                        .is_some()
                }
                None => solidcore::topology::face::p4::vertices(b, f, None, false, None)?
                    .iter()
                    .any(|v| ends.contains(v)),
            };
            if holds && solidcore::blend::round_chain::round_chain(k, b, &[f])?.is_ok() {
                holder = Some(f);
                break;
            }
        }
        let Some(holder) = holder else {
            return Ok(Ok(None));
        };
        let Ok(rec) = solidcore::blend::round_chain::round_chain(k, b, &[holder])? else {
            return Ok(Ok(None));
        };
        if rec.chain.iter().any(|f| beside.contains(f)) {
            return Ok(Ok(None));
        }
        let mut before: HashMap<EdgeId, Vec<FaceId>> = HashMap::new();
        let mut middles: Vec<(EdgeId, [f64; 3])> = Vec::new();
        let mut touches = false;
        for e in b.edge_list().to_vec() {
            let fs = edge_faces(b, e)?;
            if let Some(p) = edge_point(k, b, e)? {
                middles.push((e, p));
            }
            touches |=
                fs.iter().any(|f| rec.chain.contains(f)) && fs.iter().any(|f| beside.contains(f));
            before.insert(e, fs);
        }
        if !touches {
            return Ok(Ok(None));
        }
        let mut along: Vec<Vec<[f64; 3]>> = Vec::new();
        for (i, &e) in picked.iter().enumerate() {
            along.push(points_along(k, b, e)?);
            b.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(PICKED_ID, Behavior::Copy, Picked(i)),
            )?;
        }
        let chain: Vec<FaceId> = rec.chain.iter().copied().collect();
        let mut was: Vec<EarlierFace> = Vec::new();
        for &f in &chain {
            let Some(surface) = solidcore::topology::face::p2::surface(b, f)?.cloned() else {
                return Ok(Ok(None));
            };
            let tol = solidcore::topology::face::p2::tolerance(b, f)?.max(1e-9);
            let uv = surface.natural_uv_domain_with_nurb(k)?;
            let (u, v) = (uv.u_interval(), uv.v_interval());
            let mid = solidcore::Point2::new(middle(u.min(), u.max()), middle(v.min(), v.max()));
            let quadric = BlendQuadric::from_surface(k, &surface, mid, tol)
                .ok()
                .filter(|q| matches!(q.kind, QuadricKind::Cylinder | QuadricKind::Torus));
            was.push(EarlierFace {
                surface,
                quadric,
                carried: b
                    .entity_attributes(EntityRef::Face(f))
                    .into_iter()
                    .filter(|(_, a)| a.attribute_id() >= ids::USER_1)
                    .map(|(_, a)| a.make_copy())
                    .collect(),
            });
        }
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let done = solidcore::blend::fillet_removal::delete_fillet_faces(k, b, &chain, None);
        b.set_editing_enabled(editing);
        if let Err(e) = done {
            if matches!(
                e,
                SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }
            ) {
                return Err(e);
            }
            return Ok(Ok(None));
        }
        let native = b.edge_list().to_vec();
        let lost: Vec<[f64; 3]> = middles
            .iter()
            .filter(|(e, _)| !native.contains(e))
            .map(|&(_, p)| p)
            .collect();
        let (mut at, mut sizes, mut of) = (Vec::new(), Vec::new(), Vec::new());
        for (place, &e) in native.iter().enumerate() {
            if let Some((_, i)) = picked_on(b, e) {
                at.push(place);
                of.push(i);
                sizes.push(each.get(i).copied().unwrap_or(0.0));
            }
        }
        if at.is_empty() {
            return Ok(Ok(None));
        }
        let mut sharp = Vec::new();
        for (place, &e) in native.iter().enumerate() {
            let fs = edge_faces(b, e)?;
            if fs.len() == 2
                && fs.iter().all(|f| rec.supports.contains(f))
                && before.get(&e) != Some(&fs)
                && !at.contains(&place)
            {
                at.push(place);
                sizes.push(rec.radius);
                sharp.push(place);
            }
        }
        if sharp.is_empty() {
            return Ok(Ok(None));
        }
        untagged(b)?;
        Ok(Ok(Some(Sharpened {
            at,
            of,
            sizes,
            sharp,
            radius: rec.radius,
            lost,
            along,
            was,
        })))
    })??;
    let Some(Sharpened {
        at,
        of,
        sizes,
        sharp,
        radius,
        lost,
        along,
        was,
    }) = planned
    else {
        return Ok(None);
    };
    let round = |b: &Body, at: &[usize], sizes: &[f64], in_turn: InTurn| match blend_impl_in(
        b,
        None,
        Blend::Round,
        at,
        sizes,
        &[],
        &[],
        Corners::Filled,
        options,
        in_turn,
    ) {
        Ok(rounded) => Ok(Some(rounded)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => Ok(None),
    };
    let again = out.copy()?;
    let Some(rounded) = round(&out, &at, &sizes, InTurn::Yes)? else {
        return Ok(None);
    };
    // the earlier round alone, built again, is the body it was taken off (judged last: a
    // refused blend does not pay for it), by any route a round of its own may take
    let same = round(&again, &sharp, &vec![radius; sharp.len()], InTurn::No)?.is_some()
        && same_solid(&before, &again, &lost)?;
    if !same {
        return Ok(None);
    }
    // an asked edge is dropped where every piece of it the removal left was dropped; one the
    // removal left nothing of (the cap's edge, gone with the cap), where its place is not
    // under the rounds
    let mut dropped = Vec::with_capacity(edges.len());
    for (i, points) in along.iter().enumerate() {
        let mut left = of
            .iter()
            .zip(&rounded.dropped)
            .filter(|&(&o, _)| o == i)
            .map(|(_, &d)| d)
            .peekable();
        dropped.push(if left.peek().is_some() {
            left.all(|d| d)
        } else {
            left_unrounded(&out, &rounded.made, points)?
        });
    }
    let made = still_the_earlier_round(&out, rounded.made, &was)?;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped,
        holes: Vec::new(),
        made,
    }))
}

/// What [`with_earlier_round`] knows of the copy it took the earlier round off: the edges to
/// blend and what is needed to judge and mark the result.
struct Sharpened {
    /// The native places of the edges to blend: what is left of the asked ones, then `sharp`.
    at: Vec<usize>,
    /// Per asked piece in `at`, the asked edge it is of.
    of: Vec<usize>,
    /// Per edge in `at`, its size.
    sizes: Vec<f64>,
    /// The places of the earlier round's sharp edges.
    sharp: Vec<usize>,
    /// The earlier round's radius.
    radius: f64,
    /// The middles of the edges the removal took away.
    lost: Vec<[f64; 3]>,
    /// Per asked edge, points along it before the removal.
    along: Vec<Vec<[f64; 3]>>,
    /// The earlier round's faces.
    was: Vec<EarlierFace>,
}

/// A face of an earlier round before [`with_earlier_round`] takes it off.
struct EarlierFace {
    surface: solidcore::surface::surface::Surface,
    /// The cylinder or torus it lies on, which the round built again may run farther along than
    /// `surface` does; `None` for a ball's corner.
    quadric: Option<BlendQuadric>,
    /// Copies of the application's attributes on it (its history).
    carried: Vec<Attribute>,
}

/// `made`, the faces the blend of [`with_earlier_round`] made on `body`, without those that are
/// the earlier round's own built again: a face with the middle of every edge on the surface of
/// one of its faces `was`. Each such face takes what the application had attached to the face it
/// replaces, as a face kept or cut back does, so its history and the names it gives still say
/// it is the earlier round.
fn still_the_earlier_round(
    body: &Body,
    made: Vec<usize>,
    was: &[EarlierFace],
) -> Result<Vec<usize>> {
    with_body("blend_with_earlier_round", body, |k, b| {
        let faces = b.face_list().to_vec();
        let mut new = Vec::with_capacity(made.len());
        for i in made {
            let Some(&f) = faces.get(i) else { continue };
            let mut middles = Vec::new();
            for e in solidcore::topology::face::p4::edges(b, f, None, false, None)? {
                if let Some(p) = edge_point(k, b, e)? {
                    middles.push(solidcore::Point3::new(p[0], p[1], p[2]));
                }
            }
            let mut same = None;
            for old in was {
                let mut on = !middles.is_empty();
                for &p in &middles {
                    let off = match &old.quadric {
                        Some(q) => q.distance(p).abs(),
                        None => {
                            solidcore::query::api_queries::surface_closest_point(
                                k,
                                &old.surface,
                                p,
                            )?
                            .closest
                            .distance
                        }
                    };
                    on = on && off <= EARLIER_ROUND_NEAR;
                }
                if on {
                    same = Some(old);
                    break;
                }
            }
            match same {
                Some(old) => {
                    for a in &old.carried {
                        b.add_attribute(EntityRef::Face(f), a.make_copy())?;
                    }
                }
                None => new.push(i),
            }
        }
        Ok(Ok::<_, Error>(new))
    })?
}

/// The points a quarter, half and three quarters along `e` of `b`, by its parameter; none for
/// an edge or curve that cannot be read.
fn points_along(k: &Kernel, b: &Brep, e: EdgeId) -> solidcore::Result<Vec<[f64; 3]>> {
    let mut points = Vec::new();
    if let Ok(rec) = b.edge(e) {
        if let Some(c) = rec.curve.as_ref() {
            let (lo, hi) = (rec.interval.min(), rec.interval.max());
            let mid = middle(lo, hi);
            for t in [middle(lo, mid), mid, middle(mid, hi)] {
                if let Some(p) = answer(c.evaluate_point(k, t))? {
                    points.push([p.x, p.y, p.z]);
                }
            }
        }
    }
    Ok(points)
}

/// How near the earlier round a point of one of its edges lies, in [`with_earlier_round`]: an
/// edge with its cap or with another round is a curve fitted within the edge's tolerance. It
/// picks the round to try ([`same_solid`] judges what its removal did) and tells which of the
/// faces made is that round again, never whether the result is right.
const EARLIER_ROUND_NEAR: f64 = 1e-3;

/// How near a face a point lies on it, in [`with_earlier_round`].
const EARLIER_ROUND_ON: f64 = 1e-5;

/// Whether an asked edge that is gone from `body`, through `points`, is left unrounded: a face
/// other than the blend's own (`made`, by index in the native face list) still holds one of the
/// points, or there is no point to judge by. A point off every face was taken by the rounds
/// (or lies in what they filled), and one on a face they made is on a round.
fn left_unrounded(body: &Body, made: &[usize], points: &[[f64; 3]]) -> Result<bool> {
    if points.is_empty() {
        return Ok(true);
    }
    with_body("blend_with_earlier_round", body, |k, b| {
        let faces = b.face_list().to_vec();
        for p in points {
            let p = solidcore::Point3::new(p[0], p[1], p[2]);
            let (mut on_made, mut on_other) = (false, false);
            for (i, &f) in faces.iter().enumerate() {
                if solidcore::query::face::p1::point_on_face(k, b, f, p, EARLIER_ROUND_ON)?
                    .is_some()
                {
                    if made.contains(&i) {
                        on_made = true;
                    } else {
                        on_other = true;
                    }
                }
            }
            if on_other && !on_made {
                return Ok(Ok::<_, Error>(true));
            }
        }
        Ok(Ok(false))
    })?
}

/// Whether `b` is the solid `a` is: their volumes and their areas agree to a part in 1e7, and
/// every point of `on` (the middles of `a`'s edges that `b` was made without) lies on `b`.
fn same_solid(a: &Body, b: &Body, on: &[[f64; 3]]) -> Result<bool> {
    #[allow(
        clippy::float_arithmetic,
        reason = "two of the kernel's measures compared with a tolerance, not a geometric quantity (docs/layers.md)"
    )]
    let agree = |x: f64, y: f64| (x - y).abs() <= 1e-7 * x.abs();
    let (was, is) = (a.mass_properties(1e-8)?, b.mass_properties(1e-8)?);
    if !agree(was.volume, is.volume) || !agree(was.area, is.area) {
        return Ok(false);
    }
    with_body("blend_with_earlier_round", b, |k, b| {
        let faces = b.face_list().to_vec();
        for p in on {
            let p = solidcore::Point3::new(p[0], p[1], p[2]);
            let mut held = false;
            for &f in &faces {
                if solidcore::query::face::p1::point_on_face(k, b, f, p, EARLIER_ROUND_ON)?
                    .is_some()
                {
                    held = true;
                    break;
                }
            }
            if !held {
                return Ok(Ok::<_, Error>(false));
            }
        }
        Ok(Ok(true))
    })?
}

/// The asked blends of [`crossing_in_turns`]: the edges at `edges` (through `order`, or the
/// body's own edge order), `each` the size of each, and optional per-edge turns.
#[derive(Clone, Copy)]
struct Asked<'a> {
    order: Option<&'a crate::Order>,
    edges: &'a [usize],
    each: &'a [f64],
    edge_turns: &'a [EdgeTurn],
}

/// The attribute id of the faces a turn of [`crossing_in_turns`] made, below [`PICKED_ID`] and
/// the kernel's own separate-End mark (`ids::USER_1 - 2`).
const TURN_MADE_ID: u64 = ids::USER_1 - 3;

/// The faces a turn of [`crossing_in_turns`] made, marked through the later turns.
#[derive(Debug, Clone, PartialEq)]
struct TurnMade;

impl AttributeHandlers for TurnMade {}

/// Whether `refused` is a corner's refusal of a convex and a concave round that end opposite each
/// other at a vertex of four edges
/// ([`solidcore::blend::fillet_corner::p3::MIXED_CORNER_OF_FOUR_EDGES`]).
fn refused_as_mixed_corner(refused: &Error) -> bool {
    matches!(refused, Error::Unsupported(why) if *why == solidcore::blend::fillet_corner::p3::MIXED_CORNER_OF_FOUR_EDGES)
}

/// Rounds that only touch each other at a corner, for [`crossing_in_turns`].
struct Touching {
    /// The place that stands for each edge's group, built in one turn ([`CornerTouches::group`]).
    group: Vec<usize>,
    /// Whether each edge is an inside (concave) one. The turns with the outside edges come first:
    /// the inside round then ends on what the outside one left of the faces past the corner. The
    /// other way round the outside round is refused at more sizes.
    inside: Vec<bool>,
}

/// Which of the body's edges at `edges` (through `order`, or its own edge order) only touch each
/// other at a corner ([`corner_touches`]), and which of them are inside edges. `None` where none
/// do, or where an inside edge touches an outside one and `mixed` does not ask for those.
///
/// # Errors
/// The kernel's, from reading the body.
fn touching_at_corners(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    kind: Blend,
    mixed: bool,
) -> Result<Option<(CornerTouches, Vec<bool>)>> {
    let Some(places) = native_places(body, order, edges)? else {
        return Ok(None);
    };
    measure_body("blend_in_turns", body, |k, b| {
        let native = b.edge_list();
        let picked: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
        let Some(picked) = picked else {
            return Ok(None);
        };
        let mut inside = Vec::with_capacity(picked.len());
        for &e in &picked {
            inside.push(is_concave_edge(k, b, e)?);
        }
        // (tangency-labs/solidcraft#12925) an inside and an outside chamfer are apart even with a
        // wall in common: the other order must make the same part ([`crossing_in_turns`])
        let sides = if kind == Blend::Chamfer {
            &inside[..]
        } else {
            &[]
        };
        let touches = corner_touches(k, b, &picked, BAND_CHAIN_TANGENCY, sides)?;
        if !mixed
            && touches
                .pairs
                .iter()
                .any(|&[i, j]| inside.get(i) != inside.get(j))
        {
            return Ok(None);
        }
        Ok((!touches.pairs.is_empty()).then_some((touches, inside)))
    })
}

/// The attribute id, on [`TurnMade`], of a piece's faces that its join onto a round must leave
/// nothing of ([`fill_to_mitre`]).
const HIDDEN_ID: u64 = ids::USER_1 - 12;

/// The rounds of `asked` whose bands the kernel found crossing only past free ends of their edges
/// (`crossing`, each pair by its places in `asked.edges`; #22798), or the chamfers whose bands meet
/// near them (#19967: [`Turned::whole`], a tangent chain in one turn), or the blends whose edges
/// only touch at a corner ([`touching_at_corners`]: `touching`, each of its groups in one turn),
/// built in turns on a copy of
/// `body`: no two that cross in one turn, each turn a blend of its own on what the earlier ones
/// left, as [`blend`] builds it, with `options`. Two neighbouring rounds on the top of a block
/// whose corners a sphere trims share no vertex, so no corner trims them where their rails, run on
/// past the edges' ends, cross on the top face. Built in turn, the later one is cut where it
/// crosses the earlier one: the two meet in their mitre, the curve where their surfaces cross,
/// ended on the face beyond (the sphere). The kernel notes only crossings past free ends of both
/// edges, so neither round's ball, along its own edge, rolls on what the other takes off, and the
/// result is `body` less both rounds' removal regions whichever goes first.
///
/// Each asked edge takes the first turn that none of the rounds it crosses has taken, in the
/// body's own edge order (so the turns do not depend on the order of selection). Every edge
/// carries its asked edge's tag ([`Picked`]) through the turns, and a turn rounds the edges
/// carrying its asked edges' tags, each at its radius; the faces each turn made are marked
/// ([`TurnMade`]) and returned, as [`Blended::made`], by index in the result's face list.
/// `body` takes the result. `None`, `body` untouched, where an asked edge is not found again,
/// fewer than two turns are needed, or a turn is refused in both orders
/// of the turns (the body's, then the other way round: [`in_turns`]).
///
/// Chamfers of `touching` are answered only where both orders build and leave the same volume
/// (tangency-labs/solidcraft#12925): where the first one's bevel takes a piece of a wall the
/// second one is measured on, the second one's bevel moves, and neither order is the one asked.
///
/// # Errors
/// The kernel's errors from tagging and reading the copies; a turn's cancellation.
fn crossing_in_turns(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
    crossing: &[[usize; 2]],
    touching: Option<Touching>,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    #[cfg(test)]
    if let Some(edit) = AFTER_IN_TURNS_COPY.with(std::cell::Cell::take) {
        edit(body);
    }
    let Some(places) = native_places(&snapshot, copied_order.as_ref(), edges)? else {
        return Ok(None);
    };
    // (#19967) a chamfer's tangent chain is one turn: an edge of it alone cannot end its
    // chamfer where the chain runs on
    let both_orders = kind == Blend::Chamfer && touching.is_some();
    let (group, inside) = touching.map_or((None, Vec::new()), |t| (Some(t.group), t.inside));
    let chain_of = if group.is_some() {
        group
    } else if kind == Blend::Chamfer {
        ask_body("blend_in_turns", &snapshot, |k, b| {
            let native = b.edge_list().to_vec();
            let at: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
            let Some(at) = at else {
                return Ok(Ok::<_, Error>(None));
            };
            Ok(Ok(Some(chains_among(k, b, &at, BAND_CHAIN_TANGENCY)?)))
        })??
    } else {
        Some(Vec::new())
    };
    let Some(chain_of) = chain_of else {
        return Ok(None);
    };
    let chain = |i: usize| chain_of.get(i).copied().unwrap_or(i);
    if crossing.iter().any(|&[a, b]| chain(a) == chain(b)) {
        return Ok(None);
    }
    let is_inside = |i: usize| inside.get(i).copied().unwrap_or(false);
    let mut by_place: Vec<usize> = (0..edges.len()).collect();
    by_place
        .sort_unstable_by_key(|&i| (is_inside(i), places.get(i).copied().unwrap_or(usize::MAX)));
    let mut turn_of: Vec<Option<usize>> = vec![None; edges.len()];
    for &i in &by_place {
        if turn_of.get(i).copied().flatten().is_some() {
            continue;
        }
        let members: Vec<usize> = (0..edges.len()).filter(|&j| chain(j) == chain(i)).collect();
        let mut taken: Vec<usize> = Vec::new();
        // an inside edge's turn comes after those of all outside edges it touches
        let mut from = 0;
        for &[a, b] in crossing {
            let (own, other) = if members.contains(&a) {
                (a, b)
            } else if members.contains(&b) {
                (b, a)
            } else {
                continue;
            };
            if let Some(turn) = turn_of.get(other).copied().flatten() {
                taken.push(turn);
                if is_inside(own) && !is_inside(other) {
                    from = from.max(turn + 1);
                }
            }
        }
        // at most as many turns are taken as it has crossings, so one is free
        let first = (from..=from + taken.len()).find(|t| !taken.contains(t));
        for j in members {
            if let (Some(slot), Some(first)) = (turn_of.get_mut(j), first) {
                *slot = Some(first);
            }
        }
    }
    // (tangency-labs/solidcraft#43921) two inside edges end to end at a corner, a funnel's sloping
    // one and its outlet's upright one: the upright's round ends on both sloping walls, as it does
    // where it is asked alone
    let mut paired = vec![false; edges.len()];
    for &[a, b] in crossing {
        if is_inside(a) && is_inside(b) {
            for (i, pair) in paired.iter_mut().enumerate() {
                *pair |= i == a || i == b;
            }
        }
    }
    let turns = turn_of.iter().flatten().max().map_or(0, |&t| t + 1);
    if turns < 2 {
        return Ok(None);
    }
    // the turns in the body's order, else the other way round: the result is the same either
    // way, but where the rounds only just cross, the later turn's blend can refuse one order
    // and build the other (a round 0.01 past the size at which the bands meet)
    // (solidcraft#37439) or build it with a speck of an edge beside the crossing: then the other
    // order is built too, and the body with fewer edges is the answer
    let forward: Vec<usize> = (0..turns).collect();
    let backward: Vec<usize> = (0..turns).rev().collect();
    let mut held: Option<(Body, Vec<usize>)> = None;
    for sequence in [forward, backward] {
        let turned = Turned {
            places: &places,
            turn_of: &turn_of,
            build: TurnBuild::Blend {
                kind,
                each,
                edge_turns,
                options,
            },
            caps: None,
            whole: kind == Blend::Chamfer,
            strips: 0,
            measured: false,
            tag: PICKED_ID,
            alone: false,
            later_contact: LaterContact::Allow,
            onto_earlier: OntoEarlier::Allowed,
            feet: if paired.contains(&true) {
                TurnFeet::OnBothFlats { must: &paired }
            } else {
                TurnFeet::AsMade
            },
        };
        let built = match in_turns(&snapshot, turned, &sequence) {
            // the other order is only a comparison: out of work, the one already built stands
            Err(Error::OutOfFuel { .. }) if held.is_some() && !both_orders => break,
            built => built?,
        };
        let Some((out, made, _)) = built else {
            if both_orders {
                return Ok(None);
            }
            continue;
        };
        if both_orders {
            if let Some((first, _)) = &held {
                let volumes = [first.volume(1e-12)?, out.volume(1e-12)?];
                if !solidcore::blend::run_out::same_volume(volumes[0], volumes[1]) {
                    return Ok(None);
                }
            } else {
                held = Some((out, made));
            }
            continue;
        }
        if let Some((first, _)) = &held {
            if out.counts()?[1] < first.counts()?[1] {
                held = Some((out, made));
            }
        } else {
            let specks = speck_edges(&out, each)? > speck_edges(&snapshot, each)?;
            held = Some((out, made));
            if !specks {
                break;
            }
        }
    }
    let Some((out, made)) = held else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    }))
}

/// How many specks of an edge `body` has beside blends of the sizes `each`
/// ([`solidcore::query::edge::speck_edges`]).
///
/// # Errors
/// The kernel's errors from reading the body.
fn speck_edges(body: &Body, each: &[f64]) -> Result<usize> {
    read_body("speck_edges", body, |_, b| {
        solidcore::query::edge::speck_edges(b, each)
    })
}

/// Which side of an edge its round is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// An inside edge: its round adds material.
    Concave,
    /// An outside edge: its round takes material off.
    Convex,
}

/// The rounds of `asked` built in two turns, those of one side first, as `sides` orders them:
/// inside edges first where a convex band passes a concave foot's end (a failed generated-edge
/// map), outside edges first where the two overlap on the wall between them.
/// A tangent chain or a shared vertex must never be split between those turns. `None`, `body`
/// untouched, where the picks are all of one side, a turn is refused, or the turns leave some
/// of a picked edge sharp ([`left_sharp`]). `alone`: each turn builds as a round asked alone does
/// ([`Turned::alone`]). `onto_earlier`: whether the second turn may roll onto a lone round of the
/// first.
fn sides_in_turns(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
    sides: [Side; 2],
    alone: bool,
    onto_earlier: OntoEarlier,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let Some(places) = native_places(body, order, edges)? else {
        return Ok(None);
    };
    let turn_of = measure_body("blend_sides_in_turns", body, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(None));
        };
        let chains = chains_among(k, b, &picked, BAND_CHAIN_TANGENCY)?;
        let mut turns = Vec::new();
        let mut ends = Vec::new();
        for &e in &picked {
            let side = if is_concave_edge(k, b, e)? {
                Side::Concave
            } else {
                Side::Convex
            };
            turns.push(sides.iter().position(|&s| s == side));
            let (a, z) = edge::start_end_vertices(b, e)?;
            ends.push([a, z]);
        }
        if !turns.contains(&Some(0)) || !turns.contains(&Some(1)) {
            return Ok(Ok(None));
        }
        for (i, mine) in ends.iter().enumerate() {
            for (j, other) in ends.iter().enumerate().skip(i + 1) {
                if turns.get(i) != turns.get(j)
                    && (chains.get(i) == chains.get(j)
                        || mine.iter().flatten().any(|v| other.contains(&Some(*v))))
                {
                    return Ok(Ok(None));
                }
            }
        }
        Ok(Ok(Some(turns)))
    })??;
    let Some(turn_of) = turn_of else {
        return Ok(None);
    };
    let turned = Turned {
        places: &places,
        turn_of: &turn_of,
        build: TurnBuild::Blend {
            kind: Blend::Round,
            each,
            edge_turns,
            options,
        },
        caps: None,
        whole: false,
        strips: 0,
        measured: false,
        tag: SIDE_PICKED_ID,
        alone,
        later_contact: if sides == [Side::Concave, Side::Convex] {
            LaterContact::KeepApart
        } else {
            LaterContact::Allow
        },
        onto_earlier,
        feet: TurnFeet::AsMade,
    };
    let Some((out, made, seen)) = in_turns(body, turned, &[0, 1])? else {
        return Ok(None);
    };
    // the last word: a chain is rounded whole or not at all
    if left_sharp(body, &places, &out)?.is_some() {
        return Ok(None);
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    }))
}

/// Which of the edges of `body` at `places` in its edge list, as the first one's place in
/// `places`, a sharp edge of `out` still runs along: that edge did not get its blend, or not
/// along its whole length. A blend takes an outside edge off the surface and buries an inside
/// one, so no point of a blended edge is left on a crease; an edge a neighbouring blend consumed
/// leaves none either. A piece left sharp lies on its edge, so it holds the edge's middle or has
/// its own middle on the edge, and a quarter point of one of the two lies on the other: an edge
/// that only crosses there is none.
///
/// # Errors
/// The kernel's, reading the copies and dropping the points onto the edges.
fn left_sharp(body: &Body, places: &[usize], out: &Body) -> Result<Option<usize>> {
    left_sharp_before(body, places, out, |_, _| false)
}

/// [`left_sharp`], but a piece whose ends and middle all lie past the end of its edge's blend does
/// not count: `past` says so of a point and of the edge at that place in `places`.
///
/// # Errors
/// Those of [`left_sharp`].
fn left_sharp_before(
    body: &Body,
    places: &[usize],
    out: &Body,
    past: impl Fn(usize, Vec3) -> bool,
) -> Result<Option<usize>> {
    // each asked edge's inner points
    let asked = measure_body("blend_left_sharp", body, |k, b| {
        let native = b.edge_list().to_vec();
        let mut asked = Vec::new();
        for &p in places {
            let Some(&e) = native.get(p) else {
                return Ok(Err(Error::Exception));
            };
            asked.push((e, inner_points(k, b, e)?));
        }
        Ok(Ok::<_, Error>(asked))
    })??;
    // each of the result's edges: its inner points, and for each asked edge whether it holds
    // that edge's middle and a quarter point of it
    let theirs = measure_body("blend_left_sharp", out, |k, b| {
        let mut theirs = Vec::new();
        for e in b.edge_list().to_vec() {
            // (an edge without a curve lies along none)
            if edge::curve(b, e)?.is_none() {
                theirs.push(None);
                continue;
            }
            let mut holds = Vec::new();
            for (_, [first, middle, last]) in &asked {
                let through = runs_through(k, b, e, *middle)?;
                holds.push((
                    through,
                    through && (runs_through(k, b, e, *first)? || runs_through(k, b, e, *last)?),
                ));
            }
            theirs.push(Some((inner_points(k, b, e)?, holds)));
        }
        Ok(Ok::<_, Error>(theirs))
    })??;
    // those along each asked edge
    let along = measure_body("blend_left_sharp", body, |k, b| {
        let mut along = vec![Vec::new(); asked.len()];
        for (i, theirs) in theirs.iter().enumerate() {
            let Some(([first, middle, last], holds)) = theirs else {
                continue;
            };
            let (first, middle, last) = (*first, *middle, *last);
            for ((&(e, _), &(through, more)), along) in asked.iter().zip(holds).zip(&mut along) {
                if (through || runs_through(k, b, e, middle)?)
                    && (more || runs_through(k, b, e, first)? || runs_through(k, b, e, last)?)
                {
                    along.push(i);
                }
            }
        }
        Ok(Ok::<_, Error>(along))
    })??;
    measure_body("blend_left_sharp", out, |k, b| {
        let native = b.edge_list().to_vec();
        for (asked, along) in along.iter().enumerate() {
            for &i in along {
                let Some(&e) = native.get(i) else {
                    return Ok(Err(Error::Exception));
                };
                // an edge not proved smooth counts as sharp, one whose faces cannot be read
                // there (an edge use without a pcurve, after a boolean) too
                if !matches!(
                    solidcore::query::tangent_edge::tangent_all_along(k, b, e, TURN_OVER_ANGLE),
                    Ok(Some(solidcore::query::tangent_edge::Tangency::Tangent))
                ) && !past_all_along(k, b, e, |p| past(asked, p))?
                {
                    return Ok(Ok::<_, Error>(Some(asked)));
                }
            }
        }
        Ok(Ok(None))
    })?
}

/// Whether `past` holds at both ends and the middle of `e`, an edge with a curve.
fn past_all_along(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    past: impl Fn(Vec3) -> bool,
) -> solidcore::Result<bool> {
    let interval = edge::interval(b, e)?;
    let curve =
        edge::curve(b, e)?.ok_or_else(|| SolidError::null_pointer("ops::blend::past_all_along"))?;
    let middle = half_way(interval.min(), interval.max());
    for t in [interval.min(), middle, interval.max()] {
        if !past(curve.evaluate_point(k, t)?) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The points a quarter, half and three quarters of the way along `e`'s interval, each with the
/// edge's tolerance.
fn inner_points(k: &Kernel, b: &Brep, e: EdgeId) -> solidcore::Result<[(Vec3, f64); 3]> {
    let interval = edge::interval(b, e)?;
    let curve =
        edge::curve(b, e)?.ok_or_else(|| SolidError::null_pointer("ops::blend::inner_points"))?;
    let (middle, tolerance) = middle_of(k, b, e)?;
    let half = half_way(interval.min(), interval.max());
    Ok([
        (
            curve.evaluate_point(k, half_way(interval.min(), half))?,
            tolerance,
        ),
        (middle, tolerance),
        (
            curve.evaluate_point(k, half_way(half, interval.max()))?,
            tolerance,
        ),
    ])
}

/// The point half way along `e`'s interval, with the edge's tolerance.
fn middle_of(k: &Kernel, b: &Brep, e: EdgeId) -> solidcore::Result<(Vec3, f64)> {
    let interval = edge::interval(b, e)?;
    let curve =
        edge::curve(b, e)?.ok_or_else(|| SolidError::null_pointer("ops::blend::middle_of"))?;
    let point = curve.evaluate_point(k, half_way(interval.min(), interval.max()))?;
    Ok((point, edge::tolerance(b, e)?))
}

/// Whether `e` passes through `point`, within the wider of its tolerance, the point's edge's and
/// the body's.
fn runs_through(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    (point, tolerance): (Vec3, f64),
) -> solidcore::Result<bool> {
    let reach = tolerance.max(edge::tolerance(b, e)?).max(b.tolerance());
    Ok(solidcore::query::edge::closest_point(k, b, e, point)?
        .is_some_and(|near| near.distance <= reach))
}

/// (#26813) The rounds of `asked` built in two steps where their chain passes a vertex at
/// which two plane faces only touch ([`touching_plan`]): a cone cut by an upright flat that
/// just touches its top rim, the flat's outline and the rim rounded as one tangent chain.
/// Four picked edges leave that vertex along one line, the line the flat and the top cross
/// in, and the faces between them close to points there. The ball rolling along either edge
/// meets the other plane before it reaches the vertex, so the two rounds stop at the ball
/// that touches all three faces, one either side of the vertex, and between those two balls
/// the round is the ball rolling on the two planes alone: a cylinder along their line, which
/// no edge of the body asks for. Blended in one session the four rounds meet at the vertex
/// in a corner no rolling ball makes, and build, fail the result's check or are refused as
/// the radius changes.
///
/// So that cylinder is cut first, on a copy: the sliver between the two planes and the
/// cylinder, swept along the line as far as the four edges reach, is taken off as a boolean
/// difference. Then the chain is rounded on what is left: each asked edge is what the cut
/// left of it (found again by its tag, [`Picked`]), and the cylinder's two end edges join
/// them at the same radius, where the chain's ball is the ball that touches all three faces.
/// Rounding a convex body's edges with one ball is its opening by that ball, and the opening
/// of an intersection is the opening of the intersection with one part opened first, so the
/// two steps build the body one rolling ball leaves (the kernel's `blend::touching_faces`).
/// `body` takes the result; the cylinder's face is among [`Blended::made`].
///
/// `None`, `body` untouched, where no vertex is planned (the rounds are then built together,
/// as before).
///
/// # Errors
/// The refusal of the chain's rounds on the cut body, which is the answer: it names what does
/// not fit. [`Error::CornerUnsupported`] at a planned vertex whose cylinder is not cut: the
/// difference fails or leaves something else than the cylinder as one face between its two
/// rails with two end edges, or an asked edge is not found again. The rounds are not built
/// together there: that corner is not the rolling ball's, and builds or fails the result's
/// check as the radius changes. A cancellation, and the session running out of fuel.
fn touching_faces_first(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let stop = |e: &Error| matches!(e, Error::Cancelled | Error::OutOfFuel { .. });
    let picked = read_held("blend_touching_faces", body, |_, held| {
        let native = held.edge_list();
        let edge_order = order.map_or(native, |o| o.edges.as_slice());
        let places: Option<Vec<usize>> = edges
            .iter()
            .map(|&i| {
                let e = edge_order.get(i)?;
                native.iter().position(|n| n == e)
            })
            .collect();
        Ok(places.map(|places| (places, held.edits())))
    })?;
    let Some((places, seen)) = picked else {
        return Ok(None);
    };
    // the copy keeps the order: an edge's place in it is its place in the body
    let planned = measure_body("blend_touching_faces", body, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(Vec::new()));
        };
        Ok(Ok(touching_plan(k, b, &picked, each, TURN_OVER_ANGLE)?))
    });
    let rounds: Vec<TouchingRound> = planned??;
    // past the plan, the cylinder is cut or the corner is refused where it stands, with
    // what stopped the cut where a routine's error did
    let not_cut = |round: &TouchingRound, cause: Option<&Error>| {
        let mut why = String::from(
            "two flat faces only touch at this corner, and the round between them, which \
             the edges' rounds end on, could not be cut ahead of them",
        );
        if let Some(cause) = cause {
            why.push_str(" (");
            why.push_str(&cause.to_string());
            why.push(')');
        }
        Error::CornerUnsupported {
            why: Some(why),
            at: Some([round.at.x, round.at.y, round.at.z]),
        }
    };
    let Some(first_round) = rounds.first() else {
        return Ok(None);
    };
    let (mut out, copy_seen) = body.copy_counted()?;
    if copy_seen != seen {
        return Err(Error::ChangedMeanwhile);
    }
    with_body("blend_touching_faces", &out, |_, b| {
        let native = b.edge_list().to_vec();
        for (i, place) in places.iter().enumerate() {
            let Some(&e) = native.get(*place) else {
                return Ok(Err(Error::Exception));
            };
            b.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(PICKED_ID, Behavior::Copy, Picked(i)),
            )?;
        }
        Ok(Ok(()))
    })??;
    // the faces of `body` that carry the mark of a face a cut made
    let marked = |body: &Body| -> Result<usize> {
        with_body("blend_touching_faces", body, |_, b| {
            let mut n = 0_usize;
            for &f in b.face_list() {
                if b.entity_attributes(EntityRef::Face(f))
                    .iter()
                    .any(|(_, a)| a.attribute_id() == TURN_MADE_ID)
                {
                    n = n.saturating_add(1);
                }
            }
            Ok(Ok::<_, Error>(n))
        })?
    };
    for (nth, round) in rounds.iter().enumerate() {
        let xyz = |v: Vec3| [v.x, v.y, v.z];
        let [first, second] = round.tangent_points;
        let section = [
            crate::sweep::Curve::Line {
                start: xyz(round.corner),
                end: xyz(first),
            },
            crate::sweep::Curve::Arc {
                center: xyz(round.centre),
                axis: xyz(round.axis),
                reference: xyz(round.reference),
                radius: round.radius,
                start: 0.0,
                end: round.sweep,
            },
            crate::sweep::Curve::Line {
                start: xyz(second),
                end: xyz(round.corner),
            },
        ];
        let sliver = crate::sweep::extrude(
            &section,
            xyz(round.axis),
            round.length,
            0.0,
            crate::sweep::DraftCorner::default(),
            true,
        );
        // every face of the sliver marked: what the cut leaves of them carries the mark
        let sliver = sliver.and_then(|sliver| {
            with_body("blend_touching_faces", &sliver, |_, b| {
                for f in b.face_list().to_vec() {
                    b.add_attribute(
                        EntityRef::Face(f),
                        Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
                    )?;
                }
                Ok(Ok::<_, Error>(()))
            })??;
            Ok(sliver)
        });
        let cut = sliver.and_then(|sliver| {
            crate::boolean::boolean_with(
                out,
                sliver,
                crate::boolean::BooleanOp::Subtract,
                options.contract,
            )
        });
        out = match cut {
            Ok(Some(cut)) => cut,
            Ok(None) => return Err(not_cut(round, None)),
            Err(e) if stop(&e) => return Err(e),
            Err(e) => return Err(not_cut(round, Some(&e))),
        };
        // the sliver holds nothing but the wedge between the two faces: of its faces the cut
        // leaves the cylinder's and no other. Material of the body that enters the sliver
        // elsewhere (through an end of it, on a body that is not convex there) would be cut
        // away with it, and leaves a piece of the sliver's end or of its flat sides behind
        if marked(&out)? != nth.saturating_add(1) {
            return Err(not_cut(round, None));
        }
    }
    // the chain on the cut body: what is left of each asked edge, and each cylinder's ends
    let found = with_body("blend_touching_faces", &out, |_, b| {
        let native = b.edge_list().to_vec();
        let (mut at, mut sizes, mut turns) = (Vec::new(), Vec::new(), Vec::new());
        let mut of: Vec<usize> = Vec::new();
        for i in 0..places.len() {
            let mut left = false;
            for (place, &e) in native.iter().enumerate() {
                if picked_on(b, e).is_none_or(|(_, p)| p != i) {
                    continue;
                }
                at.push(place);
                of.push(i);
                sizes.push(each.get(i).copied().unwrap_or(0.0));
                if let Some(&et) = edge_turns.get(i) {
                    turns.push(et);
                }
                left = true;
            }
            if !left {
                return Ok(Ok::<_, Error>(Err(first_round)));
            }
        }
        let end_turn = turns.iter().max_by_key(|et| et.group).copied();
        for round in &rounds {
            let Some((face, ends)) = round_face(b, round)? else {
                return Ok(Ok(Err(round)));
            };
            for e in ends {
                let Some(place) = native.iter().position(|&n| n == e) else {
                    return Ok(Ok(Err(round)));
                };
                if at.contains(&place) {
                    return Ok(Ok(Err(round)));
                }
                at.push(place);
                sizes.push(round.radius);
                if let Some(et) = end_turn {
                    turns.push(et);
                }
            }
            // the cylinder's face is the one the cut left of the sliver's
            if !b
                .entity_attributes(EntityRef::Face(face))
                .iter()
                .any(|(_, a)| a.attribute_id() == TURN_MADE_ID)
            {
                return Ok(Ok(Err(round)));
            }
        }
        // the marks of the asked edges off: the chain's blend marks its own picks
        untagged(b)?;
        Ok(Ok(Ok((at, of, sizes, turns))))
    })??;
    let (at, of, sizes, turns) = match found {
        Ok(found) => found,
        Err(round) => return Err(not_cut(round, None)),
    };
    let rounded = blend_impl_in(
        &out,
        None,
        Blend::Round,
        &at,
        &sizes,
        &turns,
        &[],
        Corners::Filled,
        options,
        InTurn::Yes,
    )?;
    // the marks off; the faces the rounds made and the cylinders', by index
    let made = with_body("blend_touching_faces", &out, |_, b| {
        let mut made = rounded.made.clone();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == TURN_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() && !made.contains(&i) {
                made.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        made.sort_unstable();
        Ok(Ok::<_, Error>(made))
    })??;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    // an asked edge is dropped where a larger round took all that the cut left of it
    let dropped = (0..edges.len())
        .map(|i| {
            of.iter()
                .zip(&rounded.dropped)
                .filter(|&(&o, _)| o == i)
                .all(|(_, &d)| d)
        })
        .collect();
    Ok(Some(Blended {
        dropped,
        holes: Vec::new(),
        made,
    }))
}

#[cfg(test)]
thread_local! {
    /// An edit of the body made once, right after [`rims_before_feet`] read the picks' places, as
    /// another thread's could be (unit tests only).
    static AFTER_RIM_PLACES: std::cell::Cell<Option<fn(&Body)>> =
        const { std::cell::Cell::new(None) };
}

/// The rounds of `asked` built in two turns where a convex rim among them touches the concave
/// foot of a wall on its face and runs on past it, the foot asked too ([`touching_rim_plan`]):
/// the rims of a bar and the foot of a post as wide as the bar, away from the bar's end. The
/// first turn rounds the picked chain's convex edges, cut off by the wall carried on down
/// ([`round_into_wall::blend_into_walls`], which every such rim comes to: its face closes to a
/// point at the foot); the second everything else, what is left of the foot with the first
/// rounds' end arcs on the wall ([`concave_chain`]), each at the size of the foot it continues.
/// The end arcs of the two sides end at one point, where the foot's round dies out: no corner is
/// built over the touch. An asked edge of which the first turn left nothing is rounded over by
/// the foot's round, so none is dropped. `body` takes the result; `None`, `body` untouched, where
/// nothing is planned.
///
/// # Errors
/// The plan's; a turn's refusal, which is the blend's: no other construction builds that vertex;
/// [`Error::ChangedMeanwhile`], `body` as the other call left it, where another call edited it.
fn rims_before_feet(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    const CALL: &str = "blend_rims_before_feet";
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    // the picks' places, with the body's count of edits: the copies below must be of the body as
    // it was here, or the places would name other edges
    let picked = read_held(CALL, body, |_, held| {
        let native = held.edge_list();
        let edge_order = order.map_or(native, |o| o.edges.as_slice());
        let places: Option<Vec<usize>> = edges
            .iter()
            .map(|&i| {
                let e = edge_order.get(i)?;
                native.iter().position(|n| n == e)
            })
            .collect();
        Ok(places.map(|places| (places, held.edits())))
    })?;
    let Some((places, seen)) = picked else {
        return Ok(None);
    };
    #[cfg(test)]
    if let Some(edit) = AFTER_RIM_PLACES.with(std::cell::Cell::take) {
        edit(body);
    }
    let first = measure_body(CALL, body, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(None));
        };
        // a plan that cannot be read is none: the blend goes on as without it
        let plan = touching_rim_plan(k, b, &picked, TURN_OVER_ANGLE);
        Ok(Ok(solidcore::error::ignored(plan)?.flatten()))
    })??;
    let Some(first) = first else {
        return Ok(None);
    };
    let (out, copied) = body.copy_counted()?;
    if copied != seen {
        return Err(Error::ChangedMeanwhile);
    }
    let plain = out.copy()?;
    let (mut at, mut sizes, mut turns) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (&place, &size)) in places.iter().zip(each).enumerate() {
        if first.get(i) == Some(&true) {
            at.push(place);
            sizes.push(size);
            turns.extend(edge_turns.get(i));
        }
    }
    // the caller's judge is asked of the body it keeps, after the second turn
    let rims = blend_impl_in(
        &out,
        None,
        Blend::Round,
        &at,
        &sizes,
        &turns,
        &[],
        Corners::Filled,
        BlendOptions {
            judge: None,
            ..options
        },
        InTurn::No,
    )?;
    // what the rims left of the other edges: the edges whose middles lie on them
    let left = with_body(CALL, &out, |k, b| {
        let faces = b.face_list().to_vec();
        for i in &rims.made {
            if let Some(&f) = faces.get(*i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
                )?;
            }
        }
        let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b);
        Ok(Ok::<_, Error>((middles(k, b)?, tolerance)))
    })??;
    let (left, tolerance) = left;
    let others: Vec<usize> = (0..places.len())
        .filter(|&i| first.get(i) == Some(&false))
        .collect();
    let of = measure_body_taken(CALL, plain, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = others
            .iter()
            .map(|&i| places.get(i).and_then(|&p| native.get(p)).copied())
            .collect();
        let Some(picked) = picked else {
            return Ok(Err(Error::Exception));
        };
        Ok(Ok(lying_on(k, b, &picked, &left, tolerance)?))
    })??;
    let feet = with_body(CALL, &out, |k, b| {
        let native = b.edge_list().to_vec();
        let mut chain: Vec<(EdgeId, usize)> = Vec::new();
        let mut concave = Vec::new();
        for ((&e, lies_on), middle) in native.iter().zip(&of).zip(&left) {
            let Some(&i) = lies_on.and_then(|i| others.get(i)) else {
                continue;
            };
            chain.push((e, i));
            if middle.is_some_and(|(_, concave)| concave) {
                concave.push(e);
            }
        }
        let made: Vec<FaceId> = {
            let faces = b.face_list();
            rims.made
                .iter()
                .filter_map(|&i| faces.get(i).copied())
                .collect()
        };
        // the rims' end arcs on the walls, each with the foot it runs on from
        let grown = concave_chain(k, b, &concave, &made, &[])?;
        let mut waiting: Vec<EdgeId> = grown
            .into_iter()
            .filter(|e| chain.iter().all(|(c, _)| c != e))
            .collect();
        let mut next = 0;
        while let Some(&(e, i)) = chain.get(next) {
            next += 1;
            let (start, end) = edge::start_end_vertices(b, e)?;
            let mut still = Vec::new();
            for w in waiting {
                let (from, to) = edge::start_end_vertices(b, w)?;
                let joined = [from, to]
                    .into_iter()
                    .flatten()
                    .any(|v| Some(v) == start || Some(v) == end);
                if joined && concave.contains(&e) {
                    chain.push((w, i));
                    concave.push(w);
                } else {
                    still.push(w);
                }
            }
            waiting = still;
        }
        let at: Option<Vec<(usize, usize)>> = chain
            .iter()
            .map(|&(e, i)| Some((native.iter().position(|&n| n == e)?, i)))
            .collect();
        Ok(at.ok_or(Error::Exception))
    })??;
    let at: Vec<usize> = feet.iter().map(|&(place, _)| place).collect();
    let sizes: Vec<f64> = feet
        .iter()
        .filter_map(|&(_, i)| each.get(i).copied())
        .collect();
    let turns: Vec<EdgeTurn> = feet
        .iter()
        .filter_map(|&(_, i)| edge_turns.get(i).copied())
        .collect();
    let foot = blend_impl_in(
        &out,
        None,
        Blend::Round,
        &at,
        &sizes,
        &turns,
        &[],
        Corners::Filled,
        options,
        InTurn::No,
    )?;
    // the marks off; the faces both turns made, by index
    let made = with_body(CALL, &out, |_, b| {
        let mut made = foot.made.clone();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == TURN_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() && !made.contains(&i) {
                made.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        made.sort_unstable();
        Ok(Ok::<_, Error>(made))
    })??;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    }))
}

/// (#27832) The rounds of `asked` built in two turns where their chain passes a vertex at
/// which its side wall has no height ([`pinched_wall_plan`]): a window's side wall that a
/// joined ring's ridge just reaches, so the wall is left in two plane parts (two faces, or one
/// whose outline touches itself) that only touch at a point of the edge the round follows. Five edges meet there, two of them rounded, a
/// vertex no corner kind builds, and no smaller radius fits, since the room on the wall goes
/// to nothing at the vertex. Each side of the chain alone ends at the vertex as the End of one
/// edge does: its rail on the wall stops where it meets the face standing in front of the wall,
/// and that face, carried on behind the wall, closes the round. So the chain either side of
/// the vertex is a blend of its own ([`in_turns`], the edges found again by their tags,
/// `options` the options of both), the second on what the first left: the body with its edge
/// rounded, less what the faces in front of the wall, carried on, keep. The turns are tried
/// in the plan's order, then the other way round: which End builds on the body as it is
/// depends on the faces there (on a revolved ring's cones only one order does).
///
/// `body` takes the result only if nothing has opened it to change since the turns' copy was
/// taken ([`Body::take_from_unchanged`]). `None`, `body` untouched, where no vertex is planned.
/// `Some(Err)`, `body` untouched, where one is and the turns build in neither order: the
/// refusal of a side that is too large alone ([`Error::TooLarge`], else [`Error::is_no_room`]'s),
/// else [`Error::CornerUnsupported`] naming the first planned vertex and why.
///
/// # Errors
/// A turn's cancellation, and the session running out of fuel; the kernel's errors from the
/// plan; [`Error::ChangedMeanwhile`], `body` as the other call left it, where another call
/// changed `body` while the turns were built.
fn pinched_wall_in_turns(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Result<Blended>>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let Some(places) = native_places(body, order, edges)? else {
        return Ok(None);
    };
    // the copy keeps the order: an edge's place in it is its place in the body
    let planned = measure_body("blend_pinched_wall", body, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(None));
        };
        // (tangency-labs/solidcore#3314) else a chain whose edges run on into each other at a
        // vertex where their rounds would meet in a step: the same two turns, split there
        if let Some(plan) = pinched_wall_plan(k, b, &picked, TURN_OVER_ANGLE)? {
            return Ok(Ok(Some((plan, false))));
        }
        Ok(Ok(
            run_on_step_plan(k, b, &picked, each, TURN_OVER_ANGLE)?.map(|plan| (plan, true))
        ))
    });
    let Some((PinchedWall { pinches, turn_of }, run_on)) = planned?? else {
        return Ok(None);
    };
    let Some(first) = pinches.first() else {
        return Ok(None);
    };
    let turn_of: Vec<Option<usize>> = turn_of.into_iter().map(Some).collect();
    // a run-on's order is the plan's, decided from the geometry (turn 0 first); a pinched
    // wall's turns are tried in the plan's order, then the other way round
    let sequences: &[[usize; 2]] = if run_on { &[[0, 1]] } else { &[[0, 1], [1, 0]] };
    for &sequence in sequences {
        let turned = Turned {
            places: &places,
            turn_of: &turn_of,
            build: TurnBuild::Blend {
                kind: Blend::Round,
                each,
                edge_turns,
                options,
            },
            caps: None,
            whole: false,
            strips: 0,
            measured: false,
            tag: PICKED_ID,
            alone: false,
            later_contact: LaterContact::Allow,
            onto_earlier: OntoEarlier::Allowed,
            feet: TurnFeet::AsMade,
        };
        if let Some((out, made, seen)) = in_turns(body, turned, &sequence)? {
            if !body.take_from_unchanged(&out, seen) {
                return Err(Error::ChangedMeanwhile);
            }
            return Ok(Some(Ok(Blended {
                dropped: vec![false; edges.len()],
                holes: Vec::new(),
                made,
            })));
        }
    }
    // Neither order builds. Where a side alone is refused as too large, the rounds together
    // are too (they are that side's and more): that refusal, of the two sides' the one naming
    // the smaller size (one that names none only where neither names one), so a caller that
    // reduces the size to fit has a size to look under. Else a side's unsized refusal, the
    // first that names its corner or gives its reason where one does.
    let mut too_large: Option<(f64, Error)> = None;
    // (with what the kernel noted of it)
    let mut no_room: Option<(Error, crate::session::Note)> = None;
    for turn in [0, 1] {
        let mine: Vec<usize> = (0..edges.len())
            .filter(|&i| turn_of.get(i).copied().flatten() == Some(turn))
            .collect();
        let side = |of: &[usize]| -> Vec<usize> {
            mine.iter().filter_map(|&i| of.get(i).copied()).collect()
        };
        let side_each: Vec<f64> = mine.iter().filter_map(|&i| each.get(i).copied()).collect();
        let side_turns: Vec<EdgeTurn> = mine
            .iter()
            .filter_map(|&i| edge_turns.get(i).copied())
            .collect();
        let (copy, mapped) = match order {
            Some(o) => body.copy_with_order(o).map(|(c, m)| (c, Some(m)))?,
            None => (body.copy()?, None),
        };
        match blend_impl_in(
            &copy,
            mapped.as_ref(),
            Blend::Round,
            &side(edges),
            &side_each,
            &side_turns,
            &[],
            Corners::Filled,
            options,
            InTurn::Yes,
        ) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(e @ Error::TooLarge { size, .. }) => {
                // a refusal that names no size (0) is past any that names one
                let named = if size > 0.0 { size } else { f64::INFINITY };
                if too_large.as_ref().is_none_or(|&(least, _)| named < least) {
                    too_large = Some((named, e));
                }
            }
            // (the copy keeps the body's order, so a vertex it names is the body's)
            Err(e) if e.is_no_room() => {
                no_room = Some(clearer_no_room(no_room, (e, crate::session::note())));
            }
            Ok(_) | Err(_) => {}
        }
    }
    if let Some((_, refused)) = too_large {
        return Ok(Some(Err(refused)));
    }
    if let Some((refused, note)) = no_room {
        crate::session::note_back(note);
        return Ok(Some(Err(refused)));
    }
    let why = if run_on {
        "the rounded edges run on into each other here, where their rounds would meet in a \
         step, and the rounds either side of it, each ending there, could not be built one \
         after the other"
    } else {
        "the face beside the rounded edges has no height at this point (its parts either \
         side only touch there), and the rounds either side of it, each ending there, \
         could not be built one after the other"
    };
    Ok(Some(Err(Error::CornerUnsupported {
        why: Some(why.into()),
        at: Some([first.at.x, first.at.y, first.at.z]),
    })))
}

/// The refusal without room ([`Error::is_no_room`]) to answer with, of the one `kept` so far and
/// the `next`, each with what goes with it: the first, but one that names its corner and the cause,
/// or gives its reason, goes before a bare [`Error::NoRoom`].
fn clearer_no_room<T>(kept: Option<(Error, T)>, next: (Error, T)) -> (Error, T) {
    match kept {
        None | Some((Error::NoRoom, _)) if next.0 != Error::NoRoom => next,
        Some(kept) => kept,
        None => next,
    }
}

/// Each of `edges`' place in `body`'s native edge list (a copy keeps it): the edges at those
/// record indices through `order`, or in the body's own edge order. `None` where one is not
/// found.
///
/// # Errors
/// The kernel's, from reading the body.
fn native_places(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Result<Option<Vec<usize>>> {
    // (a read: it must not count as a change, which would drop the result of a later try, see
    // [`crate::body::expecting_unchanged`])
    read_body("blend_in_turns", body, |_, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let native = b.edge_list();
        let places: Option<Vec<usize>> = edges
            .iter()
            .map(|&i| {
                let e = edge_order.get(i)?;
                native.iter().position(|n| n == e)
            })
            .collect();
        Ok(Ok::<_, Error>(places))
    })?
}

/// The angle within which two picked edges leave a vertex in one direction (or one runs on
/// from the other) for [`turned_over_in_turns`]: SolidCraft's tangent chain's, 2 degrees.
const TURN_OVER_ANGLE: f64 = 0.034_906_585_039_886_59;

/// The turn past which two picked edges fold back on each other at a vertex for
/// [`turned_over_in_turns`]: pi less [`TURN_OVER_ANGLE`].
const TURN_OVER_FOLDED: f64 = 3.106_686_068_549_906_5;

/// (#24060) The chamfers of `asked` built in two turns where some of their edges turn over
/// ([`crate::tangent::turned_over`]): a convex edge and a concave one meet tangentially at a
/// shared vertex, folding back on each other (within [`TURN_OVER_ANGLE`]), so the face between
/// them ends in a point there: a slot's top rim and the foot of a post standing on the slot's
/// rounded end, coaxial with it. Chamfered together, the convex bevel and the concave one
/// meet at that point in a corner of their own, a patch of free-form faces between the two;
/// the convex edges chamfered first and the concave ones after, on what the first turn left,
/// give the shape asked for: the convex bevel runs on until it meets the face the concave
/// edge bounds (the post's wall, carried on below the rim), and the concave bevel, cut by the
/// convex one, ends in a point. So the first turn chamfers every asked edge but the
/// turned-over concave ones (and the concave edges that run on from them), the second those, each
/// at its own distance, as [`in_turns`] builds them (the edges found again by their tags,
/// `options` the options of both turns). The order is decided from the geometry before
/// anything is built, on the body with the seams of closed faces taken off the asked edges
/// ([`off_seams_for_turns`]). `body` takes the result.
///
/// `None`, `body` untouched, where no asked edge turns over, an asked edge is not found again
/// or a turn is refused (the chamfers are then built together, as before), or where the
/// measures that decide it are refused (a pcurve the kernel cannot build). How the turns ended
/// is noted ([`note_turns_ended`]): a turn's refusal for want of room is the chamfer's, where
/// building the chamfers together then fails in their corner
/// ([`TurnsNoted::or_refused_as_its_turns`]).
///
/// # Errors
/// A turn's cancellation, and the session running out of fuel.
fn turned_over_in_turns(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    // one edge meets no other
    if edges.len() < 2 {
        return Ok(None);
    }
    let off = match off_seams_for_turns(body, order, edges, TurnSizes::Each(each)) {
        Ok(Some(off)) => off,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let Some(second) = turned_over_second(&off.body, &off.edges)? else {
        return Ok(None);
    };
    let each: Vec<f64> = off.of(each);
    let edge_turns: Vec<EdgeTurn> = off.of(edge_turns);
    let turn_of: Vec<Option<usize>> = second.iter().map(|&s| Some(usize::from(s))).collect();
    let turned = Turned {
        places: &off.edges,
        turn_of: &turn_of,
        build: TurnBuild::Blend {
            kind: Blend::Chamfer,
            each: &each,
            edge_turns: &edge_turns,
            options,
        },
        caps: None,
        whole: false,
        strips: 0,
        measured: false,
        tag: PICKED_ID,
        alone: false,
        later_contact: LaterContact::Allow,
        onto_earlier: OntoEarlier::Allowed,
        feet: TurnFeet::AsMade,
    };
    let mut refused = None;
    match in_turns_noting(&off.body, turned, &[0, 1], &mut refused) {
        Ok(Some((out, made, _))) => {
            if !body.take_from_unchanged(&out, off.seen) {
                return Err(Error::ChangedMeanwhile);
            }
            Ok(Some(Blended {
                dropped: vec![false; edges.len()],
                holes: Vec::new(),
                made,
            }))
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => {
            note_turns_ended(refused);
            Ok(None)
        }
    }
}

/// Which of `body`'s edges at the places `edges` in its native edge list
/// [`turned_over_in_turns`] builds second: the turned-over concave ones and the concave edges
/// that run on from them ([`crate::tangent::turned_over`]). `None` where none turns over, every
/// edge would go in one turn, or the measures that decide it are refused.
///
/// # Errors
/// The measure's cancellation, and the session running out of fuel.
fn turned_over_second(body: &Body, edges: &[usize]) -> Result<Option<Vec<bool>>> {
    let classified = measure_body("chamfer_turns", body, |k, b| {
        let list = b.edge_list().to_vec();
        crate::tangent::turned_over(k, b, &list, edges, TURN_OVER_ANGLE, TURN_OVER_FOLDED)
    });
    let second = match classified {
        Ok(Some(second)) => second,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    Ok((second.contains(&true) && second.contains(&false)).then_some(second))
}

/// How far [`off_seams_for_turns`]' asked chamfers reach.
#[derive(Clone, Copy)]
enum TurnSizes<'a> {
    /// One distance an edge, the same on both its faces.
    Each(&'a [f64]),
    /// Every edge by `size`, its first distance along the face `along` names.
    Sides { along: Along<'a>, size: ChamferSize },
}

/// What [`off_seams_for_turns`] gives.
struct OffSeams {
    /// The copy the turns are built on.
    body: Body,
    /// How often the asked body had been changed when that copy was made
    /// ([`Body::take_from_unchanged`]).
    seen: u64,
    /// The place in the asking of each asked edge left on `body`: of two asked pieces joined,
    /// the one whose place the joined edge took.
    kept: Vec<usize>,
    /// Those edges' places in `body`'s native edge list.
    edges: Vec<usize>,
    /// Their first faces' places in its native face list; empty for [`TurnSizes::Each`].
    along: Vec<usize>,
}

impl OffSeams {
    /// `asked`, one value an asked edge (or none at all), for the edges left.
    fn of<T: Copy>(&self, asked: &[T]) -> Vec<T> {
        self.kept
            .iter()
            .filter_map(|&i| asked.get(i).copied())
            .collect()
    }
}

/// (#36264) A copy of `body` with the seams of closed faces taken off the whole asked chain
/// `edges` (through `order`, or the body's own edge order), as the chamfers of one step are
/// ([`off_short_seam_pieces`], [`sides_off_short_seam_pieces`]), for [`turned_over_in_turns`]
/// and [`sides_turned_over_in_turns`]: both the choice of the turns and the first of them read
/// a chain a seam does not break. A seam that ends on a post's foot next to the point where a
/// rim runs tangentially into it leaves a piece of the foot between the two, picked or not:
/// - the picked piece past the seam does not meet the rim, so with that one rim picked no edge
///   turned over and the chamfers were built together, in another shape;
/// - a turn's chain is only part of the asked one: the rim's bevel, built first, ends on the
///   post's wall across the seam, which touches no edge of that turn.
///
/// `None` where an edge or its first face is not found, or an edge is asked twice.
///
/// # Errors
/// The kernel's, from copying and reading the body and from the join; a cancellation.
fn off_seams_for_turns(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: TurnSizes<'_>,
) -> Result<Option<OffSeams>> {
    let (out, order, seen) = if let Some(order) = order {
        body.copy_counted_with_order(order)?
    } else {
        let (out, seen) = body.copy_counted()?;
        let order = out.own_order();
        (out, order, seen)
    };
    let found = with_body("chamfer_turns_off_seams", &out, |k, b| {
        let Ok(picked) = each_once(&order.edges, edges) else {
            return Ok(Ok::<_, Error>(None));
        };
        let (kept, along) = match sizes {
            TurnSizes::Each(each) => {
                match off_short_seam_pieces(k, b, &picked, &picked, each, PieceLength::Short)? {
                    Some(off) => {
                        *b = off.body;
                        (Some(off.kept), Vec::new())
                    }
                    None => (None, Vec::new()),
                }
            }
            TurnSizes::Sides { along, size } => {
                let Some(faces) = first_faces(k, b, Some(&order), &picked, along)? else {
                    return Ok(Ok(None));
                };
                match sides_off_short_seam_pieces(k, b, &picked, &faces, size, PieceLength::Short)?
                {
                    Some((kept, faces)) => (Some(kept), faces),
                    None => (None, faces),
                }
            }
        };
        let kept = kept.unwrap_or_else(|| picked.into_iter().enumerate().collect());
        let places: Option<Vec<usize>> = kept
            .iter()
            .map(|(_, e)| b.edge_list().iter().position(|x| x == e))
            .collect();
        let along: Option<Vec<usize>> = along
            .iter()
            .map(|f| b.face_list().iter().position(|x| x == f))
            .collect();
        let (Some(places), Some(along)) = (places, along) else {
            return Ok(Ok(None));
        };
        let kept: Vec<usize> = kept.into_iter().map(|(i, _)| i).collect();
        Ok(Ok(Some((kept, places, along))))
    })??;
    Ok(found.map(|(kept, edges, along)| OffSeams {
        body: out,
        seen,
        kept,
        edges,
        along,
    }))
}

/// (#24691) The chamfers by sides of [`chamfer_sides_impl`] built in two turns where some of
/// their edges turn over, as [`turned_over_in_turns`] builds the chamfers of one distance: the
/// same edges go second, each chamfered with `distance` along its first face and `second` on
/// the other, the first face found again in each turn by its tag ([`AlongOf`]). A chamfer by
/// sides whose sizes match an equal-distance chamfer is that chamfer, so it gets its shape.
/// `body` takes the result.
///
/// `false`, `body`'s B-rep untouched, where no asked edge turns over, an asked edge or its first face
/// is not found again or a turn is refused (the chamfers are then built together, as before),
/// or where the measures that decide it are refused. How the turns ended is noted, as
/// [`turned_over_in_turns`] notes it.
///
/// # Errors
/// A turn's cancellation, and the session running out of fuel.
fn sides_turned_over_in_turns(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    along: Along<'_>,
    sides: (f64, ChamferSecond, Contract),
) -> Result<bool> {
    let (distance, second, contract) = sides;
    // one edge meets no other
    if edges.len() < 2 {
        return Ok(false);
    }
    let size = match second {
        ChamferSecond::Distance(d) => ChamferSize::Distances([distance, d]),
        ChamferSecond::Angle(angle) => ChamferSize::DistanceAngle { distance, angle },
    };
    // each edge with its first face, as the one-step chamfer takes them ([`first_faces`])
    let off = match off_seams_for_turns(body, order, edges, TurnSizes::Sides { along, size }) {
        Ok(Some(off)) => off,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(false),
    };
    let Some(turn) = turned_over_second(&off.body, &off.edges)? else {
        return Ok(false);
    };
    let turn_of: Vec<Option<usize>> = turn.iter().map(|&s| Some(usize::from(s))).collect();
    let turned = Turned {
        places: &off.edges,
        turn_of: &turn_of,
        build: TurnBuild::Sides {
            along: &off.along,
            distance,
            second,
            contract,
        },
        caps: None,
        whole: false,
        strips: 0,
        measured: false,
        tag: PICKED_ID,
        alone: false,
        later_contact: LaterContact::Allow,
        onto_earlier: OntoEarlier::Allowed,
        feet: TurnFeet::AsMade,
    };
    let mut refused = None;
    match in_turns_noting(&off.body, turned, &[0, 1], &mut refused) {
        Ok(Some((out, ..))) => {
            if !body.take_from_unchanged(&out, off.seen) {
                return Err(Error::ChangedMeanwhile);
            }
            Ok(true)
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => {
            note_turns_ended(refused);
            Ok(false)
        }
    }
}

/// Whether a later turn in [`in_turns`] may share an edge between a non-planar round face it
/// made and a non-planar round face made by an earlier turn ([`TURN_MADE_ID`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum LaterContact {
    /// Later rounds may roll onto or meet earlier rounds (e.g. convex-first on a low step).
    Allow,
    /// Refuse if a later round touches an earlier non-planar round face: used for
    /// `[Side::Concave, Side::Convex]` so a convex round never rolls onto a concave round built
    /// first on a low step (#40031). A later round that ends inside the material the earlier one
    /// filled is refused too ([`ends_inside`]).
    KeepApart,
}

/// Whether a later turn in [`in_turns`] may roll a round over a sharp edge onto the lone round an
/// earlier turn made (tangency-labs/solidcraft#43194).
#[derive(Clone, Copy, PartialEq, Eq)]
enum OntoEarlier {
    /// It may.
    Allowed,
    /// It is refused: for turns whose rounds roll past the edges they overflow though the caller
    /// asked to keep those edges. Only a lone round keeps them ([`rounds_alone`]). An earlier turn
    /// of several edges rolls past them in any blend, whether its edges meet (the outer top edges
    /// of an L-shaped rib) or not (the top edges of two ribs), so a later turn may roll onto its
    /// rounds.
    ///
    /// A straight low rib's top edge and its foot on the other side, the radius larger than the rib
    /// is wide: the top edge's round rolls past the rib's far top edge and leaves the wall under it
    /// lower, and the foot's round rolls onto the edge between them. The rib comes out lower than
    /// with the edge kept. The trim refused every such roll until #40901; the caller then kept the
    /// edge, one round after the other. A turn that ends on an earlier round without such a roll
    /// is built as before.
    Barred,
}

/// Whether the round of the edges at `at` in `body`'s edge list, at `sizes`, is a lone round
/// ([`is_lone_round`]): one edge, or the pieces of one that a line across its faces cut (#39728).
///
/// # Errors
/// The kernel's, copying the body and taking the splits out.
fn rounds_alone(body: &Body, at: &[usize], sizes: &[f64]) -> Result<bool> {
    if is_lone_round(at.len()) {
        return Ok(true);
    }
    read_body("blend_rounds_alone", body, |k, b| {
        let native = b.edge_list();
        let picked: Option<Vec<EdgeId>> = at.iter().map(|&i| native.get(i).copied()).collect();
        let Some(picked) = picked else {
            return Ok(false);
        };
        Ok(without_splits_with_ends(k, b, &picked, sizes)?
            .is_some_and(|d| is_lone_round(d.picks.len())))
    })
}

/// The attribute id of the faces [`in_turns`] made that no later turn may roll onto over a sharp
/// edge ([`OntoEarlier::Barred`]), marked on the body the turns build on.
const NOT_ROLLED_ONTO_ID: u64 = ids::USER_1 - 13;

/// The faces of `b` marked [`NOT_ROLLED_ONTO_ID`].
fn faces_not_rolled_onto(b: &Brep) -> Vec<FaceId> {
    b.face_list()
        .iter()
        .copied()
        .filter(|&f| {
            b.entity_attributes(EntityRef::Face(f))
                .iter()
                .any(|(_, a)| a.attribute_id() == NOT_ROLLED_ONTO_ID)
        })
        .collect()
}

/// Where the rounds of a turn end when the edge between two walls ends on two flats that meet.
#[derive(Clone, Copy)]
enum TurnFeet<'a> {
    /// Where the turn's blend leaves them.
    AsMade,
    /// On both flats where they can be run on to them, as those of a round asked alone do
    /// ([`fill_to_mitre`]). A turn that cannot run on the round of an asked edge that `must` be is
    /// refused.
    OnBothFlats { must: &'a [bool] },
}

/// What [`in_turns`] builds: each asked edge's place in the body's native edge list and its
/// turn, and how every turn builds the asked edges it takes.
#[derive(Clone, Copy)]
struct Turned<'a> {
    places: &'a [usize],
    turn_of: &'a [Option<usize>],
    build: TurnBuild<'a>,
    /// (#23551) The radius at which every turn after the first also rounds the sharp edges of
    /// the faces the earlier turns made ([`full_round_in_turns`]).
    caps: Option<f64>,
    /// (#19967) Whether a later turn takes an edge only while its ends are still `body`'s.
    whole: bool,
    /// (tangency-labs/solidcraft#36478) How many of the turns, from the first, are each the two
    /// long edges of a strip their blends swallow ([`strips_then_the_rest`]).
    strips: usize,
    /// Whether what the turns after them take is measured even where the strips cut no edge back.
    measured: bool,
    /// The attribute id each asked edge's [`Picked`] is carried under.
    tag: u64,
    /// Whether each turn is a blend of its own, with every route a blend asked alone has
    /// ([`InTurn::No`]; [`square_walls`]). A turn must then ask for fewer edges than the blend
    /// it is a turn of. A later turn takes only the asked edges themselves, their ends still
    /// `body`'s: none that an earlier turn joined to one of them for a while (the next window's
    /// top), and it is refused where an earlier blend took part of one (two edges with less
    /// than the blend's size of wall between them).
    alone: bool,
    /// Whether a later turn's non-planar round faces must stay apart from earlier turns'
    /// non-planar round faces ([`LaterContact`]).
    later_contact: LaterContact,
    /// Whether a later turn's round may roll over a sharp edge onto the lone round an earlier turn
    /// made ([`OntoEarlier`]).
    onto_earlier: OntoEarlier,
    /// Where a turn's rounds end at an inside corner's two flats.
    feet: TurnFeet<'a>,
}

/// How each turn of [`in_turns`] builds its asked edges.
#[derive(Clone, Copy)]
enum TurnBuild<'a> {
    /// [`blend`]'s blend of `kind`, each asked edge at its size in `each`, with `options`.
    Blend {
        kind: Blend,
        each: &'a [f64],
        edge_turns: &'a [EdgeTurn],
        options: BlendOptions,
    },
    /// [`chamfer_sides`]' chamfer: `distance` along each asked edge's first face (by its place
    /// in the body's native face list in `along`), `second` on the other, under `contract`.
    Sides {
        along: &'a [usize],
        distance: f64,
        second: ChamferSecond,
        contract: Contract,
    },
}

/// Whether a round among the faces `made` of `out` shares an edge with a round an earlier turn
/// made ([`TURN_MADE_ID`]). A flat face is no round.
///
/// # Errors
/// The kernel's, reading the edges.
fn touches_earlier_round(out: &Body, made: &[usize]) -> Result<bool> {
    read_body("blend_in_turns_touch", out, |_, b| {
        let faces = b.face_list();
        let new: Vec<FaceId> = made.iter().filter_map(|&i| faces.get(i).copied()).collect();
        let earlier = |f: FaceId| {
            b.entity_attributes(EntityRef::Face(f))
                .iter()
                .any(|(_, a)| a.attribute_id() == TURN_MADE_ID)
        };
        for &e in b.edge_list() {
            let beside = edge::faces(b, e, None)?;
            if beside.iter().any(|&f| is_round(b, f) && earlier(f))
                && beside
                    .iter()
                    .any(|&f| is_round(b, f) && new.contains(&f) && !earlier(f))
            {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// Whether a round among the faces `made` of `out` ends inside the material of `before`, the body
/// it was built on: the middle of an edge it shares with a face that is not of `made`. A round
/// ends on the surface that was there. One that runs past the end of its wall, into the round an
/// earlier turn filled the wall's foot with, leaves a ledge between the two (#40031): they share
/// no edge, so [`touches_earlier_round`] does not see it.
///
/// # Errors
/// The kernel's, reading the edges.
fn ends_inside(before: &Body, out: &Body, made: &[usize]) -> Result<bool> {
    let ends = read_body("blend_in_turns_ends", out, |k, b| {
        let faces = b.face_list();
        let new: Vec<FaceId> = made.iter().filter_map(|&i| faces.get(i).copied()).collect();
        let mut ends = Vec::new();
        for &e in b.edge_list() {
            let beside = edge::faces(b, e, None)?;
            let mut of_a_round = false;
            for &f in beside.iter().filter(|f| new.contains(f)) {
                of_a_round = of_a_round || is_round(b, f);
            }
            if of_a_round && beside.iter().any(|f| !new.contains(f)) {
                let (at, _) = middle_of(k, b, e)?;
                ends.push([at.x, at.y, at.z]);
            }
        }
        Ok(ends)
    })?;
    for at in ends {
        // a point the kernel cannot place says nothing against the round
        if matches!(before.classify_point(at), Ok(crate::PointClass::Inside)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether face `f` of `b` is on a surface that is not a plane.
fn is_round(b: &Brep, f: FaceId) -> bool {
    b.face(f)
        .ok()
        .and_then(|face| face.surface.as_ref())
        .is_some_and(|s| !matches!(s.kind(), SurfaceKind::Plane(_)))
}

/// The attribute id of [`AlongOf`], below [`TURN_MADE_ID`].
const ALONG_ID: u64 = ids::USER_1 - 4;

/// The asked edges (by place in the asking) whose chamfer's first distance is along a face, put
/// on that face before the turns of [`in_turns`] and handed on through every split and copy, so
/// each turn finds every asked edge's first face again by it.
#[derive(Debug, Clone, PartialEq)]
struct AlongOf(Vec<usize>);

impl AttributeHandlers for AlongOf {}

/// The face of `e` that [`AlongOf`] names asked edge `i`'s first face, by its place in `b`'s
/// face list: `None` unless exactly one of `e`'s faces carries it.
fn along_place(b: &Brep, e: EdgeId, i: usize) -> solidcore::Result<Option<usize>> {
    let tagged: Vec<FaceId> = edge_faces(b, e)?
        .into_iter()
        .filter(|&f| {
            b.entity_attributes(EntityRef::Face(f))
                .into_iter()
                .filter(|(_, a)| a.attribute_id() == ALONG_ID)
                .filter_map(|(_, a)| a.application_value::<AlongOf>())
                .any(|a| a.0.contains(&i))
        })
        .collect();
    Ok(match tagged.as_slice() {
        [f] => b.face_list().iter().position(|g| g == f),
        _ => None,
    })
}

/// The turns of [`crossing_in_turns`], [`turned_over_in_turns`] or
/// [`sides_turned_over_in_turns`] in the order `sequence`, on a copy of `body`: the copy, the
/// faces the turns made (by index in its face list; none for [`TurnBuild::Sides`], whose
/// chamfers do not report them) and how often `body` had been opened to change when the copy
/// was taken ([`Body::copy_counted`], for [`Body::take_from_unchanged`]), or `None` where an
/// asked edge (or, for [`TurnBuild::Sides`], its first face) is not found again or a turn is
/// refused.
///
/// # Errors
/// The kernel's errors from tagging and reading the copy; a turn's cancellation.
fn in_turns(
    body: &Body,
    turned: Turned<'_>,
    sequence: &[usize],
) -> Result<Option<(Body, Vec<usize>, u64)>> {
    in_turns_noting(body, turned, sequence, &mut None)
}

#[cfg(test)]
thread_local! {
    static AFTER_IN_TURNS_COPY: std::cell::Cell<Option<fn(&Body)>> =
        const { std::cell::Cell::new(None) };
}

/// [`in_turns`]; where a turn is refused, `refused` takes that turn ([`TurnRefused`]).
///
/// # Errors
/// As [`in_turns`].
fn in_turns_noting(
    body: &Body,
    turned: Turned<'_>,
    sequence: &[usize],
    refused: &mut Option<TurnRefused>,
) -> Result<Option<(Body, Vec<usize>, u64)>> {
    let Turned {
        places,
        turn_of,
        build,
        caps,
        whole,
        strips,
        measured,
        tag,
        alone,
        later_contact,
        onto_earlier,
        feet,
    } = turned;
    let (out, seen) = body.copy_counted()?;
    let mut ends_of = Vec::new();
    with_body("blend_in_turns", &out, |_, b| {
        let native = b.edge_list().to_vec();
        for (i, place) in places.iter().enumerate() {
            let Some(&e) = native.get(*place) else {
                return Ok(Err(Error::Exception));
            };
            ends_of.push(edge_end_points(b, e)?);
            b.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(tag, Behavior::Copy, Picked(i)),
            )?;
        }
        if let TurnBuild::Sides { along, .. } = build {
            let faces = b.face_list().to_vec();
            let mut places: Vec<usize> = along.to_vec();
            places.sort_unstable();
            places.dedup();
            for place in places {
                let Some(&f) = faces.get(place) else {
                    return Ok(Err(Error::Exception));
                };
                let of: Vec<usize> = (0..along.len())
                    .filter(|&i| along.get(i) == Some(&place))
                    .collect();
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(ALONG_ID, Behavior::Copy, AlongOf(of)),
                )?;
            }
        }
        Ok(Ok(()))
    })??;
    for &t in sequence {
        let mine: Vec<usize> = (0..places.len())
            .filter(|&i| turn_of.get(i).copied().flatten() == Some(t))
            .collect();
        let later = sequence.first() != Some(&t);
        let mut cut_back = measured;
        let found = with_body("blend_in_turns", &out, |k, b| {
            let (mut at, mut sizes, mut turns_for_at, mut along) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let mut asked = Vec::new();
            let edges = b.edge_list().to_vec();
            for &i in &mine {
                let mut left = false;
                for (place, &e) in edges.iter().enumerate() {
                    if picked_under(b, e, tag).is_none_or(|(_, p)| p != i) {
                        continue;
                    }
                    if (whole || strips > 0)
                        && later
                        && !same_ends(
                            edge_end_points(b, e)?,
                            ends_of.get(i).copied().flatten(),
                            edge::tolerance(b, e)?,
                        )?
                    {
                        if whole {
                            return Ok(Ok::<_, Error>(None));
                        }
                        cut_back = true;
                    }
                    // the walls taken away and given back in an earlier turn join edges in one
                    // line and part them again, each with the marks of all: the asked edge is
                    // the one with its own ends
                    if alone
                        && later
                        && !same_ends(
                            edge_end_points(b, e)?,
                            ends_of.get(i).copied().flatten(),
                            edge::tolerance(b, e)?,
                        )?
                    {
                        continue;
                    }
                    match build {
                        TurnBuild::Blend {
                            each, edge_turns, ..
                        } => {
                            sizes.push(each.get(i).copied().unwrap_or(0.0));
                            if let Some(&et) = edge_turns.get(i) {
                                turns_for_at.push(et);
                            }
                        }
                        TurnBuild::Sides { .. } => {
                            let Some(f) = along_place(b, e, i)? else {
                                return Ok(Ok::<_, Error>(None));
                            };
                            along.push(f);
                        }
                    }
                    at.push(place);
                    asked.push(i);
                    left = true;
                }
                if !left {
                    return Ok(Ok::<_, Error>(None));
                }
            }
            if let (Some(r), true) = (caps, later) {
                let cap_turn = match build {
                    TurnBuild::Blend {
                        edge_turns,
                        options,
                        ..
                    } if !edge_turns.is_empty() => Some(
                        turns_for_at
                            .iter()
                            .max_by_key(|et| et.group)
                            .copied()
                            .unwrap_or(EdgeTurn {
                                turn: options.turn,
                                group: 0,
                            }),
                    ),
                    _ => None,
                };
                for (place, &e) in edges.iter().enumerate() {
                    if !at.contains(&place) && sharp_edge_of_made(k, b, e)? {
                        at.push(place);
                        sizes.push(r);
                        if let Some(et) = cap_turn {
                            turns_for_at.push(et);
                        }
                    }
                }
            }
            Ok(Ok(Some((at, sizes, turns_for_at, along, asked))))
        })??;
        let Some((at, sizes, turns_for_at, along, asked)) = found else {
            return Ok(None);
        };
        // read before the turn takes its edges
        let bar_onto = onto_earlier == OntoEarlier::Barred && rounds_alone(&out, &at, &sizes)?;
        // past a strip's blends, an edge they cut back ends in the crease with them: its blend is
        // kept only where it runs on there as its bar does, not where it stops at the edge's end
        let bars = match build {
            TurnBuild::Blend { kind, .. } if cut_back && t >= strips => {
                let Some(volume) = volume_less_bars(&out, kind, &at, &sizes)? else {
                    return Ok(None);
                };
                Some(volume)
            }
            _ => None,
        };
        let before = if later_contact == LaterContact::KeepApart && later {
            Some(out.copy()?)
        } else {
            None
        };
        let turn = match build {
            TurnBuild::Sides {
                distance,
                second,
                contract,
                ..
            } => chamfer_sides_impl(
                &out,
                None,
                &at,
                Along::Faces(&along),
                distance,
                second,
                contract,
                InTurn::Yes,
            )
            .map(|()| Vec::new()),
            TurnBuild::Blend { kind, options, .. } if t < strips => {
                match blend_running_out(
                    &out,
                    None,
                    kind,
                    &at,
                    &sizes,
                    options.contract,
                    options.judge,
                    RunOutPlan::PastSwallowedStrip,
                )? {
                    Some(blend) => Ok(blend.made),
                    None => return Ok(None),
                }
            }
            TurnBuild::Blend {
                kind,
                each: _,
                edge_turns: _,
                options,
            } => {
                let blended = |on: &Body| {
                    blend_impl_in(
                        on,
                        None,
                        kind,
                        &at,
                        &sizes,
                        &turns_for_at,
                        &[],
                        Corners::Filled,
                        options,
                        if alone { InTurn::No } else { InTurn::Yes },
                    )
                };
                let planned = match feet {
                    TurnFeet::AsMade => Ok(None),
                    TurnFeet::OnBothFlats { must } => {
                        let must = asked.iter().map(|&i| must.get(i) == Some(&true));
                        let must: Vec<bool> = must.collect();
                        fill_to_mitre::plan(&out, None, &at, &sizes, &must)
                    }
                };
                match planned {
                    Ok(None) => blended(&out),
                    Ok(Some(planned)) => {
                        blended(&planned.body).and_then(|made| planned.finish(&out, made, options))
                    }
                    Err(e) => Err(e),
                }
                .map(|made| made.made)
            }
        };
        let made = match turn {
            Ok(made) => made,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e)
            }
            Err(refusal) => {
                *refused = Some(TurnRefused {
                    refusal,
                    later,
                    note: crate::session::note(),
                    failed: crate::session::failed_so_far(),
                });
                return Ok(None);
            }
        };
        if let Some(want) = bars {
            if !solidcore::blend::run_out::same_volume(out.volume(1e-12)?, want) {
                return Ok(None);
            }
        }
        if let Some(before) = &before {
            if touches_earlier_round(&out, &made)? || ends_inside(before, &out, &made)? {
                return Ok(None);
            }
        }
        with_body("blend_in_turns", &out, |_, b| {
            let faces = b.face_list().to_vec();
            for i in &made {
                if let Some(&f) = faces.get(*i) {
                    b.add_attribute(
                        EntityRef::Face(f),
                        Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
                    )?;
                    if bar_onto {
                        b.add_attribute(
                            EntityRef::Face(f),
                            Attribute::application(NOT_ROLLED_ONTO_ID, Behavior::Copy, TurnMade),
                        )?;
                    }
                }
            }
            Ok(Ok::<_, Error>(()))
        })??;
    }
    // the marks off, the faces the turns made by index
    let made = with_body("blend_in_turns", &out, |_, b| {
        untagged_under(b, tag)?;
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let attributes = b.entity_attributes(EntityRef::Face(f));
            let marks: Vec<AttributeHandle> = attributes
                .iter()
                .filter(|(_, a)| a.attribute_id() == TURN_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                made.push(i);
            }
            let others = attributes
                .iter()
                .filter(|(_, a)| [ALONG_ID, NOT_ROLLED_ONTO_ID].contains(&a.attribute_id()))
                .map(|&(h, _)| h);
            for h in marks.iter().copied().chain(others).collect::<Vec<_>>() {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        Ok(Ok::<_, Error>(made))
    })??;
    Ok(Some((out, made, seen)))
}

/// The volume of `body` less the bars of its edges `at` (places in its own edge list) blended at
/// `sizes` ([`solidcore::blend::run_out::bars`]); `None` where an edge has no bar or one of them
/// cannot be cut.
///
/// # Errors
/// The kernel's errors from the plan, the booleans and the volume.
fn volume_less_bars(body: &Body, kind: Blend, at: &[usize], sizes: &[f64]) -> Result<Option<f64>> {
    use solidcore::blend::run_out::{bars, RunOutKind};
    let kind = match kind {
        Blend::Chamfer => RunOutKind::Chamfer,
        Blend::Round => RunOutKind::Round,
        _ => return Ok(None),
    };
    let whole = body.copy()?;
    let planned = with_body("blend_bars", &whole, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = at.iter().map(|&i| native.get(i).copied()).collect();
        Ok(Ok::<_, Error>(match picked {
            Some(picked) => bars(k, b, &picked, kind, sizes)?,
            None => None,
        }))
    })??;
    let Some(plans) = planned else {
        return Ok(None);
    };
    let mut out = whole.copy()?;
    for p in &plans {
        let bar = Prism::of(p).body(p)?;
        let within = crate::boolean::boolean(whole.copy()?, bar, crate::BooleanOp::Intersect)?;
        let Some(within) = within else {
            return Ok(None);
        };
        let pieces = blend_pieces(&within, p)?;
        if pieces.is_empty() {
            return Ok(None);
        }
        for piece in pieces {
            let Some(cut) = crate::boolean::boolean(out, piece, crate::BooleanOp::Subtract)? else {
                return Ok(None);
            };
            out = cut;
        }
    }
    Ok(Some(out.volume(1e-12)?))
}

/// The points of `e`'s two vertices; `None` for an edge without both.
fn edge_end_points(b: &Brep, e: EdgeId) -> solidcore::Result<Option<[Vec3; 2]>> {
    let (Some(v0), Some(v1)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    Ok(Some([vertex::point(b, v0)?, vertex::point(b, v1)?]))
}

/// Whether `now`'s ends are `was`'s, in either order, within `tol`.
fn same_ends(now: Option<[Vec3; 2]>, was: Option<[Vec3; 2]>, tol: f64) -> solidcore::Result<bool> {
    let (Some([a0, a1]), Some([b0, b1])) = (now, was) else {
        return Ok(false);
    };
    let near = |p: Vec3, q: Vec3| Ok::<_, SolidError>(point_distance(p, q)?.value <= tol);
    Ok((near(a0, b0)? && near(a1, b1)?) || (near(a0, b1)? && near(a1, b0)?))
}

/// Whether `e` bounds a face an earlier turn made ([`TurnMade`]) and its faces are not
/// tangent along it: a cap of that face, which [`full_round_in_turns`]' second turn rounds.
fn sharp_edge_of_made(k: &Kernel, b: &mut Brep, e: EdgeId) -> solidcore::Result<bool> {
    let made = edge_faces(b, e)?.into_iter().any(|f| {
        b.entity_attributes(EntityRef::Face(f))
            .iter()
            .any(|(_, a)| a.attribute_id() == TURN_MADE_ID)
    });
    if !made {
        return Ok(false);
    }
    Ok(matches!(
        solidcore::query::tangent_edge::tangent_all_along(k, b, e, TURN_OVER_ANGLE)?,
        Some(solidcore::query::tangent_edge::Tangency::NotTangent)
    ))
}

/// (#23551) Constant rounds of one radius the kernel refused as taking a face whole, where
/// some of them have no length: a plate's upright edges rounded at half its thickness, whose
/// two corner balls are one ([`exact_round::full_round_shorts`]). Built in two turns on a copy
/// of `body`: those short edges first, then the rest with the arcs the first turn left on the
/// faces it rounds to, so no round of no length is ever asked. Here (one radius, convex short
/// edges square to the planes they end on, corners whose balls coincide) either order takes the
/// same solid, whatever angle the short edges' own faces make (solidcore#3577). One fillet session
/// merges once, and the arcs the second turn rounds do not exist until the first is merged, so
/// this is two turns, not one kernel form. `body` takes the result. `None`, `body` untouched,
/// where the rounds are not such, an asked edge is not found again or a turn is refused.
///
/// # Errors
/// A turn's cancellation, and the session running out of fuel.
fn full_round_in_turns(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let Some(&radius) = each.first() else {
        return Ok(None);
    };
    if each.iter().any(|&r| r != radius) {
        return Ok(None);
    }
    let shorts = ask_body("full_round_in_turns", body, |k, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Ok(picked) = each_once(&edge_order, edges) else {
            return Ok(Ok::<_, Error>(None));
        };
        Ok(Ok(exact_round::full_round_shorts_on(
            k,
            b,
            &picked,
            &[radius],
        )?))
    });
    let shorts = match shorts.and_then(|found| found) {
        Ok(Some(shorts)) => shorts,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let places = match native_places(body, order, edges) {
        Ok(Some(places)) => places,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let turn_of: Vec<Option<usize>> = (0..edges.len())
        .map(|i| Some(usize::from(!shorts.contains(&i))))
        .collect();
    let turned = Turned {
        places: &places,
        turn_of: &turn_of,
        build: TurnBuild::Blend {
            kind: Blend::Round,
            each,
            edge_turns,
            options,
        },
        caps: Some(radius),
        whole: false,
        strips: 0,
        measured: false,
        tag: PICKED_ID,
        alone: false,
        later_contact: LaterContact::Allow,
        onto_earlier: OntoEarlier::Allowed,
        feet: TurnFeet::AsMade,
    };
    match in_turns(body, turned, &[0, 1]) {
        Ok(Some((out, made, seen))) => {
            if !body.take_from_unchanged(&out, seen) {
                return Err(Error::ChangedMeanwhile);
            }
            Ok(Some(Blended {
                dropped: vec![false; edges.len()],
                holes: Vec::new(),
                made,
            }))
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => Ok(None),
    }
}

/// Unequal rounds consuming a planar wall, in the kernel's dependency order. Both picks
/// keep their identity through the passes; the second rolls on the first round's face.
/// A planned join is built once, without trying the opposite order or changing sizes.
///
/// # Errors
/// The planned passes' refusals, or a picked edge lost between them; cancellation, running
/// out of fuel, and a concurrent edit. No result is installed until both passes finish.
fn rolling_wall_rounds(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let (snapshot, order, seen) = if let Some(order) = asked.order {
        let (copy, mapped, seen) = body.copy_counted_with_order(order)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let Some(places) = native_places(&snapshot, order.as_ref(), asked.edges)? else {
        return Ok(None);
    };
    let sequence = with_body("rolling_wall_rounds", &snapshot, |k, b| {
        let picked: Option<Vec<EdgeId>> = places
            .iter()
            .map(|&place| b.edge_list().get(place).copied())
            .collect();
        let Some(picked) = picked else {
            return Ok(None);
        };
        exact_round::rolling_order_on(k, b, &picked, asked.each)
    })?;
    let Some(sequence) = sequence else {
        return Ok(None);
    };
    let turned = Turned {
        places: &places,
        turn_of: &[Some(0), Some(1)],
        build: TurnBuild::Blend {
            kind: Blend::Round,
            each: asked.each,
            edge_turns: asked.edge_turns,
            options,
        },
        caps: None,
        whole: true,
        strips: 0,
        measured: false,
        tag: PICKED_ID,
        alone: false,
        later_contact: LaterContact::Allow,
        onto_earlier: OntoEarlier::Allowed,
        feet: TurnFeet::AsMade,
    };
    let mut refused = None;
    let Some((out, made, _)) = in_turns_noting(&snapshot, turned, &sequence, &mut refused)? else {
        return Err(refused.map_or(
            Error::Unsupported("a round consuming a planar wall lost a picked edge"),
            |turn| turn.refusal,
        ));
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; asked.edges.len()],
        holes: Vec::new(),
        made,
    }))
}

/// The blend `kind` of `asked`, refused as running into walls all square to its face, cut off by
/// them ([`round_into_wall::blend_into_walls`]). Edges in more than one run of joined edges (a
/// window's top and bottom edges) are blended a run at a time on a copy of `body`, each run as a
/// blend of its own on what the ones before it left, so the result is that of a feature per run:
/// in the body's own edge order, whatever order they were picked in, else the other way round.
/// `body` takes the result. `None`, `body` untouched, where no such walls are planned or a run
/// is refused both ways. `square_only`: as [`round_into_wall::LastWalls::SquareRuns`]'s `only`.
///
/// # Errors
/// A blend's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
fn square_walls(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
    square_only: bool,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let blended = |made| Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    };
    let Some(&size) = each.first() else {
        return Ok(None);
    };
    let Some(run_of) = round_into_wall::separate_square_runs(body, order, edges, size)? else {
        return Ok(
            match round_into_wall::blend_into_walls(
                body,
                order,
                kind,
                edges,
                each,
                options,
                false,
                round_into_wall::LastWalls::SquareRuns { only: square_only },
                round_into_wall::Pieces::Either,
            )? {
                Some(round_into_wall::IntoWalls::Made(made)) => Some(blended(made)),
                // (tangency-labs/solidcraft#18424) a foot left open whose step is not built
                // at this size, or failed: the refusal the first answer gave stands
                Some(
                    round_into_wall::IntoWalls::TooLarge { .. }
                    | round_into_wall::IntoWalls::Failed(_),
                )
                | None => None,
            },
        );
    };
    // a run built as a blend of its own is not held to what `square_only` asks
    if square_only || each.iter().any(|&r| r != size) {
        return Ok(None);
    }
    let Some(places) = native_places(body, order, edges)? else {
        return Ok(None);
    };
    let mut by_place: Vec<(usize, usize)> =
        places.iter().copied().zip(run_of.iter().copied()).collect();
    by_place.sort_unstable();
    let mut sequence: Vec<usize> = Vec::new();
    for (_, run) in by_place {
        if !sequence.contains(&run) {
            sequence.push(run);
        }
    }
    let turn_of: Vec<Option<usize>> = run_of.iter().copied().map(Some).collect();
    let turned = Turned {
        places: &places,
        turn_of: &turn_of,
        build: TurnBuild::Blend {
            kind,
            each,
            edge_turns,
            options,
        },
        caps: None,
        whole: false,
        strips: 0,
        measured: false,
        tag: PICKED_ID,
        alone: true,
        later_contact: LaterContact::Allow,
        onto_earlier: OntoEarlier::Allowed,
        feet: TurnFeet::AsMade,
    };
    let backwards: Vec<usize> = sequence.iter().rev().copied().collect();
    for sequence in [sequence, backwards] {
        if let Some((out, made, seen)) = in_turns(body, turned, &sequence)? {
            if !body.take_from_unchanged(&out, seen) {
                return Err(Error::ChangedMeanwhile);
            }
            return Ok(Some(blended(made)));
        }
    }
    Ok(None)
}

/// [`blend_impl`]'s kernel session on `body`; `crossing` as [`blend_on_body`] fills it.
#[allow(clippy::too_many_arguments)]
fn blend_session(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
    crossing: &mut Vec<[usize; 2]>,
    auto_turn_asked: &std::cell::Cell<bool>,
    met_a_turn: &std::cell::Cell<bool>,
    unmapped_edge: &std::cell::Cell<bool>,
    limit: &std::cell::Cell<PolygonLimit>,
) -> Result<Blended> {
    let run = |crossing: &mut Vec<[usize; 2]>, trim: &ConcaveTrim| {
        // (not upstream, solidcraft#45899) what is no result without another edge's blend is kept
        // aside and the body put back, until that blend is added
        let mut unfinished = None;
        let (mut apart, mut strip) = (false, false);
        let before = (crate::session::note(), crate::session::failed_so_far());
        let ran = with_body("blend", body, |k, b| {
            // (a body that can't be copied is chamfered without that check)
            let asked = (kind == Blend::Chamfer)
                .then(|| b.clone_standing_for_self().ok())
                .flatten();
            let held = held_chamfers();
            let made = blend_session_on(
                k, b, order, kind, edges, each, edge_turns, setbacks, corners, options, crossing,
                trim,
            )?;
            // (not upstream, solidcraft#40576) refused, so the body is put back
            if let (Some(asked), Ok(_)) = (&asked, &made) {
                if let Some(picked) = asked_edges_on(asked, order, edges) {
                    apart = only_cut_apart(k, asked, b, &picked, each)?;
                    strip = !apart
                        && keeps_the_strip(
                            k,
                            (asked, &*b),
                            &picked,
                            each,
                            None,
                            held_chamfers() != held,
                        )?;
                }
                if apart {
                    return Ok(Err(cut_apart()));
                }
                if strip {
                    return Ok(Err(strip_kept()));
                }
            }
            let must_have = match &*trim.left_without.borrow() {
                Some(left) if setbacks.is_empty() && corners == Corners::Filled => left.must_have,
                _ => None,
            };
            let (Ok(made), Some(at)) = (&made, must_have) else {
                return Ok(made);
            };
            let refusal = left_without_its_round(at);
            unfinished = Some(Unfinished {
                body: brep_copy(k, b)?,
                made: made.clone(),
                refusal: refusal.clone(),
            });
            Ok(Err(refusal))
        });
        if trim.auto_turn_asked.get() {
            auto_turn_asked.set(true);
        }
        if trim.met_a_turn.get() {
            met_a_turn.set(true);
        }
        unmapped_edge.set(trim.unmapped_edge.get());
        let (mut all, noted) = (limit.get(), trim.limit.get());
        all.at |= noted.at;
        all.near |= noted.near;
        limit.set(all);
        if apart || strip {
            crate::session::note_back(before.0);
            crate::session::failure_back(before.1);
            return Err(if apart { cut_apart() } else { strip_kept() });
        }
        if let Some(Unfinished {
            body: blended,
            made,
            refusal,
        }) = unfinished
        {
            let Some(left) = trim.left_without.take() else {
                return Err(refusal);
            };
            let (_, seen) = body.copy_counted()?;
            let blended = Body::new(blended);
            let added: Vec<usize> = left.edges.iter().map(|&(place, ..)| place).collect();
            let made = or_without_them(&blended, kind, options, made, left)?;
            if added
                .iter()
                .any(|&place| made.dropped.get(place) == Some(&true))
            {
                return Err(refusal);
            }
            crate::session::note_back(before.0);
            crate::session::failure_back(before.1);
            if !body.take_from_unchanged(&blended, seen) {
                return Err(Error::ChangedMeanwhile);
            }
            return Ok(made);
        }
        let made = ran??;
        // (not upstream, #33887) an asked edge a larger blend took off whole, its own blend
        // missing: both built. Where that fails, the blend without it stands, and says so
        let made = match trim.left_without.take() {
            Some(left) if setbacks.is_empty() && corners == Corners::Filled => {
                or_without_them(body, kind, options, made, left)?
            }
            _ => made,
        };
        // When today's steps still leave an asked round out, try cutting overlapping rounds
        // together from the untouched input if that keeps more picks.
        if made.dropped.contains(&true)
            && kind == Blend::Round
            && edges.len() > 1
            && setbacks.is_empty()
            && corners == Corners::Filled
            && !any_swept(options.turn, edge_turns)
            && !estimated_sizes()
        {
            if let Some(dropped_input) = trim.dropped_input.take() {
                let note = crate::session::note();
                let failed = crate::session::failed_so_far();
                let before = Body::new(dropped_input.input);
                match crate::attempts::run_opt("ops.blend.overlapping_rounds_dropped", || {
                    blend_running_out(
                        &before,
                        None,
                        kind,
                        &dropped_input.edges,
                        &dropped_input.sizes,
                        options.contract,
                        options.judge,
                        RunOutPlan::OverlappingRounds,
                    )
                }) {
                    Ok(Some(mut overlap)) => {
                        let mut mapped = vec![false; made.dropped.len()];
                        spread_dropped(&overlap.dropped, &dropped_input.places, &mut mapped);
                        let before_dropped = made.dropped.iter().filter(|&&d| d).count();
                        let after_dropped = mapped.iter().filter(|&&d| d).count();
                        if after_dropped < before_dropped {
                            let (_, seen) = body.copy_counted()?;
                            if !body.take_from_unchanged(&before, seen) {
                                return Err(Error::ChangedMeanwhile);
                            }
                            overlap.dropped = mapped;
                            return Ok(overlap);
                        }
                        crate::session::note_back(note);
                        crate::session::failure_back(failed);
                    }
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => {
                        return Err(e);
                    }
                    Ok(None) | Err(_) => {
                        crate::session::note_back(note);
                        crate::session::failure_back(failed);
                    }
                }
            }
        }
        Ok(made)
    };
    // A round asked alone keeps the edges past a face it is bigger than (#30466); a round
    // overflowing beside others is built first on its own (overflow first), and keeping its
    // edges there can leave the others no corner to meet it in: those roll past, as before.
    let overflow = if edges.len() == 1 {
        options.edge_overflow
    } else {
        EdgeOverflow::RollPast
    };
    if overflow.keeps_edges() {
        EDGES_KEPT.with(|n| n.set(n.get().wrapping_add(1)));
    }
    // set where a try keeps a side on its own face at a joint (#20018)
    let kept = std::cell::Cell::new(false);
    let run = |crossing: &mut Vec<[usize; 2]>, trim: &ConcaveTrim| {
        let made = run(crossing, trim);
        if trim.kept_at_a_joint.get() {
            kept.set(true);
        }
        made
    };
    let whole_blend = |sides: JointSides, crossing: &mut Vec<[usize; 2]>| -> Result<Blended> {
        let trim = ConcaveTrim::on()
            .overflowing(overflow)
            .riding(options.edge_overflow)
            .joining(sides);
        let tried = crate::attempts::begin("ops.session.run");
        let built = run(crossing, &trim);
        tried.end(&built);
        // A blend whose rail leaves its face where a seam splits its concave edge: built once more
        // with the edge whole, since the walls past the face trim one blend, not two joined there
        // (solidcraft#32172). Refused too, the larger of the two sizes is named.
        let mut whole = None;
        if let Err(Error::TooLarge {
            why:
                Some(
                    RoomReason::RailLeavesFace
                    | RoomReason::PastFacesNotBuilt
                    | RoomReason::PastFacesCornerNotBuilt
                    | RoomReason::PastFacesEndNotBuilt,
                ),
            ..
        }) = &built
        {
            if split_by_seams(body, order, edges, each)? {
                let mut crossed = Vec::new();
                let trim = ConcaveTrim::on()
                    .overflowing(overflow)
                    .off_seams()
                    .joining(sides);
                match crate::attempts::run("ops.session.edge_whole", || run(&mut crossed, &trim)) {
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    Err(e) => whole = Some(e),
                    made => {
                        *crossing = crossed;
                        return made;
                    }
                }
            }
        }
        let made = match built {
            // A concave round trimmed by the walls past its face's convex rims (keep-surface
            // overflow, as a session reported taking it) that then failed: the blend without that
            // trim on the untouched `body`, so it is refused as before the trim, never worse (a
            // named size, not a bare failure).
            Err(e)
                if trim.taken.get() && !matches!(e, Error::Cancelled | Error::OutOfFuel { .. }) =>
            {
                crossing.clear();
                crate::attempts::run("ops.session.untrimmed_retry", || {
                    run(
                        crossing,
                        &ConcaveTrim::with(false)
                            .overflowing(overflow)
                            .joining(sides),
                    )
                })
            }
            other => other,
        };
        match (made, whole) {
            (Err(e), Some(whole)) => Err(larger_fit(e, whole)),
            (made, _) => made,
        }
    };
    // with the sides at joints kept, then, where that refuses, rolled over (#20018)
    with_joint_sides(|sides| {
        if sides == JointSides::RolledOver {
            crossing.clear();
        }
        kept.set(false);
        let made = whole_blend(sides, crossing);
        (made, kept.get())
    })
}

/// The refusal of a chamfer that [`only_cut_apart`] finds.
fn cut_apart() -> Error {
    Error::BlendFailed {
        class: solidcore::error::ErrorKind::Failed,
        status: solidcore::error::SM_ERR,
        phrase: "the chamfer's face would cut the body into pieces with nothing taken off".into(),
    }
}

/// The most faces of a body whose volume is measured after every chamfer ([`keeps_the_strip`]).
const FEW_FACES: usize = 60;

/// How many chamfers were held at every station or by their edges' own sections so far: refused,
/// either is built another way ([`held_or_one_offset`]).
fn held_chamfers() -> (u64, u64) {
    use solidcore::blend::fillet_executive::session::{
        chains_by_own_sections, open_chains_held_stationwise,
    };
    (open_chains_held_stationwise(), chains_by_own_sections())
}

/// Not upstream (solidcraft#43332): whether the chamfer `after` of the edges `picked` on `before`, by
/// `sizes`, kept the strip beside it instead of the body ([`takes_too_much`]). One that was `held` can
/// be built another way, so taking too much is enough; another has to have lost most of the body. The
/// volume of a body of many faces is measured only for one held, or that lost half of its faces: a
/// strip has few. `by_angle` is the first face of each edge and the angle to it, where the second size
/// is one.
fn keeps_the_strip(
    k: &Kernel,
    (before, after): (&Brep, &Brep),
    picked: &[EdgeId],
    sizes: &[f64],
    by_angle: Option<(&[FaceId], f64)>,
    held: bool,
) -> solidcore::Result<bool> {
    let (was, now) = (before.face_list().len(), after.face_list().len());
    if !held && was > FEW_FACES && 2 * now >= was {
        return Ok(false);
    }
    let strip = match (by_angle, sizes) {
        (Some((first, angle)), &[distance, ..]) => {
            strip_by_angle(k, before, picked, first, distance, angle)?
        }
        _ => None,
    };
    let taken = takes_too_much(k, before, after, picked, sizes, strip)?;
    Ok(taken.is_some_and(|share| held || share > 0.5))
}

/// The refusal of a chamfer that [`keeps_the_strip`].
fn strip_kept() -> Error {
    Error::BlendFailed {
        class: solidcore::error::ErrorKind::Failed,
        status: solidcore::error::SM_ERR,
        phrase: "the chamfer would take the body away, not the strip at its edge".into(),
    }
}

/// The refusal of a round that leaves the edge whose middle is `at` without its own.
fn left_without_its_round(at: Vec3) -> Error {
    Error::BlendFailed {
        class: solidcore::error::ErrorKind::Failed,
        status: solidcore::error::SM_ERR,
        phrase: format!(
            "the edge at ({:.3}, {:.3}, {:.3}) would be left without its round, because the round of the edge it meets reaches its far end",
            at.x, at.y, at.z
        ),
    }
}

/// `made`, the blend on `body` that an overflowing blend took the edges of `left` out of, with
/// their own blends too ([`taken_whole::with_taken_edges`]); as it is, `body` untouched, where
/// those do not build.
///
/// # Errors
/// A cancellation, the fuel run out, or the body changed meanwhile.
/// `body` then holds the blend without those edges' own, not what the caller gave: SolidCraft
/// blends a copy it drops on any error.
fn or_without_them(
    body: &Body,
    kind: Blend,
    options: BlendOptions,
    mut made: Blended,
    left: LeftWithout,
) -> Result<Blended> {
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let places: Vec<usize> = left.edges.iter().map(|&(place, ..)| place).collect();
    match crate::attempts::run_opt("ops.blend.with_taken_edges", || {
        taken_whole::with_taken_edges(body, kind, &made.made, left, options)
    }) {
        Ok(Some(faces)) => {
            made.made = faces;
            for place in places {
                if let Some(flag) = made.dropped.get_mut(place) {
                    *flag = false;
                }
            }
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e);
        }
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
        }
    }
    Ok(made)
}

/// Whether a seam splits a concave edge of the chain `edges` of `body` (blended at `sizes`, one
/// an edge) into pieces that [`off_short_seam_pieces`] leaves apart for their length
/// ([`PieceLength::AnyConcave`]). `false` where the question cannot be asked: asked only of a
/// blend that has been refused, it decides whether that is built once more.
///
/// # Errors
/// A cancellation, or the fuel run out.
fn split_by_seams(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
) -> Result<bool> {
    if edges.len() < 2 || sizes.len() != edges.len() {
        return Ok(false);
    }
    let read = |k: &mut Kernel, b: &mut Brep, list: &[EdgeId]| {
        let picked: Vec<EdgeId> = edges.iter().filter_map(|&i| list.get(i).copied()).collect();
        if picked.len() != edges.len() {
            return Ok(false);
        }
        let short = short_seam_piece_faces(k, b, &picked, sizes, PieceLength::Short)?;
        let any = short_seam_piece_faces(k, b, &picked, sizes, PieceLength::AnyConcave)?;
        Ok(any.len() > short.len())
    };
    let asked = match order {
        Some(order) => body.copy_with_order(order).and_then(|(copy, mapped)| {
            with_body("split_by_seams", &copy, |k, b| read(k, b, &mapped.edges))
        }),
        None => measure_body("split_by_seams", body, |k, b| {
            let list = b.edge_list().to_vec();
            read(k, b, &list)
        }),
    };
    match asked {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        asked => Ok(asked.unwrap_or(false)),
    }
}

/// [`blend_session`]'s run on the kernel's body, its sessions' concave-overflow trim `trim`.
#[allow(clippy::too_many_arguments)]
fn blend_session_on(
    k: &mut Kernel,
    b: &mut Brep,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
    crossing: &mut Vec<[usize; 2]>,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Blended>> {
    with_made_faces(k, b, |k, b| {
        blend_on_body(
            k, b, order, kind, edges, each, edge_turns, setbacks, corners, options, crossing, trim,
        )
    })
}

/// `build` on the kernel's body, with [`Blended::made`] the faces it made, as the kernel's
/// fillet sessions mark them: its log on for this blend, whatever the caller had it at, and
/// put back after.
fn with_made_faces(
    k: &mut Kernel,
    b: &mut Brep,
    build: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<Result<Blended>>,
) -> solidcore::Result<Result<Blended>> {
    let outer = k.blend_face_log.replace(BlendFaceLog::default());
    let ran = build(k, b);
    let ours = std::mem::replace(&mut k.blend_face_log, outer);
    let made: HashSet<FaceId> = ours
        .iter()
        .flat_map(|log| log.sessions.iter().flatten())
        .map(|m| m.face)
        .collect();
    Ok(ran?.map(|mut blended| {
        if let (Some(log), Some(ours)) = (k.blend_face_log.as_mut(), ours) {
            log.sessions.extend(ours.sessions);
        }
        blended.made = b
            .face_list()
            .iter()
            .enumerate()
            .filter(|(_, f)| made.contains(f))
            .map(|(i, _)| i)
            .collect();
        blended
    }))
}

/// The asked edges of `asked` on the kernel's body `b`, as the blend reads them; `None`
/// for a pick that is not there.
fn asked_edges_on(b: &Brep, order: Option<&crate::Order>, edges: &[usize]) -> Option<Vec<EdgeId>> {
    let edge_order = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
    let picked = each_once(edge_order, edges).ok()?;
    if order.is_some() && picked.iter().any(|e| !b.edge_list().contains(e)) {
        return None;
    }
    Some(picked)
}

/// (solidcore#3742) Constant rounds of a planar face's whole rim with smaller rounds on edges
/// between cylinders square to it, which every route above refused for a corner it does not
/// build: the setback corner where a wall meets the rim, whose setback a neighbouring mitre of
/// the rim cuts off. Built in two passes on `body` ([`curved_rim_plan`]): the rim first, then
/// the walls' rounds running on along the rim's mitres to where its rails cross, which needs no
/// setback. Tried last, so a selection the single pass or any other route builds keeps its
/// result. Whether the plan applies is read first on a copy, so a selection it does not cover
/// costs no edit and reports no failure. `body` takes the result. `None`, `body` untouched and
/// the failure the refusal before reported put back, where the plan does not apply or a pass
/// refuses.
///
/// # Errors
/// A pass's cancellation, the session running out of fuel, or the body changing meanwhile.
fn curved_rim_in_passes(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let failed = crate::session::failed_so_far();
    let applies = measure_body("curved_rim_plan", body, |k, b| {
        let Some(picked) = asked_edges_on(b, order, edges) else {
            return Ok(false);
        };
        Ok(matches!(
            curved_rim_plan(k, b, &picked, each)?,
            MixedSaddlePlan::Passes(_)
        ))
    });
    match applies {
        Ok(true) => {}
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e);
        }
        Ok(false) | Err(_) => {
            crate::session::failure_back(failed);
            return Ok(None);
        }
    }
    let ran = with_joint_sides(|sides| {
        let mut kept = false;
        let ran = with_body("blend", body, |k, b| {
            with_made_faces(k, b, |k, b| {
                let Some(picked) = asked_edges_on(b, order, edges) else {
                    return Ok(Err(Error::Argument));
                };
                let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
                let mut dropped = vec![false; edges.len()];
                // as the single pass's session trims these rounds: several edges roll past
                let trim = ConcaveTrim::on()
                    .overflowing(EdgeOverflow::RollPast)
                    .joining(sides);
                let passes = mixed_saddle_passes(
                    k,
                    b,
                    &picked,
                    each,
                    edge_turns,
                    options,
                    expect,
                    &mut dropped,
                    &mut Vec::new(),
                    &trim,
                    curved_rim_plan,
                );
                kept |= trim.kept_at_a_joint.get();
                let passes = passes?;
                // where the plan does not apply, a refusal, so the body is put back
                Ok(passes.unwrap_or(Err(Error::NoRoom)))
            })
        });
        (ran.and_then(|made| made), kept)
    });
    match ran {
        Ok(made) => Ok(Some(made)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::failure_back(failed);
            Ok(None)
        }
    }
}

/// [`blend_impl`] on the kernel's body: every pass, its corners and refusals, the body
/// finished as the result. Where the first call is refused only for bands that cross past free
/// ends of their edges, `crossing` takes those pairs, as places in `edges`
/// ([`Stopped::crossing`]; [`crossing_in_turns`] builds them).
#[allow(clippy::too_many_arguments)]
fn blend_on_body(
    k: &mut Kernel,
    b: &mut Brep,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
    crossing: &mut Vec<[usize; 2]>,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Blended>> {
    blend_on_body_inner(
        k, b, order, kind, edges, each, edge_turns, setbacks, corners, options, crossing, None,
        true, trim,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn blend_on_body_inner(
    k: &mut Kernel,
    b: &mut Brep,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
    options: BlendOptions,
    crossing: &mut Vec<[usize; 2]>,
    expect_override: Option<Expect>,
    allow_mixed_saddle: bool,
    trim: &ConcaveTrim,
) -> solidcore::Result<Result<Blended>> {
    let turn = options.turn;
    let has_swept = any_swept(turn, edge_turns);
    let edge_order = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
    let picked = match each_once(edge_order, edges) {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    if order.is_some() && picked.iter().any(|e| !b.edge_list().contains(e)) {
        return Ok(Err(Error::Argument));
    }
    let vertices: Vec<usize> = setbacks.iter().map(|s| s.vertex).collect();
    let vertex_order = order.map_or_else(|| b.vertex_list(), |o| o.vertices.as_slice());
    let back: Vec<(VertexId, f64)> = match each_once(vertex_order, &vertices) {
        Ok(vs) => vs
            .into_iter()
            .zip(setbacks)
            .map(|(v, s)| (v, s.distance))
            .collect(),
        Err(e) => return Ok(Err(e)),
    };
    if order.is_some() && back.iter().any(|(v, _)| !b.vertex_list().contains(v)) {
        return Ok(Err(Error::Argument));
    }
    // Only where these rounds can be cut together from the original instead
    // ([`RunOutPlan::OverlappingRounds`]) does an inside-out result need finding here; every
    // other caller measures the solid it is handed, as before.
    let cut_together = kind == Blend::Round
        && picked.len() > 1
        && back.is_empty()
        && corners == Corners::Filled
        && !has_swept
        && or_nothing(solidcore::blend::run_out::plan_overlapping_rounds(
            k, b, &picked, each,
        ))?
        .flatten()
        .is_some();
    let contract = options.contract;
    let expect = match expect_override {
        Some(e) => e,
        None => blend_expect(k, b, contract)?,
    }
    .judged_by(options.judge);
    let mut dropped = vec![false; edges.len()];
    if picked.len() > 1
        && back.is_empty()
        && corners == Corners::Filled
        && !has_swept
        && options.chamfer_corner == ChamferCorner::Mitre
        && matches!(kind, Blend::Chamfer | Blend::Round)
    {
        if let Some(made) = separated_end_passes(k, b, &picked, each, kind, contract, trim)? {
            if let Err(e) = made {
                return Ok(Err(e));
            }
            return Ok(done(k, b, expect, contract)?.map(|()| Blended {
                dropped,
                holes: Vec::new(),
                made: Vec::new(),
            }));
        }
    }
    // constant rounds between planes, built in closed form ([`exact_round`]); anything it does
    // not cover, or a result that does not finish, goes to the fillet sessions as before.
    // `exact_round::endings` only covers valence-3 vertices with 1 or 3 rounded edges and
    // vertices of valence 4 or more with all rounded (never a 2-round sharp-side-edge turn where
    // `Turn::Auto` differs from `Turn::Mitre`), so `Turn::Auto` is semantically identical here.
    if kind == Blend::Round && !has_swept && back.is_empty() && corners == Corners::Filled {
        let tried = crate::attempts::begin("ops.session.exact_round");
        let exact = exact_round::round_on(k, b, &picked, each);
        let tried = match &exact {
            Ok(Some(_)) => Some(tried),
            other => {
                tried.end_opt(other);
                None
            }
        };
        if let Some((rounded, made)) = exact? {
            let finished = finish_under(k, rounded, expect, contract);
            if let Some(tried) = tried {
                match &finished {
                    Ok(Ok(_)) => tried.built(),
                    Ok(Err(e)) => tried.failed(&("finish", e)),
                    Err(e) => tried.failed(e),
                }
            }
            if let Ok((r, _)) = finished? {
                *b = r;
                if let Some(log) = k.blend_face_log.as_mut() {
                    log.sessions.push(
                        made.into_iter()
                            .map(|face| MadeBlendFace {
                                face,
                                kind: BlendFaceKind::ExactRound,
                            })
                            .collect(),
                    );
                }
                return Ok(Ok(Blended {
                    dropped,
                    holes: Vec::new(),
                    made: Vec::new(),
                }));
            }
        }
    }
    if allow_mixed_saddle
        && kind == Blend::Round
        && back.is_empty()
        && corners == Corners::Filled
        && picked.len() >= 3
    {
        // Then the smaller round between leaning walls (#36776): the plan says from the edges
        // whether the corner is one, and a pass it does not build is a refusal, as there.
        for planner in [mixed_saddle_plan as SaddlePlanner, leaning_rim_plan] {
            if let Some(res) = mixed_saddle_passes(
                k,
                b,
                &picked,
                each,
                edge_turns,
                options,
                expect,
                &mut dropped,
                crossing,
                trim,
                planner,
            )? {
                return Ok(res);
            }
        }
    }
    let section: fn(&[f64]) -> Section<'_> = match kind {
        Blend::Round => |s| Section::Round(s),
        Blend::Curvature => |s| Section::Curvature(s),
        Blend::Chord => |s| Section::Chord(s),
        Blend::Chamfer => {
            // chamfers whose Ends meet across an unblended edge: in passes (#17026)
            if let Some(made) = crossing_end_passes(
                k,
                b,
                &picked,
                each,
                turn,
                options.chamfer_corner,
                contract,
                trim,
            )? {
                if let Err(e) = made {
                    return Ok(Err(e));
                }
                return Ok(done(k, b, expect, contract)?.map(|()| Blended {
                    dropped,
                    holes: Vec::new(),
                    made: Vec::new(),
                }));
            }
            // a closed face's seam that touches the chain, or cuts off a piece of it no longer
            // than the chamfer reaches: moved off the chain first, on a copy, the pieces joined,
            // as for the rounds below (#19691, solidcore#3474)
            let off = off_short_seam_pieces(k, b, &picked, &picked, each, trim.pieces)?;
            let (picked, each) = match off {
                Some(off) => {
                    *b = off.body;
                    let each: Vec<f64> = off
                        .kept
                        .iter()
                        .filter_map(|&(i, _)| each.get(i).copied())
                        .collect();
                    (off.kept.iter().map(|&(_, e)| e).collect(), each)
                }
                None => (picked.clone(), each.to_vec()),
            };
            let sizes: Vec<ChamferSize> = each
                .iter()
                .map(|&d| ChamferSize::Distances([d, d]))
                .collect();
            let p = Pass {
                edges: &picked,
                section: Section::Chamfer {
                    sizes: &sizes,
                    along: &[],
                },
                laws: Vec::new(),
                setbacks: &[],
                earlier: &[],
                patches: false,
                overflow: None,
                turn,
                edge_turns: &[],
                chamfer_corner: options.chamfer_corner,
                roll_over: RollOverStep::No,
                contract,
                trim,
                seam_split: false,
                point_rides: &[],
            };
            let mut stopped = Stopped::default();
            let refused = match pass(k, b, p, &mut stopped)? {
                Ok(_) => None,
                Err(Refused::Corner(corner)) => Some(Error::CornerRefused { corner }),
                Err(Refused::Error(e)) => Some(e),
            };
            if let Some(e) = refused {
                // (#19967) for [`crossing_in_turns`]
                let at = |e: &EdgeId| picked.iter().position(|a| a == e);
                let (pairs, _) = stopped.meeting.as_chunks::<2>();
                crossing.extend(pairs.iter().filter_map(|[x, y]| Some([at(x)?, at(y)?])));
                return Ok(Err(e));
            }
            return Ok(done(k, b, expect, contract)?.map(|()| Blended {
                dropped,
                holes: Vec::new(),
                made: Vec::new(),
            }));
        }
    };
    // Where two picks meet at a vertex that is there only for splits of the faces beside them on
    // their own surfaces (a seam, or the slivers a boolean leaves on a tube's cylinder), the
    // blend runs through that vertex as along one edge: those splits are taken out before the
    // construction, which then meets no corner there (#16654).
    let through = if back.is_empty() {
        without_splits_with_ends(k, b, &picked, each)?
    } else {
        None
    };
    // the body is a clean copy, whose edges are not the asked ones (the crossings below)
    let merged = through.is_some();
    // the split cleanup joined picks into others: the overflowing rounds do not go first then,
    // as before #23831. Where the splits came out and every pick stayed (a corner three or more
    // picks share stays a vertex), they may.
    let split_joined = through
        .as_ref()
        .is_some_and(|d| d.picks.len() < picked.len());
    // the pieces of one edge that a line across its faces cut are a lone round, which keeps the
    // edges past a face it is bigger than as on that edge whole (#39728)
    if split_joined
        && through
            .as_ref()
            .is_some_and(|d| is_lone_round(d.picks.len()))
        && options.edge_overflow.keeps_edges()
        && !trim.keep_edges.replace(true)
    {
        EDGES_KEPT.with(|n| n.set(n.get().wrapping_add(1)));
    }
    // each pick's place among the asked edges, through the cleanups below, for `dropped`
    let places: Vec<usize> = match &through {
        Some(d) => d.kept.clone(),
        None => (0..picked.len()).collect(),
    };
    // the asked edges, at their places in `edges`, for the crossings noted below
    let asked = picked.clone();
    let (picked, sizes, remapped_turns): (Vec<EdgeId>, Vec<f64>, Vec<EdgeEndTurns>) = match through
    {
        Some(d) => {
            *b = d.body;
            let sizes = d
                .kept
                .iter()
                .map(|&i| each.get(i).copied().unwrap_or(0.0))
                .collect();
            let remapped_turns = if edge_turns.is_empty() {
                Vec::new()
            } else {
                d.end_picks
                    .iter()
                    .filter_map(|&(s_i, e_i)| {
                        Some(EdgeEndTurns {
                            start: edge_turns.get(s_i).copied()?,
                            end: edge_turns.get(e_i).copied()?,
                        })
                    })
                    .collect()
            };
            (d.picks, sizes, remapped_turns)
        }
        None => (
            picked,
            each.to_vec(),
            edge_turns
                .iter()
                .copied()
                .map(EdgeEndTurns::uniform)
                .collect(),
        ),
    };
    // a piece of the chain that a closed face's seam (a B-spline's, a cone's or a torus's) cuts
    // off no longer than the blend reaches, or a seam that touches the chain: the seam moved off
    // the chain first, on a copy, the pieces joined (#19691, #23648, #19689, solidcore#3474)
    let (picked, sizes, asked, places, remapped_turns) =
        match off_short_seam_pieces(k, b, &picked, &asked, &sizes, trim.pieces)? {
            Some(off) => {
                *b = off.body;
                let sizes = off
                    .kept
                    .iter()
                    .filter_map(|&(i, _)| sizes.get(i).copied())
                    .collect();
                let places = off
                    .kept
                    .iter()
                    .filter_map(|&(i, _)| places.get(i).copied())
                    .collect();
                let remapped_turns = if remapped_turns.is_empty() {
                    Vec::new()
                } else {
                    off.kept
                        .iter()
                        .filter_map(|&(i, _)| remapped_turns.get(i).copied())
                        .collect()
                };
                let picks = off.kept.iter().map(|&(_, e)| e).collect();
                (picks, sizes, off.asked, places, remapped_turns)
            }
            None => (picked, sizes, asked, places, remapped_turns),
        };
    let each = sizes.as_slice();
    let edge_turns = remapped_turns.as_slice();
    // a strip the joined rounds swallow is blended as one that no split crosses: in one pass its
    // one round could leave the strip's other edge without its own and say nothing (#39728).
    // Failing to tell is no strip, a cancel aside
    let joined_strip = split_joined && kind == Blend::Round && {
        let of = solidcore::blend::run_out::RunOutKind::Round;
        match solidcore::blend::run_out::swallowed_strips(k, b, &picked, of, each) {
            Err(e) if e.is_cancelled() => return Err(e),
            strips => strips.is_ok_and(|strips| !strips.is_empty()),
        }
    };
    let may_go_first = OVERFLOW_GOES_FIRST
        && (!split_joined || joined_strip)
        && back.is_empty()
        && corners == Corners::Filled
        && picked.len() > 1;
    // a round that may be the Roll-over's concave chain asked on its own (#10876), of one edge
    // too (#19476: the foot of a cylinder that stands through a face)
    let asked_alone =
        kind == Blend::Round && !has_swept && back.is_empty() && corners == Corners::Filled;
    let may_be_chain = asked_alone && has_end_arc(k, b, &picked)?;
    // the untouched input, for the overflowing rounds to go first on, or the chain to be built on
    let fresh = if may_go_first || may_be_chain {
        Some(brep_copy(k, b)?)
    } else {
        None
    };
    // the blend corner's Roll-over (#10876): its corners are noted where the corners step
    // refuses them; a round asked of the event's concave chain on its own (B1 rounded by an
    // earlier feature: [`is_concave_chain`], the ledge's edges once B1 is rounded, never a
    // pocket floor's) is the event's second pass where the first call refuses it
    let step = if may_go_first && kind == Blend::Round && !has_swept {
        RollOverStep::Classify
    } else {
        RollOverStep::No
    };
    // the input's edge order, for the asked edges' places in a copy of it
    let input_order = b.edge_list().to_vec();
    // #33398: classify geometrically swallowed tangent bridges (prior corner-blend arcs whose
    // entire control polygon lies within both arriving equal-radius round bands) before building
    // so the selected edge set is built once with no failure-driven retry.
    let mut pass_edges = picked.clone();
    let mut pass_sizes = each.to_vec();
    let mut pass_edge_turns: Vec<(EdgeId, EdgeEndTurns)> = picked
        .iter()
        .copied()
        .zip(edge_turns.iter().copied())
        .collect();
    if kind == Blend::Round && corners == Corners::Filled && back.is_empty() && picked.len() > 1 {
        let bridges = swallowed_tangent_bridges(k, b, &picked, each, BAND_CHAIN_TANGENCY)?;
        if !bridges.is_empty() {
            let group = edge_turns
                .iter()
                .map(|t| t.max_turn().group)
                .max()
                .unwrap_or(0);
            let bridge_turn = EdgeEndTurns::uniform(EdgeTurn { turn, group });
            for (be, br) in bridges {
                pass_edges.push(be);
                pass_sizes.push(br);
                pass_edge_turns.push((be, bridge_turn));
            }
        }
    }
    let mut stopped = Stopped::default();
    let p = Pass {
        edges: &pass_edges,
        section: section(&pass_sizes),
        laws: Vec::new(),
        setbacks: &back,
        earlier: &[],
        patches: corners == Corners::Open,
        overflow: may_go_first.then_some(Overflow {
            classify_only: false,
        }),
        turn,
        edge_turns: &pass_edge_turns,
        chamfer_corner: ChamferCorner::Mitre,
        roll_over: step,
        contract,
        trim,
        seam_split: false,
        point_rides: &[],
    };
    // a round whose ball's contact may cross a tangent seam of the faces it rolls on partway
    // along an edge: the body as it is before the pass, for the pass again with each such edge
    // split there ([`pass_split_at_contact_crossings`]); a failed pass keeps the session's
    // edits of the body
    // Taken only while [`blend_impl_in`] runs its last try ([`SeamSplit::Armed`]); while its
    // routes first run, such a round is only noted, so the blend runs as without the split
    let split_state = seam_split();
    let before = if split_state != SeamSplit::Off
        && kind == Blend::Round
        && !has_swept
        && back.is_empty()
        && corners == Corners::Filled
        // the probe only decides whether the last try is worth arming: any error of it but a
        // cancellation is "no seam", so it never fails a round main builds
        && match may_cross_seams(k, b, &picked, each) {
            Ok(may) => may,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => false,
        } {
        if split_state == SeamSplit::Armed {
            b.snapshot().ok()
        } else {
            let _ = SEAM_SPLIT.try_with(|c| c.set(SeamSplit::Watching(true)));
            None
        }
    } else {
        None
    };
    // the faces the sessions logged before the pass, for the pass again
    let log_before = before.is_some().then(|| k.blend_face_log.clone());
    // (#16948) an end of the round's edges may be a point the face beside it closes to, up to which
    // the ball can ride a sharp edge: asked before the pass, reading the body only, and tried
    // once everything below refused ([`ride_to_a_point`])
    let may_ride = kind == Blend::Round
        && !has_swept
        && back.is_empty()
        && corners == Corners::Filled
        && match may_ride_to_a_point(k, b, &pass_edges, &pass_sizes) {
            Ok(may) => may,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => false,
        };
    let ride_from = if may_ride && trim.ride_edges {
        b.snapshot()
            .ok()
            .map(|saved| (saved, k.blend_face_log.clone()))
    } else {
        None
    };
    let dropped_before = dropped.clone();
    let mut tried = crate::attempts::begin("ops.session.first_pass");
    tried.note("may_go_first", &may_go_first);
    tried.note("may_be_chain", &may_be_chain);
    let made = pass(k, b, p.clone(), &mut stopped);
    if let Ok(Err(_)) = &made {
        tried.note("roll_overs", &stopped.roll_overs.len());
        tried.note("overflow", &stopped.overflow.is_some());
    }
    tried.end_nested(&made);
    let mut made = made?;
    // the body as it was before the pass and the faces logged before it, for the split pass
    // ([`split_from_before`]) where the first pass is refused, or where it stopped for blends
    // that overflow their faces and the overflowing rounds going first do not build either
    let mut split_from = before.zip(log_before);
    // refused so, with no overflow to go first: built again from the body as it was, each
    // such edge split where the contact crosses the seam
    if made.is_err() && stopped.roll_overs.is_empty() && stopped.overflow.is_none() {
        if let Some((saved, log)) = split_from.take() {
            let seams = &SplitAt::SEAMS;
            if let Some(split) = split_from_before(k, b, &p, seams, saved, log.as_ref())? {
                made = Ok(split);
                stopped.coupled.clear();
            }
        }
    }
    // the blend corner's Roll-over (#10876): the corners step refused it; it is built in two
    // passes on a copy of the untouched input; where they do not build or do not finish,
    // everything below runs as before (`b`, `made`, `stopped` and `fresh` as the first call
    // left them)
    if !stopped.roll_overs.is_empty() && made.is_err() {
        if let Some(input) = fresh.as_ref() {
            // the faces the sessions log, and the kernel error the first call's refusal noted,
            // put back where the passes are given up
            let log = k.blend_face_log.clone();
            let note = crate::session::note();
            let tried = crate::attempts::begin("ops.session.roll_over");
            let rolled_input = brep_copy(k, input)?;
            let mut rolled_dropped = dropped.clone();
            let mut rolled_picks = vec![false; picked.len()];
            let rolled = roll_over(
                k,
                b,
                rolled_input,
                &picked,
                each,
                section,
                turn,
                edge_turns,
                &stopped.roll_overs,
                &mut rolled_picks,
                contract,
                trim,
            )
            .and_then(|r| match r {
                // taken only where it is proved a solid as the input is, and where each
                // blend face's definition, as the body's record writes it, certifies its net
                // again (as a reader of that record does)
                Ok(rolled) => {
                    let proved = proved_as_given(k, input, expect, contract)?;
                    match finish(k, rolled, proved)? {
                        Ok(rolled) if !definitions_certify(k, &rolled)? => {
                            Ok(Err(Error::Unsupported(
                                "a roll-over whose blend faces' definitions do not certify their nets",
                            )))
                        }
                        done => Ok(done),
                    }
                }
                Err(e) => Ok(Err(e)),
            });
            tried.end_nested(&rolled);
            match rolled {
                Ok(Ok(rolled)) => {
                    *b = rolled;
                    spread_dropped(&rolled_picks, &places, &mut rolled_dropped);
                    return Ok(Ok(Blended {
                        dropped: rolled_dropped,
                        holes: Vec::new(),
                        made: Vec::new(),
                    }));
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(Err(_)) | Err(_) => {
                    k.blend_face_log = log;
                    crate::session::note_back(note);
                }
            }
        }
    }
    // a round asked of the event's concave chain on its own that the first call refuses (no
    // overflow left to go first): built as the event's second pass on a copy of the
    // untouched input (the asked edges at their places in the copy's order); where it is
    // not the chain, does not build or does not finish, the first call's refusal stands
    if asked_alone && stopped.roll_overs.is_empty() && stopped.overflow.is_none() && made.is_err() {
        if let Some(input) = fresh.as_ref() {
            // the faces the sessions log, put back where the copy is given up (its faces
            // are not the result's), and the kernel error the first call's refusal noted
            let log = k.blend_face_log.clone();
            let note = crate::session::note();
            let mut copy = brep_copy(k, input)?;
            let copy_list = copy.edge_list().to_vec();
            let mapped: Option<Vec<EdgeId>> = picked
                .iter()
                .map(|e| {
                    input_order
                        .iter()
                        .position(|x| x == e)
                        .and_then(|i| copy_list.get(i).copied())
                })
                .collect();
            let ends = match &mapped {
                Some(mapped) if is_concave_chain(k, &mut copy, mapped)? => {
                    concave_chain_ends(k, &mut copy, mapped)?
                }
                _ => Vec::new(),
            };
            if let (Some(mapped), false) = (mapped, ends.is_empty()) {
                let alone = Alone {
                    chain: &mapped,
                    sizes: each,
                    ends: &ends,
                    section,
                    turn,
                    edge_turns,
                };
                match crate::attempts::run_nested("ops.session.chain_alone", || {
                    chain_alone(k, copy, input, alone, expect, contract, trim)
                }) {
                    Ok(Ok(rolled)) => {
                        *b = rolled;
                        return Ok(Ok(Blended {
                            dropped,
                            holes: Vec::new(),
                            made: Vec::new(),
                        }));
                    }
                    Err(e) if e.is_cancelled() => return Err(e),
                    Ok(Err(_)) | Err(_) => {}
                }
            }
            k.blend_face_log = log;
            crate::session::note_back(note);
        }
    }
    // blends refused only for bands that cross past free ends of their edges (#22798): the
    // pairs, by their places in `edges`, for [`crossing_in_turns`]
    if !merged && made.is_err() && stopped.overflow.is_none() {
        let at = |e: &EdgeId| asked.iter().position(|a| a == e);
        let (pairs, _) = stopped.crossing.as_chunks::<2>();
        crossing.extend(pairs.iter().filter_map(|[x, y]| Some([at(x)?, at(y)?])));
    }
    if stopped.overflow.is_some() {
        let Some(fresh) = fresh else {
            return Ok(Err(Error::Exception));
        };
        let coupled = std::mem::take(&mut stopped.coupled);
        let tangent = std::mem::take(&mut stopped.tangent);
        let overflowing = stopped.overflow.take().unwrap_or_default();
        let mut first_picks = vec![false; picked.len()];
        let first = match crate::attempts::run_nested("ops.session.overflow_first", || {
            overflow_first(
                k,
                b,
                fresh,
                &picked,
                each,
                section,
                turn,
                edge_turns,
                &overflowing,
                &coupled,
                &tangent,
                split_from.filter(|_| stopped.roll_overs.is_empty()),
                &p,
                &mut first_picks,
                expect,
                contract,
                trim,
            )
        })? {
            Ok(made) => {
                // the input's copy, for an asked edge the overflowing blend took off whole
                // (of a curvature round neither: the intersection takes half a minute to fail on
                // its freeform faces)
                let input = if first_picks.contains(&true) && kind != Blend::Curvature {
                    or_nothing(brep_copy(k, b))?
                } else {
                    None
                };
                if kind == Blend::Round && picked.len() > 1 && first_picks.contains(&true) {
                    if let Some(ref copy) = input {
                        if let Some(native_edges) = picked
                            .iter()
                            .map(|e| input_order.iter().position(|x| x == e))
                            .collect::<Option<Vec<_>>>()
                        {
                            if let Some(saved) = or_nothing(brep_copy(k, copy))? {
                                trim.dropped_input.replace(Some(DroppedInput {
                                    input: saved,
                                    edges: native_edges,
                                    sizes: each.to_vec(),
                                    places: places.clone(),
                                }));
                            }
                        }
                    }
                }
                *b = made;
                spread_dropped(&first_picks, &places, &mut dropped);
                // overflow_first has already checked the chosen attempt's full solid.
                let made = if cut_together && turned_inside_out(k, b)? {
                    Err(Error::NoRoom)
                } else {
                    Ok(())
                };
                // such an edge's own blend may take off material the larger one leaves: noted,
                // for [`taken_whole::with_taken_edges`] to build both
                if let (Ok(()), Some(mut input)) = (&made, input) {
                    let order = input.edge_list().to_vec();
                    let at = |e: &EdgeId| input_order.iter().position(|x| x == e);
                    // (what cannot be told of them leaves the blend that is made as it is)
                    let mut kept: Vec<(usize, f64)> = Vec::new();
                    for (i, _) in first_picks.iter().enumerate().filter(|(_, &gone)| !gone) {
                        if let (Some(at), Some(&size)) = (picked.get(i).and_then(at), each.get(i)) {
                            kept.push((at, size));
                        }
                    }
                    let mut must_have = None;
                    let mut left = Vec::new();
                    for (i, _) in first_picks.iter().enumerate().filter(|(_, &gone)| gone) {
                        let (Some(e), Some(&size), Some(&place)) =
                            (picked.get(i), each.get(i), places.get(i))
                        else {
                            continue;
                        };
                        let Some(at) = at(e) else { continue };
                        let turn = edge_turns.get(i).map_or(turn, |et| et.max_turn().turn);
                        let alone = together(
                            std::slice::from_ref(e),
                            section(std::slice::from_ref(&size)),
                            turn,
                            &[],
                            &[],
                            contract,
                            trim,
                        );
                        let missing = own_blend_missing(k, &input, b, alone, at, size)?;
                        if missing == Some(false) {
                            continue;
                        }
                        // no larger round took it along: its own is missing even where that
                        // does not build alone, which says nothing
                        let asked = std::iter::once((at, size)).chain(kept.iter().copied());
                        let middle = match kind {
                            Blend::Round => stopped_within(k, &mut input, &order, asked)?,
                            _ => None,
                        };
                        if missing == Some(true) || middle.is_some() {
                            left.push((place, at, size));
                        }
                        must_have = must_have.or(middle);
                    }
                    // a concave edge's blend adds material, which no intersection keeps
                    let mut convex = !left.is_empty();
                    for e in &picked {
                        convex = convex
                            && match at(e).and_then(|i| order.get(i)) {
                                Some(&e) => {
                                    or_nothing(is_concave_edge(k, &mut input, e))? == Some(false)
                                }
                                None => false,
                            };
                    }
                    if convex {
                        // one blend alone runs through no other
                        if kept.len() < 2 {
                            kept.clear();
                        }
                        trim.left_without.replace(Some(LeftWithout {
                            input,
                            edges: left,
                            together: kept,
                            must_have,
                        }));
                    }
                }
                made
            }
            Err(e) => Err(e),
        };
        if first.is_err() && ride_to_a_point(k, b, &p, may_ride, ride_from, expect)? {
            return Ok(Ok(Blended {
                dropped: dropped_before,
                holes: Vec::new(),
                made: Vec::new(),
            }));
        }
        return Ok(first.map(|()| Blended {
            dropped,
            holes: Vec::new(),
            made: Vec::new(),
        }));
    }
    if made.is_err() && ride_to_a_point(k, b, &p, may_ride, ride_from, expect)? {
        return Ok(Ok(Blended {
            dropped: dropped_before,
            holes: Vec::new(),
            made: Vec::new(),
        }));
    }
    let made = match made {
        Ok(made) => made,
        Err(Refused::Corner(corner)) => return Ok(Err(Error::CornerRefused { corner })),
        Err(Refused::Error(e)) => return Ok(Err(e)),
    };
    if corners == Corners::Filled {
        let finished = match done(k, b, expect, contract)? {
            Ok(()) if cut_together && turned_inside_out(k, b)? => Err(Error::NoRoom),
            other => other,
        };
        return Ok(finished.map(|()| Blended {
            dropped,
            holes: Vec::new(),
            made: Vec::new(),
        }));
    }
    // each corner opened: its patch removed, the edges round its hole in the result's
    // orders
    if !is_manifold_solid(b)? {
        return Ok(Err(Error::NotSolid));
    }
    let rims = match open_corners(k, b, &made.patches)? {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let edge_index: HashMap<EdgeId, usize> = b
        .edge_list()
        .iter()
        .enumerate()
        .map(|(i, &e)| (e, i))
        .collect();
    let face_index: HashMap<FaceId, usize> = b
        .face_list()
        .iter()
        .enumerate()
        .map(|(i, &f)| (f, i))
        .collect();
    let mut holes = Vec::new();
    for rim in rims {
        let mut hole = Hole::default();
        for h in rim {
            let (Some(&edge), Some(&face)) = (edge_index.get(&h.edge), face_index.get(&h.face))
            else {
                return Ok(Err(Error::Exception));
            };
            hole.edges.push(HoleEdge {
                edge,
                face,
                forward: h.forward,
            });
        }
        holes.push(hole);
    }
    Ok(done(k, b, Expect::FACES, contract)?.map(|()| Blended {
        dropped,
        holes,
        made: Vec::new(),
    }))
}

/// What [`off_short_seam_pieces`] gives: the copy with its seams turned, each pick as it is on
/// the copy now with its place in the picks asked, and the asked edges as the copy's.
struct OffSeamPieces {
    body: Brep,
    kept: Vec<(usize, EdgeId)>,
    asked: Vec<EdgeId>,
}

/// A copy of `b` with the chain `picked` (blended at `sizes`, one an edge) taken off the seams
/// of closed faces where a seam's vertex cuts off a piece of it no longer than its size (or, for
/// [`PieceLength::AnyConcave`], a concave piece of any length), or
/// where a seam touches it at a vertex ([`chain_off_short_seam_pieces`]; a size is how far a
/// round reaches from its edge at a right wedge), with each pick as it is on the copy and its
/// place in `picked`, and `asked` as the copy's edges.
/// `None`, nothing copied, where no seam cuts off such a piece or touches the chain; `None` too
/// where the turn fails: a seam is only the surface's parameterisation, and the body is blended
/// as it is.
///
/// # Errors
/// The kernel's, finding the pieces and copying the body; a cancellation of the turn.
fn off_short_seam_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    asked: &[EdgeId],
    sizes: &[f64],
    length: PieceLength,
) -> solidcore::Result<Option<OffSeamPieces>> {
    if sizes.len() != picked.len() || !sizes.iter().all(|&s| size_ok(s)) {
        return Ok(None);
    }
    if short_seam_piece_faces(k, b, picked, sizes, length)?.is_empty() {
        return Ok(None);
    }
    // a copy's ids are its own: the picks are mapped through the copy
    let (mut c, map) = brep_copy_mapped(k, b)?;
    let edge_of = |e: EntityRef| match e {
        EntityRef::Edge(x) => Some(x),
        _ => None,
    };
    let Some(picks) = crate::split::copies_of(&map, picked, EntityRef::Edge, edge_of) else {
        return Ok(None);
    };
    // the asked edges are read only where no pick was merged into another, so all are on `b`;
    // one that is not keeps its id
    let asked = asked
        .iter()
        .map(|&a| {
            crate::split::copies_of(&map, &[a], EntityRef::Edge, edge_of)
                .and_then(|c| c.first().copied())
                .unwrap_or(a)
        })
        .collect();
    match chain_off_short_seam_pieces(k, &mut c, &picks, sizes, &[], length) {
        Ok(Some(kept)) => Ok(Some(OffSeamPieces {
            body: c,
            kept,
            asked,
        })),
        Err(e) if e.is_cancelled() => Err(e),
        // none moved, or a turn that failed: the body is blended as it is
        Ok(None) | Err(_) => Ok(None),
    }
}

/// How far apart, in radians, two edges' wedges may be and still be one wedge
/// ([`edges_share_wedge`]).
const WEDGE_TOLERANCE: f64 = 1e-6;

/// Whether the faces of every edge of `body` at native edge-list indices `edges` meet at the
/// same wedge at the edge's middle (the kernel's
/// [`solidcore::blend::chamfer_side::wedge_at_middle`], the angle between the two faces'
/// outward normals there), within a millionth of a radian: for an application that groups the
/// edges of a curvature-continuous blend by their wedge, or will not blend edges of different
/// wedges in one call. An edge whose wedge the kernel answers with a status (an edge not
/// between two faces, a normal that vanishes) shares no wedge: `false`. No edges share one:
/// `true`.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges; the kernel's error from an evaluation that
/// is no status; [`Error::Internal`] for a body a panic left unfinished.
pub fn edges_share_wedge(body: &Body, edges: &[usize]) -> Result<bool> {
    measure_body("edges_share_wedge", body, |k, b| {
        let mut picked = Vec::new();
        for &i in edges {
            match b.edge_list().get(i) {
                Some(&e) => picked.push(e),
                None => return Ok(Err(Error::Argument)),
            }
        }
        let mut first: Option<f64> = None;
        for e in picked {
            let Some(wedge) = answer(wedge_at_middle(k, b, e))? else {
                return Ok(Ok(false));
            };
            match first {
                None => first = Some(wedge),
                Some(a) if wedges_differ(a, wedge) => return Ok(Ok(false)),
                Some(_) => {}
            }
        }
        Ok(Ok(true))
    })?
}

/// Whether two of the kernel's wedges are farther apart than [`WEDGE_TOLERANCE`].
#[allow(
    clippy::float_arithmetic,
    reason = "two of the kernel's angles compared with a tolerance, not a geometric quantity (docs/layers.md)"
)]
fn wedges_differ(a: f64, b: f64) -> bool {
    (a - b).abs() > WEDGE_TOLERANCE
}

/// What [`without_splits_at_picks`] gives: the copy, the picks left as its edges, and the place
/// of each in the picks asked.
pub type WithoutSplits = (Brep, Vec<EdgeId>, Vec<usize>);

/// [`WithoutSplits`] together with the original pick index owning each surviving edge's start
/// and end vertices after any collinear picks were merged across removed split vertices.
struct WithoutSplitsDetail {
    body: Brep,
    picks: Vec<EdgeId>,
    kept: Vec<usize>,
    end_picks: Vec<(usize, usize)>,
}

/// A copy of `b` without the splits of its faces where picked edges meet, the picks as its
/// edges (in their order) and the place of each in `picked`: at every vertex two or more picks
/// share where every other edge lies between two faces on one surface (a seam, or a split a
/// boolean left on a tube's cylinder or on a cove two blocks share), those edges are taken out
/// as a boolean's post-process takes such edges out, and the vertex with them where that leaves
/// it redundant. A vertex three picks share stays a corner of the blend, without the split that
/// would otherwise run between its rails (tangency-labs/solidcraft#23831: a round of a fold and
/// the two cove edges at its end, where the cove is split at the fold's height). Only the kernel decides
/// which edges are such splits (`SmBrep::RemoveTopologicalEdgesAndVertices`); every other edge
/// and vertex of the body stays. A vertex where an edge that is no such split meets the picks
/// too (the four-edge corner of #10876: two picks, a seam and a sharp edge) is a corner of the
/// body and keeps its splits. `None` when no two picks share a vertex with another edge, no
/// vertex has only splits beside its picks, no pick is left, or a pick is gone into another (the
/// removal joins two picks where it takes out the vertex between them) while the `sizes` asked
/// differ (#16654). The blend then runs through those vertices as along one edge; SolidCraft's
/// blend calls use it before their construction as [`blend`] does.
///
/// # Errors
/// The kernel's, copying the body, reading the picks' vertices and edges, and taking the splits
/// out.
pub fn without_splits_at_picks(
    k: &mut Kernel,
    b: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> solidcore::Result<Option<WithoutSplits>> {
    Ok(without_splits_with_ends(k, b, picked, sizes)?.map(|d| (d.body, d.picks, d.kept)))
}

fn without_splits_with_ends(
    k: &mut Kernel,
    b: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> solidcore::Result<Option<WithoutSplitsDetail>> {
    // the vertices two or more picks share, and the other edges there
    let mut uses: HashMap<VertexId, usize> = HashMap::new();
    for &e in picked {
        let (a, z) = edge::start_end_vertices(b, e)?;
        for v in [a, z].into_iter().flatten() {
            *uses.entry(v).or_default() += 1;
        }
    }
    let mut shared = false;
    for (&v, &n) in &uses {
        if n >= 2
            && vertex::edges(b, v, None)?
                .iter()
                .any(|e| !picked.contains(e))
        {
            shared = true;
            break;
        }
    }
    if !shared {
        return Ok(None);
    }
    // Which of those vertices have only splits beside their picks is read off the body with the
    // splits taken out at all of them: one where an edge that is no pick is left has another
    // edge of the body, and its splits stay.
    let Some((all, picks, at, pre_ends)) = splits_out_at(k, b, picked, None)? else {
        return Ok(None);
    };
    let pairs: HashSet<Vec<usize>> = at.values().cloned().collect();
    let mut only_splits = pairs.clone();
    for (&v, pair) in &at {
        if all.vertex_list().contains(&v)
            && vertex::edges(&all, v, None)?
                .iter()
                .any(|e| !picks.contains(e))
        {
            only_splits.remove(pair);
        }
    }
    let (c, picks, at, pre_ends) = if only_splits.len() == pairs.len() {
        (all, picks, at, pre_ends)
    } else if only_splits.is_empty() {
        return Ok(None);
    } else {
        let Some((c, picks, at, pre_ends)) = splits_out_at(k, b, picked, Some(&only_splits))?
        else {
            return Ok(None);
        };
        (c, picks, at, pre_ends)
    };
    if c.edge_list().len() == b.edge_list().len() {
        return Ok(None);
    }
    let (left, kept): (Vec<EdgeId>, Vec<usize>) = picks
        .iter()
        .enumerate()
        .filter(|(_, e)| c.edge_list().contains(e))
        .map(|(i, &e)| (e, i))
        .unzip();
    // Two picks the removal joined are one edge now, which takes one size: where the sizes asked
    // for a pick that is gone and for the others differ, the body is blended as it is.
    let one_size = sizes.windows(2).all(|w| w.first() == w.get(1));
    if left.is_empty() || (left.len() < picks.len() && !one_size) {
        return Ok(None);
    }
    let live_verts: HashSet<VertexId> = c.vertex_list().iter().copied().collect();
    let walk_end = |start_pick: usize, mut v: Option<VertexId>| -> (usize, Option<VertexId>) {
        let mut cur = start_pick;
        for _ in 0..picks.len() {
            let Some(vert) = v else {
                break;
            };
            if live_verts.contains(&vert) {
                break;
            }
            let Some(sharing) = at.get(&vert) else {
                break;
            };
            let Some(&next) = sharing.iter().find(|&&p| p != cur) else {
                break;
            };
            let (a, z) = pre_ends.get(next).copied().unwrap_or((None, None));
            v = if a == Some(vert) {
                z
            } else if z == Some(vert) {
                a
            } else {
                None
            };
            cur = next;
        }
        (cur, v)
    };
    let mut end_picks = Vec::new();
    for (&e, &k_idx) in left.iter().zip(&kept) {
        let (pre_a, pre_z) = pre_ends.get(k_idx).copied().unwrap_or((None, None));
        let (pick_a, end_a) = walk_end(k_idx, pre_a);
        let (pick_z, end_z) = walk_end(k_idx, pre_z);
        let (cur_s, cur_e) = edge::start_end_vertices(&c, e)?;
        let start_pick = if cur_s.is_some() && cur_s == end_a {
            pick_a
        } else if cur_s.is_some() && cur_s == end_z {
            pick_z
        } else {
            k_idx
        };
        let end_pick = if cur_e.is_some() && cur_e == end_z {
            pick_z
        } else if cur_e.is_some() && cur_e == end_a {
            pick_a
        } else {
            k_idx
        };
        end_picks.push((start_pick, end_pick));
    }
    Ok(Some(WithoutSplitsDetail {
        body: c,
        picks: left,
        kept,
        end_picks,
    }))
}

/// The vertices two or more picks share, each with the places of its picks, ascending.
type PickVertices = HashMap<VertexId, Vec<usize>>;

/// Pre-removal `(start, end)` vertices of each pick in `splits_out_at`.
type PickEnds = Vec<(Option<VertexId>, Option<VertexId>)>;

/// Output of [`splits_out_at`].
type SplitsOut = (Brep, Vec<EdgeId>, PickVertices, PickEnds);

/// [`without_splits_at_picks`]'s removal: a copy of `b` with the splits taken out at the
/// vertices two or more picks share (those whose picks are in `only`, or all of them), the
/// picks as the copy's edges, those vertices with the places of their picks, and each pick's
/// pre-removal endpoints. `None` when the picks are not all in the copy.
fn splits_out_at(
    k: &mut Kernel,
    b: &Brep,
    picked: &[EdgeId],
    only: Option<&HashSet<Vec<usize>>>,
) -> solidcore::Result<Option<SplitsOut>> {
    // a copy's ids are its own: the picks are mapped through the copy
    let (mut c, map) = brep_copy_mapped(k, b)?;
    let Some(picks) = crate::split::copies_of(&map, picked, EntityRef::Edge, |e| match e {
        EntityRef::Edge(x) => Some(x),
        _ => None,
    }) else {
        return Ok(None);
    };
    let mut seen: HashMap<VertexId, Vec<usize>> = HashMap::new();
    let mut pre_ends: PickEnds = Vec::new();
    for (i, &e) in picks.iter().enumerate() {
        let (a, z) = edge::start_end_vertices(&c, e)?;
        pre_ends.push((a, z));
        for v in [a, z].into_iter().flatten() {
            seen.entry(v).or_default().push(i);
        }
    }
    let (at, held): (PickVertices, PickVertices) = seen
        .into_iter()
        .filter_map(|(v, mut at)| {
            at.sort_unstable();
            (at.len() >= 2).then_some((v, at))
        })
        .partition(|(_, picks)| only.is_none_or(|only| only.contains(picks)));
    // the edges at a shared vertex whose splits stay (one with another edge of the body
    // there): a split that runs from it to a vertex whose splits come out stays too
    let mut stays: HashSet<EdgeId> = HashSet::new();
    for &v in held.keys() {
        stays.extend(vertex::edges(&c, v, None)?);
    }
    let mut free: HashSet<EdgeId> = HashSet::new();
    for &v in at.keys() {
        free.extend(
            vertex::edges(&c, v, None)?
                .into_iter()
                .filter(|e| !picks.contains(e) && !stays.contains(e)),
        );
    }
    // a wall whose pieces each have their own part of the turn, as a reader of a file leaves one:
    // joined with its seam in the gap the pieces leave, and the picks beside it with it. Joined
    // as below it would take the first piece's seam, which can cross the picks again (#32012).
    // Only for a blend refused without it ([`or_with_swept_walls`])
    let mut walls: Vec<EdgeId> = free.iter().copied().filter(|_| swept_walls()).collect();
    walls.sort_unstable();
    for e in walls {
        // a join before can have taken it out
        if c.edge(e).is_err() {
            continue;
        }
        if let Some(split) = swept_ruling_split(k, &mut c, e)? {
            join_across_seam(k, &mut c, e, split.faces, split.ends, &split.turned)?;
        }
    }
    let keep_edges: Vec<EdgeId> = c
        .edge_list()
        .iter()
        .copied()
        .filter(|e| !free.contains(e))
        .collect();
    let keep_vertices: Vec<VertexId> = c
        .vertex_list()
        .iter()
        .copied()
        .filter(|v| !at.contains_key(v))
        .collect();
    // the splits at the picks' vertices only: a cove's two pieces, each its own part of the
    // turn (a block's and an upright's, one of them refitted as a B-spline by a blend before),
    // cover each other past their own sweeps (#23831)
    solidcore::topology::brep::p5::remove_splits_of_one_surface(
        k,
        &mut c,
        Some(&keep_edges),
        Some(&keep_vertices),
    )?;
    c.refresh_cached_topology();
    Ok(Some((c, picks, at, pre_ends)))
}

/// `picks`, one flag per pick left after the cleanups, onto `dropped`, one per asked edge, at
/// each pick's place among the asked edges (`places`). An asked edge joined into another keeps
/// its `false`: the edge it joined carries the flag.
fn spread_dropped(picks: &[bool], places: &[usize], dropped: &mut [bool]) {
    for (&d, &place) in picks.iter().zip(places) {
        if let Some(flag) = dropped.get_mut(place) {
            *flag |= d;
        }
    }
}

/// What a blend's result must be, as its input `b` says, under `contract`
/// ([`Expect::under`]), and valid at level 2 where `b` is ([`Expect::with_valid`]).
///
/// # Errors
/// Those of [`Expect::under`] and of the check.
fn blend_expect(k: &mut Kernel, b: &mut Brep, contract: Contract) -> solidcore::Result<Expect> {
    let checked = EntryChecked::is(b);
    let expect = Expect::under(k, b, Proof::default(), contract)?;
    // the entry body its caller checked ([`BlendOptions::input_checked`]), still as it came in
    if checked && EntryChecked::take(b) {
        return Ok(expect.checked_valid());
    }
    expect.with_valid(k, b)
}

thread_local! {
    /// The write stamps of the body a blend took in whose level-2 check its caller passed
    /// ([`BlendOptions::input_checked`]), until [`blend_expect`] takes it.
    static ENTRY_CHECKED: std::cell::RefCell<Option<solidcore::topology::WriteStamps>> =
        const { std::cell::RefCell::new(None) };
}

/// [`ENTRY_CHECKED`] for one blend, put back as it was when dropped (also by a panic).
struct EntryChecked(Option<solidcore::topology::WriteStamps>);

impl EntryChecked {
    /// Holds `stamps` (`None`: no pass told) for the blend under way.
    fn of(stamps: Option<solidcore::topology::WriteStamps>) -> EntryChecked {
        EntryChecked(ENTRY_CHECKED.with(|e| e.replace(stamps)))
    }

    /// Whether `b` is the entry body its caller checked, nothing written to it since.
    fn is(b: &Brep) -> bool {
        ENTRY_CHECKED.with(|e| e.borrow().as_ref() == Some(&b.write_stamps()))
    }

    /// [`EntryChecked::is`], taking the pass: it serves one check.
    fn take(b: &Brep) -> bool {
        Self::is(b) && ENTRY_CHECKED.with(|e| e.replace(None)).is_some()
    }
}

impl Drop for EntryChecked {
    fn drop(&mut self) {
        let previous = self.0.take();
        ENTRY_CHECKED.with(|e| *e.borrow_mut() = previous);
    }
}

/// Whether a closed solid blend result encloses non-positive volume (turned inside out).
fn turned_inside_out(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<bool> {
    if !is_manifold_solid(b)? {
        return Ok(false);
    }
    if solidcore::mass::integrator::properties::brep_clearly_encloses_volume(k, b)? {
        return Ok(false);
    }
    let store = solidcore::geom::attribute::AttributeStore::default();
    let attrs = solidcore::mass::integrator::properties::PropertyAttributes {
        store: &store,
        key_of: &|_| solidcore::geom::attribute::ObjectKey(0),
    };
    match solidcore::mass::integrator::properties::brep_volume(k, b, 1e-3, &attrs) {
        Ok(v) => Ok(v <= 0.0),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// The result contract on the body in place ([`finish_under`]).
fn done(
    k: &mut Kernel,
    b: &mut Brep,
    expect: Expect,
    contract: Contract,
) -> solidcore::Result<Result<()>> {
    let made = std::mem::take(b);
    Ok(match finish_under(k, made, expect, contract)? {
        Ok((r, _)) => {
            *b = r;
            Ok(())
        }
        Err(e) => Err(e),
    })
}

/// What a Roll-over's result must be to be taken: proved a solid as the untouched `input` is,
/// under either contract. `expect` is that already where the call runs proved; else the input
/// is proved now, on a copy, and the result is held to the input's validity as `expect` holds
/// it ([`Expect::valid_as`]).
fn proved_as_given(
    k: &mut Kernel,
    input: &Brep,
    expect: Expect,
    contract: Contract,
) -> solidcore::Result<Expect> {
    if contract == Contract::Proved {
        return Ok(expect);
    }
    let mut as_given = brep_copy(k, input)?;
    Ok(Expect::of(k, &mut as_given)?.valid_as(expect))
}

/// One edge round an opened corner's hole, by the kernel's ids.
#[derive(Clone, Copy)]
struct RimEdge {
    edge: EdgeId,
    face: FaceId,
    forward: bool,
}

/// The faces of each patch removed from the solid `b`, with the edges and vertices only they
/// used, and the edges round each patch's hole as the faces beside it run them, each edge's
/// start the previous one's end. Read on the solid before anything is removed, where each
/// face's outward side is known. Each edge round a hole must lie between a face of its patch
/// and one other face, outside every patch, and the edges must close one loop (a patch that
/// is a disc), else [`Error::Unsupported`].
fn open_corners(
    k: &mut Kernel,
    b: &mut Brep,
    patches: &[Vec<FaceId>],
) -> solidcore::Result<Result<Vec<Vec<RimEdge>>>> {
    const NOT_A_DISC: Error =
        Error::Unsupported("an open corner whose patch is not a disc between the faces round it");
    let any: HashSet<FaceId> = patches.iter().flatten().copied().collect();
    let mut holes = Vec::new();
    for patch in patches {
        let mine: HashSet<FaceId> = patch.iter().copied().collect();
        let mut seen = HashSet::new();
        let mut rim: Vec<RimEdge> = Vec::new();
        for &f in patch {
            for e in face4::edges(b, f, None, false, None)? {
                if !seen.insert(e) {
                    continue;
                }
                let beside = edge::faces(b, e, None)?;
                let mut outside = beside.iter().copied().filter(|g| !mine.contains(g));
                let (Some(other), more) = (outside.next(), outside.next()) else {
                    continue;
                };
                if more.is_some() || beside.len() != 2 || any.contains(&other) {
                    return Ok(Err(NOT_A_DISC));
                }
                let Some(fu) = outer_faceuse(b, other)? else {
                    return Ok(Err(NOT_A_DISC));
                };
                let mut used = None;
                for u in edge::edgeuses(b, e, None, None)? {
                    if eu1::faceuse(b, u)? == Some(fu) {
                        used = Some(u);
                    }
                }
                let Some(u) = used else {
                    return Ok(Err(NOT_A_DISC));
                };
                rim.push(RimEdge {
                    edge: e,
                    face: other,
                    forward: b.edgeuse(u)?.orientation == OrientType::Same,
                });
            }
        }
        let ends = |h: &RimEdge| -> solidcore::Result<(Option<VertexId>, Option<VertexId>)> {
            let (s, t) = edge::start_end_vertices(b, h.edge)?;
            Ok(if h.forward { (s, t) } else { (t, s) })
        };
        let Some(&front) = rim.first() else {
            return Ok(Err(NOT_A_DISC));
        };
        let start = ends(&front)?.0;
        let mut used = vec![false; rim.len()];
        if let Some(u) = used.first_mut() {
            *u = true;
        }
        let mut hole = vec![front];
        let mut end = ends(&front)?.1;
        // each turn takes a rim edge not yet in the hole, so it ends within the rim's length
        while end != start {
            let mut next = None;
            for (i, h) in rim.iter().enumerate() {
                if !used.get(i).copied().unwrap_or(true) && ends(h)?.0 == end {
                    if next.is_some() {
                        return Ok(Err(NOT_A_DISC));
                    }
                    next = Some((i, *h));
                }
            }
            let Some((i, h)) = next else {
                return Ok(Err(NOT_A_DISC));
            };
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
            hole.push(h);
            end = ends(&h)?.1;
        }
        if hole.len() != rim.len() {
            return Ok(Err(NOT_A_DISC));
        }
        holes.push(hole);
    }
    // each face deleted once, in the patches' order, with the B-rep open for editing
    let mut order = Vec::new();
    let mut taken = HashSet::new();
    for &f in patches.iter().flatten() {
        if taken.insert(f) {
            order.push(f);
        }
    }
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let mut deleted = Ok(());
    {
        let mut state = ArenaNotifyState::new(b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        for f in order {
            let options = DeleteFaceOptions {
                delete_edges_vertices: true,
                ..DeleteFaceOptions::default()
            };
            if let Err(e) = delete_face(k, b, &mut env, &mut marks, f, options) {
                deleted = Err(e);
                break;
            }
        }
    }
    b.set_editing_enabled(editing);
    b.refresh_cached_topology();
    Ok(match deleted {
        Ok(()) => Ok(holes),
        Err(e) => Err(status(e)),
    })
}

/// The two faces of `body`'s edge at record index `edge`, each with how far its outward normal
/// at the middle of the edge faces along `dir` (the kernel's
/// [`solidcore::blend::chamfer_side::faces_along`]): for an application choosing the face a
/// chamfer's first distance is along ([`chamfer_sides`]).
///
/// # Errors
/// [`Error::Argument`] for an index past the edges or a direction that is not finite; the
/// kernel's refusal of an edge not between two faces.
pub fn edge_faces_along(body: &Body, edge: usize, dir: [f64; 3]) -> Result<[(usize, f64); 2]> {
    edge_faces_along_impl(body, None, edge, dir)
}

/// [`edge_faces_along`] with the edge and returned faces indexed by `order`.
///
/// # Errors
/// As [`edge_faces_along`] and [`Body::copy_with_order`].
pub fn edge_faces_along_ordered(
    body: &Body,
    order: &crate::Order,
    edge: usize,
    dir: [f64; 3],
) -> Result<[(usize, f64); 2]> {
    edge_faces_along_impl(body, Some(order), edge, dir)
}

fn edge_faces_along_impl(
    body: &Body,
    order: Option<&crate::Order>,
    edge: usize,
    dir: [f64; 3],
) -> Result<[(usize, f64); 2]> {
    if !dir.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    if let Some(order) = order {
        let (copy, mapped) = body.copy_with_order(order)?;
        return with_body("edge_faces_along", &copy, |k, b| {
            faces_along_indices(k, b, Some(&mapped), edge, dir)
        })?;
    }
    measure_body("edge_faces_along", body, |k, b| {
        faces_along_indices(k, b, None, edge, dir)
    })?
}

/// The face [`chamfer_sides_facing`] gives each of `edges` its first distance along when it
/// chamfers them together along `facing`, by index in `order`'s faces, and whether a tie set it:
/// no edge whose two faces lean apart along `facing` set it through its tangent chain, so the
/// faces' order did, kept across the faces tied edges share (the kernel's
/// [`solidcore::blend::chamfer_side::sides_kept_along_chains_tied`]). `edges` index `order`'s
/// edges.
///
/// # Errors
/// [`Error::Argument`] for no edges, an index past its list, an edge repeated or a direction
/// that is not finite or has no length; as [`edge_faces_along_ordered`].
pub fn chamfer_first_faces_ordered(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    facing: [f64; 3],
) -> Result<Vec<(usize, bool)>> {
    chamfer_first_faces_by(body, order, edges, facing, faces_along)
}

/// [`chamfer_first_faces_ordered`] for a direction that was carried from one frame to another:
/// leans that differ by rounding alone are a tie (the kernel's
/// [`solidcore::blend::chamfer_side::faces_along_steady`]), so an edge whose two faces lean alike
/// takes the same one whatever the direction's last digits.
///
/// # Errors
/// As [`chamfer_first_faces_ordered`].
pub fn chamfer_first_faces_steady_ordered(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    facing: [f64; 3],
) -> Result<Vec<(usize, bool)>> {
    chamfer_first_faces_by(body, order, edges, facing, faces_along_steady)
}

/// How far an edge's two faces lean along a direction, as [`faces_along`] gives it.
type LeansOf = fn(&Kernel, &mut Brep, EdgeId, Vec3) -> solidcore::Result<[(FaceId, f64); 2]>;

/// The first faces of [`chamfer_first_faces_ordered`], each edge's two leans as `leans_of` gives
/// them.
fn chamfer_first_faces_by(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    facing: [f64; 3],
    leans_of: LeansOf,
) -> Result<Vec<(usize, bool)>> {
    if edges.is_empty() || !facing.iter().all(|x| x.is_finite()) || facing.iter().all(|&x| x == 0.0)
    {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("chamfer_first_faces", &copy, |k, b| {
        let picked = match each_once(&mapped.edges, edges) {
            Ok(p) => p,
            Err(e) => return Ok(Err(e)),
        };
        if picked.len() != edges.len() || picked.iter().any(|e| !b.edge_list().contains(e)) {
            return Ok(Err(Error::Argument));
        }
        let mut leans = Vec::new();
        for &e in &picked {
            leans.push(leans_of(
                k,
                b,
                e,
                Vec3::new(facing[0], facing[1], facing[2]),
            )?);
        }
        let (first, tied) = sides_kept_along_chains_tied(k, b, &picked, &leans)?;
        let index = |f: FaceId| mapped.faces.iter().position(|&g| g == f);
        Ok(first
            .into_iter()
            .zip(tied)
            .map(|(f, t)| index(f).map(|i| (i, t)))
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::Exception))
    })?
}

fn faces_along_indices(
    k: &mut Kernel,
    b: &mut Brep,
    order: Option<&crate::Order>,
    edge: usize,
    dir: [f64; 3],
) -> solidcore::Result<Result<[(usize, f64); 2]>> {
    let edges = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
    let Some(&e) = edges.get(edge) else {
        return Ok(Err(Error::Argument));
    };
    if !b.edge_list().contains(&e) {
        return Ok(Err(Error::Argument));
    }
    let faces = faces_along(k, b, e, Vec3::new(dir[0], dir[1], dir[2]))?;
    // The supplied order is mapped through the measurement copy.
    let face_order = order.map_or_else(|| b.face_list(), |o| o.faces.as_slice());
    let index = |f: FaceId| face_order.iter().position(|&g| g == f);
    let [(f0, l0), (f1, l1)] = faces;
    Ok(match (index(f0), index(f1)) {
        (Some(i0), Some(i1)) => Ok([(i0, l0), (i1, l1)]),
        _ => Err(Error::Exception),
    })
}

/// A flat face of a concave straight edge that a round can be carried on past, with the slab
/// that carries it on (the kernel's [`solidcore::blend::carried_face::CarriedFace`], its face
/// by index).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CarriedFace {
    /// The flat face's index.
    pub face: usize,
    /// The edge's start vertex: the origin of the slab's frame.
    pub origin: [f64; 3],
    /// The unit direction of the edge.
    pub along: [f64; 3],
    /// The unit direction in the face's plane square to the edge; `along` × `across` is the
    /// face's outward normal.
    pub across: [f64; 3],
    /// The slab's outline in (`along`, `across`) from `origin`: the edge from its first side
    /// to its second, each end along the trace of the face that ends the round there. A
    /// rectangle between ends square to the edge.
    pub outline: [[f64; 2]; 4],
    /// The edge's length.
    pub length: f64,
    /// How far along the edge the slab's start and its end run for each unit across it: 0
    /// for an end square to the edge.
    pub ends: [f64; 2],
    /// The slab's extent along the outward normal, up to the face's plane.
    pub depth: [f64; 2],
    /// How far to either side of its plane the face's outline is to be carried.
    pub reach: f64,
    /// How far from the edge's line a round of the radius asked touches the face's plane, and how far
    /// from it the round is as good as level with that plane.
    pub contact: [f64; 2],
    /// Which way along `across` from the edge's line the other face's material stands, in the
    /// face's plane: `1.0` or `-1.0`.
    pub other_side: f64,
    /// The other face's outward unit normal along `across` and along the carried face's normal,
    /// where that face is a plane.
    pub other: Option<[f64; 2]>,
    /// Where that plane runs on smoothly into a face that turns back behind it: how far from the
    /// edge's line, and how far back.
    pub other_turns: Option<[f64; 2]>,
    /// Whether a blend of the edge may add material past the edge's line, over the other face: not
    /// beside a flat face square to this one or hanging over it.
    pub fills_past: bool,
    /// Whether the slab lies along the line of the edge's two planes, not along the edge's chord:
    /// the same face once more, for where the first way is refused.
    pub on_planes: bool,
    /// Whether an end of the slab is square to the edge, though the face that ends the round there
    /// leans in over this one: the same face once more, for where the slab between the leaning ends
    /// is refused.
    pub squared: bool,
    /// Where the face itself ends in a straight edge along this one, on which it runs on smoothly
    /// into a face that turns back behind its plane: how far from the edge's line, and from where
    /// to where along the edge, as far as the slab lies beside it.
    pub turn: Option<[f64; 3]>,
}

impl CarriedFace {
    /// The outline of the region past the edge's line on the other face's side of it, in
    /// (`along`, `across`) from `origin` (the kernel's
    /// [`solidcore::blend::carried_face::past_edge_outline`]): between the slab's two ends,
    /// from the edge's line out to `room`, or to where the slab stops if that is nearer. What
    /// a blend adds over the other face lies here, not over the carried face's outline.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `room` that is not finite and positive.
    pub fn past_edge(&self, room: f64) -> Result<[[f64; 2]; 4]> {
        solidcore::blend::carried_face::past_edge_outline(
            self.length,
            self.ends,
            &self.outline,
            self.other_side,
            room,
        )
        .map_err(|_| Error::Argument)
    }

    /// The space behind the other face, as far as `room` from the edge's line, where that face
    /// is a plane (the kernel's [`solidcore::blend::carried_face::behind_other`]): a blend adds
    /// no material there. It leaves out the corner a round of that face's far edge took off.
    #[must_use]
    pub fn behind_other(&self, room: f64) -> Option<solidcore::blend::carried_face::BehindOther> {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        self.other.map(|other| {
            solidcore::blend::carried_face::behind_other(
                v(self.along),
                v(self.across),
                self.length,
                other,
                self.other_turns,
                room,
            )
        })
    }

    /// The space in front of the other face, as [`CarriedFace::behind_other`] gives the one behind
    /// it: where a blend adds its material.
    #[must_use]
    pub fn before_other(&self, room: f64) -> Option<solidcore::blend::carried_face::BehindOther> {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        self.other.map(|other| {
            solidcore::blend::carried_face::before_other(
                v(self.along),
                v(self.across),
                self.length,
                other,
                room,
            )
        })
    }

    /// The space in front of both faces, as far as `room` from the edge's line (the kernel's
    /// [`solidcore::blend::carried_face::before_both`]): a blend of the edge takes nothing away there.
    #[must_use]
    pub fn before_both(&self, room: f64) -> solidcore::blend::carried_face::BehindOther {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        solidcore::blend::carried_face::before_both(
            v(self.along),
            v(self.across),
            self.length,
            self.other_side,
            self.other,
            room,
        )
    }

    /// The space over the slab past the face's own end, where that is a smooth turn back (the
    /// kernel's [`solidcore::blend::carried_face::past_turn`]): a blend that adds material there
    /// touches the slab where the body turns away from it.
    #[must_use]
    pub fn past_turn(&self, room: f64) -> Option<solidcore::blend::carried_face::BehindOther> {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        self.turn.map(|[turn, ..]| {
            solidcore::blend::carried_face::past_turn(
                v(self.along),
                v(self.across),
                self.length,
                self.other_side,
                turn,
                room,
            )
        })
    }

    /// The part of [`CarriedFace::past_turn`] where a blend cut off at the face's end leaves a
    /// ledge ([`solidcore::blend::carried_face::ledge_at_turn`]).
    #[must_use]
    pub fn ledge_at_turn(&self, room: f64) -> Option<solidcore::blend::carried_face::BehindOther> {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        self.turn.map(|turn| {
            solidcore::blend::carried_face::ledge_at_turn(
                v(self.along),
                v(self.across),
                self.other_side,
                turn,
                room,
            )
        })
    }
}

/// The flat faces of `body`'s edge at index `edge` that a round of radius `radius` can be
/// carried on past (the kernel's [`solidcore::blend::carried_face::carried_faces`]): for an
/// application building a round wider than the flat face beside its edge, by rounding the
/// edge on the body with that face carried on as a slab and keeping what the round adds
/// within the face's outline. None where that does not give the round of an unbounded face:
/// the edge is not straight and concave, no face of it is flat, or an end of it has no flat
/// face that ends the round there (one whose plane holds the carried face's normal: a face
/// square to the edge, or one leaning up to 60 degrees from that, which then carries on only
/// the face of the edge whose normal its plane holds).
///
/// # Errors
/// [`Error::Argument`] for an index past the edges or a radius not finite, positive and at
/// most [`MAX_SIZE`]; the kernel's refusals.
pub fn carried_faces(body: &Body, edge: usize, radius: f64) -> Result<Vec<CarriedFace>> {
    carried_faces_impl(body, None, edge, radius)
}

/// [`carried_faces`] with the edge and the returned faces indexed by `order`.
///
/// # Errors
/// As [`carried_faces`] and [`Body::copy_with_order`].
pub fn carried_faces_ordered(
    body: &Body,
    order: &crate::Order,
    edge: usize,
    radius: f64,
) -> Result<Vec<CarriedFace>> {
    carried_faces_impl(body, Some(order), edge, radius)
}

/// Of `found`, the faces [`carried_faces_ordered`] gives for a round of `radius` of `edge`, those the
/// round is the one asked for with, the best first. Where the ball needs the ends of both faces, one
/// carried on leaves a ledge at its end ([`solidcore::blend::carried_face::ledges_past_both_ends`]). A
/// ledge no higher than [`EXTRUDE_TOLERANCE`](crate::prism::EXTRUDE_TOLERANCE), as far apart as two
/// points of a profile are still one, is none; a face with a higher one is left out, and the lower
/// ledge comes first. All of `found` as they are where the ball does not need both ends, and where a
/// face's end is not one straight sharp edge.
///
/// # Errors
/// As [`carried_faces_ordered`].
pub fn carried_without_ledge(
    body: &Body,
    order: &crate::Order,
    edge: usize,
    radius: f64,
    found: Vec<CarriedFace>,
) -> Result<Vec<CarriedFace>> {
    if !size_ok(radius) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    let ledges = with_body("ledges_past_both_ends", &copy, |k, b| {
        let Some(&e) = mapped.edges.get(edge) else {
            return Ok(Err(Error::Argument));
        };
        let ledges = solidcore::blend::carried_face::ledges_past_both_ends(k, b, e, radius)?;
        let index = |face| mapped.faces.iter().position(|&g| g == face);
        Ok(Ok(ledges
            .into_iter()
            .filter_map(|(face, ledge)| Some((index(face)?, ledge)))
            .collect::<Vec<_>>()))
    })??;
    if ledges.is_empty() {
        return Ok(found);
    }
    let mut kept: Vec<(f64, CarriedFace)> = found
        .into_iter()
        .filter_map(|c| {
            let &(_, ledge) = ledges.iter().find(|(face, _)| *face == c.face)?;
            (ledge <= crate::prism::EXTRUDE_TOLERANCE).then_some((ledge, c))
        })
        .collect();
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(kept.into_iter().map(|(_, c)| c).collect())
}

/// A flat face of an edge that ends, in a straight sharp edge, before a round's ball touches it
/// anywhere (the kernel's [`solidcore::blend::carried_face::PastEnd`], its face by index).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShortFace {
    /// The face's index.
    pub face: usize,
    /// How high the ledge is, at the least, that the round leaves along that end when it is built with
    /// the face carried on.
    pub ledge: f64,
    /// Whether the ball needs the ends of both faces: [`carried_without_ledge`] then tells which one a
    /// round can be carried on past.
    pub both: bool,
    /// The round whose ball rolls on that end and touches the other face, where that is certainly the
    /// one asked for ([`roll_on_end`] joins it).
    pub round: Option<EndRound>,
}

/// The flat faces of `body`'s edge at index `edge` in `order` that a round of `radius` leaves altogether
/// (the kernel's [`solidcore::blend::carried_face::past_sharp_ends`]): its rail lies nowhere on them, so
/// a round built with one carried on ([`carry_on`]) stands over that face's end by a ledge and is not the
/// one asked for. A ledge no higher than [`EXTRUDE_TOLERANCE`](crate::prism::EXTRUDE_TOLERANCE), as far
/// apart as two points of a profile are still one, is none, and its face is left out.
///
/// # Errors
/// As [`carried_faces_ordered`].
pub fn past_sharp_ends_ordered(
    body: &Body,
    order: &crate::Order,
    edge: usize,
    radius: f64,
) -> Result<Vec<ShortFace>> {
    if !size_ok(radius) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("past_sharp_ends", &copy, |k, b| {
        let Some(&e) = mapped.edges.get(edge) else {
            return Ok(Err(Error::Argument));
        };
        let mut out = Vec::new();
        for past in solidcore::blend::carried_face::past_sharp_ends(k, b, e, radius)? {
            if past.ledge <= crate::prism::EXTRUDE_TOLERANCE {
                continue;
            }
            let Some(face) = mapped.faces.iter().position(|&g| g == past.face) else {
                return Ok(Err(Error::Exception));
            };
            out.push(ShortFace {
                face,
                ledge: past.ledge,
                both: past.both,
                round: past.round,
            });
        }
        Ok(Ok(out))
    })?
}

fn carried_faces_impl(
    body: &Body,
    order: Option<&crate::Order>,
    edge: usize,
    radius: f64,
) -> Result<Vec<CarriedFace>> {
    if !size_ok(radius) {
        return Err(Error::Argument);
    }
    if let Some(order) = order {
        let (copy, mapped) = body.copy_with_order(order)?;
        return with_body("carried_faces", &copy, |k, b| {
            carried_face_indices(k, b, Some(&mapped), edge, radius)
        })?;
    }
    measure_body("carried_faces", body, |k, b| {
        carried_face_indices(k, b, None, edge, radius)
    })?
}

fn carried_face_indices(
    k: &mut Kernel,
    b: &mut Brep,
    order: Option<&crate::Order>,
    edge: usize,
    radius: f64,
) -> solidcore::Result<Result<Vec<CarriedFace>>> {
    let edges = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
    let Some(&e) = edges.get(edge) else {
        return Ok(Err(Error::Argument));
    };
    if !b.edge_list().contains(&e) {
        return Ok(Err(Error::Argument));
    }
    let found = solidcore::blend::carried_face::carried_faces(k, b, e, radius)?;
    // The supplied order is mapped through the measurement copy.
    let face_order = order.map_or_else(|| b.face_list(), |o| o.faces.as_slice());
    let mut out = Vec::new();
    for c in found {
        let Some(face) = face_order.iter().position(|&g| g == c.face) else {
            return Ok(Err(Error::Exception));
        };
        out.push(CarriedFace {
            face,
            origin: [c.origin.x, c.origin.y, c.origin.z],
            along: [c.along.x, c.along.y, c.along.z],
            across: [c.across.x, c.across.y, c.across.z],
            outline: c.outline,
            length: c.length,
            ends: c.ends,
            depth: c.depth,
            reach: c.reach,
            contact: c.contact,
            other_side: c.other_side,
            other: c.other,
            other_turns: c.other_turns,
            fills_past: c.fills_past,
            on_planes: c.on_planes,
            squared: c.squared,
            turn: c.turn,
        });
    }
    Ok(Ok(out))
}

/// What stands up on a carried face (the kernel's [`solidcore::blend::carried_face::Raised`]):
/// the edges of its feet by index, their outlines, and the bores that run down through it past the
/// face, in the frame of the face's slab ([`CarriedFace::origin`], `along`, `across`).
#[derive(Debug, Clone, Default, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // independent facts about one face
pub struct Raised {
    /// The face and the faces it runs on into in its own plane, by index, the face first. Empty
    /// only in the default, where they were not read.
    pub faces: Vec<usize>,
    /// The edges of its feet on them.
    pub rims: Vec<usize>,
    /// Its feet's outlines there.
    pub feet: Vec<solidcore_record::Region2>,
    /// The bores' outlines there.
    pub bores: Vec<solidcore_record::Region2>,
    /// The outlines of the bores that open on the face itself and run square into it.
    pub open: Vec<solidcore_record::Region2>,
    /// The outlines of those that lean a little, each in the plane square to its axis.
    pub open_aside: Vec<(solidcore_record::Plane, solidcore_record::Region2)>,
    /// The outlines on the face of what covers some of those: the blend is not open over them.
    pub aside_feet: Vec<solidcore_record::Region2>,
    /// Whether a hole in the face is in neither: a blend that covers it can't be opened over it.
    pub unopened: bool,
    /// The lids of the holes that something standing beside them covers in part.
    pub covered: Vec<solidcore_record::Region2>,
    /// The outlines of `open`, each a little wider: what is cut with one has no side on the bore's
    /// own wall.
    pub open_wider: Vec<solidcore_record::Region2>,
    /// The mouths of every hole in the face, each a little wider than it is: a thin solid of this
    /// outline under the face closes the hole.
    pub lids: Vec<solidcore_record::Region2>,
    /// How far along the face's normal the lids go, up to the face.
    pub lid_depth: [f64; 2],
    /// Whether the face ends before the round's contact line somewhere along the edge.
    pub short: bool,
    /// Whether the contact crosses a straight smooth boundary onto a nonplanar support.
    pub crosses_smooth_boundary: bool,
    /// Whether a round kept over the face alone would end in a ledge there.
    pub ledge: bool,
    /// Whether the entire contact line at the ledge level lies outside the face's outer boundary.
    pub wholly_past_ledge: bool,
    /// When `wholly_past_ledge` holds, whether the outer boundary ends along straight, sharp,
    /// falling edge(s) inside the ledge level spanning the picked edge's band.
    pub straight_ledge_edge: bool,
}

/// `c` as the kernel's own, its face `face`: without the other face, which nothing read off the face
/// itself needs.
fn kernel_carried_face(
    c: &CarriedFace,
    face: FaceId,
) -> solidcore::blend::carried_face::CarriedFace {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    solidcore::blend::carried_face::CarriedFace {
        face,
        origin: v(c.origin),
        along: v(c.along),
        across: v(c.across),
        outline: c.outline,
        length: c.length,
        ends: c.ends,
        depth: c.depth,
        reach: c.reach,
        contact: c.contact,
        other_side: c.other_side,
        other: None,
        other_turns: None,
        fills_past: true,
        on_planes: c.on_planes,
        squared: c.squared,
        turn: None,
    }
}

/// A hole near a picked edge ([`open_holes_ordered`]), its faces by index.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenHole {
    /// Its faces: walls, steps and floor.
    pub faces: Vec<usize>,
    /// The middle of its opening nearest to the edge.
    pub at: [f64; 3],
}

/// The holes near `body`'s edges `picked` that a concave blend of them could cover or be stopped by
/// ([`solidcore::blend::open_holes::open_holes`]), wherever they come out: the faces and edges indexed
/// by `order`. `reach`: the blend's radius or larger distance.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges or a `reach` not finite, positive and at most
/// [`MAX_SIZE`]; the kernel's refusals; those of [`Body::copy_with_order`].
pub fn open_holes_ordered(
    body: &Body,
    order: &crate::Order,
    picked: &[usize],
    reach: f64,
) -> Result<Vec<OpenHole>> {
    if !size_ok(reach) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("open_holes", &copy, |k, b| {
        let edges: Option<Vec<_>> = picked
            .iter()
            .map(|&e| mapped.edges.get(e).copied())
            .collect();
        let Some(edges) = edges else {
            return Ok(Err(Error::Argument));
        };
        let found = solidcore::blend::open_holes::open_holes(k, b, &edges, reach)?;
        Ok(found
            .iter()
            .map(|hole| {
                let faces: Option<Vec<usize>> = hole
                    .faces
                    .iter()
                    .map(|f| mapped.faces.iter().position(|g| g == f))
                    .collect();
                Some(OpenHole {
                    faces: faces?,
                    at: [hole.at.x, hole.at.y, hole.at.z],
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::Exception))
    })?
}

/// What stands up on `body`'s face `c` (the kernel's [`solidcore::blend::carried_face::raised`]),
/// but not what the edge `picked` runs round: the faces and edges indexed by `order`.
///
/// # Errors
/// [`Error::Argument`] for an index past the faces or the edges; the kernel's refusals; those of
/// [`Body::copy_with_order`].
pub fn raised_ordered(
    body: &Body,
    order: &crate::Order,
    c: &CarriedFace,
    picked: usize,
) -> Result<Raised> {
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("raised", &copy, |k, b| {
        let (Some(&face), Some(&e)) = (mapped.faces.get(c.face), mapped.edges.get(picked)) else {
            return Ok(Err(Error::Argument));
        };
        let carried = kernel_carried_face(c, face);
        let raised = solidcore::blend::carried_face::raised(k, b, &carried, e)?;
        let faces: Option<Vec<usize>> = raised
            .faces
            .iter()
            .map(|f| mapped.faces.iter().position(|g| g == f))
            .collect();
        Ok(raised
            .rims
            .iter()
            .map(|r| mapped.edges.iter().position(|g| g == r))
            .collect::<Option<Vec<_>>>()
            .zip(faces)
            .map(|(rims, faces)| Raised {
                faces,
                rims,
                feet: raised
                    .feet
                    .iter()
                    .map(solidcore_convert::record_region2)
                    .collect(),
                bores: raised
                    .bores
                    .iter()
                    .map(solidcore_convert::record_region2)
                    .collect(),
                open: raised
                    .open
                    .iter()
                    .map(solidcore_convert::record_region2)
                    .collect(),
                open_aside: raised
                    .open_aside
                    .iter()
                    .map(|([x, y], region)| {
                        let r = |a: Vec3| solidcore_record::Vec3::new(a.x, a.y, a.z);
                        let plane = solidcore_record::Plane {
                            origin: r(carried.origin),
                            x: r(*x),
                            y: r(*y),
                        };
                        (plane, solidcore_convert::record_region2(region))
                    })
                    .collect(),
                aside_feet: raised
                    .aside_feet
                    .iter()
                    .map(solidcore_convert::record_region2)
                    .collect(),
                unopened: raised.unopened,
                covered: raised
                    .covered
                    .iter()
                    .map(solidcore_convert::record_region2)
                    .collect(),
                open_wider: raised
                    .open_wider
                    .iter()
                    .map(solidcore_convert::record_region2)
                    .collect(),
                lids: raised
                    .lids
                    .iter()
                    .map(solidcore_convert::record_region2)
                    .collect(),
                lid_depth: raised.lid_depth,
                short: raised.short,
                crosses_smooth_boundary: raised.crosses_smooth_boundary,
                ledge: raised.ledge,
                wholly_past_ledge: raised.wholly_past_ledge,
                straight_ledge_edge: raised.straight_ledge_edge,
            })
            .ok_or(Error::Exception))
    })?
}

/// A closed loop of concave edges round a boss's foot on a flat face, and the slab that carries
/// that face on (the kernel's [`solidcore::blend::carried_face::CarriedLoop`], its faces by
/// index): the slab is `outline` in the frame (`origin`, `x`, `y`) extruded from `depth[0]` to
/// `depth[1]` along `x` × `y`, the face's outward normal; the material a round adds is kept
/// over `faces`.
#[derive(Debug, Clone, PartialEq)]
pub struct CarriedLoop {
    /// The body's planar faces in the loop's plane, facing the way the loop's face does.
    pub faces: Vec<usize>,
    /// A point of the plane: the origin of the slab's frame.
    pub origin: [f64; 3],
    /// The frame's first unit direction, in the plane.
    pub x: [f64; 3],
    /// The frame's second unit direction, in the plane.
    pub y: [f64; 3],
    /// The slab's outline in (`x`, `y`) from `origin`.
    pub outline: [[f64; 2]; 4],
    /// The slab's extent along the outward normal.
    pub depth: [f64; 2],
}

/// Where a round of `body`'s edges at indices `edges` (through `order`), a closed loop round a
/// boss's foot, reaching `reach` from them, can be built with the flat face it rolls on
/// carried on (the kernel's [`solidcore::blend::carried_face::carried_loop`]). `None` where that
/// does not apply.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges or a reach not finite, positive and at most
/// [`MAX_SIZE`]; the kernel's refusals; those of [`Body::copy_with_order`].
pub fn carried_loop_ordered(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    reach: f64,
) -> Result<Option<CarriedLoop>> {
    if !size_ok(reach) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("carried_loop", &copy, |k, b| {
        let mut ids = Vec::new();
        for &edge in edges {
            let Some(&e) = mapped.edges.get(edge) else {
                return Ok(Err(Error::Argument));
            };
            if !b.edge_list().contains(&e) {
                return Ok(Err(Error::Argument));
            }
            ids.push(e);
        }
        let Some(found) = solidcore::blend::carried_face::carried_loop(k, b, &ids, reach)? else {
            return Ok(Ok(None));
        };
        let mut faces = Vec::new();
        for f in found.faces {
            let Some(face) = mapped.faces.iter().position(|&g| g == f) else {
                return Ok(Err(Error::Exception));
            };
            faces.push(face);
        }
        let (o, x, y) = (found.origin, found.x, found.y);
        Ok(Ok(Some(CarriedLoop {
            faces,
            origin: [o.x, o.y, o.z],
            x: [x.x, x.y, x.z],
            y: [y.x, y.y, y.z],
            outline: found.outline,
            depth: found.depth,
        })))
    })?
}

/// The turns to blend `body`'s edges at indices `edges` (through `order`) in, one after
/// another, each edge by its place in `edges`, where two of them run on into each other past a
/// step that no one corner joins (the kernel's [`solidcore::blend::run_on::run_on_turns`]).
/// `None` where no two do, or where no order builds them so.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges; the kernel's refusals; those of
/// [`Body::copy_with_order`].
pub fn run_on_turns_ordered(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
) -> Result<Option<Vec<Vec<usize>>>> {
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("run_on_turns", &copy, |k, b| {
        let mut ids = Vec::new();
        for &edge in edges {
            match mapped.edges.get(edge) {
                Some(&e) if b.edge_list().contains(&e) => ids.push(e),
                _ => return Ok(Err(Error::Argument)),
            }
        }
        Ok(Ok(solidcore::blend::run_on::run_on_turns(k, b, &ids)?))
    })?
}

/// The solid inside the outside surface a concave chamfer fills up to, within a box (the
/// kernel's [`solidcore::blend::fill_past_rim::Bound`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RimBound {
    /// The prism of the square `outline` in the frame (`origin`, `x`, `y`) from `from` to `to`
    /// along `x` × `y`, the plane's outward normal: what lies behind the plane.
    Prism {
        /// A point of the plane, the frame's origin.
        origin: [f64; 3],
        /// The frame's first unit direction, in the plane.
        x: [f64; 3],
        /// The frame's second unit direction, in the plane.
        y: [f64; 3],
        /// The square, in (`x`, `y`) from `origin`.
        outline: [[f64; 2]; 4],
        /// Where the prism starts along the outward normal.
        from: f64,
        /// Where it ends: the plane.
        to: f64,
    },
    /// The cylinder from `base` along the unit `axis`, `height` long.
    Cylinder {
        /// The centre of its start.
        base: [f64; 3],
        /// Its unit axis.
        axis: [f64; 3],
        /// Its radius.
        radius: f64,
        /// Its length.
        height: f64,
    },
}

/// Where a concave chamfer of a chain of edges fills past its walls' rims, and the solids
/// that build it, clipped at the outside surface (the kernel's
/// [`solidcore::blend::fill_past_rim::FillPastRim`], its faces by index): the groove's column
/// (`profile` in `plane`, extruded from `levels[0]` to `levels[1]` along its normal, the
/// walls' direction) less `below` is the groove carried on past the walls' rims; the body with
/// the column's part in `inside` and the box (`bounds`) less `inside` joined to it, the groove
/// cut from that, carries each wall on as one face; the chamfer built on it, of what it adds,
/// keeps what lies in `inside`.
#[derive(Debug, Clone, PartialEq)]
pub struct FillPastRim {
    /// The face the edges share.
    pub floor: usize,
    /// The chamfered edges' other faces.
    pub walls: Vec<usize>,
    /// The faces the walls meet across their rims, on the outside surface.
    pub outside: Vec<usize>,
    /// The unit direction the walls are ruled along, out through the outside surface.
    pub direction: [f64; 3],
    /// The profile's plane, square to the direction (`x` × `y` is the direction).
    pub plane: solidcore_record::Plane,
    /// The floor's outline seen along the direction: the outer loop first (counter-clockwise),
    /// then the holes (clockwise). A pinched boundary keeps its holes in `openings`
    /// instead and uses its simple outside for construction.
    pub profile: solidcore_record::Region2,
    /// Holes of a pinched floor, closed during construction and reopened after joining
    /// the fill, so no intermediate solid needs touching boundary loops.
    pub openings: Vec<solidcore_record::Region2>,
    /// Alternative keep regions for the added material, each an intersection of bounds.
    pub keeps: Vec<Vec<RimBound>>,
    /// The column's extent along the direction from the plane.
    pub levels: [f64; 2],
    /// The box's two corners, least and greatest.
    pub bounds: [[f64; 3]; 2],
    /// What lies inside the outside surface.
    pub inside: RimBound,
    /// What lies below the floor's surface: the column less this is the groove.
    pub below: RimBound,
    /// What lies behind each plane the floor meets past the chain's ends: the box is cut back
    /// to these.
    pub ends: Vec<RimBound>,
}

/// Where a concave chamfer of `body`'s edges at indices `edges` (through `order`), reaching
/// `reach` from them (its larger distance), fills past its walls' rims, for an application that
/// builds it clipped at the outside surface (the kernel's
/// [`solidcore::blend::fill_past_rim::plan`]): concave edges sharing the floor, every face
/// beside the floor's boundary a plane or a cylinder ruled along one direction, and faces
/// across the walls' rims on one plane or cylinder holding the material. `None` where that
/// does not apply.
///
/// # Errors
/// [`Error::Argument`] for no edges, an index past the edges or a reach not finite, positive
/// and at most [`MAX_SIZE`]; the kernel's refusals; those of [`Body::copy_with_order`].
pub fn fill_past_rim_ordered(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    reach: f64,
) -> Result<Option<FillPastRim>> {
    use solidcore::blend::fill_past_rim::{plan, Bound, Piece};
    use solidcore_record::{Loop2, Region2, Seg2, Vec2};
    if edges.is_empty() || !size_ok(reach) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("fill_past_rim", &copy, |k, b| {
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match mapped.edges.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Err(Error::Argument)),
            }
        }
        let Some(p) = plan(k, b, &picked, reach)? else {
            return Ok(Ok(None));
        };
        let index = |f: FaceId| mapped.faces.iter().position(|&g| g == f);
        let indices =
            |fs: &[FaceId]| -> Option<Vec<usize>> { fs.iter().map(|&f| index(f)).collect() };
        let (Some(floor), Some(walls), Some(outside)) =
            (index(p.floor), indices(&p.walls), indices(&p.outside))
        else {
            return Ok(Err(Error::Exception));
        };
        let a = |v: Vec3| [v.x, v.y, v.z];
        let r = |v: Vec3| solidcore_record::Vec3::new(v.x, v.y, v.z);
        let v2 = |q: [f64; 2]| Vec2::new(q[0], q[1]);
        let seg = |piece: &Piece| match *piece {
            Piece::Line { a, b } => Seg2::Line { a: v2(a), b: v2(b) },
            Piece::Arc {
                center,
                radius,
                start,
                sweep,
            } => Seg2::Arc {
                center: v2(center),
                radius,
                start,
                sweep,
            },
        };
        let mut loops = p.profile.iter().map(|l| Loop2 {
            segs: l.iter().map(seg).collect(),
        });
        let Some(outer) = loops.next() else {
            return Ok(Err(Error::Exception));
        };
        let profile = Region2 {
            outer,
            holes: loops.collect(),
        };
        let bound = |b: Bound| match b {
            Bound::Prism {
                origin,
                x,
                y,
                outline,
                from,
                to,
            } => RimBound::Prism {
                origin: a(origin),
                x: a(x),
                y: a(y),
                outline,
                from,
                to,
            },
            Bound::Cylinder {
                base,
                axis,
                radius,
                height,
            } => RimBound::Cylinder {
                base: a(base),
                axis: a(axis),
                radius,
                height,
            },
        };
        let [origin, x, y] = p.frame;
        Ok(Ok(Some(FillPastRim {
            floor,
            walls,
            outside,
            direction: a(p.direction),
            plane: solidcore_record::Plane {
                origin: r(origin),
                x: r(x),
                y: r(y),
            },
            profile,
            openings: p
                .openings
                .iter()
                .map(|pieces| Region2 {
                    outer: Loop2 {
                        segs: pieces.iter().map(seg).collect(),
                    },
                    holes: Vec::new(),
                })
                .collect(),
            keeps: p
                .keeps
                .into_iter()
                .map(|limits| limits.into_iter().map(bound).collect())
                .collect(),
            levels: p.levels,
            bounds: [a(p.bounds[0]), a(p.bounds[1])],
            inside: bound(p.inside),
            below: bound(p.below),
            ends: p.ends.into_iter().map(bound).collect(),
        })))
    })?
}

/// Whether `body` holds a planar face on the plane through `origin` with outward unit normal
/// along `along` × `across` (the kernel's
/// [`solidcore::blend::carried_face::plane_face_survives`]).
///
/// # Errors
/// [`Error::Argument`] for non-finite frame vectors or collinear `along` and `across`; the
/// kernel's refusals.
pub fn plane_face_survives(
    body: &Body,
    origin: [f64; 3],
    along: [f64; 3],
    across: [f64; 3],
) -> Result<bool> {
    let finite = origin
        .iter()
        .chain(&along)
        .chain(&across)
        .all(|x| x.is_finite());
    if !finite {
        return Err(Error::Argument);
    }
    let pt = |a: [f64; 3]| solidcore::Point3::new(a[0], a[1], a[2]);
    let vec = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    read_body("plane_face_survives", body, |k, b| {
        solidcore::blend::carried_face::plane_face_survives(
            k,
            b,
            pt(origin),
            vec(along),
            vec(across),
        )
    })
}

/// Whether any `(face, edge)` candidate in `rounded` (indexed by `rounded_order`) whose edge
/// tangent at its middle aligns with `along` meets `other_face` on `body` (indexed by
/// `body_order`) at an angle past `0.25°` (the kernel's
/// [`solidcore::blend::carried_face::rolled_edge_samples`] and
/// [`solidcore::blend::carried_face::any_sample_tilted_from_face`]).
///
/// # Errors
/// [`Error::Argument`] for an out-of-range face or edge index or a non-finite `along`; the
/// kernel's refusals.
pub fn rolled_off_other_face(
    body: &Body,
    body_order: &crate::Order,
    other_face: usize,
    rounded: &Body,
    rounded_order: &crate::Order,
    candidates: &[(usize, usize)],
    along: [f64; 3],
) -> Result<bool> {
    if !along.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    let other = crate::order::face(body_order, other_face)?;
    let mut mapped = Vec::with_capacity(candidates.len());
    for &(f, e) in candidates {
        mapped.push((
            crate::order::face(rounded_order, f)?,
            crate::order::edge(rounded_order, e)?,
        ));
    }
    if mapped.is_empty() {
        return Ok(false);
    }
    let samples = read_body("rolled_edge_samples", rounded, |k, rb| {
        Ok(Some(solidcore::blend::carried_face::rolled_edge_samples(
            k,
            rb,
            &mapped,
            Vec3::new(along[0], along[1], along[2]),
        )?))
    })?
    .unwrap_or_default();
    if samples.is_empty() {
        return Ok(false);
    }
    read_body("any_sample_tilted_from_face", body, |k, bb| {
        solidcore::blend::carried_face::any_sample_tilted_from_face(k, bb, other, &samples)
    })
}

/// Not upstream: the equal chamfer or the constant round (`kind`) of `body`'s edges `edges`
/// (through `order`, or the body's own edge order), `each` its distance back along both faces
/// or its radius, built by carrying the blend on past the edges' ends until it leaves the part,
/// for a blend the kernel refuses or fails to build there (an edge ending on a narrow round or
/// cove the blend is wider than: the blend runs on through it and the face past it). The
/// kernel plans each edge's run-out ([`solidcore::blend::run_out::plan`]: the edge straight
/// between flat faces, no other concave edge at its ends, no two edges' blends in reach of
/// each other, unless they lie on one line between the same two planes at one size) and its
/// section is carried along the edge's line. Where that run would remove an unpicked
/// span, the section ends at the last picked end on that side; where a face of a convex edge
/// goes on past an end of the edge, the plan ends the section at that end. A fill that would
/// weld a loose solid is built again with that solid's edges on the line as such spans
/// ([`solidcore::blend::run_out::RunOut::short_of_loose`]). On a
/// convex edge, of the body's material within the prism, the pieces that hold the plan's point
/// inside the blend are cut away, any other piece the prism meets further
/// along its line kept ([`blend_pieces`]), and what stands on the edge's faces within the band
/// left standing ([`leaving_what_stands`]); on a concave edge the like pieces of the air
/// within it are added, as far as one of the edge's faces, moved out, stands behind them
/// ([`backed_fill`]). `which` names the plan: after the kernel refused, or before the
/// executives where an edge ends on a narrow flat face turning into a curved one, or where a
/// convex chain's mitred bands swallow a short edge of it; that chain's pieces are all found in
/// the part as it was, before any is cut. The plan, the build and the
/// result's checks all read one copy of `body`, taken once: under `contract` the result is held
/// to what the blend's own passes hold theirs to ([`Contract::Proved`]: no blend face crosses
/// its own boundary, `rounds_cross`, and the result proved a solid as `body` is;
/// [`Contract::Closed`]: the topology test). `body` takes the result only if nothing has opened
/// it to change since the copy ([`Body::take_from_unchanged`]). The returned native face indices
/// include each blend's band and the planar end faces of stopped runs and of runs the plan ends
/// square.
/// `None`, `body` untouched, where there is no plan or a step gives nothing.
///
/// # Errors
/// The kernel's errors from the queries, the prisms, the booleans and the classification;
/// the contract's refusals; [`Error::ChangedMeanwhile`], `body` as the other call left it, where
/// another call changed `body` while the run-out was built.
fn blend_running_out(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    contract: Contract,
    judge: Option<FinishJudge>,
    which: RunOutPlan,
) -> Result<Option<Blended>> {
    match planned_run_out(body, order, kind, edges, each, which)? {
        Some(plan) => build_run_out(body, plan, kind, contract, judge, which),
        None => Ok(None),
    }
}

/// [`blend_running_out`] where the plan decides alone: an inconclusive geometry query leaves the
/// decision to the session. After selection a failed cut, fill or contract check is a build
/// failure, even when a boolean completed successfully with no pieces ([`Error::Empty`]).
fn run_out_if_planned<P>(
    planned: Result<Option<P>>,
    build: impl FnOnce(P) -> Result<Option<Blended>>,
) -> Result<Option<Blended>> {
    match planned {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => Ok(None),
        Ok(Some(plan)) => build(plan)?.ok_or(Error::Empty).map(Some),
    }
}

/// What [`planned_run_out`] read off its copy of the body, for [`build_run_out`].
struct PlannedRunOut {
    snapshot: Body,
    /// How often the body had been opened to change when the copy was taken.
    seen: u64,
    plans: Vec<solidcore::blend::run_out::RunOut>,
    separation: Option<solidcore::blend::run_out::ChamferCutSeparation>,
    /// For a round past a narrow end, the points beside the edge's outline that stay open if they
    /// are ([`solidcore::blend::run_out::beside_outline`]).
    beside: Vec<[f64; 3]>,
    /// How many edges were asked for.
    picks: usize,
}

fn run_out_kind(kind: Blend) -> Option<solidcore::blend::run_out::RunOutKind> {
    use solidcore::blend::run_out::RunOutKind;
    match kind {
        Blend::Chamfer => Some(RunOutKind::Chamfer),
        Blend::Round => Some(RunOutKind::Round),
        _ => None,
    }
}

/// The first half of [`blend_running_out`]: the plan `which` asks for. `None` where there is none.
fn planned_run_out(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    which: RunOutPlan,
) -> Result<Option<PlannedRunOut>> {
    use solidcore::blend::run_out::{
        beside_outline, plan, plan_chamfer_cut, plan_chamfer_cut_past_sides,
        plan_chamfer_fill_to_square_ends, plan_chamfer_through_walls, plan_past_narrow_ends,
        plan_past_narrow_side, plan_past_overlapping_strips, plan_past_swallowed_chain,
        plan_past_swallowed_strip, plan_past_swallowed_strips, plan_to_square_ends, RunOutKind,
    };
    let Some(kind) = run_out_kind(kind) else {
        return Ok(None);
    };
    // one copy, and how often `body` had been opened to change when it was taken: the plan and
    // the build read only the copy, the picks through `order` mapped onto the copy's own edges
    // (a copy numbers its entities afresh); unordered, the copy's lists are in the body's order
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("blend_running_out", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let mut separation = None;
        let mut beside = Vec::new();
        let planned = match which {
            RunOutPlan::OverlappingRounds => {
                solidcore::blend::run_out::plan_overlapping_rounds(k, b, &picked, each)?
            }
            RunOutPlan::PastNarrowEnds => plan_past_narrow_ends(k, b, &picked, kind, each)?,
            // bands that overlap on a strip are the strip plans' to hold to what they take
            RunOutPlan::PastSwallowedEdges => plan_past_swallowed_chain(k, b, &picked, kind, each)?,
            RunOutPlan::PastOverlappingStrips => {
                plan_past_overlapping_strips(k, b, &picked, kind, each)?
            }
            RunOutPlan::PastSwallowedStrip => plan_past_swallowed_strip(k, b, &picked, kind, each)?,
            RunOutPlan::PastSwallowedStrips => {
                plan_past_swallowed_strips(k, b, &picked, kind, each)?
            }
            RunOutPlan::Refused => plan(k, b, &picked, kind, each)?,
            RunOutPlan::SquareEnds => match kind {
                RunOutKind::Round => plan_to_square_ends(k, b, &picked, each)?,
                RunOutKind::Chamfer => None,
            },
            RunOutPlan::ChamferCut { meeting } => match kind {
                RunOutKind::Chamfer => plan_chamfer_cut(k, b, &picked, each, meeting)?.map(|p| {
                    let (runs, checks) = p.into_parts();
                    separation = checks;
                    runs
                }),
                RunOutKind::Round => None,
            },
            RunOutPlan::ChamferCutPastSides { slight } => match kind {
                RunOutKind::Chamfer => plan_chamfer_cut_past_sides(k, b, &picked, each, slight)?
                    .map(|p| {
                        let (runs, checks) = p.into_parts();
                        separation = checks;
                        runs
                    }),
                RunOutKind::Round => None,
            },
            RunOutPlan::ChamferThroughWalls => match kind {
                RunOutKind::Chamfer => plan_chamfer_through_walls(k, b, &picked, each)?,
                RunOutKind::Round => None,
            },
            RunOutPlan::ChamferFill => match kind {
                RunOutKind::Chamfer => plan_chamfer_fill_to_square_ends(k, b, &picked, each)?,
                RunOutKind::Round => None,
            },
            RunOutPlan::PastNarrowSide { keep_edges, rims } => {
                plan_past_narrow_side(k, b, &picked, kind, each, keep_edges, rims)?
            }
        };
        if which == RunOutPlan::PastNarrowEnds && kind == RunOutKind::Round {
            for (&e, p) in picked.iter().zip(planned.iter().flatten()) {
                let points = beside_outline(k, b, e, p.reach, p.tolerance)?;
                beside.extend(points.into_iter().map(|p| [p.x, p.y, p.z]));
            }
        }
        Ok(Ok::<_, Error>(
            planned.map(|plans| (plans, separation, beside)),
        ))
    })??;
    Ok(planned.map(|(plans, separation, beside)| PlannedRunOut {
        snapshot,
        seen,
        plans,
        separation,
        beside,
        picks: edges.len(),
    }))
}

/// The second half of [`blend_running_out`]: built only on the counted copy, and `body` takes the
/// result after all checks pass.
fn build_run_out(
    body: &Body,
    plan: PlannedRunOut,
    kind: Blend,
    contract: Contract,
    judge: Option<FinishJudge>,
    which: RunOutPlan,
) -> Result<Option<Blended>> {
    use solidcore::blend::run_out::RunOutKind;
    let Some(kind) = run_out_kind(kind) else {
        return Ok(None);
    };
    let PlannedRunOut {
        snapshot,
        seen,
        plans,
        separation,
        beside,
        picks,
    } = plan;
    let expect = with_body("blend_running_out", &snapshot, |k, b| {
        Ok(Ok::<_, Error>(
            blend_expect(k, b, contract)?.judged_by(judge),
        ))
    })??;
    let mut clipped = if let Some(separation) = separation {
        let stop = crate::cancel::current();
        let Some(cuts) = separate_chamfer_cuts(&snapshot, &plans, separation.pairs(stop.as_ref()))?
        else {
            return Ok(None);
        };
        cuts
    } else {
        HashMap::new()
    };
    // a chamfer that keeps the far edge leaves all that stands on its faces standing, and never
    // a piece loose: what stood on the floor of a pocket in the strip it takes off, say. One
    // through a wall leaves none loose either: a rim that nothing holds together would fall in two
    let through_walls = which == RunOutPlan::ChamferThroughWalls;
    let whole = if kind == RunOutKind::Chamfer
        && (through_walls || matches!(which, RunOutPlan::PastNarrowSide { .. }))
    {
        Some(snapshot.solid_count()?)
    } else {
        None
    };
    // the chamfers whose bars can take all that a boss stands on ([`stands_on_what_is_taken`])
    let carriers = if kind == RunOutKind::Chamfer && which == RunOutPlan::PastOverlappingStrips {
        plans.clone()
    } else {
        Vec::new()
    };
    let mut built = None;
    // The cuts of a chain made together, and the pieces they take.
    let mut together: Vec<(solidcore::blend::run_out::RunOut, Vec<Body>)> = Vec::new();
    // The next run is last. A fill that would weld a loose solid is put
    // back once, stopped short of it where it reaches that solid's edge.
    // Each run goes with its extent as planned, which tells its stopped ends.
    let mut runs: Vec<_> = plans
        .into_iter()
        .enumerate()
        .map(|(i, p)| (i, [p.from, p.to], p))
        .collect();
    runs.reverse();
    while let Some((index, full, run)) = runs.pop() {
        let p = &run;
        let out: &Body = built.as_ref().unwrap_or(&snapshot);
        // A connected piece may have carried the same section across two picks.
        // Skip the second boolean only where the first built its blend face.
        if p.shared {
            use crate::PointClass::{Inside, OnBoundary, Outside};
            let at = p.inside;
            let face = p.face_point;
            let filled = if p.concave { Inside } else { Outside };
            if out.classify_point([at.x, at.y, at.z])? == filled
                && out.classify_point([face.x, face.y, face.z])? == OnBoundary
            {
                continue;
            }
        }
        // Mitred cuts and pieces proved separate use the original material. A previous fill can
        // change the backing face of a split straight edge as well.
        let clipped_piece = clipped.remove(&index).map(|(piece, _)| piece);
        let source = if clipped_piece.is_some()
            || p.cut_together
            || (p.concave && (p.has_stops() || p.shared))
        {
            &snapshot
        } else {
            out
        };
        let mut prism = Prism::of(p);
        prism.full = full;
        let within = if clipped_piece.is_some() {
            clipped_piece
        } else if which == RunOutPlan::ChamferFill {
            // the plan shows both faces behind the whole of it, and nothing of the part in it
            Some(prism.body(p)?)
        } else if p.concave {
            backed_fill(source, &prism, p)?
        } else {
            crate::boolean::boolean(source.copy()?, prism.body(p)?, crate::BooleanOp::Intersect)?
        };
        let Some(within) = within else {
            return Ok(None);
        };
        let mut pieces = match &p.takes {
            Some(takes) => match pieces_between_ends(&within, source, takes)? {
                Some(pieces) => pieces,
                None => return Ok(None),
            },
            None if which == RunOutPlan::OverlappingRounds => {
                let cuts = marked_pieces(&within)?;
                // If the prism reaches only the picked piece, subtracting
                // the full prism cuts the same material without coincident
                // end faces at a shallow crossing of the two arcs.
                match cuts.as_slice() {
                    [(_, points)] if p.holds_pick(points) => vec![prism.body(p)?],
                    _ => cuts
                        .into_iter()
                        .filter_map(|(piece, points)| p.holds_pick(&points).then_some(piece))
                        .collect(),
                }
            }
            None => blend_pieces(&within, p)?,
        };
        let limits = if p.has_stops() {
            read_body("blend_running_out", &snapshot, |k, b| {
                p.limits(k, b).map(Some)
            })?
        } else {
            None
        };
        if let Some(limits) = &limits {
            let ends = limits.extent_for(|at| {
                for piece in &pieces {
                    if piece.classify_point([at.x, at.y, at.z])? != crate::PointClass::Outside {
                        return Ok::<_, Error>(true);
                    }
                }
                Ok(false)
            })?;
            if ends != [p.from, p.to] {
                // One prism cannot stop at a pick's end and round a longer
                // one beside it.
                if !p.covers_picks(ends) {
                    return Ok(None);
                }
                [prism.from, prism.to] = ends;
                let Some(limited) =
                    crate::boolean::boolean(within, prism.body(p)?, crate::BooleanOp::Intersect)?
                else {
                    return Ok(None);
                };
                pieces = blend_pieces(&limited, p)?;
            }
        }
        if pieces.is_empty() {
            return Ok(None);
        }
        // What stands off a face the round runs past is not the round's to cut: the section
        // closed along that face, where a piece to cut reaches past it.
        // Where that section cannot be cut, the round is built as it was planned.
        match flush_past_side(p, &pieces, source, out) {
            Ok(Some(flush)) => {
                runs.push((index, full, flush));
                continue;
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(None) | Err(_) => {}
        }
        if which == RunOutPlan::PastOverlappingStrips {
            let mut within = true;
            for piece in &pieces {
                within &= p.within_picks(&corners_of(piece)?);
            }
            if !within {
                // where the edge goes on past a notch, what it takes reaches under the notch
                // through material the strip's other blends take there: this one ends with its
                // edge, whatever they took of the part before it
                let Some(span) = p.pick_span() else {
                    return Ok(None);
                };
                [prism.from, prism.to] = span;
                let short = crate::boolean::boolean(
                    snapshot.copy()?,
                    prism.body(p)?,
                    crate::BooleanOp::Intersect,
                )?;
                let Some(short) = short else {
                    return Ok(None);
                };
                pieces = blend_pieces(&short, p)?;
                if pieces.is_empty() {
                    return Ok(None);
                }
            }
        }
        // Where the part does not fall away past an end of the edge, the cut would go on as a
        // slit as far as the part does: it is ended square to the edge there instead.
        if which == RunOutPlan::Refused && !p.concave && !p.cut_together {
            let on = pieces_run_on(&pieces, p)?;
            if on.any() {
                let Some(ended) = p.ended_where(on).filter(|ended| ended != p) else {
                    return Ok(None);
                };
                runs.push((index, full, ended));
                continue;
            }
        }
        let op = if p.concave {
            crate::BooleanOp::Union
        } else {
            crate::BooleanOp::Subtract
        };
        let mut blended = out.copy()?;
        for piece in &pieces {
            let Some(next) = crate::boolean::boolean(blended, piece.copy()?, op)? else {
                return Ok(None);
            };
            blended = next;
        }
        // The overlap behind a concave round's supports is only a boolean aid. A slot
        // opening at an end wall is not a band island and can leave air in that strip.
        // Restore exactly the old void after the join, while keeping the added round on
        // the air side of the supports. Trim only the actual run, including its end stops.
        if let Some((frame, strip)) = p.backing_strip() {
            let strip = crate::prism::extrude_in_frame(&frame, &strip, [prism.from, prism.to])?;
            if let Some(void) =
                crate::boolean::boolean(strip, out.copy()?, crate::BooleanOp::Subtract)?
            {
                // Beyond a slanted or rounded end the strip holds air that the round never
                // filled. Cutting it away would change no shape but write the body anew,
                // so an ordinary round is left exactly as it was built.
                let untouched = matches!(
                    crate::boolean::boolean(
                        blended.copy()?,
                        void.copy()?,
                        crate::BooleanOp::Intersect
                    ),
                    Ok(None)
                );
                if !untouched {
                    let Some(kept) =
                        crate::boolean::boolean(blended, void, crate::BooleanOp::Subtract)?
                    else {
                        return Ok(None);
                    };
                    blended = kept;
                }
            }
        }
        // The part as cut is kept unless it came apart and what came loose can be left
        // standing. A failure here leaves it so too, except a stop, or where all that stands
        // has to stay.
        // What stands on a swallowed strip stands on neither face the round runs on to: it would
        // be carried down askew, so the part coming apart is refused below.
        // Nothing stands on the band of a chamfer through a wall: its plan asks that.
        if !p.concave
            && !p.cut_together
            && !through_walls
            && which != RunOutPlan::PastOverlappingStrips
        {
            match leaving_what_stands(out, &blended, &pieces, &[p], whole.is_some()) {
                Ok(Some(standing)) => blended = standing,
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Err(_) if whole.is_some() => return Ok(None),
                Ok(None) | Err(_) => {}
            }
        }
        // Unlike a cut, an added piece can touch a loose solid even
        // away from its on-line edge. Never weld it into the picked one.
        // Only then does that edge stop the run, at the end of its picks.
        if p.concave && blended.solid_count()? < out.solid_count()? {
            let Some(short) = p.short_of_loose() else {
                return Ok(None);
            };
            runs.push((index, full, short));
            continue;
        }
        if let Some(limits) = &limits {
            if !crate::session::run_on(
                "blend_running_out",
                &[("before", out), ("after", &blended)],
                |k| {
                    let (before, after) = Body::lock_pair(out, &blended);
                    limits.preserves_stops(k, &before, &after)
                },
            )? {
                return Ok(None);
            }
        }
        built = Some(blended);
        if p.cut_together {
            together.push((run, pieces));
        }
    }
    let Some(mut out) = built else {
        return Ok(None);
    };
    // Cuts made together are judged together: one can leave a thing standing on the strip
    // held by what the next one takes. What stands is read on the part as it was (#36570).
    // A strip's part that comes apart all the same is refused below.
    if !together.is_empty() && out.solid_count()? > snapshot.solid_count()? {
        let runs: Vec<_> = together.iter().map(|(run, _)| run).collect();
        let mut pieces = Vec::new();
        for (_, of_run) in &together {
            for piece in of_run {
                pieces.push(piece.copy()?);
            }
        }
        match leaving_what_stands(&snapshot, &out, &pieces, &runs, false) {
            Ok(Some(standing)) => out = standing,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    if which == RunOutPlan::OverlappingRounds {
        let volume = out.volume(1e-10)?;
        if !volume.is_finite() || volume <= 0.0 {
            return Ok(None);
        }
    }
    // a slot open at the end of the edge, which the fill has covered and partly filled
    for at in beside {
        if out.classify_point(at)? == crate::PointClass::Inside
            && snapshot.classify_point(at)? == crate::PointClass::Outside
        {
            return Ok(None);
        }
    }
    // a strip's cuts leave the part in as many pieces as it was, nothing on its own; a closed void
    // they open is one shell less, and they close none off
    if matches!(
        which,
        RunOutPlan::PastSwallowedStrip
            | RunOutPlan::PastSwallowedStrips
            | RunOutPlan::PastOverlappingStrips
    ) {
        let (solids, shells) = solids_and_shells(&snapshot)?;
        let (left, bounding) = solids_and_shells(&out)?;
        if left > solids {
            if let Some(at) = stands_on_what_is_taken(&out, &carriers)? {
                return Err(Error::ChamferUnderBoss { at: Some(at) });
            }
        }
        if left != solids || bounding > shells {
            return Ok(None);
        }
    }
    if let Some(whole) = whole {
        if out.solid_count()? > whole {
            return Ok(None);
        }
    }
    // Check the made faces (what the booleans left of the prisms' marked faces, however a
    // face was cut or covered), then read their indices again off the finished body.
    let mut dropped = vec![which == RunOutPlan::OverlappingRounds; picks];
    let made: Vec<usize> = with_body("blend_running_out", &out, |k, b| {
        let made_faces = |b: &Brep| -> Vec<(usize, FaceId)> {
            let faces = b.face_list().iter().copied().enumerate();
            faces
                .filter(|&(_, f)| run_out_mark(b, f).is_some())
                .collect()
        };
        if contract == Contract::Proved {
            let faces: Vec<FaceId> = made_faces(b).into_iter().map(|(_, f)| f).collect();
            match rounds_cross(k, b, &faces) {
                Ok(()) => {}
                Err(e @ SolidError::RoundRefused { .. }) => {
                    return Ok(Err(room::refusal(b, e, false)));
                }
                Err(e) => return Err(e),
            }
        }
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        let made = made_faces(b);
        if which == RunOutPlan::OverlappingRounds {
            // A later cut may have removed the entire face of an earlier one.
            for &(_, f) in &made {
                for i in b
                    .entity_attributes(EntityRef::Face(f))
                    .into_iter()
                    .filter_map(|(_, attr)| attr.application_value::<RunOutMade>()?.0)
                {
                    if let Some(flag) = dropped.get_mut(i) {
                        *flag = false;
                    }
                }
            }
        }
        without_run_out_marks(b)?;
        Ok(Ok(made.into_iter().map(|(i, _)| i).collect()))
    })??;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        made,
        dropped,
        holes: Vec::new(),
    }))
}

/// Geometry-first revolved run-out for convex open circular end arc(s) of a rod where the blend
/// reaches or runs past a flat cut at the arc ends (`solidcore::blend::run_out::plan_revolved`).
fn blend_revolved_running_out(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    contract: Contract,
    judge: Option<FinishJudge>,
) -> Result<Option<Vec<usize>>> {
    use solidcore::blend::run_out::{plan_revolved, RunOutKind};
    let kind = match kind {
        Blend::Chamfer => RunOutKind::Chamfer,
        Blend::Round => RunOutKind::Round,
        _ => return Ok(None),
    };
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("blend_revolved_running_out", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::new();
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let Some(plans) = plan_revolved(k, b, &picked, kind, each)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, contract)?.judged_by(judge);
        Ok(Ok::<_, Error>(Some((plans, expect))))
    })??;
    let Some((plans, expect)) = planned else {
        return Ok(None);
    };
    let mut out = snapshot;
    let mut face_checks: Vec<(solidcore::Point3, f64)> = Vec::new();
    for p in &plans {
        let Some(blended) = cut_revolved_running_out(&out, p)? else {
            return Ok(None);
        };
        out = blended;
        for &fp in &p.face_points {
            face_checks.push((fp, p.tolerance));
        }
    }
    finish_revolved_running_out(body, &out, seen, expect, contract, &face_checks)
}

/// Validates a revolved run-out result under `contract`, identifies the created blend faces by
/// their kernel-computed `face_checks`, and commits `out` to `body` if unchanged since `seen`.
fn finish_revolved_running_out(
    body: &Body,
    out: &Body,
    seen: u64,
    expect: Expect,
    contract: Contract,
    face_checks: &[(solidcore::Point3, f64)],
) -> Result<Option<Vec<usize>>> {
    let made: Vec<usize> = with_body("blend_revolved_running_out", out, |k, b| {
        let made_faces =
            |k: &mut Kernel, b: &mut Brep| -> solidcore::Result<Vec<(usize, FaceId)>> {
                let mut made = Vec::new();
                for (i, &f) in b.face_list().to_vec().iter().enumerate() {
                    for &(face_point, tol) in face_checks {
                        if solidcore::query::face::p1::point_on_face(k, b, f, face_point, tol)?
                            .is_some()
                        {
                            made.push((i, f));
                            break;
                        }
                    }
                }
                Ok(made)
            };
        if contract == Contract::Proved {
            let faces: Vec<FaceId> = made_faces(k, b)?.into_iter().map(|(_, f)| f).collect();
            match rounds_cross(k, b, &faces) {
                Ok(()) => {}
                Err(e @ SolidError::RoundRefused { .. }) => {
                    return Ok(Err(room::refusal(b, e, false)));
                }
                Err(e) => return Err(e),
            }
        }
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        Ok(Ok(made_faces(k, b)?.into_iter().map(|(i, _)| i).collect()))
    })??;
    if !body.take_from_unchanged(out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// Builds the 360-degree revolved cutter body from the kernel-placed profile in `p` and
/// subtracts the connected material piece(s) of `out ∩ cutter` holding `p.insides`.
fn cut_revolved_running_out(
    out: &Body,
    p: &solidcore::blend::run_out::RevolvedRunOut,
) -> Result<Option<Body>> {
    use crate::sweep::Curve;
    use solidcore::blend::run_out::RevolvedRunOutSection;
    use std::f64::consts::TAU;

    let pt = |q: solidcore::Point3| [q.x, q.y, q.z];
    let vec = |v: Vec3| [v.x, v.y, v.z];
    let profile: Vec<Curve> = match p.section {
        RevolvedRunOutSection::Triangle([a, b, c]) => {
            let (pa, pb, pc) = (pt(a), pt(b), pt(c));
            vec![
                Curve::Line { start: pa, end: pb },
                Curve::Line { start: pb, end: pc },
                Curve::Line { start: pc, end: pa },
            ]
        }
        RevolvedRunOutSection::Round {
            arc_centre,
            arc_axis,
            arc_reference,
            arc_radius,
            arc_start,
            arc_end,
            a,
            c,
            collar: [c0, c1, c2],
        } => {
            let (pa, pc, p0, p1, p2) = (pt(a), pt(c), pt(c0), pt(c1), pt(c2));
            vec![
                Curve::Arc {
                    center: pt(arc_centre),
                    axis: vec(arc_axis),
                    reference: vec(arc_reference),
                    radius: arc_radius,
                    start: arc_start,
                    end: arc_end,
                },
                Curve::Line { start: pc, end: p0 },
                Curve::Line { start: p0, end: p1 },
                Curve::Line { start: p1, end: p2 },
                Curve::Line { start: p2, end: pa },
            ]
        }
    };
    let cutter = crate::sweep::revolve(&profile, pt(p.centre), vec(p.axis), TAU, true)?;
    let Some(within) = crate::boolean::boolean(out.copy()?, cutter, crate::BooleanOp::Intersect)?
    else {
        return Ok(None);
    };
    let (record, _) = within.to_record()?;
    let mut pieces = Vec::new();
    for region in record.material_regions() {
        let part = record.part(&[region]).map_err(|_| Error::Exception)?;
        let (piece, _) = Body::from_record(&part.brep, true)?;
        let mut holds = false;
        for &inside in &p.insides {
            if piece.classify_point([inside.x, inside.y, inside.z])? == crate::PointClass::Inside {
                holds = true;
                break;
            }
        }
        if holds {
            pieces.push(piece);
        }
    }
    if pieces.is_empty() {
        return Ok(None);
    }
    let mut result = out.copy()?;
    for piece in pieces {
        let Some(cut) = crate::boolean::boolean(result, piece, crate::BooleanOp::Subtract)? else {
            return Ok(None);
        };
        result = cut;
    }
    Ok(Some(result))
}

/// The blends of narrow flat strips' two long edges that swallow them, where what they take off is
/// known ([`RunOutPlan::PastSwallowedStrip`]): alone, or with other edges asked besides, each
/// strip's pair first and then the others on what that left ([`in_turns`]). An edge the strips'
/// blends take away (a strip's end) is not found again, so nothing asked is left out unsaid. A
/// round whose edge they cut back is not built so, its corner with them being the executives'; a
/// chamfer is where it runs on to leave the part ([`volume_less_bars`]). Chamfers that cannot be
/// built so are cut together from the part as it was ([`RunOutPlan::PastSwallowedStrips`]). What is
/// left, strips side by side round a prism or split by a notch, is cut together too, no piece
/// reaching past the faces its picks end on ([`RunOutPlan::PastOverlappingStrips`]). `None`,
/// `body` and the kernel error noted so far as they were, where there is no such strip or a step
/// is refused.
///
/// # Errors
/// [`Error::Cancelled`], [`Error::OutOfFuel`] and [`Error::ChangedMeanwhile`], and
/// [`Error::ChamferUnderBoss`] where all that a boss stands on would go.
fn blend_swallowed_strips(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let note = crate::session::note();
    let code = crate::session::code_now();
    let measured = crate::attempts::run_opt("ops.blend.running_out_strip", || {
        if asked.edges.len() == 2 {
            blend_running_out(
                body,
                asked.order,
                kind,
                asked.edges,
                asked.each,
                options.contract,
                options.judge,
                RunOutPlan::PastSwallowedStrip,
            )
        } else {
            strips_then_the_rest(body, asked, kind, options)
        }
    });
    let made = match measured {
        Ok(None) | Err(_) if !stopped(&measured) => {
            crate::attempts::run_opt("ops.blend.running_out_strips_side_by_side", || {
                blend_running_out(
                    body,
                    asked.order,
                    kind,
                    asked.edges,
                    asked.each,
                    options.contract,
                    options.judge,
                    RunOutPlan::PastOverlappingStrips,
                )
            })
        }
        measured => measured,
    };
    match made {
        Ok(Some(made)) => Ok(Some(made)),
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::ChamferUnderBoss { .. }),
        ) => Err(e),
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::code_back(code);
            Ok(None)
        }
    }
}

/// [`blend_swallowed_strips`] of rounds where a line across the faces beside a strip cuts its long
/// edges into pieces: neither the pieces nor the halves of the strip end as the strip does, so the
/// line is taken out first where the picks run through it ([`without_splits_at_picks`]), as the
/// executives do. They then build one round over the strip and leave its other edge without one
/// (tangency-labs/solidcraft#39728). `None`, `body` as it was, where the picks have no such strip or
/// pieces, or the rounds have no plan on the joined edges either.
///
/// # Errors
/// [`Error::Cancelled`], [`Error::OutOfFuel`] and [`Error::ChangedMeanwhile`].
fn round_strips_without_splits(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    // a strip's two edges, one of them in two pieces
    if asked.edges.len() < 3 {
        return Ok(None);
    }
    let note = crate::session::note();
    let code = crate::session::code_now();
    let made = crate::attempts::run_opt("ops.blend.running_out_strip_without_splits", || {
        strips_on_joined_edges(body, asked, options)
    });
    match made {
        Ok(Some(made)) => Ok(Some(made)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::code_back(code);
            Ok(None)
        }
    }
}

/// [`round_strips_without_splits`]'s work, on a copy.
///
/// # Errors
/// The kernel's from the copy, the removal and the rounds; [`Error::ChangedMeanwhile`].
fn strips_on_joined_edges(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    use solidcore::blend::run_out::{swallowed_strips, RunOutKind};
    let (out, order, seen) = if let Some(o) = asked.order {
        let (out, mapped, seen) = body.copy_counted_with_order(o)?;
        (out, Some(mapped), seen)
    } else {
        let (out, seen) = body.copy_counted()?;
        (out, None, seen)
    };
    let joined = with_body("blend_strips_without_splits", &out, |k, b| {
        let native = b.edge_list().to_vec();
        let listed = order.as_ref().map_or(&native, |o| &o.edges);
        let picked: Option<Vec<EdgeId>> = asked
            .edges
            .iter()
            .map(|&i| listed.get(i).copied())
            .collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(None));
        };
        if swallowed_strips(k, b, &picked, RunOutKind::Round, asked.each)?.is_empty() {
            return Ok(Ok(None));
        }
        let Some((without, picks, kept)) = without_splits_at_picks(k, b, &picked, asked.each)?
        else {
            return Ok(Ok(None));
        };
        if picks.len() == picked.len() {
            return Ok(Ok(None));
        }
        *b = without;
        let list = b.edge_list();
        let places: Option<Vec<usize>> = picks
            .iter()
            .map(|e| list.iter().position(|x| x == e))
            .collect();
        Ok(Ok(places.map(|places| (places, kept))))
    })??;
    let Some((places, kept)) = joined else {
        return Ok(None);
    };
    let each: Vec<f64> = kept
        .iter()
        .filter_map(|&i| asked.each.get(i).copied())
        .collect();
    let edge_turns: Vec<EdgeTurn> = kept
        .iter()
        .filter_map(|&i| asked.edge_turns.get(i).copied())
        .collect();
    let joined = Asked {
        order: None,
        edges: &places,
        each: &each,
        edge_turns: &edge_turns,
    };
    let Some(blended) = blend_swallowed_strips(&out, joined, Blend::Round, options)? else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; asked.edges.len()],
        ..blended
    }))
}

/// Whether an attempt ended because the work was stopped or its body changed, so that nothing
/// else may be tried.
fn stopped<T>(attempt: &Result<T>) -> bool {
    matches!(
        attempt,
        Err(Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)
    )
}

/// [`blend_swallowed_strips`] for more edges than one strip's two: the faces made, or `None`
/// where no strip is swallowed, or an edge is not found again or a turn refused and they are not
/// chamfers known to be cut together.
///
/// # Errors
/// The kernel's errors from the plan and the turns; [`Error::ChangedMeanwhile`].
fn strips_then_the_rest(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    use solidcore::blend::run_out::{overlaps_past_pairs, swallowed_strips, RunOutKind};
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let run_out = match kind {
        Blend::Chamfer => RunOutKind::Chamfer,
        Blend::Round => RunOutKind::Round,
        _ => return Ok(None),
    };
    // read on a copy, which keeps the body's own order of edges, so that `body` is not opened
    // where there is no strip
    let (copy, copied_order) = match order {
        Some(o) => body
            .copy_with_order(o)
            .map(|(copy, mapped)| (copy, Some(mapped)))?,
        None => (body.copy()?, None),
    };
    let found = with_body("blend_strips", &copy, |k, b| {
        let native = b.edge_list().to_vec();
        let listed = copied_order.as_ref().map_or(&native, |o| &o.edges);
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| listed.get(i).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(None));
        };
        let places: Option<Vec<usize>> = picked
            .iter()
            .map(|e| native.iter().position(|n| n == e))
            .collect();
        let pairs = swallowed_strips(k, b, &picked, run_out, each)?;
        // two chamfers side by side past a strip's pair: the later one is held to its bar
        let measured = run_out == RunOutKind::Chamfer
            && overlaps_past_pairs(k, b, &picked, run_out, each, &pairs)?;
        Ok(Ok(places.map(|places| (places, pairs, measured))))
    })??;
    let Some((places, pairs, measured)) = found else {
        return Ok(None);
    };
    if pairs.is_empty() {
        return Ok(None);
    }
    let turn_of: Vec<Option<usize>> = (0..edges.len())
        .map(|i| {
            Some(
                pairs
                    .iter()
                    .position(|pair| pair.contains(&i))
                    .unwrap_or(pairs.len()),
            )
        })
        .collect();
    let turns = turn_of.iter().flatten().max().map_or(0, |&t| t + 1);
    let turned = Turned {
        places: &places,
        turn_of: &turn_of,
        build: TurnBuild::Blend {
            kind,
            each,
            edge_turns,
            options,
        },
        caps: None,
        whole: kind == Blend::Round,
        strips: pairs.len(),
        measured,
        tag: PICKED_ID,
        alone: false,
        later_contact: LaterContact::Allow,
        onto_earlier: OntoEarlier::Allowed,
        feet: TurnFeet::AsMade,
    };
    let sequence: Vec<usize> = (0..turns).collect();
    let note = crate::session::note();
    let code = crate::session::code_now();
    match in_turns(body, turned, &sequence) {
        Ok(Some((out, made, seen))) => {
            if !body.take_from_unchanged(&out, seen) {
                return Err(Error::ChangedMeanwhile);
            }
            Ok(Some(Blended {
                dropped: vec![false; edges.len()],
                holes: Vec::new(),
                made,
            }))
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        // an edge the strips' chamfers took away or cut back: all from the part as it was
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::code_back(code);
            blend_running_out(
                body,
                order,
                kind,
                edges,
                each,
                options.contract,
                options.judge,
                RunOutPlan::PastSwallowedStrips,
            )
        }
    }
}

/// What the rounds of narrow strips' long edges alone make of a blend that asks for more edges
/// ([`strips_without_their_ends`]).
enum StripsAlone {
    /// All of it, the other edges gone with the strips: the faces made.
    Built(Vec<usize>),
    /// They leave some of what the round of an edge that ends a strip would take: the middle of
    /// that edge.
    LeavesOf(Option<[f64; 3]>),
}

/// The rounds `asked` of narrow flat strips' two long edges, of edges that end those strips and go
/// with them, and of any others: the long edges' first, taken where they leave nothing of what each
/// end edge's own round would take over its length, then the others' on what that left. `None`,
/// `body` untouched, where no strip is swallowed, no picked edge ends one, what an end edge's round
/// takes is not known, or a turn is refused.
///
/// # Errors
/// The kernel's errors from the plan, the turns and the volumes; [`Error::ChangedMeanwhile`].
fn strips_without_their_ends(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<StripsAlone>> {
    use solidcore::blend::consume::{nothing_of, own_round, part_size};
    use solidcore::blend::run_out::{swallowed_strips, RunOutKind};
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let (copy, copied_order) = match order {
        Some(o) => body
            .copy_with_order(o)
            .map(|(copy, mapped)| (copy, Some(mapped)))?,
        None => (body.copy()?, None),
    };
    let found = with_body("blend_strips", &copy, |k, b| {
        let native = b.edge_list().to_vec();
        let listed = copied_order.as_ref().map_or(&native, |o| &o.edges);
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| listed.get(i).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, Error>(None));
        };
        let places: Option<Vec<usize>> = picked
            .iter()
            .map(|e| native.iter().position(|n| n == e))
            .collect();
        let pairs = swallowed_strips(k, b, &picked, RunOutKind::Round, each)?;
        let (Some(places), Some(part)) = (places, part_size(k, b)?) else {
            return Ok(Ok(None));
        };
        // the strips: the face each pair has on both sides of it
        let mut strips = Vec::new();
        for pair in &pairs {
            let [Some(&one), Some(&other)] = pair.map(|i| picked.get(i)) else {
                return Ok(Ok(None));
            };
            let far = edge::faces(b, other, None)?;
            let near = edge::faces(b, one, None)?;
            strips.extend(near.into_iter().filter(|f| far.contains(f)));
        }
        let mut turn_of = Vec::new();
        let mut ends = Vec::new();
        for (i, (&e, &size)) in picked.iter().zip(each).enumerate() {
            let pair = pairs.iter().position(|pair| pair.contains(&i));
            let faces = edge::faces(b, e, None)?;
            if pair.is_some() || !faces.iter().any(|f| strips.contains(f)) {
                turn_of.push(Some(pair.unwrap_or(pairs.len())));
                continue;
            }
            turn_of.push(None);
            let Some(own) = own_round(k, b, e, size)? else {
                return Ok(Ok(None));
            };
            let at = edge_end_points(b, e)?.map(|[p, q]| (p + (q - p) * 0.5).to_array());
            ends.push((own, at));
        }
        Ok(Ok(Some((
            places,
            pairs.len(),
            turn_of,
            ends,
            nothing_of(part),
        ))))
    })??;
    let Some((places, strips, turn_of, ends, nothing)) = found else {
        return Ok(None);
    };
    if strips == 0 || ends.is_empty() {
        return Ok(None);
    }
    let turned = Turned {
        places: &places,
        turn_of: &turn_of,
        build: TurnBuild::Blend {
            kind: Blend::Round,
            each,
            edge_turns,
            options,
        },
        caps: None,
        whole: true,
        strips,
        measured: false,
        tag: PICKED_ID,
        alone: false,
        later_contact: LaterContact::Allow,
        onto_earlier: OntoEarlier::Allowed,
        feet: TurnFeet::AsMade,
    };
    let sequence: Vec<usize> = (0..=strips).collect();
    let alone = sequence.get(..strips).unwrap_or_default();
    let Some((mut out, mut made, mut seen)) = in_turns(body, turned, alone)? else {
        return Ok(None);
    };
    for (own, at) in &ends {
        let left = consume::left_of(&copy, &out, own)?;
        if left.is_nan() || left.abs() > nothing {
            return Ok(Some(StripsAlone::LeavesOf(*at)));
        }
    }
    if turn_of.contains(&Some(strips)) {
        let Some(all) = in_turns(body, turned, &sequence)? else {
            return Ok(None);
        };
        (out, made, seen) = all;
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(StripsAlone::Built(made)))
}

/// Which plan [`blend_running_out`] asks the kernel for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunOutPlan {
    /// Before the executives: edges ending on a flat face narrower than the band that turns
    /// into a curved one ([`solidcore::blend::run_out::plan_past_narrow_ends`]).
    PastNarrowEnds,
    /// Before the executives: a convex chain whose mitred bands swallow one of its edges
    /// ([`solidcore::blend::run_out::plan_past_swallowed_chain`]).
    PastSwallowedEdges,
    /// Interacting rounds whose original sections must be cut together.
    OverlappingRounds,
    /// The two long edges of a narrow flat strip their blends swallow, rounds before the
    /// executives and chamfers after they refused ([`solidcore::blend::run_out::plan_past_swallowed_strip`]).
    PastSwallowedStrip,
    /// Chamfers of such strips and of other edges, cut together from the part as it was, where the
    /// others cannot be chamfered on what the strips' left
    /// ([`solidcore::blend::run_out::plan_past_swallowed_strips`]).
    PastSwallowedStrips,
    /// Blends of such strips whose volume is not known, each piece they take held between the
    /// faces its picks end on ([`solidcore::blend::run_out::plan_past_overlapping_strips`]).
    PastOverlappingStrips,
    /// After the executives refused: edges ending on a narrow curved face
    /// ([`solidcore::blend::run_out::plan`]).
    Refused,
    /// After the executives refused: convex rounds that stop at the planes square to their edges'
    /// ends, where the faces there cover only part of a round's end
    /// ([`solidcore::blend::run_out::plan_to_square_ends`]).
    SquareEnds,
    /// After the executives refused: convex rounds wider than a face beside them whose far
    /// edge is concave, keeping that edge or rolled past it
    /// ([`solidcore::blend::run_out::plan_past_narrow_side`]).
    PastNarrowSide {
        /// The round keeps the far edge ([`EdgeOverflow::KeepEdges`]).
        keep_edges: bool,
        /// A whole circular rim gets its turned plan too: only after the executives refused it,
        /// so a rim chamfer they build (before them, this plan is tried for straight edges
        /// alone) stays theirs.
        rims: bool,
    },
    /// After the executives refused: equal chamfers between flat faces whose ends are flat, cut
    /// as the half-space they take ([`solidcore::blend::run_out::plan_chamfer_cut`]).
    ChamferCut {
        /// Chamfers that meet at a vertex are cut too, together.
        meeting: bool,
    },
    /// As [`RunOutPlan::ChamferCut`], for chamfers that meet at a vertex, one or more of them wider
    /// than a side beside its edge ([`solidcore::blend::run_out::plan_chamfer_cut_past_sides`]).
    ChamferCutPastSides {
        /// Before the executives, where the next side turns so little that they would roll the
        /// chamfer over the edge between as over a smooth one; else after they refused.
        slight: bool,
    },
    /// In place of [`RunOutPlan::ChamferCut`]: equal chamfers whose plane breaks through a wall into
    /// the open air behind it, cut between the planes square to their edges' ends
    /// ([`solidcore::blend::run_out::plan_chamfer_through_walls`]).
    ChamferThroughWalls,
    /// After [`RunOutPlan::ChamferCut`]: equal chamfers of concave edges that end at the planes
    /// square to their edges' ends, where a face goes on past an end
    /// ([`solidcore::blend::run_out::plan_chamfer_fill_to_square_ends`]).
    ChamferFill,
}

/// A run-out's section carried along its edge's line, as the record's planar region, or turned
/// about its edge's axis and cut off by a wall's plane.
struct Prism {
    plane: solidcore_record::Plane,
    section: solidcore_record::Loop2,
    from: f64,
    to: f64,
    /// The extent of the full run: an end short of it is a stopped one ([`Self::body`]).
    full: [f64; 2],
    /// A whole circular rim's run-out, or a boss's arc's: its section's pieces in space and the
    /// axis they are turned a whole turn about, instead of the prism
    /// ([`solidcore::blend::run_out::RunOut::about`]).
    turned: Option<(
        Vec<solidcore::blend::run_out::SectionPiece>,
        solidcore::blend::run_out::RevolveAxis,
    )>,
    /// The wall the turned section is cut off by ([`solidcore::blend::run_out::RunOut::wall`]).
    wall: Option<solidcore::blend::run_out::WallCut>,
}

impl Prism {
    /// The prism of run-out `p`.
    fn of(p: &solidcore::blend::run_out::RunOut) -> Self {
        use solidcore::blend::run_out::RunOutSection;
        use solidcore_record::{Loop2, Seg2, Vec2};
        let r = |v: Vec3| solidcore_record::Vec3::new(v.x, v.y, v.z);
        let v2 = |p: [f64; 2]| Vec2::new(p[0], p[1]);
        let section = match p.section {
            RunOutSection::Triangle(corners) => Loop2::polygon(&corners.map(v2)),
            RunOutSection::Quad(corners) => Loop2::polygon(&corners.map(v2)),
            RunOutSection::PastSide {
                centre,
                radius,
                start,
                sweep,
                end,
                then,
                lines,
            } => {
                let mut segs = vec![Seg2::Arc {
                    center: v2(centre),
                    radius,
                    start,
                    sweep,
                }];
                let mut from = end;
                for &p in then.iter().take(lines) {
                    segs.push(Seg2::Line {
                        a: v2(from),
                        b: v2(p),
                    });
                    from = p;
                }
                Loop2 { segs }
            }
            RunOutSection::Round {
                t0,
                t1,
                centre,
                radius,
                start,
                sweep,
                behind,
            } => Loop2 {
                segs: vec![
                    Seg2::Arc {
                        center: v2(centre),
                        radius,
                        start,
                        sweep,
                    },
                    Seg2::Line {
                        a: v2(t1),
                        b: v2(behind[0]),
                    },
                    Seg2::Line {
                        a: v2(behind[0]),
                        b: v2(behind[1]),
                    },
                    Seg2::Line {
                        a: v2(behind[1]),
                        b: v2(behind[2]),
                    },
                    Seg2::Line {
                        a: v2(behind[2]),
                        b: v2(t0),
                    },
                ],
            },
        };
        Self {
            plane: solidcore_record::Plane {
                origin: r(p.origin),
                x: r(p.x),
                y: r(p.y),
            },
            section,
            from: p.from,
            to: p.to,
            full: [p.from, p.to],
            turned: p.about.map(|axis| (p.section_pieces(), axis)),
            wall: p.wall,
        }
    }

    /// The part of `ring` on the outward side of the plane of `wall`.
    ///
    /// # Errors
    /// The kernel's errors from the extrusion and the boolean; [`Error::Empty`] where nothing of
    /// it lies there.
    fn in_front_of(ring: Body, wall: &solidcore::blend::run_out::WallCut) -> Result<Body> {
        let a3 = |v: Vec3| [v.x, v.y, v.z];
        let [c0, c1, c2, c3] = wall.corners;
        let outline =
            [(c0, c1), (c1, c2), (c2, c3), (c3, c0)].map(|(a, b)| crate::sweep::Curve::Line {
                start: a3(a),
                end: a3(b),
            });
        let ahead = crate::sweep::extrude(
            &outline,
            a3(wall.out),
            wall.depth,
            0.0,
            crate::sweep::DraftCorner::default(),
            true,
        )?;
        crate::boolean::boolean(ring, ahead, crate::BooleanOp::Intersect)?.ok_or(Error::Empty)
    }

    /// The prism as a body, the faces of it that run-out `p`'s blend makes marked
    /// ([`RunOutMade`]): its blend face, and the flat face at each end that stops short of the
    /// full run or that the plan ends square
    /// ([`solidcore::blend::run_out::RunOut::makes_end_face`]): only such an end introduces a face
    /// of its own. They are found on the prism itself, before any boolean, where each holds the
    /// plan's point whole.
    ///
    /// # Errors
    /// The kernel's errors from the extrusion or the turn, and the face lookups.
    fn body(&self, p: &solidcore::blend::run_out::RunOut) -> Result<Body> {
        let body = if let Some((pieces, axis)) = &self.turned {
            use solidcore::blend::run_out::SectionPiece;
            let a3 = |v: Vec3| [v.x, v.y, v.z];
            let profile: Vec<crate::sweep::Curve> = pieces
                .iter()
                .map(|piece| match *piece {
                    SectionPiece::Line { start, end } => crate::sweep::Curve::Line {
                        start: a3(start),
                        end: a3(end),
                    },
                    SectionPiece::Arc {
                        centre,
                        axis,
                        reference,
                        radius,
                        start,
                        end,
                    } => crate::sweep::Curve::Arc {
                        center: a3(centre),
                        axis: a3(axis),
                        reference: a3(reference),
                        radius,
                        start,
                        end,
                    },
                })
                .collect();
            let ring = crate::sweep::revolve(
                &profile,
                a3(axis.origin),
                a3(axis.direction),
                std::f64::consts::TAU,
                true,
            )?;
            match &self.wall {
                Some(wall) => Self::in_front_of(ring, wall)?,
                None => ring,
            }
        } else {
            crate::prism::extrude_planar_regions(
                &self.plane,
                &[solidcore_record::Region2 {
                    outer: self.section.clone(),
                    holes: Vec::new(),
                }],
                self.from,
                self.to,
            )?
        };
        let mut on = vec![p.face_point];
        for ((end, full), square) in [self.from, self.to]
            .into_iter()
            .zip(self.full)
            .zip(p.makes_end_face())
        {
            if end != full || square {
                on.push(p.end_point(end));
            }
        }
        with_body("blend_running_out", &body, |k, b| {
            for f in b.face_list().to_vec() {
                for &at in &on {
                    if solidcore::query::face::p1::point_on_face(k, b, f, at, p.tolerance)?
                        .is_some()
                    {
                        b.add_attribute(
                            EntityRef::Face(f),
                            Attribute::application(
                                RUN_OUT_MADE_ID,
                                Behavior::Copy,
                                RunOutMade(p.round_pick),
                            ),
                        )?;
                        break;
                    }
                }
            }
            Ok(Ok::<_, Error>(()))
        })??;
        Ok(body)
    }
}

/// The attribute id of [`RunOutMade`]: ops' own, below `ids::USER_1` (`-1..=-9` are used).
const RUN_OUT_MADE_ID: u64 = ids::USER_1 - 10;

/// The mark of a face a run-out's prism makes ([`Prism::body`]), handed on through every
/// split, merge and copy of the booleans that build the run-out, so the faces carrying it on
/// the result are what is left of the blend's face and of its stopped ends. A face of the
/// part that one of them lies on stays the part's own: it takes no mark.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RunOutMade(Option<usize>);

impl AttributeHandlers for RunOutMade {
    fn coincident(
        &self,
        _: &solidcore::geom::attribute::AttributeView<'_>,
        _: solidcore::geom::attribute::ObjectKey,
        _: solidcore::geom::attribute::ObjectKey,
    ) -> solidcore::Result<Vec<solidcore::geom::attribute::Placement>> {
        Ok(Vec::new())
    }
}

/// The mark [`RunOutMade`] on `f`, if it carries one.
fn run_out_mark(b: &Brep, f: FaceId) -> Option<(AttributeHandle, RunOutMade)> {
    b.entity_attributes(EntityRef::Face(f))
        .into_iter()
        .find_map(|(h, a)| a.application_value::<RunOutMade>().map(|mark| (h, *mark)))
}

/// `b` with [`RunOutMade`] off its faces.
fn without_run_out_marks(b: &mut Brep) -> solidcore::Result<()> {
    for f in b.face_list().to_vec() {
        while let Some((h, _)) = run_out_mark(b, f) {
            b.remove_attribute(EntityRef::Face(f), h)?;
        }
    }
    Ok(())
}

/// The pieces of `within`, each as a body with where its corners are. A piece is made from
/// `within`'s record, which carries no attribute: each face of it takes the mark
/// ([`RunOutMade`]) of the face of `within` it is.
///
/// # Errors
/// The kernel's errors from the record and the marks.
fn marked_pieces(within: &Body) -> Result<Vec<(Body, Vec<Vec3>)>> {
    let (record, order) = within.to_record()?;
    let marked: Vec<Option<RunOutMade>> = {
        let b = within.lock();
        order
            .faces
            .iter()
            .map(|&f| run_out_mark(&b, f).map(|(_, mark)| mark))
            .collect()
    };
    let mut pieces = Vec::new();
    for region in record.material_regions() {
        let part = record.part(&[region]).map_err(|_| Error::Exception)?;
        let (piece, made) = Body::from_record(&part.brep, true)?;
        if made.faces.len() != part.faces.len() {
            return Err(Error::Exception);
        }
        let mut b = piece.lock();
        for (&f, &from) in made.faces.iter().zip(&part.faces) {
            if let Some(mark) = *marked.get(from as usize).ok_or(Error::Exception)? {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(RUN_OUT_MADE_ID, Behavior::Copy, mark),
                )
                .map_err(status)?;
            }
        }
        drop(b);
        let corners = part.brep.vertices.iter();
        let corners = corners.map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]));
        pieces.push((piece, corners.collect()));
    }
    Ok(pieces)
}

/// The pieces of `within` that hold `p`'s inside point, each as a body ([`marked_pieces`]).
///
/// # Errors
/// The kernel's errors from the record, the classification and the marks.
fn blend_pieces(within: &Body, p: &solidcore::blend::run_out::RunOut) -> Result<Vec<Body>> {
    let inside = [p.inside.x, p.inside.y, p.inside.z];
    let mut pieces = Vec::new();
    for (piece, _) in marked_pieces(within)? {
        if piece.classify_point(inside)? == crate::PointClass::Inside {
            pieces.push(piece);
        }
    }
    Ok(pieces)
}

/// Prove each pair separate on the original body and return their clipped pieces for subtraction.
/// The contact check uses the body's tolerance, including for pieces with overlapping boxes.
fn separate_chamfer_cuts(
    body: &Body,
    plans: &[solidcore::blend::run_out::RunOut],
    pairs: impl Iterator<Item = solidcore::Result<[usize; 2]>>,
) -> Result<Option<HashMap<usize, (Body, f64)>>> {
    use std::collections::hash_map::Entry;

    let tolerance = body.tolerance()?;
    let mut cuts = HashMap::new();
    for pair in pairs {
        let [a, b] = pair.map_err(status)?;
        for index in [a, b] {
            if let Entry::Vacant(slot) = cuts.entry(index) {
                let Some(plan) = plans.get(index) else {
                    return Ok(None);
                };
                let Some(within) = crate::boolean::boolean(
                    body.copy()?,
                    Prism::of(plan).body(plan)?,
                    crate::BooleanOp::Intersect,
                )?
                else {
                    return Ok(None);
                };
                let Ok([piece]) = <[Body; 1]>::try_from(blend_pieces(&within, plan)?) else {
                    return Ok(None);
                };
                let tolerance = tolerance.max(plan.tolerance).max(piece.tolerance()?);
                slot.insert((piece, tolerance));
            }
        }
        let Some(((a, tol_a), (b, tol_b))) = cuts.get(&a).zip(cuts.get(&b)) else {
            return Ok(None);
        };
        if a.meets(b, tol_a.max(*tol_b))? {
            return Ok(None);
        }
    }
    Ok(Some(cuts))
}

/// Run-out `p` closed along the narrow face it runs past
/// ([`solidcore::blend::run_out::RunOut::flush_with_side`]), where one of its `pieces` reaches
/// past that face's plane: it would take what stands off the face
/// (tangency-labs/solidcraft#36434). `None` where no piece does, the usual case, and where the
/// closed section takes nothing: it is tried first, its pieces of `source` cut from `out`.
///
/// # Errors
/// The kernel's errors from the prisms, the copies and the booleans, those of the trial too.
fn flush_past_side(
    p: &solidcore::blend::run_out::RunOut,
    pieces: &[Body],
    source: &Body,
    out: &Body,
) -> Result<Option<solidcore::blend::run_out::RunOut>> {
    let Some((air, flush)) = p.flush_with_side() else {
        return Ok(None);
    };
    let air = crate::prism::extrude_in_frame(&air.frame, &air.region, air.levels)?;
    let mut reaches = false;
    for piece in pieces {
        let past =
            crate::boolean::boolean(piece.copy()?, air.copy()?, crate::BooleanOp::Intersect)?;
        if past.is_some() {
            reaches = true;
            break;
        }
    }
    if !reaches {
        return Ok(None);
    }
    let Some(within) = crate::boolean::boolean(
        source.copy()?,
        Prism::of(&flush).body(&flush)?,
        crate::BooleanOp::Intersect,
    )?
    else {
        return Ok(None);
    };
    let flush_pieces = blend_pieces(&within, &flush)?;
    if flush_pieces.is_empty() {
        return Ok(None);
    }
    let mut cut = out.copy()?;
    for piece in &flush_pieces {
        let Some(next) = crate::boolean::boolean(cut, piece.copy()?, crate::BooleanOp::Subtract)?
        else {
            return Ok(None);
        };
        cut = next;
    }
    Ok(Some(flush))
}

/// The pieces of `within`, the material of `of` in a run-out's prism, that lie between the flat
/// faces its edge ends on, each as a body ([`marked_pieces`]); `None` where a piece reaches
/// through one of those faces or together they are not what the blend `takes`.
///
/// # Errors
/// The kernel's errors from the record, the marks and the volumes.
fn pieces_between_ends(
    within: &Body,
    of: &Body,
    takes: &solidcore::blend::run_out::Takes,
) -> Result<Option<Vec<Body>>> {
    let mut pieces = Vec::new();
    let mut volumes = Vec::new();
    for (piece, corners) in marked_pieces(within)? {
        match takes.between_ends(&corners) {
            Some(true) => {}
            Some(false) => continue,
            None => return Ok(None),
        }
        volumes.push(piece.volume(1e-10)?);
        pieces.push(piece);
    }
    let hollow = solids_and_shells(of)?.1 > 1;
    Ok(takes.are(&volumes, hollow).then_some(pieces))
}

/// Where any of `pieces` runs on along the run-out `p`'s line
/// ([`solidcore::blend::run_out::RunOut::runs_on`]).
///
/// # Errors
/// The kernel's errors from the topology walks.
fn pieces_run_on(
    pieces: &[Body],
    p: &solidcore::blend::run_out::RunOut,
) -> Result<solidcore::blend::run_out::RunsOn> {
    let mut on = solidcore::blend::run_out::RunsOn::default();
    for piece in pieces {
        let piece_on = with_body("pieces_run_on", piece, |k, b| p.runs_on(k, b).map(Some))?;
        on = on.or(piece_on.unwrap_or_default());
    }
    Ok(on)
}

/// `out` less the run-outs `runs`' `pieces` with what stands on their edges' faces within the
/// bands left standing (tangency-labs/solidcraft#36291), for a cut `cut` that has more solids
/// than `out`:
/// a pin on the face within the band lost all the material under it and hung in the air. The
/// part's material past each face that holds the band, over the band, is what stands there; its
/// faces in the face's plane are its footprints
/// ([`solidcore::blend::run_out::regions_in_plane`]). Under each the part's material is kept, so
/// a pin's sides run on down to the blend's face, as where the executives' blend meets a pin on
/// its face, and nothing past the face's own plane is cut. The sides of a pin that leans run on
/// along its own lean ([`solidcore::blend::run_out::leaning_columns`],
/// tangency-labs/solidcraft#41690), and only where that joins nothing more, or cannot be made,
/// square to the face. A piece nothing can hold (a peg on a
/// side wall the blend takes whole) comes loose all the same. `None` where `cut` did not come
/// apart, nothing stands in the band, or no fewer pieces come loose than in `cut`; with
/// `keep_all`, only where nothing stands there (a bridge's foot is left standing too, though the
/// bridge's other foot holds it).
///
/// # Errors
/// The kernel's errors from the counts, the prisms, the booleans and the classification.
fn leaving_what_stands(
    out: &Body,
    cut: &Body,
    pieces: &[Body],
    runs: &[&solidcore::blend::run_out::RunOut],
    keep_all: bool,
) -> Result<Option<Body>> {
    use solidcore::blend::run_out::{leaning_columns, regions_in_plane, stands_leaning};
    let loose = cut.solid_count()?;
    if !keep_all && loose <= out.solid_count()? {
        return Ok(None);
    }
    let mut found = Vec::new();
    let mut leaning = Vec::new();
    for (p, f) in runs
        .iter()
        .flat_map(|&p| p.band_faces().into_iter().map(move |f| (p, f)))
    {
        let standing = crate::boolean::boolean(
            out.copy()?,
            layer_past(p, &f, [0.0, f.width])?,
            crate::BooleanOp::Intersect,
        )?;
        let Some(standing) = standing else {
            continue;
        };
        let [_, deep] = f.across;
        let (footprints, leans) = with_body("leaving_what_stands", &standing, |k, b| {
            let there = regions_in_plane(k, b, &f.frame, p.tolerance)?;
            let leans = stands_leaning(k, b, &f.frame, deep, p.tolerance)?;
            Ok(Ok::<_, Error>((there, leans)))
        })??;
        // (whole, past the band's edges too: a side of the layer is none of its own)
        let columns = if leans {
            let whole = crate::boolean::boolean(
                out.copy()?,
                layer_past(p, &f, f.across)?,
                crate::BooleanOp::Intersect,
            )?;
            match whole {
                Some(whole) => with_body("leaving_what_stands", &whole, |k, b| {
                    leaning_columns(k, b, &f.frame, deep, p.tolerance).map(Ok::<_, Error>)
                })??,
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        if !footprints.is_empty() {
            leaning.push(columns);
            found.push((p, f, footprints));
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    // a piece nothing can hold still comes loose; what can stand stands beside it
    let holds = |made: &Body| Ok::<_, Error>(keep_all || made.solid_count()? < loose);
    if leaning.iter().any(|columns| !columns.is_empty()) {
        let most = out.solid_count()?;
        match less_what_stands(out, pieces, &found, &leaning) {
            // (with `keep_all` too, nothing the leaning columns leave may come loose: the caller
            // refuses such a result, where the square ones can still give one)
            Ok(Some(made)) if holds(&made)? && (!keep_all || made.solid_count()? <= most) => {
                return Ok(Some(made))
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    let Some(made) = less_what_stands(out, pieces, &found, &[])? else {
        return Ok(None);
    };
    Ok(holds(&made)?.then_some(made))
}

/// The layer from the plane of `p`'s face `f` out, `near` to `far` in from the edge.
///
/// # Errors
/// The kernel's errors from the prism.
fn layer_past(
    p: &solidcore::blend::run_out::RunOut,
    f: &solidcore::blend::run_out::BandFace,
    [near, far]: [f64; 2],
) -> Result<Body> {
    use solidcore::prism::profile::{Loop2, Region2, Seg2};
    use solidcore::Point2 as P;
    let ring = [
        P::new(p.from, near),
        P::new(p.to, near),
        P::new(p.to, far),
        P::new(p.from, far),
    ];
    let over = Region2 {
        outer: Loop2 {
            segs: ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .map(|(&a, &b)| Seg2::Line { a, b })
                .collect(),
        },
        holes: Vec::new(),
    };
    crate::prism::extrude_in_frame(&f.frame, &over, f.outside)
}

/// `out` less `pieces`, but for what is past the plane of each of the `found` faces, each with
/// its run-out, and the
/// material under its footprints: square to the face, or for a footprint one of the face's
/// `leaning` columns stands on, along that column.
///
/// # Errors
/// The kernel's errors from the prisms and the booleans.
fn less_what_stands(
    out: &Body,
    pieces: &[Body],
    found: &[(
        &solidcore::blend::run_out::RunOut,
        solidcore::blend::run_out::BandFace,
        Vec<solidcore::prism::profile::Region2>,
    )],
    leaning: &[Vec<solidcore::blend::run_out::LeaningColumn>],
) -> Result<Option<Body>> {
    let mut kept = Vec::new();
    let mut slanted = Vec::new();
    for (i, (p, f, footprints)) in found.iter().enumerate() {
        // the layer first, so no side of what stands is left for its column's sides to meet
        kept.push(layer_past(p, f, f.across)?);
        let columns = leaning.get(i).map_or(&[][..], Vec::as_slice);
        for footprint in footprints {
            if !columns.iter().any(|c| c.stands_on(footprint)) {
                kept.push(crate::prism::extrude_in_frame(
                    &f.frame, footprint, f.across,
                )?);
            }
        }
        for c in columns {
            if footprints.iter().any(|x| c.stands_on(x)) {
                let column = crate::prism::extrude_in_frame(&c.frame, &c.region, c.levels)?;
                slanted.push((f, column, p.tolerance));
            }
        }
    }
    // the pieces the cut took, whole: what is kept can cover the inside point, or part one
    let mut result = out.copy()?;
    for piece in pieces {
        let mut taken = Some(piece.copy()?);
        for k in &kept {
            let Some(t) = taken else { break };
            taken = crate::boolean::boolean(t, k.copy()?, crate::BooleanOp::Subtract)?;
        }
        for (f, column, tolerance) in &slanted {
            let Some(t) = taken else { break };
            taken = less_under(t, column, f, *tolerance)?;
        }
        let Some(taken) = taken else { continue };
        let Some(less) = crate::boolean::boolean(result, taken, crate::BooleanOp::Subtract)? else {
            return Ok(None);
        };
        result = less;
    }
    Ok(Some(result))
}

/// `taken` less what of `column` in it starts at the plane of `f`: a column that leans can come
/// out of the blend's face and into what the blend takes once more further on, where nothing of
/// the boss is left to carry on.
///
/// # Errors
/// The kernel's errors from the record and the booleans.
fn less_under(
    taken: Body,
    column: &Body,
    f: &solidcore::blend::run_out::BandFace,
    tolerance: f64,
) -> Result<Option<Body>> {
    let within =
        crate::boolean::boolean(taken.copy()?, column.copy()?, crate::BooleanOp::Intersect)?;
    let Some(within) = within else {
        return Ok(Some(taken));
    };
    let parts = marked_pieces(&within)?;
    let (under, past): (Vec<_>, Vec<_>) = parts
        .into_iter()
        .partition(|(_, corners)| f.touched_by(corners, tolerance));
    if past.is_empty() {
        return crate::boolean::boolean(taken, column.copy()?, crate::BooleanOp::Subtract);
    }
    let mut rest = Some(taken);
    for (part, _) in under {
        let Some(r) = rest else { break };
        rest = crate::boolean::boolean(r, part, crate::BooleanOp::Subtract)?;
    }
    Ok(rest)
}

/// A corner of a piece of `cut` that lies wholly within the chamfers' full bars `carriers`, for a
/// part that those chamfers, ending with their edges, left in more pieces than it was: a boss on an
/// end face whose whole foot they took. `None` where there is no such piece.
///
/// # Errors
/// The kernel's errors from the record, the prisms and the booleans.
fn stands_on_what_is_taken(
    cut: &Body,
    carriers: &[solidcore::blend::run_out::RunOut],
) -> Result<Option<[f64; 3]>> {
    if carriers.is_empty() {
        return Ok(None);
    }
    for (piece, corners) in marked_pieces(cut)? {
        let mut rest = Some(piece);
        for p in carriers {
            let Some(r) = rest else { break };
            rest = crate::boolean::boolean(r, Prism::of(p).body(p)?, crate::BooleanOp::Subtract)?;
        }
        if let (None, Some(at)) = (rest, corners.first()) {
            return Ok(Some([at.x, at.y, at.z]));
        }
    }
    Ok(None)
}

/// Where the corners of `body` are.
///
/// # Errors
/// The kernel's errors from the record.
fn corners_of(body: &Body) -> Result<Vec<Vec3>> {
    let (record, _) = body.to_record()?;
    Ok(record
        .vertices
        .iter()
        .map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]))
        .collect())
}

/// How many solids `body` is of, and how many shells bound them.
///
/// # Errors
/// The kernel's errors from the record.
fn solids_and_shells(body: &Body) -> Result<(usize, usize)> {
    let (record, _) = body.to_record()?;
    Ok((record.material_regions().len(), record.shells.len()))
}

/// The air behind the fill, before selecting its connected pieces.
/// Use a uniform slab where available. Otherwise move the edge's two
/// faces out to find their backing.
///
/// # Errors
/// Cancellation and fuel exhaustion pass through. Other slab failures
/// leave the result to the moved faces.
fn backed_fill(
    original: &Body,
    prism: &Prism,
    p: &solidcore::blend::run_out::RunOut,
) -> Result<Option<Body>> {
    match prism_slab(original, p, p.backing_slabs())? {
        // a slab fill that fails is no backing: the faces moved out are, as where there is no
        // such slab, unless the work was stopped
        Some((slab, behind)) => match slab_fill(prism, &slab, behind, p) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
            Err(_) => moved_faces_fill(original, prism, p),
            Ok(fill) => Ok(fill),
        },
        None => moved_faces_fill(original, prism, p),
    }
}

/// [`backed_fill`]'s air within `prism` backed by each of the edge's faces moved out
/// ([`offset_face_at`]), united: `None` where neither face could be moved or a boolean gives
/// nothing. A face that would close an opening at the edge's end as it moves is no backing
/// (tangency-labs/solidcraft#38494,
/// [`solidcore::blend::run_out::RunOut::backs_close_an_opening`]): the face the opening is cut
/// into backs the fill alone, by the part just behind it where that is a uniform prism
/// ([`solidcore::blend::run_out::RunOut::shallow_backing_slabs`]).
///
/// # Errors
/// The kernel's errors from the moves, the prism and the booleans; the work stopped as the ends
/// are read.
fn moved_faces_fill(
    out: &Body,
    prism: &Prism,
    p: &solidcore::blend::run_out::RunOut,
) -> Result<Option<Body>> {
    let closes = measure_body("moved_faces_fill", out, |k, b| {
        Ok(Ok(p.backs_close_an_opening(k, b)?))
    });
    // ends that cannot be read say nothing against a backing
    let closes = match closes.and_then(|known| known) {
        Ok(closes) => closes,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => [false; 2],
    };
    // the face such an opening is cut into carries its walls on: where the part just behind it is
    // a uniform prism only as deep as the blend needs, the fill is backed by that alone
    let [first, second] = closes;
    if first != second {
        let open = p.shallow_backing_slabs().into_iter().zip([second, first]);
        let slabs = open.filter_map(|(slab, cut)| cut.then_some(slab)).collect();
        if let Some((slab, behind)) = prism_slab(out, p, slabs)? {
            match slab_fill(prism, &slab, behind, p) {
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Err(_) => {}
                Ok(fill) => return Ok(fill),
            }
        }
    }
    let mut fill: Option<Body> = None;
    for (at, closed) in p.backs.into_iter().zip(closes) {
        if closed {
            continue;
        }
        let Some(backed) = offset_face_at(out, at, p.reach, p.tolerance)? else {
            continue;
        };
        // the backing's faces are not this prism's, whatever an earlier run-out made of them
        without_run_out_marks(&mut backed.lock()).map_err(status)?;
        let within = crate::boolean::boolean(prism.body(p)?, backed, crate::BooleanOp::Intersect)?;
        let Some(within) = within else {
            continue;
        };
        fill = match fill {
            None => Some(within),
            Some(f) => crate::boolean::boolean(f, within, crate::BooleanOp::Union)?,
        };
    }
    Ok(fill)
}

/// Not upstream (tangency-labs/solidcraft#22821): the first of `slabs` (those of the part behind
/// the concave edge's two faces, [`backed_fill`]) where the part is a uniform prism along
/// the face's outward normal `d`, with the part within it. The slab
/// ([`solidcore::blend::run_out::BackingSlab`]) is twice the section's reach deep, or a tenth
/// over it, just behind the face and square to `d`; the part within it is a uniform prism along
/// `d` where every face of it runs straight along `d` or is a cap at one of the slab's two levels, within the part's
/// own tolerance ([`solidcore::blend::run_out::slab_is_prism`]). The faces it meets (those at
/// the edge's ends, and those they run on into, a cove split between the two faces' sides among
/// them) are then extrusions along `d`. `None` where neither slab is such a prism, or the part
/// has nothing within it; a face whose slab, boolean or check fails is skipped as one whose
/// slab is not such a prism.
///
/// # Errors
/// The kernel's error from copying the part; [`Error::Cancelled`] and [`Error::OutOfFuel`] from
/// any step.
fn prism_slab(
    out: &Body,
    p: &solidcore::blend::run_out::RunOut,
    slabs: Vec<solidcore::blend::run_out::BackingSlab>,
) -> Result<Option<(solidcore::blend::run_out::BackingSlab, Body)>> {
    use solidcore::blend::run_out::slab_is_prism;
    use solidcore_record::{Loop2, Region2, Vec2};
    let r = |v: Vec3| solidcore_record::Vec3::new(v.x, v.y, v.z);
    for s in slabs {
        // an opening in the face too shallow for the slab to show (#38092); a face with another
        // opening beside the edge is the only one to show that, and backs the fill all the same
        let shown = measure_body("prism_slab", out, |k, b| {
            Ok(Ok(
                p.opening_clear_of_edge(k, b, &s)? || p.slab_shows_ends(k, b, &s)?
            ))
        });
        match shown.and_then(|known| known) {
            Ok(true) => {}
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(false) | Err(_) => continue,
        }
        let plane = solidcore_record::Plane {
            origin: r(s.origin),
            x: r(s.x),
            y: r(s.y),
        };
        let rect = Region2 {
            outer: Loop2::polygon(&s.rect.map(|[a, b]| Vec2::new(a, b))),
            holes: Vec::new(),
        };
        let [lo, hi] = s.levels;
        // a step that fails is a face whose slab is not such a prism, unless the work was
        // stopped
        let slab = match crate::prism::extrude_planar_regions(&plane, &[rect], lo, hi) {
            Ok(slab) => slab,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => continue,
        };
        let behind = match crate::boolean::boolean(out.copy()?, slab, crate::BooleanOp::Intersect) {
            Ok(Some(behind)) => behind,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(None) | Err(_) => continue,
        };
        match read_body("prism_slab", &behind, |k, b| slab_is_prism(k, b, &s)) {
            Ok(true) => return Ok(Some((s, behind))),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(false) | Err(_) => {}
        }
    }
    Ok(None)
}

/// Not upstream (tangency-labs/solidcraft#22821): [`backed_fill`]'s air within `prism`
/// backed by `behind`, the part within `slab` ([`prism_slab`]), moved along the face's normal by
/// the slab's own depth: the part with the faces at the edge's ends carried on past the face,
/// as far as the blend reaches, each within the part's tolerance of the face it carries on. The
/// air of `prism` within it is the fill, ended where those faces close it. `None` where the
/// boolean gives nothing. The backing's faces are not the prism of `p`'s: they give up the mark
/// an earlier run-out left on them ([`RunOutMade`]).
///
/// # Errors
/// The kernel's errors from the move, the marks, the prism and the boolean.
fn slab_fill(
    prism: &Prism,
    slab: &solidcore::blend::run_out::BackingSlab,
    behind: Body,
    p: &solidcore::blend::run_out::RunOut,
) -> Result<Option<Body>> {
    let t = slab.shift;
    behind.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [t.x, t.y, t.z, 1.0],
    ])?;
    without_run_out_marks(&mut behind.lock()).map_err(status)?;
    crate::boolean::boolean(prism.body(p)?, behind, crate::BooleanOp::Intersect)
}

/// A copy of `body` with its face through `at` (within `tol`) moved `distance` out along its
/// normal, the faces around it extended or trimmed to meet it: `None` where no face holds `at`
/// or the kernel does not make the move.
///
/// # Errors
/// The kernel's errors from the copy and the face lookups.
fn offset_face_at(body: &Body, at: Vec3, distance: f64, tol: f64) -> Result<Option<Body>> {
    let moved = body.copy()?;
    let made = with_body("blend_running_out", &moved, |k, b| {
        let mut found = None;
        for &f in &b.face_list().to_vec() {
            if solidcore::query::face::p1::point_on_face(k, b, f, at, tol)?.is_some() {
                found = Some(f);
                break;
            }
        }
        let Some(f) = found else {
            return Ok(Ok::<_, Error>(false));
        };
        let mut exec = solidcore::offset::offset_faces::OffsetFacesExecutive::new();
        Ok(Ok(exec.offset_faces(k, b, &[f], distance).is_ok()))
    })??;
    Ok(made.then_some(moved))
}

/// The tangent chain of the edges of `body` at record indices `edges` (through `order`, its
/// record's [`crate::Order`], or the body's own edge order): those edges (each once, in
/// order), then every edge that continues one of them within `angle` radians at a shared
/// vertex, and so on
/// until no more do (the walk: [`crate::tangent`]). An edge does not join when it is not
/// between two faces, when it is smooth (its faces meet within `angle` all along it, a seam
/// among them), when it turns over (convex where the edge it continues is concave, or the
/// reverse), or when it is in `passed_over`. An edge whose smoothness the kernel leaves
/// undecided joins nothing and is named in [`Chain::undecided`]. Every measure is the kernel's
/// (`query::tangent_edge`, `query::edge_turn`). An edge use with no pcurve (a body a boolean
/// left without UV trims) is given the one the kernel builds from the exact geometry first, on
/// the walk's copy of the body. For a blend that is to run on: the edges to blend together.
///
/// # Errors
/// [`Error::Argument`] for no edges, an index past the edges or naming an edge the body does
/// not have, or an angle not finite and strictly between 0 and a right angle; the kernel's
/// refusals (a face with no NURBS form or in power-basis form, a pcurve it cannot build, a
/// pcurve leaving its face's net); [`Error::Cancelled`] when the session's cancel token is
/// cancelled.
pub fn tangent_chain(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    passed_over: &[usize],
    angle: f64,
) -> Result<Chain> {
    tangent_chain_with(
        body,
        order,
        edges,
        passed_over,
        crate::tangent::ChainAngles::one(angle),
    )
}

/// [`tangent_chain`] with its tolerances apart ([`crate::tangent::ChainAngles`]): edges join
/// within `angles.join`, an edge is smooth (and its convexity decided) within `angles.smooth`,
/// and with `angles.stop_where_creases_close` the chain does not run on past a vertex where the
/// crease of two curved faces closes. SolidCraft's fillet picks walk with 2 degrees, half a
/// degree and the stop.
///
/// # Errors
/// As [`tangent_chain`], for either angle.
pub fn tangent_chain_with(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    passed_over: &[usize],
    angles: crate::tangent::ChainAngles,
) -> Result<Chain> {
    let walk = crate::tangent::edge_walk;
    match order {
        Some(order) => {
            let (copy, mapped) = body.copy_with_order(order)?;
            with_body("tangent_chain", &copy, |k, b| {
                walk(k, b, &mapped.edges, edges, passed_over, angles)
            })?
        }
        None => measure_body("tangent_chain", body, |k, b| {
            // the copy keeps the order: an edge's index in it is its index in the body
            let list = b.edge_list().to_vec();
            walk(k, b, &list, edges, passed_over, angles)
        })?,
    }
}

/// [`tangent_chain_with`] from each of `starts`, one chain each, on one copy of the body: for a
/// caller with many chains to follow on one body, where a copy for each would cost the most.
///
/// # Errors
/// As [`tangent_chain_with`], for the first of `starts` that fails.
pub fn tangent_chains_with(
    body: &Body,
    order: &crate::Order,
    starts: &[Vec<usize>],
    passed_over: &[usize],
    angles: crate::tangent::ChainAngles,
) -> Result<Vec<Chain>> {
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("tangent_chain", &copy, |k, b| {
        let mut chains = Vec::with_capacity(starts.len());
        for edges in starts {
            match crate::tangent::edge_walk(k, b, &mapped.edges, edges, passed_over, angles)? {
                Ok(chain) => chains.push(chain),
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(Ok(chains))
    })?
}

/// The edges of `body` at record indices `edges` chamfered `distance` back along the face of
/// record index `along[i]` (one of edge i's two faces) and by `second` on the other, the
/// corners bevelled. A closed manifold body gives one.
///
/// # Errors
/// [`Error::Argument`] for no edges, `along` not one per edge, an index past its list or an
/// edge repeated, a distance not finite, positive and at most [`MAX_SIZE`], or an angle not
/// strictly between 0 and pi; the kernel's refusals ([`Error::Status`] for a face that is not
/// the edge's or faces that make no wedge,
/// [`Error::ChamferAngleTooLarge`] for an angle past the wedge's room); [`Error::TooLarge`],
/// [`Error::NoRoom`] and [`Error::NoEffect`] as for [`blend`]; those of the result contract
/// ([`Contract::Closed`]).
pub fn chamfer_sides(
    body: &Body,
    edges: &[usize],
    along: &[usize],
    distance: f64,
    second: ChamferSecond,
) -> Result<()> {
    chamfer_sides_with(body, edges, along, distance, second, Contract::Closed)
}

/// [`chamfer_sides`] under `contract`: [`Contract::Proved`] proves the body before and the result
/// after, and refuses a result it cannot prove ([`Error::NotSolidBecause`]).
///
/// # Errors
/// As [`chamfer_sides`].
pub fn chamfer_sides_with(
    body: &Body,
    edges: &[usize],
    along: &[usize],
    distance: f64,
    second: ChamferSecond,
    contract: Contract,
) -> Result<()> {
    chamfer_sides_impl(
        body,
        None,
        edges,
        Along::Faces(along),
        distance,
        second,
        contract,
        InTurn::No,
    )
}

/// [`chamfer_sides`] with edge and face indices taken through `order`.
///
/// # Errors
/// As [`chamfer_sides`]; [`Error::Argument`] for an order naming a missing entity.
pub fn chamfer_sides_ordered(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    along: &[usize],
    distance: f64,
    second: ChamferSecond,
) -> Result<()> {
    chamfer_sides_ordered_with(
        body,
        order,
        edges,
        along,
        distance,
        second,
        Contract::Closed,
    )
}

/// [`chamfer_sides_ordered`] under `contract`: [`Contract::Proved`] proves the body before and the result
/// after, and refuses a result it cannot prove ([`Error::NotSolidBecause`]).
///
/// # Errors
/// As [`chamfer_sides_ordered`].
pub fn chamfer_sides_ordered_with(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    along: &[usize],
    distance: f64,
    second: ChamferSecond,
    contract: Contract,
) -> Result<()> {
    chamfer_sides_impl(
        body,
        Some(order),
        edges,
        Along::Faces(along),
        distance,
        second,
        contract,
        InTurn::No,
    )
}

/// [`chamfer_sides`] with the first distance of each edge along the one of its two faces whose
/// outward normal at the middle of the edge faces `facing` most (the kernel's
/// [`solidcore::blend::chamfer_side::faces_along`]; where both face it alike, the face of the
/// edge's blend edge use): a chamfer whose first distance is along the face facing up, say.
/// Along a tangent chain among the edges the side is set once and carried on, so it never
/// changes at a vertex where one edge runs on into the next
/// ([`solidcore::blend::chamfer_side::sides_kept_along_chains`]).
/// `edges` index the body's native edge list.
///
/// # Errors
/// As [`chamfer_sides`]; [`Error::Argument`] for a direction that is not finite or has no
/// length; the kernel's refusal of an edge that is not between two faces.
pub fn chamfer_sides_facing(
    body: &Body,
    edges: &[usize],
    distance: f64,
    second: ChamferSecond,
    facing: [f64; 3],
) -> Result<()> {
    chamfer_sides_facing_with(body, edges, distance, second, facing, Contract::Closed)
}

/// [`chamfer_sides_facing`] under `contract`: [`Contract::Proved`] proves the body before and the result
/// after, and refuses a result it cannot prove ([`Error::NotSolidBecause`]).
///
/// # Errors
/// As [`chamfer_sides_facing`].
pub fn chamfer_sides_facing_with(
    body: &Body,
    edges: &[usize],
    distance: f64,
    second: ChamferSecond,
    facing: [f64; 3],
    contract: Contract,
) -> Result<()> {
    if !facing.iter().all(|x| x.is_finite()) || facing.iter().all(|&x| x == 0.0) {
        return Err(Error::Argument);
    }
    chamfer_sides_impl(
        body,
        None,
        edges,
        Along::Facing(facing),
        distance,
        second,
        contract,
        InTurn::No,
    )
}

/// [`chamfer_sides_facing`] with each edge's own direction: the first distance of edge i along
/// the one of its two faces whose outward normal at the middle of the edge faces `facing[i]`
/// most, kept on one side along each tangent chain as there. A caller that has decided each
/// edge's first face on another body (an earlier one, before other edges were built) names it
/// here by a direction only it faces, such as its own normal.
///
/// # Errors
/// As [`chamfer_sides_facing`]; [`Error::Argument`] for `facing` not one per edge.
pub fn chamfer_sides_facing_each(
    body: &Body,
    edges: &[usize],
    distance: f64,
    second: ChamferSecond,
    facing: &[[f64; 3]],
) -> Result<()> {
    if !facing
        .iter()
        .all(|d| d.iter().all(|x| x.is_finite()) && d.iter().any(|&x| x != 0.0))
    {
        return Err(Error::Argument);
    }
    chamfer_sides_impl(
        body,
        None,
        edges,
        Along::FacingEach(facing),
        distance,
        second,
        Contract::Closed,
        InTurn::No,
    )
}

/// Round the selected edges with a tangent conic between two face setbacks.
/// Each edge's first face is the most upward-facing one, kept on one side
/// through a tangent chain. `flip` swaps the setbacks across those same faces.
///
/// # Errors
/// `Argument` for invalid sizes or picks, or a blend refusal if the rails or
/// section cannot be built.
pub fn fillet_two_distances(
    body: &Body,
    edges: &[usize],
    distances: [f64; 2],
    flip: bool,
) -> Result<()> {
    if edges.is_empty() || !distances.into_iter().all(size_ok) {
        return Err(Error::Argument);
    }
    let [a, b] = distances;
    let sizes = [ChamferSize::Distances(if flip { [b, a] } else { [a, b] })];
    let contract = Contract::Closed;
    or_with_trace_ends_closed(|| {
        ConcaveTrim::run_or_retry(|trim| {
            with_body("fillet_two_distances", body, |k, b| {
                let picked = match each_once(b.edge_list(), edges) {
                    Ok(picked) => picked,
                    Err(e) => return Ok(Err(e)),
                };
                let Some(along) = first_faces(k, b, None, &picked, Along::Facing([0.0, 0.0, 1.0]))?
                else {
                    return Ok(Err(Error::Argument));
                };
                let expect = blend_expect(k, b, contract)?;
                let section = Section::Conic {
                    sizes: &sizes,
                    along: &along,
                };
                let pass = together(&picked, section, Turn::Mitre, &[], &[], contract, trim);
                if let Err(e) = pass_or_refuse(k, b, pass)? {
                    return Ok(Err(e));
                }
                done(k, b, expect, contract)
            })?
        })
    })
}

/// Record edges `edges` of `body`, taken through `order`, rounded by `radius` with sections that
/// meet their faces to contact order `order_of_contact` (2, 3 or 4 for G2, G3 and G4). `fullness`
/// is the section's thumbweight, below 1; `None` takes off at every station the area the ball's
/// circle does.
///
/// An application offers its users no order above G2, by [`blend`] with [`Blend::Curvature`], and
/// is not to offer one by this: it is here so that what reads and writes such rounds, which other
/// systems make, can be tested on them.
///
/// # Errors
/// [`Error::Argument`] for no edge, an index past the edges or given twice, a radius that is not a
/// size, another order, or a fullness not finite or not below 1; the refusals of the kernel's
/// fillet; those of the result contract ([`Contract::Closed`]). The body is then as it was.
pub fn fillet_smooth_ordered(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
    radius: f64,
    order_of_contact: u32,
    fullness: Option<f64>,
) -> Result<()> {
    let fuller = |w: f64| w.is_finite() && w < 1.0;
    if edges.is_empty()
        || !size_ok(radius)
        || !(2..=4).contains(&order_of_contact)
        || !fullness.is_none_or(fuller)
    {
        return Err(Error::Argument);
    }
    let picked = each_once(&order.edges, edges)?;
    let contract = Contract::Closed;
    with_body("fillet_smooth", body, |k, b| {
        let expect = blend_expect(k, b, contract)?;
        // the kernel's blend-curve section, and its equal-area thumbweight by name
        let weight = fullness.unwrap_or(GN_THUMBWEIGHT_EQUAL_AREA);
        fillet_edges(k, b, &picked, radius, 2, order_of_contact, weight)?;
        done(k, b, expect, contract)
    })?
}

/// The face each of `picked` has its first distance along, as `along` names it: by index
/// through `order`'s faces (or `b`'s own face order), or the one of the edge's faces that faces
/// the direction most (the first where both face it alike), kept on one side along each
/// tangent chain the edges make (the kernel's [`sides_kept_along_chains`]). `None` where an
/// index is past its list or names a face `b` does not have.
///
/// # Errors
/// The kernel's, from measuring an edge's faces ([`faces_along`]).
fn first_faces(
    k: &Kernel,
    b: &mut Brep,
    order: Option<&crate::Order>,
    picked: &[EdgeId],
    along: Along<'_>,
) -> solidcore::Result<Option<Vec<FaceId>>> {
    let mut faces = Vec::new();
    match along {
        Along::Faces(along) => {
            let face_order = order.map_or_else(|| b.face_list(), |o| o.faces.as_slice());
            for &f in along {
                match face_order.get(f) {
                    Some(&f) if b.face_list().contains(&f) => faces.push(f),
                    _ => return Ok(None),
                }
            }
        }
        Along::Facing(_) | Along::FacingEach(_) => {
            let mut leans = Vec::new();
            for (i, &e) in picked.iter().enumerate() {
                let [x, y, z] = match along {
                    Along::FacingEach(each) => match each.get(i) {
                        Some(&d) => d,
                        None => return Ok(None),
                    },
                    Along::Facing(d) => d,
                    Along::Faces(_) => return Ok(None),
                };
                leans.push(faces_along(k, b, e, Vec3::new(x, y, z))?);
            }
            // one side along each tangent chain (#24995)
            faces = sides_kept_along_chains(k, b, picked, &leans)?;
        }
    }
    Ok(Some(faces))
}

/// The chain `picked` taken off the seams of closed faces that cut off a piece of it shorter than
/// a chamfer of `size` reaches (or a longer one, by `length`: [`chain_off_short_seam_pieces`]),
/// `b` edited, each edge's first
/// distance along its face in `faces`: each edge left with its place in `picked`, and its first
/// face now. Pieces chamfered along different sides stay apart: joined, one edge runs along one
/// face. `None`, `b` untouched, where no seam was moved, or where a face is not of its edge
/// (refused by the pass, on the body as it is).
///
/// # Errors
/// Those of [`chain_off_short_seam_pieces`]; [`SolidError::Unsupported`] where no face took the
/// place of one a join took out.
#[allow(clippy::type_complexity)]
fn sides_off_short_seam_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    faces: &[FaceId],
    size: ChamferSize,
    length: PieceLength,
) -> solidcore::Result<Option<(Vec<(usize, EdgeId)>, Vec<FaceId>)>> {
    // each edge's face across from the one the chamfer runs along, for a face a seam split's
    // join takes out (#23833)
    let mut across = Vec::new();
    for (&e, &f) in picked.iter().zip(faces) {
        let on = edge::faces(b, e, None)?;
        if !on.contains(&f) {
            return Ok(None);
        }
        across.push(on.into_iter().find(|&x| x != f));
    }
    let reach = size.right_wedge_reach();
    let Some(kept) =
        chain_off_short_seam_pieces(k, b, picked, std::slice::from_ref(&reach), faces, length)?
    else {
        return Ok(None);
    };
    let mut along = Vec::new();
    for &(i, e) in &kept {
        let mut first = faces.get(i).copied().filter(|&f| b.face(f).is_ok());
        if first.is_none() {
            // the face joined across the seam took its place on the edge
            let other = across.get(i).copied().flatten();
            first = edge::faces(b, e, None)?
                .into_iter()
                .find(|&x| Some(x) != other);
        }
        let Some(first) = first else {
            return Err(SolidError::Unsupported {
                operation: "chamfer_sides",
                reason: "no face took the place of one a seam's join took out",
            });
        };
        along.push(first);
    }
    Ok(Some((kept, along)))
}

/// The face each edge's first distance is along.
#[derive(Clone, Copy)]
enum Along<'a> {
    /// By index, one per edge.
    Faces(&'a [usize]),
    /// The one of each edge's faces that faces the direction most.
    Facing([f64; 3]),
    /// As [`Along::Facing`], each edge by its own direction, one per edge.
    FacingEach(&'a [[f64; 3]]),
}

/// [`chamfer_sides`]' work, `in_turn` saying whether it builds a turn of
/// [`sides_turned_over_in_turns`]; refused, built once more as [`or_with_swept_walls`] does.
#[allow(clippy::too_many_arguments)]
fn chamfer_sides_impl(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    along: Along<'_>,
    distance: f64,
    second: ChamferSecond,
    contract: Contract,
    in_turn: InTurn,
) -> Result<()> {
    let build = |body: &Body, order: Option<&crate::Order>, distance| {
        let turns = TurnsNoted::from_here();
        let made = or_with_trace_ends_closed(|| {
            chamfer_sides_tried(
                body, order, edges, along, distance, second, contract, in_turn,
            )
        });
        turns.or_refused_as_its_turns(made)
    };
    match build(body, order, distance) {
        Err(e @ Error::TooLarge { .. })
            if in_turn == InTurn::No
                && matches!(second, ChamferSecond::Angle(_))
                && !estimated_sizes() =>
        {
            let note = crate::session::note();
            let failed = crate::session::failed_so_far();
            let refused = with_estimated_sizes(|| {
                not_noting_narrow_rims(|| narrow_angle_fit(body, order, edges, distance, e, build))
            })?;
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
        made => made,
    }
}

/// [`chamfer_sides_impl`], in the try its traces end by.
#[allow(clippy::too_many_arguments)]
fn chamfer_sides_tried(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    along: Along<'_>,
    distance: f64,
    second: ChamferSecond,
    contract: Contract,
    in_turn: InTurn,
) -> Result<()> {
    let equal = matches!(second, ChamferSecond::Distance(d) if d == distance);
    let executives = |body: &Body, order: Option<&crate::Order>| {
        or_refused_at_the_wall(|| {
            chamfer_sides_by_executives(
                body, order, edges, along, distance, second, contract, in_turn,
            )
        })
    };
    // (not upstream) beside a round face, at the size asked wherever it fits
    let sized = in_turn == InTurn::No && sides_ok(edges, along, distance, second);
    let run_plain = |body: &Body, order: Option<&crate::Order>| {
        if sized {
            let asked = sized_cut::Asked {
                body,
                order,
                edges,
                along,
                size: side_size(distance, second),
                contract,
            };
            match sized_cut::at_the_size_asked(asked, executives) {
                Err(refused) => Err(sized_cut::why_refused(asked, refused)?),
                made => made,
            }
        } else {
            executives(body, order)
        }
    };
    let made = if sized {
        let opts = BlendOptions {
            contract,
            ..BlendOptions::default()
        };
        match band_features::chamfer_sides_over(
            body,
            order,
            edges,
            side_size(distance, second),
            opts,
            |copy, copy_order| run_plain(copy, Some(copy_order)),
        ) {
            Ok(Some(())) => Ok(()),
            Err(e) => Err(e),
            Ok(None) => run_plain(body, order),
        }
    } else {
        run_plain(body, order)
    };
    match made {
        Err(refused) if equal && in_turn == InTurn::No => {
            let each = vec![distance; edges.len()];
            cut_where_refused(body, order, edges, &each, contract, None, true, refused).map(|_| ())
        }
        made => made,
    }
}

/// (not upstream) An equal chamfer of `edges` (distances `each`) that everything else has `refused`,
/// between flat faces whose ends are flat: the half-space it takes, cut as its prism
/// ([`RunOutPlan::ChamferCut`]), and the faces made. Tried last, so nothing built otherwise
/// changes, and only for want of room or a blend that failed to build: invalid input (a face
/// picked that is not its edge's) stands, as the cut is not told the faces picked and would build
/// past the mistake. Chamfers that meet at a vertex are cut only where their corner is `mitred`, which
/// is what the cuts leave of it, and where the blend failed to build: a refusal for want of room
/// names what does fit, and stands.
///
/// A chamfer refused because it breaks through a wall is cut between its edge's ends instead
/// ([`RunOutPlan::ChamferThroughWalls`]), unless the caller keeps hollows closed
/// ([`with_voids_kept`]).
///
/// A chamfer in an inside corner takes no half-space: it is filled between its edge's ends
/// ([`RunOutPlan::ChamferFill`]).
///
/// # Errors
/// `refused`, with what was noted of it, where the cut is not made; a cancel, a spent budget or a
/// change of the body meanwhile as it comes.
#[allow(clippy::too_many_arguments)]
fn cut_where_refused(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    contract: Contract,
    judge: Option<FinishJudge>,
    mitred: bool,
    refused: Error,
) -> Result<Vec<usize>> {
    let tried = match &refused {
        Error::BlendFailed { class, .. } => *class != solidcore::error::ErrorKind::InvalidInput,
        Error::TooLarge { .. } => true,
        refused => refused.is_no_room(),
    };
    if !tried {
        return Err(refused);
    }
    // (a failure that was only given a size, #10843, is a blend that failed to build)
    let failed =
        matches!(refused, Error::BlendFailed { .. }) || refused.is_a_failure_given_a_size();
    let meeting = mitred && failed;
    let through_a_wall = matches!(
        refused,
        Error::TooLarge {
            why: Some(RoomReason::BreaksThrough),
            ..
        }
    ) && !past_voids::voids_kept();
    // no part whose chamfer breaks through a wall is convex round it, as the plane's cut asks
    let mut ways = if through_a_wall {
        vec![(
            "ops.blend.chamfer_through_walls",
            RunOutPlan::ChamferThroughWalls,
        )]
    } else {
        vec![
            ("ops.blend.chamfer_cut", RunOutPlan::ChamferCut { meeting }),
            ("ops.blend.chamfer_fill", RunOutPlan::ChamferFill),
        ]
    };
    if meeting && edges.len() > 1 {
        ways.push((
            "ops.blend.chamfer_cut_past_sides",
            RunOutPlan::ChamferCutPastSides { slight: false },
        ));
    }
    let note = crate::session::note();
    let code = crate::session::code_now();
    for (name, which) in ways {
        match crate::attempts::run_opt(name, || {
            blend_running_out(
                body,
                order,
                Blend::Chamfer,
                edges,
                each,
                contract,
                judge,
                which,
            )
        }) {
            Ok(Some(blend)) => return Ok(blend.made),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            Ok(None) | Err(_) => {}
        }
    }
    crate::session::note_back(note);
    crate::session::code_back(code);
    Err(refused)
}

/// [`chamfer_sides_impl`] as the executives build it, built once more as [`or_with_swept_walls`]
/// does where it is refused.
#[allow(clippy::too_many_arguments)]
fn chamfer_sides_by_executives(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    along: Along<'_>,
    distance: f64,
    second: ChamferSecond,
    contract: Contract,
    in_turn: InTurn,
) -> Result<()> {
    or_with_swept_walls(body, order, edges, || {
        chamfer_sides_impl_in(
            body, order, edges, along, distance, second, contract, in_turn,
        )
    })
}

/// [`chamfer_sides_by_executives`] built once: [`chamfer_sides_once`], outside a turn held or with
/// one offset ([`held_or_one_offset`]), each of those tried first where it is by an angle
/// ([`tried_first`]).
#[allow(clippy::too_many_arguments)]
fn chamfer_sides_impl_in(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    along: Along<'_>,
    distance: f64,
    second: ChamferSecond,
    contract: Contract,
    in_turn: InTurn,
) -> Result<()> {
    let once = |trial: Option<&Trial>| {
        or_with_seams_left(body, || {
            chamfer_sides_once(
                body, order, edges, along, distance, second, contract, in_turn, trial,
            )
        })
    };
    // by an angle the attempt is a trial first; the step round the rim takes distances alone and
    // gives nothing for an angle
    let attempt = || match second {
        ChamferSecond::Angle(_) => tried_first(body, once),
        ChamferSecond::Distance(_) => once(None),
    };
    match in_turn {
        InTurn::No => held_or_one_offset(
            Blend::Chamfer,
            body,
            true,
            |_| Ok(false),
            attempt,
            || {
                let sizes = apex_cone::Sizes::Sides {
                    along,
                    distance,
                    second,
                };
                let made =
                    rim_round::chamfer_round_the_rim(body, order, edges, sizes, contract, None)?;
                Ok(made.map(|_| ()))
            },
        ),
        InTurn::Yes => once(None),
    }
}

/// A try of a chamfer whose bands held at every station by an angle are sampled, not proved
/// (`Kernel::trying_size`): one with such a band builds to its end and is not kept.
#[derive(Default)]
struct Trial {
    /// Whether such a chamfer built.
    built: std::cell::Cell<bool>,
}

/// `once`, a chamfer by an angle, as a [`Trial`], and where that built a band held at every
/// station by the angle, `once` again with the bands proved, which is the one kept. The proof of
/// one band can take a minute and passes where a later step then refuses the chamfer; sampled,
/// the chamfer comes to that step in under a second (solidcraft#20162). A chamfer without such a
/// band is the same either way: the trial's is kept, built once. Where the caller only tries sizes
/// ([`crate::session::trying_sizes`]) nothing is proved, and `once` is all there is.
fn tried_first(body: &Body, once: impl Fn(Option<&Trial>) -> Result<()>) -> Result<()> {
    if crate::session::tries_sizes() {
        return once(None);
    }
    let edits = body.edits_now();
    let trial = Trial::default();
    once(Some(&trial))?;
    if trial.built.get() {
        return crate::body::expecting_unchanged(body, edits, || once(None));
    }
    Ok(())
}

/// COMPROMISE (T-7073): `attempt`, and where it failed after chamfering an open chain, a creased
/// closed rim or a single edge station by station (its setback held at every station where its
/// wedge varies), `attempt` again with those chamfered with one offset for the chain, as before T-7073,
/// whose answer (its result or its refusal, word for word) is then the blend's. The station solve
/// does not yet trace every chain main builds: a chain whose end is trimmed by a side face over
/// a cove (`fillets/23831-chamfer-chain-folds-onto-a-step-over-a-cove`), or whose trace loops
/// past its limit as the radius varies (`fillets/chamfer-slot-back-wall-across-a-rounded-groove-0-4`),
/// or a closed rim whose walls meet in creases, where its bands do not close up (the foot of a
/// loft from a circle to a polygon, solidcraft#38005).
/// There the chamfer keeps main's offset, its setback varying with the wedge, rather than being
/// refused. A cancellation, a fuel limit or a body changed meanwhile ends it at once.
///
/// Before that, `attempt` runs once more with the seams cleared ([`with_seams_cleared`]): a
/// cylinder's seam is only its parameterisation, and one that splits the chain or lies under its
/// end must not cost the chamfer its setback (solidcraft#38020). Where no such seam was met
/// ([`watching_seams_to_clear`]) that run is left out, as it would only be refused again after
/// the same proofs (solidcraft#41144). Where that is refused too,
/// `round_the_rim`: where the chamfer's two ends run into each other, no blend that ends on them
/// holds its size, and the chamfer goes on round ([`rim_round`], solidcraft#38749). Where that
/// gives nothing or fails, `attempt` runs with each ball's trace ended at the edge's end
/// (`with_traces_ending_at_the_edge`, solidcraft#41907): one that ran on past it into a cylinder's
/// axis must not cost the chamfer its setback either, nor must an end found on the other edge the
/// two faces meet along. Then so with the seams cleared, where one was met. Where neither happened
/// in the runs before ([`watching_traces_past_the_edge`]) these are left out, as they would only be
/// refused again. They are left out too for a size only tried to see what fits
/// ([`with_estimated_sizes`]): two runs more for each size would make a refusal wait for its answer,
/// and a size named is still one that builds. And they are left out where this is not `first_asked`:
/// the same chamfer asked again after a refusal, to be cut off by an open run of walls
/// ([`BlendOptions::square_wall_runs`]), at which they were refused before. Then once
/// with the corners solved from their own stations ([`with_corner_stations`], solidcraft#39098): the
/// foot of a leaning loft closes that way whichever edge comes first. A chamfer that built only
/// with one offset can so keep its setback; what the runs before build is built as it was. It is
/// left out for a size only tried and where this is not `first_asked`, as those before it, but not
/// where no trace was led astray: a corner is no trace. It is refused where it ends on another edge
/// that the same two faces meet along. Where they are refused,
/// the rest goes as if none of these had run. [`with_rim_chamfers`] leaves out `round_the_rim` or
/// all the others.
///
/// These two come first where `attempt` itself, or with the seams cleared, builds a chamfer that
/// ends on that other edge: its mirror image there, of which only the cut-off strip can be left.
/// Refused, they leave it standing, and are not run again. For a size only tried to see what fits it
/// stands at once: the size named builds, and asked for itself it is built as here.
///
/// Refused in all of these beside a ball whose poles can lie farther off, all of them run once
/// more on the ball placed so ([`or_with_poles_off`], `builds` its question). Another `kind` of
/// blend has none of them, and [`blend_impl_in`] places the ball for it.
///
/// [`with_corner_stations`]: solidcore::blend::fillet_executive::session::with_corner_stations
/// [`watching_traces_past_the_edge`]: solidcore::blend::fillet_executive::session::watching_traces_past_the_edge
fn held_or_one_offset<T>(
    kind: Blend,
    body: &Body,
    first_asked: bool,
    builds: impl Fn(f64) -> Result<bool>,
    attempt: impl Fn() -> Result<T>,
    round_the_rim: impl Fn() -> Result<Option<T>>,
) -> Result<T> {
    if kind != Blend::Chamfer {
        return held_or_one_offset_as_placed(body, first_asked, attempt, round_the_rim);
    }
    or_with_poles_off(&SecondRun::Body(body, body.edits_now()), builds, || {
        held_or_one_offset_as_placed(body, first_asked, &attempt, &round_the_rim)
    })
}

/// [`held_or_one_offset`] with the balls beside the rim as they are placed.
fn held_or_one_offset_as_placed<T>(
    body: &Body,
    first_asked: bool,
    attempt: impl Fn() -> Result<T>,
    round_the_rim: impl Fn() -> Result<Option<T>>,
) -> Result<T> {
    use solidcore::blend::fillet_executive::session::{
        chains_by_own_sections, noting_narrow_rims, open_chains_held_stationwise,
        watching_traces_past_the_edge, with_corner_stations, with_open_chains_one_offset,
        with_traces_ending_at_the_edge, without_own_sections,
    };
    // a refused attempt's narrow widths are not the result's: each attempt keeps its own only
    // where it builds
    let attempt = || noting_narrow_rims(&attempt);
    // the body as the attempt finds it: a failed attempt leaves it so, and the retry keeps a
    // result only on the body still so (another call may change it between the two, and the
    // picks are indices into its lists)
    let edits = body.edits_now();
    // A chain whose edges each keep their own section's offsets, refused, is built as before
    // (solidcraft#41158): what built then is not refused.
    let attempt = || {
        let own = chains_by_own_sections();
        let note = crate::session::note();
        let code = crate::session::code_now();
        match attempt() {
            Err(e)
                if chains_by_own_sections() != own
                    && !matches!(
                        e,
                        Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
                    ) =>
            {
                crate::session::note_back(note);
                crate::session::code_back(code);
                crate::body::expecting_unchanged(body, edits, || without_own_sections(attempt))
            }
            made => made,
        }
    };
    let before = open_chains_held_stationwise();
    let again =
        || crate::body::expecting_unchanged(body, edits, || with_open_chains_one_offset(attempt));
    let rim_chamfers = rim_chamfers();
    if matches!(rim_chamfers, RimChamfers::Only | RimChamfers::Asked) {
        return round_the_rim()?.ok_or(Error::Unsupported("no chamfer round the whole rim"));
    }
    // (solidcraft#41907) the setback held, with each trace ended at the edge's end; then so with the
    // seams cleared, where one was met: `seams` says so of a run before. `None` where refused, and
    // where they were run already
    let cleared = || with_seams_cleared(attempt);
    let ended_run = std::cell::Cell::new(false);
    let ended = |mut seams: bool| -> Result<Option<T>> {
        if ended_run.replace(true) {
            return Ok(None);
        }
        let note = crate::session::note();
        let code = crate::session::code_now();
        let held: [&dyn Fn() -> Result<T>; 2] = [&attempt, &cleared];
        for (held, clears) in held.into_iter().zip([false, true]) {
            if clears && !seams {
                break;
            }
            let (made, met) = watching_seams_to_clear(|| {
                crate::attempts::run("ops.blend.chamfer_traces_ending_at_the_edge", || {
                    crate::body::expecting_unchanged(body, edits, || {
                        crate::body::keeping_ends_elsewhere(|| with_traces_ending_at_the_edge(held))
                    })
                })
            });
            seams |= met;
            match made {
                Ok(built) => return Ok(Some(built)),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e);
                }
                Err(_) => {
                    crate::session::note_back(note);
                    crate::session::code_back(code);
                }
            }
        }
        Ok(None)
    };
    // `attempt` as it is, but where what it builds ends on another edge that the same two faces
    // meet along (the mirror image of the edge's own end), the attempt that ends on the edge's own
    // comes first. Where that is refused, what `attempt` builds stands; and at once for a size only
    // tried to see what fits: up to three builds more for each would make a refusal wait
    let own_ends_first = |attempt: &dyn Fn() -> Result<T>| -> Result<T> {
        if estimated_sizes() || ended_run.get() {
            return attempt();
        }
        let note = crate::session::note();
        let code = crate::session::code_now();
        let ((made, elsewhere), seams) =
            watching_seams_to_clear(|| crate::body::refusing_ends_elsewhere(body, edits, attempt));
        if !elsewhere
            || matches!(
                made,
                Ok(_) | Err(Error::Cancelled | Error::OutOfFuel { .. })
            )
        {
            return made;
        }
        crate::session::note_back(note);
        crate::session::code_back(code);
        if let Some(built) = ended(seams)? {
            return Ok(built);
        }
        crate::body::expecting_unchanged(body, edits, || {
            crate::body::keeping_ends_elsewhere(attempt)
        })
    };
    let ((first, seam_to_clear), mut past_the_edge) =
        watching_traces_past_the_edge(|| watching_seams_to_clear(|| own_ends_first(&attempt)));
    let refused = match first {
        Ok(built) => return Ok(built),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e);
        }
        Err(e) if open_chains_held_stationwise() == before => return Err(e),
        Err(e) => e,
    };
    if seam_to_clear {
        let (cleared, past) = watching_traces_past_the_edge(|| {
            crate::body::expecting_unchanged(body, edits, || own_ends_first(&cleared))
        });
        past_the_edge |= past;
        match cleared {
            Ok(built) => return Ok(built),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            Err(_) => {}
        }
    }
    let note = crate::session::note();
    let code = crate::session::code_now();
    match crate::attempts::run_opt("ops.blend.chamfer_round_the_rim", || {
        if rim_chamfers == RimChamfers::Never {
            return Ok(None);
        }
        crate::body::expecting_unchanged(body, edits, || noting_narrow_rims(&round_the_rim))
    }) {
        Ok(Some(round)) => return Ok(round),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e);
        }
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::code_back(code);
        }
    }
    // (solidcraft#41907) ended at the edge's end
    if past_the_edge && first_asked && !estimated_sizes() {
        if let Some(built) = ended(seam_to_clear)? {
            return Ok(built);
        }
    }
    // (solidcraft#39098) the setback held, with the corners solved from their own stations. One that
    // ends on another edge the same two faces meet along is refused: `again` is asked as before
    if first_asked && !estimated_sizes() {
        let (made, elsewhere) = crate::body::refusing_ends_elsewhere(body, edits, || {
            crate::attempts::run("ops.blend.chamfer_corner_stations", || {
                crate::body::expecting_unchanged(body, edits, || with_corner_stations(attempt))
            })
        });
        match made {
            Ok(built) => return Ok(built),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(e @ Error::ChangedMeanwhile) if !elsewhere => return Err(e),
            Err(_) => {
                crate::session::note_back(note);
                crate::session::code_back(code);
            }
        }
    }
    match refused {
        // a refusal as too large for its faces (the room checks of a chamfer held at every
        // station: its band's room, its ends' side edges) stands only where main's one offset
        // is refused too: a size main builds is never refused here. Then the held chamfer's
        // refusal, naming its own fit, is the answer. So for an angle past the other face
        // somewhere along a round
        Error::TooLarge { .. } | Error::ChamferAngleTooLarge { .. } => match again() {
            Ok(built) => Ok(built),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                Err(e)
            }
            Err(_) => Err(refused),
        },
        _ => again(),
    }
}

/// The kernel's size of a chamfer of `distance` along its first face and `second`.
fn side_size(distance: f64, second: ChamferSecond) -> ChamferSize {
    match second {
        ChamferSecond::Distance(d) => ChamferSize::Distances([distance, d]),
        ChamferSecond::Angle(angle) => ChamferSize::DistanceAngle { distance, angle },
    }
}

/// Whether a chamfer of `edges` by `distance` along `along` and by `second` is one: an edge at
/// least, a face or direction for each, sizes that are sizes and an angle between 0 and 180 degrees.
fn sides_ok(edges: &[usize], along: Along<'_>, distance: f64, second: ChamferSecond) -> bool {
    let second_ok = match second {
        ChamferSecond::Angle(a) => a.is_finite() && a > 0.0 && a < std::f64::consts::PI,
        ChamferSecond::Distance(d) => size_ok(d),
    };
    let along_ok = match along {
        Along::Faces(faces) => faces.len() == edges.len(),
        Along::FacingEach(facing) => facing.len() == edges.len(),
        Along::Facing(_) => true,
    };
    !edges.is_empty() && along_ok && size_ok(distance) && second_ok
}

/// [`chamfer_sides_impl`]'s one attempt, or a `trial` of it.
#[allow(clippy::too_many_arguments)]
fn chamfer_sides_once(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    along: Along<'_>,
    distance: f64,
    second: ChamferSecond,
    contract: Contract,
    in_turn: InTurn,
    trial: Option<&Trial>,
) -> Result<()> {
    if !sides_ok(edges, along, distance, second) {
        return Err(Error::Argument);
    }
    // (#24691) convex and concave edges that meet tangentially, folding back: in two turns, as
    // the chamfers of one distance
    if in_turn == InTurn::No
        && crate::attempts::run("ops.chamfer_sides.turned_over_in_turns", || {
            sides_turned_over_in_turns(body, order, edges, along, (distance, second, contract))
        })?
    {
        return Ok(());
    }
    // (not upstream) a chamfer of a ball's flat face's whole rim by that face's radius along
    // it, which takes the face to a point: the cut by its cone with its apex at the face's
    // centre, which the executives refuse ([`apex_cone::chamfer_to_apex`])
    if apex_cone::chamfer_to_apex(
        body,
        order,
        edges,
        apex_cone::Sizes::Sides {
            along,
            distance,
            second,
        },
        contract,
        None,
    )?
    .is_some()
    {
        return Ok(());
    }
    // (not upstream) a chamfer of the rim where a bore meets a ball that runs down the bore its
    // whole length, which takes the bore whole: the cut by its cone from the bore's far rim to
    // its foot on the ball, which the executives refuse ([`bore_cone::chamfer_through_bore`])
    // any other failure of it leaves the chamfer to the executives, as on main (the body
    // untouched); a cancel, a spent budget or a change meanwhile stands
    match crate::attempts::run_opt("ops.chamfer_sides.through_bore", || {
        bore_cone::chamfer_through_bore(
            body,
            order,
            edges,
            bore_cone::Sizes::Sides {
                along,
                distance,
                second,
            },
            contract,
        )
    }) {
        Ok(Some(_)) => return Ok(()),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e);
        }
        Ok(None) | Err(_) => {}
    }
    let size = side_size(distance, second);
    let sized = (distance, second, size);
    let run =
        |length| chamfer_sides_session(body, order, edges, along, sized, contract, length, trial);
    let reaches = vec![size.right_wedge_reach(); edges.len()];
    let refused = match run(PieceLength::Short) {
        // once more with the edge whole, as in [`blend_session`] (solidcraft#32172)
        Err(
            e @ Error::TooLarge {
                why:
                    Some(
                        RoomReason::RailLeavesFace
                        | RoomReason::PastFacesNotBuilt
                        | RoomReason::PastFacesCornerNotBuilt
                        | RoomReason::PastFacesEndNotBuilt,
                    ),
                ..
            },
        ) if split_by_seams(body, order, edges, &reaches)? => e,
        made => return made,
    };
    match run(PieceLength::AnyConcave) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(e) => Err(larger_fit(refused, e)),
        made => made,
    }
}

/// Verify the distance as printed, on a copy, with all the same attempts as the request.
/// Keep the original reason even if another check limits the distance on the copy.
fn narrow_angle_fit(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    asked: f64,
    mut refused: Error,
    build: impl Fn(&Body, Option<&crate::Order>, f64) -> Result<()>,
) -> Result<Error> {
    let Error::TooLarge {
        size,
        kind: FitKind::Distance,
        builds: false,
        below,
        ..
    } = &mut refused
    else {
        return Ok(refused);
    };
    let copy = || match order {
        Some(o) => body.copy_with_order(o).map(|(c, m)| (c, Some(m))),
        None => body.copy().map(|c| (c, None)),
    };
    let try_size = |distance: f64| {
        let Ok(fit) = format!("{distance:.6}").parse::<f64>() else {
            return Err(Error::NoRoom);
        };
        if !size_ok(fit) || fit >= asked || reads_alike(fit, asked) {
            return Err(Error::NoRoom);
        }
        let (probe, mapped) = copy()?;
        build(&probe, mapped.as_ref(), fit)?;
        Ok(fit)
    };
    let mut estimate = *size;
    *size = 0.0;
    *below = None;
    for _ in 0..3 {
        if !size_ok(estimate) {
            break;
        }
        match try_size(estimate) {
            Ok(fit) => {
                *size = fit;
                break;
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            Err(Error::TooLarge {
                size: next,
                kind: FitKind::Distance,
                ..
            }) if next < estimate && !reads_alike(next, estimate) => estimate = next,
            Err(_) => break,
        }
    }

    // On a convex straight edge beside a cylinder, the cut can build beyond the
    // executives' offset limit. On a concave one keep a verified section limit,
    // but if none built, look for the last distance the executives can make.
    if let &[index] = edges {
        let (probe, mapped) = copy()?;
        let search = with_body("chamfer_angle_fit", &probe, |k, b| {
            let list = mapped
                .as_ref()
                .map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
            let Some(&e) = list.get(index) else {
                return Ok(false);
            };
            let Some(curve) = edge::curve(b, e)? else {
                return Ok(false);
            };
            Ok(solidcore::blend::run_out::beside_a_round_face(b, e)?
                && curve.is_linear(k, edge::tolerance(b, e)?, false)?.linear
                && (*size == 0.0 || !is_concave_edge(k, b, e)?))
        })?;
        if search {
            let hint = (*size > 0.0).then_some(*size);
            let tried = largest_that_fits(asked, hint, FIT_CANDIDATES, try_size, |e| match e {
                Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile => {
                    FitRefusal::Stop
                }
                _ => FitRefusal::Failed,
            })?;
            if let Some((_, fit)) = tried.found {
                *size = size.max(fit);
            }
        }
    }
    Ok(refused)
}

/// [`chamfer_sides_impl`]'s kernel session on `body`, the pieces of `length` taken off the seams
/// that split the chain. As a `trial`, one that builds with a band held at every station by an
/// angle is noted there and `body` left as it was.
#[allow(clippy::too_many_arguments)]
fn chamfer_sides_session(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    along: Along<'_>,
    (distance, second, size): (f64, ChamferSecond, ChamferSize),
    contract: Contract,
    length: PieceLength,
    trial: Option<&Trial>,
) -> Result<()> {
    use solidcore::blend::fillet_executive::session::open_chains_held_stationwise;
    ConcaveTrim::run_or_retry(|trim| {
        let made = with_body("chamfer_sides", body, |k, b| {
            k.trying_size |= trial.is_some();
            let held_before = open_chains_held_stationwise();
            let held = held_chamfers();
            let edge_order = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
            let picked = match each_once(edge_order, edges) {
                Ok(p) => p,
                Err(e) => return Ok(Err(e)),
            };
            if picked.iter().any(|e| !b.edge_list().contains(e)) {
                return Ok(Err(Error::Argument));
            }
            let Some(faces) = first_faces(k, b, order, &picked, along)? else {
                return Ok(Err(Error::Argument));
            };
            let expect = blend_expect(k, b, contract)?;
            // a piece of the chain a closed face's seam cuts off shorter than the chamfer reaches:
            // the seam moved off the chain first, the pieces joined (#19691)
            let (picked, faces) =
                match sides_off_short_seam_pieces(k, b, &picked, &faces, size, length)? {
                    Some((kept, faces)) => (kept.into_iter().map(|(_, e)| e).collect(), faces),
                    None => (picked, faces),
                };
            // (a body that can't be copied is chamfered without that check)
            let asked = b.clone_standing_for_self().ok();
            let p = Pass {
                edges: &picked,
                section: Section::Chamfer {
                    sizes: std::slice::from_ref(&size),
                    along: &faces,
                },
                laws: Vec::new(),
                setbacks: &[],
                earlier: &[],
                patches: false,
                overflow: None,
                // a swept turn is a round's: these are chamfers
                turn: Turn::Mitre,
                edge_turns: &[],
                chamfer_corner: ChamferCorner::Mitre,
                roll_over: RollOverStep::No,
                contract,
                trim,
                seam_split: false,
                point_rides: &[],
            };
            if let Err(e) = pass_or_refuse(k, b, p)? {
                // A fixed angle scales both setbacks with the first distance. Explicit
                // two-distance input keeps its common scale, since neither distance is primary.
                let e = match (second, e) {
                    (
                        ChamferSecond::Angle(_),
                        Error::TooLarge {
                            size,
                            kind: FitKind::Scale,
                            at,
                            face,
                            why,
                            builds,
                            // (the scale's bound, not the distance's: not carried)
                            below: _,
                        },
                    ) => Error::TooLarge {
                        size: solidcore::prism::transform::scale_value(distance, size),
                        kind: FitKind::Distance,
                        at,
                        face,
                        why,
                        builds,
                        below: None,
                    },
                    (_, e) => e,
                };
                return Ok(Err(e));
            }
            let made = done(k, b, expect, contract)?;
            // (not upstream, solidcraft#43332) refused, so the body is put back
            if let (Some(asked), Ok(())) = (&asked, &made) {
                let (most, by_angle) = match second {
                    ChamferSecond::Distance(other) => (distance.max(other), None),
                    ChamferSecond::Angle(angle) => (distance, Some((faces.as_slice(), angle))),
                };
                let sizes = vec![most; picked.len()];
                let held = held_chamfers() != held;
                if keeps_the_strip(k, (asked, &*b), &picked, &sizes, by_angle, held)? {
                    return Ok(Err(strip_kept()));
                }
            }
            if let (Some(trial), Ok(())) = (trial, &made) {
                if open_chains_held_stationwise() != held_before {
                    trial.built.set(true);
                    // refused, so the body is put back
                    return Ok(Err(Error::Refused {
                        operation: "chamfer_sides",
                        reason: "only tried",
                    }));
                }
            }
            Ok(made)
        });
        // only tried: it builds
        if trial.is_some_and(|t| t.built.get()) {
            return Ok(());
        }
        made?
    })
}

/// A radius law's data checked: a clamped B-spline of `degree` 1 to 3 from 0 to 1, 2 to
/// [`MAX_LAW_RADII`] control radii, each finite, at least 0 and at most [`MAX_SIZE`].
fn law_ok(degree: usize, knots: &[f64], radii: &[f64]) -> bool {
    let n = radii.len();
    if !(1..=3).contains(&degree)
        || !(2..=MAX_LAW_RADII).contains(&n)
        || n <= degree
        || knots.len() != n + degree + 1
    {
        return false;
    }
    if !knots.iter().chain(radii).all(|x| x.is_finite()) {
        return false;
    }
    for (i, &u) in knots.iter().enumerate() {
        let (low_end, high_end) = (i <= degree, i >= n);
        let descends = i > 0 && knots.get(i - 1).is_some_and(|&p| u < p);
        if (low_end && u != 0.0) || (high_end && u != 1.0) || descends {
            return false;
        }
    }
    radii.iter().all(|&r| (0.0..=MAX_SIZE).contains(&r))
}

/// Whether the law's radius is zero somewhere inside (0, 1): a span all of whose control
/// radii are zero, or a knot repeated so that the radius there is a zero control radius.
fn law_pinches(degree: usize, knots: &[f64], radii: &[f64]) -> bool {
    let n = radii.len();
    let all_zero = |from: usize, to: usize| -> bool {
        from <= to && (from..=to).all(|j| radii.get(j).is_none_or(|&r| r == 0.0))
    };
    let kn = |i: usize| knots.get(i).copied().unwrap_or(f64::NAN);
    let n_knots = knots.len();
    let mut i = degree;
    while i + 1 < n_knots && i < n {
        if kn(i) < kn(i + 1) && all_zero(i.saturating_sub(degree), i) {
            return true;
        }
        i += 1;
    }
    let mut s = degree + 1;
    while s < n {
        let mut m = 1;
        while s + m < n && kn(s + m) == kn(s) {
            m += 1;
        }
        // s > degree >= 1: s - 1 cannot underflow
        if all_zero((s + m).saturating_sub(1 + degree), s - 1) {
            return true;
        }
        s += m;
    }
    false
}

/// The edge of `body` at native edge-list index `edge` rounded with the radius law of `degree`, `knots`
/// and control radii `radii` (a clamped B-spline from 0 to 1), running from the edge's end at
/// its vertex of native vertex-list index `start`. The law's 0 to 1 runs along the edge's arc
/// length, whatever the edge curve's parametrisation: a law of degree 1 is linear in the
/// distance along the edge. A closed manifold body gives one. A law with a corner gives the
/// union of its balls, the round's faces split there (the kernel's law corners).
///
/// # Errors
/// [`Error::Argument`] for a law that is no clamped B-spline of degree 1 to 3 from 0 to 1 with
/// 2 to [`MAX_LAW_RADII`] radii each in [0, [`MAX_SIZE`]], an index past its list, or a
/// `start` that is not a vertex of the edge; [`Error::Unsupported`] for a law whose radius is
/// zero inside the edge, and for a law that ends at another radius than it starts at on a
/// closed edge, by more than the body's intersection tolerance (its two ends one vertex,
/// where the round would need both radii; the kernel's `law_ends_apart`);
/// [`Error::LawCornerWhereItCloses`], the failure kept as its cause, in place of a generic
/// failure to build, [`Error::BlendFailed`] or a result that is not a solid, on a closed edge
/// whose law has a corner where the edge closes (the kernel's `law_corner_where_it_closes`,
/// #24765), where the round does not build with the rim's vertex moved off the corner either (the
/// kernel's `closed_rim`, for a circular rim and a law with a corner inside the edge too, #29647);
/// [`Error::NoRoom`] for a law whose balls fold over one another; the refusals of [`blend`];
/// those of the result contract ([`Contract::Closed`]).
pub fn fillet_variable(
    body: &Body,
    edge: usize,
    start: usize,
    degree: usize,
    knots: &[f64],
    radii: &[f64],
) -> Result<()> {
    fillet_variable_with(body, edge, start, degree, knots, radii, Contract::Closed)
}

/// [`fillet_variable`] under `contract`: [`Contract::Proved`] proves the body before and the result
/// after, and refuses a result it cannot prove ([`Error::NotSolidBecause`]).
///
/// # Errors
/// As [`fillet_variable`].
pub fn fillet_variable_with(
    body: &Body,
    edge: usize,
    start: usize,
    degree: usize,
    knots: &[f64],
    radii: &[f64],
    contract: Contract,
) -> Result<()> {
    fillet_variable_impl(
        body,
        None,
        edge,
        VariableStart::Vertex(start),
        degree,
        knots,
        radii,
        contract,
        RoundSection::RollingBall,
    )
}

/// Record edge `edge` of `body`, taken through `order`, rounded with the radius law of
/// [`fillet_variable`], starting at the edge curve's end nearest `start`.
///
/// Distances are measured by the kernel at the edge's parameter-interval ends. A tie starts
/// the law at the interval's first end. Selection and filleting hold the same body lock;
/// neither native list positions nor a vertex index are inferred from the record index.
///
/// # Errors
///
/// Those of [`fillet_variable`]; [`Error::Argument`] for an order naming a missing edge or
/// a non-finite start point; the kernel's refusal of endpoint evaluation or distance.
pub fn fillet_variable_ordered(
    body: &Body,
    order: &crate::Order,
    edge: usize,
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
) -> Result<()> {
    fillet_variable_ordered_with(
        body,
        order,
        edge,
        start,
        degree,
        knots,
        radii,
        Contract::Closed,
    )
}

/// [`fillet_variable_ordered`] under `contract`: [`Contract::Proved`] proves the body before and the result
/// after, and refuses a result it cannot prove ([`Error::NotSolidBecause`]).
///
/// # Errors
/// As [`fillet_variable_ordered`].
#[allow(clippy::too_many_arguments)] // the plain call's, and the contract
pub fn fillet_variable_ordered_with(
    body: &Body,
    order: &crate::Order,
    edge: usize,
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
    contract: Contract,
) -> Result<()> {
    fillet_variable_impl(
        body,
        Some(order),
        edge,
        VariableStart::Point(start),
        degree,
        knots,
        radii,
        contract,
        RoundSection::RollingBall,
    )
}

/// [`fillet_variable`] with the law running from the end of the edge's curve nearest `start`,
/// as [`fillet_variable_ordered`] measures it (a tie starts at the interval's first end);
/// `edge` indexes the body's native edge list.
///
/// # Errors
/// Those of [`fillet_variable`]; [`Error::Argument`] for a start point that is not finite or
/// an edge without a curve; the kernel's refusal of endpoint evaluation or distance.
pub fn fillet_variable_from(
    body: &Body,
    edge: usize,
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
) -> Result<()> {
    fillet_variable_from_with(body, edge, start, degree, knots, radii, Contract::Closed)
}

/// [`fillet_variable_from`] under `contract`: [`Contract::Proved`] proves the body before and the result
/// after, and refuses a result it cannot prove ([`Error::NotSolidBecause`]).
///
/// # Errors
/// As [`fillet_variable_from`].
pub fn fillet_variable_from_with(
    body: &Body,
    edge: usize,
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
    contract: Contract,
) -> Result<()> {
    fillet_variable_impl(
        body,
        None,
        edge,
        VariableStart::Point(start),
        degree,
        knots,
        radii,
        contract,
        RoundSection::RollingBall,
    )
}

/// [`fillet_variable_from`] building the round `section` ([`RoundSection`]): the rolling
/// ball ([`fillet_variable_from`]'s), or the circles square to the edge.
///
/// # Errors
/// As [`fillet_variable_from`].
pub fn fillet_variable_from_section(
    body: &Body,
    edge: usize,
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
    section: RoundSection,
) -> Result<()> {
    fillet_variable_impl(
        body,
        None,
        edge,
        VariableStart::Point(start),
        degree,
        knots,
        radii,
        Contract::Closed,
        section,
    )
}

/// The edges of `body` at native edge-list indices `edges`, one tangent chain, rounded in one
/// pass with one radius law along the whole chain: the law of [`fillet_variable`] running from
/// the chain's end nearest `start` (0) to its other end (1), each edge taking the part of it
/// its interval in the joined-curve parameterization gives, scaled by endpoint-speed ratios
/// so speed agrees at joints (the kernel's `FilletLaw::chain_of_radii`), so the
/// radius agrees where two edges meet and the rounds run on into each other as a constant
/// round's do. One edge is [`fillet_variable_from`]'s round.
///
/// # Errors
/// [`Error::Argument`] for a law as [`fillet_variable`] refuses it, no edges, an index past
/// the list, an edge given twice or a start point that is not finite; [`Error::Unsupported`]
/// for a law whose radius is zero inside the chain, and for edges that are not one open
/// chain (a closed loop, a branch, edges apart, an edge no longer than the zone tolerance);
/// the refusals of [`blend`]; those of the result contract ([`Contract::Closed`]).
pub fn fillet_variable_chain_from(
    body: &Body,
    edges: &[usize],
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
) -> Result<()> {
    fillet_variable_chain_from_section(
        body,
        edges,
        start,
        degree,
        knots,
        radii,
        RoundSection::RollingBall,
    )
}

/// [`fillet_variable_chain_from`] building the round `section` ([`RoundSection`]) along the
/// chain.
///
/// # Errors
/// As [`fillet_variable_chain_from`].
pub fn fillet_variable_chain_from_section(
    body: &Body,
    edges: &[usize],
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
    section: RoundSection,
) -> Result<()> {
    or_with_differences(body, || {
        fillet_variable_chains_impl(body, &[edges], start, (degree, knots, radii), &|law| {
            Ok(law.with_section(section))
        })
    })
}

/// [`fillet_variable_chain_from`] with a law read off the chain, a hold line's
/// ([`hold_line_radii`]): each radius belongs to the edges' own parameter
/// ([`FilletLaw::measured_along_its_edge`]).
///
/// # Errors
/// As [`fillet_variable_chain_from`].
pub fn fillet_measured_chain_from(
    body: &Body,
    edges: &[usize],
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
) -> Result<()> {
    fillet_variable_chains_impl(body, &[edges], start, (degree, knots, radii), &|law| {
        Ok(law.measured_along_its_edge())
    })
}

/// Several open tangent chains rounded in one pass, each with the whole law along it as
/// [`fillet_variable_chain_from`] runs it along one: the law of [`fillet_variable`] from the
/// chain's end nearest `start` to its other end. Where two chains meet, at the corners a notch
/// makes in a rim, their rounds are joined as a constant round of the same edges joins them,
/// which a pass a chain cannot always do: the second would end on the first one's round.
///
/// # Errors
/// As [`fillet_variable_chain_from`], for each of `chains`; [`Error::Argument`] for none, and
/// for an edge in two of them.
pub fn fillet_variable_chains_from(
    body: &Body,
    chains: &[Vec<usize>],
    start: [f64; 3],
    degree: usize,
    knots: &[f64],
    radii: &[f64],
) -> Result<()> {
    let chains: Vec<&[usize]> = chains.iter().map(Vec::as_slice).collect();
    fillet_variable_chains_impl(body, &chains, start, (degree, knots, radii), &Ok)
}

/// The other ways to run a variable round of the edges of `body` that `edges` gives on past their
/// ends: those of the edge with the most of them ([`curve_other_run_ons`]). None where that can't
/// be read: the round itself then says why. None either under [`no_other_run_ons`], nor in the second try of
/// [`or_differenced_otherwise`], which makes no other second try.
fn other_run_ons(
    body: &Body,
    edges: impl FnOnce(&Kernel, &Brep) -> solidcore::Result<Vec<EdgeId>>,
) -> &'static [RunOn] {
    if NO_OTHER_RUN_ONS.with(std::cell::Cell::get) || crate::session::is_differenced_otherwise() {
        return &[];
    }
    let read = read_body("fillet_variable", body, |k, b| {
        let mut most: &[RunOn] = &[];
        for e in edges(k, b)? {
            if let Some(curve) = &b.edge(e)?.curve {
                let ways = curve_other_run_ons(k, curve, edge::tolerance(b, e)?)?;
                if ways.len() > most.len() {
                    most = ways;
                }
            }
        }
        Ok(Some(most))
    });
    read.ok().flatten().unwrap_or_default()
}

/// Runs `f`, a variable round, in each of `ways` past its edges' ends, each on the untouched body,
/// until one builds. Where all are refused the first refusal is the answer, with what it noted.
///
/// # Errors
/// Those of `f`; one that no run-on changes ([`stands_for_every_run_on`]) at once.
fn first_run_on_that_builds(
    ways: impl Iterator<Item = RunOn>,
    f: impl Fn(RunOn) -> Result<()>,
) -> Result<()> {
    let mut refused = None;
    for way in ways {
        match f(way) {
            Err(e) if !stands_for_every_run_on(&e) => {
                refused = refused.or_else(|| {
                    let failed = crate::session::failed_so_far();
                    Some((e, crate::session::note(), failed))
                });
            }
            done => return done,
        }
    }
    let Some((e, note, failed)) = refused else {
        return Err(Error::Argument);
    };
    crate::session::note_back(note);
    crate::session::failure_back(failed);
    Err(e)
}

/// [`RunOn::Held`] (and there [`held_run_on_first`]), then the ways that `others` gives
/// ([`other_run_ons`], #29650), asked for only when the first is refused.
fn held_then(others: impl FnOnce() -> &'static [RunOn]) -> impl Iterator<Item = RunOn> {
    let others = std::iter::once_with(others).flatten().copied();
    std::iter::once(RunOn::Held).chain(others)
}

/// `round`, a variable round, with its law shared out by the lengths of its chain's edges, and where
/// that is refused and `shared` says that the law was shared out so, once more with it shared out by
/// the edges' parameters (`round(true)`).
///
/// COMPROMISE (solidcraft#44624): a law shared out by the edges' lengths
/// ([`FilletLaw::shared_by_length`]) is refused along some chains with a very short edge, where the
/// round stops, that build with it shared out by the edges' parameters, as every chain's was before.
/// The second try's radius is off by up to 1.6 % between the ends, as it was. It also reads the
/// joints of the radius as before ([`FilletLaw::with_joints_read_apart`]), which the round of some
/// single edges needs as well. Where both are refused the first refusal is the answer. A refusal
/// that no other try changes ([`stands_for_every_run_on`]) is the answer at once. Inside
/// [`with_law_by_parameter`] the first try is left out.
///
/// # Errors
/// Those of `round`.
fn or_shared_by_parameter(
    body: &Body,
    shared: impl Fn() -> bool,
    round: impl Fn(bool) -> Result<()>,
) -> Result<()> {
    if LAW_BY_PARAMETER.with(std::cell::Cell::get) && shared() {
        return round(true);
    }
    let edits = body.edits_now();
    let first = match round(false) {
        Err(e) if !stands_for_every_run_on(&e) => e,
        made => return made,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    if !shared() {
        crate::session::note_back(note);
        crate::session::failure_back(failed);
        return Err(first);
    }
    match crate::body::expecting_unchanged(body, edits, || round(true)) {
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Invariant { .. }
            | Error::Internal(_)),
        ) => Err(e),
        Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(first)
        }
        made => made,
    }
}

/// The round of [`fillet_variable_chain_from`] of each of `chains`, in one pass, each edge's law as
/// `with` makes it, shared out as [`or_shared_by_parameter`] says.
fn fillet_variable_chains_impl(
    body: &Body,
    chains: &[&[usize]],
    start: [f64; 3],
    law: (usize, &[f64], &[f64]),
    with: &dyn Fn(FilletLaw) -> solidcore::Result<FilletLaw>,
) -> Result<()> {
    let (degree, knots, radii) = law;
    let by_length = || {
        let plain = with(FilletLaw::of_radii(degree, knots, radii, false)?)?;
        Ok::<_, SolidError>(!plain.measured && FilletLaw::shared_by_length(degree, knots, radii)?)
    };
    let shared = || chains.iter().any(|chain| chain.len() > 1) && by_length().unwrap_or(false);
    or_shared_by_parameter(body, shared, |by_parameter| {
        // the try by the edges' parameters makes the round in strips, so the one before it does not
        let in_strips = by_parameter || !shared();
        let how = (by_parameter, in_strips);
        fillet_variable_chains_shared(body, chains, start, law, with, how)
    })
}

/// [`fillet_variable_chains_impl`]'s round, with all the tries of a refused one: its law shared out
/// by the edges' parameters where `by_parameter`, else as [`FilletLaw::chain_of_radii`] says; also in
/// strips where `in_strips` ([`variable_round_tries`]).
fn fillet_variable_chains_shared(
    body: &Body,
    chains: &[&[usize]],
    start: [f64; 3],
    (degree, knots, radii): (usize, &[f64], &[f64]),
    with: &dyn Fn(FilletLaw) -> solidcore::Result<FilletLaw>,
    (by_parameter, in_strips): (bool, bool),
) -> Result<()> {
    let others = || {
        other_run_ons(body, |_, b| {
            let list = b.edge_list();
            let picked = chains.iter().flat_map(|chain| chain.iter());
            Ok(picked.filter_map(|&i| list.get(i).copied()).collect())
        })
    };
    let run = |run_on| {
        variable_round_tries(body, in_strips, |divides, tries, smooth| {
            let law = (degree, knots, radii);
            fillet_variable_chains_once(
                body,
                chains,
                start,
                law,
                with,
                by_parameter,
                run_on,
                divides,
                tries,
                smooth,
            )
        })
    };
    if chains.len() == 1 {
        return first_run_on_that_builds(held_then(others), run);
    }
    // no round was built so before: the ways that stay clear of the edge's other end go
    // first, as the held one can come out a little off the constant round there
    let ways = others().iter().copied().chain([RunOn::Held]);
    first_run_on_that_builds(ways, run)
}

/// [`fillet_variable_chains_impl`]'s one attempt, past its edges' ends as `run_on` says.
/// `divides` and `tries` are [`divided_where_refused_as_one`]'s.
#[allow(clippy::too_many_arguments)] // [`fillet_variable_chains_impl`]'s and the try's
fn fillet_variable_chains_once(
    body: &Body,
    chains: &[&[usize]],
    start: [f64; 3],
    (degree, knots, radii): (usize, &[f64], &[f64]),
    with: &dyn Fn(FilletLaw) -> solidcore::Result<FilletLaw>,
    by_parameter: bool,
    run_on: RunOn,
    divides: bool,
    tries: &RoundTries,
    smooth: &SmoothRound,
) -> Result<()> {
    let contract = Contract::Closed;
    if !law_ok(degree, knots, radii) || chains.is_empty() || chains.iter().any(|c| c.is_empty()) {
        return Err(Error::Argument);
    }
    // the first and last radius below are the law's own at its ends
    let (knots, radii) = FilletLaw::without_idle_ends(degree, knots, radii);
    if law_pinches(degree, knots, radii) {
        return Err(Error::Unsupported(
            "a radius law that is zero inside its edge",
        ));
    }
    if start.iter().any(|x| !x.is_finite()) {
        return Err(Error::Argument);
    }
    held_run_on_first(run_on, divides, tries, |run_on, curved, work| {
        or_without_rim_reach(|reach| {
            ConcaveTrim::run_or_retry(|trim| {
                with_body("fillet_variable_chain", body, |k, b| {
                    let list = b.edge_list();
                    let mut ids = Vec::new();
                    let mut laws = Vec::new();
                    let [x, y, z] = start;
                    let start = Vec3::new(x, y, z);
                    let measured = by_parameter
                        || with(FilletLaw::of_radii(degree, knots, radii, false)?)?.measured;
                    for &edges in chains {
                        let first = ids.len();
                        for &i in edges {
                            let Some(&e) = list.get(i) else {
                                return Ok(Err(Error::Argument));
                            };
                            if ids.contains(&e) {
                                return Ok(Err(Error::Argument));
                            }
                            ids.push(e);
                        }
                        let chain = ids.get(first..).unwrap_or_default();
                        let Some(along) = FilletLaw::chain_of_radii(
                            k, b, chain, start, degree, knots, radii, measured,
                        )?
                        else {
                            return Ok(Err(Error::Unsupported(
                                "a radius law along edges that are not one open tangent chain",
                            )));
                        };
                        for law in along {
                            laws.push(
                                with(law)?
                                    .with_run_on(run_on)
                                    .with_proof_work(work)
                                    .with_joints_read_apart(by_parameter)
                                    .dividing_at_rounding(divides, &tries.let_by),
                            );
                        }
                    }
                    curved.set(beside_a_curved_face(b, &ids)?);
                    let expect = blend_expect(k, b, contract)?;
                    let (r0, r1) = (
                        radii.first().copied().unwrap_or(0.0),
                        radii.last().copied().unwrap_or(0.0),
                    );
                    let p = Pass {
                        edges: &ids,
                        section: Section::Variable(if r0 > r1 { r0 } else { r1 }),
                        laws,
                        setbacks: &[],
                        earlier: &[],
                        patches: false,
                        overflow: None,
                        // a chain's rounds run on into each other; two chains' meet as a constant round's
                        turn: Turn::Mitre,
                        edge_turns: &[],
                        chamfer_corner: ChamferCorner::Mitre,
                        roll_over: RollOverStep::No,
                        contract,
                        trim,
                        seam_split: false,
                        point_rides: &[],
                    };
                    let met = smooth_law_knots_found();
                    let made = match reach.run(k, |k| pass_or_refuse(k, b, p))? {
                        Ok(made) => made,
                        Err(e) => return Ok(Err(e)),
                    };
                    // (the blend's own check first: what it refuses is tried again as any blend is)
                    if let Err(e) = done(k, b, expect, contract)? {
                        return Ok(Err(e));
                    }
                    if let Some(e) = smooth.refusal(k, b, &made.faces, met)? {
                        // (another run-on is no remedy: the round is tried in one piece)
                        curved.set(false);
                        return Ok(Err(e));
                    }
                    Ok(Ok(()))
                })?
            })
        })
    })
}

/// The points of the rolling-ball law along the chain `edges` (indices into the body's native
/// edge list, one open chain between the same two faces, 0 at its end nearest `start`) whose
/// round touches one of the two, the face whose surface is nearer the point `on`, along the hold
/// line `hold`: the kernel's [`FilletLaw::hold_line_radii`], each `[position, radius, reach]`
/// (`reach` how far the line lies from the chain there), in order of position from 0 to 1, for
/// the law of [`fillet_variable_chain_from`]. Each point of `hold` is taken to the nearest point
/// of the face's surface.
///
/// # Errors
/// [`Error::Argument`] for no edges, an edge index out of range or named twice, or a point that
/// is not finite; [`Error::Unsupported`] naming why for a hold line no law follows (edges not
/// one open chain between two faces, a line touching the other face, turning back along the
/// chain or stopping short of an end of it, a ball that finds no radius); the kernel's refusals
/// of the closest points and the edges' curves.
pub fn hold_line_radii(
    body: &Body,
    edges: &[usize],
    start: [f64; 3],
    hold: &[[f64; 3]],
    on: [f64; 3],
) -> Result<Vec<[f64; 3]>> {
    let finite = |p: &[f64; 3]| p.iter().all(|x| x.is_finite());
    if edges.is_empty()
        || !finite(&start)
        || !finite(&on)
        || hold.len() < 2
        || !hold.iter().all(finite)
    {
        return Err(Error::Argument);
    }
    read_body("hold_line_radii", body, |k, b| {
        let list = b.edge_list();
        let mut ids = Vec::new();
        for &i in edges {
            let Some(&e) = list.get(i) else {
                return Ok(Err(Error::Argument));
            };
            if ids.contains(&e) {
                return Ok(Err(Error::Argument));
            }
            ids.push(e);
        }
        let pts: Vec<Vec3> = hold.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
        let at = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        Ok(
            match FilletLaw::hold_line_radii(k, b, &ids, at(start), &pts, at(on))? {
                Ok(law) => Ok(law
                    .iter()
                    .map(|p| [p.position, p.radius, p.reach])
                    .collect()),
                Err(why) => Err(Error::Unsupported(why)),
            },
        )
    })?
}

/// Runs `f` with a variable round's trace held past the edge ([`RunOn::Held`]), and where that
/// is refused beside a curved face, on the untouched body again with each end stopped by itself
/// ([`RunOn::PerEnd`], #32976). `f` sets its second argument where one of the faces beside its
/// edges is curved; beside planes alone both run on the same, so the refusal stands. Its third is
/// the one count of the pieces the short proofs of both tries enclose, for its laws to carry.
///
/// The held round goes first, so a round it builds stays the one it was: neither run-on builds
/// every round the other does. Where both are refused the first refusal is the answer, unless it
/// names no reason of its own. Any other `run_on` than [`RunOn::Held`] is run alone.
///
/// `divides` and `tries` are [`divided_where_refused_as_one`]'s: its first attempt notes in `tries`
/// which run-on's proof was given up, a cause the refusal answered with need not name, and its
/// second makes the run-ons that `tries` leaves it ([`RoundTries::left`]).
///
/// # Errors
/// Those of `f`; a cancellation, a stop for fuel or a body changed meanwhile at once.
fn held_run_on_first<T>(
    run_on: RunOn,
    divides: bool,
    tries: &RoundTries,
    f: impl Fn(RunOn, &std::cell::Cell<bool>, &ProofWork) -> Result<T>,
) -> Result<T> {
    let curved = std::cell::Cell::new(false);
    let work = ProofWork::default();
    let TriesLeft {
        held: holds,
        runs_on,
    } = if divides {
        tries.left()
    } else {
        TriesLeft::ALL
    };
    let run = |run_on| {
        let made = f(run_on, &curved, &work);
        if let (false, Err(e)) = (divides, &made) {
            tries.note(run_on, e);
        }
        made
    };
    if run_on != RunOn::Held {
        return run(run_on);
    }
    if !holds {
        return run(RunOn::PerEnd);
    }
    let held = match run(RunOn::Held) {
        Err(e) if stands_for_every_run_on(&e) => return Err(e),
        Err(e) if curved.get() && runs_on => e,
        other => return other,
    };
    match run(RunOn::PerEnd) {
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Invariant { .. }
            | Error::Internal(_)),
        ) => Err(e),
        Err(e) if held.is_generic_kernel_failure() => Err(e),
        Err(_) => Err(held),
        made => made,
    }
}

/// Whether `e` ends a variable round whatever other run-ons there are to try.
const fn stands_for_every_run_on(e: &Error) -> bool {
    matches!(
        e,
        Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Invariant { .. }
            | Error::Internal(_)
            | Error::Argument
            // the face beside the edge narrows to a point: no run-on changes that
            | Error::FaceClosesToPoint { .. }
    )
}

/// Whether a face beside one of `edges` of `b` is not on a plane.
fn beside_a_curved_face(b: &Brep, edges: &[EdgeId]) -> solidcore::Result<bool> {
    for &e in edges {
        for f in edge::faces(b, e, None)? {
            let plane = b
                .face(f)?
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
            if !plane {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[derive(Clone, Copy)]
enum VariableStart {
    Vertex(usize),
    Point([f64; 3]),
}

#[allow(clippy::too_many_arguments)] // the plain call's, the contract and the section
fn fillet_variable_impl(
    body: &Body,
    order: Option<&crate::Order>,
    edge: usize,
    start: VariableStart,
    degree: usize,
    knots: &[f64],
    radii: &[f64],
    contract: Contract,
    section: RoundSection,
) -> Result<()> {
    let others = || {
        other_run_ons(body, |k, b| {
            let mut chain = asked_edges_on(b, order, &[edge]).unwrap_or_default();
            let on = runs_on_across_seams(k, &mut b.clone_standing_for_self()?, &chain, 10.0)?;
            chain.extend(on.into_iter().map(|piece| piece.edge));
            Ok(chain)
        })
    };
    // (one edge has nothing to share out, but the second try reads its joints as before too)
    let shared = || FilletLaw::shared_by_length(degree, knots, radii).unwrap_or(false);
    let round = |by_parameter| {
        or_with_differences(body, || {
            first_run_on_that_builds(held_then(&others), |run_on| {
                fillet_variable_run_on(
                    body,
                    order,
                    edge,
                    start,
                    (degree, knots, radii),
                    by_parameter,
                    contract,
                    section,
                    run_on,
                )
            })
        })
    };
    or_shared_by_parameter(body, shared, round)
}

/// `attempt`, one attempt at a variable round of edges of `body` (its round divided at the law's
/// rounding joints or not, what it let by, and how it is split at a smooth law's knots), with all
/// the tries a refused one gets: [`law_corners_or_as_before`],
/// [`divided_where_refused_as_one`], [`or_with_trace_ends_closed`],
/// [`or_with_corners_after_the_trim`] and [`or_with_wider_crossings`]. Without `in_strips` a round
/// refused as one is not made again in strips, for a caller who makes it so another way.
///
/// # Errors
/// Those of `attempt`.
fn variable_round_tries(
    body: &Body,
    in_strips: bool,
    attempt: impl Fn(bool, &RoundTries, &SmoothRound) -> Result<()>,
) -> Result<()> {
    // the plain attempt is the round in strips, as every round was before #39682: the only try
    // with its corners after the trim
    let once = || attempt(true, &RoundTries::default(), &SmoothRound::as_it_comes());
    if crate::session::is_differenced_otherwise() {
        return once();
    }
    let run = || {
        let tries = |divides, tries: &RoundTries| {
            law_corners_or_as_before(body, divides, |smooth| attempt(divides, tries, smooth))
        };
        or_with_trace_ends_closed(|| {
            if in_strips {
                divided_where_refused_as_one(body, tries)
            } else {
                tries(false, &RoundTries::default())
            }
        })
    };
    or_with_wider_crossings(
        body,
        || or_with_corners_after_the_trim(body, run, once),
        once,
    )
}

/// [`fillet_variable_impl`]'s round past its edge's ends as `run_on` says, with all the tries a
/// refused one gets, as [`variable_round_tries`] gives them, and the rim turned after them where
/// the law's corner is where the closed edge closes ([`ClosingCorner`]).
#[allow(clippy::too_many_arguments)] // [`fillet_variable_impl`]'s and the run-on
fn fillet_variable_run_on(
    body: &Body,
    order: Option<&crate::Order>,
    edge: usize,
    start: VariableStart,
    law: (usize, &[f64], &[f64]),
    by_parameter: bool,
    contract: Contract,
    section: RoundSection,
    run_on: RunOn,
) -> Result<()> {
    // `divides`: the round in strips, as every round was before #39682
    let once = |closing: &ClosingCorner, divides, tries: &RoundTries, smooth: &SmoothRound| {
        fillet_variable_once(
            body,
            order,
            edge,
            start,
            law,
            by_parameter,
            contract,
            section,
            run_on,
            closing,
            divides,
            tries,
            smooth,
        )
    };
    let attempt = |closing: &ClosingCorner| {
        or_with_trace_ends_closed(|| {
            divided_where_refused_as_one(body, |divides, tries| {
                law_corners_or_as_before(body, divides, |smooth| {
                    once(closing, divides, tries, smooth)
                })
            })
        })
    };
    let edits = body.edits_now();
    let noted = crate::session::note();
    let as_it_closes = ClosingCorner::default();
    // The corners after the trim, and the wider search for a crossing, are each one more try of the
    // round as it closes, before the rim is turned: what builds so is not made another way. The turned
    // round is not tried so again, and the refusal is judged by the first tries, so these keep their
    // own `ClosingCorner`. Both make the round in strips.
    let plain = || {
        once(
            &ClosingCorner::default(),
            true,
            &RoundTries::default(),
            &SmoothRound::as_it_comes(),
        )
    };
    if crate::session::is_differenced_otherwise() {
        // the way the last of these tries takes, and that alone: the rim turned, or the round as it
        // closes where the rim has no turn
        let turned = ClosingCorner {
            turning: true,
            ..ClosingCorner::default()
        };
        return once(
            &turned,
            false,
            &RoundTries::default(),
            &SmoothRound::as_it_comes(),
        );
    }
    let refused = match or_with_wider_crossings(
        body,
        || or_with_corners_after_the_trim(body, || attempt(&as_it_closes), plain),
        plain,
    ) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        Err(e) => e,
        made => return made,
    };
    let Some(failed) = as_it_closes.failed.take() else {
        return Err(refused);
    };
    let (note, failure) = (crate::session::note(), crate::session::failed_so_far());
    crate::session::note_back(noted);
    let turning = ClosingCorner {
        turning: true,
        failed: std::cell::RefCell::new(Some(failed)),
    };
    match crate::body::expecting_unchanged(body, edits, || attempt(&turning)) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(e) => {
            crate::session::note_back(note);
            crate::session::failure_back(failure);
            // the corner's cause is the turned round's failure where the kernel states one
            Err(match (&refused, e) {
                (
                    Error::LawCornerWhereItCloses { .. },
                    e @ Error::LawCornerWhereItCloses { .. },
                ) => e,
                _ => refused,
            })
        }
        made => made,
    }
}

/// COMPROMISE: `run`, a variable round with all it tries, its law's peaks built only where a
/// traced crossing of the sides starts and ends at the rail points, and, where it is refused after
/// such a crossing was missing, `again`, one plain attempt of it with the wider search for that
/// crossing, which trims a longer one, takes an arc of a closed one and does without one that is
/// not traced (tangency-labs/solidcraft#36858). A round that built without the wider search stays
/// the one it was, one face across a slight peak: split there it is nearer its balls by some
/// hundredths of a mm3, but the pick of a saved design's later step on that one face finds nothing
/// any more.
///
/// The second try's result passes the checks every blend's does, and where it does not build the
/// first refusal stands. A cancellation, a fuel limit or a body changed meanwhile ends it at once.
fn or_with_wider_crossings<T>(
    body: &Body,
    run: impl FnOnce() -> Result<T>,
    again: impl FnOnce() -> Result<T>,
) -> Result<T> {
    use solidcore::blend::law_corners::{corners_left_to_wider_search, with_traced_crossings_only};
    let before = corners_left_to_wider_search();
    // the body as the first try finds it: a failed try leaves it so, and the second keeps a
    // result only on the body still so
    let edits = body.edits_now();
    let refused = match with_traced_crossings_only(run) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        Err(e) if corners_left_to_wider_search() != before => e,
        made => return made,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let made = crate::body::expecting_unchanged(body, edits, || {
        crate::attempts::run("ops.blend.wider_crossings", again)
    });
    match made {
        Ok(made) => Ok(made),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

/// How a try of [`fillet_variable_run_on`] takes a radius law's corner where its closed edge meets
/// itself. Every try there is makes the round as the edge closes first, and only where all are
/// refused is it tried with the rim turned (#29647): a round that built before stays the one it
/// was, whichever try built it.
#[derive(Default)]
struct ClosingCorner {
    /// The rim is turned, the round as it closes having been refused.
    turning: bool,
    /// Why the round as it closes was refused, where the corner is to blame.
    failed: std::cell::RefCell<Option<Error>>,
}

/// COMPROMISE (tangency-labs/solidcraft#41070): `run`, a variable round with all it tries, and,
/// where it is refused after a round past its faces was built at its law's corners before the trim
/// at its creases, `once`, one plain attempt of it, with those corners built after the trim, as
/// they all were before #38014. At a slight low point the piece of the ball between the two sides
/// is a sliver, and on some round rims a round with that sliver in it before the trim does not
/// build: where the sliver is narrower than the sheet's stitch tolerance, its two sides are
/// stitched to each other and the trim finds no point inside its face. The later order builds
/// there.
///
/// The second try's result passes the checks every blend's does, and where it does not build the
/// first refusal stands. It is taken as it comes ([`SmoothRound::as_it_comes`]), as the last try of
/// [`law_corners_or_as_before`] is. A cancellation, a fuel limit or a body changed meanwhile ends it at once.
fn or_with_corners_after_the_trim<T>(
    body: &Body,
    run: impl FnOnce() -> Result<T>,
    once: impl FnOnce() -> Result<T>,
) -> Result<T> {
    use solidcore::blend::law_corners::{
        rounds_built_before_the_trim, with_corners_after_the_trim,
    };
    let before = rounds_built_before_the_trim();
    // the body as the first try finds it: a failed try leaves it so, and the second keeps a
    // result only on the body still so
    let edits = body.edits_now();
    let refused = match run() {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        Err(e) if rounds_built_before_the_trim() != before => e,
        made => return made,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let again = crate::body::expecting_unchanged(body, edits, || {
        crate::attempts::run("ops.blend.corners_after_the_trim", || {
            with_corners_after_the_trim(once)
        })
    });
    match again {
        Ok(made) => Ok(made),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

/// What the first attempt of [`divided_where_refused_as_one`], a round in one face, tells the
/// second, the round in strips.
#[derive(Default)]
struct RoundTries {
    /// The joints of its laws that the first left undivided.
    let_by: RoundingLetBy,
    /// Whether each try with the trace held ([`RunOn::Held`]) was refused as not proved
    /// ([`Error::BlendNotCertified`]); `None` where none was refused.
    held: std::cell::Cell<Option<bool>>,
    /// The same of the tries that run on another way.
    runs_on: std::cell::Cell<Option<bool>>,
}

/// The run-ons the second attempt of [`divided_where_refused_as_one`] makes.
struct TriesLeft {
    held: bool,
    runs_on: bool,
}

impl TriesLeft {
    const ALL: Self = Self {
        held: true,
        runs_on: true,
    };
}

impl RoundTries {
    /// Notes that the first attempt was refused with `e` running on as `run_on` says.
    fn note(&self, run_on: RunOn, e: &Error) {
        let unproved = matches!(e, Error::BlendNotCertified { .. });
        let tries = if run_on == RunOn::Held {
            &self.held
        } else {
            &self.runs_on
        };
        tries.set(Some(unproved && tries.get().unwrap_or(true)));
    }

    /// What is left to try in strips. Everything where a law's slope jumped at a joint let by
    /// ([`RoundingLetBy::jump`]), and where no proof was given up.
    ///
    /// The other joints are those of a smooth law, and its strips are proved on the sections the
    /// one face was: the law's knots are stations of either. So a run-on whose proof was given up
    /// is not proved over again in strips, at the cost of all it went through before. A run-on
    /// refused for another reason is tried in strips as ever.
    fn left(&self) -> TriesLeft {
        let (held, runs_on) = (self.held.get(), self.runs_on.get());
        if self.let_by.jump() || (held != Some(true) && runs_on != Some(true)) {
            return TriesLeft::ALL;
        }
        TriesLeft {
            held: held == Some(false),
            runs_on: runs_on == Some(false),
        }
    }

    /// Whether the round is tried in strips.
    fn again(&self) -> bool {
        let left = self.left();
        self.let_by.any() && (left.held || left.runs_on)
    }
}

/// COMPROMISE: `attempt` with its round in one face across every joint of the radius law that
/// jumps by no more than rounding, and where that is refused, `attempt` again with the round
/// divided at those joints ([`FilletLaw::divides_at_rounding`]), as before #39682. As one face
/// some rounds are still refused that build in strips: a loft's whose surface's net doubles back
/// on itself, a wall's tapering to a hundredth of its radius. The second attempt is made only
/// where a joint was let by, since the round is the same without one, and without the run-ons
/// whose proof the first gave up where it would only do that over ([`RoundTries::left`], #32976).
/// Where both are refused the first refusal is the answer. A cancellation, a fuel limit or a body
/// changed meanwhile ends it at once.
fn divided_where_refused_as_one<T>(
    body: &Body,
    attempt: impl Fn(bool, &RoundTries) -> Result<T>,
) -> Result<T> {
    let tries = RoundTries::default();
    // the body as the attempt finds it, as in [`law_corners_or_as_before`]
    let edits = body.edits_now();
    let first = match attempt(false, &tries) {
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Invariant { .. }
            | Error::Internal(_)
            | Error::Argument),
        ) => return Err(e),
        Err(e) if tries.again() => e,
        made => return made,
    };
    match crate::body::expecting_unchanged(body, edits, || attempt(true, &tries)) {
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Invariant { .. }
            | Error::Internal(_)),
        ) => Err(e),
        Err(_) => Err(first),
        made => made,
    }
}

/// A variable round by `attempt`, all its other tries among them, and where one of a whole closed
/// edge is refused ([`Error::LawCornerWhereItCloses`]) once more with the derivatives of the spline
/// faces beside it from the differences of their control points on every span
/// ([`DifferencedSpans::Every`], tangency-labs/solidcraft#40024): some build only so. A round that
/// builds the first way is not touched. Another refusal is not tried again: of 210 rounds of an
/// open edge none built so, and those refusals are to come early (#26784, #32976).
///
/// # Errors
/// Those of `attempt`, and of the first try where both are refused.
fn or_with_differences<T>(body: &Body, attempt: impl Fn() -> Result<T>) -> Result<T> {
    let closes = |e: &Error, _: bool| matches!(e, Error::LawCornerWhereItCloses { .. });
    or_differenced_otherwise(body, DifferencedSpans::Every, closes, attempt)
}

/// `attempt`, a blend of `body`, and where it is refused and `again` says so, given the refusal and
/// whether a station of it was on a sliver of a spline face's knots, once more with the derivatives
/// of those faces from the differences of their control points on the spans `spans`
/// ([`crate::session::differencing`]). Where that is refused too, the first refusal is the answer.
/// A size only tried to see what fits is tried once, and so is a blend that is part of one tried
/// this way: the whole is tried again, not each part of it. Nor is one tried so within the second
/// try of [`then_at_end_rims`], as no other second try is, and none of those is made within this one
/// ([`in_a_last_try`]): a blend refused because its pieces miss each other at a corner
/// ([`apart_at_a_corner`]) goes straight to the looser tolerance its first try ended with.
///
/// # Errors
/// Those of `attempt`; a cancellation, a stop for fuel or a body changed meanwhile at once.
fn or_differenced_otherwise<T>(
    body: &Body,
    spans: DifferencedSpans,
    again: impl FnOnce(&Error, bool) -> bool,
    attempt: impl Fn() -> Result<T>,
) -> Result<T> {
    if estimated_sizes() || crate::session::is_differencing() || trimming_at_end_rims() {
        return attempt();
    }
    let edits = body.edits_now();
    let (made, sliver) = crate::session::differencing(DifferencedSpans::Slivers, &attempt);
    let refused = match made {
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Argument
            | Error::Unsupported(_)),
        ) => return Err(e),
        Err(e) if again(&e, sliver) => e,
        other => return other,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let otherwise = || {
        crate::body::expecting_unchanged(body, edits, || {
            let run = || crate::session::differencing(spans, &attempt).0;
            if apart_at_a_corner(&refused) {
                in_tolerance_try(ToleranceTry::Looser, run)
            } else {
                run()
            }
        })
    };
    match crate::attempts::run("ops.blend.differenced_otherwise", otherwise) {
        Ok(made) => Ok(made),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

/// COMPROMISE: `attempt`, and where it failed after a round was split at a corner of its
/// radius law that the angle test on the round's curves does not see (a jump of the law's slope
/// too slight for it), `attempt` again with such corners left to that test, as before: the
/// round built smoothly across the corner, a little off its balls there. That answer, its
/// result or its refusal, is then the fillet's. The split does not yet build every such corner:
/// a corner 0.04 mm from the end of a 40 mm edge (1.5 to 2.99854 to 3, at 0.999) left a face on no
/// piece, where the round as before builds.
///
/// A law fitted along its edge's arc length has no corners, but rounding can make its slopes differ
/// at a knot, and the round is split there too. Split at knots hundred-thousandths of the edge
/// apart it can come out off its own edges (solidcraft#39228), so such a round is taken only where
/// its faces pass the body's check ([`smooth_round_sound`]). One that does not, or is refused even
/// at a looser tolerance ([`or_at_a_looser_tolerance`]), is built in one piece, held to the same
/// check. Where neither is sound, the fillet's answer is the one it had without the check.
///
/// `divides`: `attempt` is the second one [`divided_where_refused_as_one`] makes, of a round just
/// refused in one piece. It is not tried in one piece again, and is taken as it comes.
///
/// A cancellation, a fuel limit or a body changed meanwhile ends it at once.
fn law_corners_or_as_before<T>(
    body: &Body,
    divides: bool,
    attempt: impl Fn(&SmoothRound) -> Result<T>,
) -> Result<T> {
    use solidcore::blend::fillet_standard_solver::touch_circle::{
        law_only_corners_found, with_law_corners_as_before, with_smooth_laws_whole,
    };
    let (before, knots) = (law_only_corners_found(), smooth_law_knots_found());
    // the body as the attempt finds it: a failed attempt leaves it so, and the retry keeps a
    // result only on the body still so
    let edits = body.edits_now();
    let again = |f: &dyn Fn() -> Result<T>| crate::body::expecting_unchanged(body, edits, f);
    let split = if divides {
        SmoothRound::as_it_comes()
    } else {
        SmoothRound::held()
    };
    let mut made = attempt(&split);
    if ended(&made) {
        return made;
    }
    let cornered = law_only_corners_found() != before;
    if !divides && smooth_law_knots_found() != knots {
        let whole = again(&|| with_smooth_laws_whole(|| attempt(&SmoothRound::held())));
        if ended(&whole) {
            return whole;
        }
        if split.unsound.get() {
            made = again(&|| attempt(&SmoothRound::as_it_comes()));
            if ended(&made) {
                return made;
            }
        }
    }
    if !cornered {
        return made;
    }
    again(&|| with_law_corners_as_before(|| attempt(&SmoothRound::as_it_comes())))
}

/// Whether a try's answer is the call's: it built, or was stopped.
fn ended<T>(made: &Result<T>) -> bool {
    matches!(
        made,
        Ok(_) | Err(Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)
    )
}

/// How a try of a variable round takes one whose smooth law has knots with differing slopes
/// ([`law_corners_or_as_before`]).
struct SmoothRound {
    /// Such a round is refused where its faces do not pass the body's check.
    held: bool,
    /// One was refused so.
    unsound: std::cell::Cell<bool>,
}

impl SmoothRound {
    fn held() -> Self {
        Self {
            held: true,
            unsound: std::cell::Cell::new(false),
        }
    }

    fn as_it_comes() -> Self {
        Self {
            held: false,
            ..Self::held()
        }
    }

    /// Why the round's `faces` in `b` are not taken, if so. `knots` is
    /// `smooth_law_knots_found` before the round.
    fn refusal(
        &self,
        k: &mut Kernel,
        b: &Brep,
        faces: &[FaceId],
        knots: u64,
    ) -> solidcore::Result<Option<Error>> {
        if !self.held || smooth_law_knots_found() == knots || smooth_round_sound(k, b, faces)? {
            return Ok(None);
        }
        self.unsound.set(true);
        Ok(Some(Error::Unsupported(
            "a smooth variable round that lies off its own edges",
        )))
    }
}

/// Whether the round's `faces` in `b` and their edges pass the tests [`Body::check`] runs of them
/// ([`check_brep_local`]), the gaps between them included, once `b` is written to its record and
/// read back. A gap within the tolerance the round's build gave an edge is none to `b`'s own check,
/// but the record does not keep every such tolerance, and a body is checked as its record gives it.
/// Run on a copy. True for a body that has no record or that the check cannot read.
fn smooth_round_sound(k: &mut Kernel, b: &Brep, faces: &[FaceId]) -> solidcore::Result<bool> {
    let (mut copy, map) = brep_copy_mapped(k, b)?;
    let on_copy = |f: &FaceId| match map.get_at(Some(EntityRef::Face(*f))) {
        Ok(Some(EntityRef::Face(f))) => Some(f),
        _ => None,
    };
    let faces: HashSet<FaceId> = faces.iter().filter_map(on_copy).collect();
    let (record, order) = match to_record(k, &mut copy) {
        Ok(made) => made,
        Err(Unsupported::Kernel(e)) => return Err(e),
        Err(_) => return Ok(true),
    };
    let (mut read, now) = match to_kernel_unchecked(k, &record, true, &[]) {
        Ok(made) => made,
        Err(Unsupported::Kernel(e)) => return Err(e),
        // (the record itself is refused, as for a tolerance past its limit)
        Err(_) => return Ok(false),
    };
    if read.naming() == NamingScheme::Unknown {
        return Ok(true);
    }
    let faces: Vec<FaceId> = order
        .faces
        .iter()
        .zip(&now.faces)
        .filter(|(f, _)| faces.contains(f))
        .map(|(_, f)| *f)
        .collect();
    let mut edges: Vec<EdgeId> = Vec::new();
    for &f in &faces {
        for e in face4::edges(&read, f, None, false, None)? {
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
    }
    Ok(check_brep_local(k, &mut read, KernelCheckLevel::Level2, &faces, &edges)?.is_valid())
}

/// What a pass of [`fillet_variable_once`] is followed by before its result is judged: the turned
/// rim's seams put back.
type AfterPass<'a> = &'a dyn Fn(&mut Kernel, &mut Brep) -> solidcore::Result<()>;

/// [`fillet_variable_impl`]'s one attempt, a corner where the edge closes taken as `closing` says.
#[allow(clippy::too_many_arguments)] // [`fillet_variable_impl`]'s
fn fillet_variable_once(
    body: &Body,
    order: Option<&crate::Order>,
    edge: usize,
    start: VariableStart,
    (degree, knots, radii): (usize, &[f64], &[f64]),
    by_parameter: bool,
    contract: Contract,
    section: RoundSection,
    run_on: RunOn,
    closing: &ClosingCorner,
    divides: bool,
    tries: &RoundTries,
    smooth: &SmoothRound,
) -> Result<()> {
    if !law_ok(degree, knots, radii) {
        return Err(Error::Argument);
    }
    // the first and last radius below are the law's own at its ends
    let (knots, radii) = FilletLaw::without_idle_ends(degree, knots, radii);
    if law_pinches(degree, knots, radii) {
        return Err(Error::Unsupported(
            "a radius law that is zero inside its edge",
        ));
    }
    if matches!(start, VariableStart::Point(p) if p.iter().any(|x| !x.is_finite())) {
        return Err(Error::Argument);
    }
    held_run_on_first(run_on, divides, tries, |run_on, curved, work| {
        or_without_rim_reach(|reach| {
            ConcaveTrim::run_or_retry(|trim| {
                with_body("fillet_variable", body, |k, b| {
                    let edges = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
                    let Some(&e) = edges.get(edge) else {
                        return Ok(Err(Error::Argument));
                    };
                    if order.is_some() && !b.edge_list().contains(&e) {
                        return Ok(Err(Error::Argument));
                    }
                    let reversed = match start {
                        VariableStart::Vertex(start) => {
                            let Some(&v) = b.vertex_list().get(start) else {
                                return Ok(Err(Error::Argument));
                            };
                            let Some(reversed) = room::runs_back(b, e, v)? else {
                                return Ok(Err(Error::Argument));
                            };
                            reversed
                        }
                        VariableStart::Point([x, y, z]) => {
                            let edge = b.edge(e)?;
                            let Some(curve) = edge.curve.as_ref() else {
                                return Ok(Err(Error::Argument));
                            };
                            let lo = curve.evaluate_point(k, edge.interval.min())?;
                            let hi = curve.evaluate_point(k, edge.interval.max())?;
                            let point = Vec3::new(x, y, z);
                            point_distance(hi, point)?.value < point_distance(lo, point)?.value
                        }
                    };
                    // a law wider than its band's room is no refusal of its own: the round overflows
                    // across the cliff there (docs/generic-blend.md §3.4), and the construction's own
                    // checks refuse what does not build (§3.3 to §3.5)
                    let law = FilletLaw::of_radii(degree, knots, radii, reversed)?
                        .with_section(section)
                        .with_run_on(run_on)
                        .with_proof_work(work)
                        .with_joints_read_apart(by_parameter)
                        .dividing_at_rounding(divides, &tries.let_by);
                    // A seam splits the representation, not the requested round. Give every
                    // continuation its share of one law, rather than ending a variable round
                    // at the seam or repeating the whole law on each piece.
                    let mut chain = vec![e];
                    chain.extend(
                        runs_on_across_seams(k, b, &[e], 10.0)?
                            .into_iter()
                            .map(|piece| piece.edge),
                    );
                    curved.set(beside_a_curved_face(b, &chain)?);
                    let laws = if chain.len() == 1 {
                        vec![law.clone()]
                    } else {
                        // A vertex inside the chain is a seam's, not an end the law can start from.
                        if let VariableStart::Vertex(start) = start {
                            let Some(&v) = b.vertex_list().get(start) else {
                                return Ok(Err(Error::Argument));
                            };
                            for &piece in chain.iter().skip(1) {
                                if room::runs_back(b, piece, v)?.is_some() {
                                    return Ok(Err(Error::Argument));
                                }
                            }
                        }
                        let edge = b.edge(e)?;
                        let curve = edge.curve.as_ref().ok_or_else(|| {
                            SolidError::invalid_input("fillet_variable", "an edge without a curve")
                        })?;
                        let start_point = match start {
                            VariableStart::Point([x, y, z]) => Vec3::new(x, y, z),
                            VariableStart::Vertex(_) => curve.evaluate_point(
                                k,
                                if reversed {
                                    edge.interval.max()
                                } else {
                                    edge.interval.min()
                                },
                            )?,
                        };
                        let Some(laws) = FilletLaw::chain_of_radii(
                            k,
                            b,
                            &chain,
                            start_point,
                            degree,
                            knots,
                            radii,
                            by_parameter,
                        )?
                        else {
                            return Ok(Err(Error::Unsupported(
                    "a radius law across seams requires one open chain: split a closed loop at a physical end",
                )));
                        };
                        // A piece with a corner inside it reads the law in its parameter
                        // (`FilletLaw::along_arc_length` declines it). The other pieces must too:
                        // read along arc length, their radius would change at another rate where
                        // the pieces meet, and the two rounds would end on different circles of
                        // one ball, leaving the body open.
                        // (a corner of the law itself: a round tried again in strips reads its
                        // law as the first try did)
                        let cornered =
                            !law.own_corner_parameters(&edge.interval, false)?.is_empty();
                        laws.into_iter()
                            .map(|law| {
                                let law = law
                                    .with_section(section)
                                    .with_run_on(run_on)
                                    .with_proof_work(work)
                                    .with_joints_read_apart(by_parameter)
                                    .dividing_at_rounding(divides, &tries.let_by);
                                if cornered {
                                    law.keeping_parameter()
                                } else {
                                    law
                                }
                            })
                            .collect()
                    };
                    let (r0, r1) = (
                        radii.first().copied().unwrap_or(0.0),
                        radii.last().copied().unwrap_or(0.0),
                    );
                    let base = Pass {
                        edges: &chain,
                        section: Section::Variable(if r0 > r1 { r0 } else { r1 }),
                        laws: Vec::new(),
                        setbacks: &[],
                        earlier: &[],
                        patches: false,
                        overflow: None,
                        // one edge: no two rounds meet to turn
                        turn: Turn::Mitre,
                        edge_turns: &[],
                        chamfer_corner: ChamferCorner::Mitre,
                        roll_over: RollOverStep::No,
                        contract,
                        trim,
                        seam_split: false,
                        point_rides: &[],
                    };
                    let p = Pass {
                        laws: laws.clone(),
                        ..base.clone()
                    };
                    // one pass on `b`, held to `expect`, with `after` run on what it made
                    let pass = |k: &mut Kernel,
                                b: &mut Brep,
                                expect: Expect,
                                p: Pass<'_>,
                                after: AfterPass<'_>|
                     -> solidcore::Result<Result<()>> {
                        let met = smooth_law_knots_found();
                        let made = match reach.run(k, |k| pass_or_refuse(k, b, p))? {
                            Ok(made) => made,
                            Err(e) => return Ok(Err(e)),
                        };
                        after(k, b)?;
                        // (the blend's own check first: what it refuses is tried again as any blend is)
                        if let Err(e) = done(k, b, expect, contract)? {
                            return Ok(Err(e));
                        }
                        if let Some(e) = smooth.refusal(k, b, &made.faces, met)? {
                            // (another run-on is no remedy: the round is tried in one piece)
                            curved.set(false);
                            return Ok(Err(e));
                        }
                        Ok(Ok(()))
                    };
                    // (#24765) a closed edge whose law has a corner where the edge closes: the round's two
                    // ends there are two circles of one ball, which the closed round joins only where they
                    // nearly coincide
                    let corner = law_corner_where_it_closes(k, b, e, &law)?
                        .and_then(|_| Names::of(b).edge(e));
                    let Some(corner) = corner else {
                        let expect = blend_expect(k, b, contract)?;
                        return pass(k, b, expect, p, &|_, _| Ok(()));
                    };
                    let as_it_closes = |k: &mut Kernel, b: &mut Brep| {
                        let p = Pass {
                            laws: laws.clone(),
                            ..base.clone()
                        };
                        let first = crate::attempts::run_nested(
                            "ops.fillet_variable.as_it_closes",
                            || {
                                b.with_rollback(
                                    |b| {
                                        let expect = blend_expect(k, b, contract)?;
                                        pass(k, b, expect, p, &|_, _| Ok(()))
                                    },
                                    |r| matches!(r, Ok(Ok(()))),
                                )
                            },
                        )?;
                        // a typed refusal is passed on as it is; a failure with no reason of its own
                        // (a generic failure, or a result that is not a solid) is the corner's
                        Ok(match first {
                            Err(error)
                                if error.is_generic_kernel_failure()
                                    || matches!(
                                        error,
                                        Error::BlendFailed { .. }
                                            | Error::NotSolid
                                            | Error::NotSolidBecause(..)
                                    ) =>
                            {
                                closing
                                    .failed
                                    .borrow_mut()
                                    .get_or_insert_with(|| error.clone());
                                Err(Error::LawCornerWhereItCloses {
                                    edge: corner,
                                    cause: Box::new(error),
                                })
                            }
                            other => other,
                        })
                    };
                    if !closing.turning {
                        return as_it_closes(k, b);
                    }
                    // (#29647) the round built with the rim's vertex moved off the corner, which then lies
                    // inside the edge as any other; the seams are put back after it
                    let left = (k.blend_face_log.clone(), trim.noted());
                    let radii_law = RadiiLaw {
                        degree,
                        knots,
                        radii,
                        reversed,
                    };
                    let mut own = None;
                    let turns = std::cell::Cell::new(true);
                    let built = kept_or_put_back(k, &mut Stopped::default(), trim, |k, _| {
                        let made = crate::attempts::run_nested(
                            "ops.fillet_variable.turning_the_rim",
                            || {
                                b.with_rollback(
                                    |b| {
                                        let expect = blend_expect(k, b, contract)?;
                                        let Some(rim) = turn_rim(k, b, e, radii_law)? else {
                                            turns.set(false);
                                            return Ok(Err(None));
                                        };
                                        let p = Pass {
                                            edges: &[rim.edge],
                                            laws: vec![rim
                                                .law
                                                .clone()
                                                .with_section(section)
                                                .with_run_on(run_on)
                                                .with_proof_work(work)
                                                .dividing_at_rounding(divides, &tries.let_by)],
                                            ..base.clone()
                                        };
                                        let made = pass(k, b, expect, p, &|k, b| {
                                            rim.seams_back(k, b)?;
                                            b.refresh_cached_topology();
                                            Ok(())
                                        })?;
                                        Ok(made.map_err(Some))
                                    },
                                    |r| matches!(r, Ok(Ok(()))),
                                )
                            },
                        )?;
                        if let Err(Some(e @ Error::BlendFailed { .. })) = &made {
                            own = Some(e.clone());
                        }
                        Ok(made)
                    })?;
                    if built.is_some() {
                        return Ok(Ok(()));
                    }
                    // neither builds: the corner's cause is the turned round's failure where the kernel
                    // states one, as it has the law's corners inside the edge, else the first one. (Any
                    // other error of the turned round may name its entities in the turned body.)
                    k.blend_face_log = left.0;
                    trim.note_back(left.1);
                    if !turns.get() && closing.failed.borrow().is_none() {
                        // a rim that has no turn, and the round not tried as it closes yet
                        return as_it_closes(k, b);
                    }
                    let cause = own.or_else(|| closing.failed.borrow().clone());
                    Ok(Err(Error::LawCornerWhereItCloses {
                        edge: corner,
                        cause: Box::new(cause.unwrap_or(Error::NotSolid)),
                    }))
                })?
            })
        })
    })
}

/// Build the step's independent Ends on the original supports. Combining their solids
/// trims the ribs on the separating face as well as the face itself. Nothing is committed
/// to the input body until every End and the final boolean have passed their contracts.
fn step_ends_on_original(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    // one snapshot, and how often `body` had been opened to change when it was taken: the
    // plan, every End and the result's contract read only it, the picks through `order`
    // mapped onto its own edges, so all of them see one revision of the body
    let (snapshot, mapped, seen) = if let Some(o) = asked.order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let Some(places) = native_places(&snapshot, mapped.as_ref(), asked.edges)? else {
        return Ok(None);
    };
    let plan = measure_body("blend_step_ends", &snapshot, |k, b| {
        let picked: Option<Vec<EdgeId>> = places
            .iter()
            .map(|&i| b.edge_list().get(i).copied())
            .collect();
        match picked {
            Some(picked) => solidcore::blend::blend_corner::step_ends::plan(
                k,
                b,
                &picked,
                asked.each,
                if kind == Blend::Chamfer {
                    SectionKind::Chamfer
                } else {
                    SectionKind::Round
                },
            ),
            None => Ok(None),
        }
    })?;
    let Some(plan) = plan else {
        return Ok(None);
    };
    // what the result must be, as the input says: the blend's own contract and judge
    let expect = with_body("blend_step_ends", &snapshot, |k, b| {
        Ok(Ok::<_, Error>(
            blend_expect(k, b, options.contract)?.judged_by(options.judge),
        ))
    })??;
    let mut out = None;
    let mut dropped = vec![false; asked.edges.len()];
    for group in plan.groups {
        let part = snapshot.copy()?;
        let mut edges = Vec::new();
        let mut sizes = Vec::new();
        let mut turns = Vec::new();
        for &i in &group {
            edges.push(*places.get(i).ok_or(Error::Argument)?);
            sizes.push(*asked.each.get(i).ok_or(Error::Argument)?);
            if let Some(&turn) = asked.edge_turns.get(i) {
                turns.push(turn);
            }
        }
        let built = blend_impl_in(
            &part,
            None,
            kind,
            &edges,
            &sizes,
            &turns,
            &[],
            Corners::Filled,
            options,
            InTurn::Yes,
        )?;
        for (&i, &gone) in group.iter().zip(&built.dropped) {
            if let Some(slot) = dropped.get_mut(i) {
                *slot = gone;
            }
        }
        tag_step_end_faces(&part, &built.made)?;
        out = Some(match out {
            None => part,
            Some(previous) => crate::boolean::boolean_with(
                previous,
                part,
                if plan.concave {
                    crate::BooleanOp::Union
                } else {
                    crate::BooleanOp::Intersect
                },
                options.contract,
            )?
            .ok_or(Error::Empty)?,
        });
    }
    let out = out.ok_or(Error::Empty)?;
    // the combined solid meets the blend's contract as a single End's does, before its faces
    // are read and before anything is installed
    with_body("blend_step_ends", &out, |k, b| {
        done(k, b, expect, options.contract)
    })??;
    let made = take_step_end_faces(&out)?;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped,
        holes: Vec::new(),
        made,
    }))
}

fn tag_step_end_faces(part: &Body, made: &[usize]) -> Result<()> {
    with_body("blend_step_ends", part, |_, b| {
        let faces = b.face_list().to_vec();
        for &i in made {
            let face = *faces.get(i).ok_or_else(|| {
                SolidError::invalid_input(
                    "blend_step_ends",
                    "an End's face is absent from its result",
                )
            })?;
            b.add_attribute(
                EntityRef::Face(face),
                Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
            )?;
        }
        Ok(Ok::<_, Error>(()))
    })?
}

fn take_step_end_faces(out: &Body) -> Result<Vec<usize>> {
    with_body("blend_step_ends", out, |_, b| {
        let mut made = Vec::new();
        for (i, face) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<_> = b
                .entity_attributes(EntityRef::Face(face))
                .iter()
                .filter(|(_, a)| a.attribute_id() == TURN_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                made.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(face), h)?;
            }
        }
        Ok(Ok::<_, Error>(made))
    })?
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod overflow_contract_tests;

#[cfg(test)]
mod turned_corner_tests;
