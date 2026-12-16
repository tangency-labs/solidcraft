//! Per-edge two-offset preparation using the session's existing solver lifecycle.
//!
//! Upstream: `source/SMLib/src/SmFilletExecutive.cpp`,
//! `source/SMLib/src/SmFilletStandardSolver.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletSession::prepare_per_edge_two_offsets`] | `SetFilletParameters` setup with `SmConstantRadiusFS::pdOptSecondRadius` |
//! | [`FilletSession::prepare_chamfers`] | not upstream (#2486): chamfers by their sizes, kept in their definitions |
//! | [`FilletSession::prepare_chamfers_along`] | not upstream: the same, each first size along a face the caller names |
//!
//! Deviations: explicit generator descriptors replace cross-section type codes.
//! List sizes and live edges are checked before changing session state. A knife edge's
//! chamfer of equal distances has no wedge for its definition: it is the linear section on the
//! ball of radius the distance (#2793's rig cases). No recursion.

use super::{FilletBody, FilletObject, FilletSession, FilletSurfaceGenerator};
use crate::blend::blend_refusal::{chains_among, setback_below_resolution, BlendRefusal};
use crate::blend::chamfer_side::{narrowest_wedge_station, widest_wedge_bound};
use crate::blend::fillet_executive::p2::FilletParametersAccess;
use crate::blend::fillet_solver::p5::is_knife_edge;
use crate::math::det;
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, EdgeId, EdgeuseId};
use crate::{EntityRef, Kernel, Result, SolidError};

/// The operation path of [`FilletSession::prepare_per_edge_two_offsets`]'s errors.
const OP: &str = "blend::fillet_executive::session::prepare_per_edge_two_offsets";

/// The operation path of [`FilletSession::prepare_chamfers_along`]'s errors (and so of
/// [`FilletSession::prepare_chamfers`]'s).
const OP_ALONG: &str = "blend::fillet_executive::session::prepare_chamfers_along";

/// A reviewed defect of the preparation at `op`: a list entry, edge use or definition it
/// checked or built itself before reading it, `why` saying why it is there. Status `SM_ERR_INVALID_INPUT`, as
/// the phrase cause it replaces had.
fn defect(op: &'static str, why: &'static str) -> SolidError {
    crate::error::Failure::new(op, crate::error::blend::BlendFailure::Defect { why })
        .with_status(crate::error::SM_ERR_INVALID_INPUT)
        .into_error()
}

/// The caller's chamfer size for edge `id` is not one it can take.
fn size_invalid(id: EdgeId) -> SolidError {
    SolidError::blend_at(
        OP_ALONG,
        crate::error::blend::BlendFailure::ChamferSizeInvalid,
        EntityRef::Edge(id),
    )
}

/// The caller's lists for `edges` edges: none empty where a value is needed (`lengths`
/// each with whether it may be empty), else one value or one per edge.
fn check_lists(op: &'static str, edges: usize, lengths: &[(usize, bool)]) -> Result<()> {
    if edges == 0 {
        return Err(SolidError::blend(
            op,
            crate::error::blend::BlendFailure::NoEdgesGiven,
        ));
    }
    for &(given, may_be_empty) in lengths {
        if !(given == edges || given == 1 || (may_be_empty && given == 0)) {
            return Err(SolidError::blend(
                op,
                crate::error::blend::BlendFailure::PerEdgeListLength { edges, given },
            ));
        }
    }
    Ok(())
}

/// Why a list entry is there: the caller's lists are checked one value or one per edge
/// ([`check_lists`]) before any is read, and the run-on edges added take one each.
const LISTS_CHECKED: &str = "the lists are checked one value or one per edge before any entry is read, and each run-on edge added takes one";

/// Why an edge's per-edge entry is there: the preparation pushes one per edge in order.
const ONE_PER_EDGE: &str =
    "the preparation pushes one wedge, measure and chain entry per edge, in the edges' order";

/// Why an edge's radial edge use is there: [`FilletSession::blendable_edgeuse`] has just
/// returned its blend edge use, which it refuses for an edge without two faces (a lamina).
const RADIAL_OF_BLENDABLE: &str =
    "the edge's blend edge use was just found, which needs the edge to lie between two faces";

/// The support a chamfer's first size is along: one of its edge's two faces, as the
/// caller named it, or support 1 or 2 of the edge's blend edge use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Along {
    Support { second: bool },
    Face(crate::topology::FaceId),
}

/// The tangency of a solver these prepare, radians: 10 degrees.
const TANGENCY: f64 = 10.0 * (crate::math::PI / 180.0);

/// How many of a chain's edge tolerances the smallest setback keeps at its widest station: a
/// bound that is open, as a refusal's fit size is (`docs/generic-blend.md`, §3.5).
const FOLD_MARGIN: f64 = 1000.0;

fn value<T: Copy>(op: &'static str, values: &[T], index: usize) -> Result<T> {
    values
        .get(if values.len() == 1 { 0 } else { index })
        .copied()
        .ok_or_else(|| defect(op, LISTS_CHECKED))
}

/// The refusal of `size` on edge `id` at `wedge`, which [`ChamferDefinition::new`] refused:
/// [`BlendRefusal::ChamferAngleTooLarge`] for a good angle past a good wedge's room, else
/// native invalid input.
fn refused_size(id: EdgeId, size: ChamferSize, wedge: f64) -> SolidError {
    match size {
        ChamferSize::DistanceAngle { angle, .. }
            if wedge > 0.0
                && wedge < crate::math::PI
                && angle > 0.0
                && angle.is_finite()
                && angle + wedge >= crate::math::PI =>
        {
            BlendRefusal::ChamferAngleTooLarge {
                edge: id,
                angle,
                largest: crate::math::PI - wedge,
            }
            .error(OP_ALONG, crate::error::SM_ERR_INVALID_INPUT)
        }
        _ => size_invalid(id),
    }
}

/// Whether edge use `u` bounds a face on a plane.
fn on_plane(b: &crate::Brep, u: EdgeuseId) -> Result<bool> {
    let Some(face) = eu1::face(b, u)? else {
        return Ok(false);
    };
    Ok(crate::topology::face::p2::surface(b, face)?
        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))))
}

