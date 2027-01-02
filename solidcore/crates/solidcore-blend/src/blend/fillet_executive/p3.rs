//! Fillet construction, insertion, trimming and merge orchestration.
//!
//! Upstream: `source/SMLib/src/SmFilletExecutive.cpp`,
//! `source/SMLib/inc/SmFilletExecutive.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletExecutive::do_fillet`] | `SmFilletExecutive::DoFillet` |
//! | [`FilletExecutive::create_fillet_brep`] | `SmFilletExecutive::CreateFilletBrep` |
//! | [`FilletExecutive::ease_set_back_sections`] | the fork's `EaseSetBackSections` call in `CreateFilletBrep` (tangency-labs/smlib `e74bbd3`) |
//! | [`FilletExecutive::preview_fillet_geometry`] | `SmFilletExecutive::GetPreviewFilletSurfaces` after its `CreateFilletCorners` |
//! | [`FilletExecutive::do_filleting`] | `SmFilletExecutive::DoFilleting` |
//! | [`FilletExecutive`], [`ErrorInfo`] | executive/error-info member data (co-ported from p1) |
//! | [`NoRoomReason`], [`ErrorInfo::no_room_reason`] | none: which refusal noted the fork's `SM_FILERR_NO_ROOM` (tangency-labs/solidcore#960) |
//! | [`ExecutiveAccess`] | borrowed access to dependency-owned objects |
//! | [`FilletExecutive::finish_merged_fillet`], [`FilletFinishAccess`] | the `DoFilleting` tail after `MergeBrep` |
//!
//! Deviations: debug drawing/output is omitted. Handles follow the existing
//! topology-intersector adapter model: an adapter resolves topology to typed ids
//! in `Brep` arenas; it owns solver/corner objects, never this module. Views copy
//! only small metadata and handle lists, never B-reps. Error-info data is co-ported;
//! its assignment deliberately leaves the same fields unchanged as C++'s operator=.
//! Uninitialized C++ fillet-vertex pointers are represented by `None`. Constructor
//! and parameter setup belong to p1; callers supply the state. Missing dependency
//! calls return `Unported` without swallowing it in ignored-status branches. There
//! is no input-dependent recursion. The two temporary flags and temporary attribute
//! ownership are restored explicitly after fallible bodies, including on deferral.
//! The upstream `cbi_MAP_TOPO_EDGES=0` experiments remain disabled. Parent-linked
//! stage hooks borrow this live executive, never an adapter-owned duplicate.
//! `do_fillet` returns the filleting's status, as upstream: whether a solid stayed one
//! is decided on the stitched body by the three public edge-list wrappers
//! (`fillet_edges`, `fillet_edges_per_edge`, `variable_radius_fillet` in `api`) and by
//! the offset's put-back of its blends (`OffsetFacesExecutive::reblend`), WR-212.
//! Not upstream: [`ExecutiveAccess::shrink_face`] shrinks the new fillet faces with
//! knot snapping of rounding errors (tangency-labs/solidcore#472).
//! Not upstream (solidcore-native, #15767): `trim_solver_rails` refuses a blend, as a rail
//! leaving its face ([`NoRoomReason::RailLeavesFace`]), where a rail rolled over a smooth far
//! edge of its face before the trace is not proved on the face beyond as trimmed
//! ([`RailTrimAccess::rails_rolled_on_their_faces`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::blend_corner::end::END_RUNS_ON_PAST_END_FACE;
use crate::blend::fillet_corner::p1::keeping_cause;
use crate::blend::fillet_executive::p1::ExecutiveObjects;
use crate::blend::fillet_executive::session::ball_regular::{BallCheck, BallStation};
use crate::blend::fillet_executive::session::{
    failures_sized, CORNER_EDGES_FIT_SIZED, CORNER_FIT_SIZED, SIDE_FACE_FIT_SIZED,
};
use crate::blend::fillet_geom::p1::{FilStatus, FilletCornerType, FilletEdgeType, FilletErrorType};
use crate::blend::fillet_geom::p5::SIDE_FACE_INTERSECTION_FAILED;
use crate::blend::fillet_solver::p1::FilletSurfaceGenerator;
use crate::blend::fillet_solver::p5::RailsFit;
use crate::boolean::topology_intersector::p1::TopologyIntersector;
use crate::error::blend::{BlendFailure, SolverFailure};
pub use crate::error::blend::{FitKind, FitSize, NoRoomReason};
use crate::error::{ignored, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::assert_array::c_general;
use crate::geom::object::NotifyOperation;
use crate::geom::solution_array::SolutionObject;
use crate::geom::tol::zone_tol3d;
use crate::intersect::point_class::ClassObject;
use crate::kernel::Kernel;
use crate::math::{Point3, BIG_DOUBLE};
use crate::topology::proto_topology::p1::CopyBrepMap;

const OP: &str = "blend::fillet_executive::p3";

/// The comment of a cliff overflow refused beside an End on more than one end face.
const OVERFLOW_WITH_MERGED_END: &str = "Fillet Error: a rail leaves the face it rolls on, and the fillet ends on more than one face (not supported together)";

/// `smos_Max` of two doubles.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `FILEXEC_ERR` (`SM_ERR`): a step of the executive failed; the executive's error info
/// says which.
fn failure() -> SolidError {
    SolidError::blend(OP, BlendFailure::ExecutiveStepFailed)
}

/// `SM_ERR_NULL_POINTER` (upstream's `NER`): the executive is run with no target body.
fn no_target() -> SolidError {
    Failure::new(OP, BlendFailure::TargetNotGiven)
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

/// Whether `e` is the closed-solid orientation's "face uses gathered from both sides"
/// failure ([`crate::error::topology::TopologyFailure::GatheredBothSides`]).
fn gathered_both_sides(e: &SolidError) -> bool {
    matches!(
        e.topology_failure(),
        Some(crate::error::topology::TopologyFailure::GatheredBothSides)
    )
}

/// [`ignored`] of a stage whose failure the executive reports with a failure of its own,
/// keeping the stage's error for that failure's cause ([`failure_after`], #13790): an
/// unported call, a cancellation, unavailable face trims or a certificate past its budget
/// ([`SolidError::is_unported_or_cancelled`], of the stage's error itself, never of its
/// causes) is passed on; any other error is the inner `Err` where [`ignored`] gives `None`.
pub(super) fn caught<T>(result: Result<T>) -> Result<Result<T>> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(error) if error.is_unported_or_cancelled() => Err(error),
        Err(error) => Ok(Err(error)),
    }
}

/// The comment of the refusal of a blend whose ends take all of the turn its end face leaves
/// open (#33590, [`FilletExecutive::calculate_corner_edges`]), noted at no corner and with no
/// size; `FilletExecutive::refuse_corner_past_its_fit` sizes it (#10843).
pub(super) const END_TAKES_THE_OPEN_TURN: &str = "Fillet Error: a blend's contact line runs past the other side of the face the blend ends on (its end would take all of the turn that face leaves open: the blend is larger than the faces allow)";

/// [`caught`] of a corner's vertex geometry, except that a refusal the corner made, with
/// its typed cause ([`crate::error::blend::BlendFailure::NoRoom`], its error info and fit
/// noted by the corner), is passed on as it is, as a corner refused at its topology keeps
/// its reason (not the fork's, #17224). Only the stage's error itself is matched: a refusal
/// among its causes is kept as the cause of the corner's failure, not passed on.
fn caught_but_refusal(result: Result<()>) -> Result<Result<()>> {
    match result {
        Err(error) if matches!(error.blend_failure(), Some(BlendFailure::NoRoom(_))) => Err(error),
        result => caught(result),
    }
}

/// [`failure`] keeping `cause`, the error of the stage that failed (guide rule 6, #13790):
/// the same operation, phrase and status.
/// (not the fork's, solidcraft#25137) Whether `e`, or an error it was caused by, is a rail's
/// trim whose ends passed each other ([`BlendFailure::RailEndsCross`]).
fn rail_ends_crossed(e: &SolidError) -> bool {
    let mut at = Some(e);
    while let Some(e) = at {
        if matches!(e.blend_failure(), Some(BlendFailure::RailEndsCross { .. })) {
            return true;
        }
        at = e.cause();
    }
    false
}

fn failure_after(cause: SolidError) -> SolidError {
    keeping_cause(failure(), cause)
}

/// The initialized error-info members p3 reads or writes. Corner kinds use the
/// shared upstream enum; the other numeric enum values are `SmFilletErrorType`,
/// `SmFilStatus` and `SmFilletEdgeType`.
#[derive(Debug, Clone, PartialEq)]
pub struct ErrorInfo<O> {
    /// `m_eErrorCode`.
    pub code: i32,
    /// `m_eFilletStatus`.
    pub status: i32,
    /// `m_eCornerType`.
    pub corner_type: FilletCornerType,
    /// `m_eEdgeType`.
    pub edge_type: i32,
    /// `m_pFilExec` (identity supplied by the executive owner).
    pub executive: Option<O>,
    /// `m_pFilletedVertex`.
    pub vertex: Option<O>,
    /// `m_pFilletedEdge`.
    pub edge: Option<O>,
    /// `m_pSideFace` (not copied by operator=).
    pub side_face: Option<O>,
    /// `m_pEndFace`.
    pub end_face: Option<O>,
    /// `m_pFilletVertex1/2` (not copied by operator=).
    pub fillet_vertices: [Option<O>; 2],
    /// `m_pFilletSurfaces`, including null entries.
    pub surfaces: Vec<Option<O>>,
    /// `m_pFilletEdges`, including null entries.
    pub edges: Vec<Option<O>>,
    /// `m_pFilletCurves` (not copied by operator=).
    pub curves: Vec<Option<O>>,
    /// `m_vLocation` (not copied by operator=).
    pub location: Option<Point3>,
    /// `m_cComment` (not copied by operator=).
    pub comment: String,
    /// `m_cEntityName` (not copied by operator=).
    pub entity_name: String,
    /// Not upstream: the refusal that noted [`FilletErrorType::NoRoom`], set with that code
    /// (read it with [`ErrorInfo::no_room_reason`], which ignores it under any other code).
    pub no_room: Option<NoRoomReason>,
    /// Not upstream: the [`FilletErrorType::NoRoom`] code was noted by the generic
    /// `NoteError(code, comment)` overload, which names no site, so the vertex, edge,
    /// faces and location left in the record are an earlier failure's (e.g. a corner noted
    /// unsupported before). A note that names a site clears it. Read only under that code
    /// (`FilletSession::error_site`).
    pub no_room_without_site: bool,
    /// Not upstream: the error of the classification that failed at the vertex noted with
    /// [`FilletErrorType::CornerUnsupported`], which is why no corner was made there (read
    /// it with [`ErrorInfo::unsupported_corner_cause`], which ignores it under any other
    /// code). Every note clears it, so a later note under the same code (a corner's own
    /// refusal, a setback not built) never reads as caused by an earlier classification;
    /// only the executive's note of the unsupported corner sets it, after its note.
    pub corner_cause: Option<SolidError>,
}

impl<O> Default for ErrorInfo<O> {
    fn default() -> Self {
        Self {
            code: 0,
            status: 0,
            corner_type: FilletCornerType::Unknown,
            edge_type: FilletEdgeType::Unknown as i32,
            executive: None,
            vertex: None,
            edge: None,
            side_face: None,
            end_face: None,
            fillet_vertices: [None, None],
            surfaces: Vec::new(),
            edges: Vec::new(),
            curves: Vec::new(),
            location: None,
            comment: "<no comment>\n".into(),
            entity_name: "\n".into(),
            no_room: None,
            no_room_without_site: false,
            corner_cause: None,
        }
    }
}

impl<O: Copy> ErrorInfo<O> {
    pub(crate) fn assign(&mut self, source: &Self) {
        self.code = source.code;
        self.status = source.status;
        self.corner_type = source.corner_type;
        self.edge_type = source.edge_type;
        self.executive = source.executive;
        self.end_face = source.end_face;
        self.edge = source.edge;
        self.vertex = source.vertex;
        self.surfaces.clone_from(&source.surfaces);
        self.edges.clone_from(&source.edges);
        // (not upstream: the refusal goes with the code it explains)
        self.no_room = source.no_room;
        self.no_room_without_site = source.no_room_without_site;
        self.corner_cause.clone_from(&source.corner_cause);
    }
}

impl<O> ErrorInfo<O> {
    /// The refusal behind a [`FilletErrorType::NoRoom`] code (not upstream, #960); `None`
    /// under any other code.
    #[must_use]
    pub fn no_room_reason(&self) -> Option<NoRoomReason> {
        if self.code == FilletErrorType::NoRoom as i32 {
            self.no_room
        } else {
            None
        }
    }

    /// The error that left the noted vertex without a corner, where its classification
    /// failed (not upstream); `None` under any code but
    /// [`FilletErrorType::CornerUnsupported`].
    #[must_use]
    pub fn unsupported_corner_cause(&self) -> Option<&SolidError> {
        if self.code == FilletErrorType::CornerUnsupported as i32 {
            self.corner_cause.as_ref()
        } else {
            None
        }
    }
}

/// The executive's independent control switches; p1 setup determines their values.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // independent controls, five of them upstream's
pub struct ExecutionOptions {
    /// `m_bDoPiecewiseMerge`.
    pub piecewise_merge: bool,
    /// `m_bDoTopologyInsertion`.
    pub topology_insertion: bool,
    /// `m_bDoGlobalMerge`.
    pub global_merge: bool,
    /// `m_bDoTrimming`.
    pub trimming: bool,
    /// `m_bDoClassification`.
    pub classification: bool,
    /// Not upstream (solidcraft#36960): keep the pins and holes standing in
    /// the band of a concave round too
    /// ([`FilletSession::set_keep_features_in_fills`](super::session::FilletSession::set_keep_features_in_fills)).
    pub keep_in_fills: bool,
    /// Not upstream (solidcraft#37597): a round whose rail crosses a gap in its face runs on past it
    /// ([`FilletSession::set_run_on_past_gaps`](super::session::FilletSession::set_run_on_past_gaps)).
    pub run_on_past_gaps: bool,
}

impl Default for ExecutionOptions {
    /// The five switch defaults of the upstream executive constructor.
    fn default() -> Self {
        Self {
            piecewise_merge: false,
            topology_insertion: true,
            global_merge: false,
            trimming: true,
            classification: true,
            keep_in_fills: false,
            run_on_past_gaps: false,
        }
    }
}

/// The native vertex map's pending solver edge uses or completed corner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VertexEntry<O> {
    /// Edge uses collected by `LoadFilletSolver`, in native insertion order.
    SolverEdgeuses(Vec<O>),
    /// The corner that replaced the pending list.
    Corner(O),
}

/// Actual face-selection capabilities, sharing the executive's ordered loop.
pub trait OriginalSurfaceTrimAccess<O: Copy + Ord, F> {
    /// Retained geometries of the actual solver, in order.
    fn original_trim_geometries(&self, solver: O) -> Result<Vec<O>>;
    /// Execute one geometry's selection with the caller's existing marks and outputs.
    fn original_trim_geometry(
        &mut self,
        k: &mut Kernel,
        geom: O,
        kept: &mut Vec<F>,
        deleted: &mut Vec<F>,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
}

struct IndexedOriginalTrim<'a, A> {
    access: &'a mut A,
    marks: &'a [ContextMark],
}

impl<O: ClassObject + SolutionObject + Ord, A: ExecutiveAccess<O>> OriginalSurfaceTrimAccess<O, O>
    for IndexedOriginalTrim<'_, A>
{
    fn original_trim_geometries(&self, solver: O) -> Result<Vec<O>> {
        self.access.solver_geoms(solver)
    }
    fn original_trim_geometry(
        &mut self,
        k: &mut Kernel,
        geom: O,
        kept: &mut Vec<O>,
        deleted: &mut Vec<O>,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        self.access
            .trim_original_surfaces(k, geom, kept, deleted, self.marks, executive)
    }
}

/// Attribute tagging and merge capabilities for the surviving intermediate body.
pub trait FilletTagMergeAccess<O: Copy + Ord> {
    /// Re-walk the intermediate body's current owning edges.
    ///
    /// # Errors
    /// Returns body lookup or traversal failures.
    fn tag_merge_edges(&self, body: O) -> Result<Vec<O>>;
    /// Read the recorded pseudo edge's native eligibility and mapped edge.
    ///
    /// # Errors
    /// Returns pseudo-edge lookup failures.
    fn tag_merge_edge(&self, edge: O) -> Result<TopoEdgeView<O>>;
    /// Allocate one `FILLET_EDGES` standalone-reference attribute.
    ///
    /// # Errors
    /// Returns allocation or store failures.
    fn tag_merge_attribute(&mut self, k: &Kernel) -> Result<O>;
    /// Attach the allocated attribute to the actual surviving edge.
    ///
    /// # Errors
    /// Returns attachment failures; the executive ignores ordinary native status.
    fn tag_merge_attach(&mut self, edge: O, attribute: O) -> Result<()>;
    /// Merge the intermediate body into the target, adding analytics.
    ///
    /// # Errors
    /// Returns the underlying merge failure without discarding partial edits.
    fn tag_merge_bodies(&mut self, k: &mut Kernel, target: O, fillet: O) -> Result<()>;
}

impl<O: ClassObject + SolutionObject + Ord, A: ExecutiveAccess<O>> FilletTagMergeAccess<O> for A {
    fn tag_merge_edges(&self, body: O) -> Result<Vec<O>> {
        self.edges(body)
    }
    fn tag_merge_edge(&self, edge: O) -> Result<TopoEdgeView<O>> {
        self.topo_edge(edge)
    }
    fn tag_merge_attribute(&mut self, k: &Kernel) -> Result<O> {
        self.new_keep_attribute(k)
    }
    fn tag_merge_attach(&mut self, edge: O, attribute: O) -> Result<()> {
        self.add_attribute(edge, Some(attribute))
    }
    fn tag_merge_bodies(&mut self, k: &mut Kernel, target: O, fillet: O) -> Result<()> {
        self.merge_brep(k, target, fillet, None, None, true)
    }
}

/// The capabilities of the post-merge tail of `DoFilleting` (`SmFilletExecutive.cpp`
/// 3532-3644): intermediate destruction, final stitching, E-attribute remapping,
/// `RemoveTopoEdges`, `BooleanPostProcess`, the per-face `PreEdit` notification and
/// `OrientTrimmedSurfaces`. Each method is the [`ExecutiveAccess`] method of the same
/// name without its `finish_` prefix.
pub trait FilletFinishAccess<O: ClassObject + SolutionObject + Ord> {
    /// `delete m_pFilletBrep` after its intersector references have been cleared.
    ///
    /// # Errors
    /// Lookup or destruction failures.
    fn finish_delete_brep(&mut self, k: &mut Kernel, brep: O) -> Result<()>;
    /// `GetTolerance` of the target.
    ///
    /// # Errors
    /// Lookup failures.
    fn finish_tolerance(&self, k: &Kernel, brep: O) -> Result<f64>;
    /// `SmStitch::DoStitching` with the `DoFilleting` configuration.
    ///
    /// # Errors
    /// Only an unresolved handle; stitch failures are [`StitchAttempt::status`].
    fn finish_do_stitching(
        &mut self,
        k: &mut Kernel,
        brep: O,
        tolerance: f64,
        settings: StitchSettings,
    ) -> Result<StitchAttempt>;
    /// `SmAttribute::GetUsers`, preserving order.
    ///
    /// # Errors
    /// Lookup failures.
    fn finish_attribute_users(&self, attribute: O) -> Result<Vec<O>>;
    /// `SmFilletExecutive::RemoveTopoEdges`.
    ///
    /// # Errors
    /// Those of the removal.
    fn finish_remove_topo_edges(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// `SmMerge::BooleanPostProcess(bCheckAllEdges)`.
    ///
    /// # Errors
    /// Those of the post-process.
    fn finish_boolean_post_process(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
        check_all_edges: bool,
    ) -> Result<()>;
    /// `SmBrep::GetFaces`, preserving list order.
    ///
    /// # Errors
    /// Lookup failures.
    fn finish_faces(&self, brep: O) -> Result<Vec<O>>;
    /// `SmFace::Notify`.
    ///
    /// # Errors
    /// Those of the notification.
    fn finish_notify_face(
        &mut self,
        k: &mut Kernel,
        face: O,
        operation: NotifyOperation,
        data1: Option<O>,
        data2: Option<O>,
        data3: Option<O>,
    ) -> Result<()>;
    /// `SmFace::Notify(PreEdit)` of every face of `brep`, in `SmBrep::GetFaces` order, as
    /// the tail of `DoFilleting` sends it. A face's ordinary notification failure is
    /// ignored as upstream; an unported or cancelled one stops the walk.
    ///
    /// # Errors
    /// Lookup failures; an unported or cancelled notification.
    fn finish_pre_edit_faces(&mut self, k: &mut Kernel, brep: O) -> Result<()> {
        for face in self.finish_faces(brep)? {
            // SmTypes.h:659: SM_NO_GET_BREP(face) expands to a null object.
            ignored(self.finish_notify_face(
                k,
                face,
                NotifyOperation::PreEdit,
                Some(face),
                None,
                None,
            ))?;
        }
        Ok(())
    }
    /// `SmBrep::OrientTrimmedSurfaces`.
    ///
    /// # Errors
    /// Those of the orientation.
    fn finish_orient_trimmed_surfaces(
        &mut self,
        k: &mut Kernel,
        brep: O,
        outward: bool,
        maybe_not_solid: &mut bool,
        just_unify: bool,
    ) -> Result<()>;
    /// (not upstream, WR-661) Whether `brep`, which the stitch left open and whose
    /// closed-solid orientation failed with `error` (face uses gathered from both
    /// sides), is kept: its input was open and its boundary is the input's cut back where
    /// a fillet meets it (the live session's `OpenInput::keeps_open_result`). A kept body
    /// must still pass the level-2 check once the filleting is done, or the session
    /// returns `error` then.
    ///
    /// # Errors
    /// Lookup failures; unported or cancelled steps.
    fn finish_keeps_open_result(
        &mut self,
        k: &mut Kernel,
        brep: O,
        error: &SolidError,
    ) -> Result<bool>;
}

impl<O: ClassObject + SolutionObject + Ord, A: ExecutiveAccess<O>> FilletFinishAccess<O> for A {
    fn finish_keeps_open_result(
        &mut self,
        k: &mut Kernel,
        brep: O,
        error: &SolidError,
    ) -> Result<bool> {
        self.keeps_open_result(k, brep, error)
    }
    fn finish_delete_brep(&mut self, _k: &mut Kernel, brep: O) -> Result<()> {
        self.delete_brep(brep)
    }
    fn finish_tolerance(&self, k: &Kernel, brep: O) -> Result<f64> {
        self.tolerance(k, brep, false)
    }
    fn finish_do_stitching(
        &mut self,
        k: &mut Kernel,
        brep: O,
        tolerance: f64,
        settings: StitchSettings,
    ) -> Result<StitchAttempt> {
        self.do_stitching(k, brep, tolerance, None, None, settings, None, None)
    }
    fn finish_attribute_users(&self, attribute: O) -> Result<Vec<O>> {
        self.attribute_users(attribute)
    }
    fn finish_remove_topo_edges(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        self.remove_topo_edges(k, executive)
    }
    fn finish_boolean_post_process(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
        check_all_edges: bool,
    ) -> Result<()> {
        self.boolean_post_process(k, executive, check_all_edges)
    }
    fn finish_faces(&self, brep: O) -> Result<Vec<O>> {
        self.faces(brep)
    }
    fn finish_notify_face(
        &mut self,
        k: &mut Kernel,
        face: O,
        operation: NotifyOperation,
        data1: Option<O>,
        data2: Option<O>,
        data3: Option<O>,
    ) -> Result<()> {
        self.notify_face(k, face, operation, data1, data2, data3)
    }
    fn finish_orient_trimmed_surfaces(
        &mut self,
        k: &mut Kernel,
        brep: O,
        outward: bool,
        maybe_not_solid: &mut bool,
        just_unify: bool,
    ) -> Result<()> {
        self.orient_trimmed_surfaces(k, brep, outward, maybe_not_solid, just_unify, None)
    }
}

/// Native face-list completion and deletion through the retained intersector.
pub trait OriginalSurfaceDeletionAccess<O: ClassObject + SolutionObject + Ord> {
    /// Current owning faces of the actual fillet body, in traversal order.
    fn original_managed_faces(&self, body: O) -> Result<Vec<O>>;
    /// Delete the qualified list through the actual intersector and body provider.
    fn original_delete_faces(
        &mut self,
        k: &mut Kernel,
        intersector: &mut TopologyIntersector<O>,
        faces: &[O],
    ) -> Result<()>;
}
impl<O: ClassObject + SolutionObject + Ord, A: ExecutiveAccess<O>> OriginalSurfaceDeletionAccess<O>
    for A
{
    fn original_managed_faces(&self, body: O) -> Result<Vec<O>> {
        self.faces(body)
    }
    fn original_delete_faces(
        &mut self,
        k: &mut Kernel,
        intersector: &mut TopologyIntersector<O>,
        faces: &[O],
    ) -> Result<()> {
        self.delete_faces(k, intersector, faces, None)
    }
}

/// Executive member state consumed by p3, co-ported from p1. This is not the
/// constructor: p1 must supply its constructor/setup defaults and intersector.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the executive's boolean members, as upstream's
pub struct FilletExecutive<O> {
    /// `m_vFilletedVertices`, in first-insertion order (a null vertex is retained).
    pub filleted_vertices: Vec<Option<O>>,
    /// `m_pTargetBrep`.
    pub target: Option<O>,
    /// `m_pFilletBrep`.
    pub fillet: Option<O>,
    /// `m_vFilletCorners` in upstream order.
    pub corners: Vec<O>,
    /// `m_vFilletSolvers` in upstream order.
    pub solvers: Vec<O>,
    /// `m_vTopoEdges` (fillet edges until replaced by actual B-rep edges).
    pub topo_edges: Vec<Option<O>>,
    /// `m_pAttributeE`.
    pub edge_attribute: Option<O>,
    /// `m_bIsInitialized`.
    pub initialized: bool,
    /// The five operation switches.
    pub options: ExecutionOptions,
    /// `m_sErrorInfo`.
    pub error: ErrorInfo<O>,
    /// The inherited `m_vTI`; this is the existing intersector type.
    pub intersector: TopologyIntersector<O>,
    /// Inherited `m_sIntersectionEdges` (null casts retained).
    pub intersection_edges: Vec<Option<O>>,
    /// Inherited `m_sIntersectionVertices` (null casts retained).
    pub intersection_vertices: Vec<Option<O>>,
    /// `m_sLawSequenceEdgeList`: the edge sequences `CreateSequenceOfLaws` set up, each
    /// in order (added by `blend.fillet_executive_p2`).
    pub law_sequence_edges: Vec<Vec<O>>,
    /// `m_pPseudoBrep`: the fillet B-rep of fillet edges and vertices (added by
    /// `blend.fillet_executive_p1`).
    pub pseudo_brep: Option<O>,
    /// `m_vFSGs`: the fillet surface generators the executive owns (added by
    /// `blend.fillet_executive_p1`).
    pub surface_generators: Vec<O>,
    /// `m_vVertexCornerMap`: one pending-list or completed-corner slot per vertex.
    /// A null vertex is retained as `None`, matching native loader ordering.
    pub vertex_corner_map: BTreeMap<Option<O>, VertexEntry<O>>,
    /// `m_vEdgeuseSolverMap`: the fillet solver of each filleted edge use (added by
    /// `blend.fillet_executive_p1`; `blend::fillet_corner::p3::FilletExecutiveData`
    /// holds the same map over typed ids).
    pub edgeuse_solver_map: BTreeMap<O, O>,
    /// `m_pSelfIntersectionHandler` (added by `blend.fillet_executive_p1`).
    pub self_intersection_handler: Option<O>,
    /// `m_bMarkCornerPatches` (the fork's, tangency-labs/smlib `60af574`; `FALSE` from
    /// the constructor): `DoFilleting` tags each face of a set-back corner's patch with
    /// an `SM_AI_FILLET_CORNER_FACE` mark naming the corner before the merge.
    pub mark_corner_patches: bool,
    /// `m_bCliffOverflow` (the fork's, WR-631, tangency-labs/smlib@8ba4667; `FALSE` from
    /// the constructor and `SetFilletParameters`): a convex blend's rail leaves its face
    /// across a cliff; the blend is built on its faces' continuations and the material it
    /// removes is subtracted from the target.
    pub cliff_overflow: bool,
    /// Not the fork's (tangency-labs/solidcore#3497; empty from the constructor and
    /// `SetFilletParameters`): the edges of the blends that overflow in a cliff overflow taken
    /// with an End on more than one end face, which the global merge would have cut. Noted by
    /// `choose_cliff_overflow`, for the refusal of such an overflow that then does not build.
    pub(crate) merged_ends_overflow: Vec<O>,
    /// Not the fork's (SolidCraft #27668; empty from the constructor): the solvers whose
    /// blend has a rail that runs off its face past the far end of the face's side at an
    /// Nx1 end of mixed convexity ([`SolverGeometryAccess::geometry_mixed_end_run`]), each
    /// with that run. Noted by `choose_cliff_overflow`, on the rails as traced, for the
    /// refusals of a blend that then does not build or trim.
    pub end_runs: Vec<(O, EndRun<O>)>,
    /// Rail crossings on continued walls, retained with the solver that supplied them.
    pub(crate) continued_cliffs:
        BTreeMap<O, Vec<(crate::topology::EdgeId, crate::topology::FaceId)>>,
    /// `m_vOpenEnds` (the fork's, WR-631): the fillet's ends the Nx1 corner there left
    /// uncut, in a cliff overflow.
    pub open_ends: Vec<OpenEnd<O>>,
    /// `m_bOverflowFirst` (the fork's, WR-634, tangency-labs/smlib@241f7ba; `FALSE` from
    /// the constructor, kept by `SetFilletParameters`): when blends of several edges
    /// overflow across cliffs (and none of the cliff overflow's refusals applies),
    /// `CreateFilletBrep` stops after classifying the rails, building nothing, with
    /// `FilletErrorType::OverflowFirst` and [`Self::overflow_edges`]: the caller blends
    /// the edges that overflow on their own first, then what is left of the others.
    pub overflow_first: bool,
    /// `m_bClassifyOnly` (the fork's, WR-634; `FALSE` from the constructor, kept by
    /// `SetFilletParameters`): `CreateFilletBrep` always stops after classifying the
    /// rails, building nothing, with `FilletErrorType::OverflowFirst` and
    /// [`Self::overflow_edges`] the edges whose blends overflow (possibly none). Acts only
    /// with the flags of [`Self::overflow_first`].
    pub classify_only: bool,
    /// Not upstream (#10876; `false` from the constructor): the session is the blend
    /// corner's Roll-over's second pass, the concave chain
    /// ([`crate::blend::blend_corner::rollover`]): its concave overflow across the cliff is
    /// accepted (`choose_cliff_overflow`) and built as a cliff overflow.
    pub roll_over_pass: bool,
    /// Not upstream (`false` from the constructor): the session builds the pieces of edges
    /// split where their ball's contact crosses a tangent seam
    /// ([`crate::blend::contact_crossings`]; `FilletSession::set_seam_split`): its solvers are
    /// marked so ([`crate::blend::fillet_solver::p1::FilletSolver::seam_split`]).
    pub seam_split: bool,
    /// Not upstream (owner 2026-12-06; `true` from the constructor): a concave blend whose
    /// rail runs off its face across convex rims is trimmed by the planar walls beyond them
    /// (`FilletSession::set_concave_overflow_trim`).
    pub concave_overflow_trim: bool,
    /// Not upstream (#32426; `false` from the constructor): an open concave round is trimmed by
    /// the rim beside its end wall (`FilletSession::set_end_rim_trim`).
    pub end_rim_trim: bool,
    /// Not upstream (`false` from the constructor): a rail left its face across such a rim with
    /// [`Self::end_rim_trim`] off (`FilletSession::passed_end_rim`).
    pub passed_end_rim: bool,
    /// A lone round bigger than a face beside its edge keeps that face's far edge, ending on
    /// it, where it rolled past it on the face continued and swallowed it (#30466); off (the
    /// default, so a session nobody asks rolls past, as designs saved before the option do):
    /// rolls past (`FilletSession::set_keep_edges`).
    pub keep_edges: bool,
    /// Not upstream (tangency-labs/solidcraft#41793; `false` from the constructor): a round asked
    /// to keep the edges ([`Self::keep_edges`]) takes material past a far edge of its faces, no
    /// ball ending on it (`FilletSession::rolled_past_a_rim`).
    pub rolled_past_a_rim: bool,
    /// Not upstream (tangency-labs/solidcraft#36577): the solvers' approximation tolerance
    /// times this, 1 from the constructor (`FilletSession::set_tolerance_factor`).
    pub tolerance_factor: f64,
    /// Not upstream (`false` from the constructor): set by `choose_cliff_overflow`
    /// when a blend's rails took the trim of [`Self::concave_overflow_trim`]
    /// (`FilletSession::took_concave_overflow_trim`).
    pub took_concave_overflow_trim: bool,
    /// Not upstream (#16948; `false` from the constructor): a concave round whose rail leaves
    /// its face partway across a sharp edge rides that edge
    /// (`FilletSession::set_ride_edges`).
    pub ride_edges: bool,
    /// Not upstream (#16948; `false` from the constructor): set by `choose_cliff_overflow`
    /// when a blend's rail rides a sharp edge partway (`RailsFit::rides_edge`), taken with
    /// [`Self::ride_edges`] and undone by the retry of the concave overflow's trim
    /// (`FilletSession::took_concave_overflow_trim`).
    pub took_edge_ride: bool,
    /// Not upstream (#16948; `false` from the constructor): set by `choose_cliff_overflow`
    /// when a blend's rail could ride a sharp edge partway and [`Self::ride_edges`] is off
    /// (`RailsFit::could_ride_edge`, `FilletSession::left_an_edge_ride`).
    pub left_edge_ride: bool,
    /// Not upstream (`false` from the constructor): set by `choose_cliff_overflow` when a
    /// blend's rail crosses a gap in its face ([`RailsFit::crosses_gap`],
    /// `FilletSession::crossed_gap`).
    ///
    /// [`RailsFit::crosses_gap`]: crate::blend::fillet_solver::p5::RailsFit::crosses_gap
    pub crossed_gap: bool,
    /// `m_vOverflowEdges` (the fork's, WR-634; cleared by `SetFilletParameters`): the
    /// edges of the blends that overflow, in solver order, when stopped so.
    pub overflow_edges: Vec<O>,
    /// `m_vMitredEdges` (the fork's, WR-634, tangency-labs/smlib@9ba2b12; cleared by
    /// `SetFilletParameters`): when stopped for overflow first, the edges of each two
    /// blends mitred at a face's concave corner (an Nx2 corner whose
    /// [`crate::blend::fillet_corner::p3::FilletCorner::mitre`] is set), two by two, in
    /// corner order.
    pub mitred_edges: Vec<O>,
    /// Fitting tangent joins for a retry after the original overflow split refuses.
    /// These pairs never constrain the first attempt.
    pub tangent_join_edges: Vec<[O; 2]>,
    /// Edges whose ends must stay in the same overflow pass. One section runs
    /// past the other's corner and would change its end boundary if built first.
    pub overflow_end_pairs: Vec<[O; 2]>,
    /// `m_vFanSplitPoints` (the fork's, WR-665, tangency-labs/smlib@e418750; cleared by
    /// `JoinBlendedVertexFans` and when `SetFilletParameters` changes the target, kept
    /// across another preparation of the same target, which the fork clears): where a blended edge's vertex the body touches itself at
    /// was split into one vertex per fan (`SplitBlendedVertexFans`), for
    /// `JoinBlendedVertexFans`.
    pub fan_split_points: Vec<Point3>,
    /// `m_vEarlierPassFaces` (the fork's, tangency-labs/smlib@9822462, smlib#130; empty
    /// from the constructor, kept by `SetFilletParameters`): the faces an earlier pass of
    /// the same blend made (the rounds that overflow go first), added by
    /// `AddEarlierPassFace`. An edge of theirs that a later round runs on into is no
    /// partial tangent chain's end (`EndAtSmoothVertex`).
    pub earlier_pass_faces: Vec<O>,
    /// `m_dFitRadius` (the fork's, tangency-labs/smlib a3d6d81; `-1` from the
    /// constructor): with a refusal as too large ([`FilletErrorType::NoRoom`]), the largest
    /// size that builds, of kind [`Self::fit_kind`]: `> 0`, `0` when none does, `< 0` when
    /// not known (a radius law, a cause with no size). Read it with [`Self::fit_size`].
    pub fit_radius: f64,
    /// `m_pFitEdge`: the blended edge [`Self::fit_radius`] is for.
    pub fit_edge: Option<O>,
    /// `m_lFitKind`: what [`Self::fit_radius`] sizes.
    pub fit_kind: FitKind,
    /// Not the fork's (SolidCraft #27832): the open bound [`Self::fit_radius`] was taken from
    /// (`NoteOpenFit`'s `dLimit`, in the fit's own units), before the fit margin came off it;
    /// `< 0` where the fit is no open bound less its margin. Read it with
    /// [`Self::fit_open_limit`].
    pub fit_open_limit: f64,
    /// `m_dFitSetBack` (the fork's, smlib#104 f1d81f4; `-1` from the constructor): with a
    /// setback corner refused as too short for a convex fill ([`FilletErrorType::NoRoom`]),
    /// the least setback that builds one: `> 0`, `0` when none does, `< 0` when not that
    /// cause (`NoteFitSetBack`).
    pub fit_setback: f64,
    /// Not upstream (#15906): set while the rails' classification recomputes the edges of
    /// the corners it adjusted (`classify_solver_rails_with_adjusted`), the pass an End at a
    /// smooth vertex that waited for the rails' rollover is built in. An End that would wait
    /// again then has no later pass to build its edges, so it fails instead.
    pub rollover_adjusting: bool,
    /// Not upstream (tangency-labs/solidcraft#38477): the corners whose end rib waits for the
    /// rails' rollover to place a rail's end, with that end, where the rail's traced end stands
    /// in until then. The rails' classification computes the edges of each, and fails a corner
    /// whose end still stands in (`FilletVertex::stands_in`) or is not solved, so no corner
    /// goes on without its rib and none is built to the stand-in.
    pub awaiting_rollover: Vec<(O, crate::topology::VertexId)>,
    /// Not the fork's (#29989): a refusal of a rail below the solvers' resolution
    /// ([`NoRoomReason::RailBelowResolution`]) held back while the blend is built fitted at
    /// the part's own tolerance, with the refusal's record as it stood. The filleting puts
    /// it back if that build fails or its result fails the level-2 check.
    pub rail_retry: Option<RailRetry<O>>,
    /// Not the fork's: a refusal of an End for its size, held back while the blend is built
    /// with that End's round carried on to the one facing it. The filleting puts it back if
    /// that build fails without naming a size; a built blend keeps it, for a caller that then
    /// finds the result unusable.
    pub held_end: Option<HeldEnd<O>>,
    /// Not the fork's: set where [`Self::refuse_polygons_taken_whole`] refused blends that
    /// take a polygon face whole at its limit, every such face's blends within the edge's
    /// tolerance of the size that leaves a point or a segment of it (not past it). There the
    /// face's limiting topology is what the blends build: each blend alone, the bodies
    /// intersected (the caller's to build: the session reads it with
    /// [`super::session::FilletSession::polygons_taken_at_their_limit`]).
    pub polygons_at_their_limit: bool,
    /// Not the fork's: set where the blends take some polygon face nearly whole, within the
    /// fit margin of its limit but past the tolerance under it, and none past it: the face is
    /// kept, a strip narrower than the margin, which the traced build may fail to make. The
    /// caller then builds each blend alone and intersects the bodies, keeping that strip
    /// ([`super::session::FilletSession::polygons_near_their_limit`]).
    pub polygons_near_their_limit: bool,
}

/// Not the fork's: a held-back refusal of an End for its size ([`FilletExecutive::held_end`]).
#[derive(Debug, Clone)]
pub struct HeldEnd<O> {
    /// The refusal.
    pub refusal: crate::blend::blend_corner::end::EndRefusal,
    /// The blended edge its fit names.
    pub edge: Option<O>,
    /// The middle of that edge, which the built blend no longer has.
    pub at: Option<Point3>,
    /// The face the round is too large to end on, and a point inside it.
    pub narrow: Option<(O, Point3)>,
    /// The error record as the refusal found it.
    pub error: ErrorInfo<O>,
    /// [`FilletExecutive::fit_setback`] as the refusal found it.
    pub fit_setback: f64,
}

/// Not the fork's (#29989): a held-back refusal of a rail below the solvers' resolution
/// ([`FilletExecutive::rail_retry`]).
#[derive(Debug, Clone)]
pub struct RailRetry<O> {
    /// The least fit of the refused rails, judged at the solvers' own resolution.
    pub rail: crate::blend::fillet_exact::RailBelowResolution,
    /// The blended edge of that rail's solver.
    pub edge: Option<O>,
    /// The error record as the refusal found it.
    pub error: ErrorInfo<O>,
    /// [`FilletExecutive::fit_setback`] as the refusal found it.
    pub fit_setback: f64,
}

impl<O: Copy> FilletExecutive<O> {
    /// `NoteFitRadius(dRadius, pEdge, lKind)` (the fork's): a refusal's largest size that
    /// builds, for the blend of `edge`.
    pub fn note_fit_radius(&mut self, radius: f64, edge: Option<O>, kind: FitKind) {
        self.fit_radius = radius;
        self.fit_edge = edge;
        self.fit_kind = kind;
        self.fit_open_limit = -1.0;
    }

