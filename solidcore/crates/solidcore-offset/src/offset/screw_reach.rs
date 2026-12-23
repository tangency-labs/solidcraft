//! B-rep recognition for the interval certificate of a finite screw thread.

mod cell;
mod cone_end;
mod family;
mod radial_end;
mod round_end;
pub(in crate::offset) use round_end::cap_contact;
pub(super) mod rounded_seam;
mod thread_extent;

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::surface::cone::Cone;
use crate::surface::plane::Plane;
use crate::surface::procedural_sweep::section_order::{
    cap_axial_motion, cap_box_parameters, cap_disk_parameters, cap_slab, parallel_cylinder_band,
    plane_clears_thread, screw_meridian, slab_cylinder_band, unit_screw_axis, Affine, Band, Flank,
};
use crate::surface::procedural_sweep::ScrewAxialLift;
use crate::surface::procedural_sweep::{
    screw_offset::ScrewOffsetSection, ProceduralSweep, ScrewMotion,
};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, FaceId};
use solidcore_kernel::blend::fillet_section::interval::box3::{boxed, dot, norm, subtract, Box3};
use solidcore_kernel::blend::fillet_section::interval::Ivl;
use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::TAU,
};

const ORDER_LOST: &str = "offset::screw_reach::section_order";

/// Preserve a proved loss of flank ordering and errors that stop computation.
pub(super) fn refuses_move(error: &SolidError) -> bool {
    error.is_unported_or_cancelled() || error.operation() == ORDER_LOST
}

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input("offset::screw_reach", reason)
}

/// How far a periodic thread operation extends each face's surface
/// ([`thread_extension_reach`]): one common length, an end cap's own longer margin
/// where its stored support stops short of the thread's radial disk, and the turns
/// a screw wall's support is continued by where its stored turns stop short of the
/// meetings at the caps.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadReach {
    /// The certified reach every surface is extended by.
    pub reach: f64,
    /// The end caps that need more, each with its margin (at least `reach`).
    pub caps: Vec<(FaceId, f64)>,
    /// The angle, radians, a screw wall's support is continued past its stations by,
    /// beyond `reach`: how far the moved sections' meetings with the caps lie past the
    /// turns the walls' stored supports cover. A screw wall is the same surface along its
    /// turns, so it is continued along them by this angle, not by a length that would
    /// carry its profile as far.
    pub turns: f64,
}

impl ThreadReach {
    /// The margin the surface of original face `face` is extended by.
    pub(crate) fn margin(&self, face: FaceId) -> f64 {
        self.caps
            .iter()
            .find(|(id, _)| *id == face)
            .map_or(self.reach, |(_, m)| m.max(self.reach))
    }
}

