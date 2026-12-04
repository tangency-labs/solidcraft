// SPDX-License-Identifier: Apache-2.0
//! Cutters for conical threads and screw points built through `solidcraft-kernel`.

use cad_values::{MAX_BEZIER_DEGREE, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::profiles::{self, ProfileCurve, ProfileRefused};
use solidcraft_kernel::{Body, BoolOp, KernelError};
use solidcraft_math::prelude::*;

use crate::ThreadError;
use crate::point_thread::{self, ConicalThread, Crossed, Grooves, Loft, Profile, Swept};

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn profile_failed(err: ProfileRefused) -> ThreadError {
    ThreadError::Kernel(KernelError::Failed(format!("conical thread: {err}")))
}

fn placed_point(plane: &Plane, q: Vec2) -> [f64; 3] {
    arr(plane.to_world(q))
}

fn nurbs_curve(degree: usize, points: Vec<[f64; 4]>) -> ProfileCurve {
    let mut knots = vec![0.0; degree + 1];
    knots.extend(std::iter::repeat_n(1.0, degree + 1));
    ProfileCurve::Nurbs { degree, points, knots }
}

fn placed_seg(plane: &Plane, seg: &Seg2) -> Result<ProfileCurve, ThreadError> {
    let w = |p: Vec2| placed_point(plane, p);
    let weighted = |p: Vec2, wt: f64| {
        let [x, y, z] = w(p);
        [x, y, z, wt]
    };
    Ok(match *seg {
        Seg2::Line { a, b } => ProfileCurve::Line { start: w(a), end: w(b) },
        Seg2::Arc { center, radius, start, sweep } => {
            if sweep == 0.0 || !sweep.is_finite() || !radius.is_finite() || radius <= 0.0 {
                return Err(ThreadError::Invalid("conical thread: invalid arc segment".into()));
            }
            let normal = plane.normal().normalized().ok_or_else(|| ThreadError::Invalid("conical thread: invalid profile plane".into()))?;
            let (axis, start, end) = if sweep < 0.0 { (-normal, -start, -start - sweep) } else { (normal, start, start + sweep) };
            ProfileCurve::Arc { center: w(center), axis: arr(axis), reference: arr(plane.x), radius, start, end }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => nurbs_curve(3, [p0, p1, p2, p3].into_iter().map(|p| weighted(p, 1.0)).collect()),
        Seg2::Conic { a, apex, b, w: wt } => {
            if !wt.is_finite() || wt <= 0.0 {
                return Err(ThreadError::Invalid("conical thread: invalid conic weight".into()));
            }
            nurbs_curve(2, vec![weighted(a, 1.0), weighted(apex, wt), weighted(b, 1.0)])
        }
        Seg2::Bezier { n, p } => {
            let degree = usize::from(n);
            if !(1..=MAX_BEZIER_DEGREE).contains(&degree) {
                return Err(ThreadError::Invalid("conical thread: invalid Bezier degree".into()));
            }
            let pts = p.get(..=degree).ok_or_else(|| ThreadError::Invalid("conical thread: invalid Bezier degree".into()))?;
            nurbs_curve(degree, pts.iter().map(|&pt| weighted(pt, 1.0)).collect())
        }
    })
}

fn profile_curves(p: &Profile) -> Result<Vec<ProfileCurve>, ThreadError> {
    p.outline.segs.iter().map(|seg| placed_seg(&p.plane, seg)).collect()
}

fn loft(plan: &Loft) -> Result<Body, ThreadError> {
    let sections = plan.sections.iter().map(profile_curves).collect::<Result<Vec<_>, _>>()?;
    profiles::loft_curves(&sections, plan.degree, plan.apex, plan.placement.as_ref()).map_err(profile_failed)
}

fn revolve(p: &Profile, axis: [f64; 3]) -> Result<Body, ThreadError> {
    profiles::revolve_curves(&profile_curves(p)?, arr(p.plane.origin), axis, std::f64::consts::TAU, true, None).map_err(profile_failed)
}

fn crossed(plan: Crossed) -> Result<Body, ThreadError> {
    let mut core = revolve(&plan.core, plan.axis)?;
    let mut lobes = plan.lobes.into_iter();
    loop {
        let batch = lobes
            .by_ref()
            .take(256)
            .map(|pieces| {
                let tools = pieces.iter().map(loft).collect::<Result<Vec<_>, _>>()?;
                if tools.len() == 1 {
                    tools.into_iter().next().ok_or_else(|| ThreadError::Invalid("the thread's groove is empty".into()))
                } else {
                    Ok(solidcraft_kernel::union_all(&tools.iter().collect::<Vec<_>>())?)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        if batch.is_empty() {
            break;
        }
        let batch_body = solidcraft_kernel::ops::join_pieces(batch)?.ok_or_else(|| ThreadError::Invalid("the thread's groove is empty".into()))?;
        core = solidcraft_kernel::boolean(&core, &batch_body, BoolOp::Union)?
            .ok_or_else(|| ThreadError::Invalid("the thread's groove is empty".into()))?;
    }
    let stock = revolve(&plan.stock, plan.axis)?;
    solidcraft_kernel::boolean(&stock, &core, BoolOp::Cut)?.ok_or_else(|| ThreadError::Invalid("the thread's groove is empty".into()))
}

fn swept(plan: Swept, continuous_flanks: bool) -> Result<Body, ThreadError> {
    let mut tools = Vec::new();
    for screw in plan.tools {
        let region = Region2 { outer: screw.profile.outline, holes: Vec::new() };
        let mut tool = solidcraft_kernel::sweep_helix_radial(
            &screw.profile.plane,
            &region,
            screw.profile.plane.origin,
            Vec3::from(screw.axis),
            screw.lead,
            plan.turns,
            &plan.law,
            continuous_flanks,
        )?;
        for (plane, positive) in plan.trim.iter().zip([true, false]) {
            tool = solidcraft_kernel::half_space(&tool, plane, positive)?
                .0
                .ok_or_else(|| KernelError::Failed("the thread's groove misses its face".into()))?;
        }
        tools.push(tool);
    }
    let tool = if let [one] = tools.as_slice() { one.clone() } else { solidcraft_kernel::union_all(&tools.iter().collect::<Vec<_>>())? };
    if let Some(core) = plan.core {
        let region = Region2 { outer: core.outline, holes: Vec::new() };
        let core = solidcraft_kernel::revolve(&core.plane, &[region], Vec2::ZERO, Vec2::new(0.0, 1.0), std::f64::consts::TAU)?
            .pop()
            .ok_or_else(|| ThreadError::Invalid("the thread's root has no volume".into()))?;
        solidcraft_kernel::boolean(&tool, &core, BoolOp::Cut)?.ok_or_else(|| ThreadError::Invalid("the thread's groove is empty".into()))
    } else {
        Ok(tool)
    }
}

/// Bodies to cut from the selected cone and shank. The usual radial screw
/// sweep retains SolidCraft's saved flank topology option.
///
/// # Errors
/// Refuses invalid thread geometry or a cutter that cannot form a solid.
pub fn grooves(thread: &ConicalThread, continuous_flanks: bool) -> Result<Vec<Body>, ThreadError> {
    match point_thread::grooves(thread)? {
        Grooves::Lofted(plans) => plans.iter().map(loft).collect(),
        Grooves::Crossed(plan) => Ok(vec![crossed(plan)?]),
        Grooves::Swept(plan) => swept(plan, continuous_flanks).map(|b| vec![b]),
    }
}