    /// Not the fork's (SolidCraft #27832): the open bound the noted fit is a margin under
    /// ([`Self::note_open_fit`]): no size at or past it builds, and the sizes between the fit
    /// and it may. A zero margin keeps the bound equal to the estimate.
    /// `None` where no geometric bound was noted.
    #[must_use]
    pub fn fit_open_limit(&self) -> Option<f64> {
        (self.fit_radius >= 0.0
            && self.fit_open_limit > 0.0
            && self.fit_open_limit >= self.fit_radius)
            .then_some(self.fit_open_limit)
    }

    /// The largest size that builds the refused blend, when the refusal's cause has one
    /// (`m_dFitRadius >= 0`, as the fork's capi `smlib_blend_fit_size` reads it).
    #[must_use]
    pub fn fit_size(&self) -> Option<FitSize<O>> {
        (self.fit_radius >= 0.0).then_some(FitSize {
            size: self.fit_radius,
            edge: self.fit_edge,
            kind: self.fit_kind,
        })
    }
}

impl<O: Copy + PartialEq> FilletExecutive<O> {
    /// The fork's `NoteError(SM_FILERR_NO_ROOM, comment)` and `NoteFitRadius(fit, edge)` of an
    /// End's `refusal`, whose fit names `edge`, with its typed reason where it has one, for an
    /// application to answer (not the fork's), and as its site the face `narrow` it is too
    /// large to end on, by a point inside it (SolidCraft #10971).
    pub(crate) fn note_end_refusal(
        &mut self,
        refusal: &crate::blend::blend_corner::end::EndRefusal,
        edge: Option<O>,
        narrow: Option<(O, Point3)>,
    ) {
        self.error
            .note_error(FilletErrorType::NoRoom, Some(&refusal.comment));
        if refusal.reason.is_some() {
            self.error.no_room = refusal.reason;
        }
        if let Some((face, at)) = narrow {
            // every field of the site: an earlier failure's edge or vertex may still be there
            self.error.edge = edge;
            self.error.vertex = None;
            self.error.side_face = None;
            self.error.end_face = Some(face);
            self.error.location = Some(at);
            self.error.no_room_without_site = false;
        }
        self.note_fit_radius(refusal.fit, edge, FitKind::Radius);
    }

    /// Not the fork's: holds back `refusal` ([`Self::held_end`]), of the End whose round is
    /// carried on; of several, the one naming the least size stays.
    pub(crate) fn hold_end(
        &mut self,
        refusal: crate::blend::blend_corner::end::EndRefusal,
        edge: Option<O>,
        at: Option<Point3>,
        narrow: Option<(O, Point3)>,
    ) {
        if self
            .held_end
            .as_ref()
            .is_none_or(|held| refusal.fit < held.refusal.fit)
        {
            self.held_end = Some(HeldEnd {
                refusal,
                edge,
                at,
                narrow,
                error: self.error.clone(),
                fit_setback: self.fit_setback,
            });
        }
    }

    /// Not the fork's: puts back the refusal [`Self::held_end`] held, as the End would have
    /// made it then.
    ///
    /// # Errors
    /// The refusal.
    pub(crate) fn refuse_held_end(&mut self, held: HeldEnd<O>) -> Result<()> {
        self.error = held.error;
        self.fit_setback = held.fit_setback;
        self.note_end_refusal(&held.refusal, held.edge, held.narrow);
        Err(SolidError::blend(
            "SmBlendCorner::CalcEndEdgeGeom",
            BlendFailure::CornerRefused,
        ))
    }
}

/// `SmFilletExecutive::SmFilletOpenEnd` (the fork's, WR-631): an end of a fillet the Nx1
/// corner there left uncut, its rails missing its side edges, in a cliff overflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenEnd<O> {
    /// `m_pSolver`: the solver of the filleted edge.
    pub solver: O,
    /// `m_pVertex`: the edge's vertex at that end.
    pub vertex: O,
    /// `m_pEndFace`: the face whose surface's continuation cuts the fillet off there.
    pub end_face: O,
    /// Not the fork's (WR-674): the
    /// fillet is cut off by its section through the vertex, the plane normal to the
    /// filleted edge there, not by `end_face` (then one of the filleted edge's faces).
    pub section: bool,
}

/// Error-only corner metadata, requested only after a corner operation fails.
#[derive(Debug, Clone)]
pub struct CornerView<O> {
    /// `GetFilletedVertex()`; failure reporting accepts null.
    pub vertex: Option<O>,
    /// `GetCornerType()`.
    pub corner_type: FilletCornerType,
    /// `GetName(sBuff, SM_TBLOCK_SIZE)`.
    pub name: String,
}

/// Metadata of a recorded fillet edge, owned by fillet-geometry p2.
#[derive(Debug, Clone, Copy)]
pub struct TopoEdgeView<O> {
    /// `GetFilletEdgeType() == SM_FE_ON_EDGE`.
    pub on_edge: bool,
    /// Whether `GetCurve()` is non-null.
    pub has_curve: bool,
    /// `m_pFilletBrepEdge1`.
    pub brep_edge: Option<O>,
}

/// Stitch outputs read by this executive. Ordinary errors must still preserve the
/// counts already written by C++; `Unported` remains a `Result` error.
#[derive(Debug, Clone)]
pub struct StitchAttempt {
    /// `eStat` converted to a Rust error, if any.
    pub status: Option<SolidError>,
    /// `lNumStitched`.
    pub stitched: u64,
    /// `lNumLamina`.
    pub lamina: u64,
    /// `dMaxVGap`.
    pub max_vertex_gap: f64,
    /// `dMaxEGap`.
    pub max_edge_gap: f64,
}

impl StitchAttempt {
    /// The attempt a `SmBrep::StitchFaces` call ([`crate::topology::brep::p4::stitch_faces`])
    /// reports: its counts and gaps, or its failure as `status` with zero counts and
    /// gaps (the callers read none of them after a failure). [`SolidError::Unported`]
    /// propagates.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the stitch.
    pub fn from_stitch(r: Result<crate::topology::brep::p4::StitchOutcome>) -> Result<Self> {
        match r {
            Ok(o) => Ok(Self {
                status: None,
                stitched: u64::from(o.stitched_edges),
                lamina: u64::from(o.lamina_edges),
                max_vertex_gap: o.max_vertex_edge_gap,
                max_edge_gap: o.max_edge_face_trim_curve_gap,
            }),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(e) => Ok(Self {
                status: Some(e),
                stitched: 0,
                lamina: 0,
                max_vertex_gap: 0.0,
                max_edge_gap: 0.0,
            }),
        }
    }
}

/// Retained operations for the native ordered geometry/corner insertion component.
pub trait TopologyInsertionAccess<O: ClassObject + SolutionObject + Ord> {
    /// Copy the current solver's geometry list at its native traversal position.
    /// # Errors
    /// Missing actual solver context.
    fn insertion_solver_geoms(&self, solver: O) -> Result<Vec<O>>;
    /// Insert one actual geometry through the retained intersector.
    /// # Errors
    /// The original geometry insertion error.
    fn insertion_geom_topology(
        &mut self,
        k: &mut Kernel,
        geom: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// Insert one actual corner after all solver geometries.
    /// # Errors
    /// The original corner insertion error.
    fn insertion_corner_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
}
impl<O, A> TopologyInsertionAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn insertion_solver_geoms(&self, solver: O) -> Result<Vec<O>> {
        ExecutiveAccess::solver_geoms(self, solver)
    }
    fn insertion_geom_topology(
        &mut self,
        k: &mut Kernel,
        geom: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::insert_geom_topology(self, k, geom, executive)
    }
    fn insertion_corner_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::insert_corner_topology(self, k, corner, executive)
    }
}

