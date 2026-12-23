//! A thread's land is a cylinder that the seams of its surfaces split into pieces. Where two
//! pieces meet on the cone of a chamfered end, the move can take the corner a flank makes on
//! that cone past their seam, and the arc from the corner to the seam closes to nothing. The
//! two pieces are then joined into one face before they are offset.

use super::{replacement, surface};
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::offset::screw_reach::cone_end::axis_and_apex;
use crate::surface::procedural_sweep::section_order::thread_cap_corner;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as brep1;
use crate::topology::brep::seam_turn::{join_across_seam, ruling_split};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use solidcore_kernel::blend::fillet_section::interval::Ivl;

/// The edge between two pieces of a land, and its vertex on the cone.
#[derive(Clone, Copy)]
pub(in crate::offset) struct ConeSeam {
    edge: EdgeId,
    corner: VertexId,
}

/// The seams whose neighbouring corner on a conical end the move takes past them.
pub(super) fn crossed(
    k: &Kernel,
    body: &Brep,
    moved: &[FaceId],
    replacements: &[(FaceId, Surface)],
) -> Result<Vec<ConeSeam>> {
    let mut seams = Vec::new();
    for e in brep1::edges(body, None)? {
        k.check_cancelled("offset::screw_reach::cone_rail")?;
        let faces = edge::faces(body, e, None)?;
        let &[a, b] = faces.as_slice() else { continue };
        if a == b || !moved.contains(&a) || !moved.contains(&b) {
            continue;
        }
        let (SurfaceKind::Cone(first), SurfaceKind::Cone(second)) =
            (surface(body, a)?.kind(), surface(body, b)?.kind())
        else {
            continue;
        };
        if !first.is_cylinder()
            || !second.is_cylinder()
            || (first.canonical().radius - second.canonical().radius).abs() > body.tolerance()
        {
            continue;
        }
        let (start, end) = edge::start_end_vertices(body, e)?;
        for corner in [start, end].into_iter().flatten() {
            if passes(k, body, moved, replacements, [a, b], corner)? {
                seams.push(ConeSeam { edge: e, corner });
                break;
            }
        }
    }
    Ok(seams)
}

/// Whether the move takes a flank's corner on the cone through `at` past the meridian of `at`,
/// where the two pieces `lands` meet.
fn passes(
    k: &Kernel,
    body: &Brep,
    moved: &[FaceId],
    replacements: &[(FaceId, Surface)],
    lands: [FaceId; 2],
    at: VertexId,
) -> Result<bool> {
    let others = vertex::faces(body, at)?
        .into_iter()
        .filter(|f| !lands.contains(f))
        .collect::<Vec<_>>();
    let &[cone] = others.as_slice() else {
        return Ok(false);
    };
    if !moved.contains(&cone) {
        return Ok(false);
    }
    let Some(SurfaceKind::Cone(end)) = replacement(replacements, cone).map(Surface::kind) else {
        return Ok(false);
    };
    if end.is_cylinder() {
        return Ok(false);
    }
    let Some((axis, apex, tangent)) = axis_and_apex(end) else {
        return Ok(false);
    };
    let tolerance = body.tolerance();
    let edges = vertex::edges(body, at, None)?;
    for land in lands {
        let Some(SurfaceKind::Cone(cylinder)) = replacement(replacements, land).map(Surface::kind)
        else {
            continue;
        };
        // the circle the moved land and the moved cone share
        let height = Ivl::from(cylinder.canonical().radius) / tangent;
        let [x, y, z] = apex;
        let [u, v, w] = axis;
        let centre = Vec3::new(
            (x + u * height).mid(),
            (y + v * height).mid(),
            (z + w * height).mid(),
        );
        let along = cylinder.canonical().origin.z_axis();
        let out = body.vertex(at)?.point - centre;
        let radial = (out - along * out.dot(along)).unitize()?;
        let normal = along.cross(radial);
        let plane = Axis2Placement::new(centre, radial, normal);
        for &rail in &edges {
            let faces = edge::faces(body, rail, None)?;
            if !faces.contains(&land) || !faces.contains(&cone) {
                continue;
            }
            let Some(other) = edge::other_vertex(body, rail, Some(at))? else {
                continue;
            };
            let Some(flank) = vertex::faces(body, other)?
                .into_iter()
                .find(|f| *f != land && *f != cone)
            else {
                continue;
            };
            let Some(wall) = replacement(replacements, flank).and_then(|s| s.kept_sweep()) else {
                continue;
            };
            let Some(target) = crate::error::ignored(thread_cap_corner(
                k,
                wall,
                cylinder,
                &plane,
                tolerance / 16.0,
            ))?
            .flatten() else {
                continue;
            };
            let old = body.vertex(other)?.point - centre;
            let new = target - centre;
            let (before, after) = (old.dot(normal), new.dot(normal));
            if old.dot(radial) > tolerance
                && new.dot(radial) > tolerance
                && (before < -tolerance && after > tolerance
                    || before > tolerance && after < -tolerance)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The two pieces at each of `seams` joined into one face. `false` where two do not join, or the
/// seam's vertex stays on the cone.
pub(super) fn join(k: &mut Kernel, body: &mut Brep, seams: &[ConeSeam]) -> Result<bool> {
    for seam in seams {
        let Some(split) = ruling_split(k, body, seam.edge, &[])? else {
            return Ok(false);
        };
        join_across_seam(k, body, split.edge, split.faces, split.ends, &split.turned)?;
        if body.vertex(seam.corner).is_ok() {
            return Ok(false);
        }
    }
    Ok(true)
}