/// A prepared exact offset of screw flanks. Rebuild the companion flank's
/// support on its original section so both sides of a shared land have
/// compatible edge geometry through the operation.
pub(crate) fn prepare_offset(
    k: &Kernel,
    body: &Brep,
    selected: &[FaceId],
    distance: f64,
    ordinary_offset: impl Fn(FaceId) -> Result<Surface>,
) -> Result<Option<Vec<(FaceId, Surface)>>> {
    // Inspect the rest of the body only after finding a selected screw family.
    let Some(motion) = family::edited_motion(body, selected)? else {
        return Ok(None);
    };
    let all = crate::topology::brep::p1::faces(body, None)?;
    let mut sources = Vec::new();
    let mut supports = Vec::new();
    let mut rounds = Vec::new();
    for &id in &all {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let moves = selected.contains(&id);
        if surface.kept_sweep().is_none() {
            if moves {
                match surface.kind_with_nurb(k)? {
                    // a cone is one of the thread's ends or refused by the reach below
                    SurfaceKind::Plane(_) | SurfaceKind::Cone(_) => {}
                    _ => {
                        if crate::surface::procedural_blend::exact::circle_round_torus(surface)?
                            .is_none()
                        {
                            return Ok(None);
                        }
                        rounds.push(id);
                        continue;
                    }
                }
                supports.push(id);
            }
            continue;
        }
        if !family::same_motion(
            surface.kept_sweep().and_then(ProceduralSweep::screw),
            Some(motion),
        ) {
            if moves {
                return Ok(None);
            }
            continue;
        }
        let Some(definition) = crate::sweep::screw::verified_screw_definition(k, surface)? else {
            return Ok(None);
        };
        let (a, b, _) = definition.definition_map();
        if definition.affine_screw_source()?.is_none() || a != [0.0, 0.0] || b != [1.0, 1.0] {
            return Ok(None);
        }
        let Some(signed) = outward_distance(body, id, distance)? else {
            return Ok(None);
        };
        sources.push((id, definition, if moves { signed } else { 0.0 }));
    }
    let Some((_, common, _)) = sources.iter().find(|(id, _, _)| selected.contains(id)) else {
        return Ok(None);
    };
    if sources.len() < 2
        || sources
            .iter()
            .any(|(_, definition, _)| !family::same_motion(definition.screw(), common.screw()))
    {
        return Ok(None);
    }
    let Some(axis) = common.screw().map(ScrewMotion::axis) else {
        return Ok(None);
    };
    // Restrict the compact representation to flanks adjoining a slanted cylinder.
    // The usual axis-aligned thread keeps the same stored result net.
    let mut flank_edges = BTreeSet::new();
    for (face, _, _) in &sources {
        flank_edges.extend(face_edges(body, *face)?);
    }
    let mut lift = ScrewAxialLift::Quadratic;
    for &face in &all {
        let Some(surface) = body.face(face)?.surface.as_ref() else {
            return Ok(None);
        };
        let SurfaceKind::Cone(cone) = surface.kind() else {
            continue;
        };
        if cone.is_cylinder()
            && cone.canonical().origin.z_axis().cross(axis) != Vec3::ZERO
            && face_edges(body, face)?
                .iter()
                .any(|edge| flank_edges.contains(edge))
        {
            lift = ScrewAxialLift::Cubic;
            break;
        }
    }
    let fit_flanks = |lift| {
        sources
            .iter()
            .map(|&(id, definition, signed)| {
                let fitted = crate::sweep::screw::offset_screw_support_with_lift(
                    k,
                    definition,
                    signed,
                    body.tolerance() * 0.5,
                    lift,
                )?;
                Ok((id, fitted))
            })
            .collect::<Result<Vec<_>>>()
    };
    let mut replacements = match fit_flanks(lift) {
        Err(err)
            if lift == ScrewAxialLift::Cubic
                && !err.is_unported_or_cancelled()
                && !err.is_defect() =>
        {
            fit_flanks(ScrewAxialLift::Quadratic)?
        }
        fitted => fitted?,
    };
    for id in supports {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let replacement = match surface.kind_with_nurb(k)? {
            SurfaceKind::Plane(plane) => {
                let Some(signed) = outward_distance(body, id, distance)? else {
                    return Ok(None);
                };
                Surface::from(plane.offset_preserving_frame(signed)?)
            }
            _ => ordinary_offset(id)?,
        };
        replacements.push((id, replacement));
    }
    for id in rounds {
        let Some(end) = round_end::terminal_round(k, body, id, axis)? else {
            return Ok(None);
        };
        if !end.members.iter().all(|face| selected.contains(face)) {
            return Ok(None);
        }
        let Some(old_cap) = body.face(end.cap)?.surface.as_ref() else {
            return Ok(None);
        };
        let new_cap = replacements
            .iter()
            .find(|(face, _)| *face == end.cap)
            .map_or(old_cap, |(_, surface)| surface);
        let (SurfaceKind::Plane(old_cap), SurfaceKind::Plane(new_cap)) =
            (old_cap.kind_with_nurb(k)?, new_cap.kind_with_nurb(k)?)
        else {
            return Ok(None);
        };
        let Some(round) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let Some(signed) = outward_distance(body, id, distance)? else {
            return Ok(None);
        };
        let Some(offset) = round_end::offset_on_cap(
            k,
            round,
            [old_cap.position(), new_cap.position()],
            axis,
            signed,
            body.tolerance(),
        )?
        else {
            return Ok(None);
        };
        replacements.push((id, offset));
    }
    let all_surfaces = all
        .iter()
        .map(|&id| {
            if let Some((_, replacement)) = replacements.iter().find(|(f, _)| *f == id) {
                Ok(replacement.clone())
            } else {
                body.face(id)?
                    .surface
                    .clone()
                    .ok_or_else(|| bad("a thread body face has no surface"))
            }
        })
        .collect::<Result<Vec<_>>>()?;
    if thread_extension_reach(k, body, &all, &all_surfaces, selected)?.is_none() {
        return Ok(None);
    }
    Ok(Some(replacements))
}

