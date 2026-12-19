//! Rail classification and rollover processing for a fillet solver.
//!
//! Upstream: `source/SMLib/src/SmFilletSolver.cpp` (5714–5822, 7161–7899).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletSolver::test_roll_over`], [`FilletSolver::test_roll_over_with_ops`] | `SmFilletSolver::TestRollOver` |
//! | [`FilletSolver::process_roll_over`], [`FilletSolver::process_roll_over_with_ops`] | `SmFilletSolver::ProcessRollOver` |
//! | [`FilletSolver::end_sections_fit_their_faces_with_ops`] | the fork's `SmFilletSolver::EndSectionsFitTheirFaces` (tangency-labs/smlib `a307480`; `p5/end_sections_fit.rs`) |
//!
//! Deviations: pseudo-B-rep objects use typed arenas and geometry uses the same
//! typed ids as the solver list. Completed mutations survive failures. Only unavailable
//! callees are stubbed; the entire caller continuation is ported, including both
//! full-rollover calls, the segment walk and topology/surface/corner updates.
//! The four-argument classification constructor calls the real `reset`
//! (`intersect.curve_class_p2`), preserving its defaults and source tolerance.
//! Internal short intervals are retained in descending order for refinement.
//! See `p5/recovery.rs` for the bounded segment-walk deviation. No recursion.

use super::p1::{FilletSolver, FilletSolverOps};
use crate::blend::fillet_classification::{FilletClassObject, LegacyClassificationObjects};
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilletBrep, FilletCornerId, FilletCornerType, FilletGeomId, FilletGeomType,
};
use crate::blend::fillet_geom::p3::SplitCorners;
#[cfg(test)]
use crate::curve::curve::p2::OwnerChange;
use crate::error::{ignored, EntityRef, Result, SolidError};
#[cfg(test)]
use crate::geom::object::ObjectRef;
use crate::intersect::curve_class::p1::{CurveClassification, IntervalPosition};
use crate::intersect::curve_class::p2::ResetOptions;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::query::face::p2::{curve_on_classify, CurveOnClassifyObjects};
use crate::surface::surf_of_revolution::SurfOfRevolution;
use crate::topology::{edge, edgeuse::p1 as eu, edgeuse::p2, Brep, EdgeId, EdgeuseId};

#[path = "p5/recovery.rs"]
mod recovery;

#[path = "p5/end_sections_fit.rs"]
mod end_sections_fit;
pub use end_sections_fit::MixedEndRun;

#[path = "p5/rails_fit.rs"]
mod rails_fit;
#[cfg(test)]
pub(crate) use rails_fit::PassedCrossing;
pub use rails_fit::{
    edge_bounds_material, edge_bounds_material_linked, inside_material, is_concave_edge,
    is_knife_edge, RailsFit,
};

const OP: &str = "blend::fillet_solver::p5";

/// Resolve handles used by `TestRollOver`, without assuming the two B-reps' arena
/// indices identify the same objects. Curves returned here must be resolvable by
/// the inherited classification geometry resolver.
pub trait RolloverObjects: CurveOnClassifyObjects<EntityRef> {
    /// Identity of a rail's 3D curve in the pseudo-B-rep.
    fn rail_curve(&self, rail: EdgeId) -> EntityRef;
    /// Identity of the original face's UV curve on the rail edgeuse's mate.
    fn rail_mate_uv_curve(&self, mate: EdgeuseId) -> Option<EntityRef>;
    /// The actual virtual `GetCornerType` result for the specified corner.
    ///
    /// # Errors
    /// A resolver must report an unresolved corner, rather than invent its type.
    fn corner_type(&self, corner: FilletCornerId) -> Result<FilletCornerType>;
}

/// Actual identity and classification services, borrowed only during each classification.
pub trait RailClassificationContext {
    /// Actual retained rail curve identity.
    fn rail_curve(&self, rail: EdgeId) -> FilletClassObject;
    /// Actual retained mate UV identity, when present.
    fn rail_mate_uv_curve(&self, pseudo: &Brep, mate: EdgeuseId) -> Option<FilletClassObject>;
    /// Classify the attached record using the two actual topology domains.
    ///
    /// # Errors
    /// Classifier errors, retaining all partial record writes.
    fn classify(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        pseudo: &Brep,
        face: crate::topology::FaceId,
        class: &mut CurveClassification<FilletClassObject>,
    ) -> Result<()>;
    /// Not the fork's (owner 2026-12-06: overflow builds): whether a concave blend whose rail
    /// runs off its face across convex rims is trimmed by the planar walls beyond them
    /// ([`RailsFit::concave_overflow_trim`]) instead of refused as a concave
    /// overflow. The live session's says what its caller set
    /// (`FilletSession::set_concave_overflow_trim`); on everywhere else.
    fn trims_concave_overflow(&self) -> bool {
        true
    }
    /// The planar cliff closing this rim at the blend's joined endpoint.
    fn continued_cliff(
        &self,
        _vertex: crate::topology::VertexId,
        _rim: EdgeId,
    ) -> Option<crate::topology::FaceId> {
        None
    }

    /// Actual corner kind.
    ///
    /// # Errors
    /// An unresolved corner.
    fn corner_type(&self, corner: FilletCornerId) -> Result<FilletCornerType>;
    /// Whether the corner is one closed blend meeting itself (the fork's `IsClosedJoin()`,
    /// 543d25a, or a closed Turn, #2349: [`FilletCorner::meets_itself`]), and
    /// `IsEndOnEndFace()` (the fork's 53c47b8; WR-697). The default, for a context without
    /// blend corners: neither, and an end on its end face exactly at an Nx1 corner.
    ///
    /// [`FilletCorner::meets_itself`]: crate::blend::fillet_corner::p3::FilletCorner::meets_itself
    ///
    /// # Errors
    /// An unresolved corner.
    fn corner_blend_tests(&self, corner: FilletCornerId) -> Result<(bool, bool)> {
        Ok((false, self.corner_type(corner)? == FilletCornerType::NByOne))
    }
    /// `GetFilletExecutive()->GetFilletCornerOfVertex(vertex)` of the fork's
    /// `EndSectionsFitTheirFaces` (tangency-labs/smlib `a307480`): the corner of a
    /// target vertex.
    ///
    /// # Errors
    /// [`SolidError::Unported`] for a context without an executive.
    fn corner_of_vertex(
        &self,
        vertex: crate::topology::VertexId,
    ) -> Result<Option<FilletCornerId>> {
        let _ = vertex;
        Err(SolidError::unported(
            "SmFilletExecutive::GetFilletCornerOfVertex (fork EndSectionsFitTheirFaces)",
            "blend.fillet_executive_p3",
        ))
    }
    /// `SmFace::CurveOnClassify(TRUE, SmCurveClassification(curve, interval, uv, tol),
    /// TRUE)` of a curve in no body (the fork's end section, tangency-labs/smlib
    /// `a307480`) against target face `face`: its intervals.
    ///
    /// # Errors
    /// [`SolidError::Unported`] for a context without live bodies; the classifier's.
    #[allow(clippy::too_many_arguments)]
    fn classify_free_curve(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        pseudo: &Brep,
        face: crate::topology::FaceId,
        curve: &crate::curve::curve::Curve,
        interval: crate::geom::extent1d::Extent1d,
        uv_curve: Option<&crate::curve::curve::Curve>,
        zone_tol_3d: f64,
    ) -> Result<Vec<crate::intersect::curve_class::p1::CurveInterval<FilletClassObject>>> {
        let _ = (
            k,
            target,
            pseudo,
            face,
            curve,
            interval,
            uv_curve,
            zone_tol_3d,
        );
        Err(SolidError::unported(
            "SmFace::CurveOnClassify of a free curve (fork EndSectionsFitTheirFaces)",
            "blend.fillet_executive_p3",
        ))
    }
    /// The executive's corner table (`m_vFilletCorners`), which the rollover
    /// recovery's `CalcRailIntEdgeuse` reads.
    fn corners(&self) -> CornerLookup<'_>;
    /// Run `f` on the executive's corners as `ProcessRollOver` reaches them (the
    /// corner type, `CalcRailIntEdgeuse`'s table, and `TopologySplit`'s
    /// `GetFilletCornerOfVertex` and `AddFilletVertex`). The default is this
    /// context's [`Self::corner_type`] and [`Self::corners`] without a vertex-corner
    /// map (a caller without an executive).
    ///
    /// # Errors
    /// Those of `f`.
    fn with_split_corners(
        &mut self,
        f: &mut dyn FnMut(&mut dyn SplitCorners) -> Result<()>,
    ) -> Result<()>
    where
        Self: Sized,
    {
        f(&mut ContextCorners(&*self))
    }
}

/// A [`RailClassificationContext`]'s corner type and table as [`SplitCorners`]: no
/// vertex has a corner (`GetFilletCornerOfVertex` is `NULL`).
struct ContextCorners<'c, C>(&'c C);

impl<C: RailClassificationContext> SplitCorners for ContextCorners<'_, C> {
    fn corner_of_vertex(&self, _vertex: crate::topology::VertexId) -> Option<FilletCornerId> {
        None
    }
    fn lookup(&self) -> CornerLookup<'_> {
        self.0.corners()
    }
    fn corner_mut(
        &mut self,
        _id: FilletCornerId,
    ) -> Result<&mut crate::blend::fillet_corner::p3::FilletCorner> {
        Err(SolidError::blend_null_defect(
            OP,
            "a split asked this context for a corner to change: the context maps no vertex to \
             a corner (`corner_of_vertex` is always `None`), and a split changes only the \
             corner of the vertex it ends on",
        ))
    }
    fn corner_type(&self, id: FilletCornerId) -> Result<FilletCornerType> {
        self.0.corner_type(id)
    }
    fn meets_itself(&self, id: FilletCornerId) -> Result<bool> {
        Ok(self.0.corner_blend_tests(id)?.0)
    }
}

