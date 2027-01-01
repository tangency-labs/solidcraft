//! Splitting a tangent roll-over End corner whose cross-section seam crosses the end face.
//!
//! Upstream: none (solidcore-native).
//!
//! When a concave blend rolls over tangent edges on both of its side faces just before an end
//! face (for instance two symmetric flat walls transitioning onto bottom cylindrical arcs where
//! they meet a main cylinder), the two rolled rails leave the original faces before reaching the
//! end face while the circular cross-section between them bulges back onto the end face.
//! `ProcessRollOver` splits the fillet at the tangent seam into the main piece `g_prev` and the
//! rolled piece `g_roll`, placing both rolled rail ends on the end face. Because the cross-section
//! seam between `g_prev` and `g_roll` crosses the end face twice in its interior at `ce1` and
//! `ce2`, the end face meets the blend in three pieces rather than one:
//!
//! 1. An ear on `g_roll` bounded by `rail[0]`, the outer seam segment `seam_0` (`seam_v0 -> ce1`),
//!    and the end-face intersection `end_rib_0` (`end_v0 -> ce1`) on `g_roll ∩ end_face`.
//! 2. The main piece `g_prev`, whose end boundary is the chain `seam_0 -> end_rib_mid -> seam_1`,
//!    with `end_rib_mid` (`ce1 -> ce2`) on `g_prev ∩ end_face`.
//! 3. A second ear `g_ear1` (same surface as `g_roll`, appended to the solver's geometries)
//!    bounded by `rail[1]`, `seam_1` (`ce2 -> seam_v1`), and `end_rib_1` (`ce2 -> end_v1`) on
//!    `g_roll ∩ end_face`.
//!
//! Each three-sided ear carries a degenerate point rail at `ce1` or `ce2` so the existing four-sided
//! face builder strips it cleanly when constructing the UV loop and downstream mapping and merging
//! skip it automatically.

use crate::blend::blend_corner::proved_trim::lifted_trim;
use crate::blend::blend_corner::BlendCorner;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletCornerId, FilletEdgeType, FilletGeom, FilletGeomId,
    FilletGeomType, FilletSolverId, FilletSurfaceStorage, FilletVertex, FilletVertexType,
};
use crate::blend::fillet_geom::p2::{
    srf_srf_intersection_with_context, SrfSrfCurves, SrfSrfOptions,
};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_solver::p1::FilletSolver;
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{EntityRef, Failure, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::zone_tol3d;
use crate::intersect::api_intersectors::intersect_curve_surface;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, BIG_DOUBLE};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::query::brep::BrepFaceServices;
use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
use crate::surface::surface::p1::SurfaceSolveContext;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::blend_corner::rollover_seam_end";

struct SeamCrossing {
    t: f64,
    pt: Point3,
}

