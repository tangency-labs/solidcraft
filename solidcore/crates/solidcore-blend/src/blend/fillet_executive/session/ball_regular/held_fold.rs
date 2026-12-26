//! Not the fork's (solidcraft #40576): the size at which a chamfer held at every station folds.
//!
//! Where its wedge opens, such a chamfer's offsets grow, and where one passes the face's radius
//! toward its centre (`1 - r k < 0`, [`judge_ball_at`]'s first check) the band turns back on
//! itself. The scan along the edge does not see it just past that size: it solves each section in
//! the plane square to the edge, and the line of centres, looped there, crosses such a plane up
//! to three times, the solve ending on a part that runs forward. So the section is solved here
//! for the foot on the face that bends: the foot whose plane square to the edge is the station's.
//! It moves on steadily through a fold, one section a station, and so `1 - r k` is read where the
//! band folds.

use super::{
    edge_of, face_jet_at, golden_least, largest_curvature_toward_ball, offset_surface_missing,
    ops_of, seed_guesses, smos_max, smos_min, solve4, FaceJet, OP, STEPS,
};
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_solver::p1::seam_periods;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::knots::Side;
use crate::surface::procedural_blend::chamfer::StationSize;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::Brep;

/// The solves' Newton steps at most.
const NEWTON: usize = 20;
/// The first step of the size, as a part of the one asked, and the least it is halved to: each
/// section starts from the feet of the last, and a quarter is near enough for the shafts and cones
/// tried. 1/64 bounds the work at a station; one that needs less is left unread, not refused.
const FIRST_STEP: f64 = 0.25;
const LEAST_STEP: f64 = 1.0 / 64.0;
/// The halvings of the size between the last that does not fold and the first that does.
const HALVINGS: usize = 40;
/// A least margin under this is looked for between the stations too. A wider one is no fold there:
/// from a station to halfway to the next the margin changes by 0.04 on a shaft whose end is cut at
/// 70 degrees, by less at a smaller tilt.
const NEAR_A_FOLD: f64 = 0.3;

/// The two faces as the solves read them.
struct Faces {
    bases: [Surface; 2],
    domains: [Extent2d; 2],
    periods: [[Option<Extent1d>; 2]; 2],
    /// What makes `su x sv` point toward the centre.
    signs: [f64; 2],
    size: StationSize,
    /// The factor on `size` the sizes are parts of.
    reach: f64,
}

/// A station: the edge's point and unit tangent, and a part of the way to the next station.
#[derive(Clone, Copy)]
struct Station {
    point: Point3,
    tangent: Vec3,
    near: f64,
}

/// `x` brought into `interval`, round a closed direction (`period`); `None` where it lies off it.
fn within(x: f64, interval: Extent1d, period: Option<Extent1d>) -> Option<f64> {
    let (lo, length) = (interval.min(), interval.length());
    if period.is_some() && length > 0.0 {
        return Some(lo + (x - lo).rem_euclid(length));
    }
    let slack = 1.0e-9 * length;
    (x >= lo - slack && x <= interval.max() + slack).then(|| smos_max(lo, smos_min(interval.max(), x)))
}

