//! The core of a thread that a shell's wall consumes, on a rod (solidcraft#29672) or a boss.
//!
//! An inset by `t` moves a thread's two flanks towards each other through its ridge while the
//! two lands sink by `t`. Once the flanks cross at the sunk root land they cross at every
//! larger radius up to the sunk crest ([`Band::closed_at_inner_land`]), so nothing of the
//! ridge is left outside the root's inset. [`none_of_the_ridge`] shows the same for a wall too
//! thick for that certificate, whose sections would reach the axis. Inside it the flanks cut nothing: the grown groove
//! is the part of the space between its two flanks and outside its root land. The cavity is
//! therefore the inset of the body without that thread: with the cylinder of the root radius
//! between the same two ends in its place. The offset is made from that core, with no flank, crest or helical edge
//! to offset; the shell's outer operand keeps the thread.
//!
//! **What is recognised.** A thread: two retained flanks (one or more pieces each) and
//! cylinders about the screw axis at two radii, each facing away from it, that share edges with
//! each other. It runs between two planes square to the axis. One that faces away from it is a
//! cap, which may have a chamfer to the thread, a cone about the axis; one that faces towards
//! it is the foot it stands on (solidcraft#22792), and at most one is. Each flank runs from end
//! to end between the two lands ([`cell::four_chains`]). A groove always widens under an inset
//! (its flanks part, by `t (1 - sin a) / cos a` each against a land of flank angle `a`), so a
//! gap that closes at the inner land is the ridge's. Anything else, and any proof that does not
//! come out, leaves the thread to the ordinary offset.
//!
//! **What replaces it.** The cylinder of the root radius between the two ends, cut by the
//! chamfers that reach into it. A rod is that core. A thread on a foot is taken off its plane,
//! which closes over it, and the core is put there instead; the openings are found again on
//! their planes. A part with several such threads has them replaced one after another.
//!
//! Upstream: none (regularized inner offsets). Deviations: none. No recursion.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    bad, cell, family, group_lands, outward_distance, section_band, Affine, Ivl, Kernel, Land,
    Result, Surface, SurfaceKind,
};
use crate::blend::feature_executive::{defeature_and_rebuild, RebuildBrepType};
use crate::boolean::api_brep::boolean_union;
use crate::error::EntityRef;
use crate::geom::axis2_placement::Axis2Placement;
use crate::math::{Point3, Vec3};
use crate::offset::offset_executive::cancel::privately;
use crate::offset::offset_executive::consumed::{faces_on_planes, openings_area, plane};
use crate::offset::offset_executive::p2::copy_local_sweep_attributes;
use crate::offset::offset_executive::past_opening::as_it_came;
use crate::offset::offset_faces::outward_normal;
use crate::offset::thin_features::remove_cap_rims;
use crate::primitive::api_primitives::{create_cone, create_cylinder_on};
use crate::query::api_queries::brep_bounding_box;
use crate::surface::procedural_sweep::section_order::{parallel_cylinder_band, screw_meridian};
use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
use crate::sweep::screw::moved_screw_source;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::{p1 as bp1, p2 as bp2, p5 as bp5};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, FaceId};

/// A thread wall's source line and its normal distance before and after the inset.
type Wall = ([Vec3; 2], f64, f64);

/// An end of the thread along the screw axis: the plane square to it that the flanks run to.
#[derive(Clone, Copy)]
struct End {
    face: FaceId,
    height: f64,
    /// Whether the thread stands on the plane, which faces towards it; else the plane caps it.
    foot: bool,
    /// The chamfer between the thread and its cap.
    chamfer: Option<Round>,
}

/// The two ends of a thread, and the faces that close its free ones: each with the label of its
/// end ([`cell::four_chains`]), 2 for the low one and 3 for the high.
struct Ends {
    low: End,
    high: End,
    closing: BTreeMap<FaceId, usize>,
}

/// A face on a cone, or a cylinder (`rate` zero), about the screw axis: its radius is
/// `radius + rate h` at the height `h`.
#[derive(Clone, Copy)]
struct Round {
    face: FaceId,
    radius: f64,
    rate: f64,
}

/// How far from where they are read the surfaces of a body's threads may lie.
#[derive(Clone, Copy)]
struct Slack {
    off: f64,
    /// How far the body reaches: a direction that leans takes a surface this times its lean off.
    size: f64,
}

