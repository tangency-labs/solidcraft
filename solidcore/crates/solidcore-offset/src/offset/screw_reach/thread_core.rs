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
//! **A ridge that is left.** Where the wall uses up only the crest, the flanks meet in a sharp
//! edge outside the sunk root, and the cavity itself is made ([`super::thread_ridge`]).
//!
//! **Other faces inside the root** (solidcraft#21873: a socket, slots or a bore in a rod's
//! end). Every face that is not beside a flank must lie inside the root land's cylinder,
//! proved on its control hulls ([`within_cylinder`]). (A piece of a land that a loop splits
//! off, with no flank beside it, stays a land.) Such faces meet the thread's faces
//! nowhere, so the rod is its core, with those faces, and the ridge standing on the core's
//! side between the caps. The ridge's inset is empty whatever the core holds, since only its
//! own flanks bound it, and the core's inset lies inside the root's. So the cavity is again
//! the inset of the body without its ridge: the body cut by the root land's cylinder
//! ([`cut_core`]), which keeps the other faces as they are.
//!
//! Upstream: none (regularized inner offsets). Deviations: one boolean for a rod with other
//! faces. No recursion.

use super::thread_ridge::{self, Ridge};
use super::{
    bad, cell, family, group_lands, outward_distance, section_band, Affine, Band, Ivl, Kernel,
    Land, Result, ScrewMotion, Surface, SurfaceKind,
};
use crate::boolean::api_brep::boolean_intersection;
use crate::error::EntityRef;
use crate::geom::axis2_placement::Axis2Placement;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::offset::offset_executive::cancel::privately;
use crate::offset::offset_executive::consumed::{match_plane, plane, within_cylinder};
use crate::offset::offset_executive::p2::copy_local_sweep_attributes;
use crate::offset::offset_executive::past_opening::as_it_came;
use crate::offset::offset_faces::outward_normal;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::api_queries::{brep_is_manifold_solid, face_bounding_box};
use crate::surface::cone::Cone;
use crate::surface::procedural_sweep::section_order::{parallel_cylinder_band, screw_meridian};
use crate::sweep::screw::moved_screw_source;
use crate::topology::brep::p5::{
    remove_topological_edges_and_vertices, remove_topological_joins_between_curves,
};
use crate::topology::brep::{p1 as bp1, p2 as bp2};
use crate::topology::face::p4 as face4;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, FaceId};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

const OP: &str = "offset::screw_reach::thread_core";

/// A thread wall's source line and its normal distance before and after the inset.
pub(super) type Wall = ([Vec3; 2], f64, f64);

/// A cap of the rod: its face and its height along the screw axis.
#[derive(Clone, Copy)]
pub(super) struct Cap {
    pub(super) face: FaceId,
    pub(super) height: f64,
}

/// The threaded rod's core: the cylinder of `radius` from the cap `low` to the cap `high`.
pub(super) struct Core {
    pub(super) origin: Point3,
    pub(super) axis: Vec3,
    pub(super) radial: Vec3,
    pub(super) radius: f64,
    /// A piece of the root land, whose attributes the core's side carries.
    pub(super) root: FaceId,
    pub(super) low: Cap,
    pub(super) high: Cap,
    /// Whether the rod has faces besides its thread's and its caps, all inside the root.
    holds_faces: bool,
}

/// What the inner offset of a threaded rod is made from ([`rod_inset`]).
pub(in crate::offset) enum RodInset {
    /// The wall uses up the thread: the source of the offset, the rod's core, and the opened
    /// caps found again on it.
    Core(Brep, Vec<FaceId>),
    /// The wall leaves a sharp ridge of the thread: the cavity itself ([`thread_ridge`]).
    Cavity(Brep),
}