/// If `corner` is a `TangentRollover` End corner whose cross-section seam between the main piece
/// and the rolled piece crosses `end_face` twice in its interior, splits the seam and rolled piece
/// into two three-sided ears and a middle end-rib piece on the main surface.
///
/// Returns `Ok(true)` when the split was committed (all corner edges are built and processed), or
/// `Ok(false)` without mutating `pseudo`, `corner`, or `solver` when the geometry does not match
/// this case.
///
/// # Errors
/// Cancellation or unported kernel operations, and topology errors during commit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn split_rollover_end_at_seam_crossing<'a>(
    k: &mut Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    corner_id: FilletCornerId,
    corner: &mut FilletCorner,
    solver_mut: impl FnOnce(FilletSolverId) -> Option<&'a mut FilletSolver>,
    extended_end_surface: impl Fn(FaceId) -> Option<&'a Surface>,
) -> Result<bool> {
    if !corner.blend.is_some_and(BlendCorner::is_end)
        || corner.end_cap.is_some()
        || corner.edges.len() != 1
    {
        return Ok(false);
    }
    let Some(&end_rib) = corner.edges.first() else {
        return Ok(false);
    };
    let fe = pseudo.fillet_edge(end_rib)?;
    if fe.fillet_edge_type() != FilletEdgeType::FilletXSideFace {
        return Ok(false);
    }
    let Some(end_face) = fe.original_face() else {
        return Ok(false);
    };

    let (end_v_a, end_v_b) = edge_endpoints(pseudo, end_rib)?;
    if !pseudo.fillet_vertex(end_v_a)?.is_processed()
        || !pseudo.fillet_vertex(end_v_b)?.is_processed()
    {
        return Ok(false);
    }

    let Some(rib_prim) = eu1::primary_edgeuse(pseudo.brep(), end_rib)? else {
        return Ok(false);
    };
    let Some(g_roll) = pseudo.fillet_edgeuse(rib_prim)?.fillet_geom() else {
        return Ok(false);
    };
    let (solver_id, r_roll_0, r_roll_1) = {
        let geom = pseudo.geom(g_roll)?;
        if geom.fillet_geom_type() != FilletGeomType::TangentRollover
            || !geom.other_rails1.is_empty()
            || !geom.other_rails2.is_empty()
        {
            return Ok(false);
        }
        let (Some(sid), [Some(r0), Some(r1)]) = (geom.fillet_solver(), geom.rails) else {
            return Ok(false);
        };
        (sid, r0, r1)
    };

    // Match each rolled rail to its seam vertex and its end-face vertex.
    let Some((seam_v0, end_v0)) = rail_seam_and_end(pseudo, r_roll_0, [end_v_a, end_v_b])? else {
        return Ok(false);
    };
    let Some((seam_v1, end_v1)) = rail_seam_and_end(pseudo, r_roll_1, [end_v_a, end_v_b])? else {
        return Ok(false);
    };
    if end_v0 == end_v1 || seam_v0 == seam_v1 {
        return Ok(false);
    }

    // Locate the CrossSection seam edge shared by g_roll and the main piece g_prev.
    let Some((seam_edge, seam_eu_roll, seam_eu_prev)) =
        find_seam_edge(pseudo, g_roll, seam_v0, seam_v1)?
    else {
        return Ok(false);
    };
    let Some(g_prev) = find_other_geom_for_seam(pseudo, g_roll, seam_eu_prev) else {
        return Ok(false);
    };
    let Some(seam_curve) = pseudo.brep().edge(seam_edge)?.curve.clone() else {
        return Ok(false);
    };
    let seam_uv_roll = eu1::uv_trim_curve(pseudo.brep(), seam_eu_roll)?.0.cloned();
    let seam_uv_prev = eu1::uv_trim_curve(pseudo.brep(), seam_eu_prev)?.0.cloned();

    let Some(srf_roll) = pseudo.geom(g_roll)?.fillet_surface(None)?.cloned() else {
        return Ok(false);
    };
    let Some(srf_prev) = pseudo.geom(g_prev)?.fillet_surface(None)?.cloned() else {
        return Ok(false);
    };
    let (end_srf, end_is_extended) = if let Some(ext) = extended_end_surface(end_face) {
        (ext.clone(), true)
    } else if let Some(own) = target.face(end_face)?.surface.as_ref() {
        (own.copy(k)?, false)
    } else {
        return Ok(false);
    };

    let Some(solver) = solver_mut(solver_id) else {
        return Ok(false);
    };
    let approx_tol = solver.approx_tol_3d;
    let ang_tol = solver.ang_tol_rad;

    let pt_seam_0 = pseudo.vertex_point(seam_v0)?;
    let pt_seam_1 = pseudo.vertex_point(seam_v1)?;
    let pt_end_0 = pseudo.vertex_point(end_v0)?;
    let pt_end_1 = pseudo.vertex_point(end_v1)?;

    // Check whether the seam arc crosses end_face twice strictly in its interior.
    let Some([c1, c2]) = find_seam_crossings(
        k,
        target,
        end_face,
        &end_srf,
        &seam_curve,
        [pt_seam_0, pt_seam_1],
        approx_tol,
    )?
    else {
        return Ok(false);
    };

    // Compute all trimmed seam curves, UV curves, and all three end-face intersection ribs
    // before mutating pseudo or solver so any failure leaves the state untouched.
    let seam_ivl = seam_curve.natural_interval();
    let p_ivl_min = seam_curve.evaluate_point(k, seam_ivl.min())?;
    let seam_runs_0_to_1 = p_ivl_min.distance(pt_seam_0) <= p_ivl_min.distance(pt_seam_1);
    let (t_seam_0, t_seam_1) = if seam_runs_0_to_1 {
        (seam_ivl.min(), seam_ivl.max())
    } else {
        (seam_ivl.max(), seam_ivl.min())
    };

    let Some(seam_0_3d) = trim_directed_curve(k, &seam_curve, t_seam_0, c1.t, pt_seam_0, c1.pt)?
    else {
        return Ok(false);
    };
    let Some(seam_1_3d) = trim_directed_curve(k, &seam_curve, c2.t, t_seam_1, c2.pt, pt_seam_1)?
    else {
        return Ok(false);
    };

    let Some(seam_0_uv_prev) = trim_or_lift_uv_curve(
        k,
        seam_uv_prev.as_ref(),
        &srf_prev,
        &seam_0_3d,
        pt_seam_0,
        c1.pt,
        approx_tol,
    )?
    else {
        return Ok(false);
    };
    let Some(seam_0_uv_roll) = trim_or_lift_uv_curve(
        k,
        seam_uv_roll.as_ref(),
        &srf_roll,
        &seam_0_3d,
        pt_seam_0,
        c1.pt,
        approx_tol,
    )?
    else {
        return Ok(false);
    };
    let Some(seam_1_uv_prev) = trim_or_lift_uv_curve(
        k,
        seam_uv_prev.as_ref(),
        &srf_prev,
        &seam_1_3d,
        c2.pt,
        pt_seam_1,
        approx_tol,
    )?
    else {
        return Ok(false);
    };
    let Some(seam_1_uv_roll) = trim_or_lift_uv_curve(
        k,
        seam_uv_roll.as_ref(),
        &srf_roll,
        &seam_1_3d,
        c2.pt,
        pt_seam_1,
        approx_tol,
    )?
    else {
        return Ok(false);
    };

    let Some(rib_0_curves) = intersect_end_segment(
        k,
        target,
        end_face,
        end_is_extended,
        &srf_roll,
        &end_srf,
        pt_end_0,
        c1.pt,
        approx_tol,
        ang_tol,
    )?
    else {
        return Ok(false);
    };
    let Some(rib_mid_curves) = intersect_end_segment(
        k,
        target,
        end_face,
        end_is_extended,
        &srf_prev,
        &end_srf,
        c1.pt,
        c2.pt,
        approx_tol,
        ang_tol,
    )?
    else {
        return Ok(false);
    };
    let Some(rib_1_curves) = intersect_end_segment(
        k,
        target,
        end_face,
        end_is_extended,
        &srf_roll,
        &end_srf,
        c2.pt,
        pt_end_1,
        approx_tol,
        ang_tol,
    )?
    else {
        return Ok(false);
    };

    let uv_ce1_roll = seam_0_uv_roll.evaluate_point(k, seam_0_uv_roll.natural_interval().max())?;
    let uv_ce2_roll = seam_1_uv_roll.evaluate_point(k, seam_1_uv_roll.natural_interval().min())?;

    // Trim any unused u-tail of `srf_roll` beyond the two ears' UV bounds (keeping the exact
    // parameterization) so an unreached pinch/singularity far past the end face is dropped.
    let mut trimmed_roll = srf_roll.copy(k)?;
    let uv_r0 = eu1::primary_edgeuse(pseudo.brep(), r_roll_0)?
        .map(|eu| eu1::uv_trim_curve(pseudo.brep(), eu))
        .transpose()?
        .and_then(|(c, _)| c.cloned());
    let uv_r1 = eu1::primary_edgeuse(pseudo.brep(), r_roll_1)?
        .map(|eu| eu1::uv_trim_curve(pseudo.brep(), eu))
        .transpose()?
        .and_then(|(c, _)| c.cloned());
    let uv_curves_on_roll: Vec<&Curve> = [
        uv_r0.as_ref(),
        uv_r1.as_ref(),
        Some(&seam_0_uv_roll),
        Some(&seam_1_uv_roll),
        rib_0_curves.uv_curve1.as_ref(),
        rib_1_curves.uv_curve1.as_ref(),
    ]
    .into_iter()
    .flatten()
    .collect();
    trim_surface_u_to_curves(k, &mut trimmed_roll, &uv_curves_on_roll)?;

    // All geometry succeeded; commit the topology split.
    let v_ce1 = add_crossing_vertex(k, pseudo, corner_id, c1.pt, end_face)?;
    let v_ce2 = add_crossing_vertex(k, pseudo, corner_id, c2.pt, end_face)?;
    corner.vertices.push(v_ce1);
    corner.vertices.push(v_ce2);

    // Install the trimmed surface on g_roll and create the second rolled ear geometry.
    pseudo.geom_mut(g_roll)?.fillet_surface =
        Some(FilletSurfaceStorage::Owned(Box::new(trimmed_roll.copy(k)?)));
    let g_ear1 = create_ear_geom(k, pseudo, g_roll, solver_id, solver, &trimmed_roll)?;
    solver.fillet_geoms.push(g_ear1);

    // Transfer rail[1] from g_roll to g_ear1 and install degenerate point rails at ce1 / ce2.
    move_rail_to_geom(pseudo, r_roll_1, g_roll, g_ear1)?;
    let deg_rail_0 = build_degenerate_rail(
        pseudo,
        g_roll,
        v_ce1,
        c1.pt,
        Point2::new(uv_ce1_roll.x, uv_ce1_roll.y),
    )?;
    let deg_rail_1 = build_degenerate_rail(
        pseudo,
        g_ear1,
        v_ce2,
        c2.pt,
        Point2::new(uv_ce2_roll.x, uv_ce2_roll.y),
    )?;
    pseudo.geom_mut(g_roll)?.set_rail(1, Some(deg_rail_0));
    pseudo.geom_mut(g_ear1)?.set_rail(0, Some(deg_rail_1));
    pseudo.geom_mut(g_ear1)?.set_rail(1, Some(r_roll_1));

    // Replace the full CrossSection seam with its two outer segments.
    let prev_owned_seam = pseudo.geom(g_prev)?.edges.contains(&seam_edge);
    let _seam_0 = build_seam_piece(
        pseudo,
        g_prev,
        g_roll,
        (seam_v0, v_ce1),
        seam_0_3d,
        seam_0_uv_prev,
        seam_0_uv_roll,
        prev_owned_seam,
    )?;
    let _seam_1 = build_seam_piece(
        pseudo,
        g_prev,
        g_ear1,
        (v_ce2, seam_v1),
        seam_1_3d,
        seam_1_uv_prev,
        seam_1_uv_roll,
        prev_owned_seam,
    )?;

    // Build the three end-face rib pieces.
    let rib_0 = build_end_rib_piece(
        pseudo,
        corner_id,
        g_roll,
        end_face,
        (end_v0, v_ce1),
        rib_0_curves,
    )?;
    let rib_mid = build_end_rib_piece(
        pseudo,
        corner_id,
        g_prev,
        end_face,
        (v_ce1, v_ce2),
        rib_mid_curves,
    )?;
    let rib_1 = build_end_rib_piece(
        pseudo,
        corner_id,
        g_ear1,
        end_face,
        (v_ce2, end_v1),
        rib_1_curves,
    )?;

    // Remove the replaced seam edge and unsplit end rib.
    {
        let gp = pseudo.geom_mut(g_prev)?;
        gp.side_eus.retain(|&eu| eu != seam_eu_prev);
        gp.edges.retain(|&e| e != seam_edge);
    }
    {
        let gr = pseudo.geom_mut(g_roll)?;
        gr.side_eus
            .retain(|&eu| eu != seam_eu_roll && eu != rib_prim);
        gr.edges.retain(|&e| e != seam_edge);
    }
    pseudo.delete_wire_fillet_edge(k, seam_edge)?;
    pseudo.delete_wire_fillet_edge(k, end_rib)?;

    // The three end-rib pieces are owned, mapped, and merged via their geometries' `side_eus`
    // (`g_roll`, `g_prev`, `g_ear1`). Leaving `corner.edges` empty avoids triggering
    // `create_corner_patch_nx1`'s 3-edge end-cap patch builder (`self.edges.len() == 3`).
    let _ = (rib_0, rib_mid, rib_1);
    corner.edges.clear();
    Ok(true)
}

