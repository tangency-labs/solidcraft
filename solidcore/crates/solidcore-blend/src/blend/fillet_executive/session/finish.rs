//! The live session's `DoFilleting` / `DoFillet` drivers and the post-merge tail.
//!
//! Upstream: `source/SMLib/src/SmFilletExecutive.cpp` (`DoFillet` 1568-1593,
//! `DoFilleting` 2917-3648).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletSession::do_fillet`] | `SmFilletExecutive::DoFillet` |
//! | [`FilletSession::do_filleting`] | `SmFilletExecutive::DoFilleting` (the fork's wrapper of `e418750` round `DoFilletingSteps`) |
//! | `do_filleting_steps` (private) | the fork's `SmFilletExecutive::DoFilletingSteps` (upstream's `DoFilleting` body) |
//! | `join_blended_vertex_fans` (private) | the fork's `SmFilletExecutive::JoinBlendedVertexFans` (`e418750`, WR-665) |
//! | `FinishAccess` (private) | the tail after `MergeBrep` (3532-3644) on the live bodies |
//!
//! Deviations: the stage order, flags and the tail itself are the shared generic
//! [`FilletExecutive::finish_merged_fillet`]; this file only supplies the live bodies.
//! The original-trim mark lock encloses the tail, as upstream's `sMarkLocks` scope.
//! `delete m_pFilletBrep` clears the session attributes and notification records of
//! every entity of the intermediate body before `~SmBrep`. `RemoveTopoEdges` and
//! `BooleanPostProcess` notify through the session's records and attributes, so their
//! face and edge merges carry the dying objects' attributes to the survivors
//! (`SM_NO_MERGE_IN_BREP`); afterwards the attributes of target edges they deleted are
//! cleared from the session store. `do_fillet` returns the filleting's status, as
//! upstream: whether a solid stayed one is decided on the stitched body by the three
//! public edge-list wrappers (`fillet_edges`, `fillet_edges_per_edge`,
//! `variable_radius_fillet` in `api`) and by the offset's put-back of its blends
//! (`OffsetFacesExecutive::reblend`), WR-212.
//! After the in-place merge (also on error) the geometry bound to the target's
//! edges, edge uses and faces under the session's kernel identities is rebound to the
//! target's naming, as the piecewise merge does (owners are pointers upstream;
//! tangency-labs/solidcore#423).
//! `do_filleting` ends with the fork's `SplitFilletFacesAtRadiusCorners`, which the fork
//! runs in `DoFillet` only, so a session driven step by step splits a round at its radius
//! law's corners too. Then (not upstream) the end ribs noted with a knee are cut there
//! (`end_rib_knees`).
//! A failing `CreateFilletBrep` (or one that makes no faces) that noted no error notes
//! `SM_FILERR_EDGE_PROBLEM` with what failed, and the caller's error info gets it (not
//! upstream, #11360: upstream leaves code 0 and the default comment there).
//! No public API entry point reaches `DoPiecewiseMerge` or a live-session
//! `IntersectInsertRelate` (global merge): `SetFilletParameters` resets both flags;
//! [`FilletSession::set_do_piecewise_merge`] selects the piecewise merge after it.
//! No recursion.

use super::original_trim::OriginalSurfaceDeletion;
use super::{invalid, FilletBody, FilletObject, FilletSession, SessionObjects};
use crate::blend::fillet_cliff_overflow::Refusal;
use crate::blend::fillet_corner::p1::keeping_cause;
use crate::blend::fillet_executive::p3::{
    caught, ErrorInfo, FilletExecutive, FilletFinishAccess, NoRoomReason, StitchAttempt,
    StitchSettings,
};
use crate::blend::fillet_geom::p1::FilletErrorType;
use crate::blend::law_corners::corners_after_the_trim;
use crate::error::blend::BlendFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, Behavior, TagData};
use crate::geom::object::NotifyOperation;
use crate::geom::tol::approx_tol3d;
use crate::kernel::Kernel;
use crate::surface::procedural_blend::NetScope;
use crate::topology::brep::{p1, p3};
use crate::topology::{Brep, BrepId, EdgeId, VertexId};
use std::collections::BTreeSet;

/// (#29989) the session's lists of bands that cross past their ends, meet at free ends and
/// run on along rails.
type BandLists = (Vec<EdgeId>, Vec<EdgeId>, Vec<EdgeId>);

mod separate_ends;
pub(crate) use separate_ends::OP as SEPARATE_ENDS_OP;

const OP: &str = "blend::fillet_executive::session::finish";

/// The operation, status and entity of a failure the executive turns into a
/// [`SolidError::FilletRefused`] when a size builds (WR-696): one that answers with an
/// upstream status, by its status rather than its variant, so a typed failure that replaced
/// an [`SolidError::Upstream`] is refused alike (#13790). Failures that stand for no
/// upstream status are passed on as they are.
fn refusable(error: &SolidError) -> Option<(&'static str, i32, Option<EntityRef>)> {
    error
        .upstream_status()
        .map(|code| (error.operation(), code, error.entity()))
}

/// Whether `error` is the failure a missing corner produces in the live session: a solver
/// that looks up the corner of its vertex and finds none
/// (`SessionGeometryContext::corner`, the session's
/// [`BlendFailure::FilletVertexWithoutCorner`]),
/// keeping no cause. That failure names no vertex, so which missing corner it met is not
/// checked.
pub(super) fn is_missing_corner(error: &SolidError) -> bool {
    error.cause().is_none()
        && error.operation() == "blend::fillet_executive::session"
        && matches!(
            error.blend_failure(),
            Some(BlendFailure::FilletVertexWithoutCorner)
        )
}

/// `error` with `cause`, the error of the classification that left a vertex without a
/// corner, kept as the cause of the root of its chain ([`SolidError::root_cause`]), only
/// where that root is the failure a missing corner produces ([`is_missing_corner`]; #19803).
/// Then the operation, reason, status and site of every error in the chain stay as they
/// were, but the error is no longer equal to the one given, its message gains
/// `"; caused by {cause}"` at its end, and the predicates that follow the chain
/// ([`SolidError::is_defect`], [`SolidError::is_refusal`], [`SolidError::sized`],
/// [`SolidError::is_port_failure`], [`SolidError::is_status_answer`]) read `cause` too. Any
/// other chain is returned as it is and `cause` is dropped (the error record still holds it,
/// [`ErrorInfo::unsupported_corner_cause`]).
fn rooted_in(mut error: SolidError, cause: SolidError) -> SolidError {
    if !is_missing_corner(error.root_cause()) {
        return error;
    }
    let mut slot = &mut error;
    while let SolidError::Failed(failure) = slot {
        if let Some(ref mut inner) = failure.cause {
            slot = inner;
        } else {
            failure.cause = Some(cause);
            break;
        }
    }
    error
}

/// The fillet body is not built, or has no faces: a step of the executive failed
/// ([`BlendFailure::ExecutiveStepFailed`], `FILEXEC_ERR`, `SM_ERR`). The session's error info
/// says which step and why; the step's own error, where there is one, is kept as the cause.
fn step_failed() -> SolidError {
    SolidError::blend(OP, BlendFailure::ExecutiveStepFailed)
}

/// [`step_failed`] for `stage`, the error of the step that failed: where that step, under the
/// executive's failures that only pass it on, is the computation of a corner's edges
/// ([`BlendFailure::CornerEdgesNotComputed`]), the session fails as that step, so its failure
/// keeps the step's kind ([`crate::error::ErrorKind::CornerEdgesNotComputed`]).
fn step_failed_in(stage: &SolidError) -> SolidError {
    let mut at = Some(stage);
    while let Some(e) = at {
        match e.blend_failure() {
            Some(BlendFailure::CornerEdgesNotComputed) => {
                return SolidError::blend(OP, BlendFailure::CornerEdgesNotComputed);
            }
            Some(BlendFailure::ExecutiveStepFailed) => at = e.cause(),
            _ => break,
        }
    }
    step_failed()
}

/// Ordinary statuses become `None`; deferrals propagate.
fn ignore<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_unported_or_cancelled() => Err(error),
        Err(_) => Ok(None),
    }
}

fn target_edge(object: FilletObject) -> Result<EdgeId> {
    match object {
        FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge)) => Ok(edge),
        _ => Err(invalid("object is not an actual target edge")),
    }
}

/// The topology entity of an intersector mate (an intermediate or target object).
const fn mate_entity(object: FilletObject) -> Option<EntityRef> {
    match object {
        FilletObject::Topology(_, entity) | FilletObject::IntermediateTopology(entity) => {
            Some(entity)
        }
        _ => None,
    }
}

/// (not upstream, WR-661) The target's boundary before filleting (each lamina edge's
/// curve, the interval between its vertices and its tolerance) and its faces. An open
/// result is kept only when its boundary is this one, cut back where a fillet meets it
/// ([`OpenInput::keeps_open_result`]). A closed input has no boundary, so a result the
/// fillet left open is never kept.
#[derive(Debug, Clone, Default)]
pub(crate) struct OpenInput {
    boundary: Vec<BoundaryPiece>,
    /// The target's lamina edges, sorted by id, with their vertices and their piece's
    /// index in `boundary`.
    edges: Vec<(EdgeId, InputEdge)>,
    /// The target's faces before filleting, sorted. Ids are never reused, so a face of
    /// the result that is not here was made by the fillet.
    faces: Vec<crate::topology::FaceId>,
    /// The orientation's failure, when an open result was kept in its place: the
    /// finished body must pass the level-2 check ([`OpenInput::check_kept`]).
    kept: Option<SolidError>,
}

type InputEdge = (Vec<Option<VertexId>>, usize);

/// A lamina edge's curve, the interval between its vertices and its tolerance.
type BoundaryPiece = (
    crate::curve::curve::Curve,
    crate::geom::extent1d::Extent1d,
    f64,
);

/// The lamina edges of `b` with a curve, as [`BoundaryPiece`]s, and whether every lamina
/// edge has one.
fn boundary_of(b: &Brep) -> Result<(Vec<(EdgeId, BoundaryPiece)>, bool)> {
    let mut pieces = Vec::new();
    let mut all = true;
    for edge in p1::edges(b, None)? {
        if !crate::topology::edgeuse::p1::edge_is_lamina(b, edge)? {
            continue;
        }
        let Some(curve) = crate::topology::edge::curve(b, edge)? else {
            all = false;
            continue;
        };
        pieces.push((
            edge,
            (
                curve.clone(),
                crate::topology::edge::interval(b, edge)?,
                crate::topology::edge::tolerance(b, edge)?,
            ),
        ));
    }
    Ok((pieces, all))
}

