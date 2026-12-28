//! (not in the fork, solidcraft#38382) A flat face moved straight out or in together with the
//! pieces of fillet in its inside corners, the topology as it is.
//!
//! [`OffsetFacesExecutive`](super::OffsetFacesExecutive) takes such a fillet off, moves the face
//! and puts the fillet back. A slot or a notch through the fillet can stop the first step: the
//! cut's walls end on the fillet, so without it they would have to shrink to the sharp corner,
//! which the removals do not do. Nothing has to come off, though. The faces a fillet of
//! constant section rolls on keep their angle when the flat moves along a wall that is parallel
//! to the move, so the fillet of the moved part is the old one moved with the flat, whatever cuts
//! its other sides, as long as those cuts are parallel to the move too.
//!
//! So the flat and the fillets beside it move as one, their edges and vertices with them; each
//! edge that runs from moved vertices along the move is drawn to their new places; and the
//! walls those edges bound are continued where they grow. That is the part as modelled when
//! nothing else is in the way: every other face near the space the moved faces sweep must be a
//! wall parallel to the move ([`clear`]). Then the space swept is all empty: from a point of the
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
//! walls they meet shrink along the move. Anything else is left as it is, for the caller to move in
//! another way.

use super::{
    face_across, face_edges, holes, identify_along, rises_from, IdentifyFilletOptions, OP,
    TANGENCY_TOL_DEG,
};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::leans_within;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::offset::offset_executive::consumed;
use crate::query::face::p1::proved_face_box;
use crate::query::same_surface::{same_surface, Analytic};
use crate::surface::extend::{round_the_axis, Continuity};
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::{brep_ref, replace_surface, OldSurface};
use crate::topology::brep::p3::with_kernel_callbacks;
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
/// without changing the topology (module docs). `false`, with `b` as it came in, where the face is
/// no plane or does not leave its plane, where no such fillet is beside it, where a piece of such a
/// fillet stands on its plane cut free of it ([`fillet_cut_free`]), and where some other face near
/// the space swept is not a plane or cylinder parallel to the move, or an edge cannot be drawn
/// along it. The caller checks the body made.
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
    if moving.len() < 2
        || fillet_cut_free(k, b, picked, &moving)?
        || !clear(k, b, &moving, along, reach, tol)?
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
/// does ([`touches_from_above`]), and has no edge on a face lying in that plane
/// ([`on_the_plane`]): a piece of such a fillet that slots cut free of the flat
/// (tangency-labs/solidcraft#43159 review). A move of `picked` that takes the faces `taken` along
/// would leave it where it is. `false` for a face that is no plane. A face with no proved box
/// counts as such a piece.
///
/// # Errors
///
/// A cancellation; those of the surface readings and the boxes.
pub fn fillet_cut_free(k: &Kernel, b: &Brep, picked: FaceId, taken: &[FaceId]) -> Result<bool> {
    let Some(plane) = consumed::plane(b, picked)? else {
        return Ok(false);
    };
    let tol = b.tolerance();
    let mut scratch = None;
    for &f in b.face_list() {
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
        {
            return Ok(true);
        }
    }
    Ok(false)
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

/// Whether every face of `b` but the faces `moving` either is parallel to the move
/// ([`is_upright`]) or stays clear of the space they sweep: its box ([`proved_face_box`]) apart
/// from the box of each of them over the whole move. A face with no proved box is not clear.
fn clear(
    k: &Kernel,
    b: &Brep,
    moving: &[FaceId],
    along: Vec3,
    reach: f64,
    tol: f64,
) -> Result<bool> {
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
        if moving.contains(&f) || is_upright(k, b, f, along, reach.abs(), tol)? {
            continue;
        }
        let Some(at) = proved_face_box(k, b, f, &mut scratch)? else {
            return Ok(false);
        };
        if !swept.iter().all(|s| s.are_disjoint(&at, tol)) {
            return Ok(false);
        }
    }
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