/// Whether the faces `moved` hold a screw flank and a cone, no cylinder, that share an edge: a
/// thread ending on a conical chamfer. A cone away from every moved flank is no thread's end.
pub(super) fn moves_a_conical_end(k: &Kernel, body: &Brep, moved: &[FaceId]) -> Result<bool> {
    let mut flank_edges = BTreeSet::new();
    let mut others = Vec::new();
    for &id in moved {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            continue;
        };
        if surface
            .kept_sweep()
            .and_then(ProceduralSweep::screw)
            .is_some()
        {
            flank_edges.extend(face_edges(body, id)?);
        } else {
            others.push((id, surface));
        }
    }
    if flank_edges.is_empty() {
        return Ok(false);
    }
    for (id, surface) in others {
        if matches!(surface.kind_with_nurb(k)?, SurfaceKind::Cone(c) if !c.is_cylinder())
            && face_edges(body, id)?
                .iter()
                .any(|edge| flank_edges.contains(edge))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Convert the requested solid-normal distance to the stored surface normal.
fn outward_distance(body: &Brep, id: FaceId, distance: f64) -> Result<Option<f64>> {
    let Some(fu) = crate::topology::face::p2::outer_faceuse(body, id)? else {
        return Ok(None);
    };
    let opposite = body.faceuse(fu)?.orientation
        == crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Opposite;
    Ok(Some(if opposite { -distance } else { distance }))
}

struct Land {
    face: FaceId,
    nominal: [f64; 2],
    radius: Affine,
    radius_by_angle: f64,
    radius_by_height: f64,
}

struct LandGroup {
    nominal: [f64; 2],
    common_radius: Ivl,
    radius: Affine,
    radius_by_angle: f64,
    radius_by_height: f64,
}

/// A stationary land may have been reconstructed as several almost identical
/// cylinders. Group their radial enclosures and prove the thread over the whole
/// hull. Overlap does not identify their surfaces: the boundary must still
/// have the four topological chains and the two radial bands must stay disjoint.
fn group_lands(mut lands: Vec<Land>) -> (Vec<LandGroup>, BTreeMap<FaceId, usize>) {
    lands.sort_by(|a, b| a.radius.origin.lo.total_cmp(&b.radius.origin.lo));
    let mut groups: Vec<LandGroup> = Vec::new();
    let mut labels = BTreeMap::new();
    for land in lands {
        let label = groups.len().saturating_sub(1);
        if let Some(group) = groups.last_mut() {
            let common = Ivl {
                lo: group.common_radius.lo.max(land.radius.origin.lo),
                hi: group.common_radius.hi.min(land.radius.origin.hi),
            };
            let stationary =
                group.nominal[0] == group.nominal[1] && land.nominal[0] == land.nominal[1];
            if group.nominal == land.nominal || (stationary && common.lo <= common.hi) {
                group.common_radius = common;
                group.radius.origin = group.radius.origin.hull(land.radius.origin);
                group.radius.rate = group.radius.rate.hull(land.radius.rate);
                group.radius_by_angle = group.radius_by_angle.max(land.radius_by_angle);
                group.radius_by_height = group.radius_by_height.max(land.radius_by_height);
                labels.insert(land.face, label);
                continue;
            }
        }
        labels.insert(land.face, groups.len());
        groups.push(LandGroup {
            nominal: land.nominal,
            common_radius: land.radius.origin,
            radius: land.radius,
            radius_by_angle: land.radius_by_angle,
            radius_by_height: land.radius_by_height,
        });
    }
    (groups, labels)
}

struct CylinderSupport<'a> {
    id: FaceId,
    old: &'a Cone,
    new: &'a Cone,
    adjacent: bool,
}

impl CylinderSupport<'_> {
    fn nominal(&self) -> [f64; 2] {
        [self.old.canonical().radius, self.new.canonical().radius]
    }
}

/// A trial radial disk defines a finite height window between both moving
/// caps. A slanted support is admissible only if its enclosed intersection
/// stays inside that same disk throughout the window and the entire move.
struct CylinderWindow {
    radius: f64,
    height: Ivl,
}