/// Whether `point` lies on one of `pieces`: its drop point on the piece's curve, over the
/// piece's interval, is within the larger of the piece's tolerance and `tolerance`. A
/// piece the point cannot be measured against (a failed drop, a NaN distance) counts as
/// `unmeasured_is_on`, so each caller can take the side that refuses.
fn on_one_of<'a>(
    k: &Kernel,
    pieces: impl IntoIterator<Item = &'a BoundaryPiece>,
    point: crate::math::Point3,
    tolerance: f64,
    unmeasured_is_on: bool,
) -> Result<bool> {
    for (curve, interval, piece_tolerance) in pieces {
        let within = piece_tolerance.max(tolerance);
        let measured = match curve.drop_point(
            k,
            interval,
            point,
            None,
            within,
            None,
            crate::geom::global_solver::SolverOperation::Minimize,
        ) {
            Ok(dropped) if dropped.success && !dropped.distance.is_nan() => {
                Some(dropped.distance <= within)
            }
            Err(error) if error.is_unported_or_cancelled() => return Err(error),
            Ok(_) | Err(_) => None,
        };
        if measured.unwrap_or(unmeasured_is_on) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `curve` over `interval` is a stretch of `piece` over `piece_interval` exactly:
/// both are B-splines with the same NURB and `interval` lies inside `piece_interval`. The
/// edge then runs along the piece by identity, which needs no bound; a long edge on a
/// tight tolerance would otherwise use up the certificate's pieces.
fn same_spline_within(
    curve: &crate::curve::curve::Curve,
    piece: &crate::curve::curve::Curve,
    interval: &crate::geom::extent1d::Extent1d,
    piece_interval: &crate::geom::extent1d::Extent1d,
) -> bool {
    use crate::curve::curve::CurveKind;
    let (CurveKind::BSpline(a), CurveKind::BSpline(b)) = (curve.kind(), piece.kind()) else {
        return false;
    };
    let (Ok(a), Ok(b)) = (a.nurb_ref(), b.nurb_ref()) else {
        return false;
    };
    a == b
        && piece_interval.contains_value(interval.min(), 0.0)
        && piece_interval.contains_value(interval.max(), 0.0)
}

/// Whether the curve `curve` over `interval` runs along one of `pieces`, certified (no
/// sampled acceptance): its two ends drop onto the piece within the larger of the
/// piece's tolerance and `tolerance`, and [`curves_stay_within`] certifies that the whole
/// stretch between them stays within that distance of the piece's curve between the two
/// drop parameters. The drops only choose which stretch of the piece is compared; the
/// acceptance is the certificate. A stretch that cannot be certified on any one piece
/// (a curve that leaves the piece between its ends, one that runs over two pieces, a
/// curve kind without a speed bound, a failed drop) does not run along `pieces`.
///
/// [`curves_stay_within`]: crate::curve::curve::p8::curves_stay_within
fn runs_along_one_of<'a>(
    k: &Kernel,
    pieces: impl IntoIterator<Item = &'a BoundaryPiece>,
    curve: &crate::curve::curve::Curve,
    interval: &crate::geom::extent1d::Extent1d,
    tolerance: f64,
) -> Result<bool> {
    let ends = [interval.min(), interval.max()];
    let points = [
        curve.evaluate_point(k, ends[0])?,
        curve.evaluate_point(k, ends[1])?,
    ];
    for (piece, piece_interval, piece_tolerance) in pieces {
        if same_spline_within(curve, piece, interval, piece_interval) {
            return Ok(true);
        }
        let within = piece_tolerance.max(tolerance);
        let mut on_piece = [0.0; 2];
        let mut dropped_both = true;
        for (at, point) in on_piece.iter_mut().zip(points) {
            match piece.drop_point(
                k,
                piece_interval,
                point,
                None,
                within,
                None,
                crate::geom::global_solver::SolverOperation::Minimize,
            ) {
                Ok(dropped) if dropped.success && dropped.distance <= within => {
                    *at = dropped.parameter;
                }
                Err(error) if error.is_unported_or_cancelled() => return Err(error),
                Ok(_) | Err(_) => dropped_both = false,
            }
        }
        if !dropped_both {
            continue;
        }
        match crate::curve::curve::p8::curves_stay_within(
            k,
            curve,
            piece,
            [ends[0], on_piece[0]],
            [ends[1], on_piece[1]],
            within,
        ) {
            Ok(true) => return Ok(true),
            Err(error) if error.is_unported_or_cancelled() => return Err(error),
            Ok(false) | Err(_) => {}
        }
    }
    Ok(false)
}

impl OpenInput {
    /// The boundary of `target` as it is now. A lamina edge with no curve cannot be
    /// matched, so nothing lies on it.
    ///
    /// # Errors
    /// Lookup failures.
    pub(crate) fn capture(target: &Brep) -> Result<Self> {
        let (pieces, _) = boundary_of(target)?;
        let mut faces = p1::faces(target, None)?;
        faces.sort_unstable();
        let mut edges = pieces
            .iter()
            .enumerate()
            .map(|(at, (edge, _))| {
                Ok((
                    *edge,
                    (crate::topology::edge::vertices(target, *edge, None)?, at),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        edges.sort_unstable_by_key(|(edge, _)| *edge);
        Ok(Self {
            boundary: pieces.into_iter().map(|(_, piece)| piece).collect(),
            edges,
            faces,
            kept: None,
        })
    }

    /// WR-661: a body kept open in place of the orientation's failure must pass the
    /// level-2 check once the filleting is done (the edges are not valid before then:
    /// the orientation runs before the last edge updates); if it does not, that failure
    /// is returned. Nothing is checked when no open result was kept.
    ///
    /// # Errors
    /// The kept failure; those of the check.
    pub(crate) fn check_kept(&mut self, k: &mut Kernel, result: &mut Brep) -> Result<()> {
        let Some(error) = self.kept.take() else {
            return Ok(());
        };
        let check = crate::topology::brep::validation::check_brep(
            k,
            result,
            crate::topology::brep::validation::CheckLevel::Level2,
        )?;
        if check.lines().is_empty() {
            Ok(())
        } else {
            Err(error)
        }
    }

    /// WR-661: whether `result`, which the stitch left open, is kept. All of these must hold:
    /// - the input was open (it had a boundary);
    /// - every end vertex of every lamina edge of `result` lies on the input's boundary
    ///   (to the result's tolerance);
    /// - a lamina edge on a face the input had runs along the input's boundary: the
    ///   whole edge stays within the tolerance of one boundary piece, certified
    ///   ([`runs_along_one_of`]). Only an edge whose faces the fillet made
    ///   (a blend's end) may leave the boundary, with both ends on it. So the result's
    ///   boundary is the input's, cut back where a fillet meets it, and a seam the stitch
    ///   left unjoined, at any distance, is refused whenever one side of it is an input
    ///   face: its edge there runs off the boundary;
    ///
    ///   A lamina edge the input already had, with the same vertices, curve and interval
    ///   and no larger tolerance, is the input's boundary and skips both tests (a closed
    ///   rim cannot be certified along a piece);
    /// - no lamina edge of `result` lies on another one (its curve's middle point is on
    ///   no other lamina edge, and one that cannot be measured counts as on): two such
    ///   edges are a seam within the tolerance that the stitch did not join;
    /// - and, checked when the filleting is done ([`Self::check_kept`]), the finished body
    ///   passes the level-2 check.
    ///
    /// Anything else is refused: a closed input left open, or an open input that gained
    /// a boundary along an input face (a gap the stitch left, a missing face).
    ///
    /// # Errors
    /// Lookup failures; unported or cancelled curve and check steps.
    pub(crate) fn keeps_open_result(&self, k: &mut Kernel, result: &mut Brep) -> Result<bool> {
        if self.boundary.is_empty() {
            return Ok(false);
        }
        let tolerance = result.tolerance();
        let (lamina, all_have_curves) = boundary_of(result)?;
        if !all_have_curves {
            return Ok(false);
        }
        for (edge, (curve, interval, edge_tolerance)) in &lamina {
            let vertices = crate::topology::edge::vertices(result, *edge, None)?;
            let unchanged = self
                .edges
                .binary_search_by_key(edge, |(input, _)| *input)
                .ok()
                .and_then(|at| self.edges.get(at))
                .and_then(|(_, (before, piece))| Some((before, self.boundary.get(*piece)?)))
                .is_some_and(
                    |(before, (before_curve, before_interval, before_tolerance))| {
                        *before == vertices
                            && before_interval == interval
                            && edge_tolerance <= before_tolerance
                            && matches!(curve.approx_eq(k, before_curve), Ok(true))
                    },
                );
            let ends = if unchanged { Vec::new() } else { vertices };
            for vertex in ends {
                let Some(vertex) = vertex else {
                    return Ok(false);
                };
                let point = crate::topology::vertex::point(result, vertex)?;
                if !on_one_of(k, &self.boundary, point, tolerance, false)? {
                    return Ok(false);
                }
            }
            let on_input_face = crate::topology::edge::faces(result, *edge, None)?
                .iter()
                .any(|face| self.faces.binary_search(face).is_ok());
            if on_input_face
                && !unchanged
                && !runs_along_one_of(k, &self.boundary, curve, interval, tolerance)?
            {
                return Ok(false);
            }
            let middle = curve.evaluate_point(k, interval.mid())?;
            let others = lamina
                .iter()
                .filter(|(other, _)| other != edge)
                .map(|(_, piece)| piece);
            if on_one_of(k, others, middle, tolerance, true)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(super) struct FinishAccess<'a, 'target>(pub(super) &'a mut SessionObjects<'target>);

impl FinishAccess<'_, '_> {
    fn require_target(brep: FilletObject) -> Result<()> {
        if brep == FilletObject::Body(FilletBody::Target) {
            Ok(())
        } else {
            Err(invalid("finish body is not the actual target"))
        }
    }

    /// `body` on the target with a notification environment over the session's records
    /// and attributes under the target's issued identities.
    fn with_target_env<T>(
        &mut self,
        k: &mut Kernel,
        body: impl FnOnce(
            &mut Kernel,
            &mut Brep,
            &mut crate::topology::edge::NotifyEnv<'_>,
        ) -> Result<T>,
    ) -> Result<T> {
        let serial = self.0.target_serial;
        let key_of = |entity| p3::topology_ref(serial, entity);
        let SessionObjects {
            target,
            notification_records,
            attributes,
            ..
        } = &mut *self.0;
        k.work_counters.add_target_record_seeding();
        p3::seed_records(notification_records, target, &key_of);
        crate::geom::context::Context::with_notification_context(k, |k, context| {
            let mut env = crate::topology::edge::NotifyEnv {
                records: notification_records,
                attributes,
                context: Some(context),
                key_of: &key_of,
            };
            body(k, target, &mut env)
        })
        .and_then(|result| result)
    }

    /// `ClearAttributes` of target edges an edit deleted.
    fn clear_deleted_edges(&mut self, before: &[EdgeId]) -> Result<()> {
        let serial = self.0.target_serial;
        for &edge in before {
            if self.0.target.edge(edge).is_err() {
                let key = p3::topology_ref(serial, EntityRef::Edge(edge)).key;
                self.0.attributes.clear_attributes(key)?;
            }
        }
        Ok(())
    }
}

impl FilletFinishAccess<FilletObject> for FinishAccess<'_, '_> {
    fn finish_delete_brep(&mut self, k: &mut Kernel, brep: FilletObject) -> Result<()> {
        if brep != FilletObject::IntermediateBrep {
            return Err(invalid("deleted body is not the actual intermediate body"));
        }
        let mut body = self
            .0
            .intermediate
            .take()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let serial = body
            .notify_serial()
            .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
        // ~SmAObject: every remaining object leaves its attributes' user lists.
        let mut entities = Vec::new();
        entities.extend(body.faces().iter().map(|(x, _)| EntityRef::Face(x)));
        entities.extend(body.loops().iter().map(|(x, _)| EntityRef::Loop(x)));
        entities.extend(body.edges().iter().map(|(x, _)| EntityRef::Edge(x)));
        entities.extend(body.edgeuses().iter().map(|(x, _)| EntityRef::Edgeuse(x)));
        entities.extend(body.vertices().iter().map(|(x, _)| EntityRef::Vertex(x)));
        entities.extend(
            body.vertexuses()
                .iter()
                .map(|(x, _)| EntityRef::Vertexuse(x)),
        );
        for entity in entities {
            let key = p3::topology_ref(serial, entity).key;
            self.0.attributes.clear_attributes(key)?;
            self.0.notification_records.remove(&key);
        }
        crate::topology::brep::p4::destroy(k, &mut body)
    }
    fn finish_tolerance(&self, _k: &Kernel, brep: FilletObject) -> Result<f64> {
        Self::require_target(brep)?;
        Ok(self.0.target.tolerance())
    }
    fn finish_do_stitching(
        &mut self,
        k: &mut Kernel,
        brep: FilletObject,
        tolerance: f64,
        settings: StitchSettings,
    ) -> Result<StitchAttempt> {
        Self::require_target(brep)?;
        let serial = self.0.target_serial;
        let key_of = |entity| p3::topology_ref(serial, entity);
        let keys = |object| match object {
            crate::topology::brep_cache::CacheObject::Brep => {
                key_of(EntityRef::Brep(BrepId::from_index(0)))
            }
            crate::topology::brep_cache::CacheObject::Other(owner) => owner,
            object => crate::topology::brep::p2::caller_cache_key(&key_of, object),
        };
        let owner_of = |_| None;
        let identity = crate::query::brep::BrepIdentity {
            brep_id: BrepId::from_index(
                u32::try_from(serial)
                    .map_err(|_| invalid("target body identity exceeds query domain"))?,
            ),
            keys: &keys,
            owner_of: &owner_of,
        };
        let SessionObjects {
            target,
            notification_records,
            attributes,
            ..
        } = &mut *self.0;
        if k.context.issued_brep_serial(target.notify_identity_slot()) != Some(serial) {
            return Err(invalid(
                "stitch body belongs to another notification context",
            ));
        }
        let result = crate::geom::context::Context::with_notification_context(k, |k, context| {
            k.work_counters.add_target_record_seeding();
            p3::seed_records(notification_records, target, &key_of);
            let mut env = crate::topology::edge::NotifyEnv {
                records: notification_records,
                attributes,
                context: Some(context),
                key_of: &key_of,
            };
            let mut edits = crate::heal::stitch::p1::BorrowedStitchEdits {
                env: &mut env,
                curve_identity: crate::topology::brep::p9::CurveIdentity::Actual(
                    &crate::topology::brep::p9::issue_curve_identity,
                ),
            };
            // SmStitch sStitch(sCallBack, dStitchTol3d): base callback, default flags.
            let mut callback = crate::heal::stitch::p1::DefaultStitchCallback::new();
            let mut stitch = crate::heal::stitch::p1::Stitch::new(
                &mut callback,
                tolerance,
                settings.do_region_nesting,
                settings.validate_result,
            );
            stitch.query_identity = Some(identity);
            stitch.edits = Some(&mut edits);
            stitch.ignore_problems = settings.ignore_problems;
            stitch.fast_edge_compare = settings.fast_edge_compare;
            stitch.squeeze_small_edges = settings.squeeze_small_edges;
            stitch.split_edges_with_vertices = settings.split_edges_with_vertices;
            stitch.making_manifold_solid = settings.making_manifold_solid;
            stitch.remove_laminar_slivers = settings.remove_laminar_slivers;
            stitch.do_stitching(
                k,
                target,
                None,
                None,
                crate::heal::stitch::p2::MinGapRequest::default(),
            )
        })?;
        match result {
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
    }
    fn finish_attribute_users(&self, attribute: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Attribute(handle) = attribute else {
            return Err(invalid("merge tag is not an actual attribute"));
        };
        let serial = self.0.target_serial;
        let edges = p1::edges(self.0.target, None)?;
        self.0
            .attributes
            .users(handle)?
            .into_iter()
            .map(|user| {
                edges
                    .iter()
                    .find(|edge| p3::topology_ref(serial, EntityRef::Edge(**edge)).key == user)
                    .map(|edge| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(*edge)))
                    .ok_or_else(|| invalid("merge tag user is not an actual target edge"))
            })
            .collect()
    }
    fn finish_remove_topo_edges(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let edges = executive
            .topo_edges
            .iter()
            .map(|edge| edge.map(target_edge).transpose())
            .collect::<Result<Vec<_>>>()?;
        let before = p1::edges(self.0.target, None)?;
        // As the cleanup below: the merges notify through the session's store.
        let result = self.with_target_env(k, |k, target, env| {
            crate::blend::fillet_executive::p1::remove_topo_edges_with_notifications(
                k,
                target,
                &edges,
                Some(env),
            )
        });
        let cleared = self.clear_deleted_edges(&before);
        result.and(cleared)
    }
    fn finish_boolean_post_process(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<FilletObject>,
        check_all_edges: bool,
    ) -> Result<()> {
        let mut relations = crate::boolean::merge::p1::CleanupRelations::default();
        for edge in executive.intersection_edges.iter().flatten() {
            relations.edges.push(target_edge(*edge)?);
        }
        for vertex in executive.intersection_vertices.iter().flatten() {
            let FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(vertex)) = *vertex
            else {
                return Err(invalid(
                    "intersection vertex is not an actual target vertex",
                ));
            };
            relations.vertices.push(vertex);
        }
        // `m_vTI.GetOtherMate` of the target's edges and vertices (the FALSE edge and
        // vertex filters and `GetCommonVertices`): only whether a mate exists is read, so
        // each mate is recorded under its own operand-local id.
        for edge in p1::edges(self.0.target, None)? {
            let key = FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge));
            if let Some(EntityRef::Edge(other)) = executive
                .intersector
                .other_mate(Some(key))
                .and_then(mate_entity)
            {
                relations.mates.edges.record(edge, other)?;
            }
        }
        for vertex in p1::vertices(self.0.target, None)? {
            let key = FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(vertex));
            if let Some(EntityRef::Vertex(other)) = executive
                .intersector
                .other_mate(Some(key))
                .and_then(mate_entity)
            {
                relations.mates.vertices.record(vertex, other)?;
            }
        }
        if let Some(edges) = &self.0.cleanup_kept {
            // An input edge is kept by its id while it is still the whole input edge, with
            // the ends it had. A split one is not: which of its pieces keeps the id follows
            // the edge's direction, so a part and its mirror image would keep different
            // pieces (#15768). Its pieces stay where they lie between two input faces.
            let live: BTreeSet<EdgeId> = p1::edges(self.0.target, None)?.into_iter().collect();
            for (&edge, ends) in edges {
                if live.contains(&edge)
                    && crate::topology::edge::vertices(self.0.target, edge, None)? == *ends
                {
                    relations.kept_edges.insert(edge);
                }
            }
            // #17169: a face is the target's while it carries the target's face mark, so
            // a face the trim left of a split input face is one whichever piece kept the
            // id (by its id alone, a round and its mirror image kept different faces).
            for face in p1::faces(self.0.target, None)? {
                let key = p3::topology_ref(self.0.target_serial, EntityRef::Face(face)).key;
                if self
                    .0
                    .attributes
                    .find_attribute(key, ids::FILLET_TARGET_FACE)
                    .is_some()
                {
                    relations.kept_faces.insert(face);
                }
            }
        }
        let before = p1::edges(self.0.target, None)?;
        let vertices_before = std::mem::take(&mut self.0.vertices_before);
        let past_a_foot = self.0.corners.iter().any(|c| !c.foot_ends.is_empty());
        // The cleanup's face and edge merges notify through the session's store, so the
        // survivors keep the attributes of the objects merged into them.
        let result = self.with_target_env(k, |k, target, env| {
            crate::boolean::merge::p1::boolean_post_process_with_notifications(
                k,
                target,
                &relations,
                check_all_edges,
                Some(&mut *env),
            )?;
            // As the boolean's merge places its own after its cleanup (#3090): a vertex the
            // fillet made on a target edge stands on that edge's curve, which may lie up to the
            // edge's tolerance off one of its faces, past the B-rep's intersection tolerance that
            // every vertex/face gap must stay under. The fillet's vertices (those the target did
            // not have) go to the corner their faces define, under the boolean's guards.
            let vertices: Vec<_> = p1::vertices(target, None)?
                .into_iter()
                .filter(|v| !vertices_before.contains(v))
                .collect();
            crate::boolean::merge::p1::place_vertices_on_face_corners(k, target, &vertices, env)?;
            // (#33644) and, once they stand where they stay, they and the vertices their edges
            // lead to cover their own distances from their edges' ends and their faces: an edge
            // joined there was measured where its own curve ends
            let mut joined: BTreeSet<VertexId> = BTreeSet::new();
            for &v in &vertices {
                joined.insert(v);
                for e in crate::topology::vertex::edges(target, v, None)? {
                    joined.extend(crate::topology::edge::other_vertex(target, e, Some(v))?);
                }
            }
            // (#36057) but only at an end past a foot round, and where the round is refused
            // without: grown, a corner moves the edges of the rounds and shells made after it
            let grow = past_a_foot || k.trace_ends_closed();
            for v in joined {
                if crate::topology::vertex::cover_ends_and_faces(k, target, v, grow)? && !grow {
                    k.note_left_short();
                }
            }
            Ok(())
        });
        let cleared = self.clear_deleted_edges(&before);
        result.and(cleared)
    }
    fn finish_faces(&self, brep: FilletObject) -> Result<Vec<FilletObject>> {
        Self::require_target(brep)?;
        Ok(p1::faces(self.0.target, None)?
            .into_iter()
            .map(|face| FilletObject::Topology(FilletBody::Target, EntityRef::Face(face)))
            .collect())
    }
    fn finish_notify_face(
        &mut self,
        k: &mut Kernel,
        face: FilletObject,
        operation: NotifyOperation,
        data1: Option<FilletObject>,
        data2: Option<FilletObject>,
        data3: Option<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Face(id)) = face else {
            return Err(invalid("notified object is not an actual target face"));
        };
        let serial = self.0.target_serial;
        let key_of = |entity| p3::topology_ref(serial, entity);
        let data =
            |object: Option<FilletObject>| -> Result<Option<crate::geom::object::ObjectRef>> {
                match object {
                    None => Ok(None),
                    Some(FilletObject::Topology(FilletBody::Target, entity)) => {
                        Ok(Some(key_of(entity)))
                    }
                    Some(_) => Err(invalid("notification datum is not actual target topology")),
                }
            };
        let data = [data(data1)?, data(data2)?, data(data3)?];
        let SessionObjects {
            target,
            notification_records,
            attributes,
            ..
        } = &mut *self.0;
        k.work_counters.add_target_record_seeding();
        p3::seed_records(notification_records, target, &key_of);
        crate::geom::context::Context::with_notification_context(k, |_, context| {
            let mut env = crate::topology::edge::NotifyEnv {
                records: notification_records,
                attributes,
                context: Some(context),
                key_of: &key_of,
            };
            crate::topology::face::p3::notify(target, id, &mut env, None, operation, data)
        })?
    }
    /// (not upstream) The records are seeded once for all the faces, not once a face as
    /// [`Self::finish_notify_face`] does: a `PreEdit` notification makes and removes no
    /// entity, so the records are the same, but each seeding walks the whole target, and
    /// a walk a face made a large part's fillet spend most of its time here. Each face
    /// still gets its own notification context, as before.
    fn finish_pre_edit_faces(&mut self, k: &mut Kernel, brep: FilletObject) -> Result<()> {
        Self::require_target(brep)?;
        let serial = self.0.target_serial;
        let key_of = |entity| p3::topology_ref(serial, entity);
        let SessionObjects {
            target,
            notification_records,
            attributes,
            ..
        } = &mut *self.0;
        let faces = p1::faces(target, None)?;
        k.work_counters.add_target_record_seeding();
        p3::seed_records(notification_records, target, &key_of);
        for id in faces {
            let this = key_of(EntityRef::Face(id));
            // SmTypes.h:659: SM_NO_GET_BREP(face) expands to a null object.
            ignore(
                crate::geom::context::Context::with_notification_context(k, |_, context| {
                    let mut env = crate::topology::edge::NotifyEnv {
                        records: &mut *notification_records,
                        attributes: &mut *attributes,
                        context: Some(context),
                        key_of: &key_of,
                    };
                    crate::topology::face::p3::notify(
                        target,
                        id,
                        &mut env,
                        None,
                        NotifyOperation::PreEdit,
                        [Some(this), None, None],
                    )
                })
                .and_then(|notified| notified),
            )?;
        }
        Ok(())
    }
    fn finish_orient_trimmed_surfaces(
        &mut self,
        k: &mut Kernel,
        brep: FilletObject,
        outward: bool,
        maybe_not_solid: &mut bool,
        just_unify: bool,
    ) -> Result<()> {
        Self::require_target(brep)?;
        let serial = self.0.target_serial;
        let key_of = |entity| p3::topology_ref(serial, entity);
        let SessionObjects {
            target,
            notification_records,
            attributes,
            ..
        } = &mut *self.0;
        k.work_counters.add_target_record_seeding();
        p3::seed_records(notification_records, target, &key_of);
        let oriented =
            crate::geom::context::Context::with_notification_context(k, |k, context| {
                let mut env = crate::topology::edge::NotifyEnv {
                    records: notification_records,
                    attributes,
                    context: Some(context),
                    key_of: &key_of,
                };
                let mut marks = crate::topology::topology_traverser::Marks::default();
                p3::orient_trimmed_surfaces(
                    k, target, &mut env, &mut marks, outward, just_unify, None,
                )
            })??;
        *maybe_not_solid = oriented.maybe_not_closed_solid;
        Ok(())
    }
    fn finish_keeps_open_result(
        &mut self,
        k: &mut Kernel,
        brep: FilletObject,
        error: &SolidError,
    ) -> Result<bool> {
        Self::require_target(brep)?;
        let SessionObjects {
            target, open_input, ..
        } = &mut *self.0;
        let keeps = open_input.keeps_open_result(k, target)?;
        if keeps {
            open_input.kept = Some(error.clone());
        }
        Ok(keeps)
    }
}

impl FilletSession<'_> {
    /// `DoFillet`: refuse uninitialized parameters, create the corners, then
    /// [`Self::do_filleting`], as the generic [`FilletExecutive::do_fillet`].
    /// A complete constant-section blend can classify the independent Ends
    /// first and build their groups with these same stages.
    ///
    /// # Errors
    /// The first stage error, with the executive's error info recorded as upstream.
    /// Not upstream (WR-513, #1469): a missing-corner note written by this call's corner
    /// stage is kept in [`FilletSession::error_info`] across the later failure, unless
    /// that failure is a no-room refusal; the returned error is still the later stage's
    /// own status. Where that note's vertex has no corner because its classification failed
    /// ([`ErrorInfo::unsupported_corner_cause`]) and the later failure's root is a solver
    /// finding a vertex's corner missing, that root keeps the classification's error as its
    /// cause ([`rooted_in`], #19803).
    ///
    /// Not upstream (#2510): the fillet is built to the target's approximation tolerance
    /// (`SmTol::GetApproxTol3d`, its solvers' and its merge's), so a face it rolls on that
    /// is a blend by its definition evaluates as its certified net wherever the net's
    /// bound is within that tolerance ([`NetScope::within`]); a step that asks for more
    /// (a station of a definition) takes S. [`Self::do_filleting`], called on its own after
    /// [`Self::create_corners`] as solidcore-ops does, opens the same scope.
    pub fn do_fillet(&mut self, k: &mut Kernel) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::do_fillet");
        if self.finish_separate_ends(k)? {
            return Ok(());
        }
        let tolerance = self.net_tolerance(k);
        NetScope::within_mut(k, tolerance, |k| self.do_fillet_within(k))
    }

    /// The tolerance the fillet is built to, the target's approximation tolerance
    /// (`SmTol::GetApproxTol3d`): the [`NetScope`] [`Self::do_fillet`] and
    /// [`Self::do_filleting`] run in.
    fn net_tolerance(&self, k: &Kernel) -> f64 {
        approx_tol3d(k, 0.5 * self.objects.target.tolerance())
    }

    /// The body of [`Self::do_fillet`], in its tolerance's [`NetScope`].
    fn do_fillet_within(&mut self, k: &mut Kernel) -> Result<()> {
        if !self.executive.initialized {
            // The generic NoteError overload changes exactly these two members.
            self.executive.error.code = 1; // SM_FILERR_EXEC_UNINITIALIZED
            self.executive.error.comment = "ERROR: fillet parameters not set up.".into();
            return Err(invalid("fillet parameters not set up"));
        }
        let noted_before = self.executive.error.clone();
        self.create_corners(k, None)?;
        // The missing-corner note this call's corner stage wrote is the reason the later
        // stage fails; keep it through that later error so `error_info()` reports the
        // unsupported vertex, while the returned failure stays the later stage's own
        // status. A note left from before this call is not this call's, and a later
        // no-room refusal keeps its own record (its reason and the size that fits are
        // read from it below and by the callers).
        let missing_corner_note = (self.executive.error.code
            == FilletErrorType::CornerUnsupported as i32
            && self.executive.error != noted_before)
            .then(|| self.executive.error.clone());
        let (mut result, split_and_logged) = self.filleting_split_and_logged(k, None);
        if result.is_err()
            && self.executive.error.code != FilletErrorType::NoRoom as i32
            && self.executive.error.no_room == noted_before.no_room
        {
            if let Some(note) = missing_corner_note {
                // (not upstream, #19803) where the later failure's root is a solver finding
                // a vertex's corner missing, the error of the classification that left the
                // noted vertex without one is kept as that root's cause
                if let Some(cause) = note.unsupported_corner_cause().cloned() {
                    result = result.map_err(|error| rooted_in(error, cause));
                }
                self.executive.error = note;
            }
        }
        // Not upstream (WR-696): a refusal with a size that builds carries it on the error,
        // its status unchanged.
        if let Some((operation, code, entity)) = result.as_ref().err().and_then(refusable) {
            if let Some(fit) = self.fit_size() {
                return Err(SolidError::FilletRefused {
                    operation,
                    code,
                    entity,
                    reason: self.executive.error.no_room,
                    fit,
                });
            }
        }
        result?;
        split_and_logged
    }

    /// `DoFilleting`: build the intermediate fillet body, shrink its main faces,
    /// insert its intersection topology, then (with trimming) select and delete the
    /// original faces, tag and merge the fillet faces and run the post-merge tail
    /// under one original-trim mark scope. The Boolean flag and target editing are
    /// restored on every result.
    ///
    /// # Errors
    /// The first stage error, with all earlier mutations retained.
    ///
    /// As the fork does (WR-665, tangency-labs/smlib@e418750), the vertices the fillet
    /// parameters split by fans are joined again afterwards where the blends left more
    /// than one at a split point, whether the blends built or not
    /// (`JoinBlendedVertexFans`); the filleting's own error comes first.
    ///
    /// A round whose radius law has a corner is split there (the fork's
    /// `SplitFilletFacesAtRadiusCorners`, which its `DoFillet` runs), so a session filleted
    /// step by step, its corners set between [`Self::create_corners`] and this, builds the
    /// law's corners as [`Self::do_fillet`] does. It runs in [`Self::do_fillet`]'s
    /// [`NetScope`] too, so a session filleted step by step reads a round kept as its
    /// definition through its certified net as [`Self::do_fillet`] does.
    pub fn do_filleting(
        &mut self,
        k: &mut Kernel,
        error_out: Option<&mut ErrorInfo<FilletObject>>,
    ) -> Result<()> {
        let tolerance = self.net_tolerance(k);
        NetScope::within_mut(k, tolerance, |k| {
            let (status, split_and_logged) = self.filleting_split_and_logged(k, error_out);
            status.and(split_and_logged)
        })
    }

    /// The filleting's status, then the split at the radius law's corners and the blend
    /// face log read after it: the filleting's own error is kept apart for
    /// [`Self::do_fillet`].
    fn filleting_split_and_logged(
        &mut self,
        k: &mut Kernel,
        error_out: Option<&mut ErrorInfo<FilletObject>>,
    ) -> (Result<()>, Result<()>) {
        // (not upstream, #29989) the session's band lists as the filleting finds them: put
        // back with a held rail refusal (`FilletExecutive::rail_retry`) if it is returned
        let lists = self.band_lists();
        let status = self.do_filleting_unlogged(k, error_out);
        // The fork's SplitFilletFacesAtRadiusCorners (6eecf04): a fillet surface turns where
        // its radius has a corner; the face is split there into faces that are smooth, with
        // an edge along the turn (and rebuilt where the law dips or peaks, 7babe17).
        let split = if status.is_ok() {
            self.split_fillet_faces_at_radius_corners(k)
        } else {
            Ok(())
        };
        // (not upstream) an end rib that leaves its tangent end through a knee too sharp
        // for one edge is cut at the knee's end, exactly (`end_rib_knees`)
        let split = match (&status, split) {
            (Ok(()), Ok(())) => self.cut_end_ribs_at_knees(k),
            (_, split) => split,
        };
        // (not upstream, WR-661) an open result kept in place of the orientation's
        // failure must be valid once finished
        let status = match (status, &split) {
            (Ok(()), Ok(())) => {
                let SessionObjects {
                    target, open_input, ..
                } = &mut self.objects;
                open_input.check_kept(k, target)
            }
            (status, _) => status,
        };
        // (#33639) On a closed solid, a newly built blend or chamfer face must not graze
        // another vertex or edge of the body in its trimmed interior, which would leave a
        // non-manifold self-touching solid whose individual edges still look manifold.
        let status = match (status, &split) {
            (Ok(()), Ok(())) if self.objects.open_input.boundary.is_empty() => {
                match self.new_blend_faces() {
                    Ok(blend_faces) => {
                        check_blend_faces_no_interior_contact(k, self.objects.target, &blend_faces)
                    }
                    Err(e) => Err(e),
                }
            }
            (status, _) => status,
        };
        // (not upstream, #29989) a rail refusal the creation held back while the blend was
        // built fitted at the part's tolerance: returned as it was made, with the lists as
        // they were, unless the result built and passes the level-2 check as the caller
        // gets it (stitched and oriented, every blend evaluated as its definition); a stop
        // the caller asked for is no answer on the size, and is returned as it is
        let stopped = |r: &Result<()>| r.as_ref().is_err_and(SolidError::is_cancelled);
        let status = match self.executive.rail_retry.take() {
            Some(held) if !stopped(&status) && !stopped(&split) => {
                // the held rail's refit, its check timed: `built` where it stands
                let tried = solidcore_kernel::attempts::begin("blend.rail_refit_check");
                let valid = if status.is_ok() && split.is_ok() {
                    self.stitched_copy_is_valid(k)
                } else {
                    Ok(false)
                };
                match &valid {
                    Ok(true) => tried.built(),
                    other => tried.failed(other),
                }
                match valid {
                    Ok(true) => status,
                    Ok(false) => {
                        self.restore_band_lists(lists.clone());
                        self.executive.refuse_held_rail(held)
                    }
                    Err(stop) => Err(stop),
                }
            }
            _ => status,
        };
        // (not upstream) an End's refusal for its size, held back while its round was carried
        // on to the one facing it: returned as it was made where the blend then failed and
        // names no size that builds, so the caller still learns one
        let unsized_failure = (status.is_err() || split.is_err())
            && !stopped(&status)
            && !stopped(&split)
            && !(self.executive.error.code == FilletErrorType::NoRoom as i32
                && self.executive.fit_size().is_some_and(|fit| fit.size > 0.0));
        let status = match self.executive.held_end.take_if(|_| unsized_failure) {
            Some(held) => {
                self.restore_band_lists(lists);
                self.executive.refuse_held_end(held)
            }
            // likewise where a blend was run on all the way round to meet itself or those facing
            // it: it is too large for its edge, with no size
            None if unsized_failure && self.runs_all_round() => {
                self.restore_band_lists(lists);
                self.executive.record_no_room(
                    NoRoomReason::CornersTakeWholeEdge,
                    "Fillet Error: a blend run on past both ends of its edge, all the way round, does not build (the blend is larger than its edge allows)",
                )
            }
            None => status,
        };
        // (not upstream) the blend face log is read after the split, whose faces replace
        // the round's
        let logged = self.take_blend_faces(k, status.is_ok() && split.is_ok());
        let unmarked = self.remove_target_face_marks();
        (status, split.and(logged).and(unmarked))
    }

    /// (#29989) whether a copy of the target, stitched and oriented as the callers of the
    /// fillet do next, passes the level-2 check with every blend evaluated as its definition
    /// (the kernel's default, outside the fillet's [`NetScope`]), which the copy keeps; a copy
    /// that cannot be made or stitched does not.
    ///
    /// # Errors
    /// A stop the caller asked for ([`SolidError::is_cancelled`]).
    fn stitched_copy_is_valid(&mut self, k: &mut Kernel) -> Result<bool> {
        let checked = self
            .objects
            .target
            .clone_standing_for_self_keeping_definitions()
            .and_then(|mut copy| {
                crate::topology::brep::p5::stitch_and_orient(
                    k,
                    &mut copy,
                    &crate::topology::brep::p5::StitchAndOrientOptions::default(),
                )?;
                NetScope::within_mut(k, 0.0, |k| {
                    crate::topology::brep::validation::check_brep(
                        k,
                        &mut copy,
                        crate::topology::brep::validation::CheckLevel::Level2,
                    )
                })
            });
        match checked {
            Ok(check) => Ok(check.lines().is_empty()),
            Err(e) if e.is_cancelled() => Err(e),
            Err(_) => Ok(false),
        }
    }

    /// (#29989) the session's lists of bands that cross past their ends, meet at free ends
    /// and run on along rails, as they are now.
    fn band_lists(&self) -> BandLists {
        (
            self.objects.bands_crossing_past_ends.clone(),
            self.objects.bands_meeting_at_free_ends.clone(),
            self.objects.run_ons_along_rails.clone(),
        )
    }

    /// Whether a blend of the session was run on past both ends of its edge, all the way round
    /// (`FilletSolver::runs_all_round`).
    fn runs_all_round(&self) -> bool {
        let mut solvers = self.objects.solvers.iter().flatten();
        solvers.any(|solver| solver.base().runs_all_round)
    }

    /// Puts the session's lists of bands back as [`Self::band_lists`] read them.
    fn restore_band_lists(&mut self, (crossing, meeting, run_ons): BandLists) {
        self.objects.bands_crossing_past_ends = crossing;
        self.objects.bands_meeting_at_free_ends = meeting;
        self.objects.run_ons_along_rails = run_ons;
    }

    /// WR-459 (#17169): marks each face of the target, as filleting starts, with
    /// [`ids::FILLET_TARGET_FACE`] (`SM_AB_COPY`, so a split's pieces and a merge's
    /// survivor carry it): the clean-up after filleting leaves the faces that carry it.
    fn mark_target_faces(&mut self) -> Result<()> {
        for face in p1::faces(self.objects.target, None)? {
            let mark = Attribute::tag(ids::FILLET_TARGET_FACE, TagData::default(), Behavior::Copy);
            let handle = self.objects.attributes.insert(mark)?;
            // recorded first, so a failed attach is still destroyed at the end
            self.objects.cleanup_face_marks.push(handle);
            let key = self.target_identity(EntityRef::Face(face)).key;
            self.objects.attributes.add_attribute(key, handle)?;
        }
        Ok(())
    }

    /// (#33639) faces on `self.objects.target` that do not carry [`ids::FILLET_TARGET_FACE`],
    /// i.e. the faces newly created by this blend/chamfer session.
    fn new_blend_faces(&self) -> Result<Vec<crate::topology::FaceId>> {
        let mut out = Vec::new();
        for face in p1::faces(self.objects.target, None)? {
            let key = self.target_identity(EntityRef::Face(face)).key;
            if self
                .objects
                .attributes
                .find_attribute(key, ids::FILLET_TARGET_FACE)
                .is_none()
            {
                out.push(face);
            }
        }
        Ok(out)
    }

    /// Removes every target face mark ([`Self::mark_target_faces`]) when filleting ends,
    /// whether it succeeded or not, so the target's attributes are as they would be without
    /// them: the marks set, and the copies the splits and merges made of them.
    fn remove_target_face_marks(&mut self) -> Result<()> {
        // the recorded marks go first, so a failed face walk below cannot leak them
        let mut status = Ok(());
        for handle in std::mem::take(&mut self.objects.cleanup_face_marks) {
            if self.objects.attributes.get(handle).is_some() {
                // (destroyed even after an earlier failure; the first error is kept)
                let destroyed = self.objects.attributes.destroy(handle);
                status = status.and(destroyed);
            }
        }
        // then the copies the splits and merges made, found on the target's faces
        let mut found = Vec::new();
        for face in p1::faces(self.objects.target, None)? {
            let key = self.target_identity(EntityRef::Face(face)).key;
            if let Some(handle) = self
                .objects
                .attributes
                .find_attribute(key, ids::FILLET_TARGET_FACE)
            {
                found.push(handle);
            }
        }
        for handle in found {
            if self.objects.attributes.get(handle).is_some() {
                let destroyed = self.objects.attributes.destroy(handle);
                status = status.and(destroyed);
            }
        }
        status
    }

    /// [`Self::do_filleting`]'s filleting, without the split at the radius law's corners
    /// or reading the blend face log.
    fn do_filleting_unlogged(
        &mut self,
        k: &mut Kernel,
        error_out: Option<&mut ErrorInfo<FilletObject>>,
    ) -> Result<()> {
        let status = self.do_filleting_steps(k, error_out);
        // a refusal on an edge or a corner, as data
        let status = self.typed_filleting(k, status);
        let joined = self.join_blended_vertex_fans();
        match status {
            Ok(()) => joined,
            Err(e) => Err(e),
        }
    }

    /// `JoinBlendedVertexFans` (the fork's, tangency-labs/smlib@e418750, WR-665): the
    /// inverse of the fan split after the blends: the target's vertices still at a split
    /// point (within their own tolerance of it), joined into the first of them
    /// (`SmBrep::JoinVertexFans`). Where the blends took the point away none is left.
    fn join_blended_vertex_fans(&mut self) -> Result<()> {
        if self.executive.fan_split_points.is_empty() {
            return Ok(());
        }
        let target = &mut *self.objects.target;
        let mut vertices: Vec<Option<_>> =
            p1::vertices(target, None)?.into_iter().map(Some).collect();
        let points = self.executive.fan_split_points.clone();
        for at in points {
            let mut first = None;
            for slot in &mut vertices {
                let Some(v) = *slot else {
                    continue;
                };
                let record = target.vertex(v)?;
                if record.point.distance(at) > record.tolerance {
                    continue;
                }
                let Some(survivor) = first else {
                    first = Some(v);
                    continue;
                };
                crate::topology::brep::vertex_fans::join_vertex_fans(target, survivor, v)?;
                *slot = None;
            }
        }
        self.executive.fan_split_points.clear();
        Ok(())
    }

    /// Notes `SM_FILERR_EDGE_PROBLEM` with `comment` where nothing is noted yet (not upstream,
    /// #11360): upstream's `DoFilleting` returns `FILEXEC_ERR` after a failing
    /// `CreateFilletBrep` whatever the step noted, and a step that fails without noting (the
    /// rollover's `SM_ERR_NULL_POINTER`) left the caller a failure with code 0 and no comment.
    fn note_unnoted(&mut self, comment: &str) {
        if self.executive.error.code == FilletErrorType::Ok as i32 {
            self.executive.error.code = FilletErrorType::EdgeProblem as i32;
            self.executive.error.comment = comment.into();
        }
    }

    /// `DoFilletingSteps` (the fork's name for upstream's `DoFilleting` body): see
    /// [`Self::do_filleting`].
    fn do_filleting_steps(
        &mut self,
        k: &mut Kernel,
        mut error_out: Option<&mut ErrorInfo<FilletObject>>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::filleting");
        if let Some(event) = self.consumed_riser.take() {
            // Installation shares the session's attribute ownership and face ledger.
            let attrs = super::body_attributes(
                &self.objects.attributes,
                self.objects.target,
                self.objects.target_serial,
            )?;
            self.objects.target.set_attributes(attrs);
            let result = event.install(k, self.objects.target);
            super::seed_body_attributes(
                &mut self.objects.attributes,
                self.objects.target,
                self.objects.target_serial,
            )?;
            self.objects.target.take_attributes();
            let faces = match result {
                Ok(faces) => faces,
                Err(error) if error.is_cancelled() => return Err(error),
                Err(_) => {
                    // install rolls back its body edits. With the cached event consumed,
                    // corners now follow the ordinary executive, including turns.
                    return self
                        .create_corners(k, None)
                        .and_then(|()| self.do_filleting_steps(k, error_out.as_deref_mut()));
                }
            };
            for face in faces {
                self.mark_target_blend_face(
                    k,
                    face,
                    crate::blend::definition_check::BlendFaceKind::ExactRound,
                )?;
            }
            self.consumed_riser_installed = true;
            return Ok(());
        }
        self.sync_self_intersection_handler();
        // solidcore-native (WR-697 addendum; the fork refuses this only in its capi): a
        // setback set on a made corner (SetSetBackDist) that builds none (neither the
        // Setback nor an N x N corner) would be dropped silently, so it is refused, as
        // `create_corners` refuses one asked with SetSetBackFill at such a corner
        // (not the fork, #2933) otherwise a corner at a vertex marked set back is classified
        // now, where the setback set on it is first read: the Setback where it is one. A corner
        // that is the Setback already builds the setback set on it (#16408); one beside a
        // curved face asked an ease, which its G1 fill cannot take, is refused rather than
        // built without the ask. Both refusals end in the one failure below.
        let not_built = if self
            .objects
            .corners
            .iter()
            .any(crate::blend::blend_corner::setback::asked_setback_not_built)
        {
            Some(crate::blend::blend_corner::setback::SETBACK_NOT_BUILT)
        } else if self.set_back_marked_corners(k)?.is_some() {
            Some(crate::blend::blend_corner::setback::SETBACK_EASE_NOT_BUILT)
        } else {
            None
        };
        if let Some(comment) = not_built {
            self.note_refusal(Refusal {
                code: FilletErrorType::CornerUnsupported,
                reason: None,
                comment,
            });
            // the refusal noted just above holds why: a corner refused at its vertex
            // (`FILEXEC_ERR`, `SM_ERR`, as the phrase it replaces had)
            return Err(SolidError::blend(OP, BlendFailure::CornerRefused));
        }
        // not the fork's (#3145): setbacks that overlap on an edge, before the trace
        if let Some((vertex, refusal)) = crate::blend::blend_corner::setback::overlapping_setbacks(
            k,
            &*self.objects.target,
            &self.objects.corners,
            &self.objects.set_back_fills,
        )? {
            super::note_setback_refusal(
                &mut self.executive,
                &*self.objects.target,
                Some(vertex),
                &refusal,
            );
            self.objects.setback_refusal = refusal.refusal;
            return Err(super::setback_refused(
                "blend::fillet_executive::session::overlapping_setbacks",
                &refusal,
            ));
        }
        self.objects.vertices_before = p1::vertices(self.objects.target, None)?
            .into_iter()
            .collect();
        // WR-459: the clean-up after filleting leaves the target's own edges and faces.
        let mut edges = std::collections::BTreeMap::new();
        for edge in p1::edges(self.objects.target, None)? {
            let ends = crate::topology::edge::vertices(self.objects.target, edge, None)?;
            edges.insert(edge, ends);
        }
        self.objects.cleanup_kept = Some(edges);
        self.mark_target_faces()?;
        // WR-661: the boundary an open result must keep to be kept.
        self.objects.open_input = OpenInput::capture(self.objects.target)?;
        self.with_filleting_context(k, |session, k| {
            let made = session.create_fillet_brep(k, error_out.as_deref_mut());
            if let Err(error) = &made {
                // (not upstream, #11360) a failure never leaves the error info unset: a step
                // that failed without noting why (a rollover's missing classification) notes
                // its own status
                session.note_unnoted(&format!("Fillet Surface Computation Failure: {error}"));
            }
            // the step's error is kept as the failure's cause (#13790)
            if let Err(stage) = caught(made)? {
                if let Some(output) = error_out.as_deref_mut() {
                    output.assign(&session.executive.error);
                }
                return Err(keeping_cause(step_failed_in(&stage), stage));
            }
            let faces = session
                .objects
                .intermediate
                .as_ref()
                .map(|body| p1::faces(body, None))
                .transpose()?
                .map_or(0, |faces| faces.len());
            if faces < 1 {
                session
                    .note_unnoted("Fillet Surface Computation Failure: no fillet faces were made");
                if let Some(output) = error_out {
                    output.assign(&session.executive.error);
                }
                return Err(step_failed());
            }
            session.shrink_fillet_faces(k)?;
            // The fork's NoteRadiusCornerSurfaces (6eecf04): the fillet surfaces that turn at
            // a radius corner, whose faces DoFillet splits there once they are in the target
            session.note_radius_corner_surfaces(k)?;
            // The fork's SetMarkCornerPatches (60af574): mark the set-back corners'
            // patch faces, which the merge copies into the target with their marks.
            session.mark_corner_patches()?;
            // (not upstream) with `Kernel::blend_face_log` on: mark every face made, with
            // what made it, read back from the target after filleting
            session.mark_blend_faces(k)?;
            let editing = session.objects.target.editing_enabled();
            session.objects.target.set_editing_enabled(true);
            // The fork's (WR-703, `eb883ad`): a feature standing inside a round's band is kept:
            // the round is trimmed round it in place and sewn in instead of merged.
            // (not with an open G1 setback corner: the fork's ef57570)
            let open_setback = session.has_open_setback();
            if !session.executive.cliff_overflow
                && !session.executive.open_ends.iter().any(|end| end.section)
                && !open_setback
            {
                let kept = session.keep_features_in_bands(k);
                if !matches!(kept, Ok(false)) {
                    session.objects.target.set_editing_enabled(editing);
                    if let Some(output) = error_out {
                        output.assign(&session.executive.error);
                    }
                    return kept.map(drop);
                }
            }
            // WR-695 (the fork's TrimAtCreases, smlib#79 step 6, which deletes the
            // subtraction of WR-631 and WR-638): a cliff overflow is trimmed at its creases
            // in place, and so is a round left open at its tangent-continuation ends as
            // WR-674 section ends (WR-706)
            // The fork's ef57570 (smlib#125): so is an open G1 setback
            // corner's hole made (no patches: its spring curves are imprinted on its faces
            // with the sheet's boundary)
            let sectioned = session.executive.open_ends.iter().any(|end| end.section);
            if open_setback || sectioned || session.executive.cliff_overflow {
                // (not the fork's, tangency-labs/solidcraft#29652) an overflow's creases may
                // cross its radius law's corners, so the exact round is built there first: the
                // joined surface is off it there, and a corner the trim cut could not be built
                // (after it on the second try of a refused blend, `with_corners_after_the_trim`)
                let before_the_trim = session.executive.cliff_overflow && !corners_after_the_trim();
                let result = if before_the_trim {
                    session.build_law_corners_in_sheet(k)
                } else {
                    Ok(())
                }
                .and_then(|()| session.trim_at_creases(k));
                // not the fork's (#27668): an overflow into the material at an end of mixed
                // convexity that does not trim names the size that stays on its face
                let result = session.refuse_end_overflow_not_trimmed(k, result);
                session.objects.target.set_editing_enabled(editing);
                if let Some(output) = error_out {
                    output.assign(&session.executive.error);
                }
                return result;
            }
            let result = session.merge_fillet(k);
            session.objects.target.set_editing_enabled(editing);
            result?;
            if let Some(output) = error_out {
                output.assign(&session.executive.error);
            }
            Ok(())
        })
    }

    fn merge_fillet(&mut self, k: &mut Kernel) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::merge");
        self.executive
            .intersector
            .set_primary_brep(Some(FilletObject::Body(FilletBody::Target)));
        self.executive
            .intersector
            .set_other_brep(Some(FilletObject::IntermediateBrep));
        if self.executive.options.piecewise_merge {
            // DoPiecewiseMerge deletes m_pFilletBrep inside its mark scope
            return self.do_piecewise_merge(k);
        }
        // the keys a caller-named target recorded before the merge name its entities
        // afterwards (`Brep::owner_identity`)
        let recorded = self.objects.target.geometry_owner_keys().clone();
        let result = self.merge_fillet_in_place(k);
        // (not upstream: owners are pointers there) the insertion names the geometry
        // it binds to the target's edges and faces by the session's kernel identity
        // of the entity; rebind it to the same entity's identity in the target's
        // naming, as the piecewise merge does, so the curve owner test of
        // `SmEdge::ValidateGeometry` (`SmBrep` test #61) finds its edge
        // (tangency-labs/solidcore#423). Also after an error.
        let naming = self.objects.target.naming();
        let serial = self.objects.target_serial;
        let session_owner = |e| p3::topology_ref(serial, e);
        let restored =
            super::piecewise::normalize_session_owners(self.objects.target, session_owner, |e| {
                super::piecewise::naming_owner(naming, recorded.get(&e).copied(), e)
                    .unwrap_or_else(|| session_owner(e))
            });
        result.and(restored)
    }

    /// The in-place (non-piecewise) body of [`Self::merge_fillet`].
    fn merge_fillet_in_place(&mut self, k: &mut Kernel) -> Result<()> {
        // SetFilletBrepEdgeMap, then the geometry and corner insertion.
        self.insert_fillet_intersection_topology(k)?;
        // Upstream cbi_MAP_TOPO_EDGES=0: do not collect mapped intersections.
        if self.executive.options.global_merge {
            // SmTol::GetApproxTol3d(m_pTargetBrep), then m_vTI.IntersectInsertRelate()
            // between the target and the intermediate body.
            let tolerance = crate::geom::tol::brep_approx_tol_3d(
                k,
                &*self.objects.target,
                crate::geom::tol::SmallTopoType::NormalSize,
            );
            self.executive.intersector.set_this_approx_tol_3d(tolerance);
            self.with_insertion_geometry(k, |k, ti, geometry| {
                ti.intersect_insert_relate(k, geometry, FilletObject::Intersector)
                    .map(|_| ())
            })?;
        }
        if self.executive.options.trimming {
            self.with_original_trim_marks(k, |session, k, locks, serial| {
                let mut deleted = OriginalSurfaceDeletion::default();
                session.select_and_delete_with_marks(k, locks, serial, &mut deleted)?;
                session.tag_and_merge_retained(k)?;
                session.finish_merge(k)
            })?;
        }
        // The final spine-edge scan only emits SM_DBG_WARN in this release build.
        Ok(())
    }

    /// The post-merge tail on the live bodies, then the destruction of the temporary
    /// tags (upstream `SmObjsDelete`, on every result).
    fn finish_merge(&mut self, k: &mut Kernel) -> Result<()> {
        let handles = self
            .objects
            .merge_attributes
            .take()
            .ok_or_else(|| invalid("fillet faces have not been merged"))?;
        let tags: Vec<_> = handles
            .iter()
            .copied()
            .map(FilletObject::Attribute)
            .collect();
        let result = self.executive.finish_merged_fillet(
            k,
            &mut FinishAccess(&mut self.objects),
            FilletObject::Body(FilletBody::Target),
            FilletObject::IntermediateBrep,
            &tags,
        );
        let cleanup = super::original_merge::destroy_tags(&mut self.objects, &tags);
        result.and(cleanup)
    }
}

