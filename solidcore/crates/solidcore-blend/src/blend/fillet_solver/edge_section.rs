//! The rolling ball's section at a point of a fillet solver's edge: the ball touching both
//! of the solver's faces in the plane normal to the edge there, solved from the edge point,
//! so it is the ball that rolls along this edge (the start of a rolling-ball march; Choi and
//! Ju 1989). A rail's end on a side edge is searched from where this section touches it.
//!
//! Not upstream: SMLib starts that search from a fraction of the radius along the edge.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::p1::FilletSolverOps;
use crate::blend::fillet_tangent_rollover::section_seeds;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::Brep;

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
    // For a chamfer solved on curved faces (`chamfer_section`), two offset surfaces can
    // intersect on two branches; seeding at the edge can converge to the closer spurious
    // branch (#40986). Try seeding at the exact curved-section feet first.
    if let Some(feet) = ops.solver().curved_section_feet {
        if !seeds[0].rolled && !seeds[1].rolled {
            if let Some(section) =
                curved_feet_section(ops, k, brep, point, normal, t, &domains, feet)?
            {
                return Ok(Some(section));
            }
        }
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
    let found = ops.point_on_plane_solve(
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
    Ok(found.then_some(section))
}

#[allow(clippy::too_many_arguments)]
fn curved_feet_section(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    brep: &mut Brep,
    point: crate::geom::vector3d::Point3,
    normal: crate::geom::vector3d::Vec3,
    t: f64,
    domains: &[Extent2d; 2],
    feet: [[f64; 2]; 2],
) -> Result<Option<TsectPnt>> {
    use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
    let (Some(eu0), Some(eu1)) = (ops.solver().edgeuse(0)?, ops.solver().edgeuse(1)?) else {
        return Ok(None);
    };
    let o = BinormalOptions::default();
    let e0 = evaluate_binormal(k, brep, eu0, t, false, &o)?;
    let e1 = evaluate_binormal(k, brep, eu1, t, false, &o)?;
    let (Ok(b0), Ok(b1)) = (e0.binormal.unitize(), e1.binormal.unitize()) else {
        return Ok(None);
    };
    let (Ok(m0), Ok(m1)) = (
        (b1 - b0 * b0.dot(b1)).unitize(),
        (b0 - b1 * b1.dot(b0)).unitize(),
    ) else {
        return Ok(None);
    };
    let foot_pts = [
        point + b0 * feet[0][0] + m0 * feet[0][1],
        point + b1 * feet[1][0] + m1 * feet[1][1],
    ];
    let mut guess = [Point2::UNDEF; 2];
    for ((rail, domain), (g, foot_pt)) in domains
        .iter()
        .enumerate()
        .zip(guess.iter_mut().zip(foot_pts))
    {
        let Some(slot) = ops.solver().surface(rail)? else {
            return Ok(None);
        };
        let drop = slot.surface.base_surface().drop_point::<NoObject>(
            k,
            foot_pt,
            domain,
            &DropPointOptions::default(),
        )?;
        if !drop.success {
            return Ok(None);
        }
        *g = drop.result_uv;
    }
    let [g0, g1] = guess;
    let mut section = TsectPnt::new();
    let found = ops.point_on_plane_solve(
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
    Ok(found.then_some(section))
}
