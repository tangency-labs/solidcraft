//! The rolling ball's section at a point of a fillet solver's edge: the ball touching both
//! of the solver's faces in the plane normal to the edge there, solved from the edge point,
//! so it is the ball that rolls along this edge (the start of a rolling-ball march; Choi and
//! Ju 1989). A rail's end on a side edge is searched from where this section touches it.
//!
//! Not upstream: SMLib starts that search from a fraction of the radius along the edge.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::p1::{FilletSolverOps, SeamDomain};
use crate::blend::chamfer_section::{self, STRAIGHT};
use crate::blend::fillet_custom_solver::{offset_evaluate_point, SurfaceId};
use crate::blend::fillet_tangent_rollover::section_seeds;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{det, EFF_ZERO, PI};
use crate::query::continuity::principal_curvatures;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::Brep;

struct CurvedSectionGuess {
    uv: [Point2; 2],
    feet: [Point3; 2],
    shrunk_offset: bool,
}

fn soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(None),
    }
}

/// Not upstream (#41071): initial UV guesses and 3D feet for the rolling-ball or chamfer
/// section at parameter `t` of the edge, solved in closed form on the two faces' osculating
/// circles in the section plane (`chamfer_section::foot_of_offsets`). On curved faces that
/// meet at a second edge (a bar with a round bite), a large offset can shrink one offset
/// surface far below the distance from the edge to the section, so Newton started at the edge
/// UV leaps across to the opposite edge's branch or fails to converge. Starting at the
/// osculating circles' feet places the guess on this edge's own branch. `None` when either
/// rail is rolled onto another face, both faces are flat in the section, the offsets vanish
/// or invert an osculating circle, the drops fail, or a non-wrapped drop jumped across a
/// surface seam.
#[allow(clippy::too_many_arguments)]
fn curved_section_guess(
    ops: &dyn FilletSolverOps,
    k: &Kernel,
    brep: &mut Brep,
    t: f64,
    point: Point3,
    domains: &[Extent2d; 2],
    edge_uv: [Point2; 2],
    seam_sides: [Option<Vec3>; 2],
) -> Result<Option<CurvedSectionGuess>> {
    let solver = ops.solver();
    let (Some(u0), Some(u1)) = (solver.edgeuse(0)?, solver.edgeuse(1)?) else {
        return Ok(None);
    };
    let (Some(slot0), Some(slot1)) = (solver.surface(0)?, solver.surface(1)?) else {
        return Ok(None);
    };
    let (Some(f0), Some(f1)) = (eu1::face(brep, u0)?, eu1::face(brep, u1)?) else {
        return Ok(None);
    };
    if slot0.surface.base_id != SurfaceId::Face(f0) || slot1.surface.base_id != SurfaceId::Face(f1)
    {
        return Ok(None);
    }
    let o = BinormalOptions::default();
    let Some(e0) = soft(evaluate_binormal(k, brep, u0, t, false, &o))? else {
        return Ok(None);
    };
    let Some(e1) = soft(evaluate_binormal(k, brep, u1, t, false, &o))? else {
        return Ok(None);
    };
    let (Some(into0), Some(into1)) = (soft(e0.binormal.unitize())?, soft(e1.binormal.unitize())?)
    else {
        return Ok(None);
    };
    let cos_w = into0.dot(into1).clamp(-1.0, 1.0);
    let wedge = det::acos(cos_w);
    if !(wedge.is_finite() && wedge > 1e-6 && wedge < PI - 1e-6) {
        return Ok(None);
    }
    let (Some(toward0), Some(toward1)) = (
        soft((into1 - into0 * cos_w).unitize())?,
        soft((into0 - into1 * cos_w).unitize())?,
    ) else {
        return Ok(None);
    };

    let mut kappa = [0.0; 2];
    for ((slot, face), (e, (into, toward))) in kappa
        .iter_mut()
        .zip([f0, f1])
        .zip([(&e0, (into0, toward0)), (&e1, (into1, toward1))])
    {
        let Some(p) = principal_curvatures(k, brep, face, e.point)? else {
            return Ok(None);
        };
        let (c1, c2) = (into.dot(p.d1), into.dot(p.d2));
        let convex = p.k1 * c1 * c1 + p.k2 * c2 * c2;
        *slot = -convex * p.normal.dot(toward);
    }
    if kappa[0].abs() <= STRAIGHT && kappa[1].abs() <= STRAIGHT {
        return Ok(None);
    }

    let mut offsets = [0.0; 2];
    for ((r, slot), (uv, toward)) in offsets
        .iter_mut()
        .zip([slot0, slot1])
        .zip([(edge_uv[0], toward0), (edge_uv[1], toward1)])
    {
        let mut s = slot.surface.clone();
        let Some(off_pt) = soft(offset_evaluate_point(k, &mut s, uv))? else {
            return Ok(None);
        };
        *r = (off_pt - point).dot(toward);
    }
    if !offsets.iter().all(|r| r.is_finite())
        || (offsets[0].abs() <= EFF_ZERO && offsets[1].abs() <= EFF_ZERO)
        || 1.0 - kappa[0] * offsets[0] <= 0.0
        || 1.0 - kappa[1] * offsets[1] <= 0.0
    {
        return Ok(None);
    }

    let (Some(s0), Some(s1)) = (
        chamfer_section::foot_of_offsets(wedge, kappa, offsets, 0),
        chamfer_section::foot_of_offsets(wedge, kappa, offsets, 1),
    ) else {
        return Ok(None);
    };
    let [x0, y0] = chamfer_section::point_along(kappa[0], s0);
    let [x1, y1] = chamfer_section::point_along(kappa[1], s1);
    let foot0 = point + into0 * x0 + toward0 * y0;
    let foot1 = point + into1 * x1 + toward1 * y1;

    let wrapped = solver.seam_domain == SeamDomain::Wrapped;
    let mut est = [Point2::UNDEF; 2];
    for (((((slot, domain), foot), seam_side), g), out) in [slot0, slot1]
        .into_iter()
        .zip(domains)
        .zip([foot0, foot1])
        .zip(seam_sides)
        .zip(edge_uv)
        .zip(est.iter_mut())
    {
        let drop = slot.surface.base_surface().drop_point::<NoObject>(
            k,
            foot,
            domain,
            &DropPointOptions {
                tgt_seam_side: seam_side,
                ..DropPointOptions::default()
            },
        )?;
        if !drop.success {
            return Ok(None);
        }
        // When the section solve does not wrap across seams, reject a drop that wrapped
        // from one end of a periodic domain to the opposite end (e.g. a small round
        // stepping slightly past a cylinder seam, #31044).
        if !wrapped {
            let uv = drop.result_uv;
            let jumped_seam = |a: f64, b: f64, lo: f64, hi: f64| {
                let span = hi - lo;
                span > 0.0
                    && ((a - lo).abs() <= 1e-4 * span && (hi - b).abs() <= 1e-4 * span
                        || (hi - a).abs() <= 1e-4 * span && (b - lo).abs() <= 1e-4 * span)
            };
            if jumped_seam(g.x, uv.x, domain.min().x, domain.max().x)
                || jumped_seam(g.y, uv.y, domain.min().y, domain.max().y)
            {
                return Ok(None);
            }
        }
        *out = drop.result_uv;
    }
    let shrunk_offset = kappa[0] * offsets[0] >= 0.25 || kappa[1] * offsets[1] >= 0.25;
    Ok(Some(CurvedSectionGuess {
        uv: est,
        feet: [foot0, foot1],
        shrunk_offset,
    }))
}