/// The wedge edge `index`'s chamfer is measured at. `wedges` are the edges' wedges (at their
/// middles, or where narrowest on a closed chain with no planar edge of its size),
/// `between_planes` which edges lie between two planes, `alike` which edges are one chamfer
/// with it (its tangent chain's, of its size).
///
/// An edge between planes keeps its own wedge: it holds there all along, so the sizes do. On
/// any other edge the wedge is the chain's edges' between planes, so its offsets are theirs;
/// where those differ no one pair of offsets holds the sizes on them all, and the edge keeps
/// its own and reports the conflicting planar wedges. Without a planar reference it is the
/// narrowest of the chain, whose offsets are the smallest, so
/// the setbacks are nowhere much past the sizes asked; unequal sizes can fold at it
/// ([`unfolded_wedge`]).
fn chain_wedge(
    wedges: &[f64],
    between_planes: &[bool],
    index: usize,
    alike: impl Fn(usize) -> Result<bool>,
) -> Result<(f64, bool)> {
    let own = wedges
        .get(index)
        .copied()
        .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
    if between_planes.get(index).copied().unwrap_or(false) {
        return Ok((own, false));
    }
    let mut anchor: Option<f64> = None;
    let mut narrowest = own;
    for (other, (&w, &planes)) in wedges.iter().zip(between_planes).enumerate() {
        if !alike(other)? {
            continue;
        }
        if w < narrowest {
            narrowest = w;
        }
        if planes {
            // the rounding of an angle measured from two unit vectors
            let room = 64.0 * f64::EPSILON / det::sin(w);
            match anchor {
                Some(a) if (a - w).abs() > room => return Ok((own, true)),
                Some(_) => {}
                None => anchor = Some(w),
            }
        }
    }
    Ok((anchor.unwrap_or(narrowest), false))
}

/// Whether every planar edge in the same chamfer chain produces offsets within `tol` of the
/// first planar edge's offsets. Tiny sketch or boolean plane-normal noise can exceed
/// [`chain_wedge`]'s machine-epsilon check while shifting the chamfer offsets by orders of
/// magnitude less than the body's modeling tolerance; keeping the constant-offset anchor
/// avoids dropping exact analytic blend surfaces for station-wise procedural surfaces.
fn planar_anchor_within_tolerance(
    wedges: &[f64],
    between_planes: &[bool],
    size: ChamferSize,
    tol: f64,
    alike: impl Fn(usize) -> Result<bool>,
) -> Result<Option<f64>> {
    let mut anchor: Option<(f64, [f64; 2])> = None;
    for (other, (&w, &planes)) in wedges.iter().zip(between_planes).enumerate() {
        if !planes || !alike(other)? {
            continue;
        }
        let Ok(def) = ChamferDefinition::new(size, w) else {
            return Ok(None);
        };
        let Ok(offsets) = def.offsets() else {
            return Ok(None);
        };
        match anchor {
            None => anchor = Some((w, offsets)),
            Some((_, [a0, a1])) => {
                let [o0, o1] = offsets;
                if (a0 - o0).abs() > tol || (a1 - o1).abs() > tol {
                    return Ok(None);
                }
            }
        }
    }
    Ok(anchor.map(|(w, _)| w))
}

/// The wedge a chamfer of setbacks `setbacks` is measured at, on a chain measured at `narrowest`
/// whose faces open to `widest`: `narrowest`, or the least wedge past it at which no station
/// folds. Measured at `a`, the setback along a face at wedge `w` is `(d_1 - d_2 cos a + (d_2 -
/// d_1 cos a) cos w) / (sin a sin w)` ([`ChamferDefinition::of_offsets`]), which falls as `w`
/// grows; `sin a <= 1`, so it is at least `margin` where the numerator is at least `margin sin
/// w`, a bound on `cos a` for each of the two faces. The numerator's form never folds equal
/// setbacks. The bound stops at `widest`, where the setbacks are as asked.
fn unfolded_wedge(narrowest: f64, setbacks: [f64; 2], widest: f64, margin: f64) -> f64 {
    let [d1, d2] = setbacks;
    let (sin_w, cos_w) = det::sin_cos(widest);
    let mut most = 1.0_f64;
    for (a, b) in [(d1, d2), (d2, d1)] {
        let across = b + a * cos_w;
        if across > 0.0 {
            most = most.min((a + b * cos_w - margin * sin_w) / across);
        }
    }
    // clamp: constant bounds, the lower below the upper (cannot panic)
    let least = det::acos(most.clamp(-1.0, 1.0));
    narrowest.max(least.min(widest))
}

