//! The pieces of a planned end, made after the solver's trace.
//!
//! Not upstream. The plan (`fillet_executive/session/support_plan.rs`) holds, for one end of
//! the solver, the ball section at each smooth edge the side rail crosses before the End, the
//! two rail ends on the end face and a section past them. The traced geometry is split once
//! a crossing ([`FilletBrep::topology_split`], as the rollover recovery splits it), so there
//! is one piece per pair of faces the balls touch; the piece on the solver's own faces keeps
//! the traced round, and each piece beyond a crossing is built exactly by its class on the
//! face it reaches, between its sections. Every vertex is placed from the plan's section,
//! solved on the piece's supports over their extended domains, grown to hold the plan's feet
//! ([`hold_foot`]), and checked against the plan's centre: a foot may lie past its face.

use super::{
    caller, edge, get_mut, offset_required, EntityRef, FilletGeomId, FilletGeomType,
    FilletVertexType, OffsetSurface, OffsetSurfaceSlot, PointClassType, Recovery, Result,
    SolidError, Solver, SurfaceId, TsectPnt, VertexId, OP,
};
use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::blend::fillet_executive::session::support_plan::{
    EndEvent, EndPlan, RunOut, Section, DIR_TOL,
};
use crate::blend::fillet_geom::p1::FilStatus;
use crate::blend::fillet_solver::p1::{evaluate_point_out_of_bounds, FilletSolver};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::{Point2, Vec2};
use crate::intersect::surface_intersector::p1::SrfIndex;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::surface::Surface;
use crate::topology::EdgeId;

/// How the last piece of a planned end ends. The caller of the pieces supplies it: the pieces
/// are the same whatever stands at the end of their chain.
pub(in crate::blend::fillet_solver) struct LastPieceEnd {
    /// The section the last piece is built up to.
    far: Section,
    /// By side, where the last piece's rails end: their vertices are placed there as
    /// `Precomputed`, each on the edge its rail stops at.
    rail_ends: [EndEvent; 2],
    /// How many of the last ball sections the end face crosses: the rail on the fixed face
    /// ends that many pieces before the last, and from there on it lies on that face
    /// continued, outside the body.
    crossed: usize,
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
        let past = far.normal * radius;
        far.centre += past;
        for foot in &mut far.feet {
            *foot += past;
        }
        let crossed = match &plan.run_out {
            RunOut::Chain { ks } => ks.len(),
            RunOut::Twice { .. } => {
                return Err(SolidError::blend_null_defect(
                    OP,
                    "a planned End whose end face crosses one ball section twice is not kept",
                ))
            }
        };
        Ok(Some(Self {
            far,
            rail_ends: plan.end_events,
            crossed,
        }))
    }
}

