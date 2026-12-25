//! The pieces of a planned end, made after the solver's trace.
//!
//! Not upstream. The plan (`fillet_executive/session/support_plan.rs`) holds, for one end of
//! the solver, the ball section at each smooth edge the side rail crosses before the End, the
//! two rail ends on the end face and a section past them. The traced geometry is split once
//! a crossing ([`FilletBrep::topology_split`], as the rollover recovery splits it), so there
//! is one piece per pair of faces the balls touch; the piece on the solver's own faces keeps
//! the traced round, and each piece beyond a crossing is built exactly by its class on the
//! face it reaches, between its sections. Every vertex is placed from the plan's section,
//! solved on the piece's supports over their extended domains and checked against the plan's
//! centre: a foot may lie past its face.

use super::{
    caller, edge, get_mut, offset_required, EntityRef, FilletGeomId, FilletGeomType,
    FilletVertexType, OffsetSurface, OffsetSurfaceSlot, PointClassType, Recovery, Result,
    SolidError, Solver, SurfaceId, TsectPnt, VertexId, OP,
};
use crate::blend::fillet_executive::session::support_plan::{EndEvent, EndPlan, Section};
use crate::blend::fillet_geom::p1::FilStatus;
use crate::blend::fillet_solver::p1::FilletSolver;
use crate::intersect::surface_intersector::p1::SrfIndex;
use crate::math::Point3;
use crate::topology::EdgeId;

/// How the last piece of a planned end ends. The caller of the pieces supplies it: the pieces
/// are the same whatever stands at the end of their chain.
pub(in crate::blend::fillet_solver) struct LastPieceEnd {
    /// The section the last piece is built up to.
    far: Section,
    /// By side, where the last piece's rails end: their vertices are placed there as
    /// `Precomputed`, each on the edge its rail stops at.
    rail_ends: [EndEvent; 2],
}

impl LastPieceEnd {
    /// The end of `plan`'s last piece at an End: the rails end at the plan's end events (Q on
    /// the fixed face, R on the side), and the piece is built up to the section a radius past
    /// the bound (the rail ends lie before it), where the end face cuts it. `None` for a plan
    /// without a transfer, which has no pieces.
    ///
    /// # Errors
    ///
    /// A solver without the offset surface of the side that transfers.
    pub(in crate::blend::fillet_solver) fn of_end(
        solver: &FilletSolver,
        plan: &EndPlan,
    ) -> Result<Option<Self>> {
        let Some(first) = plan.transfers.first() else {
            return Ok(None);
        };
        let radius = offset_required(solver.surface(first.side)?)?
            .surface
            .offset_distance()
            .abs();
        let mut far = plan.bound;
        far.centre += far.normal * radius;
        Ok(Some(Self {
            far,
            rail_ends: plan.end_events,
        }))
    }
}