fn edge_endpoints(pseudo: &FilletBrep, e: EdgeId) -> Result<(VertexId, VertexId)> {
    let start = edge::vertex(pseudo.brep(), e)?.ok_or_else(|| {
        Failure::new(OP, BlendFailure::EndRibNotBuilt)
            .at(EntityRef::Edge(e))
            .into_error()
    })?;
    let end = edge::other_vertex(pseudo.brep(), e, Some(start))?.ok_or_else(|| {
        Failure::new(OP, BlendFailure::EndRibNotBuilt)
            .at(EntityRef::Edge(e))
            .into_error()
    })?;
    Ok((start, end))
}

fn rail_seam_and_end(
    pseudo: &FilletBrep,
    rail: EdgeId,
    end_verts: [VertexId; 2],
) -> Result<Option<(VertexId, VertexId)>> {
    let (va, vb) = edge_endpoints(pseudo, rail)?;
    if end_verts.contains(&va) && !end_verts.contains(&vb) {
        Ok(Some((vb, va)))
    } else if end_verts.contains(&vb) && !end_verts.contains(&va) {
        Ok(Some((va, vb)))
    } else {
        Ok(None)
    }
}

fn find_seam_edge(
    pseudo: &FilletBrep,
    g_roll: FilletGeomId,
    seam_v0: VertexId,
    seam_v1: VertexId,
) -> Result<Option<(EdgeId, EdgeuseId, EdgeuseId)>> {
    let side_eus = pseudo.geom(g_roll)?.side_eus.clone();
    for eu in side_eus {
        let Some(e) = eu1::edge(pseudo.brep(), eu)? else {
            continue;
        };
        if pseudo.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::CrossSection {
            continue;
        }
        let (va, vb) = edge_endpoints(pseudo, e)?;
        if (va == seam_v0 && vb == seam_v1) || (va == seam_v1 && vb == seam_v0) {
            if let Some(mate) = eu1::mate(pseudo.brep(), eu)? {
                return Ok(Some((e, eu, mate)));
            }
        }
    }
    Ok(None)
}