/// The rolling ball's section in the plane through the point of `curve` (the solver's
/// filleted edge) at `t`, normal to the edge there: the ball touching both of the solver's
/// faces, solved from the edge point on each face (where a ball of radius 0 touches them; for
/// a rail rolled over a smooth far edge of its face, that edge's nearest point, on the face
/// beyond: `fillet_tangent_rollover::section_seeds`), so the solve starts on the edge and
/// finds the ball that rolls along it. `None` where the edge
/// does not move at `t`, the point does not drop onto a face within `domains`, or the solve
/// does not converge. `brep` is the target holding the solver's edge uses.
///
/// # Errors
///
/// Those of the evaluation, the drops and the section solve.
pub(crate) fn edge_section(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    brep: &mut Brep,
    curve: &Curve,
    t: f64,
    domains: &[Extent2d; 2],
) -> Result<Option<TsectPnt>> {
    let pv = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&point), Some(&tangent)) = (pv.first(), pv.get(1)) else {
        return Ok(None);
    };
    let moves = tangent.length() > EFF_ZERO;
    if !moves {
        return Ok(None);
    }
    let normal = tangent.unitize()?;
    // the edge point on each face's surface (for a rail rolled over a smooth far edge of its
    // face, that edge's point nearest it): the section's guess
    let seeds = section_seeds(k, brep, ops.solver(), point)?;
    // A rolled rail's ball touches the face beyond past the rolled-over edge, which may be a
    // seam of the face's surface (or lie next to one): its section is solved on the surface
    // extended as the trace extends it, so the solve can cross the seam.
    let mut domains = *domains;
    for (rail, (domain, seed)) in domains.iter_mut().zip(&seeds).enumerate() {
        if !seed.rolled {
            continue;
        }
        let Some(slot) = ops.solver().surface(rail)? else {
            return Ok(None);
        };
        let base = slot.surface.base_surface().clone();
        ops.setup_offset_extension(k, &base, domain)?;
    }
    let mut guess = [Point2::UNDEF; 2];
    for (((rail, domain), g), seed) in domains.iter().enumerate().zip(guess.iter_mut()).zip(seeds) {
        let Some(slot) = ops.solver().surface(rail)? else {
            return Ok(None);
        };
        let drop = slot.surface.base_surface().drop_point::<NoObject>(
            k,
            seed.point,
            domain,
            &DropPointOptions {
                tgt_seam_side: seed.seam_side,
                ..DropPointOptions::default()
            },
        )?;
        if !drop.success {
            return Ok(None);
        }
        *g = drop.result_uv;
    }
    let [g0, g1] = guess;
    let mut section = TsectPnt::new();
    let mut found = ops.point_on_plane_solve(
        k,
        Some(brep),
        point,
        normal,
        &domains[0],
        &domains[1],
        g0,
        g1,
        &mut section,
    )?;
    if !seeds[0].rolled && !seeds[1].rolled {
        if let Some(CurvedSectionGuess {
            uv: [c0, c1],
            feet: [foot0, foot1],
            shrunk_offset,
        }) = curved_section_guess(
            ops,
            k,
            brep,
            t,
            point,
            &domains,
            [g0, g1],
            [seeds[0].seam_side, seeds[1].seam_side],
        )? {
            let foot_error =
                |ops: &dyn FilletSolverOps, sec: &TsectPnt| -> Result<Option<(f64, bool)>> {
                    let (Some(s0), Some(s1)) = (ops.solver().surface(0)?, ops.solver().surface(1)?)
                    else {
                        return Ok(None);
                    };
                    let p0 = s0
                        .surface
                        .base_surface()
                        .evaluate_point(k, sec.uv_pos(SrfIndex::First))?;
                    let p1 = s1
                        .surface
                        .base_surface()
                        .evaluate_point(k, sec.uv_pos(SrfIndex::Second))?;
                    let tol = ops.solver().this_approx_tol_3d();
                    let in_plane = (p0 - point).dot(normal).abs() <= tol
                        && (p1 - point).dot(normal).abs() <= tol;
                    Ok(Some((p0.distance(foot0).max(p1.distance(foot1)), in_plane)))
                };
            let span = point.distance(foot0).max(point.distance(foot1));
            let orig_err = if found {
                foot_error(&*ops, &section)?.map(|(err, _)| err)
            } else {
                None
            };
            // Re-seed at the osculating-circle feet when the edge-seeded solve jumped far
            // from this edge's osculating-circle section (e.g. across to an opposite edge's
            // branch, #41071), or failed to converge because an offset surface shrunk
            // substantially toward its centre of curvature.
            if (!found && shrunk_offset) || orig_err.is_some_and(|e| e > 0.5 * span) {
                let mut alt = TsectPnt::new();
                if ops.point_on_plane_solve(
                    k,
                    Some(brep),
                    point,
                    normal,
                    &domains[0],
                    &domains[1],
                    c0,
                    c1,
                    &mut alt,
                )? {
                    let take = match (orig_err, foot_error(&*ops, &alt)?) {
                        (None, Some((new, in_plane))) => in_plane && new <= 0.5 * span,
                        (Some(old), Some((new, in_plane))) => in_plane && new < 0.5 * old,
                        _ => false,
                    };
                    if take {
                        section = alt;
                        found = true;
                    }
                }
            }
        }
    }
    Ok(found.then_some(section))
}
