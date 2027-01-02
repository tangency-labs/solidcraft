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
//! **What is recognised.** A solid whose faces are one thread's two retained flanks (one or
//! more pieces each), cylinders about the screw axis at two radii, each facing away from it,
//! and two planar caps square to it, where each flank runs from cap to cap between the two
//! lands ([`cell::four_chains`]). A groove always widens under an inset (its flanks part, by
//! `t (1 - sin a) / cos a` each against a land of flank angle `a`), so a gap that closes at
//! the inner land is the ridge's. Anything else, and any proof that does not come out, leaves
//! the body to the ordinary offset.
//!
//! Upstream: none (regularized inner offsets). Deviations: none. No recursion.

use super::{
    bad, cell, family, group_lands, outward_distance, section_band, Affine, Ivl, Kernel, Land,
    Result, Surface, SurfaceKind,
};
use crate::error::EntityRef;
use crate::geom::axis2_placement::Axis2Placement;
use crate::math::{Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::offset::offset_executive::consumed::plane;
use crate::offset::offset_executive::p2::copy_local_sweep_attributes;
use crate::offset::offset_faces::outward_normal;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::surface::procedural_sweep::section_order::{parallel_cylinder_band, screw_meridian};
use crate::sweep::screw::moved_screw_source;
use crate::topology::brep::{p1 as bp1, p2 as bp2};
use crate::topology::{Brep, FaceId};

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
}

/// The source of the inner offset of `body` by `-t` where that inset consumes the whole
/// modelled thread of a rod, with `open` (caps) mapped onto it; `None` where `body` is no such
/// rod, opens another face, or keeps some of its thread.
///
/// # Errors
///
/// A cancellation or an unported step of the reading; those of building the core.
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

/// Reads `body` as a threaded rod (module docs) and proves that its inset by `t` keeps nothing
/// of the thread.
fn consumed_rod(k: &Kernel, body: &Brep, t: f64) -> Result<Option<Core>> {
    let faces = bp1::faces(body, None)?;
    let Some(motion) = family::edited_motion(body, &faces)? else {
        return Ok(None);
    };
    let (origin, axis) = (motion.origin(), motion.axis());
    let mut walls: Vec<(FaceId, Surface)> = Vec::new();
    let mut lands = Vec::new();
    let mut caps = Vec::new();
    for &id in &faces {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        if surface.kept_sweep().is_some() {
            walls.push((id, surface.clone()));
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
    }))
}
