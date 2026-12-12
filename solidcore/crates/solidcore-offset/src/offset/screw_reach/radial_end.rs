//! A stationary radial face at the start of a finite screw cut.

use super::{boxed, dot, subtract, thread_extent, Kernel, Result, Vec3};
use crate::geom::axis2_placement::Axis2Placement;
use crate::topology::{face::p2 as face_query, topology_traverser, Brep, FaceId};
use solidcore_kernel::blend::fillet_section::interval::Ivl;

#[derive(Clone, Copy)]
pub(super) struct RadialEnd {
    pub height: Ivl,
    ray: Vec3,
}

impl RadialEnd {
    pub(super) fn world_box(self, origin: Vec3, axis: Vec3, radius: Ivl, height: Ivl) -> [Ivl; 3] {
        let [x, y, z] = boxed(origin.to_array());
        let [u, v, w] = boxed(axis.to_array());
        let [a, b, c] = boxed(self.ray.to_array());
        [
            x + u * height + a * radius,
            y + v * height + b * radius,
            z + w * height + c * radius,
        ]
    }
}

/// A single radial curtain cuts the thread at a fixed azimuth. Its trimmed
/// boundary must be on one side of the axis; the opposite ray and other
/// starts would not continue in the same section chart.
pub(super) fn fixed_radial_slab(
    k: &Kernel,
    body: &Brep,
    face: FaceId,
    planes: [&Axis2Placement; 2],
    origin: Vec3,
    axis: Vec3,
) -> Result<Option<RadialEnd>> {
    let [old, target] = planes;
    if old != target {
        return Ok(None);
    }
    let normal = [Vec3::X, Vec3::Y, Vec3::Z].into_iter().find(|&n| {
        axis.dot(n) == 0.0
            && n.dot(old.x_axis()) == 0.0
            && n.dot(old.y_axis()) == 0.0
            && n.dot(old.origin()) == n.dot(origin)
    });
    let Some(normal) = normal else {
        return Ok(None);
    };
    if face_query::outer_loops(body, face)?.len() != 1
        || face_query::loops(body, face, false, None)?.len() != 1
    {
        return Ok(None);
    }
    let edges = topology_traverser::face_edges(body, face)?;
    let Some(bounds) = thread_extent::boundary_box(k, body, &edges)? else {
        return Ok(None);
    };
    let range = |i| Ivl::new(bounds.min_at(i), bounds.max_at(i));
    let relative = subtract([range(0), range(1), range(2)], boxed(origin.to_array()));
    let mut tol = face_query::tolerance(body, face)?.max(body.tolerance());
    for id in edges {
        tol = tol.max(crate::topology::edge::tolerance(body, id)?);
    }
    let transverse = axis.cross(normal);
    let signed_radius = dot(relative, boxed(transverse.to_array()));
    let ray = if signed_radius.lo > tol {
        transverse
    } else if signed_radius.hi < -tol {
        -transverse
    } else {
        return Ok(None);
    };
    Ok(Some(RadialEnd {
        height: dot(relative, boxed(axis.to_array())) + Ivl::new(-tol, tol),
        ray,
    }))
}
