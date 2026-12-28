//! The rolling ball's section at a point of a fillet solver's edge: the ball touching both
//! of the solver's faces in the plane normal to the edge there, solved from the edge point,
//! so it is the ball that rolls along this edge (the start of a rolling-ball march; Choi and
//! Ju 1989). A rail's end on a side edge is searched from where this section touches it.
//!
//! Not upstream: SMLib starts that search from a fraction of the radius along the edge.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::p1::{offset_evaluate_1st, solver_surface_mut, FilletSolverOps, SeamDomain};
use crate::blend::fillet_tangent_rollover::section_seeds;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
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
    // Where the solve finds no section in the edge point's plane, it moves the plane and can
    // settle on a section elsewhere on the same two faces. Where the edge ends at a seam, that is
    // often because the contact lies just past it: a section in this plane found across the seam
    // of each closed base ([`SeamDomain::Wrapped`], as the edge's regularity check solves it)
    // comes before one in a moved plane.
    let mut moved = None;
    for seam in [SeamDomain::Extended, SeamDomain::Wrapped] {
        let Some(section) = solved(ops, k, brep, (point, normal), &domains, guess, seam)? else {
            continue;
        };
        let slot = solver_surface_mut(ops.solver_mut(), 0)?;
        let (centre, _, _) = offset_evaluate_1st(k, slot, section.uv_pos(SrfIndex::First))?;
        if (centre - point).dot(normal).abs() <= ops.solver().approx_tol_3d {
            return Ok(Some(section));
        }
        moved = moved.or(Some(section));
    }
    Ok(moved)
}

/// The section `ops` solves in the `plane` (its origin and unit normal) from `guess`, its closed
/// bases bounded as `seam` says; `None` where the solve does not converge. The solver's own flag
/// is put back whatever the solve did.
fn solved(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    brep: &mut Brep,
    (point, normal): (Point3, Vec3),
    domains: &[Extent2d; 2],
    [g0, g1]: [Point2; 2],
    seam: SeamDomain,
) -> Result<Option<TsectPnt>> {
    let mut section = TsectPnt::new();
    let kept = std::mem::replace(&mut ops.solver_mut().seam_domain, seam);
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
    );
    ops.solver_mut().seam_domain = kept;
    Ok(found?.then_some(section))
}
