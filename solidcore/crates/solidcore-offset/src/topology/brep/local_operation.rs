//! `SmBrep::LocalOperation`: replaces the surfaces of some faces of a B-rep by given
//! ones, extending or trimming the faces around them to meet the new surfaces.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp` (`SmBrep::LocalOperation`),
//! `source/SMLib/inc/SmBrep.h`.
//!
//! | Rust                | Upstream                  |
//! |---------------------|---------------------------|
//! | [`local_operation`] | `SmBrep::LocalOperation`  |
//! | [`local_operation_simple`] | (not upstream) `SmBrep::LocalOperation` with its own notification identities |
//! | [`transformed_face_surface`] | (not upstream) one face's support under a rigid motion |
//! | [`local_operation_moved`] | (not upstream) [`local_operation_simple`] of that support |
//!
//! Deviations: the offset executive's local-operation geometry creator
//! (`SmLocalOperationGeometryCreation`) is the face and surface lists the executive
//! holds ([`OffsetExecutive::set_local_surfaces`]). The executive's notifications are
//! the caller's ([`OffsetNotifications`]). Upstream removes every face of the B-rep and
//! copies the faces of the offset B-rep in with a merge (`RemoveFaces`, `CopyFaces`), as
//! here; the copy notifies through an arena-only store. (not upstream) The B-rep's own
//! attributes ([`Brep::add_attribute`]) are lent to the offset under the caller's
//! original identities, the offset B-rep takes what the offset leaves on its objects,
//! and the copy back gives them to the B-rep (SMLib's Copy handler), so each face keeps
//! its attributes as upstream's do. `SmTemporaryChangeValue` of
//! `m_bEditingEnabled` is a set and restore of the flag. The debug drawing code is omitted. No
//! recursion is introduced here. (not upstream) The B-rep's cached topology fields are
//! refreshed before the operation returns ([`Brep::refresh_cached_topology`]), as every
//! public operation leaves them. (not upstream) A plane given to a lone lamina face
//! that is exactly parallel and the same way round as the face's own plane takes the
//! face's own surface moved along its normal onto it
//! ([`moved_surface_on_own_frame`]): such a face's boundary is its own UV trims lifted
//! onto the surface, so keeping the face's own parameterisation keeps that lift the
//! pointwise normal translation the move is, instead of turning the boundary by the
//! given plane's frame. This holds for bare surfaces only (neither carries a procedural
//! definition): a definition's net alone does not prove its plane, and moving the net
//! would leave the definition behind. (not upstream, WR-777) A given surface is turned by
//! its normal where it passes nearest the old face's middle, not at its own domain's
//! middle, which for a full cylinder given to a round lies across the axis. (not
//! upstream, #32076) Two analytic cylinders compare whether each normal points away from
//! its own axis instead: a bore moved more than its radius has the old middle across it.
//! (not upstream, solidcraft#39008) So does any surface moved as a whole ([`MovedSupport`]), at the
//! same parameters.
//! (not upstream) The static API contracts a complete cylindrical or conical draft by
//! subtracting its closed radial sweep (`contract_complete_cone`), intersecting intervening
//! walls through their interiors. Exact trim predicates, and the two supports' one axis and
//! slab to the body's tolerance (`coaxial_slab`), select that event before execution; the
//! supplied draft definition and source attributes are preserved, the face's on the drafted
//! wall and each capped end's rim's on the wall's new rim there (`rims_by_end`), as the local
//! operation carries an edge's attributes to the edge that replaces it.
//! (not upstream) A face given an implicit offset surface (`S + d n` of a B-spline or an
//! extrusion, as a face move gives it) is mitred on it and then gets the offset's certified
//! net ([`OffsetExecutive::replace_implicit_offsets`]), as a shell's offset faces do, before
//! the final gate: the gate proves the volume's sign on the faces' NURBS forms.
//! (not upstream, #22804) Before the extended offset runs, a kept torus face beside a moved
//! face whose tube direction is closed (`360°`) yet whose boundary leaves a gap around the
//! tube gets its torus re-parameterised with its tube seam in the middle of that gap
//! (`clear_torus_gap_seams`), so extending the torus past its trimmed rims never crosses
//! the tube's periodic seam; a refused operation is tried again with the same done round the
//! torus's axis (an elbow's end face on that seam), and with a tube seam that lies along a
//! rim moved off it (`clear_torus_rim_seams`).
//! (not upstream, tangency-labs/solidcore#3478) A kept sphere
//! face whose pole is a vertex it shares with a moved face gets its sphere placed again
//! about the axis through the face's middle (`clear_sphere_poles`), so the moved face's
//! rim, which leaves the pole, does not change the kept face's loops round it.
//! (not upstream, #13721) A full turn of a cone or cylinder (a face that meets itself
//! across its seam) given a coaxial one of its semi-angle whose parameters do not carry
//! the face's seam (a cylinder's sweep parameter is its arc length, of period `2π r`)
//! takes its own surface offset onto the given one (`coaxial_cone_on_own_parameters`),
//! proved on it exactly: the face's copied UV loops keep their angles there, and its seam
//! lifts to one edge, where it was refused as a seam opened.

use crate::math::det;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_section::interval::Ivl;
use crate::error::offset::OffsetFailure;
use crate::error::topology::TopologyFailure;
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::attribute::ObjectKey;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::expansion as exact;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::mass::enclosure::VolumeSign;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW};
use crate::offset::offset_executive::p1::{EliminatedBand, OffsetExecutive, OffsetOperation};
use crate::offset::offset_executive::p2::{CrossedCrease, OffsetNotifications};
use crate::offset::offset_executive::reach::{
    edges_pass, lengthens_a_net, moved_edge_points, reach_uncertified,
};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::implicit::{self, AnalyticSupport};
use crate::surface::plane::Plane;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2;
use crate::topology::brep::p5;
use crate::topology::brep::p9;
use crate::topology::brep::validation::{self, FailureClass};
use crate::topology::edge::NotificationStores;
use crate::topology::face::p2 as face_ops;
use crate::topology::face::p4 as face4;
use crate::topology::{Brep, EdgeId, FaceId};

pub use crate::offset::offset_executive::p2::{local_operation_moved, local_operation_simple};

const OP: &str = "topology::brep::local_operation::local_operation";

/// A complete cylindrical or conical wall contracts by removing the closed radial sweep
/// between its old and new supports, `{ r_new(z) <= rho <= r_old(z) }` over the wall's
/// axial slab (both radii affine in height). The two end planes stay fixed. Unlike boundary-only
/// stitching, Boolean subtraction imprints the sweep on intervening cavity walls.
/// This is selected from the supports and exact UV boundary before construction;
/// an error never switches to another construction.
///
/// The static API owns its notification stores, so the Boolean carries the body's own
/// attributes, including the selected face's attributes on the sweep's inner wall.
/// The general caller-notified API continues to use its executive.
pub(crate) fn contract_complete_cone(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: &[Surface],
) -> Result<Option<()>> {
    use crate::surface::procedural_blend::BlendRef;
    let ([f], [new]) = (faces, surfaces) else {
        return Ok(None);
    };
    let old = face_ops::surface(b, *f)?
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::RadialFaceWithoutSurface))?;
    let (SurfaceKind::Cone(c), SurfaceKind::Cone(d)) = (old.kind(), new.kind()) else {
        return Ok(None);
    };
    let Some(BlendRef::Draft { draft, .. }) = new.procedural_blend() else {
        return Ok(None);
    };
    let Some(fu) = face_ops::outer_faceuse(b, *f)? else {
        return Ok(None);
    };
    let same =
        b.faceuse(fu)?.orientation == crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Same;
    if draft.outward() != same || AnalyticSupport::of(draft.source()) != AnalyticSupport::of(old) {
        return Ok(None);
    }
    // A use's orientation is relative to the net, whose normal may point inward.
    // The draft's exact polynomial sign proof establishes the physical radial side.
    let sense = crate::offset::draft::net_sense(
        c.rev.base(),
        c.rev.position.origin(),
        c.rev.position.x_axis(),
        c.rev.position.y_axis(),
    )?;
    if sense.is_none_or(|sign| (sign > 0.0) != same) {
        return Ok(None);
    }
    let sweep = exact::sub(
        &[c.rev.anal_uv_domain.max().x],
        &[c.rev.anal_uv_domain.min().x],
    );
    // A bare cylinder's analytic support is its definition. A drafted support keeps
    // its exact definition on the copied inner wall; neither surface is fitted here.
    if old.procedural_definition().is_some()
        || draft.source().procedural_definition().is_some()
        || c.inside_out()
        || c.rev.swap_uv()
        || d.inside_out()
        || d.rev.swap_uv()
        || !exact::is_zero(&exact::sub(&sweep, &[360.0]))
    {
        return Ok(None);
    }
    let domain = old.natural_uv_domain_if_built();
    if new.natural_uv_domain_if_built() != domain {
        return Ok(None);
    }
    let regions = bp1::regions(b, None)?;
    let material_regions = regions.iter().try_fold(0_usize, |n, &r| {
        Ok::<_, SolidError>(n.saturating_add(usize::from(b.region(r)?.is_void() == 0)))
    })?;
    // A cone (not a cylinder, which this has always taken) in a body with a closed cavity
    // (a shelled cone) is left to the local operation, whose result for it the Boolean here
    // does not yet reproduce (its enclosure check refuses a face between the cavity and the
    // material).
    let tol = b.tolerance();
    let Some(side) = complete_cylinder_boundary(k, b, *f, domain)? else {
        return Ok(None);
    };
    if !p2::is_manifold_solid(b)?
        || material_regions != 1
        || (regions.len() != 2 && c.semi_angle_deg() != 0.0)
    {
        return Ok(None);
    }
    let Some(slab) = coaxial_slab(c, d, tol)? else {
        return Ok(None);
    };
    if !slab.caps.iter().any(|&cap| cap) {
        return Ok(None);
    }
    // (#18252) a wall cut across by recesses (a notch through a rim) contracts the same way
    // only where every face of the recesses is proved inside the old support: the sweep then
    // takes from the body exactly what the drafted wall leaves out of it
    if !side.cuts.is_empty() && !recesses_inside(k, b, *f, c, &side, tol)? {
        return Ok(None);
    }
    draft.recertify(k, new)?;
    let axis = (c.rev.position, 0.5 * (c.bot_height() + c.top_height()));
    let old_rims = rims_by_end(b, *f, axis, &side.cuts)?;
    let old = old.copy(k)?;
    let new = new.copy(k)?;
    b.with_rollback_untouched(
        |b| {
            let mut input = InputStanding::of(b)?;
            let (tool, inner, _) = radial_sweep(k, &old, &new, &slab, b.tolerance(), None)?;
            let mut tool = (tool, inner);
            // The inner wall is the only drafted face, and must inherit its source's marks;
            // so is the wall's rim on a capped end the rim it replaces: the edge where the
            // wall meets that end plane, which the cap moves in to the drafted support.
            let mut pairs = vec![(EntityRef::Face(*f), EntityRef::Face(tool.1))];
            let new_rims = rims_by_end(&tool.0, tool.1, axis, &[])?;
            for ((cap, from), onto) in slab.caps.iter().zip(&old_rims).zip(&new_rims) {
                if !cap {
                    continue;
                }
                for &e in from {
                    for &to in onto {
                        pairs.push((EntityRef::Edge(e), EntityRef::Edge(to)));
                    }
                }
            }
            crate::offset::offset_executive::p2::copy_local_sweep_attributes(
                k,
                b,
                &pairs,
                &mut tool.0,
            )?;
            let mut result = crate::boolean::api_brep::boolean_difference(
                k,
                b.clone_standing_for_self()?,
                tool.0,
            )?;
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let moved = move_faces(k, b, &mut result);
            b.set_editing_enabled(editing);
            moved?;
            b.refresh_cached_topology();
            refuse_unsound(k, b, &mut input)
        },
        Result::is_ok,
    )?;
    Ok(Some(()))
}

/// An inward face offset of a complete conical wall with contained recesses removes its
/// closed radial sweep. Build that volume before remating: a recess wall can otherwise
/// continue below its floor, leaving no common interior for breakthrough detection.
/// Cylindrical blind recesses selected with the cone remove their sweeps at the same time.
/// All tools are chosen on the original topology; no failed construction is retried.
pub(crate) fn contract_offset_cone(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    distance: f64,
) -> Result<Option<()>> {
    use crate::surface::cone::Cone;
    k.check_cancelled(OP)?;
    if !(distance < -b.tolerance() && distance.is_finite() && p2::is_manifold_solid(b)?) {
        return Ok(None);
    }
    let mut wall = None;
    for &f in faces {
        let Some(s) = face_ops::surface(b, f)? else {
            return Ok(None);
        };
        if let SurfaceKind::Cone(c) = s.kind() {
            if !c.cylinder && wall.replace(f).is_some() {
                return Ok(None);
            }
        }
    }
    let Some(f) = wall else { return Ok(None) };
    let Some(old) = face_ops::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Cone(c) = old.kind() else {
        return Ok(None);
    };
    let domain = old.natural_uv_domain_if_built();
    if old.procedural_definition().is_some()
        || c.inside_out()
        || c.rev.swap_uv()
        || c.rev.anal_uv_domain.u_interval().length() != 360.0
        || c.bot_height() != 0.0
        || domain.min().y != 0.0
        || domain.max().y != c.top_height()
        || radial_boss(b, f, c)? != Some(true)
        || bp1::regions(b, None)?.len() != 2
    {
        return Ok(None);
    }
    let Some(side) = complete_cylinder_boundary(k, b, f, domain)? else {
        return Ok(None);
    };
    let tol = b.tolerance();
    if side.cuts.is_empty() {
        return Ok(None);
    }
    let Some(recess) = contained_recesses(k, b, f, c, &side, tol)? else {
        return Ok(None);
    };
    // Use the cone's own normal offset, evaluated on the fixed end planes. Rebuilding
    // its bounded support there keeps the sweep's caps on those planes, not on the
    // axially shifted ends of S + d n. The semi-angle stays the defining angle.
    let Some(offset) = c.create_offset_surface(k, distance, tol)? else {
        return Ok(None);
    };
    let shift =
        (c.rev.position.origin() - offset.rev.position.origin()).dot(c.rev.position.z_axis());
    let [bottom, top] = [0.0, c.top_height()].map(|h| offset.radius(h + shift));
    if [bottom, top].iter().any(|&r| !r.is_finite() || r <= tol) {
        return Ok(None);
    }
    let new = Surface::from(Cone::create_canonical_with_semi_angle(
        k,
        &c.rev.position,
        bottom,
        c.semi_angle_deg(),
        Some(c.top_height()),
        false,
        false,
    )?);
    let SurfaceKind::Cone(d) = new.kind() else {
        return Ok(None);
    };
    let Some(slab) = coaxial_slab(c, d, tol)? else {
        return Ok(None);
    };
    if slab.caps != [true, true] {
        return Ok(None);
    }
    // The faces a bore's ring can meet are the wall, its end planes and its recesses: what
    // stands outside the wall is not the bore's to cut.
    let mut others = bp1::faces(b, None)?;
    others.retain(|g| *g != f && !side.ends.contains(g) && !recess.contains(g));
    let mut bores = Vec::new();
    for &g in faces.iter().filter(|&&g| g != f) {
        k.check_cancelled(OP)?;
        let Some(mut bore) = blind_bore_sweep(k, b, g, f, c, &side.ends, faces, distance)? else {
            return Ok(None);
        };
        let reach = calculate_bounding_box(k, &mut bore.tool, BoundingBoxOptions::default())?;
        for &other in &others {
            let extent = crate::query::api_queries::face_bounding_box(k, b, other, false)?;
            if !extent.are_disjoint(&reach, tol) {
                return Ok(None);
            }
        }
        bores.push(bore);
    }
    let old = old.copy(k)?;
    let (mut tool, inner, _) = radial_sweep(k, &old, &new, &slab, tol, None)?;
    let axis = (c.rev.position, 0.5 * c.top_height());
    let mut pairs = vec![(EntityRef::Face(f), EntityRef::Face(inner))];
    for (from, onto) in
        rims_by_end(b, f, axis, &side.cuts)?
            .iter()
            .zip(rims_by_end(&tool, inner, axis, &[])?)
    {
        for &e in from {
            for &to in &onto {
                pairs.push((EntityRef::Edge(e), EntityRef::Edge(to)));
            }
        }
    }
    crate::offset::offset_executive::p2::copy_local_sweep_attributes(k, b, &pairs, &mut tool)?;
    let mut tools = vec![CylinderRing { tool, adds: false }];
    tools.extend(bores);
    apply_radial_sweeps(k, b, tools)?;
    Ok(Some(()))
}

/// The physical radial side, proved on the stored net as for a cylindrical ring.
fn radial_boss(b: &Brep, f: FaceId, c: &crate::surface::cone::Cone) -> Result<Option<bool>> {
    let Some(fu) = face_ops::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let same =
        b.faceuse(fu)?.orientation == crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Same;
    Ok(crate::offset::draft::net_sense(
        c.rev.base(),
        c.rev.position.origin(),
        c.rev.position.x_axis(),
        c.rev.position.y_axis(),
    )?
    .map(|sign| (sign > 0.0) == same))
}

/// A selected cylindrical recess whose only neighbours are the cone `wall`, its end planes
/// `ends`, other selected pieces of this cylinder, and one circular floor. The ring between
/// its old and new radii runs from the floor to the cone's end plane on the side the wall
/// leaves the floor to, whichever way the two axes point. The floor's own boundary is this
/// cylinder and, where the hole is already open there, the cone.
///
/// The two axes may stand off each other, and the floor off the cylinder's square section, by
/// the body's tolerance: a body made through its own placements carries their rounding.
#[allow(clippy::too_many_arguments)]
fn blind_bore_sweep(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    wall: FaceId,
    cone: &crate::surface::cone::Cone,
    ends: &[FaceId],
    selected: &[FaceId],
    distance: f64,
) -> Result<Option<CylinderRing>> {
    let tol = b.tolerance();
    let Some(old) = face_ops::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Cone(c) = old.kind() else {
        return Ok(None);
    };
    if !c.cylinder
        || old.procedural_definition().is_some()
        || c.inside_out()
        || c.rev.swap_uv()
        || radial_boss(b, f, c)? != Some(false)
    {
        return Ok(None);
    }
    let same_cylinder = |s: &Surface| AnalyticSupport::of(s) == AnalyticSupport::of(old);
    let mut floor = None;
    for e in face4::edges(b, f, None, false, None)? {
        for g in crate::topology::edge::faces(b, e, None)? {
            if g == f || g == wall || ends.contains(&g) {
                continue;
            }
            let Some(s) = face_ops::surface(b, g)? else {
                return Ok(None);
            };
            if selected.contains(&g) && same_cylinder(s) {
                continue;
            }
            let Some(AnalyticSupport::Plane { placement, .. }) = AnalyticSupport::of(s) else {
                return Ok(None);
            };
            if s.procedural_definition().is_some() || floor.is_some_and(|(had, _)| had != g) {
                return Ok(None);
            }
            floor = Some((g, placement));
        }
    }
    let Some((floor, plane)) = floor else {
        return Ok(None);
    };
    // One loop, made of the selected bore and the cone alone, rules out a second pocket or
    // an island in the floor.
    let Some(fu) = face_ops::outer_faceuse(b, floor)? else {
        return Ok(None);
    };
    if crate::topology::edgeuse::p1::faceuse_loopuses(b, fu, false, None)?.len() != 1 {
        return Ok(None);
    }
    for e in face4::edges(b, floor, None, false, None)? {
        for g in crate::topology::edge::faces(b, e, None)? {
            if g == floor || g == wall {
                continue;
            }
            let Some(s) = face_ops::surface(b, g)? else {
                return Ok(None);
            };
            if !selected.contains(&g) || !same_cylinder(s) {
                return Ok(None);
            }
        }
    }
    let Some(new) = old.create_offset_surface(k, -distance, tol)? else {
        return Ok(None);
    };
    let (at, axis) = (c.rev.position.origin(), c.rev.position.z_axis());
    let Some(depth) = square_plane_height(&plane, c, c.radius(0.0) - distance, tol) else {
        return Ok(None);
    };
    // The cone's two end planes at their heights on the bore's axis, and the one the bore's
    // wall runs to from its floor.
    let other = cone.rev.position;
    let first = (other.origin() - at).dot(axis);
    let caps = [first, first + cone.top_height() * other.z_axis().dot(axis)];
    let natural = [c.bot_height(), c.top_height()];
    let extent = caps
        .iter()
        .chain(&natural)
        .fold(0.0_f64, |m, h| m.max(h.abs()));
    let tilt = other.z_axis().cross(axis).length();
    if tilt.partial_cmp(&(tol / extent.max(1.0))) != Some(core::cmp::Ordering::Less) {
        return Ok(None);
    }
    let mut away = 0.0_f64;
    for v in crate::query::face::p2::face_vertices(b, f, false, None)? {
        let h = (crate::topology::vertex::point(b, v)? - at).dot(axis) - depth;
        if h.abs() > away.abs() {
            away = h;
        }
    }
    let [low, high] = [caps[0].min(caps[1]), caps[0].max(caps[1])];
    let range = if away > tol {
        [depth, high]
    } else if away < -tol {
        [low, depth]
    } else {
        return Ok(None);
    };
    // The ring's supports are drawn over the cylinder's own heights: an end that rounding
    // leaves outside them is that end.
    let range = range.map(|h| {
        natural
            .into_iter()
            .find(|n| (h - n).abs() <= tol)
            .unwrap_or(h)
    });
    if !(range[1] - range[0] > tol && range[0] >= natural[0] && range[1] <= natural[1]) {
        return Ok(None);
    }
    let slab = CoaxialSlab {
        heights: range,
        caps: [true, true],
    };
    let (mut tool, _, outer) = radial_sweep(k, &new, old, &slab, tol, Some(range))?;
    let mut pairs = vec![(EntityRef::Face(f), EntityRef::Face(outer))];
    for g in bp1::faces(&tool, None)? {
        if matches!(
            face_ops::surface(&tool, g)?.map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ) {
            pairs.push((EntityRef::Face(floor), EntityRef::Face(g)));
        }
    }
    crate::offset::offset_executive::p2::copy_local_sweep_attributes(k, b, &pairs, &mut tool)?;
    Ok(Some(CylinderRing { tool, adds: false }))
}

/// The height on the axis of the cylinder `c` at which the plane `p` crosses it, where every
/// point of that plane within `radius` of the axis is within `tol` of the section square to
/// the axis there; `None` for a plane tilted further, bounded in rounded interval arithmetic.
fn square_plane_height(
    p: &Axis2Placement,
    c: &crate::surface::cone::Cone,
    radius: f64,
    tol: f64,
) -> Option<f64> {
    let (at, axis) = (c.rev.position.origin(), c.rev.position.z_axis());
    let n = cross(vector(p.x_axis()), vector(p.y_axis()));
    let a = vector(axis);
    let along = dot(n, a);
    let slope = cross(n, a);
    let rise = Ivl::from(radius) * dot(slope, slope).sqrt() / along;
    if !(rise.is_finite() && rise.lo.abs().max(rise.hi.abs()) <= tol) {
        return None;
    }
    let normal = p.x_axis().cross(p.y_axis());
    let height = (p.origin() - at).dot(normal) / axis.dot(normal);
    height.is_finite().then_some(height)
}

/// (#27064) A complete cylinder wall `f` between two planes square to its axis, moved
/// `distance` along its outward normal (negative: into the body), by one Boolean with the ring
/// between its old and new radii over the wall's height: added where the move adds material
/// (`distance` > 0), taken away where it removes it. As [`contract_complete_cone`] does for a
/// draft, the wall's attributes go to the ring's wall at the new radius, which becomes the face.
///
/// Moving such a wall changes no connection of the body (Zou and Feng, "Push-pull direct
/// modeling of solid CAD models", 2019): its two rims stay circles on the same planes, and the
/// wall crosses no other face, its loop being its two rims and its seam alone. So the result is
/// the old body with the ring added or removed, which the Boolean builds exactly (it imprints the
/// ring on any face it meets), without the general move's intersections of the whole body.
///
/// `None` where `f` is not such a wall, or the offset support is not where the move puts it: the
/// caller moves the face the general way. The body is as it was then, and on an error.
///
/// # Errors
///
/// Those of building the ring and of the Boolean (the body rolled back).
pub fn offset_complete_cylinder(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    distance: f64,
) -> Result<Option<()>> {
    let Some(ring) = complete_cylinder_ring(k, b, f, distance)? else {
        return Ok(None);
    };
    apply_cylinder_rings(k, b, vec![ring]).map(Some)
}

/// (not upstream) Several complete cylinder walls `faces`, each as
/// [`offset_complete_cylinder`] takes one, moved `distance` together: each wall's ring is
/// built from the body as it is, then all are added or all taken away. Where two rings
/// overlap (two holes grown until they meet) the Booleans merge them, as moving the walls
/// at once merges what they cross; the general move leaves crossing walls uncut
/// (`OffsetFacesRefusal`: its results are not merged). Material taken away or added is the
/// union of the rings either way, so their order does not matter.
///
/// `None` unless every face is such a wall, every move adds (or every move removes), and two of
/// the rings reach each other (by their boxes); the caller moves the faces the general way. The body is as it was then, and on an error.
///
/// # Errors
///
/// Those of building the rings and of the Booleans (the body rolled back).
pub fn offset_complete_cylinders(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    distance: f64,
) -> Result<Option<()>> {
    let mut rings = Vec::new();
    for &f in faces {
        let Some(ring) = complete_cylinder_ring(k, b, f, distance)? else {
            return Ok(None);
        };
        rings.push(ring);
    }
    let Some(first) = rings.first() else {
        return Ok(None);
    };
    let adds = first.adds;
    if rings.iter().any(|r| r.adds != adds) {
        return Ok(None);
    }
    // Only where two rings reach each other: walls whose rings stay apart are moved the
    // general way, as before, which crosses nothing it has to merge.
    let mut boxes = Vec::new();
    for ring in &mut rings {
        boxes.push(calculate_bounding_box(
            k,
            &mut ring.tool,
            BoundingBoxOptions::default(),
        )?);
    }
    let tol = b.tolerance();
    let meet = boxes.iter().enumerate().any(|(i, one)| {
        boxes
            .iter()
            .skip(i + 1)
            .any(|other| one.min_distance(other) <= tol)
    });
    if !meet {
        return Ok(None);
    }
    apply_cylinder_rings(k, b, rings).map(Some)
}

/// (not upstream) A cylinder wall that holes along it cut into arcs, found by
/// [`cut_cylinder_wall`]: what moving all its arcs together needs.
#[derive(Debug, Clone)]
pub struct CutCylinderWall {
    /// The arcs' faces.
    faces: Vec<FaceId>,
    /// The wall's axis, its origin at the wall's lower end.
    frame: Axis2Placement,
    height: f64,
    /// The radius before the move and after it.
    radii: [f64; 2],
    /// Whether the move adds material.
    adds: bool,
    /// The holes that cut the wall: a point on each one's axis at the wall's lower end, and its
    /// radius.
    holes: Vec<(Point3, f64)>,
}

/// (not upstream) The cylinder wall whose arcs `faces` are, between two planes square to its
/// axis, cut along its whole height by round holes parallel to it (screw holes on a bore's
/// rim), to be moved `distance` along its outward normal by [`CutCylinderWall::offset`].
///
/// While the moved wall still crosses the holes, the general move trims them to it. Moved past
/// them it meets them nowhere, so the edges between them vanish, and the general move, which
/// keeps every edge, is refused. The result is still plain: the ring between the two radii is
/// taken away, or it is added less the holes, which go on through what is added.
///
/// The body is only read: the general move that is tried first starts from it as it was.
///
/// The wall's seam, where no hole takes it, splits an arc into two faces: `faces` that share an
/// edge along the axis are one arc, and the holes stand at that arc's two ends.
///
/// `None` for anything else: an arc of the wall, or a part of one, that is not among `faces`, an
/// arc that ends on anything but such a hole, or a moved wall that touches a hole within the
/// body's tolerance.
///
/// # Errors
///
/// Those of the topology walk and the evaluations.
pub fn cut_cylinder_wall(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    distance: f64,
) -> Result<Option<CutCylinderWall>> {
    let tol = b.tolerance();
    let Some(&first) = faces.first() else {
        return Ok(None);
    };
    if !(distance.is_finite() && distance.abs() > tol && p2::is_manifold_solid(b)?) {
        return Ok(None);
    }
    let Some((frame, old, boss)) = cylinder_wall(k, b, first)? else {
        return Ok(None);
    };
    let (origin, axis) = (frame.origin(), frame.z_axis());
    let new = if boss { old + distance } else { old - distance };
    if new.is_nan() || new <= tol {
        return Ok(None);
    }
    let height_of = |p: Point3| (p - origin).dot(axis);
    let across = |p: Point3| {
        let d = p - origin;
        d - axis * d.dot(axis)
    };
    // the wall's two ends, the points on it its arcs end at (each with its face's place in
    // `faces`), the holes there, and the faces that go on into each other
    let mut ends: Option<[f64; 2]> = None;
    let mut cuts: Vec<(Vec3, usize)> = Vec::new();
    let mut joined: Vec<(usize, usize)> = Vec::new();
    let mut holes: Vec<(Point3, f64)> = Vec::new();
    for (i, &f) in faces.iter().enumerate() {
        let Some((at, radius, side)) = cylinder_wall(k, b, f)? else {
            return Ok(None);
        };
        if side != boss
            || (radius - old).abs() > tol
            || at.z_axis().cross(axis).length() > EFF_ZERO_SQRT
            || across(at.origin()).length() > tol
        {
            return Ok(None);
        }
        let mut heights: Vec<f64> = Vec::new();
        let mut sides: Vec<[f64; 2]> = Vec::new();
        for e in face4::edges(b, f, None, false, None)? {
            let (Some(s), Some(t)) = crate::topology::edge::start_end_vertices(b, e)? else {
                return Ok(None);
            };
            let (p, q) = (
                crate::topology::vertex::point(b, s)?,
                crate::topology::vertex::point(b, t)?,
            );
            let beside: Vec<FaceId> = crate::topology::edge::faces(b, e, None)?
                .into_iter()
                .filter(|&g| g != f)
                .collect();
            let g = match beside.as_slice() {
                [g] => g,
                // the arc's own seam
                [] => continue,
                _ => return Ok(None),
            };
            let (from, to) = (height_of(p), height_of(q));
            if let Some(j) = faces.iter().position(|had| had == g) {
                // the arc goes on in another of `faces`
                if (across(p) - across(q)).length() > tol {
                    return Ok(None);
                }
                sides.push([from.min(to), from.max(to)]);
                joined.push((i, j));
            } else if let Some((hole, r, false)) = cylinder_wall(k, b, *g)? {
                let on_axis = hole.origin() - axis * height_of(hole.origin());
                // the wall itself, going on in a face that is not among `faces`
                let same_wall = across(on_axis).length() <= tol && (r - old).abs() <= tol;
                if same_wall
                    || hole.z_axis().cross(axis).length() > EFF_ZERO_SQRT
                    || (across(p) - across(q)).length() > tol
                {
                    return Ok(None);
                }
                sides.push([from.min(to), from.max(to)]);
                cuts.push((across(p), i));
                if !holes
                    .iter()
                    .any(|(c, had)| (*c - on_axis).length() <= tol && (had - r).abs() <= tol)
                {
                    holes.push((on_axis, r));
                }
            } else {
                let Some(AnalyticSupport::Plane { placement, .. }) =
                    face_ops::surface(b, *g)?.and_then(AnalyticSupport::of)
                else {
                    return Ok(None);
                };
                let square = placement.z_axis().cross(axis).length() <= EFF_ZERO_SQRT;
                if !square || (from - to).abs() > tol {
                    return Ok(None);
                }
                heights.push(from);
            }
        }
        // every rim at one of the two ends, and two sides, each a hole or the next face, from end
        // to end
        let low = heights.iter().copied().fold(f64::INFINITY, f64::min);
        let high = heights.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let [lo, hi] = *ends.get_or_insert([low, high]);
        let is = |h: f64, end: f64| (h - end).abs() <= tol;
        let same_ends = hi - lo > tol && is(low, lo) && is(high, hi);
        let rims_there = heights.iter().all(|&h| is(h, lo) || is(h, hi));
        let two_sides = sides.len() == 2 && sides.iter().all(|&[s, t]| is(s, lo) && is(t, hi));
        if !(same_ends && rims_there && two_sides) {
            return Ok(None);
        }
    }
    let Some([lo, hi]) = ends else {
        return Ok(None);
    };
    // each face's arc, named by the first of its faces
    let mut arc_of: Vec<usize> = (0..faces.len()).collect();
    for &(i, j) in &joined {
        let (Some(&one), Some(&other)) = (arc_of.get(i), arc_of.get(j)) else {
            return Ok(None);
        };
        for a in &mut arc_of {
            if *a == one.max(other) {
                *a = one.min(other);
            }
        }
    }
    let whole = arc_of.iter().enumerate().filter(|&(i, &a)| i == a).count();
    // Round the wall from cut to cut: each stretch lies in one hole, from where its circle enters
    // the wall's to where it leaves it, or it is one arc of `faces`, from its one end to its
    // other. So no other arc of the wall is left standing where it was.
    let (x, y) = (frame.x_axis(), frame.y_axis());
    let mut turns: Vec<(f64, usize)> = cuts
        .iter()
        .filter_map(|&(c, i)| Some((det::atan2(c.dot(y), c.dot(x)), *arc_of.get(i)?)))
        .collect();
    turns.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut next = turns.iter().copied().skip(1).collect::<Vec<_>>();
    next.extend(
        turns
            .first()
            .map(|&(turn, arc)| (turn + core::f64::consts::TAU, arc)),
    );
    let mut arcs = 0_usize;
    for (&(from, one), &(to, other)) in turns.iter().zip(&next) {
        let one_hole = holes.iter().any(|(c, r)| {
            let off = |turn: f64| {
                let (sin, cos) = det::sin_cos(turn);
                ((x * cos + y * sin) * old - across(*c)).length() - r
            };
            off(from).abs() <= tol && off(to).abs() <= tol && off(0.5 * (from + to)) < -tol
        });
        if one_hole {
            continue;
        }
        if one != other {
            return Ok(None);
        }
        arcs += 1;
    }
    // a moved wall that only touches a hole would leave a hair between them
    let touches = holes.iter().any(|(c, r)| {
        let apart = across(*c).length();
        (apart + r - new).abs() <= tol || ((apart - r).abs() - new).abs() <= tol
    });
    if arcs != whole || touches {
        return Ok(None);
    }
    let base = origin + axis * lo;
    Ok(Some(CutCylinderWall {
        faces: faces.to_vec(),
        frame: Axis2Placement::from_stored(base, x, y),
        height: hi - lo,
        radii: [old, new],
        adds: distance > 0.0,
        holes: holes.iter().map(|&(c, r)| (c + axis * lo, r)).collect(),
    }))
}

impl CutCylinderWall {
    /// Moves the wall in `b`, the body it was found in: the ring between the two radii added,
    /// less the holes, or taken away, by [`offset_complete_cylinder`]'s Boolean and checks. The
    /// first arc's attributes go to the wall at the new radius.
    ///
    /// # Errors
    ///
    /// Those of building the ring and of the Booleans (the body rolled back).
    pub fn offset(&self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        use crate::boolean::api_brep::boolean_difference;
        use crate::geom::tol::USE_DEFAULT;
        use crate::primitive::primitive_creation::p1::PrimitiveCreation;
        use crate::topology::brep::p3::new_brep;
        let (x, y, axis) = (
            self.frame.x_axis(),
            self.frame.y_axis(),
            self.frame.z_axis(),
        );
        // what is cut from the ring runs past both its ends
        let past = self.height;
        // at the body's own tolerance, as the ring of a whole wall is ([`radial_sweep`])
        let tol = b.tolerance();
        let round = |k: &mut Kernel, frame: &Axis2Placement, radius: f64, height: f64| {
            let mut made = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
            made.set_tolerance(tol);
            PrimitiveCreation::new(made.infinite_region(), 0, true)
                .create_cylinder(k, &mut made, height, radius, frame)?;
            made.refresh_cached_topology();
            Ok::<Brep, SolidError>(made)
        };
        let through = |k: &mut Kernel, at: Point3, radius: f64| {
            let frame = Axis2Placement::from_stored(at - axis * past, x, y);
            round(k, &frame, radius, self.height + 2.0 * past)
        };
        let [old, new] = self.radii;
        let outer = round(k, &self.frame, old.max(new), self.height)?;
        let inner = through(k, self.frame.origin(), old.min(new))?;
        let mut tool = boolean_difference(k, outer, inner)?;
        if self.adds {
            for &(at, radius) in &self.holes {
                let hole = through(k, at, radius)?;
                tool = boolean_difference(k, tool, hole)?;
            }
        }
        let mut pairs = Vec::new();
        if let Some(&from) = self.faces.first() {
            for f in tool.face_list().to_vec() {
                let Some((at, r)) = face_ops::surface(&tool, f)?.and_then(cylinder_axis) else {
                    continue;
                };
                let away = at.origin() - self.frame.origin();
                let off = (away - axis * away.dot(axis)).length();
                if off <= tol && (r - new).abs() <= tol {
                    pairs.push((EntityRef::Face(from), EntityRef::Face(f)));
                }
            }
        }
        crate::offset::offset_executive::p2::copy_local_sweep_attributes(k, b, &pairs, &mut tool)?;
        let ring = CylinderRing {
            tool,
            adds: self.adds,
        };
        apply_cylinder_rings(k, b, vec![ring])
    }
}

/// The axis and the radius of face `f`'s cylinder, and whether its material is inside it (a
/// boss) or round it (a hole); `None` for a face on anything else.
///
/// # Errors
///
/// Those of the evaluations.
fn cylinder_wall(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Axis2Placement, f64, bool)>> {
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    let Some(surface) = face_ops::surface(b, f)? else {
        return Ok(None);
    };
    let Some(support) = cylinder_axis(surface) else {
        return Ok(None);
    };
    let Some(fu) = face_ops::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let same = b.faceuse(fu)?.orientation == OrientType::Same;
    let middle = surface.natural_uv_domain_with_nurb(k)?.evaluate(0.5, 0.5);
    Ok(away_from_axis(k, surface, &support, middle)?
        .map(|away| (support.0, support.1, away == same)))
}

/// A complete cylinder wall's ring ([`complete_cylinder_ring`]): the solid between the
/// wall's old and new radii over its height, the wall's and its rims' attributes on the
/// ring's wall at the new radius and its rims, and whether the move adds it to the body
/// (else it is taken away).
struct CylinderRing {
    tool: Brep,
    adds: bool,
}

/// The ring of [`offset_complete_cylinder`] for wall `f` moved `distance`, built from `b`
/// without changing it; `None` where `f` is not such a wall.
///
/// # Errors
///
/// Those of the sweep that builds the ring and of carrying the attributes.
fn complete_cylinder_ring(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    distance: f64,
) -> Result<Option<CylinderRing>> {
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    if !(distance.is_finite() && distance != 0.0) {
        return Ok(None);
    }
    let Some(stored) = face_ops::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Cone(own) = stored.kind() else {
        return Ok(None);
    };
    // Rounding or chamfering any edge of a body stores its cylinders with u and v swapped. The
    // wall is the same; the ring is built from a copy with u round the axis.
    let unswapped;
    let old = if own.rev.swap_uv() {
        let mut copy = stored.copy(k)?;
        copy.swap_uv(k)?;
        unswapped = copy;
        &unswapped
    } else {
        stored
    };
    let SurfaceKind::Cone(c) = old.kind() else {
        return Ok(None);
    };
    let sweep = exact::sub(
        &[c.rev.anal_uv_domain.max().x],
        &[c.rev.anal_uv_domain.min().x],
    );
    if !c.cylinder
        || old.procedural_definition().is_some()
        || c.inside_out()
        || c.rev.swap_uv()
        || !exact::is_zero(&exact::sub(&sweep, &[360.0]))
    {
        return Ok(None);
    }
    let Some(fu) = face_ops::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    // The side the material is on: the face's outward normal points away from the axis on a
    // boss, to it in a hole (the net's proved sense, as `contract_complete_cone` reads it; the
    // face's own net, which its orientation is relative to).
    let same = b.faceuse(fu)?.orientation == OrientType::Same;
    let Some(sense) = crate::offset::draft::net_sense(
        own.rev.base(),
        own.rev.position.origin(),
        own.rev.position.x_axis(),
        own.rev.position.y_axis(),
    )?
    else {
        return Ok(None);
    };
    let boss = (sense > 0.0) == same;
    let Some([lo, hi]) = wall_heights(k, b, f, own)? else {
        return Ok(None);
    };
    if !p2::is_manifold_solid(b)? {
        return Ok(None);
    }
    let tol = b.tolerance();
    let r_old = c.radius(lo);
    let r_new = if boss {
        r_old + distance
    } else {
        r_old - distance
    };
    if r_new.partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    // a move within the tolerance leaves no ring between the radii to build
    if (r_new - r_old).abs() <= tol {
        return Ok(None);
    }
    // The ring lies between the smaller radius (inner) and the larger (outer).
    let grows = r_new > r_old;
    // The offset support at the radius the move gives. The cylinder is not inside out, so its
    // own normal points away from the axis and its offset by the radius's signed change is the
    // new wall: chosen before anything is built, not matched within the tolerance, which a move
    // smaller than twice the tolerance would let the opposite side pass. The support must then
    // lie at the new radius, on the side of the old one the move goes to.
    let signed = if grows {
        distance.abs()
    } else {
        -distance.abs()
    };
    let Some(new) = old.create_offset_surface(k, signed, tol)? else {
        return Ok(None);
    };
    let SurfaceKind::Cone(d) = new.kind() else {
        return Ok(None);
    };
    let at = d.radius(lo);
    if !d.cylinder || (at - r_new).abs() > tol || (at > r_old) != grows {
        return Ok(None);
    }
    let (outer_c, inner_c) = if grows { (d, c) } else { (c, d) };
    let Some(mut slab) = coaxial_slab(outer_c, inner_c, tol)? else {
        return Ok(None);
    };
    // The wall's heights on the outer support's axis, and on the inner's through the slab's shift.
    let on_outer = (c.rev.position.origin() - outer_c.rev.position.origin())
        .dot(outer_c.rev.position.z_axis());
    let range = [lo + on_outer, hi + on_outer];
    let shift = slab.heights[0] - outer_c.bot_height();
    slab.heights = [range[0] + shift, range[1] + shift];
    slab.caps = [true, true];
    let old_rims = rims_by_end(b, f, (c.rev.position, 0.5 * (lo + hi)), &[])?;
    // One rim edge at each end, so each old rim's marks go to the one new rim that replaces it.
    // A rim split into arcs (a coplanar face across the hole's mouth) moves the general way,
    // which keeps each arc's marks on its own new arc.
    if old_rims.iter().any(|rim| rim.len() != 1) {
        return Ok(None);
    }
    let axis = (outer_c.rev.position, 0.5 * (range[0] + range[1]));
    let (outer_s, inner_s) = if grows {
        (new.copy(k)?, old.copy(k)?)
    } else {
        (old.copy(k)?, new.copy(k)?)
    };
    let adds = distance > 0.0;
    let (mut tool, inner, outer) =
        radial_sweep(k, &outer_s, &inner_s, &slab, b.tolerance(), Some(range))?;
    // the wall at the new radius: the ring's outer wall where the wall grows
    let wall = if grows { outer } else { inner };
    let mut pairs = vec![(EntityRef::Face(f), EntityRef::Face(wall))];
    let new_rims = rims_by_end(&tool, wall, axis, &[])?;
    for (from, onto) in old_rims.iter().zip(&new_rims) {
        let ([e], [to]) = (from.as_slice(), onto.as_slice()) else {
            // the swept wall's rims are its two whole end circles
            return Err(SolidError::topology(
                OP,
                TopologyFailure::RadialRimWithoutEdge,
            ));
        };
        pairs.push((EntityRef::Edge(*e), EntityRef::Edge(*to)));
    }
    crate::offset::offset_executive::p2::copy_local_sweep_attributes(k, b, &pairs, &mut tool)?;
    Ok(Some(CylinderRing { tool, adds }))
}

/// `rings` (all adding or all taking away) added to or taken from `b` by one Boolean each,
/// in turn, and the result put in `b`'s place, as [`offset_complete_cylinder`] does with
/// one; `b` rolled back on an error, or where the result fails the body's own check.
///
/// # Errors
///
/// Those of the Booleans and of the result's check.
fn apply_cylinder_rings(k: &mut Kernel, b: &mut Brep, rings: Vec<CylinderRing>) -> Result<()> {
    let count = rings.len();
    apply_radial_sweeps(k, b, rings)?;
    for _ in 0..count {
        k.work_counters.add_cylinder_ring();
    }
    Ok(())
}

fn apply_radial_sweeps(k: &mut Kernel, b: &mut Brep, rings: Vec<CylinderRing>) -> Result<()> {
    b.with_rollback_untouched(
        |b| {
            let mut input = InputStanding::of(b)?;
            let mut result = b.clone_standing_for_self()?;
            for ring in rings {
                k.check_cancelled(OP)?;
                result = if ring.adds {
                    crate::boolean::api_brep::boolean_union(k, result, ring.tool)?
                } else {
                    crate::boolean::api_brep::boolean_difference(k, result, ring.tool)?
                };
            }
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let moved = move_faces(k, b, &mut result);
            b.set_editing_enabled(editing);
            moved?;
            b.refresh_cached_topology();
            refuse_unsound(k, b, &mut input)
        },
        Result::is_ok,
    )?;
    Ok(())
}

/// The heights `[low, high]` on its cylinder `c`'s axis between which `f` is the whole of `c`
/// round: its one loop its seam (two straight trims across the whole turn, at the two ends of
/// its UV box) and two rims at constant heights, each against plane faces square to the axis
/// through it ([`fixed_rim_plane`]). `None` for any other wall, or where the face's natural
/// heights are not the cylinder's own.
fn wall_heights(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    c: &crate::surface::cone::Cone,
) -> Result<Option<[f64; 2]>> {
    use crate::topology::edgeuse::p1 as eu;
    let Some(fu) = face_ops::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    if eu::faceuse_loopuses(b, fu, false, None)?.len() != 1 {
        return Ok(None);
    }
    let Some(surface) = face_ops::surface(b, f)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_if_built();
    // the natural v (u where the two are swapped) is the height on the axis, as the cylinder's
    // own heights bound it
    let swapped = c.rev.swap_uv();
    if coordinate(domain.min(), swapped) != c.bot_height()
        || coordinate(domain.max(), swapped) != c.top_height()
    {
        return Ok(None);
    }
    let round = [domain.min(), domain.max()].map(|p| coordinate(p, !swapped));
    let mut rims: Vec<(f64, EdgeId)> = Vec::new();
    let mut seams = [false, false];
    for u in eu::faceuse_edgeuses(b, fu, false, None)? {
        let Some(edge) = eu::edge(b, u)? else {
            return Ok(None);
        };
        let Some(curve) = eu::uv_trim_curve(b, u)?.0 else {
            return Ok(None);
        };
        let Some(line) = uv_line(k, curve)? else {
            return Ok(None);
        };
        // at one height the whole way (a rim), or at one angle (the seam)
        let stays = |in_u: bool| {
            let at = coordinate(line.ends[0], in_u);
            let level = line.points.iter().chain(&line.ends);
            level
                .copied()
                .all(|p| coordinate(p, in_u) == at)
                .then_some(at)
        };
        let angle = stays(!swapped);
        if let Some(height) = stays(swapped) {
            rims.push((height, edge));
        } else if angle == Some(round[0]) {
            seams[0] = true;
        } else if angle == Some(round[1]) {
            seams[1] = true;
        } else {
            return Ok(None);
        }
    }
    let mut heights: Vec<f64> = rims.iter().map(|&(h, _)| h).collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup();
    let [low, high] = heights.as_slice() else {
        return Ok(None);
    };
    if !(seams == [true, true] && low < high) {
        return Ok(None);
    }
    let frame = c.rev.position;
    for &(h, edge) in &rims {
        let centre = frame.origin() + h * frame.z_axis();
        for g in crate::topology::edge::faces(b, edge, None)? {
            if g == f {
                continue;
            }
            let Some(s) = face_ops::surface(b, g)? else {
                return Ok(None);
            };
            if s.procedural_definition().is_some() {
                return Ok(None);
            }
            let Some(AnalyticSupport::Plane { placement, .. }) = AnalyticSupport::of(s) else {
                return Ok(None);
            };
            if !fixed_rim_plane(&placement, c, centre) {
                return Ok(None);
            }
        }
    }
    Ok(Some([*low, *high]))
}

/// The rims of `face`, a complete wall on a cone's slab (its boundary the two end circles and
/// its seam, [`complete_cylinder_boundary`]), at its bottom and its top: the edges of the face
/// that meet another face, each on the end its start vertex lies on, below or above the
/// slab's middle height on the cone's axis (`axis`: the cone's frame and that height; the
/// ends are the slab's, far apart beside the body's tolerance).
fn rims_by_end(
    b: &Brep,
    face: FaceId,
    (frame, middle): (Axis2Placement, f64),
    cuts: &[EdgeId],
) -> Result<[Vec<EdgeId>; 2]> {
    let mut rims: [Vec<EdgeId>; 2] = [Vec::new(), Vec::new()];
    for e in face4::edges(b, face, None, false, None)? {
        // (#18252) a cut across the wall is no rim
        if cuts.contains(&e) {
            continue;
        }
        let beside = crate::topology::edge::faces(b, e, None)?;
        if !beside.iter().any(|&g| g != face) {
            continue;
        }
        let (Some(v), _) = crate::topology::edge::start_end_vertices(b, e)? else {
            continue;
        };
        let at = (crate::topology::vertex::point(b, v)? - frame.origin()).dot(frame.z_axis());
        let end = usize::from(at > middle);
        if let Some(rim) = rims.get_mut(end) {
            if !rim.contains(&e) {
                rim.push(e);
            }
        }
    }
    Ok(rims)
}

/// The slab a drafted support `new` sweeps over with the face's support `old`: the old
/// face's end planes (its stored heights on its own axis), each plane's height on the new
/// support's axis, and whether the two supports' circles there differ (an annular cap) or
/// meet (the hinge).
#[derive(Debug, Clone, Copy)]
pub(crate) struct CoaxialSlab {
    /// The heights, on the new support's axis, of the old support's end planes at its
    /// bottom and top heights.
    pub(crate) heights: [f64; 2],
    /// Whether the end is closed by an annular cap (the new radius below the old by more
    /// than the tolerance) rather than at the hinge.
    pub(crate) caps: [bool; 2],
}

/// [`CoaxialSlab`] of the face's support `old` and the drafted support `new`, or `None`
/// where `new` is not the same axis and slab within the body's tolerance `tol`, or does
/// not lie inside `old` across the slab.
///
/// A draft keeps its source's axis and moves each control point of its net radially at its
/// own height ([`crate::offset::draft`]), and puts its frame's origin on the hinge circle's
/// centre; a support recognised again after an earlier operation can carry its frame on
/// the other end of its axis, its origin and axes off by rounding, and its stored axial
/// interval recovered from its evaluated corners. So the frames are compared as an axis, to
/// the body's tolerance over the slab's extent, not bit for bit: the new axis's offset from
/// the old one plus its tilt times the extent, and the twist of the x axes (the seams)
/// times the largest radius, are each at most `tol`; the new net's first and last rows of
/// control points lie within `tol` of the old ones' planes, as heights on the old axis.
/// The radii are affine in height, so their signs and the sign of the contraction at both
/// ends hold across the slab: both radii above `tol` at both ends, the new one nowhere
/// past the old by more than `tol`, and an end closed by a cap where it is below by more.
fn coaxial_slab(
    old: &crate::surface::cone::Cone,
    new: &crate::surface::cone::Cone,
    tol: f64,
) -> Result<Option<CoaxialSlab>> {
    use crate::nurbs::b_spline_curve::ControlPointForm;
    let (po, pn) = (old.rev.position, new.rev.position);
    let (zo, zn) = (po.z_axis(), pn.z_axis());
    let (xo, xn) = (po.x_axis(), pn.x_axis());
    if tol.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater)
        || zo.dot(zn) <= 0.0
        || xo.dot(xn) <= 0.0
    {
        return Ok(None);
    }
    let shift = (po.origin() - pn.origin()).dot(zn);
    let old_heights = [old.bot_height(), old.top_height()];
    let heights = old_heights.map(|h| h + shift);
    let was = old_heights.map(|h| old.radius(h));
    let now = [new.radius(heights[0]), new.radius(heights[1])];
    let extent = old_heights
        .iter()
        .chain(&heights)
        .fold(0.0_f64, |m, h| m.max(h.abs()));
    let reach = was.iter().chain(&now).fold(0.0_f64, |m, r| m.max(r.abs()));
    let away = pn.origin() - po.origin();
    let off = (away - zo * away.dot(zo)).length();
    let tilt = zo.cross(zn).length();
    let twist = xo.cross(xn).length();
    if !(off + tilt * extent <= tol && twist * reach <= tol) {
        return Ok(None);
    }
    let mut caps = [false; 2];
    for ((cap, w), n) in caps.iter_mut().zip(was).zip(now) {
        let gap = n - w;
        if !(w > tol && n > tol && gap <= tol) {
            return Ok(None);
        }
        *cap = gap < -tol;
    }
    // the drafted net's end rows on the old end planes
    let (a, z) = (old.rev.base(), new.rev.base());
    let nu = a.number_control_points(SurfParamType::U);
    let nv = a.number_control_points(SurfParamType::V);
    let Some(last) = nv.checked_sub(1) else {
        return Ok(None);
    };
    if z.number_control_points(SurfParamType::U) != nu
        || z.number_control_points(SurfParamType::V) != nv
    {
        return Ok(None);
    }
    for j in [0, last] {
        for i in 0..nu {
            let (p, _) = a.control_point(ControlPointForm::EuclideanRational, i, j)?;
            let (q, _) = z.control_point(ControlPointForm::EuclideanRational, i, j)?;
            let along = (q - p).dot(zo).abs();
            if along.partial_cmp(&tol) == Some(core::cmp::Ordering::Greater) || along.is_nan() {
                return Ok(None);
            }
        }
    }
    Ok(Some(CoaxialSlab { heights, caps }))
}

/// The four exact box sides, and bare planar faces across both circular rims.
///
/// The exact UV box proves each rim is the cylinder's own iso circle at its stored
/// end height, which is where the tool's caps lie. A rim may come in pieces end to end
/// (other faces meeting it at vertices along it); each piece lies on the rim's iso line,
/// so the face across it shares an arc of that circle and a bare plane there holds the
/// circle: an end plane of the slab within the body's own validity, whichever side it
/// faces. It stays the result's support, trimmed by the cone. Its fitted frame is
/// not compared with the cylinder: the body's construction rounds it, and the
/// removal volume is defined by the cylinder alone.
fn complete_cylinder_boundary(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    domain: crate::geom::extent2d::Extent2d,
) -> Result<Option<SideBoundary>> {
    use crate::topology::edgeuse::p1 as eu;
    let Some(fu) = face_ops::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    if eu::faceuse_loopuses(b, fu, false, None)?.len() != 1 {
        return Ok(None);
    }
    let uses = eu::faceuse_edgeuses(b, fu, false, None)?;
    if uses.len() < 4 {
        return Ok(None);
    }
    let mut found = SideBoundary::default();
    let mut sides = BTreeSet::new();
    // (#19699) a rim may be split into pieces where other faces meet it (a pad on the end
    // face whose corner pokes past the rim): each piece's span along its rim
    let mut pieces: [Vec<(f64, f64)>; 2] = [Vec::new(), Vec::new()];
    for u in uses {
        let edge = eu::edge(b, u)?
            .ok_or_else(|| SolidError::topology(OP, TopologyFailure::RadialRimWithoutEdge))?;
        let Some(curve) = eu::uv_trim_curve(b, u)?.0 else {
            return Ok(None);
        };
        // Positive-weight control hulls prove the entire trim lies on a box side; a trim
        // that is not a straight UV line is a cut across the wall (#18252)
        let Some(line) = uv_line(k, curve)? else {
            found.cuts.push(edge);
            continue;
        };
        let mut side: Option<(usize, (f64, f64))> = None;
        for (i, in_u, value, low, high) in [
            (0, true, domain.min().x, domain.min().y, domain.max().y),
            (1, true, domain.max().x, domain.min().y, domain.max().y),
            (2, false, domain.min().y, domain.min().x, domain.max().x),
            (3, false, domain.max().y, domain.min().x, domain.max().x),
        ] {
            let [a, z] = line.ends;
            let span = (
                coordinate(a, !in_u).min(coordinate(z, !in_u)),
                coordinate(a, !in_u).max(coordinate(z, !in_u)),
            );
            // a seam use runs the whole side; a rim use some of it
            if line.points.iter().all(|&p| {
                coordinate(p, in_u) == value
                    && coordinate(p, !in_u) >= low
                    && coordinate(p, !in_u) <= high
            }) && (i >= 2 || span == (low, high))
            {
                side = Some((i, span));
            }
        }
        // (#18252) a straight trim off the box's sides (or along only part of a seam) is a
        // cut across the wall too
        let Some((side, span)) = side else {
            found.cuts.push(edge);
            continue;
        };
        if let Some(rim) = side.checked_sub(2).and_then(|r| pieces.get_mut(r)) {
            rim.push(span);
        } else if !sides.insert(side) {
            return Ok(None);
        }
        if side >= 2 {
            for neighbor in crate::topology::edge::faces(b, edge, None)? {
                if neighbor == f {
                    continue;
                }
                let Some(s) = face_ops::surface(b, neighbor)? else {
                    return Ok(None);
                };
                if s.procedural_definition().is_some()
                    || !matches!(AnalyticSupport::of(s), Some(AnalyticSupport::Plane { .. }))
                {
                    return Ok(None);
                }
                if !found.ends.contains(&neighbor) {
                    found.ends.push(neighbor);
                }
            }
        }
    }
    // Both seams once each, and each rim's pieces end to end over its whole side: sorted,
    // the first from the side's start, each from where the one before it ends, the last to
    // the side's end, exactly where it ends at a seam, as a whole rim always has. Two pieces
    // meet at a vertex of the loop, whose parameters both uses' UV trims end at, each found
    // from the vertex on the one surface: they agree to `uv_rounding`, and a piece starting
    // farther from where the last ended (a hole in the rim, or two pieces over one arc)
    // leaves the wall to the local operation.
    let (low, high) = (domain.min().x, domain.max().x);
    let r = uv_rounding(low.abs().max(high.abs()).max((high - low).abs()));
    // (#18252) With cuts across the wall, a rim's pieces may leave gaps where the cuts
    // meet it, but still come one after another, none over another, inside the side.
    let cut = !found.cuts.is_empty();
    let covers = |rim: &mut Vec<(f64, f64)>| {
        rim.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut at: Option<f64> = None;
        for &(from, to) in rim.iter() {
            let joined = if cut {
                from >= at.map_or(low, |at| at - r)
            } else {
                at.map_or(from == low, |at| (from - at).abs() <= r)
            };
            if !joined || to <= from {
                return false;
            }
            at = Some(to);
        }
        if cut {
            at.is_some_and(|at| at <= high)
        } else {
            at == Some(high)
        }
    };
    let [bottom, top] = &mut pieces;
    Ok((sides.len() == 2 && covers(bottom) && covers(top)).then_some(found))
}

/// What [`complete_cylinder_boundary`] found of a wall's boundary.
#[derive(Debug, Default)]
struct SideBoundary {
    /// (#18252) The edges of the wall's loop that run across it, off its box's sides: where
    /// recesses (a notch through a rim) cut into it.
    cuts: Vec<EdgeId>,
    /// The planar faces across its rims.
    ends: Vec<FaceId>,
}

/// The most faces a wall's recesses may have for [`recesses_inside`] to prove them.
const RECESS_FACES: usize = 64;

/// (not upstream, #18252) Whether the recesses cut into the wall `f` (on the cone `old`)
/// lie inside its old support, so that removing the radial sweep from the body takes
/// exactly what the drafted wall leaves out of it, as for a whole wall. The recesses are the
/// faces across the wall's cuts ([`SideBoundary::cuts`]) and the faces joined to them through
/// edges, short of the wall and its end planes (at most [`RECESS_FACES`]). Each is proved
/// inside the old support grown by the body's tolerance `tol` (`rho <= r(h) + tol` within
/// the slab's heights, [`OldWall`]), by interval bounds ([`OldWall::holds_face`]).
///
/// The drafted wall lies inside the old one across the slab ([`coaxial_slab`]: a draft that
/// leans out never comes here). Any face not proved, a surface of another kind, or an edge
/// not proved, gives `false`, and the wall is left to the local operation.
///
/// # Errors
///
/// Those of the topology walk and the boxes.
fn recesses_inside(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    old: &crate::surface::cone::Cone,
    side: &SideBoundary,
    tol: f64,
) -> Result<bool> {
    Ok(contained_recesses(k, b, f, old, side, tol)?.is_some())
}

/// The recess faces [`recesses_inside`] proves inside the old support; `None` where one is
/// not proved or there are none.
///
/// # Errors
///
/// Those of the topology walk and the boxes.
fn contained_recesses(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    old: &crate::surface::cone::Cone,
    side: &SideBoundary,
    tol: f64,
) -> Result<Option<Vec<FaceId>>> {
    let mut recess: Vec<FaceId> = Vec::new();
    let join = |g: FaceId, recess: &mut Vec<FaceId>| {
        if g != f && !side.ends.contains(&g) && !recess.contains(&g) {
            recess.push(g);
        }
    };
    for &e in &side.cuts {
        for g in crate::topology::edge::faces(b, e, None)? {
            join(g, &mut recess);
        }
    }
    let mut next = 0;
    while let Some(&g) = recess.get(next) {
        next += 1;
        if recess.len() > RECESS_FACES {
            return Ok(None);
        }
        for e in face4::edges(b, g, None, false, None)? {
            for h in crate::topology::edge::faces(b, e, None)? {
                join(h, &mut recess);
            }
        }
    }
    if recess.is_empty() {
        return Ok(None);
    }
    let wall_edges = face4::edges(b, f, None, false, None)?;
    let wall_vertices = crate::query::face::p2::face_vertices(b, f, false, None)?;
    let wall = OldWall::of(old, tol);
    for &g in &recess {
        if !wall.holds_face(k, b, g, &wall_edges, &wall_vertices)? {
            return Ok(None);
        }
    }
    Ok(Some(recess))
}

/// (not upstream, #18252) A box that holds every point of face `g` of `b`, by construction,
/// for a face on a stored plane or cylinder (no procedural definition): `None` for any
/// other surface (a cone, sphere or torus, a spline, a procedural surface), a face without
/// edges, or an edge without a certified box. It is built from the certified boxes of the
/// face's edges, never from the kernel's tight face box (that one comes from solves for the
/// surface's extremes, not an enclosure):
/// - a plane: a planar face lies in the convex hull of its boundary, so in the union of its
///   edges' boxes;
/// - a cylinder (radius `R`, unit axis `a` through `o`): the height `t = (P - o).a` is affine
///   in the face's parameters, so its extremes over the face are on the face's edges and
///   inside `t` over their boxes; each point is `o + t a + d` with `|d| = R` and `d.a = 0`, so
///   its coordinate `i` is within `R sqrt(1 - a_i^2)` of the axis point's.
///
/// # Errors
///
/// Those of the topology walk and of an edge's certified box that is unported or cancelled.
fn enclosure(k: &Kernel, b: &Brep, g: FaceId, surface: &Surface) -> Result<Option<Extent3d>> {
    let support = AnalyticSupport::of(surface);
    if surface.procedural_definition().is_some()
        || !matches!(
            support,
            Some(AnalyticSupport::Plane { .. } | AnalyticSupport::Cylinder { .. })
        )
    {
        return Ok(None);
    }
    let mut edges = Extent3d::new();
    for e in face4::edges(b, g, None, false, None)? {
        let Some(curve) = crate::topology::edge::curve(b, e)? else {
            return Ok(None);
        };
        let interval = crate::topology::edge::interval(b, e)?;
        if !interval.is_defined() || !interval.is_contained_by(&curve.natural_interval(), 0.0) {
            return Ok(None);
        }
        match curve.certified_bounding_box(k, &interval) {
            Ok(Some(extent)) if extent.is_defined() => edges = edges.union(&extent),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            _ => return Ok(None),
        }
    }
    if !edges.is_defined() {
        return Ok(None);
    }
    let Some(AnalyticSupport::Cylinder { placement, radius }) = support else {
        return Ok(Some(edges));
    };
    let (o, a) = (point(placement.origin()), vector(placement.z_axis()));
    let aa = dot(a, a);
    let t = dot(sub(boxed(&edges), o), a) / aa;
    let on_axis = add(o, scale(a, t));
    let r = Ivl::from(radius.abs());
    let one = Ivl::from(1.0);
    let mut lo = [0.0; 3];
    let mut hi = [0.0; 3];
    for ((c, ai), (lo, hi)) in on_axis.iter().zip(a).zip(lo.iter_mut().zip(hi.iter_mut())) {
        // `1 - a_i^2 / |a|^2` is at least 0: its rounding below 0 is dropped.
        let q = one - ai * ai / aa;
        let w = r * Ivl::new(q.lo.max(0.0), q.hi).sqrt();
        let x = *c + Ivl::new(-w.hi, w.hi);
        if !(x.is_finite() && w.is_finite()) {
            return Ok(None);
        }
        (*lo, *hi) = (x.lo, x.hi);
    }
    Ok(Some(Extent3d::from_points(
        Point3::new(lo[0], lo[1], lo[2]),
        Point3::new(hi[0], hi[1], hi[2]),
    )))
}

/// (not upstream, #18252) The old support of a drafted wall, as [`recesses_inside`] proves
/// points inside it: its frame, its radius `r(h) = base + slope h` at the height `h` on its
/// axis (the cone's own [`crate::surface::cone::Cone::radius`]), its slab's heights, and the
/// body's tolerance.
struct OldWall {
    frame: Axis2Placement,
    base: f64,
    slope: f64,
    heights: (f64, f64),
    tol: f64,
}

impl OldWall {
    fn of(old: &crate::surface::cone::Cone, tol: f64) -> Self {
        Self {
            frame: old.rev.position,
            base: old.base_radius(),
            slope: old.tan_semi_angle(),
            heights: (old.bot_height(), old.top_height()),
            tol,
        }
    }

    /// `g = rho^2 - r(h)^2` at `p` and the radius `r(h)` there, in rounded interval
    /// arithmetic; `None` where `h` is outside the slab grown by the tolerance or `r` is not
    /// above it.
    fn equation_at(&self, p: Point3) -> Option<(Ivl, Ivl)> {
        let mut at = Extent3d::new();
        at.add_point(p);
        self.equation_over(&at)
    }

    /// [`Self::equation_at`] over every point of `extent`.
    fn equation_over(&self, extent: &Extent3d) -> Option<(Ivl, Ivl)> {
        if !extent.is_defined() {
            return None;
        }
        let x = sub(boxed(extent), point(self.frame.origin()));
        let (u, v, h) = (
            dot(x, vector(self.frame.x_axis())),
            dot(x, vector(self.frame.y_axis())),
            dot(x, vector(self.frame.z_axis())),
        );
        let r = self.radius_over(h)?;
        let g = u * u + v * v - r * r;
        g.is_finite().then_some((g, r))
    }

    /// The radius `r(h)` over the heights `h`; `None` as for [`Self::equation_at`].
    fn radius_over(&self, h: Ivl) -> Option<Ivl> {
        let t = Ivl::from(self.tol);
        let (bottom, top) = (Ivl::from(self.heights.0) - t, Ivl::from(self.heights.1) + t);
        if !(h.is_finite() && h.lo >= bottom.hi && h.hi <= top.lo) {
            return None;
        }
        let r = Ivl::from(self.base) + Ivl::from(self.slope) * h;
        (r.is_finite() && r.lo > self.tol).then_some(r)
    }

    /// `2 r tol + tol^2`, the most `g` may be at a radius of at least `r` for `rho <= r + tol`.
    fn band(&self, r: Ivl) -> f64 {
        let t = Ivl::from(self.tol);
        (Ivl::from(2.0) * Ivl::from(r.lo) * t + t * t).lo
    }

    /// Whether every point of `extent` is inside the support grown by the tolerance, within
    /// the slab's heights grown by it: in rounded interval arithmetic over the box, its
    /// height on the axis within the slab, the radius there above the tolerance, and
    /// `rho^2 - r^2 <= 2 r tol + tol^2` (so `rho <= r + tol`).
    fn holds(&self, extent: &Extent3d) -> bool {
        self.equation_over(extent)
            .is_some_and(|(g, r)| g.hi <= self.band(r))
    }

    /// Whether every point of face `g` (a recess of the wall, whose edges are `wall_edges` and
    /// vertices `wall_vertices`) is inside, on a stored plane or cylinder only
    /// ([`enclosure`]; any other surface is not proved):
    /// - its enclosure [holds](Self::holds); or, where that box reaches past (a face beside the
    ///   wall touches the old support along their edge, and its box can stand out past the
    ///   support where the support narrows),
    /// - the cone's equation `g = rho^2 - r(h)^2` peaks on the face's boundary
    ///   ([`Self::peaks_on_boundary`]), so the face is inside wherever its edges are. Its edges
    ///   with the wall are the wall's own (the topology says so) and lie on the old support;
    ///   each other edge is proved by [`Self::holds_edge`].
    ///
    /// # Errors
    ///
    /// Those of the topology walk and of the edges' certified boxes.
    fn holds_face(
        &self,
        k: &Kernel,
        b: &Brep,
        g: FaceId,
        wall_edges: &[EdgeId],
        wall_vertices: &[crate::topology::VertexId],
    ) -> Result<bool> {
        let Some(surface) = face_ops::surface(b, g)? else {
            return Ok(false);
        };
        let Some(extent) = enclosure(k, b, g, surface)? else {
            return Ok(false);
        };
        if self.holds(&extent) {
            return Ok(true);
        }
        if !self.peaks_on_boundary(surface, &extent) {
            return Ok(false);
        }
        for e in face4::edges(b, g, None, false, None)? {
            if !wall_edges.contains(&e) && !self.holds_edge(k, b, e, wall_vertices)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the cone's equation `g = rho^2 - r(h)^2`, `r(h) = r0 + s h`, peaks on the
    /// boundary of the face of `surface` whose [`enclosure`] is `extent`, proved in rounded
    /// interval arithmetic from the stored axes (a rounding's tilt included):
    /// - a plane, normal `n`: along a unit `u` in it `g`'s second derivative is
    ///   `2 (1 - (1 + s^2)(u.z)^2)` and `|u.z| <= |n x z|`, so `g` is convex on it, with no
    ///   interior maximum, where `|n x z|^2 (1 + s^2) < 1`;
    /// - a cylinder, axis `a`: along each ruling `dg/da = 2 (P - o).a_perp - 2 s r(h) (a.z)`,
    ///   `a_perp = a - (a.z) z`; of one sign over the box, `g` is monotone along every ruling
    ///   and peaks where the ruling leaves the face. An axis exactly parallel to the cone's
    ///   (their cross product zero) gives `rho` constant along it and `r` affine, monotone too.
    fn peaks_on_boundary(&self, surface: &Surface, extent: &Extent3d) -> bool {
        let z = vector(self.frame.z_axis());
        let s = Ivl::from(self.slope);
        let one = Ivl::from(1.0);
        match AnalyticSupport::of(surface) {
            Some(AnalyticSupport::Plane { placement, .. }) => {
                let n = vector(placement.z_axis());
                let c = cross(n, z);
                let sin2 = dot(c, c) / dot(n, n);
                sin2.is_finite() && (sin2 * (one + s * s)).hi < 1.0
            }
            Some(AnalyticSupport::Cylinder { placement, .. }) => {
                let axis = placement.z_axis();
                let a = vector(axis);
                let az = dot(a, z);
                let a_perp = sub(a, scale(z, az));
                let x = sub(boxed(extent), point(self.frame.origin()));
                let h = dot(x, z);
                let two = Ivl::from(2.0);
                let d = two * dot(x, a_perp) - two * s * (Ivl::from(self.base) + s * h) * az;
                (extent.is_defined() && d.is_finite() && (d.lo > 0.0 || d.hi < 0.0))
                    || exact::cross(axis, self.frame.z_axis())
                        .is_some_and(|cross| cross.iter().all(|c| exact::is_zero(c)))
            }
            _ => false,
        }
    }

    /// Whether every point of edge `e` (of a recess face, not of the wall) is inside: its
    /// curve's certified box over its interval [holds](Self::holds); or, where that box
    /// reaches past (an edge that ends on the wall), the cone's equation peaks at its ends
    /// ([`Self::arc_peaks_at_its_ends`]) and they are inside. An end on the wall is a vertex
    /// of the wall (`wall_vertices`, the topology's, not a distance test), where `g` is 0; any
    /// other end's `g` is enclosed at its point. A whole circle square to the axis uses
    /// its maximum radial reach, including its frame's rounding ([`Self::holds_circle`]).
    /// Other curves are not proved.
    fn holds_edge(
        &self,
        k: &Kernel,
        b: &Brep,
        e: EdgeId,
        wall_vertices: &[crate::topology::VertexId],
    ) -> Result<bool> {
        use crate::curve::curve::CurveKind;
        let Some(curve) = crate::topology::edge::curve(b, e)? else {
            return Ok(false);
        };
        let interval = crate::topology::edge::interval(b, e)?;
        if !interval.is_defined() || !interval.is_contained_by(&curve.natural_interval(), 0.0) {
            return Ok(false);
        }
        match curve.certified_bounding_box(k, &interval) {
            Ok(Some(extent)) if self.holds(&extent) => return Ok(true),
            Ok(_) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        }
        // A whole circular floor can fit inside the cone although the corners of
        // its Cartesian box do not.
        if let CurveKind::Ellipse(circle) = curve.kind() {
            if self.holds_circle(circle) {
                return Ok(true);
            }
        }
        let (Some(start), Some(end)) = crate::topology::edge::start_end_vertices(b, e)? else {
            return Ok(false);
        };
        if start == end {
            return Ok(false);
        }
        let CurveKind::Ellipse(arc) = curve.kind() else {
            return Ok(false);
        };
        let mut highest = 0.0_f64;
        for v in [start, end] {
            if wall_vertices.contains(&v) {
                continue;
            }
            let Some((g, _)) = self.equation_at(crate::topology::vertex::point(b, v)?) else {
                return Ok(false);
            };
            highest = highest.max(g.hi);
        }
        let ends = [
            crate::topology::vertex::point(b, start)?,
            crate::topology::vertex::point(b, end)?,
        ];
        let middle = curve.evaluate_point(k, interval.mid())?;
        Ok(self.arc_peaks_at_its_ends(arc, ends, middle, highest))
    }

    /// Whether the whole of `circle` is inside: `max rho <= distance(axis, centre) + radius`,
    /// and the height stays within `R sigma` of the centre's, `sigma` the plane's tilt off
    /// square to the axis (0 for an exactly square one, a rounding's worth for a body placed
    /// by its own frames). Bounded in rounded interval arithmetic; the radii must be equal.
    fn holds_circle(&self, circle: &crate::curve::ellipse::Ellipse) -> bool {
        if circle.x_radius() != circle.y_radius() {
            return false;
        }
        let frame = circle.position();
        let (u, v) = (vector(frame.x_axis()), vector(frame.y_axis()));
        let (cx, cy, cz) = (
            vector(self.frame.x_axis()),
            vector(self.frame.y_axis()),
            vector(self.frame.z_axis()),
        );
        let radius = Ivl::from(circle.x_radius().abs());
        let (uz, vz) = (dot(u, cz), dot(v, cz));
        let swing = (radius * (uz * uz + vz * vz).sqrt()).hi;
        if !swing.is_finite() {
            return false;
        }
        let off = sub(point(frame.origin()), point(self.frame.origin()));
        let Some(r) = self.radius_over(dot(off, cz) + Ivl::new(-swing, swing)) else {
            return false;
        };
        let (x, y) = (dot(off, cx), dot(off, cy));
        // Bound the circle's radial frame stretch by the largest absolute row sum of M M^T
        // (Gershgorin), where M projects its two axes into the cone's radial frame. This is
        // 1 for exact square frames.
        let (a, b, c, d) = (dot(u, cx), dot(v, cx), dot(u, cy), dot(v, cy));
        let mixed = a * c + b * d;
        let stretch2 =
            (a * a + b * b).hi.max((c * c + d * d).hi) + mixed.lo.abs().max(mixed.hi.abs());
        let far = (x * x + y * y).sqrt() + radius * Ivl::from(stretch2).sqrt();
        let g = far * far - r * r;
        g.is_finite() && g.hi <= self.band(r)
    }

    /// Whether `g` stays within the band over the arc of the circle `arc` from `ends[0]` to
    /// `ends[1]` through `middle` (a point of it), where `g` is at most `highest` at the ends.
    ///
    /// On the circle `P(t) = c + R (cos t X + sin t Y)`, with `w(t) = cos t (X.z) + sin t
    /// (Y.z)` (`|w| <= sigma`, `sigma^2 = (X.z)^2 + (Y.z)^2`, the plane's tilt off square),
    /// `rho^2 = |c_perp|^2 + R^2 + 2 R (p cos t + q sin t) - R^2 w^2` (`p = c_perp.X`,
    /// `q = c_perp.Y`) and `h = h_c + R w`, so `g` is the model `A + B cos(t - t*)` (`B >= 0`,
    /// `(cos t*, sin t*)` along `(p, q)`) less `R^2 w^2 + 2 s r(h_c) R w + s^2 R^2 w^2`, which is
    /// at most `dev = R^2 sigma^2 (1 + s^2) + 2 |s| r(h_c) R sigma` either way. The model peaks
    /// at an end unless the arc holds `t*`, the point `F = c + R (p X + q Y) / |(p, q)|`: proved
    /// missed by `F` and `middle` on opposite sides of the chord (`det(e1 - e0, P - e0, n)`, `n`
    /// the circle's normal). Then `g <= highest + 2 dev` over the arc, which must be within the
    /// band at `r(h_c)`. A centre on the axis (`p = q = 0`) makes the model constant. The radii
    /// must be equal, and every sign proved in rounded interval arithmetic: else `false`.
    fn arc_peaks_at_its_ends(
        &self,
        arc: &crate::curve::ellipse::Ellipse,
        ends: [Point3; 2],
        middle: Point3,
        highest: f64,
    ) -> bool {
        if arc.x_radius() != arc.y_radius() {
            return false;
        }
        let frame = arc.position();
        let z = vector(self.frame.z_axis());
        let (xa, ya, n) = (
            vector(frame.x_axis()),
            vector(frame.y_axis()),
            vector(frame.z_axis()),
        );
        let c = point(frame.origin());
        let Some((_, r)) = self.equation_at(frame.origin()) else {
            return false;
        };
        let off = sub(c, point(self.frame.origin()));
        let c_perp = sub(off, scale(z, dot(off, z)));
        let (p, q) = (dot(c_perp, xa), dot(c_perp, ya));
        let (xz, yz) = (dot(xa, z), dot(ya, z));
        let radius = Ivl::from(arc.x_radius());
        let s = Ivl::from(self.slope);
        let sigma = (xz * xz + yz * yz).sqrt();
        let dev = radius * radius * sigma * sigma * (Ivl::from(1.0) + s * s)
            + Ivl::from(2.0) * Ivl::from(self.slope.abs()) * r * radius * sigma;
        let peak = Ivl::from(highest) + Ivl::from(2.0) * dev;
        if !(peak.is_finite() && peak.hi <= self.band(r)) {
            return false;
        }
        let length = (p * p + q * q).sqrt();
        if length.hi <= 0.0 {
            return true;
        }
        if length.lo.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return false;
        }
        let far = add(c, scale(add(scale(xa, p), scale(ya, q)), radius / length));
        let [e0, e1] = ends.map(point);
        let chord = sub(e1, e0);
        let side = |at: [Ivl; 3]| dot(cross(chord, sub(at, e0)), n);
        let (f, m) = (side(far), side(point(middle)));
        (f.lo > 0.0 && m.hi < 0.0) || (f.hi < 0.0 && m.lo > 0.0)
    }
}

/// A point as three point intervals.
fn point(p: Point3) -> [Ivl; 3] {
    [Ivl::from(p.x), Ivl::from(p.y), Ivl::from(p.z)]
}

/// A vector as three point intervals.
fn vector(v: Vec3) -> [Ivl; 3] {
    point(v)
}

/// A box as three intervals.
fn boxed(extent: &Extent3d) -> [Ivl; 3] {
    let (lo, hi) = (extent.min(), extent.max());
    [
        Ivl::new(lo.x, hi.x),
        Ivl::new(lo.y, hi.y),
        Ivl::new(lo.z, hi.z),
    ]
}

fn add([a, b, c]: [Ivl; 3], [x, y, w]: [Ivl; 3]) -> [Ivl; 3] {
    [a + x, b + y, c + w]
}

fn sub([a, b, c]: [Ivl; 3], [x, y, w]: [Ivl; 3]) -> [Ivl; 3] {
    [a - x, b - y, c - w]
}

fn scale([a, b, c]: [Ivl; 3], k: Ivl) -> [Ivl; 3] {
    [a * k, b * k, c * k]
}

fn dot([a, b, c]: [Ivl; 3], [x, y, w]: [Ivl; 3]) -> Ivl {
    a * x + b * y + c * w
}

fn cross([a, b, c]: [Ivl; 3], [x, y, w]: [Ivl; 3]) -> [Ivl; 3] {
    [b * w - c * y, c * x - a * w, a * y - b * x]
}

/// A rim plane square to the cylinder's axis through the rims' own centre `centre`, proved
/// on the stored numbers before rounding a point or a cross product: the tool's cap support,
/// built from the defining circles, must be exactly the plane they were drawn on.
///
/// `centre` is the end point `origin + h z` of the cylinder's axis as the rims were built,
/// rounded once. The exact sum is in general not a double (an origin at z = 0.3 and an end
/// height 0.7 give 0.3 + 0.7, which rounds), so no stored centre or plane lies exactly on it;
/// the check proves the cap is on the plane of the very point both rims are drawn about, one
/// value for both, not on an exact end plane no stored plane can be on.
fn fixed_rim_plane(
    p: &Axis2Placement,
    cylinder: &crate::surface::cone::Cone,
    centre: Point3,
) -> bool {
    let (x, y) = (p.x_axis(), p.y_axis());
    let frame = cylinder.rev.position;
    let prove = || {
        if !exact::is_zero(&exact::det3(frame.x_axis(), frame.y_axis(), x)?)
            || !exact::is_zero(&exact::det3(frame.x_axis(), frame.y_axis(), y)?)
        {
            return Some(false);
        }
        Some(exact::is_zero(&exact::sub(
            &exact::det3(x, y, centre)?,
            &exact::det3(x, y, p.origin())?,
        )))
    };
    prove() == Some(true)
}

/// The closed analytic sweep between two coaxial supports over their common box.
fn radial_sweep(
    k: &mut Kernel,
    old: &Surface,
    new: &Surface,
    slab: &CoaxialSlab,
    tolerance: f64,
    range: Option<[f64; 2]>,
) -> Result<(Brep, FaceId, FaceId)> {
    use crate::curve::curve::CurveKind;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    let (SurfaceKind::Cone(cylinder), SurfaceKind::Cone(target)) = (old.kind(), new.kind()) else {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::RadialSweepNeedsCones,
        ));
    };
    let mut domain = old.natural_uv_domain_with_nurb(k)?;
    if let Some([lo, hi]) = range {
        domain.set_v_interval(&crate::geom::extent1d::Extent1d::from_min_max(lo, hi));
    }
    let mut tool = crate::topology::brep::p3::new_brep(
        k,
        crate::geom::tol::USE_DEFAULT,
        crate::geom::tol::USE_DEFAULT,
    )?;
    tool.set_tolerance(tolerance);
    tool.set_editing_enabled(true);
    let outer_surface = old.copy(k)?;
    let inner_surface = new.copy(k)?;
    let outer = crate::topology::brep::sheet::face_on(k, &mut tool, outer_surface, &domain)?;
    let inner = crate::topology::brep::sheet::face_on(k, &mut tool, inner_surface, &domain)?;
    // The slab is the old support's: each cap lies on its end plane, and both its circles
    // are drawn in the old support's frame there, the outer one of the old radius and the
    // inner one of the target's radius at that plane's height on the target's axis
    // (`slab.heights`). The target's own stored interval is not used: it is recovered from
    // its net and may differ by rounding from the plane its end row lies in, and its frame
    // may stand off the old one by rounding (`coaxial_slab`).
    for ((height, target_height), cap) in range
        .unwrap_or_else(|| [cylinder.bot_height(), cylinder.top_height()])
        .into_iter()
        .zip(slab.heights)
        .zip(slab.caps)
    {
        if !cap {
            continue;
        }
        // Define the rims from the supports themselves. An iso curve's sampled
        // radius is not a defining radius and must not become the cap's support.
        // Both rims are drawn about one centre, the end point rounded once, and the cap is
        // proved to lie on the plane through that same point (`fixed_rim_plane`).
        let frame = cylinder.rev.position;
        let centre = frame.origin() + height * frame.z_axis();
        let rim = |radius: f64| -> Result<_> {
            let mut circle = crate::curve::ellipse::Ellipse::empty_circle();
            circle.position = Axis2Placement::from_stored(centre, frame.x_axis(), frame.y_axis());
            circle.anal_domain = cylinder.rev.anal_uv_domain.u_interval();
            circle.radius_x = radius;
            circle.radius_y = circle.radius_x;
            circle.make_nurb(k)?;
            circle.base.form = crate::nurbs::b_spline_curve::BSplineCurveForm::CircularArc;
            Ok(crate::curve::curve::Curve::from(circle))
        };
        let curves = [
            rim(cylinder.radius(height))?,
            rim(target.radius(target_height))?,
        ];
        let [outer, inner] = &curves;
        let (CurveKind::Ellipse(a), CurveKind::Ellipse(z)) = (outer.kind(), inner.kind()) else {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::RadialRimsNotEllipses,
            ));
        };
        if a.position() != z.position()
            || a.inside_out()
            || z.inside_out()
            || a.x_radius() != a.y_radius()
            || z.x_radius() != z.y_radius()
            || !(z.x_radius() > 0.0 && a.x_radius() > z.x_radius())
        {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::RadialRimsNotAnnulus,
            ));
        }
        let plane = crate::surface::surface::p2::plane_on_ellipses(k, &curves)?;
        let SurfaceKind::Plane(support) = plane.kind() else {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::RadialCapWithoutPlane,
            ));
        };
        if !fixed_rim_plane(support.position(), cylinder, centre) {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::RadialRimsOffEndPlane,
            ));
        }
        let cap_domain = plane.natural_uv_domain_with_nurb(k)?;
        let mut state = p2::ArenaNotifyState::new(&tool);
        let mut env = state.env(None);
        let key_of = env.key_of;
        let this_face = |f| key_of(EntityRef::Face(f));
        // The strict affine-radius proof establishes one outer loop and one
        // inner loop. Pass that order directly, without sampled containment.
        crate::topology::brep::p7::make_face_with_curves(
            k,
            &mut tool,
            None,
            crate::topology::brep::p7::FaceCurvesInput {
                loops: vec![1, 1],
                curves_3d: Some(curves.into_iter().map(Some).collect()),
                orientations: vec![OrientType::Same, OrientType::Opposite],
                ..Default::default()
            },
            plane,
            &cap_domain,
            OrientType::Same,
            None,
            &this_face,
            &mut env,
        )?;
    }
    // One stitch at the input's bound: never search for a tolerance that closes it.
    let mut callback = crate::heal::stitch::p1::DefaultStitchCallback::new();
    let mut stitch = crate::heal::stitch::p1::Stitch::new(&mut callback, tolerance, true, false);
    stitch.split_edges_with_vertices = false;
    stitch.do_stitching(
        k,
        &mut tool,
        None,
        None,
        crate::heal::stitch::p2::MinGapRequest::default(),
    )?;
    tool.set_editing_enabled(false);
    crate::heal::stitch::p2::find_and_set_infinite_region(
        k,
        &mut tool,
        None,
        crate::topology::brep::p1::SetRegionVoidType::NestedSolid,
        None,
    )?;
    tool.refresh_cached_topology();
    if !crate::topology::brep::is_outward_solid(k, &mut tool)? {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::RadialSweepNotOutward,
        ));
    }
    Ok((tool, inner, outer))
}

/// A defect ([`TopologyFailure::Defect`]) with the status `SM_ERR_NULL_POINTER` of the
/// `NER` it replaces.
fn broken(why: &'static str) -> SolidError {
    Failure::new(OP, TopologyFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// `SmBrep::LocalOperation(rFaces, rNewSurfaces)`: `surfaces[i]` becomes the surface of
/// `faces[i]` (turned about if its normal opposes the old one's), every other face
/// keeping a copy of its surface (as an analytic one when possible), and the faces are
/// rebuilt by an extended offset that extends the surfaces to intersect. (Not upstream) a
/// face whose B-spline surface has a pole at a vertex of a moved face, and lies on a plane,
/// continues as that plane (`continued_planes`).
///
/// To find where `surfaces[i]` went, mark `faces[i]` before the call
/// ([`Brep::add_attribute`], [`Behavior::Copy`](crate::geom::attribute::Behavior::Copy))
/// and look for the mark on the result's faces: upstream callers mark the `SmSurface`
/// itself, but the port names a surface by its owning face, and `faces[i]`'s offset face
/// takes `surfaces[i]`, so the mark travels with it as upstream's does with the surface
/// (tangency-labs/solidcore#1875; the one difference, a merge keeping an unpicked
/// survivor, is finding `topology.brep_local_operation--1875-face-mark-for-surface-mark`).
///
/// # Errors
///
/// The extended offset's own error, its status and reason, when it fails (not upstream,
/// which returns `SM_ERR`); `InvalidInput` where upstream dereferences
/// null (a surface list shorter than the face list, a face without surface);
/// [`OffsetFailure::SeamOpened`] (not upstream) when a face that meets itself across
/// edges (seams) is given a surface its seams' two UV lines do not lift to one curve on
/// (not closed in the seam's direction, or the lines not on its seam: `keeps_seams`),
/// before anything changes (a cone or cylinder given a coaxial one of its semi-angle takes
/// its own surface offset onto it instead, which keeps its parameters:
/// `coaxial_cone_on_own_parameters`, #13721); [`OffsetFailure::Unsound`] (not upstream)
/// when the body built fails what `b` did not (`refuse_unsound`: a check failure class
/// `b`'s check has fewer lines of, unchecked geometry, a manifold solid lost, a loop
/// crossing itself or a volume not proved positive); those of the callees
/// ([`crate::offset::offset_executive::p2`], the surfaces'
/// normals, reversal and analytic copy, the bounding box). On every error `b` is as it
/// came in, the caches its surfaces had included (the operation edits a copy of it), and
/// so are `notifications.records` and `notifications.attributes`; a panic puts them all
/// back before it goes on.
pub fn local_operation(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<Surface>,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    local_operation_for_thread(k, b, faces, surfaces, notifications, Moves::default()).map(drop)
}

/// What the caller of a local operation knows of its new surfaces.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Moves {
    /// A rounded thread's adjacent support charts were joined before
    /// ([`OffsetExecutive::set_thread_reach`]).
    pub rounded_seam_joined: bool,
    /// [`MovedSupport::turned_over`] of one of them.
    pub turned_over: bool,
    /// Each is its face's own support moved as a whole ([`MovedSupport`]).
    pub rigid: bool,
}

/// [`local_operation`], and whether it moved a skin of the body over another whole
/// ([`OffsetExecutive::skin_swallowed`]).
pub(crate) fn local_operation_for_thread(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<Surface>,
    notifications: &mut OffsetNotifications<'_>,
    moves: Moves,
) -> Result<bool> {
    if surfaces.len() < faces.len() {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::TooFewSurfaces {
                faces: faces.len(),
                surfaces: surfaces.len(),
            },
        ));
    }
    // Preserve every result that builds without parting a corner. Only a refusal may
    // use the corner join, and a failed join keeps the original refusal and its reason.
    let plain = surfaces.clone();
    let choices = Choices {
        moves,
        join_parted_corners: None,
    };
    let refused = match laddered(k, b, faces, plain, notifications, choices) {
        Ok(done) => return Ok(done),
        Err(e) if e.is_cancelled() => return Err(e),
        Err(e) => e,
    };
    let found = Cell::new(false);
    let choices = Choices {
        join_parted_corners: Some(&found),
        ..choices
    };
    match laddered(k, b, faces, surfaces, notifications, choices) {
        Ok(done) => Ok(done),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Err(refused),
    }
}

/// What every [`Attempt`] of one try of [`local_operation`] shares.
#[derive(Debug, Clone, Copy)]
struct Choices<'a> {
    /// What the caller knows of its new surfaces.
    moves: Moves,
    /// Join the faces parted at a moved corner, the cell telling whether any were found
    /// ([`OffsetExecutive::set_join_parted_corners`]).
    join_parted_corners: Option<&'a Cell<bool>>,
}

/// [`local_operation`]'s attempts one after another, with one `choices`.
fn laddered(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<Surface>,
    notifications: &mut OffsetNotifications<'_>,
    choices: Choices<'_>,
) -> Result<bool> {
    // Try the input's own cone/cylinder/torus seam parameterisations first, as `shell_brep_simple_reporting`
    // tries `Clearance::Features` only after the unturned attempt is refused: a seam turned clear
    // of a feature can meet another of the offset's limits where the input's seam did not, so
    // every operation that already builds keeps its parameterisation and result unchanged.
    // For the same reason trims off their seam are taken last (#27457), and only where a seam
    // is what the first attempt was refused for.
    let again = b
        .face_list()
        .iter()
        .any(|&f| {
            b.face(f)
                .ok()
                .and_then(|face| face.surface.as_ref())
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Cone(_) | SurfaceKind::Torus(_)))
        })
        .then(|| surfaces.clone());
    // (not upstream, tangency-labs/solidcraft#36673) moved edges end on the kept edge of two
    // faces that meet nearly tangentially first; refused so, the operation is tried as it was
    // before, and its result or refusal is the one given.
    let blunt_end = Cell::new(false);
    let closed_a_recess = Cell::new(false);
    let how = How {
        attempt: Attempt::BluntEndsExact(&blunt_end),
        choices,
        closed_a_recess: &closed_a_recess,
    };
    let before = surfaces.clone();
    let last = surfaces.clone();
    let first = match attempted(k, b, faces, surfaces, notifications, how) {
        Err(e) if blunt_end.get() && !e.is_cancelled() => {
            let how = How {
                attempt: Attempt::AsGiven,
                ..how
            };
            attempted(k, b, faces, before, notifications, how)
        }
        r => r,
    };
    let refused = match first {
        Ok(Some(swallowed)) => return Ok(swallowed),
        Ok(None) => {
            return Err(broken(
                "unturned local_operation_on returned None without cone-seam clearing",
            ));
        }
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) => e,
    };
    let seam_opened = matches!(
        refused.failure().map(|f| &f.reason),
        Some(crate::error::Reason::Offset(
            OffsetFailure::SeamOpened { .. }
        ))
    );
    let off_the_seam = again.clone().filter(|_| seam_opened);
    // (solidcraft#29693) a move that leaves a recess behind and does not build with it closed is
    // refused as one that cannot close it, naming how far the face can go
    let recess_open = again.clone().filter(|_| closed_a_recess.get());
    for (surfaces, attempt) in [
        (again, Attempt::SeamsTurnedClear),
        (off_the_seam, Attempt::TrimsOffTheirSeam),
    ] {
        let Some(surfaces) = surfaces else { continue };
        match attempted(k, b, faces, surfaces, notifications, How { attempt, ..how }) {
            Ok(Some(swallowed)) => return Ok(swallowed),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    // (not upstream, tangency-labs/solidcraft#38089) a torus's wall that an earlier move carried on
    // round its tube is held as a net, whose reach on a part turn is not always certified: refused
    // every other way, it is read as the torus it is.
    // (#37284) a revolved arc carried on round its arc can meet the moved face in a body the final
    // gate refuses where the same wall run on straight does not: so it is tried last.
    // (#38709) such a net's reach is certified on a long part turn, but to where the moved face
    // meets the wall across the axis: extended that far, the other faces cut the wall there too.
    // So the wall is read as its torus after any other refusal as well.
    let otherwise: &[Attempt<'_>] = match refused.failure().map(|f| &f.reason) {
        _ if reach_uncertified(&refused) => &[Attempt::NetsReadAsTori],
        Some(crate::error::Reason::Offset(OffsetFailure::Unsound { .. })) => {
            &[Attempt::ArcsRunStraight, Attempt::ToriBesideMoved]
        }
        Some(crate::error::Reason::Offset(_)) => &[Attempt::ToriBesideMoved],
        _ => &[],
    };
    for &attempt in otherwise {
        let how = How { attempt, ..how };
        match attempted(k, b, faces, last.clone(), notifications, how) {
            Ok(Some(swallowed)) => return Ok(swallowed),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    let Some(surfaces) = recess_open else {
        return Err(refused);
    };
    let how = How {
        attempt: Attempt::RecessesLeftOpen,
        ..how
    };
    match attempted(k, b, faces, surfaces, notifications, how)? {
        Some(swallowed) => Ok(swallowed),
        None => Err(refused),
    }
}

/// How [`local_operation`] tries to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attempt<'a> {
    /// As given, each moved edge ended on the kept edge of two faces that meet nearly
    /// tangentially at its end ([`OffsetExecutive::set_exact_blunt_ends`]); the cell tells
    /// whether one was.
    BluntEndsExact(&'a Cell<bool>),
    /// The faces' surfaces and seams as they came in.
    AsGiven,
    /// Periodic cone and cylinder seams turned clear of features first ([`clear_cone_seams`]),
    /// and a torus's seams taken off the edges that move ([`clear_torus_gap_seams`] round its
    /// axis, [`clear_torus_rim_seams`] round its tube).
    SeamsTurnedClear,
    /// As given, a cone's or cylinder's trims taken off their seam by up to the seam edge's
    /// tolerance ([`seams_kept`]).
    TrimsOffTheirSeam,
    /// As given, a recess the move leaves behind not closed into a window of the side beside it
    /// ([`OffsetExecutive::set_close_recesses`]).
    RecessesLeftOpen,
    /// As given, the reach of a face held as a net that is a torus read off that torus
    /// ([`OffsetExecutive::read_tori`]); not tried where the move makes another net longer
    /// ([`lengthens_a_net`]), and its result kept only where the moved edges are where they must be
    /// on their tori ([`moved_edge_points`]).
    NetsReadAsTori,
    /// [`Attempt::NetsReadAsTori`], not tried where no torus is beside a moved face.
    ToriBesideMoved,
    /// As given, the walls that are revolved arcs but not proved tori run on straight, not round
    /// their arcs ([`OffsetExecutive::run_arcs_straight`]); its result kept only as
    /// [`Attempt::NetsReadAsTori`]'s is, and not tried where no such wall is beside a moved face.
    ArcsRunStraight,
}

/// An [`Attempt`] with what the caller of [`local_operation`] asked, and what it finds out.
#[derive(Debug, Clone, Copy)]
struct How<'a> {
    attempt: Attempt<'a>,
    choices: Choices<'a>,
    /// Set by an attempt as given: whether it closed a recess the move leaves behind, and so may
    /// have failed for that.
    closed_a_recess: &'a Cell<bool>,
}

/// What one run of a local operation came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    /// The body is built. `swallowed`: a skin that another moved over whole was taken out.
    Built { swallowed: bool },
    /// The body is built and sound with every skin, but one moved over another whole.
    SkinsNested,
}

/// One `attempt` of [`local_operation`], run again to take out the skins another moved over whole
/// (#37378) where the body passed every check with them. Whether any was taken out; `None` as
/// [`local_operation_on`]'s.
fn attempted(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<Surface>,
    notifications: &mut OffsetNotifications<'_>,
    how: How<'_>,
) -> Result<Option<bool>> {
    let again = surfaces.clone();
    let mut run = |surfaces, drop_swallowed| {
        attempted_once(
            k,
            b,
            faces,
            surfaces,
            &mut *notifications,
            how,
            drop_swallowed,
        )
    };
    let done = match run(surfaces, false)? {
        Some(Run::SkinsNested) => run(again, true)?,
        done => done,
    };
    Ok(done.map(|r| matches!(r, Run::Built { swallowed: true })))
}

/// One run of [`attempted`]. (not upstream) A refusal or a failure leaves `b` as it
/// came in, the caches its surfaces had included (the operation runs on its copy), and the
/// caller's notification stores as they were; a panic puts them back too before it goes on, as
/// `with_rollback_untouched` puts the body back.
#[allow(clippy::too_many_arguments)]
fn attempted_once(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<Surface>,
    notifications: &mut OffsetNotifications<'_>,
    how: How<'_>,
    drop_swallowed: bool,
) -> Result<Option<Run>> {
    use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
    let records = notifications.records.clone();
    let attributes = notifications.attributes.clone();
    let done = catch_unwind(AssertUnwindSafe(|| {
        b.with_rollback_untouched(
            |b| {
                local_operation_on(
                    k,
                    b,
                    faces,
                    surfaces,
                    &mut *notifications,
                    how,
                    drop_swallowed,
                )
            },
            |r| matches!(r, Ok(Some(Run::Built { .. }))),
        )
    }));
    if !matches!(done, Ok(Ok(Some(Run::Built { .. })))) {
        *notifications.records = records;
        *notifications.attributes = attributes;
    }
    match done {
        Ok(done) => done,
        Err(panic) => resume_unwind(panic),
    }
}

/// A cylinder's placement and radius: an analytic cylinder, or a cone of semi-angle 0.
pub(super) fn cylinder_axis(s: &Surface) -> Option<(Axis2Placement, f64)> {
    match AnalyticSupport::of(s)? {
        AnalyticSupport::Cylinder { placement, radius } => Some((placement, radius)),
        AnalyticSupport::Cone {
            placement,
            base_radius,
            semi_angle_deg,
        } => (semi_angle_deg == 0.0).then_some((placement, base_radius)),
        _ => None,
    }
}

/// Whether `s` is a ball or a cylinder, a surface with an outside.
fn is_ball_or_cylinder(s: &Surface) -> bool {
    matches!(AnalyticSupport::of(s), Some(AnalyticSupport::Sphere { .. }))
        || cylinder_axis(s).is_some()
}

/// Whether a cylinder's normal at `uv` points away from its axis (the placement's z
/// axis through its origin). On a cylinder this is the same at every point: the
/// normal is radial, so its product with the radial offset is about the radius.
/// `None` where that product is not at least half the radius (rounding far along the
/// axis, a non-finite point) or the point does not evaluate, for the caller's other
/// rule; unported and cancelled evaluations stay errors.
fn away_from_axis(
    k: &Kernel,
    s: &Surface,
    (placement, radius): &(Axis2Placement, f64),
    uv: Point2,
) -> Result<Option<bool>> {
    let evaluated = s.evaluate_point(k, uv).and_then(|p| {
        let n = s.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        Ok((p, n))
    });
    let (p, n) = match evaluated {
        Ok(pn) => pn,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let z = placement.z_axis();
    let w = p - placement.origin();
    let side = n.dot(w - z * w.dot(z));
    Ok((side.abs() > 0.5 * radius.abs() * n.length()).then_some(side > 0.0))
}

/// [`local_operation`] on the copy of `b` it edits. [`Attempt::SeamsTurnedClear`] turns
/// periodic cone, cylinder and torus seams clear first and returns `Ok(None)` without running
/// the executive if no seam was turned, the last two attempts where they are not tried or their
/// result not kept.
#[allow(clippy::too_many_arguments)]
fn local_operation_on(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<Surface>,
    notifications: &mut OffsetNotifications<'_>,
    how: How<'_>,
    drop_swallowed: bool,
) -> Result<Option<Run>> {
    // (not upstream) the input as it was before anything changes, its standing measured only
    // where the final gate (`refuse_unsound`) needs it to hold the operation to what it adds
    let mut input = InputStanding::of(b)?;
    // Make a new list of all surfaces in this Brep: for every face, the new surface if it
    // is in the list to be replaced (turned to the original's side), else a copy of its own.
    let all_faces = bp1::faces(b, None)?;
    let mut given: Vec<Option<Surface>> = surfaces.into_iter().map(Some).collect();
    let mut new_list = Vec::new();
    // (not upstream) the faces whose surfaces move: a face given its own surface again keeps
    // a copy of its own surface, as the faces not given one do, and so keeps its edges
    let mut moved = Vec::new();
    // (not upstream) the faces given another surface, and the planes faces that keep
    // theirs continue as beside them (`continued_planes`)
    let mut moving = Vec::new();
    for &face in &all_faces {
        let index = faces.iter().position(|&f| f == face);
        let own = face_ops::surface(b, face)?
            .ok_or_else(|| SolidError::topology(OP, TopologyFailure::FaceWithoutSurface))?;
        if let Some(new) = index.and_then(|i| given.get(i)).and_then(Option::as_ref) {
            if !is_own_surface(own, new) {
                moving.push(face);
            }
        }
    }
    clear_torus_gap_seams(k, b, &all_faces, &moving, TorusWay::Tube)?;
    let mut all_faces = all_faces;
    if how.attempt == Attempt::SeamsTurnedClear {
        let joined = join_recessed_sides(k, b, &moving)?;
        if joined {
            all_faces = bp1::faces(b, None)?;
        }
        let cones = clear_cone_seams(k, b, &all_faces, &moving, faces, &mut given)?;
        let rings = clear_torus_gap_seams(k, b, &all_faces, &moving, TorusWay::Axis)?;
        let rims = clear_torus_rim_seams(k, b, &all_faces, &moving, faces, &mut given)?;
        if !(joined || cones || rings || rims) {
            return Ok(None);
        }
    }
    clear_sphere_poles(k, b, &all_faces, &moving, (faces, &given))?;
    // (not upstream) a sphere placed again can have a face split at its new seam: the list
    // is read again, so every face of the body has a surface below
    let all_faces = bp1::faces(b, None)?;
    let mut continued = continued_planes(k, b, &all_faces, &moving)?;
    for &face in &all_faces {
        let index = faces.iter().position(|&f| f == face);
        let own = face_ops::surface(b, face)?
            .ok_or_else(|| SolidError::topology(OP, TopologyFailure::FaceWithoutSurface))?;
        let replacement = match index {
            Some(index) if moving.contains(&face) => {
                Some(given.get_mut(index).and_then(Option::take).ok_or_else(|| {
                    broken(
                        "a moving face's given surface is gone, though only faces given a \
                             surface move and each takes its own once",
                    )
                })?)
            }
            _ => continued.remove(&face),
        };
        let surface = if let Some(mut new) = replacement {
            moved.push(face);
            // (not upstream) a lone lamina face's boundary is its own UV trims lifted onto
            // its surface (`build_contained_offset_faces`): a replacement plane exactly
            // parallel and the same way round as its own plane takes the face's own
            // surface moved along its normal onto that plane, so the lift is the pointwise
            // normal translation; the given plane's unrelated frame would turn the
            // boundary about its normal. Any other surface is used as it came.
            if a_lone_lamina_face(b, face)? {
                // not this construction (the given surface is no exactly parallel plane
                // of the face's own): it is used as it came
                if let Some(on_the_own_frame) = moved_surface_on_own_frame(k, own, &new)? {
                    new = on_the_own_frame;
                }
            }
            let domain = new.natural_uv_domain_if_built();
            let old = own;
            let old_uv = b.face(face)?.uv_domain.evaluate(0.5, 0.5);
            // (not upstream, #32076) two cylinders compare sides without a shared
            // point: whether each normal points away from its own axis. Once a bore
            // moves more than its radius toward the old face's middle, that middle can
            // lie across the new axis, and the normal at the nearest point opposes the
            // old one though both cylinders face their axes the same way.
            let sides = match (cylinder_axis(old), cylinder_axis(&new)) {
                (Some(o), Some(n)) => (
                    away_from_axis(k, old, &o, old_uv)?,
                    away_from_axis(k, &new, &n, domain.evaluate(0.5, 0.5))?,
                ),
                _ => (None, None),
            };
            let opposed = if how.choices.moves.rigid
                && !how.choices.moves.turned_over
                && is_ball_or_cylinder(old)
            {
                // (not upstream, solidcraft#39008) moved as a whole, a ball's or a cylinder's
                // outside stays its outside. Turned by a right angle, its normals at the same
                // parameters are square to each other, and rounding would choose
                false
            } else if how.choices.moves.rigid && !how.choices.moves.turned_over {
                // (not upstream, solidcraft#39008) the face's own surface moved as a whole and
                // tilted by less than a right angle faces the way it did, as its normals at the
                // same parameters tell. Nearest the old middle does not: a ball or a ring moved
                // further than its radius has its far side there
                let old_normal = old.evaluate_normal(k, old_uv, Side::Left, Side::Left)?;
                let new_normal = new.evaluate_normal(k, old_uv, Side::Left, Side::Left)?;
                old_normal.dot(new_normal) < 0.0
            } else if let (Some(o), Some(n)) = sides {
                o != n
            } else {
                // (not upstream, which takes the middle of the new surface's domain)
                // the new normal where the new surface passes nearest the old face's
                // middle: a full cylinder's domain middle is across the axis from a
                // round's middle, so the two normals there oppose though the surfaces
                // face the same way. Where there is no nearest point, or no normal at
                // it (a cone's apex), upstream's point is kept: the new rule only
                // replaces it where it applies.
                // (`EvaluateNormal(uv, TRUE, TRUE, ..)`: from the left)
                let nearest = match new.drop_point::<NoObject>(
                    k,
                    old.evaluate_point(k, old_uv)?,
                    &domain,
                    &DropPointOptions::default(),
                ) {
                    Ok(dropped) if dropped.success => {
                        Some(new.evaluate_normal(k, dropped.result_uv, Side::Left, Side::Left))
                    }
                    Ok(_) => None,
                    Err(e) => Some(Err(e)),
                };
                let new_normal = match nearest {
                    Some(Ok(n)) => n,
                    Some(Err(e)) if e.is_unported_or_cancelled() => return Err(e),
                    _ => {
                        new.evaluate_normal(k, domain.evaluate(0.5, 0.5), Side::Left, Side::Left)?
                    }
                };
                let old_normal = old.evaluate_normal(k, old_uv, Side::Left, Side::Left)?;
                // when surface normals oppose - reverse the input surface's orientation
                old_normal.dot(new_normal) < 0.0
            };
            if opposed {
                new.reverse(k, SurfParamType::U)?;
            }
            // (not upstream, #21188) a cone moved toward its axis keeps the face's
            // parameters at S + d n, and its apex can pass the image of an edge: that edge
            // then lifts onto no surface and is lost. The same cone is the face's own moved
            // along its axis and run on to its apex, on which the face's loops lift whole
            if let Some(reanchored) = moved_cone_past_its_apex(
                k,
                old,
                &new,
                &b.face(face)?.uv_domain,
                b.tolerance(),
                false,
            )? {
                new = reanchored;
            }
            // (not upstream) a face that meets itself across seams keeps its UV loops on
            // the surface it takes (turned as it will be): each seam's two lines must lift
            // to one curve there, or it has no edge: refused before anything is changed.
            // (#13721) A full turn of a cone or cylinder given a coaxial one of another
            // radius takes its own surface offset onto the given one instead, whose
            // parameters are its own, so its loops and seam lift whole
            let kept = if how.attempt == Attempt::TrimsOffTheirSeam {
                seams_kept(k, b, face, &new, true)?
            } else {
                keeps_seams(k, b, face, &new)?
            };
            if !kept {
                // (read again: the seam check borrowed the body to make its scratch copy)
                let own = face_ops::surface(b, face)?
                    .ok_or_else(|| SolidError::topology(OP, TopologyFailure::FaceWithoutSurface))?;
                let on_own = coaxial_cone_on_own_parameters(
                    k,
                    own,
                    &new,
                    &b.face(face)?.uv_domain,
                    b.tolerance(),
                )?;
                match on_own {
                    Some(on_own) if keeps_seams(k, b, face, &on_own)? => new = on_own,
                    _ => {
                        return Err(
                            Failure::new(OP, OffsetFailure::SeamOpened { face }).into_error()
                        )
                    }
                }
            }
            new
        } else {
            // copy the face's current surface, when possible as an analytic one
            own.copy_and_add_analytics(k)?
        };
        new_list.push(surface);
    }

    // (not upstream, #19904) a band between two faces that the move closes is refused
    // by name before anything is built: its edges would pass over each other and turn it
    // inside out, which only the final check would find, without saying which face or how far
    // (not upstream, #19904) a band that does not move itself, of one edge on each of its
    // two neighbours, is closed by the move before it ends: past that its neighbours meet
    // directly (the edge event of the meridian's wavefront), so it gets no offset face and
    // they are mated across it. Any other band that closes, or a second event once one band
    // is gone, is refused as before
    let mut gone: Vec<(FaceId, [FaceId; 2])> = Vec::new();
    let mut bands: Vec<EliminatedBand> = Vec::new();
    // how far the move goes before each of them closes
    let mut closes_at: Vec<f64> = Vec::new();
    while let Some((face, beside, largest)) = closing_band(b, &all_faces, &new_list, &gone)? {
        let rails = if gone.is_empty() && !moving.contains(&face) {
            band_pairs(k, b, face, beside, notifications)?
        } else {
            None
        };
        let Some(rails) = rails else {
            return Err(Failure::new(
                OP,
                OffsetFailure::FaceCloses {
                    face,
                    beside,
                    largest,
                },
            )
            .into_error());
        };
        gone.push((face, beside));
        bands.push(EliminatedBand {
            face,
            beside,
            pairs: rails,
        });
        closes_at.push(largest);
    }

    // the Brep's bounding sphere gives the executive an offset distance it does not use
    let bbox = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
    let radius = bbox.sphere_bound().radius;
    let tolerance = b.tolerance();
    let mut executive = OffsetExecutive::new(
        OffsetOperation::LocalOperation,
        radius / 2.0,
        tolerance / 2.0,
    );
    // (the geometry creator's constructor tolerance, half a degree under WR-666's opt-in)
    executive.use_creator_tangency_tol(k);
    // A face's surface is extended as far as its neighbours' new surfaces meet it, and as
    // far again as they moved beside it (not upstream, whose margin is five half-radii of
    // the sphere bounding the box: `local_extension_reach`). The edges whose faces and
    // vertices' faces all keep their surfaces are kept as they are, not intersected again
    // (`OffsetExecutive::keeps_edge`).
    if all_faces.iter().zip(&new_list).any(|(face, surface)| {
        moved.contains(face)
            && surface
                .kept_sweep()
                .is_some_and(|definition| definition.normal_offset_source().is_some())
    }) {
        let reach = crate::offset::screw_reach::thread_extension_reach(
            k, b, &all_faces, &new_list, &moved,
        )?
        .ok_or_else(|| {
            SolidError::invalid_input(
                OP,
                "the screw offset's adjacent supports do not have a certified reach",
            )
        })?;
        executive.set_thread_reach(reach, how.choices.moves.rounded_seam_joined);
    }
    if drop_swallowed {
        executive.set_drop_swallowed();
    }
    // (another wall may still run on straight, which the refusals before kept out)
    let mut meets = Vec::new();
    let read_tori = matches!(
        how.attempt,
        Attempt::NetsReadAsTori | Attempt::ToriBesideMoved
    );
    if read_tori || how.attempt == Attempt::ArcsRunStraight {
        let moves: Vec<(FaceId, &Surface)> = all_faces
            .iter()
            .copied()
            .zip(&new_list)
            .filter(|(face, _)| moved.contains(face))
            .collect();
        if read_tori && lengthens_a_net(k, b, &moves)? {
            return Ok(None);
        }
        let Some(points) = moved_edge_points(k, b, &moves)? else {
            return Ok(None);
        };
        if how.attempt != Attempt::NetsReadAsTori && points.is_empty() {
            return Ok(None);
        }
        meets = points;
    }
    if how.choices.moves.turned_over {
        executive.set_turned_over();
    }
    if how.choices.moves.rigid {
        executive.set_moved_whole();
    }
    executive.set_local_surfaces(&all_faces, new_list, &moved);
    if has_a_free_edge(b)? {
        executive.set_moves_open_sheet();
    }
    executive.find_carries_round(k, b)?;
    if read_tori {
        executive.read_tori();
    }
    if how.attempt == Attempt::ArcsRunStraight {
        executive.run_arcs_straight();
    }
    executive.set_eliminated_bands(&bands);
    if matches!(how.attempt, Attempt::BluntEndsExact(_)) {
        executive.set_exact_blunt_ends();
    }
    if how.choices.join_parted_corners.is_some() {
        executive.set_join_parted_corners();
    }
    // the shell faces get copied without being offset: none
    executive.set_shell_faces(&[]);
    // extend/intersect to fill new convex edge gaps rather than adding a fillet
    executive.set_extend_convex_edges(true);
    executive.set_close_recesses(how.attempt != Attempt::RecessesLeftOpen);

    // (not upstream) `b`'s own attributes go to the offset under the original
    // identities, as upstream's live on the faces it copies (`SM_NO_COPY` of each
    // source face); the caller's store does not keep them afterwards
    let seeded: BTreeSet<ObjectKey> = b
        .attributed_entities()
        .into_iter()
        .map(|e| (notifications.original_key_of)(e).key)
        .collect();
    p2::seed_brep_attributes(
        notifications.attributes,
        b.attribute_store().clone(),
        notifications.original_key_of,
    )?;

    // (not upstream, #43007) creases of kept faces that a moved face has to run into; not those
    // that only the wall beside it runs over, which leave the corner right as it is
    let mut creases = Vec::new();
    for &face in &moved {
        for crossed in executive.kept_creases_crossed(k, b, face)? {
            if crossed.needs_edge {
                creases.push((face, crossed));
            }
        }
    }

    // Build a new Brep by merging in all the faces with their new surfaces; (not upstream,
    // whose status is then `SM_ERR`) the offset's error is the operation's, with its own
    // status and reason, as the reach's and the final gate's refusals are
    let offset = executive
        .do_extended_offset(k, Some(&mut *b), notifications)
        .map_err(|e| closed_band_refusal(e, &bands, &closes_at));
    if let Attempt::BluntEndsExact(made) = how.attempt {
        made.set(executive.blunt_end_made());
    }
    if let Some(found) = how
        .choices
        .join_parted_corners
        .filter(|_| executive.parted_corner_found())
    {
        found.set(true);
    }
    if matches!(how.attempt, Attempt::BluntEndsExact(_) | Attempt::AsGiven) {
        how.closed_a_recess.set(executive.closed_a_recess());
    }
    let swallowed = executive.skin_swallowed();
    drop(executive);
    let new_brep = offset.and_then(|mut new_brep| {
        // the offset B-rep's objects carry what the offset gave them
        p2::restore_keyed_attributes(
            &mut new_brep,
            notifications.attributes,
            notifications.result_key_of,
        )?;
        Ok(new_brep)
    });
    if !seeded.is_empty() {
        notifications
            .attributes
            .retain_rekeyed(&|key| (!seeded.contains(&key)).then_some(key))?;
    }
    let mut new_brep = new_brep?;

    // (not upstream) a face given a surface whose offset has no closed form (a face moved
    // onto `S + d n` of a B-spline or an extrusion) was mitred on that implicit offset
    // surface; it gets the offset's certified net within the input's tolerance, which keeps
    // the offset as its definition, as a shell's offset faces do before its boolean. The
    // final gate proves the volume's sign on the faces' NURBS forms, and an implicit offset
    // has none. A body with no such face is left as the offset built it: the replacement
    // first shrinks every surface and curve to what its faces and edges use, which the net
    // needs (it is certified over the face's own part of a base extended far past it) and a
    // body without one does not.
    let mut implicit = false;
    for f in bp1::faces(&new_brep, None)? {
        implicit = implicit
            || matches!(
                new_brep.face(f)?.surface.as_ref().map(Surface::kind),
                Some(SurfaceKind::OffsetSurface(_))
            );
    }
    if implicit {
        OffsetExecutive::replace_implicit_offsets(
            k,
            &mut new_brep,
            b.tolerance(),
            &mut NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of: notifications.result_key_of,
            },
        )?;
    }

    // remove all faces from this Brep, then move all faces of the new Brep into it
    // (`CopyFaces` with a merge, which also grows this Brep's tolerance to the new one's);
    // (not upstream) a body that is not sound, or a failed move, is refused
    // (`local_operation` puts `b` back)
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let moved = move_faces(k, b, &mut new_brep);
    b.set_editing_enabled(editing);
    // (not upstream: the port's cached topology fields, true again for the caller)
    b.refresh_cached_topology();
    moved?;
    // (not upstream, #18570) copying the faces in can split a cavity that touched the
    // outside along a line (a notch's wall tangent to it) into a region of its own, made
    // material: its void flag is read from the faces again (`p5::set_alternating_void_flags`)
    p5::set_alternating_void_flags(b)?;
    refuse_unsound(k, b, &mut input)?;
    for &(face, crossed) in &creases {
        if crease_run_past(b, &crossed)? {
            return Err(
                Failure::new(OP, OffsetFailure::LoopGapUncertified { face: Some(face) })
                    .into_error(),
            );
        }
    }
    // (a run that is made again without the swallowed skins is judged then)
    if swallowed && !drop_swallowed {
        return Ok(Some(Run::SkinsNested));
    }
    // (a leaning wall's lip cut off, or a wall that left its torus, is no result)
    if !edges_pass(k, b, &meets)? {
        return Ok(None);
    }
    Ok(Some(Run::Built { swallowed }))
}

/// (not upstream, #43007) Whether a face of the finished body `b` was carried on past a crease it
/// has with a kept plane. `crossed` is one the moved wall has to get an edge on
/// ([`CrossedCrease::needs_edge`]), so it meets both of the crease's planes.
/// Where a vertex stands instead in the corner that the wall's old neighbours make past the crease,
/// further from the kept plane than the body's tolerance, and the wall has no edge on that plane, one
/// of them covers what belongs to it: a closed, sound body of the wrong shape.
fn crease_run_past(b: &Brep, crossed: &CrossedCrease) -> Result<bool> {
    use crate::topology::{edge, vertex};

    let tolerance = b.tolerance();
    let (at, across) = crossed.kept;
    if (crossed.corner - at).dot(across).abs() <= tolerance {
        return Ok(false);
    }
    let on = |f: FaceId, (point, normal): (Vec3, Vec3)| -> Result<bool> {
        let Some(SurfaceKind::Plane(plane)) = face_ops::surface(b, f)?.map(Surface::kind) else {
            return Ok(false);
        };
        let frame = plane.position();
        Ok(frame.z_axis().cross(normal).length() <= EFF_ZERO
            && (frame.origin() - point).dot(normal).abs() <= tolerance)
    };
    let any_on = |faces: &[FaceId], plane: (Vec3, Vec3)| -> Result<bool> {
        for &f in faces {
            if on(f, plane)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut in_the_corner = false;
    for v in bp1::vertices(b, None)? {
        if (vertex::point(b, v)? - crossed.corner).length() <= tolerance
            && any_on(&vertex::faces(b, v)?, crossed.moved)?
        {
            in_the_corner = true;
            break;
        }
    }
    if !in_the_corner {
        return Ok(false);
    }
    for e in bp1::edges(b, None)? {
        let faces = edge::faces(b, e, None)?;
        if any_on(&faces, crossed.moved)? && any_on(&faces, crossed.kept)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// (not upstream, solidcraft#40942) The offset's error `e`, or, where it says that a band of
/// `bands` collapsed, the band's own refusal, naming how far the move goes before it closes
/// (`closes_at`, one for each band). The offset leaves a band out and mates its neighbours across
/// it, and where they do not meet (a blind hole's floor moved out past the hole's mouth) it knows
/// no size but the distance it was made with, which is half the body's bounding radius here and
/// has nothing to do with the move.
fn closed_band_refusal(e: SolidError, bands: &[EliminatedBand], closes_at: &[f64]) -> SolidError {
    let Some(&OffsetFailure::Collapses { face, .. }) = e.offset_failure() else {
        return e;
    };
    match bands.iter().zip(closes_at).find(|(b, _)| b.face == face) {
        Some((band, &largest)) => Failure::new(
            OP,
            OffsetFailure::FaceCloses {
                face,
                beside: band.beside,
                largest,
            },
        )
        .caused_by(e)
        .into_error(),
        None => e,
    }
}

/// (not upstream) The local operation's final gate: the body it built is refused when it
/// fails what its input did not ([`validation::soundness`] of both, `input` measured
/// before the edit, the body on a private copy):
///
/// - the check at `SM_LEVEL_2` has more failure lines of some class (the failed test and
///   the type of the object it is about, [`FailureClass`]) than the input's check had
///   ([`BrepCheck::failures_beyond`](validation::BrepCheck::failures_beyond));
/// - the body's pointer check failed, so its geometry was not checked (`AssertValid` is
///   skipped then), even where the input's pointer check failed alike;
/// - the input was a manifold solid and the body is not;
/// - more boundary loops cross themselves than on the input;
/// - the body is a manifold solid whose volume is not proved positive: its certified
///   enclosure lies below 0, or still holds 0 after its budget
///   ([`validation::volume_sign`]; the input's volume is not measured). A face whose net
///   is certified within ε > 0 of its definition (a Gⁿ or law round, a sweep, a Mixed
///   corner) is read on its net, so the gate decides on the body as stored; widening the
///   enclosure by ε needs bounds on the definition's `S_u` and `S_v` (#3170).
///
/// The owners the check tests the geometry against are the identities the body's naming
/// scheme names its entities by ([`validation::standing`]), as `move_faces` sets them.
///
/// Failures are compared by class, not by entity: the operation rebuilds every face (the
/// extended offset builds them all, unmoved ones on copies of their surfaces, and they
/// are copied into `b`), so no identity persists to compare by. A failure the input had
/// and the body still has is the input's; one the input had on a face the operation
/// rebuilt and the body no longer has is gone; a class the body has more of is the
/// operation's. (A failure gone from one entity while one of its class appears on
/// another is counted as the input's.)
///
/// Each moved edge is found again where extended surfaces meet; where that cannot close
/// the body (a surface that meets its neighbours nowhere near the old edges, a vertex
/// whose faces no longer meet in one point), the merge closes what is left by growing
/// tolerances, and the body it leaves is no solid: refused, not returned.
///
/// # Errors
///
/// [`OffsetFailure::Unsound`] naming what the body fails; those of the copy and the
/// measurement.
pub(super) fn refuse_unsound(
    k: &mut Kernel,
    b: &mut Brep,
    input: &mut InputStanding,
) -> Result<()> {
    use crate::error::offset::Unsoundness;
    let (mut copy, mut found, mut added) = measure_result(k, b, input)?;
    // (not upstream, #37554) a vertex that misses its tolerance by the rounding of a second
    // measure only is covered and the body measured again
    if !added.is_empty() && validation::cover_rounding_gaps(k, b)? {
        (copy, found, added) = measure_result(k, b, input)?;
    }
    // (not upstream, #8916) so is one whose edges end inside its ball past half its tolerance:
    // the check passes an end only up to that half
    if !added.is_empty() && validation::cover_ends_inside_vertices(k, b)? {
        (copy, found, added) = measure_result(k, b, input)?;
    }
    let what = if let Some(&(class, _)) = added.first() {
        Unsoundness::Check {
            failures: added.iter().fold(0, |n, &(_, more)| n.saturating_add(more)),
            first: match class {
                FailureClass::Report {
                    reporting_type,
                    test_index,
                    ..
                } => Some((reporting_type, test_index)),
                _ => None,
            },
        }
    } else if found.check.assert_valid.is_none() {
        // the pointer check failed, so `AssertValid` did not run: the body's geometry is
        // not checked at all, whatever the input's pointer failures were
        Unsoundness::GeometryUnchecked
    } else if let Some(lost) =
        validation::lost_manifold(found.manifold, || Ok(input.standing(k)?.manifold))?
    {
        lost
    } else if adds_self_crossing_loop(k, &mut copy, input)? {
        Unsoundness::LoopCrossesItself
    } else if found.manifold {
        match validation::volume_sign(k, &mut copy)? {
            VolumeSign::Positive(_) => return Ok(()),
            VolumeSign::Negative(_) => Unsoundness::VolumeNotPositive,
            VolumeSign::Undecided(_) => Unsoundness::VolumeUndecided,
        }
    } else {
        return Ok(());
    };
    Err(Failure::new(OP, OffsetFailure::Unsound { what }).into_error())
}

/// Cancel identical boundaries one for one before counting crossings. A face
/// on an unmoved surface can still have new trims where a neighbour moved.
/// Compare the final loops after stitching and copying, including any splits.
fn changed_boundaries(
    k: &Kernel,
    before: &Brep,
    after: &Brep,
) -> Result<(Vec<FaceId>, Vec<FaceId>)> {
    use crate::topology::face::assert_tests::self_crossing_key;

    let mut originals = BTreeMap::new();
    let mut old = Vec::new();
    for f in bp1::faces(before, None)? {
        if let Some(key) = self_crossing_key(k, before, f) {
            originals.entry(key).or_insert_with(Vec::new).push(f);
        } else {
            old.push(f);
        }
    }
    let mut new = Vec::new();
    for f in bp1::faces(after, None)? {
        let matched = self_crossing_key(k, after, f)
            .and_then(|key| originals.get_mut(&key))
            .and_then(Vec::pop);
        if matched.is_none() {
            new.push(f);
        }
    }
    old.extend(originals.into_values().flatten());
    Ok((old, new))
}

/// The face check compares different loops. Count loops that cross themselves as
/// one more failure class, checking the input only if the result has one.
fn adds_self_crossing_loop(k: &Kernel, b: &mut Brep, input: &mut InputStanding) -> Result<bool> {
    use crate::topology::face::assert_tests::self_crossing_loop_count;
    let count = |body: &mut Brep, faces: Vec<FaceId>| -> Result<usize> {
        let mut total = 0_usize;
        for face in faces {
            total = total.saturating_add(self_crossing_loop_count(k, body, face)?);
        }
        Ok(total)
    };
    let before = input.body()?;
    let (old, new) = changed_boundaries(k, before, b)?;
    let found = count(b, new)?;
    Ok(found > 0 && found > count(before, old)?)
}

/// (not upstream) What [`measure_result`] finds: the private copy checked, its standing, and the
/// failure classes it has more of than the input, with how many.
type MeasuredResult = (Brep, validation::Standing, Vec<(FailureClass, usize)>);

/// (not upstream) The body a local operation built, as its final gate ([`refuse_unsound`])
/// measures it: the private copy checked, its [`validation::standing`], and the failure
/// classes it has more of than the input.
///
/// # Errors
///
/// Those of the copy and the measurements.
fn measure_result(k: &mut Kernel, b: &Brep, input: &mut InputStanding) -> Result<MeasuredResult> {
    let mut copy = b.clone_standing_for_self()?;
    let found = validation::standing(k, &mut copy)?;
    // (not upstream) a check that finds nothing adds nothing, whatever the input's: the
    // input is measured only where the body fails something
    let added = if found.check.failure_classes().is_empty() {
        Vec::new()
    } else {
        found.check.failures_beyond(&input.standing(k)?.check)
    };
    Ok((copy, found, added))
}

/// (not upstream) The input of a local operation as it was before anything changed, for its
/// final gate ([`refuse_unsound`]): a private copy, its [`validation::standing`] measured
/// the first time the gate asks for it and kept. The gate asks only where the body built
/// fails the check or is no manifold solid, so a sound result never pays for the input's
/// check: that was a second whole-body check on every face edit.
pub(crate) struct InputStanding {
    /// The private copy, also needed to compare loop crossings after the check.
    copy: Option<Brep>,
    /// Its standing, once measured.
    measured: Option<validation::Standing>,
}

impl InputStanding {
    /// `b` as it is now, not yet measured.
    ///
    /// # Errors
    ///
    /// Those of the copy.
    pub(crate) fn of(b: &Brep) -> Result<Self> {
        Ok(Self {
            copy: Some(b.clone_standing_for_self()?),
            measured: None,
        })
    }

    fn body(&mut self) -> Result<&mut Brep> {
        self.copy
            .as_mut()
            .ok_or_else(|| SolidError::invalid_input(OP, "the input's copy was not kept"))
    }

    /// The input's standing, measured on its copy the first time.
    ///
    /// # Errors
    ///
    /// Those of [`validation::standing`].
    fn standing(&mut self, k: &mut Kernel) -> Result<&validation::Standing> {
        if self.measured.is_none() {
            self.measured = Some(validation::standing(k, self.body()?)?);
        }
        self.measured
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP, "the input's standing was not kept"))
    }
}

/// A plane, cylinder or cone about one axis cut by a half-plane through the axis: the line
/// `n . (r, z) = c` of its meridian, `n` a unit vector, `r` the distance from the axis
/// (signed: a cone's line runs on through the apex onto its other nappe, at negative `r`)
/// and `z` the height along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Meridian {
    pub(crate) n: (f64, f64),
    pub(crate) c: f64,
}

impl Meridian {
    /// Angular tolerance (sine of the axis tilt) for coaxial surfaces over `faces` about
    /// `origin`: `tolerance / reach`, where `reach` is the farthest vertex of `faces` from
    /// `origin`, capped at [`EFF_ZERO_SQRT`] so tiny faces still require parallel axes and
    /// floored at [`EFF_ZERO`] so exact coaxial faces always match.
    ///
    /// Far from the origin, fitted analytic frames (such as a short chamfer cone or a small
    /// plane) carry coordinate-ULP tilt `O(ulp(|origin|) / extent)` that exceeds [`EFF_ZERO`]
    /// while remaining well within `tolerance` across the faces' own reach (`solidcraft#32347`).
    pub(crate) fn axis_tol(
        b: &Brep,
        faces: &[FaceId],
        origin: Vec3,
        tolerance: f64,
    ) -> Result<f64> {
        let mut reach = tolerance;
        for &f in faces {
            for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
                let d = crate::topology::vertex::point(b, v)?.distance(origin);
                if d.is_finite() && d > reach {
                    reach = d;
                }
            }
        }
        #[allow(clippy::manual_clamp)] // `f64::clamp` is a tracked panic site
        Ok((tolerance / reach).max(EFF_ZERO).min(EFF_ZERO_SQRT))
    }

    /// The meridian of `s` about the axis through `origin` along the unit `axis`: a plane
    /// square to the axis is `z = h`; a cylinder or cone about it (its placement's z axis
    /// along the axis either way, its origin on the axis) is `r - σ tanθ z = R0 - σ tanθ z0`,
    /// from the cone's law `R(v) = R0 + tanθ v` with `v = σ (z - z0)` the height along its
    /// own axis. `None` for any other surface, or one off the axis by more than `tolerance`
    /// in position or by an angle whose sine is past `ang_tol`.
    pub(crate) fn of(
        s: &Surface,
        origin: Vec3,
        axis: Vec3,
        tolerance: f64,
        ang_tol: f64,
    ) -> Option<Self> {
        let height = |p: Vec3| (p - origin).dot(axis);
        let along = |z: Vec3| {
            let sine = z.cross(axis).length();
            (sine <= ang_tol).then(|| z.dot(axis).signum())
        };
        let on_axis = |p: Vec3| {
            let d = p - origin;
            (d - axis * d.dot(axis)).length() <= tolerance
        };
        let line = |a: f64, b: f64, c: f64| {
            let length = det::hypot(a, b);
            (length > 0.0 && length.is_finite() && c.is_finite()).then(|| Self {
                n: (a / length, b / length),
                c: c / length,
            })
        };
        match AnalyticSupport::of(s)? {
            AnalyticSupport::Plane { placement, .. } => {
                along(placement.z_axis())?;
                let n = placement.z_axis();
                let denom = axis.dot(n);
                if denom.abs() <= EFF_ZERO {
                    return None;
                }
                line(0.0, 1.0, (placement.origin() - origin).dot(n) / denom)
            }
            AnalyticSupport::Cylinder { placement, radius } => {
                along(placement.z_axis())?;
                on_axis(placement.origin()).then_some(())?;
                line(1.0, 0.0, radius)
            }
            AnalyticSupport::Cone {
                placement,
                base_radius,
                semi_angle_deg,
            } => {
                let sigma = along(placement.z_axis())?;
                on_axis(placement.origin()).then_some(())?;
                let slope = sigma * det::tan(semi_angle_deg.to_radians());
                line(
                    1.0,
                    -slope,
                    base_radius - slope * height(placement.origin()),
                )
            }
            _ => None,
        }
    }

    /// Where two meridians cross, `None` where they are parallel.
    fn meet(self, other: Self) -> Option<(f64, f64)> {
        let det = self.n.0 * other.n.1 - self.n.1 * other.n.0;
        if det.abs() <= EFF_ZERO {
            return None;
        }
        Some((
            (self.c * other.n.1 - other.c * self.n.1) / det,
            (self.n.0 * other.c - other.n.0 * self.c) / det,
        ))
    }

    /// `moved` turned to run the same way as `self`, and how far it lies from it along
    /// `self.n`: `None` where the two are not parallel.
    fn shift(self, moved: Self) -> Option<(Self, f64)> {
        let cross = self.n.0 * moved.n.1 - self.n.1 * moved.n.0;
        if cross.abs() > EFF_ZERO {
            return None;
        }
        let moved = if self.n.0 * moved.n.0 + self.n.1 * moved.n.1 < 0.0 {
            Self {
                n: (-moved.n.0, -moved.n.1),
                c: -moved.c,
            }
        } else {
            moved
        };
        Some((moved, moved.c - self.c))
    }
}

/// (not upstream, #19904) The band the local operation would close: a face whose edges but its
/// seams each have one other face, and those are two faces (a ring between a cone and a
/// cylinder, or a cone between a ring and a hole, each side one closed edge or several arcs),
/// where the three surfaces are planes, cylinders and cones about one axis. Each side lies on
/// the circle where the face's surface meets the one across it: the point where their
/// meridians cross ([`Meridian`]), before the move
/// and after it (`surfaces`, each face's new surface or a copy of its own, in the order of
/// `faces`). Each moved meridian must run parallel to its old one, as an offset's does (a
/// draft's turns, and is not decided here), so moving the faces by a fraction `t` of their
/// move moves each meridian by `t` of its shift and the points where they cross by `t` of
/// theirs: the band's length along its meridian, `s0` before and `s1` after, is
/// `s0 + t (s1 - s0)`. Where it goes from more than the body's tolerance to less than its
/// negative, the band's two edges pass over each other at `t* = s0 / (s0 - s1)` and the face
/// would come out inside out; `largest` is `t*` times the move, where every moved face of the
/// three moves by one distance. Of several, the one that closes first. A band that stands, or
/// closes, within the tolerance of the axis or past it (onto a cone's other nappe) is not
/// decided here, nor is anything else: the operation goes on as before. Where the move ends
/// does not matter: a large move carries a crossing past the axis after the band has closed
/// off it, and that band closes all the same.
///
/// A countersink whose cone (r 3.99 at z = 1.5 to r 2 at z = 3.5, semi-angle θ) leaves a
/// ring 0.01 wide at z = 1.5 round a well of radius 4: the cone moved 2 into the material
/// meets the ring's plane at r = 3.99 + 2 / cos θ = 6.81, past the well, and the ring's
/// inner edge runs out at `1 / cos θ` of the move, so the ring closes at 0.01 cos θ = 0.00709.
///
/// # Errors
///
/// Those of the topology queries.
fn closing_band(
    b: &Brep,
    faces: &[FaceId],
    surfaces: &[Surface],
    gone: &[(FaceId, [FaceId; 2])],
) -> Result<Option<(FaceId, [FaceId; 2], f64)>> {
    let tolerance = b.tolerance();
    let index = |f: FaceId| faces.iter().position(|&g| g == f);
    let mut first: Option<(f64, FaceId, [FaceId; 2], f64)> = None;
    for &face in faces {
        if gone.iter().any(|&(g, _)| g == face) {
            continue;
        }
        let mut beside = Vec::new();
        let mut band = true;
        for e in face4::edges(b, face, None, false, None)? {
            let across = crate::topology::edge::faces(b, e, None)?;
            // a seam: the face meets only itself across it
            if across.iter().all(|&f| f == face) {
                continue;
            }
            let others: Vec<FaceId> = across.iter().copied().filter(|&f| f != face).collect();
            let (&[other], true) = (others.as_slice(), crate::topology::edge::is_manifold(b, e)?)
            else {
                band = false;
                break;
            };
            // across a band already gone, the face beyond it
            let other = match gone.iter().find(|&&(g, _)| g == other) {
                Some(&(_, [x, y])) if x == face => y,
                Some(&(_, [x, _])) => x,
                None => other,
            };
            if !beside.contains(&other) {
                beside.push(other);
            }
        }
        let (&[p, q], true) = (beside.as_slice(), band) else {
            continue;
        };
        let (Some(fi), Some(pi), Some(qi)) = (index(face), index(p), index(q)) else {
            continue;
        };
        let (Some(of), Some(op), Some(oq)) = (
            face_ops::surface(b, face)?,
            face_ops::surface(b, p)?,
            face_ops::surface(b, q)?,
        ) else {
            continue;
        };
        let (Some(nf), Some(np), Some(nq)) = (surfaces.get(fi), surfaces.get(pi), surfaces.get(qi))
        else {
            continue;
        };
        // the axis: the first cylinder's or cone's of the three as they stand
        let axis = [of, op, oq]
            .into_iter()
            .find_map(|s| match AnalyticSupport::of(s)? {
                AnalyticSupport::Cylinder { placement, .. }
                | AnalyticSupport::Cone { placement, .. } => {
                    Some((placement.origin(), placement.z_axis()))
                }
                _ => None,
            });
        let Some((origin, axis)) = axis else {
            continue;
        };
        let ang_tol = Meridian::axis_tol(b, &[face, p, q], origin, tolerance)?;
        let meridian = |s: &Surface| Meridian::of(s, origin, axis, tolerance, ang_tol);
        let [Some(lf), Some(lp), Some(lq), Some(mf), Some(mp), Some(mq)] =
            [of, op, oq, nf, np, nq].map(meridian)
        else {
            continue;
        };
        let (Some((mf, sf)), Some((mp, sp)), Some((mq, sq))) =
            (lf.shift(mf), lp.shift(mp), lq.shift(mq))
        else {
            continue;
        };
        // the moved faces' one distance
        let moves: Vec<f64> = [sf, sp, sq]
            .into_iter()
            .map(f64::abs)
            .filter(|m| *m > tolerance)
            .collect();
        let Some(&moved) = moves.first() else {
            continue;
        };
        if moves.iter().any(|m| (m - moved).abs() > tolerance) {
            continue;
        }
        let (Some(xp), Some(xq), Some(yp), Some(yq)) =
            (lf.meet(lp), lf.meet(lq), mf.meet(mp), mf.meet(mq))
        else {
            continue;
        };
        // the band as it stands lies off the axis
        if [xp, xq].iter().any(|x| x.0 <= tolerance) {
            continue;
        }
        // the band's length along its meridian, before and after
        let along = (-lf.n.1, lf.n.0);
        let length = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0) * along.0 + (b.1 - a.1) * along.1;
        let (s0, s1) = (length(xp, xq), length(yp, yq));
        let (s0, s1) = if s0 < 0.0 { (-s0, -s1) } else { (s0, s1) };
        if !(s0 > tolerance && s1 < -tolerance) {
            continue;
        }
        let t = s0 / (s0 - s1);
        // where it closes, the edges' common point at `t` of their move (each crossing moves on
        // a line, so it is off the axis there and all the way to it, wherever the move ends)
        if xp.0 + t * (yp.0 - xp.0) <= tolerance {
            continue;
        }
        if first.is_none_or(|(at, ..)| t < at) {
            first = Some((t, face, [p, q], t * moved));
        }
    }
    Ok(first.map(|(_, face, beside, largest)| (face, beside, largest)))
}

/// The common axis of revolution `(origin, unit_axis)` for a band face and its two
/// neighbours: the first cylinder or cone among the three, else a revolution face's own axis,
/// else the axis of a coaxial plane-and-sphere or two-sphere pair.
pub(crate) fn band_axis(b: &Brep, faces: [FaceId; 3]) -> Result<Option<(Point3, Vec3)>> {
    use crate::surface::surface::SurfaceKind;
    let mut supports = [None, None, None];
    for (slot, f) in supports.iter_mut().zip(faces) {
        if let Some(s) = face_ops::surface(b, f)? {
            let support = AnalyticSupport::of(s);
            if let Some(
                AnalyticSupport::Cylinder { placement, .. }
                | AnalyticSupport::Cone { placement, .. },
            ) = support
            {
                return Ok(Some((placement.origin(), placement.z_axis())));
            }
            *slot = support;
        }
    }
    if let Some(s) = face_ops::surface(b, faces[0])? {
        if let SurfaceKind::SurfOfRevolution(rev) = s.kind() {
            let p = rev.position();
            if let Ok(z) = p.x_axis().cross(p.y_axis()).unitize() {
                return Ok(Some((p.origin(), z)));
            }
        }
    }
    match (supports[1], supports[2]) {
        (
            Some(AnalyticSupport::Plane { placement: pl, .. }),
            Some(AnalyticSupport::Sphere { placement: sp, .. }),
        )
        | (
            Some(AnalyticSupport::Sphere { placement: sp, .. }),
            Some(AnalyticSupport::Plane { placement: pl, .. }),
        ) => Ok(Some((sp.origin(), pl.z_axis()))),
        (
            Some(AnalyticSupport::Sphere { placement: s1, .. }),
            Some(AnalyticSupport::Sphere { placement: s2, .. }),
        ) => {
            let diff = s2.origin() - s1.origin();
            if diff.length() <= b.tolerance() {
                return Ok(None);
            }
            Ok(diff.unitize().ok().map(|z| (s1.origin(), z)))
        }
        _ => Ok(None),
    }
}

/// (not upstream, #19904) The rails of band `face` between `p` and `q` ([`closing_band`]), in
/// opposite pairs: its edges but its seams, each shared with `p` or with `q`, are arcs of
/// circles about the axis of the three coaxial surfaces (each side the meeting of the band's
/// surface with a neighbour's), and an arc on one side is opposite the arc on the other side
/// over the same angles. Each side is first split where the other has a vertex and it has
/// none (each neighbour's seam meets its side at its own angle; a split adds a vertex on
/// the edge's own curve and changes no surface), so the two sides are cut at the same angles;
/// arcs are then paired by the angle of their middles. `None` (nothing split) where an edge of
/// the band but a seam is on neither neighbour, a side has no edge, or the sides do not come
/// out in matching arcs.
///
/// # Errors
///
/// Those of the topology queries, the curve drops and evaluations and the edge split.
pub(crate) fn band_pairs(
    k: &mut Kernel,
    b: &mut Brep,
    face: FaceId,
    [p, q]: [FaceId; 2],
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Option<Vec<(EdgeId, EdgeId)>>> {
    let tolerance = b.tolerance();
    let sides = |b: &Brep| -> Result<Option<[Vec<EdgeId>; 2]>> {
        let (mut on_p, mut on_q) = (Vec::new(), Vec::new());
        for e in face4::edges(b, face, None, false, None)? {
            let across = crate::topology::edge::faces(b, e, None)?;
            if across.contains(&p) {
                on_p.push(e);
            } else if across.contains(&q) {
                on_q.push(e);
            } else if !across.iter().all(|&f| f == face) {
                return Ok(None);
            }
        }
        Ok((!on_p.is_empty() && !on_q.is_empty()).then_some([on_p, on_q]))
    };
    let Some(mut both) = sides(b)? else {
        return Ok(None);
    };
    let Some((origin, axis)) = band_axis(b, [face, p, q])? else {
        return Ok(None);
    };
    // a point's height along the axis, distance from it and unit direction away from it
    let polar = |x: Vec3| {
        let d = x - origin;
        let h = d.dot(axis);
        let radial = d - axis * h;
        let r = radial.length();
        (h, r, (r > 0.0).then(|| radial * (1.0 / r)))
    };
    let vertices_of = |b: &Brep, edges: &[EdgeId]| -> Result<Vec<Vec3>> {
        let mut points = Vec::new();
        for &e in edges {
            let (s, t) = crate::topology::edge::start_end_vertices(b, e)?;
            for v in [s, t].into_iter().flatten() {
                points.push(crate::topology::vertex::point(b, v)?);
            }
        }
        Ok(points)
    };
    // each side split at the angles of the other's vertices
    for (this, other) in [(0usize, 1usize), (1, 0)] {
        let (Some(here), Some(there)) = (both.get(this).cloned(), both.get(other).cloned()) else {
            return Ok(None);
        };
        let own = vertices_of(b, &here)?;
        let Some(&first) = own.first() else {
            return Ok(None);
        };
        let (h, r, _) = polar(first);
        for x in vertices_of(b, &there)? {
            let Some(u) = polar(x).2 else {
                return Ok(None);
            };
            let at = origin + axis * h + u * r;
            if vertices_of(
                b,
                &sides(b)?
                    .and_then(|s| s.get(this).cloned())
                    .unwrap_or_default(),
            )?
            .iter()
            .any(|v| v.distance(at) <= tolerance)
            {
                continue;
            }
            let mut split = None;
            for e in sides(b)?
                .and_then(|s| s.get(this).cloned())
                .unwrap_or_default()
            {
                let Some(curve) = crate::topology::edge::curve(b, e)? else {
                    continue;
                };
                let interval = crate::topology::edge::interval(b, e)?;
                let dropped = curve.drop_point(
                    k,
                    &interval,
                    at,
                    None,
                    tolerance,
                    None,
                    SolverOperation::Minimize,
                )?;
                if dropped.success && dropped.distance <= tolerance {
                    split = Some((e, dropped.parameter));
                    break;
                }
            }
            let Some((e, parameter)) = split else {
                return Ok(None);
            };
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let made = p9::make_vertex_split_edge_with_kernel_context(
                k,
                b,
                e,
                parameter,
                &mut NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.original_key_of,
                },
                notifications.original_curve_ref,
            );
            b.set_editing_enabled(editing);
            if !made?.split {
                return Ok(None);
            }
        }
        both = match sides(b)? {
            Some(s) => s,
            None => return Ok(None),
        };
    }
    // the direction of each arc's middle
    let middle = |k: &Kernel, b: &Brep, e: EdgeId| -> Result<Option<Vec3>> {
        let Some(curve) = crate::topology::edge::curve(b, e)? else {
            return Ok(None);
        };
        let interval = crate::topology::edge::interval(b, e)?;
        Ok(polar(curve.evaluate_point(k, interval.evaluate(0.5))?).2)
    };
    let [on_p, on_q] = both;
    if on_p.len() != on_q.len() {
        return Ok(None);
    }
    let mut pairs = Vec::new();
    for &ep in &on_p {
        let Some(up) = middle(k, b, ep)? else {
            return Ok(None);
        };
        let mut best: Option<(f64, EdgeId)> = None;
        for &eq in &on_q {
            let Some(uq) = middle(k, b, eq)? else {
                return Ok(None);
            };
            let near = up.dot(uq);
            if best.is_none_or(|(n, _)| near > n) {
                best = Some((near, eq));
            }
        }
        let Some((_, eq)) = best else {
            return Ok(None);
        };
        if pairs.iter().any(|&(_, taken)| taken == eq) {
            return Ok(None);
        }
        pairs.push((ep, eq));
    }
    Ok(Some(pairs))
}

/// The way round a torus [`clear_torus_gap_seams`] moves the seam of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TorusWay {
    /// Round the tube: `v`, its seam along the outer equator.
    Tube,
    /// Round the axis: `u`, its seam a circle of the tube.
    Axis,
}

/// (not upstream, #22804) Moves the tube seam (`v` seam) of every kept closed-tube torus
/// face that borders a moved face into the middle of the widest gap its boundary leaves
/// around the tube. With [`TorusWay::Axis`], the same for the seam round the axis (`u`).
/// Returns whether a seam was moved.
///
/// A torus primitive is doubly periodic (`[0°, 360°] × [0°, 360°]`), with its tube seam
/// along the outer equator `v = 0° / 360°`. Cutting a half-torus at `z = 0` leaves that
/// closed torus on the face with its outer rim lying right on `v = 0°` and its boundary
/// covering only `v ∈ [0°, 180°]`. Moving the flat cut face outward (`z = 0 → z = -d`)
/// extends the torus into `v < 0°`, across the `v = 0° / 360°` periodic seam: the meridian
/// seam edge's extended minor circle has its seam at `v = 0°`, so no single parameter
/// interval of that circle gives the extended arc (`trim_extended_edge_ends`), leaving the
/// meridian seam unextended and failing `step_gaps` with `LoopGapUncertified`.
///
/// Re-parameterising the same analytic torus over `[u_min, u_max] × [v_seam, v_seam + 360°]`
/// with `v_seam` in the middle of the unused complement arc (for a half-torus `z ≥ 0`,
/// `v_seam = 270°` at the bottom of the tube) moves no point of the surface, preserves its
/// orientation and topology, keeps the tube seam strictly off the face, and gives equal
/// clearance on both rims for any outward move up to the tube's full room.
///
/// Round the axis the same happens to an elbow whose end face lies in the half plane of the
/// `u` seam: moved outward, the end's circle leaves the surface's `u` range.
fn clear_torus_gap_seams(
    k: &Kernel,
    b: &mut Brep,
    all_faces: &[FaceId],
    moving: &[FaceId],
    way: TorusWay,
) -> Result<bool> {
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Point2;
    use crate::math::EFF_ZERO_DEG;
    use crate::surface::torus::{Torus, TorusOptions};
    use crate::topology::edge;
    use crate::topology::face::p1 as face1;

    let mut moved_any = false;
    for &face in all_faces {
        if moving.contains(&face) {
            continue;
        }
        let mut touches_moving = false;
        for e in face4::edges(b, face, None, false, None)? {
            if edge::faces(b, e, None)?
                .iter()
                .any(|&n| n != face && moving.contains(&n))
            {
                touches_moving = true;
                break;
            }
        }
        if !touches_moving {
            continue;
        }
        let Some(surface) = face_ops::surface(b, face)? else {
            continue;
        };
        if surface.procedural_definition().is_some() {
            continue;
        }
        let SurfaceKind::Torus(torus) = surface.kind() else {
            continue;
        };
        if !torus.base().have_polar_conversion() {
            continue;
        }
        let anal = torus.base().step_uv_domain();
        let (u_ivl, v_ivl) = (anal.u_interval(), anal.v_interval());
        let round = match way {
            TorusWay::Tube => v_ivl,
            TorusWay::Axis => u_ivl,
        };
        if (round.length() - 360.0).abs() > EFF_ZERO_DEG {
            continue;
        }
        let position = *torus.base().position();
        let major = torus.major_radius();
        let minor = torus.minor_radius();
        let swap_uv = torus.base().swap_uv();
        let inside_out = torus.inside_out();
        // the way's parameter is the NURBS form's first, and it runs against the angle (the
        // inside-out tube; the angle round the axis never does)
        let first = swap_uv == (way == TorusWay::Tube);
        let against = inside_out && way == TorusWay::Tube;
        let cur_seam = round.min().rem_euclid(360.0);

        let uv_box =
            face1::calculate_uv_domain_from_uv_trim_curves(k, b, face, true, false, false)?.domain;
        let Some(surface) = face_ops::surface(b, face)? else {
            continue;
        };
        let nurb_dom = surface.natural_uv_domain_with_nurb(k)?;
        let SurfaceKind::Torus(torus) = surface.kind() else {
            continue;
        };
        let (gen_face, gen_surf, mid_other) = if first {
            (
                uv_box.u_interval(),
                nurb_dom.u_interval(),
                nurb_dom.v_interval().mid(),
            )
        } else {
            (
                uv_box.v_interval(),
                nurb_dom.v_interval(),
                nurb_dom.u_interval().mid(),
            )
        };
        let surf_len = gen_surf.length();
        let face_len = gen_face.length();
        if !(surf_len.is_finite()
            && face_len.is_finite()
            && face_len > EFF_ZERO * (1.0 + surf_len)
            && face_len < surf_len * (1.0 - 1.0 / 360.0))
        {
            continue;
        }
        let pt = |g: f64| {
            if first {
                Point2::new(g, mid_other)
            } else {
                Point2::new(mid_other, g)
            }
        };
        let angle = |step: Point2| match way {
            TorusWay::Tube => step.y,
            TorusWay::Axis => step.x,
        };
        let a_lo = angle(torus.convert_uv_from_nurbs_to_step(k, pt(gen_face.min()))?);
        let a_mid = angle(torus.convert_uv_from_nurbs_to_step(k, pt(gen_face.mid()))?);
        let a_hi = angle(torus.convert_uv_from_nurbs_to_step(k, pt(gen_face.max()))?);
        if !(a_lo.is_finite() && a_mid.is_finite() && a_hi.is_finite()) {
            continue;
        }
        let (d_lo, d_hi) = if against {
            (
                (a_lo - a_mid).rem_euclid(360.0),
                (a_mid - a_hi).rem_euclid(360.0),
            )
        } else {
            (
                (a_mid - a_lo).rem_euclid(360.0),
                (a_hi - a_mid).rem_euclid(360.0),
            )
        };
        let span = d_lo + d_hi;
        let gap = 360.0 - span;
        if !(d_lo > 0.0 && d_hi > 0.0 && gap > 1.0) {
            continue;
        }
        let past = if against { a_mid + d_lo } else { a_mid + d_hi };
        let seam = (past + 0.5 * gap).rem_euclid(360.0);
        let diff = (seam - cur_seam).rem_euclid(360.0);
        if diff.min(360.0 - diff) <= 0.36 {
            continue;
        }

        let new_step_domain = match way {
            TorusWay::Tube => Extent2d::from_bounds(u_ivl.min(), seam, u_ivl.max(), seam + 360.0),
            TorusWay::Axis => Extent2d::from_bounds(seam, v_ivl.min(), seam + 360.0, v_ivl.max()),
        };
        let new_torus = Surface::from(Torus::create_canonical(
            k,
            &position,
            major,
            minor,
            TorusOptions {
                swap_uv,
                inside_out,
                circle_nurb: None,
            },
            Some(&new_step_domain),
        )?);

        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let replaced = (|| -> Result<()> {
            let mut state = p2::ArenaNotifyState::new(b);
            let mut env = state.env(None);
            let face_ref = b
                .face(face)?
                .surface
                .as_ref()
                .and_then(Surface::owner)
                .unwrap_or_else(|| (env.key_of)(EntityRef::Face(face)));
            p2::replace_surface(
                k,
                b,
                &mut env,
                face,
                new_torus,
                face_ref,
                p2::OldSurface::Delete,
                true,
            )?;
            let uv_domain =
                face1::calculate_uv_domain_from_uv_trim_curves(k, b, face, false, false, false)?
                    .domain;
            face_ops::set_uv_domain(b, face, &uv_domain)?;
            Ok(())
        })();
        b.set_editing_enabled(editing);
        replaced?;
        moved_any = true;
    }
    Ok(moved_any)
}

/// (not upstream, #16449) Takes the tube seam of a torus face off a rim that lies along it. A
/// ring whose middle plane is the flat face it stands on (a ring through a block's edge, its
/// centre at the top's height) has its outer rim on the outer equator, where the tube's seam
/// runs, and the seam goes on as the face's own edge from the corner where the rim ends. Where
/// the rim leaves that circle (the ring, the flat face or the side at the corner moves), the
/// seam's end and the rim's part, which no piece of the one circle follows.
///
/// For every moved torus face, and every kept one beside a moved face, whose tube is closed,
/// which has a seam edge, and one of whose other edges lies along the tube's seam (both its
/// ends and its middle, within the tolerance): the same torus is given the face again with
/// the tube's seam in the middle of the widest gap that its other edges' ends and middles
/// leave round the tube, and its seams are put in there ([`turn_seam`]; no point of the body
/// moves). A moved face's new surface in `given` has its seam moved with it, where it is a
/// torus closed round the tube in the same placement; otherwise the face is left.
///
/// Returns whether a seam was moved.
///
/// [`turn_seam`]: crate::topology::brep::seam_turn::turn_seam
///
/// # Errors
///
/// Those of the topology queries, the curves' evaluation and the torus's construction; a
/// cancelled or unported turn (a turn that fails otherwise leaves the face as it was).
fn clear_torus_rim_seams(
    k: &mut Kernel,
    b: &mut Brep,
    all_faces: &[FaceId],
    moving: &[FaceId],
    faces: &[FaceId],
    given: &mut [Option<Surface>],
) -> Result<bool> {
    use crate::geom::extent2d::Extent2d;
    use crate::math::{EFF_ZERO_DEG, PI};
    use crate::offset::shell_seams::turn_on_copy;
    use crate::surface::torus::{Torus, TorusOptions};
    use crate::topology::brep::seam_turn::widest_gap;
    use crate::topology::{edge, vertex};

    // a torus closed round its tube, with no procedural definition
    let closed = |s: &Surface| -> Option<Torus> {
        let SurfaceKind::Torus(torus) = s.kind() else {
            return None;
        };
        let round = torus.base().step_uv_domain().v_interval().length();
        (s.procedural_definition().is_none()
            && torus.base().have_polar_conversion()
            && (round - 360.0).abs() <= EFF_ZERO_DEG)
            .then(|| Torus::clone(torus))
    };
    // the same torus with its tube's seam at `seam` degrees
    let seamed = |k: &Kernel, torus: &Torus, seam: f64| -> Result<Surface> {
        let round = torus.base().step_uv_domain().u_interval();
        let over = Extent2d::from_bounds(round.min(), seam, round.max(), seam + 360.0);
        Ok(Surface::from(Torus::create_canonical(
            k,
            torus.base().position(),
            torus.major_radius(),
            torus.minor_radius(),
            TorusOptions {
                swap_uv: torus.base().swap_uv(),
                inside_out: torus.inside_out(),
                circle_nurb: None,
            },
            Some(&over),
        )?))
    };

    let mut moved_any = false;
    for &face in all_faces {
        let Some(own) = face_ops::surface(b, face)?.and_then(closed) else {
            continue;
        };
        let edges = face4::edges(b, face, None, false, None)?;
        let is_moving = moving.contains(&face);
        let mut near = is_moving;
        let mut has_seam = false;
        let mut others = Vec::new();
        for e in edges {
            let beside = edge::faces(b, e, None)?;
            near |= beside.iter().any(|n| *n != face && moving.contains(n));
            if beside.as_slice() == [face] && edge::is_seam(k, b, e)? {
                has_seam = true;
            } else {
                others.push(e);
            }
        }
        if !(near && has_seam) {
            continue;
        }
        let slot = if is_moving {
            let index = faces.iter().position(|&f| f == face);
            let new = index.and_then(|i| given.get(i)).and_then(Option::as_ref);
            let (Some(index), Some(new)) = (index, new.and_then(closed)) else {
                continue;
            };
            if !new.base().position().approx_eq(own.base().position()) {
                continue;
            }
            Some((index, new))
        } else {
            None
        };

        // the angle round the tube of a point on the torus, from the outer equator
        let placement = *own.base().position();
        let (origin, axis) = (placement.origin(), placement.z_axis());
        let round = |p: Point3| {
            let d = p - origin;
            let up = d.dot(axis);
            det::atan2(up, (d - axis * up).length() - own.major_radius()).rem_euclid(2.0 * PI)
        };
        let seam = own.base().step_uv_domain().v_interval().min().to_radians();
        let mut angles = Vec::new();
        let mut along = false;
        for e in others {
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let middle = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
            let mut on = vec![round(middle)];
            let (from, to) = edge::start_end_vertices(b, e)?;
            for v in [from, to].into_iter().flatten() {
                on.push(round(vertex::point(b, v)?));
            }
            let off = (b.edge(e)?.tolerance.max(b.tolerance())) / own.minor_radius();
            along |= on.iter().all(|a| {
                let past = (a - seam).rem_euclid(2.0 * PI);
                past.min(2.0 * PI - past) <= off
            });
            angles.extend(on.into_iter().map(|a| (a, 0.0)));
        }
        if !along {
            continue;
        }
        let Some((start, gap)) = widest_gap(&mut angles) else {
            continue;
        };
        let clear = (start + 0.5 * gap).rem_euclid(2.0 * PI).to_degrees();
        let placed = seamed(k, &own, clear)?;
        let new = match slot {
            Some((index, new)) => Some((index, seamed(k, &new, clear)?)),
            None => None,
        };
        if turn_on_copy(k, b, face, placed)?.is_some() {
            continue;
        }
        moved_any = true;
        if let Some((index, new)) = new {
            if let Some(slot) = given.get_mut(index) {
                *slot = Some(new);
            }
        }
    }
    Ok(moved_any)
}

/// (not upstream, solidcraft#29693) Joins the two faces that a cone's seam splits a kept side into
/// where the ruling between them ends in a recess of a moving face's rim: a cylinder's wall that
/// the moving plane and both faces meet. A move that leaves the recess behind closes it into a
/// window of one side ([`OffsetExecutive::set_close_recesses`]), and the split runs through that
/// window; one face on the cone turned so that its seam lies in the gap the two leave is the same
/// point set ([`seam_split`], [`ruling_split`]). A pair that does not join is left as it was.
/// Whether any was joined.
///
/// # Errors
///
/// Those of the topology queries and of the splits' reading; a cancellation, or an unported step,
/// of a join.
///
/// [`seam_split`]: crate::topology::brep::seam_turn::seam_split
/// [`ruling_split`]: crate::topology::brep::seam_turn::ruling_split
fn join_recessed_sides(k: &mut Kernel, b: &mut Brep, moving: &[FaceId]) -> Result<bool> {
    use crate::offset::shell_seams::join_on_copy;
    use crate::topology::brep::seam_turn::{ruling_split, seam_split};
    use crate::topology::edge;

    let beside = |b: &Brep, f: FaceId| -> Result<BTreeSet<FaceId>> {
        let mut all = BTreeSet::new();
        for e in face4::edges(b, f, None, false, None)? {
            all.extend(edge::faces(b, e, None)?.into_iter().filter(|&g| g != f));
        }
        Ok(all)
    };
    let mut joined = false;
    for &f in moving {
        let plane = face_ops::surface(b, f)?.and_then(AnalyticSupport::of);
        if !matches!(plane, Some(AnalyticSupport::Plane { .. })) {
            continue;
        }
        for w in beside(b, f)? {
            // (a join before can have taken the face out)
            if moving.contains(&w) || b.face(w).is_err() {
                continue;
            }
            if face_ops::surface(b, w)?.and_then(cylinder_axis).is_none() {
                continue;
            }
            let rim = beside(b, f)?;
            let walls: Vec<FaceId> = beside(b, w)?.intersection(&rim).copied().collect();
            let &[s, t] = walls.as_slice() else { continue };
            let mut ends = BTreeSet::new();
            for e in face4::edges(b, w, None, false, None)? {
                let (from, to) = edge::start_end_vertices(b, e)?;
                ends.extend([from, to].into_iter().flatten());
            }
            for e in face4::edges(b, s, None, false, None)? {
                let (from, to) = edge::start_end_vertices(b, e)?;
                let on_wall = [from, to].into_iter().flatten().any(|v| ends.contains(&v));
                if !on_wall || !edge::faces(b, e, None)?.contains(&t) {
                    continue;
                }
                let split = match seam_split(k, b, e, moving)? {
                    None => ruling_split(k, b, e, moving)?,
                    split => split,
                };
                if let Some(split) = split {
                    joined |= join_on_copy(k, b, &split)?.is_none();
                }
                break;
            }
        }
    }
    Ok(joined)
}

/// (not upstream, solidcraft#26100) Turns the periodic seam of a closed cone or cylinder face
/// clear of features before the local operation runs, keeping any coaxial replacement cone in
/// `given` aligned to the same seam azimuth:
///
/// - **Open band (no seam edge):** an open arc of a closed periodic cone or cylinder (a boss
///   merged into a curved pocket wall, or a curved corner wall) has its unused chart seam in
///   the cut-away complement arc. When drafting or offsetting grows the face's angular span,
///   the moved boundary can cross that unused seam, splitting the surface-surface intersection
///   curve and causing `mate_edges` to pick the opposite branch (`LoopGapUncertified`).
///   Re-placing the cone about its axis puts the seam in the middle of the unused complement
///   arc, with equal angular clearance on both sides.
/// - **Closed band (with a seam edge):** a full-turn cone or cylinder with a rim feature or
///   inner loop (e.g. a pocket wall notched by a boss whose seam ends on or near the notch)
///   uses [`crate::offset::shell_seams::placement`] and [`crate::offset::shell_seams::turn_on_copy`]
///   to move the seam into the middle of the widest angular gap left by its features.
///
/// Turning a cone about its own axis moves no point of the body, preserves orientation and any
/// `DraftDefinition`, and leaves `b` untouched if a turn does not apply.
fn clear_cone_seams(
    k: &mut Kernel,
    b: &mut Brep,
    all_faces: &[FaceId],
    moving: &[FaceId],
    faces: &[FaceId],
    given: &mut [Option<Surface>],
) -> Result<bool> {
    use crate::geom::vector2d::Point2;
    use crate::math::{EFF_ZERO_DEG, PI};
    use crate::offset::shell_seams::{placement, turn_on_copy, Placement};
    use crate::topology::brep::seam_turn::{angle_about, turned_by};
    use crate::topology::edge;
    use crate::topology::face::p1 as face1;

    const TURN: f64 = 2.0 * PI;
    const MIN_GAP_RAD: f64 = PI / 180.0;
    const CLEAR_EPS_RAD: f64 = 0.001 * TURN;

    let mut turned_any = false;

    let make_uv = |ang: f64, lin: f64, swapped: bool| {
        if swapped {
            Point2::new(lin, ang)
        } else {
            Point2::new(ang, lin)
        }
    };
    let angle_at = |k: &Kernel,
                    position: &Axis2Placement,
                    surf: &Surface,
                    ang: f64,
                    lin_ivl: crate::geom::extent1d::Extent1d,
                    swapped: bool|
     -> Result<Option<f64>> {
        for lin in [lin_ivl.mid(), lin_ivl.min(), lin_ivl.max()] {
            let p = surf.evaluate_point(k, make_uv(ang, lin, swapped))?;
            if let Some(a) = angle_about(position, p) {
                return Ok(Some(a));
            }
        }
        Ok(None)
    };
    let align_replacement = |k: &Kernel,
                             position: &Axis2Placement,
                             new_surf: &Surface,
                             target: f64|
     -> Result<Option<Option<Surface>>> {
        let SurfaceKind::Cone(new_cone) = new_surf.kind() else {
            return Ok(None);
        };
        let new_swap = new_cone.rev().swap_uv();
        let new_dom = new_surf.natural_uv_domain_with_nurb(k)?;
        let (new_ang, new_lin) = if new_swap {
            (new_dom.v_interval(), new_dom.u_interval())
        } else {
            (new_dom.u_interval(), new_dom.v_interval())
        };
        let Some(new_seam) = angle_at(k, position, new_surf, new_ang.min(), new_lin, new_swap)?
        else {
            return Ok(None);
        };
        let by_new = (target - new_seam).rem_euclid(TURN);
        if by_new.min(TURN - by_new) <= CLEAR_EPS_RAD {
            return Ok(Some(None));
        }
        let draft_def = new_surf
            .procedural_blend()
            .and_then(|bl| bl.draft().cloned());
        let mut plain = new_surf.clone();
        plain.clear_definition();
        let mut turned_new = turned_by(k, &plain, position, by_new)?;
        if let Some(def) = draft_def {
            if def.recertify(k, &turned_new).is_ok() {
                turned_new.set_draft_definition(def);
            } else {
                return Ok(None);
            }
        }
        Ok(Some(Some(turned_new)))
    };

    for &face in all_faces {
        let is_moving = moving.contains(&face);
        if !is_moving {
            let mut touches_moving = false;
            for e in face4::edges(b, face, None, false, None)? {
                if edge::faces(b, e, None)?
                    .iter()
                    .any(|&n| n != face && moving.contains(&n))
                {
                    touches_moving = true;
                    break;
                }
            }
            if !touches_moving {
                continue;
            }
        }
        let Some(own_surface) = face_ops::surface(b, face)?.cloned() else {
            continue;
        };
        if !is_moving && own_surface.procedural_definition().is_some() {
            continue;
        }
        let SurfaceKind::Cone(own_cone) = own_surface.kind() else {
            continue;
        };
        let own_rev = own_cone.rev();
        if (own_rev.anal_uv_domain.u_interval().length() - 360.0).abs() > EFF_ZERO_DEG {
            continue;
        }
        let position = *own_rev.position();
        let swap_uv = own_rev.swap_uv();

        // If the face itself is moving, only turn it when its replacement is also a closed
        // periodic cone about the same axis (and carries at most a DraftDefinition).
        let given_index = if is_moving {
            let Some(idx) = faces.iter().position(|&f| f == face) else {
                continue;
            };
            let Some(new_surf) = given.get(idx).and_then(Option::as_ref) else {
                continue;
            };
            if new_surf.procedural_definition().is_some()
                && new_surf
                    .procedural_blend()
                    .and_then(|bl| bl.draft())
                    .is_none()
            {
                continue;
            }
            let SurfaceKind::Cone(new_cone) = new_surf.kind() else {
                continue;
            };
            let new_rev = new_cone.rev();
            if (new_rev.anal_uv_domain.u_interval().length() - 360.0).abs() > EFF_ZERO_DEG {
                continue;
            }
            let new_pos = *new_rev.position();
            let axis_tol = b.tolerance().max(1e-7);
            if position.z_axis().cross(new_pos.z_axis()).length() > 1e-9
                || (new_pos.origin() - position.origin())
                    .cross(position.z_axis())
                    .length()
                    > axis_tol
            {
                continue;
            }
            Some(idx)
        } else {
            None
        };

        let mut has_seam = false;
        for e in face4::edges(b, face, None, false, None)? {
            if edge::faces(b, e, None)?.as_slice() == [face] && edge::is_seam(k, b, e)? {
                has_seam = true;
                break;
            }
        }

        if has_seam {
            let placed = match placement(k, b, face) {
                Ok(Placement::Turn(placed)) => *placed,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(Placement::Leave(_)) | Err(_) => continue,
            };
            let SurfaceKind::Cone(placed_cone) = placed.kind() else {
                continue;
            };
            let placed_swap = placed_cone.rev().swap_uv();
            let placed_dom = placed.natural_uv_domain_with_nurb(k)?;
            let (placed_ang, placed_lin) = if placed_swap {
                (placed_dom.v_interval(), placed_dom.u_interval())
            } else {
                (placed_dom.u_interval(), placed_dom.v_interval())
            };
            let Some(target) = angle_at(
                k,
                &position,
                &placed,
                placed_ang.min(),
                placed_lin,
                placed_swap,
            )?
            else {
                continue;
            };
            let replacement =
                match given_index.and_then(|idx| given.get(idx).and_then(Option::as_ref)) {
                    Some(new_surf) => match align_replacement(k, &position, new_surf, target)? {
                        Some(turned) => turned,
                        None => continue,
                    },
                    None => None,
                };
            if turn_on_copy(k, b, face, placed)?.is_none() {
                turned_any = true;
                if let (Some(idx), Some(turned_new)) = (given_index, replacement) {
                    if let Some(slot) = given.get_mut(idx) {
                        *slot = Some(turned_new);
                    }
                }
            }
            continue;
        }

        let uv_box =
            face1::calculate_uv_domain_from_uv_trim_curves(k, b, face, true, false, false)?.domain;
        let nurb_dom = own_surface.natural_uv_domain_with_nurb(k)?;
        let (ang_face, ang_surf, lin_face) = if swap_uv {
            (
                uv_box.v_interval(),
                nurb_dom.v_interval(),
                uv_box.u_interval(),
            )
        } else {
            (
                uv_box.u_interval(),
                nurb_dom.u_interval(),
                uv_box.v_interval(),
            )
        };
        let surf_len = ang_surf.length();
        let face_len = ang_face.length();
        if !(surf_len.is_finite()
            && face_len.is_finite()
            && face_len > EFF_ZERO * (1.0 + surf_len)
            && face_len < surf_len * (1.0 - 1.0 / 360.0))
        {
            continue;
        }
        let (Some(a_lo), Some(a_mid), Some(a_hi), Some(cur_seam)) = (
            angle_at(
                k,
                &position,
                &own_surface,
                ang_face.min(),
                lin_face,
                swap_uv,
            )?,
            angle_at(
                k,
                &position,
                &own_surface,
                ang_face.mid(),
                lin_face,
                swap_uv,
            )?,
            angle_at(
                k,
                &position,
                &own_surface,
                ang_face.max(),
                lin_face,
                swap_uv,
            )?,
            angle_at(
                k,
                &position,
                &own_surface,
                ang_surf.min(),
                lin_face,
                swap_uv,
            )?,
        ) else {
            continue;
        };
        let ccw_lo = (a_mid - a_lo).rem_euclid(TURN);
        let ccw_hi = (a_hi - a_mid).rem_euclid(TURN);
        let cw_lo = (a_lo - a_mid).rem_euclid(TURN);
        let cw_hi = (a_mid - a_hi).rem_euclid(TURN);
        let (gap, target) = if ccw_lo + ccw_hi < TURN {
            let gap = TURN - (ccw_lo + ccw_hi);
            (gap, (a_hi + 0.5 * gap).rem_euclid(TURN))
        } else if cw_lo + cw_hi < TURN {
            let gap = TURN - (cw_lo + cw_hi);
            (gap, (a_lo + 0.5 * gap).rem_euclid(TURN))
        } else {
            continue;
        };
        if gap <= MIN_GAP_RAD {
            continue;
        }

        // Prepare any coaxial replacement cone first so `own` and `new` stay in sync.
        let replacement = match given_index.and_then(|idx| given.get(idx).and_then(Option::as_ref))
        {
            Some(new_surf) => match align_replacement(k, &position, new_surf, target)? {
                Some(turned) => turned,
                None => continue,
            },
            None => None,
        };

        let by_own = (target - cur_seam).rem_euclid(TURN);
        if by_own.min(TURN - by_own) > CLEAR_EPS_RAD {
            let mut plain_own = own_surface.clone();
            if is_moving {
                plain_own.clear_definition();
            }
            let turned_own = turned_by(k, &plain_own, &position, by_own)?;
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let replaced = (|| -> Result<()> {
                let mut state = p2::ArenaNotifyState::new(b);
                let mut env = state.env(None);
                let face_ref = b
                    .face(face)?
                    .surface
                    .as_ref()
                    .and_then(Surface::owner)
                    .unwrap_or_else(|| (env.key_of)(EntityRef::Face(face)));
                p2::replace_surface(
                    k,
                    b,
                    &mut env,
                    face,
                    turned_own,
                    face_ref,
                    p2::OldSurface::Delete,
                    true,
                )?;
                let uv_domain = face1::calculate_uv_domain_from_uv_trim_curves(
                    k, b, face, false, false, false,
                )?
                .domain;
                face_ops::set_uv_domain(b, face, &uv_domain)?;
                Ok(())
            })();
            b.set_editing_enabled(editing);
            replaced?;
            turned_any = true;
        }
        if let (Some(idx), Some(turned_new)) = (given_index, replacement) {
            if let Some(slot) = given.get_mut(idx) {
                *slot = Some(turned_new);
                turned_any = true;
            }
        }
    }
    Ok(turned_any)
}

/// (not upstream, tangency-labs/solidcore#3478) Places the sphere of a kept face again, about
/// another axis through its centre, where a pole of the sphere is a vertex the face shares
/// with a moved plane and the move takes the rim off that pole.
///
/// A sphere's poles are its parameterisation, not a feature of the body: the sphere placed
/// about another axis through its centre is the same point set, as a seam turned about the
/// axis is ([`turn_seam`](crate::topology::brep::seam_turn::turn_seam)). A face whose loop
/// runs through a pole (a ball halved through its poles: the flat face's rim is a great
/// circle over both) has a vertex there, where its loop in parameters runs along the pole's
/// row. When the plane beside it moves off the pole, the pole lies inside the kept face or
/// outside it afterwards: the kept face's loops round it change, and the extended offset
/// keeps every face's loops. Offset Face refused the half ball's flat face moved out as an
/// edge vanishing, and a draft of it as not a manifold solid, though the same half ball cut
/// from a sphere placed with its poles off the rim builds both.
///
/// The pass decides from the geometry, and leaves the face as it is unless all of these
/// hold:
/// - the face is on a sphere with no procedural definition, and every moved face it shares
///   an edge with is a plane given a plane (`moved_planes`);
/// - a pole of the sphere is a vertex of the face and of a moved plane, and that vertex is
///   more than the tolerance off the plane's new position: the rim leaves the pole (a plane
///   turned about a line through the pole keeps it, and the face as it was);
/// - the axis from the centre through the point of the sphere at the middle of the face's
///   parameter box (from its trims) puts each new pole more than the tolerance off every
///   moved plane, on the same side of its old and its new position: off the rims the plane
///   makes before and after the move, and not between them ([`pole_side`]);
/// - each new pole is proved more than the tolerance off every edge of the face (a closest
///   point found; none found is no proof).
///
/// The tolerance is the body's, or the pole vertex's where larger. The new sphere faces the
/// way the old one did: [`Sphere::create_canonical`](crate::surface::sphere::Sphere::create_canonical)
/// does not swap its parameters, and a sphere's normal points away from its centre exactly
/// when its swap and its inside-out flags agree. The seam of the new placement is put in
/// where it crosses the face, splitting the edges it meets (`turn_seam`), so the face can
/// gain edges and vertices; no point of the body moves.
///
/// # Errors
///
/// Those of the topology queries, [`crate::topology::vertexuse::is_on_pole`], the face's UV
/// box, the sphere's construction, the edges' closest points and `turn_seam`.
fn clear_sphere_poles(
    k: &mut Kernel,
    b: &mut Brep,
    all_faces: &[FaceId],
    moving: &[FaceId],
    given: (&[FaceId], &[Option<Surface>]),
) -> Result<()> {
    use crate::nurbs::math::gamma;
    use crate::query::edge::closest_point;
    use crate::surface::sphere::Sphere;
    use crate::topology::brep::seam_turn::turn_seam;
    use crate::topology::face::p1 as face1;
    use crate::topology::{vertex, vertexuse};

    for &face in all_faces {
        if moving.contains(&face) {
            continue;
        }
        let Some(surface) = face_ops::surface(b, face)? else {
            continue;
        };
        if surface.procedural_definition().is_some() {
            continue;
        }
        let SurfaceKind::Sphere(sphere) = surface.kind() else {
            continue;
        };
        let centre = sphere.base().position().origin();
        let radius = sphere.radius();
        // outward exactly when the flags agree (`Sphere::evaluate_normal`); the canonical
        // sphere does not swap, so it is inside out where they differ
        let inside_out = sphere.base().swap_uv() != sphere.inside_out();
        let Some(planes) = moved_planes(b, face, moving, given)? else {
            continue;
        };
        let mut tol = b.tolerance();
        let mut leaves = false;
        for v in face4::vertices(b, face, None, false, None)? {
            let mut on_pole = false;
            for vu in vertex::vertexuses_of_face(b, v, Some(face), None)? {
                on_pole |= vertexuse::is_on_pole(k, b, vu)?;
            }
            if !on_pole {
                continue;
            }
            let at = vertex::faces(b, v)?;
            let point = b.vertex(v)?.point;
            let v_tol = b.vertex(v)?.tolerance.max(b.tolerance());
            for (mover, _, new) in &planes {
                if at.contains(mover) {
                    tol = tol.max(v_tol);
                    leaves |= pole_side(new, point, v_tol).is_some();
                }
            }
        }
        if !leaves {
            continue;
        }
        let uv = face1::calculate_uv_domain_from_uv_trim_curves(k, b, face, true, false, false)?
            .domain
            .evaluate(0.5, 0.5);
        let Some(surface) = face_ops::surface(b, face)? else {
            continue;
        };
        let middle = surface.evaluate_point(k, uv)?;
        if ![middle.x, middle.y, middle.z].iter().all(|c| c.is_finite()) {
            continue;
        }
        // the axis through the face's middle, the frame's x and y square to it
        let Ok([axis, x, y]) = (middle - centre).make_unit_ortho_vectors(None) else {
            continue;
        };
        // each pole as computed, off the sphere's by at most the rounding of c + r a
        let rounding = gamma(3) * (centre.x.abs().max(centre.y.abs()).max(centre.z.abs()) + radius);
        let margin = tol + 2.0 * rounding;
        let poles = [centre + axis * radius, centre - axis * radius];
        let mut clear = true;
        for q in poles {
            for (_, old, new) in &planes {
                let (a, z) = (pole_side(old, q, margin), pole_side(new, q, margin));
                clear &= a.is_some() && a == z;
            }
            for e in face4::edges(b, face, None, false, None)? {
                let e_margin = b.edge(e)?.tolerance.max(margin);
                clear &= closest_point(k, b, e, q)?.is_some_and(|c| c.distance > e_margin);
            }
        }
        if !clear {
            continue;
        }
        let signed = if inside_out { -radius } else { radius };
        let placed = Sphere::create_canonical(k, &Axis2Placement::new(centre, x, y), signed)?;
        turn_seam(k, b, face, Surface::from(placed))?;
    }
    Ok(())
}

/// The moved faces beside kept face `face` (sharing an edge with it), each with its own plane
/// and the plane it is given, from `given` (the faces and the surfaces given them); `None`
/// where one of them is not a plane given a plane, or there is none.
///
/// # Errors
///
/// Those of the topology queries.
#[allow(clippy::type_complexity)]
fn moved_planes(
    b: &Brep,
    face: FaceId,
    moving: &[FaceId],
    (faces, surfaces): (&[FaceId], &[Option<Surface>]),
) -> Result<Option<Vec<(FaceId, Axis2Placement, Axis2Placement)>>> {
    use crate::topology::edge;
    let mut out: Vec<(FaceId, Axis2Placement, Axis2Placement)> = Vec::new();
    for e in face4::edges(b, face, None, false, None)? {
        for n in edge::faces(b, e, None)? {
            if n == face || !moving.contains(&n) || out.iter().any(|(m, ..)| *m == n) {
                continue;
            }
            let own = face_ops::surface(b, n)?.map(Surface::kind);
            let new = faces
                .iter()
                .position(|&f| f == n)
                .and_then(|i| surfaces.get(i))
                .and_then(Option::as_ref)
                .map(Surface::kind);
            let (Some(SurfaceKind::Plane(own)), Some(SurfaceKind::Plane(new))) = (own, new) else {
                return Ok(None);
            };
            out.push((n, *own.position(), *new.position()));
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The side of plane `p` point `q` is on, more than `margin` from it: `Some(1)` on the side
/// its normal `x × y` points to, `Some(-1)` on the other, `None` within `margin` of it (or
/// undecided where the exact arithmetic overflows). Decided exactly on the stored numbers:
/// `(q - o) · (x × y)` as the difference of two exact determinants against `margin` times an
/// upper bound on `|x × y|`, `|x| |y|` rounded up.
fn pole_side(p: &Axis2Placement, q: Point3, margin: f64) -> Option<i32> {
    use crate::nurbs::math::gamma;
    let (x, y) = (p.x_axis(), p.y_axis());
    let s = exact::sub(&exact::det3(x, y, q)?, &exact::det3(x, y, p.origin())?);
    let reach = margin * x.length() * y.length() * (1.0 + gamma(8));
    if !reach.is_finite() {
        return None;
    }
    if exact::sign(&exact::sub(&s, &[reach])) > 0 {
        Some(1)
    } else if exact::sign(&exact::add(&s, &[reach])) < 0 {
        Some(-1)
    } else {
        None
    }
}

/// (not upstream) The planes faces that keep their surfaces continue as: a face whose
/// B-spline surface has a pole (a side collapsed to a point) at a vertex of a moved face
/// (one of `moving`), and whose net lies on a plane ([`implicit::plane_of_net`],
/// certified to the rounding of its stored points), takes that plane, and moves with
/// the moved faces (its edges are intersected again, as those of a face given its own
/// plane are). The patch cannot be extended across its pole: a side's extension is a
/// strip of parameters whose width in space goes to nothing at the pole, so where the
/// moved faces split the vertex there (four faces at a pyramid's apex no longer meet in
/// one point, and two of them meet in a new edge), the split's vertices next to the pole
/// lie on no extension of it, and its edges to them stopped where they left the strip:
/// a vertex too many, and edges on one face alone. The plane holds them. A face that
/// meets itself across an edge (a seam), whose surface is closed, is left as it is.
///
/// # Errors
///
/// Those of the topology queries, [`crate::topology::vertexuse::is_on_pole`] and
/// [`implicit::plane_of_net`].
fn continued_planes(
    k: &Kernel,
    b: &mut Brep,
    all_faces: &[FaceId],
    moving: &[FaceId],
) -> Result<BTreeMap<FaceId, Surface>> {
    use crate::topology::{face::p4 as face4, vertex, vertexuse};
    let mut out = BTreeMap::new();
    for &face in all_faces {
        if moving.contains(&face)
            || !matches!(
                face_ops::surface(b, face)?.map(Surface::kind),
                Some(SurfaceKind::BSpline(_))
            )
            || meets_itself(b, face)?
        {
            continue;
        }
        let mut pole = false;
        for v in face4::vertices(b, face, None, false, None)? {
            if pole || !vertex::faces(b, v)?.iter().any(|f| moving.contains(f)) {
                continue;
            }
            for vu in vertex::vertexuses_of_face(b, v, Some(face), None)? {
                pole |= vertexuse::is_on_pole(k, b, vu)?;
            }
        }
        if !pole {
            continue;
        }
        let Some(SurfaceKind::BSpline(form)) = face_ops::surface(b, face)?.map(Surface::kind)
        else {
            continue;
        };
        if let Some(implicit::Implicit::Plane { origin, normal }) = implicit::plane_of_net(form)? {
            out.insert(face, Surface::from(Plane::from_normal(origin, normal)));
        }
    }
    Ok(out)
}

/// Whether `face` meets itself across one of its edges: more edge uses of the edge on
/// the face than its two sides' (a seam of a closed surface, where the face continues
/// round onto itself). A moved face's edges are found again by intersecting the new
/// surfaces of the faces on their two sides; across such an edge both sides are the
/// face itself, so an open surface (a plane) has no curve there: before this was refused,
/// the edge closed onto one vertex grown to the gap (13 units on fc0016's cylinder face
/// given its tangent plane), the shell stayed open, and the body kept was the wrong side
/// (manifold, volume -877.6).
fn meets_itself(b: &Brep, face: FaceId) -> Result<bool> {
    use crate::topology::edgeuse::p1 as eu1;
    for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
        let mut on_face = 0_usize;
        for u in crate::topology::edge::edgeuses(b, e, None, None)? {
            if eu1::face(b, u)? == Some(face) {
                on_face = on_face.saturating_add(1);
            }
        }
        // (each side of the face has its own edge use: two for an ordinary edge)
        if on_face > 2 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Which end of the new surface's domain, in the seam's direction, a seam use's UV line
/// lies on ([`keeps_seams`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeamEnd {
    /// The domain's low end (`u = umin` for a seam in u).
    Low,
    /// The domain's high end.
    High,
}

/// A seam use's UV trim curve read exactly ([`uv_line`]): its control points (Euclidean
/// UV) and its two ends.
struct UvLine {
    points: Vec<Point2>,
    ends: [Point2; 2],
    // A clamped linear spline with two Euclidean controls spans exactly their segment.
    exact_segment: bool,
}

/// The rounding a UV coordinate is compared with a domain end to, at the parameter scale
/// `scale`: the two are one value computed two ways (the old surface's UV loops, the new
/// surface's domain), each within a few roundings of the scale, and a rational line's
/// coordinate is a quotient, one rounding more. A cylinder one rounding wider (`2π r` one
/// ulp off `2π`) is within it; a line a period or a part of one away is not.
fn uv_rounding(scale: f64) -> f64 {
    crate::nurbs::math::gamma(4) * scale
}

/// The coordinate of `p` in the seam's direction (`in_u`), or across it (`!in_u`).
fn coordinate(p: Point2, in_u: bool) -> f64 {
    if in_u {
        p.x
    } else {
        p.y
    }
}

/// `curve` (a UV trim curve) as its control polygon and ends, or `None` for a kind without
/// one (a B-spline's and a line's NURB have one) or a weight not positive: a curve with
/// positive weights lies in its control points' hull, so a coordinate all of them share
/// to rounding is the curve's own.
///
/// # Errors
///
/// Those of the line's NURB and of the end evaluations.
fn uv_line(k: &Kernel, curve: &crate::curve::curve::Curve) -> Result<Option<UvLine>> {
    use crate::curve::curve::CurveKind;
    use crate::geom::vector2d::Point2;
    use crate::nurbs::math::NOW;
    let line_base;
    let nurb = match curve.kind() {
        CurveKind::BSpline(c) => c.gw_nurb(),
        CurveKind::Line(c) => {
            line_base = c.base_with_nurb()?;
            line_base.gw_nurb()
        }
        _ => None,
    };
    let Some(nurb) = nurb else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for c in nurb.cpts() {
        if c.w == NOW {
            points.push(Point2::new(c.x, c.y));
        } else if c.w > 0.0 {
            points.push(Point2::new(c.x / c.w, c.y / c.w));
        } else {
            return Ok(None);
        }
    }
    let interval = curve.natural_interval();
    let a = curve.evaluate_point(k, interval.min())?;
    let b = curve.evaluate_point(k, interval.max())?;
    let exact_segment = matches!(curve.kind(), CurveKind::BSpline(_))
        && nurb.degree() == 1
        && matches!(nurb.knots(), [x, y, z, w]
            if x == y && z == w && x < z && *x == interval.min() && *z == interval.max())
        && nurb.cpts().len() == 2
        && nurb.cpts().iter().all(|c| c.w == NOW || c.w == 1.0);
    Ok(Some(UvLine {
        points,
        ends: [Point2::new(a.x, a.y), Point2::new(b.x, b.y)],
        exact_segment,
    }))
}

/// The end of `[low, high]` every control point of `line` lies on in the seam's direction
/// (`in_u`), to [`uv_rounding`]; `None` when it is neither.
fn seam_end(line: &UvLine, in_u: bool, low: f64, high: f64) -> Option<SeamEnd> {
    let r = uv_rounding(low.abs().max(high.abs()).max((high - low).abs()));
    let on = |end: f64| {
        line.points
            .iter()
            .all(|&p| (coordinate(p, in_u) - end).abs() <= r)
    };
    if on(low) {
        Some(SeamEnd::Low)
    } else if on(high) {
        Some(SeamEnd::High)
    } else {
        None
    }
}

/// The end of `[low, high]` a `line` that lies on neither ([`seam_end`]) is nearest in the
/// seam's direction (`in_u`), and its reach: the coordinate of its control point farthest from
/// that end. `None` unless the line lies inside the domain, all of it nearer that end than the
/// other.
fn seam_end_near(line: &UvLine, in_u: bool, low: f64, high: f64) -> Option<(SeamEnd, f64)> {
    let r = uv_rounding(low.abs().max(high.abs()).max((high - low).abs()));
    let (least, most) = line
        .points
        .iter()
        .map(|&p| coordinate(p, in_u))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), c| {
            (a.min(c), b.max(c))
        });
    if !(least >= low - r && most <= high + r) {
        None
    } else if most - low < high - most {
        Some((SeamEnd::Low, most))
    } else if high - least < least - low {
        Some((SeamEnd::High, least))
    } else {
        None
    }
}

/// The interval `line` covers across the seam (`in_u` the seam's direction): its ends'
/// coordinates, when every control point lies between them to `r` (the hull then holds
/// the curve's image there, and it reaches both ends, so the image is that interval);
/// `None` otherwise.
fn line_extent(line: &UvLine, in_u: bool, r: f64) -> Option<(f64, f64)> {
    let [a, b] = line.ends.map(|p| coordinate(p, !in_u));
    let (lo, hi) = (a.min(b), a.max(b));
    line.points
        .iter()
        .all(|&p| {
            let c = coordinate(p, !in_u);
            c >= lo - r && c <= hi + r
        })
        .then_some((lo, hi))
}

/// A certified bound on the distance between the surface's two boundary iso curves in
/// the seam's direction (`in_u`), `u = umin` and `u = umax` at each `v` for a seam in u,
/// over `domain` (the surface's natural domain), or `None` when there is no certificate:
/// - a surface evaluated through a B-spline net (a B-spline, a surface of revolution,
///   sphere, torus, extrusion, ball patch; a procedural blend's net within its bound of
///   its definition): the net clamped in that direction at the domain's ends, so its
///   boundary isos are its first and last columns, each pair of those columns' points of
///   one positive weight. Then `C_lo(v) - C_hi(v) = sum_j R_j(v) (P_j - Q_j)` with `R_j`
///   the one rational basis of both, non-negative and summing to one, so the gap is at
///   most `max_j |P_j - Q_j|` (plus twice a blend's bound);
/// - a cone or cylinder ([`rulings_apart`]).
///
/// A plane is never closed; a curve-bounded, STEP, offset or in-volume surface has no
/// certificate here. Neither is accepted.
///
/// # Errors
///
/// Those of the surface's NURB form and evaluations.
fn seam_gap(
    k: &Kernel,
    surface: &Surface,
    in_u: bool,
    domain: &crate::geom::extent2d::Extent2d,
) -> Result<Option<crate::geom::certified::Bounded>> {
    use crate::geom::certified::{distance, gamma, Bounded};
    use crate::geom::vector3d::Point3;
    use crate::nurbs::math::{CPoint, NOW};
    let blend = match surface.kind_with_nurb(k)? {
        SurfaceKind::Plane(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::OffsetSurface(_)
        | SurfaceKind::SrfInVolume(_) => return Ok(None),
        SurfaceKind::Cone(c) => {
            let ends = if in_u {
                (domain.min.x, domain.max.x)
            } else {
                (domain.min.y, domain.max.y)
            };
            return rulings_apart(k, surface, c, in_u, domain, ends);
        }
        SurfaceKind::ProceduralBlend(pb) => pb.def.bound,
        SurfaceKind::BSpline(_)
        | SurfaceKind::BallPatch(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_) => 0.0,
    };
    let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, surface)? else {
        return Ok(None);
    };
    let Some(net) = form.gw_nurb() else {
        return Ok(None);
    };
    let (p, q) = net.degrees();
    let (knots, degree, low, high) = if in_u {
        (net.u_knots(), p, domain.min.x, domain.max.x)
    } else {
        (net.v_knots(), q, domain.min.y, domain.max.y)
    };
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Ok(None);
    };
    let clamped = knots.len() > degree.saturating_mul(2).saturating_add(1)
        && knots
            .iter()
            .take(degree.saturating_add(1))
            .all(|&t| t == first)
        && knots
            .iter()
            .rev()
            .take(degree.saturating_add(1))
            .all(|&t| t == last);
    if !clamped || first != low || last != high {
        return Ok(None);
    }
    let rows: Vec<&[CPoint]> = net.rows().collect();
    let pairs: Vec<(CPoint, CPoint)> = if in_u {
        let (Some(a), Some(b)) = (rows.first(), rows.last()) else {
            return Ok(None);
        };
        a.iter().copied().zip(b.iter().copied()).collect()
    } else {
        let mut pairs = Vec::new();
        for row in &rows {
            let (Some(&a), Some(&b)) = (row.first(), row.last()) else {
                return Ok(None);
            };
            pairs.push((a, b));
        }
        pairs
    };
    let euclid = |c: CPoint| {
        if c.w == NOW {
            Point3::new(c.x, c.y, c.z)
        } else {
            Point3::new(c.x / c.w, c.y / c.w, c.z / c.w)
        }
    };
    let (mut value, mut bound) = (0.0_f64, 0.0_f64);
    for (a, b) in pairs {
        let rational = a.w != NOW;
        if rational != (b.w != NOW) || (rational && !(a.w > 0.0 && a.w == b.w)) {
            return Ok(None);
        }
        let (pa, pb) = (euclid(a), euclid(b));
        let d = distance(pa, pb);
        // (a rational point is a quotient: each coordinate one rounding off)
        let quotient = if rational {
            gamma(1) * (pa.length() + pb.length())
        } else {
            0.0
        };
        value = value.max(d.value);
        bound = bound.max(d.bound + quotient);
    }
    Ok(Some(Bounded {
        value: value + 2.0 * blend,
        bound,
    }))
}

/// The sweep coordinate `t` and the height `h` of a cone or cylinder as a UV point, the sweep
/// in u when `in_u`.
fn swept(in_u: bool, t: f64, h: f64) -> Point2 {
    if in_u {
        Point2::new(t, h)
    } else {
        Point2::new(h, t)
    }
}

/// The distance between the points of a cone or cylinder at `a` and `b`, with a bound.
///
/// A point is `A + r(h) (cos θ X + sin θ Y) + h Z`, and its evaluation is within `gamma(64)`
/// of `|A| + r(h) + |h|`, at most `|A| + 2 |P - A|`: the angle of a parameter inside the domain
/// is its point on the degree-2 rational circle (two levels of de Boor's blends and a quotient,
/// about 14 roundings), turned into the cone's frame (6), its `atan2` and the conversions to
/// and from degrees (7), and then, as at the domain's ends, `cos` and `sin` at two roundings
/// each and the products and sums (10). That is added to the distance's own bound.
///
/// # Errors
///
/// Those of the evaluations.
fn cone_points_apart(
    k: &Kernel,
    surface: &Surface,
    cone: &crate::surface::cone::Cone,
    a: Point2,
    b: Point2,
) -> Result<crate::geom::certified::Bounded> {
    use crate::geom::certified::{distance, gamma, Bounded};
    let origin = cone.rev().position().origin();
    let size = |p: Point3| origin.length() + 2.0 * (p - origin).length();
    let (p, q) = (surface.evaluate_point(k, a)?, surface.evaluate_point(k, b)?);
    let d = distance(p, q);
    Ok(Bounded {
        value: d.value,
        bound: d.bound + gamma(64) * (size(p) + size(q)),
    })
}

/// A certified bound on the distance between the two rulings of a cone or cylinder at the
/// sweep parameters `from` and `to` (its seam's two, for [`seam_gap`]), over `domain`: the
/// seam must be its sweep coordinate (`u`, or `v` when its NURB's u is the linear direction),
/// else `None`. The angle `θ` is a function of the sweep parameter alone and the height `h` and
/// radius `r(h)` affine in the other (`cone_convert_uv_from_nurbs_to_step`), so the two
/// rulings' gap at a height, `|r(h)| 2 |sin(Δθ / 2)|`, is convex along them: its largest is at
/// one of the domain's two ends, the larger of the two corner distances
/// ([`cone_points_apart`]). `θ` is monotone in the sweep parameter, so where the two lie less
/// than half a turn apart no ruling between them is farther from either.
///
/// # Errors
///
/// Those of the evaluations.
fn rulings_apart(
    k: &Kernel,
    surface: &Surface,
    cone: &crate::surface::cone::Cone,
    in_u: bool,
    domain: &crate::geom::extent2d::Extent2d,
    (from, to): (f64, f64),
) -> Result<Option<crate::geom::certified::Bounded>> {
    if in_u == cone.rev().swap_uv() {
        return Ok(None);
    }
    let heights = if in_u {
        [domain.min.y, domain.max.y]
    } else {
        [domain.min.x, domain.max.x]
    };
    let [a, b] = heights
        .map(|h| cone_points_apart(k, surface, cone, swept(in_u, from, h), swept(in_u, to, h)));
    let (a, b) = (a?, b?);
    Ok(Some(crate::geom::certified::Bounded {
        value: a.value.max(b.value),
        bound: a.bound.max(b.bound),
    }))
}

/// `a + b`, its one rounding added to their bounds.
fn sum(
    a: crate::geom::certified::Bounded,
    b: crate::geom::certified::Bounded,
) -> crate::geom::certified::Bounded {
    let value = a.value + b.value;
    crate::geom::certified::Bounded {
        value,
        bound: a.bound + b.bound + crate::geom::certified::gamma(1) * value.abs(),
    }
}

/// Bounds the physical gap over all of those intervals on the replacement surface.
/// Each linear trim is exactly on one clamped boundary, with an image between its two
/// controls. For a parameter beyond the opposite trim, project it onto that interval.
/// This moves it by at most the largest difference between their lower or upper ends.
/// The opposite boundary travels at most its speed bound times that difference, in
/// addition to the gap between the boundaries at the same parameter.
fn unequal_seam_extents_within(
    k: &Kernel,
    surface: &Surface,
    in_u: bool,
    domain: &crate::geom::extent2d::Extent2d,
    lines: &[UvLine],
    tolerance: f64,
) -> Result<bool> {
    use crate::curve::curve::Curve;
    use crate::geom::extent1d::Extent1d;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::srf_basic::Direction;
    use crate::nurbs::srf_tool::p1::extract_iso_crv;

    // Only the actual tensor surface can provide the speeds of its own clamped isos.
    if surface.net_is_fitted()
        || !matches!(
            surface.kind_with_nurb(k)?,
            SurfaceKind::BSpline(_) | SurfaceKind::Torus(_) | SurfaceKind::SurfOfRevolution(_)
        )
    {
        return Ok(false);
    }
    let low = coordinate(domain.min, in_u);
    let high = coordinate(domain.max, in_u);
    let across_lo = coordinate(domain.min, !in_u);
    let across_hi = coordinate(domain.max, !in_u);
    let (mut min_lo, mut max_lo) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_hi, mut max_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut at_low, mut at_high) = (false, false);
    for line in lines {
        let [a, b] = line.points.as_slice() else {
            return Ok(false);
        };
        let end = coordinate(*a, in_u);
        if !line.exact_segment || (end != low && end != high) || coordinate(*b, in_u) != end {
            return Ok(false);
        }
        let (a, b) = (coordinate(*a, !in_u), coordinate(*b, !in_u));
        at_low |= end == low;
        at_high |= end == high;
        if !(a.is_finite() && b.is_finite()) {
            return Ok(false);
        }
        let (lo, hi) = (a.min(b), a.max(b));
        if !(across_lo <= lo && lo < hi && hi <= across_hi) {
            return Ok(false);
        }
        min_lo = min_lo.min(lo);
        max_lo = max_lo.max(lo);
        min_hi = min_hi.min(hi);
        max_hi = max_hi.max(hi);
    }
    if !(at_low && at_high && max_lo < min_hi) {
        return Ok(false);
    }
    let Some(gap) = seam_gap(k, surface, in_u, domain)? else {
        return Ok(false);
    };
    let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, surface)? else {
        return Ok(false);
    };
    let Some(net) = form.gw_nurb() else {
        return Ok(false);
    };
    // seam_gap proved both ends are clamped. Extracting either end copies its boundary
    // controls and knots verbatim; preserve them when wrapping the curve.
    let direction = if in_u { Direction::V } else { Direction::U };
    let interval = Extent1d::from_min_max(min_lo, max_hi);
    let delta = (Ivl::from(max_lo) - Ivl::from(min_lo))
        .hi
        .max((Ivl::from(max_hi) - Ivl::from(min_hi)).hi);
    let mut speed = 0.0_f64;
    for end in [low, high] {
        let iso = extract_iso_crv(net, end, direction)?;
        let boundary = Curve::from(BSplineCurve::from_nurb(iso, 3, true));
        let Some(bound) = boundary.speed_bound(&interval) else {
            return Ok(false);
        };
        if !bound.is_finite() {
            return Ok(false);
        }
        speed = speed.max(bound);
    }
    Ok(
        (Ivl::from(gap.value) + Ivl::from(gap.bound) + Ivl::from(speed) * Ivl::from(delta)).hi
            <= tolerance,
    )
}

/// Whether `surface` keeps every seam `face` meets itself across (none for a face that
/// does not, [`meets_itself`]). The face's UV loops are copied onto the surface it takes,
/// so a seam's edge uses keep their UV lines, which on its own surface are the two ends
/// of the domain in the direction it is closed in (`u = 0` and `u = 2π` for a radius-1
/// cylinder's side). On the new surface the seam has an edge only where both lines lift
/// to one curve, decided exactly, without samples:
/// 1. every use's UV trim curve ([`uv_line`]) lies, by its control points, on one end of
///    the new surface's natural domain in one direction, to the parameters' rounding
///    ([`seam_end`]), and both ends are taken: the lines are the new surface's own seam
///    (a radius-0.5 cylinder's arc-length u of period π puts u = 2π off its domain, a
///    swapped cylinder puts the lines across its seam);
/// 2. the lines cover one interval across the seam ([`line_extent`]), or the uncovered
///    parameter tails of exact linear trims fit the edge's remaining physical tolerance
///    on the actual tensor surface ([`unequal_seam_extents_within`]);
/// 3. the surface's two boundary isos there are within the edge's tolerance, by a
///    certified bound ([`seam_gap`], or [`offset_seam_within`] for an offset of a bare
///    B-spline net; no certificate refuses).
///
/// A use without a UV trim curve has one made on a scratch copy of `b` (as
/// `NormalizedEvaluate` makes it), so `b` is not changed. An edge whose uses all share one
/// UV line (a slit) lifts to one curve on any surface and is not a seam.
///
/// # Errors
///
/// Those of the topology queries, of the scratch copy and the UV trim curves, and of the
/// surface's NURB form and evaluations.
fn keeps_seams(k: &Kernel, b: &mut Brep, face: FaceId, surface: &Surface) -> Result<bool> {
    seams_kept(k, b, face, surface, false)
}

/// [`keeps_seams`], and with `off_the_seam`, on a cone or cylinder, the lines may lie off their
/// ends and cover uneven intervals by more than rounding (#27457: a cut ends a trim where it
/// found the intersection, 3.5e-11 off the seam, and the body is valid). How far each lifts off
/// the boundary iso ([`rulings_apart`]) and past the other ([`cone_points_apart`]) is then
/// added to the gap of 3: by the triangle inequality the lines lift within the edge's tolerance
/// of each other.
///
/// # Errors
///
/// Those of [`keeps_seams`].
fn seams_kept(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    surface: &Surface,
    off_the_seam: bool,
) -> Result<bool> {
    use crate::topology::edgeuse::{get_or_create_uv_trim_curve, p1 as eu1};
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let cone = match surface.kind_with_nurb(k)? {
        SurfaceKind::Cone(c) if off_the_seam => Some(c),
        _ => None,
    };
    let mut scratch: Option<Brep> = None;
    for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
        let mut uses = Vec::new();
        for u in crate::topology::edge::edgeuses(b, e, None, None)? {
            if eu1::face(b, u)? == Some(face) {
                uses.push(u);
            }
        }
        // (each side of the face has its own edge use: two for an ordinary edge)
        if uses.len() <= 2 {
            continue;
        }
        let mut lines = Vec::new();
        for &u in &uses {
            let line = if let Some(c) = eu1::uv_trim_curve(b, u)?.0 {
                uv_line(k, c)?
            } else {
                let s = match &mut scratch {
                    Some(s) => s,
                    slot => slot.insert(b.clone_standing_for_self()?),
                };
                let _ = get_or_create_uv_trim_curve(k, s, u, false, false, true)?;
                match eu1::uv_trim_curve(s, u)?.0 {
                    Some(c) => uv_line(k, c)?,
                    None => None,
                }
            };
            let Some(line) = line else {
                return Ok(false);
            };
            lines.push(line);
        }
        let one_line = |a: &UvLine, c: &UvLine| {
            a.points == c.points || a.points.iter().rev().eq(c.points.iter())
        };
        if let Some(first) = lines.first() {
            if lines.iter().all(|l| one_line(first, l)) {
                continue;
            }
        }
        let tolerance = crate::topology::edge::tolerance(b, e)?;
        let mut kept = false;
        for in_u in [true, false] {
            let ((low, high), (across_lo, across_hi)) = if in_u {
                ((domain.min.x, domain.max.x), (domain.min.y, domain.max.y))
            } else {
                ((domain.min.y, domain.max.y), (domain.min.x, domain.max.x))
            };
            let Some(ends) = lines
                .iter()
                .map(|l| match seam_end(l, in_u, low, high) {
                    Some(SeamEnd::Low) => Some((SeamEnd::Low, low)),
                    Some(SeamEnd::High) => Some((SeamEnd::High, high)),
                    None => cone.and_then(|_| seam_end_near(l, in_u, low, high)),
                })
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            // (the lines on each end, and the farthest any of them reaches from it)
            let reach = |end: SeamEnd, farther: fn(f64, f64) -> f64| {
                ends.iter()
                    .filter(|(e, _)| *e == end)
                    .map(|&(_, reach)| reach)
                    .reduce(farther)
            };
            let (Some(from_low), Some(from_high)) = (
                reach(SeamEnd::Low, f64::max),
                reach(SeamEnd::High, f64::min),
            ) else {
                continue;
            };
            let r = uv_rounding(
                across_lo
                    .abs()
                    .max(across_hi.abs())
                    .max((across_hi - across_lo).abs()),
            );
            let Some(extents) = lines
                .iter()
                .map(|l| line_extent(l, in_u, r))
                .collect::<Option<Vec<_>>>()
            else {
                return Ok(false);
            };
            let Some(&(lo, hi)) = extents.first() else {
                return Ok(false);
            };
            // (how far the lines' intervals differ, where they do by more than rounding)
            let uneven = extents
                .iter()
                .flat_map(|&(a, c)| [(lo, a), (hi, c)])
                .filter(|&(x, y)| (x - y).abs() > r);
            let mut apart = Vec::new();
            if let Some(c) = cone {
                for (end, reach) in [(low, from_low), (high, from_high)] {
                    if reach != end {
                        let Some(off) = rulings_apart(k, surface, c, in_u, &domain, (end, reach))?
                        else {
                            return Ok(false);
                        };
                        apart.push(off);
                    }
                }
                for (x, y) in uneven {
                    let (x, y) = (swept(in_u, low, x), swept(in_u, low, y));
                    apart.push(cone_points_apart(k, surface, c, x, y)?);
                }
            } else if uneven.count() > 0 {
                kept = unequal_seam_extents_within(k, surface, in_u, &domain, &lines, tolerance)?;
                break;
            }
            let closed_within = match surface.kind_with_nurb(k)? {
                SurfaceKind::OffsetSurface(offset) => {
                    offset_seam_within(k, offset, in_u, &domain, tolerance)?
                }
                _ => match seam_gap(k, surface, in_u, &domain)? {
                    Some(gap) => apart.into_iter().fold(gap, sum).at_most(tolerance).is_yes(),
                    None => false,
                },
            };
            if !closed_within {
                return Ok(false);
            }
            kept = true;
            break;
        }
        if !kept {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether an [`OffsetSurface`](crate::surface::offset_surface::OffsetSurface) of a bare
/// B-spline net (a B-spline, surface of revolution or extrusion) keeps its seam in
/// `in_u`'s direction over `domain` within `tolerance`, without samples: by the triangle
/// inequality, `|O_lo - O_hi| <= |S_lo - S_hi| + |d| |N_lo - N_hi|`. When `d == 0` the
/// base's position certificate ([`seam_gap`]) suffices; otherwise the base's position gap
/// is certified within `tolerance / 2` and
/// [`seam_normals_within`](crate::offset::construction::sheets::seam_normals_within)
/// certifies `|d| |N_lo - N_hi| <= tolerance / 2` over every pair of patches meeting
/// across the seam. Any other base kind (including a cone or nested offset) has no
/// certificate here and is refused.
///
/// # Errors
///
/// Those of the base surface's NURB form, [`seam_gap`] and [`seam_normals_within`].
fn offset_seam_within(
    k: &Kernel,
    offset: &crate::surface::offset_surface::OffsetSurface,
    in_u: bool,
    domain: &crate::geom::extent2d::Extent2d,
    tolerance: f64,
) -> Result<bool> {
    let d = offset.offset_distance();
    if !(d.is_finite() && tolerance.is_finite() && tolerance >= 0.0) {
        return Ok(false);
    }
    offset.with_extended_base_surface(|ext| {
        let base = ext.unwrap_or_else(|| offset.base_surface());
        if !matches!(
            base.kind_with_nurb(k)?,
            SurfaceKind::BSpline(_)
                | SurfaceKind::SurfOfRevolution(_)
                | SurfaceKind::SurfOfExtrusion(_)
        ) {
            return Ok(false);
        }
        let Some(gap) = seam_gap(k, base, in_u, domain)? else {
            return Ok(false);
        };
        if d == 0.0 {
            return Ok(gap.at_most(tolerance).is_yes());
        }
        if !gap.at_most(0.5 * tolerance).is_yes() {
            return Ok(false);
        }
        let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, base)? else {
            return Ok(false);
        };
        let Some(net) = form.gw_nurb() else {
            return Ok(false);
        };
        crate::offset::construction::sheets::seam_normals_within(net, in_u, d, tolerance)
    })
}

/// A checked rigid motion of a face. Keep the original axis and displacement for
/// exact tangency decisions, which rounding a transformed frame could change.
#[derive(Debug)]
pub struct FaceMotion {
    axis: Vec3,
    translate: Vec3,
    angle: f64,
    placement: Axis2Placement,
    /// The point the rotation axis passes through, and the axis as the unit vector the
    /// placement turns about: what a fraction of the motion needs
    /// ([`super::local_events`]).
    origin: Vec3,
    unit: Vec3,
}

impl FaceMotion {
    /// Rotate about `axis` through `origin` by `angle` radians, then translate.
    ///
    /// # Errors
    /// A non-finite argument, a zero rotation axis, or an overflowing placement.
    pub fn new(translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Self> {
        let invalid = |reason| SolidError::invalid_input("FaceMotion::new", reason);
        let finite = |p: Vec3| p.to_array().into_iter().all(f64::is_finite);
        if !(finite(origin) && finite(translate) && angle.is_finite()) {
            return Err(invalid("non-finite pivot, translation or angle"));
        }
        let (_, unit) = axis
            .length_and_unit()
            .ok_or_else(|| invalid("non-finite or zero rotation axis"))?;
        let mut placement = Axis2Placement::IDENTITY;
        if angle != 0.0 {
            placement.rotate_about_axis_at_point(angle, origin, unit);
        }
        placement.translate(translate);
        if !finite(placement.origin()) {
            return Err(invalid("the pivoted motion overflows its placement"));
        }
        Ok(Self {
            axis,
            translate,
            angle,
            placement,
            origin,
            unit,
        })
    }

    /// The motion's parts as given and checked: the translation, the point the axis passes
    /// through, the unit axis and the angle in radians. The rotation comes first.
    pub(crate) const fn parts(&self) -> (Vec3, Vec3, Vec3, f64) {
        (self.translate, self.origin, self.unit, self.angle)
    }

    /// How far the motion has gone at the fraction `t` of it: the translation's length (mm) and
    /// the size of the turn (radians, not signed), each times `t`. For a refusal that says how
    /// much of a move builds (DM-1.1 of tangency-labs/solidcraft#16449).
    #[must_use]
    pub fn reach(&self, t: f64) -> (f64, f64) {
        (self.translate.length() * t, self.angle.abs() * t)
    }
}

/// A face's support where a [`FaceMotion`] takes it ([`transformed_face_surface`]).
#[derive(Debug)]
pub struct MovedSupport {
    /// The support moved.
    pub surface: Surface,
    /// Whether it is turned by a right angle or more, what turns it onto itself left out: a
    /// direction on the face and the same direction moved may then be opposite, so comparing the
    /// two tells nothing (`OffsetExecutive::set_turned_over`, solidcraft#39008). So for a ball or
    /// a cylinder whose face comes to lie on the far side (`lands_on_its_far_side`): `surface` is
    /// then moved by the whole motion.
    pub turned_over: bool,
    /// The support of a ball or a cylinder moved by the whole motion, where `surface` leaves out
    /// a turn onto itself of no more than a right angle: the same points with the poles and the seam
    /// elsewhere. [`local_operation_moved`] takes it where `surface` is refused.
    pub as_asked: Option<Surface>,
}

/// Not upstream (solidcraft#39008): `motion` as it moves the support `own` of a face whose middle
/// is at `uv`, without the part that takes the support onto itself, and whether what is left
/// turns it by a right angle or more.
///
/// A sphere turned about its centre, or any other analytic support about its axis (a plane: its
/// normal), is the same set of points with other parameters. The neighbours bound the face, not
/// the parameters: a dome turned over and moved up is the dome moved up, but its pole and its
/// seam would lie on the far side. So a sphere only moves with its centre; a plane, a cylinder,
/// a torus and a surface of revolution tilt by the least turn that takes the axis where the
/// motion does, a plane's, a cylinder's and a torus's axis either way round (a plane turned over
/// is the same plane, and the local operation turns a new surface's normal to the old one's side),
/// and a plane slides along itself and a cylinder along its axis no further than the tilt takes
/// them: a flat turned in its own plane by more than its walls allow no longer covered them.
///
/// `None`: `motion` itself, where it has no such part, the support has none that is known, or what
/// is left turns it by a right angle or more.
///
/// # Errors
///
/// Those of evaluating a plane or a cylinder at `uv`.
fn motion_of_support(
    k: &Kernel,
    own: &Surface,
    uv: Point2,
    motion: &FaceMotion,
) -> Result<(Option<Axis2Placement>, bool)> {
    use AnalyticSupport as A;
    if motion.angle == 0.0 {
        return Ok((None, false));
    }
    let given = &motion.placement;
    let whole_turn = det::cos(motion.angle) <= 0.0;
    let axis_of = |p: &Axis2Placement| (p.origin(), p.z_axis());
    // the axis, whether either of its senses is the same support, and whether the support
    // slides along its axis, or square to it, on itself
    let ((at, axis), either_way, slides_along, slides_across) = match AnalyticSupport::of(own) {
        Some(A::Sphere { placement, .. }) => {
            let mut moved = Axis2Placement::IDENTITY;
            let centre = placement.origin();
            moved.translate(given.transform_point(centre) - centre);
            return Ok((Some(moved), false));
        }
        Some(A::Plane { placement, .. }) => {
            let middle = own.evaluate_point(k, uv)?;
            ((middle, placement.z_axis()), true, false, true)
        }
        Some(A::Cylinder { placement, .. }) => {
            let (origin, axis) = axis_of(&placement);
            let along = (own.evaluate_point(k, uv)? - origin).dot(axis);
            let at = origin + axis * along;
            ((at, axis), true, true, false)
        }
        Some(A::Torus { placement, .. }) => (axis_of(&placement), true, false, false),
        Some(A::Cone { placement, .. }) => (axis_of(&placement), false, false, false),
        None => match own.kind() {
            SurfaceKind::SurfOfRevolution(r) => (axis_of(&r.position), false, false, false),
            _ => return Ok((None, whole_turn)),
        },
    };
    // (a turn square to the axis is the least one already, up to a right angle)
    let square = exact::dot(motion.axis, axis).is_some_and(|d| exact::is_zero(&d));
    if square && !whole_turn {
        return Ok((None, false));
    }
    let mut onto = given.transform_vector(axis);
    if either_way && onto.dot(axis) < 0.0 {
        onto = -onto;
    }
    let (across, along) = (axis.cross(onto), axis.dot(onto));
    // (tilted by a right angle or more nothing is told by comparing, and near half a turn `across`
    // is all rounding and names no line to turn about: the motion as it is)
    if along <= 0.0 {
        return Ok((None, true));
    }
    let mut moved = Axis2Placement::IDENTITY;
    if let Some((sine, about)) = across.length_and_unit() {
        moved.rotate_about_axis_at_point(det::atan2(sine, along), at, about);
    }
    let mut by = given.transform_point(at) - at;
    if slides_across {
        by = onto * by.dot(onto);
    }
    if slides_along {
        by = by - onto * by.dot(onto);
    }
    moved.translate(by);
    Ok((Some(moved), false))
}

/// Not upstream (solidcraft#39008): whether `motion`, which turns by more than a right angle, takes
/// the face of `own` over `domain` to the far side of its ball or cylinder, `moved` being where that
/// comes to lie.
///
/// A ball's top turned over about its apex is the bottom of the ball above it: the body under it
/// ends in a dish, and no longer in the top of the moved ball, which lies past it. Turned over about
/// the ball's centre instead, and moved a little, the ball is where it was but for that little, and
/// the body still ends in its top. The two differ in where the ball goes: with `out` the direction
/// from its centre (its axis) in which the face lies, the far side is the nearer one to the face's
/// middle `centre + radius out` where that point lies on the other side of the moved centre. About a
/// line through the middle that is so past a right angle and not before it.
///
/// The whole wall of a pin and a whole ball lie in no direction: they have no side to turn over, and
/// are only moved. `false` for any other surface.
///
/// # Errors
///
/// Those of evaluating `own`.
fn lands_on_its_far_side(
    k: &Kernel,
    own: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    moved: &Surface,
    motion: &FaceMotion,
) -> Result<bool> {
    // (evenly spread, so that all round an axis they cancel)
    const SPREAD: [f64; 4] = [0.125, 0.375, 0.625, 0.875];
    use AnalyticSupport as A;
    // the centre, and the axis (none: zero), from which a point's direction is measured
    let centre = |s: &Surface| match A::of(s) {
        Some(A::Sphere { placement, radius }) => Some(((placement.origin(), Vec3::ZERO), radius)),
        Some(A::Cylinder { placement, radius }) => {
            Some(((placement.origin(), placement.z_axis()), radius))
        }
        _ => None,
    };
    let (Some((was, radius)), Some((now, _))) = (centre(own), centre(moved)) else {
        return Ok(false);
    };
    let from = |(origin, axis): (Point3, Vec3), p: Point3| {
        let v = p - origin;
        v - axis * v.dot(axis)
    };
    let mut sum = Vec3::ZERO;
    for u in SPREAD {
        for v in SPREAD {
            sum += from(was, own.evaluate_point(k, domain.evaluate(u, v))?);
        }
    }
    // the mean direction, nothing but rounding where they cancel
    if sum.length() <= 16.0 * radius.abs() * EFF_ZERO {
        return Ok(false);
    }
    let out = sum.unitize_or_z();
    if motion.placement.transform_vector(out).dot(out) >= 0.0 {
        return Ok(false);
    }
    // the face's middle: on a cylinder at the height of its domain's
    let along = |(_, axis): (Point3, Vec3), v: Vec3| axis * v.dot(axis);
    let middle = own.evaluate_point(k, domain.evaluate(0.5, 0.5))?;
    let middle = was.0 + along(was, middle - was.0) + out * radius.abs();
    Ok(from(now, middle).dot(out) < 0.0)
}

/// The selected face's support under `motion`, without the part of it that takes the support
/// onto itself (`motion_of_support`). Returns `None` for an invariant
/// support; otherwise the replacement is an independent copy, including its definition.
///
/// # Errors
///
/// A missing face or surface, a motion the surface transform cannot represent,
/// or the copy or transform's own error.
pub fn transformed_face_surface(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    motion: &FaceMotion,
) -> Result<Option<MovedSupport>> {
    const TRANSFORM: &str = "topology::brep::local_operation::transformed_face_surface";
    let invalid = |reason| SolidError::invalid_input(TRANSFORM, reason);
    let (translate, axis, angle) = (motion.translate, motion.axis, motion.angle);
    let own = face_ops::surface(b, face)?
        .ok_or_else(|| SolidError::topology(TRANSFORM, TopologyFailure::FaceWithoutSurface))?;
    if angle == 0.0 && translate == Vec3::ZERO {
        return Ok(None);
    }

    // Test a translation on the original support: adding it to a distant origin
    // can round a tangent vector out of its plane, or erase a real normal move.
    let invariant = match own.kind() {
        SurfaceKind::Plane(p) => {
            let p = p.position();
            let (x, y) = (p.x_axis(), p.y_axis());
            if spans(p) == Some(true)
                && (angle == 0.0
                    || [x, y]
                        .into_iter()
                        .all(|v| exact::dot(v, axis).is_some_and(|d| exact::is_zero(&d))))
            {
                exact::det3(x, y, translate).map(|d| exact::is_zero(&d))
            } else {
                None
            }
        }
        SurfaceKind::Cone(c) if angle == 0.0 && c.cylinder => {
            let p = &c.rev.position;
            exact::dot(p.x_axis(), translate)
                .zip(exact::dot(p.y_axis(), translate))
                .map(|(x, y)| exact::is_zero(&x) && exact::is_zero(&y))
        }
        SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) if angle == 0.0 => {
            Some(false)
        }
        SurfaceKind::BSpline(net) if angle == 0.0 && own.procedural_definition().is_none() => {
            net_slides_in_plane(net, translate)
        }
        _ => None,
    };
    if invariant == Some(true) {
        return Ok(None);
    }
    let uv = b.face(face)?.uv_domain.evaluate(0.5, 0.5);
    let (left, turned_over) = motion_of_support(k, own, uv, motion)?;
    // (a turn of the support onto itself, to the transform's resolution. A push below that
    // resolution beside such a turn is left out with it: the face stays within `EFF_ZERO` of where it
    // was sent, and what is left holds the turn's rounding too, so the push can't be told from it)
    if left.is_some_and(|left| left.is_identity(EFF_ZERO)) {
        return Ok(None);
    }
    let placement = left.unwrap_or(motion.placement);
    // The surface transform itself skips placements within EFF_ZERO of identity.
    // That is not a proof of an invariant support. Do not retrim on an unmoved
    // copy (or silently accept a genuinely normal displacement) in that case.
    if placement.is_identity(EFF_ZERO) {
        return Err(invalid(
            "the face's rigid motion is below the surface transform's resolution",
        ));
    }
    let mut moved = own.copy(k)?;
    moved.transform(k, &placement, None)?;
    if is_own_surface(own, &moved) {
        if invariant == Some(false) {
            return Err(invalid(
                "the displacement is not resolved on the face's support",
            ));
        }
        return Ok(None);
    }
    // (solidcraft#39008) turned over onto its far side the face is no longer the side it was: the
    // surface goes where it was sent, poles and seam with it, and is met as upstream meets it
    if det::cos(angle) <= 0.0 {
        let domain = b.face(face)?.uv_domain;
        if lands_on_its_far_side(k, own, &domain, &moved, motion)? {
            let mut surface = own.copy(k)?;
            surface.transform(k, &motion.placement, None)?;
            return Ok(Some(MovedSupport {
                surface,
                turned_over: true,
                as_asked: None,
            }));
        }
    }
    // (solidcraft#39008) a tilt of a shallow ball top about its apex shifts the ball's centre far
    // sideways, and shifted only, its pole leaves the top, where the turn as asked holds it: the
    // extended offset keeps a pole and a seam where the face has them. So a cylinder's seam. Past
    // a right angle (90 degrees in radians is a hair less than one) a direction on the face and the
    // same one turned tell nothing of each other, and the wrong side of the ball was taken without
    // a message
    let turned_onto_itself = left.is_some() && det::cos(angle) > 0.0;
    let as_asked = if turned_onto_itself && is_ball_or_cylinder(own) {
        let mut asked = own.copy(k)?;
        asked.transform(k, &motion.placement, None)?;
        Some(asked)
    } else {
        None
    };
    Ok(Some(MovedSupport {
        surface: moved,
        turned_over,
        as_asked,
    }))
}

/// A bare net whose control points all lie in a plane parallel to `delta` slides
/// in that plane. A chord not parallel to `delta` nominates the second direction;
/// rounding that chord cannot produce a false positive: [`net_plane_coordinate`]
/// tests every homogeneous point against the two *stored* directions exactly.
fn net_slides_in_plane(net: &BSplineSurface, delta: Vec3) -> Option<bool> {
    let mut pts = net.gw_nurb()?.rows().flatten().map(|c| {
        let h = Vec3::new(c.x, c.y, c.z);
        if c.w == NOW {
            h
        } else {
            h / c.w
        }
    });
    let origin = pts.next()?;
    let chord = pts.map(|p| p - origin).find(|&v| {
        exact::cross(delta, v).is_some_and(|cross| cross.iter().any(|c| !exact::is_zero(c)))
    })?;
    net_plane_coordinate(net, delta, chord).map(|_| true)
}

/// Whether `given` is the surface `own` lies on, exactly: both of one analytic kind
/// ([`AnalyticSupport`]) with equal radii and semi-angle, and the same placement where it
/// matters, each comparison made without rounding (error-free products and sums,
/// [`exact`]):
/// - a plane: the plane `own` spans (its origin and its two axes) holds the given plane's
///   origin, and its two axes span the same plane;
/// - a cylinder: the same axis line (either sense);
/// - a cone: the same axis line and sense and the same origin (where its radius is the
///   base radius), or the opposite sense with the semi-angle negated;
/// - a sphere: the same centre;
/// - a torus: the same centre and axis line (either sense).
///
/// Not a tolerance: a surface off by a rounding is another surface, and its face moves.
/// A placement whose products fall out of the exact range (a subnormal coordinate, or a
/// product that could underflow: [`exact`]) is not shown the same either, and its face
/// moves to the given surface. The extent and parametrisation are not compared (a face's
/// surface is extended as its neighbours need, whatever its extent, and its own copy keeps
/// its own parameters).
fn is_own_surface(own: &Surface, given: &Surface) -> bool {
    use AnalyticSupport as A;
    let (Some(own), Some(given)) = (AnalyticSupport::of(own), AnalyticSupport::of(given)) else {
        return false;
    };
    match (own, given) {
        (A::Plane { placement: p, .. }, A::Plane { placement: q, .. }) => same_plane(&p, &q),
        (
            A::Cylinder {
                placement: p,
                radius: r,
            },
            A::Cylinder {
                placement: q,
                radius: s,
            },
        ) => r == s && same_axis(&p, &q),
        (
            A::Cone {
                placement: p,
                base_radius: r,
                semi_angle_deg: a,
            },
            A::Cone {
                placement: q,
                base_radius: s,
                semi_angle_deg: b,
            },
        ) => {
            // (the axes are parallel exactly, so their unit z axes' dot is +-1 to
            // rounding: its sign is the sense)
            let same_sense = p.z_axis().dot(q.z_axis()) > 0.0;
            r == s
                && (if same_sense { a == b } else { a == -b })
                && same_point(p.origin(), q.origin())
                && same_axis(&p, &q)
        }
        (
            A::Sphere {
                placement: p,
                radius: r,
            },
            A::Sphere {
                placement: q,
                radius: s,
            },
        ) => r == s && same_point(p.origin(), q.origin()),
        (
            A::Torus {
                placement: p,
                major_radius: r1,
                minor_radius: r2,
            },
            A::Torus {
                placement: q,
                major_radius: s1,
                minor_radius: s2,
            },
        ) => r1 == s1 && r2 == s2 && same_point(p.origin(), q.origin()) && same_axis(&p, &q),
        _ => false,
    }
}

fn same_point(a: Vec3, b: Vec3) -> bool {
    a.x == b.x && a.y == b.y && a.z == b.z
}

/// Whether `p`'s axes span a plane, exactly; `None` when a product is out of the exact
/// range ([`exact`]).
fn spans(p: &Axis2Placement) -> Option<bool> {
    Some(
        exact::cross(p.x_axis(), p.y_axis())?
            .iter()
            .any(|c| !exact::is_zero(c)),
    )
}

/// Whether the plane `p` spans (its origin and its two axes) is the one `q` spans: `q`'s
/// axes lie in `p`'s and its origin on it, each determinant exact. A product out of the
/// exact range ([`exact`]: a subnormal coordinate, or one that underflows) is not shown
/// the same: false.
fn same_plane(p: &Axis2Placement, q: &Axis2Placement) -> bool {
    let (a, b, o) = (p.x_axis(), p.y_axis(), p.origin());
    let (x, y, g) = (q.x_axis(), q.y_axis(), q.origin());
    let same = || {
        Some(
            spans(p)?
                && spans(q)?
                && exact::is_zero(&exact::det3(a, b, x)?)
                && exact::is_zero(&exact::det3(a, b, y)?)
                && exact::is_zero(&exact::sub(&exact::det3(a, b, g)?, &exact::det3(a, b, o)?)),
        )
    };
    same().unwrap_or(false)
}

/// Whether `p`'s z axis line (through its origin along `x × y`) is `q`'s, either sense:
/// `q`'s axis `x' × y'` is normal to `p`'s x and y axes (so parallel to `x × y`), and the
/// origins' difference is too, each product exact. A product out of the exact range
/// ([`exact`]) is not shown the same: false.
fn same_axis(p: &Axis2Placement, q: &Axis2Placement) -> bool {
    let (a, b, o) = (p.x_axis(), p.y_axis(), p.origin());
    let (x, y, g) = (q.x_axis(), q.y_axis(), q.origin());
    let same = || {
        Some(
            spans(p)?
                && spans(q)?
                && exact::is_zero(&exact::det3(x, y, a)?)
                && exact::is_zero(&exact::det3(x, y, b)?)
                && exact::is_zero(&exact::sub(&exact::dot(a, g)?, &exact::dot(a, o)?))
                && exact::is_zero(&exact::sub(&exact::dot(b, g)?, &exact::dot(b, o)?)),
        )
    };
    same().unwrap_or(false)
}

/// Whether an edge of `b` bounds one face alone: `b` is an open sheet, no solid (solidcraft#38616).
///
/// # Errors
///
/// Those of the topology queries.
fn has_a_free_edge(b: &Brep) -> Result<bool> {
    for e in bp1::edges(b, None)? {
        if crate::topology::edgeuse::p1::edge_is_lamina(b, e)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether every edge of `face` is lamina (`SmEdge::IsLamina`): the face is a lone
/// sheet's face, its two face uses the same face, so no edge of it is rebuilt from
/// another face's surface; the face constructor lifts the face's own UV trims onto
/// whatever surface it is given.
fn a_lone_lamina_face(b: &Brep, face: FaceId) -> Result<bool> {
    let edges = face4::edges(b, face, None, false, None)?;
    if edges.is_empty() {
        return Ok(false);
    }
    for e in edges {
        if !crate::topology::edgeuse::p1::edge_is_lamina(b, e)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The origin of `p`'s plane moved along `q`'s rounded normal onto `q`'s plane: `None`
/// unless both frames span planes, `p`'s axes lie in `q`'s, their orientations agree, and
/// the distance and moved origin are finite. Containment and displacement use exact
/// determinants of `q`'s stored axes, not perpendicularity to its rounded normal.
fn own_plane_moved_origin(p: &Axis2Placement, q: &Axis2Placement) -> Option<Vec3> {
    let (a, b, o) = (p.x_axis(), p.y_axis(), p.origin());
    let (x, y, m, g) = (q.x_axis(), q.y_axis(), q.z_axis(), q.origin());
    if !spans(p)? || !spans(q)? {
        return None;
    }
    // parallel: own's axes lie in the given plane
    if !exact::is_zero(&exact::det3(x, y, a)?) || !exact::is_zero(&exact::det3(x, y, b)?) {
        return None;
    }
    // the same way round: (a × b) · given_z is positive, with no unresolved overflow
    let orientation = exact::det3(a, b, m)?;
    if !orientation.iter().all(|c| c.is_finite()) || exact::sign(&orientation) <= 0 {
        return None;
    }
    // det(x, y, o + m*d) = det(x, y, g), using separate determinants rather than
    // rounding g-o before the proof. m need not be exactly perpendicular to x and y.
    let numerator = exact::to_f64(&exact::sub(&exact::det3(x, y, g)?, &exact::det3(x, y, o)?));
    let denominator_expansion = exact::det3(x, y, m)?;
    if exact::sign(&denominator_expansion) <= 0 {
        return None;
    }
    let denominator = exact::to_f64(&denominator_expansion);
    if !(numerator.is_finite() && denominator.is_finite() && denominator > 0.0) {
        return None;
    }
    let distance = numerator / denominator;
    if !distance.is_finite() {
        return None;
    }
    let origin = o + m * distance;
    [origin.x, origin.y, origin.z]
        .iter()
        .all(|c| c.is_finite())
        .then_some(origin)
}

/// The common coordinate `det(x, y, H_i)/w_i` of all the net's control points,
/// as its first point's weight and determinant. Exact even for a rational net:
/// compare the cross products of the two fractions, not rounded Euclidean points.
fn net_plane_coordinate(net: &BSplineSurface, x: Vec3, y: Vec3) -> Option<(f64, Vec<f64>)> {
    let nurb = net.gw_nurb()?;
    let weight = |c: &CPoint| if c.w == NOW { 1.0 } else { c.w };
    let first = nurb.rows().flatten().next()?;
    let (w0, a0) = (
        weight(first),
        exact::det3(x, y, Vec3::new(first.x, first.y, first.z))?,
    );
    if !(w0.is_finite() && w0 > 0.0) {
        return None;
    }
    for point in nurb.rows().flatten() {
        let wi = weight(point);
        if !(wi.is_finite() && wi > 0.0) {
            return None;
        }
        let ai = exact::det3(x, y, Vec3::new(point.x, point.y, point.z))?;
        let common = exact::sub(&exact::scale(&ai, w0)?, &exact::scale(&a0, wi)?);
        if !exact::is_zero(&common) {
            return None;
        }
    }
    Some((w0, a0))
}

/// The translation along `q`'s rounded normal that moves `net`'s plane onto `q`'s plane.
/// Exact determinants of `q`'s stored axes prove the homogeneous control points have
/// the same plane coordinate per positive finite weight. The displacement uses the
/// matching determinant ratio; its doubles are estimates ([`exact::to_f64`]). The sense
/// is `own`'s evaluated normal against `q`'s rounded normal, finite and positive.
fn net_moved_translation(
    net: &BSplineSurface,
    k: &Kernel,
    own: &Surface,
    q: &Axis2Placement,
) -> Option<Vec3> {
    let (x, y, m, g) = (q.x_axis(), q.y_axis(), q.z_axis(), q.origin());
    // a degenerate given frame has no normal to be parallel to (`z_axis` is (0, 0, 1) for
    // parallel or zero axes)
    if !spans(q)? {
        return None;
    }
    // det(x, y, H_i)*w0 = det(x, y, H_0)*wi, not H_i dot m: unitizing the
    // cross product rounds m, so its exact perpendicular plane can differ from q's.
    let (w0, a0) = net_plane_coordinate(net, x, y)?;
    // a net whose normal cannot be evaluated is not shown this construction
    let domain = own.natural_uv_domain_with_nurb(k).ok()?;
    let own_normal = own
        .evaluate_normal(k, domain.mid(), Side::Left, Side::Left)
        .ok()?;
    let sense = own_normal.dot(m);
    if !(sense.is_finite() && sense > 0.0) {
        return None;
    }
    // det(x,y,H_i + wi*m*d) = wi*det(x,y,g), so
    // d = (w0*det(x,y,g) - det(x,y,H_0)) / (w0*det(x,y,m)).
    let numerator = exact::to_f64(&exact::sub(&exact::scale(&exact::det3(x, y, g)?, w0)?, &a0));
    if !numerator.is_finite() {
        return None;
    }
    let denominator_expansion = exact::scale(&exact::det3(x, y, m)?, w0)?;
    if exact::sign(&denominator_expansion) <= 0 {
        return None;
    }
    let denominator = exact::to_f64(&denominator_expansion);
    if !(denominator.is_finite() && denominator > 0.0) {
        return None;
    }
    let distance = numerator / denominator;
    if !distance.is_finite() {
        return None;
    }
    let translation = m * distance;
    [translation.x, translation.y, translation.z]
        .iter()
        .all(|c| c.is_finite())
        .then_some(translation)
}

/// (not upstream, #21188) The moved cone `new` of a face on the cone `own`, as `own` moved
/// along its axis onto it and run on to its apex, where the face's UV domain runs past `new`'s
/// apex.
///
/// A cone's offset keeps the face's parameters, at `S + d n`, and is truncated at its new apex
/// ([`Cone::create_offset_surface`]). Moved toward its axis by more than an edge's radius over
/// the cosine of the semi-angle, that edge's image `r - d cos θ` has passed the axis: it lifts
/// onto no surface past the apex, and the moved face is built without it, its loop open (a
/// countersink's cone between a hole r 2 and a well r 4, moved 2.9 off the material: the
/// hole's circle at `2 - 2.9 cos 45° < 0`). The same cone is `own` moved along its axis by the
/// distance between their apexes ([`Cone::moved_along_axis_to_apex`], built as the offset's
/// truncation is, its apex exactly on the axis). There each of the face's parameters keeps the
/// radius it has on `own`: the face's whole domain lies on the cone and each edge lifts onto
/// the circle of its own radius (for a neighbour on the same axis, the circle the neighbour
/// meets the cone in). The edges are rebuilt from there where the new surfaces meet, as every
/// moved face's are.
///
/// `None`, and the cone used as it came, unless both are cones with apexes (not cylinders)
/// without a procedural definition, the face's domain is inside `own`'s and not inside
/// `new`'s, and the moved cone holds the face's domain and, over all of it, is `own`'s NURB
/// moved by the shift at each parameter and lies within `tolerance` of `new`'s cone, on its own
/// nappe, more than `tolerance` in radius from its apex. That is proved, nothing sampled
/// (solidcore#3472): the moved cone against `own` at the same parameters by
/// [`Cone::moved_parameter_gap`] (on the two NURBs, over `own`'s whole domain: the moved cone
/// is built over `own`'s sweep, so on a cone whose arcs have other weights each parameter
/// lands at another angle and it is not taken); its distance from
/// `new`'s cone by [`implicit::off_surface_bound`] (the cone's equation in Bernstein form
/// on its net cut to the face's domain), and `new`'s radius `r + t s` over that cut by
/// [`implicit::cone_radius_floor`] (linear in the height, the cut in its control points'
/// hull).
///
/// With `to_apex`, a face that runs to `own`'s apex is taken too (#31521): where its end there
/// lies within `tolerance` of `new`'s apex, the last two proofs are made over the half of the
/// domain away from it ([`domain_past_apex`]).
///
/// [`Cone::create_offset_surface`]: crate::surface::cone::Cone::create_offset_surface
/// [`Cone::moved_along_axis_to_apex`]: crate::surface::cone::Cone::moved_along_axis_to_apex
/// [`Cone::moved_parameter_gap`]: crate::surface::cone::Cone::moved_parameter_gap
///
/// # Errors
///
/// Those of the apexes and the construction, of the moved cone's NURB form
/// (`as_b_spline`) and of [`implicit::off_surface_bound`]'s and
/// [`implicit::cone_radius_floor`]'s reading of its cut.
pub(crate) fn moved_cone_past_its_apex(
    k: &Kernel,
    own: &Surface,
    new: &Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
    tolerance: f64,
    to_apex: bool,
) -> Result<Option<Surface>> {
    use crate::blend::fillet_section::station::as_b_spline;
    use crate::boolean::topology_intersector::curved_strip::net_cut;

    if own.procedural_definition().is_some() || new.procedural_definition().is_some() {
        return Ok(None);
    }
    let (SurfaceKind::Cone(own_cone), SurfaceKind::Cone(new_cone)) = (own.kind(), new.kind())
    else {
        return Ok(None);
    };
    if own_cone.cylinder
        || new_cone.cylinder
        || face_domain.is_contained_by(&new.natural_uv_domain_with_nurb(k)?, EFF_ZERO)
        || !face_domain.is_contained_by(&own.natural_uv_domain_with_nurb(k)?, EFF_ZERO)
    {
        return Ok(None);
    }
    let (own_apex, new_apex) = (own_cone.apex(k)?, new_cone.apex(k)?);
    if own_apex.is_cylinder || new_apex.is_cylinder {
        return Ok(None);
    }
    let Some(equation) = AnalyticSupport::of(new).map(|label| label.implicit()) else {
        return Ok(None);
    };
    if !matches!(equation, implicit::Implicit::Cone { .. }) {
        return Ok(None);
    }
    // `own` moved along its own axis by the distance between the apexes
    let own_axis = own_cone.rev.position.z_axis();
    let shift = (new_apex.point - own_apex.point).dot(own_axis);
    let Some(moved) = own_cone.moved_along_axis_to_apex(k, shift)? else {
        return Ok(None);
    };
    // each of `own`'s parameters keeps its point, moved by the shift
    if !own_cone
        .moved_parameter_gap(&moved, shift)
        .is_some_and(|gap| gap <= tolerance)
    {
        return Ok(None);
    }
    let moved = Surface::from(moved);
    if !face_domain.is_contained_by(&moved.natural_uv_domain_with_nurb(k)?, EFF_ZERO) {
        return Ok(None);
    }
    // it is, over the face's whole domain: the moved cone's net cut to it within
    // `tolerance` of `new`'s cone, at heights where `new`'s radius `r + t X . a` is past
    // `tolerance` (its own nappe)
    let Some(form) = as_b_spline(k, &moved)? else {
        return Ok(None);
    };
    let past_apex = if to_apex {
        domain_past_apex(
            &form,
            own_cone.rev.swap_uv(),
            face_domain,
            new_apex.point,
            tolerance,
        )?
    } else {
        None
    };
    let Some(cut) = net_cut(&form, past_apex.as_ref().unwrap_or(face_domain)) else {
        return Ok(None);
    };
    // (borrowed: no knot fixup, the net certified is the cut itself)
    let cut = BSplineSurface::from_nurb(cut, true);
    let off = implicit::off_surface_bound(&cut, &equation, &form)?;
    let least = implicit::cone_radius_floor(&cut, &equation, &form)?;
    let holds = off.is_some_and(|d| d <= tolerance) && least.is_some_and(|r| r > tolerance);
    Ok(holds.then_some(moved))
}

/// (not upstream, #13721) The cone or cylinder `own` of a face offset onto `new`, a coaxial
/// cone of the same semi-angle (a cylinder of another radius, for a cylinder), so that the
/// face's parameters keep their meaning: its UV loops are copied onto the surface it takes,
/// and on `new` itself they are not the face's. A cylinder's sweep parameter is its arc
/// length, of period `2π r`, so a side of radius 1 given a coaxial cylinder of radius 1.5
/// copied over `u ∈ [0, 2π]` runs two thirds of the way round, and its seam's two lines
/// lift to two rulings; a cone's runs over the same angle only at its own radii. The offset
/// of `own` keeps its NURB's knots and weights and moves each control point along its row's
/// normal ([`Cone::create_offset_surface`]), so each parameter lands at its own angle, on
/// the ray from the axis through its old point, and the loops (and seam) lift whole.
///
/// The signed distance is the radii's difference at `own`'s origin times the cosine of the
/// semi-angle (the offset moves a cone's radius at a fixed height by `d / cos`), signed as
/// the offset reads it. The result is taken only where it is proved on `new`, nothing
/// sampled: its net cut to the face's domain (which the result's domain must hold) within
/// `tolerance` of `new`'s equation by [`implicit::off_surface_bound`], and, for a cone, on
/// `new`'s own nappe more than `tolerance` in radius from its apex by
/// [`implicit::cone_radius_floor`], as [`moved_cone_past_its_apex`] proves its cone.
///
/// `None`, and the caller keeps its refusal, unless both are bare cones (no procedural
/// definition) and both cylinders or both not, their axes parallel to `1e-9`, and the
/// offset exists (a cone offset past both radii has none) and is proved as above. A cone
/// of another semi-angle is not an offset of `own`, and stays refused.
///
/// [`Cone::create_offset_surface`]: crate::surface::cone::Cone::create_offset_surface
///
/// # Errors
///
/// Those of the offset, of its NURB form (`as_b_spline`) and of the two bounds' reading of
/// its cut.
fn coaxial_cone_on_own_parameters(
    k: &Kernel,
    own: &Surface,
    new: &Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
    tolerance: f64,
) -> Result<Option<Surface>> {
    use crate::blend::fillet_section::station::as_b_spline;
    use crate::boolean::topology_intersector::curved_strip::net_cut;
    use crate::math::PI;

    if own.procedural_definition().is_some() || new.procedural_definition().is_some() {
        return Ok(None);
    }
    let (SurfaceKind::Cone(own_cone), SurfaceKind::Cone(new_cone)) = (own.kind(), new.kind())
    else {
        return Ok(None);
    };
    if own_cone.cylinder != new_cone.cylinder {
        return Ok(None);
    }
    let Some(equation) = AnalyticSupport::of(new).map(|label| label.implicit()) else {
        return Ok(None);
    };
    let implicit::Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = equation
    else {
        return Ok(None);
    };
    let position = own_cone.rev().position();
    if axis.cross(position.z_axis()).length() > 1e-9 {
        return Ok(None);
    }
    // `new`'s radius at `own`'s origin, less `own`'s there
    let height = (position.origin() - origin).dot(axis);
    let grown = radius + tan_angle * height - own_cone.radius(0.0);
    let sign = if own_cone.rev().swap_uv() { -1.0 } else { 1.0 }
        * if own_cone.inside_out() { -1.0 } else { 1.0 };
    let distance = grown * det::cos(own_cone.semi_angle_deg * PI / 180.0) * sign;
    if !distance.is_finite() {
        return Ok(None);
    }
    let Some(moved) = own_cone.create_offset_surface(k, distance, tolerance)? else {
        return Ok(None);
    };
    let moved = Surface::from(moved);
    if !face_domain.is_contained_by(&moved.natural_uv_domain_with_nurb(k)?, EFF_ZERO) {
        return Ok(None);
    }
    let Some(form) = as_b_spline(k, &moved)? else {
        return Ok(None);
    };
    let Some(cut) = net_cut(&form, face_domain) else {
        return Ok(None);
    };
    // (borrowed: no knot fixup, the net certified is the cut itself)
    let cut = BSplineSurface::from_nurb(cut, true);
    if !implicit::off_surface_bound(&cut, &equation, &form)?.is_some_and(|d| d <= tolerance) {
        return Ok(None);
    }
    if !own_cone.cylinder
        && !implicit::cone_radius_floor(&cut, &equation, &form)?.is_some_and(|r| r > tolerance)
    {
        return Ok(None);
    }
    Ok(Some(moved))
}

/// Whether the point `h / w` is proved within `tolerance` of `at`, its rounding counted:
/// `h - w at` (homogeneous, nothing divided) is off by at most `rounding.0` in each
/// coordinate and `w` by at most `rounding.1`, so the distance is at most
/// `(|h - w at| + 2 rounding.0) / (w - rounding.1)` (`√3 < 2`), grown by the roundings of
/// this function.
fn certified_within(h: Vec3, w: f64, at: Point3, rounding: (f64, f64), tolerance: f64) -> bool {
    use crate::nurbs::math::gamma;

    // (the products and differences of `h - w at`, two roundings each)
    let term = |h: f64, at: f64| (h - w * at).abs() + gamma(2) * (h.abs() + (w * at).abs());
    let off = Vec3::new(term(h.x, at.x), term(h.y, at.y), term(h.z, at.z)).length();
    let far = (off + 2.0 * rounding.0) * (1.0 + gamma(16));
    let room = tolerance * (w - rounding.1);
    // (not a number refuses)
    room.is_finite() && room > 0.0 && far <= room
}

/// The half of `domain` away from the end at which the cone net `form`, its generator one
/// linear span with each sweep row's two weights equal ([`Cone::moved_parameter_gap`] holds
/// only there), comes to `apex`: the end whose control points all lie within `tolerance` of
/// it. `None` where neither end does.
///
/// A point of the half left out is `(1 - s) c + s x`, `c` on the apex end and `x` on the
/// middle of the domain at the same sweep parameter, `0 <= s <= 1`. The cone about `apex` is
/// its own image scaled about it by `s`, so the point is no farther from the cone than
/// `(1 - s) |c - apex| + s d(x)`, `d(x)` the distance of `x`: within `tolerance` where the
/// half returned is.
///
/// [`Cone::moved_parameter_gap`]: crate::surface::cone::Cone::moved_parameter_gap
///
/// # Errors
///
/// Those of the net's control points.
fn domain_past_apex(
    form: &BSplineSurface,
    swap_uv: bool,
    domain: &crate::geom::extent2d::Extent2d,
    apex: Point3,
    tolerance: f64,
) -> Result<Option<crate::geom::extent2d::Extent2d>> {
    use crate::boolean::topology_intersector::curved_strip::net_cut;
    use crate::geom::extent2d::Extent2d;
    use crate::nurbs::math::gamma;

    let Some(cut) = net_cut(form, domain) else {
        return Ok(None);
    };
    let (n, m, _, _) = cut.array_sizes();
    let (sweep, last) = if swap_uv { (m, n) } else { (n, m) };
    // how far the cut's points may lie from the exact cut's (as `implicit::off_surface_bound`)
    let Some(net) = form.gw_nurb() else {
        return Ok(None);
    };
    let (Some(from), Some(to)) = (
        implicit::net_size(net, apex),
        implicit::net_size(&cut, apex),
    ) else {
        return Ok(None);
    };
    let (p, q) = cut.degrees();
    let g = gamma(implicit::rounding_index(p, q));
    let rounding = (g * from.0.max(to.0), g * from.1.max(to.1));
    let comes_to_apex = |end: usize| -> Result<bool> {
        for i in 0..=sweep {
            let c = if swap_uv {
                cut.cpt(end, i)?
            } else {
                cut.cpt(i, end)?
            };
            let w = if cut.is_rational() { c.w } else { 1.0 };
            if !certified_within(Vec3::new(c.x, c.y, c.z), w, apex, rounding, tolerance) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let (lo, hi, mid) = (domain.min(), domain.max(), domain.evaluate(0.5, 0.5));
    Ok(if comes_to_apex(0)? {
        Some(if swap_uv {
            Extent2d::from_bounds(mid.x, lo.y, hi.x, hi.y)
        } else {
            Extent2d::from_bounds(lo.x, mid.y, hi.x, hi.y)
        })
    } else if comes_to_apex(last)? {
        Some(if swap_uv {
            Extent2d::from_bounds(lo.x, lo.y, mid.x, hi.y)
        } else {
            Extent2d::from_bounds(lo.x, lo.y, hi.x, mid.y)
        })
    } else {
        None
    })
}

/// The face's own surface moved along its normal onto `given`'s plane, when `given` is a
/// plane exactly parallel and the same way round as the face's own surface's plane: a
/// lone lamina face's boundary is its own UV trims lifted onto its surface, so on this
/// surface the lift is the pointwise normal translation the two planes define, not a
/// boundary turned by `given`'s frame (a `Plane::from_normal`'s canonical axes are not
/// the face's).
///
/// Own is a plane, or a B-spline net lying in one:
/// - a plane keeps its placement — its origin moved along its normal onto the given
///   plane, its axes, UV scale and analytic domain;
/// - a net is an exact copy (no knot fix-up from a copy constructor) moved by that
///   translation in its stored homogeneous control points, `H_i + w_i t`, its knots,
///   weights and parameterisation unchanged.
///
/// Either is the given plane to the rounding of that translation distance (a double
/// estimate, see [`exact::to_f64`]), and the face's UV trims lift to its own boundary
/// translated.
///
/// Certified exactly ([`exact`]) on the stored values: for a plane, both frames span a
/// plane, the own axes lie in the given one and `(x × y) · given_z` is positive; for a
/// net, `det(q.x, q.y, H_i) * w_0 = det(q.x, q.y, H_0) * w_i` for all homogeneous
/// control points with positive finite weights, so its plane is parallel to the given
/// stored axes. Both move along the finite rounded normal `m = q.z`, using the matching
/// ratio `(w_0 * det(q.x,q.y,g) - det(q.x,q.y,H_0)) / (w_0 * det(q.x,q.y,m))`
/// (a plane takes `H_0 = origin`, `w_0 = 1`). The denominator is exactly positive;
/// the ratio and translated coordinates must be finite. The net's orientation is its
/// evaluated normal at the natural domain's middle against `m`, finite and positive.
/// `None` for every other surface: a non-plane given
/// surface, an own or given surface with a procedural definition (its net alone is not
/// proof of a bare plane, and moving the net would not move the definition), a plane not
/// exactly parallel, one the other way round, a net not in such a plane, a zero normal, a
/// non-finite numerator, denominator, distance, origin or translated control point, or a
/// product out of the exact range; the caller's surface is then used as it came.
///
/// # Errors
///
/// Those of the net's NURB access.
fn moved_surface_on_own_frame(
    k: &Kernel,
    own: &Surface,
    given: &Surface,
) -> Result<Option<Surface>> {
    // a surface that is the net of a kept definition is not proved a bare plane by that
    // net, and moving the net alone would not move its definition: only a bare own and
    // given surface take this construction
    if own.procedural_definition().is_some() || given.procedural_definition().is_some() {
        return Ok(None);
    }
    let SurfaceKind::Plane(given_plane) = given.kind() else {
        return Ok(None);
    };
    let q = given_plane.position();
    match own.kind() {
        SurfaceKind::Plane(own) => {
            let p = own.position();
            let Some(origin) = own_plane_moved_origin(p, q) else {
                return Ok(None);
            };
            Ok(Some(Surface::from(Plane::new(
                origin,
                p.x_axis(),
                p.y_axis(),
                own.uv_scale(),
                &own.step_uv_domain(),
            ))))
        }
        SurfaceKind::BSpline(net) => {
            let Some(translation) = net_moved_translation(net, k, own, q) else {
                return Ok(None);
            };
            // the copy is exact (no knot fix-up), so the face keeps its own
            // parameterisation; the move is on the stored homogeneous control points,
            // H_i + w_i t, which leaves knots and weights as they were
            let mut moved = net.clone_exact();
            {
                let nurb = moved.get_or_create_gw_nurb()?;
                let (nu, nv) = (nurb.n(), nurb.m());
                for i in 0..=nu {
                    for j in 0..=nv {
                        let point = nurb.cpt_mut(i, j)?;
                        let w = if point.w == NOW { 1.0 } else { point.w };
                        let (x, y, z) = (
                            point.x + w * translation.x,
                            point.y + w * translation.y,
                            point.z + w * translation.z,
                        );
                        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                            return Ok(None);
                        }
                        point.x = x;
                        point.y = y;
                        point.z = z;
                    }
                }
            }
            Ok(Some(Surface::from(moved)))
        }
        _ => Ok(None),
    }
}

/// The cylinders, cones, spheres and tori among `surfaces`, each once ([`keep_analytic`]).
pub(crate) fn curved_supports<'a>(
    surfaces: impl IntoIterator<Item = &'a Surface>,
) -> Vec<AnalyticSupport> {
    let mut found: Vec<AnalyticSupport> = Vec::new();
    for support in surfaces.into_iter().filter_map(AnalyticSupport::of) {
        if !matches!(support, AnalyticSupport::Plane { .. }) && !found.contains(&support) {
            found.push(support);
        }
    }
    found
}

/// (not upstream) Gives every face of `b` that lies on one of the surfaces `analytic` that
/// surface again. The offset extends a cylinder, cone, sphere or torus on its own NURBS net
/// (`Surface::extended_sides_keeping_parameters`), so a round beside a face moved outward came
/// out as a B-spline. The net is kept as the analytic surface's own, so the face's parameters
/// and trims stay as they are, but only its spans the face uses ([`used_spans`]): the ones the
/// extension adds round the axis are arcs at a parameter the analytic surface does not have. A
/// net the kernel does not prove on the surface stays a B-spline, whole
/// ([`AnalyticSupport::build_unless_found_stands`]), and so does one that closes on itself.
/// For the end of an operation: the steps of one read the net they left.
/// A cylinder the operation left as a cone of no angle is named a cylinder again.
/// Returns the axes of the faces that got their surface back, each face's a point on it and its
/// direction (of a sphere, its centre and its placement's axis).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; a cancellation.
pub(crate) fn keep_analytic(
    k: &Kernel,
    b: &mut Brep,
    analytic: &[AnalyticSupport],
) -> Result<Vec<(Point3, Vec3)>> {
    let mut again = Vec::new();
    if analytic.is_empty() {
        return Ok(again);
    }
    for f in bp1::faces(b, None)? {
        let mut back = false;
        if let Some(surface) = b.face_mut(f)?.surface.as_mut() {
            back = surface.name_cylinder();
        }
        match analytic_again(k, b, f, analytic) {
            Ok(Some((placed, whole))) => {
                let face = b.face_mut(f)?;
                face.uv_domain = face.uv_domain.intersect(&whole).unwrap_or(whole);
                face.surface = Some(placed);
                back = true;
            }
            Err(e) if e.is_cancelled() => return Err(e),
            // the operation is done: a face that cannot be told keeps the net it has
            Ok(None) | Err(_) => {}
        }
        if back {
            let support = b.face(f)?.surface.as_ref().and_then(AnalyticSupport::of);
            if let Some(
                AnalyticSupport::Cylinder { placement, .. }
                | AnalyticSupport::Cone { placement, .. }
                | AnalyticSupport::Sphere { placement, .. }
                | AnalyticSupport::Torus { placement, .. },
            ) = support
            {
                again.push((placement.origin(), placement.z_axis()));
            }
        }
    }
    Ok(again)
}

/// The one of `analytic` that face `f` of `b` lies on, on the spans of its net the face uses,
/// with their domain ([`keep_analytic`]); `None` where none is proved, or the surface is no
/// B-spline or closes on itself.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the net's evaluation and of the proof.
fn analytic_again(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    analytic: &[AnalyticSupport],
) -> Result<Option<(Surface, crate::geom::extent2d::Extent2d)>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::BSpline(net) = surface.kind() else {
        return Ok(None);
    };
    let whole = net.natural_uv_domain();
    // (a point off the surface: the proof would refuse it, at more cost)
    let at = surface.evaluate_point(k, whole.evaluate(0.5, 0.5))?;
    let mut near = analytic
        .iter()
        .filter(|support| passes_near(&support.implicit(), at, b.tolerance()))
        .peekable();
    if near.peek().is_none() {
        return Ok(None);
    }
    // (a full turn is not extended round its axis, and its seam is read on the net)
    for way in [SurfParamType::U, SurfParamType::V] {
        if surface.is_closed(k, &whole, way, None, false)?.0 {
            return Ok(None);
        }
    }
    let Some(used) = used_spans(k, b, f, net)? else {
        return Ok(None);
    };
    for support in near {
        if let Some(found) = support.build_unless_found_stands(k, &used, None)? {
            let whole = used.natural_uv_domain();
            return Ok(surface.in_its_place(found).map(|placed| (placed, whole)));
        }
    }
    Ok(None)
}

/// The spans of `net`, face `f`'s surface, that the face's trims reach, on the same parameters
/// (cut at knots of the net); a trim within a billionth of the net's length past a knot ends at
/// it. `None` where the face's trims have no certified box.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the trims' boxes and of the cut.
fn used_spans(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    net: &BSplineSurface,
) -> Result<Option<BSplineSurface>> {
    use crate::geom::extent2d::Extent2d;
    let (Some(trims), Some(nurb)) = (
        crate::topology::face::p1::certified_uv_trim_domain(k, b, f)?,
        net.gw_nurb(),
    ) else {
        return Ok(None);
    };
    let whole = net.natural_uv_domain();
    let span = |knots: &[f64], lo: f64, hi: f64, min: f64, max: f64| {
        let slack = 1.0e-9 * (max - min);
        let from = knots.iter().copied().filter(|&t| t <= lo + slack);
        let to = knots.iter().copied().filter(|&t| t >= hi - slack);
        (from.fold(min, f64::max), to.fold(max, f64::min))
    };
    let (u0, u1) = span(
        nurb.u_knots(),
        trims.min().x,
        trims.max().x,
        whole.min().x,
        whole.max().x,
    );
    let (v0, v1) = span(
        nurb.v_knots(),
        trims.min().y,
        trims.max().y,
        whole.min().y,
        whole.max().y,
    );
    let mut used = net.copy();
    let mut domain = Extent2d::from_bounds(u0, v0, u1, v1);
    if domain != whole {
        used.trim_with_domain(&mut domain)?;
    }
    Ok(Some(used))
}

/// Whether `x` is within `tolerance` of the surface `on`, measured square to a cone's axis.
fn passes_near(on: &implicit::Implicit, x: Point3, tolerance: f64) -> bool {
    use implicit::Implicit;
    // the height along an axis and the distance from it
    let about = |origin: Vec3, axis: Vec3| {
        let d = x - origin;
        let h = axis.dot(d);
        (h, (d - axis * h).length())
    };
    let off = match *on {
        Implicit::Plane { origin, normal } => normal.dot(x - origin),
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let (h, r) = about(origin, axis);
            r - (radius + tan_angle * h).abs()
        }
        Implicit::Sphere { centre, radius } => (x - centre).length() - radius,
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            let (h, r) = about(centre, axis);
            det::hypot(r - major, h) - minor
        }
    };
    off.abs() <= tolerance
}

/// `RemoveFaces(GetFaces)` of `b`, then `pNewBrep->CopyFaces(GetFaces, b)`.
fn move_faces(k: &mut Kernel, b: &mut Brep, new_brep: &mut Brep) -> Result<()> {
    let old_faces = bp1::faces(b, None)?;
    p5::remove_faces(k, b, true, &old_faces)?;
    // (not upstream) the read's kept-trim cover record ([`Brep::trim_cover_raises`]) names
    // edges and vertices of the faces just removed: none of them is in the body now, so
    // the record keeps none of them (a writer reads each edge and vertex it names)
    let mut raises = b.trim_cover_raises().clone();
    raises
        .edges
        .retain(|&e, _| b.is_live_entity(EntityRef::Edge(e)));
    raises
        .vertices
        .retain(|&v, _| b.is_live_entity(EntityRef::Vertex(v)));
    b.set_trim_cover_raises(raises);
    let new_faces = bp1::faces(new_brep, None)?;
    // (not upstream: upstream's surface owner is the face itself) the copied faces'
    // surfaces are owned under the identity `b`'s naming scheme names a face by when it
    // records none: the notification identity of a `Notify` B-rep, else the arena
    // identity (tangency-labs/solidcore#2047)
    let naming = b.naming();
    let face_ref = |face| crate::topology::scheme_owner_identity(naming, EntityRef::Face(face));
    // the arena entry carries no attribute records: the copy notifies through an
    // arena-only store (a default record per object of both B-reps) whose source
    // identities are distinct from `b`'s, holding both B-reps' attributes; `b` gets the
    // attributes its objects end with (the merge branch of `p7::copy_faces`)
    crate::boolean::merge::p3::copy_component(k, new_brep, &new_faces, b, &face_ref)?;
    // (not upstream, as for the surfaces) the copied edges' curves and edge uses' UV trim
    // curves are owned under the copy's notification identities; a B-rep not named by
    // them names its edges and edge uses by the arena identities: rebound to those, so
    // the body's geometry names the entities it lies on (`SmBrep` test #61, Bad Edge)
    crate::topology::brep::p3::rebind_geometry_owners(
        b,
        crate::topology::loopuse::notify_ref,
        |e| crate::topology::scheme_owner_identity(naming, e),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::create_box;
    use crate::surface::plane::Plane;
    use crate::surface::surface::SurfaceKind;

    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::geom::object::ObjectRef;
    use crate::kernel::UpstreamFixes;
    use crate::topology::topology::Topology;

    /// DM-1.1 (tangency-labs/solidcraft#16449): a move of (0, 3, -4), length 5, turned by
    /// -0.5 rad, has gone 3.75 mm and turned 0.375 rad (the size, not signed) at 0.75 of it.
    #[test]
    fn a_motion_s_reach_is_its_length_and_turn_times_the_fraction() {
        let m = FaceMotion::new(
            Vec3::new(0.0, 3.0, -4.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            -0.5,
        )
        .unwrap();
        assert_eq!(m.reach(0.75), (3.75, 0.375));
        assert_eq!(m.reach(1.0), (5.0, 0.5));
    }

    /// solidcraft#39008: what turns a support onto itself is left out of its motion. The support is
    /// where the whole motion takes it (its middle and its axis, a plane's and a cylinder's either
    /// way round), turned no further than its axis tilts, and none of these is turned over.
    #[test]
    fn a_turn_onto_itself_is_left_out_of_a_supports_motion() {
        use crate::primitive::api_primitives::{create_cylinder, create_sphere};
        let mut k = Kernel::default();
        let ball = create_sphere(&mut k, Point3::new(1.0, 2.0, 3.0), 5.0).unwrap();
        let pin = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        let axis_of = |s: &Surface| match AnalyticSupport::of(s).unwrap() {
            AnalyticSupport::Plane { placement, .. }
            | AnalyticSupport::Cylinder { placement, .. }
            | AnalyticSupport::Cone { placement, .. }
            | AnalyticSupport::Sphere { placement, .. }
            | AnalyticSupport::Torus { placement, .. } => placement,
        };
        for (axis, degrees) in [
            (Vec3::Z, 100.0_f64),
            (Vec3::Z, 180.0),
            (Vec3::X, 100.0),
            (Vec3::X, 180.0),
            (Vec3::new(1.0, 1.0, 1.0), 130.0),
            (Vec3::new(1.0, 1.0, 1.0), 20.0),
        ] {
            let up = Vec3::new(0.5, 0.0, 7.0);
            let motion =
                FaceMotion::new(up, Vec3::new(3.0, 0.0, 1.0), axis, degrees.to_radians()).unwrap();
            for b in [&ball, &pin] {
                for f in bp1::faces(b, None).unwrap() {
                    let own = face_ops::surface(b, f).unwrap().unwrap();
                    let was = axis_of(own);
                    let moved = transformed_face_surface(&k, b, f, &motion)
                        .unwrap()
                        .unwrap();
                    let now = axis_of(&moved.surface);
                    let (at, onto) = (
                        motion.placement.transform_point(was.origin()),
                        motion.placement.transform_vector(was.z_axis()),
                    );
                    let off = at - now.origin();
                    let tilt = was.z_axis().dot(now.z_axis());
                    match own.kind() {
                        SurfaceKind::Sphere(_) => {
                            assert!(off.length() < 1e-12 && !moved.turned_over);
                            assert!((now.x_axis() - was.x_axis()).length() < 1e-12);
                            assert!((tilt - 1.0).abs() < 1e-12);
                        }
                        SurfaceKind::Cone(_) => {
                            assert!(off.cross(onto).length() < 1e-12 && !moved.turned_over);
                            assert!((tilt - onto.dot(was.z_axis()).abs()).abs() < 1e-12);
                        }
                        _ => {
                            assert!(off.dot(onto).abs() < 1e-12);
                            assert!(onto.cross(now.z_axis()).length() < 1e-12);
                            assert!(tilt > -1e-12 && !moved.turned_over);
                        }
                    }
                    // the least turn that tilts the axis so leaves the line square to both
                    let square = was.z_axis().cross(now.z_axis());
                    let turned = |v: Vec3| {
                        let on = |p: &Axis2Placement| {
                            Vec3::new(v.dot(p.x_axis()), v.dot(p.y_axis()), v.dot(p.z_axis()))
                        };
                        (on(&was) - on(&now)).length()
                    };
                    if degrees > 90.0 && square.length() > 1e-9 && !moved.turned_over {
                        assert!(turned(square) < 1e-12, "{degrees} about {axis:?}");
                    }
                }
            }
        }
    }

    /// solidcraft#39008: a leaning support turned over by half a turn about a line square to its axis
    /// lies where the motion takes it. The axis and the turned one are then opposite but for
    /// rounding, and what that rounding leaves of their cross product is no axis to turn about. A
    /// plane is the same one either way up, and does not turn over; a cone is another cone.
    #[test]
    fn a_leaning_support_turned_over_goes_where_the_motion_takes_it() {
        use crate::primitive::api_primitives::{create_cone, create_cylinder};
        let mut k = Kernel::default();
        let pin = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        let cone = create_cone(&mut k, Point3::ZERO, 10.0, 4.0, 20.0).unwrap();
        for (body, flat) in [(&pin, true), (&cone, false)] {
            let face = bp1::faces(body, None)
                .unwrap()
                .into_iter()
                .find(|&f| {
                    let s = face_ops::surface(body, f).unwrap().unwrap();
                    matches!(s.kind(), SurfaceKind::Plane(_)) == flat
                })
                .unwrap();
            let uv = body.face(face).unwrap().uv_domain.evaluate(0.5, 0.5);
            for lean in [0.1, 0.35, 0.6, 1.0, 1.25] {
                let mut own = face_ops::surface(body, face)
                    .unwrap()
                    .unwrap()
                    .copy(&k)
                    .unwrap();
                let mut leaning = Axis2Placement::IDENTITY;
                leaning.rotate_about_axis(lean, Vec3::new(1.0, 2.0, 0.5));
                own.transform(&k, &leaning, None).unwrap();
                let was = match AnalyticSupport::of(&own).unwrap() {
                    AnalyticSupport::Plane { placement, .. }
                    | AnalyticSupport::Cone { placement, .. } => placement,
                    other => panic!("{other:?}"),
                };
                for square in [
                    was.x_axis(),
                    was.y_axis(),
                    was.x_axis() - was.y_axis() * 0.3,
                ] {
                    for degrees in [100.0_f64, 179.0, 180.0] {
                        let motion = FaceMotion::new(
                            Vec3::new(0.5, 0.0, 7.0),
                            Vec3::new(3.0, 0.0, 1.0),
                            square,
                            degrees.to_radians(),
                        )
                        .unwrap();
                        let (left, turned_over) = motion_of_support(&k, &own, uv, &motion).unwrap();
                        let given = &motion.placement;
                        let onto = given.transform_vector(was.z_axis());
                        let by = left.unwrap_or(motion.placement);
                        let now = by.transform_vector(was.z_axis());
                        assert_eq!(turned_over, !flat, "{lean} {degrees}");
                        let expected = if flat { -onto } else { onto };
                        assert!((now - expected).length() < 1e-12, "{lean} {degrees}");
                        // and it is that plane, or that cone, not one beside it
                        let off =
                            by.transform_point(was.origin()) - given.transform_point(was.origin());
                        let off = if flat {
                            off.dot(onto).abs()
                        } else {
                            off.length()
                        };
                        assert!(off < 1e-10, "{lean} {degrees}: {off}");
                    }
                }
            }
        }
    }

    /// The removed volume is the cylinder less the frustum, independently of how
    /// the sheets are stitched. At the hinge the circular edge closes without a cap.
    #[test]
    fn radial_sweeps_close_at_the_hinge_or_on_two_annular_caps() {
        use crate::geom::attribute::{Attribute, AttributeValue, Behavior};
        use crate::offset::draft::{draft_surface, Draft};
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0)
                .unwrap();
        let f = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .unwrap();
        b.add_attribute(
            EntityRef::Face(f),
            Attribute::long(62001, 7, Behavior::Copy),
        )
        .unwrap();
        b.add_attribute(
            EntityRef::Face(f),
            Attribute::long(62002, 9, Behavior::Temp),
        )
        .unwrap();
        // the top rim, which the cap moves in to the drafted wall
        let rim_at = |b: &Brep, e| {
            let (v, _) = crate::topology::edge::start_end_vertices(b, e).unwrap();
            crate::topology::vertex::point(b, v.unwrap()).unwrap()
        };
        let top_rim = face4::edges(&b, f, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                crate::topology::edge::faces(&b, e, None).unwrap().len() == 2
                    && (rim_at(&b, e).z - 20.0).abs() < 1e-9
            })
            .unwrap();
        b.add_attribute(
            EntityRef::Edge(top_rim),
            Attribute::long(62003, 5, Behavior::Copy),
        )
        .unwrap();
        let cylinder = b.face(f).unwrap().surface.as_ref().unwrap();
        for neutral in [0.0, -10.0] {
            let draft = Draft::new(
                Point3::new(0.0, 0.0, neutral),
                Vec3::Z,
                Vec3::Z,
                det::atan(0.1_f64),
            )
            .unwrap();
            let cone = draft_surface(&k, &b, f, &draft).unwrap().unwrap();
            if neutral == 0.0 {
                let mut contracted = b.clone_standing_for_self().unwrap();
                let target = cone.copy(&k).unwrap();
                assert_eq!(
                    contract_complete_cone(&mut k, &mut contracted, &[f], &[target]).unwrap(),
                    Some(())
                );
                let (volume, manifold) = volume_and_manifold(&k, &mut contracted);
                let expected = core::f64::consts::PI * 20.0 * (100.0 + 80.0 + 64.0) / 3.0;
                assert!(
                    manifold && (volume - expected).abs() <= 1e-9 * expected,
                    "{volume} vs {expected}"
                );
                let marked: Vec<_> = bp1::faces(&contracted, None)
                    .unwrap()
                    .into_iter()
                    .filter(|&f| {
                        contracted
                            .find_attribute(EntityRef::Face(f), 62001)
                            .is_some()
                    })
                    .collect();
                assert_eq!(marked.len(), 1);
                let moved = contracted
                    .face(marked[0])
                    .unwrap()
                    .surface
                    .as_ref()
                    .unwrap();
                let Some(crate::surface::procedural_blend::BlendRef::Draft { draft, .. }) =
                    moved.procedural_blend()
                else {
                    panic!("the resulting wall lost its draft definition");
                };
                assert_eq!(draft.recertify(&k, moved).unwrap(), 0.0);
                // the new top rim, of radius 8 at z = 20 on the drafted wall, stands for the
                // old one
                let rims: Vec<_> = bp1::edges(&contracted, None)
                    .unwrap()
                    .into_iter()
                    .filter(|&e| {
                        contracted
                            .find_attribute(EntityRef::Edge(e), 62003)
                            .is_some()
                    })
                    .collect();
                assert_eq!(rims.len(), 1);
                let p = rim_at(&contracted, rims[0]);
                assert!((p.z - 20.0).abs() < 1e-9, "{p:?}");
                assert!(((p.x * p.x + p.y * p.y).sqrt() - 8.0).abs() < 1e-9, "{p:?}");
                assert!(crate::topology::edge::faces(&contracted, rims[0], None)
                    .unwrap()
                    .contains(&marked[0]));
            }
            let (SurfaceKind::Cone(c), SurfaceKind::Cone(d)) = (cylinder.kind(), cone.kind())
            else {
                panic!("a cylinder drafted is a cone");
            };
            let slab = coaxial_slab(c, d, b.tolerance()).unwrap().unwrap();
            assert_eq!(slab.caps, [neutral != 0.0, true]);
            let (mut tool, inner, _) =
                radial_sweep(&mut k, cylinder, &cone, &slab, b.tolerance(), None).unwrap();
            crate::offset::offset_executive::p2::copy_local_sweep_attributes(
                &mut k,
                &b,
                &[(EntityRef::Face(f), EntityRef::Face(inner))],
                &mut tool,
            )
            .unwrap();
            assert!(matches!(
                tool.find_attribute(EntityRef::Face(inner), 62001)
                    .map(Attribute::value),
                Some(AttributeValue::Long(7))
            ));
            assert!(tool.find_attribute(EntityRef::Face(inner), 62002).is_none());
            assert!(tool.face(inner).is_ok());
            let (volume, manifold) = volume_and_manifold(&k, &mut tool);
            let (base, top) = (10.0 + neutral * 0.1, 8.0 + neutral * 0.1);
            let expected =
                core::f64::consts::PI * 20.0 * (300.0 - base * base - base * top - top * top) / 3.0;
            assert!(
                manifold && (volume - expected).abs() <= 1e-9 * expected,
                "{volume} vs {expected}"
            );
            let report =
                validation::check_brep(&mut k, &mut tool, validation::CheckLevel::Level2).unwrap();
            assert!(report.lines().is_empty(), "{:?}", report.lines());
        }
    }

    /// A cylinder of radius 1 standing on z = 0.3 to the height 0.7, drafted 1 in 10 about
    /// its bottom: its top rim's centre 0.3 + 0.7 is not a double and rounds. The removal is
    /// still the cylinder less the frustum of radii 1 and 0.93, closed by an annular cap on
    /// the plane through the rims' one rounded centre, not refused as off its end plane.
    #[test]
    fn a_cylinder_whose_top_rounds_contracts_with_a_cap_on_its_rims_plane() {
        use crate::offset::draft::{draft_surface, Draft};
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let origin = Point3::new(0.1, 0.2, 0.3);
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, origin, 1.0, 0.7).unwrap();
        let f = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .unwrap();
        let draft = Draft::new(origin, Vec3::Z, Vec3::Z, det::atan(0.1_f64)).unwrap();
        let cone = draft_surface(&k, &b, f, &draft).unwrap().unwrap();
        assert_eq!(
            contract_complete_cone(&mut k, &mut b, &[f], &[cone]).unwrap(),
            Some(())
        );
        let (volume, manifold) = volume_and_manifold(&k, &mut b);
        let expected = core::f64::consts::PI * 0.7 * (1.0 + 0.93 + 0.93 * 0.93) / 3.0;
        assert!(
            manifold && (volume - expected).abs() <= 1e-9 * expected,
            "{volume} vs {expected}"
        );
    }

    /// What [`notched_frustum`] puts through the frustum's top rim about (0, 10).
    #[derive(Clone, Copy)]
    enum AtTheRim {
        /// A hole of radius 1.2 from z = 40 up (#18252's notch).
        Notch,
        /// A cylinder of radius 1.2 from z = 40 to 50 added.
        Boss,
        /// A ball of radius 1.2 about (0, 10, 50) taken out.
        Pocket,
    }

    /// (#18252) A frustum of radii 25 and 10 over z 0 to 50 with a feature through its top
    /// rim, and its side.
    fn notched_frustum(k: &mut Kernel, feature: AtTheRim) -> (Brep, FaceId) {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::primitive::api_primitives as ap;
        let frustum = ap::create_cone(k, Point3::ZERO, 25.0, 10.0, 50.0).unwrap();
        let notch = |k: &mut Kernel| {
            ap::create_cylinder(k, Point3::new(0.0, 10.0, 40.0), 1.2, 10.0).unwrap()
        };
        let b = match feature {
            AtTheRim::Notch => {
                let notch = notch(k);
                boolean_difference(k, frustum, notch).unwrap()
            }
            AtTheRim::Boss => {
                let boss = notch(k);
                boolean_union(k, frustum, boss).unwrap()
            }
            AtTheRim::Pocket => {
                let ball = ap::create_sphere(k, Point3::new(0.0, 10.0, 50.0), 1.2).unwrap();
                boolean_difference(k, frustum, ball).unwrap()
            }
        };
        let side = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                    SurfaceKind::Cone(c) if c.semi_angle_deg() != 0.0
                )
            })
            .unwrap();
        (b, side)
    }

    /// The side drafted 3 degrees about z = 0, leaning in along +z (the face looks away from
    /// the axis): its radius `25 - 0.3 z` goes to `25 - k z`, `k = tan(atan 0.3 + 3 deg)`.
    fn drafted_side(k: &Kernel, b: &Brep, side: FaceId) -> Surface {
        use crate::offset::draft::{draft_surface, Draft};
        let draft = Draft::new(
            Point3::ZERO,
            Vec3::Z,
            Vec3::Z,
            3.0_f64 * core::f64::consts::PI / 180.0,
        )
        .unwrap();
        draft_surface(k, b, side, &draft).unwrap().unwrap()
    }

    /// (#18252) A frustum's side drafted in past the notch through its top rim contracts by
    /// the radial sweep: the notch's wall and floor are proved inside the old cone (the floor
    /// by its box, the wall, a cylinder parallel to the axis, by its edges), so the result is
    /// the body inside the drafted cone.
    ///
    /// The volume, worked by hand: with `k = tan(atan 0.3 + 3 deg) = 0.35803695580961387`, the
    /// drafted frustum has radii 25 and `r1 = 25 - 50 k = 7.0981522095193065` over a height
    /// of 50, `pi 50 / 3 (25^2 + 25 r1 + r1^2) = 44654.470745062039`. The notch takes from it,
    /// at each height `z`, the lens where its disc (radius `r = 1.2`, centre `d = 10` off the
    /// axis) overlaps the drafted section (radius `R = 25 - k z`),
    ///
    /// ```text
    /// A(z) = r^2 acos((d^2 + r^2 - R^2) / (2 d r)) + R^2 acos((d^2 + R^2 - r^2) / (2 d R))
    ///        - sqrt((-d + r + R)(d + r - R)(d - r + R)(d + r + R)) / 2
    /// ```
    ///
    /// from z = 40 up to where `R = d - r` (the drafted side clears the notch at
    /// `z = 16.2 / k = 45.246725895564672`).
    /// Its integral (30-digit adaptive quadrature) is 8.7978399349968248, which leaves
    /// 44645.672905127042.
    #[test]
    fn a_frustum_drafted_in_past_a_notch_through_its_rim_contracts_by_the_sweep() {
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (mut b, side) = notched_frustum(&mut k, AtTheRim::Notch);
        // the notch cuts across the side's top rim
        let old = face_ops::surface(&b, side).unwrap().unwrap();
        let found = complete_cylinder_boundary(&k, &b, side, old.natural_uv_domain_if_built())
            .unwrap()
            .expect("a side cut across by the notch");
        assert!(!found.cuts.is_empty());
        let cone = drafted_side(&k, &b, side);
        assert_eq!(
            contract_complete_cone(&mut k, &mut b, &[side], &[cone]).unwrap(),
            Some(())
        );
        let (volume, manifold) = volume_and_manifold(&k, &mut b);
        let expected = 44_645.672_905_127_042;
        assert!(
            manifold && (volume - expected).abs() <= 1e-6 * expected,
            "{volume} vs {expected}"
        );
        let report =
            validation::check_brep(&mut k, &mut b, validation::CheckLevel::Level2).unwrap();
        assert!(report.lines().is_empty(), "{:?}", report.lines());
    }

    /// (#18252) What the gate does not prove is left to the local operation, the body
    /// untouched: a boss through the same rim stands outside the old cone (its edge on the top
    /// plane runs out to radius 11.2 where the old cone's is 10, through the point of its
    /// circle farthest from the axis), so the sweep would cut it off; and a spherical pocket at
    /// the rim is a face of a kind whose maximum of the cone's equation is not proved on its
    /// boundary, with a box that reaches past the old cone.
    #[test]
    fn a_frustum_with_a_boss_or_a_ball_pocket_through_its_rim_is_left_to_the_local_operation() {
        for feature in [AtTheRim::Boss, AtTheRim::Pocket] {
            let mut k = Kernel {
                fixes: UpstreamFixes::all(),
                ..Kernel::default()
            };
            let (mut b, side) = notched_frustum(&mut k, feature);
            let (before, _) = volume_and_manifold(&k, &mut b);
            let faces = bp1::faces(&b, None).unwrap().len();
            // the feature cuts across the side's top rim, and is what is not proved
            let old = face_ops::surface(&b, side).unwrap().unwrap();
            let SurfaceKind::Cone(c) = old.kind() else {
                panic!("the side is a cone")
            };
            let found = complete_cylinder_boundary(&k, &b, side, old.natural_uv_domain_if_built())
                .unwrap()
                .expect("a side cut across by the feature");
            assert!(!found.cuts.is_empty());
            assert!(!recesses_inside(&k, &b, side, c, &found, b.tolerance()).unwrap());
            let cone = drafted_side(&k, &b, side);
            assert_eq!(
                contract_complete_cone(&mut k, &mut b, &[side], &[cone]).unwrap(),
                None
            );
            let (after, _) = volume_and_manifold(&k, &mut b);
            assert_eq!(after.to_bits(), before.to_bits());
            assert_eq!(bp1::faces(&b, None).unwrap().len(), faces);
        }
    }

    /// A recess face is proved inside the old support only from a box that holds it by
    /// construction (`enclosure`), never from the kernel's tight face box, which comes from
    /// solves for the surface's extremes. The frustum r 25 to 10 over 50 notched by the box
    /// x in [-1, 1], y in [9, 11.5], z from 40: the notch's floor at z = 40 is the rectangle of
    /// those sides, all inside the old cone there (its corners at r = sqrt(1 + 11.5^2) =
    /// 11.54 < 13). On its plane it is proved. The same rectangle as a spline (the bilinear
    /// Coons patch of its edges) has a tight box inside the old cone too, but a spline's face
    /// has no enclosure here, so it is not proved.
    #[test]
    fn a_recess_face_on_a_spline_is_not_proved_from_its_tight_box() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives as ap;
        use solidcore_kernel::topology::brep::sheet::face_spline_sheet;
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let frustum = ap::create_cone(&mut k, Point3::ZERO, 25.0, 10.0, 50.0).unwrap();
        let notch = create_box(&mut k, Point3::new(-1.0, 9.0, 40.0), 2.0, 2.5, 20.0).unwrap();
        let b = boolean_difference(&mut k, frustum, notch).unwrap();
        let surface = |f: FaceId| face_ops::surface(&b, f).unwrap().unwrap();
        let faces = bp1::faces(&b, None).unwrap();
        let side = faces
            .iter()
            .copied()
            .find(
                |&f| matches!(surface(f).kind(), SurfaceKind::Cone(c) if c.semi_angle_deg() != 0.0),
            )
            .unwrap();
        let floor = faces
            .iter()
            .copied()
            .find(|&f| {
                let at = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                matches!(surface(f).kind(), SurfaceKind::Plane(_))
                    && (at.min().z - 40.0).abs() < 1e-9
                    && (at.max().z - 40.0).abs() < 1e-9
            })
            .expect("the notch's floor");
        let SurfaceKind::Cone(old) = surface(side).kind() else {
            panic!("the side is a cone")
        };
        let wall = OldWall::of(old, b.tolerance());
        let wall_edges = face4::edges(&b, side, None, false, None).unwrap();
        let wall_vertices = crate::query::face::p2::face_vertices(&b, side, false, None).unwrap();
        assert!(wall
            .holds_face(&k, &b, floor, &wall_edges, &wall_vertices)
            .unwrap());
        let sheet = face_spline_sheet(&mut k, &b, floor)
            .unwrap()
            .expect("the floor on its plane");
        let [spline] = bp1::faces(&sheet, None).unwrap()[..] else {
            panic!("a one-face sheet")
        };
        let spline_surface = face_ops::surface(&sheet, spline).unwrap().unwrap();
        assert!(AnalyticSupport::of(spline_surface).is_none());
        let tight = crate::query::api_queries::face_bounding_box(&k, &sheet, spline, true).unwrap();
        assert!(wall.holds(&tight), "its tight box lies inside: {tight:?}");
        assert!(!wall.holds_face(&k, &sheet, spline, &[], &[]).unwrap());
    }

    #[test]
    fn parallel_plane_origin_uses_determinants_before_rounding_the_origin_difference() {
        let k = Kernel::default();
        let t = det::powi(2.0_f64, -25) + det::powi(2.0_f64, -77);
        let x = Vec3::new(1.0, t, 0.0);
        let y = Vec3::Z;
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let scale = crate::math::Vec2::new(1.0, 1.0);
        let origin = x * det::powi(2.0_f64, -53);
        let own = Surface::from(Plane::new(origin, x, y, scale, &domain));
        let coincident = Surface::from(Plane::new(x, x, y, scale, &domain));
        // Both origins lie exactly in the stored axis span, but rounding x-origin
        // first loses a low bit. Projecting that difference invents a normal move.
        assert!(exact::is_zero(&exact::det3(x, y, origin).unwrap()));
        assert!(exact::is_zero(&exact::det3(x, y, x).unwrap()));
        assert!(!exact::is_zero(
            &exact::dot(x.cross(y), x - origin).unwrap()
        ));
        let moved = moved_surface_on_own_frame(&k, &own, &coincident)
            .unwrap()
            .expect("exactly coincident planes");
        let SurfaceKind::Plane(plane) = moved.kind() else {
            panic!("a moved plane stays a plane");
        };
        assert_eq!(plane.position().origin(), origin);
        assert_eq!(plane.position().x_axis(), x);
        assert_eq!(plane.position().y_axis(), y);

        // A nonzero move must put the new origin on y=t*x-2, not merely copy it.
        let given = Surface::from(Plane::new(Vec3::new(0.0, -2.0, 0.0), x, y, scale, &domain));
        let moved = moved_surface_on_own_frame(&k, &own, &given)
            .unwrap()
            .expect("exactly parallel planes");
        let SurfaceKind::Plane(plane) = moved.kind() else {
            panic!("a moved plane stays a plane");
        };
        let p = plane.position().origin();
        assert!(p.y < -1.9, "{p:?}");
        assert!((t * p.x - p.y - 2.0).abs() <= 8.0 * f64::EPSILON, "{p:?}");
    }

    #[test]
    fn parallel_net_moves_every_control_point_using_the_given_stored_plane_axes() {
        let k = Kernel::default();
        let t = det::powi(2.0_f64, -25) + det::powi(2.0_f64, -77);
        let x = Vec3::new(1.0, t, 0.0);
        let y = Vec3::Z;
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Vec3::new(0.0, -2.0, 0.0),
            x,
            y,
            crate::math::Vec2::new(1.0, 1.0),
            &domain,
        );
        assert_eq!(plane.position().x_axis(), x);
        assert_eq!(plane.position().y_axis(), y);
        // The rounded/unitized normal is not exactly perpendicular to its own
        // plane's stored x axis. Dot(normal,H) would reject this parallel net.
        assert!(!exact::is_zero(
            &exact::dot(plane.position().z_axis(), x).unwrap()
        ));
        let own = Surface::from(
            BSplineSurface::create_bilinear_surface(Vec3::ZERO, x, y, x + y).unwrap(),
        );
        let moved = moved_surface_on_own_frame(&k, &own, &Surface::from(plane))
            .unwrap()
            .expect("the whole net lies in the given stored axis span");
        let (SurfaceKind::BSpline(before), SurfaceKind::BSpline(after)) =
            (own.kind(), moved.kind())
        else {
            panic!("a moved net stays a net");
        };
        let (before, after) = (before.gw_nurb().unwrap(), after.gw_nurb().unwrap());
        assert_eq!(before.u_knots(), after.u_knots());
        assert_eq!(before.v_knots(), after.v_knots());
        let first = after.rows().flatten().next().unwrap();
        let translation = Vec3::new(first.x, first.y, first.z);
        assert!(translation.y < -1.9, "{translation:?}");
        for (a, b) in before.rows().flatten().zip(after.rows().flatten()) {
            assert_eq!(a.w, b.w);
            assert_eq!(
                Vec3::new(b.x, b.y, b.z),
                Vec3::new(a.x, a.y, a.z) + translation
            );
            assert!((t * b.x - b.y - 2.0).abs() <= 8.0 * f64::EPSILON, "{b:?}");
        }
        for [u, v] in [[0.0, 0.0], [0.25, 0.75], [0.5, 0.5], [1.0, 1.0]] {
            let uv = Point2::new(u, v);
            let a = own.evaluate_point(&k, uv).unwrap();
            let b = moved.evaluate_point(&k, uv).unwrap();
            assert!((b - (a + translation)).length() <= 8.0 * f64::EPSILON);
            assert!((t * b.x - b.y - 2.0).abs() <= 8.0 * f64::EPSILON, "{b:?}");
        }
    }

    #[test]
    fn perpendicularity_to_the_rounded_normal_does_not_prove_parallel_planes() {
        let k = Kernel::default();
        let t = det::powi(2.0_f64, -25) + det::powi(2.0_f64, -77);
        let x = Vec3::new(1.0, t, 0.0);
        let y = Vec3::Z;
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let scale = crate::math::Vec2::new(1.0, 1.0);
        let plane = Plane::new(Vec3::ZERO, x, y, scale, &domain);
        let m = plane.position().z_axis();
        let a = Vec3::new(-m.y, m.x, 0.0);
        assert!(exact::is_zero(&exact::dot(m, a).unwrap()));
        assert!(!exact::is_zero(&exact::det3(x, y, a).unwrap()));
        let given = Surface::from(plane);
        let own_plane = Surface::from(Plane::new(Vec3::ZERO, a, y, scale, &domain));
        assert!(moved_surface_on_own_frame(&k, &own_plane, &given)
            .unwrap()
            .is_none());
        // Scaling amplifies the mismatch in the control coordinates. It remains
        // exactly perpendicular to m, but not in the given plane's stored span.
        let a = a * det::powi(2.0_f64, 80);
        assert!(exact::is_zero(&exact::dot(m, a).unwrap()));
        assert!(!exact::is_zero(&exact::det3(x, y, a).unwrap()));
        let own_net = Surface::from(
            BSplineSurface::create_bilinear_surface(Vec3::ZERO, a, y, a + y).unwrap(),
        );
        assert!(moved_surface_on_own_frame(&k, &own_net, &given)
            .unwrap()
            .is_none());
    }

    /// A hexagon boss 1 high, its corners on the rim of the disc of radius 50, 1 thick, that
    /// it stands on, one side moved in 4 (solidcraft#23150): the disc's top pieces beside that
    /// side are joined, and the body built from them passes its check. The attempt is made
    /// without rollback, so a refused body is still in `b` for the message: its check's lines,
    /// the limit Test #82 holds a vertex tolerance to and every vertex with its tolerance.
    #[test]
    fn a_hexagons_side_moved_in_from_the_rim_passes_its_check_with_the_top_joined() {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_curves::create_regular_polygon;
        use crate::primitive::api_primitives::create_cylinder;
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let disc = create_cylinder(&mut k, Point3::ZERO, 50.0, 1.0).unwrap();
        let curves: Vec<crate::curve::curve::Curve> =
            create_regular_polygon(Point3::new(0.0, 0.0, 1.0), 6, 50.0)
                .unwrap()
                .into_iter()
                .map(crate::curve::curve::Curve::from)
                .collect();
        let refs: Vec<Option<&crate::curve::curve::Curve>> = curves.iter().map(Some).collect();
        let boss =
            crate::sweep::api_brep::create_linear_sweep(&mut k, &refs, Vec3::Z, 1.0, true).unwrap();
        let mut b = boolean_union(&mut k, disc, boss).unwrap();
        // the side between the corners at 0 and 60 degrees faces 30 degrees
        let out = Vec3::new(0.75_f64.sqrt(), 0.5, 0.0);
        let apothem = 50.0 * 0.75_f64.sqrt();
        let side = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = face_ops::surface(&b, f).unwrap().unwrap();
                let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
                let p = s.evaluate_point(&k, uv).unwrap();
                p.z > 1.2 && (p.x * out.x + p.y * out.y - apothem).abs() < 1e-6
            })
            .unwrap();
        let moved = Surface::from(Plane::from_normal(out * (apothem - 4.0), out));
        let found = Cell::new(false);
        let built = with_notifications(&mut b, |b, notes| {
            let choices = Choices {
                moves: Moves::default(),
                join_parted_corners: Some(&found),
            };
            local_operation_on(
                &mut k,
                b,
                &[side],
                vec![moved],
                notes,
                How {
                    attempt: Attempt::AsGiven,
                    choices,
                    closed_a_recess: &Cell::new(false),
                },
                false,
            )
        });
        if let Err(e) = built {
            let limit = crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance();
            let vertices: Vec<String> = b
                .vertices()
                .iter()
                .map(|(v, d)| {
                    let p = d.point;
                    format!("{v:?} ({}, {}, {}) {:e}", p.x, p.y, p.z, d.tolerance)
                })
                .collect();
            let report = b.use_arena_naming().and_then(|()| {
                validation::check_brep(&mut k, &mut b, validation::CheckLevel::Level2)
            });
            let lines = report.map_or_else(|e| vec![format!("{e:?}")], |r| r.lines());
            panic!(
                "{e:?}\nfaces found to join: {}\nbody tolerance {:e}, Test #82 limit {limit:e}\n{}\n{}",
                found.get(),
                b.tolerance(),
                vertices.join("\n"),
                lines.join("\n")
            );
        }
        assert!(found.get());
    }

    /// Runs `f` with throwaway notification stores keyed by entity id, as callers with no
    /// identities of their own do.
    fn with_notifications<R>(
        b: &mut Brep,
        f: impl FnOnce(&mut Brep, &mut OffsetNotifications<'_>) -> R,
    ) -> R {
        fn key(entity: EntityRef, namespace: u64) -> ObjectRef {
            let (index, type_code) = match entity {
                EntityRef::Brep(id) => (id.index(), crate::geom::a_object::BREP_TYPE),
                EntityRef::Region(id) => (id.index(), crate::topology::Region::type_code()),
                EntityRef::Shell(id) => (id.index(), crate::topology::Shell::type_code()),
                EntityRef::Face(id) => (id.index(), crate::topology::face::p2::TYPE),
                EntityRef::Faceuse(id) => (id.index(), 16022),
                EntityRef::Loopuse(id) => (id.index(), crate::topology::loopuse::TYPE),
                EntityRef::Edge(id) => (id.index(), crate::topology::edge::TYPE),
                EntityRef::Edgeuse(id) => (id.index(), crate::topology::edgeuse::p1::TYPE),
                EntityRef::Vertex(id) => (id.index(), crate::topology::vertex::TYPE),
                EntityRef::Vertexuse(id) => (id.index(), crate::topology::vertexuse::TYPE),
                EntityRef::Loop(id) => (id.index(), crate::topology::topology::TYPE),
            };
            ObjectRef {
                key: ObjectKey((namespace << 60) | ((type_code as u64) << 32) | u64::from(index)),
                type_code,
            }
        }
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut add = |entity| {
            records.insert(key(entity, 1).key, Topology::new());
        };
        add(EntityRef::Brep(crate::topology::BrepId::from_index(0)));
        b.regions()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Region(id)));
        b.shells()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Shell(id)));
        b.faces()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Face(id)));
        b.faceuses()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Faceuse(id)));
        b.loopuses()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Loopuse(id)));
        b.edges()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Edge(id)));
        b.edgeuses()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Edgeuse(id)));
        b.vertices()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Vertex(id)));
        b.vertexuses()
            .iter()
            .for_each(|(id, _)| add(EntityRef::Vertexuse(id)));
        let result_brep = key(EntityRef::Brep(crate::topology::BrepId::from_index(0)), 3);
        records.insert(result_brep.key, Topology::new());
        let original = |e| key(e, 1);
        let result = |e| key(e, 3);
        let original_curve = |e: EdgeId, t: i64| ObjectRef {
            key: ObjectKey((5_u64 << 60) | ((t as u64) << 32) | u64::from(e.index())),
            type_code: t,
        };
        let result_curve = |e: EdgeId, t: i64| ObjectRef {
            key: ObjectKey((4_u64 << 60) | ((t as u64) << 32) | u64::from(e.index())),
            type_code: t,
        };
        let lists = |_: bool, region: crate::topology::RegionId| {
            [0_u64, 1].map(|list| ObjectRef {
                key: ObjectKey((6_u64 << 60) | (list << 32) | u64::from(region.index())),
                type_code: 0,
            })
        };
        let mut notifications = OffsetNotifications {
            records: &mut records,
            attributes: &mut attributes,
            original_key_of: &original,
            result_key_of: &result,
            original_curve_ref: &original_curve,
            result_curve_ref: &result_curve,
            boolean_source_lists: &lists,
            result_brep,
            merge_identities: None,
        };
        f(b, &mut notifications)
    }

    /// A body named by its arena identities (as an imported one is): the edges copied in
    /// from the offset own their curves under those identities, not the copy's
    /// notification ones, so the body passes its check under its own naming, and the
    /// operation returns it (the 20 mm box, its top raised to z = 25: 10000 mm³).
    #[test]
    fn an_arena_named_body_keeps_its_naming_on_the_edges_copied_in() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        b.use_arena_naming().unwrap();
        let top = box_top(&k, &b);
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 25.0), Vec3::Z));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[top], vec![raised]);
        assert_eq!(why, None);
        let lines = validation::check_brep(
            &mut k,
            &mut b.clone_standing_for_self().unwrap(),
            validation::CheckLevel::Level2,
        )
        .unwrap()
        .lines();
        assert!(lines.is_empty(), "{lines:?}");
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold && (v - 10000.0).abs() <= 1e-9 * 10000.0, "{v}");
    }

    #[test]
    fn moves_the_top_of_a_box_and_keeps_it_a_solid() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 2.0, 2.0, 2.0).unwrap();
        let top = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = face_ops::surface(&b, f).unwrap().unwrap();
                let p = s
                    .evaluate_point(
                        &k,
                        s.natural_uv_domain_with_nurb(&k)
                            .unwrap()
                            .evaluate(0.5, 0.5),
                    )
                    .unwrap();
                (p.z - 2.0).abs() < 1e-9
            })
            .unwrap();
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 3.0), Vec3::Z));
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[top], vec![raised], notes)
        })
        .unwrap();
        assert_eq!(bp1::faces(&b, None).unwrap().len(), 6);
        // the cached topology fields agree with the links (the public integrity check)
        crate::topology::integrity::check(&b).unwrap();
        let e = calculate_bounding_box(&k, &mut b, BoundingBoxOptions::default()).unwrap();
        // the box carries the body's tolerance
        let near = |a: f64, b: f64| (a - b).abs() < 1e-4;
        assert!(near(e.max_at(2), 3.0) && near(e.min_at(2), 0.0) && near(e.max_at(0), 2.0));
    }

    /// A cylinder's side meets itself across its seam: given its tangent plane (open), it
    /// is refused before anything changes (fc0016 of the difftest unit kept the wrong side
    /// of an open shell, volume -877.6).
    #[test]
    fn a_seamed_face_given_a_plane_is_refused_unchanged() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0)
                .unwrap();
        let side = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                !matches!(
                    face_ops::surface(&b, f).unwrap().unwrap().kind(),
                    SurfaceKind::Plane(_)
                )
            })
            .unwrap();
        assert!(meets_itself(&b, side).unwrap());
        let before = (b.faces().len(), b.edges().len(), b.vertices().len());
        let tangent = Surface::from(Plane::from_normal(Vec3::new(1.0, 0.0, 1.0), Vec3::X));
        let e = with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[side], vec![tangent], notes)
        })
        .unwrap_err();
        assert_eq!(e.kind(), crate::error::ErrorKind::Unsupported, "{e}");
        assert!(matches!(
            e.failure().map(|f| &f.reason),
            Some(crate::error::Reason::Offset(OffsetFailure::SeamOpened { face })) if *face == side
        ));
        assert_eq!(
            (b.faces().len(), b.edges().len(), b.vertices().len()),
            before
        );
    }

    #[test]
    fn a_short_surface_list_is_a_null_pointer() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let face = bp1::faces(&b, None).unwrap()[0];
        let r = with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[face], Vec::new(), notes)
        });
        let e = r.unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.operation(), OP);
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::TooFewSurfaces {
                faces: 1,
                surfaces: 0,
            })
        );
    }

    /// The top face of a 20 mm cube.
    fn box_top(k: &Kernel, b: &Brep) -> FaceId {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = face_ops::surface(b, f).unwrap().unwrap();
                let p = s
                    .evaluate_point(
                        k,
                        s.natural_uv_domain_with_nurb(k).unwrap().evaluate(0.5, 0.5),
                    )
                    .unwrap();
                (p.z - 20.0).abs() < 1e-9
            })
            .unwrap()
    }

    /// A 20 mm cube's top given the tilted plane `z = 25 - 0.1 x - 0.2 y`, in closed form:
    /// each top vertex is the exact meet of the plane with its two side planes, `(x, y, 25 -
    /// 0.1 x - 0.2 y)`, to rounding at the part's scale; the bottom vertices, on kept faces
    /// only, stay bit for bit; the volume is the base times the height over its centre,
    /// `400 * 22 = 8800`.
    #[test]
    fn a_tilted_box_top_meets_its_sides_at_the_exact_plane_meets() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let top = box_top(&k, &b);
        let normal = Vec3::new(0.1, 0.2, 1.0);
        let tilted = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 25.0), normal));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[top], vec![tilted]);
        assert_eq!(why, None);
        let mut points: Vec<Point3> = b.vertices().iter().map(|(_, v)| v.point).collect();
        points.sort_by(|p, q| (p.z, p.x, p.y).partial_cmp(&(q.z, q.x, q.y)).unwrap());
        assert_eq!(points.len(), 8);
        for (p, (x, y)) in
            points[..4]
                .iter()
                .zip([(0.0, 0.0), (0.0, 20.0), (20.0, 0.0), (20.0, 20.0)])
        {
            assert_eq!(*p, Point3::new(x, y, 0.0), "a kept vertex moved");
        }
        for p in &points[4..] {
            let z = 25.0 - 0.1 * p.x - 0.2 * p.y;
            let on_sides = [p.x, p.y]
                .iter()
                .all(|c| c.abs() <= 1e-12 || (c - 20.0).abs() <= 1e-12);
            assert!(
                on_sides && (p.z - z).abs() <= 1e-12 * 25.0,
                "{p:?} vs z {z}"
            );
        }
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold && (v - 8800.0).abs() <= 1e-9 * 8800.0, "{v}");
    }

    /// WR-534 (the fork's tangency-labs/smlib@a1ee273): a 20 mm cube's top moved up by
    /// 60, further than the cube's size, is a sound 20 x 20 x 80 box: the neighbours'
    /// extension is derived from the moved surface (`local_extension_reach`).
    #[test]
    fn moves_the_top_of_a_box_further_than_its_size() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let top = box_top(&k, &b);
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 80.0), Vec3::Z));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[top], vec![raised]);
        assert_eq!(why, None);
        assert_eq!(bp1::faces(&b, None).unwrap().len(), 6);
        let (v, _) = volume_and_manifold(&k, &mut b);
        assert!((v - 32000.0).abs() <= 1e-9 * 32000.0, "{v}");
    }

    /// Second review, finding 11: with the exact analytic mate (WR-495), the analytic copies
    /// of the faces' surfaces are extended by each face's derived reach (not five offset
    /// distances, 2.5 times the body's bounding radius in a local operation): a cylinder's
    /// top raised 0.5 meets its side on the exact circle there, a sound solid of the
    /// raised cylinder's volume.
    #[test]
    fn a_raised_cylinder_top_mates_on_its_exact_circle_within_the_derived_reach() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0).unwrap();
        let top = box_top(&k, &b);
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 20.5), Vec3::Z));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[top], vec![raised]);
        assert_eq!(why, None);
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold);
        let want = crate::math::PI * 25.0 * 20.5;
        assert!((v - want).abs() <= 1e-6 * want, "{v} vs {want}");
    }

    /// The same top given a plane parametrised over the unit square, 20 mm a unit: the
    /// body built leaves the corner over (20, 20) unbuilt (the vertical edge there ends at
    /// the old top, z = 20, and the moved top's two edges into that corner end 60 from
    /// their vertex), so it is refused as not sound, the cube as it came in (a defect of
    /// its own, not of the gate: the plane through the same points parametrised by length
    /// gives the sound box above).
    #[test]
    fn a_far_top_on_a_unit_square_plane_is_refused_as_not_sound() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let top = box_top(&k, &b);
        let raised = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 80.0),
            Vec3::X,
            Vec3::Y,
            crate::math::Vec2::new(20.0, 20.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[top], vec![raised]);
        // refused as not sound by the check after the body was built; which lines it
        // reports, and where the first one is, are incidental to how the body was built,
        // so only the class is asserted (the input's own `Debug` form is checked above)
        assert!(
            matches!(
                why,
                Some(OffsetFailure::Unsound {
                    what: crate::error::offset::Unsoundness::Check { .. }
                })
            ),
            "{why:?}"
        );
    }

    /// The volume and whether the body is a manifold solid, with the cached topology
    /// fields agreeing with the links.
    fn volume_and_manifold(k: &Kernel, b: &mut Brep) -> (f64, bool) {
        crate::topology::integrity::check(b).unwrap();
        let volume = crate::mass::integrator::properties::brep_volume_default(k, b, 1e-6).unwrap();
        (
            volume,
            crate::query::api_queries::brep_is_manifold_solid(b).unwrap(),
        )
    }

    /// The face of `b` whose surface is not a plane (a primitive's side).
    fn curved_face(b: &Brep) -> FaceId {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                !matches!(
                    face_ops::surface(b, f).unwrap().unwrap().kind(),
                    SurfaceKind::Plane(_)
                )
            })
            .unwrap()
    }

    /// `b`'s curved face given `surface`: Ok, a manifold solid with the input's volume to
    /// rounding (the closed form `volume` to the integrator's accuracy, 1e-6), faces, edges,
    /// vertices and tolerance.
    fn given_its_own(mut k: Kernel, mut b: Brep, surface: Surface, volume: f64) {
        let face = curved_face(&b);
        let before = (b.faces().len(), b.edges().len(), b.vertices().len());
        let tolerance = b.tolerance();
        let (input, _) = volume_and_manifold(&k, &mut b);
        assert!(
            (input - volume).abs() <= 1e-6 * volume,
            "{input} vs {volume}"
        );
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[face], vec![surface], notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold);
        assert!((v - input).abs() <= 1e-12 * input, "{v} vs {input}");
        assert_eq!(
            (b.faces().len(), b.edges().len(), b.vertices().len()),
            before
        );
        assert_eq!(b.tolerance(), tolerance);
    }

    /// A cylinder's side given the same cylinder (another surface of
    /// it, over another extent) keeps its surface and edges: the body is unchanged.
    #[test]
    fn a_cylinder_given_its_own_cylinder_is_unchanged() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let s = Surface::from(
            ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), 1.0, 4.0).unwrap(),
        );
        given_its_own(k, b, s, 2.0 * std::f64::consts::PI);
    }

    #[test]
    fn a_cone_given_its_own_cone_is_unchanged() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let b = ap::create_cone(&mut k, Point3::ZERO, 2.0, 1.0, 3.0).unwrap();
        let s = Surface::from(ap::create_cone_surface(&k, Point3::ZERO, 2.0, 1.0, 3.0).unwrap());
        given_its_own(
            k,
            b,
            s,
            std::f64::consts::PI * 3.0 / 3.0 * (4.0 + 2.0 + 1.0),
        );
    }

    #[test]
    fn a_sphere_given_its_own_sphere_is_unchanged() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let b = ap::create_sphere(&mut k, Point3::new(1.0, 2.0, 3.0), 1.5).unwrap();
        let other = ap::create_sphere(&mut k, Point3::new(1.0, 2.0, 3.0), 1.5).unwrap();
        let s = face_ops::surface(&other, curved_face(&other))
            .unwrap()
            .unwrap()
            .clone();
        given_its_own(
            k,
            b,
            s,
            4.0 / 3.0 * std::f64::consts::PI * det::powi(1.5_f64, 3),
        );
    }

    #[test]
    fn a_torus_given_its_own_torus_is_unchanged() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let b = ap::create_torus(&mut k, Point3::ZERO, 3.0, 1.0).unwrap();
        let s = Surface::from(ap::create_torus_surface(&k, Point3::ZERO, 3.0, 1.0).unwrap());
        given_its_own(k, b, s, 2.0 * det::powi(std::f64::consts::PI, 2) * 3.0);
    }

    /// A whole torus's one face, meeting only itself across its seams, given the coaxial
    /// torus a half wider (its offset by 0.5): it has no neighbour, so no reach to bound,
    /// and the body grows to the new torus, `2 π² R r²`, with the same face, edges and
    /// vertex. (The reach used to be asked of the torus's class first, which has no
    /// certified bound, and the move was refused.)
    #[test]
    fn a_torus_given_a_wider_coaxial_torus_moves_to_it() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_torus(&mut k, Point3::ZERO, 3.0, 1.0).unwrap();
        let face = curved_face(&b);
        let before = (b.faces().len(), b.edges().len(), b.vertices().len());
        let s = Surface::from(ap::create_torus_surface(&k, Point3::ZERO, 3.0, 1.5).unwrap());
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[face], vec![s], notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold);
        let want = 2.0 * det::powi(std::f64::consts::PI, 2) * 3.0 * 1.5 * 1.5;
        assert!((v - want).abs() <= 1e-6 * want, "{v} vs {want}");
        assert_eq!(
            (b.faces().len(), b.edges().len(), b.vertices().len()),
            before
        );
    }

    /// A plane through the origin with normal `(0, -t, 1)` (axes `x`, `(0, 1, t)`), and the
    /// parallel plane through `(0, s, 0)`, apart by `t s` along the normal. With `s`
    /// subnormal, or `t s` below the least normal, the products `t s` round to zero and
    /// so do their `fma` errors: rounded, the origin read as on the plane. Out of the
    /// exact range, the planes are not shown the same, so the face moves; the plane is
    /// still its own.
    #[test]
    fn a_plane_a_subnormal_coordinate_apart_is_not_its_own() {
        let plane = |t: f64, s: f64| {
            Axis2Placement::from_stored(
                Point3::new(0.0, s, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, t),
            )
        };
        for (t, s) in [(1e-14, 1e-310), (1e-14, 5e-324), (1e-30, 1e-300)] {
            let own = plane(t, 0.0);
            assert!(same_plane(&own, &own));
            assert!(!same_plane(&own, &plane(t, s)), "t = {t}, s = {s}");
            assert!(!same_plane(&plane(t, s), &own), "t = {t}, s = {s}");
        }
    }

    /// A cylinder's side given the coaxial cylinder one rounding wider moves, by a reach
    /// of rounding size: the extension of the neighbours by that tiny margin is built, and
    /// the body is the wider cylinder.
    #[test]
    fn a_cylinder_given_one_a_rounding_wider_moves_by_it() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let r = f64::from_bits(1.0_f64.to_bits() + 1);
        let s = Surface::from(
            ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), r, 4.0).unwrap(),
        );
        let face = curved_face(&b);
        let tolerance = b.tolerance();
        let (input, _) = volume_and_manifold(&k, &mut b);
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[face], vec![s], notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold);
        // no edge is kept (each touches the side), and the body keeps the input's tolerance
        // all the same
        assert_eq!(b.tolerance(), tolerance);
        // the new caps' edges are re-intersected B-splines within the body's tolerance of
        // the circles (as for any moved cylinder side), so the volume is within the
        // tolerance times the area (2 pi r h + 2 pi r^2) of the input's
        let bound = b.tolerance() * 6.0 * std::f64::consts::PI;
        assert!((v - input).abs() <= bound, "{v} vs {input}");
    }

    /// A box's top raised, its bottom's four edges kept (their
    /// faces and their vertices' faces all stay). Each is the original edge in the result:
    /// the same curve over the same interval, its tolerance and its vertices' not below
    /// the input's; the body's tolerance is the input's; the result is a manifold solid.
    #[test]
    fn a_raised_top_keeps_the_bottom_edges_as_they_were() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();
        let input = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();
        let top = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = face_ops::surface(&b, f).unwrap().unwrap();
                let p = s
                    .evaluate_point(
                        &k,
                        s.natural_uv_domain_with_nurb(&k)
                            .unwrap()
                            .evaluate(0.5, 0.5),
                    )
                    .unwrap();
                (p.z - 2.0).abs() < 1e-9
            })
            .unwrap();
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 3.0), Vec3::Z));
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[top], vec![raised], notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold && (v - 12.0).abs() <= 1e-6 * 12.0, "{v}");
        assert_eq!(b.tolerance(), input.tolerance());
        // the curve's points at its interval's ends and quarters, bit for bit
        let points = |br: &Brep, e: EdgeId| {
            let c = crate::topology::edge::curve(br, e).unwrap().unwrap();
            let i = crate::topology::edge::interval(br, e).unwrap();
            [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| {
                c.evaluate_point(&k, i.min() + t * (i.max() - i.min()))
                    .unwrap()
            })
        };
        let bottom: Vec<_> = input
            .edges()
            .iter()
            .map(|(e, _)| e)
            .filter(|&e| points(&input, e).iter().all(|p| p.z == 0.0))
            .collect();
        assert_eq!(bottom.len(), 4);
        for e in bottom {
            let want = points(&input, e);
            let interval = crate::topology::edge::interval(&input, e).unwrap();
            let kept: Vec<_> = b
                .edges()
                .iter()
                .map(|(f, _)| f)
                .filter(|&f| points(&b, f) == want)
                .collect();
            let &[f] = kept.as_slice() else {
                panic!("edge {e:?}: {} copies", kept.len());
            };
            let got = crate::topology::edge::interval(&b, f).unwrap();
            assert_eq!(
                (got.min().to_bits(), got.max().to_bits()),
                (interval.min().to_bits(), interval.max().to_bits())
            );
            assert!(b.edge(f).unwrap().tolerance >= input.edge(e).unwrap().tolerance);
            let (s0, s1) = crate::topology::edge::start_end_vertices(&input, e).unwrap();
            let (t0, t1) = crate::topology::edge::start_end_vertices(&b, f).unwrap();
            for (s, t) in [(s0, t0), (s1, t1)] {
                let (s, t) = (
                    input.vertex(s.unwrap()).unwrap(),
                    b.vertex(t.unwrap()).unwrap(),
                );
                assert_eq!(s.point, t.point);
                assert!(t.tolerance >= s.tolerance);
            }
        }
    }

    /// A pyramid as the difftest unit's `Solids/pyramid.smb` is made: a rectangular base
    /// and four triangular sides, each face a bicubic B-spline patch over `[0, 1]^2` (a
    /// side's far row collapsed onto the apex), at the file's B-rep tolerance.
    fn bicubic_pyramid(k: &mut Kernel) -> Brep {
        use crate::geom::extent2d::Extent2d;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as Net;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        let (x, y, h) = (
            83.555_557_250_976_56,
            87.111_114_501_953_12,
            101.333_335_876_464_84,
        );
        let base = [
            Point3::new(-x, -y, 0.0),
            Point3::new(x, -y, 0.0),
            Point3::new(x, y, 0.0),
            Point3::new(-x, y, 0.0),
        ];
        let apex = Point3::new(0.0, 0.0, h);
        let third = |a: Point3, b: Point3, i: u32| a + (b - a) * (f64::from(i) / 3.0);
        // rows along the first side, columns towards the second
        let patch = |row: &dyn Fn(u32) -> (Point3, Point3)| {
            let net: Vec<Vec<CPoint>> = (0..4)
                .map(|i| {
                    let (a, b) = row(i);
                    (0..4)
                        .map(|j| {
                            let p = third(a, b, j);
                            CPoint::new(p.x, p.y, p.z, NOW)
                        })
                        .collect()
                })
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            let n = Net::new(net, 3, 3, knots.clone(), knots).unwrap();
            Surface::from(BSplineSurface::from_gw_nurb(&n))
        };
        let mut surfaces = vec![patch(&|i| {
            (third(base[0], base[1], i), third(base[3], base[2], i))
        })];
        for s in 0..4 {
            let (a, b) = (base[s], base[(s + 1) % 4]);
            surfaces.push(patch(&|i| (third(a, b, i), apex)));
        }
        let mut b = crate::topology::brep::p3::new_brep(
            k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = crate::topology::topology_traverser::Marks::default();
            let this_face = |f: FaceId| crate::topology::loopuse::notify_ref(EntityRef::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            for s in surfaces {
                create_face_from_surface(k, &mut b, Some(s), &domain, &mut fenv).unwrap();
            }
        }
        p2::set_tolerance(k, &mut b, 0.001_013_333_358_765, false, true).unwrap();
        p5::stitch_and_orient(k, &mut b, &p5::StitchAndOrientOptions::default()).unwrap();
        b.refresh_cached_topology();
        b
    }

    /// gen0044 of the difftest unit: a pyramid's side replaced by the plane through its old
    /// edges (its middle point and normal there, so the same plane to rounding). Nothing
    /// moves, and the neighbours' new edges must still cross the extended surfaces'
    /// boundaries: the body is a sound manifold solid with the input's volume, the same
    /// faces, edges and vertices, and its B-spline surfaces' knot vectors are valid. The
    /// side's two edges end at the apex at two parameters (its collapsed row, a pole): the
    /// plane's face has no edge there, where it had one of no length on that face alone.
    #[test]
    fn a_pyramid_side_given_the_plane_through_its_edges_stays_sound() {
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        let mut k = Kernel::default();
        let mut b = bicubic_pyramid(&mut k);
        let (input, _) = volume_and_manifold(&k, &mut b);
        let before = (b.faces().len(), b.edges().len(), b.vertices().len());
        let side = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = face_ops::surface(&b, f).unwrap().unwrap();
                let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
                s.evaluate_normal(&k, uv, Side::Left, Side::Left).unwrap().z > 0.0
            })
            .unwrap();
        let s = face_ops::surface(&b, side).unwrap().unwrap();
        let uv = b.face(side).unwrap().uv_domain.evaluate(0.5, 0.5);
        let p = s.evaluate_point(&k, uv).unwrap();
        let n = s.evaluate_normal(&k, uv, Side::Left, Side::Left).unwrap();
        let plane = Surface::from(Plane::from_normal(Vec3::new(p.x, p.y, p.z), n));
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[side], vec![plane], notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold);
        assert!((v - input).abs() <= 1e-9 * input, "{v} vs {input}");
        assert_eq!(
            (b.faces().len(), b.edges().len(), b.vertices().len()),
            before
        );
        b.use_arena_naming().unwrap();
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "{lines:?}");
        for (_, f) in b.faces().iter() {
            let net = match f.surface.as_ref().map(Surface::kind) {
                Some(SurfaceKind::BSpline(s)) => s,
                Some(SurfaceKind::Plane(p)) => p.base(),
                _ => continue,
            };
            let n = net.gw_nurb().unwrap();
            for (knots, degree) in [(n.u_knots(), n.p()), (n.v_knots(), n.q())] {
                let ordered = knots.iter().zip(knots.iter().skip(1)).all(|(a, b)| a <= b);
                assert!(ordered, "{knots:?}");
                assert!(
                    knots
                        .chunk_by(|a, b| a == b)
                        .all(|run| run.len() <= degree + 1),
                    "{knots:?} degree {degree}"
                );
            }
        }
    }

    /// gen0091 of the difftest unit: a pyramid's side given the plane through its edges and
    /// the side across its apex from it moved out. The four sides no longer meet in one point:
    /// the apex splits into two vertices and a new edge between the two sides the moved one
    /// parts on the default split path. The new vertex is next to the apex, a pole of the
    /// fourth side's B-spline patch, and on no extension of it (a side's extension narrows to
    /// nothing at the pole): the side, which lies on a plane, continues as that plane. The
    /// body is the convex solid of the five planes, a sound manifold of nine edges and six
    /// vertices.
    #[test]
    fn a_pyramid_side_moved_past_its_apex_splits_it_on_the_planes_beside() {
        assert_pyramid_split_on_its_five_planes([2, 1]);
    }

    /// Both selections describe the same five-plane convex solid. Check its
    /// independent plane-intersection vertices as well as its volume and validity.
    fn assert_pyramid_split_on_its_five_planes(selection: [usize; 2]) {
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        let mut k = Kernel::default();
        let mut b = bicubic_pyramid(&mut k);
        let all = bp1::faces(&b, None).unwrap();
        // the planes of the faces, each as (point, outward unit normal)
        let centre = Vec3::new(0.0, 0.0, 25.0);
        let planes: Vec<(Vec3, Vec3)> = all
            .iter()
            .map(|&f| {
                let s = face_ops::surface(&b, f).unwrap().unwrap();
                let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
                let p = s.evaluate_point(&k, uv).unwrap();
                let n = s.evaluate_normal(&k, uv, Side::Left, Side::Left).unwrap();
                (p, if n.dot(p - centre) > 0.0 { n } else { n * -1.0 })
            })
            .collect();
        // faces: the base, then the sides along y = -y0, x = x0, y = y0, x = -x0
        let (moved, distance) = (1_usize, 0.407_738_046_172_282_6);
        let mut given = planes.clone();
        given[moved].0 = given[moved].0 + given[moved].1 * distance;
        let surfaces = selection
            .map(|i| Surface::from(Plane::from_normal(given[i].0, given[i].1)))
            .to_vec();
        let selected_faces = selection.map(|i| all[i]);
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &selected_faces, surfaces, notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold);
        assert_eq!(
            (b.faces().len(), b.edges().len(), b.vertices().len()),
            (5, 9, 6)
        );
        b.use_arena_naming().unwrap();
        for level in [CheckLevel::Level0, CheckLevel::Level1, CheckLevel::Level2] {
            let check = check_brep(&mut k, &mut b, level).unwrap();
            assert!(
                check.is_valid() && check.failure_count() == 0,
                "{selection:?} {level:?}: {:?}",
                check.lines()
            );
        }
        // the convex solid of the five planes: its corners, and its volume from its faces'
        // fans about the base's centre
        let meet = |[i, j, l]: [usize; 3]| {
            let [(p, a), (q, c), (r, e)] = [given[i], given[j], given[l]];
            let det = a.dot(c.cross(e));
            (c.cross(e) * a.dot(p) + e.cross(a) * c.dot(q) + a.cross(c) * e.dot(r)) * (1.0 / det)
        };
        let corner = |i: usize, j: usize| meet([0, i, j]);
        let (b0, b1, b2, b3) = (corner(4, 1), corner(1, 2), corner(2, 3), corner(3, 4));
        let (apex, top) = (meet([2, 3, 4]), meet([1, 2, 4]));
        let expected_vertices = [b0, b1, b2, b3, apex, top];
        let actual_vertices: Vec<_> = b.vertices().iter().map(|(_, v)| v.point).collect();
        let scale = expected_vertices
            .iter()
            .map(|p| p.max_dimension())
            .fold(0.0, f64::max);
        let same_point = |p: Vec3, q: Vec3| p.distance(q) <= 1e-9 * scale;
        for &p in &actual_vertices {
            assert!(
                expected_vertices.iter().any(|&q| same_point(p, q)),
                "{selection:?}: unexpected vertex {p:?}"
            );
        }
        for &p in &expected_vertices {
            assert!(
                actual_vertices.iter().any(|&q| same_point(p, q)),
                "{selection:?}: missing plane intersection {p:?}"
            );
        }
        let faces: [&[Vec3]; 5] = [
            &[b0, b3, b2, b1],
            &[b0, b1, top],
            &[b1, b2, apex, top],
            &[b2, b3, apex],
            &[b3, b0, top, apex],
        ];
        let o = (b0 + b2) * 0.5;
        let want: f64 = faces
            .iter()
            .map(|f| {
                f.iter()
                    .skip(1)
                    .zip(f.iter().skip(2))
                    .map(|(&p, &q)| (f[0] - o).dot((p - o).cross(q - o)) / 6.0)
                    .sum::<f64>()
            })
            .sum();
        assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    }

    /// `b`'s `faces` given `surfaces`: the offset refusal (`Some`), `b` then exactly as it
    /// came in (its `Debug` form, every surface's cache included, the same before and
    /// after), or `None` when the body is returned. What a returned body is, each test
    /// asserts itself.
    fn refused_unchanged_or_returned(
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: Vec<Surface>,
    ) -> Option<OffsetFailure> {
        let before = format!("{b:?}");
        let r = with_notifications(b, |b, notes| local_operation(k, b, faces, surfaces, notes));
        let e = r.err()?;
        assert_eq!(e.kind(), crate::error::ErrorKind::Unsupported, "{e}");
        let Some(crate::error::Reason::Offset(why)) = e.failure().map(|f| &f.reason) else {
            panic!("not an offset refusal: {e}");
        };
        assert!(
            format!("{b:?}") == before,
            "refused ({why:?}), but the input changed"
        );
        Some(*why)
    }

    /// A 10 mm cube with its vertical edge at x = y = 10 rounded r 2, and the round.
    fn box_rounded_r2(k: &mut Kernel) -> (Brep, FaceId) {
        use crate::blend::fillet_executive::api::fillet_edges;
        use crate::topology::{edge, vertex};
        let mut b = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e = b
            .edges()
            .ids()
            .find(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                [s, t].into_iter().flatten().all(|v| {
                    let p = vertex::point(&b, v).unwrap();
                    p.x == 10.0 && p.y == 10.0
                })
            })
            .unwrap();
        fillet_edges(k, &mut b, &[e], 2.0, 1, 1, 1.0).unwrap();
        let round = curved_face(&b);
        (b, round)
    }

    /// A refusal leaves everything as it came in: `b` in its `Debug` form, the caches its
    /// surfaces had built before the call included (none dropped, none added), and the
    /// caller's notification records and attributes. Refused while the offset's loop gaps
    /// are closed — the straight bridge that would join a gap is not established on the
    /// face's own surface within the operation's tolerance — a cube's round given a narrower
    /// coaxial cylinder, and a split block's top piece turned and raised off its twin (no
    /// step: their planes are not parallel); `b` carries an attribute of its
    /// own, lent to the offset, and the caller's store one of the caller's.
    #[test]
    fn a_refusal_leaves_the_input_its_caches_and_the_callers_stores_as_they_were() {
        use crate::geom::attribute::{Attribute, Behavior};
        use crate::primitive::api_primitives as ap;
        type Make = fn(&mut Kernel) -> (Brep, FaceId, Surface, FaceId);
        let cases: [(&str, Make); 2] = [
            // the round is the face whose offset loop's gap the bridge would join
            ("round", |k| {
                let (b, round) = box_rounded_r2(k);
                let s = ap::create_cylinder_surface(k, Point3::new(8.0, 8.0, -1.0), 1.8, 12.0);
                (b, round, Surface::from(s.unwrap()), round)
            }),
            // the split block's piece x < 30 turned 0.02 rad about the split line and raised
            // 1, on its own plane so moved: the gap the bridge would join is in the loop of
            // its twin, the top piece x > 30
            ("turned piece", |k| {
                use crate::geom::axis2_placement::Axis2Placement;
                let (b, piece) = split_block_piece(k);
                let (c, sn) = (det::cos(0.02_f64), det::sin(0.02_f64));
                let pivot = Point3::new(30.0, 0.0, 20.0);
                let turned = Point3::new(
                    c * pivot.x + sn * pivot.z,
                    pivot.y,
                    -sn * pivot.x + c * pivot.z,
                );
                let place = Axis2Placement::new(
                    pivot + Vec3::new(0.0, 0.0, 1.0) - turned,
                    Vec3::new(c, 0.0, -sn),
                    Vec3::Y,
                );
                let mut s = face_ops::surface(&b, piece).unwrap().unwrap().clone();
                s.transform(k, &place, None).unwrap();
                let twin = bp1::faces(&b, None)
                    .unwrap()
                    .into_iter()
                    .find(|&f| {
                        let face = b.face(f).unwrap();
                        let surface = face.surface.as_ref().unwrap();
                        let p = surface
                            .evaluate_point(k, face.uv_domain.evaluate(0.5, 0.5))
                            .unwrap();
                        (p.z - 20.0).abs() < 1e-9 && p.x > 30.0
                    })
                    .unwrap();
                (b, piece, s, twin)
            }),
        ];
        for (name, make) in cases {
            let mut k = Kernel::default();
            let (mut b, face, s, at) = make(&mut k);
            b.add_attribute(EntityRef::Face(face), Attribute::long(7, 1, Behavior::Copy))
                .unwrap();
            // populate caches on `b`'s surfaces before capturing `before`
            validation::soundness(&mut k, &mut b).unwrap();
            assert!(
                bp1::faces(&b, None).unwrap().into_iter().any(|f| b
                    .face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .is_some_and(Surface::has_trim_cache)),
                "{name}: expected at least one populated surface trim cache before refusal"
            );
            let before = format!("{b:?}");
            let (r, stores) = with_notifications(&mut b, |b, notes| {
                let h = notes
                    .attributes
                    .insert(Attribute::long(9, 2, Behavior::Copy))
                    .unwrap();
                notes
                    .attributes
                    .add_attribute(ObjectKey(1 << 62), h)
                    .unwrap();
                let stores = (format!("{:?}", notes.records), notes.attributes.clone());
                let r = local_operation(&mut k, b, &[face], vec![s], notes);
                let after = (format!("{:?}", notes.records), notes.attributes.clone());
                (r, (stores, after))
            });
            let e = r.expect_err(name);
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::Unsupported,
                "{name}: {e}"
            );
            assert!(
                matches!(
                    e.failure().map(|f| &f.reason),
                    Some(crate::error::Reason::Offset(
                        OffsetFailure::LoopGapUncertified { face: refused }
                    )) if *refused == Some(at)
                ),
                "{name}: {e}"
            );
            assert!(format!("{b:?}") == before, "{name}: the input changed");
            assert!(stores.0 .0 == stores.1 .0, "{name}: the records changed");
            assert!(stores.0 .1 == stores.1 .1, "{name}: the attributes changed");
        }
    }

    /// The gate checks the owners against the body's naming, not against the owners the
    /// geometry records itself: an edge's curve owned under an identity no edge has
    /// fails `standing`'s owner test, where `soundness` (each geometry's recorded owner
    /// taken as right) cannot see it.
    #[test]
    fn the_gate_checks_curve_owners_against_the_bodys_naming() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();
        let measure = |k: &mut Kernel, b: &Brep| {
            let mut copy = b.clone_standing_for_self().unwrap();
            let standing = validation::standing(k, &mut copy).unwrap();
            let mut copy = b.clone_standing_for_self().unwrap();
            (
                standing.check,
                validation::soundness(k, &mut copy).unwrap().check,
            )
        };
        let (clean, clean_own) = measure(&mut k, &b);
        assert!(
            clean.is_valid() && clean_own.is_valid(),
            "{:?}",
            clean.lines()
        );
        // an edge's identity no edge of the body has
        let mut wrong = b.owner_identity(EntityRef::Edge(b.edges().ids().next().unwrap()));
        wrong.key = ObjectKey(wrong.key.0 ^ (1 << 40));
        let e0 = b.edges().ids().next().unwrap();
        let curve = b.edge_mut(e0).unwrap().curve.as_mut().unwrap();
        let _ = curve.set_owner(Some(wrong), None);
        let (named, own) = measure(&mut k, &b);
        assert!(
            !named.failures_beyond(&clean).is_empty(),
            "{:?}",
            named.lines()
        );
        assert!(
            own.failures_beyond(&clean_own).is_empty(),
            "{:?}",
            own.lines()
        );
    }

    /// A sound result never has its input measured: a 2 x 2 x 2 box passes the gate as the
    /// body built, and the input's copy is never checked (its standing stays unmeasured, the
    /// copy kept), so a face edit that builds runs one whole-body check, not two. The input is
    /// the box itself, so the gate's verdict is the one the eager measurement gave.
    #[test]
    fn a_sound_result_leaves_its_input_unmeasured() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();
        let mut input = InputStanding::of(&b).unwrap();
        refuse_unsound(&mut k, &mut b, &mut input).unwrap();
        assert!(input.measured.is_none() && input.copy.is_some());
    }

    /// The bottom stays put. All four sides keep their planes but have new
    /// top edges, so they need the same crossing check as the moved face.
    #[test]
    fn a_raised_top_checks_the_sides_but_skips_the_bottom() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let before = b.clone_standing_for_self().unwrap();
        let top = box_top(&k, &b);
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 25.0), Vec3::Z));
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[top], vec![raised], notes)
        })
        .unwrap();
        let mut input = InputStanding::of(&before).unwrap();
        let (b, _, _) = measure_result(&mut k, &b, &mut input).unwrap();
        let (old, new) = changed_boundaries(&k, &before, &b).unwrap();
        for (body, faces) in [(&before, old), (&b, new)] {
            assert_eq!(faces.len(), 5);
            for f in faces {
                let s = face_ops::surface(body, f).unwrap().unwrap();
                let uv = s.natural_uv_domain_with_nurb(&k).unwrap().mid();
                assert!(s.evaluate_point(&k, uv).unwrap().z > 0.0);
            }
        }
    }

    /// The loop visits (3, 0) inside its first edge, then at a corner.
    /// Only the corner whose next edge goes below the axis crosses it.
    #[test]
    fn a_crossing_through_a_vertex_counts_only_when_added() {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        let mut face = |y| {
            let points = [(0., 0.), (6., 0.), (6., 5.), (3., 0.), (0., y), (0., 0.)];
            let curves: Vec<_> = points
                .windows(2)
                .map(|pair| {
                    let point = |(x, y)| Point3::new(x, y, 0.);
                    Curve::from(create_line_segment(point(pair[0]), point(pair[1])).unwrap())
                })
                .collect();
            create_planar_faces(&mut k, &curves).unwrap()
        };
        let mut touch = face(2.);
        let mut cross = face(-2.);
        let mut clean = InputStanding::of(&touch).unwrap();
        let mut faulty = InputStanding::of(&cross).unwrap();
        assert!(!adds_self_crossing_loop(&k, &mut touch, &mut clean).unwrap());
        assert!(adds_self_crossing_loop(&k, &mut cross, &mut clean).unwrap());
        faulty.standing(&mut k).unwrap();
        assert!(!adds_self_crossing_loop(&k, &mut cross, &mut faulty).unwrap());
    }

    /// A body whose volume's sign is not proved is refused as such: the quarter shell R 10,
    /// t 1e-6 passes the check, but its faces' boundaries lie apart by about its thickness,
    /// so the strips between them hold 0 in its enclosure whatever its cells become.
    #[test]
    fn the_gate_refuses_a_body_whose_sign_it_cannot_prove() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylindrical_box(
            &mut k,
            Point3::ZERO,
            10.0,
            10.0,
            10.0 + 1e-6,
            0.0,
            90.0,
        )
        .unwrap();
        let mut input = InputStanding::of(&b).unwrap();
        let e = refuse_unsound(&mut k, &mut b, &mut input).unwrap_err();
        assert!(
            matches!(
                e.failure().map(|f| &f.reason),
                Some(crate::error::Reason::Offset(OffsetFailure::Unsound {
                    what: crate::error::offset::Unsoundness::VolumeUndecided
                }))
            ),
            "{e}"
        );
    }

    /// A body whose pointer check fails is not checked further (`AssertValid` is skipped):
    /// the gate refuses it even where its input failed the pointer check alike, rather
    /// than finding nothing beyond the input's failures.
    #[test]
    fn the_gate_refuses_a_body_whose_geometry_it_cannot_check() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();
        let e = b.edges().ids().next().unwrap();
        b.edge_mut(e).unwrap().curve = None;
        let mut input = InputStanding::of(&b).unwrap();
        let e = refuse_unsound(&mut k, &mut b, &mut input).unwrap_err();
        // a body that fails the check has the input measured, to hold it to what it adds
        let measured = input.measured.as_ref().expect("the input measured");
        assert!(
            measured.check.assert_valid.is_none(),
            "{:?}",
            measured.check.lines()
        );
        assert!(
            matches!(
                e.failure().map(|f| &f.reason),
                Some(crate::error::Reason::Offset(OffsetFailure::Unsound {
                    what: crate::error::offset::Unsoundness::GeometryUnchecked
                }))
            ),
            "{e}"
        );
    }

    /// A torus face meets itself across seams both ways round; a cylinder
    /// is closed one way only, so one seam would have no edge: refused before anything
    /// changes.
    #[test]
    fn a_torus_given_a_cylinder_is_refused_as_a_seam_opened() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_torus(&mut k, Point3::ZERO, 3.0, 1.0).unwrap();
        let face = curved_face(&b);
        let s = Surface::from(
            ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -2.0), 3.5, 4.0).unwrap(),
        );
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[face], vec![s]);
        assert!(
            matches!(why, Some(OffsetFailure::SeamOpened { face: f }) if f == face),
            "{why:?}"
        );
    }

    /// `b`'s curved face, a full turn of a cone or cylinder, given `given`, a coaxial one
    /// of another radius whose own parameters do not carry the face's seam (`keeps_seams`
    /// refuses it as it came): built (#13721) on the face's own surface offset onto it, a
    /// manifold solid of the closed-form `volume` (to the integrator's 1e-6) with the
    /// faces, edges and vertices it had, the face on a cone of `radius` at the height
    /// `height` (along z).
    fn a_full_turn_given_a_coaxial_cone_is_built(
        mut k: Kernel,
        mut b: Brep,
        given: Surface,
        volume: f64,
        (height, radius): (f64, f64),
    ) {
        let face = curved_face(&b);
        assert!(meets_itself(&b, face).unwrap());
        assert!(!keeps_seams(&k, &mut b, face, &given).unwrap());
        let before = (b.faces().len(), b.edges().len(), b.vertices().len());
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[face], vec![given]);
        assert!(why.is_none(), "{why:?}");
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold);
        assert!((v - volume).abs() <= 1e-6 * volume, "{v} vs {volume}");
        assert_eq!(
            (b.faces().len(), b.edges().len(), b.vertices().len()),
            before
        );
        let side = curved_face(&b);
        let s = face_ops::surface(&b, side).unwrap().unwrap();
        let SurfaceKind::Cone(c) = s.kind() else {
            panic!("the side is not on a cone: {s:?}");
        };
        let p = c.rev().position();
        let at = c.radius((Point3::new(0.0, 0.0, height) - p.origin()).dot(p.z_axis()));
        assert!((at - radius).abs() <= 1e-9, "{at} vs {radius}");
    }

    /// A cylinder's side given a coaxial cylinder of another radius. A cylinder's u is its
    /// arc length, of period `2π r`: the side's UV loops, copied onto the given surface, run
    /// u over `[0, 2π]` (radius 1), which on radius 1.5 is two thirds of the way round and on
    /// 0.5 twice round, so its seam lines (u = 0 and u = 2π) lift to two different rulings
    /// there and the seam has no edge (it was refused as a seam opened; before the seams were
    /// matched, the body was built and the gate refused it: an edge's curve owner, #61, and
    /// a vertex an edge is not on, #82). The side takes its own cylinder offset onto the
    /// given one, whose parameters are its own: the cylinder of radius 1.5 or 0.5 and
    /// height 2, `2π r²`.
    #[test]
    fn a_cylinder_given_a_coaxial_cylinder_of_another_radius_is_built_on_its_own_parameters() {
        use crate::primitive::api_primitives as ap;
        for radius in [1.5, 0.5] {
            let mut k = Kernel::default();
            let b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
            let s = Surface::from(
                ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), radius, 4.0).unwrap(),
            );
            let volume = 2.0 * crate::math::PI * radius * radius;
            a_full_turn_given_a_coaxial_cone_is_built(k, b, s, volume, (1.0, radius));
        }
    }

    /// A cylinder's side given a coaxial cylinder of radius 1.5 whose seam is turned 1 rad
    /// about the axis: the side takes its own cylinder offset onto it, its seam where it
    /// was (the given frame is not used): `2π 1.5²`.
    #[test]
    fn a_cylinder_given_a_wider_cylinder_with_its_seam_turned_is_built_on_its_own_parameters() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let mut s = Surface::from(
            ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), 1.5, 4.0).unwrap(),
        );
        let (c, n) = (det::cos(1.0), det::sin(1.0));
        let turn = Axis2Placement::new(Point3::ZERO, Vec3::new(c, n, 0.0), Vec3::new(-n, c, 0.0));
        s.transform(&k, &turn, None).unwrap();
        let volume = 2.0 * crate::math::PI * 1.5 * 1.5;
        a_full_turn_given_a_coaxial_cone_is_built(k, b, s, volume, (1.0, 1.5));
    }

    /// A 10 x 10 x 2 plate with a hole of radius 2 through it at (5, 5), its wall (a full
    /// turn, facing the axis) given the coaxial cylinder of radius 3 or 1.5: the wall takes
    /// its own cylinder offset onto it, the plate less the new hole, `200 − 2π r²`.
    #[test]
    fn a_hole_wall_given_a_coaxial_cylinder_of_another_radius_is_built_on_its_own_parameters() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives as ap;
        for radius in [3.0, 1.5] {
            let mut k = Kernel::default();
            let plate = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 2.0).unwrap();
            let hole = ap::create_cylinder(&mut k, Point3::new(5.0, 5.0, -1.0), 2.0, 4.0).unwrap();
            let mut b = boolean_difference(&mut k, plate, hole).unwrap();
            b.refresh_cached_topology();
            let s = Surface::from(
                ap::create_cylinder_surface(&k, Point3::new(5.0, 5.0, -1.0), radius, 4.0).unwrap(),
            );
            let volume = 200.0 - 2.0 * crate::math::PI * radius * radius;
            a_full_turn_given_a_coaxial_cone_is_built(k, b, s, volume, (1.0, radius));
        }
    }

    /// A cylinder's side given a coaxial cone (another semi-angle: no offset of its
    /// cylinder) keeps the refusal: its copied seam lines are not the cone's own, and no
    /// surface with its parameters is the cone.
    #[test]
    fn a_cylinder_given_a_coaxial_cone_is_refused_as_a_seam_opened() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let s = Surface::from(
            ap::create_cone_surface(&k, Point3::new(0.0, 0.0, -1.0), 2.0, 1.0, 4.0).unwrap(),
        );
        let own = face_ops::surface(&b, face).unwrap().unwrap().clone();
        let domain = b.face(face).unwrap().uv_domain;
        assert!(
            coaxial_cone_on_own_parameters(&k, &own, &s, &domain, b.tolerance())
                .unwrap()
                .is_none()
        );
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[face], vec![s]);
        assert!(
            matches!(why, Some(OffsetFailure::SeamOpened { face: f }) if f == face),
            "{why:?}"
        );
    }

    /// #27457: a seam's lines may lie off the new surface's seam by what the seam edge's
    /// tolerance t leaves. A cylinder's side of radius 1 given a coaxial one of radius 1 + d
    /// keeps its line at u = 2 pi, 2 pi d short of the new seam's parameter 2 pi (1 + d). The
    /// circle is four degree-2 rational quarters, the middle weight cos 45, whose speed at a
    /// quarter's end is 2 cos 45 |P1 - P0| / (pi / 2) = 2 sqrt 2 / pi, so the line lifts
    /// 4 sqrt 2 d off the seam to first order in d: kept just below t, refused just above it.
    #[test]
    fn a_seam_line_off_the_new_seam_is_kept_to_the_seam_edges_tolerance() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let t = crate::topology::face::p4::edges(&b, face, None, false, None)
            .unwrap()
            .into_iter()
            .map(|e| crate::topology::edge::tolerance(&b, e).unwrap())
            .fold(0.0, f64::max);
        assert!(t > 0.0 && t < 1e-3, "{t}");
        for (share, kept) in [(0.5, true), (0.99, true), (1.01, false), (100.0, false)] {
            let radius = 1.0 + share * t / (4.0 * std::f64::consts::SQRT_2);
            let s = Surface::from(
                ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), radius, 4.0).unwrap(),
            );
            assert!(!keeps_seams(&k, &mut b, face, &s).unwrap(), "{share}");
            assert_eq!(
                seams_kept(&k, &mut b, face, &s, true).unwrap(),
                kept,
                "{share}"
            );
        }
    }

    /// Second review, finding 6: a cylinder's side given a cylinder of its radius off its own
    /// axis (1e-12: any offset will do, as `is_own_surface` compares exactly; so not its
    /// own surface) with u and v swapped is closed in one direction, as the side is, but
    /// round its v: the side's seam lines (u = 0 and u = 2π) lift to two circles 2π apart
    /// along the axis, so the seam has no edge there (it was refused as a seam opened).
    /// Unswapped, it keeps the seam. Swapped, it is the side's own cylinder to rounding, so
    /// (#13721) the side takes its own cylinder offset onto it by nothing, whose parameters
    /// are its own: the body is built as it was, `2π`. Its own cylinder swapped is its own
    /// surface (`SwapUV` keeps the definition, WR-701, and the parametrisation is not
    /// compared): the face keeps its own copy.
    #[test]
    fn a_cylinder_given_its_cylinder_swapped_keeps_its_own_parameters() {
        use crate::primitive::api_primitives as ap;
        {
            let mut k = Kernel::default();
            let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
            let face = curved_face(&b);
            let mut s = Surface::from(
                ap::create_cylinder_surface(&k, Point3::new(1e-12, 0.0, -1.0), 1.0, 4.0).unwrap(),
            );
            assert!(keeps_seams(&k, &mut b, face, &s).unwrap());
            s.swap_uv(&k).unwrap();
            a_full_turn_given_a_coaxial_cone_is_built(k, b, s, 2.0 * crate::math::PI, (1.0, 1.0));
        }
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let mut own = Surface::from(
            ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), 1.0, 4.0).unwrap(),
        );
        own.swap_uv(&k).unwrap();
        assert!(is_own_surface(
            face_ops::surface(&b, face).unwrap().unwrap(),
            &own
        ));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[face], vec![own]);
        assert!(why.is_none(), "{why:?}");
    }

    /// The largest tolerance of `face`'s edges.
    fn largest_edge_tolerance(b: &Brep, face: FaceId) -> f64 {
        crate::topology::face::p4::edges(b, face, None, false, None)
            .unwrap()
            .into_iter()
            .map(|e| crate::topology::edge::tolerance(b, e).unwrap())
            .fold(0.0, f64::max)
    }

    /// A closed square tube net, degree 1 both ways, over `domain` with 4 spans round
    /// (u) and 64 along (v): its first and last columns are one, except the last column's
    /// point at the v knot 4/64, moved by `moved` along x, and the last column's weights,
    /// `last_weight` (a rational net when not 1, its points the same).
    fn tube(domain: &Extent2d, moved: f64, last_weight: f64) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        let (u0, u1, v0, v1) = (domain.min.x, domain.max.x, domain.min.y, domain.max.y);
        let corners = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)];
        let rational = last_weight != 1.0;
        let net: Vec<Vec<CPoint>> = corners
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| {
                (0..=64_u32)
                    .map(|j| {
                        let z = 2.0 * f64::from(j) / 64.0;
                        let last = i == 4;
                        let x = if last && j == 4 { x + moved } else { x };
                        match (rational, last) {
                            (false, _) => CPoint::new(x, y, z, NOW),
                            (true, false) => CPoint::new(x, y, z, 1.0),
                            (true, true) => CPoint::new(
                                x * last_weight,
                                y * last_weight,
                                z * last_weight,
                                last_weight,
                            ),
                        }
                    })
                    .collect()
            })
            .collect();
        let du = (u1 - u0) / 4.0;
        let u = vec![u0, u0, u0 + du, u0 + 2.0 * du, u0 + 3.0 * du, u1, u1];
        let mut v = vec![v0];
        v.extend((0..64_u32).map(|j| v0 + (v1 - v0) * f64::from(j) / 64.0));
        v.push(v1);
        v.push(v1);
        let n = crate::nurbs::srf_basic::Surface::new(net, 1, 1, u, v).unwrap();
        Surface::from(BSplineSurface::from_nurb(n, false))
    }

    /// A saved seam can have independently rounded trim ends. Exercise the same
    /// face/edge-use gate as a replacement, with both trim orientations kept.
    #[test]
    fn a_reopened_linear_seam_keeps_its_physical_coverage() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::edgeuse::{get_or_create_uv_trim_curve, p1 as eu};
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let domain = face_ops::surface(&b, face)
            .unwrap()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let support = tube(&domain, 0.0, 1.0);
        let mut owners = BTreeMap::new();
        for edge in face4::edges(&b, face, None, false, None).unwrap() {
            let uses: Vec<_> = crate::topology::edge::edgeuses(&b, edge, None, None)
                .unwrap()
                .into_iter()
                .filter(|&u| eu::face(&b, u).unwrap() == Some(face))
                .collect();
            if uses.len() <= 2 {
                continue;
            }
            for u in uses {
                get_or_create_uv_trim_curve(&k, &mut b, u, false, false, true).unwrap();
                let (curve, owner) = eu::uv_trim_curve(&b, u).unwrap();
                let line = uv_line(&k, curve.unwrap()).unwrap().unwrap();
                let side = seam_end(&line, true, domain.min.x, domain.max.x).unwrap();
                owners.insert(owner.unwrap(), (side, line.ends[0].y <= line.ends[1].y));
            }
        }
        assert_eq!(owners.len(), 2);
        for (missing, expected) in [(0.0, true), (2e-15, true), (0.25, false)] {
            for (&u, &(side, forward)) in &owners {
                let (x, stop) = match side {
                    SeamEnd::Low => (domain.min.x, domain.max.y),
                    SeamEnd::High => (domain.max.x, domain.max.y - missing),
                };
                let (a, b_end) = if forward {
                    (domain.min.y, stop)
                } else {
                    (stop, domain.min.y)
                };
                let points = vec![CPoint::new(x, a, 0.0, NOW), CPoint::new(x, b_end, 0.0, NOW)];
                let curve = Nurb::new(points, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
                let uv = Curve::from(BSplineCurve::from_nurb(curve, 2, true));
                eu::set_uv_trim_curve(
                    &mut b,
                    u,
                    eu::UvTrimCurveArg::New(Box::new(uv)),
                    0.0,
                    true,
                    None,
                )
                .unwrap();
            }
            assert_eq!(
                keeps_seams(&k, &mut b, face, &support).unwrap(),
                expected,
                "missing {missing}"
            );
        }
    }

    /// A closed two-unit tube has unit speed along its seam on the chosen v domain.
    /// Two separately stored linear trims need not end at the same parameter: check the
    /// part missing from the shorter trim as well as the gap between the two boundaries.
    #[test]
    fn unequal_linear_seam_trims_spend_the_edge_tolerance_on_missing_coverage() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as Nurb;
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 2.0);
        let tolerance = 0.00008;
        let trim = |u, a, b| {
            let points = vec![CPoint::new(u, a, 0.0, NOW), CPoint::new(u, b, 0.0, NOW)];
            let curve = Nurb::new(points, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            uv_line(&k, &Curve::from(BSplineCurve::from_nurb(curve, 2, true)))
                .unwrap()
                .unwrap()
        };
        let within = |start, stop, opening| {
            let trims = [trim(0.0, 0.0, 2.0), trim(1.0, stop, start)];
            unequal_seam_extents_within(
                &k,
                &tube(&domain, opening, 1.0),
                true,
                &domain,
                &trims,
                tolerance,
            )
            .unwrap()
        };
        assert!(within(5.55e-16, 2.0 - 1.11e-15, 0.0));
        assert!(within(0.75 * tolerance, 2.0, 0.0));
        // At equality the outward bound has no rounding allowance.
        assert!(!within(tolerance, 2.0, 0.0));
        assert!(!within(1.25 * tolerance, 2.0, 0.0));
        assert!(!within(0.0, 2.0 - 1.25 * tolerance, 0.0));
        assert!(!within(0.5 * tolerance, 2.0, 0.75 * tolerance));
        assert!(!within(-1e-15, 2.0, 0.0));
    }

    /// A cylinder side given a closed tube net over its own domain keeps its seam: the
    /// lines are the net's domain ends, and its first and last columns are one, so the
    /// certified gap is 0. One last-column point moved by 10 times the edge's tolerance, at
    /// the v knot 4/64, opens the seam only between the knots 3/64 and 5/64 (where the
    /// side's seam spans the domain, between the points t = i/8 the seam was once lifted at,
    /// which saw no gap): the column bound refuses it.
    #[test]
    fn a_seam_opening_between_the_old_samples_is_refused() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let domain = face_ops::surface(&b, face)
            .unwrap()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let tolerance = largest_edge_tolerance(&b, face);
        assert!(keeps_seams(&k, &mut b, face, &tube(&domain, 0.0, 1.0)).unwrap());
        let opened = tube(&domain, 10.0 * tolerance, 1.0);
        assert!(!keeps_seams(&k, &mut b, face, &opened).unwrap());
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[face], vec![opened]);
        assert!(
            matches!(why, Some(OffsetFailure::SeamOpened { face: f }) if f == face),
            "{why:?}"
        );
    }

    /// A closed net whose last column carries other weights than its first (the same
    /// points) has no column certificate (the two boundary isos do not share one rational
    /// basis), so the seam is refused rather than decided by samples.
    #[test]
    fn a_closed_net_whose_end_columns_differ_in_weight_is_refused() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let domain = face_ops::surface(&b, face)
            .unwrap()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        assert!(!keeps_seams(&k, &mut b, face, &tube(&domain, 0.0, 2.0)).unwrap());
    }

    /// A cylinder's side given an offset of a coaxial cylinder of its own radius (its
    /// lines on the offset's domain ends): an offset surface has no seam certificate, so
    /// it is refused as a seam opened before anything changes.
    #[test]
    fn a_cylinder_given_an_offset_surface_is_refused_as_a_seam_opened() {
        use crate::primitive::api_primitives as ap;
        use crate::surface::offset_surface::OffsetSurface;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let base = Surface::from(
            ap::create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), 1.0, 4.0).unwrap(),
        );
        let s = Surface::from(OffsetSurface::new(&k, 0.25, base, true, 0).unwrap());
        assert!(!keeps_seams(&k, &mut b, face, &s).unwrap());
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[face], vec![s]);
        assert!(
            matches!(why, Some(OffsetFailure::SeamOpened { face: f }) if f == face),
            "{why:?}"
        );
    }

    /// An `OffsetSurface` of a smooth closed B-spline net keeps its seam when both its base
    /// position gap and normal gap across the seam are certified within tolerance, while an
    /// `OffsetSurface` of a closed tube with a 90° crease at its seam opens its seam and is
    /// refused as `SeamOpened`.
    #[test]
    fn offset_surface_of_smooth_bspline_keeps_seam_while_creased_tube_is_refused() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::primitive::api_primitives as ap;
        use crate::surface::offset_surface::OffsetSurface;
        let mut k = Kernel::default();
        let mut b = ap::create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let face = curved_face(&b);
        let domain = face_ops::surface(&b, face)
            .unwrap()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        // Smooth closed B-spline over the cylinder's own natural domain (from the cylinder's NURB).
        let base_nurb = crate::blend::fillet_section::station::as_b_spline(
            &k,
            face_ops::surface(&b, face).unwrap().unwrap(),
        )
        .unwrap()
        .unwrap()
        .gw_nurb()
        .unwrap()
        .clone();
        let smooth_bspline = Surface::from(BSplineSurface::from_nurb(base_nurb, false));
        let smooth_off =
            Surface::from(OffsetSurface::new(&k, 0.25, smooth_bspline, true, 0).unwrap());
        assert!(keeps_seams(&k, &mut b, face, &smooth_off).unwrap());

        // Creased square tube over the same domain: its offset opens a gap across the 90° seam.
        let creased_off =
            Surface::from(OffsetSurface::new(&k, 0.25, tube(&domain, 0.0, 1.0), true, 0).unwrap());
        assert!(!keeps_seams(&k, &mut b, face, &creased_off).unwrap());
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[face], vec![creased_off]);
        assert!(
            matches!(why, Some(OffsetFailure::SeamOpened { face: f }) if f == face),
            "{why:?}"
        );
    }

    /// A 10 mm cube's vertical edge rounded r 2, the round given the narrower coaxial
    /// cylinder r 1.8. The sides x = 10 and y = 10 pass it 0.2 off, so their tangent edges
    /// are apart, and the construction cannot establish the gap's straight bridge on the
    /// round within tolerance. It names the original round and refuses without changing
    /// the input. (A wider cylinder is met on the corner's side:
    /// `tangent_edges_a_round_given_a_wider_coaxial_cylinder_meets_its_sides_on_the_corner_side`.)
    #[test]
    fn a_round_given_a_narrower_coaxial_cylinder_is_refused_at_its_loop_gap() {
        use crate::primitive::api_primitives as ap;
        let mut k = Kernel::default();
        let (mut b, round) = box_rounded_r2(&mut k);
        let s = Surface::from(
            ap::create_cylinder_surface(&k, Point3::new(8.0, 8.0, -1.0), 1.8, 12.0).unwrap(),
        );
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[round], vec![s]);
        assert_eq!(
            why,
            Some(OffsetFailure::LoopGapUncertified { face: Some(round) })
        );
    }

    /// The former flag-off refusal is no longer a default behaviour. With the same
    /// two replacement planes selected in reverse order, the unconditional split
    /// must still build the analytically checked five-plane solid, not just succeed.
    #[test]
    fn a_pyramid_side_split_is_independent_of_replacement_selection_order() {
        assert_pyramid_split_on_its_five_planes([1, 2]);
    }

    /// A 20 mm cube of bilinear B-spline faces whose bottom (z = 0) carries a defect of its
    /// own: its u knot 0.5 twice, over the degree, the middle control points doubled so the
    /// face is whole, and placed off the middle so that the patch is not a plane
    /// parametrised by length. Its two edges along x, its iso lines, keep the knot: they
    /// fail `SmBSplineCurve` test 2 (an internal knot of multiplicity above the degree).
    fn cube_with_a_defective_bottom(k: &mut Kernel) -> Brep {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as Net;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        let c = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, NOW);
        let bilinear = |a: Point3, b: Point3, d: Point3| {
            // corners a, a + (b - a), a + (d - a), rows along b - a
            let e = b + (d - a);
            let net = vec![
                vec![c(a.x, a.y, a.z), c(d.x, d.y, d.z)],
                vec![c(b.x, b.y, b.z), c(e.x, e.y, e.z)],
            ];
            let knots = vec![0.0, 0.0, 1.0, 1.0];
            let n = Net::new(net, 1, 1, knots.clone(), knots).unwrap();
            Surface::from(BSplineSurface::from_gw_nurb(&n))
        };
        let p = Point3::new;
        let s = 20.0;
        let bottom = {
            let row = |x: f64| vec![c(x, 0.0, 0.0), c(x, s, 0.0)];
            let net = vec![row(0.0), row(5.0), row(5.0), row(s)];
            let n = Net::new(
                net,
                1,
                1,
                vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            Surface::from(BSplineSurface::from_gw_nurb(&n))
        };
        let surfaces = vec![
            bottom,
            bilinear(p(0.0, 0.0, s), p(s, 0.0, s), p(0.0, s, s)),
            bilinear(p(0.0, 0.0, 0.0), p(s, 0.0, 0.0), p(0.0, 0.0, s)),
            bilinear(p(0.0, s, 0.0), p(s, s, 0.0), p(0.0, s, s)),
            bilinear(p(0.0, 0.0, 0.0), p(0.0, s, 0.0), p(0.0, 0.0, s)),
            bilinear(p(s, 0.0, 0.0), p(s, s, 0.0), p(s, 0.0, s)),
        ];
        let mut b = crate::topology::brep::p3::new_brep(
            k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = crate::topology::topology_traverser::Marks::default();
            let this_face = |f: FaceId| crate::topology::loopuse::notify_ref(EntityRef::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            for s in surfaces {
                create_face_from_surface(k, &mut b, Some(s), &domain, &mut fenv).unwrap();
            }
        }
        p5::stitch_and_orient(k, &mut b, &p5::StitchAndOrientOptions::default()).unwrap();
        b.refresh_cached_topology();
        b
    }

    /// The failure classes of `b`'s check ([`validation::soundness`], on a copy).
    fn failure_classes(k: &mut Kernel, b: &Brep) -> BTreeMap<FailureClass, usize> {
        let mut copy = b.clone_standing_for_self().unwrap();
        validation::soundness(k, &mut copy)
            .unwrap()
            .check
            .failure_classes()
    }

    /// The gate holds the operation to what it adds: a cube whose bottom fails its check
    /// on its own, its top raised by 5, is returned (the bottom untouched, its failure
    /// the input's), a manifold solid of the raised volume whose check has no failure
    /// class beyond the input's.
    #[test]
    fn a_failure_the_input_has_on_an_untouched_face_is_not_the_operations() {
        let mut k = Kernel::default();
        let mut b = cube_with_a_defective_bottom(&mut k);
        let had = failure_classes(&mut k, &b);
        assert_eq!(
            had.get(&FailureClass::Report {
                reporting_type: crate::geom::assert_array::labels::B_SPLINE_CURVE_TYPE,
                list_index: 0,
                test_index: 2,
                owner_type: crate::geom::assert_array::labels::B_SPLINE_CURVE_TYPE,
            }),
            Some(&2),
            "{had:?}"
        );
        let (v0, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold && (v0 - 8000.0).abs() <= 1e-9 * 8000.0, "{v0}");
        let top = box_top(&k, &b);
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 25.0), Vec3::Z));
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &[top], vec![raised], notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        assert!(manifold && (v - 10000.0).abs() <= 1e-9 * 10000.0, "{v}");
        let has = failure_classes(&mut k, &b);
        assert!(
            has.iter().all(|(c, n)| had.get(c).is_some_and(|m| n <= m)),
            "{has:?} vs {had:?}"
        );
    }

    /// The same cube, its top given a roof with a ridge: a degree-1 B-spline patch whose
    /// interior knot is a crease. The roof is a bare net beside the sides, and the reach is
    /// bounded where it meets them (across the crease too: the net is continuous there), so
    /// a body is built; it fails more of the check than the cube did (the sides along the
    /// ridge meet the roof in a kinked line), so the gate refuses it as `Unsound`, and the
    /// cube is as it came in, with the input's own failures.
    #[test]
    fn a_creased_roof_on_a_defective_input_is_refused_as_unsound() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as Net;
        let mut k = Kernel::default();
        let mut b = cube_with_a_defective_bottom(&mut k);
        let had = failure_classes(&mut k, &b);
        assert!(!had.is_empty());
        let top = box_top(&k, &b);
        let row = |x: f64, z: f64| vec![CPoint::new(x, 0.0, z, NOW), CPoint::new(x, 20.0, z, NOW)];
        let net = vec![row(0.0, 25.0), row(10.0, 27.0), row(20.0, 25.0)];
        let roof = Net::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let roof = Surface::from(BSplineSurface::from_gw_nurb(&roof));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[top], vec![roof]);
        assert!(
            matches!(
                why,
                Some(OffsetFailure::Unsound {
                    what: crate::error::offset::Unsoundness::Check { .. }
                })
            ),
            "{why:?}"
        );
        assert_eq!(failure_classes(&mut k, &b), had);
    }

    /// [`BrepCheck::failures_beyond`](validation::BrepCheck::failures_beyond) counts per
    /// class: a class the input has as many lines of is not listed, one more line of it
    /// is, and a class the input lacks is.
    #[test]
    fn failures_beyond_counts_lines_per_class() {
        use crate::geom::assert_array::labels::SURFACE_TYPE;
        use crate::geom::assert_array::{AssertArray, AssertReport, ObjectKey, ReportSpec};
        // (each report about its own surface: the array keeps one of equal reports)
        let report = |test_index: u64, owner: u64| {
            AssertReport::new(ReportSpec {
                test_index,
                test_class: SURFACE_TYPE,
                owner: Some(ObjectKey(owner)),
                owner_type: SURFACE_TYPE,
                ..ReportSpec::default()
            })
            .unwrap()
        };
        let check = |tests: &[u64]| {
            let mut reports = AssertArray::new();
            for (owner, &t) in (0..).zip(tests) {
                assert!(reports.add_unique_delete_duplicate(report(t, owner)));
            }
            validation::BrepCheck {
                pointers: validation::PointerCheck::Passed,
                pointer_reports: AssertArray::new(),
                assert_valid: Some(tests.is_empty()),
                reports,
            }
        };
        let input = check(&[4, 4, 6]);
        assert!(check(&[4, 6]).failures_beyond(&input).is_empty());
        assert!(check(&[4, 4, 6]).failures_beyond(&input).is_empty());
        let more = check(&[4, 4, 4, 6]).failures_beyond(&input);
        assert_eq!(more.len(), 1);
        assert_eq!(more.first().map(|&(_, n)| n), Some(1));
        let other = check(&[5]).failures_beyond(&input);
        assert!(matches!(
            other.as_slice(),
            [(FailureClass::Report { test_index: 5, .. }, 1)]
        ));
    }

    /// A 20 mm cube with its vertical edge at x = y = 20 rounded r 5.
    fn cube_rounded_r5(k: &mut Kernel) -> Brep {
        use crate::blend::fillet_executive::api::fillet_edges;
        use crate::topology::{edge, vertex};
        let mut b = create_box(k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let e = b
            .edges()
            .ids()
            .find(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                [s, t].into_iter().flatten().all(|v| {
                    let p = vertex::point(&b, v).unwrap();
                    p.x == 20.0 && p.y == 20.0
                })
            })
            .unwrap();
        fillet_edges(k, &mut b, &[e], 5.0, 1, 1, 1.0).unwrap();
        b
    }

    /// The face of `b` on the plane x = `x`.
    fn face_on_x(k: &Kernel, b: &Brep, x: f64) -> FaceId {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = face_ops::surface(b, f).unwrap().unwrap();
                matches!(s.kind(), SurfaceKind::Plane(_)) && {
                    let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
                    let p = s.evaluate_point(k, uv).unwrap();
                    let n = s.evaluate_normal(k, uv, Side::Left, Side::Left).unwrap();
                    (p.x - x).abs() < 1e-9 && n.x.abs() > 0.99
                }
            })
            .unwrap()
    }

    /// `∫ √(R² − u²) du` from 0 to `u`.
    fn quarter_disc_area(radius: f64, u: f64) -> f64 {
        0.5 * (u * (radius * radius - u * u).sqrt() + radius * radius * det::asin(u / radius))
    }

    /// The fix sets the tangent-edge cases run with: none (the kernel's default) and every
    /// one (as an application turns them on).
    fn tangent_edge_fixes() -> [UpstreamFixes; 2] {
        [UpstreamFixes::default(), UpstreamFixes::all()]
    }

    /// The cube's round r 5 given the coaxial cylinder r 5.1 (moved out 0.1), the operation
    /// run with `fixes`.
    fn round_moved_out(k: &mut Kernel, fixes: UpstreamFixes) -> (Brep, Option<OffsetFailure>) {
        use crate::primitive::api_primitives as ap;
        let mut b = cube_rounded_r5(k);
        k.fixes = fixes;
        let round = curved_face(&b);
        let wider = Surface::from(
            ap::create_cylinder_surface(k, Point3::new(15.0, 15.0, -1.0), 5.1, 22.0).unwrap(),
        );
        let why = refused_unchanged_or_returned(k, &mut b, &[round], vec![wider]);
        (b, why)
    }

    /// The cube's side x = 20, tangent to the round, moved into the body by 0.1, the
    /// operation run with `fixes`.
    fn side_moved_into_its_round(
        k: &mut Kernel,
        fixes: UpstreamFixes,
    ) -> (Brep, Option<OffsetFailure>) {
        let mut b = cube_rounded_r5(k);
        k.fixes = fixes;
        let side = face_on_x(k, &b, 20.0);
        let moved = Surface::from(Plane::from_normal(Vec3::new(19.9, 0.0, 0.0), Vec3::X));
        let why = refused_unchanged_or_returned(k, &mut b, &[side], vec![moved]);
        (b, why)
    }

    /// Each of `wants` is a vertex of `b`, within the input's tolerance 1e-5 (the mated
    /// edges are intersections of the extended surfaces, within the B-rep's tolerance; a
    /// vertex's own tolerance grows with the fixes on, so it would let a stray vertex pass).
    fn assert_vertices_at(b: &Brep, wants: &[Point3]) {
        use crate::topology::vertex;
        let points: Vec<Point3> = b
            .vertices()
            .ids()
            .map(|v| vertex::point(b, v).unwrap())
            .collect();
        for want in wants {
            assert!(
                points.iter().any(|p| p.distance(*want) <= 1e-5),
                "no vertex at {want:?} in {points:?}"
            );
        }
    }

    /// The round moved out. The side planes, tangent to the round, cut the r 5.1 cylinder
    /// `w = √(5.1² − 5²) ≈ 1.005` either side of their old tangent lines; the tangent edges
    /// are met on the round's side, at (20, 15 + w) and (15 + w, 20), and the arcs end
    /// there. The body is the cube with its corner cut by the r 5.1 circle, `20 (375 + A)`,
    /// `A` the part of the corner square [15, 20]² inside the circle.
    #[test]
    fn tangent_edges_a_round_moved_out_has_its_closed_form_volume() {
        for (set, fixes) in tangent_edge_fixes().into_iter().enumerate() {
            let mut k = Kernel::default();
            let (mut b, why) = round_moved_out(&mut k, fixes);
            assert_eq!(why, None, "fix set {set}");
            let r = 5.1_f64;
            let w = (r * r - 25.0).sqrt();
            let p = Point3::new;
            let ends = [0.0, 20.0].map(|z| [p(20.0, 15.0 + w, z), p(15.0 + w, 20.0, z)]);
            assert_vertices_at(&b, ends.as_flattened());
            let inside = 5.0 * w + quarter_disc_area(r, 5.0) - quarter_disc_area(r, w);
            let want = 20.0 * (375.0 + inside);
            let (v, manifold) = volume_and_manifold(&k, &mut b);
            assert!(
                manifold && (v - want).abs() <= 1e-6 * want,
                "fix set {set}: {v} vs {want}"
            );
        }
    }

    /// The side moved into its round: the plane x = 19.9 cuts the round r 5 at
    /// `y = 15 ± √0.99`; the tangent edge is met on the round's own face, at
    /// (19.9, 15 + √0.99), and the round's arcs end there. The body:
    /// `20 (19.9 · 20 − 4.9 · 5 + ∫₀^4.9 √(25 − u²) du)`.
    #[test]
    fn tangent_edges_a_side_moved_into_its_round_has_its_closed_form_volume() {
        for (set, fixes) in tangent_edge_fixes().into_iter().enumerate() {
            let mut k = Kernel::default();
            let (mut b, why) = side_moved_into_its_round(&mut k, fixes);
            assert_eq!(why, None, "fix set {set}");
            let y = 15.0 + 0.99_f64.sqrt();
            assert_vertices_at(&b, &[0.0, 20.0].map(|z| Point3::new(19.9, y, z)));
            let want = 20.0 * (19.9 * 20.0 - 4.9 * 5.0 + quarter_disc_area(5.0, 4.9));
            let (v, manifold) = volume_and_manifold(&k, &mut b);
            assert!(
                manifold && (v - want).abs() <= 1e-6 * want,
                "fix set {set}: {v} vs {want}"
            );
        }
    }

    /// solidcraft#13721 (partial round, also #13718): both R = 2.3 and R = 2.05 go
    /// through `local_operation` via `refused_unchanged_or_returned`, with the default
    /// and all fix sets. This is the seam-free counterpart of the full-turn regression.
    /// The 10 mm cube's round r 2 about (8, 8) given a wider coaxial cylinder `R`. The sides
    /// x = 10 and y = 10 cut it at 8 ± w, w = √(R² − 4); only 8 + w is on the corner's side
    /// (the corner square [8, 10]²). The tangent edges are met there, at (10, 8 + w) and
    /// (8 + w, 10), and the arcs that end the new round at the top and bottom end at those
    /// vertices: ten vertices in all. The body is the cube with its corner cut by the
    /// circle R: `10 (96 + A)`, `A` the part of the corner square inside the circle. The
    /// new round faces out as the old one did, its outer loop running the surface's way:
    /// the cylinder's domain middle is across the axis, where its normal opposes the old
    /// round's (with every fix on, the face's UV trims are checked and its volume read on
    /// them, so a round turned inside out is refused).
    #[test]
    fn tangent_edges_a_round_given_a_wider_coaxial_cylinder_meets_its_sides_on_the_corner_side() {
        use crate::primitive::api_primitives as ap;
        for (radius, fixes) in [2.3_f64, 2.05]
            .into_iter()
            .flat_map(|r| tangent_edge_fixes().map(|f| (r, f)))
        {
            let mut k = Kernel::default();
            let (mut b, round) = box_rounded_r2(&mut k);
            k.fixes = fixes;
            let s = Surface::from(
                ap::create_cylinder_surface(&k, Point3::new(8.0, 8.0, -1.0), radius, 12.0).unwrap(),
            );
            let why = refused_unchanged_or_returned(&mut k, &mut b, &[round], vec![s]);
            assert_eq!(why, None, "{radius}");
            let w = (radius * radius - 4.0).sqrt();
            let p = Point3::new;
            let ends = [0.0, 10.0].map(|z| [p(10.0, 8.0 + w, z), p(8.0 + w, 10.0, z)]);
            assert_vertices_at(&b, ends.as_flattened());
            assert_eq!(b.vertices().ids().count(), 10, "{radius}");
            let inside = 2.0 * w + quarter_disc_area(radius, 2.0) - quarter_disc_area(radius, w);
            let want = 10.0 * (96.0 + inside);
            let (v, manifold) = volume_and_manifold(&k, &mut b);
            assert!(
                manifold && (v - want).abs() <= 1e-6 * want,
                "{radius}: {v} vs {want}"
            );
            let round = curved_face(&b);
            let outer = face_ops::loops(&b, round, false, None).unwrap()[0];
            let along = crate::topology::face::p3::compute_loop_orientation(
                &k, &mut b, round, outer, None, false,
            );
            let same = crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Same;
            assert_eq!(along.unwrap(), same, "{radius}");
        }
    }

    /// The same side moved out by 0.1: the plane x = 20.1 passes the round, which bends
    /// away from it, so no extension makes them meet: their edge is apart
    /// (`LocalReach::apart`, adding nothing to the reach). The side and the round stay
    /// parallel along their edge, 0.1 apart, so the step walls (the WR-530 addendum) build
    /// the 0.1 wall between them: a sound solid that adds the side's 15 x 20 planar part
    /// times 0.1 to the rounded cube, 8000 - 20 (25 - 25 pi / 4) + 30. (Before the step
    /// walls were always on, the straight bridge across the offset loop's gap was not
    /// established and the operation was refused.)
    #[test]
    fn a_side_moved_off_its_round_gets_a_step_wall() {
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        let mut k = Kernel::default();
        let mut b = cube_rounded_r5(&mut k);
        let side = face_on_x(&k, &b, 20.0);
        let moved = Surface::from(Plane::from_normal(Vec3::new(20.1, 0.0, 0.0), Vec3::X));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[side], vec![moved]);
        assert_eq!(why, None);
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        let want = 8000.0 - 20.0 * (25.0 - 25.0 * crate::math::PI / 4.0) + 0.1 * 15.0 * 20.0;
        assert!(manifold && (v - want).abs() <= 1e-9 * want, "{v} vs {want}");
        // and the body built is clean at check level 2
        b.use_arena_naming().unwrap();
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "{lines:?}");
    }

    /// A 60 x 40 x 20 block whose top is imprinted along x = 30, and its top piece x < 30.
    fn split_block_piece(k: &mut Kernel) -> (Brep, FaceId) {
        use crate::boolean::api_brep::boolean_with_options;
        use crate::boolean::merge::MergeOptions;
        use crate::geom::a_object::BooleanOperation;
        let block = create_box(k, Point3::ZERO, 60.0, 40.0, 20.0).unwrap();
        let cutter = create_box(k, Point3::new(30.0, -1.0, 10.0), 60.0, 42.0, 20.0).unwrap();
        let mut b = boolean_with_options(
            k,
            block,
            cutter,
            BooleanOperation::Imprint,
            MergeOptions::default(),
        )
        .unwrap()
        .result;
        b.refresh_cached_topology();
        let piece = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let face = b.face(f).unwrap();
                let s = face.surface.as_ref().unwrap();
                let p = s
                    .evaluate_point(k, face.uv_domain.evaluate(0.5, 0.5))
                    .unwrap();
                matches!(s.kind(), SurfaceKind::Plane(_)) && (p.z - 20.0).abs() < 1e-9 && p.x < 30.0
            })
            .unwrap();
        (b, piece)
    }

    /// A tangent pair of equal curvature: the split block's piece x < 30 raised 1. The two
    /// pieces' planes stay parallel and 1 apart: they meet nowhere, so their edge is apart
    /// (`LocalReach::apart`, adding nothing to the reach). The piece is given a plane
    /// parametrised otherwise than its own (the local operation lifts its edges by their
    /// UV), so the step walls, which build the wall from the piece's own plane offset
    /// (`wr_530_local_operation_step_walls`), do not close the body: it is refused as not
    /// sound.
    #[test]
    fn a_coplanar_neighbour_raised_off_its_twin_is_refused_as_not_sound() {
        let mut k = Kernel::default();
        let (mut b, piece) = split_block_piece(&mut k);
        let raised = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, 21.0), Vec3::Z));
        let why = refused_unchanged_or_returned(&mut k, &mut b, &[piece], vec![raised]);
        assert!(
            matches!(why, Some(OffsetFailure::Unsound { .. })),
            "{why:?}"
        );
    }

    /// #30176: a 40 × 40 × 25 block's four sides given the planes leaning in 0.8 per unit of
    /// height about its bottom edges meet in one point, (20, 20, 25), the top's middle: every
    /// edge of the top is cut by both its neighbours only there. The top closes to nothing
    /// and the block is a pyramid, 40² × 25 / 3 = 13333.333333333.
    #[test]
    fn a_block_whose_four_sides_lean_in_to_one_point_closes_its_top_to_a_pyramid() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 40.0, 40.0, 25.0).unwrap();
        let n = (1.0_f64 + 0.64).sqrt();
        // (side's mid point, a point on its leaning plane, that plane's outward normal)
        let sides = [
            (
                [0.0, 20.0, 12.5],
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(-1.0 / n, 0.0, 0.8 / n),
            ),
            (
                [40.0, 20.0, 12.5],
                Vec3::new(40.0, 0.0, 0.0),
                Vec3::new(1.0 / n, 0.0, 0.8 / n),
            ),
            (
                [20.0, 0.0, 12.5],
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, -1.0 / n, 0.8 / n),
            ),
            (
                [20.0, 40.0, 12.5],
                Vec3::new(0.0, 40.0, 0.0),
                Vec3::new(0.0, 1.0 / n, 0.8 / n),
            ),
        ];
        let mut faces = Vec::new();
        let mut planes = Vec::new();
        for (mid, origin, normal) in sides {
            let f = bp1::faces(&b, None)
                .unwrap()
                .into_iter()
                .find(|&f| {
                    let s = face_ops::surface(&b, f).unwrap().unwrap();
                    let p = s
                        .evaluate_point(
                            &k,
                            s.natural_uv_domain_with_nurb(&k)
                                .unwrap()
                                .evaluate(0.5, 0.5),
                        )
                        .unwrap();
                    (p.x - mid[0]).abs() < 1e-9
                        && (p.y - mid[1]).abs() < 1e-9
                        && (p.z - mid[2]).abs() < 1e-9
                })
                .unwrap();
            faces.push(f);
            planes.push(Surface::from(Plane::from_normal(origin, normal)));
        }
        with_notifications(&mut b, |b, notes| {
            local_operation(&mut k, b, &faces, planes, notes)
        })
        .unwrap();
        let (v, manifold) = volume_and_manifold(&k, &mut b);
        let want = 40.0 * 40.0 * 25.0 / 3.0;
        assert!(manifold && (v - want).abs() <= 1e-9 * want, "{v}");
        assert_eq!(bp1::faces(&b, None).unwrap().len(), 5);
    }

    /// #22804: moving the flat face of a half-torus outward (across the torus's `v = 0°`
    /// tube seam) and inward builds a clean 2-face manifold solid at the exact Pappus
    /// volume, for both upper (`z ≥ 0`) and lower (`z ≤ 0`) half-tori.
    #[test]
    fn a_half_toruss_flat_face_moves_outward_across_the_tube_seam() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::offset::offset_faces::OffsetFacesExecutive;
        use crate::primitive::api_primitives::create_torus;
        use crate::topology::brep::validation::{check_brep, CheckLevel};

        let (major, minor) = (15.0_f64, 4.0_f64);
        let pi = crate::math::PI;
        let expected_volume = |d: f64| -> f64 {
            let half = pi * pi * major * minor * minor;
            let slice = 2.0
                * pi
                * major
                * (d * (minor * minor - d * d).sqrt() + minor * minor * det::asin(d / minor));
            half + slice
        };

        for (cut_z, distance) in [(-5.0, 2.0), (-5.0, -2.0), (0.0, 2.0)] {
            let mut k = Kernel::default();
            let torus = create_torus(&mut k, Point3::ZERO, major, minor).unwrap();
            let box_cut =
                create_box(&mut k, Point3::new(-20.0, -20.0, cut_z), 40.0, 40.0, 5.0).unwrap();
            let mut b = boolean_difference(&mut k, torus, box_cut).unwrap();
            let flat = bp1::faces(&b, None)
                .unwrap()
                .into_iter()
                .find(|&f| {
                    matches!(
                        b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                        SurfaceKind::Plane(_)
                    )
                })
                .unwrap();

            OffsetFacesExecutive::new()
                .offset_faces(&mut k, &mut b, &[flat], distance)
                .unwrap_or_else(|e| panic!("cut_z={cut_z}, distance={distance}: {e:?}"));

            assert_eq!(bp1::faces(&b, None).unwrap().len(), 2);
            let (v, manifold) = volume_and_manifold(&k, &mut b);
            let want = expected_volume(distance);
            assert!(
                manifold && (v - want).abs() < 1e-3,
                "cut_z={cut_z}, distance={distance}: manifold={manifold}, {v} vs {want}"
            );
            b.use_arena_naming().unwrap();
            let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
                .unwrap()
                .lines();
            assert!(
                lines.is_empty(),
                "cut_z={cut_z}, distance={distance}: {lines:?}"
            );
        }
    }

    /// solidcore#3472: the cone a face is moved onto is taken as its own cone moved along
    /// its axis to the apex only where that moved cone lies on it over the face's whole
    /// domain, on its own nappe. A cone of radii 4 and 2 over a height of 2 (semi-angle 45°)
    /// moved 2.9 toward its axis passes its apex (`2 − 2.9 cos 45° < 0`): its offset is
    /// that moved cone, and is taken. The same offset turned by 1e-4 about the line through
    /// its apex along the face's seam direction is not that cone: a point of the face a
    /// quarter turn from the seam, about 4.2 from the apex along the cone (radius 3, 3
    /// along the axis), lies about 4e-4 off it (more than 100 times the tolerance). At the
    /// seam and half a turn from it the turn moves the cone along itself, so the points
    /// there stay on it to about 1e-8, within the tolerance 1e-6, though the cone between
    /// them does not.
    #[test]
    fn a_cone_turned_off_the_moved_cone_between_the_seam_and_its_opposite_is_not_taken() {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let tolerance = 1e-6;
        let own =
            Cone::create_canonical(&k, &Axis2Placement::IDENTITY, 4.0, 2.0, 2.0, false, false)
                .unwrap();
        let own = Surface::from(own);
        let face_domain = own.natural_uv_domain_with_nurb(&k).unwrap();
        let SurfaceKind::Cone(cone) = own.kind() else {
            panic!("not a cone");
        };
        let offset = cone
            .create_offset_surface(&k, -2.9, tolerance)
            .unwrap()
            .unwrap();
        let apex = offset.apex(&k).unwrap().point;
        let offset = Surface::from(offset);
        assert!(
            !face_domain
                .is_contained_by(&offset.natural_uv_domain_with_nurb(&k).unwrap(), EFF_ZERO),
            "the offset passes its apex inside the face"
        );
        assert!(
            moved_cone_past_its_apex(&k, &own, &offset, &face_domain, tolerance, false)
                .unwrap()
                .is_some(),
            "the offset is the moved cone"
        );
        // the seam's direction from the axis, the line the offset is turned about
        let seam = own
            .evaluate_point(&k, face_domain.evaluate(0.0, 0.5))
            .unwrap();
        let along = Vec3::new(seam.x, seam.y, 0.0).unitize().unwrap();
        let (sin, cos) = (det::sin(1e-4), det::cos(1e-4));
        // a turn by 1e-4 about `along`, through the apex: `x ↦ apex + R (x − apex)`
        let turn = |v: Vec3| {
            along * along.dot(v) + (v - along * along.dot(v)) * cos + along.cross(v) * sin
        };
        let origin = apex - turn(apex - Point3::ZERO);
        let placement = Axis2Placement::new(origin, turn(Vec3::X), turn(Vec3::Y));
        let mut turned = offset.clone();
        turned.transform(&k, &placement, None).unwrap();
        // how far the moved cone is from the turned one (all of it, not its truncated domain)
        let moved = moved_cone_past_its_apex(&k, &own, &offset, &face_domain, tolerance, false)
            .unwrap()
            .unwrap();
        let cone = AnalyticSupport::of(&turned).unwrap().implicit();
        let off = |s: f64| {
            cone.distance(
                moved
                    .evaluate_point(&k, face_domain.evaluate(s, 0.5))
                    .unwrap(),
            )
        };
        for s in [0.0, 0.5, 1.0] {
            assert!(
                off(s) <= tolerance,
                "at the seam or opposite it ({s}): {}",
                off(s)
            );
        }
        let off = off(0.25);
        assert!(off > 100.0 * tolerance, "a quarter turn on: {off}");
        assert!(
            moved_cone_past_its_apex(&k, &own, &turned, &face_domain, tolerance, false)
                .unwrap()
                .is_none(),
            "the turned cone is taken as the moved one, {off} off it a quarter turn on"
        );
    }

    /// #32420 (review): the endpoint test at the apex counts its rounding. The point
    /// `(1e-8, 7e-9, 3e-9) / 0.7071067811865476` lies farther from the origin than the
    /// tolerance by less than its rounding, where the rounded distance equals the tolerance.
    #[test]
    fn a_point_past_the_tolerance_by_less_than_its_rounding_is_not_within_it() {
        let (h, w) = (
            Vec3::new(1e-8, 7e-9, 3e-9),
            core::f64::consts::FRAC_1_SQRT_2,
        );
        let tolerance = 1.777_638_883_463_117_5e-8;
        assert!(
            (h * (1.0 / w)).length() <= tolerance,
            "the rounded distance"
        );
        let within =
            |rounding, tolerance| certified_within(h, w, Point3::ZERO, rounding, tolerance);
        assert!(!within((0.0, 0.0), tolerance));
        assert!(within((0.0, 0.0), tolerance * (1.0 + 1e-12)));
        // the net's own rounding, in the coordinates and in the weight
        assert!(!within((1e-12, 0.0), tolerance * (1.0 + 1e-12)));
        assert!(!within((0.0, 1e-6), tolerance * (1.0 + 1e-12)));
        assert!(!within((0.0, 1.0), 1.0), "a weight that may be negative");
        assert!(!certified_within(
            h,
            f64::NAN,
            Point3::ZERO,
            (0.0, 0.0),
            1.0
        ));
    }

    /// solidcore#3472 (review): the moved cone is taken only where each of the face's
    /// parameters keeps its point, `own`'s point there moved by the shift along the axis. It
    /// is built over the face's own sweep (#31521), so on a cone that sweeps less than a full
    /// turn (a profile revolved by 90°) each does, and it is taken as on a full turn.
    #[test]
    fn a_part_cone_moved_past_its_apex_is_taken_where_its_parameters_keep_their_points() {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let tolerance = 1e-6;
        let mut cone = Cone::new_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            4.0,
            2.0,
            0.0,
            90.0,
            2.0,
            false,
            false,
            false,
        );
        cone.make_nurb(&k).unwrap();
        let axis = cone.rev.position.z_axis();
        let own = Surface::from(cone.clone());
        let face_domain = own.natural_uv_domain_with_nurb(&k).unwrap();
        let offset = cone
            .create_offset_surface(&k, -2.9, tolerance)
            .unwrap()
            .unwrap();
        let shift = (offset.apex(&k).unwrap().point - cone.apex(&k).unwrap().point).dot(axis);
        let offset = Surface::from(offset);
        let moved =
            moved_cone_past_its_apex(&k, &own, &offset, &face_domain, tolerance, false).unwrap();
        let moved = moved.expect("the part cone's moved cone is not taken");
        for (s, t) in [(0.0, 0.5), (0.5, 0.5), (1.0, 0.0), (1.0, 1.0)] {
            let uv = face_domain.evaluate(s, t);
            let at = moved.evaluate_point(&k, uv).unwrap();
            let want = own.evaluate_point(&k, uv).unwrap() + shift * axis;
            assert!(
                at.distance(want) <= tolerance,
                "at {uv:?} the moved cone is {} from the face's point moved by {shift}",
                at.distance(want)
            );
        }
    }

    /// solidcraft#32347: `Meridian::of` accepts coaxial analytic surfaces whose fitted frames
    /// carry coordinate-ULP tilt within `ang_tol` (such as a chamfer cone or small top plane
    /// far from the origin), computes the plane's height where it meets the axis without
    /// amplifying a far plane origin by the axis tilt, and rejects genuinely tilted surfaces.
    #[test]
    fn issue_32347_meridian_accepts_ulp_tilt_and_rejects_genuinely_tilted_surface() {
        use crate::geom::extent2d::Extent2d;
        use crate::math::Vec2;
        use crate::surface::cone::Cone;

        let origin = Point3::new(100_000.0, -200_000.0, 50_026.0);
        let tilt = 7.275_957_614_170_191e-12_f64;
        let tilted_axis = Vec3::new(0.0, -tilt, 1.0).unitize().unwrap();
        let tol = 1e-6;
        let ang_tol = (tol / 36.0_f64).clamp(EFF_ZERO, EFF_ZERO_SQRT);

        // Exact plane anchored far from the axis (at (0, 0, 50030)): its height along the
        // slightly tilted axis is still 4.0, not shifted by 200_000 * tilt = 1.45e-6.
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 50_030.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
        ));
        let m_plane = Meridian::of(&plane, origin, tilted_axis, tol, ang_tol).unwrap();
        assert!(
            (m_plane.c - 4.0).abs() < 1e-12,
            "plane height={}",
            m_plane.c
        );

        // Coaxial cylinder with exact Z axis is accepted against the ULP-tilted cone axis.
        let cyl = Surface::from(Cone::new_cylinder_bounded(
            Point3::new(100_000.0, -200_000.0, 50_000.0),
            Vec3::X,
            Vec3::Y,
            20.0,
            0.0,
            360.0,
            30.0,
            false,
            false,
            false,
        ));
        let m_cyl = Meridian::of(&cyl, origin, tilted_axis, tol, ang_tol).unwrap();
        assert!((m_cyl.c - 20.0).abs() < 1e-12, "cyl r={}", m_cyl.c);

        // Negative control: a plane genuinely tilted by 1e-4 rad (> ang_tol) is rejected.
        let tilted_y = Vec3::new(0.0, 1.0, 1e-4).unitize().unwrap();
        let bad_plane = Surface::from(Plane::new(
            Point3::new(100_000.0, -200_000.0, 50_030.0),
            Vec3::X,
            tilted_y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
        ));
        assert!(Meridian::of(&bad_plane, origin, Vec3::Z, tol, ang_tol).is_none());
    }
}