impl Slack {
    fn of(k: &Kernel, body: &Brep) -> Result<Self> {
        let bounds = brep_bounding_box(k, body, false)?;
        Ok(Self {
            off: body.tolerance() * 1e-3,
            size: (bounds.max() - bounds.min()).length(),
        })
    }

    /// Whether the unit vector `d` leans further off the line of the unit vector `axis`.
    fn leaves(self, d: Vec3, axis: Vec3) -> bool {
        d.cross(axis).length() * self.size > self.off
    }
}

/// A thread's core: the cylinder of `radius` from the end `low` to the end `high`, cut by the
/// chamfers that reach into it.
struct Core {
    origin: Point3,
    axis: Vec3,
    radial: Vec3,
    radius: f64,
    /// A piece of the root land, whose attributes the core's side carries.
    root: FaceId,
    low: End,
    high: End,
    /// The thread's faces, its lands and what closes its free ends.
    faces: Vec<FaceId>,
}

/// The source of the inner offset of `body` by `-t` with each modelled thread that inset
/// consumes taken off, and `open` mapped onto it; `None` where `body` has no such thread.
///
/// # Errors
///
/// A cancellation or an unported step of the reading; those of building the core.
pub(in crate::offset) fn thread_cores(
    k: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    let mut made: Option<(Brep, Vec<FaceId>)> = None;
    // each pass takes a thread off, and a thread has faces: as many passes as faces at most
    for _ in 0..body.face_list().len() {
        let (body, open) = made
            .as_ref()
            .map_or((body, open), |(b, o)| (b, o.as_slice()));
        let Some(next) = without_a_thread(k, body, open, t)? else {
            break;
        };
        made = Some(next);
    }
    Ok(made)
}

/// `body` with the first of its threads that is consumed taken off ([`thread_cores`]).
fn without_a_thread(
    k: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    let mut seen: BTreeSet<FaceId> = BTreeSet::new();
    let mut near: Option<Slack> = None;
    for f in bp1::faces(body, None)? {
        let Some(motion) = screw(body, f)? else {
            continue;
        };
        if seen.contains(&f) {
            continue;
        }
        let slack = match near {
            Some(slack) => slack,
            None => *near.insert(Slack::of(k, body)?),
        };
        // A reading or a proof that fails shows no consumed thread: the ordinary offset runs.
        let Some(side) = crate::error::ignored(side(body, f, motion, slack))? else {
            continue;
        };
        seen.extend(side.iter().copied());
        let Some(Some(core)) = crate::error::ignored(consumed(k, body, &side, t, slack))? else {
            continue;
        };
        if core.low.foot || core.high.foot {
            // nor is a foot that does not come off as the module says
            if let Some(Some(made)) =
                crate::error::ignored(on_its_foot(k, body, &core, open, slack))?
            {
                return Ok(Some(made));
            }
        } else if core.radius > t
            && core.faces.len() == body.face_list().len()
            && open
                .iter()
                .all(|&f| f == core.low.face || f == core.high.face)
        {
            let made = core.solid(k, body, slack)?;
            let openings = [core.low.face, core.high.face]
                .iter()
                .zip([-1.0, 1.0])
                .filter(|(f, _)| open.contains(f))
                .map(|(_, way)| cap_towards(&made, core.axis * way))
                .collect::<Result<Option<Vec<_>>>>()?;
            return Ok(openings.map(|openings| (made, openings)));
        }
    }
    Ok(None)
}

