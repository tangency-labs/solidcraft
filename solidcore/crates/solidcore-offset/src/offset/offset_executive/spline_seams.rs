//! A closed spline extrusion's inner chart when an axial bore grows across its seam.
//!
//! The intersection of the two walls is a material edge, even where it runs along
//! the input's chart cut. When the parallel of that ruling enters the enlarged bore,
//! the old seam and the intersection no longer end at the same vertex. Construct the
//! cavity in a chart clear of the intersection, not by bridging to the old vertex.
//! Only the private offset source is edited; the shell difference keeps the outer skin.
//!
//! Upstream: none. Bounded walks of the faces, their edges and the profile's knot spans.

use std::collections::BTreeSet;

use super::p2::{faceuse_offset, select_offset_faceuse};
use crate::blend::fillet_section::interval::{box3, Ivl};
use crate::error::{native_failure, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::offset::shell_seams::turn_on_copy;
use crate::query::api_queries::face_normal_at_uv;
use crate::query::normal::surface_point;
use crate::surface::spline_seam::spline_seam_at;
use crate::surface::surf_of_extrusion::SurfOfExtrusion;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::face::p4 as face;
use crate::topology::{edge, Brep, FaceId};

const OP: &str = "offset::offset_executive::spline_seams";

struct Bore {
    origin: box3::Box3,
    axis: box3::Box3,
    radius: f64,
    inset_radius: f64,
}

impl Bore {
    /// A linear image of the section, with length equal to distance from the axis.
    fn transverse(&self, p: box3::Box3) -> box3::Box3 {
        box3::cross(box3::subtract(p, self.origin), self.axis)
    }

    /// Linear projection preserves convex hulls. Enclose the projected control
    /// points, including knot-insertion error, *before* taking the norm. This
    /// bounds every point of the entire strip, not just its boundary or midpoint.
    /// The parallel moves at most `t` towards the enlarged bore.
    fn clears(&self, hull: &[Vec<Point3>], error: f64, t: f64, tol: f64) -> bool {
        let projected = hull
            .iter()
            .flatten()
            .map(|p| {
                self.transverse(box3::boxed(p.to_array()).map(|x| x + Ivl::new(-error, error)))
            })
            .reduce(|[a, b, c], [x, y, z]| [a.hull(x), b.hull(y), c.hull(z)]);
        let clearance = Ivl::from(self.inset_radius) + Ivl::from(t) + Ivl::from(tol);
        projected.is_some_and(|p| box3::norm(p).lo > clearance.hi)
    }
}

/// The middle of the widest run of whole knot spans proved clear of every bore.
/// A clear run cannot wrap: the old seam is in a bore's displacement band.
fn clear_ruling(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    bores: &[Bore],
    t: f64,
    tol: f64,
) -> Result<Option<f64>> {
    let (knots, _) = surface.knots_with_nurb(k, SurfParamType::U, None)?;
    let mut run = None;
    let mut best: Option<Extent1d> = None;
    for pair in knots.windows(2) {
        let &[lo, hi] = pair else { continue };
        k.check_cancelled(OP)?;
        let cell = Extent2d::from_bounds(lo, domain.v_min(), hi, domain.v_max());
        let clear = surface
            .certified_hull(k, &cell)?
            .is_some_and(|(hull, error)| bores.iter().all(|b| b.clears(&hull, error, t, tol)));
        if clear {
            let lo = *run.get_or_insert(lo);
            if best.is_none_or(|b| hi - lo > b.length()) {
                best = Some(Extent1d::from_min_max(lo, hi));
            }
        } else {
            run = None;
        }
    }
    Ok(best.map(|b| b.evaluate(0.5)))
}

/// The wall must actually be extruded along v, not just have a straight seam:
/// its normal and distance to an axial bore are then constant along each ruling.
fn extrusion_axis(k: &Kernel, surface: &Surface) -> Result<Option<Vec3>> {
    if surface.net_is_fitted() || surface.procedural_definition().is_some() {
        return Ok(None);
    }
    let along = match surface.kind() {
        SurfaceKind::BSpline(net) if net.degree(SurfParamType::V) == 1 => {
            let Some(ex) = SurfOfExtrusion::is_nurb_surface_surf_of_extrusion(k, net, 1.0)? else {
                return Ok(None);
            };
            ex.extrusion_vector()
        }
        SurfaceKind::SurfOfExtrusion(ex) if !ex.swap_uv() => ex.extrusion_vector(),
        _ => return Ok(None),
    };
    Ok(along.unitize().ok())
}

fn placement(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    open: &[FaceId],
    t: f64,
) -> Result<Option<Surface>> {
    if !matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::BSpline(_) | SurfaceKind::SurfOfExtrusion(_))
    ) {
        return Ok(None);
    }
    let mut seam = false;
    let mut sides = BTreeSet::new();
    for e in face::edges(b, f, None, false, None)? {
        let adjacent = edge::faces(b, e, None)?;
        if adjacent.as_slice() == [f] {
            seam |= edge::is_seam(k, b, e)?;
        } else {
            sides.extend(adjacent.into_iter().filter(|&g| g != f));
        }
    }
    let Some(s) = b.face(f)?.surface.as_ref().filter(|_| seam) else {
        return Ok(None);
    };
    let Some(axis) = extrusion_axis(k, s)? else {
        return Ok(None);
    };
    let mut bores = Vec::new();
    for g in sides {
        match b.face(g)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Plane(p))
                if p.position().z_axis().cross(axis).length() <= EFF_ZERO => {}
            Some(SurfaceKind::Cone(c))
                if c.semi_angle_deg() == 0.0
                    && c.rev().position().z_axis().cross(axis).length() <= EFF_ZERO
                    && !open.contains(&g) =>
            {
                let fu = select_offset_faceuse(b, g, true, true, OP)?;
                let off = faceuse_offset(k, b, fu, t, b.tolerance())?;
                let Some(SurfaceKind::Cone(off)) = off.as_ref().map(Surface::kind) else {
                    return Ok(None);
                };
                let frame = c.rev().position();
                // A circular cylinder in a canonical frame (not a general revolution).
                if off.base_radius() <= c.base_radius()
                    || c.distance_lower_bound(frame.origin()).is_none()
                {
                    return Ok(None);
                }
                let axis = box3::boxed(frame.z_axis().to_array());
                let length = box3::norm(axis);
                bores.push(Bore {
                    origin: box3::boxed(frame.origin().to_array()),
                    axis: axis.map(|x| x / length),
                    radius: c.base_radius(),
                    inset_radius: off.base_radius(),
                });
            }
            _ => return Ok(None),
        }
    }
    if bores.is_empty() {
        return Ok(None);
    }
    let domain = s.natural_uv_domain_with_nurb(k)?;
    let uv = domain.evaluate(0.0, 0.5);
    let p = surface_point(k, s, uv)?;
    let fu = select_offset_faceuse(b, f, true, true, OP)?;
    let normal = face_normal_at_uv(k, b, f, uv, fu)?;
    let n = box3::boxed(normal.value.to_array()).map(|x| x + Ivl::new(-normal.bound, normal.bound));
    let q = box3::add(p, box3::scale(n, Ivl::from(t)));
    let tol = b.tolerance();
    if !bores.iter().any(|b| {
        box3::norm(b.transverse(p)).lo >= (Ivl::from(b.radius) - Ivl::from(tol)).hi
            && box3::norm(b.transverse(q)).hi < (Ivl::from(b.inset_radius) - Ivl::from(tol)).lo
    }) {
        return Ok(None);
    }
    let Some(u) = clear_ruling(k, s, &domain, &bores, t, tol)? else {
        return Ok(None);
    };
    spline_seam_at(k, s, u, tol)
}

/// Rechart only walls whose existing seam changes material incidence. A face for
/// which no placement is proved keeps its chart. As for analytic seams, the edit
/// stands only if its rebuilt trims pass the face check; no offset is retried.
pub(super) fn clear_crossed_seams(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    t: f64,
) -> Result<bool> {
    let mut changed = false;
    for f in b.face_list().to_vec() {
        if open.contains(&f) {
            continue;
        }
        if let Some(turned) = native_failure(placement(k, b, f, open, t))?.flatten() {
            changed |= turn_on_copy(k, b, f, turned)?.is_none();
        }
    }
    Ok(changed)
}