/// Dependency access. Handles must preserve object identity across B-reps and
/// resolve topology through typed `Brep` arenas. Required methods read dependency
/// records or adapt existing APIs; default methods are precisely the missing calls, with complete arguments.
/// Parent-linked corner/solver/geometry operations receive the live executive,
/// including its options, lists, error info and intersector. Adapters must not
/// retain a second executive or intersector; writes must be visible to the next phase.
/// No claimed solver/corner implementation or record is reproduced here.
pub trait ExecutiveAccess<O: ClassObject + SolutionObject + Ord> {
    /// The actual retained solver base, borrowed from its concrete solver object.
    fn solver_base(&self, solver: O) -> Result<&crate::blend::fillet_solver::p1::FilletSolver>;
    /// The same actual solver for a native member write.
    fn solver_base_mut(
        &mut self,
        solver: O,
    ) -> Result<&mut crate::blend::fillet_solver::p1::FilletSolver>;
    /// `GetSurface(rail)`, including the actual geometry-for-surfaces fallback.
    fn solver_has_surface(&self, solver: O, rail: usize) -> Result<bool>;
    /// G1 knots from the edge's actual knots and existing-or-created curve cache.
    fn edge_g1_knots(&mut self, k: &Kernel, edge: O) -> Result<Vec<f64>>;
    /// `edgeuse->GetVertexuse()->GetVertex()`; a null vertex remains null.
    fn edgeuse_vertex(&self, edgeuse: O) -> Result<Option<O>>;
    /// `GetName`, `GetCornerType`, `GetFilletedVertex` for error reporting only.
    fn corner_error_info(&self, corner: O, executive: &FilletExecutive<O>)
        -> Result<CornerView<O>>;
    /// `SmFilletCorner::IsBlendingCorner`.
    fn is_blending_corner(&self, corner: O) -> Result<bool>;
    /// `SmFilletCorner::IsTangentCorner`; called only for blending corners.
    fn is_tangent_corner(&self, corner: O) -> Result<bool>;
    /// `SmFilletCorner::GetFilletSolvers`; called only for tangent blending corners.
    /// This is owned logic, not a field accessor. Upstream repeats the lookup of
    /// `m_pSolverEUs[0]` for every entry, through the current executive's solver list
    /// (`SmFilletCorner.cpp:4067-4075`); adapters must preserve that quirk. Delegate to
    /// the already ported `blend::fillet_corner::p1::FilletCorner::fillet_solvers`
    /// (fillet corner p1), which does.
    fn corner_solvers(&self, corner: O, executive: &FilletExecutive<O>) -> Result<Vec<O>>;
    /// `SmFilletCorner::GetFilletedVertex`.
    fn corner_vertex(&self, corner: O) -> Result<Option<O>>;
    /// `SmFilletCorner::GetThisApproxTol3d`.
    fn corner_approx_tolerance(&self, corner: O) -> Result<f64>;
    /// `SmFilletSolver::m_vFilletGeoms`, copied only where the caller needs them.
    fn solver_geoms(&self, solver: O) -> Result<Vec<O>>;
    /// Live indexed access to `m_vFilletGeoms`, without copying its full array.
    fn solver_geom(&self, solver: O, index: usize) -> Result<Option<O>>;
    /// `SmFilletSolver::GetEdgeuse(0)->GetEdge()`.
    fn solver_edge(&self, solver: O) -> Result<O>;
    /// The fork's `RailsFitTheirFaces(rbFit, rbRollsOver, rbIntoMaterial)` for `solver`
    /// ([`SolverGeometryAccess::geometry_rails_fit_judged`]). Only an accessor with a live
    /// pseudo-B-rep can judge it.
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context.
    fn solver_rails_fit_judged(&mut self, k: &mut Kernel, solver: O) -> Result<RailsFit> {
        let _ = (k, solver);
        Err(SolidError::unported(
            "SmFilletSolver::RailsFitTheirFaces (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// The fork's `EndSectionsFitTheirFaces` for `solver`
    /// ([`SolverGeometryAccess::geometry_end_sections_fit`]). Only an accessor with a live
    /// pseudo-B-rep can judge it.
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context.
    fn solver_end_sections_fit(&mut self, k: &mut Kernel, solver: O) -> Result<bool> {
        let _ = (k, solver);
        Err(SolidError::unported(
            "SmFilletSolver::EndSectionsFitTheirFaces (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// The fork's `FacesOutlastTheirBlends` over `solvers`
    /// ([`SolverGeometryAccess::geometry_faces_outlast`]).
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context.
    fn solvers_faces_outlast(&mut self, k: &mut Kernel, solvers: &[O]) -> Result<bool> {
        let _ = (k, solvers);
        Err(SolidError::unported(
            "SmFilletExecutive::FacesOutlastTheirBlends (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// The fork's `BandsClearOtherRails` over `solvers`
    /// ([`SolverGeometryAccess::geometry_bands_clear_other_rails`]).
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context.
    fn solvers_bands_clear_other_rails(&mut self, k: &mut Kernel, solvers: &[O]) -> Result<bool> {
        let _ = (k, solvers);
        Err(SolidError::unported(
            "SmFilletExecutive::BandsClearOtherRails (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// `SmFilletSolver::GetThisApproxTol3d`.
    fn solver_approx_tolerance(&self, solver: O) -> Result<f64>;
    /// `SmFilletGeom::m_pFilletSurface->GetOwner()`, cast to face.
    fn geom_face(&self, geom: O) -> Result<Option<O>>;
    /// Metadata of `m_vTopoEdges` entries.
    fn topo_edge(&self, edge: O) -> Result<TopoEdgeView<O>>;
    /// `SmVertex::GetPoint`.
    fn vertex_point(&self, vertex: O) -> Result<Point3>;
    /// `SmEdge::GetCurve()->GetEnds`.
    fn edge_curve_ends(&self, k: &Kernel, edge: O) -> Result<(Point3, Point3)>;
    /// `SetCalcAsConstRad`.
    fn set_calc_as_const_rad(&mut self, corner: O, value: bool) -> Result<()>;
    /// Allocate `SmBrep()` in the executive context.
    fn new_brep(&mut self, k: &Kernel) -> Result<O>;
    /// Delete a B-rep after its intersector references have been cleared.
    fn delete_brep(&mut self, brep: O) -> Result<()>;
    /// `GetTolerance` / `SmTol::GetApproxTol3d` with `approx=true`.
    fn tolerance(&self, k: &Kernel, brep: O, approx: bool) -> Result<f64>;
    /// `m_bEditingEnabled`.
    fn editing_enabled(&self, brep: O) -> Result<bool>;
    /// Store `m_bEditingEnabled`.
    fn set_editing_enabled(&mut self, brep: O, enabled: bool) -> Result<()>;
    /// `SmBrep::GetEdges`, preserving list order.
    fn edges(&self, brep: O) -> Result<Vec<O>>;
    /// `SmBrep::GetVertices`, preserving list order.
    fn vertices(&self, brep: O) -> Result<Vec<O>>;
    /// `SmBrep::GetFaces`, preserving list order.
    fn faces(&self, brep: O) -> Result<Vec<O>>;
    /// `SmAObject::AddAttribute` (null is passed through).
    fn add_attribute(&mut self, edge: O, attribute: Option<O>) -> Result<()>;
    /// `new SmAttribute(SM_AI_FILLET_EDGES, SM_AB_STANDALONE_REFERENCE)`.
    fn new_keep_attribute(&mut self, k: &Kernel) -> Result<O>;
    /// `SmAttribute::GetUsers`, preserving order.
    fn attribute_users(&self, attribute: O) -> Result<Vec<O>>;
    /// Destroy temporary attributes and unlink their users, including on errors.
    fn delete_attribute(&mut self, attribute: O) -> Result<()>;
    /// Mark common edges and vertices using one lock per distinct context, then
    /// invoke the body while those locks are held. Both mark types and context
    /// identities must be preserved (fillet context first). Each pair lists
    /// objects in mark-write order: other/target for vertices, target/other for
    /// edges; resolve each object's context, never infer it from tuple position.
    fn with_marks<T>(
        &mut self,
        k: &mut Kernel,
        target: O,
        fillet: O,
        mates: &[(O, O)],
        body: impl FnOnce(&mut Self, &mut Kernel, &[ContextMark]) -> Result<T>,
    ) -> Result<T>;
    /// `SmFace::ShrinkGeometry()` with its header defaults; status is ignored.
    /// Legacy indexed adapters (not upstream, tangency-labs/solidcore#472) run
    /// [`crate::topology::face::p1::shrink_geometry_with`] with
    /// [`crate::nurbs::b_spline_surface_n_lib::p2::TrimOptions::snap_roundoff_to_knots`],
    /// so that a fillet face whose domain lies a rounding error inside a knot of its
    /// round keeps no sliver span (upstream's `TrimWithDomain` leaves one of
    /// `10 * SM_EFF_ZERO_SQRT * (1 + |u|)`).
    fn shrink_face(&mut self, k: &mut Kernel, face: O) -> Result<()>;
    /// `SmFace::Notify`, adapting to `topology::face::p3::notify` with the
    /// caller's live notification records, attributes and surface trim cache.
    /// All notification arguments are retained, including null.
    fn notify_face(
        &mut self,
        k: &mut Kernel,
        face: O,
        operation: NotifyOperation,
        data1: Option<O>,
        data2: Option<O>,
        data3: Option<O>,
    ) -> Result<()>;
    /// `SmMerge::BooleanPostProcess`, using its actual intersector and recorded
    /// intersection lists (the implementation is already ported in merge p1).
    fn boolean_post_process(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
        check_all_edges: bool,
    ) -> Result<()>;

    /// `SmFilletExecutive::CreateFilletCorners`: the implementor runs
    /// [`FilletExecutive::create_fillet_corners`] with its `SmFilletCorner::Create`
    /// factory (the live session creates its corners itself).
    fn create_corners(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
        error: Option<&mut ErrorInfo<O>>,
    ) -> Result<()>;

    /// `SmFilletExecutive::ProcessSmoothEdgeSequences` (`blend.fillet_executive_p2`).
    fn process_smooth_edge_sequences(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        executive.process_smooth_edge_sequences(k, self)
    }

    /// Pure virtual `SmFilletCorner::MakeCornerTopology` dispatch. Concrete
    /// overrides are not assigned to units.json; adapters must use the corner
    /// owner's implementation rather than inventing an UNPORTED owner here.
    fn make_corner_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        _executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletCorner::CalcCornerVertGeom`: delegate to the already ported
    /// `blend::fillet_corner::p1::FilletCorner::calc_corner_vert_geom` (fillet corner
    /// p1) on the corner `corner` resolves to, with its `CornerEnv`.
    fn calc_corner_vertices(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletCorner::CheckAndFixDegeneracy`: delegate to the already ported
    /// `blend::fillet_corner::p1::FilletCorner::check_and_fix_degeneracy` (fillet corner
    /// p1) on the corner `corner` resolves to, with its `CornerEnv`.
    fn check_degeneracy(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<bool>;

    /// Virtual `AdjustTopology` dispatch: delegate to the ported
    /// `blend::fillet_corner::p3::FilletCorner::adjust_topology`, which runs
    /// `SmFilletNx2Corner::AdjustTopology`, `SmFilletConvexNxNCorner::AdjustTopology`
    /// (`blend.fillet_corner_p2`) and the base, 4x3 and `NxN` versions
    /// (`blend.fillet_corner_p1`: `return SM_SUCCESS`).
    fn adjust_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// Virtual `AdjustTangentCorner` dispatch: the base class's `return SM_SUCCESS`
    /// (`blend.fillet_corner_p1`) at every corner since the Nx2 and closed Nx1 overrides
    /// went (the fork's smlib#113, 34288e5 and caa67d0; #2400).
    fn adjust_tangent_corner(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletCorner::CalcCornerEdgeGeom`: delegate to the already ported
    /// `blend::fillet_corner::p1::FilletCorner::calc_corner_edge_geom` (fillet corner
    /// p1) on the corner `corner` resolves to, with its `CornerEnv`.
    fn calc_corner_edges(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletCorner::ReInitializeCornerEdges`: delegate to the already ported
    /// `blend::fillet_corner::p1::FilletCorner::re_initialize_corner_edges` (fillet
    /// corner p1) on the corner `corner` resolves to.
    fn reinitialize_corner_edges(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletCorner::CalcCornerGeom()` (`SmFilletExecutive.cpp:2448`): delegate to
    /// the already ported `blend::fillet_corner::p3::FilletCorner::calc_corner_geom`
    /// (fillet corner p3) on the corner `corner` resolves to, with its `CornerEnv`
    /// (the target and fillet B-reps and the executive's solvers and edge-use map).
    /// Its status is returned unchanged; the caller handles it as upstream does.
    fn calc_corner_geom(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// Virtual `CalcFilletGeom` dispatch. The base is
    /// `blend::fillet_solver::p4::FilletSolver::calc_fillet_geom` (it takes the solver
    /// as its `FilletSolverOps`, the target and pseudo B-reps and the solver table);
    /// the `SmSurfaceSurfaceFS` override is `blend.fillet_standard_solver_p2`'s.
    /// Adapters dispatch by concrete solver type.
    fn calc_fillet_geom(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletSolver::TrimRails()` (`SmFilletExecutive.cpp:2350`): delegate to the
    /// already ported `blend::fillet_solver::p1::FilletSolver::trim_rails` (fillet
    /// solver p1) on the solver `solver` resolves to. Its status is returned
    /// unchanged; the caller handles it as upstream does.
    fn trim_rails(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletSolver::TestRollOver(sAdjustedCorners)` (`SmFilletExecutive.cpp:2384`):
    /// delegate to the already ported `FilletSolver::test_roll_over` in
    /// `blend::fillet_solver::p5` on the solver `solver` resolves to. Its status is
    /// returned unchanged; the caller handles it as upstream does.
    fn test_rollover(
        &mut self,
        k: &mut Kernel,
        solver: O,
        adjusted_corners: &mut Vec<O>,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmBrep::SetTolerance(sZoneTol3d, bUpdateOnlyIfLarger, bCascadeToBndries)`:
    /// delegate to the already ported `topology::brep::p2::set_tolerance` (brep p2) on
    /// the B-rep `brep` resolves to, passing every argument. Upstream's `SetTolerance`
    /// is `void`, so the callers ignore any non-`Unported` error
    /// (`SmFilletExecutive.cpp:2439`, `:2509`).
    fn set_brep_tolerance(
        &mut self,
        k: &mut Kernel,
        brep: O,
        tolerance: f64,
        update_only_if_larger: bool,
        cascade_to_boundaries: bool,
    ) -> Result<()>;

    /// `SmFilletGeom::MakeFaceBrep(m_pFilletBrep)`: delegate to the already ported
    /// `blend::fillet_geom::p4::FilletBrep::make_face_brep` (fillet geom p4) on the
    /// fillet geometry `geom` resolves to, with the executive's solver table, the
    /// fillet B-rep `brep` resolves to (the face is built there) and that B-rep's notify
    /// environment. Its status is returned unchanged; the caller ignores a failure as
    /// upstream does (`SmFilletExecutive.cpp:2519`).
    fn make_face_brep(
        &mut self,
        k: &mut Kernel,
        geom: O,
        brep: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmBrep::StitchFaces(tol, ..., pOptFaces, bAllowSpineEdges)`: delegate to the
    /// already ported `topology::brep::p4::stitch_faces` (brep p4) on the B-rep `brep`
    /// resolves to, passing every argument, and report it as
    /// [`StitchAttempt::from_stitch`] does.
    fn stitch_faces(
        &mut self,
        k: &mut Kernel,
        brep: O,
        tolerance: f64,
        faces: Option<&[O]>,
        allow_spine_edges: bool,
    ) -> Result<StitchAttempt>;
    /// [`Self::stitch_faces`] of every face of `brep` keeping a fillet's own edge where a
    /// patch of `corners` meets it
    /// ([`FaceStitchAccess::stitch_body_keeping_fillet_edges`]).
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context; as [`Self::stitch_faces`].
    fn stitch_faces_keeping_fillet_edges(
        &mut self,
        k: &mut Kernel,
        brep: O,
        tolerance: f64,
        corners: &[O],
    ) -> Result<StitchAttempt> {
        let _ = (k, brep, tolerance, corners);
        Err(SolidError::unported(
            "SmFilletPatchStitchCallback",
            "blend.fillet_executive_p3",
        ))
    }

    /// `SmFilletExecutive::DoPiecewiseMerge` on the implementor's bodies (the live
    /// session's port is `FilletSession`'s piecewise merge).
    fn piecewise_merge(&mut self, k: &mut Kernel, executive: &mut FilletExecutive<O>)
        -> Result<()>;

    /// `SmFilletExecutive::SetFilletBrepEdgeMap` (`blend.fillet_executive_p2`).
    fn set_fillet_brep_edge_map(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        executive.set_fillet_brep_edge_map(k, self)
    }

    /// `SmFilletGeom::InsertIntersectionTopology()`: delegate to the already ported
    /// `blend::fillet_geom::p4::FilletBrep::insert_intersection_topology` (fillet geom
    /// p4) on the fillet geometry `geom` resolves to, with the executive's solver table,
    /// the target B-rep (`executive.target`) and the fillet B-rep
    /// (`executive.fillet`). Its status propagates (`SER`, `SmFilletExecutive.cpp:3113`).
    fn insert_geom_topology(
        &mut self,
        k: &mut Kernel,
        geom: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `SmFilletCorner::InsertIntersectionTopology()`: delegate to the already ported
    /// `blend::fillet_corner::p1::FilletCorner::insert_intersection_topology_with_context` (fillet
    /// corner p1) on the corner `corner` resolves to, with the executive's insertion
    /// context (its topology intersector, the target and fillet B-reps). Its status propagates (`SER`, `SmFilletExecutive.cpp:2758`,
    /// `:3148`).
    fn insert_corner_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// Delegate to the live intersector's already ported
    /// `TopologyIntersector::intersect_insert_relate` (boolean intersector p2),
    /// using this adapter's `IntersectorBrep` view and stable intersector handle.
    /// Preserve its mutations on error; p3 does not consume its deleted list.
    fn intersect_insert_relate(
        &mut self,
        k: &mut Kernel,
        intersector: &mut TopologyIntersector<O>,
    ) -> Result<()>;

    /// `SmFilletGeom::TrimOriginalSurfaces(rKept, rDeleted, rMarkLocks)`: delegate to
    /// the already ported
    /// `blend::fillet_geom::p6::FilletBrep::trim_original_surfaces_with_solver`
    /// (fillet geom p6) on the fillet geometry `geom` resolves to, with the fillet
    /// B-rep (`executive.fillet`), the target B-rep (`executive.target`), the
    /// executive's topology-intersector mates and the geometry's solver; the faces it
    /// collects resolve back to handles in `kept_faces` / `deleted_faces`.
    fn trim_original_surfaces(
        &mut self,
        k: &mut Kernel,
        geom: O,
        kept_faces: &mut Vec<O>,
        deleted_faces: &mut Vec<O>,
        marks: &[ContextMark],
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// Delegate to the live intersector's already ported
    /// `TopologyIntersector::delete_faces` (boolean intersector p2), using this
    /// adapter's `IntersectorBrep` view and preserving every argument.
    fn delete_faces(
        &mut self,
        k: &mut Kernel,
        intersector: &mut TopologyIntersector<O>,
        faces: &[O],
        keep_as_wires: Option<&[O]>,
    ) -> Result<()>;

    /// `target->MergeBrep(other, pOptCopyBrepMap, pOptReverseMap, bAddAnalytics)`: the
    /// owner of the B-reps implements it with `topology::brep::p3::merge_brep` (a
    /// stateless owner through `topology::brep::p3::with_kernel_callbacks`, `other`
    /// enrolled in the same identity domain), as `IntersectorBrep::brep_delete_face`.
    ///
    /// # Errors
    ///
    /// Those of the merge; an owner with no B-rep behind a handle returns its own error.
    fn merge_brep(
        &mut self,
        k: &mut Kernel,
        target: O,
        other: O,
        copy_map: Option<&mut CopyBrepMap<O>>,
        reverse_map: Option<&mut CopyBrepMap<O>>,
        add_analytics: bool,
    ) -> Result<()>;

    /// `SmStitch::DoStitching` (`SmFilletExecutive.cpp:3559-3576`). Delegate to the
    /// already ported `heal::stitch::p2::Stitch::do_stitching` (heal stitch p2) on the
    /// B-rep `brep` resolves to:
    /// - build the `Stitch` with `DefaultStitchCallback` (upstream's base
    ///   `SmStitchCallback`) and `tolerance` as its stitch tolerance, and copy every
    ///   [`StitchSettings`] field onto the `Stitch` field of the same name;
    /// - pass the candidate lists through (`DoFilleting` passes `None` for both);
    /// - pass a `MinGapRequest` with `vertex` and `edge` set by whether
    ///   `min_vertex_gap` and `min_edge_gap` are `Some` (both `false` from
    ///   `DoFilleting`, whose call omits the min-gap out-params), writing the
    ///   reported gaps back when requested;
    /// - map `Stitching.{stitched_edges, lamina_edges, max_vertex_gap, max_edge_gap}`
    ///   to [`StitchAttempt`]`.{stitched, lamina, max_vertex_gap, max_edge_gap}` with
    ///   `status: None`; an error from `do_stitching` becomes `status: Some(error)`
    ///   with zero counts and gaps (the outputs `DoStitching` initialises), so the
    ///   retry loop sees it as upstream's `eStat`. Return `Err` only when the handle
    ///   cannot be resolved.
    ///
    /// `Stitch` keeps no state between calls besides its options and tolerance, so
    /// one `Stitch` per call matches upstream's single `sStitch` whose tolerance
    /// `SetStitchTol3d` doubles between tries.
    ///
    /// Once this is wired to a live `Brep`, UB-197 (`DoStitching` keeps using an edge
    /// that a failed glue deleted) applies: `DoFilleting` sets
    /// `m_bIgnoreProblems = TRUE`, so a failed glue does not stop the stitch.
    fn do_stitching(
        &mut self,
        k: &mut Kernel,
        brep: O,
        tolerance: f64,
        candidate_vertices: Option<&[O]>,
        candidate_edges: Option<&[O]>,
        settings: StitchSettings,
        min_vertex_gap: Option<&mut f64>,
        min_edge_gap: Option<&mut f64>,
    ) -> Result<StitchAttempt>;

    /// `SmFilletExecutive::RemoveTopoEdges`: the owner of the B-reps implements it with
    /// [`crate::blend::fillet_executive::p1::remove_topo_edges`] on the target B-rep and
    /// the edges of `executive.topo_edges`. That function notifies through local
    /// environments only, so an owner tracking attribute users or identities of the
    /// deleted edges, vertices and surfaces (the topo edges are the fillet-edges
    /// attribute's users) updates them itself.
    fn remove_topo_edges(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// `brep->OrientTrimmedSurfaces(bNormalsOutward, rbMaybeNotSolid, bJustUnifyNormals,
    /// pOptFacesToSwapUV)`: the owner of the B-reps implements it with
    /// `topology::brep::p3::orient_trimmed_surfaces`, writing its
    /// `maybe_not_closed_solid` to `maybe_not_solid`.
    ///
    /// # Errors
    ///
    /// Those of the orientation; an owner with no B-rep behind a handle returns its own
    /// error.
    fn orient_trimmed_surfaces(
        &mut self,
        k: &mut Kernel,
        brep: O,
        outward: bool,
        maybe_not_solid: &mut bool,
        just_unify: bool,
        faces_to_swap_uv: Option<&mut Vec<O>>,
    ) -> Result<()>;

    /// (not upstream, WR-661) [`FilletFinishAccess::finish_keeps_open_result`]: whether
    /// `brep`, left open by the stitch, is kept by the orientation's pass-over.
    ///
    /// # Errors
    /// Lookup failures; unported or cancelled steps.
    fn keeps_open_result(&mut self, k: &mut Kernel, brep: O, error: &SolidError) -> Result<bool>;

    // ---- added by blend.fillet_executive_p2 (PR #267) --------------------------------

    /// `SmFilletGeom::GetFilletSurface() != NULL`.
    fn geom_has_surface(&self, geom: O) -> Result<bool>;
    /// The rails of a fillet geometry in `SetFilletBrepEdgeMap`'s order:
    /// `m_vRails[0]`, `m_vRails[1]`, then `m_vOtherRails1` and `m_vOtherRails2`
    /// (`None` for a null entry).
    fn geom_rails(&self, geom: O) -> Result<Vec<Option<O>>>;
    /// `SmFilletGeom::m_vSideEUs`, in order.
    fn geom_side_edgeuses(&self, geom: O) -> Result<Vec<O>>;
    /// `SmEdgeuse::GetEdge()` / the edge use's owning edge (`None` for null).
    fn edgeuse_edge(&self, edgeuse: O) -> Result<Option<O>>;
    /// `SmEdge::GetEdgeuses()` (used by `blend.fillet_executive_p1`).
    fn edge_edgeuses(&self, edge: O) -> Result<Vec<O>>;
    /// `SmFilletEdge::GetName`, `GetFilletEdgeType()` and `GetStatus()` of a fillet
    /// edge; the name is `None` for the types `GetName` writes nothing for (used by
    /// `blend.fillet_executive_p1`).
    fn fillet_edge_note(
        &self,
        fillet_edge: O,
    ) -> Result<(Option<&'static str>, FilletEdgeType, FilStatus)>;
    /// The objects `SmFilletExecutive(crContext, pTargetBrep)` allocates: its identity,
    /// a new pseudo `SmFilletBrep` with editing enabled and a new
    /// `SmAttribute(SM_AI_ALL_FILLET_EDGES, SM_AB_STANDALONE_REFERENCE)` (used by
    /// `blend.fillet_executive_p1`).
    fn new_executive_objects(&mut self, k: &mut Kernel) -> Result<ExecutiveObjects<O>>;
    /// `SmFilletEdge::GetOriginalFace()`.
    fn fillet_edge_original_face(&self, fillet_edge: O) -> Result<Option<O>>;
    /// `SmFilletEdge::GetOriginalEdge()`.
    fn fillet_edge_original_edge(&self, fillet_edge: O) -> Result<Option<O>>;
    /// `SmFilletEdge::FindFilletBrepEdge(crEdges, bFindMultipleEdges)` (the
    /// `blend.fillet_geom_p1` port, `FilletBrep::find_fillet_brep_edge`).
    fn find_fillet_brep_edge(
        &mut self,
        k: &mut Kernel,
        fillet_edge: O,
        edges: &[O],
        find_multiple_edges: bool,
    ) -> Result<()>;
    /// `SmFilletCorner::m_vEdges` (`None` for a null entry).
    fn corner_edges(&self, corner: O) -> Result<Vec<Option<O>>>;
    /// `SmEdge::GetBlendEdgeuse` (`crate::topology::edge::blend_edgeuse`).
    fn blend_edgeuse(&mut self, k: &mut Kernel, edge: O) -> Result<Option<O>>;
    /// `SmEdge::GetTolerance`.
    fn edge_tolerance(&self, edge: O) -> Result<f64>;
    /// `SmEdge::GetStartVertex()` and `GetOtherVertex(start)`.
    fn edge_vertices(&self, edge: O) -> Result<(Option<O>, Option<O>)>;
    /// `SM_CAST_PTR(SmVariableRadiusFS, solver)`: the solver's variable-radius data,
    /// `None` for any other solver class.
    fn variable_radius_solver(
        &self,
        solver: O,
    ) -> Result<Option<&crate::blend::fillet_standard_solver::p1::VariableRadiusFs>>;
    /// The same cast, for writing the law (`SmTemporaryRadiusChange`).
    fn variable_radius_solver_mut(
        &mut self,
        solver: O,
    ) -> Result<Option<&mut crate::blend::fillet_standard_solver::p1::VariableRadiusFs>>;

    /// `SmFilletSolver::GetEdgeuse(lIndex)`: delegate to the solver's
    /// `FilletSolver::edgeuse` (`blend.fillet_solver_p1`).
    fn solver_edgeuse(&self, solver: O, index: usize) -> Result<Option<O>>;

    /// `SmFilletSolver::GetFilletCorner(lIndex)`: delegate to the solver's
    /// `FilletSolver::fillet_corner` (`blend.fillet_solver_p2`; its corner lookup,
    /// `SmFilletExecutive::GetFilletCornerOfVertex`, is unit
    /// `blend.fillet_executive_p1`'s). A vertex without a corner
    /// (`SmFilletCorner::Create` returned `NULL`) yields `None`; upstream returns its
    /// raw `m_vVertexCornerMap` edge-use array cast to a corner (UB-209).
    fn solver_corner(&self, solver: O, index: usize) -> Result<Option<O>>;

    /// `SmFilletSolver::GetOtherFilletCorner(pCorner)`: delegate to the solver's
    /// `FilletSolver::other_fillet_corner` (`blend.fillet_solver_p3`), which reads the
    /// same corners as [`ExecutiveAccess::solver_corner`] (`None` when `corner` is not
    /// one of the solver's).
    fn solver_other_corner(&self, solver: O, corner: O) -> Result<Option<O>>;

    /// `SmFilletCorner::GetTangentFilletSolver(pFS)` (virtual): delegate to the already
    /// ported `blend::fillet_corner::p1::FilletCorner::tangent_fillet_solver` (fillet
    /// corner p1: the base; it dispatches the `SmFilletNx2Corner` override to fillet corner
    /// p2).
    fn corner_tangent_solver(&self, corner: O, solver: O) -> Result<Option<O>>;

    /// Context-aware `SmFilletSolver::GetFilletCorner(lIndex)` for adapters that look up
    /// corners in `executive`'s vertex-corner map.
    fn solver_corner_in(
        &self,
        _executive: &FilletExecutive<O>,
        solver: O,
        index: usize,
    ) -> Result<Option<O>> {
        self.solver_corner(solver, index)
    }

    /// Context-aware `SmFilletSolver::GetOtherFilletCorner(pCorner)`.
    fn solver_other_corner_in(
        &self,
        _executive: &FilletExecutive<O>,
        solver: O,
        corner: O,
    ) -> Result<Option<O>> {
        self.solver_other_corner(solver, corner)
    }

    /// Context-aware `SmFilletCorner::GetTangentFilletSolver(pFS)` for adapters that
    /// evaluate G1 continuity with `k` and resolve solvers in `executive`.
    fn corner_tangent_solver_in(
        &self,
        _k: &Kernel,
        _executive: &FilletExecutive<O>,
        corner: O,
        solver: O,
    ) -> Result<Option<O>> {
        self.corner_tangent_solver(corner, solver)
    }

    /// Target `EdgeId` of `pFS->GetEdgeuse(0)->GetEdge()` for `CreateSmoothEdgeSequence`.
    fn smooth_solver_edge0_id(&self, _solver: O) -> Result<crate::topology::EdgeId> {
        Err(SolidError::invalid_input(
            "ExecutiveAccess::smooth_solver_edge0_id",
            "adapter does not host target B-rep edges",
        ))
    }

    /// Borrow the target `Brep` for `CreateSmoothEdgeSequence`.
    fn smooth_target_brep(&self) -> Result<&crate::topology::Brep> {
        Err(SolidError::invalid_input(
            "ExecutiveAccess::smooth_target_brep",
            "adapter does not host a target B-rep",
        ))
    }

    /// Mutate the target `Brep` during `CreateSmoothEdgeSequence`.
    fn smooth_with_target_mut<T>(
        &mut self,
        _edges: &[crate::topology::EdgeId],
        _f: impl FnOnce(&mut crate::topology::Brep) -> Result<T>,
    ) -> Result<T> {
        Err(SolidError::invalid_input(
            "ExecutiveAccess::smooth_with_target_mut",
            "adapter does not host a target B-rep",
        ))
    }

    /// Set a joined curve on `edge` (`pE->SetCurve(pNewCurve, TRUE)`).
    fn smooth_set_edge_curve(
        &mut self,
        _k: &mut Kernel,
        _edge: crate::topology::EdgeId,
        _curve: crate::curve::curve::Curve,
    ) -> Result<()> {
        Err(SolidError::invalid_input(
            "ExecutiveAccess::smooth_set_edge_curve",
            "adapter does not host a target B-rep",
        ))
    }

    /// `SM_CAST_PTR(SmCurveBasedFS, solver)->GetOriginalCurve()`.
    fn smooth_solver_original_curve(
        &self,
        _solver: O,
    ) -> Result<Option<&crate::curve::curve::Curve>> {
        Ok(None)
    }

    /// `SM_CAST_PTR(SmCurveBasedFS, solver)->SetOriginalCurve(curve)`.
    fn smooth_set_solver_original_curve(
        &mut self,
        _solver: O,
        _curve: crate::curve::curve::Curve,
    ) -> Result<()> {
        Ok(())
    }

    /// `SM_CAST_PTR(SmVariableRadiusFS, solver)->SetFilletLawInterval(interval)`.
    fn smooth_set_solver_law_interval(
        &mut self,
        _solver: O,
        _interval: crate::geom::extent1d::Extent1d,
    ) -> Result<()> {
        Ok(())
    }

    /// `SmFilletCorner::GetSetBackDist()`: the inline read of `m_dSetBackDist`
    /// (`FilletCorner::set_back_dist`).
    fn corner_setback_distance(&self, corner: O) -> Result<f64>;

    /// `new SmLinearCrossSectionFSG` / `SmCircularCrossSectionFSG(bApproximateArcs,
    /// dTolPercentRadius, bMirror, bComplement)` / `SmBlendCurveCrossSectionFSG(
    /// dBlendScale, lContinuity)` in the executive context: store `generator` (the
    /// `blend.fillet_solver_p1` record) and return its handle.
    fn new_surface_generator(
        &mut self,
        k: &mut Kernel,
        generator: FilletSurfaceGenerator,
    ) -> Result<O>;

    /// `new SmConstantRadiusFS(ctx, dApproxTol, dAngTolRad, dTanTolRad, dRadius, pEU)`:
    /// delegate to `fillet_standard_solver::p1::constant_radius_from_edgeuse` on the
    /// B-rep of `edgeuse` (no second radius), with the executive's pseudo B-rep
    /// (`m_pPseudoBrep`, which receives the solver's fillet geometry) and the new
    /// solver's identity, and return the new solver's handle.
    fn new_constant_radius_solver(
        &mut self,
        k: &mut Kernel,
        approx_tol: f64,
        ang_tol_rad: f64,
        tan_tol_rad: f64,
        radius: f64,
        edgeuse: O,
    ) -> Result<O>;

    /// The fillet solver constructors `SetFilletParameters` and `SurfaceSurfaceFillet`
    /// call (`new SmConstantRadiusFS` / `SmConstantDistanceFS` / `SmVariableRadiusFS` /
    /// `SmSurfaceSurfaceFS`), dispatched on the spec, adding the new solver to the
    /// adapter's solver store and returning its handle.
    ///
    /// # Errors
    /// The constructor's.
    fn new_fillet_solver(
        &mut self,
        k: &mut Kernel,
        spec: &super::p2::SolverSpec<'_, O>,
    ) -> Result<O>;

    /// `SmFilletSolver::SetFilletSurfaceGenerator(pFSG)`: delegate to
    /// `FilletSolver::set_fillet_surface_generator` (`blend.fillet_solver_p1`) with
    /// the generator's record.
    fn set_surface_generator(&mut self, solver: O, generator: O) -> Result<()>;
}

impl<O, T> super::p1::SmoothSequenceAccess<O> for T
where
    O: ClassObject + SolutionObject + Ord,
    T: ExecutiveAccess<O> + ?Sized,
{
    fn smooth_edge_edgeuses(&self, edge: O) -> Result<Vec<O>> {
        self.edge_edgeuses(edge)
    }

    fn smooth_solver_edge(&self, solver: O) -> Result<O> {
        self.solver_edge(solver)
    }

    fn smooth_solver_corner(
        &self,
        executive: &FilletExecutive<O>,
        solver: O,
        index: usize,
    ) -> Result<Option<O>> {
        self.solver_corner_in(executive, solver, index)
    }

    fn smooth_solver_other_corner(
        &self,
        executive: &FilletExecutive<O>,
        solver: O,
        corner: O,
    ) -> Result<Option<O>> {
        self.solver_other_corner_in(executive, solver, corner)
    }

    fn smooth_corner_tangent_solver(
        &self,
        k: &Kernel,
        executive: &FilletExecutive<O>,
        corner: O,
        solver: O,
    ) -> Result<Option<O>> {
        self.corner_tangent_solver_in(k, executive, corner, solver)
    }

    fn smooth_solver_edge0_id(&self, solver: O) -> Result<crate::topology::EdgeId> {
        ExecutiveAccess::smooth_solver_edge0_id(self, solver)
    }

    fn smooth_target_brep(&self) -> Result<&crate::topology::Brep> {
        ExecutiveAccess::smooth_target_brep(self)
    }

    fn smooth_with_target_mut<R>(
        &mut self,
        edges: &[crate::topology::EdgeId],
        f: impl FnOnce(&mut crate::topology::Brep) -> Result<R>,
    ) -> Result<R> {
        ExecutiveAccess::smooth_with_target_mut(self, edges, f)
    }

    fn smooth_set_edge_curve(
        &mut self,
        k: &mut Kernel,
        edge: crate::topology::EdgeId,
        curve: crate::curve::curve::Curve,
    ) -> Result<()> {
        ExecutiveAccess::smooth_set_edge_curve(self, k, edge, curve)
    }

    fn smooth_solver_original_curve(
        &self,
        solver: O,
    ) -> Result<Option<&crate::curve::curve::Curve>> {
        ExecutiveAccess::smooth_solver_original_curve(self, solver)
    }

    fn smooth_set_solver_original_curve(
        &mut self,
        solver: O,
        curve: crate::curve::curve::Curve,
    ) -> Result<()> {
        ExecutiveAccess::smooth_set_solver_original_curve(self, solver, curve)
    }

    fn smooth_set_solver_law_interval(
        &mut self,
        solver: O,
        interval: crate::geom::extent1d::Extent1d,
    ) -> Result<()> {
        ExecutiveAccess::smooth_set_solver_law_interval(self, solver, interval)
    }
}

/// A mark lock's context identity and mark type; the adapter keeps its real
/// `MarkLock` alive around the callback passed to `with_marks`.
#[derive(Debug, Clone, Copy)]
pub struct ContextMark {
    /// Adapter context identity (not an address).
    pub context: usize,
    /// Locked mark type, to select the corresponding current mark.
    pub mark_type: crate::geom::context::MarkType,
}

/// Live operations consumed by the executive's ordered corner-vertex stage.
/// Full executive adapters delegate these operations without changing behavior.
pub trait CornerVertexAccess<O: ClassObject + SolutionObject + Ord> {
    /// Construct actual corner topology.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_make_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// Actual corner metadata for failure reporting.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_error_info(
        &self,
        corner: O,
        executive: &FilletExecutive<O>,
    ) -> Result<CornerView<O>>;
    /// Actual blending predicate.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_is_blending(&self, corner: O) -> Result<bool>;
    /// Actual tangent predicate.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_is_tangent(&self, corner: O) -> Result<bool>;
    /// Ordered actual corner solvers, preserving native lookup behavior.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_solvers(&self, corner: O, executive: &FilletExecutive<O>) -> Result<Vec<O>>;
    /// Actual edge of the solver.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_solver_edge(&self, solver: O) -> Result<O>;
    /// Actual edge curve endpoints.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_curve_ends(&self, k: &Kernel, edge: O) -> Result<(Point3, Point3)>;
    /// Actual filleted vertex, including native null.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_corner_vertex(&self, corner: O) -> Result<Option<O>>;
    /// Actual target vertex point.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_point(&self, vertex: O) -> Result<Point3>;
    /// Actual corner approximation tolerance.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_approx_tolerance(&self, corner: O) -> Result<f64>;
    /// Write the actual constant-radius calculation flag.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_set_constant(&mut self, corner: O, value: bool) -> Result<()>;
    /// Calculate actual corner vertex geometry.
    ///
    /// # Errors
    /// Actual object resolution or operation failures.
    fn vertices_calculate(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
}

impl<O, A> CornerVertexAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn vertices_make_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::make_corner_topology(self, k, corner, executive)
    }
    fn vertices_error_info(
        &self,
        corner: O,
        executive: &FilletExecutive<O>,
    ) -> Result<CornerView<O>> {
        ExecutiveAccess::corner_error_info(self, corner, executive)
    }
    fn vertices_is_blending(&self, corner: O) -> Result<bool> {
        ExecutiveAccess::is_blending_corner(self, corner)
    }
    fn vertices_is_tangent(&self, corner: O) -> Result<bool> {
        ExecutiveAccess::is_tangent_corner(self, corner)
    }
    fn vertices_solvers(&self, corner: O, executive: &FilletExecutive<O>) -> Result<Vec<O>> {
        ExecutiveAccess::corner_solvers(self, corner, executive)
    }
    fn vertices_solver_edge(&self, solver: O) -> Result<O> {
        ExecutiveAccess::solver_edge(self, solver)
    }
    fn vertices_curve_ends(&self, k: &Kernel, edge: O) -> Result<(Point3, Point3)> {
        ExecutiveAccess::edge_curve_ends(self, k, edge)
    }
    fn vertices_corner_vertex(&self, corner: O) -> Result<Option<O>> {
        ExecutiveAccess::corner_vertex(self, corner)
    }
    fn vertices_point(&self, vertex: O) -> Result<Point3> {
        ExecutiveAccess::vertex_point(self, vertex)
    }
    fn vertices_approx_tolerance(&self, corner: O) -> Result<f64> {
        ExecutiveAccess::corner_approx_tolerance(self, corner)
    }
    fn vertices_set_constant(&mut self, corner: O, value: bool) -> Result<()> {
        ExecutiveAccess::set_calc_as_const_rad(self, corner, value)
    }
    fn vertices_calculate(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::calc_corner_vertices(self, k, corner, executive)
    }
}

/// Live operations for the post-vertex corner topology-adjustment stage.
pub trait CornerAdjustmentAccess<O: ClassObject + SolutionObject + Ord>:
    CornerVertexAccess<O>
{
    /// Check and fix the actual corner's degeneracy.
    ///
    /// # Errors
    /// Actual lookups or concrete degeneracy-mutation failures.
    fn adjustment_check_degeneracy(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<bool>;
    /// Invoke the corner's actual topology-adjustment virtual operation.
    ///
    /// # Errors
    /// Actual context or concrete adjustment failures.
    fn adjustment_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
}

impl<O, A> CornerAdjustmentAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn adjustment_check_degeneracy(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<bool> {
        ExecutiveAccess::check_degeneracy(self, k, corner, executive)
    }
    fn adjustment_topology(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::adjust_topology(self, k, corner, executive)
    }
}

/// Live operations for each corner's post-surface geometry stage.
pub trait CornerEdgeAccess<O: ClassObject + SolutionObject + Ord>: CornerVertexAccess<O> {
    /// Not upstream: continue the Ends' end faces as far round their axes as the traced rails
    /// end on them, before any corner's edges are computed. `false` where the rails' ends on a
    /// face take all of the turn it leaves open. Nothing by default.
    ///
    /// # Errors
    /// Those of the rails' crossings and of the continuation.
    fn edges_reach_rail_ends(&mut self, _k: &Kernel) -> Result<bool> {
        Ok(true)
    }
    /// Invoke actual tangent topology adjustment.
    ///
    /// # Errors
    /// Concrete context or tangent-adjustment failures.
    fn edges_adjust_tangent(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// Calculate the actual corner's boundary edges.
    ///
    /// # Errors
    /// Native curve calculation or concrete context failures.
    fn edges_calculate(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
}

impl<O, A> CornerEdgeAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn edges_adjust_tangent(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::adjust_tangent_corner(self, k, corner, executive)
    }
    fn edges_calculate(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::calc_corner_edges(self, k, corner, executive)
    }
}

/// Actual solver operations for the executive's ordered rail-trimming stage.
pub trait RailTrimAccess<O: ClassObject + SolutionObject + Ord>: SolverGeometryAccess<O> {
    /// Trim every retained geometry's real rails through the actual solver.
    ///
    /// # Errors
    /// Native trim failures or actual context-resolution errors.
    fn rails_trim(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;

    /// Not upstream (solidcore-native, #15767): whether every rail of `solver` rolled over a
    /// smooth far edge of its face before the trace, on the evidence of the ball's sections
    /// only, is proved to lie on the face beyond as trimmed. `true` where none rolled so (the
    /// default, for an access without that rollover).
    ///
    /// # Errors
    /// A missing dependency or a cancellation from the proof; actual lookup errors.
    fn rails_rolled_on_their_faces(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
        _executive: &mut FilletExecutive<O>,
    ) -> Result<bool> {
        Ok(true)
    }
}

impl<O, A> RailTrimAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn rails_trim(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::trim_rails(self, k, solver, executive)
    }
}

/// Actual operations for enabled rail classification and adjusted-corner repair.
pub trait RailClassificationAccess<O: ClassObject + SolutionObject + Ord>:
    SolverGeometryAccess<O> + CornerEdgeAccess<O>
{
    /// Classify the actual solver's rails and append its adjusted corners.
    ///
    /// # Errors
    /// Classification, recovery, or actual object-resolution failures.
    fn rails_classify(
        &mut self,
        k: &mut Kernel,
        solver: O,
        adjusted: &mut Vec<O>,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// Reinitialize the actual adjusted corner's retained edges.
    ///
    /// # Errors
    /// Actual corner resolution or reinitialization failures.
    fn rails_reinitialize_corner(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
}

impl<O, A> RailClassificationAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn rails_classify(
        &mut self,
        k: &mut Kernel,
        solver: O,
        adjusted: &mut Vec<O>,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::test_rollover(self, k, solver, adjusted, executive)
    }
    fn rails_reinitialize_corner(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::reinitialize_corner_edges(self, k, corner, executive)
    }
}

/// Actual capabilities used by the complete intermediate-body constructor.
/// Every stage delegates its existing algorithm and the caller's real object stores.
pub trait BrepCreationAccess<O: ClassObject + SolutionObject + Ord>:
    FaceStitchAccess<O>
    + CornerAdjustmentAccess<O>
    + CornerEdgeAccess<O>
    + RailTrimAccess<O>
    + RailClassificationAccess<O>
{
    /// Execute the actual smooth-sequence prelude on this executive.
    ///
    /// # Errors
    /// Real smoothing or missing live tangent-collection context.
    fn creation_smooth(&mut self, k: &mut Kernel, executive: &mut FilletExecutive<O>)
        -> Result<()>;

    /// `sm_ExtendTraceToItsRails` (fork tangency-labs/smlib@a9277fd, WR-609; called
    /// before the corners since @6e77631, WR-610) on this solver: let its trace reach
    /// as far as its rails can lie from the filleted edge. Only a live session has
    /// solvers to extend.
    ///
    /// # Errors
    /// The extension's own errors; the adapter over [`ExecutiveAccess`] has no solver
    /// geometry to extend.
    fn creation_extend_trace_to_its_rails(&mut self, k: &mut Kernel, solver: O) -> Result<()>;

    /// `SmFilletSolver::BallIsRegular` (the fork's, tangency-labs/smlib#79 410dfe1 to
    /// a34b5e8) on this solver: its rolling ball's local regularity along its edge and the
    /// radius that works, with whether it is a constant-radius solver
    /// (`GetSolverType() == SM_FS_CONST_RADIUS`); regular from the adapter over
    /// [`ExecutiveAccess`], which holds no solver geometry.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_ball_is_regular(
        &mut self,
        k: &mut Kernel,
        solver: O,
    ) -> Result<(BallStation, bool)>;

    /// What `NoteOpenFit` and `FitMargin` (the fork's, a3d6d81 and 49f393d) read of this
    /// solver: its first edge use's edge, that edge's fit margin and its two offsets;
    /// `None` without the edge, and from the adapter over [`ExecutiveAccess`], which holds no
    /// solvers.
    ///
    /// # Errors
    /// Topology lookups.
    fn creation_solver_fit(&self, solver: O) -> Result<Option<SolverFit<O>>>;

    /// The fork's `SmBlendCorner::FitOfEndPastSideEdges` (smlib 41a39ec) on `corner`
    /// (`executive`'s): `None` for a corner that is not a blend corner (`SM_FCR_BLEND`) or
    /// whose rails reach their side edges' far ends; else the least radius at which a rail
    /// reaches one, with the blended edge. Only a live session has corners to judge.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_end_fit_past_side_edges(
        &mut self,
        _k: &Kernel,
        _corner: O,
        _executive: &FilletExecutive<O>,
    ) -> Result<Option<(f64, O)>> {
        Ok(None)
    }

    /// Not the fork's (#21936): `crate::blend::blend_corner::end::fit_of_end_into_the_part`
    /// on `corner` (`executive`'s), looked for up to `cap`: at an End whose blend runs on past
    /// the vertex, the radius at which its rail reaches the end of its side edges, past which
    /// it runs into the part; with the blended edge. `None` by default, and where that does
    /// not apply. Only a live session has corners to judge.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_end_fit_into_the_part(
        &mut self,
        _k: &Kernel,
        _corner: O,
        _executive: &FilletExecutive<O>,
        _cap: f64,
    ) -> Result<Option<(f64, O)>> {
        Ok(None)
    }

    /// Not the fork's (tangency-labs/solidcraft#3462):
    /// `session::fit_size::end_short_of_its_face` on `corner` (`executive`'s): at an End left
    /// to the global merge, the size past which its rail stops short of its face, where the end
    /// face runs on smoothly into a face rising over the rail's line; with the blended edge.
    /// `None` by default, and where that does not apply. Only a live session has corners to
    /// judge.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_end_short_of_its_face(
        &mut self,
        _k: &Kernel,
        _corner: O,
        _executive: &FilletExecutive<O>,
    ) -> Result<Option<(f64, O)>> {
        Ok(None)
    }

    /// Not the fork's (tangency-labs/solidcore#3497): whether the only corners left to the
    /// global merge are Ends on more than one end face (more than three edges of one convexity
    /// at the vertex: two rail ends and no end rib). In a cliff overflow such an End runs on
    /// past its end faces, and the trim at creases cuts it where it meets them. `false` by
    /// default, where another corner needs the merge, and where a blend ends cut square at a bend
    /// of its edge: refused, chamfers there still get their turn as separate cuts, which take the
    /// bend's sliver too. Only a live session has corners to judge.
    ///
    /// # Errors
    /// Those of the corner lookups.
    fn creation_merged_ends_run_on(
        &mut self,
        _k: &Kernel,
        _executive: &FilletExecutive<O>,
    ) -> Result<bool> {
        Ok(false)
    }

    /// The fork's `sm_BlendAddsMaterial` then `SmFilletSolver::BandCutsThePart`
    /// (tangency-labs/smlib#79 862971f, e568e45, aac4288) on this solver: `None` for a
    /// concave blend (one that adds material) or one that keeps the part whole; otherwise
    /// where it would cut the part, with its edge and whether it is a chamfer (its
    /// generator `SM_FSG_LINEAR`). `None` from the adapter over [`ExecutiveAccess`], which holds no solver geometry, nothing to judge.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_band_cuts_the_part(
        &mut self,
        k: &mut Kernel,
        solver: O,
    ) -> Result<Option<SolverCut<O>>>;

    /// Not the fork's (WR-707, #2299): `None` for a concave blend or one whose sections
    /// do not break through the part; otherwise where its section would break through
    /// into a hollow behind a wall, with the largest size at which no section does
    /// (`session::band_cuts::band_breaks_through_the_part`). `None` from the adapter over [`ExecutiveAccess`], which holds no solver geometry, nothing to judge.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_band_breaks_through(
        &mut self,
        k: &mut Kernel,
        solver: O,
    ) -> Result<Option<SolverCut<O>>>;

    /// `SmFilletSolver::LargestSizeOnItsFaces(pOnly, ...)` (the fork's, 49f393d and
    /// 5e8c9c1) on this solver: the largest size at which its rails stay on its faces
    /// (`only`: that face's boundary only), with what it sizes and (not the fork's, #24997)
    /// the face and its boundary point that bound it; `None` where nothing bounds it, and
    /// from the adapter over [`ExecutiveAccess`], which holds no solvers.
    ///
    /// # Errors
    /// The search's own errors.
    fn creation_largest_size_on_its_faces(
        &mut self,
        k: &mut Kernel,
        solver: O,
        only: Option<O>,
    ) -> Result<Option<FaceFit<O>>>;

    /// A certified support-face limit for an unseeded round, where its rails can be
    /// bounded without a trace. Only a live session can inspect the support faces.
    fn creation_unseeded_wall_fit(
        &mut self,
        _k: &Kernel,
        _solver: O,
        _margin: f64,
    ) -> Result<Option<FaceFit<O>>> {
        Ok(None)
    }

    /// Not the fork's (#20314): the radius at which the corner `corner` of the constant balls
    /// of solvers `a` and `b`, which roll on one face, leaves that face
    /// (`session::fit_size::corner_leaves_face`). `None` by default, and where no size is
    /// found.
    ///
    /// # Errors
    /// The sizing's own errors.
    fn creation_corner_leaves_face(
        &mut self,
        k: &mut Kernel,
        corner: O,
        a: O,
        b: O,
    ) -> Result<Option<f64>> {
        let _ = (k, corner, a, b);
        Ok(None)
    }

    /// `NoteFitOfPolygonsTakenWhole`'s per-face sizes (the fork's, 49f393d): for each face
    /// the blends of `solvers` (constant balls) roll on, in face order, where it is a
    /// polygon with every edge blended, the radius that leaves some of it, the first
    /// solver on it and the least radius of the blends on it (not the fork's: what the
    /// face's taken-whole event compares, #2401). None from the adapter over
    /// [`ExecutiveAccess`], which holds no solvers.
    ///
    /// # Errors
    /// The sizing's own errors.
    fn creation_polygons_taken_whole(
        &mut self,
        k: &mut Kernel,
        solvers: &[O],
    ) -> Result<Vec<(f64, O, f64)>>;

    /// The circle-top fit of `CreateFilletBrep` (the fork's, a3d6d81 and 5e8c9c1) for
    /// `solver`: for each planar face its closed edge bounds alone, the radius of the ball
    /// touching it at the circle's centre less the fit margin, with the edge. None from the
    /// adapter over [`ExecutiveAccess`], which holds no solvers.
    ///
    /// # Errors
    /// The sizing's own errors.
    fn creation_circle_tops(&mut self, k: &mut Kernel, solver: O) -> Result<Vec<(f64, O)>>;

    /// Not the fork's (#2401): for a constant ball of `radius` (`None`: its own) whose
    /// offset of a face collapses, the radius of that face where the zone the ball sweeps is
    /// open at an end of the edge, or (solidcore #2652) where the face is as wide as the ball
    /// along part of the edge only
    /// ([`ball_zone_open_at_an_end`](crate::blend::fillet_exact::ball_zone_open_at_an_end));
    /// `None` otherwise, for a solver that rolls no constant ball, and from the adapter over
    /// [`ExecutiveAccess`], which holds no solvers. With `at_contacts` (solidcraft #23594) a
    /// zone the edge's points find open is read again where the ball touches its faces, which
    /// may lift it (the reading of [`refuse_collapsed_offsets`](Self::refuse_collapsed_offsets)
    /// and of the hand-off to it); without, the edge's points alone judge it, as a size named
    /// for a ball already refused reads it.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_ball_zone_open(
        &mut self,
        k: &mut Kernel,
        solver: O,
        radius: Option<f64>,
        at_contacts: bool,
    ) -> Result<Option<crate::blend::fillet_exact::CollapsedOffset>>;

    /// Whether a constant ball whose offset collapses along an open edge closes at both ends
    /// onto a single fixed point ball (`#2403` corner ball). Defaults to `false` for adapters
    /// without solvers.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_ball_zone_closed_point(&mut self, _k: &mut Kernel, _solver: O) -> Result<bool> {
        Ok(false)
    }

    /// Whether `solver` is bridged by a classified [`BlendCornerEvent::TightCornerJoin`] pair
    /// whose geometric room has already been proved (#17346 / solidcore#2546). Defaults to
    /// `false` for adapters without solvers.
    ///
    /// # Errors
    /// The lookup's own errors.
    fn creation_is_tight_corner_bridge(&self, _solver: O) -> Result<bool> {
        Ok(false)
    }

    /// Disarms any active tight-corner bridges so a post-match build failure falls back to
    /// today's rolling-ball `NoRoom` refusal (`refuse_irregular_balls`).
    fn creation_clear_tight_corner_bridges(&mut self) {}

    /// Not the fork's (T-4583): for a round of several whose rail rolled over a smooth far edge
    /// of its face onto a face that no face at an open end of its edge meets, the largest
    /// radius at which that rail does not roll over; `None` otherwise, and from the adapter over
    /// [`ExecutiveAccess`], which holds no solvers.
    ///
    /// # Errors
    /// An object that is not a live solver.
    fn creation_rolled_end_unbuilt(&self, _solver: O) -> Result<Option<f64>> {
        Ok(None)
    }

    /// Not the fork's (#14846): for a constant ball (of `radius`, `None`: the solver's own),
    /// the end of its edge that every ball on the edge's faces lies past, so that the round
    /// has no section between the edge's ends, and the largest radius that has one
    /// ([`ball_past_an_end`](crate::blend::fillet_exact::ball_past_an_end)); `None` otherwise,
    /// for a solver that rolls no constant ball, and from the adapter over
    /// [`ExecutiveAccess`], which holds no solvers.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_ball_past_an_end(
        &mut self,
        k: &mut Kernel,
        solver: O,
        radius: Option<f64>,
    ) -> Result<Option<crate::blend::fillet_exact::PastAnEnd>>;

    /// Not the fork's (#2546): for a constant ball, its rail whose ends lie within the
    /// part's resolution of each other without closing to a point
    /// (`blend::fillet_exact::rail_below_resolution`); `None` otherwise, for a solver
    /// that rolls no constant ball, and from the adapter over [`ExecutiveAccess`], which
    /// holds no solver geometry.
    ///
    /// # Errors
    /// The judging's own errors.
    fn creation_rail_below_resolution(
        &mut self,
        k: &mut Kernel,
        solver: O,
    ) -> Result<Option<crate::blend::fillet_exact::RailBelowResolution>>;

    /// Not the fork's (#29989): fits every solver of the blend at the part's own tolerance
    /// where its approximation tolerance is coarser, so its rails are judged, and the
    /// blend built, at that resolution. Whether any solver was coarser; `false`, with no
    /// solver changed, for a blend with a solver that is not a constant-radius round (of
    /// circular section: the band is for those), and from the adapter over
    /// [`ExecutiveAccess`], which holds no solvers.
    ///
    /// # Errors
    /// A solver that is not live.
    fn creation_fit_at_part_tolerance(&mut self) -> Result<bool>;

    /// The contact size of each pair of blends sharing a face, with the size's kind,
    /// limiting edge and face. Planar constant-width chamfer bands use their exact
    /// bounded-curve separation, including endpoint contacts; the other constant-ball
    /// classes use `SmFilletSolver::BandsMeetAt`.
    ///
    /// # Errors
    /// Those of the sizing and the face's interior-point query.
    fn creation_bands_meet(&mut self, k: &mut Kernel, solvers: &[O]) -> Result<Vec<BandFit<O>>>;
}

/// A band contact's limiting size and the target entities that locate it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandFit<O> {
    /// The radius or common scale at which the bands meet.
    pub size: f64,
    /// What `size` measures.
    pub kind: FitKind,
    /// The first blend's target edge.
    pub edge: O,
    /// The shared target face, when the contact locates it.
    pub face: Option<O>,
    /// An interior point of the shared face, when it is named.
    pub at: Option<Point3>,
}

/// Not the fork's (SolidCraft #27668): a rail of a convex blend that runs off its face past
/// the far end of the face's side at an Nx1 end of mixed convexity
/// ([`SolverGeometryAccess::geometry_mixed_end_run`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndRun<O> {
    /// Whether the rail passes the side's far end by more than the solver's tolerance;
    /// else it passes through that end to within it (the rail of the largest blend that
    /// stays on the face there, or a hair past it).
    pub clear: bool,
    /// Whether the rail then runs into the body's material (a second wall hangs from the
    /// face there); else it leaves the body.
    pub into_material: bool,
    /// The largest size at which the rail stays on the face there: it passes through the
    /// side's far end, which the fit names with the face. `None` where it is not sized.
    pub fit: Option<FaceFit<O>>,
}

/// The largest size at which a blend's rails stay on its faces
/// ([`BrepCreationAccess::creation_largest_size_on_its_faces`]), and where its bound is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceFit<O> {
    /// The size.
    pub size: f64,
    /// What `size` measures.
    pub kind: FitKind,
    /// The face whose boundary bounds it, when named.
    pub face: Option<O>,
    /// The point of that face's boundary the blend's rail reaches at `size`, when named.
    pub at: Option<Point3>,
    /// Not the fork's (#26589): the boundary edge there is a smooth edge of the face, one
    /// the rail would roll over onto the face beyond (not a cliff, past which the overflow's
    /// construction continues the face). `false` where it is not told.
    pub smooth_bound: bool,
}

/// Where a solver's convex blend would cut the part
/// ([`BrepCreationAccess::creation_band_cuts_the_part`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolverCut<O> {
    /// `rdRadius`: the largest ball radius that keeps the part whole.
    pub radius: f64,
    /// `rdSetback`: that radius's setback from the edge to the first rail.
    pub setback: f64,
    /// `GetEdgeuse(0)->GetEdge()`, `None` without the edge use.
    pub edge: Option<O>,
    /// The generator is `SM_FSG_LINEAR` (a chamfer).
    pub chamfer: bool,
}

/// What a refusal's fit reads of a solver ([`BrepCreationAccess::creation_solver_fit`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolverFit<O> {
    /// `GetEdgeuse(0)->GetEdge()`.
    pub edge: O,
    /// `FitMargin(*pEdge)`: a thousand of the edge's tolerances.
    pub fit_margin: f64,
    /// The edge's tolerance: within it of a bound, a blend is at the bound (#2401).
    pub tolerance: f64,
    /// `GetSurface(i)->GetOffsetDistance()`, `None` without both offset surfaces.
    pub offsets: Option<[f64; 2]>,
    /// The chord a chord-width chamfer was asked for (`None` for every other blend).
    pub chord: Option<f64>,
}

impl<O> SolverFit<O> {
    /// Whether the blend's own size, of `kind`, is past the open bound `limit` by more than the
    /// edge's tolerance: its radius (or its larger offset), its chord, or 1 for a factor on its
    /// two offsets. A refusal names a bound only for a blend past it (#36093 review):
    /// one that is within the bound was refused for another reason, which the bound does not
    /// cure. `false` where the blend has no size of that kind.
    #[must_use]
    pub fn is_past(&self, limit: f64, kind: FitKind) -> bool {
        let own = match kind {
            FitKind::Radius => self.offsets.map(|[a, b]| smos_max(a.abs(), b.abs())),
            FitKind::Chord => self.chord,
            FitKind::Scale => self.offsets.map(|_| 1.0),
        };
        // the factor 1 is the edge's own size: its tolerance over the larger offset
        let slack = match (kind, self.offsets) {
            (FitKind::Scale, Some([a, b])) => {
                let larger = smos_max(a.abs(), b.abs());
                if larger > 0.0 {
                    self.tolerance / larger
                } else {
                    return false;
                }
            }
            _ => self.tolerance,
        };
        own.is_some_and(|own| own > limit + slack)
    }
}

impl<O, A> BrepCreationAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn creation_smooth(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::process_smooth_edge_sequences(self, k, executive)
    }

    fn creation_extend_trace_to_its_rails(&mut self, _k: &mut Kernel, _solver: O) -> Result<()> {
        Err(invalid("the trace reach needs a live fillet session"))
    }

    fn creation_ball_is_regular(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
    ) -> Result<(BallStation, bool)> {
        // The adapter over ExecutiveAccess drives upstream's CreateFilletBrep (the goldens'
        // executive runners) and holds no solver geometry. The ball, fit and band checks
        // are not upstream's, so it passes them as upstream does, here and below; an error
        // would refuse every round it builds. A live session judges them.
        Ok((
            BallStation {
                check: BallCheck::Regular,
                ..BallStation::default()
            },
            false,
        ))
    }

    fn creation_solver_fit(&self, _solver: O) -> Result<Option<SolverFit<O>>> {
        Ok(None)
    }

    fn creation_band_cuts_the_part(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
    ) -> Result<Option<SolverCut<O>>> {
        Ok(None)
    }

    fn creation_band_breaks_through(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
    ) -> Result<Option<SolverCut<O>>> {
        Ok(None)
    }

    fn creation_largest_size_on_its_faces(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
        _only: Option<O>,
    ) -> Result<Option<FaceFit<O>>> {
        Ok(None)
    }

    fn creation_polygons_taken_whole(
        &mut self,
        _k: &mut Kernel,
        _solvers: &[O],
    ) -> Result<Vec<(f64, O, f64)>> {
        Ok(Vec::new())
    }

    fn creation_ball_zone_open(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
        _radius: Option<f64>,
        _at_contacts: bool,
    ) -> Result<Option<crate::blend::fillet_exact::CollapsedOffset>> {
        Ok(None)
    }

    fn creation_ball_past_an_end(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
        _radius: Option<f64>,
    ) -> Result<Option<crate::blend::fillet_exact::PastAnEnd>> {
        Ok(None)
    }

    fn creation_rail_below_resolution(
        &mut self,
        _k: &mut Kernel,
        _solver: O,
    ) -> Result<Option<crate::blend::fillet_exact::RailBelowResolution>> {
        // the adapter over ExecutiveAccess holds no solver geometry: no rail to judge
        Ok(None)
    }

    fn creation_fit_at_part_tolerance(&mut self) -> Result<bool> {
        Ok(false)
    }

    fn creation_circle_tops(&mut self, _k: &mut Kernel, _solver: O) -> Result<Vec<(f64, O)>> {
        Ok(Vec::new())
    }

    fn creation_bands_meet(&mut self, _k: &mut Kernel, _solvers: &[O]) -> Result<Vec<BandFit<O>>> {
        Ok(Vec::new())
    }
}

/// Actual surface-owner resolution and face shrinking after fillet construction.
pub trait FaceShrinkAccess<O: ClassObject + SolutionObject + Ord>:
    FaceConstructionAccess<O>
{
    /// Resolve the actual face owning this geometry's surface.
    /// # Errors
    /// Missing actual geometry or owning-body context.
    fn shrink_geometry_face(&self, geom: O) -> Result<Option<O>>;
    /// Shrink the actual face. The live Session uses native default options;
    /// the blanket adapter retains the legacy [`ExecutiveAccess::shrink_face`] options.
    /// # Errors
    /// Actual shrink-operation or notification-context errors.
    fn shrink_actual_face(&mut self, k: &mut Kernel, face: O) -> Result<()>;
}
impl<O, A> FaceShrinkAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn shrink_geometry_face(&self, geom: O) -> Result<Option<O>> {
        ExecutiveAccess::geom_face(self, geom)
    }
    fn shrink_actual_face(&mut self, k: &mut Kernel, face: O) -> Result<()> {
        ExecutiveAccess::shrink_face(self, k, face)
    }
}

/// Actual attribute attachment and stitching of the intermediate fillet body.
pub trait FaceStitchAccess<O: ClassObject + SolutionObject + Ord>:
    FaceConstructionAccess<O>
{
    /// Enumerate actual owning edges.
    /// # Errors
    /// Actual body resolution or traversal errors.
    fn stitch_edges(&self, body: O) -> Result<Vec<O>>;
    /// Attach the retained executive attribute to the actual edge.
    /// # Errors
    /// Actual edge or attribute resolution errors.
    fn stitch_attribute(&mut self, edge: O, attribute: Option<O>) -> Result<()>;
    /// Stitch using the actual caller's attributes and notification context.
    /// # Errors
    /// Genuine missing context or stitch-operation failures.
    fn stitch_body(&mut self, k: &mut Kernel, body: O, tolerance: f64) -> Result<StitchAttempt>;
    /// [`FaceStitchAccess::stitch_body`] keeping a fillet's own edge where a corner's
    /// patch meets it: the fork's stitch with `SmFilletPatchStitchCallback`
    /// (tangency-labs/smlib@1072d1b, WR-546), whose patch faces are those
    /// `MakeFaceBrep` built on `corners`' surfaces.
    /// # Errors
    /// [`SolidError::Unported`] by default; as [`FaceStitchAccess::stitch_body`].
    fn stitch_body_keeping_fillet_edges(
        &mut self,
        k: &mut Kernel,
        body: O,
        tolerance: f64,
        corners: &[O],
    ) -> Result<StitchAttempt> {
        let _ = (k, body, tolerance, corners);
        Err(SolidError::Unported {
            upstream: "SmFilletPatchStitchCallback",
            unit: "blend.fillet_executive_p3",
        })
    }
}
impl<O, A> FaceStitchAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn stitch_edges(&self, body: O) -> Result<Vec<O>> {
        ExecutiveAccess::edges(self, body)
    }
    fn stitch_attribute(&mut self, edge: O, attribute: Option<O>) -> Result<()> {
        ExecutiveAccess::add_attribute(self, edge, attribute)
    }
    fn stitch_body(&mut self, k: &mut Kernel, body: O, tolerance: f64) -> Result<StitchAttempt> {
        ExecutiveAccess::stitch_faces(self, k, body, tolerance, None, false)
    }
    fn stitch_body_keeping_fillet_edges(
        &mut self,
        k: &mut Kernel,
        body: O,
        tolerance: f64,
        corners: &[O],
    ) -> Result<StitchAttempt> {
        ExecutiveAccess::stitch_faces_keeping_fillet_edges(self, k, body, tolerance, corners)
    }
}

/// Actual construction operations for the intermediate fillet faces.
pub trait FaceConstructionAccess<O: ClassObject + SolutionObject + Ord>:
    SolverGeometryAccess<O> + CornerVertexAccess<O>
{
    /// Allocate and retain the actual intermediate B-rep.
    ///
    /// # Errors
    /// Native construction or identity-allocation errors.
    fn faces_new_brep(&mut self, k: &mut Kernel) -> Result<O>;
    /// Read the actual body's zone tolerance.
    ///
    /// # Errors
    /// Actual body resolution errors.
    fn faces_tolerance(&self, k: &Kernel, body: O) -> Result<f64>;
    /// Apply native `SetTolerance` defaults to the actual intermediate body.
    ///
    /// # Errors
    /// Actual body resolution or tolerance-operation errors.
    fn faces_set_tolerance(&mut self, k: &mut Kernel, body: O, tolerance: f64) -> Result<()>;
    /// Enable editing on the actual intermediate B-rep.
    ///
    /// # Errors
    /// Actual body resolution errors.
    fn faces_enable_editing(&mut self, body: O) -> Result<()>;
    /// Calculate the actual corner patch when its native predicate requires one.
    ///
    /// # Errors
    /// Actual corner resolution or concrete patch-operation failures.
    fn faces_corner_geometry(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// Read the actual retained solver's approximation tolerance.
    ///
    /// # Errors
    /// Actual solver resolution errors.
    fn faces_solver_tolerance(&self, solver: O) -> Result<f64>;
    /// Upper bound on the intermediate B-rep's tolerance derived from any concave
    /// bevel-gap patch's `OnEdge` length so its endpoint tolerance balls stay disjoint
    /// through stitching, target trimming, and validation.
    ///
    /// # Errors
    /// Actual corner or curve evaluation errors.
    fn faces_bevel_gap_tolerance_cap(&self, _k: &Kernel, _corners: &[O]) -> Result<Option<f64>> {
        Ok(None)
    }
    /// Resolve the indexed entry in the actual solver's retained geometry list.
    ///
    /// # Errors
    /// Actual solver resolution errors.
    fn faces_solver_geom(&self, solver: O, index: usize) -> Result<Option<O>>;
    /// Build the actual geometry's face in the retained intermediate B-rep.
    ///
    /// # Errors
    /// Actual object resolution or face-construction errors.
    fn faces_make_face(
        &mut self,
        k: &mut Kernel,
        geom: O,
        body: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// Bound open-ended native sheets before their first stitch. Abstract adapters
    /// have no live open-end geometry; the session supplies that construction.
    ///
    /// # Errors
    /// The boundary construction's errors, preserving its refusal and fit metadata.
    fn faces_bound_open_ends(
        &mut self,
        _k: &mut Kernel,
        _executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        Ok(())
    }
    /// Split each rail where another blend's rail meets it inside it, on a face the two
    /// share, before the faces are made. Abstract adapters have no live rails; the session
    /// supplies that construction.
    ///
    /// # Errors
    /// The touch test's and the splits' errors.
    fn faces_split_touching_rails(&mut self, _k: &mut Kernel, _solvers: &[O]) -> Result<()> {
        Ok(())
    }
}
impl<O, A> FaceConstructionAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn faces_new_brep(&mut self, k: &mut Kernel) -> Result<O> {
        ExecutiveAccess::new_brep(self, k)
    }
    fn faces_tolerance(&self, k: &Kernel, body: O) -> Result<f64> {
        ExecutiveAccess::tolerance(self, k, body, false)
    }
    fn faces_set_tolerance(&mut self, k: &mut Kernel, body: O, tolerance: f64) -> Result<()> {
        ExecutiveAccess::set_brep_tolerance(self, k, body, tolerance, true, true)
    }
    fn faces_enable_editing(&mut self, body: O) -> Result<()> {
        ExecutiveAccess::set_editing_enabled(self, body, true)
    }
    fn faces_corner_geometry(
        &mut self,
        k: &mut Kernel,
        corner: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::calc_corner_geom(self, k, corner, executive)
    }
    fn faces_solver_tolerance(&self, solver: O) -> Result<f64> {
        ExecutiveAccess::solver_approx_tolerance(self, solver)
    }
    fn faces_solver_geom(&self, solver: O, index: usize) -> Result<Option<O>> {
        ExecutiveAccess::solver_geom(self, solver, index)
    }
    fn faces_make_face(
        &mut self,
        k: &mut Kernel,
        geom: O,
        body: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::make_face_brep(self, k, geom, body, executive)
    }
}

/// Actual operations for the executive's ordered solver-geometry stage.
pub trait SolverGeometryAccess<O: ClassObject + SolutionObject + Ord> {
    /// Run the actual retained solver's geometry calculation.
    ///
    /// # Errors
    /// Native calculation or actual context-resolution failures.
    fn geometry_calculate(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()>;
    /// Resolve the actual original edge for native solver-failure metadata.
    ///
    /// # Errors
    /// Missing actual solver topology.
    fn geometry_edge(&self, solver: O) -> Result<O>;
    /// `pFilSolver->GetEdgeuse(0) != NULL ? pFilSolver->GetEdgeuse(0)->GetEdge()` of the
    /// fork's overflow-first stop (WR-634): the edge of `solver`'s first edge use, `None`
    /// without one. Defaults to [`Self::geometry_edge`].
    ///
    /// # Errors
    /// Missing actual solver topology other than an absent first edge use.
    fn geometry_overflow_edge(&self, solver: O) -> Result<Option<O>> {
        self.geometry_edge(solver).map(Some)
    }
    /// Not upstream (#10876): whether `solver`'s overflow is the blend corner's Roll-over's
    /// (its second pass): its edge ends at a vertex V where the concave chain meets the
    /// cliff, and every run of its rails off their faces leaves across an edge of the
    /// cliff's rim at that V (`left_across`, from the judged rails fit; at least one).
    /// `false` by default (no second pass).
    ///
    /// # Errors
    /// Missing actual solver topology; those of the rim's tests.
    fn geometry_overflows_at_roll_over(
        &mut self,
        k: &mut Kernel,
        solver: O,
        left_across: &[Option<crate::topology::EdgeId>],
    ) -> Result<bool> {
        let _ = (k, solver, left_across);
        Ok(false)
    }
    /// Whether a fixed-offset solver's every off-face rail run enters material across
    /// classified concave exit and return seams. Unknown boundaries, varying offsets
    /// and rails wholly off their support cannot establish this. A wrapped run also
    /// requires a topologically closed filleted edge.
    ///
    /// # Errors
    /// Those of the manifold/material-side tests.
    fn geometry_overflows_into_material(
        &mut self,
        k: &mut Kernel,
        solver: O,
        left_across: &[Option<crate::topology::EdgeId>],
        return_across: &[Option<crate::topology::EdgeId>],
        wraps: bool,
        boundaries_into_material: bool,
    ) -> Result<bool> {
        let _ = (
            k,
            solver,
            left_across,
            return_across,
            wraps,
            boundaries_into_material,
        );
        Ok(false)
    }
    /// Edges that an overflow-first pass can keep together: mitres, tight joins,
    /// and tangent joins whose two rail sheets fit. With `fitting` empty only
    /// mandatory mitres and tight bridges are returned, for the first attempt.
    /// The fitting tangent joins are additional pairs for a refused split's retry.
    /// Splitting a tangent join inserts a cap through the original vertex, which
    /// need not contain the contact-line transition on inclined supports.
    /// `fitting` holds the target edges whose rails
    /// fit in the joint classification; an unfit neighbour retains its own overflow
    /// construction instead of being forced into the first pass. A join whose side
    /// seams lie in both square cap planes can retain the split/consume construction.
    ///
    /// # Errors
    /// Those of the corner's filleted edge uses, edge lookups and exact seam bounds.
    fn geometry_coupled_corner_edges(
        &self,
        k: &Kernel,
        corner: O,
        fitting: &[O],
    ) -> Result<Vec<[O; 2]>> {
        let _ = (k, corner, fitting);
        Ok(Vec::new())
    }
    /// Not upstream (#20314): the target edges `corner` blends (those of its filleted edge
    /// uses, `m_pSolverEUs`), each once. Only an accessor with live corners can tell; the
    /// default finds none.
    ///
    /// # Errors
    /// Those of the edge lookups.
    fn geometry_corner_blended_edges(&self, corner: O) -> Result<Vec<O>> {
        let _ = corner;
        Ok(Vec::new())
    }
    /// The fork's `RailsFitTheirFaces(rbFit, rbRollsOver, rbIntoMaterial)` for `solver`
    /// (not upstream; WR-302, WR-631): whether every rail of its untrimmed fillet stays on
    /// the face it rolls on, whether a rail rolls over a tangent edge, and whether one runs
    /// on into the body's material. Only an accessor with a live pseudo-B-rep can tell.
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context; the classification's errors.
    fn geometry_rails_fit_judged(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &FilletExecutive<O>,
    ) -> Result<RailsFit> {
        let _ = (k, solver, executive);
        Err(SolidError::unported(
            "SmFilletSolver::RailsFitTheirFaces (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// Not the fork's (SolidCraft #44820): whether a rail of `solver`'s convex round lies past
    /// a smooth edge of its face, inside the body behind the face beyond
    /// (`FilletSolver::rail_behind_the_face_beyond`). The default, for an accessor without live
    /// context: `false`.
    ///
    /// # Errors
    /// Those of the crossings, the drops and the tangency test.
    fn geometry_rail_behind_the_face_beyond(&mut self, k: &mut Kernel, solver: O) -> Result<bool> {
        let _ = (k, solver);
        Ok(false)
    }
    /// The fork's `SmFilletSolver::EndSectionsFitTheirFaces` for `solver` (WR-631,
    /// tangency-labs/smlib `a307480`): whether its fillet's
    /// end section at each Nx1 end lies on its end face. An accessor may also name
    /// the other blended edge whose corner a convex planar section runs past; the
    /// session does so only in an overflow-first call and for exactly one such edge,
    /// every other accessor names none.
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context; the classification's errors and
    /// those of the topology lookups for the other edge.
    fn geometry_end_sections_fit(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &FilletExecutive<O>,
    ) -> Result<(bool, Option<O>)> {
        let _ = (k, solver, executive);
        Err(SolidError::unported(
            "SmFilletSolver::EndSectionsFitTheirFaces (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// Not the fork's (SolidCraft #27668): the run of a rail of `solver`'s convex blend off
    /// its face past the far end of the face's side, at an Nx1 end of mixed convexity
    /// (`FilletSolver::mixed_end_runs_with_ops`; of several, those into the material and
    /// the least size first). The default, for an accessor without live context: none.
    ///
    /// # Errors
    /// Those of the classification, the sizing and the topology lookups.
    fn geometry_mixed_end_run(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &FilletExecutive<O>,
    ) -> Result<Option<EndRun<O>>> {
        let _ = (k, solver, executive);
        Ok(None)
    }
    /// The fork's `sm_BlendAddsMaterial` for `solver` (WR-631): whether its blend fills
    /// the void between its faces (its edge is concave, `SmFilletSolver::IsConcaveEdge`).
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context; those of the concavity test.
    fn geometry_blend_adds_material(&mut self, k: &mut Kernel, solver: O) -> Result<bool> {
        let _ = (k, solver);
        Err(SolidError::unported(
            "sm_BlendAddsMaterial (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// Whether `solver`'s fillet surface generator is `SM_FSG_LINEAR` (a chamfer); `false`
    /// for none.
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context.
    fn geometry_generator_is_linear(&self, solver: O) -> Result<bool> {
        let _ = solver;
        Err(SolidError::unported(
            "SmFilletSolver::GetFilletSurfaceGenerator",
            "blend.fillet_executive_p3",
        ))
    }
    /// The fork's `SmFilletExecutive::FacesOutlastTheirBlends` over `solvers` (not
    /// upstream; WR-320): `false`
    /// when the blends take the whole of a face they roll on, some at an angle to it.
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context; missing geometry.
    fn geometry_faces_outlast(&mut self, k: &mut Kernel, solvers: &[O]) -> Result<bool> {
        let _ = (k, solvers);
        Err(SolidError::unported(
            "SmFilletExecutive::FacesOutlastTheirBlends (fork)",
            "blend.fillet_executive_p3",
        ))
    }
    /// The fork's `SmFilletExecutive::BandsClearOtherRails` over `solvers` (not upstream;
    /// WR-542): `false` when a blend's
    /// rail runs inside the band another blend takes off a face they share, away from a
    /// corner that trims them.
    ///
    /// # Errors
    /// [`SolidError::Unported`] without live context; missing geometry.
    fn geometry_bands_clear_other_rails(&mut self, k: &mut Kernel, solvers: &[O]) -> Result<bool> {
        let _ = (k, solvers);
        Err(SolidError::unported(
            "SmFilletExecutive::BandsClearOtherRails (fork)",
            "blend.fillet_executive_p3",
        ))
    }

    /// The fork's `SmFilletExecutive::EaseSetBackSections` over `corners` (not upstream;
    /// tangency-labs/smlib `e74bbd3`, #1376): each round eased into its curvature-continuous
    /// section before the setbacks of corners with an ease (`SmFilletCorner::m_dEaseDist`).
    /// The default is a context whose corners carry no ease, where the fork's routine
    /// changes nothing and succeeds.
    ///
    /// # Errors
    /// Those of the easing (the live session's).
    fn geometry_ease_set_back_sections(&mut self, k: &mut Kernel, corners: &[O]) -> Result<()> {
        let _ = (k, corners);
        Ok(())
    }
}

impl<O, A> SolverGeometryAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn geometry_calculate(
        &mut self,
        k: &mut Kernel,
        solver: O,
        executive: &mut FilletExecutive<O>,
    ) -> Result<()> {
        ExecutiveAccess::calc_fillet_geom(self, k, solver, executive)
    }
    fn geometry_edge(&self, solver: O) -> Result<O> {
        ExecutiveAccess::solver_edge(self, solver)
    }
    fn geometry_rails_fit_judged(
        &mut self,
        k: &mut Kernel,
        solver: O,
        _executive: &FilletExecutive<O>,
    ) -> Result<RailsFit> {
        ExecutiveAccess::solver_rails_fit_judged(self, k, solver)
    }
    fn geometry_end_sections_fit(
        &mut self,
        k: &mut Kernel,
        solver: O,
        _executive: &FilletExecutive<O>,
    ) -> Result<(bool, Option<O>)> {
        Ok((
            ExecutiveAccess::solver_end_sections_fit(self, k, solver)?,
            None,
        ))
    }
    fn geometry_faces_outlast(&mut self, k: &mut Kernel, solvers: &[O]) -> Result<bool> {
        ExecutiveAccess::solvers_faces_outlast(self, k, solvers)
    }
    fn geometry_bands_clear_other_rails(&mut self, k: &mut Kernel, solvers: &[O]) -> Result<bool> {
        ExecutiveAccess::solvers_bands_clear_other_rails(self, k, solvers)
    }
}

/// The `SmStitch` switches passed to [`ExecutiveAccess::do_stitching`]. `Default` is
/// the configuration `DoFilleting` builds.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // upstream independent switches
pub struct StitchSettings {
    /// `m_bDoRegionNesting`.
    pub do_region_nesting: bool,
    /// `m_bValidateResult`.
    pub validate_result: bool,
    /// `m_bIgnoreProblems`.
    pub ignore_problems: bool,
    /// `m_bFastEdgeCompare`.
    pub fast_edge_compare: bool,
    /// `m_bSqueezeSmallEdges`.
    pub squeeze_small_edges: bool,
    /// `m_bSplitEdgesWithVertices`.
    pub split_edges_with_vertices: bool,
    /// `m_bMakingManifoldSolid`.
    pub making_manifold_solid: bool,
    /// `m_bRemoveLaminarSlivers`.
    pub remove_laminar_slivers: bool,
}

impl Default for StitchSettings {
    fn default() -> Self {
        Self {
            do_region_nesting: true,
            validate_result: true,
            ignore_problems: true,
            fast_edge_compare: false,
            squeeze_small_edges: false,
            split_edges_with_vertices: true,
            making_manifold_solid: true,
            remove_laminar_slivers: false,
        }
    }
}

impl<O: ClassObject + SolutionObject + Ord> FilletExecutive<O> {
    /// Execute edge filleting after parameter setup, with the upstream initialized
    /// check and default null error-info argument to `CreateFilletCorners`.
    pub fn do_fillet(
        &mut self,
        k: &mut Kernel,
        access: &mut impl ExecutiveAccess<O>,
    ) -> Result<()> {
        if !self.initialized {
            // The generic NoteError overload changes exactly these two members.
            self.error.code = 1; // SM_FILERR_EXEC_UNINITIALIZED
            self.error.comment = "ERROR: fillet parameters not set up.".into();
            return Err(invalid("fillet parameters not set up"));
        }
        access.create_corners(k, self, None)?;
        self.do_filleting(k, access, None)
    }

    /// Notes a corner's failure (`SM_FILERR_VERTEX_PROBLEM`) and returns the executive's
    /// failure, keeping `cause`, the error of the corner's stage that failed.
    fn record_corner_failure(
        &mut self,
        view: CornerView<O>,
        comment: &str,
        cause: SolidError,
    ) -> Result<()> {
        self.note_corner_failure(view, comment);
        Err(failure_after(cause))
    }

    /// Notes a corner's failure (`SM_FILERR_VERTEX_PROBLEM`) in the error info: the corner,
    /// its vertex and `comment`.
    fn note_corner_failure(&mut self, view: CornerView<O>, comment: &str) {
        self.error.code = 3; // SM_FILERR_VERTEX_PROBLEM
        self.error.status = 2; // SM_FIL_FAILURE
        self.error.corner_type = view.corner_type;
        self.error.vertex = view.vertex;
        if !self.error.surfaces.contains(&None) {
            self.error.surfaces.push(None);
        }
        self.error.fillet_vertices = [None, None];
        self.error.comment = comment.into();
        self.error.entity_name = view.name;
    }

    /// Notes a solver's failure (`SM_FILERR_EDGE_PROBLEM`) and returns the executive's
    /// failure, keeping `cause`, the error of the solver's stage that failed.
    fn record_solver_failure(
        &mut self,
        edge: O,
        status: i32,
        comment: &str,
        cause: SolidError,
    ) -> Result<()> {
        self.error.edge = Some(edge);
        self.error.code = 4; // SM_FILERR_EDGE_PROBLEM
        self.error.status = status;
        self.error.comment = comment.into();
        Err(failure_after(cause))
    }

    /// Build topology and then vertex geometry for each corner in native order.
    ///
    /// This is the corner-vertex component of `CreateFilletBrep`; its smooth-sequence
    /// prelude and subsequent topology adjustment are separate operations.
    ///
    /// # Errors
    /// Actual lookup/operation failures, or the native corner failure with retained
    /// error metadata. Genuine missing dependencies propagate.
    pub fn create_corner_vertices(
        &mut self,
        k: &mut Kernel,
        access: &mut impl CornerVertexAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::corner_vertices");
        let mut index = 0;
        while let Some(corner) = self.corners.get(index).copied() {
            k.check_cancelled(OP)?;
            let topology_noted_before = self.error.code;
            if let Err(stage) = caught(access.vertices_make_topology(k, corner, self))? {
                // SolidCraft change (the fork's, smlib#124, fdff996, 61547af, WR-697): a
                // corner refused as one the blends cannot pass (SM_FILERR_NO_ROOM, noted by
                // the corner), or one it does not build with its reason, keeps that reason
                if self.error.code == FilletErrorType::NoRoom as i32
                    || (self.error.code == FilletErrorType::CornerUnsupported as i32
                        && topology_noted_before != FilletErrorType::CornerUnsupported as i32)
                {
                    return Err(failure_after(stage));
                }
                return self.corner_vertex_failure(
                    access,
                    corner,
                    "Fillet Corner Error: Unable to Make Topology",
                    stage,
                );
            }
            let mut as_constant = access.vertices_is_blending(corner)?;
            if as_constant && access.vertices_is_tangent(corner)? {
                let solvers = access.vertices_solvers(corner, self)?;
                if solvers.len() == 2 {
                    let solver = solvers
                        .first()
                        .copied()
                        .ok_or_else(|| invalid("missing first solver"))?;
                    let edge = access.vertices_solver_edge(solver)?;
                    let (start, end) = access.vertices_curve_ends(k, edge)?;
                    let vertex = access
                        .vertices_corner_vertex(corner)?
                        .ok_or_else(|| invalid("null tangent corner vertex"))?;
                    let point = access.vertices_point(vertex)?;
                    let distance1 = start.distance(point);
                    let distance2 = end.distance(point);
                    let tolerance = 2.0 * access.vertices_approx_tolerance(corner)?;
                    if distance1 > tolerance && distance2 > tolerance {
                        as_constant = false;
                    }
                }
            }
            access.vertices_set_constant(corner, as_constant)?;
            if let Err(stage) = caught_but_refusal(access.vertices_calculate(k, corner, self))? {
                return self.corner_vertex_failure(
                    access,
                    corner,
                    "Fillet Corner Error: Unable to Compute Geometry",
                    stage,
                );
            }
            index += 1;
        }
        Ok(())
    }

    /// [`Self::record_corner_failure`] of `corner`, keeping `cause`.
    fn corner_vertex_failure(
        &mut self,
        access: &impl CornerVertexAccess<O>,
        corner: O,
        comment: &str,
        cause: SolidError,
    ) -> Result<()> {
        let view = access.vertices_error_info(corner, self)?;
        self.record_corner_failure(view, comment, cause)
    }

    /// Adjust every corner's topology after all corner vertices are calculated.
    ///
    /// # Errors
    /// Actual context/degeneracy errors or native adjustment failure metadata.
    pub fn adjust_corner_topology(
        &mut self,
        k: &mut Kernel,
        access: &mut impl CornerAdjustmentAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::adjust_corner_topology");
        let mut index = 0;
        while let Some(corner) = self.corners.get(index).copied() {
            k.check_cancelled(OP)?;
            if !access.adjustment_check_degeneracy(k, corner, self)? {
                if let Err(stage) = caught(access.adjustment_topology(k, corner, self))? {
                    return self.corner_vertex_failure(
                        access,
                        corner,
                        "Fillet Corner Error: Topology Adjustment Failure",
                        stage,
                    );
                }
            }
            index += 1;
        }
        Ok(())
    }

    /// Calculate every retained solver's geometry in native executive order.
    ///
    /// # Errors
    /// Genuine dependency errors or native surface-tracing failure metadata.
    pub fn calculate_solver_geometry(
        &mut self,
        k: &mut Kernel,
        access: &mut impl SolverGeometryAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::solver_geometry");
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            k.check_cancelled(OP)?;
            if let Err(stage) = caught(access.geometry_calculate(k, solver, self))? {
                // Not upstream (#18506): a round refused as larger than its faces where its
                // trace found no point (noted with `FilletErrorType::NoRoom` by the access)
                // keeps that refusal
                if self.error.code == FilletErrorType::NoRoom as i32
                    && matches!(stage.blend_failure(), Some(BlendFailure::NoRoom(_)))
                {
                    return Err(failure_after(stage));
                }
                return self.record_solver_failure(
                    access.geometry_edge(solver)?,
                    10,
                    "Fillet Surface Computation Failure",
                    stage,
                );
            }
            index += 1;
        }
        Ok(())
    }

    /// A single convex round with no trace seed can have both end sections off a
    /// support face before the overflow classifier has any rails to inspect.
    /// Use the bound from that face, with the same margin as an open cliff end.
    /// A classification probe inside a larger blend must defer to the full blend:
    /// its neighboring rounds can supply the missing sections.
    fn refuse_unseeded_round_past_its_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        failed: SolidError,
    ) -> Result<()> {
        let [solver] = self.solvers.as_slice() else {
            return Err(failed);
        };
        let solver = *solver;
        let Some(stage) = failed.cause() else {
            return Err(failed);
        };
        // The session may have diagnosed the off-face rail without finding a size.
        // Keep its sized refusals and let the support-face bound size the unsized ones.
        let trace = match stage.blend_failure() {
            Some(BlendFailure::NoRoom(NoRoomReason::RailLeavesFace))
                if stage.fit().is_none() && stage.none_builds().is_none() =>
            {
                stage.root_cause()
            }
            _ => stage,
        };
        if self.classify_only
            || !matches!(
                trace.blend_failure(),
                Some(BlendFailure::Solver(SolverFailure::NoTracePoints))
            )
        {
            return Err(failed);
        }
        let Some(fit) = access.creation_solver_fit(solver)? else {
            return Err(failed);
        };
        let Some([offset, _]) = fit.offsets else {
            return Err(failed);
        };
        let radius = offset.abs();
        if !radius.is_finite() || access.geometry_blend_adds_material(k, solver)? {
            return Err(failed);
        }
        let Some(bound) = access.creation_unseeded_wall_fit(k, solver, fit.fit_margin)? else {
            return Err(failed);
        };
        if bound.kind != FitKind::Radius
            || !bound.size.is_finite()
            || bound.size <= fit.fit_margin
            || radius <= bound.size + fit.tolerance
        {
            return Err(failed);
        }
        self.note_open_fit(access, true, bound.size, bound.kind, solver)?;
        let refused = self.record_no_room(
            NoRoomReason::RailLeavesFace,
            "Fillet Error: the round has no end section on its faces because its rail leaves the face it rolls on",
        );
        if let (Some(face), Some(at)) = (bound.face, bound.at) {
            self.error.side_face = Some(face);
            self.error.location = Some(at);
            self.error.no_room_without_site = false;
        }
        refused.map_err(|_| {
            Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::RailLeavesFace))
                .caused_by(failed)
                .into_error()
        })
    }

    /// Judge blends whose rails leave the faces they roll on, after every solver's fillet
    /// geometry exists (not upstream; the fork's check in `CreateFilletBrep`, WR-302,
    /// tangency-labs/solidcore#841 and #1024, and its cliff-overflow choice, WR-631): a
    /// solver whose rail leaves the face it rolls on between its ends
    /// (`SmFilletSolver::RailsFitTheirFaces`) is built as a cliff overflow or refused with
    /// `FilletErrorType::NoRoom` (8, not an upstream code), as `choose_cliff_overflow`
    /// decides.
    ///
    /// # Errors
    /// The refusal as `SM_ERR`, noted in the error info; those of the check.
    pub fn refuse_blends_larger_than_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::refuse_blends_larger_than_faces");
        self.choose_cliff_overflow(k, access)
    }

    /// The fork's choice in `CreateFilletBrep` (WR-631, tangency-labs/smlib@8ba4667): a
    /// blend whose rails leave the faces they roll on between its ends is larger than
    /// those faces. A convex blend (one that removes material) whose rails leave them
    /// across cliffs is a cliff overflow ([`FilletExecutive::cliff_overflow`]). Refused
    /// with `FilletErrorType::NoRoom`, each with its own message: a concave blend that
    /// overflows; a round or curvature-continuous blend whose rail runs on into the
    /// body's material; an overflow while another blend is concave; an overflow
    /// together with a rail rolling over a tangent edge; an overflow with the global
    /// merge on (a fillet end on more than one face), unless each such end runs on past its
    /// end faces for the crease trim to cut
    /// ([`BrepCreationAccess::creation_merged_ends_run_on`], solidcore#3497).
    ///
    /// A fixed-offset concave round entering an adjoining concave wall is accepted
    /// when all exits have that classification and its end sections fit. Accepted
    /// overflows use the session's crease trim on the original blend sheet.
    ///
    /// # Errors
    /// The refusal as `SM_ERR`, noted in the error info; those of the checks.
    fn choose_cliff_overflow(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        let mut overflow = false;
        let mut concave = false;
        let mut concave_overflow = false;
        // The Roll-over's second pass is one concave chain (#10876).
        let mut rolled_overflow = false;
        let mut concave_crash = false;
        let mut takes_overflow = false;
        // A continued cliff only bounds the overflow of the solver that crosses it.
        let mut bounded_cliffs = BTreeSet::new();
        let mut round_into_material = false;
        // Not the fork's (tangency-labs/solidcore#3466): whether a blend overflows other than
        // across a cliff join's rim (a corner's continued cliff), which trims it at its crease
        // whatever the other blends add. A wall the concave overflow's trim found does not
        // count: beside another concave blend that run stays refused
        let mut unbounded_overflow = false;
        self.end_runs.clear();
        let mut rolls_over = false;
        let mut wraps = false;
        // Not the fork's (SolidCraft #44820): a convex round nowhere on its face, its rail behind
        // the face that carries on smoothly from it. No cliff cuts that face off
        let mut behind_the_face_beyond = false;
        let mut overflowing = Vec::new();
        let mut fitting = Vec::new();
        let mut overflow_end_pairs = Vec::new();
        // #20314: the overflowing rounds that are plain cliffs (they take material off, their
        // overflow neither bounded by a continued cliff nor a concave crash)
        let mut cliff_rounds = Vec::new();
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            let judged = access.geometry_rails_fit_judged(k, solver, self)?;
            if judged.fit && !judged.rolls_over {
                if let Some(edge) = access.geometry_overflow_edge(solver)? {
                    fitting.push(edge);
                }
            }
            let continued = !judged.continued_cliffs.is_empty();
            self.passed_end_rim |= judged.end_rim_passed;
            if judged.concave_overflow_trim {
                self.took_concave_overflow_trim = true;
            }
            if judged.rides_edge {
                self.took_edge_ride = true;
            }
            if judged.could_ride_edge {
                self.left_edge_ride = true;
            }
            self.crossed_gap |= judged.crosses_gap;
            if continued {
                self.continued_cliffs
                    .insert(solver, judged.continued_cliffs);
            }
            if judged.rolls_over {
                rolls_over = true;
            }
            // the fork's tangency-labs/smlib@a307480: an end section that runs off its end
            // face overflows it the same way
            let (mut end_fit, end_partner) = if judged.fit {
                access.geometry_end_sections_fit(k, solver, self)?
            } else {
                (false, None)
            };
            // Not the fork's (SolidCraft #27668): a chamfer whose rail, at an Nx1 end of
            // mixed convexity, runs off its face into the material before the end face
            // overflows that face as a run off it between the edge's ends does (neither
            // check above judges it). A round there is not built on the face continued (its
            // face would meet the continuation tangentially): it is left to its build, and
            // refused where that fails (`refuse_end_run_not_built`); so is a blend whose
            // rail passes the side's far end to within the tolerance, which overflows
            // nothing.
            let end_run = access.geometry_mixed_end_run(k, solver, self)?;
            if let Some(run) = end_run {
                self.end_runs.push((solver, run));
                if run.clear && run.into_material && access.geometry_generator_is_linear(solver)? {
                    end_fit = false;
                }
            }
            if judged.fit && end_fit && !continued {
                continue;
            }
            overflow = true;
            // the fork's (WR-634): the edges of the blends that overflow
            if let Some(edge) = access.geometry_overflow_edge(solver)? {
                overflowing.push(edge);
                if let Some(partner) = end_partner {
                    overflow_end_pairs.push([edge, partner]);
                }
            }
            let adds_material = access.geometry_blend_adds_material(k, solver)?;
            takes_overflow |= !adds_material;
            if adds_material && !judged.fit {
                end_fit = access.geometry_end_sections_fit(k, solver, self)?.0;
            }
            let bounded_cliff = continued && judged.fit && end_fit;
            unbounded_overflow |= !(bounded_cliff
                && (judged.across_cliff_join
                    || (judged.concave_overflow_trim && !self.roll_over_pass)));
            let crashes = !bounded_cliff
                && adds_material
                && judged.into_material
                && !judged.rolls_over
                && end_fit
                && access.geometry_overflows_into_material(
                    k,
                    solver,
                    &judged.left_across,
                    &judged.return_across,
                    judged.wraps_past_both_ends,
                    judged.boundaries_into_material,
                )?;
            wraps |= judged.wraps_past_both_ends && !crashes;
            if !bounded_cliff && !adds_material && !access.geometry_generator_is_linear(solver)? {
                cliff_rounds.push(solver);
                // a rail nowhere on its face leaves it across no edge (`None`)
                behind_the_face_beyond |= !judged.fit
                    && judged.left_across.contains(&None)
                    && access.geometry_rail_behind_the_face_beyond(k, solver)?;
            }
            if bounded_cliff {
                bounded_cliffs.insert(solver);
            } else if crashes {
                // The original sheet intersects each adjoining concave face: trim that
                // sheet at the creases, rather than retracing it as a tangent rollover.
                concave_crash = true;
            } else if adds_material {
                // the event's only where its rails leave across the cliff's rim at V and its
                // end sections stay on their end faces (an end section's overflow is not
                // located, so it is never taken for the event's)
                if self.roll_over_pass
                    && access.geometry_overflows_at_roll_over(k, solver, &judged.left_across)?
                    && end_fit
                {
                    rolled_overflow = true;
                } else {
                    concave_overflow = true;
                }
            }
            if judged.into_material && !crashes && !access.geometry_generator_is_linear(solver)? {
                round_into_material = true;
            }
        }
        // A supported concave crash does not authorize an unrelated convex overflow.
        if concave_crash && takes_overflow {
            concave = true;
        }
        // whether the other blends add material (concave), when one overflows other than
        // across a cliff join's rim or a bounded concave-rim trim
        let mut index = 0;
        while overflow
            && unbounded_overflow
            && !concave_overflow
            && !rolled_overflow
            && !concave_crash
            && !concave
        {
            let Some(solver) = self.solvers.get(index).copied() else {
                break;
            };
            index += 1;
            if !bounded_cliffs.contains(&solver) {
                concave = access.geometry_blend_adds_material(k, solver)?;
            }
        }
        // The fork's overflow-first stop (WR-634, tangency-labs/smlib@241f7ba): with
        // `SetOverflowFirst`, when blends of several edges overflow, nothing is built; with
        // `SetClassifyOnly`, nothing is built either way. The overflowing edges are kept.
        if self.classify_only
            || (self.overflow_first
                && overflow
                && self.solvers.len() > 1
                && !concave_overflow
                && !rolled_overflow
                && bounded_cliffs.is_empty()
                && !concave
                && !round_into_material)
        {
            if !self.classify_only && concave_crash {
                // Overlapping bands on a shared face take precedence over splitting a
                // concave crash first: otherwise a boss on a low step's wall lets
                // `overflow_first` bypass `BandsOverlap` and build the concave foot before
                // the convex top edge.
                self.refuse_overlapping_bands(k, access)?;
            }
            self.overflow_edges = overflowing;
            self.overflow_end_pairs = overflow_end_pairs;
            // Preserve the original split first: only mitres and tight bridges
            // are mandatory. Additional tangent pairs are for a retry, never a
            // reason to refuse the first split or to change a result it builds.
            self.mitred_edges.clear();
            self.tangent_join_edges.clear();
            let mut index = 0;
            while let Some(corner) = self.corners.get(index).copied() {
                index += 1;
                let mandatory = access.geometry_coupled_corner_edges(k, corner, &[])?;
                if mandatory.is_empty() {
                    match access.geometry_coupled_corner_edges(k, corner, &fitting) {
                        Ok(pairs) => {
                            self.tangent_join_edges.extend(pairs);
                        }
                        Err(e) if e.is_cancelled() => return Err(e),
                        // An optional seam query must not prevent the original split.
                        Err(_) => {}
                    }
                } else {
                    for [first, second] in mandatory {
                        self.mitred_edges.push(first);
                        self.mitred_edges.push(second);
                    }
                }
            }
            // The generic NoteError overload changes exactly these two members.
            self.error.code = FilletErrorType::OverflowFirst as i32;
            self.error.comment =
                "Fillet Note: stopped after classifying the rails (blends that overflow go first)"
                    .into();
            return Err(failure());
        }
        if overflow {
            // Known cliffs, the Roll-over's concave chain and certified fixed-offset
            // concave crashes are trimmed at their creases. A rail leaving its support
            // elsewhere still needs its own construction.
            let why = if wraps || behind_the_face_beyond {
                // not the fork's (tangency-labs/solidcore#2175): no cliff cuts the face off;
                // it is smaller than the blend beyond both ends of the edge. Nor does one where
                // the face carries on smoothly into another that bends away from the ball
                // (SolidCraft #44820): built on the first face carried on, the round would cut
                // a notch into the body behind the second
                Some((
                    NoRoomReason::RailLeavesFace,
                    "Fillet Error: a rail leaves the face it rolls on (the blend is larger than the faces allow)",
                ))
            } else if concave_overflow {
                Some((
                    NoRoomReason::ConcaveOverflow,
                    "Fillet Error: a rail leaves the face it rolls on (the blend is larger than the faces allow, and adds material)",
                ))
            } else if round_into_material {
                Some((
                    NoRoomReason::RoundIntoMaterial,
                    "Fillet Error: a round's rail leaves the face it rolls on into the body's material (beyond a wall)",
                ))
            } else if concave {
                Some((
                    NoRoomReason::OverflowWithConcaveBlend,
                    "Fillet Error: a rail leaves the face it rolls on while another blend adds material (not supported together)",
                ))
            } else if rolls_over {
                Some((
                    NoRoomReason::OverflowWithRollover,
                    "Fillet Error: a rail leaves the face it rolls on while a rail rolls over a tangent edge (not supported together)",
                ))
            } else if self.options.global_merge && !access.creation_merged_ends_run_on(k, self)? {
                Some((
                    NoRoomReason::OverflowWithGlobalMerge,
                    OVERFLOW_WITH_MERGED_END,
                ))
            } else {
                None
            };
            // not the fork's (#20314): a plain cliff overflow is built round by round, each
            // trimmed at its crease (none of the trims above, a bounded cliff, the Roll-over's
            // chain or a concave crash, is in play); where two overflowing rounds meet at a
            // corner of three blended edges, the corner's ball touching the three faces has its
            // contact on the face the two rounds leave past that face's boundary, which no
            // crease trims and which is not built yet. Refused naming the largest radius at
            // which that contact stays on the face (the corner of the two balls placed on its
            // boundary): open, so less the fit margin.
            if why.is_none() && bounded_cliffs.is_empty() && !rolled_overflow && !concave_crash {
                let mut refused_corner = false;
                for (corner, a, b) in self.overflows_meet_at_a_corner(access, &cliff_rounds)? {
                    let Some(fit) = access.creation_corner_leaves_face(k, corner, a, b)? else {
                        continue;
                    };
                    // `creation_corner_leaves_face` searches up to twice the larger radius of
                    // the pair; refuse only when at least one of the pair's asked radii
                    // reaches the open bound where the corner ball's contact leaves the face
                    // (not when a distant hole or far edge lies on the bisector between r and
                    // 2r). Check both solvers so unequal radii behave identically regardless
                    // of edge creation order.
                    let solver_exceeds = |solver: O| -> Result<bool> {
                        Ok(access
                            .creation_solver_fit(solver)?
                            .and_then(|s| {
                                s.offsets
                                    .map(|[d0, d1]| (smos_max(d0.abs(), d1.abs()), s.fit_margin))
                            })
                            .is_none_or(|(radius, margin)| radius > fit - margin))
                    };
                    let a_exceeds = solver_exceeds(a)?;
                    let b_exceeds = solver_exceeds(b)?;
                    if a_exceeds || b_exceeds {
                        refused_corner = true;
                        // Compare open bounds after subtracting each solver's `fit_margin`:
                        // `note_open_fit` keeps the least `Self::open_fit` (and its edge).
                        // Note an exceeding solver first so ties in `open_fit` name an edge
                        // whose requested radius actually exceeded the bound.
                        let ordered = if !a_exceeds && b_exceeds {
                            [b, a]
                        } else {
                            [a, b]
                        };
                        for solver in ordered {
                            self.note_open_fit(access, true, fit, FitKind::Radius, solver)?;
                        }
                    }
                }
                if refused_corner {
                    return self.record_no_room(
                        NoRoomReason::RailLeavesFace,
                        "Fillet Error: two rounds whose rails leave the face they roll on meet at a corner (not supported together)",
                    );
                }
            }
            if let Some((reason, why)) = why {
                return self.refuse_cliff_overflow(k, access, &overflowing, reason, why);
            }
            // Not the fork's (tangency-labs/solidcore#3497): the trim at creases cuts the Ends
            // the global merge would have cut
            if self.options.global_merge {
                self.options.global_merge = false;
                self.merged_ends_overflow = overflowing;
            }
            self.cliff_overflow = true;
        }
        Ok(())
    }

    /// Refuse the cliff overflow of the blends on `overflowing` for `reason` (`why`), naming
    /// the largest size at which their rails stay on their faces, and its site.
    ///
    /// # Errors
    /// The refusal as `SM_ERR`, noted in the error info; those of the sizing.
    fn refuse_cliff_overflow(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        overflowing: &[O],
        reason: NoRoomReason,
        why: &str,
    ) -> Result<()> {
        // the fork's 49f393d (WR-696): the largest radius at which the overflowing
        // blends' rails stay on their faces (where a boundary of a face first meets a
        // rail): open, so less the fit margin (NoteOpenFit)
        // (not the fork's) the site is the bound whose size is noted: of bounds of
        // blends with different fit margins, the least noted, not the least bound
        let mut site: Option<(O, FaceFit<O>, f64)> = None;
        for &edge in overflowing {
            let mut index = 0;
            while let Some(solver) = self.solvers.get(index).copied() {
                index += 1;
                if access.geometry_overflow_edge(solver)? != Some(edge) {
                    continue;
                }
                if let Some(fit) = self.note_fit_on_its_faces(k, access, solver)? {
                    if let Some((noted, _)) = Self::open_fit(access, fit.size, fit.kind, solver)? {
                        if site.as_ref().is_none_or(|(_, _, s)| noted < *s) {
                            site = Some((edge, fit, noted));
                        }
                    }
                }
                // not the fork's (#27668): nor past the far end of a side at an
                // end of mixed convexity, where no boundary point between the
                // edge's ends bounds it
                for (other, run) in self.end_runs.clone() {
                    let Some(fit) = run.fit.filter(|_| run.into_material) else {
                        continue;
                    };
                    if other != solver {
                        continue;
                    }
                    self.note_open_fit(access, true, fit.size, fit.kind, solver)?;
                    if let Some((noted, _)) = Self::open_fit(access, fit.size, fit.kind, solver)? {
                        if site.as_ref().is_none_or(|(_, _, s)| noted < *s) {
                            site = Some((edge, fit, noted));
                        }
                    }
                }
            }
        }
        let refused = self.record_no_room(reason, why);
        // not the fork's (#24997): the refusal names where the least bound is, the
        // face the rail runs off and the point of its boundary the rail reaches,
        // not only the edge (whose middle, on a closed edge, can be the far side of
        // the part)
        if let Some((
            edge,
            FaceFit {
                face: Some(face),
                at: Some(at),
                ..
            },
            _,
        )) = site
        {
            self.error.edge = Some(edge);
            self.error.vertex = None;
            self.error.end_face = None;
            self.error.side_face = Some(face);
            self.error.location = Some(at);
            self.error.no_room_without_site = false;
        }
        refused
    }

    /// Not the fork's (tangency-labs/solidcore#3497): a cliff overflow taken with an End on
    /// more than one end face ([`Self::merged_ends_overflow`]) that then did not build or trim
    /// (`failed`) is refused as such an overflow is where it is not taken
    /// ([`NoRoomReason::OverflowWithGlobalMerge`]), naming the largest size at which the rails
    /// stay on their faces: below it there is no overflow, and the global merge cuts the End.
    /// A failure already refused with a size of its own, a cancelled call and an overflow with
    /// no size to name keep `failed`; the refusal keeps it as its cause.
    ///
    /// # Errors
    /// The refusal, or `failed`; those of the sizing, where it is cancelled or unported.
    pub(super) fn refuse_merged_ends_overflow_not_built(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        failed: SolidError,
    ) -> Result<()> {
        let overflowing = std::mem::take(&mut self.merged_ends_overflow);
        if overflowing.is_empty()
            || failed.is_unported_or_cancelled()
            || (self.error.code == FilletErrorType::NoRoom as i32 && self.fit_radius >= 0.0)
        {
            return Err(failed);
        }
        let noted = self.error.clone();
        let refused = self.refuse_cliff_overflow(
            k,
            access,
            &overflowing,
            NoRoomReason::OverflowWithGlobalMerge,
            OVERFLOW_WITH_MERGED_END,
        );
        match refused {
            Err(stopped) if stopped.is_unported_or_cancelled() => Err(stopped),
            Err(_)
                if self.error.no_room == Some(NoRoomReason::OverflowWithGlobalMerge)
                    && self.fit_radius >= 0.0 =>
            {
                Err(Failure::new(
                    OP,
                    BlendFailure::NoRoom(NoRoomReason::OverflowWithGlobalMerge),
                )
                .caused_by(failed)
                .into_error())
            }
            _ => {
                self.error = noted;
                Err(failed)
            }
        }
    }

    /// Every pair of overflowing plain-cliff rounds in `cliff_rounds` that meet at one of the
    /// executive's vertex corners (three or more blended edges), with that corner (#20314):
    /// the cliff overflow trims each round at its crease, and where two such rounds meet edge
    /// to edge (a corner of two blended edges) the crease trims both; but the patch of a corner
    /// of three is the ball touching three faces, whose contact with the face the two rounds
    /// leave can leave it too, and no crease trims it.
    ///
    /// # Errors
    /// Those of the corners' edge lookups.
    fn overflows_meet_at_a_corner(
        &self,
        access: &impl BrepCreationAccess<O>,
        cliff_rounds: &[O],
    ) -> Result<Vec<(O, O, O)>> {
        let mut pairs = Vec::new();
        let mut index = 0;
        while let Some(corner) = self.corners.get(index).copied() {
            index += 1;
            let blended = access.geometry_corner_blended_edges(corner)?;
            if blended.len() < 3 {
                continue;
            }
            let mut met = Vec::new();
            for &solver in cliff_rounds {
                if let Some(edge) = access.geometry_overflow_edge(solver)? {
                    if blended.contains(&edge) {
                        met.push(solver);
                    }
                }
            }
            for (i, &first) in met.iter().enumerate() {
                for &second in met.iter().skip(i + 1) {
                    pairs.push((corner, first, second));
                }
            }
        }
        Ok(pairs)
    }

    /// Refuse blends that take the whole of a face they roll on, some meeting it at an angle
    /// (not upstream; WR-320, #879:
    /// `SmFilletExecutive::FacesOutlastTheirBlends`). The fork calls it in `CreateFilletBrep`
    /// after the fillet faces are built and before they are stitched (the diff in #879),
    /// on the trimmed rails; here it runs once the geometry exists, which is earlier. The
    /// cylinder top case of the tests already fails in the port at the corner edges
    /// (`SM_FILERR_VERTEX_PROBLEM`) before the fork's call site, so a later call would
    /// lose the `NoRoom` status there (to be compared against C++). Fails with
    /// `FilletErrorType::NoRoom`.
    ///
    /// # Errors
    /// The refusal as `SM_ERR`, noted in the error info; those of the check.
    pub fn refuse_face_consuming_blends(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        if !access.geometry_faces_outlast(k, &self.solvers)? {
            // the fork's 49f393d, a3d6d81 and 5e8c9c1 (WR-696): the largest radius that leaves
            // some of the face, for a polygon with every edge blended
            // (NoteFitOfPolygonsTakenWhole) and a plane bounded by one blended circle (the ball
            // touching it at the centre); open, so less the fit margin
            let solvers = self.solvers.clone();
            for (best, solver, _) in access.creation_polygons_taken_whole(k, &solvers)? {
                self.note_open_fit(access, true, best, FitKind::Radius, solver)?;
            }
            for solver in solvers {
                for (fit, edge) in access.creation_circle_tops(k, solver)? {
                    if self.fit_radius < 0.0 || fit < self.fit_radius {
                        self.note_fit_radius(fit, Some(edge), FitKind::Radius);
                    }
                }
            }
            return self.record_no_room(
                NoRoomReason::FaceConsumed,
                "Fillet Error: the blends take the whole of a face they roll on, some at an angle to it (the blend is larger than the faces allow)",
            );
        }
        Ok(())
    }

    /// Not the fork's (#2401, with WR-320's refusal): a plane face bounded by straight
    /// edges, each blended with a constant ball, is taken whole once the least of its balls
    /// reaches the radius that leaves some of it (`NoteFitOfPolygonsTakenWhole`'s bound, the deepest
    /// point of the face in the balls' terms), to within the blended edge's tolerance (a face
    /// of no extent). That is the face's own event, judged from its geometry before the
    /// corners and the trace, whose rails would have no length there; the refusal is
    /// `FacesOutlastTheirBlends`' ([`NoRoomReason::FaceConsumed`]), noting the bound less
    /// the fit margin (open: at it the face is a point or a segment).
    ///
    /// # Errors
    /// The refusal as `SM_ERR`, noted in the error info; those of the sizing.
    fn refuse_polygons_taken_whole(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        let solvers = self.solvers.clone();
        let sized = access.creation_polygons_taken_whole(k, &solvers)?;
        let mut taken = false;
        // every face taken is taken at its limit: its least ball within the tolerance of the
        // bound either way, one coincidence (the face a point or a segment), not past it. The
        // bound is the deepest point of a linear programme over the face's edges, a few hundred
        // roundings of its size off (10.00000000000019 for a 20 wide face's 10): that much
        // more is still the tolerance, so a ball the tolerance under the bound is at it
        let mut at_limit = true;
        let mut near = false;
        for &(best, solver, least) in &sized {
            if let Some(fit) = access.creation_solver_fit(solver)? {
                let within = fit.tolerance + crate::nurbs::math::gamma(1024) * best.abs();
                if best - least <= within {
                    taken = true;
                    at_limit = at_limit && least - best <= within;
                } else if best - least <= fit.fit_margin {
                    near = true;
                }
            }
        }
        if !taken {
            self.polygons_near_their_limit = near;
            return Ok(());
        }
        self.polygons_at_their_limit = at_limit;
        for (best, solver, _) in sized {
            self.note_open_fit(access, true, best, FitKind::Radius, solver)?;
        }
        self.record_no_room(
            NoRoomReason::FaceConsumed,
            "Fillet Error: the blends take the whole of a face they roll on, some at an angle to it (the blend is larger than the faces allow)",
        )
    }

    /// The fork's per-solver fit of an overflow's refusal (49f393d): the largest size at
    /// which `solver`'s rails stay on its faces (`LargestSizeOnItsFaces`, where a boundary
    /// of a face first meets a rail), open, so less the fit margin (`NoteOpenFit`), noted
    /// where least. Used by the refusals of the overflow in `CreateFilletBrep` and (not the
    /// fork's, #2401) by those of its trim at an open end, whose cause, the overflow, is
    /// absent below that size.
    ///
    /// # Errors
    /// Those of the sizing.
    pub fn note_fit_on_its_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        solver: O,
    ) -> Result<Option<FaceFit<O>>> {
        let size = access.creation_largest_size_on_its_faces(k, solver, None)?;
        let (limit, kind) = size.map_or((0.0, FitKind::Radius), |f| (f.size, f.kind));
        self.note_open_fit(access, size.is_some(), limit, kind, solver)?;
        Ok(size)
    }

    /// Not the fork's (#20359): two constant rounds that roll on one face and meet at a corner
    /// (the corner's blended edges hold both), where the corner, the ball touching that face
    /// and the other face of each, has its contact with the shared face past that face's
    /// boundary: each round's rail on the face runs from its End, where it leaves the face
    /// across the boundary, to the corner, which lies past that End, so the rail's trim
    /// failed (`failed`, a reversed interval). The two rounds have no length on the face
    /// between their End and their corner: refused as larger than the face allows, naming the
    /// least radius at which the corner's contact reaches the boundary
    /// ([`BrepCreationAccess::creation_corner_leaves_face`]), open, so less the fit margin.
    /// It is the size #20314's refusal names where the rounds overflow; here their rails are
    /// judged to fit (their off-face runs lie past the edges' ends), so no overflow is chosen.
    /// Any other failure, or one at a radius within that size, stays the solver's failure.
    ///
    /// # Errors
    /// The refusal, or `failed`; those of the sizing and the corners' edge lookups.
    fn refuse_corner_past_its_face(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        failed: SolidError,
    ) -> Result<()> {
        // `trim_solver_rails` notes a trim failure as the solver's edge problem with status 7
        // on that solver's edge
        let edge = match self.error.edge {
            Some(edge)
                if !failed.is_cancelled()
                    && self.error.code == FilletErrorType::EdgeProblem as i32
                    && self.error.status == 7 =>
            {
                edge
            }
            _ => return Err(failed),
        };
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if access.geometry_edge(solver)? != edge {
                continue;
            }
            let Some(fit) = access.creation_solver_fit(solver)? else {
                break;
            };
            let Some([d0, d1]) = fit.offsets else {
                break;
            };
            // a ball: both offsets its radius
            let radius = smos_max(d0.abs(), d1.abs());
            let mut least: Option<f64> = None;
            let mut c = 0;
            while let Some(corner) = self.corners.get(c).copied() {
                c += 1;
                let blended = access.geometry_corner_blended_edges(corner)?;
                if !blended.contains(&edge) {
                    continue;
                }
                let mut o = 0;
                while let Some(other) = self.solvers.get(o).copied() {
                    o += 1;
                    if other == solver || !blended.contains(&access.geometry_edge(other)?) {
                        continue;
                    }
                    if let Some(limit) =
                        access.creation_corner_leaves_face(k, corner, solver, other)?
                    {
                        if least.is_none_or(|l| limit < l) {
                            least = Some(limit);
                        }
                    }
                }
            }
            let Some(limit) = least else {
                break;
            };
            // within the edge's tolerance of the bound, the corner is at the boundary, not
            // past it; a NaN radius or bound refuses nothing
            if radius.partial_cmp(&(limit + fit.tolerance)) != Some(std::cmp::Ordering::Greater) {
                break;
            }
            let (code, status, comment) = (
                self.error.code,
                self.error.status,
                self.error.comment.clone(),
            );
            self.note_open_fit(access, true, limit, FitKind::Radius, solver)?;
            if self.fit_radius < 0.0 {
                // nothing noted: the failure stays the solver's
                self.error.code = code;
                self.error.status = status;
                self.error.comment = comment;
                break;
            }
            let refused = self.record_no_room(
                NoRoomReason::RailLeavesFace,
                "Fillet Error: two rounds meet at a corner past the boundary of the face they both roll on (the blend is larger than the face allows)",
            );
            self.error.edge = Some(edge);
            return refused;
        }
        // (not the fork's, solidcraft#25137) no corner past its face, but the corners at the
        // blend's two ends cut its rail back past each other: no room, with the fit the access
        // noted where the corners give one (`BlendFailure::RailEndsCross`)
        if rail_ends_crossed(&failed) {
            let refused = self.record_no_room(
                NoRoomReason::CornersTakeWholeEdge,
                "Fillet Error: the blend's corners take the whole of its edge: where they cut its rail back, the rail's ends pass each other (the blend is larger than its edge allows)",
            );
            self.error.edge = Some(edge);
            return refused;
        }
        Err(failed)
    }

    /// Not the fork's (#21936): the rollover of `edge`'s blend failed, where an End of that
    /// blend runs it on past a smooth vertex and its rail reaches the end of its side edges,
    /// past which it would run into the part
    /// ([`BrepCreationAccess::creation_end_fit_into_the_part`]), within the fit margin. That
    /// bound is open (at it the rail ends at a point on the side edges' end): the failure is
    /// that bound's, and the blend is refused as larger than its faces
    /// ([`NoRoomReason::RailLeavesFace`]), naming it less the fit margin. `None` where no End
    /// of the blend has that bound, or the blend lies within it less the margin.
    ///
    /// # Errors
    /// Those of the sizing.
    fn refuse_run_on_into_the_part(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        edge: O,
    ) -> Result<Option<Result<()>>> {
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if access.geometry_edge(solver)? != edge {
                continue;
            }
            let Some(fit) = access.creation_solver_fit(solver)? else {
                return Ok(None);
            };
            let Some([d0, d1]) = fit.offsets else {
                return Ok(None);
            };
            // a ball (a chamfer's, whose chord it is): both offsets its radius
            let radius = smos_max(d0.abs(), d1.abs());
            let mut least: Option<f64> = None;
            let mut c = 0;
            while let Some(corner) = self.corners.get(c).copied() {
                c += 1;
                if let Some((bound, at)) =
                    access.creation_end_fit_into_the_part(k, corner, self, 2.0 * radius)?
                {
                    if at == edge && least.is_none_or(|l| bound < l) {
                        least = Some(bound);
                    }
                }
            }
            let Some(bound) = least else {
                return Ok(None);
            };
            // a NaN radius or bound refuses nothing
            if radius.partial_cmp(&(bound - fit.fit_margin)) != Some(std::cmp::Ordering::Greater) {
                return Ok(None);
            }
            let (code, status, comment) = (
                self.error.code,
                self.error.status,
                self.error.comment.clone(),
            );
            self.note_open_fit(access, true, bound, FitKind::Radius, solver)?;
            if self.fit_radius < 0.0 {
                // nothing noted: the failure stays the solver's
                self.error.code = code;
                self.error.status = status;
                self.error.comment = comment;
                return Ok(None);
            }
            let refused = self.record_no_room(
                NoRoomReason::RailLeavesFace,
                "Fillet Error: the blend runs on past a smooth vertex and its contact line reaches the end of its side edges, past which it runs into the part (the blend is larger than the faces allow)",
            );
            self.error.edge = Some(edge);
            return Ok(Some(refused));
        }
        Ok(None)
    }

    /// Not the fork's (tangency-labs/solidcraft#3462): with the global merge to cut an End,
    /// an End whose rail stops short of its face
    /// ([`BrepCreationAccess::creation_end_short_of_its_face`]) leaves that face uncut, and the
    /// merge's trim leaks. An end across the end face and the face it runs on into is not built
    /// yet: the least such bound is open (at it the rail ends at the side edge's far end), and
    /// the blend is refused as larger than its faces ([`NoRoomReason::RailLeavesFace`]), naming
    /// it less the fit margin.
    ///
    /// # Errors
    /// The refusal; those of the sizing.
    fn refuse_end_short_of_its_face(
        &mut self,
        k: &Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        if !self.options.global_merge {
            return Ok(());
        }
        let mut least: Option<(f64, O)> = None;
        let mut c = 0;
        while let Some(corner) = self.corners.get(c).copied() {
            c += 1;
            if let Some((bound, edge)) = access.creation_end_short_of_its_face(k, corner, self)? {
                if least.is_none_or(|(l, _)| bound < l) {
                    least = Some((bound, edge));
                }
            }
        }
        let Some((bound, edge)) = least else {
            return Ok(());
        };
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if access.geometry_edge(solver)? != edge {
                continue;
            }
            self.note_open_fit(access, true, bound, FitKind::Radius, solver)?;
            if self.fit_radius < 0.0 {
                return Ok(());
            }
            let refused = self.record_no_room(
                NoRoomReason::RailLeavesFace,
                "Fillet Error: the round's contact line runs past the end of its end face's edge, where the end face runs on smoothly into a face that rises over it, and an end across both faces is not built yet (the blend is larger than the faces allow)",
            );
            self.error.edge = Some(edge);
            return refused;
        }
        Ok(())
    }

    /// Not the fork's (#15767): a constant round whose rail rolled over a smooth edge of its
    /// face partway along and could not be rolled (the rollover recovery failed, `failed`) is
    /// refused as larger than its faces where it is: where its radius exceeds the largest at
    /// which its rails stay on their own faces, rolling over no edge
    /// ([`Self::note_fit_on_its_faces`], `LargestSizeOnItsFaces`), which it names, as the
    /// refusal before the rollover named it. Any other failure, or one of a blend within that
    /// size, stays the solver's failure.
    ///
    /// # Errors
    /// The refusal, or `failed`; those of the sizing.
    fn refuse_rollover_past_its_fit(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        failed: SolidError,
    ) -> Result<()> {
        // `classify_solver_rails` notes a rollover failure as the solver's edge problem with
        // status 7 on that solver's edge
        let edge = match self.error.edge {
            Some(edge)
                if !failed.is_cancelled()
                    && self.error.code == FilletErrorType::EdgeProblem as i32
                    && self.error.status == 7 =>
            {
                edge
            }
            _ => return Err(failed),
        };
        if let Some(refused) = self.refuse_run_on_into_the_part(k, access, edge)? {
            return refused;
        }
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if access.geometry_edge(solver)? != edge {
                continue;
            }
            let Some(fit) = access.creation_solver_fit(solver)? else {
                break;
            };
            let Some([d0, d1]) = fit.offsets else {
                break;
            };
            let Some(FaceFit {
                size: limit,
                kind: FitKind::Radius,
                ..
            }) = access.creation_largest_size_on_its_faces(k, solver, None)?
            else {
                break;
            };
            // a ball: both offsets its radius; within the edge's tolerance of the bound, the
            // blend is at it, not past it
            let radius = smos_max(d0.abs(), d1.abs());
            // a NaN radius or bound refuses nothing: the failure stays the solver's
            if radius.partial_cmp(&(limit + fit.tolerance)) != Some(std::cmp::Ordering::Greater) {
                break;
            }
            let (code, status, comment) = (
                self.error.code,
                self.error.status,
                self.error.comment.clone(),
            );
            self.note_open_fit(access, true, limit, FitKind::Radius, solver)?;
            if self.fit_radius < 0.0 {
                // nothing noted: the failure stays the solver's
                self.error.code = code;
                self.error.status = status;
                self.error.comment = comment;
                break;
            }
            let refused = self.record_no_room(
                NoRoomReason::RailLeavesFace,
                "Fillet Error: a rail rolled over a smooth edge of its face leaves the face beyond (the blend is larger than the faces allow)",
            );
            self.error.edge = Some(edge);
            return refused;
        }
        Err(failed)
    }

    /// Not the fork's (SolidCraft #27668): a convex blend that could not be built (`failed`,
    /// of its rails' classification or its faces) where a rail of it runs off its face past
    /// the far end of the face's side at an Nx1 end of mixed convexity
    /// ([`Self::end_runs`]): the face ends between the rail and the face that ends the
    /// blend, and the End there is not built.
    ///
    /// Where the rail then leaves the body, past the face's far edge, the blend is refused
    /// as larger than its faces ([`NoRoomReason::RailLeavesFace`]). Where it runs into the
    /// material (a second wall hangs from the face), a round is refused as
    /// [`NoRoomReason::RoundIntoMaterial`], as a round whose rail does so between the edge's
    /// ends is before it is built: its face would meet the face's continuation tangentially;
    /// a chamfer, which the cliff overflow builds on the face continued, as
    /// [`NoRoomReason::RailRunsPastFaceIntoMaterial`]. Each names the largest size at which
    /// its rails stay on their faces ([`Self::note_fit_on_its_faces`]; into the material,
    /// the least of that and of where the rail passes the far end of the side,
    /// [`EndRun::fit`]), open, so less the fit margin, and names the site of that size. It
    /// runs only after the build has failed, so no blend that builds is refused. Only a
    /// failure noted at the blend is its own: on its edge, or, for a rail that passes the
    /// far end by more than the tolerance ([`EndRun::clear`]), at a corner its edge is
    /// blended into ([`Self::failure_is_at`]). A failure noted elsewhere or nowhere, one
    /// already refused with its own reason, a cancelled call, a blend with no such rail or
    /// with no size named keep `failed`; the refusal keeps `failed` as its cause.
    ///
    /// # Errors
    /// The refusal, or `failed`; those of the sizing, where it is cancelled or unported.
    fn refuse_end_run_not_built(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        failed: SolidError,
    ) -> Result<()> {
        if failed.is_unported_or_cancelled() || self.error.code == FilletErrorType::NoRoom as i32 {
            return Err(failed);
        }
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            // the run as the overflow's choice noted it, on the rails as traced (the build
            // has trimmed them since)
            let Some(&(_, run)) = self.end_runs.iter().find(|(noted, _)| *noted == solver) else {
                continue;
            };
            // a rail through the side's far end to within the tolerance may end there as
            // built: only a failure noted on its own edge is its own
            if !self.failure_is_at(access, solver, run.clear)? {
                continue;
            }
            let (code, status, comment) = (
                self.error.code,
                self.error.status,
                self.error.comment.clone(),
            );
            let on_faces = match self.note_fit_on_its_faces(k, access, solver) {
                Ok(on_faces) => on_faces,
                Err(stopped) if stopped.is_unported_or_cancelled() => return Err(stopped),
                Err(_) => continue,
            };
            // the site of the size noted: of the two bounds, the one noted least
            let mut site = None;
            for fit in on_faces
                .into_iter()
                .chain(run.fit.filter(|_| run.into_material))
            {
                self.note_open_fit(access, true, fit.size, fit.kind, solver)?;
                if let Some((noted, _)) = Self::open_fit(access, fit.size, fit.kind, solver)? {
                    if site.is_none_or(|(_, s)| noted < s) {
                        site = Some((fit, noted));
                    }
                }
            }
            if self.fit_radius < 0.0 {
                // nothing noted: the failure stays as it is
                self.error.code = code;
                self.error.status = status;
                self.error.comment = comment;
                continue;
            }
            let edge = access.geometry_edge(solver)?;
            let (reason, why) = if !run.into_material {
                (
                    NoRoomReason::RailLeavesFace,
                    "Fillet Error: a rail runs off the face it rolls on past the face's far edge, at an end of the blend (the blend is larger than the faces allow)",
                )
            } else if access.geometry_generator_is_linear(solver)? {
                (
                    NoRoomReason::RailRunsPastFaceIntoMaterial,
                    "Fillet Error: a rail runs off the face it rolls on into the body's material at an end of the blend, and the blend past the face is not built",
                )
            } else {
                (
                    NoRoomReason::RoundIntoMaterial,
                    "Fillet Error: a round's rail leaves the face it rolls on into the body's material (beyond a wall)",
                )
            };
            let refused = self.record_no_room(reason, why);
            self.error.edge = Some(edge);
            if let Some((
                FaceFit {
                    face: Some(face),
                    at: Some(at),
                    ..
                },
                _,
            )) = site
            {
                self.error.vertex = None;
                self.error.end_face = None;
                self.error.side_face = Some(face);
                self.error.location = Some(at);
                self.error.no_room_without_site = false;
            }
            return refused.map_err(|_| {
                Failure::new(OP, BlendFailure::NoRoom(reason))
                    .caused_by(failed)
                    .into_error()
            });
        }
        Err(failed)
    }

    /// Not the fork's (SolidCraft #27668): whether the failure the error info notes is at
    /// `solver`'s blend: noted on its edge, or, `at_its_corners`, with no edge noted, at the
    /// vertex of a corner its edge is blended into. A failure noted nowhere is no blend's.
    ///
    /// # Errors
    /// Those of the edge and corner lookups.
    fn failure_is_at(
        &self,
        access: &impl BrepCreationAccess<O>,
        solver: O,
        at_its_corners: bool,
    ) -> Result<bool> {
        let edge = access.geometry_edge(solver)?;
        if let Some(noted) = self.error.edge {
            return Ok(noted == edge);
        }
        let Some(vertex) = self.error.vertex.filter(|_| at_its_corners) else {
            return Ok(false);
        };
        for &corner in &self.corners {
            if access.vertices_corner_vertex(corner)? == Some(vertex)
                && access
                    .geometry_corner_blended_edges(corner)?
                    .contains(&edge)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Not the fork's (#26589): a corner whose geometry could not be computed
    /// (`failed`, "Fillet Corner Error: Unable to Compute Geometry") where a constant round
    /// meeting it is larger than its faces allow: its radius exceeds the largest at which its
    /// rails stay on their own faces ([`BrepCreationAccess::creation_largest_size_on_its_faces`],
    /// `LargestSizeOnItsFaces`, the size the other refusals of an overflow name), bounded at a
    /// smooth edge of its face ([`FaceFit::smooth_bound`]). Along the edge such a rail rolls
    /// over that edge onto the face beyond (a narrow strip of a round, tangent to a wall below
    /// it), which the corner does not build. Refused as larger than its faces
    /// ([`NoRoomReason::RailLeavesFace`]), naming the least such size among the rounds of the
    /// edges the corner blends, open, so less the fit margin, with the corner's failure kept
    /// as its cause. A round bounded at a cliff is not refused here: the overflow's
    /// construction builds it, here or in a later pass of the caller (a round classified
    /// alone, a run-on), so the corner's failure stays. It runs only after the corner has
    /// failed, so no corner that builds is refused; any other failure, or one where every
    /// round meeting the corner lies within that size, stays the corner's failure.
    ///
    /// Not the fork's (#10843): a corner whose edges could not be computed ("Fillet Corner
    /// Error: Vertex Computation Failure", [`Self::calculate_corner_edges`]) is refused the
    /// same way, and there a round bounded at a cliff is sized too. Its edges are computed
    /// after this pass built its rounds, the overflow's construction included, and behind the
    /// classification and overflow-first stops ([`Self::refuse_blends_larger_than_faces`]),
    /// so no later pass builds that round in place of this one. A round of the front top edge
    /// of a slab 3 wide running into a drum of radius 4 is the case: past 3 the overflow
    /// refuses naming 3 less the margin, and from about 5.9 its corner fails first, until now
    /// with no size. Two more failures of that stage are sized the same way: a corner edge
    /// where the round fails to meet the drum's side face ([`SIDE_FACE_INTERSECTION_FAILED`],
    /// at 5.5), and an End whose rail runs on past its side edge onto the face its end face
    /// runs into ([`END_RUNS_ON_PAST_END_FACE`], a slab ending in a round end as wide as it,
    /// past 3), noted with no size where it was found, its message kept. So are the two
    /// refusals of a blend past the closed face it ends on (#33590), noted with no size too: a
    /// contact line that passes over the whole of that face
    /// ([`NoRoomReason::EndPassesOverEndFace`]: the drum from about 5.9), and ends that take all
    /// of the turn it leaves open ([`END_TAKES_THE_OPEN_TURN`], noted at no corner, so every
    /// round of the session is asked, whatever vertex an earlier note left in the error info).
    /// A round refused for want of room already is sized at its bound too, not only past it: the
    /// bound is open, so a round as wide as its face is refused and the size just under it builds.
    /// Pinned by `issue_2401_refusal_sizes`'s
    /// `an_overflow_into_a_wider_drum_whose_corner_fails_names_where_the_round_stays_on_its_faces`
    /// and `blend_room`'s
    /// `a_round_whose_corner_edge_misses_the_drum_names_where_it_stays_on_its_faces` and
    /// `a_round_into_a_tall_round_end_names_where_it_stays_on_its_faces`, and `blend`'s
    /// `a_round_past_the_arc_it_ends_on_names_the_size_that_builds`: without it, those
    /// radii are refused with no size. That an earlier note's vertex is not read is pinned by the
    /// session's `the_refusal_for_the_open_turn_names_its_size_whatever_vertex_was_noted_before`.
    /// The refusal at the corner's edges has its own comment
    /// ([`CORNER_EDGES_FIT_SIZED`]; [`SIDE_FACE_FIT_SIZED`] where the round misses the face at its
    /// end), so a face move keeps the explanation it gave before #10843;
    /// the smooth corner's keeps `main`'s ([`CORNER_FIT_SIZED`]), a bare `NoRoom` there.
    ///
    /// # Errors
    /// The refusal, or `failed`; those of the sizing.
    fn refuse_corner_past_its_fit(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        failed: SolidError,
    ) -> Result<()> {
        // (#10843) the corner's edges, computed once this pass built its rounds: a vertex
        // there, an edge where a round meets a side face, or an End whose rail runs on past
        // its side edge onto the face its end face runs into, refused with no size. Sized only
        // for a caller that asks ([`with_failures_sized`](super::session::with_failures_sized)):
        // to any other they are the failures they were
        let asked = failures_sized();
        let vertex_problem = self.error.code == 3; // SM_FILERR_VERTEX_PROBLEM

        // refused for want of room there already, with no size: its words are kept
        let takes_the_turn = self.error.comment == END_TAKES_THE_OPEN_TURN;
        let no_room = asked
            && self.error.code == FilletErrorType::NoRoom as i32
            && self.fit_radius < 0.0
            && (takes_the_turn
                || self.error.comment == END_RUNS_ON_PAST_END_FACE
                || self.error.no_room_reason() == Some(NoRoomReason::EndPassesOverEndFace));
        let side_face = self.error.code == 5 // SM_FILERR_BAD_INT
            && self.error.comment == SIDE_FACE_INTERSECTION_FAILED;
        let edges = asked
            && ((vertex_problem
                && self.error.comment == "Fillet Corner Error: Vertex Computation Failure")
                || side_face
                || no_room);
        if failed.is_cancelled()
            || !(edges
                || (vertex_problem
                    && self.error.comment == "Fillet Corner Error: Unable to Compute Geometry"))
        {
            return Err(failed);
        }
        // the refusal for the open turn names none: a vertex there is an earlier note's
        let vertex = self.error.vertex.filter(|_| !takes_the_turn);
        if vertex.is_none() && !(no_room && takes_the_turn) {
            return Err(failed);
        }
        // the rounds meeting the failed corner: those of the edges it blends, each once; those
        // of every corner where the refusal names none
        let mut solvers = Vec::new();
        let mut c = 0;
        while let Some(corner) = self.corners.get(c).copied() {
            c += 1;
            if vertex.is_some() && access.vertices_corner_vertex(corner)? != vertex {
                continue;
            }
            let blended = access.geometry_corner_blended_edges(corner)?;
            let mut index = 0;
            while let Some(solver) = self.solvers.get(index).copied() {
                index += 1;
                if blended.contains(&access.geometry_edge(solver)?) && !solvers.contains(&solver) {
                    solvers.push(solver);
                }
            }
        }
        // the least size past which a round meeting the corner leaves its faces, and that
        // round; only a bound at a smooth edge of the face: past a cliff the overflow's
        // construction builds the round (on the face continued, trimmed at the cliff's far
        // face), which another pass may take; that is not this refusal's to decide. At the
        // corner's edges this pass has built it already (#10843)
        let Some((limit, solver)) =
            Self::least_round_past_its_faces(k, access, &solvers, edges, no_room)?
        else {
            return Err(failed);
        };
        let (code, status, comment) = (
            self.error.code,
            self.error.status,
            self.error.comment.clone(),
        );
        self.note_open_fit(access, true, limit, FitKind::Radius, solver)?;
        if self.fit_radius < 0.0 {
            // nothing noted: the failure stays the corner's
            self.error.code = code;
            self.error.status = status;
            self.error.comment = comment;
            return Err(failed);
        }
        let edge = access.geometry_edge(solver)?;
        let refused = self.record_no_room(
            NoRoomReason::RailLeavesFace,
            if no_room {
                &comment
            } else if side_face {
                SIDE_FACE_FIT_SIZED
            } else if edges {
                CORNER_EDGES_FIT_SIZED
            } else {
                CORNER_FIT_SIZED
            },
        );
        self.error.edge = Some(edge);
        // the corner's failure is kept as the refusal's cause
        refused.map_err(|refusal| keeping_cause(refusal, failed))
    }

    /// Among `solvers`, the least size past which a blend leaves its faces
    /// ([`BrepCreationAccess::creation_largest_size_on_its_faces`], `LargestSizeOnItsFaces`,
    /// sized as a radius) where its size, the larger of its offsets (a ball's radius), passes
    /// that bound by more than its edge's tolerance, and that blend: within the tolerance of
    /// the bound the blend is at it, not past it. A bound at a cliff counts only with
    /// `any_bound`, else only one at a smooth edge of the face ([`FaceFit::smooth_bound`]).
    /// With `at_bound`, for a round refused for want of room already, a blend at its bound
    /// counts as well: one past the bound less its fit margin, the size noted for it.
    /// The least is the least size noted, the bound less the blend's fit margin as
    /// [`Self::note_open_fit`] takes it off, so the size named lies within every such blend's
    /// noted size, not only within the least raw bound's (#36093 review); the bound itself is
    /// returned. `None` where every blend lies within its bound or none is sized; a NaN size,
    /// bound or margin refuses nothing. Shared by the corner's refusal ([`Self::refuse_corner_past_its_fit`],
    /// #26589) and the trim's (#10843), so both name the same size for the same rails.
    ///
    /// # Errors
    /// Those of the sizing.
    pub(super) fn least_round_past_its_faces(
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        solvers: &[O],
        any_bound: bool,
        at_bound: bool,
    ) -> Result<Option<(f64, O)>> {
        let mut least: Option<(f64, f64, O)> = None;
        for &solver in solvers {
            let Some(fit) = access.creation_solver_fit(solver)? else {
                continue;
            };
            let Some([d0, d1]) = fit.offsets else {
                continue;
            };
            let Some(FaceFit {
                size: limit,
                kind: FitKind::Radius,
                smooth_bound,
                ..
            }) = access.creation_largest_size_on_its_faces(k, solver, None)?
            else {
                continue;
            };
            if !(smooth_bound || any_bound) {
                continue;
            }
            let radius = smos_max(d0.abs(), d1.abs());
            // ordered by the size `note_open_fit` notes for it
            let noted = limit - fit.fit_margin;
            let past = if at_bound {
                noted
            } else {
                limit + fit.tolerance
            };
            if noted.is_nan() || radius.partial_cmp(&past) != Some(std::cmp::Ordering::Greater) {
                continue;
            }
            if least.is_none_or(|(_, l, _)| noted < l) {
                least = Some((limit, noted, solver));
            }
        }
        Ok(least.map(|(limit, _, solver)| (limit, solver)))
    }

    /// Refuse blends whose bands on a face they share overlap, away from any corner that
    /// trims them (not upstream; WR-542, where upstream builds a body that is not closed:
    /// the fork's tangency-labs/smlib@c0d74ee, `SmFilletExecutive::BandsClearOtherRails`,
    /// called right after `FacesOutlastTheirBlends`). Fails with `FilletErrorType::NoRoom`.
    ///
    /// # Errors
    /// The refusal as `SM_ERR`, noted in the error info; those of the check.
    pub fn refuse_overlapping_bands(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        if !access.geometry_bands_clear_other_rails(k, &self.solvers)? {
            let solvers = self.solvers.clone();
            let mut site = None;
            for fit in access.creation_bands_meet(k, &solvers)? {
                if self.fit_radius < 0.0 || fit.size < self.fit_radius {
                    self.note_fit_radius(fit.size, Some(fit.edge), fit.kind);
                    site = Some(fit);
                }
            }
            let refused = self.record_no_room(
                NoRoomReason::BandsOverlap,
                "Fillet Error: a blend's rail runs inside the band another blend takes off a face they share (the blends are larger than the face allows)",
            );
            if let Some(fit) = site {
                self.error.edge = Some(fit.edge);
                self.error.vertex = None;
                self.error.end_face = None;
                self.error.side_face = fit.face;
                self.error.location = fit.at;
                self.error.no_room_without_site = false;
            }
            return refused;
        }
        Ok(())
    }

    /// Ease each round into its curvature-continuous section before the setbacks that ask
    /// for it, before the corners' edges (their cross-sections) are computed (not upstream;
    /// the fork's `EaseSetBackSections` call in `CreateFilletBrep`, tangency-labs/smlib
    /// `e74bbd3`, #1376). Without a corner ease ([`FilletCorner::ease_dist`], `0.0` by
    /// default) nothing changes. A failure notes `SM_FILERR_EDGE_PROBLEM`.
    ///
    /// [`FilletCorner::ease_dist`]: crate::blend::fillet_corner::p3::FilletCorner::ease_dist
    ///
    /// # Errors
    /// The failure as `SM_ERR`, noted in the error info; [`SolidError::Unported`] from the
    /// easing.
    pub fn ease_set_back_sections(
        &mut self,
        k: &mut Kernel,
        access: &mut impl SolverGeometryAccess<O>,
    ) -> Result<()> {
        let corners = self.corners.clone();
        if let Err(stage) = caught(access.geometry_ease_set_back_sections(k, &corners))? {
            // The generic NoteError overload changes exactly these two members.
            self.error.code = FilletErrorType::EdgeProblem as i32;
            self.error.comment = "Fillet Error: unable to ease a round into its curvature-continuous section before a setback".into();
            return Err(failure_after(stage));
        }
        Ok(())
    }

    /// `NoteError(NoRoom, comment)` (`NoRoom` is not an upstream code), then `SM_ERR`; the
    /// error info also names the refusal (`reason`, not upstream).
    pub(super) fn record_no_room(&mut self, reason: NoRoomReason, comment: &str) -> Result<()> {
        // The generic NoteError overload changes exactly these two members.
        self.error.code = FilletErrorType::NoRoom as i32;
        self.error.comment = comment.into();
        self.error.no_room = Some(reason);
        self.error.no_room_without_site = true;
        Err(failure())
    }

    /// Complete tangent adjustment, repeated vertex geometry and boundary edges per corner.
    ///
    /// # Errors
    /// Actual corner failures with native error metadata, or missing dependencies.
    pub fn calculate_corner_edges(
        &mut self,
        k: &mut Kernel,
        access: &mut impl CornerEdgeAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::corner_edges");
        if !access.edges_reach_rail_ends(k)? {
            return self.record_no_room(NoRoomReason::RailLeavesFace, END_TAKES_THE_OPEN_TURN);
        }
        // (#38477) a pass that failed before its rollover may have left some behind
        self.awaiting_rollover.clear();
        let mut index = 0;
        while let Some(corner) = self.corners.get(index).copied() {
            k.check_cancelled(OP)?;
            if let Err(stage) = caught(access.edges_adjust_tangent(k, corner, self))? {
                return self.corner_vertex_failure(
                    access,
                    corner,
                    "Fillet Corner Error: Topology Adjustment Failure",
                    stage,
                );
            }
            if let Err(stage) = caught_but_refusal(access.vertices_calculate(k, corner, self))? {
                return self.corner_vertex_failure(
                    access,
                    corner,
                    "Fillet Corner Error: Vertex Computation Failure",
                    stage,
                );
            }
            let noted_before = self.error.code;
            if let Err(stage) = caught(access.edges_calculate(k, corner, self))? {
                return self.corner_edges_failure(access, corner, noted_before, stage);
            }
            index += 1;
        }
        Ok(())
    }

    /// The failure of a corner's edges for `cause`, `noted_before` the error noted before they
    /// were computed.
    fn corner_edges_failure(
        &mut self,
        access: &impl CornerVertexAccess<O>,
        corner: O,
        noted_before: i32,
        cause: SolidError,
    ) -> Result<()> {
        // SolidCraft change (the fork's, 41a39ec): a corner that noted why it refused,
        // or one refused as one the blends cannot pass (SM_FILERR_NO_ROOM, noted by
        // the corner), keeps that reason
        if self.error.code != noted_before || self.error.code == FilletErrorType::NoRoom as i32 {
            return Err(failure_after(cause));
        }
        // (not upstream) noted as the other corner steps are, and failing as the step it
        // is ([`BlendFailure::CornerEdgesNotComputed`]), so a caller tells it by its kind
        let view = access.vertices_error_info(corner, self)?;
        self.note_corner_failure(view, "Fillet Corner Error: Corner Edge Computation Failure");
        Err(keeping_cause(
            SolidError::blend(OP, BlendFailure::CornerEdgesNotComputed),
            cause,
        ))
    }

    /// Trim every solver's rails after all corner boundary geometry is complete.
    ///
    /// # Errors
    /// Native trim failure metadata or genuine missing dependencies.
    pub fn trim_solver_rails(
        &mut self,
        k: &mut Kernel,
        access: &mut impl RailTrimAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::trim_rails");
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            k.check_cancelled(OP)?;
            if let Err(stage) = caught(access.rails_trim(k, solver, self))? {
                return self.record_solver_failure(
                    access.geometry_edge(solver)?,
                    7,
                    "Fillet Surface Computation Failure: Unable to Trim Rail Curve",
                    stage,
                );
            }
            // Not upstream (solidcore-native, #15767): a rail rolled over a smooth far edge of
            // its face before the trace, which the ball's sections only proposed, is accepted
            // once proved on the face beyond as trimmed; otherwise the blend is refused
            if !access.rails_rolled_on_their_faces(k, solver, self)? {
                return self.record_no_room(
                    NoRoomReason::RailLeavesFace,
                    "Fillet Error: a rail rolled over a smooth edge of its face, the whole length, is not proved to lie on the face beyond",
                );
            }
            index += 1;
        }
        Ok(())
    }

    /// `GetPreviewFilletSurfaces` after its `CreateFilletCorners` (which the caller runs,
    /// as [`Self::do_fillet`]'s): every corner's topology and vertex geometry (without
    /// `CreateFilletBrep`'s smooth sequences and constant-radius choice), the corner
    /// topology adjustments, every solver's untrimmed geometry and the trim of its rails.
    /// The preview surfaces are then those of each retained solver's fillet geometries in
    /// order (`GetFilletGeoms`), which the caller reads.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` without a target; the stage failures of
    /// [`Self::create_fillet_brep`], with the same error info; `SM_ERR` without solvers.
    pub fn preview_fillet_geometry<A>(&mut self, k: &mut Kernel, access: &mut A) -> Result<()>
    where
        A: CornerAdjustmentAccess<O> + RailTrimAccess<O>,
    {
        // NER: upstream returns SM_ERR_NULL_POINTER, not invalid input.
        self.target.ok_or_else(no_target)?;
        // Process corners by calculating the vertices first.
        let mut index = 0;
        while let Some(corner) = self.corners.get(index).copied() {
            k.check_cancelled(OP)?;
            if let Err(stage) = caught(access.vertices_make_topology(k, corner, self))? {
                // SolidCraft change (the fork's, smlib#124, fdff996, 61547af, WR-697): a corner
                // refused as one the blends cannot pass (SM_FILERR_NO_ROOM, noted by the
                // corner) keeps that reason
                if self.error.code == FilletErrorType::NoRoom as i32 {
                    return Err(failure_after(stage));
                }
                return self.corner_vertex_failure(
                    access,
                    corner,
                    "Fillet Corner Error: Unable to Make Topology",
                    stage,
                );
            }
            if let Err(stage) = caught_but_refusal(access.vertices_calculate(k, corner, self))? {
                return self.corner_vertex_failure(
                    access,
                    corner,
                    "Fillet Corner Error: Unable to Compute Geometry",
                    stage,
                );
            }
            index += 1;
        }
        self.adjust_corner_topology(k, access)?;
        self.calculate_solver_geometry(k, access)?;
        // bTrimRails: always
        self.trim_solver_rails(k, access)?;
        if self.solvers.is_empty() {
            // solvers are only added (by setting up edges), so none were set up
            return Err(Failure::new(OP, BlendFailure::NoEdgesGiven)
                .with_status(SM_ERR)
                .into_error());
        }
        Ok(())
    }

    /// Classify all retained solver rails, then repair adjusted corners in order.
    /// Disabled classification performs no solver or corner operations.
    ///
    /// # Errors
    /// Genuine missing capabilities propagate; ordinary operation failures retain
    /// the native solver/corner failure metadata and every completed mutation.
    pub fn classify_solver_rails(
        &mut self,
        k: &mut Kernel,
        access: &mut impl RailClassificationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::classify_rails");
        self.classify_solver_rails_with_adjusted(k, access)
            .map(|_| ())
    }

    /// Run the same classification stage and return its actual ordered adjusted corners.
    /// The returned IDs name retained corners; their repairs have already completed.
    ///
    /// # Errors
    /// The same failures and retained mutation prefixes as [`Self::classify_solver_rails`].
    pub fn classify_solver_rails_with_adjusted(
        &mut self,
        k: &mut Kernel,
        access: &mut impl RailClassificationAccess<O>,
    ) -> Result<Vec<O>> {
        let mut adjusted = Vec::new();
        // the fork's (WR-631): not in a cliff overflow, which rolls over no tangent edge
        // (refused before) and whose rails run on past the cliffs, on their faces'
        // continuations
        if self.options.classification && !self.cliff_overflow {
            let mut index = 0;
            while let Some(solver) = self.solvers.get(index).copied() {
                k.check_cancelled(OP)?;
                if let Err(stage) = caught(access.rails_classify(k, solver, &mut adjusted, self))? {
                    self.record_solver_failure(
                        access.geometry_edge(solver)?,
                        7,
                        "Fillet Solver Error: Unable to Process Rollover",
                        stage,
                    )?;
                }
                index += 1;
            }
            // (#38477) the corners that waited have no edges yet, whether or not the rollover
            // adjusted them. All stay listed while the edges are computed: an adjusted corner
            // does not say that its waiting end was solved
            let waited: Vec<O> = self.awaiting_rollover.iter().map(|w| w.0).collect();
            for &corner in &waited {
                if !adjusted.contains(&corner) {
                    adjusted.push(corner);
                }
            }
            for corner in adjusted.iter().copied() {
                ignored(access.rails_reinitialize_corner(k, corner, self))?;
                let noted_before = self.error.code;
                self.rollover_adjusting = true;
                let edges = caught(access.edges_calculate(k, corner, self));
                self.rollover_adjusting = false;
                if let Err(stage) = edges? {
                    // an End refused as passing over its end face keeps that reason and
                    // its fit (noted by the corner's edges)
                    if self.error.no_room_reason() == Some(NoRoomReason::EndPassesOverEndFace) {
                        return Err(failure_after(stage));
                    }
                    if waited.contains(&corner) {
                        self.corner_edges_failure(access, corner, noted_before, stage)?;
                    } else {
                        self.corner_vertex_failure(
                            access,
                            corner,
                            "Fillet Corner Error: Edge Computation Failure After Rollover Adjustment",
                            stage,
                        )?;
                    }
                }
            }
            self.awaiting_rollover.clear();
        }
        Ok(adjusted)
    }

    /// Allocate the intermediate B-rep and build every corner and solver face in native order.
    /// Classification and stitching are separate executive stages.
    ///
    /// # Errors
    /// Native operation failures with retained metadata, or genuine missing capabilities.
    pub fn build_fillet_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl FaceConstructionAccess<O>,
    ) -> Result<O> {
        crate::profile::profile_scope!(k, "blend::executive::build_faces");
        let target = self.target.ok_or_else(no_target)?;
        // not upstream (#23835): a rail is split where another blend's rail meets it, so the
        // faces are made with the vertex the face between two touching rails passes twice
        let solvers = self.solvers.clone();
        if let Err(stage) = caught(access.faces_split_touching_rails(k, &solvers))? {
            self.error.code = FilletErrorType::EdgeProblem as i32;
            self.error.comment =
                "Fillet Error: unable to split rails where two blends touch on a face".into();
            return Err(failure_after(stage));
        }
        let fillet = access.faces_new_brep(k)?;
        self.fillet = Some(fillet);
        let tolerance = access.faces_tolerance(k, target)?;
        ignored(access.faces_set_tolerance(k, fillet, tolerance))?;
        access.faces_enable_editing(fillet)?;
        let mut index = 0;
        while let Some(corner) = self.corners.get(index).copied() {
            k.check_cancelled(OP)?;
            if let Err(stage) = caught(access.faces_corner_geometry(k, corner, self))? {
                self.corner_vertex_failure(
                    access,
                    corner,
                    "Fillet Corner Error: Corner Geometry Computation Failure",
                    stage,
                )?;
            }
            index += 1;
        }
        let target_tol = access.faces_tolerance(k, target)?;
        let gap_cap = access.faces_bevel_gap_tolerance_cap(k, &self.corners)?;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            k.check_cancelled(OP)?;
            let mut tolerance = access.faces_solver_tolerance(solver)?;
            if let Some(cap) = gap_cap {
                tolerance = tolerance.min(cap.max(target_tol));
            }
            if access.faces_tolerance(k, fillet)? < tolerance
                && access.faces_tolerance(k, fillet)? < tolerance
            {
                // SM_USE_OLDTOL: repeated comparison and full SetTolerance defaults.
                // SmBrep.h:700 implicitly constructs SmZoneTol3d at this call.
                let tolerance = zone_tol3d(k, tolerance);
                ignored(access.faces_set_tolerance(k, fillet, tolerance))?;
            }
            let mut geom_index = 0;
            while let Some(geom) = access.faces_solver_geom(solver, geom_index)? {
                if let Err(stage) = caught(access.faces_make_face(k, geom, fillet, self))? {
                    // an End refused as passing over its end face keeps that reason and
                    // its fit (noted by the face's blend's corner)
                    if self.error.no_room_reason() == Some(NoRoomReason::EndPassesOverEndFace) {
                        return Err(failure_after(stage));
                    }
                    self.record_solver_failure(
                        access.geometry_edge(solver)?,
                        2,
                        "Fillet Surface Computation Failure: Fillet Face Creation Error",
                        stage,
                    )?;
                }
                geom_index += 1;
            }
            index += 1;
        }
        access.faces_bound_open_ends(k, self)?;
        Ok(fillet)
    }