/// Returns `(origin, unit_normal)` of an exact plane containing every point of `curve`,
/// proven analytically (`Ellipse`) or by the convex-hull property of all B-spline control
/// points (positive weights, all within `1e-9` of the plane).
fn curve_exact_plane(
    curve: &crate::curve::curve::Curve,
) -> Option<(crate::math::Vec3, crate::math::Vec3)> {
    use crate::curve::curve::CurveKind;
    use crate::math::Vec3;
    use crate::nurbs::math::NOW;

    match curve.kind() {
        CurveKind::Ellipse(el) => Some((el.position.origin(), el.position.z_axis())),
        CurveKind::BSpline(bc) => {
            let nurb = bc.gw_nurb()?;
            let cpts = nurb.cpts();
            if cpts.len() < 3 {
                return None;
            }
            let mut pts = Vec::new();
            for cp in cpts {
                let p = if cp.w == NOW {
                    Vec3::new(cp.x, cp.y, cp.z)
                } else if cp.w.is_finite() && cp.w > 0.0 {
                    Vec3::new(cp.x / cp.w, cp.y / cp.w, cp.z / cp.w)
                } else {
                    return None;
                };
                if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                    return None;
                }
                pts.push(p);
            }
            let &p0 = pts.first()?;
            let mut best_d1 = 0.0_f64;
            let mut p1 = p0;
            for &p in pts.iter().skip(1) {
                let d = p.distance(p0);
                if d > best_d1 {
                    best_d1 = d;
                    p1 = p;
                }
            }
            if best_d1 <= 1e-12 {
                return None;
            }
            let e1 = p1 - p0;
            let mut best_area = 0.0_f64;
            let mut best_n = Vec3::ZERO;
            for &p in pts.iter().skip(1) {
                let c = e1.cross(p - p0);
                let area = c.length();
                if area > best_area {
                    best_area = area;
                    best_n = c;
                }
            }
            if best_area <= 1e-12 * best_d1 * best_d1 {
                return None;
            }
            let Ok(normal) = best_n.unitize() else {
                return None;
            };
            if pts.iter().all(|&p| (p - p0).dot(normal).abs() <= 1e-9) {
                Some((p0, normal))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Splits a curve interval `[lo, hi]` lying on a face's surface at every exact intersection
/// with `boundary_edges`, and returns the midpoint of each resulting open sub-interval.
/// Because a connected piece of `curve` in the surface that never meets the face boundary
/// lies either wholly in the trimmed interior or wholly outside, testing these midpoints is
/// exact without fixed-fraction sampling.
fn range_subinterval_midpoints(
    k: &Kernel,
    curve: &crate::curve::curve::Curve,
    t0: f64,
    t1: f64,
    boundary_edges: &[(
        crate::curve::curve::Curve,
        crate::geom::extent1d::Extent1d,
        f64,
    )],
    etol: f64,
) -> Result<Vec<f64>> {
    use crate::curve::curve::p8::CurveIntersectOptions;
    use crate::geom::extent1d::Extent1d;
    use crate::geom::solution_array::SolutionType;

    let (lo, hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
    let span = hi - lo;
    let eps = 1e-12 * span.max(1.0);
    if span <= eps {
        return Ok(vec![0.5 * (lo + hi)]);
    }
    let sub_ivl = Extent1d::from_min_max(lo, hi);
    let bb_req = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        ..crate::nurbs::b_spline_curve::p2::BoundingBoxRequest::default()
    };
    let sub_box = curve
        .calculate_bounding_box(k, &sub_ivl, bb_req, false)?
        .normal;
    let is_straight = matches!(curve.kind(), crate::curve::curve::CurveKind::Line(_))
        || matches!(
            curve.kind(),
            crate::curve::curve::CurveKind::BSpline(bc)
                if bc.gw_nurb().is_some_and(|n| n.degree() == 1 && n.cpts().len() == 2)
        );
    let line_ends = if is_straight {
        Some((curve.evaluate_point(k, lo)?, curve.evaluate_point(k, hi)?))
    } else {
        None
    };
    let mut splits = vec![lo, hi];
    let opts = CurveIntersectOptions::<FilletObject>::default();
    for (fe_curve, fe_ivl, fe_tol) in boundary_edges {
        let cc_tol = etol.max(*fe_tol);
        if let (Some(sb), Some(fb)) = (
            sub_box,
            fe_curve
                .calculate_bounding_box(k, fe_ivl, bb_req, false)?
                .normal,
        ) {
            if sb.are_disjoint(&fb, 2.0 * cc_tol) {
                continue;
            }
        }
        if let (Some((p0, p1)), Some((plane_o, normal))) = (line_ends, curve_exact_plane(fe_curve))
        {
            let seg = p1 - p0;
            let denom = seg.dot(normal);
            if denom.is_finite() && denom.abs() > 1e-12 * seg.length() {
                let s = (plane_o - p0).dot(normal) / denom;
                if s.is_finite() && s > 0.0 && s < 1.0 {
                    let t_cross = lo + s * span;
                    if t_cross > lo + eps && t_cross < hi - eps {
                        splits.push(t_cross);
                    }
                }
                continue;
            }
        }
        k.check_cancelled(OP)?;
        let cc_sols = curve.global_curve_intersect(k, &sub_ivl, fe_curve, fe_ivl, cc_tol, &opts)?;
        for s in cc_sols.as_slice() {
            let p0 = s.start.param(0)?;
            if p0 > lo + eps && p0 < hi - eps {
                splits.push(p0);
            }
            if s.solution_type == SolutionType::RangeOfValues {
                let p1 = s.end.param(0)?;
                if p1 > lo + eps && p1 < hi - eps {
                    splits.push(p1);
                }
            }
        }
    }
    splits.sort_by(f64::total_cmp);
    let mut mids = Vec::new();
    let mut prev = lo;
    for &next in splits.iter().skip(1) {
        if next - prev > eps {
            mids.push(0.5 * (prev + next));
            prev = next;
        }
    }
    if mids.is_empty() {
        mids.push(0.5 * (lo + hi));
    }
    Ok(mids)
}

/// Operands passed to `Surface::global_curve_intersect` when checking a blend face for
/// interior contact with a non-incident edge: the edge's curve and the blend face's surface
/// with their natural parameter domains.
#[derive(Debug, Clone, Copy, PartialEq)]
enum InteriorContactOperand {
    Curve(crate::geom::extent1d::Extent1d),
    Surface(crate::geom::extent2d::Extent2d),
}

impl crate::geom::solution_array::SolutionObject for InteriorContactOperand {
    fn kind(&self) -> crate::geom::solution_array::ObjectKind {
        match self {
            Self::Curve(_) => crate::geom::solution_array::ObjectKind::Curve,
            Self::Surface(_) => crate::geom::solution_array::ObjectKind::Surface,
        }
    }

    fn natural_interval(&self) -> Option<crate::geom::extent1d::Extent1d> {
        match self {
            Self::Curve(ivl) => Some(*ivl),
            Self::Surface(_) => None,
        }
    }

    fn natural_uv_domain(&self) -> Option<crate::geom::extent2d::Extent2d> {
        match self {
            Self::Surface(dom) => Some(*dom),
            Self::Curve(_) => None,
        }
    }
}

/// Returns `true` when every point inside `bbox` lies within `radius` of `pt`.
fn box_contained_in_ball(
    bbox: &crate::geom::extent3d::Extent3d,
    pt: crate::math::Vec3,
    radius: f64,
) -> bool {
    let lo = bbox.min();
    let hi = bbox.max();
    let dx = (pt.x - lo.x).abs().max((hi.x - pt.x).abs());
    let dy = (pt.y - lo.y).abs().max((hi.y - pt.y).abs());
    let dz = (pt.z - lo.z).abs().max((hi.z - pt.z).abs());
    dx.is_finite()
        && dy.is_finite()
        && dz.is_finite()
        && crate::math::Vec3::new(dx, dy, dz).length() <= radius
}

/// Returns `true` when every point inside `bbox` is strictly farther than `radius` from `pt`.
fn box_disjoint_from_ball(
    bbox: &crate::geom::extent3d::Extent3d,
    pt: crate::math::Vec3,
    radius: f64,
) -> bool {
    let lo = bbox.min();
    let hi = bbox.max();
    let axis_gap = |v: f64, a: f64, b: f64| {
        if v < a {
            a - v
        } else if v > b {
            v - b
        } else {
            0.0
        }
    };
    let dx = axis_gap(pt.x, lo.x, hi.x);
    let dy = axis_gap(pt.y, lo.y, hi.y);
    let dz = axis_gap(pt.z, lo.z, hi.z);
    dx.is_finite()
        && dy.is_finite()
        && dz.is_finite()
        && crate::math::Vec3::new(dx, dy, dz).length() > radius
}

/// Uses exact certified curve and surface bounding boxes to discard curve/surface sub-regions
/// that are provably separated by more than `etol` or lie wholly inside the tolerance ball of a
/// vertex already on `face`. Every remaining sub-region is returned for exact intersection.
///
/// Phase 1 bisects only the 1D curve interval to peel away everything outside `f_box` and
/// everything inside shared-vertex tolerance balls without touching the surface net.
/// Phase 2 then separates the remaining curve pieces from the curved surface using certified
/// surface boxes, avoiding whole-surface cache builds unless a genuine near-contact remains.
#[allow(clippy::too_many_arguments)]
fn certified_overlap_subintervals(
    k: &Kernel,
    surf: &crate::surface::surface::Surface,
    f_dom: &crate::geom::extent2d::Extent2d,
    f_box: &crate::geom::extent3d::Extent3d,
    f_vert_pts: &[(crate::math::Vec3, f64)],
    curve: &crate::curve::curve::Curve,
    ivl: &crate::geom::extent1d::Extent1d,
    etol: f64,
) -> Result<
    Vec<(
        crate::geom::extent1d::Extent1d,
        crate::geom::extent2d::Extent2d,
    )>,
> {
    use crate::geom::extent1d::Extent1d;
    use crate::geom::extent2d::Extent2d;

    const MAX_CURVE_STEPS: usize = 128;
    const MAX_PAIR_STEPS: usize = 256;

    // Phase 1: 1D curve pruning against `f_box` and `f_vert_pts`.
    let mut curve_work = vec![*ivl];
    let mut curve_pieces = Vec::new();
    let mut curve_steps = 0_usize;
    while let Some(c_ivl) = curve_work.pop() {
        let Some(c_box) = curve.certified_bounding_box(k, &c_ivl)? else {
            curve_pieces.push(c_ivl);
            continue;
        };
        if c_box.are_disjoint(f_box, etol) {
            continue;
        }
        if f_vert_pts
            .iter()
            .any(|&(vp, vt)| box_contained_in_ball(&c_box, vp, 2.0 * (vt.max(etol) + etol)))
        {
            continue;
        }
        let straddles_f_box = !c_box.is_contained_by(f_box, etol);
        let hits_vert_ball = f_vert_pts
            .iter()
            .any(|&(vp, vt)| !box_disjoint_from_ball(&c_box, vp, 2.0 * (vt.max(etol) + etol)));
        if (straddles_f_box || hits_vert_ball) && curve_steps < MAX_CURVE_STEPS {
            let (lo, hi) = (c_ivl.min(), c_ivl.max());
            let mid = 0.5 * (lo + hi);
            let c_diag = c_box.min().distance(c_box.max());
            if c_diag > etol && lo.is_finite() && hi.is_finite() && lo < mid && mid < hi {
                curve_steps += 1;
                curve_work.push(Extent1d::from_min_max(lo, mid));
                curve_work.push(Extent1d::from_min_max(mid, hi));
                continue;
            }
        }
        curve_pieces.push(c_ivl);
    }

    if curve_pieces.is_empty() {
        return Ok(Vec::new());
    }

    // Merge contiguous 1D curve pieces left by Phase 1 so Phase 2 shrinks `s_dom`
    // around each compact overlapping segment instead of splitting the budget across
    // many abutting fragments.
    curve_pieces.sort_by(|a, b| a.min().total_cmp(&b.min()));
    let mut merged_pieces: Vec<Extent1d> = Vec::new();
    for piece in curve_pieces {
        if let Some(last) = merged_pieces.last_mut() {
            let gap_tol = 1e-12 * (1.0 + last.max().abs().max(piece.min().abs()));
            if piece.min() <= last.max() + gap_tol {
                *last = Extent1d::from_min_max(last.min(), last.max().max(piece.max()));
                continue;
            }
        }
        merged_pieces.push(piece);
    }

    // Phase 2: separate surviving interior curve pieces against certified surface sub-boxes.
    let f_u_span = (f_dom.max().x - f_dom.min().x).abs().max(f64::EPSILON);
    let f_v_span = (f_dom.max().y - f_dom.min().y).abs().max(f64::EPSILON);
    let mut survivors = Vec::new();

    for c_piece in merged_pieces {
        let mut work = vec![(c_piece, *f_dom)];
        let mut steps = 0_usize;

        while let Some((c_ivl, s_dom)) = work.pop() {
            let Some(c_box) = curve.certified_bounding_box(k, &c_ivl)? else {
                survivors.push((c_ivl, s_dom));
                continue;
            };
            if c_box.are_disjoint(f_box, etol) {
                continue;
            }
            if f_vert_pts
                .iter()
                .any(|&(vp, vt)| box_contained_in_ball(&c_box, vp, 2.0 * (vt.max(etol) + etol)))
            {
                continue;
            }
            let s_box = surf.certified_bounding_box(k, &s_dom)?;
            if let Some(sb) = s_box {
                if c_box.are_disjoint(&sb, etol) {
                    continue;
                }
            }
            if steps >= MAX_PAIR_STEPS {
                survivors.push((c_ivl, s_dom));
                continue;
            }
            let c_diag = c_box.min().distance(c_box.max());
            let s_diag = s_box.map_or(0.0, |sb| sb.min().distance(sb.max()));
            if s_box.is_some() && s_diag >= c_diag && s_diag > etol {
                let (lo, hi) = (s_dom.min(), s_dom.max());
                let u_rel = (hi.x - lo.x).abs() / f_u_span;
                let v_rel = (hi.y - lo.y).abs() / f_v_span;
                if u_rel >= v_rel {
                    let mid_u = 0.5 * (lo.x + hi.x);
                    if lo.x.is_finite() && hi.x.is_finite() && lo.x < mid_u && mid_u < hi.x {
                        steps += 1;
                        work.push((c_ivl, Extent2d::from_bounds(lo.x, lo.y, mid_u, hi.y)));
                        work.push((c_ivl, Extent2d::from_bounds(mid_u, lo.y, hi.x, hi.y)));
                        continue;
                    }
                } else {
                    let mid_v = 0.5 * (lo.y + hi.y);
                    if lo.y.is_finite() && hi.y.is_finite() && lo.y < mid_v && mid_v < hi.y {
                        steps += 1;
                        work.push((c_ivl, Extent2d::from_bounds(lo.x, lo.y, hi.x, mid_v)));
                        work.push((c_ivl, Extent2d::from_bounds(lo.x, mid_v, hi.x, hi.y)));
                        continue;
                    }
                }
            } else {
                let (lo, hi) = (c_ivl.min(), c_ivl.max());
                let mid = 0.5 * (lo + hi);
                if c_diag > etol && lo.is_finite() && hi.is_finite() && lo < mid && mid < hi {
                    steps += 1;
                    work.push((Extent1d::from_min_max(lo, mid), s_dom));
                    work.push((Extent1d::from_min_max(mid, hi), s_dom));
                    continue;
                }
            }
            survivors.push((c_ivl, s_dom));
        }
    }

    if survivors.len() > 4 {
        let mut iter = survivors.into_iter();
        if let Some((mut c_union, mut s_union)) = iter.next() {
            for (ci, sd) in iter {
                c_union = Extent1d::from_min_max(
                    c_union.min().min(ci.min()),
                    c_union.max().max(ci.max()),
                );
                s_union = Extent2d::from_bounds(
                    s_union.min().x.min(sd.min().x),
                    s_union.min().y.min(sd.min().y),
                    s_union.max().x.max(sd.max().x),
                    s_union.max().y.max(sd.max().y),
                );
            }
            return Ok(vec![(c_union, s_union)]);
        }
        return Ok(Vec::new());
    }
    Ok(survivors)
}

/// Extracts an exact local NURBS sub-patch of a pure B-spline surface covering `s_dom` when
/// `s_dom` is a strict sub-region of `surf_nat_dom`, avoiding whole-surface cache tree builds
/// over dense corner patches.
fn extract_local_bspline_patch(
    surf: &crate::surface::surface::Surface,
    surf_nat_dom: &crate::geom::extent2d::Extent2d,
    s_dom: &crate::geom::extent2d::Extent2d,
) -> Result<
    Option<(
        crate::surface::surface::Surface,
        crate::geom::extent2d::Extent2d,
    )>,
> {
    use crate::geom::extent2d::Extent2d;
    use crate::nurbs::b_spline_surface::p1::BSplineSurface;
    use crate::nurbs::geom::Rectangle;
    use crate::nurbs::srf_tool::p1::extract_patch;
    use crate::surface::surface::{Surface, SurfaceKind};

    if surf.net_is_fitted() {
        return Ok(None);
    }
    let SurfaceKind::BSpline(bs) = surf.kind() else {
        return Ok(None);
    };
    let Some(nurb) = bs.gw_nurb() else {
        return Ok(None);
    };
    let (nu0, nu1) = (surf_nat_dom.min().x, surf_nat_dom.max().x);
    let (nv0, nv1) = (surf_nat_dom.min().y, surf_nat_dom.max().y);
    let nat_u = nu1 - nu0;
    let nat_v = nv1 - nv0;
    if !(nat_u.is_finite() && nat_v.is_finite() && nat_u > 0.0 && nat_v > 0.0) {
        return Ok(None);
    }
    let pad_axis = |lo: f64, hi: f64, a: f64, b: f64, span: f64| -> (f64, f64) {
        let mut p0 = lo.max(a).min(b);
        let mut p1 = hi.max(a).min(b);
        let min_w = (1e-5 * span).max(1e-6);
        if p1 - p0 < min_w {
            let mid = 0.5 * (p0 + p1);
            p0 = (mid - 0.5 * min_w).max(a);
            p1 = (mid + 0.5 * min_w).min(b);
            if p1 - p0 < min_w {
                if (p0 - a).abs() <= (b - p1).abs() {
                    p1 = (p0 + min_w).min(b);
                } else {
                    p0 = (p1 - min_w).max(a);
                }
            }
        }
        (p0, p1)
    };
    let (pu0, pu1) = pad_axis(s_dom.min().x, s_dom.max().x, nu0, nu1, nat_u);
    let (pv0, pv1) = pad_axis(s_dom.min().y, s_dom.max().y, nv0, nv1, nat_v);
    if !(pu1 > pu0 && pv1 > pv0) {
        return Ok(None);
    }
    if (pu1 - pu0) * (pv1 - pv0) >= 0.75 * nat_u * nat_v {
        return Ok(None);
    }
    let patch_nurb = extract_patch(nurb, Rectangle::new(pu0, pu1, pv0, pv1))?;
    let patch_dom = Extent2d::from_bounds(pu0, pv0, pu1, pv1);
    let patch_surf = Surface::from(BSplineSurface::from_nurb(patch_nurb, false));
    Ok(Some((patch_surf, patch_dom)))
}

/// Returns `(p0, p1, max_dev)` when `curve` over `ivl` is provably a straight line segment
/// within `max_dev <= tol_cap` (either an analytic `Line` with `max_dev == 0.0`, or a
/// `BSpline` whose exact piece convex hull over `ivl` lies within `max_dev` of the line
/// through its endpoints).
fn curve_exact_line_segment(
    k: &Kernel,
    curve: &crate::curve::curve::Curve,
    ivl: &crate::geom::extent1d::Extent1d,
    tol_cap: f64,
) -> Result<Option<(crate::math::Vec3, crate::math::Vec3, f64)>> {
    use crate::curve::curve::CurveKind;

    match curve.kind() {
        CurveKind::Line(_) => Ok(Some((
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
            0.0,
        ))),
        CurveKind::BSpline(_) => {
            let Some(hull) = curve.piece_hull_points(ivl) else {
                return Ok(None);
            };
            if hull.len() < 2 {
                return Ok(None);
            }
            let p0 = curve.evaluate_point(k, ivl.min())?;
            let p1 = curve.evaluate_point(k, ivl.max())?;
            let seg = p1 - p0;
            let seg_len = seg.length();
            if !(seg_len.is_finite() && seg_len > 1e-12) {
                return Ok(None);
            }
            let dir = seg / seg_len;
            let bound = tol_cap.min(1e-9);
            let mut max_dev = 0.0_f64;
            let mut min_proj = 0.0_f64;
            let mut max_proj = seg_len;
            for (p, slack) in hull {
                if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && slack.is_finite()) {
                    return Ok(None);
                }
                let rel = p - p0;
                let proj = rel.dot(dir);
                let perp = (rel - dir * proj).length() + slack.max(0.0);
                if !(perp.is_finite() && perp <= bound) {
                    return Ok(None);
                }
                max_dev = max_dev.max(perp);
                min_proj = min_proj.min(proj - slack.max(0.0));
                max_proj = max_proj.max(proj + slack.max(0.0));
            }
            Ok(Some((p0 + dir * min_proj, p0 + dir * max_proj, max_dev)))
        }
        _ => Ok(None),
    }
}

/// Returns `(implicit, surf_err)` when `surf` has an exact implicit analytic support within
/// certified bound `surf_err`:
/// - an analytic surface (`Plane`, `Cone`, `Sphere`, `Torus`) with `surf_err == 0.0`,
/// - a non-fitted surface whose NURBS form is algebraically proven (`exact == true` via
///   `lies_on`) to lie on that implicit surface (`surf_err == 0.0`), or
/// - a constant-radius circular (`order == 1`, no law/chamfer) `ProceduralBlend` rolling
///   between two non-parallel planes, whose exact rolling-ball surface is the cylinder along
///   the intersection of the two offset planes (with `surf_err = pb.bound().max(0.0)` for
///   queries evaluated against its certified net).
fn exact_implicit_support(
    k: &Kernel,
    surf: &crate::surface::surface::Surface,
) -> Result<Option<(crate::surface::implicit::Implicit, f64)>> {
    use crate::blend::fillet_section::station::as_b_spline;
    use crate::math::Point2;
    use crate::nurbs::knots::Side;
    use crate::surface::implicit::Implicit;
    use crate::surface::recognise::{analytic_of, analytic_of_form};
    use crate::surface::surface::SurfaceKind;

    if let SurfaceKind::ProceduralBlend(pb) = surf.kind() {
        if pb.order() == 1 && pb.law().is_none() && pb.chamfer().is_none() {
            if let (Some(r0), Some(r1), Some(s0), Some(s1), Some(sup0), Some(sup1)) = (
                pb.offset(0),
                pb.offset(1),
                pb.side(0),
                pb.side(1),
                pb.support(0),
                pb.support(1),
            ) {
                if r0.is_finite()
                    && r1.is_finite()
                    && r0 > 0.0
                    && (r0 - r1).abs() <= 1e-12 * r0
                    && s0.is_finite()
                    && s1.is_finite()
                {
                    if let (SurfaceKind::Plane(p0), SurfaceKind::Plane(p1)) =
                        (sup0.kind(), sup1.kind())
                    {
                        let n0 = sup0
                            .evaluate_normal(k, Point2::new(0.0, 0.0), Side::Left, Side::Left)?
                            .unitize()?;
                        let n1 = sup1
                            .evaluate_normal(k, Point2::new(0.0, 0.0), Side::Left, Side::Left)?
                            .unitize()?;
                        let c = n0.dot(n1);
                        let denom = 1.0 - c * c;
                        if denom.is_finite() && denom > 1e-12 {
                            if let Ok(axis) = n0.cross(n1).unitize() {
                                let d0 = p0.position().origin().dot(n0) + s0 * r0;
                                let d1 = p1.position().origin().dot(n1) + s1 * r1;
                                let origin = (n0 * (d0 - d1 * c) + n1 * (d1 - d0 * c)) / denom;
                                let bound = pb.bound();
                                if origin.x.is_finite()
                                    && origin.y.is_finite()
                                    && origin.z.is_finite()
                                    && bound.is_finite()
                                {
                                    return Ok(Some((
                                        Implicit::Cone {
                                            origin,
                                            axis,
                                            radius: r0,
                                            tan_angle: 0.0,
                                        },
                                        bound.max(0.0),
                                    )));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if surf.net_is_fitted() {
        return Ok(None);
    }
    if let SurfaceKind::Cone(c) = surf.kind() {
        let placement = c.rev.position;
        let (x, y) = (placement.x_axis(), placement.y_axis());
        let axis = x.cross(y);
        let ortho = c.rev.planar_generator()
            && (x.length() - 1.0).abs() < 1e-12
            && (y.length() - 1.0).abs() < 1e-12
            && x.dot(y).abs() < 1e-12
            && (axis.length() - 1.0).abs() < 1e-12;
        if !ortho {
            let Some(form) = as_b_spline(k, surf)? else {
                return Ok(None);
            };
            let Some(rec) = analytic_of_form(k, &form, 0.0)? else {
                return Ok(None);
            };
            return Ok(rec.exact.then_some((rec.implicit, 0.0)));
        }
    }
    let Some(rec) = analytic_of(k, surf, 0.0)? else {
        return Ok(None);
    };
    Ok(rec.exact.then_some((rec.implicit, 0.0)))
}

/// Returns `true` when `pt` is provably farther than `tol` from `implicit` (`Plane`,
/// cylinder `Cone` with `tan_angle == 0`, `Sphere`, `Torus`), avoiding UV trim-loop
/// classification on vertices or candidate points that do not lie on the surface.
fn point_clears_implicit(
    implicit: Option<&crate::surface::implicit::Implicit>,
    pt: crate::math::Vec3,
    tol: f64,
) -> bool {
    use crate::surface::implicit::Implicit;

    let Some(implicit) = implicit else {
        return false;
    };
    let dist = match *implicit {
        Implicit::Plane { origin, normal } => {
            let Ok(n) = normal.unitize() else {
                return false;
            };
            (pt - origin).dot(n).abs()
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } if tan_angle.abs() < 1e-12 => {
            let Ok(a) = axis.unitize() else {
                return false;
            };
            let rel = pt - origin;
            let radial = (rel - a * rel.dot(a)).length();
            (radial - radius).abs()
        }
        Implicit::Sphere { centre, radius } => (pt.distance(centre) - radius).abs(),
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            let Ok(a) = axis.unitize() else {
                return false;
            };
            let rel = pt - centre;
            let h = rel.dot(a);
            let r = (rel - a * h).length();
            let dr = r - major;
            ((dr * dr + h * h).sqrt() - minor).abs()
        }
        Implicit::Cone { .. } => return false,
    };
    dist.is_finite() && dist > tol
}

/// Exact closed-form contact points of the line segment `[p0, p1]` with the infinite cylinder
/// `(origin, axis, radius)` within distance tolerance `etol`.
///
/// Returns `None` when the segment is parallel to `axis` (a cylinder ruling, which may share an
/// entire `RangeOfValues` along the surface and falls back to general intersection).
/// Otherwise returns `Some(points)` containing the 0, 1 (grazing/tangent), or 2 (piercing)
/// exact contact points on `[p0, p1]`, avoiding curved-trim `RangeOfValues` splits and cached
/// curve-curve intersections on tangent adjacent rails (#33639).
fn analytic_line_cylinder_contacts(
    origin: crate::math::Vec3,
    axis: crate::math::Vec3,
    radius: f64,
    p0: crate::math::Vec3,
    p1: crate::math::Vec3,
    etol: f64,
) -> Option<Vec<crate::math::Vec3>> {
    let seg = p1 - p0;
    let rel0 = p0 - origin;
    let q0 = rel0 - axis * rel0.dot(axis);
    let dq = seg - axis * seg.dot(axis);
    let a = dq.dot(dq);
    let seg_len_sq = seg.dot(seg);
    if !a.is_finite() || !seg_len_sq.is_finite() || seg_len_sq <= 0.0 || a <= 1e-24 * seg_len_sq {
        // Ruling (parallel to cylinder axis) or degenerate segment: let general solver handle it.
        return None;
    }
    let s_min = -q0.dot(dq) / a;
    if !s_min.is_finite() {
        return None;
    }
    let q_min = q0 + dq * s_min;
    let d_min_sq = q_min.dot(q_min);
    let d_min = d_min_sq.max(0.0).sqrt();
    if d_min > radius + etol {
        return Some(Vec::new());
    }
    let mut pts = Vec::new();
    if d_min >= radius - etol {
        // Grazing / tangent line: closest approach is unique at `s_min` (clamped to `[0, 1]`).
        let s = s_min.clamp(0.0, 1.0);
        let qs = q0 + dq * s;
        if (qs.length() - radius).abs() <= etol {
            pts.push(p0 + seg * s);
        }
        return Some(pts);
    }
    // Transversal piercing line: two exact roots `s_min +/- sqrt(r^2 - d_min^2) / sqrt(a)`.
    let half = ((radius * radius - d_min_sq).max(0.0) / a).sqrt();
    let s_tol = if a > 0.0 {
        (etol / a.sqrt()).min(1.0)
    } else {
        0.0
    };
    for s_root in [s_min - half, s_min + half] {
        if s_root >= -s_tol && s_root <= 1.0 + s_tol {
            let s = s_root.clamp(0.0, 1.0);
            let qs = q0 + dq * s;
            if (qs.length() - radius).abs() <= etol {
                pts.push(p0 + seg * s);
            }
        }
    }
    Some(pts)
}

/// Refuses a blend/chamfer on a closed solid when any newly built face grazes or crosses a
/// non-incident vertex or edge of the body in its trimmed interior, leaving a non-manifold
/// self-touching solid (#33639).
fn check_blend_faces_no_interior_contact(
    k: &Kernel,
    b: &mut Brep,
    blend_faces: &[crate::topology::FaceId],
) -> Result<()> {
    use crate::geom::solution_array::SolutionType;
    use crate::intersect::point_class::{PointClassType, PointClassification};
    use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
    use crate::query::face::p1::{
        calculate_bounding_box as face_bbox, point_3d_classify_at, Point3dClassifyOptions,
    };
    use crate::surface::surface::SurfaceKind;
    use crate::topology::face::{p2 as fp2, p4 as fp4};

    if blend_faces.is_empty() {
        return Ok(());
    }
    let body_tol = b.tolerance();
    let bb_req = BoundingBoxRequest {
        normal: true,
        ..BoundingBoxRequest::default()
    };
    let mut all_vertices = Vec::new();
    for &v in b.vertex_list() {
        if let Ok(vert) = b.vertex(v) {
            all_vertices.push((v, vert.point, vert.tolerance));
        }
    }
    let mut all_edges = Vec::new();
    for &e in b.edge_list() {
        let Ok(ed) = b.edge(e) else {
            continue;
        };
        let Some(curve) = ed.curve.clone() else {
            continue;
        };
        let ivl = ed.interval;
        let Some(e_box) = curve.calculate_bounding_box(k, &ivl, bb_req, false)?.normal else {
            continue;
        };
        all_edges.push((e, curve, ivl, ed.tolerance, e_box));
    }

    for &face in blend_faces {
        k.check_cancelled(OP)?;
        let Ok(f_data) = b.face(face) else {
            continue;
        };
        let Some(surf) = f_data.surface.clone() else {
            continue;
        };
        let f_tol = f_data.tolerance.max(body_tol);
        let f_dom = fp2::uv_domain(b, face)?;
        let surf_nat_dom = surf.natural_uv_domain_with_nurb(k)?;
        let raw_f_box = face_bbox(k, &*b, face, false)?;
        let f_box = match surf.certified_bounding_box(k, &f_dom)? {
            Some(cb) if !raw_f_box.are_disjoint(&cb, 0.0) => raw_f_box.intersect(&cb)?,
            _ => raw_f_box,
        };
        let f_edges = fp4::edges(b, face, None, false, None)?;
        let f_verts = fp4::vertices(b, face, None, false, None)?;
        let mut face_boundary_tol = f_tol;
        let mut boundary_edges = Vec::new();
        for &e in &f_edges {
            if let Ok(ed) = b.edge(e) {
                let et = ed.tolerance.max(f_tol);
                face_boundary_tol = face_boundary_tol.max(et);
                if let Some(c) = ed.curve.clone() {
                    boundary_edges.push((c, ed.interval, et));
                }
            }
        }
        let mut f_vert_pts = Vec::new();
        for &v in &f_verts {
            if let Ok(vert) = b.vertex(v) {
                face_boundary_tol = face_boundary_tol.max(vert.tolerance);
                f_vert_pts.push((vert.point, vert.tolerance));
            }
        }

        let implicit_support = exact_implicit_support(k, &surf)?;
        let (implicit_only, implicit_err) = match implicit_support {
            Some((imp, err)) => (Some(imp), err),
            None => (None, 0.0),
        };

        // 1. Check non-incident vertices against the trimmed interior of `face`.
        for &(v, vpt, v_base_tol) in &all_vertices {
            if f_verts.contains(&v) {
                continue;
            }
            let vtol = v_base_tol.max(f_tol);
            if !f_box.contains_point(vpt, 2.0 * vtol)
                || point_clears_implicit(implicit_only.as_ref(), vpt, 2.0 * vtol + implicit_err)
            {
                continue;
            }
            let classify_tol = face_boundary_tol.max(vtol);
            let mut pc = PointClassification::new(classify_tol);
            if let Some(uv) = point_3d_classify_at(
                k,
                b,
                face,
                vpt,
                classify_tol,
                true,
                &mut pc,
                Point3dClassifyOptions::default(),
            )? {
                if pc.point_class() == PointClassType::Face
                    && surf.evaluate_point(k, uv)?.distance(vpt) <= vtol
                {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::Defect {
                            why: "the blend face touches another vertex in its interior, \
                                  leaving a non-manifold solid",
                        },
                    ));
                }
            }
        }

        // 2. Check non-incident edges intersecting or grazing the trimmed interior of `face`.
        let is_plane = matches!(surf.kind(), SurfaceKind::Plane(_));
        let cylinder_support = match implicit_only {
            Some(crate::surface::implicit::Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }) if tan_angle.abs() < 1e-12 => axis.unitize().ok().map(|a| (origin, a, radius)),
            _ => None,
        };
        let cylinder_axial_bounds = if let Some((cyl_origin, cyl_axis, _)) = cylinder_support {
            surf.certified_hull(k, &f_dom)?.and_then(|(rows, bound)| {
                let mut a_min = f64::INFINITY;
                let mut a_max = f64::NEG_INFINITY;
                for row in rows {
                    for p in row {
                        let a = (p - cyl_origin).dot(cyl_axis);
                        a_min = a_min.min(a);
                        a_max = a_max.max(a);
                    }
                }
                (a_min.is_finite() && a_max.is_finite() && bound.is_finite())
                    .then_some((a_min - bound.max(0.0), a_max + bound.max(0.0)))
            })
        } else {
            None
        };
        for &(e, ref curve, ivl, e_base_tol, e_box) in &all_edges {
            if f_edges.contains(&e) {
                continue;
            }
            let etol = e_base_tol.max(f_tol);
            if e_box.are_disjoint(&f_box, 2.0 * etol) {
                continue;
            }
            if let (Some((cyl_origin, cyl_axis, _)), Some((a_min, a_max))) =
                (cylinder_support, cylinder_axial_bounds)
            {
                if let Some(hull) = curve.piece_hull_points(&ivl) {
                    let mut c_min = f64::INFINITY;
                    let mut c_max = f64::NEG_INFINITY;
                    for (p, slack) in hull {
                        let a = (p - cyl_origin).dot(cyl_axis);
                        let s = slack.max(0.0);
                        c_min = c_min.min(a - s);
                        c_max = c_max.max(a + s);
                    }
                    if c_max.is_finite()
                        && c_min.is_finite()
                        && (c_max < a_min - etol || c_min > a_max + etol)
                    {
                        continue;
                    }
                }
            }
            let classify_tol = face_boundary_tol.max(etol);
            if let Some((cyl_origin, cyl_axis, cyl_radius)) = cylinder_support {
                if let Some((p0, p1, line_dev)) =
                    curve_exact_line_segment(k, curve, &ivl, 1e-3 * etol)?
                {
                    if let Some(pts) = analytic_line_cylinder_contacts(
                        cyl_origin,
                        cyl_axis,
                        cyl_radius,
                        p0,
                        p1,
                        etol + line_dev + implicit_err,
                    ) {
                        let contact_tol = etol + line_dev + implicit_err;
                        for pt in pts {
                            if !f_box.contains_point(pt, 2.0 * contact_tol) {
                                continue;
                            }
                            if f_vert_pts.iter().any(|&(vp, vt)| {
                                pt.distance(vp) <= 2.0 * (vt.max(etol) + contact_tol)
                            }) {
                                continue;
                            }
                            let mut pc = PointClassification::new(classify_tol);
                            if let Some(uv) = point_3d_classify_at(
                                k,
                                b,
                                face,
                                pt,
                                classify_tol,
                                true,
                                &mut pc,
                                Point3dClassifyOptions::default(),
                            )? {
                                if pc.point_class() == PointClassType::Face
                                    && surf.evaluate_point(k, uv)?.distance(pt) <= contact_tol
                                {
                                    return Err(SolidError::blend(
                                        OP,
                                        BlendFailure::Defect {
                                            why:
                                                "the blend face touches another edge in its interior, \
                                                  leaving a non-manifold solid",
                                        },
                                    ));
                                }
                            }
                        }
                        continue;
                    }
                }
            }
            let subregions = if is_plane {
                vec![(ivl, f_dom)]
            } else {
                certified_overlap_subintervals(
                    k,
                    &surf,
                    &f_dom,
                    &f_box,
                    &f_vert_pts,
                    curve,
                    &ivl,
                    etol,
                )?
            };
            if subregions.is_empty() {
                continue;
            }
            k.check_cancelled(OP)?;
            for (c_ivl, s_dom) in subregions {
                let solutions = if let Some((patch_surf, patch_dom)) =
                    extract_local_bspline_patch(&surf, &surf_nat_dom, &s_dom)?
                {
                    patch_surf.global_curve_intersect(
                        k,
                        [
                            InteriorContactOperand::Curve(curve.natural_interval()),
                            InteriorContactOperand::Surface(patch_dom),
                        ],
                        &patch_dom,
                        curve,
                        &c_ivl,
                        etol,
                    )?
                } else {
                    surf.global_curve_intersect(
                        k,
                        [
                            InteriorContactOperand::Curve(curve.natural_interval()),
                            InteriorContactOperand::Surface(surf_nat_dom),
                        ],
                        &s_dom,
                        curve,
                        &c_ivl,
                        etol,
                    )?
                };
                for sol in solutions.as_slice() {
                    let params: Vec<f64> = if sol.solution_type == SolutionType::RangeOfValues {
                        range_subinterval_midpoints(
                            k,
                            curve,
                            sol.start.param(0)?,
                            sol.end.param(0)?,
                            &boundary_edges,
                            etol,
                        )?
                    } else {
                        vec![sol.start.param(0)?]
                    };
                    for t in params {
                        let pt = curve.evaluate_point(k, t)?;
                        if !f_box.contains_point(pt, 2.0 * etol)
                            || point_clears_implicit(
                                implicit_only.as_ref(),
                                pt,
                                2.0 * etol + implicit_err,
                            )
                        {
                            continue;
                        }
                        if sol.solution_type != SolutionType::RangeOfValues
                            && f_vert_pts
                                .iter()
                                .any(|&(vp, vt)| pt.distance(vp) <= 2.0 * (vt.max(etol) + etol))
                        {
                            continue;
                        }
                        let mut pc = PointClassification::new(classify_tol);
                        if let Some(uv) = point_3d_classify_at(
                            k,
                            b,
                            face,
                            pt,
                            classify_tol,
                            true,
                            &mut pc,
                            Point3dClassifyOptions::default(),
                        )? {
                            if pc.point_class() == PointClassType::Face
                                && surf.evaluate_point(k, uv)?.distance(pt) <= etol
                            {
                                return Err(SolidError::blend(
                                    OP,
                                    BlendFailure::Defect {
                                        why:
                                            "the blend face touches another edge in its interior, \
                                              leaving a non-manifold solid",
                                    },
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod stitch_identity_tests {
    use super::*;
    use crate::blend::fillet_executive::p3::{FaceConstructionAccess, FaceStitchAccess};
    use crate::math::Point3;

    #[test]
    fn both_stitch_sites_reject_a_foreign_notification_domain() {
        let mut owner = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut owner,
            Point3::ZERO,
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        let mut session = FilletSession::new(&mut owner, &mut target).unwrap();
        session.objects.faces_new_brep(&mut owner).unwrap();
        let before_records = session.objects.notification_records.len();
        let before_key = session.objects.target.key();
        let mut foreign = Kernel::default();
        let other =
            crate::primitive::api_primitives::create_box(&mut foreign, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        assert_eq!(
            other.notify_serial(),
            session.objects.target.notify_serial()
        );
        let tolerance = session.objects.target.tolerance();
        let target = FilletObject::Body(FilletBody::Target);
        assert!(FinishAccess(&mut session.objects)
            .finish_do_stitching(&mut foreign, target, tolerance, StitchSettings::default(),)
            .is_err());
        assert!(session
            .objects
            .stitch_body(&mut foreign, FilletObject::IntermediateBrep, tolerance,)
            .is_err());
        assert_eq!(session.objects.notification_records.len(), before_records);
        assert_eq!(session.objects.target.key(), before_key);
        assert!(session.objects.intermediate.is_some());
        assert_eq!(
            owner
                .context
                .issued_brep_serial(session.objects.target.notify_identity_slot()),
            Some(session.objects.target_serial)
        );
    }

    #[test]
    fn range_subinterval_midpoints_isolates_narrow_end_overlap() {
        use crate::curve::curve::{Curve, CurveKind};
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::math::Vec3;

        let k = Kernel::default();
        // A line along x in [0, 100] that crosses a face boundary edge at x = 2.0.
        // Fixed fractions (0.25, 0.5, 0.75) would all land in (2, 100) and miss [0, 2];
        // exact boundary splitting isolates the [0, 2] sub-interval midpoint at x = 1.0.
        let probe = Curve::new(CurveKind::Line(Line::infinite(
            Point3::ZERO,
            Vec3::X,
            3,
            false,
        )));
        let boundary = Curve::new(CurveKind::Line(Line::infinite(
            Point3::new(2.0, -5.0, 0.0),
            Vec3::Y,
            3,
            false,
        )));
        let mids = range_subinterval_midpoints(
            &k,
            &probe,
            0.0,
            100.0,
            &[(boundary, Extent1d::from_min_max(0.0, 10.0), 1e-6)],
            1e-6,
        )
        .unwrap();
        assert_eq!(mids.len(), 2);
        assert!((mids[0] - 1.0).abs() < 1e-9, "got {mids:?}");
        assert!((mids[1] - 51.0).abs() < 1e-9, "got {mids:?}");
    }

    #[test]
    fn certified_overlap_prunes_shared_vertex_and_keeps_interior_hit() {
        use crate::curve::curve::{Curve, CurveKind};
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::geom::extent2d::Extent2d;
        use crate::geom::extent3d::Extent3d;
        use crate::math::Vec3;
        use crate::nurbs::b_spline_surface::p1::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::surface::Surface;

        let k = Kernel::default();
        // Bilinear B-spline patch [0, 10] x [0, 10] in z = 0, u in [0, 1], v in [0, 1].
        let nurb = NurbSurface::new(
            vec![
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(0.0, 10.0, 0.0, NOW),
                ],
                vec![
                    CPoint::new(10.0, 0.0, 0.0, NOW),
                    CPoint::new(10.0, 10.0, 0.0, NOW),
                ],
            ],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let surf = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let f_dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let f_box = Extent3d::from_bounds(0.0, 0.0, 0.0, 10.0, 10.0, 0.0);
        let verts = [
            (Vec3::new(0.0, 0.0, 0.0), 1e-6),
            (Vec3::new(10.0, 0.0, 0.0), 1e-6),
            (Vec3::new(10.0, 10.0, 0.0), 1e-6),
            (Vec3::new(0.0, 10.0, 0.0), 1e-6),
        ];

        // 1. Outward line leaving shared corner vertex (0, 0, 0) along -X must be pruned completely.
        let leaving = Curve::new(CurveKind::Line(Line::infinite(
            Point3::ZERO,
            -Vec3::X,
            3,
            false,
        )));
        let out_subs = certified_overlap_subintervals(
            &k,
            &surf,
            &f_dom,
            &f_box,
            &verts,
            &leaving,
            &Extent1d::from_min_max(0.0, 5.0),
            1e-6,
        )
        .unwrap();
        assert!(out_subs.is_empty(), "expected empty, got {out_subs:?}");

        // 2. Interior piercing line at (5, 5, -2..+2) must survive in a tight sub-domain and
        //    extract an exact local sub-patch that still intersects at z = 0 (t = 2).
        let piercing = Curve::new(CurveKind::Line(Line::infinite(
            Point3::new(5.0, 5.0, -2.0),
            Vec3::Z,
            3,
            false,
        )));
        let hit_subs = certified_overlap_subintervals(
            &k,
            &surf,
            &f_dom,
            &f_box,
            &verts,
            &piercing,
            &Extent1d::from_min_max(0.0, 4.0),
            1e-6,
        )
        .unwrap();
        assert!(!hit_subs.is_empty(), "interior piercing line must survive");
        let (c_ivl, s_dom) = hit_subs[0];
        let (patch_surf, patch_dom) = extract_local_bspline_patch(&surf, &f_dom, &s_dom)
            .unwrap()
            .expect("interior hit should extract a strict local sub-patch");
        let sols = patch_surf
            .global_curve_intersect(
                &k,
                [
                    InteriorContactOperand::Curve(piercing.natural_interval()),
                    InteriorContactOperand::Surface(patch_dom),
                ],
                &patch_dom,
                &piercing,
                &c_ivl,
                1e-6,
            )
            .unwrap();
        assert_eq!(sols.as_slice().len(), 1, "expected 1 hit, got {sols:?}");
        let hit_pt = piercing
            .evaluate_point(&k, sols.as_slice()[0].start.param(0).unwrap())
            .unwrap();
        assert!(
            hit_pt.distance(Vec3::new(5.0, 5.0, 0.0)) < 1e-6,
            "got {hit_pt:?}"
        );
    }

    #[test]
    fn analytic_line_cylinder_contacts_handles_tangent_piercing_and_ruling() {
        use crate::math::Vec3;

        let origin = Vec3::ZERO;
        let axis = Vec3::Z;
        let radius = 1.0;
        let tol = 1e-6;

        // 1. Ruling parallel to axis returns None (falls back to general RangeOfValues).
        assert!(analytic_line_cylinder_contacts(
            origin,
            axis,
            radius,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 5.0),
            tol
        )
        .is_none());

        // 2. Tangent line leaving (1, 0, 0) at a shallow angle returns only the tangency point.
        let tangent = analytic_line_cylinder_contacts(
            origin,
            axis,
            radius,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.1, 2.0),
            tol,
        )
        .unwrap();
        assert_eq!(tangent.len(), 1);
        assert!(tangent[0].distance(Vec3::new(1.0, 0.0, 0.0)) < 1e-9);

        // 3. Transversal piercing line returns both exact crossings.
        let pierced = analytic_line_cylinder_contacts(
            origin,
            axis,
            radius,
            Vec3::new(-2.0, 0.0, 1.0),
            Vec3::new(2.0, 0.0, 1.0),
            tol,
        )
        .unwrap();
        assert_eq!(pierced.len(), 2);
        assert!(pierced[0].distance(Vec3::new(-1.0, 0.0, 1.0)) < 1e-9);
        assert!(pierced[1].distance(Vec3::new(1.0, 0.0, 1.0)) < 1e-9);

        // 4. Exterior non-touching line returns empty.
        let missed = analytic_line_cylinder_contacts(
            origin,
            axis,
            radius,
            Vec3::new(2.0, -1.0, 0.0),
            Vec3::new(2.0, 1.0, 0.0),
            tol,
        )
        .unwrap();
        assert!(missed.is_empty());
    }
}

/// WR-661: which open results the orientation's pass-over keeps. A box opened by removing
/// faces stands for a result the stitch left open.
#[cfg(test)]
mod open_input_tests {
    use super::*;
    use crate::math::Point3;
    use crate::topology::FaceId;

    fn open(k: &mut Kernel, b: &mut Brep, face: FaceId) {
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        crate::topology::brep::p5::remove_faces(k, b, true, &[face]).unwrap();
        b.set_editing_enabled(editing);
    }

    /// A face of `b` that shares no edge with `face` (the opposite face of a box).
    fn opposite(b: &Brep, face: FaceId) -> FaceId {
        let edges = crate::topology::face::p4::edges(b, face, None, false, None).unwrap();
        p1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                f != face
                    && crate::topology::face::p4::edges(b, f, None, false, None)
                        .unwrap()
                        .iter()
                        .all(|e| !edges.contains(e))
            })
            .unwrap()
    }

    fn a_box(k: &mut Kernel) -> Brep {
        crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap()
    }

    /// A closed input has no boundary: a result the fillet left open is never kept.
    #[test]
    fn a_closed_input_left_open_is_refused() {
        let mut k = Kernel::default();
        let mut b = a_box(&mut k);
        let input = OpenInput::capture(&b).unwrap();
        assert!(input.boundary.is_empty());
        let face = p1::faces(&b, None).unwrap()[0];
        open(&mut k, &mut b, face);
        assert!(!input.keeps_open_result(&mut k, &mut b).unwrap());
    }

    /// An open input whose result keeps its boundary and passes the level-2 check is kept;
    /// one that gained a boundary elsewhere is not, even though it is still level-2 clean.
    #[test]
    fn an_open_input_is_kept_only_with_its_boundary() {
        let mut k = Kernel::default();
        let mut b = a_box(&mut k);
        let top = p1::faces(&b, None).unwrap()[0];
        let bottom = opposite(&b, top);
        open(&mut k, &mut b, top);
        let input = OpenInput::capture(&b).unwrap();
        assert_eq!(input.boundary.len(), 4);
        let lines = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut b,
            crate::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap()
        .lines();
        assert!(lines.is_empty(), "{lines:?}");
        assert!(input.keeps_open_result(&mut k, &mut b).unwrap());
        // the opposite face's edges become boundary, and their ends lie nowhere on the
        // input's boundary. The input's faces are cleared, as if the fillet had made
        // every face, so that only the end rule can refuse (the edges also run off the
        // boundary along input faces, which `a_tube_missing_a_side_is_refused` covers).
        let mut input = input;
        input.faces.clear();
        open(&mut k, &mut b, bottom);
        let lines = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut b,
            crate::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap()
        .lines();
        assert!(lines.is_empty(), "{lines:?}");
        assert!(!input.keeps_open_result(&mut k, &mut b).unwrap());
    }

    /// A tube: a box without two opposite faces.
    fn a_tube(k: &mut Kernel) -> Brep {
        let mut b = a_box(k);
        let top = p1::faces(&b, None).unwrap()[0];
        let bottom = opposite(&b, top);
        open(k, &mut b, top);
        open(k, &mut b, bottom);
        b
    }

    /// A seam the stitch left open within the tolerance is refused, even where the
    /// fillet made both faces: a tube with one side unstitched has its boundary's ends all
    /// on the tube's rims, and passes the level-2 check, but the side's two long edges
    /// each lie on a neighbour's. The input's faces are cleared here, as if the fillet
    /// had made every face, so that only the seam rule can refuse.
    #[test]
    fn an_open_seam_is_refused() {
        let mut k = Kernel::default();
        let mut b = a_tube(&mut k);
        let mut input = OpenInput::capture(&b).unwrap();
        assert_eq!(input.boundary.len(), 8);
        assert!(input.keeps_open_result(&mut k, &mut b).unwrap());
        input.faces.clear();
        let side = p1::faces(&b, None).unwrap()[0];
        crate::topology::brep::p7::unstitch(&mut k, &mut b, Some(&[side])).unwrap();
        let (lamina, _) = boundary_of(&b).unwrap();
        assert_eq!(lamina.len(), 12, "the rims and both sides of the two seams");
        let lines = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut b,
            crate::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap()
        .lines();
        assert!(lines.is_empty(), "{lines:?}");
        assert!(!input.keeps_open_result(&mut k, &mut b).unwrap());
    }

    /// An open result whose boundary moved along an input face is refused, however wide
    /// the gap: a tube missing one side face (a gap of the whole side, 10 or 20 wide,
    /// far beyond any stitch tolerance) has every boundary end on the tube's rims, no
    /// two boundary edges on each other, and passes the level-2 check. Its two new
    /// boundary edges lie on the input's side faces and run across, not along, the rims.
    /// Were those faces made by the fillet, the result would be kept: the input-face
    /// rule is what refuses it.
    #[test]
    fn a_tube_missing_a_side_is_refused() {
        let mut k = Kernel::default();
        let mut b = a_tube(&mut k);
        let mut input = OpenInput::capture(&b).unwrap();
        let side = p1::faces(&b, None).unwrap()[0];
        open(&mut k, &mut b, side);
        let (lamina, _) = boundary_of(&b).unwrap();
        assert_eq!(lamina.len(), 8, "six rim edges and the two side edges");
        assert_eq!(p1::faces(&b, None).unwrap().len(), 3);
        let lines = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut b,
            crate::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap()
        .lines();
        assert!(lines.is_empty(), "{lines:?}");
        assert!(!input.keeps_open_result(&mut k, &mut b).unwrap());
        input.faces.clear();
        assert!(input.keeps_open_result(&mut k, &mut b).unwrap());
    }

    /// An open cylinder: its two rims are closed edges, both ends at one vertex.
    fn a_round_tube(k: &mut Kernel) -> Brep {
        let mut b =
            crate::primitive::api_primitives::create_cylinder(k, Point3::ZERO, 15.0, 10.0).unwrap();
        let cap = p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                crate::topology::face::p4::edges(&b, f, None, false, None)
                    .unwrap()
                    .len()
                    == 1
            })
            .unwrap();
        let other = opposite(&b, cap);
        open(k, &mut b, cap);
        open(k, &mut b, other);
        b
    }

    /// core#3429: an untouched closed rim cannot be certified along a boundary piece, but
    /// it is the input's own edge, so the result is kept. The same edge id whose curve is
    /// no longer the input's is checked, and refused.
    #[test]
    fn an_untouched_closed_rim_is_kept_and_a_moved_one_refused() {
        let mut k = Kernel::default();
        let mut b = a_round_tube(&mut k);
        let input = OpenInput::capture(&b).unwrap();
        assert_eq!(input.boundary.len(), 2);
        assert!(input.keeps_open_result(&mut k, &mut b).unwrap());
        let mut moved = input.clone();
        let shift = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::new(0.0, 0.0, 1.0),
            crate::math::Vec3::new(1.0, 0.0, 0.0),
            crate::math::Vec3::new(0.0, 1.0, 0.0),
        );
        moved.boundary[0].0.transform(&k, &shift, None).unwrap();
        assert!(!moved.keeps_open_result(&mut k, &mut b).unwrap());
    }

    /// A cubic through the straight boundary piece's two ends and its middle point that
    /// leaves it in between, `(t, 16 t (t - 1/2) (t - 1), 0)`, 0.75 off at `t = 1/4`
    /// (PR #18402 review): a check of the ends and the middle point would take it as
    /// running along the piece; the certificate does not. The piece itself and a straight
    /// stretch of it are certified.
    #[test]
    fn an_edge_that_leaves_the_boundary_between_samples_is_not_along_it() {
        use crate::curve::curve::Curve;
        use crate::geom::extent1d::Extent1d;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        let k = Kernel::default();
        let cubic = |ys: [f64; 4], x0: f64, x1: f64| {
            let points = ys
                .iter()
                .enumerate()
                .map(|(i, &y)| {
                    let x = x0 + (x1 - x0) * i as f64 / 3.0;
                    crate::nurbs::math::CPoint::from_point(Point3::new(x, y, 0.0))
                })
                .collect();
            let nurb = crate::nurbs::crv_basic::Curve::new(
                points,
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
        };
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let boundary = cubic([0.0; 4], 0.0, 1.0);
        let pieces = [(boundary.clone(), unit, 1e-6)];
        let wiggle = cubic([0.0, 8.0 / 3.0, -8.0 / 3.0, 0.0], 0.0, 1.0);
        // the samples a midpoint rule reads all lie on the piece
        for t in [0.0, 0.5, 1.0] {
            let p = wiggle.evaluate_point(&k, t).unwrap();
            assert!(on_one_of(&k, &pieces, p, 1e-6, false).unwrap(), "t = {t}");
        }
        let off = wiggle.evaluate_point(&k, 0.25).unwrap();
        assert!((off.y - 0.75).abs() < 1e-12, "{off:?}");
        assert!(!runs_along_one_of(&k, &pieces, &wiggle, &unit, 1e-6).unwrap());
        assert!(runs_along_one_of(&k, &pieces, &boundary, &unit, 1e-6).unwrap());
        let stretch = cubic([0.0; 4], 0.25, 0.75);
        assert!(runs_along_one_of(&k, &pieces, &stretch, &unit, 1e-6).unwrap());
    }
}

#[cfg(test)]
mod pre_edit_tests {
    use super::*;
    use crate::math::Point3;

    /// The tail of a fillet notifies every face of the target `PreEdit`, which resets its
    /// rectangular-trim flag to unsure. It seeded the session's records before each face, a
    /// walk over every entity of the target each time, so the tail cost faces × entities: on
    /// a part of a few thousand faces most of a fillet's time. The records are seeded once,
    /// and every face is still notified.
    #[test]
    fn the_pre_edit_tail_seeds_the_records_once_and_notifies_every_face() {
        let mut k = Kernel::default();
        let mut target =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0)
                .unwrap();
        let faces = p1::faces(&target, None).unwrap();
        assert_eq!(faces.len(), 6);
        for &f in &faces {
            target.face_mut(f).unwrap().rectangular_trim = 1;
        }
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        k.work_counters.reset();
        FinishAccess(&mut session.objects)
            .finish_pre_edit_faces(&mut k, FilletObject::Body(FilletBody::Target))
            .unwrap();
        assert_eq!(k.work_counters.target_record_seedings(), 1);
        for &f in &faces {
            assert_eq!(
                session.objects.target.face(f).unwrap().rectangular_trim,
                crate::topology::brep_data::UNSURE,
                "{f:?}"
            );
        }
        // Not the target: refused, as each face's notification refused it.
        assert!(FinishAccess(&mut session.objects)
            .finish_pre_edit_faces(&mut k, FilletObject::IntermediateBrep)
            .is_err());
    }
}

/// A ball that does not fit a face it rolls on (WR-462, tangency-labs/solidcore#1172; since the
/// retirement of `fillet_refuse_ball_not_fitting`, judged by `BallIsRegular`, WR-696): a
/// 60 x 40 x 20 box, its top edge at x = 60 rounded r3. Rounding the unjoined r3 end arc alone on
/// face y = 40 at a radius over 3 is refused before the corners (`BallDoesNotFit`, naming <= 3),
/// while rounding the full 3-edge tangent chain (end arc plus its two perpendicular straight
/// flanking edges on y = 40) at R = 3.1 or 7.0 now builds an exact `TightCorner` bridge
/// (#17346 / solidcore#2546) with closed-form removed volume.
/// (The box's earlier case, an r5 round on the top edge at y = 40 then the r3 round into
/// it, rounded the seam the old corner made between the two rounds; the blend corner ends
/// the r3 round at its smooth vertex instead, so that seam is gone, #2400.)
#[cfg(test)]
mod ball_fit_tests {
    use super::*;
    use crate::blend::fillet_geom::p1::FilletErrorType;
    use crate::error::blend::BlendFailure;
    use crate::geom::global_solver::SolverOperation;
    use crate::math::Point3;
    use crate::topology::{edge, Brep};

    const NO_ROOM: i32 = FilletErrorType::NoRoom as i32;

    fn edge_near(k: &Kernel, b: &Brep, point: [f64; 3]) -> EdgeId {
        let point = Point3::new(point[0], point[1], point[2]);
        let mut nearest = (f64::MAX, None);
        for id in p1::edges(b, None).unwrap() {
            let Some(curve) = edge::curve(b, id).unwrap() else {
                continue;
            };
            let interval = edge::interval(b, id).unwrap();
            let d = curve
                .drop_point(
                    k,
                    &interval,
                    point,
                    None,
                    1e-6,
                    None,
                    SolverOperation::Minimize,
                )
                .unwrap();
            if d.success && d.distance < nearest.0 {
                nearest = (d.distance, Some(id));
            }
        }
        assert!(nearest.0 < 2e-3, "no edge near {point:?}");
        nearest.1.unwrap()
    }

    fn r3_box(k: &mut Kernel) -> Brep {
        let mut body =
            crate::primitive::api_primitives::create_box(k, Point3::ZERO, 60.0, 40.0, 20.0)
                .unwrap();
        let e = edge_near(k, &body, [60.0, 20.0, 20.0]);
        crate::blend::fillet_executive::api::fillet_edges(k, &mut body, &[e], 3.0, 1, 1, 1.0)
            .unwrap();
        body
    }

    /// The executive's error code after rounding only the unjoined r3 end arc on y = 40 at
    /// `radius`, and its result.
    fn end_round_arc_only(radius: f64) -> (i32, Result<()>) {
        let mut k = Kernel::default();
        let mut body = r3_box(&mut k);
        let h = 3.0 * core::f64::consts::FRAC_1_SQRT_2;
        let arc = edge_near(&k, &body, [57.0 + h, 40.0, 17.0 + h]);
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[arc], radius, 1, 1, 1.0)
            .unwrap();
        let result = session.do_fillet(&mut k);
        (session.executive.error.code, result)
    }

    /// The executive's error code after the round of `radius` on the r3 round's end tangent chain
    /// on y = 40, its result, and the resulting body.
    fn end_round_body(radius: f64) -> (i32, Result<()>, Kernel, Brep) {
        let mut k = Kernel::default();
        let mut body = r3_box(&mut k);
        // the r3 round's end arc on y = 40 (about (57, 40, 17)) and the edges tangent to it
        let h = 3.0 * core::f64::consts::FRAC_1_SQRT_2;
        let edges: Vec<_> = [
            [57.0 + h, 40.0, 17.0 + h],
            [30.0, 40.0, 20.0],
            [60.0, 40.0, 8.0],
        ]
        .into_iter()
        .map(|p| edge_near(&k, &body, p))
        .collect();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges, radius, 1, 1, 1.0)
            .unwrap();
        let result = session.do_fillet(&mut k);
        let code = session.executive.error.code;
        drop(session);
        (code, result, k, body)
    }

    fn end_round(radius: f64) -> (i32, Result<()>) {
        let (code, result, _, _) = end_round_body(radius);
        (code, result)
    }

    #[test]
    fn a_ball_that_does_not_fit_is_no_room_before_the_corners() {
        for radius in [3.1, 7.0] {
            let (code, result) = end_round_arc_only(radius);
            eprintln!("r{radius}: code {code} {result:?}");
            let Err(SolidError::FilletRefused { reason, fit, .. }) = result else {
                panic!("r{radius}: {result:?}");
            };
            assert_eq!(reason, Some(NoRoomReason::BallDoesNotFit), "r{radius}");
            assert!(fit.size > 0.0 && fit.size <= 3.0, "r{radius}: {}", fit.size);
            assert_eq!(code, NO_ROOM, "r{radius}: NoRoom");
        }
    }

    #[test]
    fn end_round_chain_past_r3_builds_exact_tight_corner() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
        use crate::topology::brep::p2::is_manifold_solid;
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        use core::f64::consts::PI;

        let vol_before = 60.0 * 40.0 * 20.0 - 40.0 * (1.0 - 0.25 * PI) * 9.0;
        let store = AttributeStore::default();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        for radius in [3.1, 7.0] {
            let (code, result, mut k, mut body) = end_round_body(radius);
            result.unwrap_or_else(|e| panic!("r{radius}: {e:?}"));
            assert_ne!(code, NO_ROOM, "r{radius}");
            assert!(
                check_brep(&mut k, &mut body, CheckLevel::Level2)
                    .unwrap()
                    .lines()
                    .is_empty(),
                "r{radius}: check_brep failed"
            );
            assert!(is_manifold_solid(&body).unwrap(), "r{radius}: not manifold");
            let removed = vol_before - brep_volume(&k, &mut body, 1e-10, &attrs).unwrap();
            let want = (80.0 - 2.0 * radius) * (1.0 - 0.25 * PI) * radius * radius
                + (radius / 3.0) * (radius * radius - 9.0 * (1.0 - 0.25 * PI));
            assert!(
                (removed - want).abs() <= 1e-9 * want,
                "r{radius}: removed {removed:.12} want {want:.12}"
            );
        }
    }

    #[test]
    fn a_ball_that_fits_is_not_refused() {
        let (code, result) = end_round(2.0);
        result.unwrap();
        assert_ne!(code, NO_ROOM);
    }

    /// The executive's generic failure (`FILEXEC_ERR`) is a typed failure with the status,
    /// operation and (no) entity of the bare status it replaced (#13790), the fillet body not
    /// built a step of the executive failing (#19824).
    #[test]
    fn the_generic_failure_is_typed_with_its_status() {
        let e = step_failed();
        assert_eq!(e.blend_failure(), Some(&BlendFailure::ExecutiveStepFailed));
        assert_eq!(e.upstream_status(), Some(1001));
        assert_eq!(e.operation(), OP);
        assert_eq!(e.entity(), None);
        assert_eq!(refusable(&e), Some((OP, 1001, None)));
    }

    /// A session whose corner step could not compute a corner's edges fails as that step, with
    /// its kind, through the executive's failures that only pass it on, and with the generic
    /// failure's status, so the decisions that read the status are the same; any other step's
    /// failure is the generic one.
    #[test]
    fn a_corner_whose_edges_are_not_computed_keeps_its_kind() {
        use crate::error::ErrorKind;
        let corner = || {
            SolidError::blend(
                "blend::fillet_executive::p3",
                BlendFailure::CornerEdgesNotComputed,
            )
        };
        let passed_on = keeping_cause(
            SolidError::blend(
                "blend::fillet_executive::p3",
                BlendFailure::ExecutiveStepFailed,
            ),
            corner(),
        );
        for stage in [corner(), passed_on] {
            let e = keeping_cause(step_failed_in(&stage), stage);
            assert_eq!(e.kind(), ErrorKind::CornerEdgesNotComputed, "{e:?}");
            assert_eq!(e.operation(), OP);
            assert_eq!(refusable(&e), Some((OP, 1001, None)));
            assert!(!e.is_defect() && !e.is_refusal(), "{e:?}");
        }
        let other = SolidError::blend(
            "blend::fillet_executive::p3",
            BlendFailure::ExecutiveStepFailed,
        );
        assert_eq!(
            step_failed_in(&other).blend_failure(),
            Some(&BlendFailure::ExecutiveStepFailed)
        );
    }

    /// A fillet body whose building failed at a stage is not built, as before (the same
    /// failure, status and error info), keeping the executive's failure as its cause, which
    /// keeps the stage's error (#13790): the closed corner of a disc's rim round past its
    /// wall, without the trace reaching its rails (WR-610), whose vertex geometry fails.
    #[test]
    fn a_fillet_body_not_built_keeps_the_executives_failure() {
        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = false;
        let mut body =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 13.0, 2.0)
                .unwrap();
        let rim = p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let interval = edge::interval(&body, e).unwrap();
                let curve = edge::curve(&body, e).unwrap().unwrap();
                (0..=8).all(|i| {
                    let p = curve
                        .evaluate_point(&k, interval.evaluate(f64::from(i) / 8.0))
                        .unwrap();
                    (p.z - 2.0).abs() < 1e-9
                })
            })
            .unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[rim], 2.5, 1, 1, 1.0)
            .unwrap();
        let e = session.do_fillet(&mut k).unwrap_err();
        let info = session.error_info().clone();
        // as before: the session's failure, its status and the corner's note
        let bare = step_failed();
        assert_eq!(e.operation(), OP, "{e:?}");
        assert_eq!(e.blend_failure(), bare.blend_failure(), "{e:?}");
        assert_eq!(e.sm_status(), Some(1001), "{e:?}");
        assert_eq!(refusable(&e), refusable(&bare), "{e:?}");
        assert_eq!(info.code, 3);
        assert_eq!(
            info.comment,
            "Fillet Corner Error: Unable to Compute Geometry"
        );
        // now keeping the executive's failure, which keeps the corner's error
        let executive = e.cause().expect("the executive's failure is kept");
        assert_eq!(
            executive.operation(),
            "blend::fillet_executive::p3",
            "{e:?}"
        );
        assert_eq!(
            executive.blend_failure(),
            Some(&BlendFailure::ExecutiveStepFailed)
        );
        assert_eq!(executive.sm_status(), Some(1001));
        let stage = executive.cause().expect("the stage's error is kept");
        assert!(!stage.is_unported_or_cancelled(), "{stage:?}");
        assert_eq!(
            e.to_string(),
            format!("{bare}; caused by {executive}"),
            "{e:?}"
        );
    }

    /// #13790: the executive's decision on a bare `Upstream` (the WR-696 refusal with a fit
    /// size) treats a typed failure that replaced the `Upstream` alike, and leaves typed
    /// failures that never stood for a status as they are.
    #[test]
    fn typed_failures_that_replaced_an_upstream_status_are_refused_alike() {
        use crate::error::replaced_upstream_samples::{native_failures, replaced_upstream};
        use crate::topology::EdgeId;
        let edge = Some(EntityRef::Edge(EdgeId::from_index(3)));
        // the refusal with a fit size
        let upstream = SolidError::Upstream {
            operation: "intersect::x",
            code: 1001,
            entity: edge,
        };
        assert_eq!(refusable(&upstream), Some(("intersect::x", 1001, edge)));
        for typed in replaced_upstream("intersect::x", 1001, edge) {
            assert_eq!(refusable(&typed), refusable(&upstream), "{typed:?}");
        }
        for native in native_failures("intersect::x", 1001) {
            assert_eq!(refusable(&native), None, "{native:?}");
        }
    }

    /// The chain `do_fillet` returns where a solver finds a vertex's corner missing: the
    /// fillet body not built, the executive's step, the missing corner (as the pyramid's
    /// unsupported apex gives it in `session.rs`), over `root`.
    fn later_failure_over(root: SolidError) -> SolidError {
        let step = keeping_cause(
            SolidError::blend(
                "blend::fillet_executive::p3",
                BlendFailure::ExecutiveStepFailed,
            ),
            root,
        );
        keeping_cause(step_failed(), step)
    }

    fn a_classification_failure() -> SolidError {
        SolidError::InvalidInput {
            operation: "topology::edgeuse::p3",
            reason: "EvaluateBinormal: face without surface",
        }
    }

    /// #19803: the error of a corner's failed classification goes to the root of the later
    /// failure's chain where that root is a solver finding a vertex's corner missing. Every
    /// error in the chain keeps its operation, reason and status; the message gains the
    /// classification's error at its end.
    #[test]
    fn a_classification_error_goes_to_the_root_of_the_later_failure() {
        let missing = SolidError::blend(
            "blend::fillet_executive::session",
            BlendFailure::FilletVertexWithoutCorner,
        );
        assert!(is_missing_corner(&missing));
        let before = later_failure_over(missing);
        let classification = a_classification_failure();
        let after = rooted_in(before.clone(), classification.clone());
        for (was, now) in std::iter::successors(Some(&before), |e| e.cause())
            .zip(std::iter::successors(Some(&after), |e| e.cause()))
        {
            assert_eq!(now.operation(), was.operation());
            assert_eq!(now.blend_failure(), was.blend_failure());
            assert_eq!(now.sm_status(), was.sm_status());
        }
        assert_eq!(after.root_cause(), &classification);
        assert_eq!(
            after
                .cause()
                .and_then(SolidError::cause)
                .and_then(SolidError::cause),
            Some(&classification)
        );
        assert_eq!(
            after.to_string(),
            format!("{before}; caused by {classification}")
        );
    }

    /// #19803: a chain whose root is no record that keeps a cause is returned as it is.
    #[test]
    fn a_classification_error_is_not_kept_under_a_root_that_keeps_none() {
        let root = SolidError::InvalidInput {
            operation: "topology::edgeuse::p3",
            reason: "EvaluateBinormal: face without surface",
        };
        let before = keeping_cause(step_failed(), root);
        let after = rooted_in(
            before.clone(),
            SolidError::blend_missing("blend::blend_corner::setback", "z"),
        );
        assert_eq!(after, before);
        assert_eq!(
            rooted_in(
                SolidError::sm_err("op"),
                SolidError::blend(OP, BlendFailure::CornerRefused)
            ),
            SolidError::sm_err("op")
        );
    }

    /// #19803: a later failure whose root is a record that could keep a cause, but is not
    /// the missing corner (another stage's failure at another edge, the same phrase in
    /// another operation, a missing corner that already keeps a cause), is returned as it
    /// is: nothing ties it to the unsupported vertex.
    #[test]
    fn a_classification_error_is_not_kept_under_an_unrelated_root() {
        let unrelated = [
            SolidError::blend_failed("blend::fillet_geom::p2::srf_srf_intersection", "w"),
            SolidError::blend_missing("blend::fillet_executive::session", "the corner"),
            SolidError::blend_missing(
                "blend::fillet_solver::p1::set_extension_flags",
                "the vertex's corner",
            ),
            keeping_cause(
                SolidError::blend_missing(
                    "blend::fillet_executive::session",
                    "the vertex's corner",
                ),
                SolidError::sm_err("op"),
            ),
            // the same with the cause the session's missing corner now has
            SolidError::blend(
                "blend::fillet_solver::p1::set_extension_flags",
                BlendFailure::FilletVertexWithoutCorner,
            ),
            keeping_cause(
                SolidError::blend(
                    "blend::fillet_executive::session",
                    BlendFailure::FilletVertexWithoutCorner,
                ),
                SolidError::sm_err("op"),
            ),
        ];
        for root in unrelated {
            let before = later_failure_over(root.clone());
            assert_eq!(
                rooted_in(before.clone(), a_classification_failure()),
                before,
                "{root:?}"
            );
            assert_eq!(rooted_in(root.clone(), a_classification_failure()), root);
        }
    }
}
