//! Multi-face chained partway tangent rollover recovery.
//!
//! Not upstream. When a rail leaves its original face `F0` across a smooth tangent edge `T1`
//! onto face `F1` partway along an edge whose open end lies at a corner on `F0 | P`, `F1` may
//! be an intermediate face that does not meet `F0 | P` across a single smooth edge: before
//! reaching the end face `P`, the rolled rail crosses a second smooth tangent edge `T2 = F1 | F2`
//! onto `F2` (and possibly further faces `F2 -> ... -> Fk`) until reaching a face `Fk` that meets
//! `P` across the end's tangent chain.
//!
//! Each hop traces the rolling ball forward from the current seam vertex into the current face
//! `F_i` via [`FilletIntersector`], classifies the traced rail on `F_i`
//! ([`classify_free_curve_on_face`]), splits the geometry at the smooth exit edge `T_{i+1}`,
//! builds and trims the piece on `F_i` between its two exact seam vertices, and advances onto
//! `F_{i+1}` until `F_k` meets the open end's side edge. The loop is bounded by the target
//! body's face count and never revisits a face.

use super::{
    caller, edge, eu, get, get_mut, ignored, offset_required, BlendFailure, EdgeId, EntityRef,
    FaceId, Failure, FilletGeomId, FilletGeomType, FilletVertexType, GlobalPointSolveOptions,
    OffsetSurface, OffsetSurfaceSlot, Point3, PointClassType, Rail, Recovery, RecoveryOps, Result,
    SideHit, SolidError, SolutionRequested, Solver, SolverOperation, SurfaceId, Vec3, VertexId,
    EFF_ZERO_SQRT, OP, SM_ERR_NULL_POINTER,
};
use crate::blend::fillet_executive::session::classification::classify_free_curve_on_face;
use crate::blend::fillet_geom::p1::cliff_curve_handle;
use crate::blend::fillet_intersector::FilletIntersector;
use crate::blend::fillet_solver::p4::IntersectorSolver;
use crate::intersect::surface_intersector::p1::SrfIndex;
use crate::intersect::surface_intersector::p4::PointIntersectionOptions;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;

/// Upper bound on smooth-edge hops along a single chained partway rollover or end-edge walk.
const MAX_CHAIN_HOPS: usize = 32;

/// One smooth-edge transition found by tracing a rolled rail across its current face.
struct NextHop {
    /// The smooth boundary edge of the current face crossed by the rail.
    edge: EdgeId,
    /// The face across `edge` from the current face.
    next_face: FaceId,
    /// Whether surface normals flip across `edge`.
    opposite_normals: bool,
    /// Approximate 3D crossing point on `edge` (seed for `rail_x_edge`).
    exit_pt: Point3,
}

/// Inputs from [`Recovery::segments`] for chaining a partway tangent rollover to an open end.
pub(super) struct ChainEndState<'a> {
    pub current_geom: &'a mut FilletGeomId,
    pub rails: &'a mut [Rail; 2],
    pub adjacent: &'a mut [Option<FaceId>; 2],
    pub hits: &'a [SideHit; 2],
    pub carried_across: &'a mut [bool; 2],
    pub last: bool,
    pub analytic: bool,
}