    /// Attach the actual executive edge attribute, then stitch the intermediate body.
    /// Counts and gaps are returned only after a successful stitch.
    ///
    /// # Errors
    /// Native stitching failure with its original executive error mutation, or a genuine
    /// missing dependency. Attribute and topology mutations preceding failure remain.
    pub fn stitch_fillet_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl FaceStitchAccess<O>,
        fillet: O,
    ) -> Result<StitchAttempt> {
        crate::profile::profile_scope!(k, "blend::executive::stitch");
        for edge in access.stitch_edges(fillet)? {
            ignored(access.stitch_attribute(edge, self.edge_attribute))?;
        }
        let tolerance = access.faces_tolerance(k, fillet)?;
        // Opt-in, not upstream (`fixes.fillet_patch_keeps_fillet_edges`, WR-546, #1377;
        // tangency-labs/smlib@1072d1b): where a corner's patch meets a fillet, the
        // fillet's edge is kept (`SmFilletPatchStitchCallback`).
        let mut attempt = if k.fixes.fillet_patch_keeps_fillet_edges {
            access.stitch_body_keeping_fillet_edges(k, fillet, tolerance, &self.corners)?
        } else {
            access.stitch_body(k, fillet, tolerance)?
        };
        if let Some(error) = attempt.status.take() {
            if error.is_unported_or_cancelled() {
                return Err(error);
            }
            self.error.code = 7; // SM_FILERR_BAD_MERGE
            self.error.comment =
                "Fillet Stitching Failure: Error Stitching Fillets Together".into();
            return Err(failure_after(error));
        }
        Ok(attempt)
    }

    /// `NoteOpenFit(bFound, dLimit, lKind, rSolver)` (the fork's, 49f393d): a refusal's
    /// open bound `limit` noted as the largest size that builds, less the fit margin (for
    /// a factor on two offsets, the margin over the larger), where it is the least so far.
    ///
    /// # Errors
    /// Those of [`BrepCreationAccess::creation_solver_fit`]; `SM_ERR_NULL_POINTER` for a
    /// scale without both offset surfaces.
    pub fn note_open_fit(
        &mut self,
        access: &impl BrepCreationAccess<O>,
        found: bool,
        limit: f64,
        kind: FitKind,
        solver: O,
    ) -> Result<()> {
        if !found {
            return Ok(());
        }
        let Some((fit_size, edge)) = Self::open_fit(access, limit, kind, solver)? else {
            return Ok(());
        };
        if self.fit_radius < 0.0 || fit_size < self.fit_radius {
            self.note_fit_radius(fit_size, Some(edge), kind);
            self.fit_open_limit = limit;
        }
        Ok(())
    }

    /// What [`Self::note_open_fit`] notes for `solver`'s open bound `limit` of `kind`: the
    /// bound less the fit margin (for a factor on two offsets, the margin over the larger),
    /// with the blended edge it is noted for; `None` where it notes nothing. Refusals that
    /// choose between bounds of several blends, or of several kinds, compare these, so the
    /// site they name is the one whose size is noted.
    ///
    /// # Errors
    /// Those of [`BrepCreationAccess::creation_solver_fit`]; `SM_ERR_NULL_POINTER` for a
    /// scale without both offset surfaces.
    pub fn open_fit(
        access: &impl BrepCreationAccess<O>,
        limit: f64,
        kind: FitKind,
        solver: O,
    ) -> Result<Option<(f64, O)>> {
        let Some(fit) = access.creation_solver_fit(solver)? else {
            return Ok(None);
        };
        let mut per_unit = 1.0;
        if kind == FitKind::Scale {
            let [d0, d1] = fit.offsets.ok_or_else(|| {
                Failure::new(
                    OP,
                    BlendFailure::Defect {
                        why: "a loaded solver's fit has no offsets: loading a solver checks \
                                  both its rail surfaces, and its fit carries their offsets",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })?;
            per_unit = smos_max(d0.abs(), d1.abs());
            if per_unit.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                return Ok(None);
            }
        }
        Ok(Some((
            smos_max(0.0, limit - fit.fit_margin / per_unit),
            fit.edge,
        )))
    }

    /// Not the fork's (WR-707, #2299): after
    /// `BandCutsThePart`, a convex blend whose section between its rails leaves the part and
    /// comes back into it through an inner face would break through a wall into the hollow
    /// behind; the one whose largest size that does not is least is refused with
    /// [`FilletErrorType::NoRoom`]
    /// ([`NoRoomReason::BreaksThrough`]), noting that size less the fit margin (the bound
    /// is open: at it the section touches an edge of the part).
    fn refuse_blends_breaking_through(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::refuse_blends_breaking_through");
        let mut worst: Option<(SolverCut<O>, O)> = None;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            if let Some(cut) = access.creation_band_breaks_through(k, solver)? {
                if worst.is_none_or(|(w, _)| cut.radius < w.radius) {
                    worst = Some((cut, solver));
                }
            }
            index += 1;
        }
        let Some((cut, solver)) = worst else {
            return Ok(());
        };
        let g = |x: f64| c_general(x, 0, 7);
        self.error.code = FilletErrorType::NoRoom as i32;
        self.error.comment = if cut.chamfer {
            format!(
                "Fillet Error: the chamfer would break through the part's boundary between its sides along the edge: a chamfer set back less than {} stays inside the part",
                g(cut.setback)
            )
        } else {
            format!(
                "Fillet Error: the round would break through the part's boundary between its rails along the edge: a radius below {} stays inside the part",
                g(cut.radius)
            )
        };
        self.error.no_room = Some(NoRoomReason::BreaksThrough);
        self.error.no_room_without_site = true;
        if cut.edge.is_some() {
            if let Some(fit) = access.creation_solver_fit(solver)? {
                let size = if cut.radius > 0.0 {
                    smos_max(0.0, cut.radius - fit.fit_margin)
                } else {
                    0.0
                };
                self.note_fit_radius(size, cut.edge, FitKind::Radius);
            }
        }
        Err(failure())
    }

    /// `NoteFitOnFace(pFace)` (the fork's, 49f393d): for a refusal where a rail leaves
    /// `face`, each solver's largest size at which its rails stay on that face
    /// (`LargestSizeOnItsFaces`), noted as the refusal's fit where least
    /// ([`FilletExecutive::note_open_fit`]).
    ///
    /// # Errors
    /// Those of the sizing.
    pub fn note_fit_on_face(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        face: O,
    ) -> Result<()> {
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            let size = access.creation_largest_size_on_its_faces(k, solver, Some(face))?;
            let (limit, kind) = size.map_or((0.0, FitKind::Radius), |f| (f.size, f.kind));
            self.note_open_fit(access, size.is_some(), limit, kind, solver)?;
        }
        Ok(())
    }

    /// The fork's `CreateFilletBrep` block after `sm_ExtendTraceToItsRails` (410dfe1 to
    /// a34b5e8, sized in a3d6d81 and 49f393d): every solver's ball judged by
    /// `BallIsRegular`; the one whose radius that works is least, when one fails, is
    /// refused with [`FilletErrorType::NoRoom`] and the largest size that builds.
    fn refuse_irregular_balls(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::refuse_irregular_balls");
        let mut worst = BallStation {
            check: BallCheck::Regular,
            ..BallStation::default()
        };
        let mut worst_solver: Option<(O, bool)> = None;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            if access.creation_is_tight_corner_bridge(solver)? {
                index += 1;
                continue;
            }
            let (mut first, const_radius) = access.creation_ball_is_regular(k, solver)?;
            // (#16768) a collapsed offset whose ball zone is open at an end of the edge is the
            // collapsed-offset refusal's (#2401, `refuse_collapsed_offsets`), which names the
            // size that builds: left to it; one whose zone closes at both ends onto a single
            // fixed point ball (`#2403`) is built as that corner ball
            if matches!(
                first.check,
                BallCheck::Collapsed | BallCheck::CollapsedUnjudged
            ) && (access
                .creation_ball_zone_open(k, solver, None, true)?
                .is_some()
                || access.creation_ball_zone_closed_point(k, solver)?)
            {
                first.check = BallCheck::Regular;
            }
            // (#12030) the section judged NotEnclosed may lie off its station's plane, so its
            // `works` bounds nothing; a face as wide as the ball along part of the edge only
            // (#2652) names its least radius toward the ball there, which caps it. The ball is
            // refused already: (solidcraft #23594) the edge's points judge the zone, as they
            // name the size, since the reading at the contacts only lifts a refusal
            if first.check == BallCheck::NotEnclosed
                && first.ball
                && !first.law
                && first.works > 0.0
            {
                match access.creation_ball_zone_open(k, solver, None, false) {
                    Ok(Some(zone)) if zone.partial && zone.radius < first.works => {
                        first.works = zone.radius;
                    }
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Ok(_) | Err(_) => {}
                }
            }
            if first.check != BallCheck::Regular
                && (worst.check == BallCheck::Regular || first.works < worst.works)
            {
                worst = first;
                worst_solver = Some((solver, const_radius));
            }
            index += 1;
        }
        if worst.check == BallCheck::Regular {
            return Ok(());
        }
        // (not the fork's, SolidCraft #40882) The ball is refused at its own radius, so a
        // radius at or past that one bounds nothing: the judge's section may lie anywhere.
        // A size dropped here leaves the fit unknown: 0 would note that none builds.
        let fit_unknown = worst.ball && !worst.law && worst.works >= worst.radius;
        if worst.ball && !worst.law {
            if fit_unknown {
                worst.works = 0.0;
            }
            if worst.fits >= worst.radius {
                worst.fits = BIG_DOUBLE;
            }
        }
        let g = |x: f64| c_general(x, 0, 7);
        let works = if worst.works > 0.0 {
            format!(": a radius below {} fits", g(worst.works))
        } else if worst.check == BallCheck::NotEnclosed
            && worst.fits > 0.0
            && worst.fits < BIG_DOUBLE
        {
            format!(
                ": the geometry limits the radius to {}; a smaller size may still fail",
                g(worst.fits)
            )
        } else {
            ": no smaller regular ball was found there".to_string()
        };
        let (why, reason) = if !worst.ball {
            (
                format!(
                    "Fillet Error: a face curves tighter than the blend's offset of {} along it, which folds there: an offset below {} fits",
                    g(worst.radius),
                    g(worst.works)
                ),
                NoRoomReason::OffsetFolds,
            )
        } else if worst.law && worst.check == BallCheck::Regressive {
            (
                format!(
                    "Fillet Error: the round's balls fold over one another where its radius is {}: the radius changes faster there than a rolling ball can follow",
                    g(worst.works)
                ),
                NoRoomReason::BallsFold,
            )
        } else if worst.law {
            (
                format!(
                    "Fillet Error: a face curves tighter than the round's ball where its radius reaches {}: the ball does not fit the face past there",
                    g(worst.works)
                ),
                NoRoomReason::BallDoesNotFit,
            )
        } else if worst.check == BallCheck::Collapsed {
            (
                format!(
                    "Fillet Error: the rolling ball of radius {} is as wide as a face it rolls on (a cylinder, sphere, torus or round of that radius), so the offset its centre rolls on collapses, and no section of the ball is found at any station along the edge",
                    g(worst.radius)
                ),
                NoRoomReason::OffsetCollapses,
            )
        } else if worst.check == BallCheck::CollapsedUnjudged {
            (
                format!(
                    "Fillet Error: the rolling ball of radius {} is as wide as a face it rolls on (a cylinder, sphere, torus or round of that radius), so the offset its centre rolls on collapses; sections of the ball were found along the edge but none could be judged",
                    g(worst.radius)
                ),
                NoRoomReason::OffsetCollapses,
            )
        } else if worst.check == BallCheck::NotEnclosed {
            (
                format!(
                    "Fillet Error: a face curves tighter than the rolling ball of radius {}, which does not fit it{works}",
                    g(worst.radius)
                ),
                NoRoomReason::BallDoesNotFit,
            )
        } else {
            (
                format!(
                    "Fillet Error: the rolling ball of radius {} folds over itself along the edge (its touch circles move back){works}",
                    g(worst.radius)
                ),
                NoRoomReason::BallsFold,
            )
        };
        self.error.code = FilletErrorType::NoRoom as i32;
        self.error.comment = why;
        self.error.no_room = Some(reason);
        self.error.no_room_without_site = true;
        // the largest radius that builds, for a constant ball: where h(r) reaches 0 (closed),
        // or where f_tt first reaches 0 (open: less the fit margin); none where no radius is
        // regular there
        if let Some((solver, const_radius)) = worst_solver {
            if worst.ball && !worst.law && !fit_unknown {
                if let Some(fit) = access.creation_solver_fit(solver)? {
                    // where h(r) reaches 0 the face's offset collapses: closed, unless the
                    // ball's zone at that radius is open at an end of the edge (#2401), which
                    // refuses that radius too (read at the edge's points, as the cap above)
                    let open = if worst.check == BallCheck::NotEnclosed
                        && (worst.works <= 0.0
                            || access
                                .creation_ball_zone_open(k, solver, Some(worst.works), false)?
                                .is_none())
                    {
                        0.0
                    } else {
                        fit.fit_margin
                    };
                    let size = if worst.works > 0.0 {
                        smos_max(0.0, worst.works - open)
                    } else {
                        0.0
                    };
                    self.note_fit_radius(size, Some(fit.edge), FitKind::Radius);
                    // Keep the exact geometric bound separately: validating the estimated
                    // size may refuse it without invalidating the ball's support limit.
                    if worst.check == BallCheck::NotEnclosed
                        && worst.fits > 0.0
                        && worst.fits < BIG_DOUBLE
                    {
                        self.fit_open_limit = if worst.works > 0.0 {
                            worst.works
                        } else {
                            worst.fits
                        };
                    }
                }
            } else if !worst.ball
                && !worst.law
                && const_radius
                && worst.radius > 0.0
                && worst.works > 0.0
                && worst.works < BIG_DOUBLE
            {
                // two unequal constant offsets: the factor on both (open, less the margin)
                self.note_open_fit(
                    access,
                    true,
                    worst.works / worst.radius,
                    FitKind::Scale,
                    solver,
                )?;
            }
        }
        // Not the fork's (#16156): at the radius named, the refused solver's ball may have
        // every position on its edge's faces past an end of the edge, which
        // `refuse_balls_past_an_end` refuses at that radius: the refusal names the radius at
        // which it first has a section between the ends where that is smaller and not refused
        // too; where it has no such size, none is named, since the irregular ball's own is
        // refused past the end (`note_past_end_fit`: no size is named that a refusal would
        // refuse). The refusal stands whatever this finds: an ordinary failure judging it
        // leaves the irregular ball's size named (port defects and cancellation propagate).
        if let Some((solver, _)) = worst_solver {
            if self.fit_radius > 0.0 && self.fit_kind == FitKind::Radius {
                let named = self.fit_radius;
                let past = crate::error::native_failure(access.creation_ball_past_an_end(
                    k,
                    solver,
                    Some(named),
                ))?
                .flatten();
                if let Some(past) = past {
                    let noted = past.radius < named
                        && crate::error::native_failure(self.note_past_end_fit(
                            k,
                            access,
                            solver,
                            past.radius,
                        ))?
                        .unwrap_or(false);
                    if noted {
                        self.error.comment = format!(
                            "{}; but at that radius every position of the rolling ball on the edge's faces lies past an end of the edge (at ({}, {}, {})): a radius below {} has a section between the edge's ends",
                            self.error.comment,
                            g(past.at.x),
                            g(past.at.y),
                            g(past.at.z),
                            g(past.radius)
                        );
                    } else {
                        // the irregular ball's size is refused past the end, and no smaller
                        // size is known that is not
                        self.note_fit_radius(-1.0, None, FitKind::Radius);
                        self.error.comment = format!(
                            "{}; but at that radius every position of the rolling ball on the edge's faces lies past an end of the edge (at ({}, {}, {})), and no size is known that has a section between the edge's ends",
                            self.error.comment,
                            g(past.at.x),
                            g(past.at.y),
                            g(past.at.z)
                        );
                    }
                }
            }
        }
        // An End's rail that runs past its side edge's far end is a second cause, which
        // the corner would refuse once built (SmBlendCorner::RefuseEndPastSideEdge): the
        // refusal names the smaller of the two radii (the fork's 41a39ec).
        if self.fit_radius > 0.0 && self.fit_kind == FitKind::Radius {
            let corners = self.corners.clone();
            for corner in corners {
                if let Some((fit, edge)) =
                    access.creation_end_fit_past_side_edges(k, corner, self)?
                {
                    if fit < self.fit_radius {
                        self.error.note_error(
                            FilletErrorType::NoRoom,
                            Some(
                                &crate::blend::blend_corner::end::describe_end_past_side_edge(fit),
                            ),
                        );
                        self.note_fit_radius(fit, Some(edge), FitKind::Radius);
                    }
                }
            }
        }
        Err(failure())
    }

    /// Not the fork's (#2546, WR-739):
    /// before the corners look for the rails' ends, a constant ball's round or chamfer
    /// whose rail would have its ends within the part's resolution of each other, without
    /// closing to a point, is refused with [`FilletErrorType::NoRoom`]
    /// ([`NoRoomReason::RailBelowResolution`]), naming the largest size whose rails the
    /// part resolves (open) and the size at which the rail closes to a point
    /// ([`crate::blend::fillet_exact::rail_below_resolution`]). A rail on the far side of
    /// the axis is refused whatever its length ([`NoRoomReason::RailPastAxis`]), naming the
    /// size at which it closes to a point, on the edge's side. The least fit of the refused
    /// solvers is named.
    fn refuse_rails_below_resolution(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::refuse_rails_below_resolution");
        // a refusal already held stays held: the creation can run again on the solvers
        // already fitted finer, where their rails are no longer within resolution, and
        // only the filleting takes it (`FilletSession::filleting_split_and_logged`)
        let Some((rail, solver)) = self.least_rail_below_resolution(k, access)? else {
            return Ok(());
        };
        let edge = access.creation_solver_fit(solver)?.map(|fit| fit.edge);
        // (#29989) a rail on the edge's side within the solvers' resolution, which their
        // approximation tolerance sets coarser than the part's own: the blend is fitted at
        // the part's tolerance and its rails judged again there. Where none is refused then,
        // the refusal is held back while the blend is built; the filleting keeps that result
        // only if it passes the level-2 check, and otherwise refuses as here.
        if !rail.past_axis
            && access.creation_fit_at_part_tolerance()?
            && self.least_rail_below_resolution(k, access)?.is_none()
        {
            self.rail_retry = Some(RailRetry {
                rail,
                edge,
                error: self.error.clone(),
                fit_setback: self.fit_setback,
            });
            return Ok(());
        }
        self.refuse_rail_below_resolution(rail, edge)
    }

    /// The least fit of the rails the solvers refuse as below their resolution, or past
    /// their arc's axis ([`BrepCreationAccess::creation_rail_below_resolution`]), with its
    /// solver; a tight corner's bridge is not judged.
    fn least_rail_below_resolution(
        &self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<Option<(crate::blend::fillet_exact::RailBelowResolution, O)>> {
        let mut worst: Option<(crate::blend::fillet_exact::RailBelowResolution, O)> = None;
        for &solver in &self.solvers {
            if access.creation_is_tight_corner_bridge(solver)? {
                continue;
            }
            if let Some(rail) = access.creation_rail_below_resolution(k, solver)? {
                if worst.is_none_or(|(w, _)| rail.fit < w.fit) {
                    worst = Some((rail, solver));
                }
            }
        }
        Ok(worst)
    }

    /// Not the fork's (#29989): puts back the refusal [`Self::rail_retry`] held, with the
    /// error record as it found it, as [`Self::refuse_rails_below_resolution`] would have
    /// made it then.
    ///
    /// # Errors
    /// The refusal.
    pub(crate) fn refuse_held_rail(&mut self, held: RailRetry<O>) -> Result<()> {
        self.error = held.error;
        self.fit_setback = held.fit_setback;
        self.refuse_rail_below_resolution(held.rail, held.edge)
    }

    /// The refusal of `rail`, of the solver blending `edge`: past its arc's axis
    /// ([`NoRoomReason::RailPastAxis`]) or below the part's resolution
    /// ([`NoRoomReason::RailBelowResolution`]), noting its fit.
    ///
    /// # Errors
    /// The refusal.
    fn refuse_rail_below_resolution(
        &mut self,
        rail: crate::blend::fillet_exact::RailBelowResolution,
        edge: Option<O>,
    ) -> Result<()> {
        let g = |x: f64| c_general(x, 0, 7);
        self.note_fit_radius(rail.fit, edge, FitKind::Radius);
        if rail.past_axis {
            return self.record_no_room(
                NoRoomReason::RailPastAxis,
                &format!(
                    "Fillet Error: a rail of the blend would lie on the far side of its arc's axis, its section through the axis: the blend is wider than the face it rolls on allows. A size of at most {} keeps the rail on the edge's side, closing it to a point at that size",
                    g(rail.point_size)
                ),
            );
        }
        self.record_no_room(
            NoRoomReason::RailBelowResolution,
            &format!(
                "Fillet Error: a rail of the blend would be an arc whose ends are {} apart, within the part's resolution {}: they would be one vertex. The part resolves the rail below {}, and at exactly {} it closes to a point",
                g(rail.chord),
                g(rail.resolution),
                g(rail.fit),
                g(rail.point_size)
            ),
        )
    }

    /// Not the fork's (#2401): after the ball's regularity, a constant ball whose offset of
    /// a face collapses (the face as wide as the ball) has its centre fixed, and builds only
    /// as the zone it sweeps, which must end in a section of the ball at each end of the
    /// edge. Where it does not (the middle edge of an arc's tangent chain rounded at its
    /// round's radius), the blend is refused with [`FilletErrorType::NoRoom`]
    /// ([`NoRoomReason::OffsetCollapses`]), naming that face's radius less the fit margin:
    /// open, as below it the offset is a surface again and the ball rolls. Where it does (a
    /// tray's seam, a cornered block's rim) it is built as before.
    fn refuse_collapsed_offsets(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::refuse_collapsed_offsets");
        // the least of the radii named (solidcore #2652: the smallest size that fits)
        let mut least: Option<(crate::blend::fillet_exact::CollapsedOffset, O)> = None;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if access.creation_is_tight_corner_bridge(solver)? {
                continue;
            }
            if let Some(open) = access.creation_ball_zone_open(k, solver, None, true)? {
                if least.is_none_or(|(l, _)| open.radius < l.radius) {
                    least = Some((open, solver));
                }
            }
        }
        if let Some((open, solver)) = least {
            let g = |x: f64| c_general(x, 0, 7);
            // (#14846) just below the face's radius the ball rolls, but its round may still have
            // no section between the edge's ends: then the size that builds is the one at which
            // it first has one
            let past = if open.partial {
                None
            } else {
                access
                    .creation_ball_past_an_end(k, solver, Some(open.radius))?
                    .filter(|p| p.radius < open.radius)
            };
            let radius = past.map_or(open.radius, |p| p.radius);
            self.error.code = FilletErrorType::NoRoom as i32;
            self.error.comment = if open.partial {
                format!(
                    "Fillet Error: the rolling ball is as wide as a face it rolls on along part of the edge only (the face's radius across the edge reaches {}): a radius below {} rolls",
                    g(radius),
                    g(radius)
                )
            } else if past.is_some() {
                format!(
                    "Fillet Error: the rolling ball is as wide as a face it rolls on (radius {}): its centre does not move along the edge, and at an end of the edge it has no section, so no round ends there; below that radius every ball on the edge's faces still lies past an end of the edge down to radius {}: a radius below {} has a section between the edge's ends",
                    g(open.radius),
                    g(radius),
                    g(radius)
                )
            } else {
                format!(
                    "Fillet Error: the rolling ball is as wide as a face it rolls on (radius {}): its centre does not move along the edge, and at an end of the edge it has no section, so no round ends there: a radius below {} rolls",
                    g(radius),
                    g(radius)
                )
            };
            self.error.no_room = Some(NoRoomReason::OffsetCollapses);
            self.error.no_room_without_site = true;
            if let Some(p) = past {
                self.note_past_end_fit(k, access, solver, p.radius)?;
            } else {
                self.note_open_fit(access, true, radius, FitKind::Radius, solver)?;
            }
            return Err(failure());
        }
        Ok(())
    }

    /// Not the fork's (#16156): notes the size the past-an-end refusal names for `solver`,
    /// `radius` less the fit margin (open: at `radius` the far ball's section is the end's),
    /// where it is the least noted so far and that refusal does not refuse it too
    /// ([`ball_past_an_end`](crate::blend::fillet_exact::ball_past_an_end) judged at that
    /// size). Otherwise nothing is noted, so no size is named that the refusal itself would
    /// refuse. Returns whether it was noted.
    ///
    /// # Errors
    /// Those of the fit lookup and the judging.
    fn note_past_end_fit(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        solver: O,
        radius: f64,
    ) -> Result<bool> {
        let Some(fit) = access.creation_solver_fit(solver)? else {
            return Ok(false);
        };
        let size = smos_max(0.0, radius - fit.fit_margin);
        if !crate::geom::certified::above(size, 0.0)
            || (self.fit_radius >= 0.0 && size >= self.fit_radius)
        {
            return Ok(false);
        }
        if access
            .creation_ball_past_an_end(k, solver, Some(size))?
            .is_some()
        {
            return Ok(false);
        }
        self.note_fit_radius(size, Some(fit.edge), FitKind::Radius);
        Ok(true)
    }

    /// Not the fork's (#14846): after the collapsed offsets, a constant ball every one of whose
    /// positions on the edge's two faces lies past the plane through an end of the edge square
    /// to it ([`ball_past_an_end`](crate::blend::fillet_exact::ball_past_an_end)): the round
    /// has no section between the edge's ends, its rail leaving the face it rolls on before
    /// either end. Refused with [`FilletErrorType::NoRoom`] ([`NoRoomReason::EndRollsIntoSmoothEnd`]),
    /// naming the radius at which the round first has a section there less the fit margin
    /// (open: at it the section is the end's), the least of the solvers'.
    fn refuse_balls_past_an_end(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::refuse_balls_past_an_end");
        let mut least: Option<(crate::blend::fillet_exact::PastAnEnd, O)> = None;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if access.creation_is_tight_corner_bridge(solver)? {
                continue;
            }
            if let Some(past) = access.creation_ball_past_an_end(k, solver, None)? {
                if least.is_none_or(|(l, _)| past.radius < l.radius) {
                    least = Some((past, solver));
                }
            }
        }
        if let Some((past, solver)) = least {
            let g = |x: f64| c_general(x, 0, 7);
            self.error.code = FilletErrorType::NoRoom as i32;
            self.error.comment = format!(
                "Fillet Error: every position of the rolling ball on the edge's faces lies past an end of the edge (its rail leaves the face it rolls on before either end, at ({}, {}, {})): a radius below {} has a section between the edge's ends",
                g(past.at.x),
                g(past.at.y),
                g(past.at.z),
                g(past.radius)
            );
            self.error.no_room = Some(NoRoomReason::EndRollsIntoSmoothEnd);
            self.error.no_room_without_site = true;
            self.note_past_end_fit(k, access, solver, past.radius)?;
            return Err(failure());
        }
        Ok(())
    }

    /// Not the fork's (T-4583): a round of several whose rail rolled over a smooth far edge of
    /// its face onto a face that no face at an open end of its edge meets
    /// ([`BrepCreationAccess::creation_rolled_end_unbuilt`]) has no face to end on there: the
    /// faces that cut its end off do not reach its rolled rail, which would have to roll back
    /// onto the face it rolled off past the end (not built yet; before, the corner there failed
    /// to find its end curve, status 1001). The least of their limits is refused with
    /// [`FilletErrorType::NoRoom`] ([`NoRoomReason::RailLeavesFace`]), naming that radius less
    /// the fit margin (open: at it the rail reaches the smooth edge).
    ///
    /// # Errors
    /// The refusal; those of reading the solvers and their fits.
    fn refuse_rolled_ends_unbuilt(
        &mut self,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        let mut least: Option<(f64, O)> = None;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if let Some(limit) = access.creation_rolled_end_unbuilt(solver)? {
                if least.is_none_or(|(l, _)| limit < l) {
                    least = Some((limit, solver));
                }
            }
        }
        let Some((limit, solver)) = least else {
            return Ok(());
        };
        let g = |x: f64| c_general(x, 0, 7);
        self.note_open_fit(access, true, limit, FitKind::Radius, solver)?;
        let edge = access.geometry_edge(solver)?;
        let refused = self.record_no_room(
            NoRoomReason::RailLeavesFace,
            &format!(
                "Fillet Error: a rail of the round rolls over a smooth edge of its face onto a face that no face at an end of the round meets, so the round has no face to end on there: a radius below {} keeps the rail on its face",
                g(limit)
            ),
        );
        self.error.edge = Some(edge);
        refused
    }

    /// The fork's `CreateFilletBrep` block after the ball's regularity (862971f, e568e45,
    /// aac4288): a convex blend that would take all of the part between its rails
    /// somewhere along its edge would cut the part into pieces; the one whose size that
    /// keeps it whole is least is refused with [`FilletErrorType::NoRoom`], noting that
    /// size less the fit margin (the bound is open: at it the part is joined at a line or
    /// a point).
    fn refuse_blends_cutting_the_part(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::refuse_blends_cutting_the_part");
        let mut worst: Option<SolverCut<O>> = None;
        let mut worst_solver: Option<O> = None;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            if let Some(cut) = access.creation_band_cuts_the_part(k, solver)? {
                if worst.is_none_or(|w| cut.radius < w.radius) {
                    worst = Some(cut);
                    worst_solver = Some(solver);
                }
            }
            index += 1;
        }
        let (Some(cut), Some(solver)) = (worst, worst_solver) else {
            return Ok(());
        };
        let g = |x: f64| c_general(x, 0, 7);
        self.error.code = FilletErrorType::NoRoom as i32;
        self.error.comment = if cut.chamfer {
            format!(
                "Fillet Error: the chamfer would take all of the part between its sides along the edge and cut it into pieces: a chamfer set back less than {} keeps it whole",
                g(cut.setback)
            )
        } else {
            format!(
                "Fillet Error: the round would take all of the part between its rails along the edge and cut it into pieces: a radius below {} keeps it whole",
                g(cut.radius)
            )
        };
        self.error.no_room = Some(NoRoomReason::CutsThePart);
        self.error.no_room_without_site = true;
        // the largest radius that keeps it whole: the bound is open (at it the part is joined at a
        // line or a point), so less the fit margin (FitMargin)
        if cut.edge.is_some() {
            if let Some(fit) = access.creation_solver_fit(solver)? {
                let size = if cut.radius > 0.0 {
                    smos_max(0.0, cut.radius - fit.fit_margin)
                } else {
                    0.0
                };
                self.note_fit_radius(size, cut.edge, FitKind::Radius);
            }
        }
        Err(failure())
    }

    /// Construct and stitch the fillet shell, preserving every stage after each
    /// missing dependency call. `error_out` is assigned only on success.
    pub fn create_fillet_brep(
        &mut self,
        k: &mut Kernel,
        access: &mut impl BrepCreationAccess<O>,
        error_out: Option<&mut ErrorInfo<O>>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::create_fillet_brep");
        // (solidcraft#41907) what is noted of a blend's ends is of the one built last
        super::session::note_ends_elsewhere(false);
        // NER: upstream returns SM_ERR_NULL_POINTER, not invalid input.
        self.target.ok_or_else(no_target)?;
        ignored(access.creation_smooth(k, self))?;

        // Opt-in, not upstream (`fixes.fillet_trace_reaches_rails`, WR-609/WR-610; the
        // fork's tangency-labs/smlib@a9277fd and @6e77631): each solver's base surfaces
        // reach as far as its rails can lie from the edge before the corners look for
        // where the rails meet the side edges, which search those surfaces' extended
        // domains as the trace does.
        if k.fixes.fillet_trace_reaches_rails {
            let mut index = 0;
            while let Some(solver) = self.solvers.get(index).copied() {
                access.creation_extend_trace_to_its_rails(k, solver)?;
                index += 1;
            }
        }

        // Not upstream (T-4583): a round of several whose rail rolls over onto a face that no
        // face at an open end of its edge meets, which has no face to end on there, refused
        // naming the largest radius that rolls no rail.
        self.refuse_rolled_ends_unbuilt(access)?;
        // Not upstream (WR-696; the fork's tangency-labs/smlib#79, 410dfe1 to a34b5e8 and
        // a3d6d81, which replaced its `BallFitsItsFaces`): the rolling ball's local regularity
        // along each blend's edge, refused naming the radius that works.
        self.refuse_irregular_balls(k, access)?;
        // not the fork's (#2401): a ball as wide as a face, whose zone has no section at an
        // end of its edge
        self.refuse_collapsed_offsets(k, access)?;
        // not the fork's (#14846): a ball whose every position on the edge's faces lies past
        // an end of its edge
        self.refuse_balls_past_an_end(k, access)?;
        // the fork's 862971f, e568e45 and aac4288: a convex blend that would cut the part
        // into pieces, refused naming the largest size that keeps it whole
        self.refuse_blends_cutting_the_part(k, access)?;
        // not the fork's (WR-707, #2299): a convex blend whose section would break through a
        // wall into the hollow behind, refused naming the largest size that does not (a
        // hollow that a concave round of the same blend fills is no break-through)
        self.refuse_blends_breaking_through(k, access)?;
        // not the fork's (#2401): a polygon face its blends take whole, refused before the
        // trace that its rails of no length would fail
        self.refuse_polygons_taken_whole(k, access)?;

        // Not the fork's (#2546, WR-739): a rail whose ends would be one vertex, or that
        // lies past its arc's axis
        self.refuse_rails_below_resolution(k, access)?;

        let mut has_tight_corner = false;
        for &solver in &self.solvers {
            if access.creation_is_tight_corner_bridge(solver)? {
                has_tight_corner = true;
                break;
            }
        }
        let build_result: Result<()> = (|| {
            if let Err(failed) = self.create_corner_vertices(k, access) {
                return self.refuse_corner_past_its_fit(k, access, failed);
            }
            self.adjust_corner_topology(k, access)?;
            if let Err(failed) = self.calculate_solver_geometry(k, access) {
                return self.refuse_unseeded_round_past_its_faces(k, access, failed);
            }
            self.refuse_blends_larger_than_faces(k, access)?;
            self.refuse_face_consuming_blends(k, access)?;
            self.refuse_overlapping_bands(k, access)?;
            self.ease_set_back_sections(k, access)?;
            if let Err(failed) = self.calculate_corner_edges(k, access) {
                return self.refuse_corner_past_its_fit(k, access, failed);
            }
            self.refuse_end_short_of_its_face(k, access)?;
            if let Err(failed) = self.trim_solver_rails(k, access) {
                return self.refuse_corner_past_its_face(k, access, failed);
            }
            if let Err(failed) = self.classify_solver_rails(k, access) {
                return match self.refuse_rollover_past_its_fit(k, access, failed) {
                    Err(failed) => self.refuse_end_run_not_built(k, access, failed),
                    refused => refused,
                };
            }
            let fillet = match self.build_fillet_faces(k, access) {
                Ok(fillet) => fillet,
                Err(failed) => return self.refuse_end_run_not_built(k, access, failed),
            };
            self.stitch_fillet_faces(k, access, fillet)?;
            Ok(())
        })();
        if let Err(err) = build_result {
            super::session::note_ends_elsewhere(false);
            if has_tight_corner
                && !err.is_unported_or_cancelled()
                && self.error.code != FilletErrorType::NoRoom as i32
                && self.error.code != FilletErrorType::OverflowFirst as i32
            {
                // If a matched tight-corner fails to build, disarm its bridges and fall back
                // to the rolling-ball irregularity refusal (today's `NoRoom` / `BallDoesNotFit`).
                let saved = self.error.clone();
                self.error = ErrorInfo::default();
                access.creation_clear_tight_corner_bridges();
                self.refuse_irregular_balls(k, access)?;
                self.error = saved;
            }
            return self.refuse_merged_ends_overflow_not_built(k, access, err);
        }
        if let Some(output) = error_out {
            output.assign(&self.error);
        }
        Ok(())
    }

    /// Shrink the surface-owner face of the first geometry in each actual solver.
    /// Ordinary native errors are ignored; genuine missing dependencies propagate.
    ///
    /// # Errors
    /// Actual object-resolution errors or genuine missing shrink context.
    pub fn shrink_fillet_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl FaceShrinkAccess<O>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::executive::shrink_faces");
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            if let Some(geom) = access.faces_solver_geom(solver, 0)? {
                if let Some(face) = access.shrink_geometry_face(geom)? {
                    ignored(access.shrink_actual_face(k, face))?;
                }
            }
            index += 1;
        }
        Ok(())
    }

    /// Build the fillet B-rep and merge it using the selected strategy. The context
    /// Boolean flag and target editing flag are restored on every return.
    pub fn do_filleting(
        &mut self,
        k: &mut Kernel,
        access: &mut impl ExecutiveAccess<O>,
        mut error_out: Option<&mut ErrorInfo<O>>,
    ) -> Result<()> {
        let doing_boolean = k.context.doing_boolean();
        k.context.set_doing_boolean(true);
        self.intersector.doing_fillets = true;
        let result = (|| {
            if let Err(stage) =
                caught(self.create_fillet_brep(k, access, error_out.as_deref_mut()))?
            {
                return Err(failure_after(stage));
            }
            let fillet = self
                .fillet
                .ok_or_else(|| invalid("missing constructed fillet B-rep"))?;
            if access.faces(fillet)?.is_empty() {
                return Err(failure());
            }
            self.shrink_fillet_faces(k, access)?;
            // the fork's (WR-631): a cliff overflow is subtracted, on the live session only
            if self.cliff_overflow {
                return Err(SolidError::unported(
                    "SmFilletExecutive::SubtractRemovalRegion (fork)",
                    "blend.fillet_executive_p3",
                ));
            }
            let target = self.target.ok_or_else(|| invalid("missing target B-rep"))?;
            let editing = access.editing_enabled(target)?;
            access.set_editing_enabled(target, true)?;
            let result = self.merge_fillet(k, access, target, fillet, error_out);
            let restore = access.set_editing_enabled(target, editing);
            result.and(restore)
        })();
        k.context.set_doing_boolean(doing_boolean);
        result
    }

    /// Insert solver geometries, then corners, in the native retained-list order.
    /// The caller establishes the actual intersector bodies and edge map first.
    /// # Errors
    /// The first geometry/corner insertion error, retaining all earlier mutations.
    pub fn insert_intersection_topology(
        &mut self,
        k: &mut Kernel,
        access: &mut impl TopologyInsertionAccess<O>,
    ) -> Result<()> {
        if self.options.topology_insertion {
            let mut index = 0;
            while let Some(solver) = self.solvers.get(index).copied() {
                k.check_cancelled(OP)?;
                // GetFilletGeoms copies the array before its inner loop.
                for geom in access.insertion_solver_geoms(solver)? {
                    k.check_cancelled(OP)?;
                    access.insertion_geom_topology(k, geom, self)?;
                }
                index += 1;
            }
            let mut index = 0;
            while let Some(corner) = self.corners.get(index).copied() {
                k.check_cancelled(OP)?;
                access.insertion_corner_topology(k, corner, self)?;
                index += 1;
            }
        }
        Ok(())
    }

    fn merge_fillet(
        &mut self,
        k: &mut Kernel,
        access: &mut impl ExecutiveAccess<O>,
        target: O,
        fillet: O,
        error_out: Option<&mut ErrorInfo<O>>,
    ) -> Result<()> {
        self.intersector.set_primary_brep(Some(target));
        self.intersector.set_other_brep(Some(fillet));
        if self.options.piecewise_merge {
            access.piecewise_merge(k, self)?;
            if let Some(output) = error_out {
                output.assign(&self.error);
            }
            return Ok(());
        }
        access.set_fillet_brep_edge_map(k, self)?;
        self.insert_intersection_topology(k, access)?;
        // Upstream cbi_MAP_TOPO_EDGES=0: do not collect mapped intersections.
        if self.options.global_merge {
            self.intersector
                .set_this_approx_tol_3d(access.tolerance(k, target, true)?);
            access.intersect_insert_relate(k, &mut self.intersector)?;
        }
        if self.options.trimming {
            let mut mates = Vec::new();
            for vertex in access.vertices(target)? {
                if let Some(other) = self.intersector.other_mate(Some(vertex)) {
                    mates.push((other, vertex)); // fillet mark first, target second
                }
            }
            for edge in access.edges(target)? {
                if let Some(other) = self.intersector.other_mate(Some(edge)) {
                    mates.push((edge, other)); // original first for edges (C++:3311)
                }
            }
            access.with_marks(k, target, fillet, &mates, |access, k, marks| {
                self.trim_and_merge(k, access, target, fillet, marks)
            })?;
        }
        // The final spine-edge scan only emits SM_DBG_WARN and cannot change state
        // or status in this release build, so there is no geometry dependency here.
        if let Some(output) = error_out {
            output.assign(&self.error);
        }
        Ok(())
    }

    /// Select faces in native solver and geometry order under the caller's live mark scope.
    ///
    /// # Errors
    /// The first geometry failure; previously accumulated faces and marks remain.
    pub fn select_original_surfaces<F>(
        &mut self,
        k: &mut Kernel,
        access: &mut impl OriginalSurfaceTrimAccess<O, F>,
        kept: &mut Vec<F>,
        deleted: &mut Vec<F>,
    ) -> Result<()> {
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            for geom in access.original_trim_geometries(solver)? {
                access.original_trim_geometry(k, geom, kept, deleted, self)?;
            }
            index += 1;
        }
        Ok(())
    }

    /// Append unkept fillet faces and delete the combined qualified list.
    /// The caller keeps its original mark scope alive across this operation.
    ///
    /// # Errors
    /// The original face traversal or deletion error; list and topology prefixes remain.
    pub fn delete_original_surface_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl OriginalSurfaceDeletionAccess<O>,
        fillet: O,
        kept: &[O],
        deleted: &mut Vec<O>,
    ) -> Result<()> {
        for face in access.original_managed_faces(fillet)? {
            if !kept.contains(&face) && !deleted.contains(&face) {
                deleted.push(face);
            }
        }
        access.original_delete_faces(k, &mut self.intersector, deleted)
    }

    /// Tag eligible surviving `OnEdge` edges, then merge the intermediate body.
    ///
    /// `attributes` owns every allocated marker even if attachment or merge fails.
    /// The caller retains them through subsequent stitching and orientation, then
    /// releases them on every exit. This component does not delete either body.
    ///
    /// # Errors
    /// Returns traversal, allocation, genuine missing-capability, or merge errors;
    /// already appended attributes and partial body edits remain available.
    pub fn tag_and_merge_fillet_faces(
        &mut self,
        k: &mut Kernel,
        access: &mut impl FilletTagMergeAccess<O>,
        target: O,
        fillet: O,
        attributes: &mut Vec<O>,
    ) -> Result<()> {
        let edges = access.tag_merge_edges(fillet)?;
        for edge in self.topo_edges.iter().flatten().copied() {
            let view = access.tag_merge_edge(edge)?;
            if !view.on_edge || !view.has_curve {
                continue;
            }
            if let Some(edge) = view.brep_edge.filter(|edge| edges.contains(edge)) {
                let attribute = access.tag_merge_attribute(k)?;
                attributes.push(attribute);
                ignored(access.tag_merge_attach(edge, attribute))?;
            }
        }
        // Upstream cbi_MAP_TOPO_EDGES=0: no attributes on extra mated edges.
        access.tag_merge_bodies(k, target, fillet)
    }

    /// The tail of `DoFilleting` after `MergeBrep` (`SmFilletExecutive.cpp` 3532-3644):
    /// clear the intersector's fillet references, delete the fillet B-rep, stitch
    /// up to five times (doubling the tolerance), remap the surviving tagged edges
    /// into `topo_edges`, `RemoveTopoEdges`, `BooleanPostProcess(TRUE)`, notify every
    /// target face `PreEdit` and orient the target. `attributes` are the temporary
    /// tags of [`Self::tag_and_merge_fillet_faces`]; the caller destroys them after
    /// this returns, on every result (upstream `SmObjsDelete`).
    ///
    /// # Errors
    /// Deletion, stitching (after the last try), removal and post-process failures;
    /// ordinary notification and orientation failures are ignored as upstream.
    pub fn finish_merged_fillet(
        &mut self,
        k: &mut Kernel,
        access: &mut impl FilletFinishAccess<O>,
        target: O,
        fillet: O,
        attributes: &[O],
    ) -> Result<()> {
        if self.intersector.other_brep() == Some(fillet) {
            self.intersector.set_other_brep(None);
        }
        if self.intersector.primary_brep() == Some(fillet) {
            self.intersector.set_primary_brep(None);
        }
        access.finish_delete_brep(k, fillet)?;
        self.fillet = None;
        let mut tolerance = access.finish_tolerance(k, target)?;
        let mut lamina = 0;
        for attempt in 0..5 {
            let mut tried = solidcore_kernel::attempts::begin("blend.stitch");
            tried.note("try", &attempt);
            let stitch =
                access.finish_do_stitching(k, target, tolerance, StitchSettings::default())?;
            match &stitch.status {
                None if stitch.lamina == 0 => tried.built(),
                None => tried.failed(&("lamina", stitch.lamina)),
                Some(error) => tried.failed(error),
            }
            lamina = stitch.lamina;
            if stitch.status.is_none() && stitch.lamina == 0 {
                break;
            }
            if let Some(error) = &stitch.status {
                if error.is_unported_or_cancelled() {
                    return Err(error.clone());
                }
                if attempt == 4 {
                    self.error.code = 7; // SM_FILERR_BAD_MERGE
                    self.error.comment =
                        "Fillet Stitching Failure: Error Stitching Fillets To Original Brep".into();
                    return Err(failure_after(error.clone()));
                }
            }
            tolerance *= 2.0;
        }
        self.intersector.set_primary_brep(Some(target));
        self.topo_edges.clear();
        for attribute in attributes {
            if let Some(user) = access.finish_attribute_users(*attribute)?.first().copied() {
                self.topo_edges.push(Some(user));
            }
        }
        // Upstream cbi_MAP_TOPO_EDGES=0: do not collect mapped intersections.
        access.finish_remove_topo_edges(k, self)?;
        access.finish_boolean_post_process(k, self, true)?;
        access.finish_pre_edit_faces(k, target)?;
        let mut maybe_not_solid = false;
        // fork 873c7c9 passes this on (SER)
        let oriented =
            access.finish_orient_trimmed_surfaces(k, target, true, &mut maybe_not_solid, false);
        match oriented {
            // (not upstream, which ignores this status for every body; WR-661) A result
            // left open by the stitch (lamina edges) is not a closed shell: walking a
            // face use's neighbours crosses its boundary edges to the other side, so the
            // "both sides gathered" check of the closed-solid orientation fires without
            // the body being non-orientable. Such a result is kept only when
            // `finish_keeps_open_result` says so (the input was open, the result's
            // boundary is the input's cut back where a fillet meets it, and no seam is
            // left unjoined), and when the open body's own orientation then succeeds: the
            // one `StitchAndOrient` runs for a body with lamina edges (outward, just
            // unifying the normals). That orientation may flip faces, so the kept body's
            // normals agree whatever the failed closed-solid pass left; it runs here for
            // every caller of this finish, `chamfer_fillet` included. The session then
            // checks the finished body at level 2 and returns this failure if it is not
            // clean. Anything else (a closed input left open, a gap the stitch left, a
            // failed unify, an invalid body) returns the orientation's failure.
            Err(e) if lamina > 0 && gathered_both_sides(&e) => {
                if !access.finish_keeps_open_result(k, target, &e)? {
                    return Err(e);
                }
                let mut unified_not_solid = false;
                match access.finish_orient_trimmed_surfaces(
                    k,
                    target,
                    true,
                    &mut unified_not_solid,
                    true,
                ) {
                    Ok(()) => {}
                    Err(unify) if unify.is_unported_or_cancelled() => return Err(unify),
                    Err(_) => return Err(e),
                }
            }
            other => other?,
        }
        Ok(())
    }

    fn trim_and_merge(
        &mut self,
        k: &mut Kernel,
        access: &mut impl ExecutiveAccess<O>,
        target: O,
        fillet: O,
        marks: &[ContextMark],
    ) -> Result<()> {
        let mut deleted = Vec::new();
        let mut kept = Vec::new();
        self.select_original_surfaces(
            k,
            &mut IndexedOriginalTrim { access, marks },
            &mut kept,
            &mut deleted,
        )?;
        self.delete_original_surface_faces(k, access, fillet, &kept, &mut deleted)?;
        let mut attributes = Vec::new();
        let result = (|| {
            self.tag_and_merge_fillet_faces(k, access, target, fillet, &mut attributes)?;
            self.finish_merged_fillet(k, access, target, fillet, &attributes)
        })();
        // SmObjsDelete lives through orientation; also clean up on errors/deferrals.
        let mut cleanup = Ok(());
        for attribute in attributes {
            let deleted = access.delete_attribute(attribute);
            if cleanup.is_ok() {
                cleanup = deleted;
            }
        }
        result.and(cleanup)
    }
}

#[cfg(test)]
#[path = "p3_tests.rs"]
mod tests;