impl Recovery<'_> {
    /// Rail `rail`'s vertex at its end (`at_end`) or its start.
    fn rail_vertex(&self, rail: EdgeId, at_end: bool) -> Result<VertexId> {
        let (start, end) = edge::start_end_vertices(self.fillets.brep(), rail)?;
        caller(
            if at_end { end } else { start },
            Solver::EdgeWithoutVertex { edge: rail },
        )
    }

    pub(super) fn rail_of(&self, geom: FilletGeomId, which: usize) -> Result<EdgeId> {
        caller(
            self.fillets.geom(geom)?.rail(which),
            Solver::FilletGeomWithoutRail {
                fillet_geom: geom,
                side: which,
            },
        )
    }

    /// Makes the pieces of `plan`, the plan of the solver's end at its vertex `end` (the
    /// rails run from vertex 0 to vertex 1). The end is at vertex 0 or 1 by the order the edges
    /// were picked in, so both are built: the same chain picked the other way round has its
    /// planned end at the rails' start. `last` is how the last piece ends.
    ///
    /// # Errors
    ///
    /// Those of the splits, of the sections' solves and of the exact builders; a defect where
    /// a section solved on a piece's supports is not the plan's, or a piece has no exact
    /// class.
    #[allow(clippy::too_many_lines)]
    pub(in crate::blend::fillet_solver) fn apply_end_plan(
        &mut self,
        end: usize,
        plan: &EndPlan,
        last: &LastPieceEnd,
    ) -> Result<()> {
        let k = self.k;
        let n = plan.transfers.len();
        let Some(first) = plan.transfers.first() else {
            return Ok(());
        };
        let side = first.side;
        let at_rail_end = end == 1;
        let tol = self
            .solver
            .solver()
            .approx_tol_3d
            .max(self.target.tolerance());
        let traced = if at_rail_end {
            self.solver.solver().last_fillet_geom()?
        } else {
            self.solver.solver().first_fillet_geom()?
        };
        let sid = caller(
            self.fillets.geom(traced)?.fillet_solver(),
            Solver::FilletGeomWithoutSolver {
                fillet_geom: traced,
            },
        )?;

        // 1. One split a transfer. A split cuts off the end of both rails into a new geometry
        // and gives the two new vertices to the corner at solver vertex 1, or at vertex 0
        // when the geometry split is typed as a rollover's. `pieces` and `seams` (the two
        // vertices between a piece and the next) run from the far piece to the planned end.
        let mut pieces = vec![traced];
        let mut seams: Vec<[VertexId; 2]> = Vec::new();
        let mut newest = traced;
        for at in 0..n {
            if !at_rail_end {
                self.fillets
                    .geom_mut(newest)?
                    .set_fillet_geom_type(FilletGeomType::TangentRollover);
            }
            let new = self.fillets.topology_split(
                k,
                newest,
                FilletGeomType::Default,
                sid,
                self.solver.solver(),
                self.target,
                self.corners,
            )?;
            if at_rail_end {
                self.solver.solver_mut().fillet_geoms.push(new);
            } else {
                // `new` goes after the first `at + 1` geometries
                let geoms = &mut self.solver.solver_mut().fillet_geoms;
                let after: Vec<FilletGeomId> = geoms.iter().skip(at + 1).copied().collect();
                geoms.truncate(at + 1);
                geoms.push(new);
                geoms.extend(after);
            }
            seams.push([
                self.rail_vertex(self.rail_of(new, 0)?, false)?,
                self.rail_vertex(self.rail_of(new, 1)?, false)?,
            ]);
            pieces.push(new);
            newest = new;
        }
        if !at_rail_end {
            pieces.reverse();
            seams.reverse();
            // the traced round is the far piece's, which the splits made anew
            let (Some(&far), Some(&near)) = (pieces.first(), pieces.last()) else {
                return Err(SolidError::invalid_input(
                    OP,
                    "a planned end without pieces",
                ));
            };
            let from = self.fillets.geom_mut(near)?;
            let surface = from.fillet_surface.take();
            let centre_line = from.center_line_curve.take();
            let (deviations, exact_class) = (from.deviations, from.exact_class);
            let to = self.fillets.geom_mut(far)?;
            to.fillet_surface = surface;
            to.center_line_curve = centre_line;
            to.deviations = deviations;
            to.exact_class = exact_class;
            for which in 0..2 {
                let (old, new) = (self.rail_of(near, which)?, self.rail_of(far, which)?);
                let curve = self.fillets.brep_mut().edge_mut(old)?.curve.take();
                self.fillets.brep_mut().edge_mut(new)?.curve = curve;
            }
        }

        // 2. The supports of each piece beyond a transfer: the offset of the face reached on
        // the side that transfers (as the recovery's tangent branch makes it), the solver's
        // own on the other.
        let saved = self.solver.solver().offsets_data()?;
        let mut distance = offset_required(self.solver.solver().surface(side)?)?
            .surface
            .offset_distance();
        let mut orientation = self.solver.solver().orientation(side)?;
        let mut supports: Vec<Option<(OffsetSurface, f64)>> = vec![None];
        for (transfer, &piece) in plan.transfers.iter().zip(pieces.iter().skip(1)) {
            if transfer.opposite {
                distance = -distance;
                orientation = -orientation;
            }
            let base = self
                .target
                .face(transfer.onto)?
                .surface
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "face without surface"))?;
            let mut offset = OffsetSurface::new(
                k,
                distance,
                base.clone(),
                SurfaceId::Face(transfer.onto),
                crate::surface::offset_surface::SS_UNKNOWN,
            )?;
            offset.set_allow_extension(true);
            let geom = self.fillets.geom_mut(piece)?;
            geom.set_offset_surface(side, Some(offset.clone()))?;
            geom.set_fillet_geom_type(FilletGeomType::TangentRollover);
            let rail = self.rail_of(piece, side)?;
            self.fillets
                .fillet_edge_mut(rail)?
                .set_original_face(Some(transfer.onto));
            supports.push(Some((offset, orientation)));
        }
        if let Some(&far) = pieces.first() {
            self.fillets
                .geom_mut(far)?
                .set_fillet_geom_type(FilletGeomType::Default);
        }

        // 3. The seams' vertices are the plan's: the one on the side that transfers lies on
        // the smooth edge, the other is its mate; no corner calculates them.
        for (seam, transfer) in seams.iter().zip(&plan.transfers) {
            let [on_edge, mate] = if side == 0 {
                [seam[0], seam[1]]
            } else {
                [seam[1], seam[0]]
            };
            let record = self.fillets.fillet_vertex_mut(on_edge)?;
            record.set_fillet_vertex_type(FilletVertexType::Precomputed);
            record.set_point_class(PointClassType::Edge, Some(EntityRef::Edge(transfer.edge)));
            record.set_mate(0, Some(mate));
            let record = self.fillets.fillet_vertex_mut(mate)?;
            record.set_fillet_vertex_type(FilletVertexType::Mate);
            record.set_mate(0, Some(on_edge));
        }

        // 4. Each piece on its own supports, between its sections.
        for (j, &piece) in pieces.iter().enumerate() {
            if let Some(Some((offset, orient))) = supports.get(j) {
                let key = self.new_offset_key()?;
                self.solver.solver_mut().set_surface(
                    side,
                    Some(OffsetSurfaceSlot {
                        key,
                        surface: offset.clone(),
                    }),
                )?;
                *get_mut(&mut self.solver.solver_mut().orientations, side)? = *orient;
            }
            // in walk order: the seam before the piece, the seam after it and, on the last
            // piece, the section its end gives (the rail ends lie before it)
            let mut sections: Vec<TsectPnt> = Vec::new();
            for i in [j.wrapping_sub(1), j] {
                let (Some(seam), Some(transfer)) = (seams.get(i), plan.transfers.get(i)) else {
                    continue;
                };
                let tsect = self.section_of(&transfer.section, at_rail_end)?;
                for (which, &vertex) in seam.iter().enumerate() {
                    self.place(piece, which, vertex, &tsect, &transfer.section, tol)?;
                }
                sections.push(tsect);
            }
            if j == n {
                sections.push(self.end_last_piece(piece, last, at_rail_end, tol)?);
            }
            if !at_rail_end {
                sections.reverse();
            }
            if j > 0 {
                let first = sections
                    .first()
                    .ok_or_else(|| SolidError::invalid_input(OP, "a piece without a section"))?;
                let blend = crate::blend::fillet_exact::classify_exact_blend(
                    &mut *self.solver,
                    k,
                    self.target,
                    first,
                )?;
                self.fillets.geom_mut(piece)?.set_fillet_surface(None);
                let built = crate::blend::fillet_exact::calc_exact_fillet_geom(
                    &mut *self.solver,
                    k,
                    self.target,
                    self.fillets,
                    &blend,
                    &sections,
                    Some(piece),
                    true,
                )?;
                if !built {
                    return Err(SolidError::blend_null_defect(
                        OP,
                        "a piece of a planned end has no exact class, though its supports are a \
                         plane and a plane or a cylinder",
                    ));
                }
            }
            self.fillets
                .calc_cross_sections(k, piece, self.solver.solver(), self.target)?;
            self.fillets.geom_mut(piece)?.status = FilStatus::Processed;
            self.fillets.trim_rail_curves_with_solver(
                k,
                piece,
                sid,
                self.solver.solver(),
                self.target,
            )?;
            self.solver.solver_mut().set_offsets_data(&saved)?;
        }
        Ok(())
    }

    /// Ends the last piece `piece` as `last` says: its two rail ends placed at `last`'s
    /// events, and the section it is built up to, solved on its supports. `at_rail_end` where
    /// the planned end is at the rails' end. In the last piece's build this comes after its
    /// seam is placed and before its exact build and its trim.
    fn end_last_piece(
        &mut self,
        piece: FilletGeomId,
        last: &LastPieceEnd,
        at_rail_end: bool,
        tol: f64,
    ) -> Result<TsectPnt> {
        for (which, event) in last.rail_ends.iter().enumerate() {
            let rail = self.rail_of(piece, which)?;
            let vertex = self.rail_vertex(rail, at_rail_end)?;
            let tsect = self.section_of(&event.section, at_rail_end)?;
            self.place(piece, which, vertex, &tsect, &event.section, tol)?;
            let record = self.fillets.fillet_vertex_mut(vertex)?;
            record.set_fillet_vertex_type(FilletVertexType::Precomputed);
            record.set_point_class(PointClassType::Edge, Some(EntityRef::Edge(event.edge)));
        }
        self.section_of(&last.far, at_rail_end)
    }

    /// The ball section `section` on the solver's supports as they are now, solved over their
    /// extended domains (`sm_FindFilletTsectPnt`); `along` when the rails run toward the
    /// planned end.
    fn section_of(&mut self, section: &Section, along: bool) -> Result<TsectPnt> {
        let k = self.k;
        let base = |c: &Self, which: usize| -> Result<crate::surface::surface::Surface> {
            Ok(offset_required(c.solver.solver().surface(which)?)?
                .surface
                .base_surface()
                .clone())
        };
        let (base0, base1) = (base(self, 0)?, base(self, 1)?);
        let mut domain0 = base0.natural_uv_domain_if_built();
        let mut domain1 = base1.natural_uv_domain_if_built();
        self.solver
            .setup_offset_extension(k, &base0, &mut domain0)?;
        self.solver
            .setup_offset_extension(k, &base1, &mut domain1)?;
        let normal = if along {
            section.normal
        } else {
            -section.normal
        };
        let mut tsect = TsectPnt::new();
        crate::blend::fillet_solver::p3::find_fillet_tsect_pnt_in(
            &mut *self.solver,
            k,
            Some(&mut *self.target),
            &base0,
            &base1,
            section.centre,
            normal,
            &mut tsect,
            Some(&domain0),
            Some(&domain1),
            [None; 2],
        )?;
        tsect.curve_parameter = -crate::math::BIG_DOUBLE;
        Ok(tsect)
    }

    /// Places rail `which`'s vertex `vertex` of `piece` at the plan's foot of `section` on
    /// that side, with `tsect` (the section solved on the piece's supports) as its vertex
    /// use's point, once the ball's centre from `tsect`'s foot is the plan's within `tol`.
    fn place(
        &mut self,
        piece: FilletGeomId,
        which: usize,
        vertex: VertexId,
        tsect: &TsectPnt,
        section: &Section,
        tol: f64,
    ) -> Result<()> {
        let k = self.k;
        let uv = tsect.uv_pos(if which == 0 {
            SrfIndex::First
        } else {
            SrfIndex::Second
        });
        self.solver.setup_offset_values(tsect, None)?;
        let centre: Point3 =
            crate::blend::fillet_solver::p2::eval_offset(k, self.solver.solver_mut(), which, uv)?;
        if centre.distance(section.centre) > tol {
            return Err(SolidError::blend_null_defect(
                OP,
                "a section of a planned end solved on its piece's supports is not the plan's",
            ));
        }
        let foot = *section
            .feet
            .get(which)
            .ok_or_else(|| SolidError::invalid_input(OP, "rail index above 1"))?;
        let vu = caller(
            self.fillets
                .vu_at_rail_end(vertex, Some(piece), None, None)?,
            Solver::EdgeWithoutVertex {
                edge: self.rail_of(piece, which)?,
            },
        )?;
        self.fillets.fillet_vertexuse_mut(vu)?.set_tsect_pnt(tsect);
        let record = self.fillets.fillet_vertex_mut(vertex)?;
        record.set_original_uv(uv);
        record.set_status(FilStatus::Processed);
        self.fillets.set_vertex_point(vertex, foot)?;
        Ok(())
    }
}