impl Recovery<'_> {
    /// Re-points open-end corner vertex `vertex` from side edge `E0 = F0 | P` to `N = x | P`
    /// across one or more smooth tangent edges along the end face `P` (bounded, cycle-free).
    ///
    /// First tries a single step ([`Self::side_edge_across_rolled_edge`]), then walks consecutive
    /// tangent continuations along `P` for transverse multi-face rollovers (`F0 | P -> F1 | P ->
    /// ... -> x | P`). Leaves `vertex` untouched and returns `Ok(false)` if no such chain reaches
    /// `x`.
    ///
    /// # Errors
    /// Those of the topology queries and tangency tests.
    pub(super) fn side_edge_across_tangent_chain(
        &mut self,
        vertex: VertexId,
        x: FaceId,
    ) -> Result<bool> {
        if self.side_edge_across_rolled_edge(vertex, x)? {
            return Ok(true);
        }
        let record = self.fillets.fillet_vertex(vertex)?;
        if record.point_class() != PointClassType::Edgeuse {
            return Ok(false);
        }
        let Some(EntityRef::Edgeuse(side_eu)) = record.point_class_object() else {
            return Ok(false);
        };
        let Some(side_edge) = eu::edge(self.target, side_eu)? else {
            return Ok(false);
        };
        if edge::faces(self.target, side_edge, None)?.contains(&x) {
            return Ok(false);
        }
        let tol = self.solver.solver().tangency_tolerance;
        let max_steps = self.target.faces().len().min(MAX_CHAIN_HOPS);
        let (start, end) = crate::topology::vertex::edge_vertex_pair(self.target, side_edge)?;
        for init_v in [start, end].into_iter().flatten() {
            let mut cur_eu = side_eu;
            let mut cur_v = init_v;
            let mut seen = vec![side_edge];
            for _ in 0..max_steps {
                let Some(beyond) =
                    crate::blend::blend_corner::end::side_edgeuse_across_rolled_edge(
                        self.k,
                        self.target,
                        cur_eu,
                        cur_v,
                        None,
                        tol,
                    )?
                else {
                    break;
                };
                let Some(next_edge) = eu::edge(self.target, beyond)? else {
                    break;
                };
                if seen.contains(&next_edge) {
                    break;
                }
                seen.push(next_edge);
                let Some(on_other) = eu::radial(self.target, beyond)? else {
                    break;
                };
                if eu::face(self.target, on_other)? == Some(x) {
                    self.fillets.fillet_vertex_mut(vertex)?.set_point_class(
                        PointClassType::Edgeuse,
                        Some(EntityRef::Edgeuse(on_other)),
                    );
                    return Ok(true);
                }
                let (v0, v1) = crate::topology::vertex::edge_vertex_pair(self.target, next_edge)?;
                let Some(next_v) = [v0, v1].into_iter().flatten().find(|&v| v != cur_v) else {
                    break;
                };
                cur_eu = beyond;
                cur_v = next_v;
            }
        }
        Ok(false)
    }

    /// If a partway tangent rollover at an open end (`first ^ last`) landed on an intermediate
    /// face `F1` that does not meet the end's side edge, walks across consecutive smooth tangent
    /// edges `F1 -> F2 -> ... -> Fk` until reaching a face `Fk` that meets the end's side edge,
    /// splitting and building each intermediate piece along the way.
    ///
    /// On return, `state.current_geom`, `state.adjacent`, `state.rails`, and `state.carried_across`
    /// reflect the final piece on `Fk` so the caller's existing end-corner solver and retrace build
    /// it identically to a single-hop rollover.
    ///
    /// # Errors
    /// Those of the trace, classification, splits, seam solves, and retraces.
    pub(super) fn chain_tangent_rollover_to_end(
        &mut self,
        state: &mut ChainEndState<'_>,
        ops: &mut impl RecoveryOps,
    ) -> Result<()> {
        let rolled: Vec<(usize, FaceId)> = state
            .adjacent
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.map(|face| (i, face)))
            .collect();
        let &[(which, mut hop_face)] = rolled.as_slice() else {
            return Ok(());
        };
        let rail_cur = self.rail_of(*state.current_geom, which)?;
        let end_v = if state.last {
            self.end(rail_cur)?
        } else {
            self.start(rail_cur)?
        };
        let end_record = self.fillets.fillet_vertex(end_v)?;
        // Only engage when the open-end corner vertex is a RailXEdgeuse on an edge use that
        // neither lies on `hop_face` nor reaches `hop_face` directly across a tangent chain.
        if end_record.fillet_vertex_type() != FilletVertexType::RailXEdgeuse
            || end_record.point_class() != PointClassType::Edgeuse
        {
            return Ok(());
        }
        let Some(EntityRef::Edgeuse(side_eu)) = end_record.point_class_object() else {
            return Ok(());
        };
        let Some(side_edge) = eu::edge(self.target, side_eu)? else {
            return Ok(());
        };
        if edge::faces(self.target, side_edge, None)?.contains(&hop_face) {
            return Ok(());
        }
        if self.side_edge_across_tangent_chain(end_v, hop_face)? {
            *get_mut(state.carried_across, which)? = true;
            return Ok(());
        }

        let mut visited: Vec<FaceId> = edge::faces(self.target, side_edge, None)?;
        if !visited.contains(&hop_face) {
            visited.push(hop_face);
        }
        let mut hop_entry_edge = get(state.hits, which)?.edge;
        let max_hops = self.target.faces().len().min(MAX_CHAIN_HOPS);

        for _ in 0..max_hops {
            let hop_geom = *state.current_geom;
            let hop_rail = self.rail_of(hop_geom, which)?;
            let seam_v = if state.last {
                self.start(hop_rail)?
            } else {
                self.end(hop_rail)?
            };
            let forward_dir = self.forward_direction_near(
                &get(state.rails, which)?.curve,
                self.fillets.vertex_point(seam_v)?,
            )?;
            let Some(fwd) = forward_dir else {
                break;
            };
            let explore_dir = if state.last { fwd } else { -fwd };
            let Some(next) = self.explore_next_tangent_hop(
                hop_geom,
                seam_v,
                explore_dir,
                which,
                hop_face,
                hop_entry_edge,
                &visited,
            )?
            else {
                break;
            };

            // Split `hop_geom` at the smooth exit edge `next.edge`:
            // - `last`: `hop_geom` keeps `[seam_v .. v_next]` (on `hop_face`),
            //           `split_geom` takes `[v_next .. end_v]` (advances to `next.next_face`).
            // - `first`: `hop_geom` keeps `[end_v .. v_next]` (advances to `next.next_face`),
            //            `split_geom` takes `[v_next .. seam_v]` (on `hop_face`).
            if state.last {
                self.fillets
                    .geom_mut(hop_geom)?
                    .set_fillet_geom_type(FilletGeomType::Default);
            }
            let split_geom = ops.topology_split(self, hop_geom)?;
            self.fillets
                .geom_mut(hop_geom)?
                .set_fillet_geom_type(FilletGeomType::TangentRollover);
            self.fillets
                .geom_mut(split_geom)?
                .set_fillet_geom_type(FilletGeomType::TangentRollover);
            self.insert_geom_after(hop_geom, split_geom)?;

            let v0 = self.end(self.rail_of(hop_geom, 0)?)?;
            let v1 = self.end(self.rail_of(hop_geom, 1)?)?;
            self.fillets.fillet_vertex_mut(v0)?.set_mate(0, Some(v1));
            self.fillets.fillet_vertex_mut(v1)?.set_mate(0, Some(v0));
            let (seam_on_rolled, seam_mate) = if which == 0 { (v0, v1) } else { (v1, v0) };
            {
                let rec = self.fillets.fillet_vertex_mut(seam_on_rolled)?;
                rec.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
                rec.set_point_class(PointClassType::Edge, Some(EntityRef::Edge(next.edge)));
            }
            self.fillets
                .fillet_vertex_mut(seam_mate)?
                .set_fillet_vertex_type(FilletVertexType::Mate);

            let (finished_geom, remaining_geom) = if state.last {
                (hop_geom, split_geom)
            } else {
                (split_geom, hop_geom)
            };

            // Solve the new seam vertex on `finished_geom` (still on `hop_face`), then build
            // and trim `finished_geom` between its two exact seam vertices.
            // `topology_split` calls `make_rail_edgeuse_on`, which resets the rail's
            // `original_face` to the solver's base face `F0`: restore `hop_face` on the
            // finished piece's rail before solving its seam vertex and retracing.
            let finished_rail = self.rail_of(finished_geom, which)?;
            self.fillets
                .fillet_edge_mut(finished_rail)?
                .set_original_face(Some(hop_face));
            ops.rail_x_edge(
                self,
                seam_on_rolled,
                finished_geom,
                which,
                finished_rail,
                next.edge,
                Some(next.exit_pt),
            )?;
            self.align_vertex_uv_to_face(finished_geom, seam_on_rolled, which, hop_face)?;
            let piece_start = self.start(self.rail_of(finished_geom, 0)?)?;
            let piece_dir = self.forward_direction_near(
                &get(state.rails, 0)?.curve,
                self.fillets.vertex_point(piece_start)?,
            )?;
            self.fillets
                .geom_mut(finished_geom)?
                .set_fillet_surface(None);
            ops.recalc(self, finished_geom, state.analytic, piece_dir)?;
            ops.trim_rails(self, finished_geom)?;

            // Switch the solver and `remaining_geom` onto `next.next_face`.
            self.switch_rolled_offset(
                remaining_geom,
                which,
                next.next_face,
                next.opposite_normals,
            )?;
            let rem_rail = self.rail_of(remaining_geom, which)?;
            self.fillets
                .fillet_edge_mut(rem_rail)?
                .set_original_face(Some(next.next_face));
            let seam_pt = self.fillets.vertex_point(seam_on_rolled)?;
            ops.rail_x_edge(
                self,
                seam_on_rolled,
                remaining_geom,
                which,
                rem_rail,
                next.edge,
                Some(seam_pt),
            )?;
            self.align_vertex_uv_to_face(remaining_geom, seam_on_rolled, which, next.next_face)?;

            *state.current_geom = remaining_geom;
            for (side_idx, rail_state) in state.rails.iter_mut().enumerate() {
                rail_state.edge = self.rail_of(remaining_geom, side_idx)?;
            }
            *get_mut(state.adjacent, which)? = Some(next.next_face);
            hop_face = next.next_face;
            hop_entry_edge = Some(next.edge);
            visited.push(next.next_face);

            if self.side_edge_across_tangent_chain(end_v, hop_face)? {
                *get_mut(state.carried_across, which)? = true;
                return Ok(());
            }
        }
        Ok(())
    }

    /// Aligns a seam vertex's periodic UV coordinate on `which` (on `geom`) to the UV domain of
    /// `face`, so a seam point solved at `u = 0` on a face occupying `[3*pi/2, 2*pi]` shifts by
    /// one period onto `face`'s branch before tracing across `face`.
    fn align_vertex_uv_to_face(
        &mut self,
        geom: FilletGeomId,
        vertex: VertexId,
        which: usize,
        face: FaceId,
    ) -> Result<()> {
        let Some(slot) = self.solver.solver().surface(which)? else {
            return Ok(());
        };
        let [per_u, per_v] = slot.surface.surface.is_periodic();
        if per_u == 0 && per_v == 0 {
            return Ok(());
        }
        let nat = slot
            .surface
            .base_surface()
            .natural_uv_domain_with_nurb(self.k)?;
        let fdom = crate::topology::face::p2::uv_domain(self.target, face)?;
        let Some(vu) = self
            .fillets
            .vu_at_rail_end(vertex, Some(geom), None, None)?
        else {
            return Ok(());
        };
        let srf = if which == 0 {
            SrfIndex::First
        } else {
            SrfIndex::Second
        };
        let mut tsect = self.fillets.fillet_vertexuse(vu)?.tsect_pnt().clone();
        let mut uv = tsect.uv_pos(srf);
        let shift_axis = |val: f64, n_lo: f64, n_hi: f64, f_lo: f64, f_hi: f64| -> f64 {
            let period = n_hi - n_lo;
            if !period.is_finite() || period <= 0.0 {
                return val;
            }
            let f_mid = 0.5 * (f_lo + f_hi);
            let k = ((f_mid - val) / period).round();
            if k == 0.0 {
                return val;
            }
            let shifted = val + k * period;
            if (shifted - f_mid).abs() + EFF_ZERO_SQRT < (val - f_mid).abs() {
                shifted
            } else {
                val
            }
        };
        let old_uv = uv;
        if per_u != 0 {
            uv.x = shift_axis(uv.x, nat.min().x, nat.max().x, fdom.min.x, fdom.max.x);
        }
        if per_v != 0 {
            uv.y = shift_axis(uv.y, nat.min().y, nat.max().y, fdom.min.y, fdom.max.y);
        }
        if uv != old_uv {
            *tsect.uv_pos_mut(srf) = uv;
            self.fillets.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&tsect);
            self.fillets.fillet_vertex_mut(vertex)?.set_original_uv(uv);
        }
        Ok(())
    }

    /// Inserts `new_geom` immediately after `after_geom` in the solver's ordered geometry list.
    fn insert_geom_after(
        &mut self,
        after_geom: FilletGeomId,
        new_geom: FilletGeomId,
    ) -> Result<()> {
        let geoms = &mut self.solver.solver_mut().fillet_geoms;
        let Some(pos) = geoms.iter().position(|&g| g == after_geom) else {
            return Err(SolidError::invalid_input(
                OP,
                "split rollover geometry is not in its solver's list",
            ));
        };
        let mut updated = Vec::new();
        for (i, g) in std::mem::take(geoms).into_iter().enumerate() {
            updated.push(g);
            if i == pos {
                updated.push(new_geom);
            }
        }
        *geoms = updated;
        Ok(())
    }

    /// Replaces the solver's and `geom`'s offset surface on `which` with the offset of `face`,
    /// flipping the offset distance and solver orientation when `opposite_normals` holds.
    fn switch_rolled_offset(
        &mut self,
        geom: FilletGeomId,
        which: usize,
        face: FaceId,
        opposite_normals: bool,
    ) -> Result<()> {
        let mut distance = offset_required(self.solver.solver().surface(which)?)?
            .surface
            .offset_distance();
        if opposite_normals {
            distance *= -1.0;
            *get_mut(&mut self.solver.solver_mut().orientations, which)? *= -1.0;
        }
        let base = self.target.face(face)?.surface.as_ref().ok_or_else(|| {
            Failure::new(OP, BlendFailure::FaceHasNoSurface)
                .with_status(SM_ERR_NULL_POINTER)
                .at(EntityRef::Face(face))
                .into_error()
        })?;
        let mut offset = OffsetSurface::new(
            self.k,
            distance,
            base.clone(),
            SurfaceId::Face(face),
            crate::surface::offset_surface::SS_UNKNOWN,
        )?;
        offset.set_allow_extension(true);
        let key = self.new_offset_key()?;
        self.solver.solver_mut().set_surface(
            which,
            Some(OffsetSurfaceSlot {
                key,
                surface: offset.clone(),
            }),
        )?;
        self.fillets
            .geom_mut(geom)?
            .set_offset_surface(which, Some(offset))?;
        Ok(())
    }

    /// Tangent of `curve` at its point nearest `point`, or `None` if unavailable.
    fn forward_direction_near(
        &self,
        curve: &crate::curve::curve::Curve,
        point: Point3,
    ) -> Result<Option<Vec3>> {
        let solutions = curve.global_point_solve(
            self.k,
            &curve.natural_interval(),
            SolverOperation::Minimize,
            point,
            EFF_ZERO_SQRT,
            SolutionRequested::Single,
            &GlobalPointSolveOptions {
                handle: Some(cliff_curve_handle(curve)),
                ..GlobalPointSolveOptions::default()
            },
        )?;
        let Some(solution) = solutions.get(0) else {
            return Ok(None);
        };
        let Some(&t) = solution.start.parameters.first() else {
            return Ok(None);
        };
        let Some(values) = ignored(curve.evaluate(self.k, t, 1, true, true))? else {
            return Ok(None);
        };
        Ok(values.get(1).copied())
    }

    /// Traces the rolling ball from `seam_v` in direction `explore_dir` on the solver's current
    /// offsets (storing the exploratory curves on `hop_geom`), classifies rail `which` against
    /// `hop_face`, and returns the smooth exit edge leading to an unvisited face, if any.
    #[allow(clippy::too_many_arguments)]
    fn explore_next_tangent_hop(
        &mut self,
        hop_geom: FilletGeomId,
        seam_v: VertexId,
        explore_dir: Vec3,
        which: usize,
        hop_face: FaceId,
        entry_edge: Option<EdgeId>,
        visited: &[FaceId],
    ) -> Result<Option<NextHop>> {
        let Some(vu) = self
            .fillets
            .vu_at_rail_end(seam_v, Some(hop_geom), None, None)?
        else {
            return Ok(None);
        };
        let seam_tsect = self.fillets.fillet_vertexuse(vu)?.tsect_pnt().clone();
        let seam_pt = self.fillets.vertex_point(seam_v)?;

        let off0 = offset_required(self.solver.solver().surface(0)?)?
            .surface
            .clone();
        let off1 = offset_required(self.solver.solver().surface(1)?)?
            .surface
            .clone();
        let surf0 = Surface::from(off0.surface);
        let surf1 = Surface::from(off1.surface);
        let mut dom0 = surf0.natural_uv_domain_with_nurb(self.k)?;
        let mut dom1 = surf1.natural_uv_domain_with_nurb(self.k)?;
        self.solver
            .setup_offset_extension(self.k, &surf0, &mut dom0)?;
        self.solver
            .setup_offset_extension(self.k, &surf1, &mut dom1)?;

        let approx_tol = self.solver.solver().approx_tol_3d;
        let ang_tol = self.solver.solver().ang_tol_rad;

        let mut fi: FilletIntersector<'_, '_, NoObject, FilletGeomId> =
            FilletIntersector::new(self.k, &surf0, &dom0, &surf1, &dom1, Some(hop_geom))?;
        let pid = fi.base.base.alloc_point(seam_tsect);
        let trace = [
            fi.base.base.surface(SrfIndex::First),
            fi.base.base.surface(SrfIndex::Second),
        ];
        let opts = PointIntersectionOptions {
            extend_before_start: false,
            extend_after_end: true,
            start_direction: Some(explore_dir),
            end_direction: None,
            approx_tol_3d: Some(approx_tol),
            ang_tol_rad: Some(ang_tol),
        };
        let traced = match IntersectorSolver::new(&mut *self.solver, trace) {
            Ok(mut is) => {
                ignored(fi.do_point_intersection(&mut is, self.fillets, self.k, &[pid], &opts))?
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        if traced.is_none() {
            return Ok(None);
        }

        let rail = self.rail_of(hop_geom, which)?;
        let Some(curve) = edge::curve(self.fillets.brep(), rail)?.cloned() else {
            return Ok(None);
        };
        let primary = caller(
            eu::primary_edgeuse(self.fillets.brep(), rail)?,
            Solver::RailEdgeUseMissing { rail },
        )?;
        let mate = eu::mate(self.fillets.brep(), primary)?;
        let uv_curve = match mate {
            Some(m) => self.fillets.brep().edgeuse(m)?.uv_trim_curve.clone(),
            None => None,
        };
        let intervals = classify_free_curve_on_face(
            self.k,
            self.target,
            self.fillets.brep(),
            hop_face,
            &curve,
            curve.natural_interval(),
            uv_curve.as_ref(),
            approx_tol,
        )?;
        let near_tol = approx_tol.max(self.target.tolerance()) * 10.0;
        let mut entered = false;
        let mut candidate: Option<(EdgeId, f64, f64)> = None;
        for ivl in &intervals {
            let mid_class = ivl.mid.point_class();
            if mid_class == PointClassType::Unknown {
                if entered {
                    break;
                }
                // Skip a tiny numerical sliver right at `seam_v` before entering `hop_face`.
                let end_pt = curve.evaluate_point(self.k, ivl.interval.max())?;
                if end_pt.distance(seam_pt) <= near_tol {
                    continue;
                }
                break;
            }
            entered = true;
            if ivl.end.point_class() != PointClassType::Edge {
                continue;
            }
            let Some(EntityRef::Edge(e)) = ivl.end.object().and_then(|o| o.target_entity().ok())
            else {
                continue;
            };
            let end_pt = curve.evaluate_point(self.k, ivl.interval.max())?;
            if entry_edge == Some(e) && end_pt.distance(seam_pt) <= near_tol {
                continue;
            }
            // Ignore seam edges of `hop_face` itself (both sides are `hop_face`).
            let faces = edge::faces(self.target, e, None)?;
            if !faces.iter().any(|&f| f != hop_face) {
                continue;
            }
            candidate = Some((e, ivl.end.t_param(), ivl.interval.max()));
            break;
        }
        let Some((exit_edge, edge_param, curve_param)) = candidate else {
            return Ok(None);
        };
        let Some(&next_face) = edge::faces(self.target, exit_edge, None)?
            .iter()
            .find(|&&f| f != hop_face)
        else {
            return Ok(None);
        };
        if visited.contains(&next_face) {
            return Ok(None);
        }
        let tol = self
            .solver
            .rollover_tolerance(self.k, self.target)?
            .min(self.solver.solver().tangency_tolerance);
        let (tangent, opposite_normals) =
            crate::blend::fillet_solver::p1::test_manifold_tangent_rollover_at(
                self.k,
                self.target,
                exit_edge,
                edge_param,
                tol,
            )?;
        if !tangent {
            return Ok(None);
        }
        let exit_pt = curve.evaluate_point(self.k, curve_param)?;
        Ok(Some(NextHop {
            edge: exit_edge,
            next_face,
            opposite_normals,
            exit_pt,
        }))
    }
}