fn find_other_geom_for_seam(
    pseudo: &FilletBrep,
    g_roll: FilletGeomId,
    seam_eu_prev: EdgeuseId,
) -> Option<FilletGeomId> {
    if let Ok(eu) = pseudo.fillet_edgeuse(seam_eu_prev) {
        if let Some(g) = eu.fillet_geom().filter(|&g| g != g_roll) {
            return Some(g);
        }
    }
    pseudo.geoms().iter().enumerate().find_map(|(i, geom)| {
        let gid = u32::try_from(i).ok().map(FilletGeomId)?;
        (gid != g_roll && geom.side_eus.contains(&seam_eu_prev)).then_some(gid)
    })
}

fn find_seam_crossings(
    k: &Kernel,
    target: &mut Brep,
    end_face: FaceId,
    end_srf: &Surface,
    seam_curve: &Curve,
    [pt_seam_0, pt_seam_1]: [Point3; 2],
    tol: f64,
) -> Result<Option<[SeamCrossing; 2]>> {
    let hits = match intersect_curve_surface(k, seam_curve, end_srf) {
        Ok(hits) => hits,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let ivl = seam_curve.natural_interval();
    let param_margin = ivl.length() * 1e-6;
    let end_margin = 4.0 * tol;

    let mut crossings: Vec<SeamCrossing> = Vec::new();
    for &pt in &hits.points {
        if pt.distance(pt_seam_0) <= end_margin || pt.distance(pt_seam_1) <= end_margin {
            continue;
        }
        let dropped = seam_curve.drop_point(
            k,
            &ivl,
            pt,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success
            || dropped.parameter <= ivl.min() + param_margin
            || dropped.parameter >= ivl.max() - param_margin
        {
            continue;
        }
        let on_curve = seam_curve.evaluate_point(k, dropped.parameter)?;
        if on_curve.distance(pt) > 10.0 * tol {
            continue;
        }
        if crossings
            .iter()
            .any(|c| c.pt.distance(on_curve) <= end_margin)
        {
            continue;
        }
        let mut pc = PointClassification::new(zone_tol3d(k, tol));
        point_3d_classify_at(
            k,
            target,
            end_face,
            on_curve,
            tol,
            false,
            &mut pc,
            Point3dClassifyOptions::default(),
        )?;
        if !matches!(
            pc.point_class(),
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
        ) {
            continue;
        }
        crossings.push(SeamCrossing {
            t: dropped.parameter,
            pt: on_curve,
        });
    }

    if crossings.len() != 2 {
        return Ok(None);
    }

    // Order from seam_v0 to seam_v1.
    let p_min = seam_curve.evaluate_point(k, ivl.min())?;
    let runs_0_to_1 = p_min.distance(pt_seam_0) <= p_min.distance(pt_seam_1);
    if runs_0_to_1 {
        crossings.sort_by(|a, b| a.t.total_cmp(&b.t));
    } else {
        crossings.sort_by(|a, b| b.t.total_cmp(&a.t));
    }

    let [c1, c2]: [SeamCrossing; 2] = match crossings.try_into() {
        Ok(pair) => pair,
        Err(_) => return Ok(None),
    };

    // Confirm a transverse crossing rather than a grazing touch on end_srf.
    let t_mid = 0.5 * (c1.t + c2.t);
    let p_mid = seam_curve.evaluate_point(k, t_mid)?;
    let dom = end_srf.natural_uv_domain_with_nurb(k)?;
    let foot = end_srf.drop_point::<NoObject>(k, p_mid, &dom, &DropPointOptions::default())?;
    if !foot.success || foot.gap <= tol {
        return Ok(None);
    }

    Ok(Some([c1, c2]))
}

fn trim_directed_curve(
    k: &Kernel,
    curve: &Curve,
    t_a: f64,
    t_b: f64,
    p_a: Point3,
    p_b: Point3,
) -> Result<Option<Curve>> {
    if (t_a - t_b).abs() <= 1e-12 {
        return Ok(None);
    }
    let mut trimmed = curve.copy(k)?;
    let mut ivl = Extent1d::from_min_max(t_a.min(t_b), t_a.max(t_b));
    trimmed.trim(k, &mut ivl, TrimMode::Notify)?;
    let check = trimmed.natural_interval();
    let p0 = trimmed.evaluate_point(k, check.min())?;
    let p1 = trimmed.evaluate_point(k, check.max())?;
    if p0.distance(p_b) + p1.distance(p_a) < p0.distance(p_a) + p1.distance(p_b) {
        trimmed.reverse_parameterization(k, &check)?;
    }
    Ok(Some(trimmed))
}

fn trim_or_lift_uv_curve(
    k: &Kernel,
    uv: Option<&Curve>,
    surface: &Surface,
    curve_3d: &Curve,
    p_a: Point3,
    p_b: Point3,
    tol: f64,
) -> Result<Option<Curve>> {
    if let Some(uv) = uv {
        if let Some(trimmed) = trim_directed_uv_curve(k, uv, surface, p_a, p_b, tol)? {
            return Ok(Some(trimmed));
        }
    }
    lifted_trim(k, surface, curve_3d, tol)
}

fn trim_directed_uv_curve(
    k: &Kernel,
    uv: &Curve,
    surface: &Surface,
    p_a: Point3,
    p_b: Point3,
    tol: f64,
) -> Result<Option<Curve>> {
    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let foot_a = surface.drop_point::<NoObject>(k, p_a, &dom, &DropPointOptions::default())?;
    let foot_b = surface.drop_point::<NoObject>(k, p_b, &dom, &DropPointOptions::default())?;
    if !foot_a.success || !foot_b.success || foot_a.gap > 20.0 * tol || foot_b.gap > 20.0 * tol {
        return Ok(None);
    }
    let uv_ivl = uv.natural_interval();
    let drop_a = uv.drop_point(
        k,
        &uv_ivl,
        Point3::new(foot_a.result_uv.x, foot_a.result_uv.y, 0.0),
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    let drop_b = uv.drop_point(
        k,
        &uv_ivl,
        Point3::new(foot_b.result_uv.x, foot_b.result_uv.y, 0.0),
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if !drop_a.success || !drop_b.success || (drop_a.parameter - drop_b.parameter).abs() <= 1e-12 {
        return Ok(None);
    }
    let mut trimmed = uv.copy(k)?;
    let mut ivl = Extent1d::from_min_max(
        drop_a.parameter.min(drop_b.parameter),
        drop_a.parameter.max(drop_b.parameter),
    );
    trimmed.trim(k, &mut ivl, TrimMode::Notify)?;
    let check = trimmed.natural_interval();
    let uv0 = trimmed.evaluate_point(k, check.min())?;
    let uv1 = trimmed.evaluate_point(k, check.max())?;
    let s0 = surface.evaluate_point(k, Point2::new(uv0.x, uv0.y))?;
    let s1 = surface.evaluate_point(k, Point2::new(uv1.x, uv1.y))?;
    if s0.distance(p_b) + s1.distance(p_a) < s0.distance(p_a) + s1.distance(p_b) {
        trimmed.reverse_parameterization(k, &check)?;
        let uv0 = trimmed.evaluate_point(k, check.min())?;
        let uv1 = trimmed.evaluate_point(k, check.max())?;
        let s0 = surface.evaluate_point(k, Point2::new(uv0.x, uv0.y))?;
        let s1 = surface.evaluate_point(k, Point2::new(uv1.x, uv1.y))?;
        if s0.distance(p_a) > 20.0 * tol || s1.distance(p_b) > 20.0 * tol {
            return Ok(None);
        }
    } else if s0.distance(p_a) > 20.0 * tol || s1.distance(p_b) > 20.0 * tol {
        return Ok(None);
    }
    Ok(Some(trimmed))
}

#[allow(clippy::too_many_arguments)]
fn intersect_end_segment(
    k: &Kernel,
    target: &mut Brep,
    end_face: FaceId,
    end_is_extended: bool,
    fillet_surface: &Surface,
    end_srf: &Surface,
    p_start: Point3,
    p_end: Point3,
    approx_tol: f64,
    ang_tol: f64,
) -> Result<Option<SrfSrfCurves>> {
    let mut dir = p_end - p_start;
    let mut services;
    let face_context = if end_is_extended {
        None
    } else {
        services = BrepFaceServices::new(target);
        Some((
            &mut services as &mut dyn SurfaceSolveContext<CacheObject>,
            [None, Some(CacheObject::Surface(end_face))],
        ))
    };
    let mut curves = match srf_srf_intersection_with_context(
        k,
        Some(p_start),
        Some(p_end),
        Some(&mut dir),
        None,
        fillet_surface,
        end_srf,
        approx_tol,
        ang_tol,
        SrfSrfOptions::default(),
        face_context,
    ) {
        Ok(c) => c,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let (Some(c3d), Some(uv1)) = (curves.curve_3d.as_mut(), curves.uv_curve1.as_mut()) else {
        return Ok(None);
    };
    let ivl = c3d.natural_interval();
    let q0 = c3d.evaluate_point(k, ivl.min())?;
    let q1 = c3d.evaluate_point(k, ivl.max())?;
    if q0.distance(p_end) + q1.distance(p_start) < q0.distance(p_start) + q1.distance(p_end) {
        c3d.reverse_parameterization(k, &ivl)?;
    }
    let ivl = c3d.natural_interval();
    let q0 = c3d.evaluate_point(k, ivl.min())?;
    let q1 = c3d.evaluate_point(k, ivl.max())?;
    if q0.distance(p_start) > 20.0 * approx_tol || q1.distance(p_end) > 20.0 * approx_tol {
        return Ok(None);
    }
    align_uv_direction(k, uv1, fillet_surface, p_start, p_end)?;
    if let Some(uv2) = curves.uv_curve2.as_mut() {
        align_uv_direction(k, uv2, end_srf, p_start, p_end)?;
    }
    Ok(Some(curves))
}

fn align_uv_direction(
    k: &Kernel,
    uv: &mut Curve,
    surface: &Surface,
    p_start: Point3,
    p_end: Point3,
) -> Result<()> {
    let ivl = uv.natural_interval();
    let uv0 = uv.evaluate_point(k, ivl.min())?;
    let uv1 = uv.evaluate_point(k, ivl.max())?;
    let s0 = surface.evaluate_point(k, Point2::new(uv0.x, uv0.y))?;
    let s1 = surface.evaluate_point(k, Point2::new(uv1.x, uv1.y))?;
    if s0.distance(p_end) + s1.distance(p_start) < s0.distance(p_start) + s1.distance(p_end) {
        uv.reverse_parameterization(k, &ivl)?;
    }
    Ok(())
}

fn add_crossing_vertex(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner_id: FilletCornerId,
    pt: Point3,
    end_face: FaceId,
) -> Result<VertexId> {
    let v = pseudo.brep_mut().add_vertex(pt)?;
    pseudo.insert_fillet_vertex(v, FilletVertex::new(k, Some(corner_id)));
    let rec = pseudo.fillet_vertex_mut(v)?;
    rec.set_point_class(PointClassType::Face, Some(EntityRef::Face(end_face)));
    rec.set_fillet_vertex_type(FilletVertexType::Precomputed);
    rec.set_status(FilStatus::Processed);
    Ok(v)
}

fn trim_surface_u_to_curves(k: &Kernel, surface: &mut Surface, uv_curves: &[&Curve]) -> Result<()> {
    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let mut u_lo = f64::INFINITY;
    let mut u_hi = f64::NEG_INFINITY;
    for &c in uv_curves {
        let ivl = c.natural_interval();
        let Some(bbox) = c.certified_bounding_box(k, &ivl)? else {
            return Ok(());
        };
        u_lo = u_lo.min(bbox.min().x);
        u_hi = u_hi.max(bbox.max().x);
    }
    if !u_lo.is_finite() || !u_hi.is_finite() || u_hi <= u_lo {
        return Ok(());
    }
    let span = u_hi - u_lo;
    let dom_len = dom.x_length();
    if span >= 0.9 * dom_len {
        return Ok(());
    }
    let left_gap = (u_lo - dom.u_min()).max(0.0);
    let right_gap = (dom.u_max() - u_hi).max(0.0);
    let pad_l = (0.05 * span).min(0.25 * left_gap);
    let pad_r = (0.05 * span).min(0.25 * right_gap);
    let new_u_min = if left_gap > 0.05 * dom_len {
        (u_lo - pad_l).max(dom.u_min())
    } else {
        dom.u_min()
    };
    let new_u_max = if right_gap > 0.05 * dom_len {
        (u_hi + pad_r).min(dom.u_max())
    } else {
        dom.u_max()
    };
    if new_u_min <= dom.u_min() && new_u_max >= dom.u_max() {
        return Ok(());
    }
    let mut trim_dom = Extent2d::from_bounds(new_u_min, dom.v_min(), new_u_max, dom.v_max());
    if surface.trim_keeps_parameterization(k, &trim_dom)? {
        if let Err(e) = surface.trim_with_domain(k, &mut trim_dom) {
            if e.is_unported_or_cancelled() {
                return Err(e);
            }
        }
    }
    Ok(())
}

fn create_ear_geom(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    g_roll: FilletGeomId,
    solver_id: FilletSolverId,
    solver: &FilletSolver,
    srf_roll: &Surface,
) -> Result<FilletGeomId> {
    let mut geom = FilletGeom::new(
        k,
        Some((solver_id, solver)),
        FilletGeomType::TangentRollover,
    )?;
    let (orientations, deviations, exact_class) = {
        let orig = pseudo.geom(g_roll)?;
        (orig.orientations, orig.deviations, orig.exact_class)
    };
    geom.orientations = orientations;
    geom.deviations = deviations;
    geom.exact_class = exact_class;
    geom.status = FilStatus::Processed;
    geom.fillet_surface = Some(FilletSurfaceStorage::Owned(Box::new(srf_roll.copy(k)?)));
    Ok(pseudo.add_geom(geom))
}

fn move_rail_to_geom(
    pseudo: &mut FilletBrep,
    rail: EdgeId,
    from: FilletGeomId,
    to: FilletGeomId,
) -> Result<()> {
    let eus = pseudo.brep().edge(rail)?.edgeuses.clone();
    for eu in eus {
        if pseudo.fillet_edgeuse(eu)?.fillet_geom() == Some(from) {
            pseudo.set_edgeuse_fillet_geom(eu, Some(to))?;
            pseudo.geom_mut(from)?.ref_eus.retain(|&x| x != eu);
            pseudo.geom_mut(to)?.add_referenced_fillet_edgeuse(eu);
        }
    }
    Ok(())
}

fn build_degenerate_rail(
    pseudo: &mut FilletBrep,
    geom_id: FilletGeomId,
    v: VertexId,
    pt_3d: Point3,
    uv_pt: Point2,
) -> Result<EdgeId> {
    let e = pseudo.make_fillet_edge(Some(v), Some(v), None)?;
    {
        let fe = pseudo.fillet_edge_mut(e)?;
        fe.set_fillet_edge_type(FilletEdgeType::Rail);
        fe.set_original_face(None);
        fe.set_status(FilStatus::Processed);
    }
    let curve_3d = Curve::from(BSplineCurve::create_point_curve(pt_3d)?);
    let ivl = curve_3d.natural_interval();
    set_edge_curve(pseudo.brep_mut(), e, Some(curve_3d))?;
    edge::set_interval(pseudo.brep_mut(), e, &ivl)?;

    let mut uv_bs = BSplineCurve::create_point_curve(Point3::new(uv_pt.x, uv_pt.y, 0.0))?;
    uv_bs.convert_to_2d()?;
    if let Some(prim) = eu1::primary_edgeuse(pseudo.brep(), e)? {
        pseudo.set_edgeuse_fillet_geom(prim, Some(geom_id))?;
        pseudo.set_uv(prim, Some(Curve::from(uv_bs)))?;
        pseudo
            .geom_mut(geom_id)?
            .add_referenced_fillet_edgeuse(prim);
    }
    Ok(e)
}

#[allow(clippy::too_many_arguments)]
fn build_seam_piece(
    pseudo: &mut FilletBrep,
    g_prev: FilletGeomId,
    g_ear: FilletGeomId,
    verts: (VertexId, VertexId),
    curve_3d: Curve,
    uv_prev: Curve,
    uv_ear: Curve,
    add_to_prev_edges: bool,
) -> Result<EdgeId> {
    let e = pseudo.make_fillet_edge(Some(verts.0), Some(verts.1), None)?;
    {
        let fe = pseudo.fillet_edge_mut(e)?;
        fe.set_fillet_edge_type(FilletEdgeType::CrossSection);
        fe.set_status(FilStatus::Processed);
    }
    let ivl = curve_3d.natural_interval();
    set_edge_curve(pseudo.brep_mut(), e, Some(curve_3d))?;
    edge::set_interval(pseudo.brep_mut(), e, &ivl)?;
    let prim = eu1::primary_edgeuse(pseudo.brep(), e)?.ok_or_else(|| {
        Failure::new(OP, BlendFailure::EndRibNotBuilt)
            .at(EntityRef::Edge(e))
            .into_error()
    })?;
    let mate = eu1::mate(pseudo.brep(), prim)?.ok_or_else(|| {
        Failure::new(OP, BlendFailure::EndRibNotBuilt)
            .at(EntityRef::Edge(e))
            .into_error()
    })?;
    pseudo.set_edgeuse_fillet_geom(prim, Some(g_prev))?;
    pseudo.set_uv(prim, Some(uv_prev))?;
    pseudo.set_uv(mate, Some(uv_ear))?;
    {
        let gp = pseudo.geom_mut(g_prev)?;
        gp.add_side_fillet_edgeuse(prim);
        if add_to_prev_edges {
            gp.edges.push(e);
        }
    }
    pseudo.geom_mut(g_ear)?.add_side_fillet_edgeuse(mate);
    Ok(e)
}

fn build_end_rib_piece(
    pseudo: &mut FilletBrep,
    corner_id: FilletCornerId,
    geom_id: FilletGeomId,
    end_face: FaceId,
    verts: (VertexId, VertexId),
    curves: SrfSrfCurves,
) -> Result<EdgeId> {
    let e = pseudo.make_fillet_edge(Some(verts.0), Some(verts.1), Some(corner_id))?;
    {
        let fe = pseudo.fillet_edge_mut(e)?;
        fe.set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
        fe.set_original_face(Some(end_face));
        fe.set_status(FilStatus::Processed);
    }
    let prim = eu1::primary_edgeuse(pseudo.brep(), e)?.ok_or_else(|| {
        Failure::new(OP, BlendFailure::EndRibNotBuilt)
            .at(EntityRef::Edge(e))
            .into_error()
    })?;
    let mate = eu1::mate(pseudo.brep(), prim)?.ok_or_else(|| {
        Failure::new(OP, BlendFailure::EndRibNotBuilt)
            .at(EntityRef::Edge(e))
            .into_error()
    })?;
    pseudo.set_edgeuse_fillet_geom(prim, Some(geom_id))?;
    if let Some(c3d) = curves.curve_3d {
        let ivl = c3d.natural_interval();
        set_edge_curve(pseudo.brep_mut(), e, Some(c3d))?;
        edge::set_interval(pseudo.brep_mut(), e, &ivl)?;
    }
    pseudo.set_uv(prim, curves.uv_curve1)?;
    pseudo.set_uv(mate, curves.uv_curve2)?;
    pseudo.geom_mut(geom_id)?.add_side_fillet_edgeuse(prim);
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;
    use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
    use crate::nurbs::b_spline_surface::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };

    #[test]
    fn trim_surface_u_to_curves_uses_certified_hull_not_samples() -> Result<()> {
        let k = Kernel::new(&KernelOptions::default());
        let net = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(100.0, 0.0, 0.0),
            Point3::new(100.0, 10.0, 0.0),
        ];
        let mut srf = Surface::from(BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &net,
            form: BSplineSurfaceForm::PlaneSurf,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 100.0],
            v_knots: &[0.0, 10.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })?);
        // Piecewise linear UV curve that stays in [50, 55] at every k/8 sample (k = 0..=8),
        // but spikes down to u = 10 at t = 0.0625 strictly between 0/8 and 1/8.
        let pts = [
            Point3::new(50.0, 1.0, 0.0),
            Point3::new(10.0, 2.0, 0.0),
            Point3::new(50.0, 3.0, 0.0),
            Point3::new(55.0, 9.0, 0.0),
        ];
        let uv = Curve::from(BSplineCurve::create_canonical(&CanonicalData {
            dim: 2,
            degree: 1,
            control_points: &pts,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 1, 1, 2],
            knots: &[0.0, 0.0625, 0.125, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })?);
        trim_surface_u_to_curves(&k, &mut srf, &[&uv])?;
        let dom = srf.natural_uv_domain_with_nurb(&k)?;
        assert!(
            dom.u_min() <= 10.0 + 1e-12,
            "trimmed u_min {} clipped interior excursion to u = 10",
            dom.u_min()
        );
        assert!(
            dom.u_max() >= 55.0 - 1e-12,
            "trimmed u_max {} clipped u = 55",
            dom.u_max()
        );
        assert!(
            dom.u_max() < 90.0,
            "expected unused tail above u = 55 to be trimmed (got u_max = {})",
            dom.u_max()
        );
        Ok(())
    }
}
