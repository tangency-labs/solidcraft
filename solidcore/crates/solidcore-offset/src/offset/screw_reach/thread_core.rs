//! The core of a threaded rod whose thread a shell's wall consumes (solidcraft#29672).
//!
//! An inset by `t` moves a thread's two flanks towards each other through its ridge while the
//! two lands sink by `t`. Once the flanks cross at the sunk root land they cross at every
//! larger radius up to the sunk crest ([`Band::closed_at_inner_land`]), so nothing of the
//! ridge is left outside the root's inset. Inside it the flanks cut nothing: the grown groove
//! is the part of the space between its two flanks and outside its root land. The cavity is
//! therefore the inset of the rod without its thread: the cylinder of the root radius between
//! the same two caps. The offset is made from that core, with no flank, crest or helical edge
//! to offset; the shell's outer operand keeps the thread.
//!
//! **What is recognised.** A solid with one thread's two retained flanks (one or more pieces
//! each), and beside them cylinders about the screw axis at two radii, each facing away from
//! it, and two planar caps square to it, where each flank runs from cap to cap between the
//! two lands ([`cell::four_chains`]). A groove always widens under an inset (its flanks part,
//! by `t (1 - sin a) / cos a` each against a land of flank angle `a`), so a gap that closes
//! at the inner land is the ridge's. Anything else, and any proof that does not come out,
//! leaves the body to the ordinary offset.
//!
//! **Other faces inside the root** (solidcraft#21873: a socket, slots or a bore in a rod's
//! end). Every face that is not beside a flank must lie inside the root land's cylinder,
//! proved on its control hulls ([`within_cylinder`]). Such faces meet the thread's faces
//! nowhere, so the rod is its core, with those faces, and the ridge standing on the core's
//! side between the caps. The ridge's inset is empty whatever the core holds, since only its
//! own flanks bound it, and the core's inset lies inside the root's. So the cavity is again
//! the inset of the body without its ridge: the body cut by the root land's cylinder
//! ([`cut_core`]), which keeps the other faces as they are.
//!
//! Upstream: none (regularized inner offsets). Deviations: one boolean for a rod with other
//! faces. No recursion.

use super::{
    bad, cell, family, group_lands, outward_distance, section_band, Affine, Ivl, Kernel, Land,
    Result, Surface, SurfaceKind,
};
use crate::boolean::api_brep::boolean_intersection;
use crate::error::EntityRef;
use crate::geom::axis2_placement::Axis2Placement;
use crate::math::{Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::offset::offset_executive::cancel::privately;
use crate::offset::offset_executive::consumed::{match_plane, plane, within_cylinder};
use crate::offset::offset_executive::p2::copy_local_sweep_attributes;
use crate::offset::offset_faces::outward_normal;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::api_queries::{brep_is_manifold_solid, face_bounding_box};
use crate::surface::procedural_sweep::section_order::{parallel_cylinder_band, screw_meridian};
use crate::sweep::screw::moved_screw_source;
use crate::topology::brep::p5::{
    remove_topological_edges_and_vertices, remove_topological_joins_between_curves,
};
use crate::topology::brep::{p1 as bp1, p2 as bp2};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, FaceId};
use std::collections::BTreeSet;

const OP: &str = "offset::screw_reach::thread_core";

/// A thread wall's source line and its normal distance before and after the inset.
type Wall = ([Vec3; 2], f64, f64);

/// A cap of the rod: its face and its height along the screw axis.
#[derive(Clone, Copy)]
struct Cap {
    face: FaceId,
    height: f64,
}

/// The threaded rod's core: the cylinder of `radius` from the cap `low` to the cap `high`.
struct Core {
    origin: Point3,
    axis: Vec3,
    radial: Vec3,
    radius: f64,
    /// A piece of the root land, whose attributes the core's side carries.
    root: FaceId,
    low: Cap,
    high: Cap,
    /// Whether the rod has faces besides its thread's and its caps, all inside the root.
    holds_faces: bool,
}