struct LegacyRolloverContext<'a, T>(&'a T);
impl<T: RolloverObjects> RailClassificationContext for LegacyRolloverContext<'_, T> {
    fn rail_curve(&self, rail: EdgeId) -> FilletClassObject {
        FilletClassObject::Legacy(self.0.rail_curve(rail))
    }
    fn rail_mate_uv_curve(&self, _: &Brep, mate: EdgeuseId) -> Option<FilletClassObject> {
        self.0
            .rail_mate_uv_curve(mate)
            .map(FilletClassObject::Legacy)
    }
    fn classify(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        _: &Brep,
        face: crate::topology::FaceId,
        class: &mut CurveClassification<FilletClassObject>,
    ) -> Result<()> {
        curve_on_classify(
            k,
            target,
            face,
            &LegacyClassificationObjects(self.0),
            true,
            class,
            true,
            false,
            true,
        )?;
        Ok(())
    }
    fn corner_type(&self, corner: FilletCornerId) -> Result<FilletCornerType> {
        self.0.corner_type(corner)
    }
    /// The legacy entry points hold no executive: an empty corner table.
    fn corners(&self) -> CornerLookup<'_> {
        CornerLookup::default()
    }
}

pub use super::p1::RailOwnership as RolloverOwnership;

impl FilletSolver {
    /// Classify both rails against their original faces, squeeze tiny end
    /// intervals, refine their classifications and process rollover. Iterates a
    /// snapshot of the solver's geometry list, as upstream does. Every entry is
    /// the geometry's actual id in the caller's pseudo-B-rep arena.
    ///
    /// # Errors
    /// Missing rails/curves/mates are invalid inputs (upstream dereferences them).
    /// Classification and unported recovery errors propagate; completed earlier
    /// changes and the caller's adjusted-corner list are retained.
    pub fn test_roll_over(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        objects: &impl RolloverObjects,
        adjusted_corners: &mut Vec<FilletCornerId>,
        ownership: &mut impl RolloverOwnership,
    ) -> Result<()> {
        self.test_roll_over_with_context(
            k,
            target,
            fillets,
            &mut LegacyRolloverContext(objects),
            adjusted_corners,
            ownership,
        )
    }

    /// Classify actual retained rails through a scoped, short-lived geometry provider.
    ///
    /// # Errors
    /// As [`Self::test_roll_over`], preserving attached partial classifications.
    pub fn test_roll_over_with_context(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
        adjusted_corners: &mut Vec<FilletCornerId>,
        ownership: &mut impl RolloverOwnership,
    ) -> Result<()> {
        Self::test_roll_over_with_ops(
            self,
            k,
            target,
            fillets,
            context,
            adjusted_corners,
            ownership,
        )
    }

    /// Classify rails and recover rollover with the actual concrete solver's virtuals.
    /// Existing base entry points delegate to the same implementation.
    ///
    /// # Errors
    /// As [`Self::test_roll_over_with_context`], retaining each mutation before failure.
    pub fn test_roll_over_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
        adjusted_corners: &mut Vec<FilletCornerId>,
        ownership: &mut impl RolloverOwnership,
    ) -> Result<()> {
        let geoms = solver.solver().fillet_geoms();
        for id in geoms {
            for ii in 0..2 {
                let rail = fillets
                    .geom(id)?
                    .rail(ii)
                    .ok_or_else(|| SolidError::invalid_input(OP, "TestRollOver: missing rail"))?;
                let curve = edge::curve(fillets.brep(), rail)?.ok_or_else(|| {
                    SolidError::invalid_input(OP, "TestRollOver: missing rail curve")
                })?;
                let interval = curve.natural_interval();
                let primary = eu::primary_edgeuse(fillets.brep(), rail)?.ok_or_else(|| {
                    SolidError::invalid_input(OP, "TestRollOver: missing primary edgeuse")
                })?;
                let mate = eu::mate(fillets.brep(), primary)?
                    .ok_or_else(|| SolidError::invalid_input(OP, "TestRollOver: missing mate"))?;
                let mut cc = CurveClassification::new(k);
                cc.reset(
                    k,
                    &ResetOptions {
                        curve: Some(context.rail_curve(rail)),
                        interval: Some(interval),
                        uv_curve: context.rail_mate_uv_curve(fillets.brep(), mate),
                        zone_tol_3d: solver.solver().approx_tol_3d,
                        ..ResetOptions::default()
                    },
                )?;
                fillets.fillet_edge_mut(rail)?.set_curve_class(Some(cc));
                let face = fillets.fillet_edge(rail)?.original_face().ok_or_else(|| {
                    SolidError::invalid_input(OP, "TestRollOver: missing original face")
                })?;
                // Install the classification before calling the fallible operation:
                // upstream leaves that object attached even when classification fails.
                fillets.with_rail_classification(rail, |pseudo, cc| {
                    context.classify(k, target, pseudo, face, cc)
                })?;
                match solver.solver().grid_end {
                    Some(grid) => resolve_grid_crossings(k, target, fillets, rail, face, grid)?,
                    None => join_intervals_on_face(fillets, rail)?,
                }
                finish_classification(
                    solver,
                    k,
                    target,
                    fillets,
                    id,
                    ii,
                    rail,
                    &mut MissingClassification,
                )?;
            }
            context.with_split_corners(&mut |corners| {
                Self::process_roll_over_with_ops(
                    solver,
                    k,
                    target,
                    fillets,
                    id,
                    corners,
                    adjusted_corners,
                    ownership,
                )
            })?;
        }
        Ok(())
    }

    /// Not upstream: the pieces of the solver's planned end, after its trace
    /// (`Recovery::apply_end_plan`). A plan is held by its body vertex: the solver's
    /// edge use is turned between the plan and the corner topology, and from there on the
    /// rails run from the solver's vertex 0 to its vertex 1.
    ///
    /// # Errors
    /// Those of the pieces' construction; a defect for a plan at neither vertex of the solver.
    pub fn apply_end_plans_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
        ownership: &mut impl RolloverOwnership,
    ) -> Result<()> {
        for slot in 0..2 {
            let Some(plan) = solver.solver().end_plans.get(slot).cloned().flatten() else {
                continue;
            };
            let end = usize::from(solver.solver().vertex(target, 1)? == Some(plan.at));
            if solver.solver().vertex(target, end)? != Some(plan.at) {
                return Err(SolidError::blend_null_defect(
                    OP,
                    "a planned end is at neither vertex of its solver's edge",
                ));
            }
            // the plan is an End's: its last piece ends at Q and R, a radius past the bound
            let Some(last) = recovery::planned::LastPieceEnd::of_end(solver.solver(), &plan)?
            else {
                continue;
            };
            context.with_split_corners(&mut |corners| {
                recovery::Recovery {
                    solver,
                    k,
                    target,
                    fillets,
                    corners,
                    ownership,
                }
                .apply_end_plan(end, &plan, &last)
            })?;
        }
        Ok(())
    }

    /// Process an existing pair of rail classifications. Blend patches and
    /// single-interval rails that both remain classified need no repair.
    /// `corners` resolves the type of the corner on rail 0's start vertex only when
    /// full rollover is needed; `adjusted_corners` is append-only upstream output.
    ///
    /// # Errors
    /// A missing classification or corner returns `SM_ERR_NULL_POINTER`. Unsupported
    /// full-rollover corner types return `SM_ERR`. Recovery through unavailable
    /// units returns `Unported`; invalid handles are reported by the arena.
    pub fn process_roll_over(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        id: FilletGeomId,
        corners: &mut dyn SplitCorners,
        adjusted_corners: &mut Vec<FilletCornerId>,
        ownership: &mut impl RolloverOwnership,
    ) -> Result<()> {
        Self::process_roll_over_with_ops(
            self,
            k,
            target,
            fillets,
            id,
            corners,
            adjusted_corners,
            ownership,
        )
    }

    /// Process rollover through the actual concrete solver's virtual operations.
    ///
    /// # Errors
    /// As [`Self::process_roll_over`], preserving the original mutation/error order.
    #[allow(clippy::too_many_arguments)]
    pub fn process_roll_over_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        id: FilletGeomId,
        corners: &mut dyn SplitCorners,
        adjusted_corners: &mut Vec<FilletCornerId>,
        ownership: &mut impl RolloverOwnership,
    ) -> Result<()> {
        recovery::Recovery {
            solver,
            k,
            target,
            fillets,
            corners,
            ownership,
        }
        .process(id, adjusted_corners, &mut recovery::Missing)
    }
}