/// The inner offset of `body` by `-t`, or its source, where `body` is a threaded rod and that
/// inset leaves nothing of its thread's crest, with `open` (caps) kept open. `None` where
/// `body` is no such rod or opens another face, where the crest keeps some of its inset, and
/// where the construction for what is left cannot be made: the cut of a rod with other faces
/// to its core ([`cut_core`]), or the ridge ([`thread_ridge::cavity`]), which a rod with other
/// faces does not take.
///
/// # Errors
///
/// A cancellation or an unported step of the reading, the cut or the ridge's cavity; those of
/// building the core.
pub(in crate::offset) fn rod_inset(
    k: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<RodInset>> {
    // A reading or a proof that fails shows no such rod: the ordinary offset runs.
    let Some(Some(Rod { core: rod, left })) = crate::error::ignored(threaded_rod(k, body, t))?
    else {
        return Ok(None);
    };
    if !open
        .iter()
        .all(|&f| f == rod.low.face || f == rod.high.face)
    {
        return Ok(None);
    }
    if let Some((band, ridge, motion)) = left {
        let made = as_it_came(k, |k| {
            privately(k, |k| {
                thread_ridge::cavity(k, body, &rod, (&band, &ridge), &motion, open, t)
            })
        });
        return Ok(crate::error::ignored(made)?.flatten().map(RodInset::Cavity));
    }
    let core = rod_core(k, body, &rod, open)?;
    Ok(core.map(|(core, openings)| RodInset::Core(core, openings)))
}

/// The core of the rod `rod` of `body`, and the caps `open` found again on it; `None` where a
/// rod with other faces cannot be cut to its core.
///
/// # Errors
///
/// A cancellation or an unported step of the cut; those of building the core.
fn rod_core(
    k: &mut Kernel,
    body: &Brep,
    rod: &Core,
    open: &[FaceId],
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    if rod.holds_faces {
        // A cut that fails shows no core: the ordinary offset runs, as for a failed reading.
        return Ok(crate::error::ignored(cut_core(k, body, rod, open))?.flatten());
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
/// `body` cut by the root land's cylinder, of the body's tolerance and run past the body both
/// ways along the axis so that its ends meet nothing, its seam clear of the vertices of the
/// root's pieces. Only the pieces of the root's cylinder
/// are joined: every edge with another face beside it stays, and every vertex off those
/// pieces, so the other faces are as they were. The pieces of the cylinder's rim on each cap,
/// a circle of the root land's own arcs and the cut's between them, each held by its own
/// curve, are joined where that grows no tolerance. `open` (caps) is found again by each
/// cap's plane. The core takes the body's tolerance. `None`, which leaves the body to the
/// ordinary offset, where the cut leaves no manifold solid or a screw face, or where an
/// opened cap's plane holds another face.
///
/// # Errors
///
/// Those of the cut, which [`rod_core`] takes as no core but for a cancellation or an
/// unported step.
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
    let tolerance = body.tolerance();
    // a piece of the root's cylinder: the other faces lie inside it, so none has its radius
    let on_root = |b: &Brep, f: FaceId| -> Result<bool> {
        Ok(b.face(f)?.surface.as_ref().is_some_and(|surface| {
            matches!(
                surface.kind(),
                SurfaceKind::Cone(cone)
                    if cone.is_cylinder() && cone.canonical().radius == rod.radius
            )
        }))
    };
    // The cylinder's seam lies in the middle of the widest gap between the angles, about the
    // axis, of the vertices of the root's pieces. Those pieces end on straight edges in the
    // plane of the thread's section: a seam along them, or through a vertex, would leave the
    // cut to tell coincident edges apart.
    let across = rod.axis.cross(rod.radial);
    let mut angles = Vec::new();
    for f in bp1::faces(body, None)? {
        k.check_cancelled(OP)?;
        if on_root(body, f)? {
            for v in face4::vertices(body, f, None, false, None)? {
                let from = vertex::point(body, v)? - rod.origin;
                angles.push(det::atan2(from.dot(across), from.dot(rod.radial)));
            }
        }
    }
    angles.sort_by(f64::total_cmp);
    let (mut seam, mut widest) = (0.0, 0.0);
    if let Some(&first) = angles.first() {
        for (i, &angle) in angles.iter().enumerate() {
            let gap = angles.get(i + 1).copied().unwrap_or(first + TAU) - angle;
            if gap > widest {
                (seam, widest) = (angle + 0.5 * gap, gap);
            }
        }
    }
    let toward = rod.radial * det::cos(seam) + across * det::sin(seam);
    let frame = Axis2Placement::new(
        rod.origin + rod.axis * (low - length),
        toward,
        rod.axis.cross(toward),
    );
    let mut core = privately(k, |k| {
        let mut cylinder = create_cylinder_on(k, &frame, rod.radius, 3.0 * length)?;
        bp2::set_tolerance(k, &mut cylinder, tolerance, false, true)?;
        let source = body.clone_standing_for_self_keeping_definitions()?;
        let mut core = boolean_intersection(k, source, cylinder)?;
        let mut keep_edges = Vec::new();
        let mut beside_root = BTreeSet::new();
        for e in bp1::edges(&core, None)? {
            k.check_cancelled(OP)?;
            let (mut any, mut all) = (false, true);
            for f in edge::faces(&core, e, None)? {
                if on_root(&core, f)? {
                    any = true;
                } else {
                    all = false;
                }
            }
            if !all {
                keep_edges.push(e);
            }
            if any {
                beside_root.extend(edge::vertices(&core, e, None)?.into_iter().flatten());
            }
        }
        let mut keep_vertices = bp1::vertices(&core, None)?;
        keep_vertices.retain(|v| !beside_root.contains(v));
        remove_topological_edges_and_vertices(
            k,
            &mut core,
            Some(&keep_edges),
            Some(&keep_vertices),
        )?;
        let mut rims = BTreeSet::new();
        for cap in [rod.low.face, rod.high.face] {
            let Some(found) = plane(body, cap)?.map(|p| match_plane(&core, p)) else {
                continue;
            };
            let Some(face) = found? else {
                continue;
            };
            for e in face_edges(&core, face)? {
                k.check_cancelled(OP)?;
                for other in edge::faces(&core, e, None)? {
                    if other != face && on_root(&core, other)? {
                        rims.extend(edge::vertices(&core, e, None)?.into_iter().flatten());
                    }
                }
            }
        }
        let rims: Vec<_> = rims.into_iter().collect();
        remove_topological_joins_between_curves(k, &mut core, &rims)?;
        // A boolean's result takes the widest tolerance it meets, a vertex's too. The core is
        // the body's own, as the plain rod's is: its tolerance is the body's, and its edges
        // and vertices keep theirs.
        bp2::set_tolerance(k, &mut core, tolerance, false, true)?;
        Ok(core)
    })?;
    core.refresh_cached_topology();
    if !brep_is_manifold_solid(&core)? {
        return Ok(None);
    }
    for f in bp1::faces(&core, None)? {
        k.check_cancelled(OP)?;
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

/// Face `id` of `body` as a land of the rod about `origin` along `axis`, inset by `t`: a
/// cylinder about the screw axis that faces away from it. `None` for any other cylinder or
/// cone: one that faces the axis bounds a bore or the inside of a coil.
fn land(
    k: &Kernel,
    body: &Brep,
    id: FaceId,
    cone: &Cone,
    (origin, axis): (Point3, Vec3),
    t: f64,
) -> Result<Option<Land>> {
    let budget = body.tolerance() * 1e-3;
    let Some(band) = parallel_cylinder_band(cone, origin, axis, budget)? else {
        return Ok(None);
    };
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
    Ok(Some(Land {
        face: id,
        nominal: [radius, radius - t],
        radius: Affine {
            origin: band.radius,
            rate: Ivl::from(-t) * gain,
        },
        radius_by_angle: band.radius_by_angle,
        radius_by_height: 0.0,
    }))
}

/// A threaded rod of whose thread an inset leaves no crest.
struct Rod {
    core: Core,
    /// What the inset leaves of the ridge, under the thread's motion; `None` where the wall
    /// uses up the whole thread.
    left: Option<(Band, Ridge, ScrewMotion)>,
}

/// The two flanks of the thread whose walls are `walls` of `body`, inset by `t`: a face and the
/// section of each. `labels` gives the faces the walls end on (0 for the root land, 1 for the
/// crest, 2 and 3 for the two ends). `None` where `walls` are not one thread's two flanks.
///
/// # Errors
///
/// A flank that does not run from end to end between the lands, or whose pieces move apart.
pub(super) fn wall_sections(
    k: &Kernel,
    body: &Brep,
    walls: Vec<(FaceId, Surface)>,
    motion: &ScrewMotion,
    labels: &BTreeMap<FaceId, usize>,
    t: f64,
) -> Result<Option<[(FaceId, Wall); 2]>> {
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
    let sections = [first, second].map(|wall| -> Result<(FaceId, Wall)> {
        let members: Vec<_> = wall.members.iter().map(|member| member.0).collect();
        cell::four_chains(body, &members, labels)?;
        let mut section: Option<(FaceId, Wall)> = None;
        for &(id, definition, (points, _, before), _) in &wall.members {
            let signed = outward_distance(body, id, -t)?
                .ok_or_else(|| bad("a thread wall has no outer face use"))?;
            let moved = (
                points,
                before,
                moved_screw_source(definition, signed)?.distance,
            );
            if section.is_some_and(|(_, other)| other != moved) {
                return Err(bad("the pieces of a thread wall move apart"));
            }
            section = Some((id, moved));
        }
        section.ok_or_else(|| bad("empty thread family"))
    });
    let [a, b] = sections;
    Ok(Some([a?, b?]))
}

/// Reads `body` as a threaded rod (module docs) and proves that its inset by `t` keeps nothing
/// of the thread, or a sharp ridge of it ([`Ridge::left`]).
fn threaded_rod(k: &Kernel, body: &Brep, t: f64) -> Result<Option<Rod>> {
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
    let mut others = Vec::new();
    for &id in &faces {
        k.check_cancelled(OP)?;
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        if surface.kept_sweep().is_some() {
            walls.push((id, surface.clone()));
            continue;
        }
        if !beside.contains(&id) {
            others.push(id);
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
                let Some(piece) = land(k, body, id, cone, (origin, axis), t)? else {
                    return Ok(None);
                };
                lands.push(piece);
            }
            _ => return Ok(None),
        }
    }
    // A piece of a land with no flank beside it (a land that a loop splits) is a land as
    // before: a cylinder that reads as one at the radius of a land beside a flank. Every
    // other face must lie inside the root.
    let mut inside = Vec::new();
    for id in others {
        k.check_cancelled(OP)?;
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        if let SurfaceKind::Cone(cone) = surface.kind_with_nurb(k)? {
            if let Some(piece) = land(k, body, id, cone, (origin, axis), t)? {
                if lands.iter().any(|known| known.nominal == piece.nominal) {
                    lands.push(piece);
                    continue;
                }
            }
        }
        inside.push(id);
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
    // it by their tolerances, so none touches a face of the thread
    for &id in &inside {
        if !within_cylinder(k, body, id, origin, axis, inner.radius.origin.lo)? {
            return Ok(None);
        }
    }
    labels.insert(low.face, 2);
    labels.insert(high.face, 3);

    let Some([(_, a), (_, b)]) = wall_sections(k, body, walls, motion, &labels, t)? else {
        return Ok(None);
    };
    let sections = [a, b];
    let [([p, q], ..), ([r, s], ..)] = sections;
    let Some((radial, [away, _])) = screw_meridian(origin, axis, &[p, q, r, s]) else {
        return Ok(None);
    };
    let radii = [inner.radius, outer.radius];
    let band = section_band(k, motion, sections, radii, (radial, away))?;
    let [radius, sunk] = inner.nominal;
    let left = if band.closed_at_inner_land(1.0)? {
        None
    } else {
        let Some(ridge) = Ridge::left(&band, sunk, t, body.tolerance())? else {
            return Ok(None);
        };
        // a ridge no higher than the tolerance is none, and one beside other faces is left to
        // the ordinary offset
        if ridge.edge_radius() - sunk <= body.tolerance() {
            None
        } else if inside.is_empty() {
            Some((band, ridge, motion.clone()))
        } else {
            return Ok(None);
        }
    };
    Ok(Some(Rod {
        core: Core {
            origin,
            axis,
            radial,
            radius,
            root,
            low,
            high,
            holds_faces: !inside.is_empty(),
        },
        left,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::curve::curve::Curve;
    use crate::kernel::CancelToken;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::primitive::api_curves::create_line_segment;
    use crate::primitive::api_primitives::create_cylinder;
    use crate::sweep::screw::screw_sweep;
    use std::f64::consts::PI;

    const PITCH: f64 = 1.25;
    const WALL: f64 = 0.875;

    /// The core [`rod_inset`] takes for the rod, `None` where it takes none.
    fn rod_core(
        k: &mut Kernel,
        body: &Brep,
        open: &[FaceId],
        t: f64,
    ) -> Result<Option<(Brep, Vec<FaceId>)>> {
        Ok(rod_inset(k, body, open, t)?.map(|inset| match inset {
            RodInset::Core(core, openings) => (core, openings),
            RodInset::Cavity(_) => panic!("a ridge's cavity, not a core"),
        }))
    }

    /// The root radius of the basic M8 x 1.25 profile (ISO 68-1): `4 - 5 sqrt(3) / 16 P`.
    fn root() -> f64 {
        4.0 - 5.0 * 3f64.sqrt() / 16.0 * PITCH
    }

    /// An M8 x 1.25 rod, 10 long up the z axis from the origin, grooved as the Thread feature
    /// cuts it (the basic profile, `P / 4` wide at the root, its flanks 30 degrees off the
    /// radial, from a pitch before the rod to a pitch past it), with a hole of radius 1, three
    /// deep, in its top.
    fn bored_rod(k: &mut Kernel) -> Brep {
        let (root, outer) = (root(), 4.05);
        let half = |r: f64| PITCH / 8.0 + (r - root) / 3f64.sqrt();
        let at = |r: f64, z: f64| Point3::new(r, 0.0, z - PITCH);
        let c = [
            at(root, -half(root)),
            at(outer, -half(outer)),
            at(outer, half(outer)),
            at(root, half(root)),
        ];
        let profile: Vec<Curve> = (0..4)
            .map(|i| Curve::from(create_line_segment(c[i], c[(i + 1) % 4]).unwrap()))
            .collect();
        let start = Point3::new(0.0, 0.0, -PITCH);
        let groove = screw_sweep(k, &profile, start, Vec3::Z, PITCH, 10.0, 1e-4).unwrap();
        let rod = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 4.0, 10.0).unwrap();
        let threaded = boolean_difference(k, rod, groove).unwrap();
        let hole = create_cylinder(k, Point3::new(0.0, 0.0, 7.0), 1.0, 4.0).unwrap();
        boolean_difference(k, threaded, hole).unwrap()
    }

    /// The face of `b` on the plane at `height` up the z axis, facing `up` or down.
    fn flat(b: &Brep, height: f64, up: bool) -> FaceId {
        let found: Vec<FaceId> = bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                plane(b, f)
                    .unwrap()
                    .is_some_and(|p| (p.origin.z - height).abs() < 1e-9 && (p.normal.z > 0.0) == up)
            })
            .collect();
        assert_eq!(found.len(), 1, "one face at height {height}");
        found[0]
    }

    /// solidcraft#21873: the core of the bored rod is the cylinder of the root radius with the
    /// same hole. It has five faces (its side, two caps, the hole's wall and floor), six edges
    /// (a seam and two circles for each of the two cylinders; the hole's upper circle lies in
    /// the top cap) and four vertices (the seams' ends), and its volume is
    /// `pi R^2 10 - pi 1^2 3`. An opened cap is found again on the core. The hole's floor is
    /// no cap: opened, it leaves the rod to the ordinary offset.
    #[test]
    fn a_bored_rods_core_is_cut_by_its_root() {
        let mut k = Kernel::default();
        let rod = bored_rod(&mut k);
        let (bottom, top, floor) = (
            flat(&rod, 0.0, false),
            flat(&rod, 10.0, true),
            flat(&rod, 7.0, true),
        );
        let (mut core, openings) = rod_core(&mut k, &rod, &[], WALL).unwrap().unwrap();
        assert!(openings.is_empty());
        assert_eq!(bp1::faces(&core, None).unwrap().len(), 5);
        assert_eq!(bp1::edges(&core, None).unwrap().len(), 6);
        assert_eq!(bp1::vertices(&core, None).unwrap().len(), 4);
        let want = PI * root() * root() * 10.0 - PI * 3.0;
        let volume = brep_volume_default(&k, &mut core, 1e-10).unwrap();
        assert!((volume - want).abs() < 1e-9 * want, "{volume}, {want}");
        for (cap, height, up) in [(bottom, 0.0, false), (top, 10.0, true)] {
            let (core, openings) = rod_core(&mut k, &rod, &[cap], WALL).unwrap().unwrap();
            assert_eq!(openings, [flat(&core, height, up)]);
        }
        assert!(rod_core(&mut k, &rod, &[floor], WALL).unwrap().is_none());
        // a wall that leaves some of the ridge (0.9375 wide at the root, used up from 0.812)
        assert!(rod_core(&mut k, &rod, &[], 0.5).unwrap().is_none());
    }

    /// solidcraft#21873: the reading and the cut poll the cancel token for each face. The
    /// reading alone polls it twice for each face of the rod, so a token that cancels at the
    /// first poll, past one round of the faces and past two all stop the work.
    #[test]
    fn a_cancelled_kernel_stops_the_core_of_a_bored_rod() {
        let mut k = Kernel::default();
        let rod = bored_rod(&mut k);
        let faces = bp1::faces(&rod, None).unwrap().len() as u64;
        for polls in [0, faces + 1, 2 * faces + 1] {
            k.set_cancel_token(CancelToken::after_polls(polls));
            let stopped = rod_core(&mut k, &rod, &[], WALL);
            assert!(
                stopped.is_err_and(|e| e.is_cancelled()),
                "after {polls} polls"
            );
        }
    }
}