/// The wedge between the faces of edge `id` where it is narrowest along the edge
/// ([`narrowest_wedge_station`]), to within about one edge tolerance of a chamfer of `size`'s
/// offsets: the search's gap on the normals' cosine is the edge's tolerance over twice the
/// size's reach; that gap is given with the wedge. `None` where the faces cannot be enclosed (a
/// trim curve that is no B-spline, a face with no net, a normal whose side cannot be told) or
/// the station's binormals cannot be evaluated (an end at a pole): the edge keeps its middle's.
fn narrowest_wedge(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    size: ChamferSize,
) -> Result<Option<(f64, f64)>> {
    let reach = size.right_wedge_reach();
    let gap = edge::tolerance(b, id)? / (2.0 * reach);
    if !(gap.is_finite() && gap > 0.0) {
        return Ok(None);
    }
    let t = match narrowest_wedge_station(k, b, id, gap) {
        Ok(t) => t,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let u0 = edge::blend_edgeuse(k, b, id)?
        .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
    let u1 = eu1::radial(b, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
    match wedge_at(k, b, u0, u1, t) {
        Ok(w) => Ok(Some((w, gap))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The wedge between the faces of edge uses `u0`, `u1` at parameter `t` of their edge.
fn wedge_at(k: &Kernel, b: &mut crate::Brep, u0: EdgeuseId, u1: EdgeuseId, t: f64) -> Result<f64> {
    let o = BinormalOptions::default();
    let b0 = evaluate_binormal(k, b, u0, t, false, &o)?
        .binormal
        .unitize()?;
    let b1 = evaluate_binormal(k, b, u1, t, false, &o)?
        .binormal
        .unitize()?;
    // clamp: constant bounds, the lower below the upper (cannot panic)
    Ok(det::acos(b0.dot(b1).clamp(-1.0, 1.0)))
}

/// Edge `e`'s frame at its vertex `v`: the unit tangent leaving `v` and the unit binormals
/// into its two faces there. `None` where `v` is not one end of `e` (a closed edge's included) or
/// a direction cannot be evaluated: undecided, so nothing is joined there.
fn frame_leaving(
    k: &Kernel,
    b: &mut crate::Brep,
    e: EdgeId,
    v: crate::topology::VertexId,
) -> Result<Option<(crate::math::Vec3, [crate::math::Vec3; 2])>> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    if start == end {
        return Ok(None);
    }
    let at_start = start == Some(v);
    if !at_start && end != Some(v) {
        return Ok(None);
    }
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let t = if at_start { interval.min() } else { interval.max() };
    let o = BinormalOptions::default();
    let unit = |r: Result<crate::math::Vec3>| -> Result<Option<crate::math::Vec3>> {
        match r.and_then(|w| w.unitize()) {
            Ok(w) => Ok(Some(w)),
            Err(err) if err.is_cancelled() => Err(err),
            Err(_) => Ok(None),
        }
    };
    let tangent = unit(edge::end_tangent(k, b, e, at_start))?;
    let b0 = unit(evaluate_binormal(k, b, u0, t, false, &o).map(|x| x.binormal))?;
    let b1 = unit(evaluate_binormal(k, b, u1, t, false, &o).map(|x| x.binormal))?;
    let (Some(tangent), Some(b0), Some(b1)) = (tangent, b0, b1) else {
        return Ok(None);
    };
    Ok(Some((if at_start { tangent } else { -tangent }, [b0, b1])))
}

/// Not the fork's: joins into one chain (`chains`, [`chains_among`]'s numbers) the edges of
/// `edges` that run on into each other at a shared vertex where both their faces change, each
/// across a smooth edge (a straight seam between flats running on over a pair of corner radii
/// into a curved seam): they leave the vertex opposite to each other within `tangency` radians
/// and each face of one has the other's tangent plane there (the binormals into the faces
/// agree pairwise within `tangency`), so a blend's section passes from one to the other
/// unchanged. [`chains_among`] follows a run only along a face the two edges share. Returns
/// which edges were joined so.
///
/// # Errors
/// Those of the topology queries and [`SolidError::Cancelled`] from the evaluations.
fn join_across_smooth_faces(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    tangency: f64,
    chains: &mut [usize],
) -> Result<Vec<bool>> {
    let mut joined = vec![false; edges.len()];
    let cos_tol = det::cos(tangency);
    for (i, &ei) in edges.iter().enumerate() {
        for (j, &ej) in edges.iter().enumerate().skip(i + 1) {
            let (Some(&ci), Some(&cj)) = (chains.get(i), chains.get(j)) else {
                continue;
            };
            if ci == cj {
                continue;
            }
            let (si, ei_end) = edge::start_end_vertices(b, ei)?;
            let (sj, ej_end) = edge::start_end_vertices(b, ej)?;
            for v in [si, ei_end].into_iter().flatten() {
                if Some(v) != sj && Some(v) != ej_end {
                    continue;
                }
                let (Some((ti, [a0, a1])), Some((tj, [c0, c1]))) =
                    (frame_leaving(k, b, ei, v)?, frame_leaving(k, b, ej, v)?)
                else {
                    continue;
                };
                let same = |p: crate::math::Vec3, q: crate::math::Vec3| p.dot(q) > cos_tol;
                let faces_agree = (same(a0, c0) && same(a1, c1)) || (same(a0, c1) && same(a1, c0));
                if ti.dot(tj) < -cos_tol && faces_agree {
                    for c in chains.iter_mut() {
                        if *c == cj {
                            *c = ci;
                        }
                    }
                    for x in [i, j] {
                        if let Some(flag) = joined.get_mut(x) {
                            *flag = true;
                        }
                    }
                    break;
                }
            }
        }
    }
    Ok(joined)
}

impl FilletSession<'_> {
    /// Prepare constant-radius solvers with independent offsets for their first
    /// and second support surfaces. Use [`FilletSurfaceGenerator::Linear`] for
    /// two-distance chamfers. Each list has either one entry for all edges or one
    /// entry per edge. The offsets follow [`Self::blend_edgeuse`]'s surface order.
    ///
    /// Resets the same execution switches and preparation bookkeeping as
    /// `SetFilletParameters` (including disabling global merge), and splits the filleted
    /// edges' vertices by fans as it does. Solvers use four times the edge tolerance for
    /// approximation, 20 degrees for angle and 10 degrees for tangency. A shared
    /// generator is retained before loading; per-edge generators are retained
    /// after loading each solver. Initialization is set only when all loads
    /// succeed. Set execution switches after preparation, as for the existing
    /// per-edge preparation helpers.
    ///
    /// # Errors
    /// [`BlendFailure::NoEdgesGiven`](crate::error::blend::BlendFailure::NoEdgesGiven),
    /// [`BlendFailure::PerEdgeListLength`](crate::error::blend::BlendFailure::PerEdgeListLength)
    /// for a list neither one entry nor one per edge,
    /// [`BlendFailure::EdgeNotInTarget`](crate::error::blend::BlendFailure::EdgeNotInTarget)
    /// for a dead edge, and those of [`Self::blendable_edgeuse`] for an edge without a blend
    /// edge use. Constructor and loader errors propagate, leaving
    /// prior successful loads in the session, as in `SetFilletParameters`.
    pub fn prepare_per_edge_two_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        first: &[f64],
        second: &[f64],
        generators: &[FilletSurfaceGenerator],
    ) -> Result<()> {
        self.prepare_two_offsets(k, edges, first, second, generators, &[])
    }

    fn prepare_two_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        first: &[f64],
        second: &[f64],
        generators: &[FilletSurfaceGenerator],
        chamfers: &[Option<ChamferDefinition>],
    ) -> Result<()> {
        check_lists(
            OP,
            edges.len(),
            &[
                (first.len(), false),
                (second.len(), false),
                (generators.len(), false),
                (chamfers.len(), true),
            ],
        )?;
        let live_edges = crate::topology::brep::edges(self.target(), None)?;
        if let Some(index) = edges.iter().position(|id| !live_edges.contains(id)) {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::EdgeNotInTarget { index },
            ));
        }

        self.executive.initialized = false;
        self.executive.reset_parameter_state();
        let objects: Vec<_> = edges
            .iter()
            .map(|&id| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)))
            .collect();
        let points = self.objects.parameters_split_blended_vertex_fans(
            k,
            FilletObject::Body(FilletBody::Target),
            &objects,
        )?;
        self.executive.fan_split_points.extend(points);

        let shared = if generators.len() == 1 {
            Some(self.add_surface_generator(value(OP, generators, 0)?)?)
        } else {
            None
        };
        for (index, &id) in edges.iter().enumerate() {
            let edgeuse = self.blendable_edgeuse(k, id)?;
            let approx_tol = 4.0 * edge::tolerance(self.target(), id)?;
            let chamfer = if chamfers.is_empty() {
                None
            } else {
                value(OP, chamfers, index)?
            };
            let r1 = value(OP, first, index)?;
            let angle = 20.0 * (crate::math::PI / 180.0);
            let solver = if chamfer
                .and_then(ChamferDefinition::constant_setback)
                .is_some()
            {
                // The constant-distance solver seeds a radius of chord / sqrt(2).
                // Use the radius from this edge's reference wedge as the seed.
                self.new_constant_distance_solver(
                    k,
                    edgeuse,
                    r1 * std::f64::consts::SQRT_2,
                    approx_tol,
                    angle,
                    TANGENCY,
                )?
            } else {
                self.new_constant_radius_solver_with_second(
                    k,
                    edgeuse,
                    r1,
                    value(OP, second, index)?,
                    approx_tol,
                    angle,
                    TANGENCY,
                )?
            };
            if let Some(definition) = chamfer {
                let retained = self.objects.solver_mut(solver)?;
                if let super::SolverObject::ConstantRadius(cr) = retained {
                    // The surfaces already carry the signed offsets from the edge sector.
                    // The tracer takes lengths and the normal directions towards their centre.
                    for (r, side) in cr.fillet_radii.iter_mut().zip(&mut cr.solver.orientations) {
                        if *r < 0.0 {
                            *r = -*r;
                            *side = -*side;
                        }
                    }
                }
                retained.base_mut().chamfer = Some(definition);
                self.prepare_closed_chamfer_supports(k, id, solver)?;
            }
            self.load_solver(k, solver)?;
            let generator = match shared {
                Some(generator) => generator,
                None => self.add_surface_generator(value(OP, generators, index)?)?,
            };
            self.set_solver_generator(solver, generator)?;
            if value(OP, generators, index)? == FilletSurfaceGenerator::Conic {
                self.check_conic_room(k, id, solver, r1)?;
            }
        }
        self.executive.initialized = true;
        Ok(())
    }

    /// A conic's rails must stay on their own faces. Use the two-offset fit
    /// witness on the far boundaries before the blend can remove one of them.
    fn check_conic_room(
        &mut self,
        k: &Kernel,
        edge: EdgeId,
        solver: crate::blend::fillet_geom::p1::FilletSolverId,
        offset: f64,
    ) -> Result<()> {
        use crate::blend::fillet_executive::{FitKind, NoRoomReason};
        use crate::error::blend::BlendFailure;

        let current = self
            .objects
            .solvers
            .get_mut(solver.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| defect(OP, "the conic solver was just loaded"))?;
        let Some(fit) =
            super::fit_size::largest_size_on_its_faces(k, self.objects.target, current, None)?
        else {
            return Ok(());
        };
        let asked = match fit.kind {
            FitKind::Scale => 1.0,
            FitKind::Radius => offset,
            FitKind::Chord => return Ok(()),
        };
        if fit.size < asked {
            return Err(SolidError::blend_at(
                OP,
                BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
                fit.face.map_or(EntityRef::Edge(edge), EntityRef::Face),
            ));
        }
        Ok(())
    }

    /// The rails of a closed edge return to the same vertex. An interpolation of a
    /// smooth offset wall can give different normals on the two sides of its seam.
    /// Recover its defining surface from the target face: the solver's evaluation
    /// copy deliberately leaves construction definitions behind.
    fn prepare_closed_chamfer_supports(
        &mut self,
        k: &Kernel,
        edge: EdgeId,
        solver_id: crate::blend::fillet_geom::p1::FilletSolverId,
    ) -> Result<()> {
        use crate::blend::fillet_custom_solver::SurfaceId;
        use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};

        let (start, end) = edge::start_end_vertices(self.target(), edge)?;
        if start.is_none() || start != end {
            return Ok(());
        }
        let tolerance = self.target().tolerance();
        let solver = self
            .objects
            .solvers
            .get_mut(solver_id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| defect(OP, "the solver was just constructed"))?
            .base_mut();
        let mut replacements = [None, None];
        for (slot, replacement) in solver.surfaces.iter().zip(&mut replacements) {
            let Some(slot) = slot else { continue };
            let SurfaceId::Face(face) = slot.surface.base_id else {
                continue;
            };
            let Some(original) = self.objects.target.face(face)?.surface.as_ref() else {
                continue;
            };
            let Some(definition) = original.offset_definition() else {
                continue;
            };
            let offset = &slot.surface.surface;
            let Some(mut support) = definition.closed_chamfer_support(
                k,
                original,
                offset.offset_distance(),
                tolerance,
            )?
            else {
                continue;
            };
            support.restore_owner_state(original);
            let mut rebuilt = OffsetSurface::new(
                k,
                offset.offset_distance(),
                support,
                offset.owns_surface(),
                SS_UNKNOWN,
            )?;
            rebuilt.set_allow_extension(offset.allow_extension());
            *replacement = Some(rebuilt);
        }
        if replacements.iter().any(Option::is_some) {
            for (slot, rebuilt) in solver.surfaces.iter_mut().zip(replacements) {
                if let (Some(slot), Some(rebuilt)) = (slot, rebuilt) {
                    slot.surface.surface = rebuilt;
                }
            }
            // The selected edge's clearance admits its old trim. Fit the new
            // rails and section at the accuracy required of the result body.
            solver.approx_tol_3d = solver.approx_tol_3d.min(tolerance);
            solver.finish_construction(k, &mut self.objects.pseudo)?;
        }
        Ok(())
    }

    /// Chamfers `edges` by their sizes (`sizes`: one for all edges or one per edge): two
    /// distances, a distance and an angle, or a chord. Each edge's sizes are converted to
    /// its two offsets at the wedge between its faces (the angle between the directions
    /// into them, [`ChamferDefinition::offsets`]); the edges of one size on a tangent chain
    /// ([`chains_among`]) are one chamfer, measured at the wedge of its edges between planes
    /// (at their middles), else at the narrowest of its edges' wedges: on a closed chain
    /// where each is narrowest along its edge ([`narrowest_wedge`], not where its vertices
    /// put its middle, #25530), on an open one at their middles; moved up to where no station
    /// folds ([`unfolded_wedge`]), so their rails meet where they run on into each
    /// other. If the planar wedges require different offsets, a symmetric chamfer on
    /// the intervening curved faces keeps its setback at every station. The linear
    /// section joins its rails and the solver keeps the sizes: the
    /// chamfer's surface is its definition, the
    /// chord of order 0, and keeps them too. A distance is along the edge's blend edge
    /// use's face (support 1) or its radial mate's (support 2); an angle is to support 1.
    /// With fixed offsets on a curved face, the sizes hold where the wedge was
    /// measured ([`crate::surface::procedural_blend::chamfer`]). Not upstream (solidcore's, #2486).
    ///
    /// # Errors
    ///
    /// Those of [`Self::prepare_per_edge_two_offsets`], at
    /// `blend::fillet_executive::session::prepare_chamfers_along`;
    /// [`BlendFailure::ChamferSizeInvalid`](crate::error::blend::BlendFailure::ChamferSizeInvalid)
    /// at the edge for faces that do not make a wedge there (tangent, or folded back other
    /// than a knife edge chamfered at equal distances, which is the chord between the contacts
    /// of the ball of radius the distance), sizes or setbacks that are not finite and
    /// positive, or normal offsets that overflow;
    /// [`BlendRefusal::ChamferAngleTooLarge`] for an angle past the wedge's room;
    /// [`BlendFailure::SizeBelowResolution`](crate::error::blend::BlendFailure::SizeBelowResolution)
    /// at the edge for a setback (a distance, or one computed from an angle or a chord at
    /// the wedge) below eight times the body's tolerance, along either face.
    pub fn prepare_chamfers(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
    ) -> Result<()> {
        self.prepare_chamfers_along(k, edges, sizes, &[])
            .map(|_| ())
    }

    /// `edges`, `sizes` and the support each edge's first size is along, with the edges the
    /// chamfers run on into across seams' vertices (`super::runs_on_across_seams`): each
    /// takes its picked edge's size along the same face, so a chamfer never ends at a seam
    /// (#2864). Where `along` is empty a picked edge's size is along its support 1, and a
    /// run-on edge's along its support 1 or, where its blend edge use lies on the picked
    /// edge's other face, its support 2.
    fn chamfers_run_on(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
    ) -> Result<(Vec<EdgeId>, Vec<ChamferSize>, Vec<Along>)> {
        let run_ons = super::runs_on_across_seams(
            k,
            self.objects.target,
            edges,
            crate::math::rad_to_deg(TANGENCY),
        )?;
        let (mut edges, mut sizes) = (edges.to_vec(), sizes.to_vec());
        let mut supports: Vec<Along> = if along.is_empty() {
            vec![Along::Support { second: false }; edges.len()]
        } else {
            along.iter().map(|&face| Along::Face(face)).collect()
        };
        for run_on in run_ons {
            edges.push(run_on.edge);
            if sizes.len() != 1 {
                sizes.push(value(OP_ALONG, &sizes, run_on.source)?);
            }
            supports.push(match value(OP_ALONG, &supports, run_on.source)? {
                Along::Face(face) => Along::Face(face),
                Along::Support { second } => Along::Support {
                    second: second != run_on.flipped,
                },
            });
        }
        Ok((edges, sizes, supports))
    }

    /// [`Self::prepare_chamfers`], with each edge's first size along the face `along` names
    /// (empty: support 1 for every edge; else one face per edge, either face of its edge),
    /// and the offsets each edge's solver was given, `[support 1, support 2]` per edge (those
    /// of `edges` in order, then those of the edges they run on into across seams' vertices,
    /// `chamfers_run_on`). A
    /// size along support 2 is kept as it was asked when it is two distances (swapped onto
    /// the supports); a distance and an angle to support 2 is kept as its two setbacks at the
    /// wedge, as no size names an angle to support 2. Not upstream (solidcore's).
    ///
    /// # Errors
    ///
    /// Those of [`Self::prepare_chamfers`];
    /// [`BlendFailure::PerEdgeListLength`](crate::error::blend::BlendFailure::PerEdgeListLength)
    /// for `along` neither empty nor one face per edge, and
    /// [`BlendFailure::ChamferFaceNotOfEdge`](crate::error::blend::BlendFailure::ChamferFaceNotOfEdge)
    /// at the edge for a face that is neither of its edge's.
    pub fn prepare_chamfers_along(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
    ) -> Result<Vec<[f64; 2]>> {
        self.prepare_sized_offsets(k, edges, sizes, along, FilletSurfaceGenerator::Linear)
    }

    /// Prepare a tangent conic on the rails of two face setbacks.
    ///
    /// # Errors
    /// As for [`Self::prepare_chamfers_along`], or an edge whose offsets cross a support.
    pub fn prepare_conics_along(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
    ) -> Result<()> {
        self.prepare_sized_offsets(k, edges, sizes, along, FilletSurfaceGenerator::Conic)
            .map(|_| ())
    }

    fn prepare_sized_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
        generator: FilletSurfaceGenerator,
    ) -> Result<Vec<[f64; 2]>> {
        let conic = generator == FilletSurfaceGenerator::Conic;
        check_lists(OP_ALONG, edges.len(), &[(sizes.len(), false)])?;
        if !(along.is_empty() || along.len() == edges.len()) {
            return Err(SolidError::blend(
                OP_ALONG,
                crate::error::blend::BlendFailure::PerEdgeListLength {
                    edges: edges.len(),
                    given: along.len(),
                },
            ));
        }
        let (edges, sizes, along) = if conic {
            let supports = if along.is_empty() {
                vec![Along::Support { second: false }; edges.len()]
            } else {
                along.iter().copied().map(Along::Face).collect()
            };
            (edges.to_vec(), sizes.to_vec(), supports)
        } else {
            self.chamfers_run_on(k, edges, sizes, along)?
        };
        let (edges, sizes, along) = (edges.as_slice(), sizes.as_slice(), along.as_slice());
        let mut wedges = Vec::new();
        let mut between_planes = Vec::new();
        let mut knife = Vec::new();
        let knife_tol = k.tolerances.ang_tol_deg * (crate::math::PI / 180.0);
        for &id in edges {
            let u0 = self.blendable_edgeuse(k, id)?;
            let target: &mut crate::Brep = &mut *self.objects.target;
            let u1 =
                eu1::radial(target, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
            // a knife edge has no wedge: none to measure, and none its chain could take
            let is_knife = is_knife_edge(k, target, id, knife_tol)?;
            knife.push(is_knife);
            if is_knife {
                wedges.push(0.0);
                between_planes.push(false);
                continue;
            }
            let t = target
                .edge(id)
                .map_err(|_| {
                    defect(
                        OP_ALONG,
                        "the edge's blend edge use was just found, so the edge is live",
                    )
                })?
                .interval
                .evaluate(0.5);
            wedges.push(wedge_at(k, target, u0, u1, t)?);
            between_planes.push(on_plane(target, u0)? && on_plane(target, u1)?);
        }
        let target: &mut crate::Brep = &mut *self.objects.target;
        let mut chains = chains_among(k, target, edges, TANGENCY)?;
        let smooth_joined = join_across_smooth_faces(k, target, edges, TANGENCY, &mut chains)?;
        // an edge of a closed chain with no planar edge of its size is measured where its
        // wedge is narrowest, not at its middle, which its vertices place (#25530); an open
        // chain keeps its middles, as before (its narrowest is a separate change)
        for index in 0..edges.len() {
            let size = value(OP_ALONG, sizes, index)?;
            let mut anchored = false;
            let mut ends: Vec<Option<crate::topology::VertexId>> = Vec::new();
            for other in 0..edges.len() {
                if chains.get(index) != chains.get(other)
                    || knife.get(other).copied().unwrap_or(false)
                    || value(OP_ALONG, sizes, other)? != size
                {
                    continue;
                }
                anchored |= between_planes.get(other).copied().unwrap_or(false);
                let id = edges
                    .get(other)
                    .copied()
                    .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                let (start, end) = edge::start_end_vertices(target, id)?;
                ends.extend([start, end]);
            }
            // closed: every end of the chain's edges is another's (or the same edge's) start
            let closed = ends
                .iter()
                .all(|v| v.is_some() && ends.iter().filter(|w| *w == v).count() == 2);
            if anchored || !closed || knife.get(index).copied().unwrap_or(false) {
                continue;
            }
            let (Some(&id), Some(middle)) = (edges.get(index), wedges.get(index).copied()) else {
                return Err(defect(OP_ALONG, ONE_PER_EDGE));
            };
            if let Some((narrowest, gap)) = narrowest_wedge(k, target, id, size)? {
                // the search's gap or the rounding of an angle from two unit vectors: an edge
                // whose wedge is constant to within either keeps its middle's
                let room = gap.max(64.0 * f64::EPSILON) / det::sin(middle);
                if narrowest < middle - room {
                    if let Some(slot) = wedges.get_mut(index) {
                        *slot = narrowest;
                    }
                }
            }
        }
        // each edge's wedge: its chain's, past where unequal sizes fold (`unfolded_wedge`)
        let mut measured = Vec::new();
        let mut widest: Vec<Option<f64>> = vec![None; edges.len()];
        for index in 0..edges.len() {
            if knife.get(index).copied().unwrap_or(false) {
                measured.push((0.0, false, false));
                continue;
            }
            let size = value(OP_ALONG, sizes, index)?;
            let alike = |other: usize| -> Result<bool> {
                Ok(chains.get(index) == chains.get(other)
                    && !knife.get(other).copied().unwrap_or(false)
                    && value(OP_ALONG, sizes, other)? == size)
            };
            let (mut wedge, mut conflicting_planes) =
                chain_wedge(&wedges, &between_planes, index, alike)?;
            if conflicting_planes {
                if let Some(anchor) = planar_anchor_within_tolerance(
                    &wedges,
                    &between_planes,
                    size,
                    0.5 * target.tolerance(),
                    alike,
                )? {
                    wedge = anchor;
                    conflicting_planes = false;
                }
            }
            let mut on_chain = Vec::new();
            let mut uniform = true;
            for other in 0..edges.len() {
                if alike(other)? {
                    on_chain.push(other);
                } else if chains.get(index) == chains.get(other) {
                    // A differently sized chamfer or a knife edge still has a fixed
                    // offset at a Join. Keep the existing compatibility check there.
                    uniform = false;
                }
            }
            let planes = |i: &usize| between_planes.get(*i).copied().unwrap_or(false);
            let setbacks = ChamferDefinition::new(size, wedge).map(|c| c.setbacks());
            if let (false, Ok([d1, d2])) = (on_chain.iter().any(planes), setbacks) {
                if d1 != d2 {
                    let mut tolerance = 0.0_f64;
                    for &other in &on_chain {
                        let id = edges.get(other).copied().ok_or_else(|| {
                            defect(OP_ALONG, "the chain's members are indices of the edges")
                        })?;
                        tolerance = tolerance.max(edge::tolerance(target, id)?);
                    }
                    // the bound's gap moves the fold test's numerator by at most `|d_2 - d_1
                    // cos a| <= d_1 + d_2` times it: by one tolerance at most, a thousandth of
                    // the margin
                    let gap = tolerance / (d1 + d2);
                    let mut opens = wedge;
                    for &other in &on_chain {
                        let id = edges.get(other).copied().ok_or_else(|| {
                            defect(OP_ALONG, "the chain's members are indices of the edges")
                        })?;
                        let w = match widest.get(other).copied().flatten() {
                            Some(w) => w,
                            None => widest_wedge_bound(k, target, id, gap)?.wedge,
                        };
                        if let Some(slot) = widest.get_mut(other) {
                            *slot = Some(w);
                        }
                        opens = opens.max(w);
                    }
                    let margin = FOLD_MARGIN * tolerance;
                    wedge = unfolded_wedge(wedge, [d1, d2], opens, margin);
                }
            }
            // Different planar wedges cannot share an offset while retaining the requested
            // setback. Between these anchors a curved edge solves the offset at each station
            // so it meets the planar rails at their common wedge, even on a shifted side seam.
            // Not the fork's: an edge joined to its chain where both faces change smoothly
            // (`join_across_smooth_faces`) is measured at the chain's wedge (a planar edge's, else
            // the narrowest), which need not hold along it; where its own wedge gives other
            // offsets it solves them at each station, with the chain's wedge as its reference,
            // so its section at the shared vertex is its neighbour's and its setbacks the size
            // all along.
            // shortcut: only the edge's middle is compared, so a curved edge whose wedge matches
            // there but not elsewhere keeps constant offsets; compare its narrowest and widest
            // wedges if such an edge comes up.
            let own = wedges
                .get(index)
                .copied()
                .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
            let offsets_at = |w: f64| ChamferDefinition::new(size, w).and_then(|c| c.offsets());
            let drifts = match (offsets_at(own), offsets_at(wedge)) {
                (Ok([a0, a1]), Ok([b0, b1])) => {
                    let tol = 0.5 * target.tolerance();
                    (a0 - b0).abs() > tol || (a1 - b1).abs() > tol
                }
                _ => false,
            };
            let smooth_anchored = smooth_joined.get(index).copied().unwrap_or(false) && drifts;
            let stationwise = (conflicting_planes || smooth_anchored)
                && uniform
                && matches!(size, ChamferSize::Distances([a, b]) if a == b);
            // a smooth chain's faces may turn tangent along it (a seam that runs out flush),
            // where no rolling radius holds the setback: its setbacks run out there
            measured.push((wedge, stationwise, stationwise && smooth_anchored));
        }
        let mut chamfers = Vec::new();
        let mut knives = Vec::new();
        let mut first = Vec::new();
        let mut second = Vec::new();
        for (index, &id) in edges.iter().enumerate() {
            let u0 = self.blendable_edgeuse(k, id)?;
            let target: &crate::Brep = &*self.objects.target;
            let u1 =
                eu1::radial(target, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
            // the support the first size is along: 1 unless `along` names support 2
            let on_second = match value(OP_ALONG, along, index)? {
                Along::Support { second } => second,
                Along::Face(face) => {
                    let face_of = |u| -> Result<Option<crate::topology::FaceId>> {
                        Ok(match eu1::faceuse(target, u)? {
                            Some(fu) => target.faceuse(fu)?.face,
                            None => None,
                        })
                    };
                    if face_of(u0)? == Some(face) {
                        false
                    } else if face_of(u1)? == Some(face) {
                        true
                    } else {
                        return Err(SolidError::blend_at(
                            OP_ALONG,
                            crate::error::blend::BlendFailure::ChamferFaceNotOfEdge,
                            EntityRef::Edge(id),
                        ));
                    }
                }
            };
            let size = value(OP_ALONG, sizes, index)?;
            // a knife edge has no wedge: equal distances are the chord between the contacts of
            // the ball of that radius, kept as the linear section on those offsets; other
            // sizes have no such chord
            if knife.get(index).copied().unwrap_or(false) {
                let ChamferSize::Distances([d, d2]) = value(OP_ALONG, sizes, index)? else {
                    return Err(size_invalid(id));
                };
                if conic || !(d == d2 && d.is_finite() && d > 0.0) {
                    return Err(size_invalid(id));
                }
                setback_below_resolution(OP_ALONG, id, [d, d2], self.objects.target.tolerance())?;
                first.push(d);
                second.push(d);
                chamfers.push(None);
                knives.push(id);
                continue;
            }
            let (wedge, stationwise, runs_out) = measured
                .get(index)
                .copied()
                .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
            let asked =
                ChamferDefinition::new(size, wedge).map_err(|_| refused_size(id, size, wedge))?;
            // a size whose setbacks at this wedge are not both positive and finite (an angle
            // so small its second setback underflows to 0, a setback that overflows) is not
            // one the edge can take, whichever face it is along: refused before the swap, so
            // both supports name it alike and the swapped size below always checks
            let [a, b] = asked.setbacks();
            if !(a.is_finite() && a > 0.0 && b.is_finite() && b > 0.0) {
                return Err(size_invalid(id));
            }
            // a setback is how far a rail lies from the edge along its face, whether it was
            // given as a distance or computed from an angle or a chord: one below the
            // smallest size a fillet builds (an angle so small its second setback is far
            // below the body's tolerance) puts the rail on the edge within tolerance, a
            // sliver, refused as such a distance is; before the swap, so either face the
            // first size is along names it alike
            setback_below_resolution(
                OP_ALONG,
                id,
                asked.setbacks(),
                self.objects.target.tolerance(),
            )?;
            let chamfer = if on_second {
                let size = match asked.size {
                    ChamferSize::Distances(_) | ChamferSize::DistanceAngle { .. } => {
                        ChamferSize::Distances([b, a])
                    }
                    // a chord's setbacks are equal: the same along either face
                    chord @ ChamferSize::Chord(_) => chord,
                };
                ChamferDefinition::new(size, wedge)
                    .map_err(|_| {
                        defect(
                            OP_ALONG,
                            "the setbacks were checked positive and finite just above, and the wedge was accepted",
                        )
                    })?
            } else {
                asked
            };
            let [r1, r2] = chamfer.offsets().map_err(|_| size_invalid(id))?;
            if conic && (r1 <= 0.0 || r2 <= 0.0) {
                return Err(SolidError::Unsupported {
                    operation: "two-distance fillet",
                    reason: "these setbacks put the offset intersection outside the faces' wedge",
                });
            }
            first.push(r1);
            second.push(r2);
            chamfers.push(Some(if runs_out {
                chamfer.at_every_station()?.running_out()?
            } else if stationwise {
                chamfer.at_every_station()?
            } else {
                chamfer
            }));
        }
        let offsets: Vec<[f64; 2]> = first.iter().zip(&second).map(|(&a, &b)| [a, b]).collect();
        self.prepare_two_offsets(k, edges, &first, &second, &[generator], &chamfers)?;
        self.objects.knife_chamfers.extend(knives);
        Ok(offsets)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The preparations' refusals of their values are typed, with the status of the bare
    /// `SM_ERR_INVALID_INPUT` they replaced (#13790).
    #[test]
    fn refused_values_are_typed_invalid_values() {
        use crate::error::blend::BlendFailure;
        let mut k = Kernel::default();
        let mut body = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        let dead = EdgeId::from_index(7);
        let cases = [
            (
                session.prepare_per_edge_two_offsets(&k, &[], &[1.0], &[1.0], &[]),
                BlendFailure::NoEdgesGiven,
            ),
            (
                session.prepare_per_edge_two_offsets(
                    &k,
                    &[dead],
                    &[1.0],
                    &[1.0],
                    &[FilletSurfaceGenerator::Linear],
                ),
                BlendFailure::EdgeNotInTarget { index: 0 },
            ),
            (
                session
                    .prepare_chamfers_along(&k, &[], &[ChamferSize::Distances([1.0; 2])], &[])
                    .map(|_| ()),
                BlendFailure::NoEdgesGiven,
            ),
            (
                session.prepare_per_edge_two_offsets(
                    &k,
                    &[dead, dead, dead],
                    &[1.0],
                    &[1.0, 2.0],
                    &[FilletSurfaceGenerator::Linear],
                ),
                BlendFailure::PerEdgeListLength { edges: 3, given: 2 },
            ),
        ];
        for (result, cause) in cases {
            let e = result.unwrap_err();
            assert_eq!(e.blend_failure(), Some(&cause), "{e:?}");
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
            assert_eq!(
                e.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT)
            );
        }
    }

    /// A chamfer size an edge cannot take, and a face for the first size that is not one of
    /// the edge's, are the caller's input: named causes at the edge, status
    /// `SM_ERR_INVALID_INPUT` (#19824).
    #[test]
    fn a_bad_chamfer_size_or_face_is_named_at_its_edge() {
        use crate::error::blend::BlendFailure;
        let mut k = Kernel::default();
        let mut body = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::new(0.0, 0.0, 0.0),
            1.0,
            1.0,
            1.0,
        )
        .unwrap();
        let e = crate::topology::brep::p1::edges(&body, None).unwrap()[0];
        let of_edge = edge::faces(&body, e, None).unwrap();
        let other = crate::topology::brep::p1::faces(&body, None)
            .unwrap()
            .into_iter()
            .find(|f| !of_edge.contains(f))
            .unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        let cases = [
            (
                session.prepare_chamfers(&k, &[e], &[ChamferSize::Distances([-1.0, 0.1])]),
                BlendFailure::ChamferSizeInvalid,
            ),
            (
                session
                    .prepare_chamfers_along(&k, &[e], &[ChamferSize::Distances([0.1; 2])], &[other])
                    .map(|_| ()),
                BlendFailure::ChamferFaceNotOfEdge,
            ),
        ];
        for (result, cause) in cases {
            let e_err = result.unwrap_err();
            assert_eq!(e_err.blend_failure(), Some(&cause), "{e_err:?}");
            assert_eq!(
                e_err.kind(),
                crate::error::ErrorKind::InvalidInput,
                "{e_err:?}"
            );
            assert_eq!(e_err.entity(), Some(EntityRef::Edge(e)), "{e_err:?}");
            assert_eq!(e_err.operation(), OP_ALONG, "{e_err:?}");
            assert_eq!(
                e_err.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT)
            );
        }
    }

    /// A distance and an angle so small that the second setback underflows to 0 is a size
    /// the edge cannot take along either of its faces: the same named cause at the edge
    /// whichever face the first size is along, never a defect on the swap to support 2
    /// (review of #20927).
    #[test]
    fn a_size_whose_setback_underflows_is_refused_alike_along_either_face() {
        use crate::error::blend::BlendFailure;
        let size = ChamferSize::DistanceAngle {
            distance: 0.001,
            angle: 5e-324,
        };
        let mut k = Kernel::default();
        let mut body = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::new(0.0, 0.0, 0.0),
            1.0,
            1.0,
            1.0,
        )
        .unwrap();
        let e = crate::topology::brep::p1::edges(&body, None).unwrap()[0];
        let of_edge = edge::faces(&body, e, None).unwrap();
        assert_eq!(of_edge.len(), 2);
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        for face in of_edge {
            let err = session
                .prepare_chamfers_along(&k, &[e], &[size], &[face])
                .unwrap_err();
            assert_eq!(
                err.blend_failure(),
                Some(&BlendFailure::ChamferSizeInvalid),
                "along {face:?}: {err:?}"
            );
            assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput, "{err:?}");
            assert_eq!(err.entity(), Some(EntityRef::Edge(e)), "{err:?}");
            assert_eq!(err.operation(), OP_ALONG, "{err:?}");
            assert_eq!(
                err.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT)
            );
        }
    }

    #[test]
    fn a_chain_is_measured_on_its_edges_between_planes_else_at_its_narrowest() {
        let all = |_: usize| Ok(true);
        // none between planes: the narrowest, whichever edge asks
        let w = [1.0, 1.5, 1.2];
        for i in 0..3 {
            assert_eq!(chain_wedge(&w, &[false; 3], i, all).unwrap(), (1.0, false));
        }
        // one between planes: its wedge on the others, narrower or wider than their own
        let planes = [false, false, true];
        assert_eq!(chain_wedge(&w, &planes, 0, all).unwrap(), (1.2, false));
        assert_eq!(chain_wedge(&w, &planes, 1, all).unwrap(), (1.2, false));
        assert_eq!(chain_wedge(&w, &planes, 2, all).unwrap(), (1.2, false));
        // two between planes of different wedges: no one pair, each keeps its own
        let planes = [false, true, true];
        assert_eq!(chain_wedge(&w, &planes, 0, all).unwrap(), (1.0, true));
        assert_eq!(chain_wedge(&w, &planes, 1, all).unwrap(), (1.5, false));
        assert_eq!(chain_wedge(&w, &planes, 2, all).unwrap(), (1.2, false));
        // an edge of another chain or size does not count
        let alone = |other: usize| Ok(other != 0);
        assert_eq!(
            chain_wedge(&w, &[false; 3], 1, alone).unwrap(),
            (1.2, false)
        );
    }

    /// The setback along a face at wedge `w` of a chamfer measured at `a`.
    fn setback(a: f64, [d1, d2]: [f64; 2], w: f64) -> f64 {
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([d1, d2]), a).unwrap();
        let [r1, r2] = chamfer.offsets().unwrap();
        (r2 + r1 * det::cos(w)) / det::sin(w)
    }

    #[test]
    fn equal_sizes_take_the_narrowest_and_unequal_ones_stop_short_of_the_fold() {
        let tilt = det::atan(0.5_f64);
        let widest = 0.5 * crate::math::PI + tilt;
        // equal sizes do not fold: the narrowest, whatever the wedges
        assert_eq!(unfolded_wedge(1.0, [1.528; 2], widest, 0.01), 1.0);
        // the rim's 1 and 2 opening to 116.57 degrees: cos a = (1 + 2 cos w - m sin w)
        // / (2 + cos w), and the setback at the widest station is above the margin, not far
        let (s, c) = det::sin_cos(widest);
        let m = 0.01;
        let a = unfolded_wedge(1.37, [1.0, 2.0], widest, m);
        assert!((det::cos(a) - (1.0 + 2.0 * c - m * s) / (2.0 + c)).abs() < 1e-15);
        let least = setback(a, [1.0, 2.0], widest);
        assert!(least >= m && least < 1.01 * m, "{least}");
        // measured at the narrowest the same chamfer folds
        assert!(setback(1.37, [1.0, 2.0], widest) < 0.0);
        // already past the bound: the narrowest stands
        assert_eq!(unfolded_wedge(1.6, [1.0, 2.0], widest, m), 1.6);
    }

    /// The unit box with its corner at (1, 1) cut off from (1, 0.5) to (0.5, 1), from z = 0
    /// to 1, and its edge that is either the box's square edge on x = 1, y = 0 (a wedge of 90
    /// degrees) or the cut's obtuse edge on x = 1, y = 0.5 (135 degrees).
    fn cut_box(k: &mut Kernel, obtuse: bool) -> (crate::Brep, EdgeId) {
        use crate::curve::curve::Curve;
        let pts = [(0.0, 0.0), (1.0, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 1.0)];
        let curves: Vec<Curve> = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                Curve::from(
                    crate::primitive::api_curves::create_line_segment(
                        crate::math::Vec3::new(a.0, a.1, 0.0),
                        crate::math::Vec3::new(b.0, b.1, 0.0),
                    )
                    .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let body =
            crate::sweep::api_brep::create_taper_extrude(k, &refs, 1.0, 0.0, 3, false).unwrap();
        let at = crate::math::Point3::new(1.0, if obtuse { 0.5 } else { 0.0 }, 0.5);
        let e = body
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                crate::query::api_queries::edge_closest_point(k, &body, e, at)
                    .unwrap()
                    .closest
                    .distance
                    < 1e-9
            })
            .unwrap();
        (body, e)
    }

    /// #21004: a distance and an angle so small that the second setback, `distance sin(angle)
    /// / sin(wedge + angle)`, is far below the body's tolerance (0.001 and 1e-300: about
    /// 1.4e-303 on the obtuse 135-degree edge, 1e-303 on the square one) is refused as a
    /// distance that small is, `SizeBelowResolution` at the edge, alike along either face;
    /// the same distance at an angle of 22.5 degrees (setback 0.001 on the obtuse edge,
    /// 0.0004 on the square one) still prepares.
    #[test]
    fn a_setback_an_angle_gives_below_resolution_is_refused_alike_along_either_face() {
        use crate::error::blend::BlendFailure;
        let sliver = ChamferSize::DistanceAngle {
            distance: 0.001,
            angle: 1e-300,
        };
        let good = ChamferSize::DistanceAngle {
            distance: 0.001,
            angle: crate::math::PI / 8.0,
        };
        for obtuse in [true, false] {
            let mut k = Kernel::default();
            let (mut body, e) = cut_box(&mut k, obtuse);
            let tolerance = body.tolerance();
            let of_edge = edge::faces(&body, e, None).unwrap();
            assert_eq!(of_edge.len(), 2);
            for face in of_edge {
                let err = FilletSession::new(&mut k, &mut body)
                    .unwrap()
                    .prepare_chamfers_along(&k, &[e], &[sliver], &[face])
                    .unwrap_err();
                let Some(&BlendFailure::SizeBelowResolution { size, tolerance: t }) =
                    err.blend_failure()
                else {
                    panic!("obtuse {obtuse}, along {face:?}: {err:?}");
                };
                // the second setback, not the distance asked: positive, finite, a sliver
                assert!(size > 0.0 && size < 1e-302, "{size}");
                assert_eq!(t, tolerance);
                assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput, "{err:?}");
                assert_eq!(err.entity(), Some(EntityRef::Edge(e)), "{err:?}");
                assert_eq!(
                    err.operation(),
                    "blend::fillet_executive::session::prepare_chamfers_along"
                );
                assert_eq!(
                    err.upstream_status(),
                    Some(crate::error::SM_ERR_INVALID_INPUT)
                );
                FilletSession::new(&mut k, &mut body)
                    .unwrap()
                    .prepare_chamfers_along(&k, &[e], &[good], &[face])
                    .unwrap();
            }
        }
    }

    #[test]
    fn planar_wedge_noise_within_tolerance_keeps_the_constant_offset_anchor() {
        let all = |_: usize| Ok(true);
        let right = 0.5 * crate::math::PI;
        let size = ChamferSize::Distances([0.2, 0.2]);
        let planes = [false, true, true];

        // 2.5e-11 rad plane-normal noise exceeds chain_wedge's machine-epsilon check,
        // but shifts the chamfer offsets by ~5e-12, far below half a 1e-5 body tolerance.
        let noisy = [right, right, right + 2.5e-11];
        assert_eq!(chain_wedge(&noisy, &planes, 0, all).unwrap(), (right, true));
        assert_eq!(
            planar_anchor_within_tolerance(&noisy, &planes, size, 0.5e-5, all).unwrap(),
            Some(right)
        );

        // A genuine angled cut shifts offsets well past tolerance and stays station-wise.
        let slanted = [right, right, right + 0.075];
        assert_eq!(
            chain_wedge(&slanted, &planes, 0, all).unwrap(),
            (right, true)
        );
        assert_eq!(
            planar_anchor_within_tolerance(&slanted, &planes, size, 0.5e-5, all).unwrap(),
            None
        );
    }
}