impl CylinderWindow {
    fn between_caps(
        cylinders: &[CylinderSupport<'_>],
        planes: &[(&Plane, &Plane)],
        round: Option<&round_end::RoundMotion>,
        motion: &ScrewMotion,
    ) -> Option<Self> {
        let [(a0, a1), (b0, b1)] = planes else {
            return None;
        };
        let largest_land = cylinders
            .iter()
            .filter(|land| land.adjacent)
            .flat_map(CylinderSupport::nominal)
            .fold(0.0, f64::max);
        let radius = largest_land * 2.0;
        if !radius.is_finite() || radius <= 0.0 {
            return None;
        }
        let rise = Ivl::from(motion.pitch()) / Ivl::checked(TAU, TAU);
        let range = |plane: &Plane| {
            cap_slab(
                plane.position(),
                motion.origin(),
                motion.axis(),
                rise,
                radius,
            )
            .ok()
        };
        let height = range(a0)?
            .hull(range(a1)?)
            .hull(range(b0)?)
            .hull(range(b1)?);
        let height = round.map_or(height, |round| height.hull(round.slab()));
        Some(Self { radius, height })
    }

    fn enclose(&self, support: &CylinderSupport<'_>, motion: &ScrewMotion) -> Option<Land> {
        let placement = support.old.canonical().origin;
        let [before, after] = support.nominal().map(Ivl::from);
        let band =
            |r| slab_cylinder_band(&placement, motion.origin(), motion.axis(), self.height, r);
        let initial = band(before)?;
        let moving = band(before.hull(after))?;
        if moving.radius.hi >= self.radius {
            return None;
        }
        Some(Land {
            face: support.id,
            nominal: support.nominal(),
            radius: Affine {
                origin: initial.radius,
                rate: if before == after {
                    Ivl::from(0.0)
                } else {
                    (after - before) * moving.radius_by_cylinder_radius
                },
            },
            radius_by_angle: moving.radius_by_angle,
            radius_by_height: moving.radius_by_height,
        })
    }
}

/// A common periodic thread operation supplies its geometric reach, rather than
/// interpreting the body's bounding sphere as a displacement. The class consists
/// of two retained affine screw sections, their cylindrical lands, and
/// two transverse end planes, each reached directly, over a circular
/// round or over a conical chamfer. Segmented land faces are grouped by their
/// literal canonical radius; all their actual placement scales are enclosed.
///
/// # Errors
/// Invalid B-rep data or a recognized thread whose reach cannot be certified.
pub fn thread_extension_reach(
    k: &Kernel,
    body: &Brep,
    faces: &[FaceId],
    replacements: &[Surface],
    moved: &[FaceId],
) -> Result<Option<ThreadReach>> {
    if faces.len() != replacements.len() {
        return Err(bad("thread replacement count does not match its face list"));
    }
    let Some(edited) = family::edited_motion(body, moved)? else {
        return Ok(None);
    };
    let Some(families) = family::collect(k, body, faces, replacements, edited)? else {
        return Ok(None);
    };
    let [family_a, family_b] = families.as_slice() else {
        return Ok(None);
    };
    let first = family_a.first()?;
    let second = family_b.first()?;
    if first.1.normal_offset_source().is_none() && second.1.normal_offset_source().is_none() {
        return Ok(None);
    }
    let Some(motion) = first.1.screw() else {
        return Ok(None);
    };
    if !family::same_motion(second.1.screw(), Some(motion)) {
        return Ok(None);
    }
    let origin = motion.origin();
    let axis = motion.axis();
    let axial = unit_screw_axis(axis)?;
    let [a, b] = first.2 .0;
    let [c, d] = second.2 .0;
    let Some((radial, transverse)) = screw_meridian(origin, axis, &[a, b, c, d]) else {
        return Ok(None);
    };
    let mut adjoining = BTreeSet::new();
    for wall in families.iter().flat_map(|family| &family.members) {
        adjoining.extend(face_edges(body, wall.0)?);
    }
    let mut round: Option<(FaceId, BTreeSet<FaceId>, round_end::RoundMotion)> = None;
    for (&id, replacement) in faces.iter().zip(replacements) {
        if !face_edges(body, id)?
            .iter()
            .any(|edge| adjoining.contains(edge))
        {
            continue;
        }
        let Some(terminal) = round_end::terminal_round(k, body, id, axis)? else {
            continue;
        };
        if let Some((cap, members, _)) = &round {
            if *cap != terminal.cap || !members.contains(&id) {
                return Ok(None);
            }
            continue;
        }
        let Some(old) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let Some(motion) = round_end::RoundMotion::from_surfaces(
            k,
            old,
            replacement,
            origin,
            axis,
            body.tolerance(),
        )?
        else {
            return Ok(None);
        };
        let target = crate::surface::procedural_blend::exact::circle_round_torus(replacement)?;
        for &piece in &terminal.members {
            let Some(other) = faces
                .iter()
                .position(|&face| face == piece)
                .and_then(|i| replacements.get(i))
            else {
                return Ok(None);
            };
            if crate::surface::procedural_blend::exact::circle_round_torus(other)? != target {
                return Ok(None);
            }
        }
        round = Some((terminal.cap, terminal.members.into_iter().collect(), motion));
    }
    let rise = Ivl::from(motion.pitch()) / Ivl::checked(TAU, TAU);
    let mut cones: Vec<cone_end::ConeEnd> = Vec::new();
    for &id in faces {
        if cones.iter().any(|end| end.members.contains(&id))
            || !face_edges(body, id)?.iter().any(|e| adjoining.contains(e))
        {
            continue;
        }
        cones.extend(cone_end::conical_end(
            k,
            body,
            id,
            faces,
            replacements,
            [origin, axis],
            rise,
        )?);
    }
    let mut cylinders = Vec::new();
    let mut planes = Vec::new();
    let mut outside_planes = Vec::new();
    let mut cap_ids = Vec::new();
    let mut outside_faces = Vec::new();
    for (&id, new) in faces.iter().zip(replacements) {
        if family::same_motion(
            new.kept_sweep().and_then(ProceduralSweep::screw),
            Some(edited),
        ) || round
            .as_ref()
            .is_some_and(|(_, members, _)| members.contains(&id))
            || cones.iter().any(|end| end.members.contains(&id))
        {
            continue;
        }
        let old = body
            .face(id)?
            .surface
            .as_ref()
            .ok_or_else(|| bad("thread face has no surface"))?;
        let adjacent = face_edges(body, id)?.iter().any(|e| adjoining.contains(e));
        let fixed_outside = !adjacent && !moved.contains(&id);
        match (old.kind_with_nurb(k)?, new.kind_with_nurb(k)?) {
            (SurfaceKind::Cone(old), SurfaceKind::Cone(new)) => {
                let a = old.canonical();
                let b = new.canonical();
                if a.origin != b.origin || a.semi_angle_deg != 0.0 || b.semi_angle_deg != 0.0 {
                    if fixed_outside {
                        outside_faces.push(id);
                        continue;
                    }
                    return Ok(None);
                }
                // Radius can change while the axis and both parameter charts stay fixed.
                if a.swap_uv != b.swap_uv
                    || a.inside_out != b.inside_out
                    || old.rev().step_uv_domain() != new.rev().step_uv_domain()
                    || old.rev().base().natural_uv_domain() != new.rev().base().natural_uv_domain()
                {
                    return Ok(None);
                }
                cylinders.push(CylinderSupport {
                    id,
                    old,
                    new,
                    adjacent,
                });
            }
            (SurfaceKind::Plane(old), SurfaceKind::Plane(new)) => {
                let old_position = old.position();
                let new_position = new.position();
                if old_position.x_axis() != new_position.x_axis()
                    || old_position.y_axis() != new_position.y_axis()
                    || old.uv_scale() != new.uv_scale()
                {
                    return Ok(None);
                }
                if adjacent
                    || round.as_ref().is_some_and(|(cap, _, _)| *cap == id)
                    || cones.iter().any(|end| end.cap == id)
                {
                    planes.push((old, new));
                    cap_ids.push(id);
                } else {
                    if old_position != new_position {
                        return Ok(None);
                    }
                    outside_planes.push((id, new));
                }
            }
            _ if fixed_outside => outside_faces.push(id),
            _ => return Ok(None),
        }
    }
    let mut lands = Vec::new();
    let mut outside = Vec::new();
    let mut window = None;
    for support in &cylinders {
        let CylinderSupport {
            id,
            old,
            new,
            adjacent,
        } = *support;
        let centre_budget = body.tolerance() * 1e-3;
        let nominal = support.nominal();
        let land = match (
            parallel_cylinder_band(old, origin, axis, centre_budget)?,
            parallel_cylinder_band(new, origin, axis, centre_budget)?,
        ) {
            (Some(before), Some(after)) => {
                let rate = if nominal[0] == nominal[1] {
                    Ivl::from(0.0)
                } else {
                    let gain = before.radius_by_circle.hull(after.radius_by_circle);
                    (after.circle_radius - before.circle_radius) * gain
                };
                Land {
                    face: id,
                    nominal,
                    radius: Affine {
                        origin: before.radius,
                        rate,
                    },
                    radius_by_angle: before.radius_by_angle.max(after.radius_by_angle),
                    radius_by_height: 0.0,
                }
            }
            _ if !adjacent && !moved.contains(&id) => {
                outside_faces.push(id);
                continue;
            }
            _ if adjacent => {
                if window.is_none() {
                    window = CylinderWindow::between_caps(
                        &cylinders,
                        &planes,
                        round.as_ref().map(|(_, _, round)| round),
                        motion,
                    );
                }
                let Some(land) = window
                    .as_ref()
                    .and_then(|window| window.enclose(support, motion))
                else {
                    return Ok(None);
                };
                land
            }
            _ => return Ok(None),
        };
        let Some(polar) = new.rev().polar_curve() else {
            return Ok(None);
        };
        let domain = polar.canonical().domain;
        if domain.max() - domain.min() != 360.0 {
            return Ok(None);
        }
        if adjacent {
            lands.push(land);
        } else {
            outside.push((id, land.radius));
        }
    }
    let (groups, mut labels) = group_lands(lands);
    let [inner, outer] = groups.as_slice() else {
        return Ok(None);
    };
    let (lower, upper) = (inner.radius, outer.radius);
    let [(old_cap_a, cap_a), (old_cap_b, cap_b)] = planes.as_slice() else {
        return Ok(None);
    };
    let &[cap_a_id, cap_b_id] = cap_ids.as_slice() else {
        return Ok(None);
    };
    for (label, &id) in cap_ids.iter().enumerate() {
        labels.insert(id, label + 2);
        if let Some((_, members, _)) = round.as_ref().filter(|(cap, _, _)| *cap == id) {
            for &member in members {
                labels.insert(member, label + 2);
            }
        }
        for end in cones.iter().filter(|end| end.cap == id) {
            for &member in &end.members {
                labels.insert(member, label + 2);
            }
        }
    }
    // A land leaning off the axis is only bounded between two end planes.
    if window.is_some() && !cones.is_empty() {
        return Ok(None);
    }
    for family in &families {
        let members: Vec<_> = family.members.iter().map(|wall| wall.0).collect();
        cell::four_chains(body, &members, &labels)?;
    }
    let radii = [lower, upper];
    let family = Ivl::new(0.0, 1.0);
    if !upper.stays_above(lower, family) {
        return Err(bad(
            "thread cylindrical lands are not proved radially ordered",
        ));
    }
    for &(id, radius) in &outside {
        if !(lower.stays_above(radius, family) || radius.stays_above(upper, family)) {
            // The face-box check reads the old body, so it only proves
            // clearance for a cylinder that remains fixed during the edit.
            if moved.contains(&id) {
                return Ok(None);
            }
            outside_faces.push(id);
        }
    }
    let flanks = [first, second].map(|wall| -> Result<Flank> {
        let ([a, b], _, d0) = wall.2;
        let d1 = wall.3 .2;
        Ok(Flank {
            section: ScrewOffsetSection::new(a, b, motion, d1)?,
            radius: Affine {
                origin: dot(
                    subtract(boxed(a.to_array()), boxed(origin.to_array())),
                    transverse[0],
                ),
                rate: dot(
                    subtract(boxed(b.to_array()), boxed(a.to_array())),
                    transverse[0],
                ),
            },
            distance: Affine {
                origin: Ivl::from(d0),
                rate: Ivl::from(d1) - Ivl::from(d0),
            },
            radial,
            cancel: k.cancel_token().cloned(),
        })
    });
    let [a, b] = flanks;
    let mut band = Band {
        flanks: [a?, b?],
        radii,
        pitch: motion.pitch().abs(),
        winding: 0,
        cancel: k.cancel_token().cloned(),
    };
    let pad = band.displacement();
    let [a, b] = &band.flanks;
    let x = a.domain(radii, family, pad)?;
    let y = b.domain(radii, family, pad)?;
    let ga = a.inverse(x, lower, Ivl::from(0.0))?.height;
    let gb = b.inverse(y, lower, Ivl::from(0.0))?.height;
    // This chooses an integer chart only; the complete interval ordering below
    // proves that the chosen translate is the neighboring periodic branch.
    let winding = -((gb - ga).mid() / band.pitch).floor();
    if !winding.is_finite() || winding.abs() > 12_000.0 {
        return Err(bad("thread neighbor winding exceeds its budget"));
    }
    band.winding = winding as i64;
    // Where the move closes a land is the flanks' and the lands' alone, so it is decided
    // here: what the ends are, and whether their crossings can be bounded, does not change
    // the largest distance the refusal names.
    if let Some(event) = band.first_event(1.0)? {
        let mut magnitude = Ivl::from(0.0);
        for rate in band
            .flanks
            .iter()
            .map(|flank| flank.distance.rate)
            .chain(radii.into_iter().map(|radius| radius.rate))
        {
            magnitude = Ivl::new(magnitude.lo.max(rate.mig()), magnitude.hi.max(rate.mag()));
        }
        let limit = event * magnitude;
        return Err(crate::error::Failure::new(
            ORDER_LOST,
            crate::error::offset::OffsetFailure::SectionOrderLost {
                faces: [first.0, second.0],
                distance: magnitude.mid(),
                limit: [limit.lo, limit.hi],
            },
        )
        .into_error());
    }
    let radius_max = outside
        .iter()
        .filter(|(id, _)| !outside_faces.contains(id))
        .map(|(_, r)| r.at(family).hi)
        .fold(upper.at(family).hi, f64::max);

    // The cap translates linearly. The endpoint slabs enclose its full path.
    let radial_a = radial_end::fixed_radial_slab(
        k,
        body,
        cap_a_id,
        [old_cap_a.position(), cap_a.position()],
        origin,
        axis,
    )?;
    let radial_b = radial_end::fixed_radial_slab(
        k,
        body,
        cap_b_id,
        [old_cap_b.position(), cap_b.position()],
        origin,
        axis,
    )?;
    if radial_a.is_some() && radial_b.is_some() {
        return Ok(None);
    }
    let radial_travel = if radial_a.is_some() || radial_b.is_some() {
        // Plain runouts already use the ordinary continuation. Keep the
        // certified radial chart here for a rounded end that must stay attached.
        if round.is_none() || window.is_some() || !cones.is_empty() {
            return Ok(None);
        }
        // Every point of a flank at fixed azimuth has the same axial
        // motion as its phase-corrected section. Enclose radii throughout
        // the band, including the two clipped ends.
        let moving_radius = Affine {
            origin: lower.origin.hull(upper.origin),
            rate: lower.rate.hull(upper.rate),
        };
        let mut travel = 0.0_f64;
        for flank in &band.flanks {
            let domain = flank.domain(radii, family, pad)?;
            travel = travel.max(
                flank
                    .inverse(domain, moving_radius, family)?
                    .height_rate
                    .mag(),
            );
        }
        travel
    } else {
        0.0
    };
    let cap_height = |old: &_, moved: &_, radial: Option<radial_end::RadialEnd>| -> Result<Ivl> {
        if let Some(radial) = radial {
            return Ok(radial.height + Ivl::new(-radial_travel, radial_travel));
        }
        Ok(cap_slab(old, origin, axis, rise, radius_max)?
            .hull(cap_slab(moved, origin, axis, rise, radius_max)?))
    };
    let ca = cap_height(old_cap_a.position(), cap_a.position(), radial_a)?;
    let cb = cap_height(old_cap_b.position(), cap_b.position(), radial_b)?;
    let end_slab = |cap_id, plane: Ivl| -> Result<Ivl> {
        let mut slab = round
            .as_ref()
            .filter(|(cap, _, _)| *cap == cap_id)
            .map_or(plane, |(_, _, round)| plane.hull(round.slab()));
        for end in cones.iter().filter(|end| end.cap == cap_id) {
            slab = slab.hull(end.slab(radii)?);
        }
        Ok(slab)
    };
    let left = end_slab(cap_a_id, ca)?;
    let right = end_slab(cap_b_id, cb)?;
    let caps = if left.hi < right.lo || right.hi < left.lo {
        left.hull(right)
    } else {
        return Err(bad("thread endcaps are not proved disjoint"));
    };
    let gap = Ivl::from(body.tolerance());
    let envelope = thread_extent::ThreadExtent {
        origin,
        axis,
        axial,
        transverse,
        radius: (Ivl::from(upper.at(family).hi) + gap).hi,
        height: caps + Ivl::new(-gap.hi, gap.hi),
    };
    let mut scratch = None;
    for id in outside_faces {
        if !envelope.clears_face(k, body, id, &mut scratch)? {
            return Ok(None);
        }
    }
    for (id, plane) in outside_planes {
        if !plane_clears_thread(
            plane.position(),
            origin,
            axis,
            caps,
            upper.at(family).hi,
            body.tolerance(),
        ) && !envelope.clears_face(k, body, id, &mut scratch)?
        {
            return Ok(None);
        }
    }
    let mut reach = radial_travel;
    let mut turns = 0.0_f64;
    let mut displacement = 0.0_f64;
    let mut round_turns = 0.0_f64;
    // A full circular cylinder has no angular support end. At fixed world
    // azimuth, each boundary helix's height changes by G_lambda, so this bound
    // covers every segmented land's axial continuation, including its cap ends.
    for flank in &band.flanks {
        let domain = flank.domain(radii, family, pad)?;
        if let Some((_, _, round)) = &round {
            let (axial, angular) = round.crossing_travel(flank, rise, pad)?;
            reach = reach.max(axial);
            round_turns = round_turns.max(angular);
        }
        for end in &cones {
            let wobble = groups
                .iter()
                .map(|group| group.radius_by_angle)
                .fold(0.0, f64::max);
            let (along, angular) = end.crossing_travel(flank, radii, wobble, rise, pad)?;
            reach = reach.max(along);
            round_turns = round_turns.max(angular);
        }
        for group in &groups {
            let radius = group.radius;
            let (root, rate, azimuth) = flank.inverse(domain, radius, family)?.follow_cylinder(
                radius.rate,
                group.radius_by_angle,
                group.radius_by_height,
                rise,
            )?;
            reach = reach.max(root.height_rate.mag());
            for (cap_id, old, plane, radial) in [
                (cap_a_id, old_cap_a, cap_a, radial_a),
                (cap_b_id, old_cap_b, cap_b, radial_b),
            ] {
                if radial.is_some() || round.as_ref().is_some_and(|(cap, _, _)| *cap == cap_id) {
                    continue;
                }
                reach = reach.max(cap_axial_motion(
                    [old.position(), plane.position()],
                    axis,
                    rise,
                    Ivl::from(radius_max),
                    &root,
                    rate,
                    azimuth,
                )?);
            }
        }
    }
    for end in &cones {
        for (cap_id, old, plane) in [(cap_a_id, old_cap_a, cap_a), (cap_b_id, old_cap_b, cap_b)] {
            if end.cap == cap_id {
                let planes = [old.position(), plane.position()];
                reach = reach.max(end.rim_travel(planes, [origin, axis], rise)?);
            }
        }
        displacement = displacement.max(end.displacement());
    }
    // The caps must cover the entire radial disk. Invert the literal
    // placement's Gram matrix; no orthonormality assumption discards its stored
    // tilt. This avoids demanding an irrelevant azimuthal extension proportional
    // to radius/pitch at a moving helix/cap corner. A plane continues exactly, so
    // a cap whose stored support stops short of the disk (a support kept at its
    // face's box) is extended over it: by its overshoot past each side, at the
    // plane's speed along that axis, as that cap's own margin.
    let mut cap_needs = Vec::new();
    let radial_band = Ivl::new(lower.at(family).lo, upper.at(family).hi);
    for ((plane, height, radial), id) in [
        ((*cap_a, ca, radial_a), cap_a_id),
        ((*cap_b, cb, radial_b), cap_b_id),
    ] {
        let scale = plane.uv_scale();
        let [u, v] = if let Some(radial) = radial {
            // The one-sided radial trim meets the thread only along its own ray.
            cap_box_parameters(
                plane.position(),
                [scale.x, scale.y],
                radial.world_box(origin, axis, radial_band, height),
            )?
        } else {
            cap_disk_parameters(
                plane.position(),
                [scale.x, scale.y],
                origin,
                axis,
                radius_max,
                height,
            )?
        };
        let domain = plane.step_uv_domain();
        let over = |x: Ivl, lo: f64, hi: f64| {
            (Ivl::from(lo) - Ivl::from(x.lo))
                .hi
                .max((Ivl::from(x.hi) - Ivl::from(hi)).hi)
                .max(0.0)
        };
        let position = plane.position();
        let along = |over: f64, axis: Vec3, scale: f64| {
            (Ivl::from(over) * norm(boxed(axis.to_array())) * Ivl::from(scale.abs())).hi
        };
        let need = along(
            over(u, domain.u_min(), domain.u_max()),
            position.x_axis(),
            scale.x,
        )
        .max(along(
            over(v, domain.v_min(), domain.v_max()),
            position.y_axis(),
            scale.y,
        ));
        if !need.is_finite() {
            return Err(bad(
                "thread endcap extension over its radial disk is not finite",
            ));
        }
        if need > 0.0 {
            cap_needs.push((id, need));
        }
    }
    let roots = band.certify()?;
    for (((wall, family), flank), root) in [first, second]
        .into_iter()
        .zip(&families)
        .zip(&band.flanks)
        .zip(roots)
    {
        displacement = displacement.max(flank.distance.rate.mag());
        let ([pa, pb], [w0, w1], _) = wall.2;
        let support = wall.1.profile().natural_interval();
        let old = (Ivl::new(support.min(), support.max()) - Ivl::from(w0))
            / (Ivl::from(w1) - Ivl::from(w0));
        let [r0, r1] = root;
        let required = r0.hull(r1);
        let extra = (Ivl::from(old.lo) - Ivl::from(required.lo))
            .hi
            .max((Ivl::from(required.hi) - Ivl::from(old.hi)).hi)
            .max(0.0);
        reach = reach.max(
            (norm(subtract(boxed(pb.to_array()), boxed(pa.to_array()))) * Ivl::from(extra)).hi,
        );
        let source = required.hull(old);
        let point = flank.section.point_enclosure(source)?;
        let height = dot(subtract(point, boxed(origin.to_array())), axial);
        let angles = (caps - height) / rise;
        let [start, end] = family.turns;
        let extra = (Ivl::from(start) - Ivl::from(angles.lo))
            .hi
            .max((Ivl::from(angles.hi) - Ivl::from(end)).hi)
            .max(0.0);
        turns = turns.max(extra);
    }
    for radius in radii {
        displacement = displacement.max(radius.rate.mag());
    }
    // One actual operation displacement beyond the proved meeting keeps it in
    // the support interior, as required by the exact extension contract.
    reach = (Ivl::from(reach) + Ivl::from(displacement)).hi;
    if !reach.is_finite() || reach <= 0.0 {
        return Err(bad("thread support reach is not finite and positive"));
    }
    // The executive uses this common length in both parametric directions.
    // Check the resulting full profile rectangle, not only the active band:
    // no support may cross the axis or acquire an offset fold on continuation.
    for (wall, flank) in [first, second].into_iter().zip(&band.flanks) {
        let (_, [w0, w1], _) = wall.2;
        let support = wall.1.profile().natural_interval();
        let width = Ivl::from(w1) - Ivl::from(w0);
        let speed = (Ivl::from(flank.section.profile_speed_lower_bound()) / width).lo;
        if !speed.is_finite() || speed <= 0.0 {
            return Err(bad("continued thread source interval is singular"));
        }
        let extension = (Ivl::from(reach) / Ivl::from(speed)).hi;
        let from = (Ivl::from(support.min()) - Ivl::from(extension)).lo;
        let to = (Ivl::from(support.max()) + Ivl::from(extension)).hi;
        let source = (Ivl::new(from, to) - Ivl::from(w0)) / width;
        if flank.radius.at(source).lo <= 0.0 {
            return Err(bad("continued thread support reaches the screw axis"));
        }
        let bounds = flank.section.meridian_family_bounds(
            source.lo,
            source.hi,
            flank.radial,
            flank.distance.at(Ivl::from(1.0)),
        )?;
        if bounds.oriented_area.lo <= 0.0 || bounds.section.radius_rate.mig() <= 0.0 {
            return Err(bad("continued thread support is not proved regular"));
        }
    }
    // A cap's own margin keeps the disk one displacement inside its extension,
    // as the common reach keeps its meetings.
    let caps = cap_needs
        .into_iter()
        .map(|(id, need)| {
            (
                id,
                (Ivl::from(need) + Ivl::from(displacement)).hi.max(reach),
            )
        })
        .collect();
    turns = turns.max(round_turns);
    if !turns.is_finite() {
        return Err(bad("thread support turns are not finite"));
    }
    Ok(Some(ThreadReach { reach, caps, turns }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_on_a_tilted_axis_keep_their_common_meridian() {
        let origin = Vec3::new(0.0, -1.7537542377575964e-15, 153.5840812163513);
        let axis = Vec3::new(0.0, -1.1418854244972904e-17, 1.0);
        let first = [
            Vec3::new(0.0, 10.125, 154.75),
            Vec3::new(0.0, 8.646835306586812, 153.8965812163513),
        ];
        let second = [
            Vec3::new(0.0, 8.646835306586812, 153.2715812163513),
            Vec3::new(0.0, 10.125, 152.4181624327026),
        ];
        let (radial, [unit, _]) =
            screw_meridian(origin, axis, &[first[0], first[1], second[0], second[1]]).unwrap();
        assert_eq!(radial, axis.cross(Vec3::X));
        let orthogonality = dot(boxed(axis.to_array()), unit);
        assert!(orthogonality.lo <= 0.0 && orthogonality.hi >= 0.0);

        // A point 1e-18 off the plane x = 0 at radius 10.125: its radius is
        // 10.125 (1 + 5e-39), the same number, so the plane still holds it.
        let [a, b] = second;
        let rounded = Vec3::new(1.0e-18, b.y, b.z);
        assert!(screw_meridian(origin, axis, &[first[0], first[1], a, rounded]).is_some());
        // 1e-3 off it, (q / d)^2 is 1e-8, far past EPSILON: not in the plane.
        let outside = Vec3::new(1.0e-3, b.y, b.z);
        assert!(screw_meridian(origin, axis, &[first[0], first[1], a, outside]).is_none());
    }

    /// The sections of a thread started on a frame turned and turned back lie a
    /// rounding (2^-53 of the radius) off the plane x = 0.
    #[test]
    fn sections_a_rounding_off_a_coordinate_plane_keep_their_meridian() {
        let u = f64::EPSILON / 2.0;
        let points = [
            (6.0875, -0.5),
            (5.0527847146107705, 0.1),
            (5.0527847146107705, 0.3),
            (6.0875, 0.9),
        ]
        .map(|(r, z)| Vec3::new(u * r, r, z));
        let (radial, _) = screw_meridian(Vec3::ZERO, Vec3::Z, &points).unwrap();
        assert_eq!(radial, Vec3::Z.cross(Vec3::X));
        // Behind the axis is the other half of the plane.
        let [a, b, c, d] = points;
        let behind = Vec3::new(-d.x, -d.y, d.z);
        assert!(screw_meridian(Vec3::ZERO, Vec3::Z, &[a, b, c, behind]).is_none());
    }
}
