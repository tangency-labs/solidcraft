//! (not in the fork, solidcraft#38382) A flat face moved straight out or in together with the
//! pieces of fillet in its inside corners, keeping their section.
//!
//! [`OffsetFacesExecutive`](super::OffsetFacesExecutive) takes such a fillet off, moves the face
//! and puts the fillet back. A slot or a notch through the fillet can stop the first step: the
//! cut's walls end on the fillet, so without it they would have to shrink to the sharp corner,
//! which the removals do not do. Nothing has to come off, though. The faces a fillet of
//! constant section rolls on keep their angle when the flat moves along a wall that is parallel
//! to the move, so the fillet of the moved part is the old one moved with the flat, whatever cuts
//! its other sides, as long as those cuts are parallel to the move too. Leaning neighbours
//! of the flat alone use the ordinary local operation in the travelling frame ([`continued`]),
//! with certified bounds on the changing boundary and the trimmed sweep ([`off_sweep`]).
//!
//! So the flat and the fillets beside it move as one, their edges and vertices with them; each
//! edge that runs from moved vertices along the move is drawn to their new places; and the
//! walls those edges bound are continued where they grow. That is the part as modelled when
//! nothing else is in the way: every other face near the space the moved faces sweep must be a
//! wall parallel to the move or a neighbour continued exactly by the ordinary move ([`clear`]).
//! Then the space swept is all empty: from a point of the
//! body in it, going back against the move, the body can end only at a face that is not such a
//! wall, and that is either a moved face, which has the body behind it and not before it, or a
//! face near the space swept, which there is none of. A piece of fillet that slots cut free of the
//! flat, with no edge on it or on a face of its plane, is no piece any face holds, and nothing
//! finds it beside one taken: where one stands on the flat's plane ([`fillet_cut_free`]), the move
//! is left alone too. Moved out, it stands in the space swept anyway; moved in, the flat would
//! leave it where it was. Moved in, the same test makes the space swept all material: from a point
//! of it outside the body, going back against the move towards the moved face it was swept from,
//! the outside can end only at a face that is not such a wall, and that is a face near the space
//! swept, which there is none of (the moved face is reached from behind, where the body is, and the
//! pieces of fillet stand on its outer side). The moved faces then take that material away, and the
//! walls they meet shrink along the move. A leaning neighbour is continued only on the way out;
//! moved in, one is left alone. Anything else is left as it is, for the caller to move in another
//! way.
//!
//! What is near is read off the faces' boxes. Those along x, y and z hold much that a part standing
//! askew has no face in, so where they overlap the boxes along the move decide
//! ([`clear_in_its_own_frame`]): how the part is turned does not matter.
//!
//! Deviations: clearance subdivision stops after twelve bisections along a branch. Every
//! unresolved cell is a refusal of this construction, never an assumed clearance.

use super::{
    face_across, face_edges, holes, identify_along, identify_fillet, outward_normal, rises_from,
    IdentifyFilletOptions, OP, TANGENCY_TOL_DEG,
};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::leans_within;
use crate::geom::vector3d::Vec3;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::offset::offset_executive::consumed;
use crate::offset::offset_executive::p2::local_operation_simple;
use crate::offset::offset_executive::reach::{local_extension_reach, EdgeBounds};
use crate::query::face::p1::{point_inside_face, point_on_face, proved_face_box};
use crate::query::face::p2::{point_classify, PointClassifyOptions};
use crate::query::same_surface::{same_surface, Analytic};
use crate::surface::extend::{round_the_axis, Continuity};
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p2::{brep_ref, replace_surface, OldSurface};
use crate::topology::brep::p3::with_kernel_callbacks;
use crate::topology::brep::p5::transform;
use crate::topology::face::p2::{outer_faceuse, tolerance as face_tolerance};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use std::collections::BTreeSet;

/// The geometry a slide gives the body, all made before the body is touched.
struct Slide {
    /// The moved vertices, each with its new place.
    points: Vec<(VertexId, Vec3)>,
    /// The moved edges, each with its moved curve and its interval on it.
    moved: Vec<(EdgeId, Curve, Extent1d)>,
    /// The edges drawn along the move to moved vertices, each with its new line.
    drawn: Vec<(EdgeId, Curve)>,
    /// The moved faces with their moved surfaces, and the walls beside them with theirs.
    surfaces: Vec<(FaceId, Surface)>,
}

