//! Where an open end is cut that runs up to a face looking back at it.
//!
//! Not upstream. An open end's sheet is cut by its end face continued
//! ([`crate::blend::fillet_cliff_overflow::cut_fillet_at_open_end`]). At a countersink under a
//! plate the end face is the countersink's cone, and a blend wider than its mouth runs past that
//! and into the plate's underside; the cone continued meets it only further up, inside the plate.
//! Such an end is cut by the underside's plane instead (tangency-labs/solidcraft#42145).

use super::trim_at_creases::{curve_plane_crossing, edge_unit_dir_leaving};
use crate::blend::fillet_overflow::{edge_curve, edge_on_surface, outward_plane, plane_of};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::plane::Plane;
use crate::surface::surface::Surface;
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, VertexId};

/// How many edges past the blended edge's end are followed on each of its faces.
const SIDES: usize = 32;

/// A planar face that looks back at an open end and stops its blend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Ceiling {
    /// The face.
    pub face: FaceId,
    /// Where its plane meets the blended edge's line past its end.
    pub at: Point3,
    /// The plane's unit normal, away from the end.
    pub away: Vec3,
}

/// The face that looks back at the end `v` of the convex `fil_edge` and stops its blend before
/// `end_face` continued does. `None` where no face does, or the blend's sheet ends below it.
///
/// # Errors
/// Those of the topology walks, the evaluations and the intersections.
#[allow(clippy::too_many_arguments)] // the end, as the sheet's cut holds it
pub(super) fn ceiling_over_an_end(
    k: &Kernel,
    target: &mut Brep,
    fil_edge: EdgeId,
    v: VertexId,
    end_face: FaceId,
    sheet: &Brep,
    sheet_faces: &[FaceId],
    tol: f64,
) -> Result<Option<Ceiling>> {
    let supports = edge::faces(target, fil_edge, None)?;
    if supports.len() != 2 || supports.contains(&end_face) || is_concave_edge(k, target, fil_edge)?
    {
        return Ok(None);
    }
    let Some(onto) = edge_unit_dir_leaving(k, target, fil_edge, v)? else {
        return Ok(None);
    };
    let origin = vertex::point(target, v)?;
    let mut sides = Vec::new();
    for &sf in sheet_faces {
        for e in face::p4::edges(sheet, sf, None, false, None)? {
            if edge::is_lamina(sheet, e)? {
                sides.push((e, edge_curve(k, sheet, e)?));
            }
        }
    }
    let square = Surface::from(Plane::from_normal(origin, onto));
    for support in supports {
        // where the blend's rail on this face passes the edge's end
        let domain = square.natural_uv_domain_with_nurb(k)?;
        let mut width: Option<f64> = None;
        for (e, side) in &sides {
            if !edge_on_surface(k, sheet, *e, target, support, 10.0 * tol)? {
                continue;
            }
            let hit = curve_plane_crossing(k, side, &square, &domain, origin, onto, origin, tol)?;
            if let Some(d) = hit.map(|p| p.distance(origin)) {
                width = Some(width.map_or(d, |w| w.min(d)));
            }
        }
        let Some(width) = width else {
            continue;
        };
        let Some(ceiling) =
            ceiling_along_a_side(k, target, origin, onto, v, end_face, support, width, tol)?
        else {
            continue;
        };
        // the sheet reaches the plane where two of its sides do: one may lie past the end of its
        // face's own surface, so the rails are not asked
        let Ceiling { at, away, .. } = ceiling;
        let plane = Surface::from(Plane::from_normal(at, away));
        let domain = plane.natural_uv_domain_with_nurb(k)?;
        let mut met: Vec<Point3> = Vec::new();
        for (_, side) in &sides {
            let hit = curve_plane_crossing(k, side, &plane, &domain, at, away, at, tol)?;
            met.extend(hit.filter(|p| met.iter().all(|q| q.distance(*p) > 10.0 * tol)));
        }
        if met.len() > 1 {
            return Ok(Some(ceiling));
        }
    }
    Ok(None)
}

/// The planar face that looks back at an end of a blend, where one of the blend's rails runs into
/// it beside the end's faces. The boundary of `support` (one of the blended edge's faces) is
/// followed from the edge's end `v` at `origin` to the first edge that reaches `width` from the
/// blended edge, where the rail leaves `support`: past the countersink's mouth, the edge between
/// `support` and the plate's underside. `None` where the rail leaves through any other, or where the
/// blended edge runs up against a wall: a window's edge under its filled corner keeps the way it had.
/// Nor does a face level with the end, within `tol`, lie past it: a plate standing back from one side
/// of its block, whose underside may come out a rounding above the block's top.
/// `onto` is the blended edge's direction from `v`.
#[allow(clippy::too_many_arguments)] // the end and its section
fn ceiling_along_a_side(
    k: &Kernel,
    target: &mut Brep,
    origin: Point3,
    onto: Vec3,
    v: VertexId,
    end_face: FaceId,
    support: FaceId,
    width: f64,
    tol: f64,
) -> Result<Option<Ceiling>> {
    let mut at = v;
    let mut last: Option<EdgeId> = None;
    for _ in 0..SIDES {
        let mut side = None;
        for e in vertex::edges(target, at, Some(support))? {
            let first = last.is_none() && !edge::faces(target, e, None)?.contains(&end_face);
            if Some(e) != last && !first {
                side = Some(e);
                break;
            }
        }
        let Some(side) = side else {
            return Ok(None);
        };
        // an edge that runs up against a wall there has material past its end, no free way to `face`
        if last.is_none() && is_concave_edge(k, target, side)? {
            return Ok(None);
        }
        let Some(next) = edge::other_vertex(target, side, Some(at))? else {
            return Ok(None);
        };
        if next == v {
            return Ok(None);
        }
        let from = vertex::point(target, next)? - origin;
        if (from - onto * from.dot(onto)).length() < width {
            at = next;
            last = Some(side);
            continue;
        }
        let faces = edge::faces(target, side, None)?;
        let Some(&face) = faces.iter().find(|&&f| f != support) else {
            return Ok(None);
        };
        if last.is_none() || !is_concave_edge(k, target, side)? {
            return Ok(None);
        }
        let Some(surface) = face::p2::surface(target, face)? else {
            return Ok(None);
        };
        if plane_of(k, surface)?.is_none() {
            return Ok(None);
        }
        let (on, normal) = outward_plane(k, target, face)?;
        // how much the face looks back along the edge, and how far past its end
        let back = normal.dot(onto);
        if back <= ANG_TOL_RAD {
            return Ok(None);
        }
        let past = (origin - on).dot(normal) / back;
        return Ok((past > tol).then(|| Ceiling {
            face,
            at: origin - onto * past,
            away: normal * -1.0,
        }));
    }
    Ok(None)
}