/// The source of the inner offset of `body` by `-t` where that inset consumes the whole
/// modelled thread of a rod, with `open` (caps) mapped onto it; `None` where `body` is no such
/// rod, opens another face, or keeps some of its thread, and where a rod with other faces
/// cannot be cut to its core ([`cut_core`]).
///
/// # Errors
///
/// A cancellation or an unported step of the reading or the cut; those of building the core.
pub(in crate::offset) fn rod_core(
    k: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    // A reading or a proof that fails shows no consumed thread: the ordinary offset runs.
    let Some(Some(rod)) = crate::error::ignored(consumed_rod(k, body, t))? else {
        return Ok(None);
    };
    if !open
        .iter()
        .all(|&f| f == rod.low.face || f == rod.high.face)
    {
        return Ok(None);
    }
    if rod.holds_faces {
        return cut_core(k, body, &rod, open);
    }
    let frame = Axis2Placement::new(
        rod.origin + rod.axis * rod.low.height,
        rod.radial,
        rod.axis.cross(rod.radial),
    );
    let mut core = create_cylinder_on(k, &frame, rod.radius, rod.high.height - rod.low.height)?;
    bp2::set_tolerance(k, &mut core, body.tolerance(), false, true)?;
    let mut openings = Vec::new();
    let mut pairs = Vec::new();
    for f in bp1::faces(&core, None)? {
        let from = match plane(&core, f)? {
            Some(cap) if cap.normal.dot(rod.axis) < 0.0 => rod.low.face,
            Some(_) => rod.high.face,
            None => rod.root,
        };
        pairs.push((EntityRef::Face(from), EntityRef::Face(f)));
        if open.contains(&from) {
            openings.push(f);
        }
    }
    copy_local_sweep_attributes(k, body, &pairs, &mut core)?;
    core.refresh_cached_topology();
    Ok(Some((core, openings)))
}

/// The core of the rod `rod` of `body`, which has other faces inside its root (module docs):
/// `body` cut by the root land's cylinder, run past the body both ways along the axis so that
/// its ends meet nothing, and the pieces of the root's cylinder joined. So are the pieces of
/// its rim on each cap, a circle of the root land's own arcs and the cut's between them, each
/// held by its own curve: the core has no vertex where the thread's outline met the root.
/// `open` (caps) is found again by each cap's plane. `None`, which leaves the body to the
/// ordinary offset, where the cut fails, leaves no manifold solid or leaves a screw face, or
/// where a cap's plane holds another face.
///
/// # Errors
///
/// A cancellation or an unported step of the cut.
fn cut_core(
    k: &mut Kernel,
    body: &Brep,
    rod: &Core,
    open: &[FaceId],
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    // the body's extent along the axis, from its faces' boxes
    let (mut low, mut high) = (rod.low.height, rod.high.height);
    for f in bp1::faces(body, None)? {
        k.check_cancelled(OP)?;
        let bounds = face_bounding_box(k, body, f, true)?;
        let (a, b) = (bounds.min(), bounds.max());
        for x in [a.x, b.x] {
            for y in [a.y, b.y] {
                for z in [a.z, b.z] {
                    let height = rod.axis.dot(Point3::new(x, y, z) - rod.origin);
                    low = low.min(height);
                    high = high.max(height);
                }
            }
        }
    }
    // past each end by the body's own length: any length clear of the body does
    let length = high - low;
    if !(length.is_finite() && length > 0.0) {
        return Ok(None);
    }
    let frame = Axis2Placement::new(
        rod.origin + rod.axis * (low - length),
        rod.radial,
        rod.axis.cross(rod.radial),
    );
    let cut = privately(k, |k| {
        let cylinder = create_cylinder_on(k, &frame, rod.radius, 3.0 * length)?;
        let source = body.clone_standing_for_self_keeping_definitions()?;
        let mut core = boolean_intersection(k, source, cylinder)?;
        remove_topological_edges_and_vertices(k, &mut core, None, None)?;
        let mut rims = Vec::new();
        for v in bp1::vertices(&core, None)? {
            k.check_cancelled(OP)?;
            let vertex = core.vertex(v)?;
            let from = vertex.point - rod.origin;
            let height = rod.axis.dot(from);
            let across = (from - rod.axis * height).length();
            let near = body.tolerance() + vertex.tolerance;
            let on_cap =
                (height - rod.low.height).abs() <= near || (height - rod.high.height).abs() <= near;
            if on_cap && (across - rod.radius).abs() <= near {
                rims.push(v);
            }
        }
        remove_topological_joins_between_curves(k, &mut core, &rims)?;
        Ok(core)
    });
    let Some(mut core) = crate::error::ignored(cut)? else {
        return Ok(None);
    };
    core.refresh_cached_topology();
    if !brep_is_manifold_solid(&core)? {
        return Ok(None);
    }
    for f in bp1::faces(&core, None)? {
        let screw = core.face(f)?.surface.as_ref().map(Surface::kept_sweep);
        if !matches!(screw, Some(None)) {
            return Ok(None);
        }
    }
    let mut openings = Vec::new();
    for &f in open {
        let Some(cap) = plane(body, f)? else {
            return Ok(None);
        };
        if match_plane(body, cap)? != Some(f) {
            return Ok(None);
        }
        let Some(found) = match_plane(&core, cap)? else {
            return Ok(None);
        };
        openings.push(found);
    }
    Ok(Some((core, openings)))
}