/// The vertex at the end of a pending Join already names the face
/// beyond the grid. Only its common boundary with the current support
/// can carry the crossing. An ambiguous fan gives no such witness, and
/// neither does a Join whose contact lies on that boundary itself: the
/// rail starts on the current support's boundary there, not off it.
fn grid_boundary(
    target: &Brep,
    face: crate::topology::FaceId,
    grid: crate::topology::VertexId,
    join: &crate::blend::fillet_geom::p1::FilletVertex,
) -> Result<Option<EdgeId>> {
    if !join.awaits_grid_rollover {
        return Ok(None);
    }
    let Some(EntityRef::Edgeuse(to)) = join.point_class_object() else {
        return Ok(None);
    };
    let Some(beyond) = eu::face(target, to)? else {
        return Ok(None);
    };
    if face == beyond {
        return Ok(None);
    }
    let mut common = None;
    for side in crate::topology::vertex::edges(target, grid, None)? {
        if edge::edgeuse_of_face(target, side, Some(face))?.is_none()
            || edge::edgeuse_of_face(target, side, Some(beyond))?.is_none()
        {
            continue;
        }
        if common.is_some() {
            return Ok(None);
        }
        common = Some(side);
    }
    if common.is_some() && eu::edge(target, to)? == common {
        return Ok(None);
    }
    Ok(common)
}

/// A pending Join lies on the continuation beyond the grid. The
/// contact, a vertex touch and part of the rail may all be in the
/// seam's zone. Their classification order cannot locate the crossing.
/// Intersect the actual rail with the unique shared seam, bounded by
/// the first run inside this face. Leave hits in the vertex zone to
/// the ordinary rollover checks.
fn resolve_join_crossing(
    k: &Kernel,
    target: &Brep,
    fillets: &mut FilletBrep,
    rail: EdgeId,
    face: crate::topology::FaceId,
    grid: crate::topology::VertexId,
) -> Result<()> {
    use crate::blend::fillet_classification::FilletBody;
    use crate::geom::extent1d::Extent1d;
    use crate::intersect::curve_class::p1::CurveInterval;
    use crate::topology::vertex;
    for at_start in [true, false] {
        let end = if at_start {
            edge::start_vertex(fillets.brep(), rail)?
        } else {
            edge::end_vertex(fillets.brep(), rail)?
        };
        let Some(end) = end else { continue };
        let Some(side) = grid_boundary(target, face, grid, fillets.fillet_vertex(end)?)? else {
            continue;
        };
        let Some(seam) = edge::evaluation_curve(target, side)? else {
            continue;
        };
        let seam_ivl = edge::interval(target, side)?;
        let seam_at_grid = if edge::start_vertex(target, side)? == Some(grid) {
            seam_ivl.min()
        } else {
            seam_ivl.max()
        };
        let intervals = fillets
            .fillet_edge(rail)?
            .curve_class()
            .ok_or_else(|| SolidError::blend_null_defect(OP, JOIN_CLASSIFIED))?
            .intervals();
        // the rail's first stretch inside the face, seen from the Join
        let inside_face =
            |i: &CurveInterval<FilletClassObject>| i.mid.point_class() == PointClassType::Face;
        let inside = if at_start {
            intervals.iter().position(inside_face)
        } else {
            intervals.iter().rposition(inside_face)
        };
        let (Some(inside), Some(first), Some(last)) = (inside, intervals.first(), intervals.last())
        else {
            continue;
        };
        let Some(stretch) = intervals.get(inside) else {
            continue;
        };
        let join = if at_start {
            first.interval.min()
        } else {
            last.interval.max()
        };
        let search = if at_start {
            Extent1d::from_min_max(join, stretch.interval.max())
        } else {
            Extent1d::from_min_max(stretch.interval.min(), join)
        };
        let curve = edge::curve(fillets.brep(), rail)?
            .ok_or_else(|| SolidError::blend_null_defect(OP, "the classified rail has no curve"))?;
        let Some(hit) = crate::curve::curve::p3::local_curve_intersect(
            k,
            curve,
            &search,
            &seam,
            &seam_ivl,
            target.tolerance(),
            join,
            seam_at_grid,
        )?
        else {
            continue;
        };
        let p = vertex::point(target, grid)?;
        let zone = vertex::tolerance(target, grid)?;
        if hit.my_param <= search.min()
            || hit.my_param >= search.max()
            || hit.other_param <= seam_ivl.min()
            || hit.other_param >= seam_ivl.max()
        {
            continue;
        }
        let on_seam = seam.evaluate_point(k, hit.other_param)?;
        let on_rail = curve.evaluate_point(k, hit.my_param)?;
        if on_seam.distance(p).min(on_rail.distance(p)) <= zone {
            let at_join = curve.evaluate_point(k, join)?;
            let separation = at_join.distance(on_seam).min(at_join.distance(on_rail));
            if separation <= 2. * target.tolerance() + hit.deviation {
                continue;
            }
        }
        let at = hit.my_param;
        // A genuine gap between the crossing and the face must
        // survive. Only edge/vertex touches can join the face run.
        if intervals.iter().any(|i| {
            i.mid.point_class() == PointClassType::Unknown
                && if at_start {
                    i.interval.max() > at && i.interval.min() < stretch.interval.max()
                } else {
                    i.interval.min() < at && i.interval.max() > stretch.interval.min()
                }
        }) {
            continue;
        }
        let mut touch = stretch.start;
        let boundary = FilletClassObject::Topology(FilletBody::Target, EntityRef::Edge(side));
        touch.set_class_object(PointClassType::Edge, Some(boundary));
        touch.set_t_param(hit.other_param, false);
        touch.set_pre_snap_param(hit.my_param);
        touch.set_gap_3d(hit.deviation);

        // Replace only the run from the Join through the first face
        // interval. Splitting that whole run also handles an exact hit
        // at a classifier break without making a zero-length interval.
        let mut on = *stretch;
        let mut off = *stretch;
        off.mid.set_class_object(PointClassType::Unknown, None);
        let mut rebuilt = Vec::new();
        if at_start {
            off.interval = Extent1d::from_min_max(join, at);
            off.start = first.start;
            off.start.set_class_object(PointClassType::Unknown, None);
            off.end = touch;
            on.interval = Extent1d::from_min_max(at, stretch.interval.max());
            on.start = touch;
            rebuilt.extend([off, on]);
            rebuilt.extend(intervals.iter().skip(inside + 1).copied());
        } else {
            off.interval = Extent1d::from_min_max(at, join);
            off.end = last.end;
            off.end.set_class_object(PointClassType::Unknown, None);
            off.start = touch;
            on.interval = Extent1d::from_min_max(stretch.interval.min(), at);
            on.end = touch;
            rebuilt.extend(intervals.iter().take(inside).copied());
            rebuilt.extend([on, off]);
        }
        let cc = fillets
            .fillet_edge_mut(rail)?
            .curve_class
            .as_mut()
            .ok_or_else(|| SolidError::blend_null_defect(OP, JOIN_CLASSIFIED))?;
        cc.set_size(k, rebuilt.len())?;
        for (index, interval) in rebuilt.into_iter().enumerate() {
            *cc.at_mut(index)? = interval;
        }
    }
    Ok(())
}