/// Moves the flat face `picked` of `b` by the part of `by` along its normal, out or in, with every
/// piece of fillet that fills an inside corner of it and is tangent to it along a whole edge,
/// without changing the fillet's section (module docs). Moved out, leaning planar neighbours of the
/// flat are continued by the ordinary local operation where their corners have certified affine
/// paths. `false`, with `b` as it came in, where no such move or clearance is proved, including a
/// leaning wall that cuts a fillet's end, whose new exact section is unavailable here, a leaning
/// neighbour on the way in, and a piece of such a fillet that stands on the flat's plane cut free
/// of it ([`fillet_cut_free`]). The caller checks the body made.
///
/// # Errors
///
/// A cancellation; those of finding the fillets, of the copies and of the walls' continuation,
/// with `b` as it came in; those of the edit, with `b` part way through it.
pub fn slide_with_fillets(k: &mut Kernel, b: &mut Brep, picked: FaceId, by: Vec3) -> Result<bool> {
    let tol = b.tolerance();
    let Some(plane) = consumed::plane(b, picked)? else {
        return Ok(false);
    };
    let along = plane.normal;
    let reach = along.dot(by);
    if !reach.is_finite() || reach.abs() <= tol {
        return Ok(false);
    }
    let moving = with_inside_fillets(k, b, picked, tol)?;
    if moving.len() < 2 || fillet_cut_free(k, b, picked, &moving)? {
        return Ok(false);
    }
    let span = reach.abs();
    let mut leaning = BTreeSet::new();
    for &f in &moving {
        for e in face_edges(b, f)? {
            for g in edge::faces(b, e, None)? {
                if !moving.contains(&g) && !is_upright(k, b, g, along, span, tol)? {
                    leaning.insert(g);
                }
            }
        }
    }
    if !leaning.is_empty() {
        // (the travelling frame continues a neighbour for a move out; moved in, a leaning
        // neighbour stands in the space swept, which `clear` would leave alone too)
        if reach < 0.0 {
            return Ok(false);
        }
        return continued(k, b, picked, &moving, &leaning, along, reach);
    }
    if !(clear(k, b, &moving, along, reach, &[], &[])?
        || clear_in_its_own_frame(k, b, &moving, along, reach, tol)?)
    {
        return Ok(false);
    }
    let Some(slide) = planned(k, b, &moving, along, reach, tol)? else {
        return Ok(false);
    };
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let made = apply(k, b, slide);
    b.set_editing_enabled(editing);
    made?;
    b.refresh_cached_topology();
    Ok(true)
}

/// `picked`, then each face that [`identify_along`] reads as a fillet with an edge of `picked` as
/// its rail, tangent there, on the outer side of `picked` ([`rises_from`]), and every further piece
/// of such a fillet ([`rolled_as_one`]) that is tangent to `picked` along an edge or lies beside a
/// piece taken. The seam of a boss parts the fillet at its foot, and a slot beside the seam can
/// leave a piece that has lost its whole rail on the boss, or its whole rail on `picked`, and so
/// reads as no fillet by itself (solidcraft#41765).
fn with_inside_fillets(k: &Kernel, b: &mut Brep, picked: FaceId, tol: f64) -> Result<Vec<FaceId>> {
    let options = IdentifyFilletOptions {
        tol_3d: tol,
        tangency_tol_deg: TANGENCY_TOL_DEG,
        require_tangent: true,
        require_manifold: true,
        want_min_max_radii: false,
    };
    let mut moving = vec![picked];
    let mut unread = Vec::new();
    for e in face_edges(b, picked)? {
        if !edge::is_manifold(b, e)? || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
            continue;
        }
        let Some(blend) = face_across(b, e, picked)? else {
            continue;
        };
        if moving.contains(&blend) {
            continue;
        }
        let id = identify_along(k, b, blend, e, &options)?;
        let on_rail = id.rail_edges_min.contains(&e) || id.rail_edges_max.contains(&e);
        if id.is_fillet && on_rail && rises_from(k, b, picked, &id, e)? {
            moving.push(blend);
        } else {
            unread.push(blend);
        }
    }
    // each piece taken brings the ones beside it, and `moving` grows by one face a time
    let mut next = 1;
    while let Some(&fillet) = moving.get(next) {
        next += 1;
        let mut near = unread.clone();
        for e in face_edges(b, fillet)? {
            if edge::is_manifold(b, e)? {
                near.extend(face_across(b, e, fillet)?);
            }
        }
        for piece in near {
            if !moving.contains(&piece) && rolled_as_one(k, b, piece, fillet, tol)? {
                moving.push(piece);
            }
        }
    }
    Ok(moving)
}

/// Whether faces `f` and `g` lie on one cylinder or one torus within `tol` round both: two pieces
/// of a fillet of one radius along one line or one circle.
fn rolled_as_one(k: &Kernel, b: &Brep, f: FaceId, g: FaceId, tol: f64) -> Result<bool> {
    let mut scratch = None;
    let (Some(one), Some(other), Some(mut region), Some(rest)) = (
        rolled_on(k, b, f, tol)?,
        rolled_on(k, b, g, tol)?,
        proved_face_box(k, b, f, &mut scratch)?,
        proved_face_box(k, b, g, &mut scratch)?,
    ) else {
        return Ok(false);
    };
    for p in rest.corners() {
        region.add_point(p);
    }
    same_surface(&one, &other, tol, &region)
}

