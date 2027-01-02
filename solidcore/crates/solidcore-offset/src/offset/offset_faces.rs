//! Not upstream: moving faces of a solid along their normals, the tangent blends on them
//! following (the SolidCraft fork's `SmOffsetFacesExecutive`, WR-615).
//!
//! Fork: tangency-labs/smlib a96ce9f, 607d617, 758829c and 9504880 (opt-in), `source/SMLib/src/SmOffsetFaces.cpp`,
//! `source/SMLib/inc/SmOffsetFaces.h` and `SM_AI_FOLLOWED_BLEND` (`SmAttribute.h`). Pinned
//! SMLib has none of it; the pinned face move (`FaceuseOffset` and `SmBrep::LocalOperation`)
//! is unchanged.
//!
//! | Rust                                  | Fork                                              |
//! |---------------------------------------|---------------------------------------------------|
//! | [`OffsetFacesExecutive`]              | `SmOffsetFacesExecutive`                          |
//! | [`OffsetFacesExecutive::new`]         | `SmOffsetFacesExecutive::SmOffsetFacesExecutive`  |
//! | [`OffsetFacesExecutive::refusal`], [`OffsetFacesExecutive::reason`], [`OffsetFacesExecutive::followed_blends`] | `GetRefusal`, `GetReason`, `GetFollowedBlends` |
//! | [`OffsetFacesRefusal`]                | `SmOffsetFacesRefusal`                            |
//! | [`FollowedBlendMark`]                 | `SmFollowedBlendMark` (`Merge`, `On`, `Has`, `Add`, `Clear`) |
//! | [`Followed`]                          | `SmFollowed`                                      |
//! | [`OffsetFacesExecutive::collect`]     | `OffsetFaces` step 1 (the followed blends)        |
//! | [`OffsetFacesExecutive::keep_and_mark`] | `OffsetFaces` step 2 (attributes kept, marks)   |
//! | [`OffsetFacesExecutive::restore`]     | `OffsetFaces` step 6 (attributes put back)        |
//! | `keep` / `put` (private)              | `sm_Keep` / `sm_Put`                              |
//! | `face_across` (private)               | `sm_FaceAcross`                                   |
//! | [`OffsetFacesExecutive::move_faces`]  | `OffsetFaces` step 4 (the faces moved)            |
//! | [`OffsetFacesExecutive::reblend`]     | `OffsetFaces` step 5 (the sharp edges blended again) |
//! | [`OffsetFacesExecutive::take_off`]    | `OffsetFaces` step 3 (the blends taken off)       |
//! | [`OffsetFacesExecutive::offset_faces`] | `OffsetFaces`                                    |
//! | [`OffsetFacesExecutive::move_onto`]   | (not in the fork) `OffsetFaces` with step 4 a move onto given surfaces |
//! | [`OffsetFacesExecutive::move_draft_onto`] | (not in the fork) Draft rim-transition dispatch |
//!
//! Deviations:
//! - **Moves onto given surfaces** (not in the fork): a draft's faces go onto the surfaces it
//!   gives them ([`OffsetFacesExecutive::move_onto`]), the blends on them following through
//!   steps 1 to 6 as a face offset's do; each moved face carries a [`MARK_ONTO`] code naming
//!   its surface, so a piece of it the removals leave goes onto the same one.
//!   A plane a face goes onto is continued, before step 4, over the extent the face's own
//!   plane has once its blends are off, or once a feature the move passes whole is off
//!   (`continued_as_far`): the surface given was made from the face before, and a plane made
//!   only as far as its face (an extruded profile's side) would stop short of where the face
//!   grew to.
//! - **Scope.** The marks, the collection of the followed blends, the
//!   kept attributes and their restoring (steps 1, 2 and 6 of `OffsetFaces`), the move
//!   (step 4), the re-blend (step 5), taking the blends off (step 3) and `OffsetFaces`.
//! - **Mitred groups.** Blends that meet each other at their ends come off together
//!   through [`FeatureExecutive`] (`SM_RB_EXTEND_SURFACE`), as in the fork. The fork's
//!   `DoDefeature` always succeeds and hands back the base B-rep itself, so only
//!   `GetBaseWasApplied` is tested. The fork's taking the B-rep in afresh (its copy
//!   constructor, `RemoveAllTopology`, `MergeBrep`) goes through the boolean merge's
//!   arena-store wrappers, which carry the marks with the copy as `SM_AB_COPY` does.
//!   Besides planes, a face round a group may lie on a whole sphere (#22811): the group's
//!   edges then lie on that sphere's own surface, so the extension is never what the
//!   result keeps. Blends of one group that come off onto the same sharp edge (the halves
//!   of a round split where its rim was split) put back one blend on it. Not in the
//!   fork (#22810): a face round a group may also lie on a cone or cylinder, which the
//!   defeature continues on its own analytic surface; and a blend alone that neither
//!   removal takes (a hole, a notch or a boss's wall cutting its rails or ends) comes off
//!   the same way, as a group of one, its own seam no edge to another face.
//!   Nor in the fork (#18277): a contact line the blend's own seam splits into two edges
//!   (a rim round's circle starts away from the hole that cuts it) is one rail
//!   (`one_line_rail`). Nor (solidcraft#38796): the fork blends every edge where such a
//!   blend's two faces meet once it is off, also one where they met before, which was sharp
//!   (the other stretch of a rim two notches cut). That edge stays sharp (`sharp_edges_of`), and
//!   a blend that ends part way along such an edge is refused: put back, it would not end there.
//! - **A round that rolls onto the next round** (not in the fork, tangency-labs/solidcraft#39065):
//!   with no flat left between the two, the sharp edge the first one hides lies past the end of the
//!   second one's cylinder as its face was made. Where neither the exact removal nor the defeature
//!   takes such a round off, the cylinder is carried on round its axis to that edge and the exact
//!   removal made again ([`FilletRemoval::set_continue_cylinders`]).
//! - **Features standing on a blend** (not in the fork, #22810): a boss or pad standing on a
//!   moved plane across the contact line of a round on it, its underside on that plane
//!   overhanging the round, comes off first (the defeature, its footprint capped with the
//!   plane on both sides), the faces move with their blends as without it, and it is joined
//!   back on, its underside moved with the plane: the body as modelled with the round before
//!   the feature ([`OffsetFacesExecutive::offset_faces`]). A move onto given surfaces
//!   ([`OffsetFacesExecutive::move_onto`], #24990) takes off the same way a boss or pad
//!   standing on a plane that stays, across the contact line of a round between it and a
//!   moved face (a boss on a block's rounded top edge, the sides drafted), and joins it back
//!   on where it was. A feature standing on a plane the move turns is still refused, as a
//!   contact line in pieces. Nor in the fork (#25310): a feature standing wholly on such a
//!   plane that the round, put back beside the face's new surface, will reach (the sides lean
//!   in under a boss near the rim) comes off and goes back on the same way
//!   (`reached_features`, `round_reaches`); taking it off or putting it back failing, the
//!   move goes as without it (the body rolled back), so it never refuses a move that builds.
//! - **A round over a blend's end** (not in the fork, tangency-labs/solidcraft#39443): where the
//!   foot round of a boss runs over a plate's rounded corner, the corner ends on that round, which
//!   cannot be continued exactly. A move refused for that is made again with such rounds off too,
//!   put back after the corners (`follow_with_rounds_over_ends`).
//! - **Holes through a moved plane** (not in the fork, #24675): where a move with a plain hole
//!   opening on a moved plane or its round refuses (a cone's top raised until its narrowing
//!   wall passes through the hole, so the hole's rim and the top's outer rim cross), the move
//!   is made again from the body as it was: the blends taken off, the hole filled (its mouth
//!   capped with the plane), the faces moved and the blends put back, and the hole drilled
//!   again from its floor up past the plane's new place (`holes`). A plain hole is one
//!   cylinder wall about an axis along the plane's normal and one flat floor. That failing
//!   too, the first refusal stands.
//! - **A flat and its cut fillets moved as one** (not in the fork, solidcraft#38382): where a
//!   slot or a notch cuts the fillet in an inside corner of a flat face, so that it cannot be
//!   taken off and put back, the face moved straight out or in takes the pieces of fillet beside
//!   it along without changing the topology ([`slide_with_fillets`]). Only where every other
//!   face near the space swept is a plane or cylinder parallel to the move.
//! - **Cached topology.** After each removal and before [`OffsetFacesExecutive::offset_faces`]
//!   returns, the port's cached topology fields are refreshed (upstream has none).
//! - **"Moved no face".** The fork marks the new surfaces and, after the local operation,
//!   asks whether some face's surface carries the mark. Surfaces here carry no attributes,
//!   and the local operation's extended offset copies them, so a face is taken to lie on a
//!   new surface when nine points of its surface over its UV domain drop onto that
//!   surface within the B-rep's tolerance.
//! - **Not exact.** The fork's fillet executive can fail with `SM_FILERR_NOT_EXACT`
//!   (`SM_OFR_NOT_EXACT` then); the port's has no such code, so that branch of step 5
//!   is never taken.
//! - **The local operation** runs with notification identities of its own
//!   ([`local_operation_simple`]), as the fork calls it on the B-rep directly.
//! - **Marks.** `SmFollowedBlendMark` is an application attribute
//!   ([`crate::geom::attribute::AttributeHandlers`]) whose merge unions the two objects'
//!   codes, as the fork's `Merge`. A code added to an object that already has a mark
//!   replaces the mark by one with the code appended (the fork appends in place); marks are
//!   only looked up by id.
//! - **Kept attributes** are owned copies ([`Attribute::make_copy`]) instead of heap
//!   pointers freed by a scope guard.
//! - **A removal that fails part way** (it deleted the blend face, then failed) is
//!   refused [`OffsetFacesRefusal::Unsupported`] at once; the fork goes on with the
//!   blend's dead face.
//! - **Refusals** return [`OffsetFailure::FacesMoveRefused`] (`SM_ERR`) with the refusal, and
//!   its reason on the executive, as the fork's `Refuse` returns `SM_ERR`.
//! - **Failures** (#15034) keep the fork's statuses and are named: a blend whose rail has no
//!   face across it ([`OffsetFailure::BlendRailWithoutSupport`]) or whose section is not
//!   found ([`OffsetFailure::BlendSectionNotFound`]), a moved face whose offset collapses
//!   ([`OffsetFailure::MoveCollapses`]), the caller's body as supplied (an edge with no curve,
//!   a face with no surface or no outer face use), the caller's arguments (no face, a zero
//!   distance, a followed blend not as `collect` made it); a step that fails through the
//!   kernel's fault is an [`OffsetFailure::Defect`] whose reason (one of the named `const`s)
//!   says why. A put-back the fillet
//!   executive fails for a reason other than room also records
//!   [`OffsetFacesRefusal::NotPutBack`] (the fork returns the status untyped), keeping
//!   the fillet's status; so does a put-back whose stitched result leaves a closed solid
//!   open (WR-212, as the public edge-fillet wrappers refuse it).
//! - **Closed walls.** 9504880's removal of the edges between a moved face and one that
//!   stayed on one surface (WR-566 addendum): a face is on a new surface there when it is
//!   a moved face ([`MARK_MOVED`]) lying on one.
//! - **A move past a closing face** (not in the fork): planes moved past a plane face beside
//!   them that closes to nothing on the way move to where it closes first, then on
//!   ([`OffsetFacesExecutive::move_faces`]); at most the body's face count of passes.
//! - No recursion.

use crate::blend::band_islands::{holds_more, lost_island, watch_islands, WatchedIsland};
use crate::blend::feature_executive::{
    defeature_and_rebuild, is_open_base_refusal, remove_patch_rims, FeatureExecutive,
    RebuildBrepType,
};
use crate::blend::fillet_executive::p1::is_radius_supported;
use crate::blend::fillet_executive::session::{sized_failure, FilletSession};
use crate::blend::fillet_executive::supported::SUPPORTED_TOLERANCES;
use crate::blend::fillet_geom::p1::FilletErrorType;
use crate::blend::fillet_removal::ring::RingFilletRemoval;
use crate::blend::fillet_removal::{CylinderEnd, FilletRemoval};
use crate::blend::fillet_section::station::as_b_spline;
use crate::blend::fillet_solver::p1::FilletSolverType;
use crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use crate::blend::identify_fillet::{identify_fillet, FilletIdentification, IdentifyFilletOptions};
use crate::blend::past_opening::same_implicit;
use crate::boolean::api_brep::boolean_union;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::CurveKind;
use crate::error::offset::OffsetFailure;
use crate::error::{
    EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_INVALID_INPUT, SM_ERR_NULL_POINTER,
};
use crate::query::api_queries::face_get_boundary_loops;
use std::collections::{BTreeMap, BTreeSet};

use crate::geom::attribute::{
    ids, ApplicationValue, Attribute, AttributeHandle, AttributeHandlers, AttributeValue,
    AttributeView, Behavior, ObjectKey, Placement,
};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::geom::Rectangle;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::nurbs::srf_tool::p1::extract_patch;
use crate::offset::offset_executive::consumed;
use crate::offset::offset_executive::p2::{
    local_operation_moved, local_operation_simple, local_operation_simple_swallowing,
};
use crate::offset::offset_geometry_creation::{FaceOffsetBrep, OffsetGeometryCreation};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::offset_definition::sheet_bound;
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::plane::Plane;
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::surface::procedural_blend::ProceduralBlend;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::local_operation;
use crate::topology::brep::p5::{
    remove_splits_of_one_surface, remove_topological_edges_and_vertices, stitch_and_orient,
    StitchAndOrientOptions,
};
use crate::topology::brep::seam_turn::{join_across_seam, seam_split};
use crate::topology::brep::validation::assert_valid;
use crate::topology::edgeuse::p1::{edge_is_lamina, primary_edgeuse};
use crate::topology::edgeuse::p3::normalized_evaluate;
use crate::topology::proto_topology::p1::CopyBrepMap;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, VertexId};

use self::sheet_shape::SheetShape;

mod cut_rounds;
mod edge_rests;
mod holes;
pub mod lumps;
mod pockets;
pub mod sheet_shape;
mod slide;
mod split_rounds;
mod stretch;
mod through_holes;

pub use crate::error::offset::OffsetFacesRefusal;
pub use edge_rests::{may_rest_on_edges, rounds_left_on_edges};
pub use slide::{fillet_cut_free, slide_with_fillets};
pub use through_holes::close_openings;

const OP: &str = "offset::offset_faces";

/// The face move's failure for `cause`, with the status of the cause (that of the site it
/// replaced: `SM_ERR`, or `SM_ERR_NULL_POINTER` for an `NER`).
#[track_caller]
fn failed(cause: OffsetFailure) -> SolidError {
    Failure::new(OP, cause).into_error()
}

/// A defect of the face move ([`OffsetFailure::Defect`]) with `status`, the status of the
/// site it replaced (`SM_ERR_NULL_POINTER` for an `NER`).
#[track_caller]
fn defect(why: &'static str, status: i32) -> SolidError {
    Failure::new(OP, OffsetFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// `index` (of a slice, so below `isize::MAX`, and so an exact `i64` on every target) as a
/// term of a mark code.
const fn code_term(index: usize) -> i64 {
    index as i64
}

// Why each step that fails here is the kernel's fault (`OffsetFailure::Defect`).

/// Why a rail has no primary edge use ([`OffsetFacesExecutive::collect`]).
const RAIL_WITHOUT_PRIMARY_EDGEUSE: &str = "a rail of a followed blend has no primary edge use, \
     though `identify_fillet` took that edge use to name the edge a rail and nothing has changed \
     the body since";
/// Why the moved face's new surface is not in the move's store
/// ([`OffsetFacesExecutive::move_faces`]).
const MOVED_SURFACE_NOT_STORED: &str = "the face move's store does not hold the new surface the \
     face's offset returned, though the store only appends and the handle is the index it \
     appended at";
/// Why a moved face names no surface ([`OffsetFacesExecutive::move_onto`]).
const MOVED_FACE_WITHOUT_SURFACE: &str = "a face to move onto a given surface carries no \
     mark naming the surface, though every face marked to move was marked with its surface and \
     the marks are copied to every piece of a face";
/// Why a move that takes a boss's foot along is refused though it was made.
const HOLE_GONE: &str = "a hole or a pin of the part could be gone after the move";
/// Why a removal names no sharp edge ([`OffsetFacesExecutive::take_off`]).
const REMOVAL_WITHOUT_SHARP_EDGE: &str = "a blend's removal reported success without the sharp \
     edge it replaced the blend with, which every removal that succeeds makes";

/// `s_dTangencyTolDeg`: the tangency tolerance the removals judge rails by
/// (`SmFilletRemoval::CollectFilletTopology`).
pub const TANGENCY_TOL_DEG: f64 = 2.0;

// What a mark says. A face or edge can carry several (a face both blends of a corner roll on).
/// `s_lTarget`: a surface a moved face is to go onto.
pub const MARK_TARGET: i64 = -1;
/// `s_lMoved`: a face to move.
pub const MARK_MOVED: i64 = -3;
/// `s_lBefore`: a face there before the blends were put back; an edge there before a
/// group came off.
pub const MARK_BEFORE: i64 = -2;
/// `s_lStride`: followed blend `i`'s codes are `i * MARK_STRIDE + role`.
pub const MARK_STRIDE: i64 = 64;
/// `s_lSupport`: `+ 0, 1`, the face across rail 0, rail 1.
pub const MARK_SUPPORT: i64 = 0;
/// `s_lSharp`: the sharp edge the blend became.
pub const MARK_SHARP: i64 = 2;
/// `s_lEnd`: `+ k`, the face across the blend's `k`-th other edge (an end face).
pub const MARK_END: i64 = 3;
/// Not in the fork: `- i`, a moved face that goes onto the caller's surface `i`
/// ([`OffsetFacesExecutive::move_onto`]).
pub const MARK_ONTO: i64 = -16;
/// Not in the fork (#24990): a face that stays where it is with a feature standing on it,
/// across a blend that follows a moved face, while the feature is off
/// ([`OffsetFacesExecutive::move_onto`]).
const MARK_STANDS: i64 = -4;
/// Not in the fork (solidcraft#23043): a picked round, to be put back at a new radius
/// ([`OffsetFacesExecutive::picked_rounds`]), while the features standing beside the moved
/// faces are off.
const MARK_PICKED: i64 = -5;

/// The mark of a moved face that goes onto the caller's surface `index`.
const fn onto_code(index: usize) -> i64 {
    MARK_ONTO.saturating_sub(code_term(index))
}

// ---- SmFollowedBlendMark ---------------------------------------------------------------

/// The marks on faces, edges and surfaces for the length of one face move
/// (`SmFollowedBlendMark`, attribute id [`ids::FOLLOWED_BLEND`], `SM_AB_COPY`): which
/// blend each face rolls on, which edge each blend became, which surfaces the moved faces
/// go onto. SMLib hands an attribute on through every split, merge and copy it makes and
/// builds new topology without any; a merge keeps what either object stood for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedBlendMark {
    /// `m_vCodes`.
    pub codes: Vec<i64>,
}

/// The mark found on `obj` in `view` (`On`): the first attribute of the id, when it is a
/// mark.
fn view_mark<'a>(
    view: &AttributeView<'a>,
    obj: ObjectKey,
) -> Option<(AttributeHandle, &'a FollowedBlendMark)> {
    let (h, a) = view.find_attribute(obj, ids::FOLLOWED_BLEND)?;
    a.application_value::<FollowedBlendMark>().map(|m| (h, m))
}

impl AttributeHandlers for FollowedBlendMark {
    /// `Merge(pA, pB, pResult)`: every code of either object's mark added to the result.
    fn merge(
        &self,
        view: &AttributeView<'_>,
        orig1: ObjectKey,
        orig2: ObjectKey,
        merged: ObjectKey,
    ) -> Result<Vec<Placement>> {
        let mut all = Vec::new();
        for x in [orig1, orig2] {
            if let Some((_, m)) = view_mark(view, x) {
                all.extend(m.codes.iter().copied());
            }
        }
        if all.is_empty() {
            return Ok(Vec::new());
        }
        // (`Add` for each code: appended to the result's mark, or a new mark)
        let existing = view_mark(view, merged);
        let mut codes = existing.map(|(_, m)| m.codes.clone()).unwrap_or_default();
        for code in all {
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
        Ok(match existing {
            Some((handle, _)) => vec![Placement::Edit {
                handle,
                value: AttributeValue::Application(ApplicationValue::new(Self { codes })),
            }],
            None => vec![Placement::Add {
                on: merged,
                attribute: Self::attribute(codes),
            }],
        })
    }
}

impl FollowedBlendMark {
    /// A mark holding `codes`.
    #[must_use]
    pub fn attribute(codes: Vec<i64>) -> Attribute {
        Attribute::application(ids::FOLLOWED_BLEND, Behavior::Copy, Self { codes })
    }

    /// `On(pX)`: the mark of `e` (the first attribute of the id, when it is a mark).
    #[must_use]
    pub fn on(b: &Brep, e: EntityRef) -> Option<(AttributeHandle, &Self)> {
        let (h, a) = b
            .entity_attributes(e)
            .into_iter()
            .find(|(_, a)| a.attribute_id() == ids::FOLLOWED_BLEND)?;
        a.application_value::<Self>().map(|m| (h, m))
    }

    /// `Has(pX, lCode)`.
    #[must_use]
    pub fn has(b: &Brep, e: Option<EntityRef>, code: i64) -> bool {
        e.and_then(|e| Self::on(b, e))
            .is_some_and(|(_, m)| m.codes.contains(&code))
    }

    /// `Add(pX, lCode)`: `code` added to `e`'s mark, or a new mark (nothing for `None`).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dead entity.
    pub fn add(b: &mut Brep, e: Option<EntityRef>, code: i64) -> Result<()> {
        let Some(e) = e else {
            return Ok(());
        };
        if Self::has(b, Some(e), code) {
            return Ok(());
        }
        let mut codes = Vec::new();
        if let Some((h, m)) = Self::on(b, e) {
            codes.clone_from(&m.codes);
            b.remove_attribute(e, h)?;
        }
        codes.push(code);
        b.add_attribute(e, Self::attribute(codes))?;
        Ok(())
    }

    /// `Clear(pX)`: `e`'s mark removed.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dead entity.
    pub fn clear(b: &mut Brep, e: EntityRef) -> Result<()> {
        if let Some((h, _)) = Self::on(b, e) {
            b.remove_attribute(e, h)?;
        }
        Ok(())
    }

    /// (not in the fork, tangency-labs/solidcraft#39443) `code` removed from `e`'s mark, its other
    /// codes kept.
    ///
    /// # Errors
    ///
    /// Those of [`Self::add`] and [`Self::clear`].
    fn take_back(b: &mut Brep, e: EntityRef, code: i64) -> Result<()> {
        if !Self::has(b, Some(e), code) {
            return Ok(());
        }
        let codes = Self::on(b, e).map(|(_, m)| m.codes.clone());
        Self::clear(b, e)?;
        for c in codes.into_iter().flatten().filter(|&c| c != code) {
            Self::add(b, Some(e), c)?;
        }
        Ok(())
    }

    /// `SmBrep::RemoveAttributeFromTopology(SM_AI_FOLLOWED_BLEND)`: every mark of the
    /// B-rep's topology removed.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::remove_attribute`].
    pub fn remove_from_topology(b: &mut Brep) -> Result<()> {
        for e in b.attributed_entities() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(e)
                .into_iter()
                .filter(|(_, a)| a.attribute_id() == ids::FOLLOWED_BLEND)
                .map(|(h, _)| h)
                .collect();
            for h in marks {
                b.remove_attribute(e, h)?;
            }
        }
        Ok(())
    }
}

// ---- kept attributes -------------------------------------------------------------------

/// `sm_Keep`: copies of `e`'s attributes that are copied with it (`SM_AB_COPY`,
/// `SM_AB_STANDALONE_COPY`: history tags are), the marks left out.
fn keep(b: &Brep, e: EntityRef) -> Vec<Attribute> {
    b.entity_attributes(e)
        .into_iter()
        .filter(|(_, a)| a.attribute_id() != ids::FOLLOWED_BLEND && a.behavior().is_copy())
        .map(|(_, a)| a.make_copy())
        .collect()
}

/// `sm_Put`: the kept attributes put on `e`, replacing any it has of the same ids.
fn put(b: &mut Brep, kept: &[Attribute], e: Option<EntityRef>) -> Result<()> {
    let Some(e) = e else {
        return Ok(());
    };
    for a in kept {
        let old = b
            .entity_attributes(e)
            .into_iter()
            .find(|(_, x)| x.attribute_id() == a.attribute_id())
            .map(|(h, _)| h);
        if let Some(h) = old {
            b.remove_attribute(e, h)?;
        }
        b.add_attribute(e, a.make_copy())?;
    }
    Ok(())
}

/// `sm_FaceAcross`: the face across `e` from `f` (a manifold edge), or `None`.
fn face_across(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<FaceId>> {
    let faces = edge::faces(b, e, None)?;
    Ok(match faces.as_slice() {
        [a, c] if *a == f => Some(*c),
        [a, c] if *c == f => Some(*a),
        _ => None,
    })
}

/// Why [`OffsetFacesExecutive::take_off`] refuses a surface body's blend before the move.
const BLEND_AT_FREE_EDGE: &str = "a round on a moved face ends at a free edge of the surface \
                                  body; delete the round, move the face, then add the round again";

/// `GetEdges` of a face.
fn face_edges(b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    crate::topology::face::p4::edges(b, f, None, false, None)
}

/// Not in the fork: `f` and the faces within two edges of it, across its edges and then across
/// theirs: after a move with its rounds following, the face, its rounds, and the faces that
/// grew to meet them.
///
/// # Errors
///
/// Those of the topology queries.
fn reaching_faces(b: &Brep, f: FaceId) -> Result<Vec<FaceId>> {
    let mut out = vec![f];
    let mut ring = vec![f];
    for _ in 0..2 {
        let mut next = Vec::new();
        for &g in &ring {
            for e in face_edges(b, g)? {
                if let Some(h) = face_across(b, e, g)? {
                    if !out.contains(&h) {
                        out.push(h);
                        next.push(h);
                    }
                }
            }
        }
        ring = next;
    }
    Ok(out)
}

/// Not in the fork: the trims of the faces across the edges of `faces` (outside `faces`)
/// made again where they are missing. Clearing a face's trims
/// ([`crate::topology::trimming_tools::clear_uv_trim_curves`]) clears every use of its
/// edges, the uses on the faces across them too, and making the face's trims again makes
/// only its own: a face across keeps its surface and its edge, so its trim is made again on
/// them as it was (`create_uv_trim_curves` makes only the uses that have none), as the
/// exact-edge pass does for every face of an edge it changes. `adjust_tolerances` as for
/// the faces themselves.
///
/// # Errors
///
/// Those of the topology queries and of the trims.
fn retrim_faces_across(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    adjust_tolerances: bool,
) -> Result<()> {
    let mut across = Vec::new();
    for &f in faces {
        for e in face_edges(b, f)? {
            for g in edge::faces(b, e, None)? {
                if !faces.contains(&g) && !across.contains(&g) {
                    across.push(g);
                }
            }
        }
    }
    for g in across {
        crate::topology::face::p3::create_uv_trim_curves(k, b, g, adjust_tolerances, None)?;
    }
    Ok(())
}

/// The tolerance of each vertex, then of each edge, of `b`, in list order.
///
/// # Errors
///
/// Those of the vertex and edge lookups.
fn tolerances(b: &Brep) -> Result<Vec<f64>> {
    let mut out = Vec::new();
    for &v in b.vertex_list() {
        out.push(b.vertex(v)?.tolerance);
    }
    for &e in b.edge_list() {
        out.push(b.edge(e)?.tolerance);
    }
    Ok(out)
}

/// (not in the fork, tangency-labs/solidcraft#36575) Joins the faces the take-off extended
/// across the edges not in `keep`, by the join every other removal uses, and keeps that only
/// where it leaves no split of one surface: where the wider join
/// ([`remove_splits_of_one_surface`]) finds no two faces more to join on a copy of the result.
/// Returns whether it was kept; if not, `b` is as it came in. An error other than a
/// cancellation of the first join is a split left, one of the second is none found.
///
/// # Errors
///
/// A cancellation or an unported call; those of the copies and the topology queries.
fn joined_without_splits(k: &mut Kernel, b: &mut Brep, keep: &[EdgeId]) -> Result<bool> {
    let joined = b.with_rollback(
        |b| {
            remove_topological_edges_and_vertices(k, b, Some(keep), None)?;
            let faces = crate::topology::brep::p1::faces(b, None)?.len();
            let mut probe = b.clone_standing_for_self()?;
            match remove_splits_of_one_surface(k, &mut probe, Some(keep), None) {
                Ok(()) => Ok(crate::topology::brep::p1::faces(&probe, None)?.len() == faces),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(true),
            }
        },
        |r| matches!(r, Ok(true)),
    );
    Ok(crate::error::ignored(joined)?.unwrap_or(false))
}

/// (not in the fork, #22810) One contact line of `blend` from `pieces`, the outer-loop edges
/// `IdentifyFillet` found on one of its rails: the first piece, standing for them all, when
/// it is the only one, or when every piece has the same face across and the pieces join one
/// another only at vertices where nothing else meets but the blend's own seam (an edge whose
/// only face is the blend), into one connected line. That is a contact line a feature
/// standing on the blend cut, once the feature is taken off and its footprint run into the
/// face across (the pieces' curves are two representations of one line, so the vertex
/// between them stays), or one the blend's seam splits where it ends on it. `None` for
/// pieces that are not one line so split (cut apart by a face standing on the blend, or
/// meeting where another edge does).
///
/// # Errors
///
/// Those of the topology queries.
fn one_line_rail(b: &Brep, blend: FaceId, pieces: &[EdgeId]) -> Result<Option<EdgeId>> {
    let Some((&first, rest)) = pieces.split_first() else {
        return Ok(None);
    };
    if rest.is_empty() {
        return Ok(Some(first));
    }
    let support = face_across(b, first, blend)?;
    if support.is_none() {
        return Ok(None);
    }
    for &piece in rest {
        if face_across(b, piece, blend)? != support {
            return Ok(None);
        }
    }
    // the blend's own seam
    let mut seams = Vec::new();
    for e in face_edges(b, blend)? {
        let on = edge::faces(b, e, None)?;
        if !on.is_empty() && on.iter().all(|&f| f == blend) {
            seams.push(e);
        }
    }
    let mut ends = Vec::new();
    for &piece in pieces {
        let (s, t) = edge::start_end_vertices(b, piece)?;
        let (Some(s), Some(t)) = (s, t) else {
            return Ok(None);
        };
        ends.push((piece, [s, t]));
    }
    // every join one where only the two pieces meet (and the seam may end), and the pieces
    // one line through the joins (from the first)
    let mut joined: Vec<bool> = (0..ends.len()).map(|i| i == 0).collect();
    let mut grew = true;
    while grew {
        grew = false;
        for (i, (a_edge, a)) in ends.iter().enumerate() {
            for (j, (c_edge, c)) in ends.iter().enumerate().skip(i + 1) {
                for v in a.iter().filter(|v| c.contains(v)) {
                    let at = vertex::edges(b, *v, None)?;
                    let only_these = at
                        .iter()
                        .all(|e| e == a_edge || e == c_edge || seams.contains(e));
                    if !only_these {
                        return Ok(None);
                    }
                    let is = |x: usize| joined.get(x).copied().unwrap_or(false);
                    if is(i) != is(j) {
                        for x in [i, j] {
                            if let Some(slot) = joined.get_mut(x) {
                                *slot = true;
                            }
                        }
                        grew = true;
                    }
                }
            }
        }
    }
    Ok(joined.iter().all(|&j| j).then_some(first))
}

/// (not in the fork, tangency-labs/solidcraft#39443) [`one_line_rail`], where the round runs over
/// the rounds `over`, taken off with it, too: the foot round of a boss whose contact line with a
/// plate's top is cut where it runs over the plate's rounded corner. Its pieces have one face
/// across, and the blend's edges with the faces of `over` lead from each to the next: with those
/// rounds off, the line goes on between them.
///
/// # Errors
///
/// Those of the topology queries.
fn rail_over(
    b: &Brep,
    blend: FaceId,
    pieces: &[EdgeId],
    over: &[FaceId],
) -> Result<Option<EdgeId>> {
    let whole = one_line_rail(b, blend, pieces)?;
    let (None, Some((&first, rest)), false) = (whole, pieces.split_first(), over.is_empty()) else {
        return Ok(whole);
    };
    let support = face_across(b, first, blend)?;
    let mut left = Vec::new();
    for &piece in rest {
        if support.is_none() || face_across(b, piece, blend)? != support {
            return Ok(None);
        }
        left.push((piece, true));
    }
    for e in face_edges(b, blend)? {
        if face_across(b, e, blend)?.is_some_and(|f| over.contains(&f)) {
            left.push((e, false));
        }
    }
    // from the first piece, on along the pieces and the edges between them
    let mut reached = end_vertices(b, first)?;
    loop {
        let mut next = None;
        for &(e, _) in &left {
            if end_vertices(b, e)?.iter().any(|v| reached.contains(v)) {
                next = Some(e);
                break;
            }
        }
        let Some(e) = next else {
            break;
        };
        left.retain(|&(x, _)| x != e);
        reached.extend(end_vertices(b, e)?);
    }
    Ok((!left.iter().any(|&(_, piece)| piece)).then_some(first))
}

// ---- SmFollowed ------------------------------------------------------------------------

/// One blend that follows a moved face (`SmFollowed`).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the fork's record, and what a blend is
pub struct Followed {
    /// `pBlend`: the blend face (until it is taken off).
    pub blend: Option<FaceId>,
    /// `aRails`.
    pub rails: [Option<EdgeId>; 2],
    /// (not in the fork) The rails' other pieces, where a contact line is split into
    /// edges: rails too, never end edges.
    pub rail_pieces: Vec<EdgeId>,
    /// `eSolver`: [`FilletSolverType::ConstRadius`] or [`FilletSolverType::ConstDist`].
    pub solver: FilletSolverType,
    /// `dSize`: the radius, or the chord.
    pub size: f64,
    /// `sFaceAttrs`: the blend face's attributes, kept.
    pub face_attrs: Vec<Attribute>,
    /// `aRailAttrs`.
    pub rail_attrs: [Vec<Attribute>; 2],
    /// `sSeamAttrs`: its seam's.
    pub seam_attrs: Vec<Attribute>,
    /// `vEndAttrs`: its `k`-th other edge's (with the face [`MARK_END`] `+ k`).
    pub end_attrs: Vec<Vec<Attribute>>,
    /// `vEndAcross`: the followed blend across that edge, or `None` (`-1`).
    pub end_across: Vec<Option<usize>>,
    /// `bTakenOff`.
    pub taken_off: bool,
    /// (not in the fork, tangency-labs/solidcore#3755) For a ball corner: the moved face
    /// the ball touches at one point, its second support; `rails[1]` is then `None`.
    pub corner_on: Option<FaceId>,
    /// (not in the fork, tangency-labs/solidcraft#39443) Where its face lay ([`edges_middle`]),
    /// for a round taken off as it runs over a blend's end: it can be one of the pieces of a round
    /// that goes back on as one.
    pub at: Option<crate::math::Point3>,
    /// (not in the fork, tangency-labs/solidcraft#41009) An equal chamfer round a boss's foot
    /// ([`foot_chamfer`]): put back with a straight section, `size` its chord.
    pub chamfer: bool,
    /// (not in the fork) A chamfer with equal setbacks held all along it ([`held_chamfer`]): put
    /// back so, `size` its setback.
    pub held: bool,
    /// (not in the fork, tangency-labs/solidcraft#41009) Whether the faces it rolls on meet at a
    /// right angle or wider: a corner's round, no lug's tip.
    pub at_corner: bool,
    /// (not in the fork, tangency-labs/solidcraft#39065) Where the cylinder across each rail ended,
    /// for a round taken off with those carried on under it.
    pub carried_on: [Option<CylinderEnd>; 2],
}

/// (not in the fork, tangency-labs/solidcraft#39443) The mean of the middles of `f`'s edges.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn edges_middle(k: &Kernel, b: &Brep, f: FaceId) -> Result<crate::math::Point3> {
    let (mut x, mut y, mut z, mut count) = (0.0, 0.0, 0.0, 0.0);
    for e in face_edges(b, f)? {
        let p = Stretch::of(b, e)?.middle(k)?;
        x += p.x;
        y += p.y;
        z += p.z;
        count += 1.0;
    }
    let count = f64::max(count, 1.0);
    Ok(crate::math::Point3::new(x / count, y / count, z / count))
}

impl Followed {
    /// (not in the fork, tangency-labs/solidcraft#39443) Its faces and edges under the ids `now`
    /// gives them; those it gives none are gone.
    fn renumber(&mut self, now: impl Fn(EntityRef) -> Option<EntityRef>) {
        let face = |f: Option<FaceId>| match now(EntityRef::Face(f?)) {
            Some(EntityRef::Face(f)) => Some(f),
            _ => None,
        };
        let edge = |e: EdgeId| match now(EntityRef::Edge(e)) {
            Some(EntityRef::Edge(e)) => Some(e),
            _ => None,
        };
        self.blend = face(self.blend);
        self.corner_on = face(self.corner_on);
        self.rails = self.rails.map(|e| e.and_then(edge));
        self.rail_pieces = self.rail_pieces.iter().filter_map(|&e| edge(e)).collect();
    }
}

/// (not in the fork, tangency-labs/solidcraft#41009) The chamfer `f` round the foot of a boss, or
/// the mouth of a bore, as a blend to take off and put back: a cone between a cylinder and a plane
/// square to the cylinder's axis, as far along the one as along the other. Its contact lines may be
/// cut by the rounds `over` ([`rail_over`]). `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn foot_chamfer(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    over: &[FaceId],
    tol: f64,
) -> Result<Option<Followed>> {
    match crate::topology::face::p2::surface(b, f)?.map(Surface::kind) {
        Some(SurfaceKind::Cone(c)) if !c.is_cylinder() => {}
        _ => return Ok(None),
    }
    let edges = face_edges(b, f)?;
    let mut wall = None;
    for &e in &edges {
        let Some(across) = face_across(b, e, f)? else {
            continue;
        };
        if let (
            false,
            Some(Level::Cylinder {
                origin,
                axis,
                radius,
                ..
            }),
        ) = (over.contains(&across), level(k, b, across)?)
        {
            wall = Some((across, origin, axis, radius));
            break;
        }
    }
    let Some((wall, origin, axis, radius)) = wall else {
        return Ok(None);
    };
    let square = |p: &consumed::Plane| p.normal.cross(axis).length() <= 1.0e-9;
    let mut floor = None;
    let (mut on_wall, mut on_floor) = (Vec::new(), Vec::new());
    for &e in &edges {
        let Some(across) = face_across(b, e, f)? else {
            continue;
        };
        if across == wall {
            on_wall.push(e);
        } else if let Some(p) = consumed::plane(b, across)?.filter(square) {
            if floor.is_some_and(|(there, _)| there != across) {
                return Ok(None);
            }
            floor = Some((across, p));
            on_floor.push(e);
        }
    }
    let (Some((_, floor)), Some(&high), Some(&low)) = (floor, on_wall.first(), on_floor.first())
    else {
        return Ok(None);
    };
    let from = |e: EdgeId| -> Result<crate::math::Vec3> {
        let p = Stretch::of(b, e)?.middle(k)?;
        Ok(crate::math::Vec3::new(p.x, p.y, p.z))
    };
    let up = floor.normal.dot(from(high)? - floor.origin).abs();
    let out = from(low)? - origin;
    let out = ((out - axis * axis.dot(out)).length() - radius).abs();
    if (up - out).abs() > tol || up <= tol {
        return Ok(None);
    }
    let (Some(rail0), Some(rail1)) = (
        rail_over(b, f, &on_wall, over)?,
        rail_over(b, f, &on_floor, over)?,
    ) else {
        return Ok(None);
    };
    let rail_pieces = on_wall.into_iter().chain(on_floor);
    Ok(Some(Followed {
        blend: Some(f),
        rails: [Some(rail0), Some(rail1)],
        rail_pieces: rail_pieces.filter(|&e| e != rail0 && e != rail1).collect(),
        solver: FilletSolverType::ConstDist,
        size: up * std::f64::consts::SQRT_2,
        face_attrs: Vec::new(),
        rail_attrs: [Vec::new(), Vec::new()],
        seam_attrs: Vec::new(),
        end_attrs: Vec::new(),
        end_across: Vec::new(),
        taken_off: false,
        corner_on: None,
        at: None,
        chamfer: true,
        held: false,
        at_corner: false,
        carried_on: [None; 2],
    }))
}

/// (not in the fork) The setback of the chamfer on the face `f`, where it holds the same setback on
/// both its supports all along (`ChamferDefinition::constant_setback`), and the surface with that
/// definition; `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries.
fn held_setback(b: &Brep, f: FaceId) -> Result<Option<(f64, &ProceduralBlend)>> {
    Ok(
        match crate::topology::face::p2::surface(b, f)?.map(Surface::kind) {
            Some(SurfaceKind::ProceduralBlend(blend)) => blend
                .chamfer()
                .and_then(|c| c.constant_setback())
                .map(|setback| (setback, blend.as_ref())),
            _ => None,
        },
    )
}

/// (not in the fork) The chamfer `f` whose setbacks are held along an edge where the angle between
/// its faces changes (the rim of a hole in a slope), as a blend to take off and put back. Its size
/// is read from its definition, and its rails are the edges on the definition's supports, each a
/// plane, a cylinder, a cone, a sphere or a torus. `None` for any other face, and for a chamfer with
/// a rail in pieces that are no one line ([`one_line_rail`]).
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn held_chamfer(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<Followed>> {
    let Some((setback, blend)) = held_setback(b, f)? else {
        return Ok(None);
    };
    let [Some(first), Some(second)] =
        [0, 1].map(|i| blend.support(i).and_then(AnalyticSupport::of))
    else {
        return Ok(None);
    };
    let supports = [first.implicit(), second.implicit()];
    // (the net lies within its bound of the definition, whose feet lie on the supports)
    let near = tol + blend.def.bound;
    let mut rails = [Vec::new(), Vec::new()];
    for e in face_edges(b, f)? {
        if face_across(b, e, f)?.is_none() {
            return Ok(None);
        }
        let middle = Stretch::of(b, e)?.middle(k)?;
        match supports.each_ref().map(|s| s.distance(middle) <= near) {
            [true, true] => return Ok(None),
            [true, false] => rails[0].push(e),
            [false, true] => rails[1].push(e),
            [false, false] => {}
        }
    }
    let (Some(rail0), Some(rail1)) = (
        one_line_rail(b, f, &rails[0])?,
        one_line_rail(b, f, &rails[1])?,
    ) else {
        return Ok(None);
    };
    Ok(Some(Followed {
        blend: Some(f),
        rails: [Some(rail0), Some(rail1)],
        rail_pieces: rails
            .into_iter()
            .flatten()
            .filter(|&e| e != rail0 && e != rail1)
            .collect(),
        solver: FilletSolverType::ConstDist,
        size: setback,
        face_attrs: Vec::new(),
        rail_attrs: [Vec::new(), Vec::new()],
        seam_attrs: Vec::new(),
        end_attrs: Vec::new(),
        end_across: Vec::new(),
        taken_off: false,
        corner_on: None,
        at: None,
        chamfer: true,
        held: true,
        at_corner: false,
        carried_on: [None; 2],
    }))
}

/// (not in the fork) The chamfers of [`held_chamfer`] that end on a flat face of `moved`, and whether
/// moving by `distance` takes one of those faces away from one of them. That one would have to be
/// carried on past its end, and its surface, a net fitted between its two ends, leaves the size it
/// was made to there. A face that moves towards a chamfer trims it.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn chamfers_ending_on(
    k: &Kernel,
    b: &Brep,
    moved: &[FaceId],
    distance: f64,
    tol: f64,
) -> Result<(Vec<Followed>, bool)> {
    let mut found: Vec<Followed> = Vec::new();
    let mut left_short = false;
    for &flat in moved {
        if consumed::plane(b, flat)?.is_none() {
            continue;
        }
        let Some((at, normal)) = outward_normal(k, b, flat)? else {
            continue;
        };
        for e in face_edges(b, flat)? {
            let Some(across) = face_across(b, e, flat)? else {
                continue;
            };
            if moved.contains(&across) {
                continue;
            }
            let Some(chamfer) = held_chamfer(k, b, across, tol)? else {
                continue;
            };
            let is_rail = chamfer.rails.contains(&Some(e)) || chamfer.rail_pieces.contains(&e);
            let middle = edges_middle(k, b, across)?;
            let middle = crate::math::Vec3::new(middle.x, middle.y, middle.z);
            if is_rail {
                continue;
            }
            left_short |= normal.dot(middle - at) * distance < 0.0;
            if !found.iter().any(|x| x.blend == Some(across)) {
                found.push(chamfer);
            }
        }
    }
    Ok((found, left_short))
}

/// (not in the fork) The planes of the flat faces of `b`, each as a point and the outward normal, those
/// of `moved` moved by `distance`: every plane a flat face can lie on once they have moved.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn planes_after(
    k: &Kernel,
    b: &Brep,
    moved: &[FaceId],
    distance: f64,
) -> Result<Vec<[crate::math::Vec3; 2]>> {
    let mut planes = Vec::new();
    for f in crate::topology::brep::p1::faces(b, None)? {
        if consumed::plane(b, f)?.is_none() {
            continue;
        }
        if let Some((at, normal)) = outward_normal(k, b, f)? {
            let by = if moved.contains(&f) { distance } else { 0.0 };
            planes.push([at + normal * by, normal]);
        }
    }
    Ok(planes)
}

/// Whether the face `f` can be a foot's round (`false`: a torus, or a round of a circle class kept
/// by its definition) or its chamfer (`true`: a cone); `None` for a face on any other surface.
///
/// # Errors
///
/// Those of reading the round's arc.
fn foot_like(b: &Brep, f: FaceId) -> Result<Option<bool>> {
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    Ok(match surface.kind() {
        SurfaceKind::Cone(c) if !c.is_cylinder() => Some(true),
        SurfaceKind::Torus(_) => Some(false),
        _ => crate::surface::procedural_blend::exact::circle_round_torus(surface)?.map(|_| false),
    })
}

/// (not in the fork, tangency-labs/solidcraft#39443) How many feet of bosses hang over an edge of
/// the plate they stand on: a round or a chamfer round the foot, a torus or a cone beside a
/// cylinder, with the plate's face beside it and, on the same plane, a face that looks the other
/// way, the foot's own underside. A foot made there would be cut by the plate's side.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn hanging_feet(k: &Kernel, b: &Brep) -> Result<usize> {
    let tol: f64 = b.tolerance();
    let mut hanging = 0;
    for f in crate::topology::brep::p1::faces(b, None)? {
        let Some(chamfer) = foot_like(b, f)? else {
            continue;
        };
        let mut planes = Vec::new();
        let mut on_boss = !chamfer;
        for g in neighbours(b, f)? {
            if consumed::plane(b, g)?.is_some() {
                planes.extend(outward_normal(k, b, g)?);
            } else {
                on_boss |= matches!(level(k, b, g)?, Some(Level::Cylinder { .. }));
            }
        }
        let against = |(at, n): &(crate::math::Vec3, crate::math::Vec3)| {
            planes.iter().any(|(there, m)| {
                n.dot(*m) < 0.0
                    && n.cross(*m).length() <= 1.0e-9
                    && n.dot(*at - *there).abs() <= tol
            })
        };
        if on_boss && planes.iter().any(against) {
            hanging += 1;
        }
    }
    Ok(hanging)
}

/// (not in the fork, tangency-labs/solidcraft#41187) Whether the round `corner` ends on the foot of
/// a boss: a round or a chamfer, a torus or a cone, between a plane and a cylinder that stands on it
/// square. The rim of a lug's tip is no such foot: the cylinder beside it is the tip itself.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn ends_on_foot(k: &Kernel, b: &Brep, corner: FaceId) -> Result<bool> {
    for f in neighbours(b, corner)? {
        if foot_like(b, f)?.is_none() {
            continue;
        }
        let (mut planes, mut bosses) = (Vec::new(), Vec::new());
        for g in neighbours(b, f)?.into_iter().filter(|&g| g != corner) {
            match level(k, b, g)? {
                Some(Level::Plane(p)) => planes.push(p.normal),
                Some(Level::Cylinder { axis, sign, .. }) if sign > 0.0 => bosses.push(axis),
                _ => {}
            }
        }
        let stands = |axis: &crate::math::Vec3| {
            planes
                .iter()
                .any(|normal| normal.cross(*axis).length() <= 1.0e-9)
        };
        if bosses.iter().any(stands) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not in the fork (tangency-labs/solidcraft#37278): [`identify_fillet`], asked again of a face it
/// finds no fillet with the face's surface trimmed to the face ([`trimmed_fillet`]).
///
/// # Errors
///
/// Those of [`identify_fillet`]; a cancellation of the trim.
fn identify_round(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    options: &IdentifyFilletOptions,
) -> Result<FilletIdentification> {
    let whole = identify_fillet(k, b, f, options)?;
    if whole.is_fillet {
        return Ok(whole);
    }
    Ok(trimmed_round(k, b, f, options)?.unwrap_or(whole))
}

/// [`trimmed_fillet`], the surface left as it was where that finds none or fails.
///
/// # Errors
///
/// A cancellation of the trim.
fn trimmed_round(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    options: &IdentifyFilletOptions,
) -> Result<Option<FilletIdentification>> {
    let trimmed = b.with_rollback(
        |b| trimmed_fillet(k, b, f, options),
        |r| matches!(r, Ok(Some(_))),
    );
    match trimmed {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        found => found,
    }
}

/// `f` as a fillet once its surface is trimmed to it, or `None`. [`identify_fillet`] looks for the
/// two contact lines at the ends of the surface, and a round's surface can run on past them: a
/// sheet metal bend's cylinder does where the bend was cut from a longer one, and a cylinder joined
/// to a corner is whole. Such a round was no blend to the move, which left it where it was. The
/// trimmed surface is the same one over less of its domain.
///
/// A piece of a split cylinder or cone, trimmed to itself, also ends at two tangent edges, but the
/// face past them is another piece of its own surface ([`on_target`]): it rolls on nothing there
/// and is no fillet.
///
/// # Errors
///
/// Those of [`identify_fillet`] and the trim. The caller rolls the trim back.
fn trimmed_fillet(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    options: &IdentifyFilletOptions,
) -> Result<Option<FilletIdentification>> {
    let own = match crate::topology::face::p2::surface(b, f)? {
        Some(s) if !matches!(s.kind(), SurfaceKind::Plane(_)) => [s.clone_for_evaluation()?],
        _ => return Ok(None),
    };
    let naming = b.naming();
    let recorded = b.geometry_owner_keys().clone();
    let keys =
        |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
    crate::topology::face::p1::shrink_geometry_exactly(k, b, f, &keys)?;
    let id = identify_fillet(k, b, f, options)?;
    if !id.is_fillet {
        return Ok(None);
    }
    for &e in id.rail_edges_min.iter().chain(&id.rail_edges_max) {
        if let Some(beside) = face_across(b, e, f)? {
            if on_target(k, b, beside, &own, options.tol_3d)? {
                return Ok(None);
            }
        }
    }
    Ok(Some(id))
}

/// Not in the fork (tangency-labs/solidcraft#37278): the round that `f` is a piece of, where the
/// seam of its cylinder splits it, joined into one face ([`join_across_seam`]) and recognised
/// ([`trimmed_fillet`]). Where the seam lies is the cylinder's parameterisation, not the body's, so
/// a round must not follow a face or stay by it. `None`, and `b` as it was, where no seam splits
/// `f`, the other piece is one of the moved `faces`, or the two are no round.
///
/// # Errors
///
/// A cancellation of the join or the trim.
fn round_across_seam(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    faces: &[FaceId],
    options: &IdentifyFilletOptions,
) -> Result<Option<(FaceId, FilletIdentification)>> {
    let joined = b.with_rollback(
        |b| {
            for e in face_edges(b, f)? {
                let Some(split) = seam_split(k, b, e, &[])? else {
                    continue;
                };
                if split.faces.iter().any(|g| faces.contains(g)) {
                    return Ok(None);
                }
                let round =
                    join_across_seam(k, b, split.edge, split.faces, split.ends, &split.turned)?;
                return Ok(trimmed_fillet(k, b, round, options)?.map(|id| (round, id)));
            }
            Ok(None)
        },
        |r| matches!(r, Ok(Some(_))),
    );
    match joined {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        found => found,
    }
}

/// Not in the fork (tangency-labs/solidcraft#37278): whether the round `f`, of which only the trim
/// told ([`trimmed_fillet`]), is on a convex edge: its cylinder or cone faces away from its axis.
/// Another surface is told by its `bulge` ([`Recognised::Blend`]), and is none without one.
fn stands_out(k: &Kernel, b: &Brep, f: FaceId, bulge: Option<f64>) -> Result<bool> {
    if let Some(SurfaceKind::Cone(c)) = crate::topology::face::p2::surface(b, f)?
        .as_ref()
        .map(|s| s.kind())
    {
        let Some((at, normal)) = outward_normal(k, b, f)? else {
            return Ok(false);
        };
        let position = c.rev().position();
        let axis = position.z_axis().unitize()?;
        let from_axis = at - position.origin();
        return Ok(normal.dot(from_axis - axis * axis.dot(from_axis)) > 0.0);
    }
    bulge.map_or(Ok(false), |bulge| bulges_out(b, f, bulge))
}

/// Not in the fork (tangency-labs/solidcraft#37278): whether the round `round` is the small end of
/// a link whose large end a cut has parted from the link's sides, so that no edge tells of it
/// ([`Recognised::EndOfLink`]): another cylinder of the body, larger, along the same direction and
/// facing out too, touches both planes the round rolls on from inside. Two edges within
/// [`TANGENCY_TOL_DEG`] of tangent leave `r (1 - cos)` between such a plane and the cylinder.
///
/// # Errors
///
/// Those of the topology's queries and of [`level`].
fn small_end_of_cut_link(k: &Kernel, b: &Brep, round: &Followed, tol: f64) -> Result<bool> {
    let Some(face) = round.blend else {
        return Ok(false);
    };
    let Some(Level::Cylinder {
        origin,
        axis,
        radius,
        sign,
    }) = level(k, b, face)?
    else {
        return Ok(false);
    };
    let mut sides = Vec::new();
    for rail in round.rails.into_iter().flatten() {
        let Some(side) = face_across(b, rail, face)? else {
            return Ok(false);
        };
        let Some(plane) = consumed::plane(b, side)? else {
            return Ok(false);
        };
        sides.push(plane);
    }
    if sign < 0.0 || sides.len() != 2 {
        return Ok(false);
    }
    let slack = 1.0 - det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0));
    for f in crate::topology::brep::p1::faces(b, None)? {
        let Some(Level::Cylinder {
            origin: at,
            axis: along,
            radius: larger,
            sign: out,
        }) = level(k, b, f)?
        else {
            continue;
        };
        let apart = at - origin;
        if out < 0.0
            || larger <= radius + tol
            || axis.cross(along).length() > slack
            || (apart - axis * axis.dot(apart)).length() <= tol
        {
            continue;
        }
        let touches = |p: &consumed::Plane| {
            (p.normal.dot(at - p.origin) + larger).abs() <= tol + larger * slack
        };
        if sides.iter().all(touches) {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---- SmOffsetFacesExecutive ------------------------------------------------------------

/// The face move whose tangent blends follow (`SmOffsetFacesExecutive`, not upstream).
///
/// Moves faces of a solid along their outward normals (negative: into the body), each
/// onto its surface's offset, the faces around them extended or trimmed to meet them
/// (`SmBrep::LocalOperation`), and the tangent blends on the moved faces following them:
/// the body is `blend(move(unblend(body)))`. A blend follows a moved face when it is a
/// face beside it across a tangent edge, not moved itself, that `SmFace::IdentifyFillet`
/// recognises with that edge as a rail, the two faces it rolls on meeting at an angle.
#[derive(Debug, Clone, Default)]
#[allow(clippy::struct_excessive_bools)] // what each try at a move notes, apart from the others
pub struct OffsetFacesExecutive {
    /// `m_eRefusal`.
    refusal: OffsetFacesRefusal,
    /// `m_cReason`.
    reason: String,
    /// `m_lFollowed`.
    followed: usize,
    /// (not in the fork, tangency-labs/solidcraft#36575) Whether [`Self::take_off`] joins the
    /// extended faces by the wider join at once ([`Self::follow`]'s second pass).
    join_splits: bool,
    /// (not in the fork, tangency-labs/solidcraft#36575) Whether [`Self::take_off`] kept the
    /// plain join of the extended faces, where the wider one can still build a refused move.
    joined_plainly: bool,
    /// (not in the fork) The blends from this one on are put back once the others are there: a
    /// bend's outside round, once its inside one is ([`Self::rounds_behind`]).
    behind_from: Option<usize>,
    /// (not in the fork, tangency-labs/solidcraft#33860) The axes of the cylinders, cones, spheres
    /// and tori the move extended that are on their own surface again at the end
    /// ([`local_operation::keep_analytic`]).
    rounds_kept: Vec<(crate::math::Point3, crate::math::Vec3)>,
    /// (not in the fork, tangency-labs/solidcraft#37278) Whether the faces move into the body: a
    /// round on a convex edge left where it is is then cut by the moved face, and leaves no step.
    inward: bool,
    /// (not in the fork, tangency-labs/solidcraft#37278) What becomes of the rounds only the trim
    /// tells of.
    trimmed: TrimmedRounds,
    /// (not in the fork, tangency-labs/solidcraft#38616) Whether [`Self::offset_faces`] was given
    /// a surface body: taking a blend off leaves no solid because there was none.
    sheet: bool,
    /// (not in the fork, tangency-labs/solidcraft#39443) Whether a try at the move left a boss's
    /// foot hanging over an edge ([`hanging_feet`]).
    hung_over: bool,
    /// (not in the fork, tangency-labs/solidcraft#41009) Whether one of those rounds a corner
    /// ([`Followed::at_corner`]).
    met_corner: bool,
    /// (not in the fork, tangency-labs/solidcraft#41187) Those rounds that stand out, corners or
    /// tips.
    met: Vec<FaceId>,
    /// (not in the fork, tangency-labs/solidcraft#41009) Whether a try at the move took off a round
    /// or a chamfer at the end of a blend with it ([`Self::follow_with_rounds_over_ends`]).
    foot_at_end: bool,
    /// (not in the fork, tangency-labs/solidcraft#37981) Whether only the blends in an inside
    /// corner of a moved face follow ([`Self::inside_corners`]).
    inside_only: bool,
    /// (not in the fork, tangency-labs/solidcraft#34093) What becomes of a move that another
    /// part of the body would cut a round in ([`cut_in_sharp`]): Transform Face, which made no
    /// such move before its rounds followed. Offset Face makes it as it always has.
    cut_rounds: CutRounds,
    /// (not in the fork, tangency-labs/solidcraft#33987) What the rounds go back on beside.
    beside_grown: BesideGrown,
    /// (not in the fork, tangency-labs/solidcraft#40886) Whether the clean rounds picked with both
    /// faces they roll on are taken off and put back at their new radii, and not moved as faces
    /// ([`Self::offset_faces_or_put_rounds_back`]'s second try).
    put_back: bool,
}

/// Not in the fork (tangency-labs/solidcraft#33987): how the rounds go back on beside a cylinder
/// that the move grew as a spline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BesideGrown {
    /// Beside the spline, as Offset Face always has; no round refused there yet.
    #[default]
    Spline,
    /// Beside the spline, and a round was refused there.
    SplineRefused,
    /// Beside the cylinder it is, made again first
    /// ([`OffsetFacesExecutive::offset_faces_on_cylinders`]).
    Cylinder,
}

/// Not in the fork (tangency-labs/solidcraft#34093): what becomes of a move in which a followed
/// round is cut by another part of the body, lost with a feature, or stops short at a cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CutRounds {
    /// It is made, as Offset Face always has.
    #[default]
    Made,
    /// It is refused: Transform Face, which made no such move before its rounds followed.
    Refused,
}

/// Not in the fork (tangency-labs/solidcraft#37278): what a move does with the rounds only the trim
/// tells of ([`trimmed_fillet`]) that it can go without: the convex ones beside a face moved in,
/// and those at the ends of a picked round.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum TrimmedRounds {
    /// They follow; none met yet.
    #[default]
    Follow,
    /// They follow, and one was met: refused, the move can be made again without them.
    Met,
    /// They stay where they are: the second try.
    Stay,
}

/// What a face `IdentifyFillet` found a fillet is to the face move
/// ([`OffsetFacesExecutive::recognised`]).
enum Recognised {
    /// A blend that can be taken off and put back, and how its surface's normals turn across
    /// its section (positive where they point away from the centre of the section's circle).
    Blend(Box<Followed>, f64),
    /// The two faces it rolls on do not meet at an angle: it blends no edge.
    NoEdge,
    /// It turns through more than half a circle, a link's large end: the two faces it rolls on
    /// (these) meet behind it, and it blends no edge either (not in the fork,
    /// tangency-labs/solidcraft#37278).
    EndOfLink([FaceId; 2]),
    /// A blend that cannot be taken off and put back, and why.
    Unsupported(&'static str),
}

/// Not in the fork: what the rounds beside a moved face are to its stretch
/// ([`OffsetFacesExecutive::beside`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Beside {
    /// They move with the face.
    Follows,
    /// They may, but one is a round only the trim tells of ([`trimmed_fillet`]), or one between
    /// faces so near parallel that it blends no edge ([`Recognised::NoEdge`]).
    OrdinaryFirst,
    /// One stays where it is: no stretch.
    Stays,
}

/// Whether `e` stops the work itself (a cancel, or the work limit spent). Asked only where what
/// follows is the edit made without a stretch, which any other error of the stretch or of its
/// plan must not take away; before another new construction it is
/// [`SolidError::is_unported_or_cancelled`].
const fn stopped(e: &SolidError) -> bool {
    matches!(
        e,
        SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }
    )
}

impl OffsetFacesExecutive {
    /// `SmOffsetFacesExecutive(crContext, pBrep)`: no refusal, no reason, no blends.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// (not in the fork) The axes of the rounds the last move extended and gave their surface
    /// back, each a point on it and its direction.
    #[must_use]
    pub fn rounds_kept(&self) -> &[(crate::math::Point3, crate::math::Vec3)] {
        &self.rounds_kept
    }

    /// (not in the fork, tangency-labs/solidcraft#37981) The move of flat faces that takes only
    /// the blends in an inside corner along ([`rises_from`]): any other blend beside a moved face
    /// is a neighbour like the rest, extended or trimmed to meet it.
    #[must_use]
    pub fn inside_corners() -> Self {
        Self {
            inside_only: true,
            ..Self::default()
        }
    }

    /// `GetRefusal`.
    #[must_use]
    pub const fn refusal(&self) -> OffsetFacesRefusal {
        self.refusal
    }

    /// `GetReason`: why it was refused (empty when not).
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// `GetFollowedBlends`: how many blends follow the moved faces, taken off and put back.
    /// (Not in the fork) none for a stretch: its rounds move with the face.
    #[must_use]
    pub const fn followed_blends(&self) -> usize {
        self.followed
    }

    /// `Refuse(eRefusal, cReason, cMore)`: notes why the operation is refused; the
    /// [`OffsetFailure::FacesMoveRefused`] to return (`SM_ERR`).
    fn refuse(
        &mut self,
        refusal: OffsetFacesRefusal,
        reason: &str,
        more: Option<&str>,
    ) -> SolidError {
        self.refuse_after(refusal, reason, more, None)
    }

    /// [`Self::refuse`] for a refusal decided by an error the step caught (`cause`), kept as
    /// the failure's cause (rule 6): [`OffsetFailure::FacesMoveRefused`] is neither a defect
    /// nor a refusal class of its own, so the cause's class decides
    /// ([`SolidError::is_refusal`], [`SolidError::is_defect`]). A refusal the move decides
    /// from the geometry itself has none.
    fn refuse_after(
        &mut self,
        refusal: OffsetFacesRefusal,
        reason: &str,
        more: Option<&str>,
        cause: Option<SolidError>,
    ) -> SolidError {
        self.refusal = refusal;
        self.reason = match more {
            Some(m) if !m.is_empty() => format!("{reason}: {m}"),
            _ => reason.to_string(),
        };
        let failure = Failure::new(OP, OffsetFailure::FacesMoveRefused { refusal });
        match cause {
            Some(cause) => failure.caused_by(cause),
            None => failure,
        }
        .into_error()
    }

    /// `OffsetFaces` step 1: the blends that follow `faces` (beside a moved face across a
    /// tangent manifold edge, not moved themselves, recognised as fillets with that edge
    /// as a rail, the two faces they roll on meeting at an angle), their kinds as SMLib
    /// recovers them exactly. Sets [`Self::followed_blends`].
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for a blend that cannot be taken
    /// off and put back (its rails in pieces, one face on both sides, a section that is
    /// no circle, a variable radius, too small a size); those of `IdentifyFillet`, the
    /// evaluations and drops (`SER`); `SM_ERR_NULL_POINTER` for a moved face or blend
    /// surface missing.
    #[allow(clippy::too_many_lines)] // one fork routine
    pub fn collect(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        tol: f64,
    ) -> Result<Vec<Followed>> {
        let mut blends: Vec<Followed> = Vec::new();
        let mut ends_of_links: Vec<[FaceId; 2]> = Vec::new();
        let mut only_trimmed: Vec<FaceId> = Vec::new();
        let options = IdentifyFilletOptions {
            tol_3d: tol,
            tangency_tol_deg: TANGENCY_TOL_DEG,
            require_tangent: true,
            require_manifold: true,
            want_min_max_radii: false,
        };
        for &moved in faces {
            for e in face_edges(b, moved)? {
                if !edge::is_manifold(b, e)?
                    || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?
                {
                    continue;
                }
                let Some(mut blend) = face_across(b, e, moved)? else {
                    continue;
                };
                if faces.contains(&blend) {
                    continue;
                }
                if blends.iter().any(|x| x.blend == Some(blend)) {
                    continue;
                }

                let mut id = identify_along(k, b, blend, e, &options)?;
                if !id.is_fillet {
                    let trimmed = b.with_rollback(
                        |b| self.trimmed_beside(k, b, blend, faces, &options),
                        |r| matches!(r, Ok(Some(_))),
                    )?;
                    if let Some((round, found)) = trimmed {
                        (blend, id) = (round, found);
                        only_trimmed.push(round);
                    }
                }
                // A tangent neighbour that is no blend (a piece of the same surface, a
                // step) is the local operation's, as before.
                if !id.is_fillet
                    || !(id.rail_edges_min.contains(&e) || id.rail_edges_max.contains(&e))
                {
                    continue;
                }
                if self.inside_only && !rises_from(k, b, moved, &id, e)? {
                    continue;
                }
                match Self::recognised(k, b, blend, &id, tol, &[])? {
                    Recognised::Blend(followed, _) => blends.push(*followed),
                    Recognised::NoEdge => {}
                    Recognised::EndOfLink(supports) => ends_of_links.push(supports),
                    Recognised::Unsupported(why) => {
                        return Err(self.refuse(OffsetFacesRefusal::Unsupported, why, None));
                    }
                }
            } // end iter every edge of a moved face
        } // end iter every moved face

        // (not in the fork, tangency-labs/solidcraft#37278) The small end of a link rolls on the
        // two faces its large end does. The large end stays where it is, so the small one does too,
        // also where a cut has parted the large end from the moved face.
        let mut following = Vec::new();
        for blend in blends {
            let mut supports = Vec::new();
            for rail in blend.rails.into_iter().flatten() {
                if let Some(f) = blend.blend {
                    supports.extend(face_across(b, rail, f)?);
                }
            }
            let of_a_link = ends_of_links
                .iter()
                .any(|link| link.iter().all(|f| supports.contains(f)))
                || (blend.blend.is_some_and(|f| only_trimmed.contains(&f))
                    && small_end_of_cut_link(k, b, &blend, tol)?);
            if !of_a_link {
                following.push(blend);
            }
        }
        let mut blends = following;
        Self::ball_corners(k, b, faces, &mut blends, tol)?;
        self.followed = blends.len();
        Ok(blends)
    }

    /// Not in the fork (tangency-labs/solidcraft#37278): the face `f` beside a moved one as a round
    /// that only its trimmed surface tells of ([`trimmed_round`], [`round_across_seam`]); `None`
    /// for a round that stays ([`TrimmedRounds::Stay`]). The caller rolls the body back then.
    ///
    /// # Errors
    ///
    /// Those of [`Self::recognised`] and of the topology's queries; a cancellation.
    fn trimmed_beside(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        f: FaceId,
        faces: &[FaceId],
        options: &IdentifyFilletOptions,
    ) -> Result<Option<(FaceId, FilletIdentification)>> {
        let found = match trimmed_round(k, b, f, options)? {
            Some(id) => Some((f, id)),
            None => round_across_seam(k, b, f, faces, options)?,
        };
        let Some((round, id)) = found else {
            return Ok(None);
        };
        let mut at_corner = false;
        let bulge = match Self::recognised(k, b, round, &id, options.tol_3d, &[])? {
            Recognised::Blend(followed, bulge) => {
                at_corner = followed.at_corner;
                Some(bulge)
            }
            Recognised::Unsupported(_) => None,
            Recognised::NoEdge | Recognised::EndOfLink(_) => return Ok(Some((round, id))),
        };
        if self.inward && stands_out(k, b, round, bulge)? {
            if self.trimmed == TrimmedRounds::Stay {
                return Ok(None);
            }
            self.trimmed = TrimmedRounds::Met;
            self.met_corner |= at_corner;
            self.met.push(f);
        }
        Ok(Some((round, id)))
    }

    /// Not in the fork (tangency-labs/solidcore#3755): the ball corners of the followed
    /// rounds, each as a followed blend. Where a round of radius `r` meets a face that is
    /// itself rounded `r` (a block's top rim rounded as its vertical edges), the round's
    /// corner is a piece of the ball: it touches the moved face at one point only, so no
    /// edge of the moved face finds it. It is the round of the edge where the moved face
    /// meets the face across its one edge that is no followed round (the vertical round),
    /// at the radius of the rounds it ends, its spine one point: taken off with them and
    /// put back with them. A face is such a corner when its surface turns a circle about
    /// an axis through the circle's centre (a sphere: `revolved_circle_torus` with major
    /// radius 0), every edge but one ends a followed round of that radius, that one edge
    /// is tangent, and the moved face's foot from the ball's centre is a vertex of both,
    /// at the ball's radius.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the surface readings and the drop.
    fn ball_corners(
        k: &Kernel,
        b: &mut Brep,
        moved: &[FaceId],
        blends: &mut Vec<Followed>,
        tol: f64,
    ) -> Result<()> {
        let vertices_of = |b: &Brep, f: FaceId| -> Result<Vec<VertexId>> {
            let mut out = Vec::new();
            for e in face_edges(b, f)? {
                let (s, t) = edge::start_end_vertices(b, e)?;
                for v in [s, t].into_iter().flatten() {
                    if !out.contains(&v) {
                        out.push(v);
                    }
                }
            }
            Ok(out)
        };
        for &m in moved {
            let corners_of_m = vertices_of(b, m)?;
            let m_edges = face_edges(b, m)?;
            for c in crate::topology::brep::p1::faces(b, None)? {
                if moved.contains(&c) || blends.iter().any(|x| x.blend == Some(c)) {
                    continue;
                }
                let edges = face_edges(b, c)?;
                if edges.iter().any(|e| m_edges.contains(e)) {
                    continue;
                }
                let Some(at) = vertices_of(b, c)?
                    .into_iter()
                    .find(|v| corners_of_m.contains(v))
                else {
                    continue;
                };
                let Some(surface) = crate::topology::face::p2::surface(b, c)? else {
                    continue;
                };
                // a ball made as a revolution, or (as a corner put back after a move) as a
                // patch on its recorded sphere
                let ball = match surface.kind() {
                    SurfaceKind::BallPatch(patch) => Some((patch.centre(), 0.0, patch.radius())),
                    _ => crate::surface::procedural_blend::exact::revolved_circle_torus(surface)?
                        .map(|(centre, _axis, major, radius)| (centre, major, radius)),
                };
                let Some((centre, major, radius)) = ball else {
                    continue;
                };
                if major.abs() > tol || radius <= tol {
                    continue;
                }
                // every edge but one ends a followed round of the ball's radius
                let mut rail = None;
                let mut ends = 0usize;
                let mut fits = true;
                for &e in &edges {
                    let Some(across) = face_across(b, e, c)? else {
                        fits = false;
                        break;
                    };
                    match blends.iter().find(|x| x.blend == Some(across)) {
                        Some(x)
                            if x.corner_on.is_none()
                                && x.solver == FilletSolverType::ConstRadius
                                && (x.size - radius).abs() <= tol =>
                        {
                            ends += 1;
                        }
                        None if rail.is_none() => rail = Some(e),
                        Some(_) | None => {
                            fits = false;
                            break;
                        }
                    }
                }
                let Some(rail) = rail.filter(|_| fits && ends > 0) else {
                    continue;
                };
                if !edge::is_manifold(b, rail)?
                    || !edge::is_tangent_edge(k, b, rail, TANGENCY_TOL_DEG, false)?
                {
                    continue;
                }
                // the ball touches the moved face at that vertex: its centre's foot there,
                // at the radius
                let ms = crate::topology::face::p2::surface(b, m)?
                    .ok_or_else(|| failed(OffsetFailure::FaceHasNoSurface { face: m }))?;
                let domain = ms.natural_uv_domain_with_nurb(k)?;
                let dp =
                    ms.drop_point::<NoObject>(k, centre, &domain, &DropPointOptions::default())?;
                if !dp.success {
                    continue;
                }
                let foot = ms.evaluate_point(k, dp.result_uv)?;
                let corner = vertex::point(b, at)?;
                if (foot - corner).length() > tol || ((centre - foot).length() - radius).abs() > tol
                {
                    continue;
                }
                blends.push(Followed {
                    blend: Some(c),
                    rails: [Some(rail), None],
                    rail_pieces: Vec::new(),
                    solver: FilletSolverType::ConstRadius,
                    size: radius,
                    face_attrs: Vec::new(),
                    rail_attrs: [Vec::new(), Vec::new()],
                    seam_attrs: Vec::new(),
                    end_attrs: Vec::new(),
                    end_across: Vec::new(),
                    taken_off: false,
                    corner_on: Some(m),
                    at: None,
                    chamfer: false,
                    held: false,
                    at_corner: false,
                    carried_on: [None; 2],
                });
            }
        }
        Ok(())
    }

    /// The blend face `blend`, which `IdentifyFillet` found a fillet (`id`), as a blend that
    /// can be taken off and put back ([`Recognised::Blend`]): its two contact lines, its kind
    /// and its size; and, with it, how its surface's normals turn across its section:
    /// positive where they point away from the centre of the section's circle, negative where
    /// they point at it (`(q − p)·(n(q) − n(p))` for the two ends `p`, `q` of the section at
    /// the middle of the first contact line: `|q − p|² / r` on a circle of radius `r` whose
    /// normals point out, the opposite where they point in). [`Recognised::NoEdge`] where
    /// the two faces it rolls on do not meet at an angle (a half round between parallel faces
    /// blends no edge); [`Recognised::Unsupported`], with why, for a blend that cannot be
    /// taken off and put back (its rails in pieces, but for the rounds `over`, [`rail_over`];
    /// one face on both sides, a section that is no circle, a variable radius, too small a
    /// size). The caller decides what that means:
    /// a refusal for a blend that follows a moved face ([`Self::collect`]), a face to move
    /// for a picked one ([`Self::picked_rounds`]).
    ///
    /// # Errors
    ///
    /// [`OffsetFailure::BlendRailWithoutSupport`] and
    /// [`OffsetFailure::BlendSectionNotFound`]; those of the evaluations and drops.
    #[allow(clippy::too_many_lines)] // one fork routine's body
    fn recognised(
        k: &Kernel,
        b: &mut Brep,
        blend: FaceId,
        id: &FilletIdentification,
        tol: f64,
        over: &[FaceId],
    ) -> Result<Recognised> {
        // (each contact line one edge, or pieces of one line, `one_line_rail`, `rail_over`)
        let (Some(rail0), Some(rail1)) = (
            rail_over(b, blend, &id.rail_edges_min, over)?,
            rail_over(b, blend, &id.rail_edges_max, over)?,
        ) else {
            return Ok(Recognised::Unsupported(
                "a blend on a moved face has its contact line in pieces: it cannot be taken off and put back",
            ));
        };
        // (a manifold rail of the blend's outer loop: no face across it is the blend
        // on both its sides)
        let support = |rail| -> Result<FaceId> {
            face_across(b, rail, blend)?
                .ok_or_else(|| failed(OffsetFailure::BlendRailWithoutSupport { edge: rail }))
        };
        let supports = [support(rail0)?, support(rail1)?];
        if supports[0] == supports[1] {
            return Ok(Recognised::Unsupported(
                "a blend on a moved face rolls on one face on both sides",
            ));
        }

        // The faces it rolls on must meet at an angle: a half round between
        // parallel faces (a slot's end) blends no edge.
        let at_corner;
        let bulge = {
            let prim = primary_edgeuse(b, rail0)?
                .ok_or_else(|| defect(RAIL_WITHOUT_PRIMARY_EDGEUSE, SM_ERR_NULL_POINTER))?;
            let on0 = normalized_evaluate(k, b, prim, 0.5, false, false, true)?.point;
            let no_section = || failed(OffsetFailure::BlendSectionNotFound { face: blend });
            // (the foot on the other rail: on its piece nearest, where it is in
            // pieces)
            let mut foot: Option<(f64, crate::math::Point3)> = None;
            for &piece in &id.rail_edges_max {
                let curve = edge::curve(b, piece)?
                    .ok_or_else(|| failed(OffsetFailure::EdgeHasNoCurve { edge: Some(piece) }))?;
                let d = curve.drop_point(
                    k,
                    &edge::interval(b, piece)?,
                    on0,
                    None,
                    tol,
                    None,
                    SolverOperation::Minimize,
                )?;
                if d.success && foot.is_none_or(|(best, _)| d.distance < best) {
                    foot = Some((d.distance, curve.evaluate_point(k, d.parameter)?));
                }
            }
            let Some((_, on1)) = foot else {
                return Err(no_section());
            };
            let surf = crate::topology::face::p2::surface(b, blend)?
                .ok_or_else(|| failed(OffsetFailure::FaceHasNoSurface { face: blend }))?;
            let domain = surf.natural_uv_domain_with_nurb(k)?;
            let mut normals = [crate::math::Vec3::UNDEF; 2];
            let mut feet = [crate::math::Point2::default(); 2];
            for ((normal, foot), on) in normals.iter_mut().zip(&mut feet).zip([on0, on1]) {
                let dp =
                    surf.drop_point::<NoObject>(k, on, &domain, &DropPointOptions::default())?;
                if !dp.success {
                    return Err(no_section());
                }
                *normal = surf.evaluate_normal(k, dp.result_uv, Side::Left, Side::Left)?;
                *foot = dp.result_uv;
            }
            let cos = normals[0].dot(normals[1]) / (normals[0].length() * normals[1].length());
            let limit = det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0));
            // (`!(dCos > -limit) || !(dCos < limit)`: a NaN cosine skips too)
            let at_an_angle = cos > -limit && cos < limit;
            if !at_an_angle {
                return Ok(Recognised::NoEdge);
            }
            // (not in the fork, tangency-labs/solidcraft#37278) Nor does a round of more than
            // half a turn, a link's large end: the faces it rolls on meet behind it. The normal
            // in the middle of its section then points away from the sum of those at its ends.
            // (A section is open; along a closed contact line both feet are at one parameter.)
            let mut middle = feet[0] + (feet[1] - feet[0]) * 0.5;
            if surf
                .is_closed(k, &domain, SurfParamType::U, Some(tol), false)?
                .0
            {
                middle.x = feet[0].x;
            }
            if surf
                .is_closed(k, &domain, SurfParamType::V, Some(tol), false)?
                .0
            {
                middle.y = feet[0].y;
            }
            at_corner = cos >= -det::sin(TANGENCY_TOL_DEG * (crate::math::PI / 180.0));
            let across = surf.evaluate_normal(k, middle, Side::Left, Side::Left)?;
            if across.dot(normals[0].unitize()? + normals[1].unitize()?) <= 0.0 {
                return Ok(Recognised::EndOfLink(supports));
            }
            // across the section the surface's normals turn away from each other where
            // they point away from the centre of the section's circle
            (on1 - on0).dot(normals[1].unitize()? - normals[0].unitize()?)
        };

        // Its kind, as SMLib recovers it exactly: a circular section at constant
        // radius (a round), or at constant chord.
        if id.cross_section != 0 {
            return Ok(Recognised::Unsupported(
                if (3..=5).contains(&id.cross_section) {
                    "a curvature-continuous blend on a moved face: SMLib cannot recover its section exactly to put it back"
                } else {
                    "a blend on a moved face whose section is no circle: SMLib cannot recover it exactly to put it back"
                },
            ));
        }
        let (solver, size) = if id.solver_type == 0 && id.radius > 0.0 {
            (FilletSolverType::ConstRadius, id.radius)
        } else if id.solver_type == 1 && id.dist > 0.0 {
            (FilletSolverType::ConstDist, id.dist)
        } else {
            return Ok(Recognised::Unsupported(
                "a variable round on a moved face: SMLib cannot recover its radius law exactly to put it back",
            ));
        };
        if !is_radius_supported(size, tol) {
            return Ok(Recognised::Unsupported(
                "a blend on a moved face is too small for SMLib to put back",
            ));
        }
        let rail_pieces = id
            .rail_edges_min
            .iter()
            .chain(&id.rail_edges_max)
            .copied()
            .filter(|&e| e != rail0 && e != rail1)
            .collect();
        Ok(Recognised::Blend(
            Box::new(Followed {
                blend: Some(blend),
                rails: [Some(rail0), Some(rail1)],
                rail_pieces,
                solver,
                size,
                face_attrs: Vec::new(),
                rail_attrs: [Vec::new(), Vec::new()],
                seam_attrs: Vec::new(),
                end_attrs: Vec::new(),
                end_across: Vec::new(),
                taken_off: false,
                corner_on: None,
                at: None,
                chamfer: false,
                held: false,
                at_corner,
                carried_on: [None; 2],
            }),
            bulge,
        ))
    }

    /// `OffsetFaces` step 2: what each followed blend stands for, kept (its face's, rails',
    /// seam's and other edges' copied attributes), and marks on the faces around it: the
    /// face across each rail ([`MARK_SUPPORT`]) and across each other edge ([`MARK_END`]).
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for a blend with more other edges
    /// than the codes hold; `SM_ERR_NULL_POINTER` for a blend already taken off; those of
    /// the topology queries and marks.
    pub fn keep_and_mark(&mut self, b: &mut Brep, blends: &mut [Followed]) -> Result<()> {
        let faces: Vec<Option<FaceId>> = blends.iter().map(|x| x.blend).collect();
        for (ii, rb) in blends.iter_mut().enumerate() {
            let blend = rb
                .blend
                .ok_or_else(|| failed(OffsetFailure::FollowedBlendIncomplete))?;
            let base = code_term(ii) * MARK_STRIDE;
            rb.face_attrs = keep(b, EntityRef::Face(blend));
            for jj in 0..2usize {
                // (not in the fork, #3755) a ball corner's second support: the moved face
                // it touches at a point
                if let (1, None, Some(m)) = (jj, rb.rails.get(1).copied().flatten(), rb.corner_on) {
                    let code = base + MARK_SUPPORT + code_term(jj);
                    FollowedBlendMark::add(b, Some(EntityRef::Face(m)), code)?;
                    continue;
                }
                let rail = rb
                    .rails
                    .get(jj)
                    .copied()
                    .flatten()
                    .ok_or_else(|| failed(OffsetFailure::FollowedBlendIncomplete))?;
                if let Some(slot) = rb.rail_attrs.get_mut(jj) {
                    *slot = keep(b, EntityRef::Edge(rail));
                }
                let across = face_across(b, rail, blend)?;
                let code = base + MARK_SUPPORT + code_term(jj);
                FollowedBlendMark::add(b, across.map(EntityRef::Face), code)?;
            }
            for e in face_edges(b, blend)? {
                if rb.rails.contains(&Some(e)) || rb.rail_pieces.contains(&e) {
                    continue;
                }
                let Some(across) = face_across(b, e, blend)? else {
                    // its seam (an edge whose only face it is)
                    rb.seam_attrs = keep(b, EntityRef::Edge(e));
                    continue;
                };
                // the code term of this end edge, while the codes hold one
                let Some(lk) = (0..MARK_STRIDE - MARK_END).nth(rb.end_attrs.len()) else {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a blend on a moved face has too many edges to put back",
                        None,
                    ));
                };
                rb.end_attrs.push(keep(b, EntityRef::Edge(e)));
                // (the last followed blend that face is, as the fork's loop leaves it)
                let across_blend = faces.iter().rposition(|&f| f == Some(across));
                rb.end_across.push(across_blend);
                FollowedBlendMark::add(b, Some(EntityRef::Face(across)), base + MARK_END + lk)?;
            }
        }
        Ok(())
    }

    /// `OffsetFaces` step 6: the new blend faces (faces without a [`MARK_BEFORE`] mark)
    /// beside both faces of a followed blend take the kept attributes of that blend, their
    /// edges those of the old ones: a rail for the rail on the same face, a seam for the
    /// seam, an end edge for the end edge on the same face (or, between two new blend
    /// faces, the edge where those two blends met).
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of [`Brep::add_attribute`].
    pub fn restore(k: &Kernel, b: &mut Brep, blends: &[Followed]) -> Result<()> {
        let all = crate::topology::brep::p1::faces(b, None)?;
        // (each new blend face with the followed blends it can be, by index and by reference)
        let mut found = Vec::new();
        for &new in &all {
            if FollowedBlendMark::has(b, Some(EntityRef::Face(new)), MARK_BEFORE) {
                continue;
            }
            let bound = face_edges(b, new)?;
            // (not in the fork, tangency-labs/solidcraft#39443) the round's pieces, each with how
            // far off it lay
            let mut fits: Vec<(f64, usize, &Followed)> = Vec::new();
            for (ii, rb) in blends.iter().enumerate() {
                let base = code_term(ii) * MARK_STRIDE;
                // the blend's: beside both its faces
                let mut beside = [false; 2];
                for &e in &bound {
                    let across = face_across(b, e, new)?.map(EntityRef::Face);
                    for (jj, flag) in beside.iter_mut().enumerate() {
                        let code = base + MARK_SUPPORT + code_term(jj);
                        if FollowedBlendMark::has(b, across, code) {
                            *flag = true;
                        }
                    }
                }
                // (not in the fork, #3755) a ball corner touches its second face at a
                // vertex only
                if beside[0] && !beside[1] && rb.corner_on.is_some() {
                    let code = base + MARK_SUPPORT + 1;
                    beside[1] = touches_at_a_vertex(b, new, code)?;
                }
                if beside[0] && beside[1] {
                    let Some(at) = rb.at else {
                        if fits.is_empty() {
                            fits.push((0.0, ii, rb));
                        }
                        break;
                    };
                    fits.push((edges_middle(k, b, new)?.distance(at), ii, rb));
                }
            }
            if !fits.is_empty() {
                found.push((new, fits));
            }
        }
        // (not in the fork, tangency-labs/solidcraft#39443) a round back in pieces: each is the
        // piece that lay nearest to it. One back whole is its first piece.
        let first = |fits: &[(f64, usize, &Followed)]| fits.first().map(|&(_, ii, _)| ii);
        let mut new_faces: Vec<(FaceId, usize, &Followed)> = Vec::new();
        for (new, fits) in &found {
            let pieces = found
                .iter()
                .filter(|(_, x)| first(x) == first(fits))
                .count();
            let own = if pieces > 1 {
                fits.iter().min_by(|x, y| x.0.total_cmp(&y.0))
            } else {
                fits.first()
            };
            if let Some(&(_, ii, rb)) = own {
                new_faces.push((*new, ii, rb));
            }
        }
        for &(new, ii, rb) in &new_faces {
            let base = code_term(ii) * MARK_STRIDE;
            put(b, &rb.face_attrs, Some(EntityRef::Face(new)))?;
            for e in face_edges(b, new)? {
                let Some(across) = face_across(b, e, new)? else {
                    put(b, &rb.seam_attrs, Some(EntityRef::Edge(e)))?;
                    continue;
                };
                for (jj, rail_attrs) in rb.rail_attrs.iter().enumerate() {
                    let code = base + MARK_SUPPORT + code_term(jj);
                    if FollowedBlendMark::has(b, Some(EntityRef::Face(across)), code) {
                        put(b, rail_attrs, Some(EntityRef::Edge(e)))?;
                    }
                }
                // the blend across, if the face across is one of the new blend faces
                // (the last such, as the fork's loop leaves it)
                let across_blend = new_faces
                    .iter()
                    .rev()
                    .find(|(f, _, _)| *f == across)
                    .map(|&(_, i, _)| i);
                for (kk, end_attrs) in rb.end_attrs.iter().enumerate() {
                    let same = if let Some(i) = across_blend {
                        rb.end_across.get(kk).copied().flatten() == Some(i)
                    } else {
                        let code = base + MARK_END + code_term(kk);
                        FollowedBlendMark::has(b, Some(EntityRef::Face(across)), code)
                    };
                    if same {
                        put(b, end_attrs, Some(EntityRef::Edge(e)))?;
                    }
                }
            }
        }
        Ok(())
    }
}

// ---- step 4: the faces moved ------------------------------------------------------------

/// The objects `FaceuseOffset` names: the B-rep's face uses, faces and face surfaces,
/// and the surfaces and curves it makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoveHandle {
    Faceuse(FaceuseId),
    Face(FaceId),
    FaceSurface(FaceId),
    NewSurface(usize),
    NewCurve(usize),
}

/// `SmOffsetGeometryCreation::FaceuseOffset` on a face use of a B-rep: the B-rep read,
/// the offset surface (and any curve) kept here.
struct MoveBrep<'a> {
    b: &'a Brep,
    surfaces: Vec<Surface>,
    curves: Vec<crate::curve::curve::Curve>,
}

fn bad_handle() -> SolidError {
    SolidError::invalid_input(OP, "not an object of the face move")
}

impl FaceOffsetBrep<MoveHandle> for MoveBrep<'_> {
    fn faceuse_orientation(&self, faceuse: MoveHandle) -> Result<OrientType> {
        match faceuse {
            MoveHandle::Faceuse(fu) => Ok(self.b.faceuse(fu)?.orientation),
            _ => Err(bad_handle()),
        }
    }

    fn faceuse_face(&self, faceuse: MoveHandle) -> Result<Option<MoveHandle>> {
        match faceuse {
            MoveHandle::Faceuse(fu) => Ok(self.b.faceuse(fu)?.face.map(MoveHandle::Face)),
            _ => Err(bad_handle()),
        }
    }

    fn face_surface(&self, face: MoveHandle) -> Result<Option<MoveHandle>> {
        match face {
            MoveHandle::Face(f) => Ok(self
                .b
                .face(f)?
                .surface
                .as_ref()
                .map(|_| MoveHandle::FaceSurface(f))),
            _ => Err(bad_handle()),
        }
    }

    fn surface(&self, surface: MoveHandle) -> Result<&Surface> {
        match surface {
            MoveHandle::FaceSurface(f) => self
                .b
                .face(f)?
                .surface
                .as_ref()
                .ok_or_else(|| failed(OffsetFailure::FaceHasNoSurface { face: f })),
            MoveHandle::NewSurface(i) => self.surfaces.get(i).ok_or_else(bad_handle),
            _ => Err(bad_handle()),
        }
    }

    fn insert_surface(&mut self, surface: Surface) -> Result<MoveHandle> {
        self.surfaces.push(surface);
        Ok(MoveHandle::NewSurface(self.surfaces.len() - 1))
    }

    fn insert_curve(&mut self, curve: crate::curve::curve::Curve) -> Result<MoveHandle> {
        self.curves.push(curve);
        Ok(MoveHandle::NewCurve(self.curves.len() - 1))
    }
}

/// Exact identity of two affine normal-offset screw carriers on an open common
/// chart. An extension changes the fitted profile/support, not the retained
/// generator r + d N. Equal source, signed distance, invariant motion, affine
/// map and shared rational turn spans therefore prove carrier identity. The
/// strict interior witness below excludes disjoint supports and endpoint clamps.
fn retained_offset_target_patch(
    surface: &Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
    target: &Surface,
) -> Result<bool> {
    use solidcore_kernel::blend::fillet_section::interval::Ivl;

    let (Some(a), Some(b)) = (surface.procedural_sweep(), target.procedural_sweep()) else {
        return Ok(false);
    };
    let (ad, bd) = (a.definition(), b.definition());
    if ad.normal_offset_source().is_none()
        || bd.normal_offset_source().is_none()
        || !ad.same_affine_screw_chart(bd)?
    {
        return Ok(false);
    }
    let da = a.net().natural_uv_domain();
    let db = b.net().natural_uv_domain();
    let mut middle = [0.0; 2];
    for (out, (fa, fb, sa, sb, ta, tb)) in middle.iter_mut().zip([
        (
            face_domain.min.x,
            face_domain.max.x,
            da.min.x,
            da.max.x,
            db.min.x,
            db.max.x,
        ),
        (
            face_domain.min.y,
            face_domain.max.y,
            da.min.y,
            da.max.y,
            db.min.y,
            db.max.y,
        ),
    ]) {
        if ![fa, fb, sa, sb, ta, tb].iter().all(|v| v.is_finite()) {
            return Ok(false);
        }
        let lo = fa.max(sa).max(ta);
        let hi = fb.min(sb).min(tb);
        *out = 0.5 * lo + 0.5 * hi;
        if !(lo < *out && *out < hi) {
            return Ok(false);
        }
    }
    let [u, v] = middle;
    let ([aw, at], [bw, bt], swapped) = ad.definition_map();
    if ![aw, at, bw, bt].iter().all(|value| value.is_finite()) || bw == 0.0 || bt == 0.0 {
        return Ok(false);
    }
    let (p, q) = if swapped { (v, u) } else { (u, v) };
    let w = Ivl::from(aw) + Ivl::from(bw) * Ivl::from(p);
    let t = Ivl::from(at) + Ivl::from(bt) * Ivl::from(q);
    for definition in [ad, bd] {
        let profile = definition.profile().natural_interval();
        let (Some(&first), Some(&last)) =
            (definition.stations().first(), definition.stations().last())
        else {
            return Ok(false);
        };
        if !(profile.min() < w.lo && w.hi < profile.max() && first < t.lo && t.hi < last) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Offset one ordinary face with the existing geometry-creation executive.
fn ordinary_face_offset(
    k: &Kernel,
    b: &Brep,
    make: &OffsetGeometryCreation,
    f: FaceId,
    distance: f64,
) -> Result<Surface> {
    let mut fu = crate::topology::face::p2::outer_faceuse(b, f)?;
    if let (Some(x), true) = (fu, distance < 0.0) {
        fu = b.faceuse(x)?.mate;
    }
    let Some(fu) = fu else {
        return Err(
            Failure::new(OP, OffsetFailure::FaceHasNoOuterFaceuse { face: f })
                .with_status(SM_ERR_INVALID_INPUT)
                .into_error(),
        );
    };
    let mut adapter = MoveBrep {
        b,
        surfaces: Vec::new(),
        curves: Vec::new(),
    };
    let (surface, _) =
        make.faceuse_offset_with_backend(k, &mut adapter, MoveHandle::Faceuse(fu), true)?;
    // A face whose offset collapses onto its spine has no surface to move to (and
    // since 758829c no other face's offset is missing without failing).
    let Some(MoveHandle::NewSurface(i)) = surface else {
        return Err(failed(OffsetFailure::MoveCollapses { face: f, distance }));
    };
    adapter
        .surfaces
        .into_iter()
        .nth(i)
        .ok_or_else(|| defect(MOVED_SURFACE_NOT_STORED, SM_ERR))
}

/// Whether face `f` lies on one of `targets` (the fork marks the target surfaces and
/// asks whether a face's surface carries the mark; see the module deviations): nine
/// points of the face's surface over its UV domain within `tol` of a target.
///
/// (not upstream) An analytic target (a plane, cylinder, cone, sphere or torus) is
/// measured by its implicit equation ([`AnalyticSupport::implicit`]), the whole surface:
/// its NURBS form is bounded to where it was made, the extent of the face it was offset
/// from, and a face the move grew (a cap growing along a cone, two adjacent walls each
/// extended to meet the other) reaches past that extent, where a drop onto the bounded
/// form stops at its edge and finds the face off a surface it lies on.
///
/// (not upstream) A target that is an implicit offset surface (`S + d n` of a B-spline or an
/// extrusion) is bounded the same way, to the extent of the face it was offset from, and the
/// face moved onto it reaches past that extent where the move grew it. Such a target is not
/// measured by drops: the face lies on it when its net is proved within `tol` of the target
/// wherever the target exists ([`lies_on_offset`]), a certificate at every parameter.
fn on_target(k: &Kernel, b: &Brep, f: FaceId, targets: &[Surface], tol: f64) -> Result<bool> {
    let Some(s) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(false);
    };
    let domain = crate::topology::face::p2::uv_domain(b, f)?;
    for target in targets {
        if retained_offset_target_patch(s, &domain, target)? {
            return Ok(true);
        }
    }
    let mut points = Vec::new();
    for i in 0..3u32 {
        for j in 0..3u32 {
            let uv = domain.evaluate(f64::from(i) / 2.0, f64::from(j) / 2.0);
            points.push(s.evaluate_point(k, uv)?);
        }
    }
    for t in targets {
        if let Some(support) = AnalyticSupport::of(t) {
            let implicit = support.implicit();
            if points.iter().all(|&p| implicit.distance(p) <= tol) {
                return Ok(true);
            }
            continue;
        }
        if let SurfaceKind::OffsetSurface(offset) = t.kind() {
            if lies_on_offset(k, s, offset, tol)? {
                return Ok(true);
            }
            continue;
        }
        let t_domain = t.natural_uv_domain_with_nurb(k)?;
        let mut all = true;
        for &p in &points {
            let d = t.drop_point::<NoObject>(k, p, &t_domain, &DropPointOptions::default())?;
            if !(d.success && d.gap <= tol) {
                all = false;
                break;
            }
        }
        if all {
            return Ok(true);
        }
        match lies_on_extension(k, s, t, tol) {
            Ok(true) => return Ok(true),
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e);
            }
            Ok(false) | Err(_) => {}
        }
    }
    Ok(false)
}

/// Whether the surface `s` is proved to lie on the implicit offset surface `target`, the
/// offset of its base `S` by `d`, wherever `target` exists: `s` is the net of an offset sheet
/// of the same distance (its kept [`OffsetDefinition`](crate::surface::offset_definition::OffsetDefinition),
/// the record of how it was built), and over the box the two natural domains share the net
/// is within `tol` of `S + d n` at every parameter, in `S`'s parameters
/// ([`sheet_bound`], the certificate a sheet's stored bound is proved with: Elber and
/// Cohen's bound on every Bezier patch of the net, on the side `d` names; an uncertified
/// patch gives an infinite bound). The net of a face moved onto
/// `target` stands on `S`'s exact extension, which keeps `S`'s parameters, so its part over
/// `S`'s own domain ([`extract_patch`]) is a net of `target` itself; what it has past that
/// domain is the continuation the local operation built, where `target` does not exist.
/// Nothing is sampled. What is proved is where the net lies, the surface the body stores:
/// within `tol` of `target`. The definition the net keeps is within its own stored bound
/// of the net, so within `tol` plus that bound of `target`; it is not shown to be
/// `target`'s base continued, which a decision to a tolerance does not need (a plane is
/// taken for its target the same way, by its distance). A surface that is no such net, whose domain does not meet `S`'s in
/// a box, or whose patches do not refine `S`'s there (each breakpoint of `S` inside the box
/// one of the net's, as a net certified on `S` has them) is not on `target`.
///
/// A net that is flat is a plane once the moved faces are copied into the body
/// (`copy_and_add_analytics`), and a plane keeps no record of the net it was. It is measured
/// as it stands, by the same certificate ([`plane_lies_on_offset`]).
///
/// # Errors
///
/// Those of the NURBS forms, of the extraction and of [`sheet_bound`] (a normal of `S`
/// that vanishes, a cancel).
fn lies_on_offset(k: &Kernel, s: &Surface, target: &OffsetSurface, tol: f64) -> Result<bool> {
    if matches!(s.kind(), SurfaceKind::Plane(_)) {
        return match plane_lies_on_offset(k, s, target, tol) {
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
            // (a plane of the body that has nothing to do with the target: not on it)
            Err(_) => Ok(false),
            r => r,
        };
    }
    let d = target.offset_distance();
    // the record of the construction: the net of an offset by this distance
    if s.offset_definition()
        .is_none_or(|definition| definition.distance().to_bits() != d.to_bits())
    {
        return Ok(false);
    }
    let (Some(base), Some(form)) = (as_b_spline(k, target.base_surface())?, as_b_spline(k, s)?)
    else {
        return Ok(false);
    };
    let Some(base) = base.gw_nurb() else {
        return Ok(false);
    };
    let Some(net) = form.gw_nurb() else {
        return Ok(false);
    };
    // the box the two share, in the base's parameters
    let ends = |knots: &[f64]| Some((*knots.first()?, *knots.last()?));
    let shared = |a: &[f64], b: &[f64]| {
        let ((a0, a1), (b0, b1)) = (ends(a)?, ends(b)?);
        let (lo, hi) = (a0.max(b0), a1.min(b1));
        (lo < hi).then_some((lo, hi))
    };
    let (Some((ul, ur)), Some((vb, vt))) = (
        shared(base.u_knots(), net.u_knots()),
        shared(base.v_knots(), net.v_knots()),
    ) else {
        return Ok(false);
    };
    // each breakpoint of the base inside the box is a knot of the net
    let refines = |base: &[f64], net: &[f64], lo: f64, hi: f64| {
        base.iter()
            .filter(|&&x| x > lo && x < hi)
            .all(|x| net.contains(x))
    };
    if !refines(base.u_knots(), net.u_knots(), ul, ur)
        || !refines(base.v_knots(), net.v_knots(), vb, vt)
    {
        return Ok(false);
    }
    // (the certificate is of the nets a certified sheet has: bicubic polynomial ones, or a
    // turned net's, rational on its circles with positive weights, up to `MAX_NET_DEGREE`
    // along its profile)
    let certified_degree = |deg: usize| {
        (crate::offset::construction::sheets::DEGREE
            ..=crate::offset::construction::sheets::MAX_NET_DEGREE)
            .contains(&deg)
    };
    let weighted = !net.is_rational()
        || net
            .cpts()
            .iter()
            .flatten()
            .all(|c| c.w > 0.0 && c.w.is_finite());
    let (p, q) = net.degrees();
    if !weighted || !certified_degree(p) || !certified_degree(q) {
        return Ok(false);
    }
    let part = crate::nurbs::b_spline_surface::p1::BSplineSurface::from_nurb(
        extract_patch(net, Rectangle { ul, ur, vb, vt })?,
        false,
    );
    Ok(sheet_bound(k, target.base_surface(), &part, d)? <= tol)
}

/// Whether the plane `s` is proved to lie on the implicit offset surface `target` (`S + d n`,
/// `S` flat within the tolerance) wherever the two natural domains meet. The plane a flat net
/// is copied to gives the net's points at the net's parameters, which are `S`'s, so its own net
/// over the box the domains share, raised to the certificate's degree and cut at the
/// breakpoints of `S` (both exact), is a net of `target`, and [`sheet_bound`] bounds its
/// distance from `S + d n` at every parameter. A plane with other parameters has a large bound
/// and is not on it. The rounding of making and refining the net is added to the bound.
///
/// # Errors
///
/// Those of the evaluations, of the NURBS forms and their refinement, and of [`sheet_bound`].
fn plane_lies_on_offset(k: &Kernel, s: &Surface, target: &OffsetSurface, tol: f64) -> Result<bool> {
    use crate::geom::certified::{gamma, next_up, product_bounds, sum_bounds};
    use crate::nurbs::math::NOW;
    use crate::nurbs::srf_basic::Direction;
    use crate::nurbs::srf_tool::p1::insert_knots;
    use crate::nurbs::srf_tool::p2::elevate_degree;
    use crate::offset::construction::sheets::DEGREE;

    let (Some(base), Some(form)) = (as_b_spline(k, target.base_surface())?, as_b_spline(k, s)?)
    else {
        return Ok(false);
    };
    let (Some(base), Some(net)) = (base.gw_nurb(), form.gw_nurb()) else {
        return Ok(false);
    };
    let shared = |a: &[f64], b: &[f64]| {
        let lo = a.first()?.max(*b.first()?);
        let hi = a.last()?.min(*b.last()?);
        (lo < hi).then_some((lo, hi))
    };
    let (Some((ul, ur)), Some((vb, vt))) = (
        shared(base.u_knots(), net.u_knots()),
        shared(base.v_knots(), net.v_knots()),
    ) else {
        return Ok(false);
    };
    // Most planes of the body are nowhere near the target: one point tells, without a proof.
    let middle = crate::math::Point2::new(0.5 * ul + 0.5 * ur, 0.5 * vb + 0.5 * vt);
    let d = target.offset_distance();
    let n = target
        .base_surface()
        .evaluate_normal(k, middle, Side::Left, Side::Left)?
        .unitize()?;
    let on = target.base_surface().evaluate_point(k, middle)? + n * d;
    let apart = s.evaluate_point(k, middle)?.distance(on);
    if apart.is_nan() || apart > tol {
        return Ok(false);
    }
    // A plane's net has no weights, or weights of 1: its points are its coefficients.
    if net
        .cpts()
        .iter()
        .flatten()
        .any(|c| c.w != NOW && c.w != 1.0)
    {
        return Ok(false);
    }
    // The largest term of a net point `o + u x + v y`: `u x` is at most the largest parameter
    // times the net's side over its parameter length, and `o` at most the point and both. The
    // refinements below take means of the points, so they stay within it.
    let rows = net.cpts();
    let points = rows.iter().flatten().fold(0.0_f64, |m, c| {
        m.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
    });
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Ok(false);
    };
    let (Some(a), Some(b), Some(c)) = (first.first(), first.last(), last.first()) else {
        return Ok(false);
    };
    let from_a = |p: &crate::nurbs::math::CPoint| {
        crate::math::Vec3::new(p.x - a.x, p.y - a.y, p.z - a.z).length()
    };
    let side = from_a(b).max(from_a(c));
    let term = |knots: &[f64]| {
        let (lo, hi) = (*knots.first()?, *knots.last()?);
        Some(lo.abs().max(hi.abs()) * side / (hi - lo))
    };
    let (Some(along_u), Some(along_v)) = (term(net.u_knots()), term(net.v_knots())) else {
        return Ok(false);
    };
    let size = points + along_u + along_v;
    let mut part = extract_patch(net, Rectangle { ul, ur, vb, vt })?;
    let (p, q) = part.degrees();
    // the net made from the plane, and each side of the box cut twice, as `lies_on_extension`
    // counts them
    let mut steps = p.saturating_add(q).saturating_add(2).saturating_mul(2);
    steps = steps.saturating_add(1);
    for (degree, along) in [(p, Direction::U), (q, Direction::V)] {
        if degree < DEGREE {
            steps = steps.saturating_add(DEGREE.saturating_mul(DEGREE - degree));
            part = elevate_degree(&part, DEGREE - degree, along)?;
        }
    }
    // the breakpoints of the base inside the box that the plane's net does not have
    let missing = |base: &[f64], net: &[f64], lo: f64, hi: f64| {
        let mut xs: Vec<f64> = base
            .iter()
            .copied()
            .filter(|x| *x > lo && *x < hi && !net.contains(x))
            .collect();
        xs.dedup();
        xs
    };
    let us = missing(base.u_knots(), part.u_knots(), ul, ur);
    let vs = missing(base.v_knots(), part.v_knots(), vb, vt);
    for (knots, along) in [(us, Direction::U), (vs, Direction::V)] {
        if !knots.is_empty() {
            steps = steps.saturating_add(DEGREE.saturating_mul(knots.len()));
            part = insert_knots(&part, &knots, along)?;
        }
    }
    let part = crate::nurbs::b_spline_surface::p1::BSplineSurface::from_nurb(part, false);
    let ops = steps.saturating_mul(8);
    if ops > 100_000 {
        return Ok(false);
    }
    // each coordinate's rounding, twice for the distance (over √3) and twice for that of `size`
    let rounding = next_up(product_bounds(4.0 * gamma(ops), size).1);
    let bound = sheet_bound(k, target.base_surface(), &part, d)?;
    Ok(sum_bounds(bound, rounding).1 <= tol)
}

/// For a planar face `f` whose boundary edges are all straight lines, proves whether every
/// vertex of `f` lies strictly beyond planar `surface` on `outward`'s side (#33411).
///
/// A planar polygon lies inside the convex hull of its vertices and a half-space of a plane is
/// convex, so checking each vertex through [`crate::offset::offset_executive::reach::beyond_surface`]
/// (which applies interval-arithmetic rounding with `tol`) certifies slanted faces such as
/// chamfers whose axis-aligned bounding box has an empty corner on the unpassed side.
fn planar_face_beyond_plane(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    at: crate::math::Vec3,
    outward: crate::math::Vec3,
    tol: f64,
) -> Result<bool> {
    use crate::offset::offset_executive::reach;
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(false);
    }
    if !matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    ) {
        return Ok(false);
    }
    let edges = face_edges(b, f)?;
    if edges.is_empty() {
        return Ok(false);
    }
    for e in edges {
        if !matches!(
            edge::curve(b, e)?.map(crate::curve::curve::Curve::kind),
            Some(CurveKind::Line(_))
        ) {
            return Ok(false);
        }
    }
    let verts = crate::topology::face::p4::vertices(b, f, None, false, None)?;
    if verts.is_empty() {
        return Ok(false);
    }
    for v in verts {
        let p = vertex::point(b, v)?;
        let pt_box = crate::geom::extent3d::Extent3d::from_points(p, p);
        if !reach::beyond_surface(k, surface, at, outward, &pt_box, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether face `f`, a cone or cylinder about the axis of `surface`, also one, lies wholly past
/// it on `outward`'s side (tangency-labs/solidcraft#40939; [`reach::coaxial_face_beyond`]): the
/// chamfer at the mouth of a hole drafted wider than the chamfer. `false` where an edge of `f`
/// has no certain hull.
///
/// [`reach::coaxial_face_beyond`]: crate::offset::offset_executive::reach::coaxial_face_beyond
fn round_face_beyond_round(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    at: crate::math::Vec3,
    outward: crate::math::Vec3,
    tol: f64,
) -> Result<bool> {
    use crate::offset::offset_executive::reach;
    let Some(own) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    if matches!(own.kind(), SurfaceKind::Plane(_)) {
        return Ok(false);
    }
    let mut boundary = Vec::new();
    let mut tolerance = tol;
    for e in face_edges(b, f)? {
        let hull = edge::curve(b, e)?.and_then(|c| match edge::interval(b, e) {
            Ok(iv) => c.piece_hull_points(&iv),
            Err(_) => None,
        });
        let Some(hull) = hull else {
            return Ok(false);
        };
        boundary.extend(hull);
        tolerance = tolerance.max(edge::tolerance(b, e)?);
    }
    reach::coaxial_face_beyond(k, surface, at, outward, own, &boundary, tolerance)
}

/// Whether `s` is proved to coincide with `target` (e.g., an extension of `target` built by
/// `Surface::extended_sides` during a local operation, which preserves `target`'s exact
/// parameterisation over `target`'s natural domain while extending past its ends) everywhere
/// on the non-degenerate box their two NURBS natural domains share (#34110).
///
/// Nothing is sampled and no existing knot is moved: both NURBS forms are restricted to their
/// shared rectangle (verified bit-for-bit at the boundaries so any boundary knot snap is
/// rejected), brought to a common degree (`elevate_degree`) and exact bit-for-bit knot union
/// (`insert_knots`), and bounded by the exact convex-hull identity for positive-weight NURBS:
///
/// `W(u, v) (P(u, v) - Q(u, v)) = sum N w_i (P_i - Q_i) + sum N (w_i - c v_i) (Q_i - Q(u, v))`
///
/// which yields `||P(u, v) - Q(u, v)|| <= max_i ||P_i - Q_i|| + (max_i |1 - c v_i / w_i|) * diam(Q)`
/// at every parameter `(u, v)` in the shared box, plus any certified procedural net bounds and
/// outward-rounded arithmetic / refinement rounding enclosures.
fn lies_on_extension(k: &Kernel, s: &Surface, target: &Surface, tol: f64) -> Result<bool> {
    use crate::geom::certified::{gamma, next_up, product_bounds, quotient_bounds, sum_bounds};
    use crate::nurbs::math::NOW;
    use crate::nurbs::srf_basic::Direction;
    use crate::nurbs::srf_tool::p1::insert_knots;
    use crate::nurbs::srf_tool::p2::elevate_degree;

    if !(tol.is_finite() && tol >= 0.0) {
        return Ok(false);
    }
    if (s.net_is_fitted() && s.procedural_definition().is_none())
        || (target.net_is_fitted() && target.procedural_definition().is_none())
    {
        return Ok(false);
    }
    let s_bound = s.procedural_definition().map_or(0.0, |d| d.bound());
    let t_bound = target.procedural_definition().map_or(0.0, |d| d.bound());
    if !(s_bound.is_finite() && t_bound.is_finite() && s_bound >= 0.0 && t_bound >= 0.0) {
        return Ok(false);
    }
    let net_bound_hi = sum_bounds(s_bound, t_bound).1;
    if !(net_bound_hi.is_finite() && net_bound_hi <= tol) {
        return Ok(false);
    }
    let (Some(s_form), Some(t_form)) = (as_b_spline(k, s)?, as_b_spline(k, target)?) else {
        return Ok(false);
    };
    let (Some(s_nurb), Some(t_nurb)) = (s_form.gw_nurb(), t_form.gw_nurb()) else {
        return Ok(false);
    };
    let ends = |knots: &[f64]| -> Option<(f64, f64)> {
        let (&a, &b) = (knots.first()?, knots.last()?);
        (a.is_finite() && b.is_finite() && a < b).then_some((a, b))
    };
    let (Some((su0, su1)), Some((sv0, sv1)), Some((tu0, tu1)), Some((tv0, tv1))) = (
        ends(s_nurb.u_knots()),
        ends(s_nurb.v_knots()),
        ends(t_nurb.u_knots()),
        ends(t_nurb.v_knots()),
    ) else {
        return Ok(false);
    };
    let (ul, ur) = (su0.max(tu0), su1.min(tu1));
    let (vb, vt) = (sv0.max(tv0), sv1.min(tv1));
    let u_eps = 1e-12 * (tu1 - tu0).abs().max(1.0);
    let v_eps = 1e-12 * (tv1 - tv0).abs().max(1.0);
    if !(ur - ul > u_eps && vt - vb > v_eps) {
        return Ok(false);
    }
    // Validate homogeneous nets and capture pre-refinement Cartesian/weight scales for
    // bounding any floating-point rounding introduced by patch extraction, degree elevation,
    // or knot insertion.
    let net_scale = |nurb: &crate::nurbs::srf_basic::Surface| -> Option<(f64, f64)> {
        let mut saw_now = false;
        let mut saw_rat = false;
        let mut max_coord = 0.0_f64;
        let mut w_min = f64::INFINITY;
        let mut w_max = 0.0_f64;
        for row in nurb.cpts() {
            for cp in row {
                let (bx, by, bz, w) = if cp.w == NOW {
                    saw_now = true;
                    if !(cp.x.is_finite() && cp.y.is_finite() && cp.z.is_finite()) {
                        return None;
                    }
                    (cp.x.abs(), cp.y.abs(), cp.z.abs(), 1.0)
                } else if cp.w.is_finite() && cp.w > 0.0 {
                    saw_rat = true;
                    let qx = quotient_bounds(cp.x, cp.w);
                    let qy = quotient_bounds(cp.y, cp.w);
                    let qz = quotient_bounds(cp.z, cp.w);
                    let bx = qx.0.abs().max(qx.1.abs());
                    let by = qy.0.abs().max(qy.1.abs());
                    let bz = qz.0.abs().max(qz.1.abs());
                    if !(bx.is_finite() && by.is_finite() && bz.is_finite()) {
                        return None;
                    }
                    (bx, by, bz, cp.w)
                } else {
                    return None;
                };
                max_coord = max_coord.max(bx).max(by).max(bz);
                w_min = w_min.min(w);
                w_max = w_max.max(w);
            }
        }
        if (saw_now && saw_rat) || !(w_min.is_finite() && w_min > 0.0 && w_max.is_finite()) {
            return None;
        }
        let w_ratio_hi = quotient_bounds(w_max, w_min).1;
        w_ratio_hi.is_finite().then_some((max_coord, w_ratio_hi))
    };
    let (Some((s_max_c, s_w_ratio)), Some((t_max_c, t_w_ratio))) =
        (net_scale(s_nurb), net_scale(t_nurb))
    else {
        return Ok(false);
    };
    k.check_cancelled(OP)?;

    let rect = Rectangle { ul, ur, vb, vt };
    let mut steps_p = 0_usize;
    let mut steps_q = 0_usize;
    let mut p = if su0 == ul && su1 == ur && sv0 == vb && sv1 == vt {
        s_nurb.clone()
    } else {
        let (du, dv) = s_nurb.degrees();
        steps_p = steps_p.saturating_add(
            usize::from(su0 != ul || su1 != ur)
                .saturating_mul(du.saturating_add(1).saturating_mul(2))
                .saturating_add(
                    usize::from(sv0 != vb || sv1 != vt)
                        .saturating_mul(dv.saturating_add(1).saturating_mul(2)),
                ),
        );
        extract_patch(s_nurb, rect)?
    };
    let mut q = if tu0 == ul && tu1 == ur && tv0 == vb && tv1 == vt {
        t_nurb.clone()
    } else {
        let (du, dv) = t_nurb.degrees();
        steps_q = steps_q.saturating_add(
            usize::from(tu0 != ul || tu1 != ur)
                .saturating_mul(du.saturating_add(1).saturating_mul(2))
                .saturating_add(
                    usize::from(tv0 != vb || tv1 != vt)
                        .saturating_mul(dv.saturating_add(1).saturating_mul(2)),
                ),
        );
        extract_patch(t_nurb, rect)?
    };
    // Verify boundary knots match `rect` bit-for-bit (reject if `extract_patch` snapped).
    let clamped_ends = |knots: &[f64], deg: usize, lo: f64, hi: f64| -> bool {
        let m = deg.saturating_add(1);
        knots.len() >= m.saturating_mul(2)
            && knots.iter().take(m).all(|&x| x == lo)
            && knots.iter().rev().take(m).all(|&x| x == hi)
    };
    let (pu, pv) = p.degrees();
    let (qu, qv) = q.degrees();
    if !(clamped_ends(p.u_knots(), pu, ul, ur)
        && clamped_ends(p.v_knots(), pv, vb, vt)
        && clamped_ends(q.u_knots(), qu, ul, ur)
        && clamped_ends(q.v_knots(), qv, vb, vt))
    {
        return Ok(false);
    }

    // Geometry-preserving degree elevation to common `(du, dv)`.
    let du = pu.max(qu);
    let dv = pv.max(qv);
    if du > pu {
        steps_p = steps_p.saturating_add(du.saturating_mul(du - pu));
        p = elevate_degree(&p, du - pu, Direction::U)?;
    }
    if dv > pv {
        steps_p = steps_p.saturating_add(dv.saturating_mul(dv - pv));
        p = elevate_degree(&p, dv - pv, Direction::V)?;
    }
    if du > qu {
        steps_q = steps_q.saturating_add(du.saturating_mul(du - qu));
        q = elevate_degree(&q, du - qu, Direction::U)?;
    }
    if dv > qv {
        steps_q = steps_q.saturating_add(dv.saturating_mul(dv - qv));
        q = elevate_degree(&q, dv - qv, Direction::V)?;
    }

    // Exact bit-for-bit interior knot union (no knot snapping or averaging).
    let exact_interior_diffs =
        |a: &[f64], b: &[f64], deg: usize, lo: f64, hi: f64| -> Option<(Vec<f64>, Vec<f64>)> {
            let m = deg.saturating_add(1);
            if a.len() < m.saturating_mul(2) || b.len() < m.saturating_mul(2) {
                return None;
            }
            let a_int = a.get(m..a.len() - m)?;
            let b_int = b.get(m..b.len() - m)?;
            let valid_int = |ks: &[f64]| -> bool {
                let mut prev = lo;
                for &x in ks {
                    if !(x.is_finite() && x > lo && x < hi && x >= prev) {
                        return false;
                    }
                    prev = x;
                }
                true
            };
            if !valid_int(a_int) || !valid_int(b_int) {
                return None;
            }
            let mut to_a = Vec::new();
            let mut to_b = Vec::new();
            let (mut i, mut j) = (0_usize, 0_usize);
            while let (Some(&ka), Some(&kb)) = (a_int.get(i), b_int.get(j)) {
                if ka == kb {
                    i += 1;
                    j += 1;
                } else if ka < kb {
                    to_b.push(ka);
                    i += 1;
                } else {
                    to_a.push(kb);
                    j += 1;
                }
            }
            if let Some(rest) = a_int.get(i..) {
                to_b.extend_from_slice(rest);
            }
            if let Some(rest) = b_int.get(j..) {
                to_a.extend_from_slice(rest);
            }
            Some((to_a, to_b))
        };

    let Some((u_to_p, u_to_q)) = exact_interior_diffs(p.u_knots(), q.u_knots(), du, ul, ur) else {
        return Ok(false);
    };
    if !u_to_p.is_empty() {
        steps_p = steps_p.saturating_add(du.saturating_mul(u_to_p.len()));
        p = insert_knots(&p, &u_to_p, Direction::U)?;
    }
    if !u_to_q.is_empty() {
        steps_q = steps_q.saturating_add(du.saturating_mul(u_to_q.len()));
        q = insert_knots(&q, &u_to_q, Direction::U)?;
    }
    let Some((v_to_p, v_to_q)) = exact_interior_diffs(p.v_knots(), q.v_knots(), dv, vb, vt) else {
        return Ok(false);
    };
    if !v_to_p.is_empty() {
        steps_p = steps_p.saturating_add(dv.saturating_mul(v_to_p.len()));
        p = insert_knots(&p, &v_to_p, Direction::V)?;
    }
    if !v_to_q.is_empty() {
        steps_q = steps_q.saturating_add(dv.saturating_mul(v_to_q.len()));
        q = insert_knots(&q, &v_to_q, Direction::V)?;
    }
    // Confirm the refined knot vectors match bit-for-bit after exact insertion.
    if p.u_knots() != q.u_knots() || p.v_knots() != q.v_knots() {
        return Ok(false);
    }

    // Derived outward-rounded allowance for floating-point rounding in any extraction, degree
    // elevation, or knot insertion performed above (zero when no refinement occurred).
    let refine_err = |steps: usize, max_c: f64, w_ratio: f64| -> Option<f64> {
        if steps == 0 {
            return Some(0.0);
        }
        let k_ops = steps.saturating_mul(8);
        if k_ops > 100_000 {
            return None;
        }
        let g = gamma(k_ops);
        let scale = sum_bounds(max_c, 1.0).1;
        let scaled = product_bounds(w_ratio, scale).1;
        let err = product_bounds(g, scaled).1;
        err.is_finite().then_some(next_up(err))
    };
    let (Some(err_p), Some(err_q)) = (
        refine_err(steps_p, s_max_c, s_w_ratio),
        refine_err(steps_q, t_max_c, t_w_ratio),
    ) else {
        return Ok(false);
    };
    let refine_bound_hi = sum_bounds(err_p, err_q).1;
    if !refine_bound_hi.is_finite() {
        return Ok(false);
    }

    let (p_cpts, q_cpts) = (p.cpts(), q.cpts());
    if p_cpts.is_empty() || p_cpts.len() != q_cpts.len() {
        return Ok(false);
    }
    // Outward-rounded Cartesian coordinate intervals `[(x_lo, x_hi), (y_lo, y_hi), (z_lo, z_hi)]`
    // and exact stored positive weight for a homogeneous control point.
    let decode_bounds = |cp: crate::nurbs::math::CPoint| -> Option<([(f64, f64); 3], f64)> {
        if cp.w == NOW {
            (cp.x.is_finite() && cp.y.is_finite() && cp.z.is_finite())
                .then_some(([(cp.x, cp.x), (cp.y, cp.y), (cp.z, cp.z)], 1.0))
        } else if cp.w.is_finite() && cp.w > 0.0 {
            let bx = quotient_bounds(cp.x, cp.w);
            let by = quotient_bounds(cp.y, cp.w);
            let bz = quotient_bounds(cp.z, cp.w);
            let ok = bx.0.is_finite()
                && bx.1.is_finite()
                && by.0.is_finite()
                && by.1.is_finite()
                && bz.0.is_finite()
                && bz.1.is_finite();
            ok.then_some(([bx, by, bz], cp.w))
        } else {
            None
        }
    };
    let mut scale: Option<f64> = None;
    let mut max_pt_diff_hi = 0.0_f64;
    let mut max_weight_rel_hi = 0.0_f64;
    let mut q_min = [f64::INFINITY; 3];
    let mut q_max = [f64::NEG_INFINITY; 3];
    for (p_row, q_row) in p_cpts.iter().zip(q_cpts.iter()) {
        if p_row.is_empty() || p_row.len() != q_row.len() {
            return Ok(false);
        }
        for (&pc, &qc) in p_row.iter().zip(q_row.iter()) {
            let (Some((bp, wp)), Some((bq, wq))) = (decode_bounds(pc), decode_bounds(qc)) else {
                return Ok(false);
            };
            // Any positive scalar `c` is valid in the identity; choose `wp / wq` at the first
            // control point (exact `1.0` when `wp == wq`).
            let s_factor = *scale.get_or_insert_with(|| if wp == wq { 1.0 } else { wp / wq });
            if !(s_factor.is_finite() && s_factor > 0.0) {
                return Ok(false);
            }
            let diff_hi = if pc.x == qc.x && pc.y == qc.y && pc.z == qc.z && pc.w == qc.w {
                0.0
            } else {
                let axis_hi = |a: (f64, f64), b: (f64, f64)| -> f64 {
                    let lo = sum_bounds(a.0, -b.1).0;
                    let hi = sum_bounds(a.1, -b.0).1;
                    lo.abs().max(hi.abs())
                };
                let dx = axis_hi(bp[0], bq[0]);
                let dy = axis_hi(bp[1], bq[1]);
                let dz = axis_hi(bp[2], bq[2]);
                let sq_x = product_bounds(dx, dx).1;
                let sq_y = product_bounds(dy, dy).1;
                let sq_z = product_bounds(dz, dz).1;
                let sum_xy = sum_bounds(sq_x, sq_y).1;
                let sum_xyz = sum_bounds(sum_xy, sq_z).1;
                if sum_xyz == 0.0 {
                    0.0
                } else {
                    next_up(sum_xyz.sqrt())
                }
            };
            let w_rel_hi = if s_factor == 1.0 && wp == wq {
                0.0
            } else {
                let prod = product_bounds(s_factor, wq);
                let ratio_lo = quotient_bounds(prod.0, wp).0;
                let ratio_hi = quotient_bounds(prod.1, wp).1;
                let delta_lo = sum_bounds(1.0, -ratio_hi).0;
                let delta_hi = sum_bounds(1.0, -ratio_lo).1;
                delta_lo.abs().max(delta_hi.abs())
            };
            if !(diff_hi.is_finite() && w_rel_hi.is_finite()) {
                return Ok(false);
            }
            max_pt_diff_hi = max_pt_diff_hi.max(diff_hi);
            max_weight_rel_hi = max_weight_rel_hi.max(w_rel_hi);
            for ((lo, hi), &(b_lo, b_hi)) in q_min.iter_mut().zip(q_max.iter_mut()).zip(&bq) {
                *lo = lo.min(b_lo);
                *hi = hi.max(b_hi);
            }
        }
    }
    let [qx0, qy0, qz0] = q_min;
    let [qx1, qy1, qz1] = q_max;
    let span_x = sum_bounds(qx1, -qx0).1;
    let span_y = sum_bounds(qy1, -qy0).1;
    let span_z = sum_bounds(qz1, -qz0).1;
    let diam_sq = sum_bounds(
        sum_bounds(
            product_bounds(span_x, span_x).1,
            product_bounds(span_y, span_y).1,
        )
        .1,
        product_bounds(span_z, span_z).1,
    )
    .1;
    let q_diam_hi = if diam_sq == 0.0 {
        0.0
    } else {
        next_up(diam_sq.sqrt())
    };
    let weight_term_hi = product_bounds(max_weight_rel_hi, q_diam_hi).1;
    let sum1_hi = sum_bounds(max_pt_diff_hi, weight_term_hi).1;
    let sum2_hi = sum_bounds(sum1_hi, net_bound_hi).1;
    let total_hi = sum_bounds(sum2_hi, refine_bound_hi).1;
    Ok(q_diam_hi.is_finite() && total_hi.is_finite() && total_hi <= tol)
}

/// (not in the fork, #18252) The features the move of `faces` onto `surfaces` passes whole,
/// each a set of faces that stay, joined through their edges, one of them sharing an edge with
/// a moved face, every one of them past that face's new surface on the side away from the
/// material: its tight box, grown by `tol`, proved there ([`reach::beyond_surface`], read
/// from the moved face's outward normal at the middle of its parameters). Such a feature (a
/// notch through the rim of a side drafted to lean in past it) lies wholly in what the move
/// takes away, so the right body is the move made without it. Its vertex with the moved face
/// and the face beside it has no image (the moved surface and its wall share no point there),
/// which the local operation refuses (`OffsetFailure::SideMissesFace`). Faces of a surface the
/// proof does not cover (a net, a torus), or a feature only partly past the surface, are not
/// taken. Nor is a feature that meets the moved face along a concave edge (solidcraft#33729): it
/// stands out from the face (a boss on a drafted side), material the move does not take away,
/// which stays and runs on to the face's new surface. A passed feature is cut into the
/// material: it meets the moved face only along convex edges.
///
/// # Errors
///
/// Those of the topology walk, the boxes, the normals and the proof.
fn passed_features(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: &[Surface],
    excluded: &[FaceId],
    tol: f64,
) -> Result<Vec<Vec<FaceId>>> {
    use crate::offset::offset_executive::reach;
    use std::collections::BTreeSet;
    let all = crate::topology::brep::p1::faces(b, None)?;
    let mut skip: BTreeSet<FaceId> = faces.iter().chain(excluded).copied().collect();
    let mut found: Vec<Vec<FaceId>> = Vec::new();
    for (&moved, surface) in faces.iter().zip(surfaces) {
        let Some((at, outward)) = outward_normal(k, b, moved)? else {
            continue;
        };
        let mut beyond = Vec::new();
        let mut beyond_set = BTreeSet::new();
        for &f in &all {
            if skip.contains(&f) {
                continue;
            }
            let extent = crate::query::api_queries::face_bounding_box(k, b, f, true)?;
            if reach::beyond_surface(k, surface, at, outward, &extent, tol)?
                || planar_face_beyond_plane(k, b, f, surface, at, outward, tol)?
                || round_face_beyond_round(k, b, f, surface, at, outward, tol)?
            {
                beyond.push(f);
                beyond_set.insert(f);
            }
        }
        if beyond.is_empty() {
            continue;
        }
        let moved_neighbours: BTreeSet<FaceId> = neighbours(b, moved)?.into_iter().collect();
        // joined through their edges, from those beside the moved face
        let mut seen: BTreeSet<FaceId> = BTreeSet::new();
        for &start in &beyond {
            if seen.contains(&start) || !moved_neighbours.contains(&start) {
                continue;
            }
            let mut feature = vec![start];
            seen.insert(start);
            let mut next = 0;
            while let Some(&f) = feature.get(next) {
                next += 1;
                for g in neighbours(b, f)? {
                    if beyond_set.contains(&g) && seen.insert(g) {
                        feature.push(g);
                    }
                }
            }
            if cut_into(k, b, moved, &feature, convex_on_moved)? {
                skip.extend(feature.iter().copied());
                found.push(feature);
            }
        }
    }
    Ok(found)
}

/// (not in the fork, solidcraft#33729) Whether every edge between the moved face `moved` and
/// the faces of `feature` is convex on `moved`'s side (`convex` on `moved`'s use of the edge;
/// [`convex_on_moved`] in the move): the feature is cut into the material (a notch), not
/// standing out from the face (a boss). A feature with no such edge, or an edge `moved` has
/// no use of, is not shown cut in.
///
/// The test only chooses between taking a feature off as passed and leaving it to the local
/// operation, so where it fails (an edge use with no radial partner, a binormal that cannot be
/// evaluated) the answer is main's before #33729: passed. Only a cancel goes on up.
///
/// # Errors
///
/// [`SolidError::is_cancelled`] errors of the topology walk and of `convex`.
fn cut_into(
    k: &Kernel,
    b: &mut Brep,
    moved: FaceId,
    feature: &[FaceId],
    convex: impl FnMut(&Kernel, &mut Brep, EdgeuseId) -> Result<bool>,
) -> Result<bool> {
    match edges_cut_in(k, b, moved, feature, convex) {
        Err(e) if !e.is_cancelled() => Ok(true),
        r => r,
    }
}

/// [`cut_into`]'s walk, its errors not yet read.
fn edges_cut_in(
    k: &Kernel,
    b: &mut Brep,
    moved: FaceId,
    feature: &[FaceId],
    mut convex: impl FnMut(&Kernel, &mut Brep, EdgeuseId) -> Result<bool>,
) -> Result<bool> {
    let Some(own) = crate::topology::face::p2::outer_faceuse(b, moved)? else {
        return Ok(false);
    };
    let mut met = false;
    for e in crate::topology::face::p4::edges(b, moved, None, false, None)? {
        if !edge::faces(b, e, None)?.iter().any(|g| feature.contains(g)) {
            continue;
        }
        let mut used = None;
        for u in edge::edgeuses(b, e, None, None)? {
            if crate::topology::edgeuse::p1::faceuse(b, u)? == Some(own) {
                used = Some(u);
            }
        }
        let Some(used) = used else {
            return Ok(false);
        };
        if !convex(k, b, used)? {
            return Ok(false);
        }
        met = true;
    }
    Ok(met)
}

/// The sector test [`passed_features`] gives [`cut_into`]: [`is_convex_radial_sector`] at
/// five points, within [`TANGENCY_TOL_DEG`].
///
/// [`is_convex_radial_sector`]: crate::topology::edgeuse::p2::is_convex_radial_sector
fn convex_on_moved(k: &Kernel, b: &mut Brep, u: EdgeuseId) -> Result<bool> {
    crate::topology::edgeuse::p2::is_convex_radial_sector(k, b, u, 5, false, TANGENCY_TOL_DEG)
}

// One boundary can have two shells: each owns one use of every face.
fn draft_single_boundary(b: &Brep) -> Result<bool> {
    use crate::topology::face::p2::faceuses;
    use crate::topology::shell::shell_region;

    if b.shells().len() == 1 {
        return Ok(true);
    }
    if b.shells().len() != 2 {
        return Ok(false);
    }
    let (mut inside, mut outside) = (None, None);
    for (id, shell) in b.shells().iter() {
        let Some(region) = shell_region(b, id)? else {
            return Ok(false);
        };
        let uses = shell.get_faceuses()?;
        if uses.len() != b.face_list().len() {
            return Ok(false);
        }
        let slot = if Some(region) == b.infinite_region() {
            &mut outside
        } else {
            &mut inside
        };
        if slot.replace(uses).is_some() {
            return Ok(false);
        }
    }
    let (Some(inside), Some(outside)) = (inside, outside) else {
        return Ok(false);
    };
    for &f in b.face_list() {
        let (Some(a), Some(z)) = faceuses(b, f)? else {
            return Ok(false);
        };
        if a == z
            || !((inside.contains(&a) && outside.contains(&z))
                || (inside.contains(&z) && outside.contains(&a)))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// A cap/flat edge is eligible only if it is an entire, bounded line segment.
fn draft_chord_endpoints(
    b: &Brep,
    edge: EdgeId,
    tol: f64,
) -> Result<Option<[crate::math::Vec3; 2]>> {
    if !matches!(
        edge::curve(b, edge)?.map(crate::curve::curve::Curve::kind),
        Some(CurveKind::Line(_))
    ) {
        return Ok(None);
    }
    let (Some(a), Some(z)) = edge::start_end_vertices(b, edge)? else {
        return Ok(None);
    };
    let (a, z) = (vertex::point(b, a)?, vertex::point(b, z)?);
    Ok(((a - z).length() > tol).then_some([a, z]))
}

/// Exact cylindrical stock and the side of its flat to fill. Selected
/// before editing, only for an unbroken cylindrical wall and two plain caps.
struct DraftCylinderCompletion {
    frame: crate::geom::axis2_placement::Axis2Placement,
    radius: f64,
    height: f64,
    flat_out: crate::math::Vec3,
}

impl DraftCylinderCompletion {
    fn add_missing_segment(
        self,
        k: &mut Kernel,
        b: &mut Brep,
        chord_point: crate::math::Vec3,
    ) -> Result<bool> {
        use crate::boolean::api_brep::{boolean_union, boolean_with_options};
        use crate::boolean::merge::MergeOptions;
        use crate::geom::a_object::BooleanOperation;
        use crate::primitive::api_primitives::create_cylinder_on;
        use crate::query::api_queries::brep_bounding_box;
        use crate::topology::brep::planar_section::create_plane_from_bbox;
        use crate::topology::brep::sheet::sheet_on;

        let tol = b.tolerance();
        let stock = create_cylinder_on(k, &self.frame, self.radius, self.height)?;
        let bbox = brep_bounding_box(k, &stock, true)?;
        let Some(tool) = create_plane_from_bbox(k, &bbox, chord_point, self.flat_out, tol)? else {
            return Ok(false);
        };
        let (sheet, _) = sheet_on(k, tool, tol)?;
        // Keep only stock on the removed side of the original flat. Union
        // it onto the original, so its cap and wall ancestry can be carried.
        let options = MergeOptions::new(false, false, false, false, false);
        let segment =
            boolean_with_options(k, stock, sheet, BooleanOperation::Slice, options)?.result;
        *b = boolean_union(k, std::mem::take(b), segment)?;
        Ok(true)
    }
}

/// The topology required to restore the selected wall and its neutral chord after slicing.
struct DraftRim {
    normal: crate::math::Vec3,
    walls: Vec<FaceId>,
    chord: EdgeId,
    cap: FaceId,
    ends: [crate::math::Vec3; 2],
    completion: Option<DraftCylinderCompletion>,
}

/// Select the slice route before editing: one cap's cylinder section is entirely
/// kept, and the tilted plane crosses the other along the original neutral chord.
/// A cap within the tolerance band is not classified as having lost its corner.
fn draft_rim(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    point: crate::math::Vec3,
    raw_normal: crate::math::Vec3,
) -> Result<Option<DraftRim>> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::geom::interval_vector::{cross, dot, norm};
    use crate::query::api_queries::{brep_bounding_box, face_bounding_box};
    use crate::query::same_surface::{same_surface, Analytic};
    use crate::topology::brep::p2::is_manifold_solid;
    use crate::topology::face::p2::{loops, surface};

    if !matches!(
        surface(b, face)?.as_ref().map(|s| s.kind()),
        Some(SurfaceKind::Plane(_))
    ) || loops(b, face, false, None)?.len() != 1
    {
        return Ok(None);
    }
    let Some((_, old_out)) = outward_normal(k, b, face)? else {
        return Ok(None);
    };
    let normal = if raw_normal.dot(old_out) > 0.0 {
        raw_normal
    } else {
        -raw_normal
    };
    let around = neighbours(b, face)?;
    let mut caps = Vec::new();
    let mut walls = Vec::new();
    let mut cylinders = Vec::new();
    for &side in &around {
        match surface(b, side)?.as_ref().map(|s| s.kind()) {
            Some(SurfaceKind::Plane(p)) => {
                let Some((_, cap_normal)) = outward_normal(k, b, side)? else {
                    return Ok(None);
                };
                caps.push((side, p.position().origin(), cap_normal));
            }
            Some(SurfaceKind::Cone(c)) if c.is_cylinder() => {
                let pos = c.rev().position();
                let Ok(axis) = pos.z_axis().unitize() else {
                    return Ok(None);
                };
                walls.push(side);
                cylinders.push(Analytic::Cylinder {
                    origin: pos.origin(),
                    axis,
                    radius: c.base_radius(),
                });
            }
            _ => return Ok(None),
        }
    }
    let [first, second] = caps.as_slice() else {
        return Ok(None);
    };
    let Some(reference) = cylinders.first() else {
        return Ok(None);
    };
    let ivl = |v: crate::math::Vec3| [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)];
    let sub = |[ax, ay, az]: [Ivl; 3], [bx, by, bz]: [Ivl; 3]| [ax - bx, ay - by, az - bz];
    let tol = b.tolerance();
    let bounds = brep_bounding_box(k, b, true)?;
    let scale = norm(sub(ivl(bounds.max()), ivl(bounds.min())));
    let parallel = |a, b| (norm(cross(ivl(a), ivl(b))) * scale).hi <= tol;
    if !parallel(first.2, second.2) || dot(ivl(first.2), ivl(second.2)).hi >= 0.0 {
        return Ok(None);
    }
    let mut neutral_cap = None;
    for cylinder in &cylinders {
        if !same_surface(reference, cylinder, tol, &bounds)? {
            return Ok(None);
        }
        let Analytic::Cylinder {
            origin,
            axis,
            radius,
        } = *cylinder
        else {
            return Ok(None);
        };
        let lean = dot(ivl(old_out), ivl(axis)) * scale;
        if !(lean.lo >= -tol && lean.hi <= tol) {
            return Ok(None);
        }
        // Signed extent of the cap's full cylinder section against the draft
        // plane. Project the normal along the cylinder's axis onto the cap:
        // that accounts for the cap plane's small residual tilt as well.
        let extent =
            |(_, cap_point, cap_normal): (FaceId, crate::math::Vec3, crate::math::Vec3)| {
                let n = ivl(cap_normal);
                let a = ivl(axis);
                let axial = dot(n, a);
                if !parallel(cap_normal, axis) || (axial.lo <= 0.0 && axial.hi >= 0.0) {
                    return None;
                }
                let p = ivl(normal);
                let ratio = dot(p, a) / axial;
                let middle = dot(sub(ivl(origin), ivl(point)), p)
                    + dot(sub(ivl(cap_point), ivl(origin)), n) * ratio;
                let radial = sub(p, n.map(|component| component * ratio));
                let reach = Ivl::from(radius) * norm(radial);
                let (lo, hi) = (middle - reach, middle + reach);
                (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
            };
        let (Some((a_lo, a_hi)), Some((b_lo, b_hi))) = (extent(*first), extent(*second)) else {
            return Ok(None);
        };
        let cap = if a_hi.hi < -tol && b_lo.hi < -tol && b_hi.lo > tol {
            second.0
        } else if b_hi.hi < -tol && a_lo.hi < -tol && a_hi.lo > tol {
            first.0
        } else {
            return Ok(None);
        };
        if neutral_cap.replace(cap).is_some_and(|other| other != cap) {
            return Ok(None);
        }
    }
    let Some(cap) = neutral_cap else {
        return Ok(None);
    };
    if !draft_single_boundary(b)? || !is_manifold_solid(b)? {
        return Ok(None);
    }
    // Other faces must be disjoint from the cut and cylindrical (e.g. a
    // through-bore). A second flat is not handled by this specialized route.
    for &other in b.face_list() {
        if other == face || around.contains(&other) {
            continue;
        }
        if !matches!(surface(b, other)?.as_ref().map(|s| s.kind()), Some(SurfaceKind::Cone(c)) if c.is_cylinder())
            || !face_bounding_box(k, b, other, true)?
                .corners()
                .iter()
                .all(|&p| (p - point).dot(normal) < -tol)
        {
            return Ok(None);
        }
    }
    let mut neutral_chord = None;
    for chord in face_edges(b, face)? {
        if face_across(b, chord, face)? != Some(cap) {
            continue;
        }
        let Some(ends) = draft_chord_endpoints(b, chord, tol)? else {
            continue;
        };
        if ends.iter().all(|&p| (p - point).dot(normal).abs() <= tol)
            && neutral_chord.replace((chord, ends)).is_some()
        {
            return Ok(None);
        }
    }
    // One continuous cylindrical skin and two simply bounded caps, with
    // no other faces, define a plain cylinder clipped by the selected
    // plane. The cap/axis and cylinder tests above certify its supports.
    // Do not construct stock for a split skin, an internal bore, or other
    // faces: those continue to use the existing feature-repair route.
    let completion = if let (
        [wall],
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        },
    ) = (walls.as_slice(), *reference)
    {
        if b.face_list()
            .iter()
            .all(|f| [face, *wall, first.0, second.0].contains(f))
            && loops(b, first.0, false, None)?.len() == 1
            && loops(b, second.0, false, None)?.len() == 1
        {
            let lo = (first.1 - origin).dot(axis);
            let hi = (second.1 - origin).dot(axis);
            let height = (hi - lo).abs();
            // Put the temporary stock's seam on the kept side. The missing
            // segment then contributes no seam of its own to the cylindrical wall.
            let radial = axis * old_out.dot(axis) - old_out;
            if let Ok(x) = radial.unitize() {
                (height > tol).then(|| DraftCylinderCompletion {
                    frame: crate::geom::axis2_placement::Axis2Placement::new(
                        origin + axis * lo.min(hi),
                        x,
                        axis.cross(x),
                    ),
                    radius,
                    height,
                    flat_out: old_out,
                })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    Ok(neutral_chord.map(|(chord, ends)| DraftRim {
        normal,
        walls,
        chord,
        cap,
        ends,
        completion,
    }))
}

fn recut_drafted_flat(
    k: &mut Kernel,
    b: &mut Brep,
    face: FaceId,
    point: crate::math::Vec3,
    plan: DraftRim,
    definition: Option<&crate::offset::draft::definition::DraftDefinition>,
) -> Result<bool> {
    use crate::boolean::api_brep::boolean_with_options;
    use crate::boolean::merge::MergeOptions;
    use crate::geom::a_object::BooleanOperation;
    use crate::query::api_queries::brep_bounding_box;
    use crate::query::same_surface::{same_surface, Analytic};
    use crate::topology::brep::p2::is_manifold_solid;
    use crate::topology::brep::planar_section::create_plane_from_bbox;
    use crate::topology::brep::sheet::sheet_on;
    use crate::topology::face::p2::surface;

    // The chord uses a negative code and faces use unique positive codes.
    // This temporary namespace is used only when no FollowedBlend marks exist.
    const CHORD_MARK: i64 = -100_000;
    const FIRST_FACE_MARK: i64 = 100_000;
    let DraftRim {
        normal,
        walls,
        chord,
        cap,
        ends: [a, z],
        completion,
    } = plan;
    let tol = b.tolerance();
    let chord_attributes = keep(b, EntityRef::Edge(chord));

    // Keep the selected wall's attributes, including its draft and history marks.
    let wall_attributes: Vec<_> = b
        .entity_attributes(EntityRef::Face(face))
        .into_iter()
        .map(|(_, a)| a.clone())
        .collect();
    let original: Vec<_> = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| f != face)
        .collect();
    // Reuse the kernel's merge-aware, temporary face marks to prove ancestry
    // even for callers that haven't requested ops history. Never overwrite
    // an existing mark; rollback discards our marks on any refusal.
    if b.attributed_entities().into_iter().any(|e| {
        b.entity_attributes(e)
            .into_iter()
            .any(|(_, a)| a.attribute_id() == ids::FOLLOWED_BLEND)
    }) {
        return Ok(false);
    }
    FollowedBlendMark::add(b, Some(EntityRef::Edge(chord)), CHORD_MARK)?;
    let mut cap_code = None;
    let mut wall = Vec::new();
    let mut other = Vec::new();
    for (&f, code) in original.iter().zip(FIRST_FACE_MARK..) {
        FollowedBlendMark::add(b, Some(EntityRef::Face(f)), code)?;
        if f == cap {
            cap_code = Some(code);
        }
        if walls.contains(&f) {
            wall.push(code);
        } else {
            other.push(code);
        }
    }
    // Healing may merge co-cylindrical pieces but may not lose or duplicate
    // an origin. Caps and unrelated faces must remain one-to-one.
    let carried_groups = |body: &Brep, exclude: Option<FaceId>| {
        let mut groups = Vec::new();
        let mut seen = Vec::new();
        for &f in body.face_list() {
            if Some(f) == exclude {
                continue;
            }
            let (_, mark) = FollowedBlendMark::on(body, EntityRef::Face(f))?;
            let mut codes = mark.codes.clone();
            codes.sort_unstable();
            let valid = match codes.as_slice() {
                [id] => other.contains(id) || wall.contains(id),
                [] => false,
                ids => ids.iter().all(|id| wall.contains(id)),
            };
            if !valid {
                return None;
            }
            seen.extend(codes.iter().copied());
            groups.push(codes);
        }
        seen.sort_unstable();
        if !seen
            .into_iter()
            .eq(FIRST_FACE_MARK..FIRST_FACE_MARK + i64::try_from(original.len()).ok()?)
        {
            return None;
        }
        groups.sort_unstable();
        Some(groups)
    };
    let analytic_completion = completion.is_some();
    if let Some(completion) = completion {
        if !completion.add_missing_segment(k, b, a)? {
            return Ok(false);
        }
    } else {
        let mut heal = FeatureExecutive::new(k, b)?;
        let Some(index) = heal.add_feature(
            k,
            &[face],
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        )?
        else {
            return Ok(false);
        };
        if !heal
            .features()
            .get(index)
            .is_some_and(|f| f.loops.len() == 1 && f.faces.as_slice() == [face])
            || !heal.do_defeature(k)?.is_empty()
        {
            return Ok(false);
        }
        drop(heal);
        let patches: Vec<_> = b
            .face_list()
            .iter()
            .copied()
            .filter(|f| !original.contains(f))
            .collect();
        remove_patch_rims(k, b, &original, &patches)?;
    }
    let Some(expected_groups) = carried_groups(b, None) else {
        return Ok(false);
    };
    if !is_manifold_solid(b)? {
        return Ok(false);
    }
    let bbox = brep_bounding_box(k, b, true)?;
    // Slice keeps the front of its sheet; point its normal into the kept side.
    let Some(tool) = create_plane_from_bbox(k, &bbox, point, -normal, tol)? else {
        return Ok(false);
    };
    let (sheet, _) = sheet_on(k, tool, tol)?;
    let options = MergeOptions::new(false, false, false, false, false);
    let mut result = boolean_with_options(
        k,
        std::mem::take(b),
        sheet,
        BooleanOperation::Slice,
        options,
    )?
    .result;
    if !draft_single_boundary(&result)? || !is_manifold_solid(&result)? {
        return Ok(false);
    }
    let target = Analytic::Plane { point, normal };
    let mut section = None;
    for &f in result.face_list() {
        let Some(s) = surface(&result, f)? else {
            return Ok(false);
        };
        let SurfaceKind::Plane(p) = s.kind() else {
            continue;
        };
        let candidate = Analytic::Plane {
            point: p.position().origin(),
            normal: p.evaluate_normal(),
        };
        if !same_surface(&target, &candidate, tol, &bbox)? {
            continue;
        }
        let Some((_, out)) = outward_normal(k, &result, f)? else {
            return Ok(false);
        };
        if out.dot(normal) <= 0.0 || section.replace(f).is_some() {
            return Ok(false);
        }
    }
    let Some(section) = section else {
        return Ok(false);
    };
    if FollowedBlendMark::on(&result, EntityRef::Face(section)).is_some()
        || carried_groups(&result, Some(section)).as_ref() != Some(&expected_groups)
    {
        return Ok(false);
    }

    // Prove that the rebuilt chord joins the replacement section to the
    // original cap and covers the same bounded segment, in either orientation.
    let Some(cap_code) = cap_code else {
        return Ok(false);
    };
    let mut replacement = None;
    for e in face_edges(&result, section)? {
        let Some(cap) = face_across(&result, e, section)? else {
            continue;
        };
        if FollowedBlendMark::on(&result, EntityRef::Face(cap))
            .is_none_or(|(_, mark)| mark.codes.as_slice() != [cap_code])
        {
            continue;
        }
        let Some([start, end]) = draft_chord_endpoints(&result, e, tol)? else {
            continue;
        };
        let near = |u: crate::math::Vec3, v: crate::math::Vec3| (u - v).length() <= tol;
        if ((near(a, start) && near(z, end)) || (near(a, end) && near(z, start)))
            && replacement.replace(e).is_some()
        {
            return Ok(false);
        }
    }
    let Some(replacement) = replacement else {
        return Ok(false);
    };
    let target = EntityRef::Edge(replacement);
    let mut already_carried = false;
    for &e in result.edge_list() {
        if FollowedBlendMark::has(&result, Some(EntityRef::Edge(e)), CHORD_MARK) {
            if e != replacement {
                return Ok(false);
            }
            already_carried = true;
        }
    }
    if !already_carried {
        // Never overwrite history belonging to a different original edge.
        if result
            .entity_attributes(target)
            .into_iter()
            .any(|(_, old)| {
                chord_attributes
                    .iter()
                    .any(|attr| attr.attribute_id() == old.attribute_id())
            })
        {
            return Ok(false);
        }
        put(&mut result, &chord_attributes, Some(target))?;
    }
    FollowedBlendMark::remove_from_topology(&mut result)?;
    for a in wall_attributes {
        result.add_attribute(EntityRef::Face(section), a)?;
    }
    if let Some(definition) = definition {
        let face = result.face_mut(section)?;
        let Some(surface) = face.surface.as_mut() else {
            return Ok(false);
        };
        definition.recertify(k, surface)?;
        surface.set_draft_definition(definition.clone());
    }
    if analytic_completion {
        crate::topology::brep::seam_turn::store_exact_seam_curves(k, &mut result)?;
    }
    *b = result;
    Ok(true)
}

/// Keep the certified rim edit only after all geometry and ancestry checks pass.
fn apply_draft_rim(
    k: &mut Kernel,
    b: &mut Brep,
    face: FaceId,
    point: crate::math::Vec3,
    plan: DraftRim,
    definition: Option<&crate::offset::draft::definition::DraftDefinition>,
) -> Result<()> {
    if b.with_rollback_untouched(
        |b| recut_drafted_flat(k, b, face, point, plan, definition),
        |r| matches!(r, Ok(true)),
    )? {
        Ok(())
    } else {
        Err(Failure::new(OP, OffsetFailure::ReachUncertified { face }).into_error())
    }
}

/// How many outlines the faces of `b` have beside one each: a hole or a pin on a face adds one.
fn inner_outlines(b: &Brep) -> Result<usize> {
    let mut inner = 0;
    for f in crate::topology::brep::p1::faces(b, None)? {
        let outlines = crate::topology::face::p2::loops(b, f, false, None)?.len();
        inner += outlines.saturating_sub(1);
    }
    Ok(inner)
}

/// The holes and pins of a body, read before a move: the walls beside its inner outlines and its
/// Euler number (`V - E + 2F - L`), which a hole right through takes 2 from.
struct Holes {
    /// The walls that are cylinders, and the cylinders behind a rounded or chamfered rim, each with
    /// how many faces of the body are on it.
    cylinders: Vec<(holes::Cylinder, usize)>,
    /// The other walls, `None` for one on no plane or cone.
    others: Vec<Option<Implicit>>,
    euler: isize,
}

impl Holes {
    /// Those of `b`, whose faces `moved` are to move: a wall that moves is not looked for after.
    fn of(k: &Kernel, b: &Brep, moved: &[FaceId]) -> Result<Self> {
        let tol = b.tolerance();
        let mut moving = Vec::new();
        for &f in moved {
            moving.extend(holes::cylinder_of(k, b, f, tol)?);
        }
        let (mut cylinders, mut others) = (Vec::new(), Vec::new());
        let mut seen: BTreeSet<FaceId> = moved.iter().copied().collect();
        for f in crate::topology::brep::p1::faces(b, None)? {
            let outer = crate::topology::face::p2::outer_loops(b, f)?;
            for l in crate::topology::face::p2::loops(b, f, false, None)? {
                if outer.contains(&l) {
                    continue;
                }
                let mut walls = BTreeSet::new();
                for e in crate::topology::loopuse::loop_edges(b, l)?
                    .into_iter()
                    .flatten()
                {
                    walls.extend(edge::faces(b, e, None)?);
                }
                walls.remove(&f);
                for &wall in &walls {
                    if !seen.insert(wall) {
                        continue;
                    }
                    let found = match holes::cylinder_of(k, b, wall, tol)? {
                        Some(cylinder) => Some(cylinder),
                        None => behind_rim(k, b, f, wall, &walls)?,
                    };
                    match found {
                        Some(c) if moving.iter().any(|m| holes::same_cylinder(&c, m, tol)) => {}
                        Some(c) => cylinders.push(c),
                        None => others.push(flat_or_cone(k, b, wall)?),
                    }
                }
            }
        }
        let there = cylinders_of(k, b)?;
        let cylinders = cylinders
            .into_iter()
            .map(|c| (c, faces_on(&c, &there, tol)))
            .collect();
        let euler = euler_number(b)?;
        Ok(Self {
            cylinders,
            others,
            euler,
        })
    }

    /// Whether one of them is gone from `b`, the body after the move: no face is on one of the
    /// cylinders, or a hole right through is gone (the number is larger) and a wall has fewer faces
    /// or is not found. A hole with all its wall there is no loss: a bore can come to open
    /// through the side that moved, and a blind hole too, which makes the number smaller.
    fn lost_in(&self, k: &Kernel, b: &Brep) -> Result<bool> {
        let tol = b.tolerance();
        let fewer = euler_number(b)? > self.euler;
        let there = cylinders_of(k, b)?;
        let gone = self.cylinders.iter().any(|(wall, before)| {
            let now = faces_on(wall, &there, tol);
            now == 0 || (fewer && now < *before)
        });
        Ok(gone || (fewer && !self.others_in(k, b)?))
    }

    /// Whether the walls that are no cylinders are all in `b` where they were: then no hole is gone
    /// that [`Self::lost_in`] does not tell of. One that moved, or that is on no plane or cone, is
    /// not found.
    fn others_in(&self, k: &Kernel, b: &Brep) -> Result<bool> {
        let mut there = Vec::new();
        if !self.others.is_empty() {
            for f in crate::topology::brep::p1::faces(b, None)? {
                there.extend(flat_or_cone(k, b, f)?);
            }
        }
        let tol = b.tolerance();
        Ok(self.others.iter().all(|wall| {
            wall.is_some_and(|w| there.iter().any(|now| same_implicit(&w, now, tol, 1.0)))
        }))
    }
}

/// The cylinder of each face of `b` that is on one.
fn cylinders_of(k: &Kernel, b: &Brep) -> Result<Vec<holes::Cylinder>> {
    let tol = b.tolerance();
    let mut there = Vec::new();
    for f in crate::topology::brep::p1::faces(b, None)? {
        there.extend(holes::cylinder_of(k, b, f, tol)?);
    }
    Ok(there)
}

/// How many of the faces' cylinders `there` are the cylinder `wall`.
fn faces_on(wall: &holes::Cylinder, there: &[holes::Cylinder], tol: f64) -> usize {
    there
        .iter()
        .filter(|now| holes::same_cylinder(wall, now, tol))
        .count()
}

/// The plane or cone face `f` lies on exactly, or `None` for a face on another surface.
fn flat_or_cone(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Implicit>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    Ok(analytic_of(k, surface, b.tolerance())?
        .filter(|a| a.exact && matches!(a.implicit, Implicit::Plane { .. } | Implicit::Cone { .. }))
        .map(|a| a.implicit))
}

/// The cylinder behind `rim`, one of the faces `walls` beside an inner outline of `f`: a hole's rim
/// that is rounded or chamfered has the hole's own wall, and nothing else, behind it. `None` for a
/// flat wall, or one with other faces behind it.
fn behind_rim(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    rim: FaceId,
    walls: &BTreeSet<FaceId>,
) -> Result<Option<holes::Cylinder>> {
    if matches!(flat_or_cone(k, b, rim)?, Some(Implicit::Plane { .. })) {
        return Ok(None);
    }
    let tol = b.tolerance();
    let mut found: Option<holes::Cylinder> = None;
    for g in neighbours(b, rim)? {
        if g == f || walls.contains(&g) {
            continue;
        }
        let Some(wall) = holes::cylinder_of(k, b, g, tol)? else {
            return Ok(None);
        };
        if found.is_some_and(|c| !holes::same_cylinder(&c, &wall, tol)) {
            return Ok(None);
        }
        found = Some(wall);
    }
    Ok(found)
}

/// `V - E + 2F - L` of `b`'s vertices, edges, faces and loops.
fn euler_number(b: &Brep) -> Result<isize> {
    use crate::topology::brep::p1;
    let mut sum = p1::vertices(b, None)?.len() as isize - p1::edges(b, None)?.len() as isize;
    for f in p1::faces(b, None)? {
        sum += 2 - crate::topology::face::p2::loops(b, f, false, None)?.len() as isize;
    }
    Ok(sum)
}

/// Whether `e`, or the error of a stage it comes from, is an offset face's loops crossing.
fn loops_crossed(e: &SolidError) -> bool {
    std::iter::successors(Some(e), |e| e.cause())
        .any(|e| matches!(e.offset_failure(), Some(OffsetFailure::LoopsCross { .. })))
}

/// Whether the round `f` is on a convex edge, by the `bulge` of its surface
/// ([`Recognised::Blend`]), whose normals the face can turn round.
fn bulges_out(b: &Brep, f: FaceId, bulge: f64) -> Result<bool> {
    let outer = crate::topology::face::p2::outer_faceuse(b, f)?
        .ok_or_else(|| failed(OffsetFailure::FaceHasNoOuterFaceuse { face: f }))?;
    let with_surface = b.faceuse(outer)?.orientation == OrientType::Same;
    Ok((bulge > 0.0) == with_surface)
}

/// The faces of `b` that share an edge with face `f` (not `f`).
fn neighbours(b: &Brep, f: FaceId) -> Result<Vec<FaceId>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        for g in edge::faces(b, e, None)? {
            if g != f && seen.insert(g) {
                out.push(g);
            }
        }
    }
    Ok(out)
}

/// A point of face `f`'s surface, at the middle of the face's parameters, and the face's
/// outward normal there: its surface's normal, turned with the face's use on the outside of
/// the body; `None` without such a use or a normal.
pub(crate) fn outward_normal(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
) -> Result<Option<(crate::math::Vec3, crate::math::Vec3)>> {
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let same = b.faceuse(fu)?.orientation == OrientType::Same;
    Ok(Some((at, if same { normal } else { normal * -1.0 })))
}

/// How far `by` takes the flat face `f` out of the body, along the face's outward normal:
/// negative into it, zero for a face without a normal.
///
/// # Errors
/// Those of the surface's evaluation and of the topology queries.
pub fn outward_move(k: &Kernel, b: &Brep, f: FaceId, by: crate::math::Vec3) -> Result<f64> {
    Ok(outward_normal(k, b, f)?.map_or(0.0, |(_, out)| out.dot(by)))
}

/// Whether the blend `id`, whose contact line `rail` lies on the flat face `moved`, fills an inside
/// corner of it: its other contact line stands off the face on the outer side. A round on an
/// outside edge has it below.
fn rises_from(
    k: &Kernel,
    b: &Brep,
    moved: FaceId,
    id: &FilletIdentification,
    rail: EdgeId,
) -> Result<bool> {
    let across = if id.rail_edges_min.contains(&rail) {
        &id.rail_edges_max
    } else {
        &id.rail_edges_min
    };
    let (Some((at, out)), Some(&other)) = (outward_normal(k, b, moved)?, across.first()) else {
        return Ok(false);
    };
    let Some(curve) = edge::curve(b, other)? else {
        return Ok(false);
    };
    let on = curve.evaluate_point(k, edge::interval(b, other)?.mid())?;
    Ok((on - at).dot(out) > 0.0)
}

/// An outer round whose inside corner a shell left sharp: the wall takes all of its radius but
/// a rest too small for a fillet ([`is_radius_supported`], solidcraft#30027).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharpInside {
    /// A point of the outer round, inside its face; `None` where none was found.
    pub at: Option<crate::math::Point3>,
    /// The radius left for the inside round: the outer round's less the wall.
    pub radius: f64,
    /// The least radius a fillet builds on the body.
    pub least: f64,
}

/// What [`sharpen_inside_rounds`] did to the cavity's source.
#[derive(Debug, Default)]
pub(super) struct Sharpened {
    /// Whether it took any round off, so that the source is not the body any more.
    pub(super) changed: bool,
    /// The rounds taken off though some radius was left for them inside. Not those the wall
    /// takes whole: their inside corner is sharp in any shell.
    pub(super) corners: Vec<SharpInside>,
}

/// On the private source of an open shell, take off convex rounds whose two walls
/// move inward together and leave a positive radius too small for a fillet (#30027).
/// Also remove an entire collapsed rim when it rides onto another collapsing round:
/// remove the outermost chain first so the offset can then mate across the lower
/// rounds. The outer operand keeps the original faces in both cases.
pub(super) fn sharpen_inside_rounds(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<Sharpened> {
    if open.is_empty() {
        return Ok(Sharpened::default());
    }
    let faces = crate::topology::brep::p1::faces(b, None)?;
    let collapsed_rim = collapsed_round_rim(k, b, &faces, open, wall)?;
    let removed_rim = if collapsed_rim.is_empty() {
        false
    } else {
        let members: Vec<_> = collapsed_rim.into_iter().collect();
        match remove_cavity_rounds(k, b, open, &members) {
            Ok(()) => true,
            // Chain removal plans the sharp intersections and rolls back an
            // unremovable edit. Such a rim cannot supply a cavity operand.
            Err(e) if e.kind() == crate::error::ErrorKind::NotARemovableFillet => false,
            Err(e) => return Err(e),
        }
    };
    let faces = if removed_rim {
        crate::topology::brep::p1::faces(b, None)?
    } else {
        faces
    };
    let only_rim = Sharpened {
        changed: removed_rim,
        corners: Vec::new(),
    };
    let mut rounds = Vec::new();
    let mut radii = Vec::new();
    for f in faces {
        k.check_cancelled(OP)?;
        if open.contains(&f) {
            continue;
        }
        if let Some(section) = inside_round_supports(k, b, f, open, wall, false)? {
            rounds.push(f);
            radii.push((f, section.radius));
        }
    }
    if rounds.is_empty() {
        return Ok(only_rim);
    }
    // Only the faces bordering the whole selection need to grow. A section at
    // the end of another section goes away with it.
    for &f in &rounds {
        k.check_cancelled(OP)?;
        let edges = face_edges(b, f)?;
        let mut joins = 0;
        for &e in &edges {
            k.check_cancelled(OP)?;
            let Some(other) = face_across(b, e, f)? else {
                continue; // the round's own seam
            };
            if rounds.contains(&other) {
                joins += 1;
                continue;
            }
            let Some(s) = crate::topology::face::p2::surface(b, other)? else {
                return Ok(only_rim);
            };
            if !grows_exactly(s)? {
                return Ok(only_rim);
            }
        }
        // The chain edit joins opposite ends of four-sided sections. A lone
        // ring has no joins and uses the ordinary ring edit instead.
        if joins > 0 && (edges.len() != 4 || joins > 2) {
            return Ok(only_rim);
        }
    }

    // the points are read off the rounds before they go
    let corners = sharp_corners(k, b, &radii, wall)?;
    // At a smooth corner all four edges of a section can be tangent. Remove
    // adjoining sections together so the chain identifies each section's ends.
    remove_cavity_rounds(k, b, open, &rounds)?;
    Ok(Sharpened {
        changed: true,
        corners,
    })
}

/// The [`SharpInside`] of each of `rounds` (a face of `b` and its radius) under a wall of `wall`.
/// A radius that differs from the wall by no more than the rounding of the two numbers
/// ([`EFF_ZERO`](crate::math::EFF_ZERO) of it: 0.1 + 0.2 beside 0.3) is the wall's own, and leaves
/// none.
///
/// The points only say where: finding them spends none of the shell's work budget, and one that
/// is not found is left out. They are read off a copy, as the classifications may make UV trims
/// on the body they read and the cavity is made from `b`.
///
/// # Errors
/// A cancellation.
fn sharp_corners(
    k: &Kernel,
    b: &Brep,
    rounds: &[(FaceId, f64)],
    wall: f64,
) -> Result<Vec<SharpInside>> {
    fn found<T>(r: Result<T>) -> Result<Option<T>> {
        match r {
            Err(e) if e.is_cancelled() => Err(e),
            r => Ok(r.ok()),
        }
    }

    let left: Vec<_> = rounds
        .iter()
        .map(|&(f, outer)| (f, outer, outer - wall))
        .filter(|&(_, outer, radius)| radius > crate::math::EFF_ZERO * outer)
        .collect();
    if left.is_empty() {
        return Ok(Vec::new());
    }
    let least = SUPPORTED_TOLERANCES * b.tolerance();
    k.with_diagnostic_query(|k| {
        let mut probe = found(b.clone_standing_for_self_keeping_definitions())?;
        let mut corners = Vec::new();
        for (f, _, radius) in left {
            k.check_cancelled(OP)?;
            let at = match &mut probe {
                Some(probe) => found(super::wall_room::point_inside(k, probe, f))?.flatten(),
                None => None,
            };
            corners.push(SharpInside { at, radius, least });
        }
        Ok(corners)
    })
}

fn remove_cavity_rounds(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    rounds: &[FaceId],
) -> Result<()> {
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let result = crate::blend::fillet_removal::delete_fillet_faces(k, b, rounds, None);
    b.set_editing_enabled(editing);
    result?;
    // A cap at a round's end may disappear if no area remains. Each selected
    // opening must still be a face of the cavity source.
    let remaining = crate::topology::brep::p1::faces(b, None)?;
    if open.iter().any(|f| !remaining.contains(f)) {
        return Err(defect(
            "sharpening the shell cavity removed a selected opening",
            SM_ERR,
        ));
    }
    Ok(())
}

/// Find whole planar rims made of collapsing round sections. At least one section
/// must ride on a collapsing support. A strip whose other support survives is
/// already handled by mating its rails in the offset executive.
fn collapsed_round_rim(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    open: &[FaceId],
    wall: f64,
) -> Result<BTreeSet<FaceId>> {
    use crate::surface::procedural_blend::{exact::ExactClass, BlendRef};

    // A straight section only has plane supports. Inspect possible nested
    // collapses only when a circular-spine round can reach its collapse.
    let mut has_circular_section = false;
    for &f in faces {
        k.check_cancelled(OP)?;
        let definition =
            crate::topology::face::p2::surface(b, f)?.and_then(Surface::procedural_blend);
        if matches!(definition, Some(BlendRef::Exact { round, .. })
            if round.order() == 1 && round.class() == ExactClass::Circle && round.radius() <= wall)
        {
            has_circular_section = true;
            break;
        }
    }
    if !has_circular_section {
        return Ok(BTreeSet::new());
    }

    let mut rounds = BTreeMap::new();
    for &f in faces {
        k.check_cancelled(OP)?;
        if !open.contains(&f) {
            match inside_round_supports(k, b, f, open, wall, true) {
                Ok(Some(section)) => {
                    rounds.insert(f, section);
                }
                Err(e) if e.is_defect() || e.is_unported_or_cancelled() => return Err(e),
                _ => {}
            }
        }
    }
    let mut has_nested_round = false;
    for support in rounds.values().flat_map(|section| section.supports) {
        k.check_cancelled(OP)?;
        if rounds.contains_key(&support) {
            has_nested_round = true;
            break;
        }
    }
    let mut rims = BTreeSet::new();
    if !has_nested_round {
        return Ok(rims);
    }
    for &cap in faces {
        k.check_cancelled(OP)?;
        if open.contains(&cap)
            || !crate::topology::face::p2::surface(b, cap)?
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)))
            || crate::topology::face::p2::loops(b, cap, false, None)?.len() != 1
        {
            continue;
        }
        let edges = face_edges(b, cap)?;
        let mut members = BTreeSet::new();
        let mut has_collapsed_support = false;
        for &edge in &edges {
            k.check_cancelled(OP)?;
            let Some(neighbour) = face_across(b, edge, cap)? else {
                break;
            };
            let Some(InsideRound {
                supports: [a, z], ..
            }) = rounds.get(&neighbour).copied()
            else {
                break;
            };
            let other = if a == cap {
                z
            } else if z == cap {
                a
            } else {
                break;
            };
            if !members.insert(neighbour) {
                break;
            }
            has_collapsed_support |= rounds.contains_key(&other);
        }
        if has_collapsed_support
            && members.len() == edges.len()
            && rim_contacts_proved(k, b, &members, &rounds)?
        {
            rims.extend(members);
        }
    }
    Ok(rims)
}

#[derive(Clone, Copy)]
struct InsideRound {
    supports: [FaceId; 2],
    rails: [EdgeId; 2],
    /// The outer round's radius.
    radius: f64,
}

/// Recognition only nominates the rails. Prove the contacts on the actual
/// support faces before allowing the round to stop bounding the cavity.
fn rim_contacts_proved(
    k: &mut Kernel,
    b: &mut Brep,
    rim: &BTreeSet<FaceId>,
    rounds: &BTreeMap<FaceId, InsideRound>,
) -> Result<bool> {
    use crate::query::tangent_edge::{tangent_all_along, Tangency};

    let certify = std::mem::replace(&mut k.certify_geometry, true);
    let answer = (|| {
        let mut sections = rim.clone();
        for f in rim {
            k.check_cancelled(OP)?;
            let Some(section) = rounds.get(f) else {
                return Ok(false);
            };
            let edges = face_edges(b, *f)?;
            let [first, second, third, fourth] = edges.as_slice() else {
                return Ok(false);
            };
            let opposite_rails = [[first, third], [second, fourth]]
                .into_iter()
                .any(|pair| pair.into_iter().all(|edge| section.rails.contains(edge)));
            if !opposite_rails {
                return Ok(false);
            }
            for edge in edges.iter().filter(|e| !section.rails.contains(e)) {
                if !face_across(b, *edge, *f)?.is_some_and(|other| rim.contains(&other)) {
                    return Ok(false);
                }
            }
            sections.extend(
                section
                    .supports
                    .into_iter()
                    .filter(|support| rounds.contains_key(support)),
            );
        }
        for f in sections {
            k.check_cancelled(OP)?;
            let Some(section) = rounds.get(&f) else {
                return Ok(false);
            };
            if !recorded_round_supports_match(k, b, f, section.supports)? {
                return Ok(false);
            }
            for edge in section.rails {
                let angle = TANGENCY_TOL_DEG * crate::math::PI / 180.0;
                match tangent_all_along(k, b, edge, angle) {
                    Ok(Some(Tangency::Tangent)) => {}
                    Err(e) if e.is_defect() || e.is_unported_or_cancelled() => return Err(e),
                    _ => return Ok(false),
                }
            }
        }
        Ok(true)
    })();
    k.certify_geometry = certify;
    answer
}

/// An exact round's copied supports give its section and common axis.
/// Compare them with the current neighbours over the section's reach.
/// A cylindrical section without a definition has two planar supports,
/// whose tangency is proved separately over its rails.
fn recorded_round_supports_match(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    neighbours: [FaceId; 2],
) -> Result<bool> {
    use crate::query::same_surface::{same_surface, Analytic};
    use crate::surface::procedural_blend::BlendRef;
    use crate::topology::face::p2::surface;

    let Some(source) = surface(b, f)? else {
        return Ok(false);
    };
    let Some(BlendRef::Exact { round, .. }) = source.procedural_blend() else {
        return Ok(true);
    };
    let [Some(a), Some(z)] = [surface(b, neighbours[0])?, surface(b, neighbours[1])?] else {
        return Ok(false);
    };
    let [Some(first), Some(last)] = [round.support(0), round.support(1)] else {
        return Ok(false);
    };
    let bounds = crate::query::api_queries::face_bounding_box(k, b, f, true)?;
    let tolerance = b.tolerance();
    let agrees = |one: &Surface, other: &Surface| -> Result<bool> {
        let as_plane = |s: &Surface| match AnalyticSupport::of(s).map(|a| a.implicit()) {
            Some(Implicit::Plane { origin, normal }) => Some(Analytic::Plane {
                point: origin,
                normal,
            }),
            _ => None,
        };
        match (as_plane(one), as_plane(other)) {
            (Some(one), Some(other)) => same_surface(&one, &other, tolerance, &bounds),
            _ => Ok(one.same_analytic_surface(other, tolerance, &bounds) == Some(true)),
        }
    };
    Ok((agrees(first, a)? && agrees(last, z)?) || (agrees(first, z)? && agrees(last, a)?))
}

/// Read the radius from the cylinder or the exact rolling-ball definition. The
/// radius alone cannot distinguish a fillet from a boss, a hole or a half round.
fn inside_round_supports(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    open: &[FaceId],
    wall: f64,
    collapsed: bool,
) -> Result<Option<InsideRound>> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::surface::procedural_blend::{exact::ExactClass, BlendRef};

    let Some(s) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let (radius, straight_spine) = match (s.procedural_blend(), s.kind()) {
        (Some(BlendRef::Exact { round, .. }), _)
            if round.order() == 1
                && matches!(round.class(), ExactClass::Line | ExactClass::Circle) =>
        {
            (round.radius(), round.class() == ExactClass::Line)
        }
        (None, SurfaceKind::Cone(c)) if c.is_cylinder() => (c.base_radius(), true),
        _ => return Ok(None),
    };
    let tol = b.tolerance();
    let residual = Ivl::from(radius) - Ivl::from(wall);
    let removes_round = if collapsed {
        // Comparing the stored radii needs no subtraction or rounding.
        radius <= wall
    } else {
        residual.is_positive() && !is_radius_supported(residual.hi, tol)
    };
    let resolved = tol.is_finite() && tol > 0.0 && wall >= 2.0 * tol && residual.is_finite();
    if !(resolved && removes_round && inside_round_turn_fits(k, s, radius, tol)?) {
        return Ok(None);
    }
    let id = identify_fillet(
        k,
        b,
        f,
        &IdentifyFilletOptions {
            tol_3d: tol,
            tangency_tol_deg: TANGENCY_TOL_DEG,
            require_tangent: true,
            require_manifold: true,
            want_min_max_radii: false,
        },
    )?;
    let ([first], [last]) = (id.rail_edges_min.as_slice(), id.rail_edges_max.as_slice()) else {
        return Ok(None);
    };
    if !id.is_fillet || first == last {
        return Ok(None);
    }
    let [Some(a), Some(z)] = [face_across(b, *first, f)?, face_across(b, *last, f)?] else {
        return Ok(None);
    };
    if a == z || open.contains(&a) || open.contains(&z) {
        return Ok(None);
    }
    // The reach proof uses straight supports in the section. A line spine
    // needs planar walls. In the exact circle class the same section turns
    // about the common axis, so a revolved line is also a straight support.
    for wall_face in [a, z] {
        let Some(support) = crate::topology::face::p2::surface(b, wall_face)? else {
            return Ok(None);
        };
        match support.kind() {
            SurfaceKind::Plane(_) => {}
            SurfaceKind::Cone(_) if !straight_spine => {}
            _ => return Ok(None),
        }
    }
    let Recognised::Blend(round, bulge) = OffsetFacesExecutive::recognised(k, b, f, &id, tol, &[])?
    else {
        return Ok(None);
    };
    let Some(outer) = crate::topology::face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let with_surface = b.faceuse(outer)?.orientation == OrientType::Same;
    if !bulge.is_finite()
        || bulge == 0.0
        || (bulge > 0.0) != with_surface
        || round.solver != FilletSolverType::ConstRadius
    {
        return Ok(None);
    }
    if !round.size.is_finite() || (round.size - radius).abs() > tol {
        return Ok(None);
    }
    Ok(Some(InsideRound {
        supports: [a, z],
        rails: [*first, *last],
        radius,
    }))
}

/// Bound the section's turn from its analytic chart. For a turn a the
/// continuation on each inset wall is (r - wall) tan(a/2). Requiring
/// 2r cos(a) >= -tol bounds that continuation by the residual radius plus
/// tol: tan(a/2) <= sqrt((2r+tol)/(2r-tol)) <= 1 + tol/(2r-tol).
fn inside_round_turn_fits(k: &Kernel, s: &Surface, radius: f64, tol: f64) -> Result<bool> {
    use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};

    let cosine = match s.kind() {
        SurfaceKind::Cone(c) if c.is_cylinder() => {
            let rev = c.rev();
            let degrees = Ivl::from(rev.end_angle_deg()) - Ivl::from(rev.start_angle_deg());
            if !(degrees.is_positive() && degrees.hi < 180.0) {
                return Ok(false);
            }
            let radians =
                degrees * Ivl::checked(crate::math::PI, crate::math::PI) / Ivl::from(180.0);
            sin_cos_certified(radians).1
        }
        SurfaceKind::SurfOfRevolution(rev) => {
            let Some(cosine) = round_generator_cosine(k, rev)? else {
                return Ok(false);
            };
            cosine
        }
        SurfaceKind::Torus(torus) => {
            let Some(cosine) = round_generator_cosine(k, torus.base())? else {
                return Ok(false);
            };
            cosine
        }
        _ => return Ok(false),
    };
    let bound = cosine * Ivl::from(radius).mul_f64(2.0);
    Ok(bound.is_finite() && bound.lo >= -tol)
}

/// The exact circle class uses a rational quadratic arc as its meridian.
/// For each Bézier span, its middle weight divided by the geometric mean of
/// its end weights is the cosine of half its turn. Compose these rotations
/// to bound the complete arc using the weights alone.
fn round_generator_cosine(
    k: &Kernel,
    rev: &crate::surface::surf_of_revolution::SurfOfRevolution,
) -> Result<Option<crate::blend::fillet_section::interval::Ivl>> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::curve::curve::Curve;
    use crate::nurbs::math::NOW;

    let Some(CurveKind::BSpline(arc)) = rev.gen_curve().map(Curve::kind) else {
        return Ok(None);
    };
    let (_, multiplicities) = arc.knots(None)?;
    let [3, inner @ .., 3] = multiplicities.as_slice() else {
        return Ok(None);
    };
    if arc.degree()? != 2 || !inner.iter().all(|&count| count == 2) {
        return Ok(None);
    }
    let points = arc.control_points()?;
    if points.len() != 2 * inner.len() + 3 {
        return Ok(None);
    }
    let mut cosine = Ivl::from(1.0);
    let mut sine = Ivl::from(0.0);
    let weight = |w: f64| Ivl::from(if w == NOW { 1.0 } else { w });
    for span in points.windows(3).step_by(2) {
        k.check_cancelled(OP)?;
        let [first, middle, last] = span else {
            return Ok(None);
        };
        let [w0, w1, w2] = [first.w, middle.w, last.w].map(weight);
        if ![w0, w1, w2]
            .into_iter()
            .all(|w| w.is_finite() && w.is_positive())
        {
            return Ok(None);
        }
        let c = w1 / (w0 * w2).sqrt();
        if !(c.is_positive() && c.hi < 1.0) {
            return Ok(None);
        }
        let s = (Ivl::from(1.0) - c.square()).sqrt();
        (cosine, sine) = (cosine * c - sine * s, sine * c + cosine * s);
        // The accumulated half-angle must stay below 90 degrees. Each new
        // half-angle is below 90 degrees, so no sum can wrap around.
        if !cosine.is_positive() {
            return Ok(None);
        }
    }
    Ok(Some(cosine.square() - sine.square()))
}

/// The faces marked [`MARK_MOVED`].
fn marked_moved(b: &Brep) -> Result<Vec<FaceId>> {
    Ok(crate::topology::brep::p1::faces(b, None)?
        .into_iter()
        .filter(|&f| FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_MOVED))
        .collect())
}

/// The first distance, of the sign of `distance` and short of it by more than the
/// tolerances (the body's `tol` and the face's vertices'), at which moving the faces
/// `moved` closes a face beside one of them to nothing ([`closes_at`], [`closes_at_level`]);
/// `None` when no face closes on the way, when a moved face is neither a plane nor a
/// cylinder (a plane moved by `e` and then by `d - e` is the plane moved by `d`, a cylinder
/// moved so is the cylinder of radius `r ± d`), or when a moved face meets a face that stays
/// at that distance or before it, within the same tolerances: moved there, the moved face
/// would merge with the face that stays and the next pass would carry both on.
fn first_closing(
    k: &Kernel,
    b: &Brep,
    moved: &[FaceId],
    distance: f64,
    tol: f64,
) -> Result<Option<f64>> {
    let mut levels = Vec::new();
    for &f in moved {
        let Some(l) = level(k, b, f)? else {
            return Ok(None);
        };
        levels.push((f, l));
    }
    let mut first: Option<f64> = None;
    let mut stays: Option<f64> = None;
    for &(f, l) in &levels {
        for e in face_edges(b, f)? {
            for c in edge::faces(b, e, None)? {
                if moved.contains(&c) {
                    continue;
                }
                let closing = match l {
                    Level::Plane(p) => closes_at(b, c, p, moved)?,
                    Level::Cylinder { .. } => closes_at_level(k, b, c, l, moved)?,
                };
                let Some(Closing {
                    height,
                    tolerance,
                    meets_staying,
                }) = closing
                else {
                    continue;
                };
                if height * distance <= 0.0 {
                    continue;
                }
                let near = height.abs() - tol.max(tolerance);
                if meets_staying {
                    if stays.is_none_or(|x| near < x) {
                        stays = Some(near);
                    }
                } else if height.abs() + tol.max(tolerance) < distance.abs()
                    && first.is_none_or(|x| height.abs() < x.abs())
                {
                    first = Some(height);
                }
            }
        }
    }
    Ok(first.filter(|x| stays.is_none_or(|s| x.abs() < s)))
}

/// The surface of a moved face as a family of levels, each the surface moved by a distance
/// along the face's outward normal: a plane ([`consumed::Plane`]), or (#26099) a cylinder,
/// its axis through `origin` along the unit `axis`, of radius `radius`, whose outward
/// normal points away from the axis (`sign` 1) or toward it (-1).
#[derive(Clone, Copy)]
enum Level {
    Plane(consumed::Plane),
    Cylinder {
        origin: crate::math::Vec3,
        axis: crate::math::Vec3,
        radius: f64,
        sign: f64,
    },
}

/// The levels of moved face `f` ([`Level`]); `None` for a face on another surface, or a
/// cylinder whose outward normal at the middle of its parameters is not radial.
fn level(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Level>> {
    if let Some(p) = consumed::plane(b, f)? {
        return Ok(Some(Level::Plane(p)));
    }
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Cone(c) = surface.kind() else {
        return Ok(None);
    };
    if !c.is_cylinder() {
        return Ok(None);
    }
    let pos = c.rev().position();
    let Ok(axis) = pos.z_axis().unitize() else {
        return Ok(None);
    };
    let (origin, radius) = (pos.origin(), c.base_radius());
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(None);
    }
    let Some((at, normal)) = outward_normal(k, b, f)? else {
        return Ok(None);
    };
    let d = at - origin;
    let radial = d - axis * axis.dot(d);
    let (Ok(radial), Ok(normal)) = (radial.unitize(), normal.unitize()) else {
        return Ok(None);
    };
    let along = normal.dot(radial);
    if (along.abs() - 1.0).abs() > 1.0e-6 {
        return Ok(None);
    }
    Ok(Some(Level::Cylinder {
        origin,
        axis,
        radius,
        sign: along.signum(),
    }))
}

impl Level {
    /// The level through point `x` (the distance the surface moves along its outward normal
    /// to reach it) and a bound on its rounding, as [`height`]'s for a plane.
    fn height_of(&self, x: crate::math::Vec3) -> (f64, f64) {
        match *self {
            Level::Plane(p) => {
                let (n, d) = (p.normal, x - p.origin);
                let magnitude =
                    n.x.abs() * d.x.abs() + n.y.abs() * d.y.abs() + n.z.abs() * d.z.abs();
                (n.dot(d), gamma(5) * magnitude)
            }
            Level::Cylinder {
                origin,
                axis,
                radius,
                sign,
            } => {
                let d = x - origin;
                let radial = d - axis * axis.dot(d);
                let magnitude = d.x.abs() + d.y.abs() + d.z.abs() + radius;
                (sign * (radial.length() - radius), gamma(12) * magnitude)
            }
        }
    }
}

/// Vertex `v`'s level ([`Level::height_of`]) and how far it may be from it: its tolerance
/// and the level's rounding.
fn level_height(b: &Brep, l: Level, v: VertexId) -> Result<(f64, f64)> {
    let (h, rounding) = l.height_of(vertex::point(b, v)?);
    Ok((h, vertex::tolerance(b, v)? + rounding))
}

/// The lowest and the highest level ([`Level::height_of`]) of edge `e`'s points, each with
/// the bound on its rounding, for a cylinder's levels: the level is the distance from the
/// axis less the radius, so its extremes along the edge are those of the distance from the
/// axis, solved exactly as the curve's global projected minimum and maximum about a point
/// of the axis along the axis (`ProjectedMinimize`, `ProjectedMaximize`; every solution,
/// with the edge's two ends). `None` for a plane's levels (not asked), an edge without
/// curve, or a solve that fails other than by cancellation.
fn edge_level_range(k: &Kernel, b: &Brep, e: EdgeId, l: Level) -> Result<Option<[(f64, f64); 2]>> {
    let Level::Cylinder { origin, axis, .. } = l else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let ivl = edge::interval(b, e)?;
    let tol = edge::tolerance(b, e)?;
    let mut points = vec![
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    ];
    let along = [axis];
    for op in [
        SolverOperation::ProjectedMinimize,
        SolverOperation::ProjectedMaximize,
    ] {
        let options = GlobalPointSolveOptions::<NoObject> {
            opt_vectors: Some(&along),
            ..Default::default()
        };
        let solutions = match curve.global_point_solve(
            k,
            &ivl,
            op,
            origin,
            tol,
            SolutionRequested::All,
            &options,
        ) {
            Ok(s) => s,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        for sol in solutions.as_slice() {
            let t = sol.start.param(0)?;
            if ivl.contains_value(t, 0.0) {
                points.push(curve.evaluate_point(k, t)?);
            }
        }
    }
    let mut low = (f64::INFINITY, 0.0);
    let mut high = (f64::NEG_INFINITY, 0.0);
    for x in points {
        let (h, rounding) = l.height_of(x);
        if h < low.0 {
            low = (h, rounding);
        }
        if h > high.0 {
            high = (h, rounding);
        }
    }
    Ok(Some([low, high]))
}

/// Not upstream (#26099): [`closes_at`] for a moved face on a cylinder ([`Level`]). Face `c`
/// beside it, on any surface, closes to nothing at the level `top` when each of its edges
/// either has both ends on the moved surface and is an edge of a moved face, or is no edge
/// of one; its vertices off the moved surface all lie on the level `top`; every edge with
/// both ends there lies on that level along its length; and every edge lies between the
/// moved surface and that level along its length (its extreme levels solved exactly,
/// [`edge_level_range`]). A notch's ceiling beside the moved wall, whose one corner off the
/// wall is where the notch's two walls cross, closes to that corner; the notch's wall beside
/// it closes to the line where the two walls cross. Where a face across an edge on the level
/// `top` has every vertex on that level, the closing is marked `meets_staying`, as
/// [`closes_at`] marks a face lying in the moved plane. `None` for any other face.
///
/// The face's interior is not solved: a face whose edges all lie in the band but which
/// bulges past the level `top` between them is taken as closing there. That costs at most
/// a refusal, never a wrong body: a cylinder moved by `top` and then by `d - top` is the
/// cylinder moved by `d`, so the event only splits the move in two, and the first pass's
/// own checks refuse a face that does not close (`closed_faces`, then the local
/// operation's soundness gate).
fn closes_at_level(
    k: &Kernel,
    b: &Brep,
    c: FaceId,
    l: Level,
    moved: &[FaceId],
) -> Result<Option<Closing>> {
    let mut far = Vec::new();
    let mut far_edges = Vec::new();
    let mut tolerance = 0.0_f64;
    let mut on_moved = false;
    let mut edges = Vec::new();
    for e in face_edges(b, c)? {
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        let mut ends_far = 0;
        for v in [s, t] {
            let (h, slack) = level_height(b, l, v)?;
            tolerance = tolerance.max(vertex::tolerance(b, v)?);
            if h.abs() > slack {
                ends_far += 1;
                far.push((h, slack));
            } else {
                on_moved = true;
            }
        }
        let beside_moved = edge::faces(b, e, None)?.iter().any(|g| moved.contains(g));
        if beside_moved != (ends_far == 0) {
            return Ok(None);
        }
        if ends_far == 2 {
            far_edges.push(e);
        }
        edges.push((e, ends_far));
    }
    let Some(&(top, top_slack)) = far.iter().max_by(|x, y| x.0.abs().total_cmp(&y.0.abs())) else {
        return Ok(None);
    };
    let at_top = |(h, slack): (f64, f64)| (h - top).abs() <= slack + top_slack;
    if !on_moved || !far.iter().all(|&x| at_top(x)) {
        return Ok(None);
    }
    let (low, high) = (top.min(0.0), top.max(0.0));
    for (e, ends_far) in edges {
        if ends_far == 0 {
            continue;
        }
        let edge_tol = edge::tolerance(b, e)?;
        let Some([lowest, highest]) = edge_level_range(k, b, e, l)? else {
            return Ok(None);
        };
        for (h, rounding) in [lowest, highest] {
            let slack = edge_tol + rounding + top_slack;
            if ends_far == 2 && (h - top).abs() > slack {
                return Ok(None);
            }
            if h < low - slack || h > high + slack {
                return Ok(None);
            }
        }
    }
    let mut meets_staying = false;
    for e in far_edges {
        for g in edge::faces(b, e, None)? {
            if g == c {
                continue;
            }
            let mut on_level = true;
            for x in face_edges(b, g)? {
                let (s, t) = edge::start_end_vertices(b, x)?;
                for v in [s, t].into_iter().flatten() {
                    on_level &= at_top(level_height(b, l, v)?);
                }
            }
            meets_staying |= on_level;
        }
    }
    Ok(Some(Closing {
        height: top,
        tolerance,
        meets_staying,
    }))
}

/// A face beside a moved plane that closes to nothing as the plane moves ([`closes_at`]):
/// the height along the plane's normal where it closes, the largest of its vertices'
/// tolerances, and whether the moved plane meets a face that stays there.
struct Closing {
    height: f64,
    tolerance: f64,
    meets_staying: bool,
}

/// Vertex `v`'s height above the plane `p` along its normal, and how far the vertex may be
/// from a plane at that height: its tolerance and a bound on the height's rounding (each
/// difference of coordinates rounded once, then three products and their sum, so at most
/// gamma(5) of the sum of the products' magnitudes: the size of the difference, not of the
/// coordinates).
fn height(b: &Brep, p: consumed::Plane, v: VertexId) -> Result<(f64, f64)> {
    let x = vertex::point(b, v)?;
    let (n, d) = (p.normal, x - p.origin);
    let h = n.dot(d);
    let magnitude = n.x.abs() * d.x.abs() + n.y.abs() * d.y.abs() + n.z.abs() * d.z.abs();
    Ok((h, vertex::tolerance(b, v)? + gamma(5) * magnitude))
}

/// The height along `p`'s normal at which face `c`, beside a moved face on the plane `p`,
/// closes to nothing as that plane moves along its normal, and the largest of its
/// vertices' tolerances. `c` is a plane bounded by lines, each of its vertices on `p` or on
/// the parallel plane at that height (each to its own tolerance and the rounding of its
/// height, [`height`]), with at least one vertex on each. Every edge of it on `p` is an edge
/// of a moved face, and no other edge of it is. Then the face lies between the two planes,
/// its far edges stay where they are, and the moved plane at that height holds them: the
/// edges on `p` move onto them and the face closes to an edge where the moved plane meets
/// the face across. `None` for any other face. Where a face across a far edge is a plane
/// lying in the moved plane at that height (a pocket's top beside its wall, the floor
/// raised to the top), the move meets a face that stays there and the faces would merge:
/// the closing is marked `meets_staying`, no event, and a bound for the events beyond it.
fn closes_at(b: &Brep, c: FaceId, p: consumed::Plane, moved: &[FaceId]) -> Result<Option<Closing>> {
    if consumed::plane(b, c)?.is_none() {
        return Ok(None);
    }
    let mut far = Vec::new();
    let mut far_edges = Vec::new();
    let mut tolerance = 0.0_f64;
    let mut on_p = false;
    for e in face_edges(b, c)? {
        let is_line = edge::curve(b, e)?.is_some_and(|x| matches!(x.kind(), CurveKind::Line(_)));
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        if !is_line {
            return Ok(None);
        }
        let mut ends_far = 0;
        for v in [s, t] {
            let (h, slack) = height(b, p, v)?;
            tolerance = tolerance.max(vertex::tolerance(b, v)?);
            if h.abs() > slack {
                ends_far += 1;
                far.push((h, slack));
            } else {
                on_p = true;
            }
        }
        let beside_moved = edge::faces(b, e, None)?.iter().any(|g| moved.contains(g));
        if beside_moved != (ends_far == 0) {
            return Ok(None);
        }
        if ends_far == 2 {
            far_edges.push(e);
        }
    }
    let Some(&(top, top_slack)) = far.iter().max_by(|x, y| x.0.abs().total_cmp(&y.0.abs())) else {
        return Ok(None);
    };
    let at_top = |(h, slack): (f64, f64)| (h - top).abs() <= slack + top_slack;
    if !on_p || !far.iter().all(|&x| at_top(x)) {
        return Ok(None);
    }
    let mut meets_staying = false;
    for e in far_edges {
        for g in edge::faces(b, e, None)? {
            if g == c || consumed::plane(b, g)?.is_none() {
                continue;
            }
            let mut in_moved_plane = true;
            for x in face_edges(b, g)? {
                let (s, t) = edge::start_end_vertices(b, x)?;
                for v in [s, t].into_iter().flatten() {
                    in_moved_plane &= at_top(height(b, p, v)?);
                }
            }
            meets_staying |= in_moved_plane;
        }
    }
    Ok(Some(Closing {
        height: top,
        tolerance,
        meets_staying,
    }))
}

impl OffsetFacesExecutive {
    /// `OffsetFaces` step 4: the faces marked [`MARK_MOVED`] moved, each onto its
    /// surface's offset by `distance` along its outward normal (inward from its mate),
    /// the faces around extended or trimmed to meet it (`SmBrep::LocalOperation`); some
    /// face must then lie on one of the new surfaces.
    ///
    /// Not in the fork: where the move closes a face beside a moved plane to nothing short
    /// of `distance` ([`first_closing`], a chamfer between a pocket's floor and its wall
    /// once the floor rises by the chamfer's height), the faces move that far first. The
    /// face closes there, the local operation squeezes it out (WR-566), and the faces move
    /// the rest of the way on the body without it, one such event at a time, as a moving
    /// front of offset planes passes its events (the straight skeleton's wavefront). Moved
    /// in one step, the face beside would be carried past its own far edges and turned
    /// inside out. The next event is found again before each pass. Every pass but the
    /// last removes the face that closes, so there are at most as many as the body has
    /// faces; the passes check for cancellation.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` for a moved face without face use; `SM_ERR` for a face
    /// whose offset is no surface (collapsed onto its spine, or not made); those of
    /// `FaceuseOffset` and of the local operation; `SM_ERR` with
    /// [`OffsetFacesRefusal::NoEffect`] when no face lies on a new surface.
    pub fn move_faces(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        distance: f64,
        tol: f64,
    ) -> Result<()> {
        let passes = crate::topology::brep::p1::faces(b, None)?.len();
        let mut left = distance;
        for _ in 0..passes {
            k.check_cancelled(OP)?;
            let Some(step) = first_closing(k, b, &marked_moved(b)?, left, tol)? else {
                break;
            };
            self.move_by(k, b, step, tol)?;
            left -= step;
        }
        self.move_by(k, b, left, tol)
    }

    /// One pass of [`Self::move_faces`]: the faces marked [`MARK_MOVED`] moved by
    /// `distance` in one local operation.
    fn move_by(&mut self, k: &mut Kernel, b: &mut Brep, distance: f64, tol: f64) -> Result<()> {
        let moved = marked_moved(b)?;
        if local_operation::contract_offset_cone(k, b, &moved, distance)?.is_some() {
            return Ok(());
        }
        let make = OffsetGeometryCreation::new(distance.abs(), tol);
        if self.try_prepared_screw_offset(k, b, &moved, distance, tol)? {
            return Ok(());
        }
        let mut faces = Vec::new();
        let mut surfaces = Vec::new();
        for f in moved {
            let surface = ordinary_face_offset(k, b, &make, f, distance)?;
            faces.push(f);
            surfaces.push(surface);
        }
        let targets: Vec<Surface> = surfaces.clone();
        // The local operation takes the surfaces over, also when it fails.
        let swallowed = local_operation_simple_swallowing(k, b, &faces, surfaces)?;

        self.join_across_closed_walls(k, b, &targets, tol, swallowed)
    }

    /// Try the prepared screw operation transactionally. A refusal leaves the
    /// existing face-offset algorithms a body in its original state.
    fn try_prepared_screw_offset(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        moved: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<bool> {
        let geometry = OffsetGeometryCreation::new(distance.abs(), tol);
        let make = &geometry;
        let exact = super::screw_reach::prepare_offset(k, b, moved, distance, |id| {
            ordinary_face_offset(k, b, make, id, distance)
        });
        match exact {
            Ok(Some(replacements)) => {
                let seam =
                    crate::error::ignored(super::screw_reach::rounded_seam::RoundedSeam::crossed(
                        k,
                        b,
                        moved,
                        &replacements,
                    ))?
                    .flatten();
                let refusal = self.refusal;
                let reason = self.reason.clone();
                if let Some(seam) = seam {
                    let rejoined = b.with_rollback(
                        |body| self.offset_across_rounded_seam(k, body, seam, moved, distance, tol),
                        |result| matches!(result, Ok(true)),
                    );
                    match rejoined {
                        Ok(true) => return Ok(true),
                        Ok(false) => {
                            self.refusal = refusal;
                            self.reason.clone_from(&reason);
                        }
                        Err(error) => {
                            self.refusal = refusal;
                            self.reason = reason;
                            return Err(error);
                        }
                    }
                }
                let result = b.with_rollback(
                    |body| self.apply_prepared_screw(k, body, replacements, moved, tol, false),
                    Result::is_ok,
                );
                match result {
                    Ok(()) => return Ok(true),
                    Err(e) if super::screw_reach::refuses_move(&e) => return Err(e),
                    Err(_) => {
                        self.refusal = refusal;
                        self.reason = reason;
                    }
                }
            }
            Err(e) if super::screw_reach::refuses_move(&e) => return Err(e),
            Ok(None) | Err(_) => {}
        }
        Ok(false)
    }

    fn offset_across_rounded_seam(
        &mut self,
        k: &mut Kernel,
        body: &mut Brep,
        seam: super::screw_reach::rounded_seam::RoundedSeam,
        moved: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<bool> {
        const PICKED: i64 = -6;
        let Some(&first_moved) = moved.first() else {
            return Ok(false);
        };
        for &face in moved {
            FollowedBlendMark::add(body, Some(EntityRef::Face(face)), PICKED)?;
        }
        let joined = seam.joins_charts();
        if !seam.rechart(k, body)? {
            return Ok(false);
        }
        let mut selected = Vec::new();
        for face in crate::topology::brep::p1::faces(body, None)? {
            let id = EntityRef::Face(face);
            let Some((handle, mark)) = FollowedBlendMark::on(body, id) else {
                continue;
            };
            if mark.codes.contains(&PICKED) {
                let mut codes = mark.codes.clone();
                codes.retain(|&code| code != PICKED);
                body.remove_attribute(id, handle)?;
                if !codes.is_empty() {
                    body.add_attribute(id, FollowedBlendMark::attribute(codes))?;
                }
                selected.push(face);
            }
        }
        let geometry = OffsetGeometryCreation::new(distance.abs(), tol);
        let Some(replacements) =
            super::screw_reach::prepare_offset(k, body, &selected, distance, |id| {
                ordinary_face_offset(k, body, &geometry, id, distance)
            })?
        else {
            return Err(failed(OffsetFailure::ReachUncertified {
                face: first_moved,
            }));
        };
        self.apply_prepared_screw(k, body, replacements, &selected, tol, joined)?;
        Ok(true)
    }

    fn apply_prepared_screw(
        &mut self,
        k: &mut Kernel,
        body: &mut Brep,
        replacements: Vec<(FaceId, Surface)>,
        moved: &[FaceId],
        tol: f64,
        rounded_seam_joined: bool,
    ) -> Result<()> {
        let targets = replacements
            .iter()
            .filter(|(id, _)| moved.contains(id))
            .map(|(_, surface)| surface.clone())
            .collect::<Vec<_>>();
        let (faces, surfaces): (Vec<_>, Vec<_>) = replacements.into_iter().unzip();
        let swallowed = super::offset_executive::p2::local_operation_simple_for_thread(
            k,
            body,
            &faces,
            surfaces,
            local_operation::Moves {
                rounded_seam_joined,
                ..local_operation::Moves::default()
            },
        )?;
        self.join_across_closed_walls(k, body, &targets, tol, swallowed)
    }

    /// The end of step 4 (fork 9504880, WR-566 addendum): the faces on the new surfaces collected, and the
    /// edges between such a face and one that stayed, which `SmEdge::IsTopological`
    /// finds removable, removed (`RemoveTopologicalEdgesAndVertices`), with the vertices
    /// at their ends where those join two edges on one curve. A face the move closed to
    /// nothing (a step wall) leaves the faces either side meeting on one surface; every
    /// other edge and vertex is kept. A face is on a new surface when it is a moved face
    /// ([`MARK_MOVED`]) lying on one ([`on_target`]): the fork's surface mark is on the
    /// moved faces' surfaces only, and a face that stayed may lie on the same plane. The
    /// "moved no face" refusal is unchanged (any face on a new surface), but where the move took
    /// one skin of the body over another whole (`swallowed`, #37378): a piece grown past the walls
    /// of the hollow it lies in is inside the material, and no face of it is left.
    fn join_across_closed_walls(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        targets: &[Surface],
        tol: f64,
        swallowed: bool,
    ) -> Result<()> {
        let mut moved_any = false;
        let mut is_target = Vec::new();
        for f in crate::topology::brep::p1::faces(b, None)? {
            if on_target(k, b, f, targets, tol)? {
                moved_any = true;
                if FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_MOVED) {
                    is_target.push(f);
                }
            }
        }
        let mut joins: Vec<EdgeId> = Vec::new();
        for &f in &is_target {
            for e in face_edges(b, f)? {
                let beside = edge::faces(b, e, None)?;
                let to_stayed = beside.iter().any(|&g| g != f && !is_target.contains(&g));
                if to_stayed
                    && edge::is_topological(k, b, e, 1.0)?.is_topological
                    && !joins.contains(&e)
                {
                    joins.push(e);
                }
            }
        }
        if !moved_any && !swallowed {
            return Err(self.refuse(
                OffsetFacesRefusal::NoEffect,
                "the local operation reported success but moved no face onto its new surface",
                None,
            ));
        }
        if joins.is_empty() {
            return Ok(());
        }
        let mut keep_edges = crate::topology::brep::p1::edges(b, None)?;
        let all_vertices = crate::topology::brep::p1::vertices(b, None)?;
        let mut join_ends = Vec::new();
        for &e in &joins {
            if let Some(at) = keep_edges.iter().position(|&x| x == e) {
                keep_edges.remove(at);
            }
            let (s, t) = edge::start_end_vertices(b, e)?;
            for v in [s, t] {
                if !join_ends.contains(&v) {
                    join_ends.push(v);
                }
            }
        }
        let keep_vertices: Vec<_> = all_vertices
            .into_iter()
            .filter(|&v| !join_ends.contains(&Some(v)))
            .collect();
        remove_topological_edges_and_vertices(k, b, Some(&keep_edges), Some(&keep_vertices))
    }

    /// (not in the fork, tangency-labs/solidcraft#39065) Refuses a move that leaves a face on the
    /// part of a cylinder that was only carried on to take a round off
    /// ([`FilletRemoval::set_continue_cylinders`]): put back, the round must touch that cylinder
    /// where it was before. Past its old end the wall that stood there would have to come back
    /// between the two rounds, and without it the body is left with an undercut.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for such a move; those of the topology
    /// queries.
    fn refuse_past_carried_ends(&mut self, b: &Brep, blends: &[Followed]) -> Result<()> {
        for (ii, rb) in blends.iter().enumerate() {
            for (side, end) in rb.carried_on.iter().enumerate() {
                let Some(end) = end else {
                    continue;
                };
                // (measured about the axis it had: a move that carries the face on further can
                // leave it a spline)
                let code = code_term(ii) * MARK_STRIDE + MARK_SUPPORT + code_term(side);
                if support_reaches_past(b, code, end)? {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "the round on a moved face would no longer meet the round it runs into, and the wall between the two cannot be put back yet",
                        None,
                    ));
                }
            }
        }
        Ok(())
    }

    /// `OffsetFaces` step 5: the sharp edges each followed blend became ([`MARK_SHARP`]),
    /// where they still lie between its two faces, blended again in one fillet executive
    /// call at each blend's size and of its kind (circular sections), then
    /// `StitchAndOrient`. Every face is marked [`MARK_BEFORE`] first, for step 6. A closed
    /// and manifold body whose stitched result is not is refused (not in the fork, WR-212,
    /// as the public edge-fillet wrappers refuse it).
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::NoRoom`] when a blend's edge is gone or the
    /// executive reports no room (its comment as the reason's detail); `SM_ERR` with
    /// [`OffsetFacesRefusal::NotPutBack`] when the blends put back leave a solid open; the
    /// executive's and the stitch's own errors.
    pub fn reblend(&mut self, k: &mut Kernel, b: &mut Brep, blends: &[Followed]) -> Result<()> {
        // (not in the fork) a bend's outside round last: with the corner inside it still sharp,
        // it has less room than the finished part gives it
        let first = self.behind_from.unwrap_or(blends.len()).min(blends.len());
        self.reblend_some(k, b, blends, 0..first)?;
        if first < blends.len() {
            self.reblend_some(k, b, blends, first..blends.len())?;
        }
        Ok(())
    }

    /// [`Self::reblend`] for the blends `which` of `blends`, all in one call; the faces there
    /// before the first of them marked [`MARK_BEFORE`].
    ///
    /// # Errors
    ///
    /// Those of [`Self::reblend`].
    fn reblend_some(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        blends: &[Followed],
        which: core::ops::Range<usize>,
    ) -> Result<()> {
        let closed = crate::topology::brep::p2::is_closed_manifold(b)?;
        // (not in the fork) chamfers that hold their setbacks go back alone, held again
        // ([`Self::follow_or_carry_on`] gives no others beside them)
        let held = blends.iter().any(|x| x.held);
        let mut edges = Vec::new();
        let mut sections = Vec::new();
        let mut solvers = Vec::new();
        let mut sizes = Vec::new();
        let all = crate::topology::brep::p1::edges(b, None)?;
        for (ii, rb) in blends.iter().enumerate() {
            if !which.contains(&ii) {
                continue;
            }
            let base = code_term(ii) * MARK_STRIDE;
            let mut found = 0usize;
            for &e in &all {
                if !FollowedBlendMark::has(b, Some(EntityRef::Edge(e)), base + MARK_SHARP) {
                    continue;
                }
                // still where the blend's two faces meet
                if !edge::is_manifold(b, e)? || !joins_supports(b, e, base)? {
                    continue;
                }
                found += 1;
                // (not in the fork) the pieces of one round, taken off together, met at
                // one sharp edge: it is blended once, as they were all one size (each
                // piece's size measured on its own face, so to the B-rep's tolerance)
                if let Some(at) = edges.iter().position(|&x| x == e) {
                    let tol: f64 = b.tolerance();
                    let same_size = sizes
                        .get(at)
                        .is_some_and(|&size: &f64| (size - rb.size).abs() <= tol);
                    if !same_size || solvers.get(at) != Some(&rb.solver) {
                        return Err(self.refuse(
                            OffsetFacesRefusal::Unsupported,
                            "blends of different sizes on a moved face came off onto one edge",
                            None,
                        ));
                    }
                    continue;
                }
                edges.push(e);
                sections.push(if rb.chamfer {
                    FilletSurfaceGeneratorType::Linear
                } else {
                    FilletSurfaceGeneratorType::Circular
                });
                solvers.push(rb.solver);
                sizes.push(rb.size);
            }
            if found == 0 {
                return Err(self.refuse(
                    OffsetFacesRefusal::NoRoom,
                    "the move took a blend's faces apart: the edge it rolls along is gone, so the blend no longer fits",
                    None,
                ));
            }
        }
        if which.start == 0 {
            for f in crate::topology::brep::p1::faces(b, None)? {
                FollowedBlendMark::add(b, Some(EntityRef::Face(f)), MARK_BEFORE)?;
            }
        }
        // (not in the fork, tangency-labs/solidcraft#36960) A pin or a hole the
        // blends now roll over is watched. Where they lose it, or cannot be put back beside it,
        // they are put back again round it; a blend that still loses it is refused.
        let picked: Vec<(EdgeId, f64)> = edges.iter().copied().zip(sizes.iter().copied()).collect();
        let (mut beside, mut open) = (false, false);
        for &e in &edges {
            for f in edge::faces(b, e, None)? {
                let loops = face_get_boundary_loops(b, f)?;
                beside |= holds_more(&loops);
                // a hole right through is no island: put back round it where it is in the way
                open |= loops.edge_counts.len() > 1;
            }
        }
        let watched = if beside {
            match watch_islands(k, b, &picked) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                r => r.unwrap_or_default(),
            }
        } else {
            Vec::new()
        };
        // a blend's side was kept on its own face at a joint (#20018)
        let kept_a_side = std::cell::Cell::new(false);
        // the blends are trimmed by the rims beside their end walls (#32426)
        let end_rims = std::cell::Cell::new(false);
        let once = |k: &mut Kernel,
                    b: &mut Brep,
                    roll_over_at_joints: bool,
                    keep: bool,
                    past_gaps: bool|
         -> Result<PutBack> {
            let mut session = FilletSession::new(k, b)?;
            session.set_roll_over_at_joints(roll_over_at_joints);
            // (not in the fork) a round taller than the wall beside it, rolled over that wall's
            // far edge, can close here without the moved face: such a move is refused
            session.withhold_rolls_past_walls();
            session.set_end_rim_trim(end_rims.get());
            let prepared = if held {
                let setbacks: Vec<ChamferSize> = sizes
                    .iter()
                    .map(|&d| ChamferSize::Distances([d, d]))
                    .collect();
                session.prepare_chamfers(k, &edges, &setbacks)
            } else {
                session.prepare_per_edge_solvers(k, &edges, &sizes, &sections, &solvers, 1, 1.0)
            };
            let status = prepared.and_then(|()| {
                session.set_keep_features_in_fills(keep);
                session.set_run_on_past_gaps(past_gaps);
                session.do_fillet(k)
            });
            let info = session.error_info();
            let (code, comment) = (info.code, info.comment.clone());
            let crossed_gap = session.crossed_gap();
            let passed_end_rim = session.passed_end_rim();
            if session.kept_a_side_at_a_joint() {
                kept_a_side.set(true);
            }
            drop(session);
            if status.is_ok() {
                stitch_and_orient(k, b, &StitchAndOrientOptions::default())?;
            }
            Ok(PutBack {
                status,
                code,
                comment,
                lost: None,
                crossed_gap,
                passed_end_rim,
            })
        };
        let whole = |b: &Brep, made: &PutBack| -> Result<bool> {
            Ok(made.status.is_ok()
                && (!closed || crate::topology::brep::p2::is_closed_manifold(b)?))
        };
        // (not in the fork, tangency-labs/solidcraft#37597) Where the blends end at a groove the
        // move opened across them and do not go back so, they run on past it.
        let blend = |k: &mut Kernel,
                     b: &mut Brep,
                     roll_over_at_joints: bool,
                     keep: bool|
         -> Result<PutBack> {
            let before = b.snapshot()?;
            let first = once(k, b, roll_over_at_joints, keep, false)?;
            // (never inside the try trimmed by the rims, itself a second one)
            if !first.crossed_gap
                || end_rims.get()
                || matches!(&first.status, Err(e) if e.is_unported_or_cancelled())
                || whole(b, &first)?
            {
                return Ok(first);
            }
            let after = std::mem::take(b);
            b.restore(before);
            match once(k, b, roll_over_at_joints, keep, true) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(PutBack { status: Err(e), .. }) if e.is_unported_or_cancelled() => {
                    return Err(e)
                }
                Ok(made) if whole(b, &made)? => return Ok(made),
                _ => {}
            }
            *b = after;
            Ok(first)
        };
        let put = |k: &mut Kernel, b: &mut Brep, roll_over_at_joints: bool| -> Result<PutBack> {
            if watched.is_empty() && !open {
                blend(k, b, roll_over_at_joints, false)
            } else {
                put_back_round(k, b, closed, &watched, |k, b, keep| {
                    blend(k, b, roll_over_at_joints, keep)
                })
            }
        };
        let (log, before) = (k.blend_face_log.clone(), b.snapshot()?);
        // with the sides at joints kept on their faces; where that does not put the blends
        // back and one was kept, again with those rolled over (#20018, not in the fork)
        let again = std::cell::Cell::new(false);
        let mut made = b.with_rollback(
            |b| {
                let made = put(k, b, false);
                again.set(kept_a_side.get() && !is_put_back(&made, b, closed)?);
                made
            },
            |_| !again.get(),
        );
        if again.get() {
            made = put(k, b, true);
        }
        let mut made = made?;
        // (not in the fork, #32426) Blends that go back in none of these ways, a rail having left
        // its face across the rim beside an end wall: tried again trimmed by both walls, as the
        // blend was made, and in no other way than that. Where that fails too, the first failure
        // is the answer.
        if made.passed_end_rim && matches!(&made.status, Err(e) if !e.is_unported_or_cancelled()) {
            let failed_log = std::mem::replace(&mut k.blend_face_log, log);
            let after = std::mem::take(b);
            b.restore(before);
            end_rims.set(true);
            let again = match put(k, b, false) {
                Err(e) | Ok(PutBack { status: Err(e), .. }) if e.is_cancelled() => return Err(e),
                Ok(again) if again.lost.is_none() && whole(b, &again)? => Some(again),
                _ => None,
            };
            if let Some(again) = again {
                made = again;
            } else {
                k.blend_face_log = failed_log;
                *b = after;
            }
        }
        let PutBack {
            status,
            code,
            comment,
            lost,
            crossed_gap: _,
            passed_end_rim: _,
        } = made;
        if let Some((what, at)) = lost {
            return Err(self.refuse(
                OffsetFacesRefusal::NotPutBack,
                &format!(
                    "a fillet that follows the moved face would remove the {what} at ({:.3}, {:.3}, {:.3}) and cannot be built round it yet: move the face less, or make the {what} after moving it",
                    at.x, at.y, at.z
                ),
                None,
            ));
        }
        if let Err(e) = status {
            if e.is_unported_or_cancelled() {
                return Err(e);
            }
            if put_back_has_no_room(code, &comment) {
                return Err(self.refuse_after(
                    OffsetFacesRefusal::NoRoom,
                    "a blend that follows a moved face no longer fits",
                    Some(&comment),
                    Some(e),
                ));
            }
            // (the fork's SM_FILERR_NOT_EXACT has no counterpart here: see the module
            // deviations)
            // (not in the fork: a typed refusal, the fillet's status kept)
            self.refusal = OffsetFacesRefusal::NotPutBack;
            let what = watched.first().map_or_else(
                || "putting back a blend that follows a moved face".to_string(),
                |i| {
                    format!(
                        "a fillet that follows the moved face runs over the {} at ({:.3}, {:.3}, {:.3}) and cannot be built round it yet",
                        i.what(), i.at.x, i.at.y, i.at.z
                    )
                },
            );
            self.reason = match (comment.is_empty(), watched.is_empty()) {
                (true, true) => format!("{what} failed"),
                (true, false) => what,
                (false, _) => format!("{what}: {comment}"),
            };
            return Err(e);
        }
        if closed && !crate::topology::brep::p2::is_closed_manifold(b)? {
            return Err(self.refuse(
                OffsetFacesRefusal::NotPutBack,
                "putting back the blends that follow the moved faces left no closed solid",
                None,
            ));
        }
        if held {
            // each at the setback it had: the session gives a chamfer it can't hold one offset, as
            // wide as asked only in one place
            for f in crate::topology::brep::p1::faces(b, None)? {
                if FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_BEFORE) {
                    continue;
                }
                let made = held_setback(b, f)?.map(|(setback, _)| setback);
                if !made.is_some_and(|d| {
                    blends
                        .iter()
                        .any(|x| (x.size - d).abs() <= f64::EPSILON * d)
                }) {
                    return Err(self.refuse(
                        OffsetFacesRefusal::NotPutBack,
                        "a chamfer beside the moved face can't be put back at the size it had",
                        None,
                    ));
                }
            }
        }
        Ok(())
    }
}

/// What one put-back of the followed blends came to ([`OffsetFacesExecutive::reblend`]).
struct PutBack {
    /// The fillet session's result; the body is stitched where it made the blends.
    status: Result<()>,
    /// The session's error code.
    code: i32,
    /// The session's error comment.
    comment: String,
    /// The pin or hole the blends took out ("boss" or "hole", the middle of its rim).
    lost: Option<(&'static str, crate::math::Point3)>,
    /// A blend ends at, or runs on past, a gap in one of its faces
    /// ([`FilletSession::crossed_gap`]).
    crossed_gap: bool,
    /// A rail left its face across the rim beside an end wall
    /// ([`FilletSession::passed_end_rim`]).
    passed_end_rim: bool,
}

/// (not in the fork) The followed blends put back on `b` by `blend` with none of `watched`
/// lost: as without them, where that keeps them all; else round them (`blend`'s last argument),
/// from `b` as it came in. Neither doing so, what the first came to, a body it left open or with
/// one of them lost as it left it.
fn put_back_round(
    k: &mut Kernel,
    b: &mut Brep,
    closed: bool,
    watched: &[WatchedIsland],
    blend: impl Fn(&mut Kernel, &mut Brep, bool) -> Result<PutBack>,
) -> Result<PutBack> {
    let kept = |k: &mut Kernel, b: &mut Brep, keep: bool| -> Result<(PutBack, bool)> {
        let mut made = blend(k, b, keep)?;
        if let Err(e) = &made.status {
            let stop = e.is_unported_or_cancelled();
            return Ok((made, stop));
        }
        if closed && !crate::topology::brep::p2::is_closed_manifold(b)? {
            return Ok((made, false));
        }
        made.lost = lost_island(k, b, watched)?.map(|i| (i.what(), i.at));
        let good = made.lost.is_none();
        Ok((made, good))
    };
    let before = b.snapshot()?;
    let first = match kept(k, b, false) {
        Ok((made, true)) => return Ok(made),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        first => first.map(|(made, _)| made),
    };
    let after = std::mem::take(b);
    b.restore(before);
    match kept(k, b, true) {
        Ok((made, true)) => return Ok(made),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        _ => {}
    }
    *b = after;
    first
}

/// Whether the followed blends are back on `b` as [`put_back_round`] or its `blend` left it: made,
/// with nothing lost and a `closed` body closed. A cancel counts as back: nothing is left to try.
fn is_put_back(made: &Result<PutBack>, b: &Brep, closed: bool) -> Result<bool> {
    match made {
        Err(e) | Ok(PutBack { status: Err(e), .. }) => Ok(e.is_cancelled()),
        Ok(made) => {
            Ok(made.lost.is_none()
                && (!closed || crate::topology::brep::p2::is_closed_manifold(b)?))
        }
    }
}

/// Step 4 of a face move whose blends follow: along the normals
/// ([`OffsetFacesExecutive::offset_faces`]) or onto given surfaces
/// ([`OffsetFacesExecutive::move_onto`]).
#[derive(Clone, Copy)]
enum Move<'s> {
    /// Each moved face onto its surface's offset by `distance`, `tol` the B-rep's tolerance.
    By { distance: f64, tol: f64 },
    /// Each moved face onto the surface its [`MARK_ONTO`] code names.
    Onto(&'s [Surface]),
    /// No face moves: only picked rounds change their radii
    /// ([`OffsetFacesExecutive::picked_rounds`]).
    Nowhere,
}

// ---- step 3 and OffsetFaces ------------------------------------------------------------

/// Not in the fork (tangency-labs/solidcore#3755): whether a face marked `code` shares a
/// vertex with `face` (a ball corner's second support, which it touches at one point).
///
/// # Errors
///
/// Those of the topology queries.
fn touches_at_a_vertex(b: &Brep, face: FaceId, code: i64) -> Result<bool> {
    let mut at = Vec::new();
    for e in face_edges(b, face)? {
        let (s, t) = edge::start_end_vertices(b, e)?;
        at.extend([s, t].into_iter().flatten());
    }
    for f in crate::topology::brep::p1::faces(b, None)? {
        if f == face || !FollowedBlendMark::has(b, Some(EntityRef::Face(f)), code) {
            continue;
        }
        for e in face_edges(b, f)? {
            let (s, t) = edge::start_end_vertices(b, e)?;
            if [s, t].into_iter().flatten().any(|v| at.contains(&v)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Not in the fork (tangency-labs/solidcraft#39065, #43491): per-rail cylinder bounds recorded
/// before `take_off` — the natural domain end of each stationary cylinder support, and its
/// equator bound when the opposite rail is a moved plane parallel to the cylinder's axis.
#[derive(Clone, Copy, Default)]
struct CylinderBounds {
    domain: [Option<CylinderEnd>; 2],
    equator: [Option<CylinderEnd>; 2],
}

/// Not in the fork (tangency-labs/solidcraft#39065, #43491): for each rail of `rb`, the end of a
/// stationary cylinder across that rail and, when the opposite rail is a moved plane parallel to
/// the cylinder's axis, the same end widened to the cylinder's equator (`CylinderEnd::at_equator`).
///
/// # Errors
///
/// Those of the topology queries, planarity checks, and [`CylinderEnd::nearest`].
fn cylinder_ends(k: &Kernel, b: &Brep, rb: &Followed) -> Result<CylinderBounds> {
    let mut domain = [None; 2];
    let mut moved_plane_normals = [None; 2];
    let tol = b.tolerance();
    for (side, rail) in rb.rails.iter().enumerate() {
        let &Some(rail) = rail else {
            continue;
        };
        let Some(on) = edge::start_end_vertices(b, rail)?.0 else {
            continue;
        };
        let at = b.vertex(on)?.point;
        for f in edge::faces(b, rail, None)? {
            if Some(f) == rb.blend {
                continue;
            }
            let Some(surface) = b.face(f)?.surface.as_ref() else {
                continue;
            };
            if FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_MOVED) {
                let planar = surface.is_planar(k, tol)?;
                if planar.is_planar {
                    if let Some(slot) = moved_plane_normals.get_mut(side) {
                        *slot = Some(planar.normal);
                    }
                }
            } else if let Some(slot) = domain.get_mut(side) {
                *slot = CylinderEnd::nearest(k, surface, at)?;
            }
        }
    }
    let mut equator = [None; 2];
    for side in 0..2 {
        if let (Some(end), Some(normal)) = (
            domain.get(side).copied().flatten(),
            moved_plane_normals.get(1 - side).copied().flatten(),
        ) {
            if let Some(slot) = equator.get_mut(side) {
                *slot = end.at_equator(normal);
            }
        }
    }
    Ok(CylinderBounds { domain, equator })
}

/// Not in the fork (tangency-labs/solidcraft#43491): whether any face marked with `code` already
/// reaches past `end`.
///
/// # Errors
///
/// Those of the topology queries.
fn support_reaches_past(b: &Brep, code: i64, end: &CylinderEnd) -> Result<bool> {
    for f in crate::topology::brep::p1::faces(b, None)? {
        if FollowedBlendMark::has(b, Some(EntityRef::Face(f)), code) && reaches_past(b, f, end)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not in the fork (tangency-labs/solidcraft#39065): whether face `f` has a vertex past `end`, by
/// more than its edge's tolerance.
///
/// # Errors
///
/// Those of the topology queries.
fn reaches_past(b: &Brep, f: FaceId, end: &CylinderEnd) -> Result<bool> {
    for e in face_edges(b, f)? {
        let tol = edge::tolerance(b, e)?.max(b.tolerance());
        let (s, t) = edge::start_end_vertices(b, e)?;
        for v in [s, t].into_iter().flatten() {
            if end.past(b.vertex(v)?.point) > tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the two faces the followed blend with the codes from `base` rolls on
/// ([`MARK_SUPPORT`]) meet along `e`.
///
/// # Errors
///
/// Those of the topology queries.
fn joins_supports(b: &Brep, e: EdgeId, base: i64) -> Result<bool> {
    let on = edge::faces(b, e, None)?;
    let [f0, f1] = on.as_slice() else {
        return Ok(false);
    };
    let has = |f: FaceId, side: i64| {
        let code = base + MARK_SUPPORT + side;
        FollowedBlendMark::has(b, Some(EntityRef::Face(f)), code)
    };
    Ok((has(*f0, 0) && has(*f1, 1)) || (has(*f0, 1) && has(*f1, 0)))
}

/// Not in the fork (tangency-labs/solidcraft#38796): an edge's curve over its interval. Kept from
/// before blends come off, it tells an edge that was there from one the removal made: the removal
/// takes the body in afresh, so ids do not last, and it can make a face's edges again without
/// their marks.
struct Stretch {
    curve: crate::curve::curve::Curve,
    over: Extent1d,
    /// The edge's tolerance, the B-rep's at least.
    tol: f64,
}

impl Stretch {
    /// That of `e`.
    fn of(b: &Brep, e: EdgeId) -> Result<Self> {
        Ok(Self {
            curve: edge::evaluation_curve(b, e)?
                .ok_or_else(|| failed(OffsetFailure::EdgeHasNoCurve { edge: Some(e) }))?,
            over: edge::interval(b, e)?,
            tol: edge::tolerance(b, e)?.max(b.tolerance()),
        })
    }

    fn middle(&self, k: &Kernel) -> Result<crate::math::Point3> {
        self.curve.evaluate_point(k, self.over.mid())
    }

    /// Where this stretch passes nearest `at`; within `tol` of it for
    /// [`SolverOperation::Intersect`]. `None` where there is none or it is not found.
    fn foot(
        &self,
        k: &Kernel,
        at: crate::math::Point3,
        tol: f64,
        op: SolverOperation,
    ) -> Result<Option<crate::math::Point3>> {
        let dropped = self
            .curve
            .drop_point(k, &self.over, at, None, tol, None, op);
        crate::error::ignored(dropped)?
            .filter(|d| d.success)
            .map(|d| self.curve.evaluate_point(k, d.parameter))
            .transpose()
    }

    /// Whether the middle of `other` lies on this stretch.
    fn holds_middle_of(&self, k: &Kernel, other: &Self) -> Result<bool> {
        let tol = self.tol.max(other.tol);
        let foot = self.foot(k, other.middle(k)?, tol, SolverOperation::Intersect)?;
        Ok(foot.is_some())
    }

    /// Where this stretch passes nearest `at`, if that is between its own ends.
    fn beside(&self, k: &Kernel, at: crate::math::Point3) -> Result<Option<crate::math::Point3>> {
        let Some(foot) = self.foot(k, at, self.tol, SolverOperation::Minimize)? else {
            return Ok(None);
        };
        for end in [self.over.min(), self.over.max()] {
            if (self.curve.evaluate_point(k, end)? - foot).length() <= self.tol {
                return Ok(None);
            }
        }
        Ok(Some(foot))
    }
}

/// Whether `at`, where a blend's two faces meet, is the place of that blend; `rails` are its rails
/// on the one face and on the other. There the blend's section runs from a rail to a rail and the
/// faces from those to `at`: a triangle whose angles at the rails are acute, whatever the blend's
/// size and the angle between the faces. Seen from anywhere else the faces meet, one of the rails
/// has `at` on the side away from the blend, or far past it.
///
/// # Errors
///
/// Those of the curves' evaluations; a cancellation of the drops.
fn blend_was_at(k: &Kernel, rails: &[Vec<Stretch>; 2], at: crate::math::Point3) -> Result<bool> {
    let mut feet: [Vec<crate::math::Point3>; 2] = [Vec::new(), Vec::new()];
    for (side, feet) in rails.iter().zip(&mut feet) {
        for rail in side {
            feet.extend(rail.beside(k, at)?);
        }
    }
    let [on_one, on_other] = feet;
    Ok(on_one.iter().any(|&p| {
        on_other
            .iter()
            .any(|&q| (at - p).dot(q - p) > 0.0 && (at - q).dot(p - q) > 0.0)
    }))
}

/// The vertices `e` ends at.
fn end_vertices(b: &Brep, e: EdgeId) -> Result<Vec<VertexId>> {
    let (s, t) = edge::start_end_vertices(b, e)?;
    Ok([s, t].into_iter().flatten().collect())
}

/// Not in the fork (tangency-labs/solidcraft#38796): of `joining`, the edges where a blend's two
/// faces meet once it is off, those it leaves. Its faces can also meet where it never was: two
/// notches cut a rim into two stretches, one of them rounded. `apart` are the edges where they met
/// with the blend still there and `rails` the blend's rails on each of them. An edge of `apart`,
/// whole, in pieces or grown, is none of the blend's (its middle lies on the old one, or the old
/// one's on it). Nor is a new edge that goes on from one of those away from the blend: the place of
/// another blend of the group, which had taken that edge's end. The vertices between such two come
/// second. With `apart` empty, every edge of `joining` is the blend's.
///
/// `None` where an edge of `apart` goes on, in one edge or two, over the place of the blend, which
/// ended part way along it: the blend put back would not end there.
///
/// # Errors
///
/// Those of the topology queries and of the curves' evaluations; a cancellation of the drops.
fn sharp_edges_of(
    k: &Kernel,
    b: &Brep,
    joining: &[EdgeId],
    apart: &[Stretch],
    rails: &[Vec<Stretch>; 2],
) -> Result<Option<(Vec<EdgeId>, Vec<VertexId>)>> {
    if apart.is_empty() {
        return Ok(Some((joining.to_vec(), Vec::new())));
    }
    let mut made = Vec::new();
    let mut old_ends = Vec::new();
    for &e in joining {
        let now = Stretch::of(b, e)?;
        let mut was_there = false;
        for old in apart {
            if old.holds_middle_of(k, &now)? || now.holds_middle_of(k, old)? {
                was_there = true;
                break;
            }
        }
        if !was_there {
            made.push((e, now));
            continue;
        }
        for rail in rails.iter().flatten() {
            let nearest = now.foot(k, rail.middle(k)?, now.tol, SolverOperation::Minimize)?;
            if let Some(at) = nearest {
                if blend_was_at(k, rails, at)? {
                    return Ok(None);
                }
            }
        }
        old_ends.extend(end_vertices(b, e)?);
    }
    let (mut sharp, mut joins) = (Vec::new(), Vec::new());
    for (e, now) in made {
        let mut touching = end_vertices(b, e)?;
        touching.retain(|v| old_ends.contains(v));
        if touching.is_empty() {
            sharp.push(e);
        } else if blend_was_at(k, rails, now.middle(k)?)? {
            return Ok(None);
        } else {
            joins.extend(touching);
        }
    }
    Ok(Some((sharp, joins)))
}

/// `IdentifyFillet` on `blend`, the face across `rail` from a moved face, with `rail` one
/// of its rails where the blend is a fillet in that direction. Not upstream
/// (tangency-labs/solidcore#3755): a round whose every edge is tangent (a rim round that
/// ends on ball corners of its own radius) looks like a fillet in both directions, and
/// `identify_fillet` then takes the direction by the relative sizes of the surface, which
/// can name the end arcs as the rails. The moved face's edge is a rail of a round that
/// follows it, so where the chosen direction does not have it as a rail and the other
/// direction does, that direction's identification is the one, when it is a constant round
/// (of a radius or of a distance). A reading forced along the other direction that is no
/// constant round (a rim's corner piece over a larger vertical round read with its end arcs
/// as rails, a radius law) is not a round that follows the face: `identify_fillet`'s reading
/// stands, which the follow then leaves to the local operation (reported on #33597).
///
/// # Errors
///
/// Those of `IdentifyFillet`.
fn identify_along(
    k: &Kernel,
    b: &mut Brep,
    blend: FaceId,
    rail: EdgeId,
    options: &IdentifyFilletOptions,
) -> Result<FilletIdentification> {
    use crate::blend::identify_fillet::identify_fillet_u_or_v;
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    let has = |id: &FilletIdentification| {
        id.is_fillet && (id.rail_edges_min.contains(&rail) || id.rail_edges_max.contains(&rail))
    };
    let id = identify_fillet(k, b, blend, options)?;
    if has(&id) || id.rail_direction != SurfParamType::Both {
        return Ok(id);
    }
    for dir in [SurfParamType::U, SurfParamType::V] {
        let mut along = identify_fillet_u_or_v(k, b, blend, dir, options)?;
        let constant = (along.solver_type == 0 && along.radius > 0.0)
            || (along.solver_type == 1 && along.dist > 0.0);
        if has(&along) && constant {
            along.rail_direction = dir;
            return Ok(along);
        }
    }
    Ok(id)
}

/// (not in the fork) `onto`, the plane the moved faces `faces` go onto (the pieces of one
/// moved face, which name the same surface), continued over the natural domains their own
/// planes have now, which may reach past the faces (after a passed feature comes off, a
/// face's plane can be the removal's patch, widened on every side). Taking a blend off grows
/// a face over the blend's place, and its plane with it
/// ([`FilletRemoval`] continues a plane past its domain, which is the same plane); so does
/// taking off a feature the move passes whole (a ledge drawn in the profile). But `onto`
/// was made from the face before (a draft turns a copy of the face's plane), so it ends where
/// the face ended. A plane is made only as far as its face where the face was made at that
/// size (an extruded profile's side ends where the profile's arc begins), and the local
/// operation works within each surface's natural domain: a wall moved onto a plane that stops
/// short of the corner it grew to was refused (its offset's loops cross, or the body built is
/// no manifold solid). The draft's plane is the face's plane turned, so the two share their
/// parameters, and a plane continued is the same plane: any other surface, a face on another
/// kind of surface, or a domain that could not be read (degenerate) is left as it is. One
/// continued plane serves every piece, so the pieces still go onto the same surface. A
/// definition `onto` carries (a draft's) is re-certified on the continued plane.
///
/// # Errors
///
/// Those of the domains, the copy and the re-certification.
fn continued_as_far(k: &Kernel, b: &Brep, faces: &[FaceId], onto: &Surface) -> Result<Surface> {
    let planes = |s: &Surface| matches!(s.kind(), SurfaceKind::Plane(_));
    if !planes(onto) {
        return Ok(onto.clone());
    }
    let had = onto.natural_uv_domain_with_nurb(k)?;
    if had.is_degenerate(0.0) {
        return Ok(onto.clone());
    }
    let mut wanted = had;
    for &f in faces {
        let Some(own) = crate::topology::face::p2::surface(b, f)? else {
            continue;
        };
        if !planes(own) {
            continue;
        }
        let grown = own.natural_uv_domain_with_nurb(k)?;
        if !grown.is_degenerate(0.0) {
            wanted = wanted.union(&grown);
        }
    }
    if wanted == had {
        return Ok(onto.clone());
    }
    let mut continued = onto.copy(k)?;
    if let SurfaceKind::Plane(p) = continued.kind_mut() {
        p.update_analytical_domain(&wanted);
    }
    if let Some(definition) = continued.procedural_blend() {
        definition.recertify(k)?;
    }
    Ok(continued)
}

/// Whether a face on `s` can grow to wherever a group of blends beside it comes off without
/// its surface being continued inexactly: a plane (continued, the same plane), or a sphere
/// whose definition is the whole sphere, all round and from pole to pole (#22811). Such a
/// sphere's domain holds every point of the sphere, so the sharp edges the face gets, where
/// the sphere meets the faces beside it, lie within it: the defeature's extension past its
/// domain is never the part the result keeps. Or a cone or cylinder (#22810): the
/// defeature extends it with [`Surface::extended_sides`], which continues a cone by its own
/// net on its analytic surface (certified), along its rulings never past its apex, so the
/// sharp edges the face gets lie on the cone itself; an extension that stops short of
/// them leaves the defeature unable to close the body, which is refused. A partial sphere
/// or a torus is not taken yet.
fn grows_exactly(s: &Surface) -> Result<bool> {
    if s.is_kind_of(Plane::TYPE)? {
        return Ok(true);
    }
    Ok(match s.kind() {
        SurfaceKind::Sphere(sphere) => sphere.is_closed_u() && sphere.is_closed_v(),
        SurfaceKind::Cone(_) => true,
        _ => false,
    })
}

impl OffsetFacesExecutive {
    /// `OffsetFaces` step 3: each followed blend taken off, its faces met at the sharp
    /// edge it replaced (`SmRingFilletRemoval` for a ring, `SmFilletRemoval` exact only
    /// otherwise), in rounds while any comes off; the sharp edge marked [`MARK_SHARP`].
    /// Blends that meet each other at their ends (mitred rounds, or the pieces of one
    /// round), and a blend neither removal takes (its rails or ends cut by other faces: a
    /// hole, a notch, a boss's wall), come off afterwards, each connected group at once,
    /// through [`FeatureExecutive`] (the faces round the group extended until they meet),
    /// where every face round the group is a plane, a whole sphere or a cone; the
    /// extended faces are joined again across the group's edges, and each blend's sharp
    /// edge is found where its two faces meet and did not before (`sharp_edges_of`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::NotExact`] or
    /// [`OffsetFacesRefusal::Unsupported`] for a blend that could not be taken off (and
    /// for a mitred group that could not come off, that left no valid solid or that lost
    /// the edges it rounded); `SM_ERR` with
    /// [`OffsetFacesRefusal::Unsupported`] when the removals leave no closed solid, and, before
    /// any comes off, for a blend with an edge that is free ([`BLEND_AT_FREE_EDGE`]); those
    /// of the topology queries and marks.
    #[allow(clippy::too_many_lines)] // one fork routine
    pub fn take_off(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        blends: &mut [Followed],
    ) -> Result<()> {
        // (not in the fork, solidcraft#38616) both removals close the gap a blend leaves against
        // the faces past its ends, and at a free edge there is none
        if self.sheet {
            for blend in blends.iter().filter_map(|x| x.blend) {
                for e in face_edges(b, blend)? {
                    if edge_is_lamina(b, e)? {
                        return Err(self.refuse(
                            OffsetFacesRefusal::Unsupported,
                            BLEND_AT_FREE_EDGE,
                            None,
                        ));
                    }
                }
            }
        }
        // (not in the fork, tangency-labs/solidcraft#39065) where the cylinders they roll on end,
        // read first: a removal that fails can leave them wider
        let ends = blends
            .iter()
            .map(|rb| cylinder_ends(k, b, rb))
            .collect::<Result<Vec<_>>>()?;
        let mut not_exact = false;
        let mut progress = true;
        while progress {
            progress = false;
            for (ii, rb) in blends.iter_mut().enumerate() {
                // (not in the fork, #3755) a ball corner comes off only with the rounds it
                // ends, as a group; nor is a chamfer one of the rounds the removals below take
                if rb.taken_off || rb.corner_on.is_some() || rb.chamfer {
                    continue;
                }
                let blend = rb
                    .blend
                    .ok_or_else(|| failed(OffsetFailure::FollowedBlendIncomplete))?;
                let face_tol = crate::topology::face::p2::tolerance(b, blend)?;
                let removed = if RingFilletRemoval::is_ring(k, b, Some(blend), TANGENCY_TOL_DEG)? {
                    let mut removal = RingFilletRemoval::new(blend, face_tol);
                    let r = removal.remove_face(k, b);
                    // (not upstream: the port's cached topology fields)
                    b.refresh_cached_topology();
                    match r {
                        Ok(()) => Some(removal.sharp_edge()),
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => {
                            not_exact = not_exact || removal.not_exact();
                            None
                        }
                    }
                } else {
                    let mut removal = FilletRemoval::new(blend, face_tol);
                    removal.set_exact_only(true);
                    let r = removal.remove_face(k, b);
                    b.refresh_cached_topology();
                    match r {
                        Ok(()) => Some(removal.sharp_edge()),
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => {
                            not_exact = not_exact || removal.not_exact();
                            None
                        }
                    }
                };
                let Some(sharp) = removed else {
                    // (not in the fork) A removal that failed after it began editing
                    // has deleted the blend face: the B-rep is half edited and the
                    // blend's face id names nothing, so no later round or group can
                    // take it off.
                    if !crate::topology::brep::p1::faces(b, None)?.contains(&blend) {
                        return Err(self.refuse(
                            OffsetFacesRefusal::Unsupported,
                            "a blend on a moved face failed to come off part way through",
                            None,
                        ));
                    }
                    continue;
                };
                let sharp =
                    sharp.ok_or_else(|| defect(REMOVAL_WITHOUT_SHARP_EDGE, SM_ERR_NULL_POINTER))?;
                rb.blend = None; // deleted
                rb.rails = [None, None];
                rb.rail_pieces.clear();
                rb.taken_off = true;
                rb.carried_on = ends.get(ii).map(|e| e.equator).unwrap_or_default();
                let base = code_term(ii) * MARK_STRIDE;
                FollowedBlendMark::add(b, Some(EntityRef::Edge(sharp)), base + MARK_SHARP)?;
                progress = true;
            }
        }

        // Blends that meet each other at their ends (mitred rounds along the edges of a
        // face, or the pieces of one round split where its rim was) cannot come off one
        // by one exactly: each one's end lies on the next one's surface. Each connected
        // group of them comes off at once (SmFeatureExecutive: the faces round the group
        // extended until they meet), where every face round it continues exactly: a
        // plane, a whole sphere or a cone (`grows_exactly`). So does a blend alone that
        // neither removal took: one whose contact edges or ends are cut by other faces (a
        // hole drilled through it, a notch, a boss's wall), which are extended or trimmed
        // to the sharp body with the blend's own two faces (#22810).
        let left: Vec<usize> = (0..blends.len())
            .filter(|&i| blends.get(i).is_some_and(|x| !x.taken_off))
            .collect();
        let mut grouped = vec![false; blends.len()];
        for &seed in &left {
            if grouped.get(seed).copied().unwrap_or(true) {
                continue;
            }
            // the group: the blends left that share an edge with it
            let mut group = vec![seed];
            if let Some(g) = grouped.get_mut(seed) {
                *g = true;
            }
            let mut gg = 0;
            while let Some(&member) = group.get(gg) {
                let face = blends
                    .get(member)
                    .and_then(|x| x.blend)
                    .ok_or_else(|| failed(OffsetFailure::FollowedBlendIncomplete))?;
                for e in face_edges(b, face)? {
                    let across = face_across(b, e, face)?;
                    for &other in &left {
                        let is_unseen = !grouped.get(other).copied().unwrap_or(true);
                        if is_unseen
                            && blends.get(other).and_then(|x| x.blend) == across
                            && across.is_some()
                        {
                            if let Some(g) = grouped.get_mut(other) {
                                *g = true;
                            }
                            group.push(other);
                        }
                    }
                }
                gg += 1;
            }
            // what the refusals below name
            let (what, together, they) = if group.len() > 1 {
                ("mitred blends on a moved face", " together", "they")
            } else {
                ("a blend on a moved face cut by other faces", "", "it")
            };
            let faces: Vec<FaceId> = group
                .iter()
                .filter_map(|&i| blends.get(i).and_then(|x| x.blend))
                .collect();
            // every face round the group one that grows exactly
            let mut exact = true;
            'faces: for &f in &faces {
                for e in face_edges(b, f)? {
                    match face_across(b, e, f)? {
                        // its own seam: no face round it
                        None if edge::faces(b, e, None)?.iter().all(|&g| g == f) => {}
                        None => {
                            exact = false;
                            break 'faces;
                        }
                        Some(across) if !faces.contains(&across) => {
                            let s = crate::topology::face::p2::surface(b, across)?.ok_or_else(
                                || failed(OffsetFailure::FaceHasNoSurface { face: across }),
                            )?;
                            if !grows_exactly(s)? {
                                exact = false;
                                break 'faces;
                            }
                        }
                        Some(_) => {}
                    }
                }
            }
            if !exact {
                not_exact = true;
                continue;
            }
            // the edges there before, but the group's own, keep their topology (faces split
            // on purpose stay apart; the faces round the group, extended, are joined across
            // its edges). (Not in the fork, tangency-labs/solidcraft#38796) For each blend, the
            // edges where its two faces meet already, which it does not round (the other
            // stretch of a rim two notches cut), and its rails.
            let mut stood = Vec::new();
            // (not in the fork) where the group's chamfers of held setbacks end
            let mut ended = Vec::new();
            for &i in &group {
                let chamfer = blends.get(i).filter(|x| x.held).and_then(|x| x.blend);
                for e in chamfer.map_or_else(|| Ok(Vec::new()), |f| face_edges(b, f))? {
                    for v in end_vertices(b, e)? {
                        ended.push(vertex::point(b, v)?);
                    }
                }
            }
            {
                let all = crate::topology::brep::p1::edges(b, None)?;
                let mut group_edges = Vec::new();
                for &f in &faces {
                    group_edges.extend(face_edges(b, f)?);
                }
                let others: Vec<EdgeId> = all
                    .into_iter()
                    .filter(|e| !group_edges.contains(e))
                    .collect();
                for (&lb, &blend) in group.iter().zip(&faces) {
                    let base = code_term(lb) * MARK_STRIDE;
                    let mut apart = Vec::new();
                    for &e in &others {
                        if joins_supports(b, e, base)? {
                            apart.push(Stretch::of(b, e)?);
                        }
                    }
                    let mut rails = [Vec::new(), Vec::new()];
                    if let (Some(rb), false) = (blends.get(lb), apart.is_empty()) {
                        for &rail in rb.rails.iter().flatten().chain(&rb.rail_pieces) {
                            let on = face_across(b, rail, blend)?.map(EntityRef::Face);
                            for (side, rails) in (0..).zip(&mut rails) {
                                if FollowedBlendMark::has(b, on, base + MARK_SUPPORT + side) {
                                    rails.push(Stretch::of(b, rail)?);
                                }
                            }
                        }
                    }
                    stood.push((apart, rails));
                }
                for e in others {
                    FollowedBlendMark::add(b, Some(EntityRef::Edge(e)), MARK_BEFORE)?;
                }
                // (not in the fork, tangency-labs/solidcraft#39443) the group's own marked so
                // as another group came off are let go with it
                for e in group_edges {
                    FollowedBlendMark::take_back(b, EntityRef::Edge(e), MARK_BEFORE)?;
                }
            }
            // (whether the group came off, and the defeature's refusal where it refused)
            let (applied, refused) = {
                let mut defeature = FeatureExecutive::new(k, b)?;
                let Some(feature) = defeature.add_feature(
                    k,
                    &faces,
                    RebuildBrepType::ExtendSurface,
                    RebuildBrepType::FromOtherBrep,
                )?
                else {
                    continue;
                };
                // (upstream's DoDefeature always succeeds and hands back the base B-rep
                // itself; here, not upstream (WR-656), it refuses a base it could not patch,
                // put back, which is the refusal below)
                match defeature.do_defeature(k) {
                    Err(e) if is_open_base_refusal(&e) => (false, Some(e)),
                    r => {
                        r?;
                        let applied = defeature
                            .features()
                            .get(feature)
                            .is_some_and(|f| f.base_was_applied);
                        (applied, None)
                    }
                }
            };
            // (not upstream: the port's cached topology fields)
            b.refresh_cached_topology();
            // Not in the fork (tangency-labs/solidcraft#39065): last, a blend alone whose sharp
            // edge lies past the end of the next round's surface (it rolls onto that round, no
            // flat left between): that cylinder carried on to the edge first, then the exact
            // removal again.
            let mut not_carried = None;
            if let (false, &[alone], &[blend]) = (applied, &group[..], &faces[..]) {
                let mut removal =
                    FilletRemoval::new(blend, crate::topology::face::p2::tolerance(b, blend)?);
                removal.set_exact_only(true);
                removal.set_continue_cylinders(true);
                let r = removal.remove_face(k, b);
                b.refresh_cached_topology();
                match r {
                    Ok(()) => {
                        let sharp = removal.sharp_edge().ok_or_else(|| {
                            defect(REMOVAL_WITHOUT_SHARP_EDGE, SM_ERR_NULL_POINTER)
                        })?;
                        if let Some(rb) = blends.get_mut(alone) {
                            rb.blend = None; // deleted
                            rb.rails = [None, None];
                            rb.rail_pieces.clear();
                            rb.taken_off = true;
                            rb.carried_on = ends.get(alone).map(|e| e.domain).unwrap_or_default();
                        }
                        let base = code_term(alone) * MARK_STRIDE;
                        FollowedBlendMark::add(b, Some(EntityRef::Edge(sharp)), base + MARK_SHARP)?;
                        continue;
                    }
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(e) => not_carried = Some(e),
                }
            }
            if !applied {
                return Err(self.refuse_after(
                    OffsetFacesRefusal::Unsupported,
                    &format!("{what} could not be taken off{together}"),
                    None,
                    // (the defeature's own refusal where it gave one)
                    refused.or(not_carried),
                ));
            }
            // the extended faces were split where the blends had been: join them again. Every
            // edge from before the take-off has MARK_BEFORE and is kept.
            let mut keep = Vec::new();
            for e in crate::topology::brep::p1::edges(b, None)? {
                if FollowedBlendMark::has(b, Some(EntityRef::Edge(e)), MARK_BEFORE) {
                    keep.push(e);
                }
            }
            // Not upstream (tangency-labs/solidcore#3752): a face's extension is a B-spline
            // on its analytic surface, which comes back as that analytic only when its net has
            // the analytic's own parameters. A cone an earlier offset rebuilt does not, so its
            // extension stays a B-spline beside the cone face, and the plain join leaves the
            // split. There every edge let go is a split of one surface, and the analytic face
            // covers the spline (`remove_splits_of_one_surface`). That call also joins two
            // pieces of one cone, torus or surface of revolution across their sweeps
            // (`remove_splits_of_one_sweep`), which turns the seam of a cylinder that is whole
            // already and can split or lose the round put back on it: it is used only where the
            // plain join leaves a split, or where the move is refused after the plain join
            // (`follow`; tangency-labs/solidcraft#36575).
            if !self.join_splits && joined_without_splits(k, b, &keep)? {
                self.joined_plainly = true;
            } else {
                remove_splits_of_one_surface(k, b, Some(&keep), None)?;
            }
            b.refresh_cached_topology();
            // as SmApiRemoveFillet's defeature: the rebuilt body valid, and taken in afresh
            let valid = {
                let naming = b.naming();
                let recorded = b.geometry_owner_keys().clone();
                let keys = |e: EntityRef| {
                    crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e)
                };
                assert_valid(k, b, None, 2, true, &keys)?
            };
            if !valid || self.solid_lost(b)? {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    &format!("{what} came off leaving no valid solid"),
                    None,
                ));
            }
            {
                // (SmBrep copy constructor, RemoveAllTopology, MergeBrep: the marks go with
                // the copy, SM_AB_COPY)
                let (mut out, mut back) = (CopyBrepMap::new(), CopyBrepMap::new());
                let work =
                    crate::boolean::merge::p3::copy_brep(k, b, None, Some(&mut out), true, true)?;
                crate::topology::brep::p10::remove_all_topology(k, b)?;
                b.refresh_cached_topology();
                crate::boolean::merge::p3::combine_brep(k, b, &work, None, Some(&mut back), true)?;
                b.refresh_cached_topology();
                // (not in the fork, tangency-labs/solidcraft#39443) the blends of the groups still
                // to come off, under the ids they have now
                for rb in blends.iter_mut().filter(|x| !x.taken_off) {
                    rb.renumber(|e| back.get_at(out.get_at(Some(e)).ok()?).ok()?);
                }
            }
            // each blend's sharp edge: where its two faces meet now and did not before
            let now = crate::topology::brep::p1::edges(b, None)?;
            let mut run_on = Vec::new();
            for (&lb, (apart, rails)) in group.iter().zip(&stood) {
                let base = code_term(lb) * MARK_STRIDE;
                let mut joining = Vec::new();
                for &e in &now {
                    if joins_supports(b, e, base)? {
                        joining.push(e);
                    }
                }
                let Some((sharp, joins)) = sharp_edges_of(k, b, &joining, apart, rails)? else {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a blend on a moved face ends part way along an edge that goes on sharp, and can't be put back to end there; move the face before adding the blend, or blend the whole edge",
                        None,
                    ));
                };
                // (two blends of the group can have their two faces in common)
                for v in joins {
                    if !run_on.contains(&v) {
                        run_on.push(v);
                    }
                }
                for &e in &sharp {
                    FollowedBlendMark::add(b, Some(EntityRef::Edge(e)), base + MARK_SHARP)?;
                }
                if sharp.is_empty() {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        &format!("{what} came off without the edges {they} rounded"),
                        None,
                    ));
                }
                let mut carried = [None; 2];
                if let Some(bounds) = ends.get(lb) {
                    for side in 0..2 {
                        let code = base + MARK_SUPPORT + code_term(side);
                        let bound = match bounds.domain.get(side).copied().flatten() {
                            Some(end) if support_reaches_past(b, code, &end)? => Some(end),
                            _ => bounds.equator.get(side).copied().flatten(),
                        };
                        if let Some(slot) = carried.get_mut(side) {
                            *slot = bound;
                        }
                    }
                }
                if let Some(rb) = blends.get_mut(lb) {
                    rb.blend = None; // deleted
                    rb.rails = [None, None];
                    rb.rail_pieces.clear();
                    rb.taken_off = true;
                    rb.carried_on = carried;
                }
            }
            // (not in the fork) so does an edge a chamfer of held setbacks ended on, where the
            // chamfer's corner was: left there, that vertex is taken for the edge's end when the
            // chamfer goes back on beside it
            if !ended.is_empty() {
                let tol: f64 = b.tolerance();
                for v in b.vertex_list().to_vec() {
                    let at = vertex::point(b, v)?;
                    if vertex::edges(b, v, None)?.len() == 2
                        && ended.iter().any(|was| was.distance(at) <= tol)
                        && !run_on.contains(&v)
                    {
                        run_on.push(v);
                    }
                }
            }
            // (not in the fork, tangency-labs/solidcraft#38796) an edge that ran on over the
            // place of a round beside it is one edge again: put back, that round ends where the
            // two pieces meet
            if !run_on.is_empty() {
                let joined = crate::topology::brep::p5::remove_topological_joins_between_curves(
                    k, b, &run_on,
                );
                crate::error::ignored(joined)?;
                b.refresh_cached_topology();
            }
        }
        if blends.iter().any(|x| !x.taken_off) {
            return Err(if not_exact {
                self.refuse(
                    OffsetFacesRefusal::NotExact,
                    "a blend on a moved face could not be taken off: its faces would have to be continued past their surfaces or edges, which SMLib cannot do exactly",
                    None,
                )
            } else {
                self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a blend on a moved face could not be taken off its faces (its ends meet other blends or corners SMLib cannot take apart)",
                    None,
                )
            });
        }
        if !blends.is_empty() && self.solid_lost(b)? {
            return Err(self.refuse(
                OffsetFacesRefusal::Unsupported,
                "taking the blends off the moved faces left no closed solid",
                None,
            ));
        }
        Ok(())
    }

    /// Not in the fork (solidcraft#38616): whether `b`, its blends taken off, is no solid though the
    /// body given was one. A surface body is never one, and its caller holds what the move made to
    /// the shape it had ([`SheetShape::kept_by`]).
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    fn solid_lost(&self, b: &Brep) -> Result<bool> {
        Ok(!self.sheet && !crate::topology::brep::p2::is_manifold_solid(b)?)
    }

    /// `OffsetFaces(crFaces, dDistance)`: moves `faces` of `b` `distance` along their
    /// outward normals (negative: into the body), the tangent blends on them following
    /// (the steps of [`Self::collect`], [`Self::keep_and_mark`], [`Self::take_off`],
    /// [`Self::move_faces`], [`Self::reblend`] and [`Self::restore`]). Editing is enabled
    /// for the call. On failure the B-rep is left in an unspecified state (as for
    /// `SmBrep::LocalOperation`): work on a copy.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` for no faces or a zero (or not finite) distance; the
    /// refusals of the steps ([`Self::refusal`], [`Self::reason`]); those of the steps.
    pub fn offset_faces(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
    ) -> Result<()> {
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        let distance_ok = distance.abs() > 0.0;
        if faces.is_empty() || !distance_ok {
            return Err(failed(OffsetFailure::FaceMoveEmpty {
                faces: faces.len(),
                distance,
            }));
        }
        self.sheet =
            !crate::topology::brep::p2::is_manifold_solid(b)? && SheetShape::of(b)?.is_open();
        // (SmTemporaryChangeValue on m_bEditingEnabled)
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        // (not upstream, solidcraft#33860) the move extends the faces beside the moved ones on
        // their nets: a round among them is its cylinder again at the end
        let rounds = local_operation::curved_supports(
            crate::topology::brep::p1::faces(b, None)?
                .into_iter()
                .filter_map(|f| b.face(f).ok()?.surface.as_ref()),
        );
        let mut r = self.offset_faces_or_stretch(k, b, faces, distance);
        if r.is_ok() {
            r = local_operation::keep_analytic(k, b, &rounds).map(|kept| self.rounds_kept = kept);
        }
        b.set_editing_enabled(editing);
        // (not upstream: the port's cached topology fields, true for the caller)
        b.refresh_cached_topology();
        r
    }

    /// Not in the fork (tangency-labs/solidcraft#33987): the move [`Self::offset_faces`] has just
    /// refused, made again from the body as it was with the rounds put back beside the cylinders
    /// the move grew as splines, made cylinders again first ([`local_operation::keep_analytic`]).
    /// `None`, nothing tried, where no round was refused there. For a caller whose every other way
    /// to make the move is refused: a move one of them makes keeps its result.
    ///
    /// # Errors
    ///
    /// Those of [`Self::offset_faces`].
    pub fn offset_faces_on_cylinders(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
    ) -> Result<Option<()>> {
        if self.beside_grown != BesideGrown::SplineRefused {
            return Ok(None);
        }
        self.beside_grown = BesideGrown::Cylinder;
        let made = self.offset_faces(k, b, faces, distance);
        self.beside_grown = BesideGrown::Spline;
        made.map(Some)
    }

    /// The move of `faces`, its construction chosen from the geometry before any is built
    /// (`solidcore/AGENTS.md` §4b). One plane face whose move [`stretch::plan`] classifies (every
    /// face round the piece hanging on it is the same surface after the translation) moves with
    /// the rounds and corners on it as one rigid piece ([`stretch`]): the face and those rounds
    /// only translate, which is the body the ordinary edit gives where it builds, and the one a
    /// block's side under a top rim rounded all round needs, whose rounds cannot come off.
    /// Where the plan cannot be made, a round beside the face stays
    /// ([`Self::beside`]), or the stretch leaves no valid solid, crosses another face
    /// (it reaches a hole, a slot or a boss on a face round it) or passes a separate piece or a
    /// hollow whole, and for any other move, the move is [`Self::offset_faces_or_put_rounds_back`],
    /// as before. Not in the fork.
    /// Beside a round only the trim tells of, or one between nearly parallel sides
    /// ([`Beside::OrdinaryFirst`]), that ordinary move goes first, and the stretch where it is refused.
    ///
    /// # Errors
    ///
    /// Those of [`Self::offset_faces_or_put_rounds_back`]; a cancel or the work limit spent while the
    /// stretch is planned or built.
    fn offset_faces_or_stretch(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
    ) -> Result<()> {
        let tol = b.tolerance();
        // a plane's offset is the translation along its outward normal
        let along = match faces {
            [face] => match crate::topology::face::p2::surface(b, *face)?.map(Surface::kind) {
                Some(SurfaceKind::Plane(_)) => outward_normal(k, b, *face)?
                    .and_then(|(_, n)| n.unitize().ok())
                    .map(|n| (*face, n * distance)),
                _ => None,
            },
            _ => None,
        };
        let plan = match along {
            Some((face, t)) => match self.planned(k, b, face, t, tol) {
                Err(e) if stopped(&e) => return Err(e),
                // (a move that cannot be planned is the ordinary edit's)
                Err(_) => None,
                Ok(plan) => plan,
            },
            None => None,
        };
        if let Some((plan, true)) = &plan {
            // A round only the trim tells of (a lug's tip made by joining a cylinder), or one
            // between nearly parallel sides, follows or is cut as the ordinary edit decides, from
            // how far the sides meet and what the tip holds (#37278, #39074); the stretch is for a
            // move it refuses.
            let ordinary = b.with_rollback(
                |b| self.offset_faces_or_leave_rounds(k, b, faces, distance),
                Result::is_ok,
            );
            let first = match ordinary {
                Err(e) if !e.is_unported_or_cancelled() => e,
                r => return r,
            };
            let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
            return match self.stretch(k, b, plan) {
                Err(e) if !e.is_unported_or_cancelled() => {
                    self.stand_by(first, refusal, reason, followed)
                }
                r => r,
            };
        }
        if let Some((plan, _)) = plan {
            match self.stretch(k, b, &plan) {
                // The plan reads the faces round the piece, not what else stands on them: where
                // the piece reaches a hole, a slot or a boss the topology changes, which a
                // stretch cannot make and the ordinary edit can. The body is as it came in.
                Err(e) if !stopped(&e) => {
                    self.refusal = OffsetFacesRefusal::None;
                    self.reason.clear();
                }
                r => return r,
            }
        }
        self.offset_faces_or_put_rounds_back(k, b, faces, distance)
    }

    /// The stretch [`stretch::plan`] finds for `face` moved by `t`, or `None` where a round beside the
    /// face is one that stays ([`Self::beside`]) or is cut right through
    /// ([`split_rounds::leaves_a_round`]); with it, whether a round beside the face is one
    /// only the trim tells of, where the ordinary edit goes first.
    ///
    /// # Errors
    ///
    /// Those of [`stretch::plan`]; a cancel or the work limit spent on the rounds.
    fn planned(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        face: FaceId,
        t: crate::math::Vec3,
        tol: f64,
    ) -> Result<Option<(stretch::Stretch, bool)>> {
        let plan = stretch::plan(k, b, face, t, tol)?;
        let Some(plan) = plan else {
            return Ok(None);
        };
        // (tangency-labs/solidcraft#41440) under a rounded rim, what a slot or a hole leaves of a
        // round beside the face hangs on it as a whole round does, and the rest of the corner,
        // past the cut, would stay behind
        if split_rounds::leaves_a_round(k, b, face, Some(t), tol)? {
            return Ok(None);
        }
        Ok(match self.beside(k, b, face, tol)? {
            Beside::Stays => None,
            met => Some((plan, met == Beside::OrdinaryFirst)),
        })
    }

    /// What the rounds beside `face` are to a stretch: [`Beside::Stays`] where one rounds no corner
    /// between two faces, so that it stays where it is when `face` moves, as [`Self::collect`] leaves it (tangency-labs/solidcraft#37278):
    /// a link's large end ([`Recognised::EndOfLink`]), or the small end of a link whose large end
    /// a cut has parted from the face ([`small_end_of_cut_link`]). The body is left as it is. A
    /// round that cannot be read is none.
    ///
    /// # Errors
    ///
    /// A cancel or the work limit spent.
    fn beside(&mut self, k: &mut Kernel, b: &mut Brep, face: FaceId, tol: f64) -> Result<Beside> {
        let options = IdentifyFilletOptions {
            tol_3d: tol,
            tangency_tol_deg: TANGENCY_TOL_DEG,
            require_tangent: true,
            require_manifold: true,
            want_min_max_radii: false,
        };
        let met = self.trimmed;
        let mut beside_it = Beside::Follows;
        for e in face_edges(b, face)? {
            let read = b.with_rollback(
                |b| -> Result<Beside> {
                    if !edge::is_manifold(b, e)?
                        || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?
                    {
                        return Ok(Beside::Follows);
                    }
                    let Some(beside) = face_across(b, e, face)? else {
                        return Ok(Beside::Follows);
                    };
                    let id = identify_along(k, b, beside, e, &options)?;
                    if id.is_fillet {
                        return Ok(match Self::recognised(k, b, beside, &id, tol, &[])? {
                            Recognised::EndOfLink(_) => Beside::Stays,
                            Recognised::NoEdge => Beside::OrdinaryFirst,
                            _ => Beside::Follows,
                        });
                    }
                    let Some((round, id)) = self.trimmed_beside(k, b, beside, &[face], &options)?
                    else {
                        return Ok(Beside::Follows);
                    };
                    Ok(match Self::recognised(k, b, round, &id, tol, &[])? {
                        Recognised::EndOfLink(_) => Beside::Stays,
                        Recognised::Blend(followed, _)
                            if small_end_of_cut_link(k, b, &followed, tol)? =>
                        {
                            Beside::Stays
                        }
                        _ => Beside::OrdinaryFirst,
                    })
                },
                |_| false,
            );
            match read {
                Err(e) if stopped(&e) => return Err(e),
                Ok(Beside::Stays) => {
                    beside_it = Beside::Stays;
                    break;
                }
                Ok(Beside::OrdinaryFirst) => beside_it = Beside::OrdinaryFirst,
                Ok(Beside::Follows) | Err(_) => {}
            }
        }
        self.trimmed = met;
        Ok(beside_it)
    }

    /// The classified stretch `plan` built, under a rollback: the body as it came in where it
    /// leaves no valid solid. A stretch commits no followed blend: its rounds move with the
    /// face.
    fn stretch(&mut self, k: &mut Kernel, b: &mut Brep, plan: &stretch::Stretch) -> Result<()> {
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        match b.with_rollback(|b| stretch::apply(k, b, plan), |r| matches!(r, Ok(true))) {
            Ok(true) => Ok(()),
            Ok(false) => Err(self.refuse(
                OffsetFacesRefusal::Unsupported,
                "the face and the rounds on it, moved as one piece, left no valid solid (the move carries the face through another face, or over another piece, of the body)",
                None,
            )),
            Err(e) => Err(e),
        }
    }

    /// Not in the fork: Transform Face's move of the one face `face` by `motion` onto `onto`
    /// (its surface moved so), the construction chosen from the geometry before any is built
    /// (`solidcore/AGENTS.md` §4b):
    ///
    /// - the face alone by the local operation, wherever that builds a closed solid: what
    ///   Transform Face has always made, so a saved design keeps its part. The rest is for
    ///   a move it refuses;
    /// - a face that is itself a round moves alone by the local operation, as it always has:
    ///   rounds hang on the faces they round, so a round never carries the round beside it
    ///   (a convex step round tangent to a concave one);
    /// - a translation [`stretch::plan`] classifies moves the face and the rounds and corners
    ///   on it as one rigid piece ([`stretch`]);
    /// - a face with no tangent blend to follow moves alone by the local operation, as it
    ///   always has;
    /// - any other move, and a stretch that leaves no valid body (it passes a separate piece
    ///   whole), is [`Self::move_onto`]: the rounds come off, the face moves and the rounds go
    ///   back on (a top turned with its rim). That failing too, the stretch's refusal stands.
    ///
    /// On failure the B-rep is left in an unspecified state: work on a copy.
    ///
    /// # Errors
    ///
    /// Those of the stretch's plan, of [`Self::stretch`], of the local operation and of
    /// [`Self::move_onto`].
    pub fn transform_following(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        face: FaceId,
        motion: &local_operation::FaceMotion,
        onto: local_operation::MovedSupport,
    ) -> Result<()> {
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        let tol = b.tolerance();
        // the face alone, wherever that builds a closed solid: what Transform Face has always
        // made, so a saved design keeps its part. Its rounds follow only where it is refused.
        let alone = b.with_rollback(
            |b| {
                local_operation_moved(k, b, face, onto.clone())?;
                crate::topology::brep::p2::is_manifold_solid(b)
            },
            |r| matches!(r, Ok(true)),
        );
        let refused = match alone {
            Ok(true) => return Ok(()),
            Ok(false) => None,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => Some(e),
        };
        let options = IdentifyFilletOptions {
            tol_3d: tol,
            tangency_tol_deg: TANGENCY_TOL_DEG,
            require_tangent: true,
            require_manifold: true,
            want_min_max_radii: false,
        };
        // a face that cannot be read as a round is none (the move as below), nor is a flat side
        // between two rounds, which reads as a round of the two
        let flat = matches!(
            crate::topology::face::p2::surface(b, face)?.map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        );
        let round = !flat
            && match identify_fillet(k, b, face, &options) {
                Ok(id) => id.is_fillet,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => false,
            };
        if round {
            return match refused {
                Some(e) => Err(e),
                None => local_operation_moved(k, b, face, onto),
            };
        }
        let plan = match motion.translation() {
            Some(t) => self.planned(k, b, face, t, tol)?,
            None => None,
        };
        let Some((plan, _)) = plan else {
            return self.transform_with_rounds_off(k, b, face, onto, motion.translation(), refused);
        };
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let r = self.stretch(k, b, &plan);
        b.set_editing_enabled(editing);
        b.refresh_cached_topology();
        let no_stretch = match r {
            Err(e) if !e.is_unported_or_cancelled() => e,
            r => return r,
        };
        // the body is as it came in: the other construction, held to what the stretch is
        let (refusal, reason) = (self.refusal, self.reason.clone());
        let moved = b.with_rollback(
            |b| {
                self.transform_with_rounds_off(k, b, face, onto, motion.translation(), refused)?;
                crate::topology::brep::p2::is_manifold_solid(b)
            },
            |r| matches!(r, Ok(true)),
        );
        match moved {
            Ok(true) => Ok(()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Ok(false) | Err(_) => {
                self.refusal = refusal;
                self.reason = reason;
                self.followed = 0;
                Err(no_stretch)
            }
        }
    }

    /// The last construction of [`Self::transform_following`]: [`Self::move_onto`] where rounds
    /// follow `face`, else the move alone, or `refused` where that was tried. `t` is the move's
    /// translation, `None` where it turns the face.
    ///
    /// # Errors
    ///
    /// Those of [`Self::move_onto`] and of the local operation; `refused`.
    fn transform_with_rounds_off(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        face: FaceId,
        onto: local_operation::MovedSupport,
        t: Option<crate::math::Vec3>,
        refused: Option<SolidError>,
    ) -> Result<()> {
        let tol = b.tolerance();
        // the blends that would follow; where they cannot be told, none (the move alone, as
        // before the rounds followed)
        let blends = match self.collect(k, b, &[face], tol) {
            Ok(blends) => blends,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => Vec::new(),
        };
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        match refused {
            _ if !blends.is_empty() => {
                // (tangency-labs/solidcraft#41440, #41611) a corner that a hole, a slot or a notch
                // cuts through is none of the rounds that follow: the face would move without it
                if split_rounds::leaves_a_round(k, b, face, t, tol)?
                    || cut_rounds::parted_from(k, b, face, &blends, tol)?
                {
                    return Err(match refused {
                        Some(e) => e,
                        None => self.refuse(
                            OffsetFacesRefusal::Unsupported,
                            "a hole, a slot or a notch cuts through a round beside the moved face, so the round cannot follow it",
                            None,
                        ),
                    });
                }
                let curved = curved_faces(b)?;
                let cylinders = cylinders(b)?;
                self.cut_rounds = CutRounds::Refused;
                let moved = self.move_onto(k, b, &[face], vec![onto.surface]);
                self.cut_rounds = CutRounds::Made;
                moved?;
                // a round the move extended is its cylinder again, as Offset Face leaves it
                self.rounds_kept = local_operation::keep_analytic(k, b, &curved)?;
                back_on_their_arcs(k, b, &cylinders)?;
                // (solidcraft#34093) the rounds come off and go back on, and the faces beside
                // them grow to meet the moved face: a pocket floor moved or turned out through
                // the bottom grows its walls through the bottom face, which no check above
                // sees. The faces within two edges of the moved face (its rounds, and the faces
                // that met them) are tested as a stretch's are; where the moved face is no
                // longer one of the body's, every face is.
                let reaching = match reaching_faces(b, face) {
                    Ok(faces) => faces,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => crate::topology::brep::p1::faces(b, None)?,
                };
                if crate::offset::offset_executive::breakthrough::faces_break_through(
                    k, b, &reaching,
                )? || !crate::offset::offset_executive::breakthrough::skins_in_place(k, b)?
                {
                    // nothing followed: the move is refused, and the caller drops this copy
                    self.followed = 0;
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "the moved face or the faces that grow to meet it would pass through another face of the body or lie on it",
                        None,
                    ));
                }
                Ok(())
            }
            Some(e) => Err(e),
            None => local_operation_moved(k, b, face, onto),
        }
    }

    /// Not in the fork: each face `faces[i]` moved onto `surfaces[i]` by the local operation
    /// (`SmBrep::LocalOperation`, as a draft moves its faces), the tangent blends on the moved
    /// faces following as they follow [`Self::offset_faces`]: the body is
    /// `blend(move(unblend(body)))`, steps 1 to 6 with step 4 this move. A blend beside a
    /// moved face cannot be extended to meet the face's new surface: rolled on the old
    /// surface, it lies off the new one (a round of a cylinder's rim beside the cone the
    /// cylinder is drafted to), so it comes off with its faces met at the sharp edge, the
    /// faces move, and the new sharp edge is blended again at the blend's size. With no
    /// blend to follow, the move is the local operation alone. Each surface is that of the
    /// face as it stands, extended or trimmed by the local operation, so it is the same
    /// surface for the face once its blends are off (their removal extends the face on its
    /// own surface). A plane given for a face on a plane must share that plane's parameters
    /// (a draft's is the face's plane turned): it is continued over the face's own plane's
    /// natural domain before the move, as that domain stands once the blends, or a feature
    /// the move passes whole, are off. A boss or pad standing on a plane that stays, across the contact line of
    /// a round between that plane and a moved face (#24990), comes off first and goes back on
    /// where it was after (`standing_features` with `StandsOn::Stays`): the body as
    /// modelled with the round before the feature. On failure the B-rep is left in an
    /// unspecified state: work on a copy.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` for no faces, or not one surface for each; the refusals of
    /// the steps ([`Self::refusal`], [`Self::reason`]) and of a feature that cannot come off
    /// or go back on; those of the steps and of the local operation.
    pub fn move_onto(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: Vec<Surface>,
    ) -> Result<()> {
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        self.inward = false;
        self.sheet = false;
        self.trimmed = TrimmedRounds::Follow;
        if faces.is_empty() || faces.len() != surfaces.len() {
            return Err(Failure::new(
                OP,
                OffsetFailure::FaceMoveSurfacesUnmatched {
                    faces: faces.len(),
                    surfaces: surfaces.len(),
                },
            )
            .with_status(SM_ERR_INVALID_INPUT)
            .into_error());
        }
        let tol = b.tolerance();
        // (not in the fork, #18252) a feature the move passes whole (a notch through a drafted
        // side's rim, past which the side leans in): off first, for good. Tangent blends that
        // follow the moved faces (such as concave root rounds, which lie on the outward side of
        // an inward-leaning draft face) are never passed features (#26102). If `collect` fails
        // with an ordinary error, skip the passed-feature pass rather than risking removal of a
        // tangent blend, letting the main `collect` call below handle the error.
        let followed_blends = match self.collect(k, b, faces, tol) {
            Ok(blends) => Some(
                blends
                    .into_iter()
                    .filter_map(|rb| rb.blend)
                    .collect::<Vec<_>>(),
            ),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        };
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        if let Some(excluded) = followed_blends {
            let passed = passed_features(k, b, faces, &surfaces, &excluded, tol)?;
            if let Some(feature) = passed.first() {
                let tried = b.with_rollback(
                    |b| self.move_onto_past(k, b, faces, &surfaces, feature, &excluded),
                    Result::is_ok,
                );
                match tried {
                    Ok(()) => return Ok(()),
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    // not taken off, or the move without it failed: the move as before
                    Err(_) => {
                        self.refusal = OffsetFacesRefusal::None;
                        self.reason.clear();
                        self.followed = 0;
                    }
                }
            }
        }
        // (not in the fork, #24990) features standing on a plane that stays, across a blend
        // that follows: off first, and back on after where they were
        let features = self.standing_features(k, b, faces, tol, StandsOn::Stays)?;
        // (not in the fork, #25310) and those on such a plane that the blend, put back
        // beside the moved face, will reach: off too, unless taking them off or putting
        // them back fails, when the move goes as without them
        let reached = match Self::reached_features(k, b, faces, &surfaces, tol, &features) {
            Ok(reached) => reached,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => Vec::new(),
        };
        if !reached.is_empty() {
            let mut all = features.clone();
            all.extend(reached);
            let tried = b.with_rollback(
                |b| self.move_onto_without(k, b, faces, &surfaces, &all, tol),
                Result::is_ok,
            );
            match tried {
                Ok(()) => return Ok(()),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => {
                    self.refusal = OffsetFacesRefusal::None;
                    self.reason.clear();
                    self.followed = 0;
                }
            }
        }
        if !features.is_empty() {
            return self.move_onto_without(k, b, faces, &surfaces, &features, tol);
        }
        // 1. The blends that follow.
        let blends = self.collect(k, b, faces, tol)?;
        if blends.is_empty() {
            // a face a passed feature's removal grew (`move_onto_past`) goes onto its plane
            // continued as far, as after its blends come off (`move_marked_onto`)
            let surfaces = faces
                .iter()
                .zip(surfaces)
                .map(|(&f, s)| continued_as_far(k, b, &[f], &s))
                .collect::<Result<Vec<_>>>()?;
            return local_operation_simple(k, b, faces, surfaces);
        }
        for (i, &f) in faces.iter().enumerate() {
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), MARK_MOVED)?;
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), onto_code(i))?;
        }
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let r = self.follow(k, b, blends, Move::Onto(&surfaces));
        b.set_editing_enabled(editing);
        b.refresh_cached_topology();
        r
    }

    /// Move Draft faces onto their new surfaces. A certified capped-cylinder
    /// rim transition is rebuilt by slicing instead of extending the old corner.
    ///
    /// (not in the fork, #32349) A draft that refuses is made again from the body as it was,
    /// with the plain pockets opening on a face beside the drafted faces filled first and cut
    /// again after ([`pockets`]): drafted faces leaning in past such a pocket's walls close off
    /// the face it opens on, which the local operation cannot take away. That failing too,
    /// the first refusal stands.
    ///
    /// # Errors
    ///
    /// The selected route's error, or a reach refusal if slicing cannot preserve
    /// the input face ancestry and the neutral chord.
    pub fn move_draft_onto(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: Vec<Surface>,
    ) -> Result<()> {
        // without a pocket to fill, the draft as it always was (and the body as it came in on
        // an error, untouched)
        let tol = b.tolerance();
        let pockets = match Self::closed_pockets(k, b, faces, tol) {
            Ok(found) => !found.is_empty(),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => false,
        };
        if !pockets {
            return self.move_draft_onto_once(k, b, faces, surfaces);
        }
        let tried = b.with_rollback(
            |b| self.move_draft_onto_once(k, b, faces, surfaces.clone()),
            Result::is_ok,
        );
        let first = match tried {
            Ok(()) => return Ok(()),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => e,
        };
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        match b.with_rollback(
            |b| self.draft_without_pockets(k, b, faces, &surfaces, tol),
            Result::is_ok,
        ) {
            Ok(()) => Ok(()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => {
                self.refusal = refusal;
                self.reason = reason;
                self.followed = followed;
                Err(first)
            }
        }
    }

    /// [`Self::move_draft_onto`] once, the pockets left as they are: one plane face with a
    /// certified rim transition by slicing ([`draft_rim`]), any other by [`Self::move_onto`].
    ///
    /// # Errors
    ///
    /// Those of [`Self::move_draft_onto`].
    fn move_draft_onto_once(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: Vec<Surface>,
    ) -> Result<()> {
        let ([face], [surface]) = (faces, surfaces.as_slice()) else {
            return self.move_onto(k, b, faces, surfaces);
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            return self.move_onto(k, b, faces, surfaces);
        };
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        let point = plane.position().origin();
        let Some(plan) = draft_rim(k, b, *face, point, plane.evaluate_normal())? else {
            return self.move_onto(k, b, faces, surfaces);
        };
        let definition = match surface.procedural_blend() {
            Some(crate::surface::procedural_blend::BlendRef::Draft { draft, .. }) => Some(draft),
            _ => None,
        };
        apply_draft_rim(k, b, *face, point, plan, definition)
    }

    /// [`Self::move_onto`] with `feature`, which the move passes whole
    /// ([`passed_features`]), taken off first and left off: its faces defeatured, the void
    /// filled by its neighbours run on across it ([`RebuildBrepType::ExtendSurface`]), the
    /// patches run into the faces they continue ([`remove_patch_rims`]), and the move made
    /// on what is left, the moved faces found again by their marks. Each pass takes a
    /// feature's faces out, so the faces left are fewer each time.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for a feature that does not come
    /// off, or leaves no fewer faces; a defect for a moved face that names no surface; those
    /// of the move.
    fn move_onto_past(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: &[Surface],
        feature: &[FaceId],
        rounds: &[FaceId],
    ) -> Result<()> {
        // the surfaces of the rounds that follow, which must all be found again
        let mut rolled = Vec::new();
        if self.cut_rounds == CutRounds::Refused {
            for &f in rounds {
                if let Some(s) = crate::topology::face::p2::surface(b, f)? {
                    rolled.push(s.clone_for_evaluation()?);
                }
            }
        }
        for (i, &f) in faces.iter().enumerate() {
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), MARK_MOVED)?;
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), onto_code(i))?;
        }
        let before = crate::topology::brep::p1::faces(b, None)?;
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let made = defeature_and_rebuild(
            k,
            b,
            feature,
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::PlanarCap,
        );
        let taken = match made {
            Ok(Some(_)) => {
                b.refresh_cached_topology();
                let (patches, supports): (Vec<FaceId>, Vec<FaceId>) =
                    crate::topology::brep::p1::faces(b, None)?
                        .into_iter()
                        .partition(|f| !before.contains(f) || feature.contains(f));
                let rims = remove_patch_rims(k, b, &supports, &patches);
                b.refresh_cached_topology();
                rims.map(|()| true)
            }
            Ok(None) => Ok(false),
            Err(e) => Err(e),
        };
        b.set_editing_enabled(editing);
        let left = crate::topology::brep::p1::faces(b, None)?;
        match taken {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(true) if left.len() < before.len() => {}
            r => {
                return Err(self.refuse_after(
                    OffsetFacesRefusal::Unsupported,
                    "a feature the move passes whole could not be taken off",
                    None,
                    r.err(),
                ));
            }
        }
        // the moved faces again, each with its surface
        let mut moved = Vec::new();
        let mut onto = Vec::new();
        for f in left {
            let e = Some(EntityRef::Face(f));
            if !FollowedBlendMark::has(b, e, MARK_MOVED) {
                continue;
            }
            let surface = surfaces
                .iter()
                .enumerate()
                .find(|(i, _)| FollowedBlendMark::has(b, e, onto_code(*i)))
                .map(|(_, s)| s.clone())
                .ok_or_else(|| defect(MOVED_FACE_WITHOUT_SURFACE, SM_ERR))?;
            // Removing a passed feature can extend `f` past its pre-defeature UV domain; rebuild
            // a drafted replacement surface from the extended face so `local_operation` does not
            // clamp the lifted loop back to the pre-defeature boundary (#33411).
            let surface = match surface.procedural_blend() {
                Some(crate::surface::procedural_blend::BlendRef::Draft { draft, .. }) => {
                    // (tangency-labs/solidcraft#40939) The take-off runs a wall's surface on far
                    // past the face it leaves, and a round wall drafted over all of that closes
                    // to a point that the face never reaches: over the face alone, then.
                    let mut drafted = crate::offset::draft::draft_surface(k, b, f, draft.draft())?;
                    if matches!(drafted, Err(crate::offset::draft::DraftRefusal::ConeCloses)) {
                        let naming = b.naming();
                        let recorded = b.geometry_owner_keys().clone();
                        let keys = |e: EntityRef| {
                            crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e)
                        };
                        crate::topology::face::p1::shrink_geometry_exactly(k, b, f, &keys)?;
                        drafted = crate::offset::draft::draft_surface(k, b, f, draft.draft())?;
                    }
                    match drafted {
                        Ok(redrafted) => redrafted,
                        Err(why) => {
                            FollowedBlendMark::remove_from_topology(b)?;
                            b.refresh_cached_topology();
                            return Err(self.refuse_after(
                                OffsetFacesRefusal::Unsupported,
                                "a drafted face's surface could not be rebuilt after taking off a passed feature",
                                Some(&format!("{why:?}")),
                                None,
                            ));
                        }
                    }
                }
                _ => surface,
            };
            moved.push(f);
            onto.push(surface);
        }
        FollowedBlendMark::remove_from_topology(b)?;
        b.refresh_cached_topology();
        if !rolled.is_empty() {
            // (solidcraft#33987) a round the feature cut that is not found again as one would be
            // left behind, or lost whole with the material the move takes away
            let tol = b.tolerance();
            let again = self.collect(k, b, &moved, tol)?;
            for s in &rolled {
                let mut found = false;
                for f in again.iter().filter_map(|x| x.blend) {
                    if on_target(k, b, f, std::slice::from_ref(s), tol)? {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a blend that follows the moved face is lost with a feature the move passes",
                        None,
                    ));
                }
            }
        }
        self.move_onto(k, b, &moved, onto)
    }

    /// [`Self::move_onto`] with `features` taken off first and put back after
    /// ([`Self::move_without_features`]), each moved face `faces[i]` marked to go onto
    /// `surfaces[i]`, editing enabled for the call.
    ///
    /// # Errors
    ///
    /// Those of [`Self::move_without_features`] and of the marks.
    fn move_onto_without(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: &[Surface],
        features: &[(Vec<FaceId>, Standing)],
        tol: f64,
    ) -> Result<()> {
        for (i, &f) in faces.iter().enumerate() {
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), MARK_MOVED)?;
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), onto_code(i))?;
        }
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let r = self.move_without_features(k, b, features, Move::Onto(surfaces), None, tol);
        b.set_editing_enabled(editing);
        b.refresh_cached_topology();
        r
    }

    /// Step 4 of [`Self::move_onto`]: each face marked [`MARK_MOVED`] (the moved faces, or
    /// the pieces of them that taking the blends off left) moved onto the surface its
    /// [`MARK_ONTO`] code names, by the local operation.
    ///
    /// # Errors
    ///
    /// A defect for a moved face that names no surface; those of the local operation.
    fn move_marked_onto(k: &mut Kernel, b: &mut Brep, surfaces: &[Surface]) -> Result<()> {
        let mut faces = Vec::new();
        let mut codes = Vec::new();
        for f in crate::topology::brep::p1::faces(b, None)? {
            let e = Some(EntityRef::Face(f));
            if !FollowedBlendMark::has(b, e, MARK_MOVED) {
                continue;
            }
            let i = (0..surfaces.len())
                .find(|&i| FollowedBlendMark::has(b, e, onto_code(i)))
                .ok_or_else(|| defect(MOVED_FACE_WITHOUT_SURFACE, SM_ERR))?;
            faces.push(f);
            codes.push(i);
        }
        // each surface continued over all the pieces that go onto it
        let mut continued = Vec::new();
        for (i, s) in surfaces.iter().enumerate() {
            let pieces: Vec<FaceId> = faces
                .iter()
                .zip(&codes)
                .filter(|&(_, &c)| c == i)
                .map(|(&f, _)| f)
                .collect();
            continued.push(continued_as_far(k, b, &pieces, s)?);
        }
        let onto = codes
            .iter()
            .map(|&i| {
                continued
                    .get(i)
                    .cloned()
                    .ok_or_else(|| defect(MOVED_FACE_WITHOUT_SURFACE, SM_ERR))
            })
            .collect::<Result<Vec<_>>>()?;
        local_operation_simple(k, b, &faces, onto)
    }

    /// Not in the fork (tangency-labs/solidcraft#40886): [`Self::offset_faces_or_leave_rounds`], a
    /// move refused because a meeting of the moved surfaces, or a moved surface's own seam, could
    /// not be proved, made again from the body as it was with the clean rounds between two moved
    /// faces put back at their new radii. A ball of radius `r` that rolls on two faces has its
    /// centre at `r` from both; moved by `d`, the faces are `r ± d` from that centre, so the round's
    /// own offset is the round of the radius `r ± d` between the moved faces (`r + d` on a convex
    /// edge, `r − d` in a concave one): the two ways make one body. Moving the round's surface needs
    /// its meetings with the faces it touches proved, which a round that runs round a post, or
    /// along a curve that is no circle, has no proof for; rolled again it needs only the faces' own
    /// crossing. That failing too, the first refusal stands.
    ///
    /// # Errors
    ///
    /// Those of [`Self::offset_faces_or_leave_rounds`].
    fn offset_faces_or_put_rounds_back(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
    ) -> Result<()> {
        self.put_back = false;
        let first = match b.with_rollback(
            |b| self.offset_faces_or_leave_rounds(k, b, faces, distance),
            Result::is_ok,
        ) {
            // (a round and the two faces it rolls on)
            Err(e)
                if faces.len() > 2
                    && matches!(
                        e.offset_failure(),
                        Some(
                            OffsetFailure::ReachUncertified { .. }
                                | OffsetFailure::SeamOpened { .. }
                        )
                    ) =>
            {
                e
            }
            r => return r,
        };
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        self.put_back = true;
        let second = b.with_rollback(
            |b| self.offset_faces_or_leave_rounds(k, b, faces, distance),
            Result::is_ok,
        );
        self.put_back = false;
        match second {
            Err(e) if !e.is_unported_or_cancelled() => {
                self.stand_by(first, refusal, reason, followed)
            }
            r => r,
        }
    }

    /// Not in the fork (tangency-labs/solidcraft#37278): [`Self::offset_faces_editing`], a move that
    /// is refused with rounds only the trim tells of made again from the body as it was with those
    /// rounds left where they are ([`TrimmedRounds::Stay`]). A lug's round tip made by joining a
    /// cylinder follows the lug's side; where it cannot be taken off (the sides meet far away, or
    /// a bore cuts it), or would take the tip past a hole in it, which would be gone, the moved side
    /// cuts it instead. That failing too, the first try stands, unless it was made without a hole of
    /// the part ([`Holes::lost_in`]): that is no answer, and the second's refusal is given (#39074).
    /// A plate's round corner is no such tip: left behind, it is a wrong part with nothing said. Where
    /// it could not come off or go back for a face at its end, or a boss's foot was left hanging over it
    /// ([`hanging_feet`]), the first refusal stands (tangency-labs/solidcraft#41009). So it does at a
    /// round that ends on a boss's foot, however narrow its corner ([`ends_on_foot`]). A move that took
    /// a foot along with a corner is kept with every hole of the part there, though one opens over the
    /// corner now. It is refused with one gone, or with fewer outlines where a wall on no plane, cone
    /// or cylinder leaves that open (tangency-labs/solidcraft#41187).
    ///
    /// # Errors
    ///
    /// Those of [`Self::offset_faces_editing`].
    fn offset_faces_or_leave_rounds(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
    ) -> Result<()> {
        self.inward = distance < 0.0;
        self.trimmed = TrimmedRounds::Follow;
        self.met_corner = false;
        self.met.clear();
        self.hung_over = false;
        self.foot_at_end = false;
        let outlines = inner_outlines(b)?;
        let holes = Holes::of(k, b, faces)?;
        // Whether it was made with every hole of the part though it has fewer outlines: a hole that
        // opened inside a round's face can open over the round's edge after the move, or the other
        // way round.
        let mut sound = false;
        // (`true`: made, but with a hole gone or fewer outlines)
        let first = b.with_rollback(
            |b| {
                self.offset_faces_editing(k, b, faces, distance)?;
                let can_stay = self.trimmed == TrimmedRounds::Met && self.inward;
                if !can_stay {
                    return Ok(false);
                }
                let lost = holes.lost_in(k, b)?;
                sound = !lost && holes.others_in(k, b)?;
                let fewer = inner_outlines(b)? < outlines;
                if !self.foot_at_end {
                    return Ok(lost || fewer);
                }
                // (the corner went along with a boss's foot: it is no tip to leave behind)
                if lost || (fewer && !sound) {
                    return Err(self.refuse(OffsetFacesRefusal::NotPutBack, HOLE_GONE, None));
                }
                Ok(false)
            },
            |r| matches!(r, Ok(false)),
        );
        let first = match first {
            Ok(true) => None,
            // (a boss's foot over a corner is no lug's tip, however narrow the corner)
            Err(e)
                if self.hung_over
                    || self.foot_at_end
                    || (self.met_corner && self.refusal == OffsetFacesRefusal::NotExact) =>
            {
                return Err(e)
            }
            Err(e) if self.trimmed == TrimmedRounds::Met && !e.is_unported_or_cancelled() => {
                let all = crate::topology::brep::p1::faces(b, None)?;
                for &corner in self.met.iter().filter(|f| all.contains(f)) {
                    if ends_on_foot(k, b, corner)? {
                        return Err(e);
                    }
                }
                Some(e)
            }
            r => return r.map(|_| ()),
        };
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = 0;
        self.trimmed = TrimmedRounds::Stay;
        let second = b.with_rollback(
            |b| self.offset_faces_editing(k, b, faces, distance),
            Result::is_ok,
        );
        self.trimmed = TrimmedRounds::Follow;
        match (second, first) {
            (Err(e), Some(first)) if !e.is_unported_or_cancelled() => {
                self.stand_by(first, refusal, reason, followed)
            }
            (Err(e), None) if sound && !e.is_unported_or_cancelled() => {
                self.refusal = OffsetFacesRefusal::None;
                self.reason.clear();
                self.offset_faces_editing(k, b, faces, distance)
            }
            (r, _) => r,
        }
    }

    fn offset_faces_editing(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
    ) -> Result<()> {
        let tol = b.tolerance();
        // A circular thread end can retain its round directly on the two
        // supporting surfaces. Its trimmed faces need not be taken off first.
        let mut picked_round = false;
        let mut picked_screw = false;
        for &face in faces {
            if let Some(surface) = b.face(face)?.surface.as_ref() {
                picked_screw |= surface.kept_sweep().is_some();
                picked_round |=
                    crate::surface::procedural_blend::exact::circle_round_torus(surface)?.is_some();
            }
        }
        if picked_round
            && picked_screw
            && self.try_prepared_screw_offset(k, b, faces, distance, tol)?
        {
            return Ok(());
        }

        // (not in the fork, solidcraft#23043) a picked face that is a clean round is no face
        // to move: it is taken off and put back at a new radius; every other picked face moves
        let (picked, faces) = self.picked_rounds(k, b, faces, distance, tol)?;
        let faces = faces.as_slice();

        // The faces to move, marked: taking blends off can replace a face by another
        // piece of it.
        for &f in faces {
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), MARK_MOVED)?;
        }
        let how = if faces.is_empty() {
            Move::Nowhere
        } else {
            Move::By { distance, tol }
        };

        // (not in the fork, #22810) features standing on the blends come off first, and
        // back on after; the picked rounds marked, as taking a feature off can replace a
        // face, and found again once the features are off
        let features = self.standing_features(k, b, faces, tol, StandsOn::Moved)?;
        if !features.is_empty() {
            for round in &picked {
                FollowedBlendMark::add(b, round.blend.map(EntityRef::Face), MARK_PICKED)?;
            }
            let rounds = (!picked.is_empty()).then_some(distance);
            return self.move_without_features(k, b, &features, how, rounds, tol);
        }

        if !picked.is_empty() {
            // 1. The blends that follow, and the picked rounds.
            return self.follow_with_picked(k, b, faces, picked, how, tol);
        }
        // (not in the fork) a move that is refused is made again from the body as it was, the
        // holes through rounds filled first and drilled again after (`through_holes`)
        match b.with_rollback(
            |b| self.move_past_plain_holes(k, b, faces, distance, tol),
            Result::is_ok,
        ) {
            // (not where rounds are left behind: with its hole filled the moved face would cut into a
            // round the lug's tip rule is not for)
            Err(e) if !e.is_unported_or_cancelled() && self.trimmed != TrimmedRounds::Stay => {
                self.past_through_holes(k, b, distance, tol, e)
            }
            r => r,
        }
    }

    /// Steps 1 to 6 for the moved `faces` by `distance`, no round picked.
    ///
    /// # Errors
    ///
    /// Those of [`Self::follow_with_picked`].
    fn move_past_plain_holes(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<()> {
        // (not in the fork, #24675) with a plain hole opening on a moved plane, a move that
        // refuses is made again from the body as it was, the holes filled first and drilled
        // again after (`holes`); that failing too, the first refusal stands. (Not with a
        // picked round, solidcraft#23043: the move without holes knows no picked rounds.)
        if !Self::plain_holes(k, b, faces, tol)?.is_empty() {
            let kept = crate::boolean::merge::p3::copy_brep(k, b, None, None, true, true)?;
            let blends = self.collect(k, b, faces, tol)?;
            let how = Move::By { distance, tol };
            self.refuse_cut_rounds(k, b, faces, &blends, how, tol)?;
            let first = match self.follow_or_carry_on(k, b, blends, faces, how) {
                Ok(()) => return Ok(()),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => e,
            };
            let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
            crate::topology::brep::p10::remove_all_topology(k, b)?;
            b.refresh_cached_topology();
            crate::boolean::merge::p3::combine_brep(k, b, &kept, None, None, true)?;
            b.refresh_cached_topology();
            self.refusal = OffsetFacesRefusal::None;
            self.reason.clear();
            return match self.move_without_holes(k, b, distance, tol) {
                Ok(()) => Ok(()),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => {
                    self.refusal = refusal;
                    self.reason = reason;
                    self.followed = followed;
                    Err(first)
                }
            };
        }

        // 1. The blends that follow.
        let how = Move::By { distance, tol };
        self.follow_with_picked(k, b, faces, Vec::new(), how, tol)
    }

    /// Steps 1 to 6 for the moved `faces` and the `picked` rounds
    /// ([`Self::picked_rounds`]): the blends that follow the faces, and the picked rounds at
    /// their new radii (a picked round beside a moved face follows it too, at its new
    /// radius) with the rounds at their ends ([`Self::with_rounds_at_their_ends`]), taken off
    /// and put back about the move `how`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::collect`], [`Self::with_rounds_at_their_ends`] and [`Self::follow`].
    fn follow_with_picked(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        picked: Vec<Followed>,
        how: Move<'_>,
        tol: f64,
    ) -> Result<()> {
        let mut blends = self.collect(k, b, faces, tol)?;
        self.refuse_cut_rounds(k, b, faces, &blends, how, tol)?;
        blends.retain(|x| !picked.iter().any(|p| p.blend == x.blend));
        let first_picked = blends.len();
        blends.extend(picked);
        self.with_rounds_at_their_ends(k, b, &mut blends, first_picked, faces, tol, &[])?;
        self.followed = blends.len();
        if blends.is_empty() {
            return self.follow_or_carry_on(k, b, blends, faces, how);
        }
        // (not in the fork) a move whose sharp edges cut into the rounds behind them (a bend's
        // outside round, the wall thinner than its inside round's corner reaches) is made
        // again with those rounds off too; that failing too, the first refusal stands
        let again = blends.clone();
        let first = match b.with_rollback(|b| self.follow(k, b, blends, how), Result::is_ok) {
            Err(e) if loops_crossed(&e) && !e.is_unported_or_cancelled() => e,
            // (with the corners left where they are, a cut blend is refused at once: taken off with
            // a boss's foot round it would build, and the plate's corner stay behind)
            Err(e)
                if (self.refusal == OffsetFacesRefusal::NotExact
                    || (self.trimmed != TrimmedRounds::Stay
                        && (self.hung_over
                            || self.refusal == OffsetFacesRefusal::Unsupported)))
                    && !e.is_unported_or_cancelled() =>
            {
                return self.follow_with_rounds_over_ends(k, b, again, faces, how, tol, e);
            }
            r => return r,
        };
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        let second = match Self::rounds_behind(k, b, &again, faces, tol) {
            Ok(behind) if behind.is_empty() => {
                return self.stand_by(first, refusal, reason, followed)
            }
            Ok(behind) => {
                // a bend's outside round goes back last: the one behind, or, with an inside
                // round behind, the one that follows (a sheet bent up at one end and down at the
                // other has both)
                let inside_behind = behind.iter().any(|x| !x.1);
                let mut rounds = Vec::new();
                for round in again {
                    let outside = inside_behind && Self::on_convex_edge(k, b, &round, tol)?;
                    rounds.push((round, outside));
                }
                rounds.extend(behind);
                let (last, first): (Vec<_>, Vec<_>) = rounds.into_iter().partition(|x| x.1);
                self.behind_from = Some(first.len());
                let all: Vec<Followed> = first.into_iter().chain(last).map(|x| x.0).collect();
                self.followed = all.len();
                let r = self.follow(k, b, all, how);
                self.behind_from = None;
                r
            }
            Err(e) => Err(e),
        };
        match second {
            Err(e) if !e.is_unported_or_cancelled() => {
                self.stand_by(first, refusal, reason, followed)
            }
            r => r,
        }
    }

    /// (not in the fork) [`Self::follow`], where no blend follows the moved `faces`, for chamfers
    /// that end on them ([`chamfers_ending_on`]). Taken off and put back, each comes out as one made
    /// on the moved body. A move that would leave one short is made so first; where that fails it is
    /// made with them left on, their surfaces carried on, and what that gives stands. A move that
    /// trims them all is made with them left on first; where that is refused they are taken off, and
    /// that failing too, the first refusal stands. A body made with them taken off has failed as well
    /// where it has a flat face no face was on before ([`Self::follow_on_known_planes`]).
    ///
    /// # Errors
    ///
    /// Those of [`Self::follow`] and [`chamfers_ending_on`].
    fn follow_or_carry_on(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        blends: Vec<Followed>,
        faces: &[FaceId],
        how: Move<'_>,
    ) -> Result<()> {
        let (chamfers, left_short) = match how {
            Move::By { distance, tol } if blends.is_empty() => {
                chamfers_ending_on(k, b, faces, distance, tol)?
            }
            _ => (Vec::new(), false),
        };
        if chamfers.is_empty() {
            return self.follow(k, b, blends, how);
        }
        let own = self.followed;
        let (first, second) = if left_short {
            (chamfers, blends)
        } else {
            (blends, chamfers)
        };
        let distance = match how {
            Move::By { distance, .. } => distance,
            _ => 0.0,
        };
        let known = planes_after(k, b, faces, distance)?;
        self.followed = own + first.len();
        let made = b.with_rollback(
            |b| self.follow_on_known_planes(k, b, first, how, left_short.then_some(&known)),
            Result::is_ok,
        );
        let refused = match made {
            Err(e) if !e.is_unported_or_cancelled() => e,
            r => return r,
        };
        let (refusal, reason) = (self.refusal, self.reason.clone());
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.followed = own + second.len();
        let made = b.with_rollback(
            |b| self.follow_on_known_planes(k, b, second, how, (!left_short).then_some(&known)),
            Result::is_ok,
        );
        match made {
            Err(e) if !left_short && !e.is_unported_or_cancelled() => {
                self.stand_by(refused, refusal, reason, own)
            }
            r => r,
        }
    }

    /// (not in the fork) [`Self::follow`], refused where a flat face of the result lies on none of the
    /// planes `known` ([`planes_after`]; not asked with `None`). A move whose slope's edge passes a
    /// whole hole can leave a fin of the old slope standing beside the hole, between two upright
    /// walls that were no faces of the body (#43401).
    ///
    /// # Errors
    ///
    /// Those of [`Self::follow`] and [`planes_after`], and the refusal.
    fn follow_on_known_planes(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        blends: Vec<Followed>,
        how: Move<'_>,
        known: Option<&Vec<[crate::math::Vec3; 2]>>,
    ) -> Result<()> {
        self.follow(k, b, blends, how)?;
        let Some(known) = known else {
            return Ok(());
        };
        let near = crate::geom::tol::ZONE_TOL_3D.max(b.tolerance());
        for [at, normal] in planes_after(k, b, &[], 0.0)? {
            let on = |&[p, n]: &[crate::math::Vec3; 2]| {
                n.dot(normal) > 0.0
                    && n.cross(normal).length() <= 1.0e-9
                    && n.dot(at - p).abs() <= near
            };
            if !known.iter().any(on) {
                return Err(self.refuse(
                    OffsetFacesRefusal::NotPutBack,
                    "the move leaves a wall standing beside a hole the moved face passes",
                    None,
                ));
            }
        }
        Ok(())
    }

    /// (not in the fork, tangency-labs/solidcraft#39443) The move `how` refused with `first`, as a
    /// blend of `blends` could not come off for a face beside it, made again with the
    /// rounds across the blends' ends off too: the foot round of a boss that runs over a plate's
    /// rounded corner. Those go back last, once the blends are on again, as they were made. So does
    /// a chamfer round its foot ([`foot_chamfer`], tangency-labs/solidcraft#41009). That failing
    /// too, or neither there, the first refusal stands.
    ///
    /// # Errors
    ///
    /// `first`; an unported call or a cancellation.
    #[allow(clippy::too_many_arguments)] // [`Self::follow_with_picked`]'s
    fn follow_with_rounds_over_ends(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        mut blends: Vec<Followed>,
        faces: &[FaceId],
        how: Move<'_>,
        tol: f64,
        first: SolidError,
    ) -> Result<()> {
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        // (tangency-labs/solidcraft#41440) a corner that a hole cuts through is none of `blends`: with
        // the boss's foot off, the side would move and leave it behind
        if split_rounds::any_split_round(k, b, faces, tol)? {
            return self.stand_by(first, refusal, reason, followed);
        }
        let own = blends.len();
        let over: Vec<FaceId> = blends.iter().filter_map(|x| x.blend).collect();
        let second = match self.with_rounds_at_their_ends(k, b, &mut blends, 0, faces, tol, &over) {
            Ok(()) if blends.len() == own => {
                return self.stand_by(first, refusal, reason, followed);
            }
            Ok(()) => {
                self.foot_at_end = true;
                self.behind_from = Some(own);
                self.followed = blends.len();
                for rb in blends.iter_mut().skip(own) {
                    if let Some(f) = rb.blend {
                        rb.at = edges_middle(k, b, f).ok();
                    }
                }
                let r = self.follow(k, b, blends, how);
                self.behind_from = None;
                r
            }
            Err(e) => Err(e),
        };
        match second {
            Err(e) if !e.is_unported_or_cancelled() => {
                self.stand_by(first, refusal, reason, followed)
            }
            r => r,
        }
    }

    /// The failure `first` of a move made again and refused again, with the refusal, the
    /// reason and the count of blends it had.
    fn stand_by(
        &mut self,
        first: SolidError,
        refusal: OffsetFacesRefusal,
        reason: String,
        followed: usize,
    ) -> Result<()> {
        self.refusal = refusal;
        self.reason = reason;
        self.followed = followed;
        Err(first)
    }

    /// Whether the blend `round`, still on the body, is on a convex edge; not where it cannot be
    /// read.
    ///
    /// # Errors
    ///
    /// Those of the topology's queries; an unported call or a cancellation.
    fn on_convex_edge(k: &Kernel, b: &mut Brep, round: &Followed, tol: f64) -> Result<bool> {
        let Some(face) = round.blend else {
            return Ok(false);
        };
        let options = IdentifyFilletOptions {
            tol_3d: tol,
            tangency_tol_deg: TANGENCY_TOL_DEG,
            require_tangent: true,
            require_manifold: true,
            want_min_max_radii: false,
        };
        let found = match identify_round(k, b, face, &options) {
            Ok(id) if id.is_fillet => Self::recognised(k, b, face, &id, tol, &[]),
            Ok(_) => return Ok(false),
            Err(e) => Err(e),
        };
        match found {
            Ok(Recognised::Blend(_, bulge)) => bulges_out(b, face, bulge),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Ok(_) | Err(_) => Ok(false),
        }
    }

    /// Not in the fork: the rounds behind the blends `blends`, across the wall from them: each
    /// ends on every face a blend of `blends` ends on (a bend's two sides), rolls on neither
    /// face that blend rolls on, and is a clean round of constant radius that can be taken off
    /// and put back ([`Self::recognised`]). A round that cannot is left where it is, as is one
    /// of `moved`. With each, whether it is on a convex edge.
    ///
    /// # Errors
    ///
    /// Those of the topology's queries; an unported call or a cancellation.
    fn rounds_behind(
        k: &Kernel,
        b: &mut Brep,
        blends: &[Followed],
        moved: &[FaceId],
        tol: f64,
    ) -> Result<Vec<(Followed, bool)>> {
        let mut behind: Vec<(Followed, bool)> = Vec::new();
        for blend in blends {
            let Some(face) = blend.blend else {
                continue;
            };
            let (mut rolls_on, mut ends) = (Vec::new(), Vec::new());
            for e in face_edges(b, face)? {
                let Some(across) = face_across(b, e, face)? else {
                    continue;
                };
                if blend.rails.contains(&Some(e)) || blend.rail_pieces.contains(&e) {
                    rolls_on.push(across);
                } else {
                    ends.push(across);
                }
            }
            let Some(&end) = ends.first() else {
                continue;
            };
            for other in neighbours(b, end)? {
                if other == face
                    || moved.contains(&other)
                    || rolls_on.contains(&other)
                    || blends.iter().any(|x| x.blend == Some(other))
                    || behind.iter().any(|x| x.0.blend == Some(other))
                {
                    continue;
                }
                let beside = neighbours(b, other)?;
                if !ends.iter().all(|f| beside.contains(f))
                    || rolls_on.iter().any(|f| beside.contains(f))
                {
                    continue;
                }
                let options = IdentifyFilletOptions {
                    tol_3d: tol,
                    tangency_tol_deg: TANGENCY_TOL_DEG,
                    require_tangent: true,
                    require_manifold: true,
                    want_min_max_radii: false,
                };
                let found = match identify_round(k, b, other, &options) {
                    Ok(id) if id.is_fillet => Self::recognised(k, b, other, &id, tol, &[]),
                    Ok(_) => continue,
                    Err(e) => Err(e),
                };
                match found {
                    Ok(Recognised::Blend(round, bulge))
                        if round.solver == FilletSolverType::ConstRadius =>
                    {
                        let convex = bulges_out(b, other, bulge)?;
                        behind.push((*round, convex));
                    }
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Ok(_) | Err(_) => {}
                }
            }
        }
        Ok(behind)
    }

    /// Not in the fork (solidcraft#23043): the picked `faces` that are clean rounds, each as
    /// a blend to take off and put back at a new radius, and the other picked faces, which
    /// move as they did before rounds were recognised.
    ///
    /// A clean round is a face `IdentifyFillet` finds a fillet of circular section and
    /// constant radius `r` between two faces that meet at an angle, that can be taken off and
    /// put back ([`Self::recognised`]). Moved by `distance` along its outward normals, it goes
    /// back at the radius `r − distance` where those normals point away from the section's
    /// centre (a round on a convex edge) and `r + distance` where they point at it (a fillet
    /// in a concave one): the face moves the way it is dragged. Its middle, on the bisector of
    /// the edge, moves `(1 / sin(α/2) − 1) distance` along its outward normal where the two
    /// faces meet at the angle `α` on its side (`0.414 distance` at a right angle), the way the
    /// plain offset moves it, and moving it out never takes material off. The round put back
    /// is tangent to the two faces again, which the offset surface on the old axis is not: it
    /// stops short of them on one side and passes through them on the other.
    ///
    /// Every other picked face is moved as a face, as it was before: a face `IdentifyFillet`
    /// finds no fillet or cannot read, a half round between parallel faces, a blend of
    /// constant chord, and one that cannot be taken off and put back (rails in pieces, a
    /// section that is no circle or of higher continuity, a variable radius, too small to put
    /// back, or one [`Self::recognised`] cannot read). Only a face proven a clean round takes
    /// the round's path. A clean round picked with both faces it rolls on (an outside Shell
    /// moves every wall) moves as a face too: the three offsets are tangent again, the round's
    /// on its own axis. Where that move is refused, it is put back at its new radius after all
    /// ([`Self::offset_faces_or_put_rounds_back`]): the ball's centre stays where it is, so that
    /// radius is `r + distance` on a convex edge and `r − distance` in a concave one.
    ///
    /// # Errors
    ///
    /// [`OffsetFailure::Collapses`] for a clean round whose new radius is not above zero,
    /// naming the face, the distance and its radius, which the distance reaches;
    /// [`OffsetFailure::FaceHasNoOuterFaceuse`] for a round with no outer face use; `SM_ERR`
    /// with [`OffsetFacesRefusal::Unsupported`] for a new radius too small to put back.
    fn picked_rounds(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<(Vec<Followed>, Vec<FaceId>)> {
        let mut rounds = Vec::new();
        let mut others = Vec::new();
        let mut put_back = false;
        for &f in faces {
            // (a face IdentifyFillet or `recognised` cannot read is not proven a round: it
            // moves, and the move reports what it meets)
            let options = IdentifyFilletOptions {
                tol_3d: tol,
                tangency_tol_deg: TANGENCY_TOL_DEG,
                require_tangent: true,
                require_manifold: true,
                want_min_max_radii: false,
            };
            let recognised = match identify_fillet(k, b, f, &options) {
                Ok(id) if id.is_fillet => Self::recognised(k, b, f, &id, tol, &[]).ok(),
                // (put back, a round whose surface runs on past its contact lines counts too; a
                // face that is none keeps its surface whole)
                Ok(_) if self.put_back => {
                    let found = b.with_rollback(
                        |b| {
                            trimmed_round(k, b, f, &options)?
                                .map(|id| Self::recognised(k, b, f, &id, tol, &[]))
                                .transpose()
                        },
                        |r| matches!(r, Ok(Some(Recognised::Blend(..)))),
                    );
                    match found {
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        found => found.ok().flatten(),
                    }
                }
                Ok(_) | Err(_) => None,
            };
            let Some(Recognised::Blend(mut round, bulge)) = recognised else {
                others.push(f);
                continue;
            };
            if round.solver != FilletSolverType::ConstRadius {
                others.push(f);
                continue;
            }
            // a round picked with both faces it rolls on (an outside Shell moves every wall)
            // moves as a face: the offsets of two faces and of a round tangent to both are
            // tangent again, the round's offset on its own axis at the radius r ± d
            let mut rolls_on = Vec::with_capacity(2);
            for rail in round.rails.iter().flatten() {
                rolls_on.push(face_across(b, *rail, f)?);
            }
            // (with the features standing on them off, only the rounds are asked again, and the
            // faces they roll on are marked)
            let between_moved = rolls_on.iter().all(|s| {
                s.is_some_and(|s| {
                    faces.contains(&s)
                        || (self.put_back
                            && FollowedBlendMark::has(b, Some(EntityRef::Face(s)), MARK_MOVED))
                })
            });
            if between_moved && !self.put_back {
                others.push(f);
                continue;
            }
            // the surface's normal is the face's outward one on the face use it runs with
            let outer = crate::topology::face::p2::outer_faceuse(b, f)?.ok_or_else(|| {
                Failure::new(OP, OffsetFailure::FaceHasNoOuterFaceuse { face: f })
                    .with_status(SM_ERR_INVALID_INPUT)
                    .into_error()
            })?;
            let with_surface = b.faceuse(outer)?.orientation == OrientType::Same;
            let away = (bulge > 0.0) == with_surface;
            // (between two moved faces the ball's centre stays, so the radius takes the move with
            // the other sign than where the round alone is dragged)
            let radius = if away == between_moved {
                round.size + distance
            } else {
                round.size - distance
            };
            let positive = radius > 0.0;
            if !positive {
                return Err(failed(OffsetFailure::Collapses {
                    face: f,
                    distance,
                    radius: round.size,
                }));
            }
            if !is_radius_supported(radius, tol) {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a picked round's new radius is too small for SMLib to put back",
                    None,
                ));
            }
            round.size = radius;
            put_back |= between_moved;
            rounds.push(*round);
        }
        if self.put_back && !put_back {
            return Err(self.refuse(
                OffsetFacesRefusal::Unsupported,
                "no picked round rolls on two picked faces",
                None,
            ));
        }
        Ok((rounds, others))
    }

    /// Not in the fork (solidcraft#23043): the rounds that meet a picked round at its ends,
    /// and those that meet them, added to `blends` (the picked rounds are `blends[from..]`)
    /// at the sizes they have. A round whose end is a mitre with another round cannot come
    /// off alone: the two come off together, as a group ([`Self::take_off`]), and go back
    /// together, the picked one at its new radius and the others as they were. A face
    /// across an end is such a round where `IdentifyFillet` finds it a fillet with that
    /// edge no rail of its own, and it is no face of `moved`. Its contact lines may be cut by the
    /// rounds `over` ([`rail_over`]); with those, a chamfer round a boss's foot is taken as well
    /// ([`foot_chamfer`]).
    ///
    /// # Errors
    ///
    /// Those of `IdentifyFillet` and of [`Self::recognised`].
    #[allow(clippy::too_many_arguments)] // [`Self::follow_with_picked`]'s
    fn with_rounds_at_their_ends(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        blends: &mut Vec<Followed>,
        from: usize,
        moved: &[FaceId],
        tol: f64,
        over: &[FaceId],
    ) -> Result<()> {
        let mut next = from;
        while let Some(round) = blends.get(next) {
            next = next.saturating_add(1);
            let Some(face) = round.blend else {
                continue;
            };
            let rails: Vec<EdgeId> = round
                .rails
                .iter()
                .flatten()
                .chain(&round.rail_pieces)
                .copied()
                .collect();
            for e in face_edges(b, face)? {
                if rails.contains(&e) {
                    continue;
                }
                let Some(across) = face_across(b, e, face)? else {
                    continue;
                };
                if moved.contains(&across) || blends.iter().any(|x| x.blend == Some(across)) {
                    continue;
                }
                let options = IdentifyFilletOptions {
                    tol_3d: tol,
                    tangency_tol_deg: TANGENCY_TOL_DEG,
                    require_tangent: true,
                    require_manifold: true,
                    want_min_max_radii: false,
                };
                let mut id = identify_fillet(k, b, across, &options)?;
                if !id.is_fillet && self.trimmed != TrimmedRounds::Stay {
                    if let Some(found) = trimmed_round(k, b, across, &options)? {
                        self.trimmed = TrimmedRounds::Met;
                        id = found;
                    }
                }
                if !id.is_fillet && !over.is_empty() {
                    if let Some(chamfer) = foot_chamfer(k, b, across, over, tol)? {
                        blends.push(chamfer);
                        continue;
                    }
                }
                if !id.is_fillet || id.rail_edges_min.contains(&e) || id.rail_edges_max.contains(&e)
                {
                    continue;
                }
                match Self::recognised(k, b, across, &id, tol, over)? {
                    Recognised::Blend(followed, _) => blends.push(*followed),
                    Recognised::NoEdge | Recognised::EndOfLink(_) => {}
                    Recognised::Unsupported(why) => {
                        return Err(self.refuse(OffsetFacesRefusal::Unsupported, why, None));
                    }
                }
            }
        }
        Ok(())
    }

    /// Steps 2 to 6 for the blends `blends` that follow the faces marked [`MARK_MOVED`],
    /// step 4 the move `how`; every mark removed at the end ([`Self::follow_once`]).
    ///
    /// (not in the fork, tangency-labs/solidcraft#36575) A move refused after the plain join of
    /// the faces extended over the mitred blends is made again from the body as it was with the
    /// wider join ([`Self::take_off`]); that failing too, the first refusal stands.
    fn follow(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        blends: Vec<Followed>,
        how: Move<'_>,
    ) -> Result<()> {
        self.join_splits = false;
        self.joined_plainly = false;
        let again = blends.clone();
        let first = match b.with_rollback(|b| self.follow_once(k, b, blends, how), Result::is_ok) {
            Err(e) if self.joined_plainly && !e.is_unported_or_cancelled() => e,
            r => return r,
        };
        let (refusal, reason) = (self.refusal, self.reason.clone());
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        self.join_splits = true;
        let second = self.follow_once(k, b, again, how);
        self.join_splits = false;
        match second {
            Err(e) if !e.is_unported_or_cancelled() => {
                self.refusal = refusal;
                self.reason = reason;
                Err(first)
            }
            r => r,
        }
    }

    /// One pass of [`Self::follow`].
    fn follow_once(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        mut blends: Vec<Followed>,
        how: Move<'_>,
    ) -> Result<()> {
        let hanging = if blends.is_empty() {
            0
        } else {
            hanging_feet(k, b)?
        };
        // 2. What each stands for, kept, and marks on the faces around it.
        self.keep_and_mark(b, &mut blends)?;
        let on_cylinders =
            self.beside_grown == BesideGrown::Cylinder || self.cut_rounds == CutRounds::Refused;
        let mut curved = if on_cylinders {
            curved_faces(b)?
        } else {
            Vec::new()
        };
        let with = crate::topology::brep::p1::faces(b, None)?.len();
        // 3. Each taken off, its faces met at the sharp edge.
        self.take_off(k, b, &mut blends)?;
        if on_cylinders {
            curved.extend(curved_faces(b)?);
        }
        let taken = with.saturating_sub(crate::topology::brep::p1::faces(b, None)?.len());
        let ends = if self.cut_rounds == CutRounds::Refused {
            Some(sharp_ends(b, blends.len())?)
        } else {
            None
        };
        // 4. The faces moved.
        match how {
            Move::By { distance, tol } => self.move_faces(k, b, distance, tol)?,
            Move::Onto(surfaces) => Self::move_marked_onto(k, b, surfaces)?,
            Move::Nowhere => {}
        }
        // (not in the fork, tangency-labs/solidcraft#34093) A cylinder the move grew as a spline
        // is a cylinder again before the rounds go back on: a blend put back against the spline is
        // refused where one on the cylinder is made. Transform Face, and Offset Face made again
        // ([`Self::offset_faces_on_cylinders`]); any other move puts them back as it always has.
        if on_cylinders {
            local_operation::keep_analytic(k, b, &curved)?;
        }
        if blends.is_empty() {
            return FollowedBlendMark::remove_from_topology(b);
        }
        if let Some(ends) = ends {
            if cut_in_sharp(&ends, &sharp_ends(b, blends.len())?) {
                return Err(self.refuse(
                    OffsetFacesRefusal::NoRoom,
                    "another part of the body would cut a blend that follows the moved face",
                    None,
                ));
            }
        }
        // 5. The sharp edges blended again, all in one call.
        let put_back = self.reblend(k, b, &blends);
        if put_back.is_err() && !on_cylinders {
            self.beside_grown = BesideGrown::SplineRefused;
        }
        put_back?;
        self.refuse_past_carried_ends(b, &blends)?;
        if hanging_feet(k, b)? > hanging {
            self.hung_over = true;
            return Err(self.refuse(
                OffsetFacesRefusal::NotPutBack,
                "the round or chamfer round a boss's foot would be left hanging over the edge of the moved face or of a round that follows it",
                None,
            ));
        }
        // more new faces than came off are walls where a blend now stops short: a notch whose
        // floor the move brought within the blend's height is left with a square strip under it
        // (a wall the blends only split keeps its mark on both pieces)
        let new = crate::topology::brep::p1::faces(b, None)?
            .into_iter()
            .filter(|&f| !FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_BEFORE))
            .count();
        if self.cut_rounds == CutRounds::Refused && new > taken {
            return Err(self.refuse(
                OffsetFacesRefusal::NotPutBack,
                "a blend that follows the moved face would stop short at a cut it now reaches below",
                None,
            ));
        }
        // 6. The new blend faces stand for the blends they replace.
        Self::restore(k, b, &blends)?;
        FollowedBlendMark::remove_from_topology(b)
    }
}

/// Not in the fork (tangency-labs/solidcraft#34093): for each of the `count` followed blends, the
/// marks of the faces round each end of the sharp edges it became ([`MARK_SHARP`]).
///
/// # Errors
///
/// Those of the topology queries.
fn sharp_ends(b: &Brep, count: usize) -> Result<Vec<Vec<BTreeSet<i64>>>> {
    let mut ends = vec![Vec::new(); count];
    for e in crate::topology::brep::p1::edges(b, None)? {
        let Some((_, mark)) = FollowedBlendMark::on(b, EntityRef::Edge(e)) else {
            continue;
        };
        for (ii, at) in ends.iter_mut().enumerate() {
            if !mark
                .codes
                .contains(&(code_term(ii) * MARK_STRIDE + MARK_SHARP))
            {
                continue;
            }
            let (s, t) = edge::start_end_vertices(b, e)?;
            for v in [s, t].into_iter().flatten() {
                let mut round = BTreeSet::new();
                for beside in vertex::edges(b, v, None)? {
                    for f in edge::faces(b, beside, None)? {
                        if let Some((_, m)) = FollowedBlendMark::on(b, EntityRef::Face(f)) {
                            round.extend(m.codes.iter().copied());
                        }
                    }
                }
                at.push(round);
            }
        }
    }
    Ok(ends)
}

/// The cylinders, cones, spheres and tori `b`'s faces lie on ([`local_operation::curved_supports`]).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn curved_faces(b: &Brep) -> Result<Vec<AnalyticSupport>> {
    Ok(local_operation::curved_supports(
        crate::topology::brep::p1::faces(b, None)?
            .into_iter()
            .filter_map(|f| b.face(f).ok()?.surface.as_ref()),
    ))
}

/// The surfaces of `b`'s faces that are cylinders (a cone of no angle included).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn cylinders(b: &Brep) -> Result<Vec<Surface>> {
    Ok(crate::topology::brep::p1::faces(b, None)?
        .into_iter()
        .filter_map(|f| b.face(f).ok()?.surface.as_ref())
        .filter(|s| cylinder_of(s).is_some())
        .cloned()
        .collect())
}

/// The origin, unit axis and radius of the cylinder `s`; `None` for another surface.
fn cylinder_of(s: &Surface) -> Option<(crate::math::Vec3, crate::math::Vec3, f64)> {
    let (placement, radius) = match AnalyticSupport::of(s)? {
        AnalyticSupport::Cone {
            placement,
            base_radius,
            semi_angle_deg: 0.0,
        } => (placement, base_radius),
        AnalyticSupport::Cylinder { placement, radius } => (placement, radius),
        _ => return None,
    };
    let axis = placement.z_axis().unitize().ok()?;
    Some((placement.origin(), axis, radius))
}

/// Not in the fork (tangency-labs/solidcraft#33987): each face of `b` on one of the cylinders
/// `rounds` over a wider arc than the face reaches gets `round` itself, continued along its axis
/// as far as the face goes ([`on_its_arc`]). A cylinder whose round comes off beside it is joined
/// again a little further round (#36806), and is left so wide: past the flat faces it is tangent
/// to, where the next move of the same face could not take the round off again. The face's
/// points do not move.
///
/// # Errors
///
/// Those of the face queries; an unported or cancelled continuation or trim.
fn back_on_their_arcs(k: &mut Kernel, b: &mut Brep, rounds: &[Surface]) -> Result<()> {
    // the narrowest first: of two arcs of one cylinder that hold a face, the other face's is wider
    let mut narrowest = Vec::new();
    for round in rounds {
        let Some((origin, axis, _)) = cylinder_of(round) else {
            continue;
        };
        let dom = round.natural_uv_domain_with_nurb(k)?;
        let read = |at| -> Result<crate::math::Vec3> {
            let p = round.evaluate_point(k, at)? - origin;
            (p - axis * p.dot(axis)).unitize()
        };
        let reach = read(dom.evaluate(0.5, 0.5))?.dot(read(dom.min())?);
        narrowest.push((reach, round));
    }
    narrowest.sort_by(|a, b| b.0.total_cmp(&a.0));
    for f in crate::topology::brep::p1::faces(b, None)? {
        for &(_, round) in &narrowest {
            match b.with_rollback(|b| on_its_arc(k, b, f, round), |r| matches!(r, Ok(true))) {
                Ok(true) => break,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(false) | Err(_) => {}
            }
        }
    }
    Ok(())
}

/// [`back_on_their_arcs`] for one face and one cylinder. `Ok(false)`, the face then to be put
/// back by the caller, where the face is on another cylinder or no wider than `round`, where
/// `round`'s arc does not hold it, or where a trim does not come out on it.
///
/// # Errors
///
/// Those of the face queries, the continuation and the trims.
fn on_its_arc(k: &mut Kernel, b: &mut Brep, f: FaceId, round: &Surface) -> Result<bool> {
    use crate::surface::side::BoxSide;
    let tol = b.tolerance();
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(false);
    };
    let (Some((oa, xa, ra)), Some((origin, axis, radius))) =
        (cylinder_of(&surface), cylinder_of(round))
    else {
        return Ok(false);
    };
    let apart = oa - origin;
    if (ra - radius).abs() > tol
        || xa.cross(axis).length() > 1e-9
        || (apart - axis * apart.dot(axis)).length() > tol
    {
        return Ok(false);
    }
    let Some(trims) = crate::topology::face::p1::certified_uv_trim_domain(k, b, f)? else {
        return Ok(false);
    };
    // where a corner of a box lies: along the axis, and round it
    let read = |s: &Surface, at| -> Result<(f64, crate::math::Vec3)> {
        let p = s.evaluate_point(k, at)? - origin;
        let h = p.dot(axis);
        Ok((h, (p - axis * h).unitize()?))
    };
    let own = surface.natural_uv_domain_with_nurb(k)?;
    let arc = round.natural_uv_domain_with_nurb(k)?;
    let (_, middle) = read(round, arc.evaluate(0.5, 0.5))?;
    let (_, end) = read(round, arc.min())?;
    // (the cosine falls all the way from the arc's middle to half a turn from it)
    let reach = middle.dot(end);
    let (one, a) = read(&surface, trims.min())?;
    let (other, z) = read(&surface, trims.max())?;
    let (_, mid) = read(&surface, trims.evaluate(0.5, 0.5))?;
    if [a, mid, z].iter().any(|d| d.dot(middle) < reach - 1e-9) {
        return Ok(false);
    }
    // (and the face's whole arc no longer than the cylinder's: it could else have its ends and its
    // middle on the cylinder's arc, and reach across the gap between that one's ends)
    let angle = |d: crate::math::Vec3, e: crate::math::Vec3| det::acos(d.dot(e).clamp(-1.0, 1.0));
    if angle(a, mid) + angle(mid, z) > 2.0 * angle(middle, end) + 1e-9 {
        return Ok(false);
    }
    // the two facing the same way from the axis: the face keeps its own sense
    let outward = |s: &Surface, at| -> Result<bool> {
        let (_, out) = read(s, at)?;
        Ok(s.evaluate_normal(k, at, Side::Left, Side::Left)?.dot(out) > 0.0)
    };
    if outward(&surface, trims.evaluate(0.5, 0.5))? != outward(round, arc.evaluate(0.5, 0.5))? {
        return Ok(false);
    }
    let (_, from) = read(&surface, own.min())?;
    let (_, to) = read(&surface, own.max())?;
    if from.dot(middle) >= reach - 1e-9 && to.dot(middle) >= reach - 1e-9 {
        return Ok(false);
    }
    let mut grown = round.clone();
    for side in BoxSide::ALL {
        if crate::surface::extend::round_the_axis(round, side) != Some(false) {
            continue;
        }
        let dom = grown.natural_uv_domain_with_nurb(k)?;
        let c = dom.evaluate(0.5, 0.5);
        let at = |u, v| crate::math::Point2::new(u, v);
        let here = match side {
            BoxSide::UMin => at(dom.min().x, c.y),
            BoxSide::UMax => at(dom.max().x, c.y),
            BoxSide::VMin => at(c.x, dom.min().y),
            BoxSide::VMax => at(c.x, dom.max().y),
        };
        let (h, _) = read(&grown, here)?;
        let (centre, _) = read(&grown, c)?;
        let past = if h < centre {
            h - one.min(other)
        } else {
            one.max(other) - h
        };
        if past > 0.0 {
            grown = grown.continued(k, &dom, side, past)?;
        }
    }
    put_on(k, b, f, &surface, grown)
}

/// `surface` put on face `f` in place of `old`, `f`'s trims made on it and its box set to
/// theirs. `Ok(false)` where a trim does not come out within the tolerances the body has.
///
/// # Errors
///
/// Those of the face queries and of the trims.
fn put_on(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    old: &Surface,
    mut surface: Surface,
) -> Result<bool> {
    // the face's own identity, as the B-rep names it: a grown surface may carry none
    let entity = EntityRef::Face(f);
    surface.set_owner(Some(old.owner().unwrap_or_else(|| {
        crate::topology::owner_identity_of(
            b.naming(),
            b.geometry_owner_keys().get(&entity).copied(),
            entity,
        )
    })));
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    b.face_mut(f)?.surface = Some(surface);
    b.sync_face_surface_tolerance(f)?;
    crate::topology::face::p2::set_uv_domain(b, f, &natural)?;
    crate::topology::trimming_tools::clear_uv_trim_curves(b, f)?;
    let before = tolerances(b)?;
    crate::topology::face::p3::create_uv_trim_curves(k, b, f, true, None)?;
    // the faces across `f`'s edges lost their trims of those edges with `f`'s
    retrim_faces_across(k, b, &[f], true)?;
    // a trim that meets its edges only within a tolerance grown to cover the gap is on the wrong
    // surface
    if tolerances(b)?
        .iter()
        .zip(&before)
        .any(|(now, was)| now > was)
    {
        return Ok(false);
    }
    let held = crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves(
        k, b, f, false, false, false,
    )?;
    crate::topology::face::p2::set_uv_domain(b, f, &held.domain)?;
    b.face_mut(f)?.rectangular_trim = crate::topology::face::p2::UNSURE;
    b.refresh_cached_topology();
    Ok(true)
}

/// Not in the fork (tangency-labs/solidcraft#34093): whether a sharp edge has an end `after` the
/// move that it had not `before` it ([`sharp_ends`]): another part of the body cuts it. That part
/// has grown into the sharp corner, which the blend, put back on the rest of the edge only,
/// leaves filled there.
fn cut_in_sharp(before: &[Vec<BTreeSet<i64>>], after: &[Vec<BTreeSet<i64>>]) -> bool {
    before
        .iter()
        .zip(after)
        .any(|(was, is)| is.iter().any(|end| !was.contains(end)))
}

// ---- features standing on a followed blend ----------------------------------------------

/// (not in the fork, #22810) What a feature standing on a followed blend needs to come off
/// and go back on: the plane of the face it stands on (with its outward normal).
#[derive(Clone, Copy)]
struct Standing {
    plane: consumed::Plane,
    /// The face it stands on, when that face stays where it is (#24990): the feature goes
    /// back on where it was. `None` for a moved face: its underside moves with the face.
    stays: Option<FaceId>,
}

/// (not in the fork) Which features [`OffsetFacesExecutive::standing_features`] looks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StandsOn {
    /// Those standing on a moved plane past the contact line of a round on it (#22810).
    Moved,
    /// Those standing on a plane that stays past the contact line of a round between it and
    /// a moved face (#24990).
    Stays,
}

/// Whether edge `e`'s vertices and middle lie on `p`, each to the B-rep's tolerance or its own
/// vertex's tolerance with the height's rounding ([`height`]).
fn edge_lies_on(k: &Kernel, b: &mut Brep, e: EdgeId, p: consumed::Plane, tol: f64) -> Result<bool> {
    let (s, t) = edge::start_end_vertices(b, e)?;
    for v in [s, t].into_iter().flatten() {
        let (h, allowed) = height(b, p, v)?;
        if h.is_nan() || h.abs() > allowed.max(tol) {
            return Ok(false);
        }
    }
    let Some(prim) = primary_edgeuse(b, e)? else {
        return Ok(false);
    };
    let middle = normalized_evaluate(k, b, prim, 0.5, false, false, true)?.point;
    let h = p.normal.dot(middle - p.origin);
    Ok(!h.is_nan() && h.abs() <= tol)
}

/// Whether every edge of face `f` lies on `p` ([`edge_lies_on`]).
fn lies_on(k: &Kernel, b: &mut Brep, f: FaceId, p: consumed::Plane, tol: f64) -> Result<bool> {
    for e in face_edges(b, f)? {
        if !edge_lies_on(k, b, e, p, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether face `f` is the underside of a feature standing on the plane `p` of a moved face:
/// a plane facing the other way (within [`TANGENCY_TOL_DEG`]) that lies on `p`
/// ([`lies_on`]), so the feature overhangs the blend there as it stands on the moved face.
fn is_underside(k: &Kernel, b: &mut Brep, f: FaceId, p: consumed::Plane, tol: f64) -> Result<bool> {
    let Some(q) = consumed::plane(b, f)? else {
        return Ok(false);
    };
    let limit = det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0));
    let cos = p.normal.dot(q.normal);
    // (a NaN cosine is no underside)
    if cos.is_nan() || cos >= -limit {
        return Ok(false);
    }
    lies_on(k, b, f, p, tol)
}

impl OffsetFacesExecutive {
    /// (not in the fork, #22810) The features standing on the followed blends of `faces`.
    /// With [`StandsOn::Moved`]: a boss or pad whose underside lies on a moved plane past the
    /// contact line of a round on it, so the round's contact line there runs between the round
    /// and that underside ([`is_underside`]) and not the moved face. With [`StandsOn::Stays`]
    /// (#24990): one whose underside lies on the plane of a face that stays, across a round
    /// from a moved face, past the round's contact line with that face (the face meeting the
    /// round at a tangent edge, the underside at a cusp). Each feature is the faces reached
    /// from such an underside without crossing the face it stands on (a moved face, for
    /// [`StandsOn::Moved`]) or the blend, with the plane it stands on.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for a feature that reaches the blend
    /// other than by its underside (it stands across the blend onto the face beyond, or on
    /// another blend), that meets the face it stands on at a tangent edge (a round at its
    /// foot), that reaches a moved face it does not stand on, or that holds every face but
    /// the faces it is bounded by; those of `IdentifyFillet` and the topology queries.
    #[allow(clippy::too_many_lines)] // one walk: blends, their contact lines, the features
    fn standing_features(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        tol: f64,
        on: StandsOn,
    ) -> Result<Vec<(Vec<FaceId>, Standing)>> {
        let mut features: Vec<(Vec<FaceId>, Standing)> = Vec::new();
        let mut seen: Vec<FaceId> = Vec::new();
        let all = crate::topology::brep::p1::faces(b, None)?;
        for &moved in faces {
            let moved_plane = consumed::plane(b, moved)?;
            if on == StandsOn::Moved && moved_plane.is_none() {
                continue;
            }
            for e in face_edges(b, moved)? {
                if !edge::is_manifold(b, e)?
                    || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?
                {
                    continue;
                }
                let Some(blend) = face_across(b, e, moved)? else {
                    continue;
                };
                if faces.contains(&blend) || seen.contains(&blend) {
                    continue;
                }
                seen.push(blend);
                let id = identify_fillet(
                    k,
                    b,
                    blend,
                    &IdentifyFilletOptions {
                        tol_3d: tol,
                        tangency_tol_deg: TANGENCY_TOL_DEG,
                        require_tangent: true,
                        require_manifold: true,
                        want_min_max_radii: false,
                    },
                )?;
                if !id.is_fillet {
                    continue;
                }
                if !(id.rail_edges_min.contains(&e) || id.rail_edges_max.contains(&e)) {
                    continue;
                }
                // the faces a feature may stand on, each with its plane: the moved plane, or
                // the planes that stay that the blend meets at a tangent edge
                let mut stands: Vec<(FaceId, consumed::Plane)> = Vec::new();
                match on {
                    StandsOn::Moved => {
                        if let Some(plane) = moved_plane {
                            stands.push((moved, plane));
                        }
                    }
                    StandsOn::Stays => {
                        for piece in face_edges(b, blend)? {
                            let Some(face) = face_across(b, piece, blend)? else {
                                continue;
                            };
                            if faces.contains(&face) || stands.iter().any(|(s, _)| *s == face) {
                                continue;
                            }
                            let Some(plane) = consumed::plane(b, face)? else {
                                continue;
                            };
                            if edge::is_tangent_edge(k, b, piece, TANGENCY_TOL_DEG, false)? {
                                stands.push((face, plane));
                            }
                        }
                    }
                }
                for (stand, plane) in stands {
                    // the blend's edges on the plane: its contact line there, in pieces
                    // where an underside meets it (as a rail, or as an end where the
                    // underside cuts the line apart)
                    for piece in face_edges(b, blend)? {
                        let Some(foot) = face_across(b, piece, blend)? else {
                            continue;
                        };
                        if foot == stand
                            || faces.contains(&foot)
                            || !edge_lies_on(k, b, piece, plane, tol)?
                            || features.iter().any(|(f, _)| f.contains(&foot))
                            || !is_underside(k, b, foot, plane, tol)?
                        {
                            continue;
                        }
                        // the feature: the faces reached from its underside, never crossing
                        // the face it stands on or the blend
                        let mut feature = vec![foot];
                        let mut at = 0;
                        while let Some(&f) = feature.get(at) {
                            for fe in face_edges(b, f)? {
                                let Some(across) = face_across(b, fe, f)? else {
                                    continue;
                                };
                                if across == blend {
                                    // the feature meets the blend only along its contact line
                                    if !edge_lies_on(k, b, fe, plane, tol)? {
                                        return Err(self.refuse(
                                            OffsetFacesRefusal::Unsupported,
                                            "a feature standing on a blend on a moved face reaches across the blend: it cannot be taken off and put back",
                                            None,
                                        ));
                                    }
                                    continue;
                                }
                                if on == StandsOn::Stays && across == stand {
                                    if edge::is_tangent_edge(k, b, fe, TANGENCY_TOL_DEG, false)? {
                                        return Err(self.refuse(
                                            OffsetFacesRefusal::Unsupported,
                                            "a feature standing on a blend on a moved face meets the face it stands on at a tangent edge: it cannot be taken off and put back",
                                            None,
                                        ));
                                    }
                                    continue;
                                }
                                if faces.contains(&across) {
                                    // (a moved face: the one it stands on for a moved plane)
                                    if on == StandsOn::Stays {
                                        return Err(self.refuse(
                                            OffsetFacesRefusal::Unsupported,
                                            "a feature standing on a blend beside a moved face reaches the moved face: it cannot be taken off and put back",
                                            None,
                                        ));
                                    }
                                    if edge::is_tangent_edge(k, b, fe, TANGENCY_TOL_DEG, false)? {
                                        return Err(self.refuse(
                                            OffsetFacesRefusal::Unsupported,
                                            "a feature standing on a blend on a moved face meets the moved face at a tangent edge: it cannot be taken off and put back",
                                            None,
                                        ));
                                    }
                                    continue;
                                }
                                if !feature.contains(&across) {
                                    feature.push(across);
                                }
                            }
                            at += 1;
                            // (the faces it is bounded by: the moved faces, the blend and, on
                            // a plane that stays, that face)
                            let bounds = faces
                                .len()
                                .saturating_add(1)
                                .saturating_add(usize::from(on == StandsOn::Stays));
                            if feature.len().saturating_add(bounds) >= all.len() {
                                return Err(self.refuse(
                                    OffsetFacesRefusal::Unsupported,
                                    "a feature standing on a blend on a moved face is no feature: it reaches every face of the body but the faces it is bounded by",
                                    None,
                                ));
                            }
                        }
                        let stays = (on == StandsOn::Stays).then_some(stand);
                        features.push((feature, Standing { plane, stays }));
                    }
                }
            }
        }
        Ok(features)
    }

    /// (not in the fork, #22810) [`Self::offset_faces`] or [`Self::move_onto`] (step 4 the
    /// move `how`) where features stand on the moved faces' blends
    /// ([`Self::standing_features`]): each feature taken off, its footprint capped with the
    /// plane it stands on on both sides ([`defeature_and_rebuild`]), the cap of the body run
    /// into the face it stands on ([`remove_patch_rims`]); the faces moved with their blends
    /// as without the features; and each feature joined back on, its underside moved with the
    /// face it stands on when that face moved, where it was when the face stays (#24990). That
    /// is the body as modelled with the blends before the features: a blend put back by the
    /// fillet with a feature standing in its band would have the feature's wall cut it, where
    /// the feature overhangs it. With `rounds`, the distance of [`Self::offset_faces`], the
    /// faces marked [`MARK_PICKED`] are the picked rounds (solidcraft#23043): found again
    /// once the features are off ([`Self::picked_rounds`]) and put back at their new radii
    /// with the blends that follow.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for a feature that does not come
    /// off, whose cap does not run into the face it stands on, whose underside does not move
    /// or that does not join back on, or for picked rounds no longer found rounds with the
    /// features off; the refusals and errors of the move.
    fn move_without_features(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        features: &[(Vec<FaceId>, Standing)],
        how: Move<'_>,
        rounds: Option<f64>,
        tol: f64,
    ) -> Result<()> {
        // the faces that stay with a feature on them, marked: taking a feature off can
        // replace the face by another piece of it
        for (_, standing) in features {
            if let Some(stays) = standing.stays {
                FollowedBlendMark::add(b, Some(EntityRef::Face(stays)), MARK_STANDS)?;
            }
        }
        let mut taken: Vec<(Brep, Standing)> = Vec::new();
        for (feature, standing) in features {
            let before = crate::topology::brep::p1::faces(b, None)?;
            let made = match defeature_and_rebuild(
                k,
                b,
                feature,
                RebuildBrepType::PlanarCap,
                RebuildBrepType::PlanarCap,
            ) {
                Ok(Some(made)) => made,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                r => {
                    return Err(self.refuse_after(
                        OffsetFacesRefusal::Unsupported,
                        "a feature standing on a blend on a moved face could not be taken off",
                        None,
                        r.err(),
                    ));
                }
            };
            b.refresh_cached_topology();
            // the face it stands on run on across the footprint: the cap's rim taken out
            let (caps, supports): (Vec<FaceId>, Vec<FaceId>) =
                crate::topology::brep::p1::faces(b, None)?
                    .into_iter()
                    .partition(|f| !before.contains(f) || feature.contains(f));
            remove_patch_rims(k, b, &supports, &caps)?;
            b.refresh_cached_topology();
            let stands_on = if standing.stays.is_some() {
                MARK_STANDS
            } else {
                MARK_MOVED
            };
            for f in crate::topology::brep::p1::faces(b, None)? {
                if caps.contains(&f)
                    && !FollowedBlendMark::has(b, Some(EntityRef::Face(f)), stands_on)
                {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a feature standing on a blend on a moved face came off leaving its footprint apart from the face it stands on",
                        None,
                    ));
                }
            }
            taken.push((made, *standing));
        }

        // the faces moved, their blends following, and the picked rounds put back at their
        // new radii, as without the features
        let moved = marked_moved(b)?;
        let picked = match rounds {
            Some(distance) => {
                let marked: Vec<FaceId> = crate::topology::brep::p1::faces(b, None)?
                    .into_iter()
                    .filter(|&f| FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_PICKED))
                    .collect();
                let (picked, others) = self.picked_rounds(k, b, &marked, distance, tol)?;
                if marked.is_empty() || !others.is_empty() {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a picked round is no round once the features standing beside the moved faces are off",
                        None,
                    ));
                }
                picked
            }
            None => Vec::new(),
        };
        self.follow_with_picked(k, b, &moved, picked, how, tol)?;

        for (mut made, standing) in taken {
            FollowedBlendMark::remove_from_topology(&mut made)?;
            made.refresh_cached_topology();
            // its underside, one face on the plane it stands on
            let bottom = self.underside(k, &mut made, standing.plane, tol)?;
            if standing.stays.is_none() {
                // moved with that plane
                let Move::By { distance, .. } = how else {
                    // (a move onto given surfaces looks only for features on faces that stay)
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a feature standing on a blend on a moved face cannot move onto the face's new surface",
                        None,
                    ));
                };
                // (its underside faces the other way: moved by the opposite distance)
                let mut under = OffsetFacesExecutive::new();
                if let Err(e) = under.offset_faces(k, &mut made, &[bottom], -distance) {
                    if e.is_unported_or_cancelled() {
                        return Err(e);
                    }
                    return Err(self.refuse_after(
                        OffsetFacesRefusal::Unsupported,
                        "a feature standing on a blend on a moved face could not move with the face",
                        None,
                        Some(e),
                    ));
                }
            }
            let body = std::mem::take(b);
            *b = match boolean_union(k, body, made) {
                Ok(joined) => joined,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(self.refuse_after(
                        OffsetFacesRefusal::Unsupported,
                        "a feature standing on a blend on a moved face could not be joined back on",
                        None,
                        Some(e),
                    ));
                }
            };
            b.refresh_cached_topology();
            if !crate::topology::brep::p2::is_manifold_solid(b)? {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a feature standing on a blend on a moved face, joined back on, left no closed solid",
                    None,
                ));
            }
        }
        Ok(())
    }

    /// (not in the fork, #22810) The underside of `made`, a feature taken off the plane
    /// `plane`: its faces on the plane (the cap of its footprint, and its underside past the
    /// blend's contact line) merged into one.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for a feature without one underside
    /// on the plane; those of the topology queries.
    fn underside(
        &mut self,
        k: &mut Kernel,
        made: &mut Brep,
        plane: consumed::Plane,
        tol: f64,
    ) -> Result<FaceId> {
        let mut undersides = 0usize;
        loop {
            let mut on: Vec<FaceId> = Vec::new();
            for f in crate::topology::brep::p1::faces(made, None)? {
                if is_underside(k, made, f, plane, tol)? {
                    on.push(f);
                }
            }
            match on.split_first() {
                Some((&one, [])) => return Ok(one),
                Some((first, rest)) if on.len() != undersides => {
                    undersides = on.len();
                    remove_patch_rims(k, made, rest, std::slice::from_ref(first))?;
                    made.refresh_cached_topology();
                }
                _ => {
                    return Err(self.refuse(
                        OffsetFacesRefusal::Unsupported,
                        "a feature standing on a blend on a moved face came off without one underside on the face's plane",
                        None,
                    ));
                }
            }
        }
    }
}

impl OffsetFacesExecutive {
    /// (not in the fork, #25310) The features [`Self::move_onto`] takes off besides those of
    /// [`Self::standing_features`] (`have`, which it leaves out): a boss or pad standing on a
    /// plane that stays, across a round from a moved face, that the round will reach once it
    /// is put back beside the face's new surface (the side drafted so that the round moves in
    /// under the boss). Each is the faces reached from a face standing up from the plane
    /// across a concave edge without crossing the plane (`feature_on`), with the plane.
    ///
    /// Reached, for a round of radius r onto a plane, cylinder or cone (`round_reaches`): a
    /// point of the feature's foot on the plane whose ball of radius r, touching the plane
    /// there from inside, comes within r of the new surface. Taken as reached, so taken off
    /// and put back as they were (the body the same): every such feature beside a round onto
    /// another kind of surface, or of another kind of blend.
    ///
    /// # Errors
    ///
    /// Those of `IdentifyFillet`, the topology queries and the evaluations.
    #[allow(clippy::too_many_lines)] // one walk: blends, the planes beside them, their features
    fn reached_features(
        k: &Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: &[Surface],
        tol: f64,
        have: &[(Vec<FaceId>, Standing)],
    ) -> Result<Vec<(Vec<FaceId>, Standing)>> {
        let mut features: Vec<(Vec<FaceId>, Standing)> = Vec::new();
        let mut blends: Vec<FaceId> = Vec::new();
        // each plane that stays beside a followed blend, with the rounds that will reach
        // over it: (the plane's face, its plane, the radius and the new surface's equation,
        // or `None` where the reach is not bounded)
        let mut beside: Vec<(FaceId, consumed::Plane, Option<Reach>)> = Vec::new();
        for (&moved, onto) in faces.iter().zip(surfaces) {
            let implicit = AnalyticSupport::of(onto)
                .filter(|s| {
                    matches!(
                        s,
                        AnalyticSupport::Plane { .. }
                            | AnalyticSupport::Cylinder { .. }
                            | AnalyticSupport::Cone { .. }
                    )
                })
                .map(|s| s.implicit());
            for e in face_edges(b, moved)? {
                if !edge::is_manifold(b, e)?
                    || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?
                {
                    continue;
                }
                let Some(blend) = face_across(b, e, moved)? else {
                    continue;
                };
                if faces.contains(&blend) {
                    continue;
                }
                let id = identify_fillet(
                    k,
                    b,
                    blend,
                    &IdentifyFilletOptions {
                        tol_3d: tol,
                        tangency_tol_deg: TANGENCY_TOL_DEG,
                        require_tangent: true,
                        require_manifold: true,
                        want_min_max_radii: false,
                    },
                )?;
                if !id.is_fillet
                    || !(id.rail_edges_min.contains(&e) || id.rail_edges_max.contains(&e))
                {
                    continue;
                }
                if !blends.contains(&blend) {
                    blends.push(blend);
                }
                // (a round: its radius; another blend's reach is not bounded here)
                let reach = match implicit {
                    Some(i) if id.solver_type == 0 && id.radius > 0.0 => Some((id.radius, i)),
                    _ => None,
                };
                for piece in face_edges(b, blend)? {
                    let Some(stand) = face_across(b, piece, blend)? else {
                        continue;
                    };
                    if faces.contains(&stand)
                        || !edge::is_tangent_edge(k, b, piece, TANGENCY_TOL_DEG, false)?
                    {
                        continue;
                    }
                    let Some(plane) = consumed::plane(b, stand)? else {
                        continue;
                    };
                    beside.push((stand, plane, reach));
                }
            }
        }
        let all = crate::topology::brep::p1::faces(b, None)?.len();
        let taken = |f: FaceId, features: &[(Vec<FaceId>, Standing)]| {
            have.iter()
                .chain(features)
                .any(|(feature, _)| feature.contains(&f))
        };
        let mut stands: Vec<(FaceId, consumed::Plane)> = Vec::new();
        for &(stand, plane, _) in &beside {
            if !stands.iter().any(|(s, _)| *s == stand) {
                stands.push((stand, plane));
            }
        }
        for (stand, plane) in stands {
            for foot in face_edges(b, stand)? {
                let Some(up) = face_across(b, foot, stand)? else {
                    continue;
                };
                if up == stand
                    || faces.contains(&up)
                    || blends.contains(&up)
                    || taken(up, &features)
                    || !crate::blend::fillet_solver::p5::is_concave_edge(k, b, foot)?
                {
                    continue;
                }
                let Some((feature, feet)) = feature_on(k, b, up, stand, faces, &blends, all)?
                else {
                    continue;
                };
                // reached by some round beside the plane, or by one whose reach is unknown
                let mut reached = false;
                for &(other, _, r) in &beside {
                    if other != stand || reached {
                        continue;
                    }
                    reached = match r {
                        None => true,
                        Some((radius, onto)) => {
                            let mut any = false;
                            for &f in &feet {
                                if round_reaches(k, b, f, plane, &onto, radius, tol)? {
                                    any = true;
                                    break;
                                }
                            }
                            any
                        }
                    };
                }
                if reached {
                    features.push((
                        feature,
                        Standing {
                            plane,
                            stays: Some(stand),
                        },
                    ));
                }
            }
        }
        Ok(features)
    }
}

/// (not in the fork, #25310) How far a round put back beside a moved face reaches over a
/// plane that stays ([`round_reaches`]): its radius, and the equation of the face's new surface.
type Reach = (f64, Implicit);

/// (not in the fork, #25310) The feature standing up from face `stand` at face `up`: the
/// faces reached from `up` without crossing `stand`, with its foot (its edges on `stand`).
/// `None` where they are no feature that can come off on its own: one reaching a moved face
/// (`faces`) or a followed blend (`blends`), meeting `stand` at a tangent edge (a round at
/// its foot), or holding every face of the body (`all` of them) but `stand`, the moved
/// faces and the blends.
///
/// # Errors
///
/// Those of the topology queries.
fn feature_on(
    k: &Kernel,
    b: &mut Brep,
    up: FaceId,
    stand: FaceId,
    faces: &[FaceId],
    blends: &[FaceId],
    all: usize,
) -> Result<Option<(Vec<FaceId>, Vec<EdgeId>)>> {
    let bounds = faces.len().saturating_add(blends.len()).saturating_add(1);
    let mut feature = vec![up];
    let mut feet: Vec<EdgeId> = Vec::new();
    let mut at = 0;
    while let Some(&f) = feature.get(at) {
        for fe in face_edges(b, f)? {
            let Some(across) = face_across(b, fe, f)? else {
                continue;
            };
            if across == stand {
                if edge::is_tangent_edge(k, b, fe, TANGENCY_TOL_DEG, false)? {
                    return Ok(None);
                }
                if !feet.contains(&fe) {
                    feet.push(fe);
                }
                continue;
            }
            if faces.contains(&across) || blends.contains(&across) {
                return Ok(None);
            }
            if !feature.contains(&across) {
                feature.push(across);
            }
        }
        at += 1;
        if feature.len().saturating_add(bounds) >= all {
            return Ok(None);
        }
    }
    Ok(Some((feature, feet)))
}

/// How many pieces [`round_reaches`] splits an edge into before it takes the round as
/// reaching the edge.
const REACH_PIECES: usize = 512;

/// (not in the fork, #25310) Whether a round of radius `r` rolled between the plane `plane`
/// (with its outward normal) and the surface `onto` reaches edge `e` on the plane: whether
/// a point p of the edge has its ball of radius r, touching the plane at p from inside
/// (centre p - r n), within r of `onto`, to `tol`. Where the round is put back, every point
/// of its band on the plane is such a point, and no point off it is.
///
/// Certified on the edge's curve: the distance of the centre to `onto` changes by at most
/// the distance the point moves (the distance to a plane is 1-Lipschitz, and to a cone
/// about an axis, `|rho - (R + t h)| / sqrt(1 + t^2)`, too, its radial and axial parts
/// moving orthogonally), and a point of a piece of the curve is no farther from the piece's
/// middle parameter than the longer half's arc length. A piece whose middle is reached
/// decides it; one whose middle stays farther than r by more than that length is clear;
/// others are split, and an edge still undecided after [`REACH_PIECES`] pieces is taken as
/// reached.
///
/// # Errors
///
/// Those of the edge's curve, its lengths and evaluations.
fn round_reaches(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    plane: consumed::Plane,
    onto: &Implicit,
    r: f64,
    tol: f64,
) -> Result<bool> {
    let curve = edge::curve(b, e)?
        .ok_or_else(|| failed(OffsetFailure::EdgeHasNoCurve { edge: Some(e) }))?;
    let interval = edge::interval(b, e)?;
    let reach = r + tol;
    let length = |lo: f64, hi: f64| curve.length(k, &Extent1d::from_min_max(lo, hi), 1e-9);
    let mut pieces = vec![(interval.min(), interval.max())];
    let mut split = 1usize;
    while let Some((lo, hi)) = pieces.pop() {
        let mid = 0.5 * (lo + hi);
        let p = curve.evaluate_point(k, mid)?;
        let away = onto.distance(p - plane.normal * r);
        // (a NaN distance decides nothing: reached)
        if away.is_nan() || away < reach {
            return Ok(true);
        }
        let half = length(lo, mid)?.max(length(mid, hi)?);
        if away - half >= reach {
            continue;
        }
        if split >= REACH_PIECES {
            return Ok(true);
        }
        split += 1;
        pieces.push((lo, mid));
        pieces.push((mid, hi));
    }
    Ok(false)
}

/// Whether the fillet's refusal `code` with `comment`, met while a face move puts its blends
/// back, is a refusal for want of room ([`OffsetFacesRefusal::NoRoom`], a bare `NoRoom` to the
/// caller) rather than a blend not put back, whose explanation the caller keeps. The crease
/// trim's sized boundary overflow and the sized refusal of a round at a corner whose edges
/// could not be computed ([`sized_failure`]) are
/// `NoRoom` since #10843 only so a fillet can name the size that builds; here the blend keeps
/// its own size, so they stay a blend not put back, with their explanation, as before (#36093
/// review). The smooth corner's sized refusal
/// ([`CORNER_FIT_SIZED`](crate::blend::fillet_executive::session::CORNER_FIT_SIZED)) was a
/// bare `NoRoom` on `main` already and stays one. Pinned by
/// `the_sized_boundary_overflow_keeps_its_explanation_in_a_face_move`,
/// `the_sized_corner_refusal_keeps_its_explanation_in_a_face_move` and
/// `the_smooth_corner_refusal_stays_no_room_in_a_face_move`.
fn put_back_has_no_room(code: i32, comment: &str) -> bool {
    code == FilletErrorType::NoRoom as i32 && sized_failure(comment).is_none()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;
    use crate::blend::fillet_executive::api::fillet_edges;
    use crate::blend::fillet_executive::session::{
        BOUNDARY_OVERFLOW_SIZED, BUILDS_ON_ITS_FACES, CORNER_EDGES_FIT_SIZED, CORNER_FIT_SIZED,
        SIDE_FACE_FIT_SIZED,
    };
    use crate::boolean::api_brep::boolean_union;
    use crate::geom::attribute::AttributeStore;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::topology::vertex;

    /// (#36093 review) A face move's put-back keeps the explanation of the crease trim's sized
    /// boundary overflow: that refusal is a blend not put back, with its words, while every
    /// other `NoRoom` of the fillet stays a refusal for want of room, as on main. Before the
    /// review the overflow, a `NoRoom` since #10843, became a bare `NoRoom` and lost its words.
    #[test]
    fn the_sized_boundary_overflow_keeps_its_explanation_in_a_face_move() {
        let no_room = FilletErrorType::NoRoom as i32;
        assert!(!put_back_has_no_room(no_room, BOUNDARY_OVERFLOW_SIZED));
        // any other stop of the trim, given its size
        let sewn =
            format!("Fillet Error: a blend past its faces does not sew{BUILDS_ON_ITS_FACES}");
        assert!(!put_back_has_no_room(no_room, &sewn));
        assert!(put_back_has_no_room(
            no_room,
            "Fillet Error: a blend past its faces would leave a strip of the body along an edge thinner than the part resolves: a smaller blend keeps it",
        ));
        assert!(put_back_has_no_room(no_room, ""));
        assert!(!put_back_has_no_room(
            FilletErrorType::BadMerge as i32,
            BOUNDARY_OVERFLOW_SIZED
        ));
    }

    /// (#36093 review) The sized refusal of a round at a corner whose edges could not be
    /// computed keeps its explanation in a face move too: before #10843 sized it, that corner's
    /// failure (code 3, or code 5 where the corner's edge missed a side face) was a blend not put
    /// back. On the old classification it is a bare `NoRoom`.
    #[test]
    fn the_sized_corner_refusal_keeps_its_explanation_in_a_face_move() {
        let no_room = FilletErrorType::NoRoom as i32;
        assert!(!put_back_has_no_room(no_room, CORNER_EDGES_FIT_SIZED));
        assert!(!put_back_has_no_room(no_room, SIDE_FACE_FIT_SIZED));
        assert!(!put_back_has_no_room(
            FilletErrorType::BadMerge as i32,
            CORNER_EDGES_FIT_SIZED
        ));
    }

    /// (#36093 review) The smooth corner's sized refusal ([`CORNER_FIT_SIZED`], a corner whose
    /// geometry could not be computed, past a bound at a smooth edge) was a bare `NoRoom` in a
    /// face move on `main`, and stays one: only the corner-edge refusal #10843 sized keeps its
    /// explanation. When one comment served both, this refusal turned into a blend not put back.
    #[test]
    fn the_smooth_corner_refusal_stays_no_room_in_a_face_move() {
        assert_ne!(CORNER_FIT_SIZED, CORNER_EDGES_FIT_SIZED);
        assert!(
            put_back_has_no_room(FilletErrorType::NoRoom as i32, CORNER_FIT_SIZED),
            "the smooth corner's refusal is a bare NoRoom in a face move, as on main"
        );
    }

    /// The codes of `e`'s mark (empty without one).
    fn codes(b: &Brep, e: EntityRef) -> Vec<i64> {
        FollowedBlendMark::on(b, e)
            .map(|(_, m)| m.codes.clone())
            .unwrap_or_default()
    }

    /// The edge of `b` whose two vertices satisfy `on`.
    fn edge_where(b: &Brep, on: impl Fn(Point3) -> bool) -> EdgeId {
        b.edges()
            .ids()
            .find(|&e| {
                let (s, t) = edge::start_end_vertices(b, e).unwrap();
                on(vertex::point(b, s.unwrap()).unwrap())
                    && on(vertex::point(b, t.unwrap()).unwrap())
            })
            .unwrap()
    }

    /// The face of `b` all of whose vertices satisfy `on`.
    fn face_where(b: &Brep, on: impl Fn(Point3) -> bool) -> FaceId {
        *b.face_list()
            .iter()
            .find(|&&f| {
                face_edges(b, f).unwrap().iter().all(|&e| {
                    let (s, t) = edge::start_end_vertices(b, e).unwrap();
                    [s, t]
                        .into_iter()
                        .flatten()
                        .all(|v| on(vertex::point(b, v).unwrap()))
                })
            })
            .unwrap()
    }

    /// Whether `f`'s surface is a plane.
    fn face_surface_is_plane(b: &Brep, f: FaceId) -> bool {
        crate::topology::face::p2::surface(b, f)
            .unwrap()
            .unwrap()
            .is_kind_of(Plane::TYPE)
            .unwrap()
    }

    /// A 60 x 40 x 20 block, its top front edge rounded r 2.
    fn block_with_top_front_round(k: &mut Kernel) -> Brep {
        let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let e = edge_where(&b, |p| p.y.abs() < 1e-6 && (p.z - 20.0).abs() < 1e-6);
        fillet_edges(k, &mut b, &[e], 2.0, 1, 1, 1.0).unwrap();
        b
    }

    /// The 60 x 40 x 10 plate with the boss r 10, 10 high, at (30, 20), its foot rounded
    /// r 2 (the fork's rig case shell/3468).
    fn boss_with_foot_round(k: &mut Kernel) -> Brep {
        let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0).unwrap();
        let boss = create_cylinder(k, Vec3::new(30.0, 20.0, 10.0), 10.0, 10.0).unwrap();
        let mut b = boolean_union(k, plate, boss).unwrap();
        let foot = b
            .edges()
            .ids()
            .find(|&e| {
                let v = edge::start_vertex(&b, e).unwrap().unwrap();
                edge::is_closed(&b, e).unwrap()
                    && (vertex::point(&b, v).unwrap().z - 10.0).abs() < 1e-9
            })
            .unwrap();
        fillet_edges(k, &mut b, &[foot], 2.0, 1, 1, 1.0).unwrap();
        b
    }

    /// solidcraft#33729 review: `cut_into`'s sector test only chooses between passing a feature
    /// and keeping it, so where the test fails the answer is main's (passed) and the move goes
    /// on; a cancel still goes up. On a block every edge of the top is convex, so its side is
    /// cut in by the real test, and one sector the test calls concave keeps the feature.
    #[test]
    fn a_failing_sector_test_passes_the_feature_as_main_did() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let top = face_where(&b, |p| (p.z - 10.0).abs() < 1e-9);
        let side = face_where(&b, |p| (p.x - 20.0).abs() < 1e-9);
        let feature = [side];

        assert!(cut_into(&k, &mut b, top, &feature, convex_on_moved).unwrap());
        assert!(!cut_into(&k, &mut b, top, &feature, |_, _, _| Ok(false)).unwrap());

        let mut asked = 0;
        let failing = |_: &Kernel, _: &mut Brep, _: EdgeuseId| -> Result<bool> {
            asked += 1;
            Err(SolidError::null_pointer(
                "IsConvexRadialSector: edge use without radial",
            ))
        };
        assert!(cut_into(&k, &mut b, top, &feature, failing).unwrap());
        assert_eq!(asked, 1, "the shared edge is tested");

        let cancelled = |_: &Kernel, _: &mut Brep, _: EdgeuseId| -> Result<bool> {
            Err(SolidError::cancelled("is_convex_radial_sector"))
        };
        assert!(cut_into(&k, &mut b, top, &feature, cancelled)
            .unwrap_err()
            .is_cancelled());
    }

    fn draft_rim_fixture() -> (Kernel, Brep, FaceId, Surface) {
        use crate::boolean::api_brep::boolean_difference;
        use crate::kernel::UpstreamFixes;
        use crate::offset::draft::{draft_surface, Draft};
        use crate::query::api_queries::face_bounding_box;

        let mut k = Kernel::default();
        for name in UpstreamFixes::NAMES {
            *k.fixes.flag_mut(name).unwrap() = true;
        }
        let cylinder = create_cylinder(&mut k, Vec3::ZERO, 20.5, 36.0).unwrap();
        let cutter = create_box(&mut k, Point3::new(-30.0, 11.0, -5.0), 60.0, 20.0, 50.0).unwrap();
        let b = boolean_difference(&mut k, cylinder, cutter).unwrap();
        let face = *b
            .face_list()
            .iter()
            .find(|&&face| {
                let bounds = face_bounding_box(&k, &b, face, true).unwrap();
                (bounds.min().y - 11.0).abs() <= b.tolerance()
                    && (bounds.max().y - 11.0).abs() <= b.tolerance()
            })
            .unwrap();
        let draft = Draft::new(
            Vec3::new(0.0, 0.0, 36.0),
            Vec3::Z,
            Vec3::Z,
            std::f64::consts::PI / 9.0,
        )
        .unwrap();
        let surface = draft_surface(&k, &b, face, &draft).unwrap().unwrap();
        (k, b, face, surface)
    }

    #[test]
    fn draft_rim_classification_error_clears_previous_diagnostics() {
        let (mut k, mut b, _, surface) = draft_rim_fixture();
        let mut executive = OffsetFacesExecutive::new();
        let _ = executive.refuse(OffsetFacesRefusal::Unsupported, "previous refusal", None);
        executive.followed = 1;
        let stamps = b.write_stamps();
        assert!(executive
            .move_draft_onto(&mut k, &mut b, &[FaceId::from_index(999)], vec![surface])
            .is_err());
        assert_eq!(executive.refusal(), OffsetFacesRefusal::None);
        assert!(executive.reason().is_empty());
        assert_eq!(executive.followed_blends(), 0);
        assert_eq!(b.write_stamps(), stamps);
    }

    #[test]
    fn draft_rim_keeps_a_certified_definition_on_the_recut_face() {
        use crate::surface::procedural_blend::convert::{draft_rebuild, draft_to_record};

        let (mut k, mut b, face, surface) = draft_rim_fixture();
        let original = draft_to_record(&k, &surface).unwrap();
        OffsetFacesExecutive::new()
            .move_draft_onto(&mut k, &mut b, &[face], vec![surface])
            .unwrap();
        let mut records = b.face_list().iter().filter_map(|&f| {
            let s = crate::topology::face::p2::surface(&b, f).unwrap()?;
            s.procedural_blend()
                .map(|_| draft_to_record(&k, s).unwrap())
        });
        let actual = records
            .next()
            .expect("the recut face lost its Draft definition");
        assert!(records.next().is_none());
        assert_eq!(actual.source, original.source);
        assert_eq!(actual.outward, original.outward);
        assert_eq!(actual.angle, original.angle);
        assert_eq!(actual.neutral_origin, original.neutral_origin);
        assert_eq!(actual.neutral_normal, original.neutral_normal);
        assert_eq!(actual.pull, original.pull);
        let rebuilt = draft_rebuild(&k, &actual).unwrap();
        assert_eq!(draft_to_record(&k, &rebuilt).unwrap(), actual);
    }

    #[test]
    fn a_certified_draft_rim_restores_the_body_on_late_chord_refusal() {
        let (mut k, mut b, face, surface) = draft_rim_fixture();
        let SurfaceKind::Plane(plane) = surface.kind() else {
            panic!("the drafted flat must remain planar");
        };
        let point = plane.position().origin();
        let normal = plane.evaluate_normal();
        let mut trial = Brep::default();
        trial.restore(b.snapshot().unwrap());
        let mut plan = draft_rim(&k, &trial, face, point, normal).unwrap().unwrap();
        // Force only the final chord check to refuse: keep the certified slice plane, but
        // ask for a chord endpoint off the cap. The unwrapped edit must reach Slice, which
        // takes its input B-rep; an earlier gate would leave the trial's faces in place.
        plan.ends[0].z -= 1.0;
        assert!(!recut_drafted_flat(&mut k, &mut trial, face, point, plan, None).unwrap());
        assert!(trial.face_list().is_empty(), "refused before slicing");

        let mut plan = draft_rim(&k, &b, face, point, normal).unwrap().unwrap();
        plan.ends[0].z -= 1.0;
        let stamps = b.write_stamps();
        let refusal = apply_draft_rim(&mut k, &mut b, face, point, plan, None).unwrap_err();
        assert!(matches!(
            refusal.offset_failure(),
            Some(OffsetFailure::ReachUncertified { face: refused }) if *refused == face
        ));
        assert_eq!(
            b.write_stamps(),
            stamps,
            "late refusal changed the original body"
        );
    }

    #[test]
    fn merged_marks_keep_both_objects_codes() {
        let mut store = AttributeStore::new();
        let (a, c) = (ObjectKey(1), ObjectKey(2));
        let ha = store
            .insert(FollowedBlendMark::attribute(vec![1, 2]))
            .unwrap();
        store.add_attribute(a, ha).unwrap();
        let hc = store
            .insert(FollowedBlendMark::attribute(vec![2, 3]))
            .unwrap();
        store.add_attribute(c, hc).unwrap();
        store.merge(ha, a, c, a).unwrap();
        let h = store.find_attribute(a, ids::FOLLOWED_BLEND).unwrap();
        let m = store
            .get(h)
            .unwrap()
            .application_value::<FollowedBlendMark>()
            .unwrap();
        assert_eq!(m.codes, [1, 2, 3]);
    }

    #[test]
    fn marks_add_has_and_clear() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let f = EntityRef::Face(b.face_list()[0]);
        FollowedBlendMark::add(&mut b, Some(f), MARK_MOVED).unwrap();
        FollowedBlendMark::add(&mut b, Some(f), 64 + MARK_SHARP).unwrap();
        FollowedBlendMark::add(&mut b, Some(f), MARK_MOVED).unwrap();
        assert_eq!(codes(&b, f), [MARK_MOVED, 64 + MARK_SHARP]);
        assert!(FollowedBlendMark::has(&b, Some(f), MARK_MOVED));
        assert!(!FollowedBlendMark::has(&b, Some(f), MARK_BEFORE));
        FollowedBlendMark::add(&mut b, None, MARK_BEFORE).unwrap();
        FollowedBlendMark::clear(&mut b, f).unwrap();
        assert!(codes(&b, f).is_empty());
        FollowedBlendMark::add(&mut b, Some(f), MARK_TARGET).unwrap();
        FollowedBlendMark::remove_from_topology(&mut b).unwrap();
        assert!(codes(&b, f).is_empty());
    }

    #[test]
    fn the_boss_foot_round_follows_the_boss_wall() {
        let mut k = Kernel::default();
        let mut b = boss_with_foot_round(&mut k);
        // the wall: the curved face all of whose vertices are at radius 10 above z 11.9
        // (its seam's ends at the top rim and at the round's rail; the top disc is flat)
        let wall = *b
            .face_list()
            .iter()
            .find(|&&f| {
                let curved = !face_surface_is_plane(&b, f);
                curved
                    && face_edges(&b, f).unwrap().iter().all(|&e| {
                        let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                        [s, t].into_iter().flatten().all(|v| {
                            let p = vertex::point(&b, v).unwrap();
                            (det::powi(p.x - 30.0, 2) + det::powi(p.y - 20.0, 2)).sqrt() > 9.99
                                && p.z > 11.9
                        })
                    })
            })
            .unwrap();
        let tol = b.tolerance();
        let mut ex = OffsetFacesExecutive::new();
        let blends = ex.collect(&mut k, &mut b, &[wall], tol).unwrap();
        assert_eq!(ex.followed_blends(), 1);
        assert_eq!(ex.refusal(), OffsetFacesRefusal::None);
        let rb = &blends[0];
        assert_eq!(rb.solver, FilletSolverType::ConstRadius);
        assert!((rb.size - 2.0).abs() < 1e-9, "radius {}", rb.size);
        let blend = rb.blend.unwrap();
        let mut supports: Vec<FaceId> = rb
            .rails
            .iter()
            .map(|r| face_across(&b, r.unwrap(), blend).unwrap().unwrap())
            .collect();
        supports.sort();
        assert!(supports.contains(&wall));
        assert_eq!(supports.len(), 2);
    }

    #[test]
    fn the_top_front_round_follows_the_top_and_keeps_what_it_stood_for() {
        let mut k = Kernel::default();
        let mut b = block_with_top_front_round(&mut k);
        let top = face_where(&b, |p| (p.z - 20.0).abs() < 1e-6);
        let tol = b.tolerance();
        let mut ex = OffsetFacesExecutive::new();
        let mut blends = ex.collect(&mut k, &mut b, &[top], tol).unwrap();
        assert_eq!(blends.len(), 1);
        assert_eq!(blends[0].solver, FilletSolverType::ConstRadius);
        assert!(
            (blends[0].size - 2.0).abs() < 1e-9,
            "radius {}",
            blends[0].size
        );

        // a history tag on the round (copied with it) and a temporary one (not kept)
        let blend = blends[0].blend.unwrap();
        b.add_attribute(
            EntityRef::Face(blend),
            Attribute::long(20001, 7, Behavior::Copy),
        )
        .unwrap();
        b.add_attribute(
            EntityRef::Face(blend),
            Attribute::new(20002, Behavior::Temp),
        )
        .unwrap();
        ex.keep_and_mark(&mut b, &mut blends).unwrap();
        let kept: Vec<u64> = blends[0]
            .face_attrs
            .iter()
            .map(Attribute::attribute_id)
            .collect();
        assert_eq!(kept, [20001]);
        // the faces it rolls on and its two end faces are marked
        let front = face_where(&b, |p| (p.y - 0.0).abs() < 1e-6);
        assert!(
            FollowedBlendMark::has(&b, Some(EntityRef::Face(top)), MARK_SUPPORT)
                || FollowedBlendMark::has(&b, Some(EntityRef::Face(top)), MARK_SUPPORT + 1)
        );
        assert!(
            FollowedBlendMark::has(&b, Some(EntityRef::Face(front)), MARK_SUPPORT)
                || FollowedBlendMark::has(&b, Some(EntityRef::Face(front)), MARK_SUPPORT + 1)
        );
        assert_eq!(blends[0].end_attrs.len(), 2);
        for x in [0.0, 60.0] {
            let end = face_where(&b, |p| (p.x - x).abs() < 1e-6);
            let c = codes(&b, EntityRef::Face(end));
            assert!(
                c.contains(&MARK_END) || c.contains(&(MARK_END + 1)),
                "{c:?}"
            );
        }

        // restored onto a face beside both supports that was not there before: the
        // round itself, every other face marked as there before
        for f in b.face_list().to_vec() {
            if f != blend {
                FollowedBlendMark::add(&mut b, Some(EntityRef::Face(f)), MARK_BEFORE).unwrap();
            }
        }
        b.clear_attributes(EntityRef::Face(blend)).unwrap();
        OffsetFacesExecutive::restore(&k, &mut b, &blends).unwrap();
        let tag = b.find_attribute(EntityRef::Face(blend), 20001).unwrap();
        assert_eq!(tag.long_value(), Some(7));
    }

    #[test]
    fn a_face_without_tangent_neighbours_has_no_followed_blend() {
        let mut k = Kernel::default();
        let mut b = block_with_top_front_round(&mut k);
        let bottom = face_where(&b, |p| (p.z - 0.0).abs() < 1e-6);
        let tol = b.tolerance();
        let mut ex = OffsetFacesExecutive::new();
        assert!(ex
            .collect(&mut k, &mut b, &[bottom], tol)
            .unwrap()
            .is_empty());
        assert_eq!(ex.followed_blends(), 0);
    }

    /// The volume at the integration tolerance 1e-9.
    /// #9347: `lies_on_offset` is a proof over the whole shared box, not agreement at
    /// samples. The base is the parabola (-10, 0), (0, 10), (10, 0) extruded 20 along z,
    /// its offset by 1 the target, and `G` that offset's certified net within 1e-6: `G` lies
    /// on the target. `H` is `G` moved along y by f(u) = u (u - 1/2) (u - 1), a cubic in u
    /// alone, added to the net by its polar form at each control point's three knots a, b
    /// and c (their product, less half the sum of their products in pairs, plus a sixth of
    /// their sum), so `H` is `G` moved by (0, f(u), 0) exactly. f vanishes at u = 0, 1/2 and 1, the parameters of the nine points of a
    /// 3 x 3 grid over the domain, so `H` meets the target there as `G` does; between them
    /// it is up to |f| = 0.048 away (at u = 1/2 -+ sqrt(3) / 6), and is not on the target.
    #[test]
    fn a_net_that_meets_an_offset_at_nine_points_only_is_not_on_it() {
        use crate::nurbs::b_spline_surface::p1::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as Nurb;
        use crate::offset::construction::sheets::certified_offset;
        use crate::surface::offset_definition::certified_sheet_surface;
        use crate::surface::offset_surface::SS_UNKNOWN;
        let k = Kernel::default();
        let (d, tol) = (1.0, 1e-6);
        let net = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)]
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        let base = Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap();
        let base_surface = || Surface::from(BSplineSurface::from_nurb(base.clone(), false));
        let target = OffsetSurface::new(&k, d, base_surface(), true, SS_UNKNOWN).unwrap();
        let made = certified_offset(&k, &base, d, tol).unwrap();
        let sheet = |g: Nurb| certified_sheet_surface(g, base_surface(), d, made.bound).unwrap();
        let g = sheet(made.surface.clone());
        assert!(lies_on_offset(&k, &g, &target, tol).unwrap());

        let mut moved = made.surface.clone();
        let knots = moved.u_knots().to_vec();
        let (rows, columns, _, _) = moved.array_sizes();
        for i in 0..rows {
            let (a, b, c) = (knots[i + 1], knots[i + 2], knots[i + 3]);
            let polar = a * b * c - 0.5 * (a * b + b * c + c * a) + (a + b + c) / 6.0;
            for j in 0..columns {
                moved.cpt_mut(i, j).unwrap().y += polar;
            }
        }
        let h = sheet(moved);
        let target = Surface::from(target);
        let mut farthest: f64 = 0.0;
        for i in 0..=12u32 {
            for j in 0..3u32 {
                let uv = crate::math::Point2::new(f64::from(i) / 12.0, f64::from(j) / 2.0);
                let apart = h
                    .evaluate_point(&k, uv)
                    .unwrap()
                    .distance(target.evaluate_point(&k, uv).unwrap());
                if i % 6 == 0 {
                    assert!(apart <= tol, "{uv:?}: {apart}");
                }
                farthest = farthest.max(apart);
            }
        }
        assert!(farthest > 0.04, "{farthest}");
        let SurfaceKind::OffsetSurface(offset) = target.kind() else {
            panic!("the target is an offset surface");
        };
        assert!(!lies_on_offset(&k, &h, offset, tol).unwrap());
    }

    /// #28775 (review): a turned net is rational (its circles' weights), and lies on its
    /// target as a polynomial net does: the certificate takes its weights. The base is a
    /// quarter of the circle of radius 10 about the z axis, extruded 20 along it; its offset by
    /// 1 is built as a turn (`circle_joints`) and lies on the target. The same net moved 0.01
    /// along z does not.
    #[test]
    fn a_turned_net_lies_on_its_offset() {
        use crate::nurbs::b_spline_surface::p1::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as Nurb;
        use crate::offset::construction::sheets::certified_offset;
        use crate::surface::offset_definition::certified_sheet_surface;
        use crate::surface::offset_surface::SS_UNKNOWN;
        let k = Kernel::default();
        let (d, tol) = (1.0, 1e-6);
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let net = [(10.0, 0.0, 1.0), (10.0, 10.0, c), (0.0, 10.0, 1.0)]
            .iter()
            .map(|&(x, y, w)| {
                [0.0, 20.0]
                    .iter()
                    .map(|&z| CPoint::new(x * w, y * w, z * w, w))
                    .collect()
            })
            .collect();
        let base = Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap();
        let base_surface = || Surface::from(BSplineSurface::from_nurb(base.clone(), false));
        let target = OffsetSurface::new(&k, d, base_surface(), true, SS_UNKNOWN).unwrap();
        let made = certified_offset(&k, &base, d, tol).unwrap();
        assert!(made.circle_joints && made.surface.is_rational());
        let sheet = |g: Nurb| certified_sheet_surface(g, base_surface(), d, made.bound).unwrap();
        assert!(lies_on_offset(&k, &sheet(made.surface.clone()), &target, tol).unwrap());
        let mut moved = made.surface.clone();
        let (rows, columns, _, _) = moved.array_sizes();
        for i in 0..rows {
            for j in 0..columns {
                let cp = moved.cpt_mut(i, j).unwrap();
                cp.z += 0.01 * cp.w;
            }
        }
        assert!(!lies_on_offset(&k, &sheet(moved), &target, tol).unwrap());
    }

    fn volume(k: &Kernel, b: &mut Brep) -> f64 {
        let store = AttributeStore::default();
        let attrs = crate::mass::integrator::properties::PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        crate::mass::integrator::properties::brep_volume(k, b, 1e-9, &attrs).unwrap()
    }

    #[test]
    fn moved_top_and_a_round_put_back_on_its_sharp_edge() {
        // The state after step 3 on the block's top front round: the sharp block, its
        // top front edge marked as the round's sharp edge, the top and front as the faces
        // it rolls on, the top to move.
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let top = face_where(&b, |p| (p.z - 20.0).abs() < 1e-6);
        let front = face_where(&b, |p| (p.y - 0.0).abs() < 1e-6);
        let sharp = edge_where(&b, |p| p.y.abs() < 1e-6 && (p.z - 20.0).abs() < 1e-6);
        FollowedBlendMark::add(&mut b, Some(EntityRef::Face(top)), MARK_MOVED).unwrap();
        FollowedBlendMark::add(&mut b, Some(EntityRef::Face(top)), MARK_SUPPORT).unwrap();
        FollowedBlendMark::add(&mut b, Some(EntityRef::Face(front)), MARK_SUPPORT + 1).unwrap();
        FollowedBlendMark::add(&mut b, Some(EntityRef::Edge(sharp)), MARK_SHARP).unwrap();
        let blends = [Followed {
            blend: None,
            rails: [None, None],
            rail_pieces: Vec::new(),
            solver: FilletSolverType::ConstRadius,
            size: 2.0,
            face_attrs: vec![Attribute::long(20001, 7, Behavior::Copy)],
            rail_attrs: [Vec::new(), Vec::new()],
            seam_attrs: Vec::new(),
            end_attrs: Vec::new(),
            end_across: Vec::new(),
            taken_off: true,
            corner_on: None,
            at: None,
            chamfer: false,
            held: false,
            at_corner: false,
            carried_on: [None; 2],
        }];
        let tol = b.tolerance();
        let mut ex = OffsetFacesExecutive::new();
        ex.move_faces(&mut k, &mut b, 1.0, tol).unwrap();
        ex.reblend(&mut k, &mut b, &blends).unwrap();
        OffsetFacesExecutive::restore(&k, &mut b, &blends).unwrap();
        FollowedBlendMark::remove_from_topology(&mut b).unwrap();

        // the block 21 high, its top front edge rounded r 2
        assert_eq!(b.face_list().len(), 7);
        let want = 60.0 * 40.0 * 21.0 - 60.0 * 4.0 * (1.0 - crate::math::PI / 4.0);
        let got = volume(&k, &mut b);
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "volume {got}, expected {want}"
        );
        // the new round stands for the old one
        let round = *b
            .face_list()
            .iter()
            .find(|&&f| !face_surface_is_plane(&b, f))
            .unwrap();
        let tag = b.find_attribute(EntityRef::Face(round), 20001).unwrap();
        assert_eq!(tag.long_value(), Some(7));
        assert!(b
            .attributed_entities()
            .iter()
            .all(|&e| FollowedBlendMark::on(&b, e).is_none()));
    }

    #[test]
    fn a_blend_whose_edge_is_gone_no_longer_fits() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let blends = [Followed {
            blend: None,
            rails: [None, None],
            rail_pieces: Vec::new(),
            solver: FilletSolverType::ConstRadius,
            size: 1.0,
            face_attrs: Vec::new(),
            rail_attrs: [Vec::new(), Vec::new()],
            seam_attrs: Vec::new(),
            end_attrs: Vec::new(),
            end_across: Vec::new(),
            taken_off: true,
            corner_on: None,
            at: None,
            chamfer: false,
            held: false,
            at_corner: false,
            carried_on: [None; 2],
        }];
        let mut ex = OffsetFacesExecutive::new();
        let e = ex.reblend(&mut k, &mut b, &blends).unwrap_err();
        assert_eq!(ex.refusal(), OffsetFacesRefusal::NoRoom);
        assert!(ex.reason().contains("no longer fits"), "{}", ex.reason());
        // the refusal is the error too, with the fork's `SM_ERR`
        assert_eq!(
            e.offset_failure(),
            Some(&OffsetFailure::FacesMoveRefused {
                refusal: OffsetFacesRefusal::NoRoom
            })
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.kind(), crate::error::ErrorKind::Unsupported);
        // decided from the marks themselves, not from an error the move caught
        assert!(e.cause().is_none());
    }

    /// A face move given no face, or a zero distance, is the caller's argument, with the
    /// fork's `SM_ERR_INVALID_INPUT`.
    #[test]
    fn a_move_of_no_face_or_by_nothing_is_invalid_input() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let top = face_where(&b, |p| (p.z - 10.0).abs() < 1e-6);
        for (faces, distance) in [(&[][..], 1.0), (&[top][..], 0.0)] {
            let mut ex = OffsetFacesExecutive::new();
            let e = ex
                .offset_faces(&mut k, &mut b, faces, distance)
                .unwrap_err();
            assert_eq!(
                e.offset_failure(),
                Some(&OffsetFailure::FaceMoveEmpty {
                    faces: faces.len(),
                    distance
                })
            );
            assert_eq!(e.upstream_status(), Some(SM_ERR_INVALID_INPUT));
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert_eq!(ex.refusal(), OffsetFacesRefusal::None);
        }
    }

    /// A followed blend handed in without its blend face (one taken off, though not marked
    /// so) is the caller's list, not one `collect` made, with the fork's `SM_ERR_NULL_POINTER`.
    #[test]
    fn a_followed_blend_without_its_face_is_invalid_input() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let mut blends = [Followed {
            blend: None,
            rails: [None, None],
            rail_pieces: Vec::new(),
            solver: FilletSolverType::ConstRadius,
            size: 1.0,
            face_attrs: Vec::new(),
            rail_attrs: [Vec::new(), Vec::new()],
            seam_attrs: Vec::new(),
            end_attrs: Vec::new(),
            end_across: Vec::new(),
            taken_off: false,
            corner_on: None,
            at: None,
            chamfer: false,
            held: false,
            at_corner: false,
            carried_on: [None; 2],
        }];
        let e = OffsetFacesExecutive::new()
            .keep_and_mark(&mut b, &mut blends)
            .unwrap_err();
        assert_eq!(
            e.offset_failure(),
            Some(&OffsetFailure::FollowedBlendIncomplete)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        let e = OffsetFacesExecutive::new()
            .take_off(&mut k, &mut b, &mut blends)
            .unwrap_err();
        assert_eq!(
            e.offset_failure(),
            Some(&OffsetFailure::FollowedBlendIncomplete)
        );
    }

    /// Blends put back whose bands overlap are refused as no room. The four vertical edges
    /// of a 14 x 6 x 10 post, blended again at r 3.5: each round's band on a 6 mm end face
    /// runs from its edge to its rail, r in from it, so past r = 3 (half the face) the two
    /// bands on each end face overlap (tangency-labs/solidcore#1073), and the bands' check
    /// (WR-542) refuses them before the post is edited. (Before that check ran by default,
    /// the default kernel built an open body here, refused after the stitch as not put
    /// back, WR-212.)
    #[test]
    fn a_put_back_whose_bands_overlap_is_refused() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 14.0, 6.0, 10.0).unwrap();
        // each vertical edge between an end face (support 0) and a side face (support 1)
        let ends = [0.0, 14.0].map(|x| face_where(&b, |p| (p.x - x).abs() < 1e-6));
        let sides = [0.0, 6.0].map(|y| face_where(&b, |p| (p.y - y).abs() < 1e-6));
        for (faces, code) in [(ends, MARK_SUPPORT), (sides, MARK_SUPPORT + 1)] {
            for f in faces {
                FollowedBlendMark::add(&mut b, Some(EntityRef::Face(f)), code).unwrap();
            }
        }
        for (x, y) in [(0.0, 0.0), (14.0, 0.0), (14.0, 6.0), (0.0, 6.0)] {
            let e = edge_where(&b, |p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6);
            FollowedBlendMark::add(&mut b, Some(EntityRef::Edge(e)), MARK_SHARP).unwrap();
        }
        let blends = [Followed {
            blend: None,
            rails: [None, None],
            rail_pieces: Vec::new(),
            solver: FilletSolverType::ConstRadius,
            size: 3.5,
            face_attrs: Vec::new(),
            rail_attrs: [Vec::new(), Vec::new()],
            seam_attrs: Vec::new(),
            end_attrs: Vec::new(),
            end_across: Vec::new(),
            taken_off: true,
            corner_on: None,
            at: None,
            chamfer: false,
            held: false,
            at_corner: false,
            carried_on: [None; 2],
        }];
        let mut ex = OffsetFacesExecutive::new();
        let result = ex.reblend(&mut k, &mut b, &blends);
        assert!(
            result.is_err(),
            "put back: {} faces, closed {:?}",
            b.face_list().len(),
            crate::topology::brep::p2::is_closed_manifold(&b)
        );
        assert_eq!(ex.refusal(), OffsetFacesRefusal::NoRoom);
        assert!(ex.reason().contains("no longer fits"), "{}", ex.reason());
        assert!(ex.reason().contains("inside the band"), "{}", ex.reason());
        assert_eq!(b.face_list().len(), 6);
        assert!(crate::topology::brep::p2::is_closed_manifold(&b).unwrap());
    }

    #[test]
    fn a_move_onto_the_offset_surface_lies_on_it() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let top = face_where(&b, |p| (p.z - 10.0).abs() < 1e-6);
        FollowedBlendMark::add(&mut b, Some(EntityRef::Face(top)), MARK_MOVED).unwrap();
        let tol = b.tolerance();
        let mut ex = OffsetFacesExecutive::new();
        ex.move_faces(&mut k, &mut b, -2.0, tol).unwrap();
        let got = volume(&k, &mut b);
        assert!((got - 800.0).abs() <= 1e-9 * 800.0, "volume {got}");
    }

    /// A 20 x 10 x 8 box whose top lies on the spline form of its plane: of the plane's own
    /// degree and one patch, or bicubic with a break inside each way (`refined`), and with the
    /// corner at its last parameters raised by `raised`.
    fn box_with_spline_top(k: &mut Kernel, refined: bool, raised: f64) -> (Brep, FaceId) {
        use crate::nurbs::srf_basic::Direction;
        use crate::nurbs::srf_tool::p1::insert_knots;
        use crate::nurbs::srf_tool::p2::elevate_degree;
        let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), 20.0, 10.0, 8.0).unwrap();
        let top = face_where(&b, |p| (p.z - 8.0).abs() < 1e-6);
        let plane = crate::topology::face::p2::surface(&b, top)
            .unwrap()
            .unwrap()
            .clone();
        let form = as_b_spline(k, &plane).unwrap().unwrap().into_owned();
        let mut net = form.gw_nurb().unwrap().clone();
        let (last_u, last_v, _, _) = net.array_sizes();
        net.cpt_mut(last_u, last_v).unwrap().z += raised;
        if refined {
            for along in [Direction::U, Direction::V] {
                net = elevate_degree(&net, 2, along).unwrap();
                let knots = match along {
                    Direction::U => net.u_knots(),
                    _ => net.v_knots(),
                };
                let (lo, hi) = (knots[0], knots[knots.len() - 1]);
                net = insert_knots(&net, &[lo + 0.375 * (hi - lo)], along).unwrap();
            }
        }
        let mut spline = Surface::from(
            crate::nurbs::b_spline_surface::p1::BSplineSurface::from_nurb(net, false),
        );
        spline.set_owner(plane.owner());
        b.face_mut(top).unwrap().surface = Some(spline);
        assert!(!face_surface_is_plane(&b, top));
        (b, top)
    }

    /// The top of a 20 x 10 x 8 box on a spline that is flat, or flat within the tolerance (a
    /// corner 1e-7 up), moves as a plane top does: 2 out gives 20 * 10 * 10 = 2000, 2 in
    /// 20 * 10 * 6 = 1200. Raised, the top is nowhere more than 1e-7 off that plane, so the
    /// volume is within 200 * 1e-7 = 2e-5. Before, all were refused as "moved no face onto its
    /// new surface" (tangency-labs/solidcraft#37916): the moved face is a plane, its target the
    /// offset of a spline.
    #[test]
    fn a_flat_face_on_a_spline_moves_as_a_plane_does() {
        for (refined, raised) in [(false, 0.0), (true, 0.0), (false, 1e-7), (true, 1e-7)] {
            for (d, want) in [(2.0, 2000.0), (-2.0, 1200.0)] {
                let mut k = Kernel::default();
                let (mut b, top) = box_with_spline_top(&mut k, refined, raised);
                let mut ex = OffsetFacesExecutive::new();
                ex.offset_faces(&mut k, &mut b, &[top], d)
                    .unwrap_or_else(|e| panic!("{refined} {raised:e} by {d}: {e}"));
                let got = volume(&k, &mut b);
                let within = 200.0 * raised + 1e-9 * want;
                assert!(
                    (got - want).abs() <= within,
                    "{refined} {raised:e} by {d}: volume {got}"
                );
            }
        }
    }

    /// A plane is on the offset of a flat spline only at its height: the top of the box moved
    /// out 2 stands at 10, and a plane 1e-4 above that is not on the target, nor is one turned
    /// about the target's middle, which meets it there.
    #[test]
    fn a_plane_off_the_offset_of_a_flat_spline_is_not_on_it() {
        use crate::surface::offset_surface::SS_UNKNOWN;
        let mut k = Kernel::default();
        let (b, top) = box_with_spline_top(&mut k, true, 0.0);
        let base = crate::topology::face::p2::surface(&b, top)
            .unwrap()
            .unwrap()
            .clone();
        let target = OffsetSurface::new(&k, 2.0, base, true, SS_UNKNOWN).unwrap();
        // the target's plane, its far corner `tilt` up and its near one `tilt` down, all `lift` up
        let at = |lift: f64, tilt: f64| {
            let domain = target
                .base_surface()
                .natural_uv_domain_with_nurb(&k)
                .unwrap();
            let corner = |u: f64, v: f64| {
                target
                    .base_surface()
                    .evaluate_point(&k, domain.evaluate(u, v))
                    .unwrap()
            };
            let up = Vec3::new(0.0, 0.0, 1.0);
            let o = corner(0.0, 0.0) + up * (2.0 + lift - tilt);
            let x = corner(1.0, 0.0) + up * (2.0 + lift + tilt) - o;
            let y = corner(0.0, 1.0) - corner(0.0, 0.0);
            let size = domain.size();
            let scale = crate::geom::vector2d::Vec2::new(x.length() / size.x, y.length() / size.y);
            let (x, y) = (x.unitize().unwrap(), y.unitize().unwrap());
            let origin = o - x * (domain.min().x * scale.x) - y * (domain.min().y * scale.y);
            Surface::from(Plane::new(origin, x, y, scale, &domain))
        };
        assert!(lies_on_offset(&k, &at(0.0, 0.0), &target, 1e-5).unwrap());
        assert!(!lies_on_offset(&k, &at(1e-4, 0.0), &target, 1e-5).unwrap());
        assert!(!lies_on_offset(&k, &at(0.0, 1e-4), &target, 1e-5).unwrap());
    }

    /// Two adjacent walls of a 10 mm box moved out 1 each grow into each other: each lies
    /// on its new plane past the extent of the wall it was offset from. They give the
    /// 11 x 11 x 10 box (tangency-labs/solidcraft#14412).
    #[test]
    fn adjacent_walls_moved_out_grow_onto_their_planes() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let x = face_where(&b, |p| (p.x - 10.0).abs() < 1e-6);
        let y = face_where(&b, |p| (p.y - 10.0).abs() < 1e-6);
        let mut ex = OffsetFacesExecutive::new();
        ex.offset_faces(&mut k, &mut b, &[x, y], 1.0).unwrap();
        let got = volume(&k, &mut b);
        assert!((got - 1210.0).abs() <= 1e-9 * 1210.0, "volume {got}");
    }

    /// Offset Face rebuilds every edge of the body, each new vertex taking the tolerance of
    /// the original vertex it stands for, not the larger of its edge's two ends: a corner
    /// of a 10 mm box given 1e-3 leaves the corners along its edges under 1e-3 when the
    /// bottom is moved down 1, twice (tangency-labs/solidcraft#17624: each offset spread a
    /// loose tolerance one edge further, until it reached past a short edge and the merge
    /// joined that edge's ends).
    #[test]
    fn a_rebuilt_vertex_keeps_its_own_tolerance() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let at = |b: &Brep, x: f64, y: f64, z: f64| {
            b.vertices()
                .ids()
                .find(|&v| {
                    let p = vertex::point(b, v).unwrap();
                    (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6 && (p.z - z).abs() < 1e-6
                })
                .unwrap()
        };
        let loose = at(&b, 10.0, 10.0, 10.0);
        vertex::set_tolerance(&mut b, loose, 1e-3, true, true).unwrap();
        assert!(vertex::tolerance(&b, at(&b, 0.0, 10.0, 10.0)).unwrap() < 1e-3);
        for step in 1..=2 {
            let level = -f64::from(step - 1);
            let bottom = face_where(&b, |p| (p.z - level).abs() < 1e-6);
            let mut ex = OffsetFacesExecutive::new();
            ex.offset_faces(&mut k, &mut b, &[bottom], 1.0).unwrap();
            let want = 1000.0 + 100.0 * f64::from(step);
            let got = volume(&k, &mut b);
            assert!((got - want).abs() <= 1e-9 * want, "volume {got}");
            for (x, y) in [(0.0, 10.0), (10.0, 0.0)] {
                let v = at(&b, x, y, 10.0);
                let t = vertex::tolerance(&b, v).unwrap();
                assert!(t < 1e-3, "after {step}: {t:e}");
            }
            assert!(vertex::tolerance(&b, at(&b, 10.0, 10.0, 10.0)).unwrap() >= 1e-3);
        }
    }

    /// A face lies on a plane however far it reaches past the extent the plane was made
    /// over: a cap grown along its cone, here the top of a 10 mm box against the plane of
    /// a 1 mm box's top at the same height.
    #[test]
    fn a_face_past_its_target_planes_extent_lies_on_it() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let small = create_box(&mut k, Point3::new(0.0, 0.0, 9.0), 1.0, 1.0, 1.0).unwrap();
        let top = face_where(&b, |p| (p.z - 10.0).abs() < 1e-6);
        let small_top = face_where(&small, |p| (p.z - 10.0).abs() < 1e-6);
        let plane = crate::topology::face::p2::surface(&small, small_top)
            .unwrap()
            .unwrap()
            .clone();
        assert!(on_target(&k, &b, top, std::slice::from_ref(&plane), 1e-6).unwrap());
        let bottom = face_where(&b, |p| p.z.abs() < 1e-6);
        assert!(!on_target(&k, &b, bottom, &[plane], 1e-6).unwrap());
    }

    /// A 42 x 44 x 56 block, its vertical edges rounded r 12 and its top rim rounded
    /// `rim` (tangency-labs/solidcore#3755).
    fn block_with_rim(k: &mut Kernel, rim: f64) -> Brep {
        let mut b = create_box(k, Point3::new(-21.0, -22.0, 0.0), 42.0, 44.0, 56.0).unwrap();
        let vertical: Vec<EdgeId> = [(-21.0, -22.0), (21.0, -22.0), (21.0, 22.0), (-21.0, 22.0)]
            .into_iter()
            .map(|(x, y)| edge_where(&b, |p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6))
            .collect();
        fillet_edges(k, &mut b, &vertical, 12.0, 1, 1, 1.0).unwrap();
        let rim_edges: Vec<EdgeId> = b
            .edges()
            .ids()
            .filter(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                [s, t]
                    .into_iter()
                    .flatten()
                    .all(|v| (vertex::point(&b, v).unwrap().z - 56.0).abs() < 1e-6)
            })
            .collect();
        assert_eq!(rim_edges.len(), 8);
        fillet_edges(k, &mut b, &rim_edges, rim, 1, 1, 1.0).unwrap();
        b
    }

    /// A rim rounded 2 over vertical rounds 5 (the #35366 box, 40 x 30 x 20): where the rim
    /// runs over a vertical round it turns the corner, a constant round of radius 2 whose
    /// rails are the edges it shares with the rim's straight rounds. Read across any of its
    /// edges, as a moved face's edge reaches it, no face is taken for a variable round: the
    /// reading forced along the other direction (its end arcs as rails, a radius law) is not
    /// a round that follows (reported on #33597; Draft refused such a body naming a variable
    /// round).
    #[test]
    fn a_rim_torus_over_a_larger_vertical_round_is_never_read_as_a_variable_round() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(-20.0, -15.0, -10.0), 40.0, 30.0, 20.0).unwrap();
        let vertical: Vec<EdgeId> = [(-20.0, -15.0), (20.0, -15.0), (20.0, 15.0), (-20.0, 15.0)]
            .into_iter()
            .map(|(x, y)| edge_where(&b, |p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6))
            .collect();
        fillet_edges(&mut k, &mut b, &vertical, 5.0, 1, 1, 1.0).unwrap();
        let rim: Vec<EdgeId> = b
            .edges()
            .ids()
            .filter(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                [s, t]
                    .into_iter()
                    .flatten()
                    .all(|v| (vertex::point(&b, v).unwrap().z - 10.0).abs() < 1e-6)
            })
            .collect();
        assert_eq!(rim.len(), 8);
        fillet_edges(&mut k, &mut b, &rim, 2.0, 1, 1, 1.0).unwrap();
        // every round of this body is constant (the planes and the rounds of 5 and of 2,
        // straight or turning a corner), so no face may read as a variable one
        let faces = b.face_list().to_vec();
        let options = IdentifyFilletOptions {
            tol_3d: 1e-6,
            tangency_tol_deg: TANGENCY_TOL_DEG,
            require_tangent: true,
            require_manifold: true,
            want_min_max_radii: false,
        };
        for &f in &faces {
            for e in face_edges(&b, f).unwrap() {
                let id = identify_along(&k, &mut b, f, e, &options).unwrap();
                assert!(
                    !(id.is_fillet && id.solver_type == 2),
                    "face {f:?} across {e:?}: read as a variable round: {id:?}"
                );
            }
        }
    }

    /// tangency-labs/solidcore#3755: the top of a block whose vertical rounds and top rim
    /// are rounded alike (ball corners), or nearly alike, moves up by 22 and the rim and
    /// the corners follow it. Only the prism part grows: V = V0 + 22 A, A the rounded
    /// rectangle's area 42 * 44 - (4 - pi) * 12^2.
    #[test]
    fn a_rim_with_ball_corners_follows_the_moved_top() {
        let area = 42.0 * 44.0 - (4.0 - crate::math::PI) * 144.0;
        for rim in [12.0, 11.9] {
            // (every upstream fix on, as SolidCraft runs the kernel)
            let mut k = Kernel::default();
            for name in crate::kernel::UpstreamFixes::NAMES {
                *k.fixes.flag_mut(name).unwrap() = true;
            }
            let mut b = block_with_rim(&mut k, rim);
            let faces = b.face_list().len();
            let v0 = volume(&k, &mut b);
            let top = face_where(&b, |p| (p.z - 56.0).abs() < 1e-6);
            let mut ex = OffsetFacesExecutive::new();
            let r = ex.offset_faces(&mut k, &mut b, &[top], 22.0);
            assert!(
                r.is_ok(),
                "rim {rim}: {r:?}, {:?}: {}",
                ex.refusal(),
                ex.reason
            );
            assert_eq!(b.face_list().len(), faces, "rim {rim}");
            let want = v0 + 22.0 * area;
            let got = volume(&k, &mut b);
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "rim {rim}: volume {got}, expected {want}"
            );
        }
    }

    /// A 42 x 44 x 56 block, its vertical edges rounded `vertical` and its top rim (all
    /// round) rounded `rim`, under every upstream fix (as SolidCraft runs the kernel).
    fn block_rounded(vertical: f64, rim: f64) -> (Kernel, Brep) {
        block_rounded_sized(42.0, 44.0, 56.0, vertical, rim)
    }

    /// A block `lx` x `ly` x `h` centred on the z axis, standing on z = 0, its vertical edges
    /// rounded `vertical`, then its top rim `rim` all round.
    fn block_rounded_sized(lx: f64, ly: f64, h: f64, vertical: f64, rim: f64) -> (Kernel, Brep) {
        let mut k = Kernel::default();
        for name in crate::kernel::UpstreamFixes::NAMES {
            *k.fixes.flag_mut(name).unwrap() = true;
        }
        let (x, y) = (lx / 2.0, ly / 2.0);
        let mut b = create_box(&mut k, Point3::new(-x, -y, 0.0), lx, ly, h).unwrap();
        let vertical_edges: Vec<EdgeId> = [(-x, -y), (x, -y), (x, y), (-x, y)]
            .into_iter()
            .map(|(x, y)| edge_where(&b, |p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6))
            .collect();
        fillet_edges(&mut k, &mut b, &vertical_edges, vertical, 1, 1, 1.0).unwrap();
        let rim_edges: Vec<EdgeId> = b
            .edges()
            .ids()
            .filter(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                [s, t]
                    .into_iter()
                    .flatten()
                    .all(|v| (vertex::point(&b, v).unwrap().z - h).abs() < 1e-6)
            })
            .collect();
        fillet_edges(&mut k, &mut b, &rim_edges, rim, 1, 1, 1.0).unwrap();
        (k, b)
    }

    /// A block `lx` x `ly` x `h` centred on the z axis, standing on z = 0, its vertical edges
    /// rounded `vertical`, then its top and bottom rims `rim` all round (torus corners where
    /// `rim` is below `vertical`).
    fn block_rounded_top_and_bottom(
        lx: f64,
        ly: f64,
        h: f64,
        vertical: f64,
        rim: f64,
    ) -> (Kernel, Brep) {
        let mut k = Kernel::default();
        for name in crate::kernel::UpstreamFixes::NAMES {
            *k.fixes.flag_mut(name).unwrap() = true;
        }
        let (x, y) = (lx / 2.0, ly / 2.0);
        let mut b = create_box(&mut k, Point3::new(-x, -y, 0.0), lx, ly, h).unwrap();
        let vertical_edges: Vec<EdgeId> = [(-x, -y), (x, -y), (x, y), (-x, y)]
            .into_iter()
            .map(|(x, y)| edge_where(&b, |p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6))
            .collect();
        fillet_edges(&mut k, &mut b, &vertical_edges, vertical, 1, 1, 1.0).unwrap();
        let rim_edges: Vec<EdgeId> = b
            .edges()
            .ids()
            .filter(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                let zs: Vec<f64> = [s, t]
                    .into_iter()
                    .flatten()
                    .map(|v| vertex::point(&b, v).unwrap().z)
                    .collect();
                zs.iter().all(|z| (z - h).abs() < 1e-6) || zs.iter().all(|z| z.abs() < 1e-6)
            })
            .collect();
        fillet_edges(&mut k, &mut b, &rim_edges, rim, 1, 1, 1.0).unwrap();
        (k, b)
    }

    /// Not in the fork: a 20 x 20 x 30 block, its vertical edges rounded R6 and its top and
    /// bottom rims R4 (torus corners), its top turned `deg` about the x axis through its
    /// middle, then moved out 2 by Offset Face and by Transform Face's move. The bottom,
    /// rounded all round, meets its rounds tangentially as a round does; the stretch took
    /// it, then the walls, for part of the cap, and moved the whole block by 2 along the
    /// turned normal: a valid solid of the same volume, reported as the move. And the
    /// take-off continues the vertical rounds up to the top: the turn left them over that
    /// box, so the top could not come off again. The bottom stays where it is, and the top
    /// moving 2 along its normal lifts each vertical column under it by 2 / cos(deg): V =
    /// V0 + 2 A / cos(deg), A = 400 - (4 - pi) 36 the block's rounded-square section.
    #[test]
    fn a_turned_top_moving_never_carries_off_a_bottom_rounded_all_round() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        let area = 400.0 - (4.0 - crate::math::PI) * 36.0;
        for deg in [15.0, 20.0, 30.0] {
            for transform in [false, true] {
                let (mut k, mut b) = block_rounded_top_and_bottom(20.0, 20.0, 30.0, 6.0, 4.0);
                let faces = b.face_list().len();
                let top = face_where(&b, |p| (p.z - 30.0).abs() < 1e-6);
                let th = f64::to_radians(deg);
                let turn =
                    FaceMotion::new(Vec3::ZERO, Vec3::new(0.0, 0.0, 30.0), Vec3::X, th).unwrap();
                let surface = transformed_face_surface(&k, &b, top, &turn)
                    .unwrap()
                    .unwrap();
                OffsetFacesExecutive::new()
                    .transform_following(&mut k, &mut b, top, &turn, surface)
                    .unwrap();
                let v0 = volume(&k, &mut b);
                let top = *b
                    .face_list()
                    .iter()
                    .find(|&&f| {
                        matches!(
                            crate::topology::face::p2::surface(&b, f).unwrap().map(Surface::kind),
                            Some(SurfaceKind::Plane(p)) if {
                                let n = p.evaluate_normal();
                                (n.z.abs() - det::cos(th)).abs() < 1e-9
                            }
                        )
                    })
                    .unwrap();
                let mut ex = OffsetFacesExecutive::new();
                let moved = if transform {
                    let n = Vec3::new(0.0, -det::sin(th), det::cos(th));
                    let motion = FaceMotion::new(n * 2.0, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
                    let surface = transformed_face_surface(&k, &b, top, &motion)
                        .unwrap()
                        .unwrap();
                    ex.transform_following(&mut k, &mut b, top, &motion, surface)
                } else {
                    ex.offset_faces(&mut k, &mut b, &[top], 2.0)
                };
                let lowest = b
                    .vertices()
                    .ids()
                    .map(|v| vertex::point(&b, v).unwrap().z)
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    lowest.abs() < 1e-9,
                    "{deg} deg: the bottom moved to {lowest}: {moved:?}"
                );
                assert!(moved.is_ok(), "{deg} deg, transform {transform}: {moved:?}");
                assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
                assert_eq!(b.face_list().len(), faces, "{deg} deg");
                let expected = v0 + 2.0 * area / det::cos(th);
                let v = volume(&k, &mut b);
                assert!(
                    ((v - expected) / expected).abs() < 1e-9,
                    "{deg} deg, transform {transform}: {v} against {expected}"
                );
            }
        }
    }

    /// Not in the fork: the block of
    /// [`a_turned_top_moving_never_carries_off_a_bottom_rounded_all_round`], one face moved
    /// out 2, then a face moved out 2 again. A move the rounds cannot follow (they end on
    /// the corners) moves the face with its rounds and corners as one piece, the faces
    /// round it grown along the move; the rounds so grown stay cylinders, so a second move
    /// can take them off again (refused before: a round grown as a B-spline cannot be
    /// continued exactly). Each move, the first and the second, grows the block by 2 times
    /// its section across the move: across z the rounded square, A = 400 - (4 - pi) 36; across x the 20 x 30 side
    /// less its four corners rounded R4, 600 - 4 (1 - pi/4) 16; across y after the top
    /// went up 2, the 20 x 32 side less the same corners.
    #[test]
    fn a_face_moves_again_after_it_moved_with_its_rounds() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        let corners = 4.0 * (1.0 - crate::math::PI / 4.0) * 16.0;
        let across_z = 400.0 - (4.0 - crate::math::PI) * 36.0;
        // (first face's middle, its normal, by Transform Face, second face's middle, its
        // normal, the second move's section); the first move's section is that across its
        // normal
        let cases = [
            (
                Vec3::new(10.0, 0.0, 15.0),
                Vec3::X,
                false,
                Vec3::new(12.0, 0.0, 15.0),
                Vec3::X,
                600.0 - corners,
            ),
            (
                Vec3::new(10.0, 0.0, 15.0),
                Vec3::X,
                true,
                Vec3::new(12.0, 0.0, 15.0),
                Vec3::X,
                600.0 - corners,
            ),
            (
                Vec3::new(0.0, 0.0, 30.0),
                Vec3::Z,
                true,
                Vec3::new(0.0, 0.0, 32.0),
                Vec3::Z,
                across_z,
            ),
            (
                Vec3::ZERO,
                -Vec3::Z,
                false,
                Vec3::new(0.0, 0.0, 30.0),
                Vec3::Z,
                across_z,
            ),
            (
                Vec3::new(0.0, 0.0, 30.0),
                Vec3::Z,
                true,
                Vec3::new(0.0, 10.0, 15.0),
                Vec3::Y,
                640.0 - corners,
            ),
        ];
        for (c1, n1, transform, c2, n2, section) in cases {
            let (mut k, mut b) = block_rounded_top_and_bottom(20.0, 20.0, 30.0, 6.0, 4.0);
            let v0 = volume(&k, &mut b);
            let first = face_where(&b, |p| (p - c1).dot(n1).abs() < 1e-6);
            let moved = if transform {
                let motion = FaceMotion::new(n1 * 2.0, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
                let surface = transformed_face_surface(&k, &b, first, &motion)
                    .unwrap()
                    .unwrap();
                OffsetFacesExecutive::new()
                    .transform_following(&mut k, &mut b, first, &motion, surface)
            } else {
                OffsetFacesExecutive::new().offset_faces(&mut k, &mut b, &[first], 2.0)
            };
            assert!(moved.is_ok(), "{c1:?} first: {moved:?}");
            let v1 = volume(&k, &mut b);
            let first_section = if n1.z == 0.0 {
                600.0 - corners
            } else {
                across_z
            };
            let expected = v0 + 2.0 * first_section;
            assert!(
                ((v1 - expected) / expected).abs() < 1e-9,
                "{c1:?} first: {v1} against {expected}"
            );
            let second = face_where(&b, |p| (p - c2).dot(n2).abs() < 1e-6);
            let moved = OffsetFacesExecutive::new().offset_faces(&mut k, &mut b, &[second], 2.0);
            assert!(moved.is_ok(), "{c1:?} then {c2:?}: {moved:?}");
            assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
            let expected = v1 + 2.0 * section;
            let v = volume(&k, &mut b);
            assert!(
                ((v - expected) / expected).abs() < 1e-9,
                "{c1:?} then {c2:?}: {v} against {expected}"
            );
        }
    }

    /// Not in the fork: a 20 x 20 x 40 block, its vertical edges and its top rim rounded R6
    /// (ball corners, a side only 8 wide between its rounds), its top first turned `deg`
    /// about the x axis through its middle with the rim following (none for 0), then its side
    /// x = 10 moved out 2, by Offset Face and by Transform Face's move. The side's rounds and
    /// corners move with it, the rounds the turn put back included (their surfaces run past
    /// their rails). The section across x is the 20 x 40 trapezoid less its two top corners
    /// rounded R6, whose angles the turn makes 90 - deg and 90 + deg; a corner of angle a
    /// rounded R loses R^2 (cot(a/2) - (pi - a)/2). V = V0 + 2 * the section.
    #[test]
    fn a_side_moves_with_its_rounds_after_the_top_is_turned() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        let r: f64 = 6.0;
        let corner = |a: f64| r * r * (1.0 / det::tan(a / 2.0) - (crate::math::PI - a) / 2.0);
        for deg in [0.0, 5.0, 16.0, 40.0, 45.0] {
            for transform in [false, true] {
                let (mut k, mut b) = block_rounded_sized(20.0, 20.0, 40.0, r, r);
                let faces = b.face_list().len();
                if deg > 0.0 {
                    let top = face_where(&b, |p| (p.z - 40.0).abs() < 1e-6);
                    let turn = FaceMotion::new(
                        Vec3::ZERO,
                        Vec3::new(0.0, 0.0, 40.0),
                        Vec3::new(1.0, 0.0, 0.0),
                        f64::to_radians(deg),
                    )
                    .unwrap();
                    let surface = transformed_face_surface(&k, &b, top, &turn)
                        .unwrap()
                        .unwrap();
                    OffsetFacesExecutive::new()
                        .transform_following(&mut k, &mut b, top, &turn, surface)
                        .unwrap();
                }
                let v0 = volume(&k, &mut b);
                let side = face_where(&b, |p| (p.x - 10.0).abs() < 1e-6);
                let mut ex = OffsetFacesExecutive::new();
                let moved = if transform {
                    let motion =
                        FaceMotion::new(Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)
                            .unwrap();
                    let surface = transformed_face_surface(&k, &b, side, &motion)
                        .unwrap()
                        .unwrap();
                    ex.transform_following(&mut k, &mut b, side, &motion, surface)
                } else {
                    ex.offset_faces(&mut k, &mut b, &[side], 2.0)
                };
                assert!(moved.is_ok(), "{deg} deg, transform {transform}: {moved:?}");
                assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
                assert_eq!(b.face_list().len(), faces, "{deg} deg");
                let th = f64::to_radians(deg);
                let half = crate::math::PI / 2.0;
                let section = 20.0 * 40.0 - corner(half - th) - corner(half + th);
                let expected = v0 + 2.0 * section;
                let v = volume(&k, &mut b);
                assert!(
                    ((v - expected) / expected).abs() < 1e-9,
                    "{deg} deg, transform {transform}: {v} against {expected}"
                );
            }
        }
    }

    /// Not in the fork: the block of [`a_side_moves_with_its_rounds_after_the_top_is_turned`]
    /// (20 x 20 x 40, vertical edges and top rim rounded R6, ball corners), its top turned
    /// `deg` about the x axis through its middle by Transform Face with the rim following,
    /// then moved out 2 along its normal, by Offset Face and by Transform Face's move. The
    /// turn grows the vertical rounds past their surfaces; they stay cylinders, so a turn of
    /// 20 or 30 degrees is no longer refused (the rim was judged against a spline) and the
    /// turned top moves again (refused before: its rounds could not be continued exactly).
    /// Every round stays a cylinder and every corner a ball. Moving the top 2 along its
    /// normal lifts each vertical column under it by 2 / cos(deg), the rim and its corners
    /// moving up with it unchanged: V = V0 + 2 A / cos(deg), A = 400 - (4 - pi) 36 the
    /// block's rounded-square section.
    #[test]
    fn the_top_turns_with_its_rounds_and_then_moves() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        let kinds = |b: &Brep| -> Vec<&'static str> {
            let mut kinds: Vec<&'static str> = b
                .face_list()
                .iter()
                .map(|&f| {
                    match crate::topology::face::p2::surface(b, f)
                        .unwrap()
                        .map(Surface::kind)
                    {
                        Some(SurfaceKind::Plane(_)) => "plane",
                        Some(SurfaceKind::Cone(c)) if c.cylinder || c.semi_angle_deg == 0.0 => {
                            "cylinder"
                        }
                        Some(SurfaceKind::BallPatch(_)) => "ball",
                        Some(s)
                            if crate::surface::procedural_blend::exact::revolved_circle_torus(
                                crate::topology::face::p2::surface(b, f).unwrap().unwrap(),
                            )
                            .unwrap()
                            .is_some_and(|(_, _, major, _)| major.abs() < 1e-9)
                                && !matches!(s, SurfaceKind::BSpline(_)) =>
                        {
                            "ball"
                        }
                        _ => "other",
                    }
                })
                .collect();
            kinds.sort_unstable();
            kinds
        };
        let expected_kinds = [["ball"; 4].as_slice(), &["cylinder"; 8], &["plane"; 6]].concat();
        let area = 400.0 - (4.0 - crate::math::PI) * 36.0;
        for deg in [5.0, 20.0, 30.0, 45.0] {
            for transform in [false, true] {
                let (mut k, mut b) = block_rounded_sized(20.0, 20.0, 40.0, 6.0, 6.0);
                let faces = b.face_list().len();
                let top = face_where(&b, |p| (p.z - 40.0).abs() < 1e-6);
                let th = f64::to_radians(deg);
                let turn = FaceMotion::new(
                    Vec3::ZERO,
                    Vec3::new(0.0, 0.0, 40.0),
                    Vec3::new(1.0, 0.0, 0.0),
                    th,
                )
                .unwrap();
                let surface = transformed_face_surface(&k, &b, top, &turn)
                    .unwrap()
                    .unwrap();
                let turned = OffsetFacesExecutive::new()
                    .transform_following(&mut k, &mut b, top, &turn, surface);
                assert!(turned.is_ok(), "{deg} deg turn: {turned:?}");
                assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
                assert_eq!(kinds(&b), expected_kinds, "{deg} deg turn");
                let v0 = volume(&k, &mut b);
                // the turned top: the plane whose normal leans `deg` from z
                let top = *b
                    .face_list()
                    .iter()
                    .find(|&&f| {
                        matches!(
                            crate::topology::face::p2::surface(&b, f).unwrap().map(Surface::kind),
                            Some(SurfaceKind::Plane(p)) if {
                                let n = p.evaluate_normal();
                                (n.z.abs() - det::cos(th)).abs() < 1e-9
                            }
                        )
                    })
                    .unwrap();
                let mut ex = OffsetFacesExecutive::new();
                let moved = if transform {
                    // up the turned normal (0, -sin, cos) by 2
                    let n = Vec3::new(0.0, -det::sin(th), det::cos(th));
                    let motion = FaceMotion::new(n * 2.0, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
                    let surface = transformed_face_surface(&k, &b, top, &motion)
                        .unwrap()
                        .unwrap();
                    ex.transform_following(&mut k, &mut b, top, &motion, surface)
                } else {
                    // (refused, once more beside the cylinders, as `solidcore-ops` asks)
                    let before = b.clone_standing_for_self().unwrap();
                    ex.offset_faces(&mut k, &mut b, &[top], 2.0)
                        .or_else(|first| {
                            b = before;
                            ex.offset_faces_on_cylinders(&mut k, &mut b, &[top], 2.0)?
                                .ok_or(first)
                        })
                };
                assert!(moved.is_ok(), "{deg} deg, transform {transform}: {moved:?}");
                assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
                assert_eq!(b.face_list().len(), faces, "{deg} deg");
                assert_eq!(
                    kinds(&b),
                    expected_kinds,
                    "{deg} deg, transform {transform}"
                );
                let expected = v0 + 2.0 * area / det::cos(th);
                let v = volume(&k, &mut b);
                assert!(
                    ((v - expected) / expected).abs() < 1e-9,
                    "{deg} deg, transform {transform}: {v} against {expected}"
                );
            }
        }
    }

    /// The block's side x = 21 moved by `d` grows the body by `d` times its section across
    /// x: the 44 x 56 rectangle less its two top corners rounded `rim`,
    /// `44 * 56 - 2 (1 - pi/4) rim^2`.
    fn side_section(rim: f64) -> f64 {
        44.0 * 56.0 - 2.0 * (1.0 - crate::math::PI / 4.0) * rim * rim
    }

    /// Not in the fork: the side of a block whose vertical edges are rounded R12 and whose top
    /// rim is rounded all round moves out 22 and in 5, its vertical rounds, its side rim and
    /// its two corner patches (balls for an R12 rim, tori for R11.9 and R5) moving with it.
    /// The rounds on the side end on the corner patches, which do not touch it, so they cannot
    /// come off; the side is stretched instead. Every face stays: V = V0 + d * the section.
    /// Not in the fork: a move both constructions build is the stretch, chosen from the
    /// geometry before either is built (the maintainers' ruling on #33987): the top of a
    /// 42 x 44 x 56 block, its vertical edges R12 and its top rim R12 or R6 all round, raised
    /// 5. Every face round the top's rim is the same surface after the translation, so the
    /// top and its rim move as one piece: no blend is taken off (none followed), every face
    /// keeps its identity, and the block grows by 5 times its section, V = V0 + 5 A, A = 42 x
    /// 44 - (4 - pi) 144. Before, Offset Face took the rim off and put it back.
    #[test]
    fn a_top_whose_rim_every_neighbour_keeps_moves_as_one_piece_before_any_edit() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        let section = 42.0 * 44.0 - (4.0 - std::f64::consts::PI) * 144.0;
        for rim in [12.0, 6.0] {
            for transform in [false, true] {
                let what = if transform {
                    "Transform Face"
                } else {
                    "Offset Face"
                };
                let (mut k, mut b) = block_rounded(12.0, rim);
                let faces = b.face_list().to_vec();
                let v0 = volume(&k, &mut b);
                let top = face_where(&b, |p| (p.z - 56.0).abs() < 1e-6);
                let mut ex = OffsetFacesExecutive::new();
                let r = if transform {
                    let motion =
                        FaceMotion::new(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0)
                            .unwrap();
                    let surface = transformed_face_surface(&k, &b, top, &motion)
                        .unwrap()
                        .unwrap();
                    ex.transform_following(&mut k, &mut b, top, &motion, surface)
                } else {
                    ex.offset_faces(&mut k, &mut b, &[top], 5.0)
                };
                assert!(r.is_ok(), "{what} rim {rim}: {r:?}");
                assert_eq!(
                    ex.followed_blends(),
                    0,
                    "{what} rim {rim}: no blend taken off"
                );
                assert_eq!(b.face_list(), faces, "{what} rim {rim}: every face kept");
                let want = v0 + 5.0 * section;
                let got = volume(&k, &mut b);
                assert!(
                    (got - want).abs() <= 1e-9 * want,
                    "{what} rim {rim}: volume {got}, expected {want}"
                );
            }
        }
    }

    #[test]
    fn a_side_under_a_rim_rounded_all_round_moves_with_its_rounds_and_corners() {
        for rim in [12.0, 11.9, 5.0] {
            for d in [22.0, -5.0] {
                let (mut k, mut b) = block_rounded(12.0, rim);
                let faces = b.face_list().len();
                let v0 = volume(&k, &mut b);
                let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
                let mut ex = OffsetFacesExecutive::new();
                let r = ex.offset_faces(&mut k, &mut b, &[side], d);
                assert!(
                    r.is_ok(),
                    "rim {rim} d {d}: {r:?}, {:?}: {}",
                    ex.refusal(),
                    ex.reason
                );
                assert_eq!(b.face_list().len(), faces, "rim {rim} d {d}");
                assert!(
                    b.face_list().contains(&side),
                    "rim {rim} d {d}: the side is kept"
                );
                let want = v0 + d * side_section(rim);
                let got = volume(&k, &mut b);
                assert!(
                    (got - want).abs() <= 1e-9 * want,
                    "rim {rim} d {d}: volume {got}, expected {want}"
                );
            }
        }
    }

    /// The edge uses of `b` that have no trim curve, with their faces.
    fn untrimmed_uses(b: &Brep) -> Vec<(FaceId, EdgeuseId)> {
        let mut out = Vec::new();
        for &f in b.face_list() {
            for lu in crate::topology::face::p4::upward_loopuses(b, f, false, None).unwrap() {
                for eu in crate::topology::loopuse::edgeuses(b, lu, None, None).unwrap() {
                    if crate::topology::edgeuse::p1::uv_trim_curve(b, eu)
                        .unwrap()
                        .0
                        .is_none()
                    {
                        out.push((f, eu));
                    }
                }
            }
        }
        out
    }

    /// Not in the fork: a ring face grows along the stretch by the reach its moved boundary
    /// needs, with no fixed share of the move: every point of the cap moves by `t`, so it
    /// lies within `|t|` of a point of the face, plus the face's boundary's own stand-off
    /// from its surface (the largest tolerance of its vertices and edges, `tau`). The
    /// surface grows on both of its sides that `t` crosses; the face's trims keep only what
    /// the moved boundary reaches. The bottom of the block rounded R12 with an R5 rim, x from
    /// -21 to 21, its side x = 21 moved out 5: its surface grows on each side along x by
    /// `5 + tau` (before, by 5.0501: a share of the move and ten body tolerances more).
    #[test]
    fn a_ring_face_grows_by_the_reach_its_moved_boundary_needs() {
        use crate::math::Point2;
        let (mut k, mut b) = block_rounded(12.0, 5.0);
        let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
        let bottom = face_where(&b, |p| p.z.abs() < 1e-6);
        let along_x = |k: &Kernel, b: &Brep| {
            let s = crate::topology::face::p2::surface(b, bottom)
                .unwrap()
                .unwrap()
                .clone();
            let n = s.natural_uv_domain_with_nurb(k).unwrap();
            let xs: Vec<f64> = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
                .iter()
                .map(|&(u, v)| {
                    let q = n.evaluate(u, v);
                    s.evaluate_point(k, Point2::new(q.x, q.y)).unwrap().x
                })
                .collect();
            let lo = xs.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            (lo, hi)
        };
        let mut tau = 0.0_f64;
        for v in crate::topology::face::p4::vertices(&b, bottom, None, false, None).unwrap() {
            tau = tau.max(b.vertex(v).unwrap().tolerance);
        }
        for e in face_edges(&b, bottom).unwrap() {
            tau = tau.max(b.edge(e).unwrap().tolerance);
        }
        let (lo0, hi0) = along_x(&k, &b);
        let tol = b.tolerance();
        let plan = stretch::plan(&k, &mut b, side, Vec3::new(5.0, 0.0, 0.0), tol)
            .unwrap()
            .unwrap();
        assert!(stretch::apply(&mut k, &mut b, &plan).unwrap());
        let (lo, hi) = along_x(&k, &b);
        let want = 5.0 + tau;
        for (grown, side) in [(hi - hi0, "x max"), (lo0 - lo, "x min")] {
            assert!(
                (grown - want).abs() <= 1e-9,
                "{side}: grown by {grown}, the reach is {want}"
            );
        }
    }

    /// Not in the fork: an executive used again after a refusal reports the move that
    /// built, not the one refused before it. The side of the block rounded R12 with an R5 rim
    /// moved in by 11 through a blind bore is refused (a refusal and a reason); moved in by
    /// 5.9 by Transform Face, then by Offset Face, each a stretch, it builds with no refusal,
    /// no reason and no blend followed: a stretch takes no blend off, the rounds move with
    /// the side.
    #[test]
    fn an_executive_used_again_reports_the_stretch_that_built() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        let bored = |k: &mut Kernel| {
            let (_, b) = block_rounded(12.0, 5.0);
            let along_x = crate::geom::axis2_placement::Axis2Placement::new(
                Point3::new(-22.0, 0.0, 28.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            );
            let bore = crate::primitive::api_primitives::create_cylinder_on(k, &along_x, 2.0, 37.0)
                .unwrap();
            boolean_difference(k, b, bore).unwrap()
        };
        for transform in [true, false] {
            let (mut k, _) = block_rounded(12.0, 5.0);
            let mut b = bored(&mut k);
            let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
            let mut ex = OffsetFacesExecutive::new();
            assert!(ex.offset_faces(&mut k, &mut b, &[side], -11.0).is_err());
            assert!(!ex.reason().is_empty(), "the refusal names its reason");
            let r = if transform {
                let motion =
                    FaceMotion::new(Vec3::new(-5.9, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
                let surface = transformed_face_surface(&k, &b, side, &motion)
                    .unwrap()
                    .unwrap();
                ex.transform_following(&mut k, &mut b, side, &motion, surface)
            } else {
                ex.offset_faces(&mut k, &mut b, &[side], -5.9)
            };
            let what = if transform {
                "Transform Face"
            } else {
                "Offset Face"
            };
            assert!(r.is_ok(), "{what}: {r:?}");
            assert_eq!(ex.refusal(), OffsetFacesRefusal::None, "{what}");
            assert!(ex.reason().is_empty(), "{what}: {}", ex.reason());
            assert_eq!(ex.followed_blends(), 0, "{what}");
        }
    }

    /// Not in the fork: the side x = 21 of the block rounded R12 with an R5 rim, with a blind
    /// bore r 2 drilled along x from the opposite side (x = -21) to x = 15 at y = 0, z = 28,
    /// moved in by 11 to x = 10, would cut the bore: the moved side would have to open into
    /// it, which the stretch (every face kept, nothing intersected) cannot build. The bore
    /// opens only in the opposite side, outside the stretch, so no face the stretch makes
    /// again shows the crossing. The move is refused, not returned as a body whose side
    /// passes through the bore (the check's region test, Brep test 8, finds the crossing).
    /// Moved in by 5.9 to x = 15.1, short of the bore's end, it builds: V = V0 - 5.9 times
    /// the side's section, the bore unchanged. The same with a closed void (the box x 12 to
    /// 16, y -3 to 3, z 15 to 25, a shell of its own): moved in by 7 the side would cut it,
    /// refused; moved in by 3 it builds, V = V0 - 3 times the section.
    #[test]
    fn a_stretch_never_carries_the_side_through_a_bore() {
        use crate::boolean::api_brep::boolean_difference;
        let (mut k, b) = block_rounded(12.0, 5.0);
        let along_x = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::new(-22.0, 0.0, 28.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let bore =
            crate::primitive::api_primitives::create_cylinder_on(&mut k, &along_x, 2.0, 37.0)
                .unwrap();
        let mut b = boolean_difference(&mut k, b, bore).unwrap();
        let v0 = volume(&k, &mut b);
        let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
        let mut ex = OffsetFacesExecutive::new();
        let r = ex.offset_faces(&mut k, &mut b, &[side], -11.0);
        let v = if r.is_ok() { volume(&k, &mut b) } else { v0 };
        assert!(
            r.is_err(),
            "the side moved through the bore: volume {v}, {v0} before"
        );
        let short = ex.offset_faces(&mut k, &mut b, &[side], -5.9);
        assert!(short.is_ok(), "short of the bore: {short:?}");
        let want = v0 - 5.9 * side_section(5.0);
        let got = volume(&k, &mut b);
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "short of the bore: volume {got}, expected {want}"
        );
        let (mut k, b) = block_rounded(12.0, 5.0);
        let void = create_box(&mut k, Point3::new(12.0, -3.0, 15.0), 4.0, 6.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, b, void).unwrap();
        let v0 = volume(&k, &mut b);
        let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
        let mut ex = OffsetFacesExecutive::new();
        let through = ex.offset_faces(&mut k, &mut b, &[side], -7.0);
        assert!(through.is_err(), "the side moved through the void");
        let short = ex.offset_faces(&mut k, &mut b, &[side], -3.0);
        assert!(short.is_ok(), "short of the void: {short:?}");
        let want = v0 - 3.0 * side_section(5.0);
        let got = volume(&k, &mut b);
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "short of the void: volume {got}, expected {want}"
        );
    }

    /// Not in the fork: a stretch whose moved vertex stands off its edges by three times its
    /// tolerance (a gap the exact translation never makes) is refused, not accepted by
    /// raising the vertex's tolerance to cover the gap: the stretch moves every point by one
    /// exact translation, so a gap it would need a larger tolerance for is a wrong body.
    #[test]
    fn a_stretch_never_raises_a_tolerance_to_cover_a_gap() {
        let (mut k, mut b) = block_rounded(12.0, 5.0);
        let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
        let tol = b.tolerance();
        let plan = stretch::plan(&k, &mut b, side, Vec3::new(5.0, 0.0, 0.0), tol)
            .unwrap()
            .unwrap();
        let v = crate::topology::face::p4::vertices(&b, side, None, false, None).unwrap()[0];
        let before = vertex_tolerances(&b);
        let gap = 3.0 * before[&v];
        let p = b.vertex(v).unwrap().point;
        b.vertex_mut(v).unwrap().point = p + Vec3::new(0.0, 0.0, gap);
        let applied = stretch::apply(&mut k, &mut b, &plan).unwrap();
        let after = vertex_tolerances(&b);
        let grown: Vec<_> = after
            .iter()
            .filter(|(w, t)| before.get(w).is_some_and(|was| *t > was))
            .collect();
        assert!(
            !applied || grown.is_empty(),
            "applied with grown tolerances: {grown:?}"
        );
    }

    /// Each vertex of `b` with its tolerance.
    fn vertex_tolerances(b: &Brep) -> BTreeMap<VertexId, f64> {
        b.vertex_list()
            .iter()
            .map(|&v| (v, b.vertex(v).unwrap().tolerance))
            .collect()
    }

    /// Not in the fork: a face moved with its rounds as a stretch, or a turned top whose
    /// rounds are put back on their cylinders, keeps the trim of every edge use, also on the
    /// faces outside the moved set (the side opposite a moved side shares an edge with the
    /// bottom that grows), and no vertex's tolerance grows: the stretch moves every point
    /// by the same exact translation, and the cylinder holds the same points as the spline
    /// it replaces, so each rebuilt trim meets its vertices within the tolerance they had.
    #[test]
    fn a_stretch_keeps_every_trim_and_every_vertex_tolerance() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        let check = |b: &Brep, before: &BTreeMap<VertexId, f64>, what: &str| {
            assert!(
                untrimmed_uses(b).is_empty(),
                "{what}: edge uses without a trim: {:?}",
                untrimmed_uses(b)
            );
            for (v, tol) in vertex_tolerances(b) {
                if let Some(&was) = before.get(&v) {
                    assert!(tol <= was, "{what}: vertex {v:?} tolerance {was} -> {tol}");
                }
            }
        };
        for rim in [12.0, 11.9, 5.0] {
            for d in [22.0, -5.0] {
                let (mut k, mut b) = block_rounded(12.0, rim);
                assert!(untrimmed_uses(&b).is_empty(), "rim {rim}: the input");
                let before = vertex_tolerances(&b);
                let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
                let r = OffsetFacesExecutive::new().offset_faces(&mut k, &mut b, &[side], d);
                assert!(r.is_ok(), "rim {rim} d {d}: {r:?}");
                check(&b, &before, &format!("side, rim {rim} d {d}"));
            }
        }
        for deg in [5.0, 30.0] {
            let (mut k, mut b) = block_rounded_sized(20.0, 20.0, 40.0, 6.0, 6.0);
            let before = vertex_tolerances(&b);
            let top = face_where(&b, |p| (p.z - 40.0).abs() < 1e-6);
            let turn = FaceMotion::new(
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, 40.0),
                Vec3::new(1.0, 0.0, 0.0),
                f64::to_radians(deg),
            )
            .unwrap();
            let surface = transformed_face_surface(&k, &b, top, &turn)
                .unwrap()
                .unwrap();
            let r = OffsetFacesExecutive::new()
                .transform_following(&mut k, &mut b, top, &turn, surface);
            assert!(r.is_ok(), "{deg} deg turn: {r:?}");
            check(&b, &before, &format!("top turned {deg} deg"));
        }
    }

    /// Not in the fork: Transform Face's move of the same side by (22, 0, 0) and (-5, 0, 0)
    /// with its rounds following is the stretch above, the same closed form.
    #[test]
    fn a_side_translated_with_its_rounds_following_is_the_stretch() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        for d in [22.0, -5.0] {
            let (mut k, mut b) = block_rounded(12.0, 5.0);
            let v0 = volume(&k, &mut b);
            let side = face_where(&b, |p| (p.x - 21.0).abs() < 1e-6);
            let motion = FaceMotion::new(
                Vec3::new(d, 0.0, 0.0),
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, 1.0),
                0.0,
            )
            .unwrap();
            let surface = transformed_face_surface(&k, &b, side, &motion)
                .unwrap()
                .unwrap();
            let mut ex = OffsetFacesExecutive::new();
            let r = ex.transform_following(&mut k, &mut b, side, &motion, surface);
            assert!(r.is_ok(), "d {d}: {r:?}, {:?}: {}", ex.refusal(), ex.reason);
            let want = v0 + d * side_section(5.0);
            let got = volume(&k, &mut b);
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "d {d}: volume {got}, expected {want}"
            );
        }
    }

    /// A 40 x 30 x `height` box with its top edge at y = 0 rounded 3.
    fn box_one_top_round(k: &mut Kernel, height: f64) -> Brep {
        let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, height).unwrap();
        let e = edge_where(&b, |p| p.y.abs() < 1e-6 && (p.z - height).abs() < 1e-6);
        fillet_edges(k, &mut b, &[e], 3.0, 1, 1, 1.0).unwrap();
        b
    }

    /// Not in the fork: the top of the box 40 x 30 x 20 with one top edge rounded 3 and a hole
    /// r 1.5 along y at x = 20, z = 15, moved down 2. The round comes down onto the hole (z 15
    /// to 18 on the front, the hole up to 16.5), so the hole's rim runs onto it: no stretch, but
    /// the ordinary edit builds it. The result is the box modelled 18 high with the same round
    /// and hole.
    #[test]
    fn a_round_moved_onto_a_hole_is_the_ordinary_edit() {
        use crate::boolean::api_brep::boolean_difference;
        let drilled = |k: &mut Kernel, height: f64| {
            let b = box_one_top_round(k, height);
            let along_y = crate::geom::axis2_placement::Axis2Placement::new(
                Point3::new(20.0, -10.0, 15.0),
                Vec3::new(0.0, 0.0, 1.0),
                Vec3::new(1.0, 0.0, 0.0),
            );
            let drill =
                crate::primitive::api_primitives::create_cylinder_on(k, &along_y, 1.5, 60.0)
                    .unwrap();
            boolean_difference(k, b, drill).unwrap()
        };
        let mut k = Kernel::default();
        let mut want = drilled(&mut k, 18.0);
        let mut b = drilled(&mut k, 20.0);
        let top = face_where(&b, |p| (p.z - 20.0).abs() < 1e-6);
        let mut ex = OffsetFacesExecutive::new();
        let r = ex.offset_faces(&mut k, &mut b, &[top], -2.0);
        assert!(r.is_ok(), "{r:?}, {:?}: {}", ex.refusal(), ex.reason());
        assert_eq!(b.face_list().len(), want.face_list().len());
        let (got, want) = (volume(&k, &mut b), volume(&k, &mut want));
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "volume {got}, expected {want}"
        );
    }

    /// Not in the fork: the floor of a pocket 14 x 10 at z = 5 in a box 60 x 50 x 20, two of
    /// its edges rounded 1.5. Moved down by 4 it stays in the box and the rounds move with it:
    /// V = V0 - 4 * 14 * 10. Moved down by 5.5 it would leave through the bottom, where the
    /// pocket's walls cross the bottom face: refused, and the body stays as it was.
    #[test]
    fn a_pocket_floor_never_leaves_through_the_bottom() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        for (d, builds) in [(-4.0, true), (-5.5, false)] {
            let mut k = Kernel::default();
            let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 50.0, 20.0).unwrap();
            let tool = create_box(&mut k, Point3::new(17.0, 20.0, 5.0), 14.0, 10.0, 30.0).unwrap();
            let mut b = boolean_difference(&mut k, b, tool).unwrap();
            let on_floor = |p: Point3| (p.z - 5.0).abs() < 1e-6;
            let front = edge_where(&b, |p| on_floor(p) && (p.y - 20.0).abs() < 1e-6);
            let right = edge_where(&b, |p| on_floor(p) && (p.x - 31.0).abs() < 1e-6);
            fillet_edges(&mut k, &mut b, &[front, right], 1.5, 1, 1, 1.0).unwrap();
            let v0 = volume(&k, &mut b);
            let floor = face_where(&b, on_floor);
            let motion = FaceMotion::new(Vec3::new(0.0, 0.0, d), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
            let surface = transformed_face_surface(&k, &b, floor, &motion)
                .unwrap()
                .unwrap();
            let mut ex = OffsetFacesExecutive::new();
            let r = ex.transform_following(&mut k, &mut b, floor, &motion, surface);
            let got = volume(&k, &mut b);
            assert_eq!(r.is_ok(), builds, "d {d}: {r:?}, volume {got}, {v0} before");
            let want = if builds { v0 + 140.0 * d } else { v0 };
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "d {d}: volume {got}, expected {want}"
            );
        }
    }

    /// The box 60 x 50 x 20 less `cuts` (corner, size), the edges of the face of the first cut at
    /// `floor` (an axis and a height on it) that lie at `sides` rounded by `radius`, and that
    /// face moved by `d` along its axis: the result, and the volume before and after.
    fn pocket_moved(
        cuts: &[([f64; 3], [f64; 3])],
        (axis, height): (usize, f64),
        sides: [(usize, f64); 2],
        radius: f64,
        d: f64,
    ) -> (Result<()>, f64, f64) {
        use crate::topology::brep::local_operation::FaceMotion;
        let at = |p: Point3, (axis, x): (usize, f64)| ([p.x, p.y, p.z][axis] - x).abs() < 1e-6;
        let (mut k, mut b) = rounded_pocket(cuts, (axis, height), sides, radius);
        let v0 = volume(&k, &mut b);
        let floor = face_where(&b, |p| at(p, (axis, height)));
        let mut by = [0.0; 3];
        by[axis] = d;
        let motion = FaceMotion::new(Vec3::from(by), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let r = move_following(&mut k, &mut b, floor, &motion);
        let v = volume(&k, &mut b);
        (r, v0, v)
    }

    /// The body of [`pocket_moved`] before the move.
    fn rounded_pocket(
        cuts: &[([f64; 3], [f64; 3])],
        (axis, height): (usize, f64),
        sides: [(usize, f64); 2],
        radius: f64,
    ) -> (Kernel, Brep) {
        use crate::boolean::api_brep::boolean_difference;
        let at = |p: Point3, (axis, x): (usize, f64)| ([p.x, p.y, p.z][axis] - x).abs() < 1e-6;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 50.0, 20.0).unwrap();
        for &([x, y, z], [l, w, h]) in cuts {
            let tool = create_box(&mut k, Point3::new(x, y, z), l, w, h).unwrap();
            b = boolean_difference(&mut k, b, tool).unwrap();
        }
        let edges = sides.map(|s| edge_where(&b, |p| at(p, (axis, height)) && at(p, s)));
        fillet_edges(&mut k, &mut b, &edges, radius, 1, 1, 1.0).unwrap();
        (k, b)
    }

    /// Transform Face of `face` by `motion`, its rounds following.
    fn move_following(
        k: &mut Kernel,
        b: &mut Brep,
        face: FaceId,
        motion: &local_operation::FaceMotion,
    ) -> Result<()> {
        let surface = local_operation::transformed_face_surface(k, b, face, motion)
            .unwrap()
            .unwrap();
        OffsetFacesExecutive::new().transform_following(k, b, face, motion, surface)
    }

    /// Not in the fork: a pocket floor with two rounds that meet, moved exactly onto a face it
    /// shares no edge with, is refused and the body stays as it was: the floor would lie on that
    /// face with no thickness between them. A pocket of section 14 x 10 goes onto the bottom of
    /// the box, onto the roof of a slot under it (wider than the pocket, then narrower, so that
    /// the two overlap in part), and, cut in from a side, onto the far side. Stopped 0.01 short
    /// it builds: V = V0 + 140 d, the pocket's section over the walls and rounds that move with
    /// the floor (reported on #34093). V0 is the box less the cuts, plus what the rounds fill:
    /// (1 - pi/4) r^2 over the two edges, 24 long together, less (5/3 - pi/2) r^3 where they meet.
    #[test]
    fn a_pocket_floor_moved_onto_another_face_is_refused() {
        let down = ([17.0, 20.0, 5.0], [14.0, 10.0, 30.0]);
        let wide = ([10.0, -5.0, -5.0], [30.0, 60.0, 7.0]);
        let narrow = ([20.0, -5.0, -5.0], [8.0, 60.0, 7.0]);
        let across = ([10.0, 20.0, 3.0], [60.0, 10.0, 14.0]);
        let (floor, end) = ((2, 5.0), (0, 10.0));
        let (on_floor, on_end) = ([(1, 20.0), (0, 31.0)], [(1, 20.0), (2, 3.0)]);
        // box 60000; pocket 140 * 15; slots 30 * 50 * 2 and 8 * 50 * 2; across 140 * 50
        for (what, cuts, face, sides, onto, sharp) in [
            ("bottom", vec![down], floor, on_floor, -5.0, 57900.0),
            (
                "wide slot",
                vec![down, wide],
                floor,
                on_floor,
                -3.0,
                54900.0,
            ),
            (
                "narrow slot",
                vec![down, narrow],
                floor,
                on_floor,
                -3.0,
                57100.0,
            ),
            ("far side", vec![across], end, on_end, -10.0, 53000.0),
        ] {
            for radius in [0.5, 1.5, 3.0] {
                for (d, builds) in [(onto + 0.01, true), (onto, false)] {
                    let (r, v0, got) = pocket_moved(&cuts, face, sides, radius, d);
                    let what = format!("{what}, radius {radius}, d {d}");
                    let start = sharp + rounds_fill(radius);
                    assert!(
                        (v0 - start).abs() <= 1e-9 * start,
                        "{what}: volume {v0} before, expected {start}"
                    );
                    assert_eq!(
                        r.is_ok(),
                        builds,
                        "{what}: {r:?}, volume {got}, {v0} before"
                    );
                    let want = if builds { v0 + 140.0 * d } else { v0 };
                    assert!(
                        (got - want).abs() <= 1e-9 * want,
                        "{what}: volume {got}, expected {want}"
                    );
                }
            }
        }
    }

    /// What two rounds of radius `r` along edges 24 long together fill where they meet at a
    /// corner.
    fn rounds_fill(r: f64) -> f64 {
        use std::f64::consts::PI;
        24.0 * (1.0 - PI / 4.0) * r * r - (5.0 / 3.0 - PI / 2.0) * r * r * r
    }

    /// Not in the fork: the pocket floor of
    /// [`a_pocket_floor_moved_onto_another_face_is_refused`], rounded 3, moved level with the
    /// roof of a slot that starts where the flat floor ends (x = 28), is refused: the two meet
    /// along that line, 7 long, with no thickness there. Stopped 0.01 short it builds.
    #[test]
    fn a_pocket_floor_moved_against_the_edge_of_another_face_is_refused() {
        let cuts = [
            ([17.0, 20.0, 5.0], [14.0, 10.0, 30.0]),
            ([28.0, -5.0, -5.0], [2.0, 60.0, 7.0]),
        ];
        // box 60000 less the pocket 140 * 15 and the slot 2 * 50 * 2
        let start = 57700.0 + rounds_fill(3.0);
        for (d, builds) in [(-2.99, true), (-3.0, false)] {
            let (r, _, got) = pocket_moved(&cuts, (2, 5.0), [(1, 20.0), (0, 31.0)], 3.0, d);
            assert_eq!(r.is_ok(), builds, "d {d}: {r:?}, volume {got}");
            let want = if builds { start + 140.0 * d } else { start };
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "d {d}: volume {got}, expected {want}"
            );
        }
    }

    /// Not in the fork: the pocket floor of
    /// [`a_pocket_floor_moved_onto_another_face_is_refused`] turned by 2 degrees about the y
    /// axis through (24, 25, 5), then turned back and moved down in one move: its rounds come
    /// off and go back on, as no turn is a stretch. Onto the bottom it is refused, 0.01 short it
    /// builds with the volume of the floor moved straight there.
    #[test]
    fn a_pocket_floor_turned_flat_onto_the_bottom_is_refused() {
        use crate::topology::brep::local_operation::FaceMotion;
        let cuts = [([17.0, 20.0, 5.0], [14.0, 10.0, 30.0])];
        let (pivot, angle) = (Vec3::new(24.0, 25.0, 5.0), 2.0_f64.to_radians());
        for (d, builds) in [(-4.99, true), (-5.0, false)] {
            let (mut k, mut b) = rounded_pocket(&cuts, (2, 5.0), [(1, 20.0), (0, 31.0)], 1.5);
            let floor = face_where(&b, |p| (p.z - 5.0).abs() < 1e-6);
            let turn = FaceMotion::new(Vec3::ZERO, pivot, Vec3::Y, angle).unwrap();
            move_following(&mut k, &mut b, floor, &turn).unwrap();
            let (sin, cos) = det::sin_cos(angle);
            let floor = face_where(&b, |p| {
                ((p.x - 24.0) * sin + (p.z - 5.0) * cos).abs() < 1e-6
            });
            let back = FaceMotion::new(Vec3::new(0.0, 0.0, d), pivot, Vec3::Y, -angle).unwrap();
            let r = move_following(&mut k, &mut b, floor, &back);
            let got = volume(&k, &mut b);
            assert_eq!(r.is_ok(), builds, "d {d}: {r:?}, volume {got}");
            if builds {
                let want = 57900.0 + rounds_fill(1.5) + 140.0 * d;
                assert!(
                    (got - want).abs() <= 1e-9 * want,
                    "d {d}: volume {got}, expected {want}"
                );
            }
        }
    }

    /// Not in the fork: the floor of a round pocket, rounded all round, moved exactly onto a face
    /// it shares no edge with, is refused and the body stays as it was: onto the bottom of the
    /// box (reported on #33987), onto the roof of a slot, and onto the roof of a round pocket cut
    /// from below, smaller than the flat floor, of its very outline, and larger. Stopped 0.01
    /// short it builds: V = V0 + 25 pi d. The round fills its section, (1 - pi/4) r^2 with its
    /// centroid (10 - 3 pi) / (12 - 3 pi) r off the corner, carried round the axis (Pappus).
    #[test]
    fn a_round_pocket_floor_moved_onto_another_face_is_refused() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::math::PI;
        use crate::topology::brep::local_operation::FaceMotion;
        let (z, r) = (3.72, 0.62);
        let fill =
            2.0 * PI * (5.0 - (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * r) * (1.0 - PI / 4.0) * r * r;
        // what is cut from below, 2 deep: nothing, a slot 4 wide along y, or a round pocket
        let cases = [
            ("bottom", None, false),
            ("slot", None, true),
            ("smaller", Some(2.0), false),
            ("same outline", Some(5.0 - r), false),
            ("larger", Some(8.0), false),
        ];
        for (what, below, slot) in cases {
            let onto = if below.is_some() || slot { 2.0 - z } else { -z };
            for (d, builds) in [(onto + 0.01, true), (onto, false)] {
                let mut k = Kernel::default();
                let mut b =
                    create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 50.0, 20.0).unwrap();
                let tool = create_cylinder(&mut k, Point3::new(24.0, 25.0, z), 5.0, 30.0).unwrap();
                b = boolean_difference(&mut k, b, tool).unwrap();
                let mut start = 60_000.0 - 25.0 * PI * (20.0 - z) + fill;
                if let Some(radius) = below {
                    let tool = create_cylinder(&mut k, Point3::new(24.0, 25.0, -5.0), radius, 7.0)
                        .unwrap();
                    b = boolean_difference(&mut k, b, tool).unwrap();
                    start -= 2.0 * PI * radius * radius;
                }
                if slot {
                    let tool =
                        create_box(&mut k, Point3::new(22.0, -5.0, -5.0), 4.0, 60.0, 7.0).unwrap();
                    b = boolean_difference(&mut k, b, tool).unwrap();
                    start -= 4.0 * 50.0 * 2.0;
                }
                let rim = edge_where(&b, |p| (p.z - z).abs() < 1e-6);
                fillet_edges(&mut k, &mut b, &[rim], r, 1, 1, 1.0).unwrap();
                let floor = face_where(&b, |p| (p.z - z).abs() < 1e-6);
                let motion =
                    FaceMotion::new(Vec3::new(0.0, 0.0, d), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
                let moved = move_following(&mut k, &mut b, floor, &motion);
                let got = volume(&k, &mut b);
                assert_eq!(
                    moved.is_ok(),
                    builds,
                    "{what}, d {d}: {moved:?}, volume {got}"
                );
                let want = if builds { start + 25.0 * PI * d } else { start };
                assert!(
                    (got - want).abs() <= 1e-9 * want,
                    "{what}, d {d}: volume {got}, expected {want}"
                );
            }
        }
    }

    /// Not in the fork: the block 42 x 44 x 56 with its vertical edges and its top edges rounded
    /// 12 in one Fillet (solidcraft#38000), its top moved out 22 and in 5 by Offset Face. The
    /// rounds follow: V = V0 + d A, A = 42 * 44 - (4 - pi) 12^2 the section.
    #[test]
    fn a_top_moves_on_a_block_rounded_in_one_fillet() {
        for d in [22.0, -5.0] {
            let mut k = Kernel::default();
            for name in crate::kernel::UpstreamFixes::NAMES {
                *k.fixes.flag_mut(name).unwrap() = true;
            }
            let mut b =
                create_box(&mut k, Point3::new(-21.0, -22.0, 0.0), 42.0, 44.0, 56.0).unwrap();
            let edges: Vec<EdgeId> = b
                .edges()
                .ids()
                .filter(|&e| {
                    let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                    let z = |v: Option<_>| vertex::point(&b, v.unwrap()).unwrap().z;
                    z(s).max(z(t)) > 55.0
                })
                .collect();
            assert_eq!(edges.len(), 8);
            fillet_edges(&mut k, &mut b, &edges, 12.0, 1, 1, 1.0).unwrap();
            let v0 = volume(&k, &mut b);
            let top = face_where(&b, |p| (p.z - 56.0).abs() < 1e-6);
            let r = OffsetFacesExecutive::new().offset_faces(&mut k, &mut b, &[top], d);
            assert!(r.is_ok(), "d {d}: {r:?}");
            assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
            let want = v0 + d * (42.0 * 44.0 - (4.0 - crate::math::PI) * 144.0);
            let got = volume(&k, &mut b);
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "d {d}: volume {got}, expected {want}"
            );
        }
    }

    /// Not in the fork: the pocket floor of
    /// [`a_pocket_floor_moved_onto_another_face_is_refused`] moved level with the floor of a
    /// pocket beside it builds: the two lie on one plane but do not overlap. V = V0 - 140 * 3.
    #[test]
    fn a_pocket_floor_moved_level_with_another_builds() {
        let cuts = [
            ([17.0, 20.0, 5.0], [14.0, 10.0, 30.0]),
            ([40.0, 20.0, 2.0], [10.0, 10.0, 30.0]),
        ];
        let (r, v0, got) = pocket_moved(&cuts, (2, 5.0), [(1, 20.0), (0, 31.0)], 1.5, -3.0);
        assert!(r.is_ok(), "{r:?}");
        let want = v0 - 420.0;
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "volume {got}, expected {want}"
        );
    }

    /// Not in the fork: Transform Face moves the top of the box 40 x 30 x 20 with one top edge
    /// rounded 3 by 5 and by -6 alone, as it always has where that builds: the round stays, and
    /// the flat top, 40 x 27, moves. V = V0 + 40 * 27 * d. With the round following it would be
    /// V0 + 40 * 30 * d, another part for a saved design.
    #[test]
    fn a_top_that_moves_alone_leaves_its_round() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        for d in [5.0, -6.0] {
            let mut k = Kernel::default();
            let mut b = box_one_top_round(&mut k, 20.0);
            let v0 = volume(&k, &mut b);
            let top = face_where(&b, |p| (p.z - 20.0).abs() < 1e-6);
            let motion = FaceMotion::new(Vec3::new(0.0, 0.0, d), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
            let surface = transformed_face_surface(&k, &b, top, &motion)
                .unwrap()
                .unwrap();
            let mut ex = OffsetFacesExecutive::new();
            let r = ex.transform_following(&mut k, &mut b, top, &motion, surface);
            assert!(
                r.is_ok(),
                "d {d}: {r:?}, {:?}: {}",
                ex.refusal(),
                ex.reason()
            );
            let want = v0 + 40.0 * 27.0 * d;
            let got = volume(&k, &mut b);
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "d {d}: volume {got}, expected {want}"
            );
        }
    }

    /// Not in the fork: Transform Face's turn of the block's top 10 degrees about the y axis
    /// through its middle (0, 0, 56), its rim rounds and corners following (they come off and
    /// go back on). The result is a valid closed solid with the faces it had, and every vertex
    /// of the turned top lies on the turned plane, `z - 56 = -x tan(10 deg)`.
    #[test]
    fn a_top_turned_with_its_rim_following_lies_on_the_turned_plane() {
        use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
        for rim in [12.0, 5.0] {
            let (mut k, mut b) = block_rounded(12.0, rim);
            let faces = b.face_list().len();
            let top = face_where(&b, |p| (p.z - 56.0).abs() < 1e-6);
            let angle = 10f64.to_radians();
            let motion = FaceMotion::new(
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, 56.0),
                Vec3::new(0.0, 1.0, 0.0),
                angle,
            )
            .unwrap();
            let surface = transformed_face_surface(&k, &b, top, &motion)
                .unwrap()
                .unwrap();
            // the local operation alone refuses: the rim would be left behind
            {
                let (mut k2, mut b2) = block_rounded(12.0, rim);
                let top2 = face_where(&b2, |p| (p.z - 56.0).abs() < 1e-6);
                let s2 = transformed_face_surface(&k2, &b2, top2, &motion)
                    .unwrap()
                    .unwrap();
                assert!(
                    local_operation_simple(&mut k2, &mut b2, &[top2], vec![s2.surface]).is_err()
                );
            }
            let mut ex = OffsetFacesExecutive::new();
            let r = ex.transform_following(&mut k, &mut b, top, &motion, surface);
            assert!(
                r.is_ok(),
                "rim {rim}: {r:?}, {:?}: {}",
                ex.refusal(),
                ex.reason
            );
            assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
            assert_eq!(b.face_list().len(), faces, "rim {rim}");
            // the turned top: the plane face whose normal leans 10 degrees off z
            let lean = |f: FaceId| {
                crate::topology::face::p2::surface(&b, f)
                    .unwrap()
                    .and_then(|s| match s.kind() {
                        SurfaceKind::Plane(p) => Some(p.evaluate_normal()),
                        _ => None,
                    })
                    .filter(|n| (n.z.abs() - det::cos(angle)).abs() < 1e-9)
            };
            let turned: Vec<FaceId> = b
                .face_list()
                .iter()
                .copied()
                .filter(|&f| lean(f).is_some())
                .collect();
            assert_eq!(turned.len(), 1, "rim {rim}: one turned top");
            for v in crate::topology::face::p4::vertices(&b, turned[0], None, false, None).unwrap()
            {
                let p = vertex::point(&b, v).unwrap();
                let off = (p.z - 56.0) + p.x * det::tan(angle);
                assert!(
                    off.abs() < 1e-6,
                    "rim {rim}: vertex {p:?} is {off} off the plane"
                );
            }
        }
    }

    /// #34110: `lies_on_extension` recognises a surface of revolution whose generator was
    /// extended past both ends of the target surface (preserving the target's parameterisation
    /// over their shared rectangle), and rejects a surface shifted away by `0.25`.
    #[test]
    fn lies_on_extension_recognises_extended_revolved_surface_and_rejects_shifted() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::extend::Continuity;
        use crate::surface::side::BoxSide;
        use crate::surface::surf_of_revolution::SurfOfRevolution;

        let k = Kernel::default();
        let make_rev = |shift: f64| -> Surface {
            let cpts = vec![
                CPoint::new(2.0 + shift, 0.0, 0.0, NOW),
                CPoint::new(4.0 + shift, 2.0, 0.0, NOW),
                CPoint::new(2.0 + shift, 4.0, 0.0, NOW),
            ];
            let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let nurb = crate::nurbs::crv_basic::Curve::new(cpts, 2, knots).unwrap();
            let gen = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
            Surface::from(
                SurfOfRevolution::create_canonical(
                    &k,
                    gen,
                    Point3::new(0.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                    false,
                )
                .unwrap(),
            )
        };
        let target = make_rev(0.0);
        let extended = target
            .extended_sides(
                &k,
                &[BoxSide::VMin, BoxSide::VMax],
                Continuity::Natural,
                0.5,
            )
            .unwrap()
            .surface;
        let shifted = make_rev(0.25);

        assert!(lies_on_extension(&k, &extended, &target, 1e-6).unwrap());
        assert!(!lies_on_extension(&k, &shifted, &target, 1e-6).unwrap());
    }

    /// Regression for exact knot union and outward-rounded acceptance bounds in
    /// `lies_on_extension`:
    /// 1. Two quadratic surfaces with identical control polygons but distinct interior knots
    ///    `0.5` vs `0.500000005` differ by ~0.01118 and must not be merged by knot snapping.
    /// 2. Two rational surfaces with homogeneous x/weight pairs `(1, 3)` vs
    ///    `(2.333333333333333, 7)` differ by ~4.23e-17 even though nearest-rounded division is
    ///    equal, so `tol = 0.0` must reject them.
    #[test]
    fn lies_on_extension_preserves_nearby_knots_and_bounds_rational_rounding() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();

        // 1. Nearby distinct knots `0.5` vs `0.500000005` with large control polygon.
        let make_quad = |mid_knot: f64| -> Surface {
            let pts = [(0.0, 0.0), (1e6, 2e6), (2e6, 0.0), (3e6, 1e6)];
            let cpts: Vec<Vec<CPoint>> = pts
                .into_iter()
                .map(|(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 1.0, NOW)])
                .collect();
            let u_knots = vec![0.0, 0.0, 0.0, mid_knot, 1.0, 1.0, 1.0];
            let v_knots = vec![0.0, 0.0, 1.0, 1.0];
            let nurb = NurbSurface::new(cpts, 2, 1, u_knots, v_knots).unwrap();
            Surface::from(BSplineSurface::from_nurb(nurb, false))
        };
        let s_a = make_quad(0.5);
        let s_b = make_quad(0.500_000_005);
        assert!(
            !lies_on_extension(&k, &s_a, &s_b, 1e-6).unwrap(),
            "distinct nearby knots 0.5 vs 0.500000005 must not be snapped together"
        );

        // 2. Homogeneous rounding probe at `tol = 0.0`: `(1, 3)` vs `(2.333333333333333, 7)`.
        let make_rat = |x: f64, w: f64| -> Surface {
            let row0 = vec![CPoint::new(x, 0.0, 0.0, w), CPoint::new(x + w, 0.0, 0.0, w)];
            let row1 = vec![CPoint::new(x, w, 0.0, w), CPoint::new(x + w, w, 0.0, w)];
            let knots = vec![0.0, 0.0, 1.0, 1.0];
            let nurb = NurbSurface::new(vec![row0, row1], 1, 1, knots.clone(), knots).unwrap();
            Surface::from(BSplineSurface::from_nurb(nurb, false))
        };
        let r_a = make_rat(1.0, 3.0);
        let r_b = make_rat(2.333_333_333_333_333, 7.0);
        assert!(
            !lies_on_extension(&k, &r_a, &r_b, 0.0).unwrap(),
            "rational rounding error must be enclosed at tol = 0.0"
        );
        // Exact bit-identical non-rational surface still passes at `tol = 0.0`.
        assert!(lies_on_extension(&k, &s_a, &s_a, 0.0).unwrap());
    }
}
