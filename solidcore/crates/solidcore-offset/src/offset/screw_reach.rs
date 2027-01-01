//! B-rep recognition for the interval certificate of a finite screw thread.

mod cell;
mod chamfer_slide;
mod cone_end;
mod family;
mod radial_end;
mod round_end;
pub(in crate::offset) use round_end::cap_contact;
pub(super) mod rounded_seam;
pub(super) mod thread_core;
mod thread_extent;
pub(super) mod thread_off;

pub(super) use chamfer_slide::ChamferSlides;
use chamfer_slide::Slide;

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::surface::cone::Cone;
use crate::surface::plane::Plane;
use crate::surface::procedural_sweep::section_order::{
    cap_axial_motion, cap_box_parameters, cap_disk_parameters, cap_slab, near_screw_meridian,
    parallel_cylinder_band, plane_clears_thread, slab_cylinder_band, unit_screw_axis, Affine, Band,
    Flank,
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
    error.is_unported_or_cancelled() || closes_a_flat(error)
}

/// Whether a move is refused because one of the thread's flats is proved to close on the way.
pub(super) fn closes_a_flat(error: &SolidError) -> bool {
    error.operation() == ORDER_LOST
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
/// compatible edge geometry through the operation. `None` with `slides` not empty where only
/// what a chamfer's corners slide past stands in the way.
pub(super) fn prepare_offset(
    k: &Kernel,
    body: &Brep,
    selected: &[FaceId],
    distance: f64,
    ordinary_offset: impl Fn(FaceId) -> Result<Surface>,
    slides: &mut ChamferSlides,
) -> Result<Option<Vec<(FaceId, Surface)>>> {
    // Inspect the rest of the body only after finding a selected screw family.
    let slack = body.tolerance() * 1e-3;
    let Some(motion) = family::edited_motion_along(body, selected, slack)? else {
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
                    // (a cone that is no land is a chamfer at an end, or no part of the
                    // thread: [`thread_extension_reach`] tells)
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
        let screw = surface.kept_sweep().and_then(ProceduralSweep::screw);
        if family::coaxial(screw, Some(motion), slack)?.is_none() {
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
    if sources.len() < 2 {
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
        let fitted = super::thread_in_place::each_beside(k, sources.len(), |k, i| {
            let Some(&(id, definition, signed)) = sources.get(i) else {
                return Ok(None);
            };
            let fitted = crate::sweep::screw::offset_screw_support_with_lift(
                k,
                definition,
                signed,
                body.tolerance() * 0.5,
                lift,
            )?;
            Ok(Some((id, fitted)))
        });
        fitted.map(|made| made.into_iter().flatten().collect::<Vec<_>>())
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
    let mut passed = ChamferSlides::default();
    if reach_noting_slides(k, body, &all, &all_surfaces, selected, &mut passed)?.is_none() {
        return Ok(None);
    }
    if !passed.is_empty() {
        *slides = passed;
        return Ok(None);
    }
    Ok(Some(replacements))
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

/// What ends a thread: a transverse plane, or the chamfer cone it runs out on.
enum End<'a> {
    /// The cap as it stands and as it moves.
    Plane(&'a Plane, &'a Plane),
    Cone(cone_end::ConeMotion),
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
        ends: &[End<'_>],
        round: Option<&round_end::RoundMotion>,
        motion: &ScrewMotion,
    ) -> Option<Self> {
        let [a, b] = ends else {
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
        let range = |end: &End<'_>| match end {
            End::Plane(old, new) => Some(range(old)?.hull(range(new)?)),
            End::Cone(cone) => Some(cone.height(Ivl::new(0.0, radius))),
        };
        let height = range(a)?.hull(range(b)?);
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

/// The periodic band of two screw `walls` between the moving lands `radii`: each wall is its
/// source line with its normal distance before and after the move, and how far it moves along
/// the axis. `away` is the radial reference direction and the enclosure of its unit vector. The
/// winding is the integer turn that puts the second wall above the first at the inner land.
///
/// # Errors
/// A singular section, or an inner land the walls are not proved to meet once.
fn section_band(
    k: &Kernel,
    motion: &ScrewMotion,
    walls: [([Vec3; 2], [f64; 2], Option<Affine>); 2],
    radii: [Affine; 2],
    (radial, away): (Vec3, Box3),
) -> Result<Band> {
    let origin = motion.origin();
    let flanks = walls.map(|([a, b], [d0, d1], slide)| -> Result<Flank> {
        Ok(Flank {
            section: ScrewOffsetSection::new(a, b, motion, d1)?,
            radius: Affine {
                origin: dot(
                    subtract(boxed(a.to_array()), boxed(origin.to_array())),
                    away,
                ),
                rate: dot(subtract(boxed(b.to_array()), boxed(a.to_array())), away),
            },
            distance: Affine {
                origin: Ivl::from(d0),
                rate: Ivl::from(d1) - Ivl::from(d0),
            },
            slide,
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
    let family = Ivl::new(0.0, 1.0);
    let pad = band.displacement();
    let [lower, _] = radii;
    let [a, b] = &band.flanks;
    let x = a.domain(radii, family, pad)?;
    let y = b.domain(radii, family, pad)?;
    let ga = a.inverse(x, lower, Ivl::from(0.0))?.height;
    let gb = b.inverse(y, lower, Ivl::from(0.0))?.height;
    // This chooses an integer chart only; the complete interval ordering of the
    // band proves that the chosen translate is the neighboring periodic branch.
    let winding = -((gb - ga).mid() / band.pitch).floor();
    if !winding.is_finite() || winding.abs() > 12_000.0 {
        return Err(bad("thread neighbor winding exceeds its budget"));
    }
    band.winding = winding as i64;
    Ok(band)
}

/// A common periodic thread operation supplies its geometric reach, rather than
/// interpreting the body's bounding sphere as a displacement. The class consists
/// of two retained affine screw sections, their cylindrical lands, and at each
/// end a transverse plane or a coaxial chamfer cone. Segmented land faces are grouped by their
/// literal canonical radius; all their actual placement scales are enclosed.
///
/// `None` too where a corner on an end slides past the end of a thread piece it bounds: the
/// piece's edge would close, or cross a seam it has no vertex on ([`ChamferSlides`]).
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
    let mut slides = ChamferSlides::default();
    let reach = reach_noting_slides(k, body, faces, replacements, moved, &mut slides)?;
    Ok(reach.filter(|_| slides.is_empty()))
}

/// What the corners on the thread's ends slide past where `face` alone moves onto `surface`: nothing
/// also where [`thread_extension_reach`] is not proved.
///
/// # Errors
/// Those of [`thread_extension_reach`].
pub(super) fn slides_onto(
    k: &Kernel,
    body: &Brep,
    face: FaceId,
    surface: &Surface,
) -> Result<ChamferSlides> {
    let faces = crate::topology::brep::p1::faces(body, None)?;
    let mut surfaces = Vec::new();
    for &other in &faces {
        let own = body.face(other)?.surface.as_ref();
        let Some(new) = (if other == face { Some(surface) } else { own }) else {
            return Ok(ChamferSlides::default());
        };
        let mut new = new.clone();
        let _ = new.set_owner(None);
        surfaces.push(new);
    }
    let mut slides = ChamferSlides::default();
    let reach = reach_noting_slides(k, body, &faces, &surfaces, &[face], &mut slides)?;
    Ok(reach.map(|_| slides).unwrap_or_default())
}

/// [`thread_extension_reach`] whatever the corners on the chamfers slide past, noted in `slides`.
fn reach_noting_slides(
    k: &Kernel,
    body: &Brep,
    faces: &[FaceId],
    replacements: &[Surface],
    moved: &[FaceId],
    slides: &mut ChamferSlides,
) -> Result<Option<ThreadReach>> {
    if faces.len() != replacements.len() {
        return Err(bad("thread replacement count does not match its face list"));
    }
    let slack = body.tolerance() * 1e-3;
    let Some(edited) = family::edited_motion_along(body, moved, slack)? else {
        return Ok(None);
    };
    let Some(families) = family::collect(k, body, faces, replacements, edited, slack)? else {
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
    let origin = motion.origin();
    let axis = motion.axis();
    let axial = unit_screw_axis(axis)?;
    let [a, b] = first.2 .0;
    let [c, d] = second.2 .0;
    let Some((radial, transverse)) =
        near_screw_meridian(origin, axis, &[a, b, c, d], body.tolerance() * 1e-3)
    else {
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
    let mut cylinders = Vec::new();
    let mut ends = Vec::new();
    let mut chamfers = Vec::new();
    let mut outside_planes = Vec::new();
    let mut cap_ids = Vec::new();
    let mut outside_faces = Vec::new();
    for (&id, new) in faces.iter().zip(replacements) {
        let screw = new.kept_sweep().and_then(ProceduralSweep::screw);
        if family::coaxial(screw, Some(edited), slack)?.is_some()
            || round
                .as_ref()
                .is_some_and(|(_, members, _)| members.contains(&id))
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
            (SurfaceKind::Cone(a), SurfaceKind::Cone(b))
                if adjacent && !(a.is_cylinder() && b.is_cylinder()) =>
            {
                let Some(cone) = cone_end::ConeMotion::from_surfaces(
                    k,
                    old,
                    new,
                    origin,
                    axis,
                    body.tolerance(),
                )?
                else {
                    return Ok(None);
                };
                // (the chamfer as it stands and where it ends)
                let state = |surface: &Surface| {
                    cone_end::ConeMotion::from_surfaces(
                        k,
                        surface,
                        surface,
                        origin,
                        axis,
                        body.tolerance(),
                    )
                };
                let (Some(before), Some(after)) = (state(old)?, state(new)?) else {
                    return Ok(None);
                };
                chamfers.push((id, [before, after]));
                ends.push(End::Cone(cone));
                cap_ids.push(id);
            }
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
                if adjacent || round.as_ref().is_some_and(|(cap, _, _)| *cap == id) {
                    ends.push(End::Plane(old, new));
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
                        &ends,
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
    // Where rounding left the flanks' own axes `across` this one's, each point of a flank is
    // within twice that of where it is taken to be, square to the axis: as if the lands were
    // that much wider or narrower, and the point turned by that much of their radius. (Twice
    // for this motion's own distance from the one they were all compared with.)
    let across = families
        .iter()
        .fold(0.0, |most, f| f.shift.across.max(most));
    let across = if across > 0.0 {
        (Ivl::from(4.0) * Ivl::from(across)).hi
    } else {
        0.0
    };
    if across > 0.0 {
        let off = Ivl::new(-across, across);
        for land in &mut lands {
            land.radius.origin = land.radius.origin + off;
            land.radius.rate = land.radius.rate + off;
        }
    }
    let (groups, mut labels) = group_lands(lands);
    let [inner, outer] = groups.as_slice() else {
        return Ok(None);
    };
    let (lower, upper) = (inner.radius, outer.radius);
    let [end_a, end_b] = ends.as_slice() else {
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
    let turned = if across > 0.0 {
        let rise = Ivl::from(motion.pitch().abs()) / Ivl::checked(TAU, TAU);
        (rise * Ivl::from(across) / Ivl::from(lower.at(family).lo)).hi
    } else {
        0.0
    };
    let slide = |shift: family::Shift| {
        (across > 0.0 || shift.along != Ivl::from(0.0)).then(|| Affine {
            origin: Ivl::new(-turned, turned),
            rate: shift.along + Ivl::new(-turned, turned),
        })
    };
    let walls = [(first, family_a), (second, family_b)].map(|(wall, family)| {
        let distances = [wall.2 .2, wall.3 .2];
        (wall.2 .0, distances, slide(family.shift))
    });
    let band = section_band(k, motion, walls, radii, (radial, transverse[0]))?;
    let pad = band.displacement();
    let radius_max = outside
        .iter()
        .filter(|(id, _)| !outside_faces.contains(id))
        .map(|(_, r)| r.at(family).hi)
        .fold(upper.at(family).hi, f64::max);

    let rise = Ivl::from(motion.pitch()) / Ivl::checked(TAU, TAU);
    // The cap translates linearly. The endpoint slabs enclose its full path.
    let radial_slab = |end: &End<'_>, id| match end {
        End::Plane(old, new) => radial_end::fixed_radial_slab(
            k,
            body,
            id,
            [old.position(), new.position()],
            origin,
            axis,
        ),
        End::Cone(_) => Ok(None),
    };
    let radial_a = radial_slab(end_a, cap_a_id)?;
    let radial_b = radial_slab(end_b, cap_b_id)?;
    if radial_a.is_some() && radial_b.is_some() {
        return Ok(None);
    }
    let radial_travel = if radial_a.is_some() || radial_b.is_some() {
        // Plain runouts already use the ordinary continuation. Keep the
        // certified radial chart here for a rounded end that must stay attached.
        if round.is_none() || window.is_some() {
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
    let radial_band = Ivl::new(lower.at(family).lo, upper.at(family).hi);
    let cap_height = |end: &End<'_>,
                      id: FaceId,
                      radial: Option<radial_end::RadialEnd>|
     -> Result<Ivl> {
        if let Some(radial) = radial {
            return Ok(radial.height + Ivl::new(-radial_travel, radial_travel));
        }
        match end {
            End::Plane(old, new) => Ok(cap_slab(old.position(), origin, axis, rise, radius_max)?
                .hull(cap_slab(new.position(), origin, axis, rise, radius_max)?)),
            // The thread meets its chamfer only between the lands. They and the cone move evenly,
            // so the heights at the start and at the end hold those in between; the largest land
            // on the cone as it started would be a meeting that never happens.
            End::Cone(cone) => Ok(chamfers
                .iter()
                .find(|(chamfer, _)| *chamfer == id)
                .map_or_else(
                    || cone.height(radial_band),
                    |(_, [before, after])| {
                        let between = |at: Ivl| Ivl::new(lower.at(at).lo, upper.at(at).hi);
                        before
                            .height(between(Ivl::from(0.0)))
                            .hull(after.height(between(Ivl::from(1.0))))
                    },
                )),
        }
    };
    let ca = cap_height(end_a, cap_a_id, radial_a)?;
    let cb = cap_height(end_b, cap_b_id, radial_b)?;
    let round_slab = |cap_id, plane: Ivl| {
        round
            .as_ref()
            .filter(|(cap, _, _)| *cap == cap_id)
            .map_or(plane, |(_, _, round)| plane.hull(round.slab()))
    };
    let left = round_slab(cap_a_id, ca);
    let right = round_slab(cap_b_id, cb);
    // Two faces nearer each other than their tolerances are one to what follows, so the ends,
    // and below the flats, stay that far apart.
    let walls = families.iter().flat_map(|family| &family.members);
    let mut face_width = body.tolerance();
    let mut edge_width = body.tolerance();
    for id in walls.map(|wall| wall.0).chain(labels.keys().copied()) {
        face_width = face_width.max(crate::topology::face::p2::tolerance(body, id)?);
        for edge in face_edges(body, id)? {
            edge_width = edge_width.max(crate::topology::edge::tolerance(body, edge)?);
        }
    }
    let apart = (Ivl::from(2.0) * (Ivl::from(face_width) + Ivl::from(edge_width))).hi;
    let caps = if left.hi + apart < right.lo || right.hi + apart < left.lo {
        left.hull(right)
    } else {
        return Err(bad("thread endcaps are not proved disjoint"));
    };
    let gap = Ivl::from(body.tolerance());
    let mut envelope = thread_extent::ThreadExtent {
        origin,
        axis,
        axial,
        transverse,
        radius: (Ivl::from(upper.at(family).hi) + gap).hi,
        height: caps + Ivl::new(-gap.hi, gap.hi),
    };
    // A chamfer runs on past the thread to its mouth in an end plane, and a moved one takes
    // the mouth with it: what stays clear of the thread stays clear of that too.
    let mut mouth_travel = 0.0_f64;
    let mut mouth_least = lower.at(family).lo;
    let mut mouths = Vec::new();
    for (end, id) in [(end_a, cap_a_id), (end_b, cap_b_id)] {
        let End::Cone(cone) = end else {
            continue;
        };
        let Some((plane_id, plane)) = chamfer_end_plane(body, id, &labels, &outside_planes)? else {
            return Ok(None);
        };
        let height = cap_slab(plane.position(), origin, axis, rise, upper.at(family).hi)?;
        let mouth = cone.radius_at(height);
        // the lands end on the cone, short of its mouth, throughout the move
        let margin = (gap + gap).hi;
        // The mouth and the lands move evenly, so a mouth clear of them on one side at the
        // move's start and at its end is so in between, also where it ends beyond where they
        // started.
        let Some((_, states)) = chamfers.iter().find(|(chamfer, _)| *chamfer == id) else {
            return Ok(None);
        };
        let sides = [(&states[0], 0.0), (&states[1], 1.0)].map(|(cone, at)| {
            let (mouth, at) = (cone.radius_at(height), Ivl::from(at));
            [
                mouth.lo > upper.at(at).hi + margin,
                mouth.hi < lower.at(at).lo - margin,
            ]
        });
        // (a radius not proved positive would leave open whether the cone gets there)
        if !mouth.is_finite()
            || mouth.lo <= 0.0
            || !(sides.iter().all(|side| side[0]) || sides.iter().all(|side| side[1]))
        {
            return Ok(None);
        }
        // (the slab over the mouth's own disk, for a plane a hair off square)
        let height = cap_slab(plane.position(), origin, axis, rise, mouth.hi)?;
        envelope.radius = envelope.radius.max((Ivl::from(mouth.hi) + gap).hi);
        envelope.height = envelope.height.hull(height + Ivl::new(-gap.hi, gap.hi));
        mouth_travel = mouth_travel.max((Ivl::from(mouth.hi) - Ivl::from(mouth.lo)).hi);
        mouth_least = mouth_least.min(mouth.lo);
        mouths.push((plane_id, id));
    }
    // The cylinders about the same axis were told apart from the lands only. They clear the
    // chamfers' mouths too, wherever both are during the move.
    if !mouths.is_empty() {
        for (id, radius) in &outside {
            let radius = radius.at(family);
            let clear =
                radius.lo > envelope.radius || (Ivl::from(radius.hi) + gap + gap).hi < mouth_least;
            if !clear && !outside_faces.contains(id) {
                return Ok(None);
            }
        }
    }
    for &(plane, cone) in &mouths {
        if !envelope.surrounded_by_rest_of(k, body, plane, cone)? {
            return Ok(None);
        }
    }
    let mut scratch = None;
    for id in outside_faces {
        if !envelope.clears_face(k, body, id, &mut scratch)? {
            return Ok(None);
        }
    }
    for (id, plane) in outside_planes {
        // (an end plane bounds the chamfer, not the thread)
        let (height, radius) = if mouths.iter().any(|(mouth, _)| *mouth == id) {
            (caps, upper.at(family).hi)
        } else {
            (caps.hull(envelope.height), envelope.radius)
        };
        if !plane_clears_thread(
            plane.position(),
            origin,
            axis,
            height,
            radius,
            body.tolerance(),
        ) && !envelope.clears_face(k, body, id, &mut scratch)?
        {
            return Ok(None);
        }
    }
    let mut reach = radial_travel.max(mouth_travel);
    let mut turns = 0.0_f64;
    let mut displacement = 0.0_f64;
    let mut round_turns = 0.0_f64;
    // (a point of a flank moves by no more than the offset, so it turns by no more than this)
    let sway = (Ivl::from(pad) / Ivl::from(lower.at(family).lo)).hi;
    // A full circular cylinder has no angular support end. At fixed world
    // azimuth, each boundary helix's height changes by G_lambda, so this bound
    // covers every segmented land's axial continuation, including its cap ends.
    for (flank, walls) in band.flanks.iter().zip(&families) {
        let domain = flank.domain(radii, family, pad)?;
        if let Some((_, _, round)) = &round {
            let (axial, angular) = round.crossing_travel(flank, rise, pad)?;
            reach = reach.max(axial);
            round_turns = round_turns.max(angular);
        }
        for (end, &cap_id) in ends.iter().zip(&cap_ids) {
            let End::Cone(cone) = end else {
                continue;
            };
            // The cone's bound takes each land's radius as the same all round. A land a few
            // roundings off the axis changes by its derivatives in angle and height as the
            // corner moves: allow that rate `drift`, and accept the travel only where it
            // causes less. The corner's motion solves linear equations that then take the
            // rates within `drift` strictly into themselves, so theirs is the one solution.
            let drift = body.tolerance() * 1e-3;
            let followed = radii.map(|radius| Affine {
                origin: radius.origin,
                rate: radius.rate + Ivl::new(-drift, drift),
            });
            let (axial, angular) = cone.crossing_travel(flank, followed, rise, pad)?;
            let caused = |group: &LandGroup| {
                (Ivl::from(group.radius_by_angle) * Ivl::from(angular)
                    + Ivl::from(group.radius_by_height) * Ivl::from(axial))
                .hi
            };
            if !groups.iter().all(|group| caused(group) < drift) {
                return Ok(None);
            }
            // How far along its helix each corner on this chamfer slides, and past what
            let Some((_, [before, after])) = chamfers.iter().find(|(id, _)| *id == cap_id) else {
                return Ok(None);
            };
            let mut corners = Vec::with_capacity(2);
            for group in &groups {
                let turn = |cone: &cone_end::ConeMotion, at: Ivl| -> Result<Ivl> {
                    let root = flank.inverse(domain, group.radius, at)?;
                    Ok((cone.height(group.radius.at(at)) - root.height) / rise)
                };
                let across = turn(after, Ivl::from(1.0))? - turn(before, Ivl::from(0.0))?;
                corners.push(Slide::new(across, angular));
            }
            let pieces: Vec<_> = walls.members.iter().map(|wall| wall.0).collect();
            slides.note(
                body,
                &pieces,
                cap_id,
                &labels,
                [origin, axis],
                [rise.mid(), sway],
                &corners,
            )?;
            reach = reach.max(axial);
            round_turns = round_turns.max(angular);
        }
        // (the same for the corners on an end plane)
        let mut on_planes = [Vec::with_capacity(2), Vec::with_capacity(2)];
        for group in &groups {
            let radius = group.radius;
            let (root, rate, azimuth) = flank.inverse(domain, radius, family)?.follow_cylinder(
                radius.rate,
                group.radius_by_angle,
                group.radius_by_height,
                rise,
            )?;
            reach = reach.max(root.height_rate.mag());
            for ((cap_id, end, radial), corners) in
                [(cap_a_id, end_a, radial_a), (cap_b_id, end_b, radial_b)]
                    .into_iter()
                    .zip(&mut on_planes)
            {
                let End::Plane(old, plane) = end else {
                    continue;
                };
                if radial.is_some() || round.as_ref().is_some_and(|(cap, _, _)| *cap == cap_id) {
                    continue;
                }
                let axial = cap_axial_motion(
                    [old.position(), plane.position()],
                    axis,
                    rise,
                    Ivl::from(radius_max),
                    &root,
                    rate,
                    azimuth,
                )?;
                reach = reach.max(axial);
                let turn = |cap: &Plane, at: Ivl| -> Result<Ivl> {
                    let land = radius.at(family).hi;
                    let height = cap_slab(cap.position(), origin, axis, rise, land)?;
                    Ok((height - flank.inverse(domain, radius, at)?.height) / rise)
                };
                let across = turn(plane, Ivl::from(1.0))? - turn(old, Ivl::from(0.0))?;
                let travel =
                    (Ivl::from(axial) + Ivl::from(root.height_rate.mag())) / Ivl::from(rise.mig());
                corners.push(Slide::new(across, travel.hi));
            }
        }
        let pieces: Vec<_> = walls.members.iter().map(|wall| wall.0).collect();
        for (cap_id, corners) in [cap_a_id, cap_b_id].into_iter().zip(&on_planes) {
            if !corners.is_empty() {
                slides.note(
                    body,
                    &pieces,
                    cap_id,
                    &labels,
                    [origin, axis],
                    [rise.mid(), sway],
                    corners,
                )?;
            }
        }
    }
    // A land's end on a chamfer runs along the cone as far as the land and the cone take it.
    for end in &ends {
        let End::Cone(cone) = end else {
            continue;
        };
        for radius in radii {
            let height = cone.height(radius.at(family));
            let travel =
                (Ivl::from(height.hi) - Ivl::from(height.lo) + Ivl::from(radius.rate.mag())).hi;
            reach = reach.max(travel);
        }
    }
    // The caps must cover the entire radial disk. Invert the literal
    // placement's Gram matrix; no orthonormality assumption discards its stored
    // tilt. This avoids demanding an irrelevant azimuthal extension proportional
    // to radius/pitch at a moving helix/cap corner. A plane continues exactly, so
    // a cap whose stored support stops short of the disk (a support kept at its
    // face's box) is extended over it: by its overshoot past each side, at the
    // plane's speed along that axis, as that cap's own margin.
    let mut cap_needs = Vec::new();
    for (end, height, radial, id) in [
        (end_a, ca, radial_a, cap_a_id),
        (end_b, cb, radial_b, cap_b_id),
    ] {
        // (a cone continues exactly too, by the common reach)
        let End::Plane(_, plane) = end else {
            continue;
        };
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
    if let Some(event) = band.first_event(1.0)? {
        let mut magnitude = Ivl::from(0.0);
        for rate in band
            .flanks
            .iter()
            .flat_map(|flank| {
                [
                    Some(flank.distance.rate),
                    flank.slide.map(|slide| slide.rate),
                ]
            })
            .flatten()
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
    let roots = band.certify()?;
    if !flats_stay_open(&band, pad, apart)? {
        return Ok(None);
    }
    for (((wall, family), flank), root) in [first, second]
        .into_iter()
        .zip(&families)
        .zip(&band.flanks)
        .zip(roots)
    {
        displacement = displacement.max(flank.distance.rate.mag());
        if let Some(slide) = flank.slide {
            displacement = displacement.max(slide.rate.mag());
        }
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
        let mut height = dot(subtract(point, boxed(origin.to_array())), axial);
        if let Some(slide) = flank.slide {
            height = height + slide.at(Ivl::from(1.0));
        }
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

/// Whether both flats of the thread stay wider than `apart` throughout the move: at each land
/// the second flank stays that far above the first, and that far below its next turn. The move
/// is halved until each part tells.
fn flats_stay_open(band: &Band, pad: f64, apart: f64) -> Result<bool> {
    let whole = Ivl::new(0.0, 1.0);
    let [first, second] = &band.flanks;
    let domains = [
        first.domain(band.radii, whole, pad)?,
        second.domain(band.radii, whole, pad)?,
    ];
    let pitch = Ivl::from(band.pitch);
    for radius in band.radii {
        let mut parts = vec![(whole, 0_u32)];
        while let Some((part, depth)) = parts.pop() {
            let low = first.inverse(domains[0], radius, part)?.height;
            let high = second.inverse(domains[1], radius, part)?.height;
            let gap = high - low + pitch * Ivl::from(band.winding as f64);
            if gap.lo > apart && (pitch - gap).lo > apart {
                continue;
            }
            let middle = part.mid();
            if depth >= 12 || !(part.lo < middle && middle < part.hi) {
                return Ok(false);
            }
            parts.push((Ivl::new(part.lo, middle), depth + 1));
            parts.push((Ivl::new(middle, part.hi), depth + 1));
        }
    }
    Ok(true)
}

/// The one plane, of those the thread itself does not touch, that the chamfer `cone` ends in:
/// every other neighbour of the cone is a wall, a land or a piece of one of them, all in
/// `labels` or a screw wall. `None` where the cone has another neighbour, or not one plane.
fn chamfer_end_plane<'a>(
    body: &Brep,
    cone: FaceId,
    labels: &BTreeMap<FaceId, usize>,
    planes: &[(FaceId, &'a Plane)],
) -> Result<Option<(FaceId, &'a Plane)>> {
    let mut found: Option<(FaceId, &'a Plane)> = None;
    for edge in face_edges(body, cone)? {
        for face in crate::topology::edge::faces(body, edge, None)? {
            if labels.contains_key(&face) {
                continue;
            }
            if let Some(&plane) = planes.iter().find(|(id, _)| *id == face) {
                if found.is_some_and(|(id, _)| id != face) {
                    return Ok(None);
                }
                found = Some(plane);
                continue;
            }
            let wall = body
                .face(face)?
                .surface
                .as_ref()
                .is_some_and(|surface| surface.kept_sweep().is_some());
            if !wall {
                return Ok(None);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::procedural_sweep::section_order::screw_meridian;

    /// Sections a few roundings off their common half-plane, as a hole beside the origin has
    /// them, share the meridian that holds them within the tolerance; a section farther off it,
    /// or across the axis, has none.
    #[test]
    fn sections_written_with_rounding_share_a_near_meridian() {
        let origin = Vec3::new(15.0, 15.0, -1.5);
        let axis = Vec3::Z;
        let off = 15.0 + 2.0 * f64::EPSILON * 8.0;
        let points = [
            Vec3::new(off, 20.0, -1.40625),
            Vec3::new(off, 19.0381, -0.8509),
            Vec3::new(15.0, 19.0381, -2.1491),
            Vec3::new(off, 20.0, -1.59375),
        ];
        assert!(off > 15.0);
        assert!(screw_meridian(origin, axis, &points).is_none());
        let (_, [e, f]) = near_screw_meridian(origin, axis, &points, 1e-9).unwrap();
        for (direction, along) in [(e, Vec3::Y), (f, Vec3::X)] {
            let along = dot(direction, boxed(along.to_array()));
            assert!(along.mig() > 1.0 - 1e-12 && along.mag() < 1.0 + 1e-12);
        }
        let [a, b, c, _] = points;
        for stray in [
            Vec3::new(15.0 + 1e-6, 20.0, 0.0),
            Vec3::new(15.0, 10.0, 0.0),
        ] {
            assert!(near_screw_meridian(origin, axis, &[a, b, c, stray], 1e-9).is_none());
        }
    }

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

        let [a, b] = second;
        let outside = Vec3::new(1.0e-18, b.y, b.z);
        assert!(screw_meridian(origin, axis, &[first[0], first[1], a, outside]).is_none());
    }
}