/// A rail can pass the grid obliquely, crossing one of the face's seams
/// farther from the vertex than the rail's and the vertex's summed zones,
/// yet nearer than them, along the rail, to its closest approach. The
/// face query then squeezes the crossing into the vertex touch and leaves
/// the rail nowhere on its face. The near-vertex snap measures the
/// crossing from the vertex itself. Intersect the actual rail with the
/// face's seams at the grid. Restore a single crossing that rule keeps
/// apart: the run off the face ends there and the rest, up to the touch,
/// lies on that seam as the query labels it where it keeps the crossing.
/// The solve proves a contact at the crossing only, and the rail can bow
/// away before the touch without crossing again. The rest is put on the
/// seam only where an enclosure of it, rounding counted, lies in the
/// seam's zone or the grid's ([`Curve::proved_near`]). Otherwise the query's
/// classification stands.
///
/// [`Curve::proved_near`]: crate::curve::curve::Curve::proved_near
fn restore_seam_crossing(
    k: &Kernel,
    target: &Brep,
    fillets: &mut FilletBrep,
    rail: EdgeId,
    face: crate::topology::FaceId,
    grid: crate::topology::VertexId,
) -> Result<()> {
    use crate::blend::fillet_classification::FilletBody;
    use crate::geom::extent1d::Extent1d;
    use crate::topology::vertex;
    let &[a, b] = fillets
        .fillet_edge(rail)?
        .curve_class()
        .ok_or_else(|| SolidError::blend_null_defect(OP, JOIN_CLASSIFIED))?
        .intervals()
    else {
        return Ok(());
    };
    let at_grid = FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(grid));
    if a.mid.point_class() != PointClassType::Unknown
        || b.mid.point_class() != PointClassType::Unknown
        || a.end.point_class() != PointClassType::Vertex
        || a.end.object() != Some(at_grid)
        || b.start.object() != Some(at_grid)
    {
        return Ok(());
    }
    let curve = edge::curve(fillets.brep(), rail)?
        .ok_or_else(|| SolidError::blend_null_defect(OP, "the classified rail has no curve"))?;
    let p = vertex::point(target, grid)?;
    let summed = crate::geom::tol::xsect_tol_3d_from_zones(
        k,
        a.end.src_zone_tol_3d(),
        vertex::tolerance(target, grid)?,
    );
    let touch = a.interval.max();
    let mut restored = None;
    for side in vertex::edges(target, grid, Some(face))? {
        let Some(seam) = edge::evaluation_curve(target, side)? else {
            continue;
        };
        let seam_ivl = edge::interval(target, side)?;
        let seam_at_grid = if edge::start_vertex(target, side)? == Some(grid) {
            seam_ivl.min()
        } else {
            seam_ivl.max()
        };
        for (before, search) in [(true, a.interval), (false, b.interval)] {
            let Some(hit) = crate::curve::curve::p3::local_curve_intersect(
                k,
                curve,
                &search,
                &seam,
                &seam_ivl,
                target.tolerance(),
                touch,
                seam_at_grid,
            )?
            else {
                continue;
            };
            if hit.my_param <= search.min()
                || hit.my_param >= search.max()
                || hit.other_param <= seam_ivl.min()
                || hit.other_param >= seam_ivl.max()
            {
                continue;
            }
            // Overlapping search zones alone do not place a solved
            // intersection on this vertex. Even allowing for the full
            // residual, both evaluations must clear the vertex itself.
            let seam_distance = seam.evaluate_point(k, hit.other_param)?.distance(p);
            let rail_distance = curve.evaluate_point(k, hit.my_param)?.distance(p);
            let clearance = vertex::tolerance(target, grid)? + hit.deviation;
            if !(seam_distance > clearance && rail_distance > clearance) {
                continue;
            }
            // Two such crossings leave no single seam to restore.
            if restored.replace((before, side, hit)).is_some() {
                return Ok(());
            }
        }
    }
    let Some((before, side, hit)) = restored else {
        return Ok(());
    };
    let Some(seam) = edge::evaluation_curve(target, side)? else {
        return Ok(());
    };
    let span = if before {
        Extent1d::from_min_max(hit.my_param, touch)
    } else {
        Extent1d::from_min_max(touch, hit.my_param)
    };
    let seam_zone = crate::geom::tol::xsect_tol_3d_from_zones(
        k,
        a.end.src_zone_tol_3d(),
        edge::tolerance(target, side)?,
    );
    let in_search_zone = curve.evaluate_point(k, hit.my_param)?.distance(p) <= summed
        || seam.evaluate_point(k, hit.other_param)?.distance(p) <= summed;
    let ball = [(p, summed)];
    if !curve.proved_near(
        k,
        &span,
        &seam,
        &edge::interval(target, side)?,
        if in_search_zone {
            target.tolerance()
        } else {
            seam_zone
        },
        if in_search_zone { &[] } else { &ball },
    )? {
        return Ok(());
    }
    let boundary = FilletClassObject::Topology(FilletBody::Target, EntityRef::Edge(side));
    let mut crossing = a.end;
    crossing.set_class_object(PointClassType::Edge, Some(boundary));
    crossing.set_t_param(hit.other_param, false);
    crossing.set_gap_3d(hit.deviation);
    crossing.set_pre_snap_param(hit.my_param);
    let (mut off, mut on) = if before { (a, a) } else { (b, b) };
    on.mid
        .set_class_object(PointClassType::Edge, Some(boundary));
    // Both pieces are checked before the classification changes: a
    // crossing that would make either negative is refused, never swapped.
    let rebuilt = if before {
        off.set_interval_max(hit.my_param)?;
        off.end = crossing;
        on.interval.set_min_max(hit.my_param, touch)?;
        on.start = crossing;
        [off, on, b]
    } else {
        on.interval.set_min_max(touch, hit.my_param)?;
        on.end = crossing;
        off.set_interval_min(hit.my_param)?;
        off.start = crossing;
        [a, on, off]
    };
    let cc = fillets
        .fillet_edge_mut(rail)?
        .curve_class
        .as_mut()
        .ok_or_else(|| SolidError::blend_null_defect(OP, JOIN_CLASSIFIED))?;
    cc.set_size(k, rebuilt.len())?;
    for (index, interval) in rebuilt.into_iter().enumerate() {
        *cc.at_mut(index)? = interval;
    }
    Ok(())
}

fn resolve_grid_crossing(
    target: &Brep,
    fillets: &mut FilletBrep,
    rail: EdgeId,
    face: crate::topology::FaceId,
    grid: crate::topology::VertexId,
) -> Result<()> {
    // At a shallow crossing the classifier reports a vertex touch,
    // a stretch in the edge's zone, then the actual crossing. The
    // pending Join starts on the continuation. Keep the crossing,
    // not the earlier closest approach to the vertex. Only the three
    // intervals at the Join's end are read: the rail can leave its
    // face again toward its other end. The classifier names any edge
    // of the face, and the rollover walk reads tangency and convexity
    // off the edge the crossing names: the stretch and the crossing
    // must both be on the Join's boundary with its continuation
    // ([`grid_boundary`]). A crossing of another edge at the grid is
    // left as classified.
    for (index, v) in [
        edge::start_vertex(fillets.brep(), rail)?,
        edge::end_vertex(fillets.brep(), rail)?,
    ]
    .into_iter()
    .enumerate()
    {
        let Some(v) = v else { continue };
        let Some(boundary) = grid_boundary(target, face, grid, fillets.fillet_vertex(v)?)? else {
            continue;
        };
        let boundary = Some(EntityRef::Edge(boundary));
        let cc = fillets
            .fillet_edge_mut(rail)?
            .curve_class
            .as_mut()
            .ok_or_else(|| SolidError::blend_null_defect(OP, JOIN_CLASSIFIED))?;
        let n = cc.size();
        if n < 3 {
            continue;
        }
        // the Join's interval off the face, the stretch, the first one on it
        let (outer, middle, inner) = if index == 0 {
            (0, 1, 2)
        } else {
            (n - 1, n - 2, n - 3)
        };
        let mid = cc.at(middle)?;
        let (touch, cross, side) = if index == 0 {
            (mid.start, mid.end, IntervalPosition::Start)
        } else {
            (mid.end, mid.start, IntervalPosition::End)
        };
        if cc.at(outer)?.mid.point_class() == PointClassType::Unknown
            && touch.point_class() == PointClassType::Vertex
            && touch
                .object()
                .map(FilletClassObject::target_entity)
                .transpose()?
                == Some(EntityRef::Vertex(grid))
            && mid.mid.point_class() == PointClassType::Edge
            && mid
                .mid
                .object()
                .map(FilletClassObject::target_entity)
                .transpose()?
                == boundary
            && cross.point_class() == PointClassType::Edge
            && cross
                .object()
                .map(FilletClassObject::target_entity)
                .transpose()?
                == boundary
            && cc.at(inner)?.mid.point_class() == PointClassType::Face
        {
            cc.connect_intervals(middle, side, false)?;
            break;
        }
    }
    Ok(())
}

/// At a grid end, the classification the rollover acts on: a single seam crossing the
/// vertex touch hides restored ([`restore_seam_crossing`]), a touch that stands for the
/// Join's crossing outside the vertex's zone solved for ([`resolve_join_crossing`]), a
/// shallow crossing's touch of the grid vertex replaced by its crossing of the edge to the
/// Join's continuation ([`resolve_grid_crossing`]; one of any other edge is left as
/// classified), and the rail's intervals on its face joined ([`join_intervals_on_face`]).
/// `TestRollOver` and the fit check both classify a grid round's rail through it, so the
/// fit judges the crossing the rollover recovers, not the touch.
fn resolve_grid_crossings(
    k: &Kernel,
    target: &Brep,
    fillets: &mut FilletBrep,
    rail: EdgeId,
    face: crate::topology::FaceId,
    grid: crate::topology::VertexId,
) -> Result<()> {
    restore_seam_crossing(k, target, fillets, rail, face, grid)?;
    resolve_join_crossing(k, target, fillets, rail, face, grid)?;
    resolve_grid_crossing(target, fillets, rail, face, grid)?;
    join_intervals_on_face(fillets, rail)
}

/// WR-301 (#485): the rail leaves its face only where it runs outside it. Neighbouring
/// intervals on the face or on its boundary (a rail touching a vertex of the boundary or
/// running along a piece of an edge, as a blend whose setback reaches exactly the rim of
/// a hole does) are joined into one, so the rollover sees only the intervals that leave
/// the face (tangency-labs/smlib `f6ed05a`).
fn join_intervals_on_face(fillets: &mut FilletBrep, rail: EdgeId) -> Result<()> {
    let cc = fillets
        .fillet_edge_mut(rail)?
        .curve_class
        .as_mut()
        .ok_or_else(|| SolidError::blend_null_defect(OP, JOIN_CLASSIFIED))?;
    for index in (1..cc.size()).rev() {
        let this = cc.at(index)?.mid;
        let prev = cc.at(index - 1)?.mid;
        if prev.point_class() == PointClassType::Unknown
            || this.point_class() == PointClassType::Unknown
        {
            continue;
        }
        if prev.point_class() != PointClassType::Face {
            cc.at_mut(index - 1)?.mid = this;
        }
        cc.connect_intervals(index, IntervalPosition::Start, false)?;
    }
    Ok(())
}

/// A rail lost the classification installed on it just before it was classified.
const LENT_CLASSIFICATION: &str = "the rail lost the curve classification installed on it just \
                                   before: `with_rail_classification` lends it in place and \
                                   puts it back";
/// The join found no classification on the rail (`SolidError::blend_null_defect`).
const JOIN_CLASSIFIED: &str = "the join of the rail's intervals on its face found no curve \
                               classification: `test_roll_over` installs it on the rail and \
                               classifies it just before";
/// The connection found no classification on the rail.
const CONNECT_CLASSIFIED: &str = "the connection of the rail's intervals found no curve \
                                  classification: it runs only on a rail `test_roll_over` has \
                                  just classified";
/// The refinement found no classification on the rail.
const REFINE_CLASSIFIED: &str = "the refinement found no curve classification on the rail: \
                                 `test_roll_over` installs it before it refines, and the \
                                 refinement puts back what it takes on every return";
/// The squeeze found no classification on the rail.
const SQUEEZE_CLASSIFIED: &str = "the squeeze of the rail's end intervals found no curve \
                                  classification: `test_roll_over` installs it before it \
                                  squeezes, and connecting intervals keeps it";