/// The cylinder or torus face `f` lies on ([`analytic_of`]), `None` for any other surface.
fn rolled_on(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<Analytic>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    Ok(match analytic_of(k, surface, tol)?.map(|a| a.implicit) {
        Some(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: 0.0,
        }) => Some(Analytic::Cylinder {
            origin,
            axis,
            radius,
        }),
        Some(Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        }) => Some(Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        }),
        _ => None,
    })
}

/// Whether a face of `b` but `taken` lies on a cylinder or a torus that touches the plane of the
/// flat face `picked` from its outer side, as a fillet in an inside corner of a face of that plane
/// does ([`touches_from_above`]), has no edge on a face lying in that plane ([`on_the_plane`]),
/// and rises on one side of the line where it touches the plane only ([`crosses_its_contact`]): a
/// piece of such a fillet that slots cut free of the flat (tangency-labs/solidcraft#43159 review).
/// A groove or a hole that reaches down to the plane's level rises on both sides of that line. A
/// move of `picked` that takes the faces `taken` along would leave the piece where it is. `false`
/// for a face that is no plane. A face with no proved box counts as such a piece.
///
/// # Errors
///
/// A cancellation; those of the surface readings and the boxes.
pub fn fillet_cut_free(k: &Kernel, b: &mut Brep, picked: FaceId, taken: &[FaceId]) -> Result<bool> {
    let Some(plane) = consumed::plane(b, picked)? else {
        return Ok(false);
    };
    let tol = b.tolerance();
    let mut scratch = None;
    let faces = b.face_list().to_vec();
    for f in faces {
        k.check_cancelled(OP)?;
        if f == picked || taken.contains(&f) {
            continue;
        }
        let Some(round) = rolled_on(k, b, f, tol)? else {
            continue;
        };
        let Some(region) = proved_face_box(k, b, f, &mut scratch)? else {
            return Ok(true);
        };
        if touches_from_above(&round, plane, region.size().length(), tol)?
            && !on_the_plane(k, b, f, plane, tol)?
            && !crosses_its_contact(k, b, f, &round, plane, &region, tol)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `f` is an inward-facing (concave) cylindrical or conical bore face rather than a
/// convex boss or a tangent fillet face.
fn is_inward_hole_face(k: &Kernel, b: &mut Brep, f: FaceId, tol: f64) -> Result<bool> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    let Some(found) = analytic_of(k, surface, tol)? else {
        return Ok(false);
    };
    if !found.exact {
        return Ok(false);
    }
    let Implicit::Cone { origin, axis, .. } = found.implicit else {
        return Ok(false);
    };
    let Some((at, normal)) = outward_normal(k, b, f)? else {
        return Ok(false);
    };
    let off = at - origin;
    let radial = off - axis * off.dot(axis);
    if !radial.length_squared().is_finite() || radial.dot(normal) >= 0.0 {
        return Ok(false);
    }
    let options = IdentifyFilletOptions {
        tol_3d: tol,
        tangency_tol_deg: TANGENCY_TOL_DEG,
        require_tangent: true,
        require_manifold: true,
        want_min_max_radii: false,
    };
    match identify_fillet(k, b, f, &options) {
        Ok(id) => Ok(!id.is_fillet),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(true),
    }
}

/// Whether a hole touches any of the followed fillet faces `taken`: either an inner loop pierces
/// one of those faces, or an inward-facing cylindrical or conical bore face meets one of them
/// across a non-tangent edge. Holes solely in the turned face itself (away from the fillets) are
/// allowed; the post-move topology check still refuses any move that fills or closes a hole
/// (tangency-labs/solidcraft#45345 review).
///
/// # Errors
///
/// A cancellation; those of the topology and surface queries.
pub fn hole_touches_faces(k: &Kernel, b: &mut Brep, taken: &[FaceId]) -> Result<bool> {
    let tol = b.tolerance();
    for &f in taken {
        k.check_cancelled(OP)?;
        if let Some(fu) = outer_faceuse(b, f)? {
            if b.faceuse(fu)?.loopuses.len() > 1 {
                return Ok(true);
            }
        }
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                continue;
            };
            if taken.contains(&g) {
                continue;
            }
            if edge::is_manifold(b, e)? && edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?
            {
                continue;
            }
            if is_inward_hole_face(k, b, g, tol)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Twice the solid's Euler genus (`2 * S - (V - E + F - inner_loops)`) and its count of
/// inward-facing cylindrical or conical bore faces, used to ensure turning a flat face with its
/// fillets never fills or closes an existing hole (tangency-labs/solidcraft#45345 review).
///
/// # Errors
///
/// A cancellation; those of the topology and surface queries.
pub fn hole_topology_counts(k: &mut Kernel, b: &mut Brep) -> Result<(i64, usize)> {
    let tol = b.tolerance();
    let faces = crate::topology::brep::p1::faces(b, None)?;
    let shells = i64::try_from(crate::topology::brep::p1::shells(k, b, None)?.len()).unwrap_or(0);
    let n_faces = i64::try_from(faces.len()).unwrap_or(0);
    let n_edges = i64::try_from(crate::topology::brep::p1::edges(b, None)?.len()).unwrap_or(0);
    let n_verts = i64::try_from(crate::topology::brep::p1::vertices(b, None)?.len()).unwrap_or(0);
    let mut inner_loops: i64 = 0;
    let mut inward_holes: usize = 0;
    for &f in &faces {
        k.check_cancelled(OP)?;
        if let Some(fu) = outer_faceuse(b, f)? {
            let extra = b.faceuse(fu)?.loopuses.len().saturating_sub(1);
            inner_loops = inner_loops.saturating_add(i64::try_from(extra).unwrap_or(0));
        }
        if is_inward_hole_face(k, b, f, tol)? {
            inward_holes = inward_holes.saturating_add(1);
        }
    }
    let chi = n_verts
        .saturating_sub(n_edges)
        .saturating_add(n_faces)
        .saturating_sub(inner_loops);
    let genus_2x = shells.saturating_mul(2).saturating_sub(chi);
    Ok((genus_2x, inward_holes))
}

/// Whether the cylinder or torus `round` touches `plane` from its outer side, within `tol` over
/// `reach`: a cylinder whose axis is parallel to the plane and the radius above it, a torus whose
/// axis is the plane's normal and whose ring is the tube's radius above it.
///
/// # Errors
///
/// That of a direction of no length.
fn touches_from_above(
    round: &Analytic,
    plane: consumed::Plane,
    reach: f64,
    tol: f64,
) -> Result<bool> {
    let up = plane.normal;
    let above = |p: Vec3| up.dot(p - plane.origin);
    Ok(match *round {
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => {
            leans_within(axis.unitize()?.dot(up), reach, tol)
                && (above(origin) - radius).abs() <= tol
        }
        Analytic::Torus {
            centre,
            axis,
            minor,
            ..
        } => {
            leans_within(axis.unitize()?.cross(up).length(), reach, tol)
                && (above(centre) - minor).abs() <= tol
        }
        _ => false,
    })
}

/// Whether the round `round` of face `f`, which touches `plane` from its outer side, goes on past
/// the line where it touches it (a cylinder's lowest ruling, the circle a torus stands on): a
/// groove or a hole down to the plane's level rises on both sides of that line, a piece of fillet
/// on one side only. Read at the point of that line nearest the middle of `region`, `f`'s box: it
/// lies inside `f`, or on an edge of `f` that is a seam of `f` or has another face of the same round
/// on its far side.
///
/// # Errors
///
/// Those of the directions, of the classifications against the faces and of the topology queries.
fn crosses_its_contact(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    round: &Analytic,
    plane: consumed::Plane,
    region: &Extent3d,
    tol: f64,
) -> Result<bool> {
    let up = plane.normal;
    let onto = |p: Vec3| p - up * up.dot(p - plane.origin);
    let mid = region.mid();
    let at = match *round {
        Analytic::Cylinder { origin, axis, .. } => {
            let axis = axis.unitize()?;
            let foot = onto(origin);
            foot + axis * axis.dot(mid - foot)
        }
        Analytic::Torus { centre, major, .. } => {
            let centre = onto(centre);
            let towards = onto(mid) - centre;
            // (a whole ring about its axis: any way along the plane)
            let towards = if towards.length() > tol {
                towards
            } else {
                let x = up.cross(Vec3::new(1.0, 0.0, 0.0));
                if x.length() > up.cross(Vec3::new(0.0, 1.0, 0.0)).length() {
                    x
                } else {
                    up.cross(Vec3::new(0.0, 1.0, 0.0))
                }
            };
            centre + towards.unitize()? * major
        }
        _ => return Ok(false),
    };
    if point_inside_face(k, b, f, at, tol)? {
        return Ok(true);
    }
    if point_on_face(k, b, f, at, tol)?.is_none() {
        return Ok(false);
    }
    for e in face_edges(b, f)? {
        if crate::query::edge::closest_point(k, b, e, at)?.is_none_or(|c| c.distance > tol) {
            continue;
        }
        // (the faces of an edge each once: a seam of `f` gives `f` alone)
        let faces = edge::faces(b, e, None)?;
        if faces == [f] {
            return Ok(true);
        }
        for g in faces {
            if g != f && rolled_as_one(k, b, f, g, tol)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether face `f` has an edge on a face of `b` that lies in `plane` ([`same_surface`] over that
/// face's box): a fillet that face holds.
///
/// # Errors
///
/// Those of the topology queries and of the boxes.
fn on_the_plane(k: &Kernel, b: &Brep, f: FaceId, plane: consumed::Plane, tol: f64) -> Result<bool> {
    let flat = Analytic::Plane {
        point: plane.origin,
        normal: plane.normal,
    };
    let mut scratch = None;
    for e in face_edges(b, f)? {
        if !edge::is_manifold(b, e)? {
            continue;
        }
        let Some(g) = face_across(b, e, f)? else {
            continue;
        };
        let (Some(other), Some(region)) = (
            consumed::plane(b, g)?,
            proved_face_box(k, b, g, &mut scratch)?,
        ) else {
            continue;
        };
        let other = Analytic::Plane {
            point: other.origin,
            normal: other.normal,
        };
        if same_surface(&flat, &other, tol, &region)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether face `f` is a plane or an exact cylinder parallel to the unit vector `along`, near
/// enough that a point of it moved `reach` along the vector stays within `tol` of its surface.
fn is_upright(k: &Kernel, b: &Brep, f: FaceId, along: Vec3, reach: f64, tol: f64) -> Result<bool> {
    if let Some(p) = consumed::plane(b, f)? {
        return Ok(leans_within(p.normal.dot(along), reach, tol));
    }
    Ok(holes::cylinder_of(k, b, f, tol)?
        .is_some_and(|c| leans_within(c.axis.cross(along).length(), reach, tol)))
}

/// Whether every face of `b` but the faces `moving` and their exactly continued `neighbours`
/// either is parallel to the move ([`is_upright`]) or stays clear of the space they sweep:
/// its box ([`proved_face_box`]) apart
/// from the box of each of them over the whole move, or, beside continued neighbours,
/// [`off_sweep`]'s trimmed proof. `extra` holds the strips the flat's changing boundary sweeps.
/// A face with no proved box is not clear.
fn clear(
    k: &Kernel,
    b: &Brep,
    moving: &[FaceId],
    along: Vec3,
    reach: f64,
    neighbours: &[FaceId],
    extra: &[Extent3d],
) -> Result<bool> {
    let tol = b.tolerance();
    let mut scratch = None;
    let mut swept: Vec<Extent3d> = Vec::new();
    for &f in moving {
        let Some(at) = proved_face_box(k, b, f, &mut scratch)? else {
            return Ok(false);
        };
        let mut whole = at;
        for p in at.corners() {
            whole.add_point(p + along * reach);
        }
        swept.push(whole);
    }
    for &f in b.face_list() {
        k.check_cancelled(OP)?;
        if moving.contains(&f)
            || neighbours.contains(&f)
            || is_upright(k, b, f, along, reach.abs(), tol)?
        {
            continue;
        }
        let Some(at) = proved_face_box(k, b, f, &mut scratch)? else {
            return Ok(false);
        };
        if !extra.iter().all(|s| s.are_disjoint(&at, tol)) {
            return Ok(false);
        }
        for (&m, sweep) in moving.iter().zip(&swept) {
            if !sweep.are_disjoint(&at, tol)
                && (neighbours.is_empty() || !off_sweep(k, b, m, at, along, reach, &mut scratch)?)
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// [`clear`] asked of a copy of `b` turned so that the move goes along z and the longest straight
/// edge of the flat, the first of `moving`, along x, any way round where it has none
/// (solidcraft#42096). On a part standing askew the boxes along x, y and z of a flat and of a
/// slot's floor 1 mm under it overlap; these do not.
/// `false` where all that already lies along the axes: the answer would be the one [`clear`] gave.
fn clear_in_its_own_frame(
    k: &mut Kernel,
    b: &Brep,
    moving: &[FaceId],
    along: Vec3,
    reach: f64,
    tol: f64,
) -> Result<bool> {
    let Some(&flat) = moving.first() else {
        return Ok(false);
    };
    let mut side = Vec3::ZERO;
    for e in face_edges(b, flat)? {
        let (Some(curve), (Some(start), Some(end))) =
            (edge::curve(b, e)?, edge::start_end_vertices(b, e)?)
        else {
            continue;
        };
        let span = vertex::point(b, end)? - vertex::point(b, start)?;
        if span.length() > side.length() && curve.is_linear(k, tol, false)?.linear {
            side = span;
        }
    }
    let on_an_axis = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs()) >= 1.0;
    let own = if side.length() > tol {
        let x = along.normal_in_plane(side).unitize()?;
        Axis2Placement::new(Vec3::ZERO, x, along.cross(x))
    } else {
        Axis2Placement::from_plane(along, 0.0)
    };
    if on_an_axis(along) && on_an_axis(own.x_axis()) {
        return Ok(false);
    }
    let mut turned = b.clone_for_trial_keeping_definitions()?;
    transform(k, &mut turned, &own.invert(), None, false)?;
    clear(k, &turned, moving, Vec3::Z, reach, &[], &[])
}

/// Proves the whole box `at` clear of the translated face's sweep. Reverse the sweep on
/// the box instead. A curved face's certified patch boxes separate it from the reverse box.
/// For a plane, project the box onto it: if no boundary crosses that connected rectangle,
/// one classification outside the trimmed face proves the whole rectangle outside. This is
/// needed for a leaning cut inside a boss: the flat's loose box also holds its inner loop.
fn off_sweep(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    at: Extent3d,
    along: Vec3,
    reach: f64,
    scratch: &mut Option<Brep>,
) -> Result<bool> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    // Cover the same boundary zones as the broad proved face box before narrowing it.
    let mut tol = face_tolerance(b, f)?.max(b.tolerance());
    for e in face_edges(b, f)? {
        tol = tol.max(edge::tolerance(b, e)?);
        let (a, z) = edge::start_end_vertices(b, e)?;
        for v in [a, z].into_iter().flatten() {
            tol = tol.max(vertex::tolerance(b, v)?);
        }
    }
    let tol = 2.0 * tol;
    let SurfaceKind::Plane(plane) = surface.kind() else {
        let mut back = at;
        for p in at.corners() {
            back.add_point(p - along * reach);
        }
        let mut cells = vec![(surface.natural_uv_domain_with_nurb(k)?, 0_u8)];
        while let Some((cell, depth)) = cells.pop() {
            k.check_cancelled(OP)?;
            let Some(mut held) = surface.certified_bounding_box(k, &cell)? else {
                return Ok(false);
            };
            let error = surface.procedural_definition().map_or(0.0, |d| d.bound());
            if !error.is_finite() || error < 0.0 {
                return Ok(false);
            }
            held.expand_absolute(error);
            if held.are_disjoint(&back, tol) {
                continue;
            }
            if depth == 12 {
                return Ok(false);
            }
            let (lo, hi, mid) = (cell.min(), cell.max(), cell.mid());
            let halves = if depth % 2 == 0 {
                [
                    Extent2d::from_bounds(lo.x, lo.y, mid.x, hi.y),
                    Extent2d::from_bounds(mid.x, lo.y, hi.x, hi.y),
                ]
            } else {
                [
                    Extent2d::from_bounds(lo.x, lo.y, hi.x, mid.y),
                    Extent2d::from_bounds(lo.x, mid.y, hi.x, hi.y),
                ]
            };
            cells.extend(halves.into_iter().map(|half| (half, depth + 1)));
        }
        return Ok(true);
    };
    let mut projected = Extent3d::new();
    let origin = plane.position().origin();
    for p in at.corners() {
        projected.add_point(p - along * (p - origin).dot(along));
    }
    projected.expand_absolute(tol);
    for e in face_edges(b, f)? {
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(false);
        };
        let mut pieces = vec![(edge::interval(b, e)?, 0_u8)];
        while let Some((over, depth)) = pieces.pop() {
            k.check_cancelled(OP)?;
            let Some(held) = curve.certified_bounding_box(k, &over)? else {
                return Ok(false);
            };
            if held.are_disjoint(&projected, edge::tolerance(b, e)?.max(tol)) {
                continue;
            }
            if depth == 12 {
                return Ok(false);
            }
            pieces.push((Extent1d::from_raw(over.min(), over.mid()), depth + 1));
            pieces.push((Extent1d::from_raw(over.mid(), over.max()), depth + 1));
        }
    }
    let uv = plane.project_point_to_uv_domain(projected.mid());
    if scratch.is_none() {
        *scratch = Some(b.clone_for_trial()?);
    }
    let Some(copy) = scratch.as_mut() else {
        return Ok(false);
    };
    let mut pc = PointClassification::new(tol);
    point_classify(k, copy, f, uv, &mut pc, PointClassifyOptions::default())?;
    Ok(pc.point_class() == PointClassType::Unknown)
}

/// Continues leaning planar neighbours with the ordinary local operation. In the frame
/// travelling with the flat and its fillets their tangent rails stay put: the other faces
/// move back onto their original surfaces. Thus the ordinary mitres, reach certificates and
/// exact plane/cone intersections do the work; there is no second edge or corner solver here.
///
/// Only planar corners of the flat may change their section in this path. A non-upright wall
/// ending on a fillet would need the moved torus's section, not the old end curve translated.
/// That section is not generally rational and the general SSI is not certified, so it is
/// deliberately left to the caller, as are curved outer rounds and conical neighbours whose
/// whole swept boundary has not been bounded here.
fn continued(
    k: &mut Kernel,
    b: &mut Brep,
    picked: FaceId,
    moving: &[FaceId],
    leaning: &BTreeSet<FaceId>,
    along: Vec3,
    reach: f64,
) -> Result<bool> {
    let tol = b.tolerance();
    let mut place = Axis2Placement::IDENTITY;
    place.set_origin(along * reach);
    let Some(flat) = b.face(picked)?.surface.as_ref() else {
        return Ok(false);
    };
    let mut target = flat.copy(k)?;
    target.transform(k, &place, None)?;
    let mut bounds = EdgeBounds::default();
    let mut sideways = 0.0_f64;
    for &f in leaning {
        if consumed::plane(b, f)?.is_none() {
            return Ok(false);
        }
        let mut meets_flat = false;
        for e in face_edges(b, f)? {
            let faces = edge::faces(b, e, None)?;
            if faces.iter().any(|g| moving.contains(g) && *g != picked) {
                return Ok(false);
            }
            if !faces.contains(&picked) {
                continue;
            }
            meets_flat = true;
            let Some(curve) = edge::curve(b, e)? else {
                return Ok(false);
            };
            if !curve.is_linear(k, tol, false)?.linear {
                return Ok(false);
            }
            let (Some(a), Some(z)) = edge::start_end_vertices(b, e)? else {
                return Ok(false);
            };
            for v in [a, z] {
                let mut around = BTreeSet::new();
                for side in vertex::edges(b, v, None)? {
                    around.extend(edge::faces(b, side, None)?);
                }
                // Three fixed-normal planes meet at a point affine in the flat's height.
                // Its whole path lies between its old and new places. In particular no
                // fillet end, or curved rim's endpoint, is being translated off its wall.
                if around.len() != 3 {
                    return Ok(false);
                }
                for g in around {
                    if consumed::plane(b, g)?.is_none() {
                        return Ok(false);
                    }
                }
            }
        }
        if !meets_flat {
            return Ok(false);
        }
        let Some(fu) = outer_faceuse(b, f)? else {
            return Ok(false);
        };
        let Some(held) = local_extension_reach(
            k,
            b,
            fu,
            &[(picked, &target)],
            &[],
            TANGENCY_TOL_DEG.to_radians(),
            &mut bounds,
        )?
        else {
            return Ok(false);
        };
        if !held.apart.is_empty() || !held.reach.is_finite() {
            return Ok(false);
        }
        sideways = sideways.max(held.reach);
    }
    let mut extra = Vec::new();
    for e in face_edges(b, picked)? {
        if !edge::faces(b, e, None)?.iter().any(|f| leaning.contains(f)) {
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(false);
        };
        let Some(mut at) = curve.certified_bounding_box(k, &edge::interval(b, e)?)? else {
            return Ok(false);
        };
        let mut zone = edge::tolerance(b, e)?
            .max(tol)
            .max(face_tolerance(b, picked)?);
        let (Some(a), Some(z)) = edge::start_end_vertices(b, e)? else {
            return Ok(false);
        };
        zone = zone
            .max(vertex::tolerance(b, a)?)
            .max(vertex::tolerance(b, z)?);
        at.expand_absolute(zone);
        let mut whole = at;
        for p in at.corners() {
            whole.add_point(p + along * reach);
        }
        // The changed flat boundary is straight, with affine corner paths. The strips
        // between its old and new edges contain all the flat gains beyond its old sweep.
        // Keep these strips separate from that sweep, so an inner loop remains a hole.
        for axis in [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ] {
            let padding = axis * (sideways * axis.cross(along).length());
            let at = whole;
            for p in at.corners() {
                whole.add_point(p + padding);
                whole.add_point(p - padding);
            }
        }
        extra.push(whole);
    }
    let neighbours: Vec<_> = leaning.iter().copied().collect();
    if !clear(k, b, moving, along, reach, &neighbours, &extra)? {
        return Ok(false);
    }
    let mut rest = Vec::new();
    let mut surfaces = Vec::new();
    for &f in b.face_list() {
        if moving.contains(&f) {
            continue;
        }
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(false);
        };
        rest.push(f);
        surfaces.push(surface.copy(k)?);
    }
    // A change of frame, not another construction: all curves and trims move together,
    // then precisely the ordinary face move extends/cuts back the stationary neighbours.
    // Invariant planes and cylinders are recognised by that operation as their own surfaces.
    transform(k, b, &place, None, false)?;
    local_operation_simple(k, b, &rest, surfaces)?;
    b.refresh_cached_topology();
    Ok(true)
}

/// The new geometry of the faces `moving` moved `reach` along the unit vector `along`, and of the
/// edges and walls that follow them, or `None` where an edge from a moved vertex is no straight
/// line along the move or would end at or past its other end. Each endpoint follows its own
/// membership in the moved vertices, including an edge between two of them on unmoved walls.
fn planned(
    k: &Kernel,
    b: &Brep,
    moving: &[FaceId],
    along: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Option<Slide>> {
    let by = along * reach;
    let mut place = Axis2Placement::IDENTITY;
    place.set_origin(by);

    let mut edges: BTreeSet<EdgeId> = BTreeSet::new();
    for &f in moving {
        edges.extend(face_edges(b, f)?);
    }
    let mut moved = Vec::new();
    let mut vertices: BTreeSet<VertexId> = BTreeSet::new();
    let mut beside: BTreeSet<FaceId> = BTreeSet::new();
    for &e in &edges {
        let (Some(curve), (Some(start), Some(end))) =
            (edge::curve(b, e)?, edge::start_end_vertices(b, e)?)
        else {
            return Ok(None);
        };
        if !edge::is_manifold(b, e)? {
            return Ok(None);
        }
        let mut curve = curve.copy(k)?;
        curve.transform(k, &place, None)?;
        moved.push((e, curve, edge::interval(b, e)?));
        vertices.extend([start, end]);
        beside.extend(edge::faces(b, e, None)?);
    }

    let mut sides: BTreeSet<EdgeId> = BTreeSet::new();
    let mut points = Vec::new();
    for &v in &vertices {
        points.push((v, vertex::point(b, v)? + by));
        sides.extend(vertex::edges(b, v, None)?);
    }
    let mut drawn = Vec::new();
    let mut growing: BTreeSet<FaceId> = BTreeSet::new();
    for &e in sides.difference(&edges) {
        let (Some(curve), (Some(start), Some(end))) =
            (edge::curve(b, e)?, edge::start_end_vertices(b, e)?)
        else {
            return Ok(None);
        };
        let starts = vertices.contains(&start);
        let ends = vertices.contains(&end);
        if (!starts && !ends) || !curve.is_linear(k, tol, false)?.linear {
            return Ok(None);
        }
        let (from, to) = (vertex::point(b, start)?, vertex::point(b, end)?);
        let new_from = if starts { from + by } else { from };
        let new_to = if ends { to + by } else { to };
        let (old, new) = (to - from, new_to - new_from);
        let (length, new_length) = (old.length(), new.length());
        // how far the edge stands off the move's direction over its own length
        if length <= tol
            || new_length <= tol
            || old.dot(new) <= 0.0
            || old.cross(along).length() > tol
            || new.cross(along).length() > tol
        {
            return Ok(None);
        }
        let line = BSplineCurve::create_line_segment(3, new_from, new_to)?;
        drawn.push((e, Curve::from(line)));
        let faces = edge::faces(b, e, None)?;
        // A cut can leave a wall between the flat and its fillet with every vertex moving.
        // Its side edge then translates without growing, but its surface's finite domain
        // still has to reach the translated boundary (as do the walls beside that edge).
        if (starts && ends) || new_length > length {
            growing.extend(faces.iter().copied());
        }
        beside.extend(faces);
    }

    let mut surfaces = Vec::new();
    for &f in moving {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        let mut surface = surface.copy(k)?;
        surface.transform(k, &place, None)?;
        surfaces.push((f, surface));
    }
    for &f in beside.iter().filter(|f| !moving.contains(f)) {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        if !growing.contains(&f) {
            surfaces.push((f, surface.copy(k)?));
            continue;
        }
        // a cylinder grows along its rulings, not round its axis
        let ends: Vec<BoxSide> = BoxSide::ALL
            .into_iter()
            .filter(|&s| round_the_axis(surface, s) != Some(true))
            .collect();
        let grown = surface.extended_sides(k, &ends, Continuity::Natural, reach.abs())?;
        if grown.source + grown.extension > tol {
            return Ok(None);
        }
        surfaces.push((f, grown.surface));
    }
    Ok(Some(Slide {
        points,
        moved,
        drawn,
        surfaces,
    }))
}

/// Gives `b` the geometry of `slide`: the vertices, then the edges, whose UV curves go with their
/// old 3D curves, then the surfaces, on which the UV curves are made again.
fn apply(k: &mut Kernel, b: &mut Brep, slide: Slide) -> Result<()> {
    let Slide {
        points,
        moved,
        drawn,
        surfaces,
    } = slide;
    let mut edited: Vec<EdgeId> = Vec::new();
    with_kernel_callbacks(k, b, |_k, b, env| {
        for (v, point) in points {
            let key_of = env.key_of;
            vertex::set_point(
                b,
                v,
                point,
                env.records,
                env.attributes,
                env.context.as_deref_mut(),
                key_of(EntityRef::Vertex(v)),
                &|vu| key_of(EntityRef::Vertexuse(vu)),
            )?;
        }
        for (e, curve, interval) in moved {
            edge::replace_3d_curve(b, e, Some(curve), env)?;
            edge::set_interval(b, e, &interval)?;
            edited.push(e);
        }
        for (e, line) in drawn {
            edge::replace_3d_curve(b, e, Some(line), env)?;
            edited.push(e);
        }
        Ok(())
    })?;
    for &e in &edited {
        // the edit names a curve's owner by its own identity: back to the body's
        let owner = b.owner_identity(EntityRef::Edge(e));
        let body = brep_ref(b);
        if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
            let _ = c.set_owner(Some(owner), Some(body));
        }
    }
    with_kernel_callbacks(k, b, |k, b, env| {
        for (f, surface) in surfaces {
            let face_ref = (env.key_of)(EntityRef::Face(f));
            replace_surface(k, b, env, f, surface, face_ref, OldSurface::Delete, true)?;
        }
        Ok(())
    })
}