/// Grows `domain`, the parameters the flat support `surface` is searched over for a section
/// of the plan, to hold `foot`, the section's foot on it, and the ball's `radius` about the
/// foot. Nothing where the foot is in `domain` already.
///
/// The domain a section is solved over is the trace's: the support's own parameters carried
/// on by the solver's extension factor, half their span. That length is the support's, not the
/// plan's: the last piece is built up to a section a radius past the farthest point of the
/// end face's cut, and past the end of the rail on the fixed face every later foot on that
/// face lies on its plane continued, as far from the face as the cut runs. A foot past the
/// domain is not found, and the section solved instead is not the plan's.
///
/// The feet the plan places past a face are on its two planes (the fixed face, and the face
/// the last piece reaches), and a plane's parameters are read here as affine in the point:
/// the foot's are those of the least-squares step from the middle of the support's own
/// parameters, kept only where the support's point there is the foot within `tol`. Any other
/// support holds its feet in its face, and its domain is left as it is.
fn hold_foot(
    k: &Kernel,
    surface: &Surface,
    domain: &mut Extent2d,
    foot: Point3,
    radius: f64,
    tol: f64,
) -> Result<()> {
    let middle = surface.natural_uv_domain_if_built().mid();
    if BlendQuadric::from_surface(k, surface, middle, tol)?.kind != QuadricKind::Plane {
        return Ok(());
    }
    let (origin, du, dv) = surface.evaluate_1st_derivatives(k, middle, true, true)?;
    let (uu, uv, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let det = uu * vv - uv * uv;
    // (written to refuse a NaN too)
    let spanned = det > DIR_TOL * DIR_TOL * uu * vv;
    if !spanned {
        return Ok(());
    }
    let to = foot - origin;
    let (tu, tv) = (du.dot(to), dv.dot(to));
    let at = Point2::new(
        middle.x + (vv * tu - uv * tv) / det,
        middle.y + (uu * tv - uv * tu) / det,
    );
    if domain.contains_point(at, 0.0) {
        return Ok(());
    }
    let there = evaluate_point_out_of_bounds(k, surface, at)?;
    // (written to refuse a NaN too)
    let affine = there.distance(foot) <= tol;
    if !affine {
        return Ok(());
    }
    let about = Vec2::new(radius / uu.sqrt(), radius / vv.sqrt());
    domain.add_point(at - about);
    domain.add_point(at + about);
    Ok(())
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
            // the far piece holds the end of the rail on the fixed face where the end face
            // crosses every section: its trace need not run on to its seam, so it is built
            // between its sections as the pieces beyond are
            let holds_fixed_end = j == 0 && last.crossed == n;
            if holds_fixed_end {
                sections.push(self.traced_far_section(piece, at_rail_end)?);
            }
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
                sections.push(self.end_last_piece(piece, last, side, at_rail_end, tol)?);
            }
            if !at_rail_end {
                sections.reverse();
            }
            if j > 0 || holds_fixed_end {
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
            // the rail on the fixed face ends on the piece the end face first crosses a
            // section after; beyond it that rail lies on no face of the body
            if last.crossed > 0 {
                let fixed = 1_usize.saturating_sub(side);
                let holds = n.checked_sub(last.crossed).ok_or_else(|| {
                    SolidError::invalid_input(OP, "more sections crossed than transfers")
                })?;
                if j >= holds {
                    self.fillets.geom_mut(piece)?.end_cut = Some(plan.cutting_face);
                }
                if j == holds {
                    self.end_fixed_rail(piece, fixed, last, at_rail_end, tol)?;
                } else if j > holds {
                    let rail = self.rail_of(piece, fixed)?;
                    self.fillets.fillet_edge_mut(rail)?.off_face = true;
                }
            }
            self.solver.solver_mut().set_offsets_data(&saved)?;
        }
        Ok(())
    }

    /// Ends the last piece `piece` as `last` says: its two rail ends placed at `last`'s
    /// events, and the section it is built up to, solved on its supports. Where the end face
    /// crosses a section, the rail on the fixed face (the one not on `side`) ends on an
    /// earlier piece ([`Self::end_fixed_rail`]) and the last piece's runs on to the section
    /// it is built up to. `at_rail_end` where the planned end is at the rails' end. In the
    /// last piece's build this comes after its seam is placed and before its exact build and
    /// its trim.
    fn end_last_piece(
        &mut self,
        piece: FilletGeomId,
        last: &LastPieceEnd,
        side: usize,
        at_rail_end: bool,
        tol: f64,
    ) -> Result<TsectPnt> {
        let far = self.section_of(&last.far, at_rail_end)?;
        for (which, event) in last.rail_ends.iter().enumerate() {
            let rail = self.rail_of(piece, which)?;
            let vertex = self.rail_vertex(rail, at_rail_end)?;
            if last.crossed > 0 && which != side {
                self.place(piece, which, vertex, &far, &last.far, tol)?;
                continue;
            }
            let tsect = self.section_of(&event.section, at_rail_end)?;
            self.place(piece, which, vertex, &tsect, &event.section, tol)?;
            let record = self.fillets.fillet_vertex_mut(vertex)?;
            record.set_fillet_vertex_type(FilletVertexType::Precomputed);
            record.set_point_class(PointClassType::Edge, Some(EntityRef::Edge(event.edge)));
        }
        Ok(far)
    }

    /// Ends rail `fixed` of `piece`, the rail on the fixed face, at `last`'s event on that
    /// side: the rail is split there, the link before it stays on the fixed face and ends on
    /// the event's edge, and the link beyond it lies on that face continued, on no face of
    /// the body. After the piece's trim.
    fn end_fixed_rail(
        &mut self,
        piece: FilletGeomId,
        fixed: usize,
        last: &LastPieceEnd,
        at_rail_end: bool,
        tol: f64,
    ) -> Result<()> {
        let k = self.k;
        let event = last
            .rail_ends
            .get(fixed)
            .ok_or_else(|| SolidError::invalid_input(OP, "rail index above 1"))?;
        let foot = *event
            .section
            .feet
            .get(fixed)
            .ok_or_else(|| SolidError::invalid_input(OP, "rail index above 1"))?;
        let rail = self.rail_of(piece, fixed)?;
        let curve = caller(
            edge::curve(self.fillets.brep(), rail)?,
            Solver::EdgeWithoutVertex { edge: rail },
        )?
        .copy(k)?;
        let span = curve.natural_interval();
        let dropped = curve.drop_point(
            k,
            &span,
            foot,
            None,
            tol,
            None,
            crate::geom::global_solver::SolverOperation::Minimize,
        )?;
        if !dropped.success || curve.evaluate_point(k, dropped.parameter)?.distance(foot) > tol {
            return Err(SolidError::blend_null_defect(
                OP,
                "the end of a planned End's rail on its fixed face is not on that rail",
            ));
        }
        let pieces = [
            crate::geom::extent1d::Extent1d::from_min_max(span.min(), dropped.parameter),
            crate::geom::extent1d::Extent1d::from_min_max(dropped.parameter, span.max()),
        ];
        let links = crate::blend::fillet_solver::p1::split_rail_along(
            k,
            self.fillets,
            self.ownership,
            piece,
            rail,
            &pieces,
        )?;
        let [beyond] = links[..] else {
            return Err(SolidError::blend_null_defect(
                OP,
                "a rail split in two has one link after it",
            ));
        };
        if !self
            .fillets
            .geom_mut(piece)?
            .insert_rail_pieces_after(rail, links)
        {
            return Err(SolidError::blend_null_defect(
                OP,
                "a planned piece's rail is its geometry's",
            ));
        }
        // the links run from solver vertex 0 to vertex 1: the one off the body is the one
        // toward the planned end
        let (kept, off) = if at_rail_end {
            (rail, beyond)
        } else {
            (beyond, rail)
        };
        self.fillets.fillet_edge_mut(off)?.off_face = true;
        let vertex = self.rail_vertex(kept, at_rail_end)?;
        self.fillets.set_vertex_point(vertex, foot)?;
        let record = self.fillets.fillet_vertex_mut(vertex)?;
        record.set_fillet_vertex_type(FilletVertexType::Precomputed);
        record.set_point_class(PointClassType::Edge, Some(EntityRef::Edge(event.edge)));
        record.set_status(FilStatus::Processed);
        Ok(())
    }

    /// The ball section at the end of `piece`'s traced surface away from the planned end,
    /// solved on the solver's supports as they are now; `along` as [`Self::section_of`] takes
    /// it. The
    /// surface's line across at that end is the ball's arc between its two rails: the
    /// section's plane and centre are those of the circle through its ends and its middle.
    fn traced_far_section(&mut self, piece: FilletGeomId, along: bool) -> Result<TsectPnt> {
        /// The fraction of the surface's length at which its direction at an end is read.
        const INWARD: f64 = 1.0e-3;
        let k = self.k;
        let no_surface = || SolidError::blend_null_defect(OP, "a traced round has its surface");
        let surface = self
            .fillets
            .geom(piece)?
            .fillet_surface(None)?
            .ok_or_else(no_surface)?
            .clone_for_evaluation()?;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let (lo, hi) = (domain.min(), domain.max());
        let across = 0.5 * (lo.y + hi.y);
        let at = |u: f64, v: f64| surface.evaluate_point(k, Point2::new(u, v));
        // the surface runs with its rails, from the solver's vertex 0 to its vertex 1
        let (far_u, near_u) = if along { (lo.x, hi.x) } else { (hi.x, lo.x) };
        let (start, middle, end) = (at(far_u, lo.y)?, at(far_u, across)?, at(far_u, hi.y)?);
        let (a, b) = (start - end, middle - end);
        let axis = a.cross(b);
        let twice_area_squared = axis.dot(axis);
        // written to accept: a NaN or an infinite area is refused with a zero one
        if !(twice_area_squared.is_finite() && twice_area_squared > 0.0) {
            return Err(SolidError::blend_null_defect(
                OP,
                "a round's line across is an arc of its ball",
            ));
        }
        let centre = end + (b * a.dot(a) - a * b.dot(b)).cross(axis) * (0.5 / twice_area_squared);
        let normal = axis.unitize()?;
        let inward = at(far_u + (near_u - far_u) * INWARD, across)? - middle;
        let normal = if normal.dot(inward) < 0.0 {
            -normal
        } else {
            normal
        };
        self.section_of(
            &Section {
                centre,
                feet: [start, end],
                normal,
                station: 0.0,
            },
            along,
        )
    }

    /// The ball section `section` on the solver's supports as they are now, solved over their
    /// extended domains (`sm_FindFilletTsectPnt`); `along` when the rails run toward the
    /// planned end.
    fn section_of(&mut self, section: &Section, along: bool) -> Result<TsectPnt> {
        let k = self.k;
        let base = |c: &Self, which: usize| -> Result<Surface> {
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
        let tol = self
            .solver
            .solver()
            .approx_tol_3d
            .max(self.target.tolerance());
        for (which, (base, domain)) in [(&base0, &mut domain0), (&base1, &mut domain1)]
            .into_iter()
            .enumerate()
        {
            let radius = offset_required(self.solver.solver().surface(which)?)?
                .surface
                .offset_distance()
                .abs();
            let foot = *section
                .feet
                .get(which)
                .ok_or_else(|| SolidError::invalid_input(OP, "rail index above 1"))?;
            hold_foot(k, base, domain, foot, radius, tol)?;
        }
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