trait ClassificationOps {
    fn connect(
        &mut self,
        _k: &Kernel,
        fillets: &mut FilletBrep,
        rail: EdgeId,
        interval: usize,
        at_end: bool,
        allow_removal_of_ends: bool,
    ) -> Result<()> {
        fillets
            .fillet_edge_mut(rail)?
            .curve_class
            .as_mut()
            .ok_or_else(|| SolidError::blend_null_defect(OP, CONNECT_CLASSIFIED))?
            .connect_intervals(
                interval,
                if at_end {
                    IntervalPosition::End
                } else {
                    IntervalPosition::Start
                },
                allow_removal_of_ends,
            )
    }
    fn refine(
        &mut self,
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        _geom: FilletGeomId,
        which: usize,
        rail: EdgeId,
        small: &[usize],
    ) -> Result<()> {
        let mut classification = fillets
            .fillet_edge_mut(rail)?
            .curve_class
            .take()
            .ok_or_else(|| SolidError::blend_null_defect(OP, REFINE_CLASSIFIED))?;
        let result = super::p3::refine_rail_curve_classification_scoped_with_ops(
            solver,
            k,
            target,
            fillets,
            which,
            small,
            rail,
            &mut classification,
        );
        // The classification is detached only to share immutable rail data with
        // the callee; restore its partial writes on every return path.
        fillets.fillet_edge_mut(rail)?.curve_class = Some(classification);
        result
    }
}
struct MissingClassification;
impl ClassificationOps for MissingClassification {}

fn finish_classification(
    solver: &mut dyn FilletSolverOps,
    k: &Kernel,
    target: &mut Brep,
    fillets: &mut FilletBrep,
    geom: FilletGeomId,
    which: usize,
    rail: EdgeId,
    ops: &mut impl ClassificationOps,
) -> Result<()> {
    let small = squeeze_rail(
        k,
        fillets,
        rail,
        solver.solver().approx_tol_3d,
        solver.solver().grid_end.is_some(),
        ops,
    )?;
    // Refinement is warning-only upstream, but retain its completed mutations
    // and propagate an unavailable implementation rather than faking success.
    ignored(ops.refine(solver, k, target, fillets, geom, which, rail, &small))?;
    Ok(())
}

fn squeeze_rail(
    k: &Kernel,
    fillets: &mut FilletBrep,
    rail: EdgeId,
    tolerance: f64,
    on_grid: bool,
    ops: &mut impl ClassificationOps,
) -> Result<Vec<usize>> {
    let count = fillets
        .fillet_edge(rail)?
        .curve_class()
        .ok_or_else(|| SolidError::blend_null_defect(OP, SQUEEZE_CLASSIFIED))?
        .size();
    let mut small = Vec::new();
    if count > 1 {
        // Never remove the only interval on the support when the crossing and end still
        // resolve separately. Decided on both intervals as classified, before either end
        // is squeezed: the short one off the support, squeezed first, would leave this
        // one alone and unprotected, and the classification empty after it.
        let kept = if on_grid && count == 2 {
            sole_support_interval(k, fillets, rail, tolerance)?
        } else {
            None
        };
        for index in (0..count).rev() {
            if kept == Some(index) {
                continue;
            }
            let (start, end) = interval_ends(k, fillets, rail, index)?;
            if start.distance(end) > 50.0 * tolerance {
                continue;
            }
            // A Join solved on the continuation across a grid needs
            // this interval to reach its new support. It is a real piece
            // even if it is shorter than the squeeze threshold.
            let endpoint = if index == 0 {
                edge::start_vertex(fillets.brep(), rail)?
            } else if index == count - 1 {
                edge::end_vertex(fillets.brep(), rail)?
            } else {
                None
            };
            if let Some(v) = endpoint {
                if fillets.fillet_vertex(v)?.awaits_grid_rollover {
                    continue;
                }
            }
            if index == 0 {
                ops.connect(k, fillets, rail, 0, false, true)?;
            } else if index == count - 1 {
                ops.connect(k, fillets, rail, index, true, true)?;
            } else {
                small.push(index);
            }
        }
    }
    Ok(small)
}

/// The rail's points at the ends of its classification's interval `index`.
fn interval_ends(
    k: &Kernel,
    fillets: &FilletBrep,
    rail: EdgeId,
    index: usize,
) -> Result<(crate::math::Point3, crate::math::Point3)> {
    let interval = fillets
        .fillet_edge(rail)?
        .curve_class()
        .ok_or_else(|| SolidError::blend_null_defect(OP, SQUEEZE_CLASSIFIED))?
        .sub_interval(index)?;
    let curve = edge::curve(fillets.brep(), rail)?.ok_or_else(|| {
        SolidError::blend_null_defect(
            OP,
            "the squeeze found no curve on the rail: `test_roll_over` read the rail's \
             curve before it classified the rail, and nothing since removes it",
        )
    })?;
    Ok((
        curve.evaluate_point(k, interval.min())?,
        curve.evaluate_point(k, interval.max())?,
    ))
}

