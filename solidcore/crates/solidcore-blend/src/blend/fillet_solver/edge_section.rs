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
use crate::error::blend::{BlendFailure, SolverFailure};
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::Brep;

const OP: &str = "blend::fillet_solver::edge_section";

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
    // branch (#40986). Solve from the exact curved-section feet and refuse with a typed
    // cause rather than falling back to an unvalidated edge seed or returning `Ok(None)`
    // (which would let callers continue with other rail-end guesses).
    if let Some(feet) = ops.solver().curved_section_feet {
        if !seeds[0].rolled && !seeds[1].rolled {
            let Some(foot_pts) = curved_foot_points(ops, k, brep, point, t, feet)? else {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::Solver(SolverFailure::CrossSectionNotFound),
                ));
            };
            let section = curved_feet_section(ops, k, brep, point, normal, &domains, foot_pts)?
                .ok_or_else(|| {
                    SolidError::blend(
                        OP,
                        BlendFailure::Solver(SolverFailure::CrossSectionNotFound),
                    )
                })?;
            return Ok(Some(section));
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

fn curved_foot_points(
    ops: &dyn FilletSolverOps,
    k: &Kernel,
    brep: &mut Brep,
    point: crate::geom::vector3d::Point3,
    t: f64,
    feet: [[f64; 2]; 2],
) -> Result<Option<[crate::geom::vector3d::Point3; 2]>> {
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
    Ok(Some([
        point + b0 * feet[0][0] + m0 * feet[0][1],
        point + b1 * feet[1][0] + m1 * feet[1][1],
    ]))
}

fn curved_feet_section(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    brep: &mut Brep,
    point: crate::geom::vector3d::Point3,
    normal: crate::geom::vector3d::Vec3,
    domains: &[Extent2d; 2],
    foot_pts: [crate::geom::vector3d::Point3; 2],
) -> Result<Option<TsectPnt>> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
    use crate::blend::fillet_solver::p1::{FilletSolver, OffsetSurfaceSlot};
    use crate::geom::vector2d::Vec2;
    use crate::geom::vector3d::{Point3, Vec3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::offset_surface::SS_UNKNOWN;
    use crate::surface::plane::Plane;
    use crate::surface::surface::Surface;
    use std::cell::Cell;

    struct StubOps {
        solver: FilletSolver,
        solve_calls: Cell<usize>,
        solve_result: bool,
    }

    impl FilletSolverOps for StubOps {
        fn solver(&self) -> &FilletSolver {
            &self.solver
        }
        fn solver_mut(&mut self) -> &mut FilletSolver {
            &mut self.solver
        }
        fn point_on_plane_solve(
            &mut self,
            _k: &Kernel,
            _brep: Option<&mut Brep>,
            _point: Point3,
            _normal: Vec3,
            _domain0: &Extent2d,
            _domain1: &Extent2d,
            _guess0: Point2,
            _guess1: Point2,
            _out: &mut TsectPnt,
        ) -> Result<bool> {
            self.solve_calls.set(self.solve_calls.get() + 1);
            Ok(self.solve_result)
        }
        fn setup_offset_extension(
            &self,
            _k: &Kernel,
            _base: &Surface,
            _domain: &mut Extent2d,
        ) -> Result<()> {
            Ok(())
        }
    }

    fn plane_solver(k: &Kernel) -> (FilletSolver, [Extent2d; 2]) {
        let mut solver = FilletSolver::new(1e-6, 1e-3, 1e-3);
        let dom = Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0);
        let p0 = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let p1 = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        solver
            .set_surface(
                0,
                Some(OffsetSurfaceSlot {
                    key: 0,
                    surface: OffsetSurface::new(k, 0.0, p0, SurfaceId::Free(0), SS_UNKNOWN)
                        .unwrap(),
                }),
            )
            .unwrap();
        solver
            .set_surface(
                1,
                Some(OffsetSurfaceSlot {
                    key: 1,
                    surface: OffsetSurface::new(k, 0.0, p1, SurfaceId::Free(1), SS_UNKNOWN)
                        .unwrap(),
                }),
            )
            .unwrap();
        (solver, [dom, dom])
    }

    #[test]
    fn curved_feet_failure_refuses_without_edge_seed_fallback() {
        let k = Kernel::default();
        let mut brep = Brep::new();
        let curve = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
            )
            .unwrap(),
        );

        // 1. Without curved_section_feet, the same planar surfaces drop and solve via edge seed.
        let (solver_plain, domains) = plane_solver(&k);
        let mut ops_plain = StubOps {
            solver: solver_plain,
            solve_calls: Cell::new(0),
            solve_result: true,
        };
        let plain = edge_section(&mut ops_plain, &k, &mut brep, &curve, 0.5, &domains).unwrap();
        assert!(plain.is_some());
        assert_eq!(ops_plain.solve_calls.get(), 1);

        // 2. With curved_section_feet set and curved_foot_points returning None (missing
        // edgeuses), edge_section refuses with CrossSectionNotFound and never calls the
        // edge-seeded solve (which succeeded on the exact same surfaces in step 1).
        let (mut solver_missing, domains) = plane_solver(&k);
        solver_missing.curved_section_feet = Some([[5.0, 0.0], [3.0, 1.0]]);
        let mut ops_missing = StubOps {
            solver: solver_missing,
            solve_calls: Cell::new(0),
            solve_result: true,
        };
        let err = edge_section(&mut ops_missing, &k, &mut brep, &curve, 0.5, &domains).unwrap_err();
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::Solver(SolverFailure::CrossSectionNotFound))
            ),
            "expected CrossSectionNotFound, got {err:?}"
        );
        assert_eq!(ops_missing.solve_calls.get(), 0);

        // 3. When curved_feet_section's solve does not converge, it returns None (causing
        // edge_section's curved-feet path to return CrossSectionNotFound rather than retry).
        let (solver_fail, domains) = plane_solver(&k);
        let mut ops_fail = StubOps {
            solver: solver_fail,
            solve_calls: Cell::new(0),
            solve_result: false,
        };
        let failed = curved_feet_section(
            &mut ops_fail,
            &k,
            &mut brep,
            Point3::new(5.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            &domains,
            [Point3::new(5.0, 5.0, 0.0), Point3::new(5.0, 0.0, 3.0)],
        )
        .unwrap();
        assert!(failed.is_none());
        assert_eq!(ops_fail.solve_calls.get(), 1);
    }
}