/// The face of `core` that is square to `way` and faces along it.
fn cap_towards(core: &Brep, way: Vec3) -> Result<Option<FaceId>> {
    for f in bp1::faces(core, None)? {
        if plane(core, f)?.is_some_and(|p| p.normal.dot(way) > 0.5) {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

/// `body` with the thread of `core`, which stands on a plane of the rest, taken off that plane
/// and the core put there, and the openings `open` found again on their planes; `None` where one
/// of them is the thread's or is not found again whole.
fn on_its_foot(
    k: &mut Kernel,
    body: &Brep,
    core: &Core,
    open: &[FaceId],
    slack: Slack,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    let mut planes = Vec::new();
    for &f in open {
        let Some(p) = plane(body, f)? else {
            return Ok(None);
        };
        planes.push(p);
    }
    let mut base = body.clone_standing_for_self_keeping_definitions()?;
    let before = openings_area(k, &mut base, open)?;
    let taken = defeature_and_rebuild(
        k,
        &mut base,
        &core.faces,
        RebuildBrepType::ExtendSurface,
        RebuildBrepType::FromOtherBrep,
    )?;
    base.refresh_cached_topology();
    remove_cap_rims(k, body, &mut base, &core.faces)?;
    if taken.is_none() || !is_manifold_solid(&base)? {
        return Ok(None);
    }
    let column = core.solid(k, body, slack)?;
    let mut made = as_it_came(k, |k| privately(k, |k| boolean_union(k, base, column)))?;
    made.refresh_cached_topology();
    let Some(openings) = faces_on_planes(&made, &planes)? else {
        return Ok(None);
    };
    let after = openings_area(k, &mut made, &openings)?;
    // the thread's own cap may lose the ridge's share, no other opening may change
    let own = open.iter().any(|f| core.faces.contains(f));
    let kept = if own {
        after <= before * (1.0 + 1e-9)
    } else {
        (after - before).abs() <= 1e-9 * before
    };
    Ok((kept && is_manifold_solid(&made)?).then_some((made, openings)))
}

/// The screw motion face `f` of `body` was swept by.
fn screw(body: &Brep, f: FaceId) -> Result<Option<&ScrewMotion>> {
    Ok(body
        .face(f)?
        .surface
        .as_ref()
        .and_then(Surface::kept_sweep)
        .and_then(ProceduralSweep::screw))
}

/// The faces next to `f` of `body` across its edges.
fn beside(body: &Brep, f: FaceId) -> Result<BTreeSet<FaceId>> {
    let mut found = BTreeSet::new();
    for e in face_edges(body, f)? {
        found.extend(edge::faces(body, e, None)?);
    }
    found.remove(&f);
    Ok(found)
}

/// The faces reached from the thread wall `from` of `body` across edges, through walls swept by
/// its `motion` and cylinders about its axis.
fn side(body: &Brep, from: FaceId, motion: &ScrewMotion, slack: Slack) -> Result<BTreeSet<FaceId>> {
    let (mut found, mut todo) = (BTreeSet::from([from]), vec![from]);
    while let Some(f) = todo.pop() {
        for g in beside(body, f)? {
            let Some(surface) = body.face(g)?.surface.as_ref() else {
                continue;
            };
            let of_it = if surface.kept_sweep().is_some() {
                family::same_motion(screw(body, g)?, Some(motion))
            } else {
                round(body, g, (motion.origin(), motion.axis()), slack)?
                    .is_some_and(|r| r.rate == 0.0)
            };
            if of_it && found.insert(g) {
                todo.push(g);
            }
        }
    }
    Ok(found)
}

/// The two ends of the thread whose walls and lands are `side`, about the axis at `origin`, and
/// the faces that close its free ones; `None` where it ends on anything else.
fn ends(
    body: &Brep,
    side: &BTreeSet<FaceId>,
    (origin, axis): (Vec3, Vec3),
    slack: Slack,
) -> Result<Option<Ends>> {
    let mut next: BTreeSet<FaceId> = BTreeSet::new();
    for &f in side {
        next.extend(beside(body, f)?.difference(side));
    }
    // the pieces the groove leaves of the chamfers, each by the end it narrows towards
    let mut chamfers: [Vec<Round>; 2] = [Vec::new(), Vec::new()];
    for &f in &next.clone() {
        if plane(body, f)?.is_some() {
            continue;
        }
        let Some(chamfer) = round(body, f, (origin, axis), slack)?.filter(|c| c.rate != 0.0) else {
            return Ok(None);
        };
        let [low, high] = &mut chamfers;
        (if chamfer.rate > 0.0 { low } else { high }).push(chamfer);
        next.extend(beside(body, f)?.difference(side));
    }
    let of_a_chamfer = |f| chamfers.iter().flatten().any(|c| c.face == f);
    let mut found = Vec::new();
    for &f in next.iter().filter(|&&f| !of_a_chamfer(f)) {
        let Some(p) = plane(body, f)? else {
            return Ok(None);
        };
        if slack.leaves(p.normal, axis) {
            return Ok(None);
        }
        found.push((f, axis.dot(p.origin - origin), p.normal.dot(axis)));
    }
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    let &[low, high] = found.as_slice() else {
        return Ok(None);
    };
    if high.1 - low.1 <= body.tolerance() || low.2 > 0.0 && high.2 < 0.0 {
        return Ok(None);
    }
    let mut closing = BTreeMap::new();
    let mut made = Vec::new();
    let of = [(low, -1.0, 2), (high, 1.0, 3)];
    for (((face, height, facing), out, label), pieces) in of.into_iter().zip(&chamfers) {
        let foot = facing * out < 0.0;
        let chamfer = pieces.first().copied();
        let own = |g: FaceId| side.contains(&g) || pieces.iter().any(|c| c.face == g);
        for piece in pieces {
            // one cone, between the thread and this cap
            let same = chamfer.is_some_and(|c| {
                let off = |h: f64| ((piece.rate - c.rate) * h + piece.radius - c.radius).abs();
                off(low.1).max(off(high.1)) <= slack.off
            });
            let between = |g: FaceId| own(g) || g == face;
            if foot || !same || !beside(body, piece.face)?.into_iter().all(between) {
                return Ok(None);
            }
            closing.insert(piece.face, label);
        }
        if !foot {
            // a cap joins the thread and its chamfer only
            if !beside(body, face)?.into_iter().all(own) {
                return Ok(None);
            }
            closing.insert(face, label);
        }
        made.push(End {
            face,
            height,
            foot,
            chamfer,
        });
    }
    let &[low, high] = made.as_slice() else {
        return Ok(None);
    };
    Ok(Some(Ends { low, high, closing }))
}

/// Face `f` of `body` where it lies on a cone or a cylinder about the axis at `origin`.
fn round(
    body: &Brep,
    f: FaceId,
    (origin, axis): (Vec3, Vec3),
    slack: Slack,
) -> Result<Option<Round>> {
    use crate::surface::implicit::{AnalyticSupport, Implicit};
    let surface = body.face(f)?.surface.as_ref();
    let Some(Implicit::Cone {
        origin: at,
        axis: along,
        radius,
        tan_angle,
    }) = surface.and_then(AnalyticSupport::of).map(|s| s.implicit())
    else {
        return Ok(None);
    };
    let off = (at - origin).cross(axis).length();
    if slack.leaves(along, axis) || off > slack.off {
        return Ok(None);
    }
    let rate = tan_angle * along.dot(axis);
    Ok(Some(Round {
        face: f,
        radius: radius - rate * axis.dot(at - origin),
        rate,
    }))
}

impl Core {
    /// The core as a solid that carries the attributes of the thread's root and caps.
    fn solid(&self, k: &mut Kernel, body: &Brep, slack: Slack) -> Result<Brep> {
        // where each chamfer reaches the root's radius, if it does before its cap
        let cut = |end: &End, out: f64| {
            end.chamfer.and_then(|c| {
                let top = c.radius + c.rate * end.height;
                let from = (self.radius - c.radius) / c.rate;
                let inside = (end.height - from) * out > body.tolerance();
                (inside && top > 0.0).then_some((c, from, top))
            })
        };
        let (low, high) = (cut(&self.low, -1.0), cut(&self.high, 1.0));
        let from = low.map_or(self.low.height, |c| c.1);
        let to = high.map_or(self.high.height, |c| c.1);
        let frame = |height: f64| {
            Axis2Placement::new(
                self.origin + self.axis * height,
                self.radial,
                self.axis.cross(self.radial),
            )
        };
        let mut core = create_cylinder_on(k, &frame(from), self.radius, to - from)?;
        let ends = [
            low.map(|(_, to, top)| (self.low.height, to, top, self.radius)),
            high.map(|(_, from, top)| (from, self.high.height, self.radius, top)),
        ];
        for (from, to, base, top) in ends.into_iter().flatten() {
            let mut cone = create_cone(k, Point3::new(0.0, 0.0, 0.0), base, top, to - from)?;
            bp5::transform(k, &mut cone, &frame(from), None, false)?;
            core = as_it_came(k, |k| privately(k, |k| boolean_union(k, core, cone)))?;
        }
        bp2::set_tolerance(k, &mut core, body.tolerance(), false, true)?;
        let mut pairs = Vec::new();
        for f in bp1::faces(&core, None)? {
            let from = match plane(&core, f)? {
                Some(cap) if cap.normal.dot(self.axis) < 0.0 => self.low.face,
                Some(_) => self.high.face,
                None => match round(&core, f, (self.origin, self.axis), slack)?
                    .map_or(0.0, |r| r.rate)
                {
                    rate if rate > 0.0 => self.low.chamfer.map_or(self.root, |c| c.face),
                    rate if rate < 0.0 => self.high.chamfer.map_or(self.root, |c| c.face),
                    _ => self.root,
                },
            };
            pairs.push((EntityRef::Face(from), EntityRef::Face(f)));
        }
        copy_local_sweep_attributes(k, body, &pairs, &mut core)?;
        core.refresh_cached_topology();
        Ok(core)
    }
}

/// Reads the thread of `body` whose walls and lands are `side` (module docs) and proves that the
/// body's inset by `t` keeps nothing of it.
fn consumed(
    k: &Kernel,
    body: &Brep,
    side: &BTreeSet<FaceId>,
    t: f64,
    slack: Slack,
) -> Result<Option<Core>> {
    let faces: Vec<FaceId> = side.iter().copied().collect();
    let Some(motion) = family::edited_motion(body, &faces)? else {
        return Ok(None);
    };
    let (origin, axis) = (motion.origin(), motion.axis());
    let Some(Ends { low, high, closing }) = ends(body, side, (origin, axis), slack)? else {
        return Ok(None);
    };
    let mut walls: Vec<(FaceId, Surface)> = Vec::new();
    let mut lands: Vec<Round> = Vec::new();
    for &id in &faces {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        if surface.kept_sweep().is_some() {
            walls.push((id, surface.clone()));
            continue;
        }
        // a land of the thread faces away from its axis; one that faces it bounds a bore or the
        // inside of a coil
        let Some((at, normal)) = outward_normal(k, body, id)? else {
            return Ok(None);
        };
        let out = at - origin;
        if normal.dot(out - axis * axis.dot(out)) <= 0.0 {
            return Ok(None);
        }
        lands.extend(round(body, id, (origin, axis), slack)?);
    }
    lands.sort_by(|a, b| a.radius.total_cmp(&b.radius));
    let (Some(root), Some(crest)) = (lands.first().copied(), lands.last().copied()) else {
        return Ok(None);
    };
    let mut labels = closing.clone();
    labels.extend([(low.face, 2), (high.face, 3)]);
    for land in &lands {
        let outer = land.radius - root.radius > slack.off;
        labels.insert(land.face, usize::from(outer));
        if outer && crest.radius - land.radius > slack.off {
            return Ok(None);
        }
    }
    if crest.radius - root.radius <= slack.off {
        return Ok(None);
    }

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
    let mut faced = Vec::new();
    for (family, (points, before, after)) in families.iter().zip(sections) {
        let &(id, ..) = family.first()?;
        let Some((_, normal)) = outward_normal(k, body, id)? else {
            return Ok(None);
        };
        faced.push(Flank {
            points,
            up: normal.dot(axis) > 0.0,
            // the solid's outward side of the source is where the inset does not move it
            out: if after > before { -before } else { before },
        });
    }
    let &[one, two] = faced.as_slice() else {
        return Ok(None);
    };
    let radial =
        if let Some(radial) = none_of_the_ridge(motion, [one, two], root.radius, t, slack.off)? {
            radial
        } else {
            let lands: Vec<FaceId> = lands.iter().map(|l| l.face).collect();
            let Some(radial) = closed_at_the_root(k, body, motion, &lands, sections, t, slack.off)?
            else {
                return Ok(None);
            };
            radial
        };
    Ok(Some(Core {
        origin,
        axis,
        radial,
        radius: root.radius,
        root: root.face,
        low,
        high,
        faces: side.iter().chain(closing.keys()).copied().collect(),
    }))
}

/// Whether the flanks `sections` of the thread of `motion` between the lands `lands` of `body`
/// have crossed at the sunk root land after an inset by `t`, by the certificate for moved threads
/// ([`Band::closed_at_inner_land`]): the unit vector towards their lines where they have. It
/// takes a thread about a coordinate axis, and no wall that comes near the axis.
fn closed_at_the_root(
    k: &Kernel,
    body: &Brep,
    motion: &ScrewMotion,
    lands: &[FaceId],
    sections: [Wall; 2],
    t: f64,
    slack: f64,
) -> Result<Option<Vec3>> {
    let (origin, axis) = (motion.origin(), motion.axis());
    let mut moved = Vec::new();
    for &id in lands {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let SurfaceKind::Cone(cone) = surface.kind_with_nurb(k)? else {
            return Ok(None);
        };
        let Some(band) = parallel_cylinder_band(cone, origin, axis, slack)? else {
            return Ok(None);
        };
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
        moved.push(Land {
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
    let (groups, _) = group_lands(moved);
    let [inner, outer] = groups.as_slice() else {
        return Ok(None);
    };
    let [([p, q], ..), ([r, s], ..)] = sections;
    let Some((radial, [away, _])) = screw_meridian(origin, axis, &[p, q, r, s]) else {
        return Ok(None);
    };
    let radii = [inner.radius, outer.radius];
    let band = section_band(k, motion, sections, radii, (radial, away))?;
    Ok(band.closed_at_inner_land(1.0)?.then_some(radial))
}

/// A flank of a thread, swept from a straight line in a plane through the screw axis.
#[derive(Clone, Copy)]
struct Flank {
    points: [Vec3; 2],
    /// Whether it faces along the axis.
    up: bool,
    /// How far outwards of the line's sweep it lies.
    out: f64,
}

/// Whether nothing of the ridge between the flanks `flanks` of a thread of `motion` lies a wall
/// `t` behind both and outside the sunk root land, of radius `root - t`: a unit vector square to
/// the axis, towards the flanks' lines, where that is so. `slack` bounds how far the body's
/// surfaces may lie from the ones read.
///
/// **Proof.** Let a point `p` be `t` behind both flanks at a radius over `root - t`. In the half
/// plane from the axis through `p` the flanks are two lines: with `g` the ridge's width at the
/// root's radius and `m` the slope at which each closes in outwards, the ridge there is
/// `g - (m1 + m2) (radius - root)` high at the radius of `p`. No point of either line is nearer
/// to `p` than `t`, so `p` is `t sqrt(1 + m^2)` from each along the axis at least, and where
/// `m1 + m2 >= 0` the ridge is `g + (m1 + m2) t` high there at most. So there is no such point
/// where `g < t (sqrt(1 + m1^2) - m1 + sqrt(1 + m2^2) - m2)`; and as each bracket is positive,
/// there is none for a thicker wall either.
fn none_of_the_ridge(
    motion: &ScrewMotion,
    flanks: [Flank; 2],
    root: f64,
    t: f64,
    slack: f64,
) -> Result<Option<Vec3>> {
    let (origin, axis, pitch) = (motion.origin(), motion.axis(), motion.pitch().abs());
    let [Flank {
        points: [first, _], ..
    }, _] = flanks;
    let from = first - origin;
    let radial = (from - axis * axis.dot(from)).unitize()?;
    let across = axis.cross(radial);
    let mut top = None;
    let mut bottom = None;
    // what misses the plane of the first line by `slack` is that far along the helix there
    let mut error = 0.0;
    for flank in flanks {
        let [a, b] = flank.points.map(|p| p - origin);
        let [ra, rb] = [a, b].map(|p| p.dot(radial));
        if [a, b].iter().any(|p| p.dot(across).abs() > slack) || ra.min(rb) <= slack {
            return Ok(None);
        }
        if (rb - ra).abs() <= 1e3 * slack {
            return Ok(None);
        }
        let slope = (axis.dot(b) - axis.dot(a)) / (rb - ra);
        let height = axis.dot(a) + slope * (root - ra);
        let closes = if flank.up { -slope } else { slope };
        error += slack * (8.0 + 8.0 * slope.abs() + pitch / ra.min(rb));
        let taken = (t - flank.out) * (1.0 + slope * slope).sqrt();
        let side = if flank.up { &mut top } else { &mut bottom };
        if t <= flank.out || side.replace((height, closes, taken)).is_some() {
            return Ok(None);
        }
    }
    let (Some((top, m1, one)), Some((bottom, m2, two))) = (top, bottom) else {
        return Ok(None);
    };
    let width = (top - bottom).rem_euclid(pitch);
    let narrows = m1 + m2 >= 0.0 && width > error;
    Ok((narrows && width + (m1 + m2) * t + error < one + two).then_some(radial))
}