/// Of a rail classified as two intervals, the one on its support where the other is off
/// it (`Unknown`) and its ends lie more than `tolerance` apart: the crossing and the end
/// resolve separately. `None` for any other classification.
fn sole_support_interval(
    k: &Kernel,
    fillets: &FilletBrep,
    rail: EdgeId,
    tolerance: f64,
) -> Result<Option<usize>> {
    let cc = fillets
        .fillet_edge(rail)?
        .curve_class()
        .ok_or_else(|| SolidError::blend_null_defect(OP, SQUEEZE_CLASSIFIED))?;
    if cc.size() != 2 {
        return Ok(None);
    }
    let off =
        |i: usize| -> Result<bool> { Ok(cc.at(i)?.mid.point_class() == PointClassType::Unknown) };
    let index = match (off(0)?, off(1)?) {
        (false, true) => 0,
        (true, false) => 1,
        _ => return Ok(None),
    };
    let (start, end) = interval_ends(k, fillets, rail, index)?;
    Ok((start.distance(end) > tolerance).then_some(index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_geom::p1::{FilletEdge, FilletGeom, FilletVertex};
    use crate::intersect::point_class::PointClassType;
    use crate::math::Vec3;

    /// A corner store resolving only corner types, through `F`; a blend corner (`NByTwo`)
    /// is one closed blend meeting itself.
    struct CornerTypes<F>(F);

    impl<F: Fn(FilletCornerId) -> Result<FilletCornerType>> SplitCorners for CornerTypes<F> {
        fn corner_of_vertex(&self, _: crate::topology::VertexId) -> Option<FilletCornerId> {
            None
        }
        fn lookup(&self) -> CornerLookup<'_> {
            CornerLookup::default()
        }
        fn corner_mut(
            &mut self,
            _: FilletCornerId,
        ) -> Result<&mut crate::blend::fillet_corner::p3::FilletCorner> {
            Err(SolidError::null_pointer(OP))
        }
        fn corner_type(&self, id: FilletCornerId) -> Result<FilletCornerType> {
            (self.0)(id)
        }
        fn meets_itself(&self, id: FilletCornerId) -> Result<bool> {
            Ok((self.0)(id)? == FilletCornerType::NByTwo)
        }
    }

    struct NoOwnership;
    impl RolloverOwnership for NoOwnership {
        fn edge_owner(&self, _: EdgeId) -> Result<(ObjectRef, Option<ObjectRef>)> {
            Err(SolidError::invalid_input(OP, "unexpected owner lookup"))
        }
        fn owner_changed(
            &mut self,
            _: &mut crate::curve::curve::Curve,
            _: OwnerChange,
        ) -> Result<()> {
            Err(SolidError::invalid_input(
                OP,
                "unexpected owner notification",
            ))
        }
    }

    fn classified_rails(k: &Kernel, fb: &mut FilletBrep) -> FilletGeomId {
        let mut geom = FilletGeom::new(k, None, FilletGeomType::Default).unwrap();
        for i in 0..2 {
            let a = fb.brep_mut().add_vertex(Vec3::ZERO).unwrap();
            let b = fb.brep_mut().add_vertex(Vec3::X).unwrap();
            let edge = fb.brep_mut().add_edge(a, b).unwrap();
            let vu = fb
                .brep_mut()
                .add_vertexuse_record(crate::topology::Vertexuse {
                    vertex: Some(a),
                    ..crate::topology::Vertexuse::default()
                })
                .unwrap();
            let eu = fb
                .brep_mut()
                .add_edgeuse_record(crate::topology::Edgeuse {
                    edge: Some(edge),
                    vertexuse: Some(vu),
                    ..crate::topology::Edgeuse::default()
                })
                .unwrap();
            fb.brep_mut().edge_mut(edge).unwrap().edgeuses.push(eu);

            fb.insert_fillet_vertex(a, FilletVertex::new(k, Some(FilletCornerId(42 + i as u32))));
            let mut record = FilletEdge::with_corner(None);
            let mut cc = CurveClassification::new(k);
            cc.set_size(k, 1).unwrap();
            cc.at_mut(0)
                .unwrap()
                .mid
                .set_class_object(PointClassType::Edge, Some(EntityRef::Edge(edge)));
            record.set_indexed_curve_class(Some(&cc)).unwrap();
            fb.insert_fillet_edge(edge, record);
            geom.set_rail(i, Some(edge));
        }
        fb.add_geom(geom)
    }

    #[test]
    fn resolver_is_lazy_and_failure_preserves_caller_output() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let id = classified_rails(&k, &mut fb);
        let mut solver = FilletSolver::new(1e-5, 1e-3, 1e-3);
        let mut target = Brep::new();
        let mut adjusted = vec![FilletCornerId(9), FilletCornerId(9)];
        solver
            .process_roll_over(
                &k,
                &mut target,
                &mut fb,
                id,
                &mut CornerTypes(|_| panic!("known rails must not resolve a corner")),
                &mut adjusted,
                &mut NoOwnership,
            )
            .unwrap();
        let rail = fb.geom(id).unwrap().rail(1).unwrap();
        fb.fillet_edge_mut(rail)
            .unwrap()
            .curve_class
            .as_mut()
            .unwrap()
            .at_mut(0)
            .unwrap()
            .mid
            .set_class_object(PointClassType::Unknown, None);
        let refusal = SolidError::invalid_input(OP, "unresolved corner");
        let result = solver.process_roll_over(
            &k,
            &mut target,
            &mut fb,
            id,
            &mut CornerTypes(|corner| {
                assert_eq!(corner, FilletCornerId(42));
                Err(refusal.clone())
            }),
            &mut adjusted,
            &mut NoOwnership,
        );
        assert_eq!(result, Err(refusal));
        assert_eq!(adjusted, [FilletCornerId(9), FilletCornerId(9)]);
        let result = solver.process_roll_over(
            &k,
            &mut target,
            &mut fb,
            id,
            &mut CornerTypes(|_| Ok(FilletCornerType::NByTwo)),
            &mut adjusted,
            &mut NoOwnership,
        );
        assert_eq!(
            result,
            Err(SolidError::invalid_input(
                "blend::fillet_solver::p3",
                "solver without edge use",
            ))
        );
    }

    /// A rail crossing a side edge that joins both ends of the filleted edge (a loop of two
    /// edges) is judged at the end nearer the crossing only. The filleted edge runs along x
    /// from 0 to 10; a rail beside it at y = 1 that leaves its face at x = 4 and comes back
    /// at x = 6, heading +x, is past neither end, so its run off the face is judged.
    #[test]
    fn a_side_edge_crossing_on_a_loop_of_two_edges_is_judged_at_its_nearer_end() {
        let jets = [(Vec3::ZERO, Vec3::X), (Vec3::new(10.0, 0.0, 0.0), Vec3::X)];
        let both = [0, 1];
        let at = |x: f64| Vec3::new(x, 1.0, 0.0);
        // mid-edge: leaving near the start heading in, coming back near the end heading out
        assert_eq!(
            rails_fit::crossing_end(&both, jets, at(4.0), Vec3::X, true),
            None
        );
        assert_eq!(
            rails_fit::crossing_end(&both, jets, at(6.0), Vec3::X, false),
            None
        );
        // near an end, heading past it: leaving out past the end, coming back in past the start
        assert_eq!(
            rails_fit::crossing_end(&both, jets, at(9.5), Vec3::X, true),
            Some(1)
        );
        assert_eq!(
            rails_fit::crossing_end(&both, jets, at(0.5), Vec3::X, false),
            Some(0)
        );
        // a side edge at one end only: that end, by the heading alone (an end face sloping
        // back over the face is crossed before the end's cross section)
        assert_eq!(
            rails_fit::crossing_end(&[1], jets, at(4.0), Vec3::X, true),
            Some(1)
        );
        assert_eq!(
            rails_fit::crossing_end(&[1], jets, at(4.0), -Vec3::X, true),
            None
        );
        assert_eq!(
            rails_fit::crossing_end(&[], jets, at(9.5), Vec3::X, true),
            None
        );
    }

    /// The radial sector test at a crossing refuses a non-finite dot product, which a
    /// negated convex check would classify as concave and so as material-bounding.
    #[test]
    fn a_non_finite_radial_sector_dot_is_refused_not_concave() {
        assert_eq!(rails_fit::concave_from_dots(0.5, 0.5).ok(), Some(false));
        assert_eq!(rails_fit::concave_from_dots(-0.5, 0.5).ok(), Some(true));
        assert!(rails_fit::concave_from_dots(f64::NAN, 0.5).is_err());
        assert!(rails_fit::concave_from_dots(0.5, f64::NAN).is_err());
        assert!(rails_fit::concave_from_dots(f64::INFINITY, 0.5).is_err());
    }

    /// The short residue a grid round's rail leaves off its face between its closest
    /// approach to the grid vertex and its solved end is skipped only where the boundary
    /// is that grid vertex itself. A distinct vertex inside the grid's zone (an eighth of
    /// the part tolerance away) is a contact of its own: its residue goes on to the
    /// ordinary fit. The rail runs along x from 0 to 1, with a residue a quarter of the
    /// tolerance long at its start or, in the other order, at its end.
    #[test]
    fn only_the_grid_vertex_itself_exempts_a_terminal_residue() {
        use crate::blend::fillet_classification::FilletBody;
        use crate::intersect::curve_class::p1::CurveInterval;
        let k = Kernel::default();
        let mut target = Brep::new();
        let tol = target.tolerance();
        let grids = [
            target.add_vertex(Vec3::ZERO).unwrap(),
            target.add_vertex(Vec3::X).unwrap(),
        ];
        let near = [
            target.add_vertex(Vec3::new(0.125 * tol, 0.0, 0.0)).unwrap(),
            target
                .add_vertex(Vec3::new(1.0 - 0.125 * tol, 0.0, 0.0))
                .unwrap(),
        ];
        let rail: crate::curve::curve::Curve =
            crate::curve::line::Line::from_points(Vec3::ZERO, Vec3::X, 3).into();
        let at = |v| FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(v));
        // a class set with no object reads as Unknown: the face interval names its face
        let face = FilletClassObject::Topology(
            FilletBody::Target,
            EntityRef::Face(crate::topology::FaceId::from_index(0)),
        );
        let residue = |boundary: FilletClassObject, at_end: bool| {
            let cut = if at_end { 1.0 - 0.25 * tol } else { 0.25 * tol };
            let mut cc = CurveClassification::<FilletClassObject>::new(&k);
            cc.set_size(&k, 2).unwrap();
            for (i, (a, b)) in [(0.0, cut), (cut, 1.0)].into_iter().enumerate() {
                let ivl = cc.at_mut(i).unwrap();
                ivl.interval.set_min_max(a, b).unwrap();
                if i != usize::from(at_end) {
                    ivl.mid.set_class_object(PointClassType::Face, Some(face));
                }
            }
            let ivl = cc.at_mut(0).unwrap();
            ivl.end
                .set_class_object(PointClassType::Vertex, Some(boundary));
            let ivl = cc.at_mut(1).unwrap();
            ivl.start
                .set_class_object(PointClassType::Vertex, Some(boundary));
            cc.intervals().to_vec()
        };
        for at_end in [false, true] {
            let j = usize::from(at_end);
            let grid = grids[j];
            let exempt = |intervals: Vec<CurveInterval<FilletClassObject>>, index: usize| {
                rails_fit::grid_end_residue(&k, &target, &rail, &intervals, index, grid).unwrap()
            };
            // control: the grid vertex itself
            assert!(exempt(residue(at(grid), at_end), j), "at_end {at_end}");
            // a distinct vertex inside its zone, or the grid's id in another body
            assert!(!exempt(residue(at(near[j]), at_end), j), "at_end {at_end}");
            let pseudo = FilletClassObject::Topology(FilletBody::Pseudo, EntityRef::Vertex(grid));
            assert!(!exempt(residue(pseudo, at_end), j), "at_end {at_end}");
            // the interval on the face beside it is never a residue
            assert!(!exempt(residue(at(grid), at_end), 1 - j), "at_end {at_end}");
        }
    }

    /// A terminal residue is an interval off the face. With both intervals on the face, the
    /// short one between the grid vertex and the split classified as that vertex is none,
    /// though its neighbour is on the face and it lies within the zone. The rail runs along
    /// x from 0 to 1, split a quarter of the part tolerance from the grid at its start or, in
    /// the other order, at its end. Control: the same short interval off the face is exempt.
    #[test]
    fn an_interval_on_the_face_is_never_a_terminal_residue() {
        use crate::blend::fillet_classification::FilletBody;
        let k = Kernel::default();
        let mut target = Brep::new();
        let tol = target.tolerance();
        let grids = [
            target.add_vertex(Vec3::ZERO).unwrap(),
            target.add_vertex(Vec3::X).unwrap(),
        ];
        let rail: crate::curve::curve::Curve =
            crate::curve::line::Line::from_points(Vec3::ZERO, Vec3::X, 3).into();
        let face = FilletClassObject::Topology(
            FilletBody::Target,
            EntityRef::Face(crate::topology::FaceId::from_index(0)),
        );
        for at_end in [false, true] {
            let j = usize::from(at_end);
            let grid = grids[j];
            let vertex = FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(grid));
            let cut = if at_end { 1.0 - 0.25 * tol } else { 0.25 * tol };
            // interval `j`, at the grid, on the face (`on`) or off it; the other on it
            let exempt = |on: bool| {
                let mut cc = CurveClassification::<FilletClassObject>::new(&k);
                cc.set_size(&k, 2).unwrap();
                for (i, (a, b)) in [(0.0, cut), (cut, 1.0)].into_iter().enumerate() {
                    let ivl = cc.at_mut(i).unwrap();
                    ivl.interval.set_min_max(a, b).unwrap();
                    if on || i != j {
                        ivl.mid.set_class_object(PointClassType::Face, Some(face));
                    }
                }
                let ivl = cc.at_mut(0).unwrap();
                ivl.end
                    .set_class_object(PointClassType::Vertex, Some(vertex));
                let ivl = cc.at_mut(1).unwrap();
                ivl.start
                    .set_class_object(PointClassType::Vertex, Some(vertex));
                let intervals = cc.intervals().to_vec();
                rails_fit::grid_end_residue(&k, &target, &rail, &intervals, j, grid).unwrap()
            };
            // control: off the face, exempt
            assert!(exempt(false), "at_end {at_end}");
            // on the face, beside another on it: no residue
            assert!(!exempt(true), "at_end {at_end}");
        }
    }

    /// A terminal residue is exempt only where its whole interval is proved within the part
    /// tolerance of the grid vertex. In units of the tolerance, the grid at the origin, a
    /// residue from (0, 0.85) through (0.1, 1.2) to (0.2, 0.85) has both ends inside and is
    /// 0.73 long, but its corner is 1.2 from the grid: it goes on to the ordinary fit (its
    /// ends and length exempted it). Control: the same residue bowing only to (0.1, 0.9) is
    /// proved inside and stays exempt. The rail runs on along x on its face; the residue is
    /// at its start or, the rail reversed, at its end.
    #[test]
    fn a_terminal_residue_bowing_out_of_the_grid_zone_is_not_exempt() {
        use crate::blend::fillet_classification::FilletBody;
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        let k = Kernel::default();
        let mut target = Brep::new();
        let tol = target.tolerance();
        let grid = target.add_vertex(Vec3::ZERO).unwrap();
        let at_grid = FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(grid));
        // a class set with no object reads as Unknown: the face interval names its face
        let face = FilletClassObject::Topology(
            FilletBody::Target,
            EntityRef::Face(crate::topology::FaceId::from_index(0)),
        );
        let p = |x: f64, y: f64| Vec3::new(x * tol, y * tol, 0.0);
        // the rail and its two intervals: the residue's two segments, the face's one
        let residue = |mut points: [Vec3; 4], at_end: bool| {
            if at_end {
                points.reverse();
            }
            let mut segments: Vec<BSplineCurve> = points
                .windows(2)
                .map(|w| BSplineCurve::create_line_segment(3, w[0], w[1]).unwrap())
                .collect();
            let (joined, breaks) =
                BSplineCurve::create_by_joining_with_breaks(&mut segments, None).unwrap();
            let cut = breaks[if at_end { 1 } else { 2 }];
            let pieces = [(breaks[0], cut), (cut, breaks[3])];
            let mut cc = CurveClassification::<FilletClassObject>::new(&k);
            cc.set_size(&k, 2).unwrap();
            for (i, (a, b)) in pieces.into_iter().enumerate() {
                let ivl = cc.at_mut(i).unwrap();
                ivl.interval.set_min_max(a, b).unwrap();
                if i != usize::from(at_end) {
                    ivl.mid.set_class_object(PointClassType::Face, Some(face));
                }
            }
            let ivl = cc.at_mut(0).unwrap();
            ivl.end
                .set_class_object(PointClassType::Vertex, Some(at_grid));
            let ivl = cc.at_mut(1).unwrap();
            ivl.start
                .set_class_object(PointClassType::Vertex, Some(at_grid));
            (Curve::from(joined), cc.intervals().to_vec())
        };
        for at_end in [false, true] {
            let j = usize::from(at_end);
            let exempt = |bow: f64| {
                let (rail, intervals) = residue(
                    [
                        p(0.0, 0.85),
                        p(0.1, bow),
                        p(0.2, 0.85),
                        Vec3::new(1.0, 0.85 * tol, 0.0),
                    ],
                    at_end,
                );
                // the residue's ends are inside and it is short, whichever way it bows
                let ivl = &intervals[j].interval;
                for t in [ivl.min(), ivl.max()] {
                    assert!(rail.evaluate_point(&k, t).unwrap().length() < 0.9 * tol);
                }
                let length = rail.length(&k, ivl, crate::math::EFF_ZERO).unwrap();
                assert!(length < 0.75 * tol);
                rails_fit::grid_end_residue(&k, &target, &rail, &intervals, j, grid).unwrap()
            };
            // its corner outside the zone: left to the ordinary fit
            assert!(!exempt(1.2), "at_end {at_end}");
            // control: wholly inside the zone, exempt
            assert!(exempt(0.9), "at_end {at_end}");

            // The chord already consumes the tolerance. A nonzero bend makes
            // the two legs longer even if each rounds to half the tolerance.
            let (rail, intervals) = residue(
                [
                    p(-0.5, 0.),
                    p(0., crate::math::det::powi(2.0, -30)),
                    p(0.5, 0.),
                    p(2., 0.),
                ],
                at_end,
            );
            assert!(
                !rails_fit::grid_end_residue(&k, &target, &rail, &intervals, j, grid).unwrap(),
                "at_end {at_end}"
            );
        }
    }

    /// A rail crosses the seam along x of a unit box's bottom face (its face, the grid at
    /// the origin) 50 units `u` from the grid and runs straight on to touch the grid 1 along
    /// x and `lift` above the face. The zones: the rail's and the seam's 0.5, the grid's
    /// 1.5, so 1 about the seam and 2 about the grid. Lifted 0.5, the run from the crossing
    /// to the touch lies in the seam's zone: it is put on the seam and the rail is on its
    /// face (control). Lifted 1.5, the crossing is on the seam and the touch 1.8 from the
    /// grid, but the run between them leaves both zones (1.1 above the seam 13 from the
    /// grid): the query's classification stands, the rail off its face. The rail runs
    /// either way, its crossing before or after the touch.
    #[test]
    fn a_restored_seam_run_is_put_on_the_seam_only_where_proved_in_its_zone() {
        use crate::blend::fillet_classification::FilletBody;
        use crate::curve::curve::Curve;
        use crate::intersect::curve_class::p1::CurveInterval;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::vertex;
        let u = 1e-3;
        let mut k = Kernel::default();
        let mut target = create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let grid = target
            .vertices()
            .ids()
            .find(|&v| vertex::point(&target, v).unwrap().length() < 1e-12)
            .unwrap();
        let toward = |end: Vec3| {
            vertex::edges(&target, grid, None)
                .unwrap()
                .into_iter()
                .find(|&e| {
                    let far = edge::other_vertex(&target, e, Some(grid)).unwrap();
                    vertex::point(&target, far.unwrap()).unwrap().distance(end) < 1e-12
                })
                .unwrap()
        };
        let (seam, side) = (toward(Vec3::X), toward(Vec3::Y));
        let side_faces = edge::faces(&target, side, None).unwrap();
        let face = edge::faces(&target, seam, None)
            .unwrap()
            .into_iter()
            .find(|f| side_faces.contains(f))
            .unwrap();
        target.vertex_mut(grid).unwrap().tolerance = 1.5 * u;
        target.edge_mut(seam).unwrap().tolerance = 0.5 * u;
        let at_grid = FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(grid));
        let crossing = Vec3::new(50.0 * u, 0.0, 0.0);
        // the rail, its touch's parameter, the query's classification, and the one
        // `TestRollOver` goes on with: the restore, then the join on the face
        let run = |lift: f64, at_end: bool| {
            let touch = Vec3::new(u, 0.0, lift * u);
            // straight through the crossing and the touch, a little past it, then away
            let along = touch - crossing;
            let mut points = [
                crossing - along * (10.0 / 49.0),
                touch + along * (0.5 / 49.0),
                Vec3::new(-3.0 * u, 0.0, 3.0 * u),
            ];
            if at_end {
                points.reverse();
            }
            let mut segments: Vec<BSplineCurve> = points
                .windows(2)
                .map(|w| BSplineCurve::create_line_segment(3, w[0], w[1]).unwrap())
                .collect();
            let (joined, breaks) =
                BSplineCurve::create_by_joining_with_breaks(&mut segments, None).unwrap();
            let curve = Curve::from(joined);
            // the touch inside the straight segment, which the curve runs uniformly
            let (from, to, piece) = if at_end {
                (points[1], points[2], 1)
            } else {
                (points[0], points[1], 0)
            };
            let f = (touch - from).length() / (to - from).length();
            let at_touch = breaks[piece] + f * (breaks[piece + 1] - breaks[piece]);
            let mut cc = CurveClassification::<FilletClassObject>::new(&k);
            cc.set_size(&k, 2).unwrap();
            let pieces = [(breaks[0], at_touch), (at_touch, breaks[2])];
            for (i, (lo, hi)) in pieces.into_iter().enumerate() {
                let ivl = cc.at_mut(i).unwrap();
                ivl.interval.set_min_max(lo, hi).unwrap();
            }
            let ivl = cc.at_mut(0).unwrap();
            ivl.end
                .set_class_object(PointClassType::Vertex, Some(at_grid));
            ivl.end.set_src_zone_tol_3d(0.5 * u);
            let ivl = cc.at_mut(1).unwrap();
            ivl.start
                .set_class_object(PointClassType::Vertex, Some(at_grid));
            let classified = cc.intervals().to_vec();
            let mut fb = FilletBrep::new();
            let a = fb.brep_mut().add_vertex(points[0]).unwrap();
            let b = fb.brep_mut().add_vertex(points[2]).unwrap();
            let rail = fb.brep_mut().add_edge(a, b).unwrap();
            fb.brep_mut().edge_mut(rail).unwrap().curve = Some(curve.clone());
            fb.insert_fillet_edge(rail, FilletEdge::with_corner(None));
            fb.fillet_edge_mut(rail).unwrap().set_curve_class(Some(cc));
            restore_seam_crossing(&k, &target, &mut fb, rail, face, grid).unwrap();
            join_intervals_on_face(&mut fb, rail).unwrap();
            let fb_edge = fb.fillet_edge(rail).unwrap();
            let restored = fb_edge.curve_class().unwrap().intervals().to_vec();
            (curve, at_touch, classified, restored)
        };
        // as `rails_fit_their_faces` reads it: any interval not Unknown is on the face
        let on_face = |intervals: &[CurveInterval<FilletClassObject>]| {
            intervals
                .iter()
                .any(|i| i.mid.point_class() != PointClassType::Unknown)
        };
        let boundary = FilletClassObject::Topology(FilletBody::Target, EntityRef::Edge(seam));
        let seam_curve = edge::evaluation_curve(&target, seam).unwrap().unwrap();
        let seam_ivl = edge::interval(&target, seam).unwrap();
        let seam_at_grid = if edge::start_vertex(&target, seam).unwrap() == Some(grid) {
            seam_ivl.min()
        } else {
            seam_ivl.max()
        };
        for at_end in [false, true] {
            // control: the run lies in the seam's zone and is put on the seam
            let (curve, touch, classified, restored) = run(0.5, at_end);
            assert!(!on_face(&classified), "at_end {at_end}");
            assert_eq!(restored.len(), 3, "at_end {at_end}");
            let on = restored[1];
            assert_eq!(
                on.mid.point_class(),
                PointClassType::Edge,
                "at_end {at_end}"
            );
            assert_eq!(on.mid.object(), Some(boundary), "at_end {at_end}");
            let (cross, at) = if at_end {
                (on.interval.max(), on.interval.min())
            } else {
                (on.interval.min(), on.interval.max())
            };
            assert_eq!(at, touch, "at_end {at_end}");
            let cross = curve.evaluate_point(&k, cross).unwrap();
            assert!(cross.distance(crossing) < 1e-9, "at_end {at_end}");
            assert!(on_face(&restored), "at_end {at_end}");

            // out of both zones between its ends: the crossing is found as before, but
            // the run is not put on the seam
            let (curve, touch, classified, restored) = run(1.5, at_end);
            let hit = crate::curve::curve::p3::local_curve_intersect(
                &k,
                &curve,
                &classified[usize::from(at_end)].interval,
                &seam_curve,
                &seam_ivl,
                target.tolerance(),
                touch,
                seam_at_grid,
            )
            .unwrap()
            .unwrap();
            let hit = curve.evaluate_point(&k, hit.my_param).unwrap();
            assert!(hit.distance(crossing) < 1e-9, "at_end {at_end}");
            assert_eq!(restored, classified, "at_end {at_end}");
            assert!(!on_face(&restored), "at_end {at_end}");
        }
    }

    /// A curved terminal residue wholly inside the grid's zone is exempt only where its arc
    /// length, not its chord, is within the part tolerance. In units of the tolerance, the
    /// rail is a B-spline arc of radius 0.7 about the grid vertex through 176 degrees in four
    /// equal spans, its control points within 0.8 of the grid. A residue of one span (0.54
    /// long) is exempt; one of two spans (1.08 long, its chord 0.97) is not. The residue is
    /// at the arc's start or its end.
    #[test]
    fn a_curved_terminal_residue_is_exempt_only_when_its_arc_is_short() {
        use crate::blend::fillet_classification::FilletBody;
        use crate::curve::curve::Curve;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        let k = Kernel::default();
        let mut target = Brep::new();
        let tol = target.tolerance();
        let grid = target.add_vertex(Vec3::ZERO).unwrap();
        let at_grid = FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(grid));
        // a class set with no object reads as Unknown: the face interval names its face
        let face = FilletClassObject::Topology(
            FilletBody::Target,
            EntityRef::Face(crate::topology::FaceId::from_index(0)),
        );
        let arc = BSplineCurve::create_circle_segment_min_arcs(
            3,
            &Axis2Placement::IDENTITY,
            0.7 * tol,
            0.0,
            176.0,
            NurbCircleParam::Quadratic,
            4,
        )
        .unwrap();
        let (knots, _) = arc.knots(None).unwrap();
        assert_eq!(knots.len(), 5);
        let rail = Curve::from(arc);
        for at_end in [false, true] {
            let j = usize::from(at_end);
            for (spans, exempt) in [(1, true), (2, false)] {
                let cut = knots[if at_end { 4 - spans } else { spans }];
                let mut cc = CurveClassification::<FilletClassObject>::new(&k);
                cc.set_size(&k, 2).unwrap();
                for (i, (a, b)) in [(knots[0], cut), (cut, knots[4])].into_iter().enumerate() {
                    let ivl = cc.at_mut(i).unwrap();
                    ivl.interval.set_min_max(a, b).unwrap();
                    if i != j {
                        ivl.mid.set_class_object(PointClassType::Face, Some(face));
                    }
                }
                let ivl = cc.at_mut(0).unwrap();
                ivl.end
                    .set_class_object(PointClassType::Vertex, Some(at_grid));
                let ivl = cc.at_mut(1).unwrap();
                ivl.start
                    .set_class_object(PointClassType::Vertex, Some(at_grid));
                let intervals = cc.intervals().to_vec();
                let residue = intervals[j].interval;
                // wholly inside the zone, and its chord within the tolerance
                for (q, _) in rail.piece_hull_points(&residue).unwrap() {
                    assert!(q.length() < 0.8 * tol);
                }
                let ends = [residue.min(), residue.max()];
                let [from, to] = ends.map(|t| rail.evaluate_point(&k, t).unwrap());
                assert!(from.distance(to) < tol);
                let length = rail.length(&k, &residue, crate::math::EFF_ZERO).unwrap();
                assert_eq!(
                    length <= tol,
                    exempt,
                    "at_end {at_end}, {spans} spans: {length}"
                );
                assert_eq!(
                    rails_fit::grid_end_residue(&k, &target, &rail, &intervals, j, grid).unwrap(),
                    exempt,
                    "at_end {at_end}, {spans} spans"
                );
            }
        }
    }

    /// A grid residue at an end of a closed rail of an open edge whose first and last
    /// intervals are both off its face is not skipped: the two are one run across the rail's
    /// seam, judged at its last interval, which the skip would leave unjudged. Controls: the
    /// same residue on an open rail, or on a closed rail on its face at its other end, is
    /// terminal and skipped; a solver with no grid skips nothing. The rail runs along x from 0
    /// to 1, off its face to the middle, with a residue a quarter of the tolerance long at
    /// its end (the grid at x = 1) or, mirrored, at its start (the grid at the origin).
    #[test]
    fn a_grid_residue_in_a_closed_rails_run_across_its_seam_is_not_skipped() {
        use crate::blend::fillet_classification::FilletBody;
        use crate::intersect::curve_class::p1::CurveInterval;
        let k = Kernel::default();
        let mut target = Brep::new();
        let tol = target.tolerance();
        let grid_x = target.add_vertex(Vec3::X).unwrap();
        let grid_o = target.add_vertex(Vec3::ZERO).unwrap();
        let rail: crate::curve::curve::Curve =
            crate::curve::line::Line::from_points(Vec3::ZERO, Vec3::X, 3).into();
        // a class set with no object reads as Unknown: the face interval names its face
        let face = FilletClassObject::Topology(
            FilletBody::Target,
            EntityRef::Face(crate::topology::FaceId::from_index(0)),
        );
        // intervals `(from, to, on the face)`; boundary `touch` is at the grid vertex
        let classified = |pieces: [(f64, f64, bool); 3], touch: usize, grid| {
            let at_grid = FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(grid));
            let mut cc = CurveClassification::<FilletClassObject>::new(&k);
            cc.set_size(&k, 3).unwrap();
            for (i, (a, b, on_face)) in pieces.into_iter().enumerate() {
                let ivl = cc.at_mut(i).unwrap();
                ivl.interval.set_min_max(a, b).unwrap();
                if on_face {
                    ivl.mid.set_class_object(PointClassType::Face, Some(face));
                }
                if i + 1 == touch {
                    ivl.end
                        .set_class_object(PointClassType::Vertex, Some(at_grid));
                }
                if i == touch {
                    ivl.start
                        .set_class_object(PointClassType::Vertex, Some(at_grid));
                }
            }
            cc.intervals().to_vec()
        };
        let (h, r) = (0.5, 0.25 * tol);
        let e = 1.0 - r;
        let ends = classified([(0.0, h, false), (h, e, true), (e, 1.0, false)], 2, grid_x);
        let starts = classified([(0.0, r, false), (r, h, true), (h, 1.0, false)], 1, grid_o);
        for (intervals, j, grid) in [(ends, 2, grid_x), (starts, 0, grid_o)] {
            let skips = |intervals: &[CurveInterval<FilletClassObject>], grid, closed_rail| {
                rails_fit::skips_grid_residue(&k, &target, &rail, intervals, j, grid, closed_rail)
                    .unwrap()
            };
            // control: on an open rail the residue is terminal
            assert!(skips(&intervals, Some(grid), false), "residue {j}");
            // a closed rail's run across its seam is judged whole
            assert!(!skips(&intervals, Some(grid), true), "residue {j}");
            // no grid, no residue
            assert!(!skips(&intervals, None, false), "residue {j}");
            // control: a closed rail on its face at its other end
            let mut on_face = intervals.clone();
            on_face[2 - j]
                .mid
                .set_class_object(PointClassType::Face, Some(face));
            assert!(skips(&on_face, Some(grid), true), "residue {j}");
        }
    }
}