impl Faces {
    /// Face `rail`'s jet at `uv`, its normal toward the centre; `None` off the surface or at a pole.
    fn jet(&self, k: &Kernel, rail: usize, uv: Point2) -> Result<Option<FaceJet>> {
        let (Some(base), Some(domain), Some([pu, pv]), Some(&sign)) = (
            self.bases.get(rail),
            self.domains.get(rail),
            self.periods.get(rail),
            self.signs.get(rail),
        ) else {
            return Ok(None);
        };
        let (Some(u), Some(v)) = (
            within(uv.x, domain.u_interval(), *pu),
            within(uv.y, domain.v_interval(), *pv),
        ) else {
            return Ok(None);
        };
        let mut j = match face_jet_at(k, base, Point2::new(u, v), Vec3::ZERO) {
            Ok(Some(j)) => j,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
        if j.su.cross(j.sv).dot(j.n) * sign < 0.0 {
            j.n = -j.n;
            j.nu = -j.nu;
            j.nv = -j.nv;
            j.l = -j.l;
            j.m = -j.m;
            j.nn = -j.nn;
        }
        Ok(Some(j))
    }

    /// The feet `uv` of the chamfer `scale` times the largest size read, the one on face `rail` in
    /// the station's plane, by Newton from `uv`: `s1 + r1 n1 = s2 + r2 n2`, each `r` the size's
    /// offset at the normals there. The jets at the feet with the offset on face `rail`; `None`
    /// where the solve finds none.
    fn section(
        &self,
        k: &Kernel,
        rail: usize,
        at: Station,
        scale: f64,
        uv: &mut [Point2; 2],
    ) -> Result<Option<([FaceJet; 2], f64)>> {
        let mut x = *uv;
        let tolerance = 1.0e-11 * (1.0 + at.point.length());
        for _ in 0..NEWTON {
            let (Some(a), Some(b)) = (self.jet(k, 0, x[0])?, self.jet(k, 1, x[1])?) else {
                return Ok(None);
            };
            let ([r1, r2], [d1, d2]) = if scale > 0.0 {
                let Ok((r, d)) = self.size.offsets(a.n.dot(b.n)) else {
                    return Ok(None);
                };
                let factor = self.reach * scale;
                (r.map(|r| r * factor), d.map(|d| d * factor))
            } else {
                ([0.0; 2], [0.0; 2])
            };
            let apart = (a.s + a.n * r1) - (b.s + b.n * r2);
            let foot = if rail == 0 { &a } else { &b };
            let off = (foot.s - at.point).dot(at.tangent);
            if apart.length() <= tolerance && off.abs() <= tolerance {
                *uv = x;
                return Ok(Some(([a, b], if rail == 0 { r1 } else { r2 })));
            }
            // the offsets change with the normals' dot, which a foot's move changes
            let turn = a.n * d1 - b.n * d2;
            let columns = [
                a.su + a.nu * r1 + turn * a.nu.dot(b.n),
                a.sv + a.nv * r1 + turn * a.nv.dot(b.n),
                turn * a.n.dot(b.nu) - b.su - b.nu * r2,
                turn * a.n.dot(b.nv) - b.sv - b.nv * r2,
            ];
            let along = if rail == 0 {
                [a.su.dot(at.tangent), a.sv.dot(at.tangent), 0.0, 0.0]
            } else {
                [0.0, 0.0, b.su.dot(at.tangent), b.sv.dot(at.tangent)]
            };
            let row = |i: usize| columns.map(|c| c.component(i));
            let matrix = [row(0), row(1), row(2), along];
            let Some([u0, v0, u1, v1]) =
                solve4(&matrix, &[-apart.x, -apart.y, -apart.z, -off])
            else {
                return Ok(None);
            };
            x[0] = Point2::new(x[0].x + u0, x[0].y + v0);
            x[1] = Point2::new(x[1].x + u1, x[1].y + v1);
        }
        Ok(None)
    }

    /// `1 - r k` on face `rail` at `scale` times the largest size read, `uv` moved to the feet
    /// there.
    fn margin(
        &self,
        k: &Kernel,
        rail: usize,
        at: Station,
        scale: f64,
        uv: &mut [Point2; 2],
    ) -> Result<Option<f64>> {
        Ok(self.section(k, rail, at, scale, uv)?.map(|(jets, r)| {
            let [a, b] = &jets;
            1.0 - r * largest_curvature_toward_ball(if rail == 0 { a } else { b })
        }))
    }

    /// The size grown from nothing to the largest read at a station, `uv` the edge's point on each
    /// face: the margin there, or, below 0, how far short of that size it folds, as a part of it. `None` where a section on the way is not found.
    fn grown(
        &self,
        k: &Kernel,
        rail: usize,
        at: Station,
        mut uv: [Point2; 2],
    ) -> Result<Option<f64>> {
        let (mut scale, mut step, mut last) = (0.0, FIRST_STEP, 1.0);
        while scale < 1.0 {
            let next = smos_min(1.0, scale + step);
            let mut feet = uv;
            match self.margin(k, rail, at, next, &mut feet)? {
                Some(margin) if margin >= 0.0 => (scale, uv, last) = (next, feet, margin),
                Some(_) => {
                    let (mut lo, mut hi) = (scale, next);
                    for _ in 0..HALVINGS {
                        let mid = 0.5 * (lo + hi);
                        let mut feet = uv;
                        match self.margin(k, rail, at, mid, &mut feet)? {
                            Some(margin) if margin >= 0.0 => (lo, uv) = (mid, feet),
                            Some(_) => hi = mid,
                            None => break,
                        }
                    }
                    return Ok(Some(lo - 1.0));
                }
                None if step > LEAST_STEP => step *= 0.5,
                None => return Ok(None),
            }
        }
        Ok(Some(last))
    }
}

/// Where the chamfer `solver` holds at every station of its edge folds short of `reach` times its
/// size: the factor on the size it folds at, the least along the edge. `None` where it does not,
/// where the solver holds no size at every station, or where no section was found to read. `run_on`:
/// whether the blend runs on past the edge's start and its end; elsewhere its band is cut off
/// there, and the outermost stations read are half a step inside.
///
/// # Errors
///
/// Those of the evaluations; a cancellation.
pub(in crate::blend::fillet_executive::session) fn held_fold(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    reach: f64,
    run_on: [bool; 2],
) -> Result<Option<f64>> {
    let Some(size) = solver.base().station_size() else {
        return Ok(None);
    };
    let Some((curve, ivl, closed)) = edge_of(target, solver)? else {
        return Ok(None);
    };
    let ops = ops_of(solver);
    if ops.solver().rolled_edges.iter().any(Option::is_some) {
        return Ok(None);
    }
    let orientations = ops.solver().orientations;
    let bases: [Surface; 2] = {
        let base = ops.solver();
        let s0 = base.surface(0)?.ok_or_else(offset_surface_missing)?;
        let s1 = base.surface(1)?.ok_or_else(offset_surface_missing)?;
        [
            s0.surface.base_surface().clone(),
            s1.surface.base_surface().clone(),
        ]
    };
    let bends = |s: &Surface| !matches!(s.kind(), SurfaceKind::Plane(_));
    if !bases.iter().any(bends) {
        return Ok(None);
    }
    let mut faces = Faces {
        domains: [
            bases[0].natural_uv_domain_with_nurb(k)?,
            bases[1].natural_uv_domain_with_nurb(k)?,
        ],
        periods: [seam_periods(k, &bases[0])?, seam_periods(k, &bases[1])?],
        signs: [1.0; 2],
        size,
        reach,
        bases,
    };
    let step = ivl.length() / STEPS as f64;
    let station = |t: f64| -> Result<Option<Station>> {
        let at = curve.evaluate(k, t, 1, true, false)?;
        let (Some(&point), Some(&along)) = (at.first(), at.get(1)) else {
            return Ok(None);
        };
        if !(along.length() > EFF_ZERO) {
            return Ok(None);
        }
        Ok(Some(Station {
            point,
            tangent: along.unitize()?,
            near: 0.1 * step * along.length(),
        }))
    };
    let mut folds = false;
    for rail in 0..2 {
        if !faces.bases.get(rail).is_some_and(bends) {
            continue;
        }
        // the edge's point on each face, dropped once and followed from a station to the next: the
        // faces may meet in the station's plane again, so a point found far from the edge's is
        // dropped anew
        let mut start: Option<[Point2; 2]> = None;
        let mut read = |target: &mut Brep, t: f64| -> Result<f64> {
            k.check_cancelled(OP)?;
            let Some(at) = station(t)? else {
                return Ok(BIG_DOUBLE);
            };
            let mut uv = start.unwrap_or([Point2::UNDEF; 2]);
            let followed = match start {
                Some(_) => faces
                    .section(k, rail, at, 0.0, &mut uv)?
                    .is_some_and(|([a, _], _)| (a.s - at.point).length() <= at.near),
                None => false,
            };
            if !followed {
                let mut dropped = true;
                let domains = faces.domains;
                seed_guesses(
                    k,
                    target,
                    &mut *ops,
                    &faces.bases,
                    &domains,
                    at.point,
                    &mut uv,
                    &mut dropped,
                )?;
                if !dropped {
                    return Ok(BIG_DOUBLE);
                }
                for (((sign, base), &foot), orientation) in faces
                    .signs
                    .iter_mut()
                    .zip(&faces.bases)
                    .zip(&uv)
                    .zip(orientations)
                {
                    let Some(j) = face_jet_at(k, base, foot, Vec3::ZERO)? else {
                        return Ok(BIG_DOUBLE);
                    };
                    let normal = base.evaluate_normal(k, foot, Side::Left, Side::Left)?;
                    *sign = orientation * normal.dot(j.su.cross(j.sv)).signum();
                }
            }
            start = Some(uv);
            Ok(faces.grown(k, rail, at, uv)?.unwrap_or(BIG_DOUBLE))
        };
        let mut stations: Vec<f64> = (0..STEPS)
            .map(|j| ivl.min() + (j as f64 + 0.5) * step)
            .collect();
        let (mut lo, mut hi) = (ivl.min() + 0.5 * step, ivl.max() - 0.5 * step);
        if closed || run_on[0] {
            stations.insert(0, ivl.min());
            lo = ivl.min();
        }
        if closed || run_on[1] {
            stations.push(ivl.max());
            hi = ivl.max();
        }
        let (mut least, mut worst) = (BIG_DOUBLE, lo);
        for t in stations {
            let value = read(target, t)?;
            if value < least {
                (least, worst) = (value, t);
            }
        }
        if least < NEAR_A_FOLD {
            let (from, to) = (smos_max(lo, worst - step), smos_min(hi, worst + step));
            let (_, between) = golden_least(from, to, |t| read(target, t))?;
            least = smos_min(least, between);
        }
        if least < 0.0 {
            // the other face may fold sooner: read up to this size only
            faces.reach *= 1.0 + least;
            folds = true;
        }
    }
    Ok(folds.then_some(faces.reach))
}