/// Reads `body` as a threaded rod (module docs) and proves that its inset by `t` keeps nothing
/// of the thread.
fn consumed_rod(k: &Kernel, body: &Brep, t: f64) -> Result<Option<Core>> {
    let faces = bp1::faces(body, None)?;
    let Some(motion) = family::edited_motion(body, &faces)? else {
        return Ok(None);
    };
    let (origin, axis) = (motion.origin(), motion.axis());
    // the faces beside a screw face: the thread's lands and caps, read below; every other
    // face must lie inside the root
    let mut beside = BTreeSet::new();
    for &id in &faces {
        k.check_cancelled(OP)?;
        let screw = body.face(id)?.surface.as_ref().map(Surface::kept_sweep);
        if matches!(screw, Some(Some(_))) {
            for e in face_edges(body, id)? {
                beside.extend(edge::faces(body, e, None)?);
            }
        }
    }
    let mut walls: Vec<(FaceId, Surface)> = Vec::new();
    let mut lands = Vec::new();
    let mut caps = Vec::new();
    let mut inside = Vec::new();
    for &id in &faces {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        if surface.kept_sweep().is_some() {
            walls.push((id, surface.clone()));
            continue;
        }
        if !beside.contains(&id) {
            inside.push(id);
            continue;
        }
        match surface.kind_with_nurb(k)? {
            SurfaceKind::Plane(_) => {
                let Some(cap) = plane(body, id)? else {
                    return Ok(None);
                };
                if cap.normal.cross(axis).length() > gamma(64) {
                    return Ok(None);
                }
                let height = axis.dot(cap.origin - origin);
                caps.push((cap.normal.dot(axis) > 0.0, Cap { face: id, height }));
            }
            SurfaceKind::Cone(cone) => {
                let budget = body.tolerance() * 1e-3;
                let Some(band) = parallel_cylinder_band(cone, origin, axis, budget)? else {
                    return Ok(None);
                };
                // a land of the rod faces away from its axis; one that faces it bounds a bore
                // or the inside of a coil
                let Some((at, normal)) = outward_normal(k, body, id)? else {
                    return Ok(None);
                };
                let out = at - origin;
                if normal.dot(out - axis * axis.dot(out)) <= 0.0 {
                    return Ok(None);
                }
                let radius = cone.canonical().radius;
                if !(band.circle_radius.lo <= radius && radius <= band.circle_radius.hi) {
                    return Ok(None);
                }
                // The radius along a fixed ray moves with the circle's by R / sqrt(R^2 - e^2)
                // at most, e the distance between the two axes: the most at the least R.
                let e = (Ivl::from(band.radius.hi) - Ivl::from(band.circle_radius.lo))
                    .hi
                    .max(0.0);
                let least = Ivl::from((band.circle_radius - Ivl::from(t)).lo);
                if least.lo <= e {
                    return Ok(None);
                }
                let root = (least * least - Ivl::from(e) * Ivl::from(e)).sqrt();
                let gain = Ivl::new(1.0, (least / root).hi.max(1.0));
                lands.push(Land {
                    face: id,
                    nominal: [radius, radius - t],
                    radius: Affine {
                        origin: band.radius,
                        rate: Ivl::from(-t) * gain,
                    },
                    radius_by_angle: band.radius_by_angle,
                    radius_by_height: 0.0,
                });
            }
            _ => return Ok(None),
        }
    }
    let (low, high) = match caps.as_slice() {
        [(false, low), (true, high)] | [(true, high), (false, low)] => (*low, *high),
        _ => return Ok(None),
    };
    if high.height - low.height <= body.tolerance() {
        return Ok(None);
    }
    let (groups, mut labels) = group_lands(lands);
    let [inner, outer] = groups.as_slice() else {
        return Ok(None);
    };
    let Some(root) = labels
        .iter()
        .find(|(_, label)| **label == 0)
        .map(|(f, _)| *f)
    else {
        return Ok(None);
    };
    // the other faces lie inside the root land's least radius about the screw axis, clear of
    // it by the body's tolerance, so none touches a face of the thread
    let within = inner.radius.origin.lo - body.tolerance();
    for &id in &inside {
        if !within_cylinder(k, body, id, origin, axis, within)? {
            return Ok(None);
        }
    }
    labels.insert(low.face, 2);
    labels.insert(high.face, 3);

    let (ids, surfaces): (Vec<_>, Vec<_>) = walls.into_iter().unzip();
    let Some(families) = family::collect(k, body, &ids, &surfaces, motion)? else {
        return Ok(None);
    };
    let [first, second] = families.as_slice() else {
        return Ok(None);
    };
    // Every wall must have joined a family: another sweep is no part of this thread.
    if first.members.len() + second.members.len() != ids.len() {
        return Ok(None);
    }
    let sections = [first, second].map(|wall| -> Result<Wall> {
        let members: Vec<_> = wall.members.iter().map(|member| member.0).collect();
        cell::four_chains(body, &members, &labels)?;
        let mut section: Option<Wall> = None;
        for &(id, definition, (points, _, before), _) in &wall.members {
            let signed = outward_distance(body, id, -t)?
                .ok_or_else(|| bad("a thread wall has no outer face use"))?;
            let moved = (
                points,
                before,
                moved_screw_source(definition, signed)?.distance,
            );
            if section.is_some_and(|other| other != moved) {
                return Err(bad("the pieces of a thread wall move apart"));
            }
            section = Some(moved);
        }
        section.ok_or_else(|| bad("empty thread family"))
    });
    let [a, b] = sections;
    let sections = [a?, b?];
    let [([p, q], ..), ([r, s], ..)] = sections;
    let Some((radial, [away, _])) = screw_meridian(origin, axis, &[p, q, r, s]) else {
        return Ok(None);
    };
    let radii = [inner.radius, outer.radius];
    let band = section_band(k, motion, sections, radii, (radial, away))?;
    if !band.closed_at_inner_land(1.0)? {
        return Ok(None);
    }
    let [radius, _] = inner.nominal;
    Ok(Some(Core {
        origin,
        axis,
        radial,
        radius,
        root,
        low,
        high,
        holds_faces: !inside.is_empty(),
    }))
}
