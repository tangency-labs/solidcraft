//! B-rep recognition for the interval certificate of a finite screw thread.

mod cell;
mod family;

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::surface::procedural_sweep::screw_offset::ScrewOffsetSection;
use crate::surface::procedural_sweep::section_order::{
    cap_axial_motion, cap_disk_parameters, cap_slab, parallel_cylinder_band, plane_clears_thread,
    Affine, Band, Flank,
};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, FaceId};
use solidcore_kernel::blend::fillet_section::interval::box3::{boxed, dot, norm, subtract};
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
    // An ordinary offset on a threaded body has no screw definition to move.
    // Only inspect the rest of the body once a selected face has such a definition.
    let mut has_selected_sweep = false;
    for &id in selected {
        let surface = body.face(id)?.surface.as_ref();
        if surface.and_then(Surface::kept_sweep).is_some() {
            has_selected_sweep = true;
            break;
        }
    }
    if !has_selected_sweep {
        return Ok(None);
    }
    let all = crate::topology::brep::p1::faces(body, None)?;
    let mut sources = Vec::new();
    let mut lands = Vec::new();
    for &id in &all {
        let Some(surface) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let moves = selected.contains(&id);
        if surface.kept_sweep().is_none() {
            if moves {
                if !matches!(surface.kind_with_nurb(k)?, SurfaceKind::Cone(c) if c.canonical().semi_angle_deg == 0.0)
                {
                    return Ok(None);
                }
                lands.push(id);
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
        let Some(fu) = crate::topology::face::p2::outer_faceuse(body, id)? else {
            return Ok(None);
        };
        let signed = if body.faceuse(fu)?.orientation
            == crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Opposite
        {
            -distance
        } else {
            distance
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
    let mut replacements = sources
        .into_iter()
        .map(|(id, definition, signed)| {
            let fitted = crate::sweep::screw::offset_screw_support(
                k,
                definition,
                signed,
                body.tolerance() * 0.5,
            )?;
            Ok((id, fitted))
        })
        .collect::<Result<Vec<_>>>()?;
    for id in lands {
        replacements.push((id, ordinary_offset(id)?));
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
    if thread_extension_reach(k, body, &all, &all_surfaces)?.is_none() {
        return Ok(None);
    }
    Ok(Some(replacements))
}

struct Land {
    face: FaceId,
    nominal: [f64; 2],
    radius: Affine,
    radius_by_angle: f64,
}

struct LandGroup {
    nominal: [f64; 2],
    common_radius: Ivl,
    radius: Affine,
    radius_by_angle: f64,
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
        });
    }
    (groups, labels)
}

/// A common periodic thread operation supplies its geometric reach, rather than
/// interpreting the body's bounding sphere as a displacement. The class consists
/// of two retained affine screw sections, their coaxial cylindrical lands, and
/// two unchanged transverse end planes. Segmented land faces are grouped by their
/// literal canonical radius; all their actual placement scales are enclosed.
///
/// # Errors
/// Invalid B-rep data or a recognized thread whose reach cannot be certified.
pub fn thread_extension_reach(
    k: &Kernel,
    body: &Brep,
    faces: &[FaceId],
    replacements: &[Surface],
) -> Result<Option<ThreadReach>> {
    if faces.len() != replacements.len() {
        return Err(bad("thread replacement count does not match its face list"));
    }
    let Some(families) = family::collect(k, body, faces, replacements)? else {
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
    let axes = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
    if !axes.contains(&axis) {
        return Ok(None);
    }
    let radial = axes
        .into_iter()
        .find(|&e| {
            if axis.dot(e) != 0.0 {
                return false;
            }
            let f = axis.cross(e);
            [first, second].into_iter().all(|wall| {
                wall.2 .0.into_iter().all(|p| {
                    let q = subtract(boxed(p.to_array()), boxed(origin.to_array()));
                    dot(q, boxed(e.to_array())).lo > 0.0
                        && [p.x, p.y, p.z]
                            .into_iter()
                            .zip([origin.x, origin.y, origin.z])
                            .zip([f.x, f.y, f.z])
                            .all(|((p, o), f)| f == 0.0 || p == o)
                })
            })
        })
        .ok_or_else(|| bad("thread sources have no common exact radial half-plane"))?;
    let mut adjoining = BTreeSet::new();
    for wall in families.iter().flat_map(|family| &family.members) {
        adjoining.extend(face_edges(body, wall.0)?);
    }
    let mut lands = Vec::new();
    let mut planes = Vec::new();
    let mut outside_planes = Vec::new();
    let mut cap_ids = Vec::new();
    let mut outside = Vec::new();
    for (&id, new) in faces.iter().zip(replacements) {
        if new.kept_sweep().is_some() {
            continue;
        }
        let old = body
            .face(id)?
            .surface
            .as_ref()
            .ok_or_else(|| bad("thread face has no surface"))?;
        let adjacent = face_edges(body, id)?.iter().any(|e| adjoining.contains(e));
        match (old.kind_with_nurb(k)?, new.kind_with_nurb(k)?) {
            (SurfaceKind::Cone(old), SurfaceKind::Cone(new)) => {
                let a = old.canonical();
                let b = new.canonical();
                if a.origin != b.origin || a.semi_angle_deg != 0.0 || b.semi_angle_deg != 0.0 {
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
                // At a fixed azimuth a stationary cylinder has zero radial
                // motion, even when its reconstructed centre is slightly off
                // the screw axis. Keep moving lands on the coaxial proof.
                let stationary = a.radius == b.radius;
                let centre_budget = if stationary {
                    body.tolerance() * 1e-3
                } else {
                    0.0
                };
                let (Some(ra), Some(rb)) = (
                    parallel_cylinder_band(old, origin, axis, centre_budget)?,
                    parallel_cylinder_band(new, origin, axis, centre_budget)?,
                ) else {
                    return Ok(None);
                };
                let radius = Affine {
                    origin: ra
                        .radius
                        .hull(if stationary { rb.radius } else { ra.radius }),
                    rate: if stationary {
                        Ivl::from(0.0)
                    } else {
                        rb.radius - ra.radius
                    },
                };
                let Some(polar) = new.rev().polar_curve() else {
                    return Ok(None);
                };
                let domain = polar.canonical().domain;
                if domain.max() - domain.min() != 360.0 {
                    return Ok(None);
                }
                if adjacent {
                    lands.push(Land {
                        face: id,
                        nominal: [a.radius, b.radius],
                        radius,
                        radius_by_angle: ra.radius_by_angle.max(rb.radius_by_angle),
                    });
                } else {
                    outside.push(radius);
                }
            }
            (SurfaceKind::Plane(old), SurfaceKind::Plane(new)) => {
                if old.position() != new.position() || old.uv_scale() != new.uv_scale() {
                    return Ok(None);
                }
                if adjacent {
                    planes.push(new);
                    cap_ids.push(id);
                } else {
                    outside_planes.push(new);
                }
            }
            _ => return Ok(None),
        }
    }
    let (groups, mut labels) = group_lands(lands);
    let [inner, outer] = groups.as_slice() else {
        return Ok(None);
    };
    let (lower, upper) = (inner.radius, outer.radius);
    let [cap_a, cap_b] = planes.as_slice() else {
        return Ok(None);
    };
    for (label, &id) in cap_ids.iter().enumerate() {
        labels.insert(id, label + 2);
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
    for radius in &outside {
        if !(lower.stays_above(*radius, family) || radius.stays_above(upper, family)) {
            return Err(bad("another cylindrical wall reaches the thread band"));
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
                    boxed(radial.to_array()),
                ),
                rate: dot(
                    subtract(boxed(b.to_array()), boxed(a.to_array())),
                    boxed(radial.to_array()),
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
    let mut radius_max = upper.at(family).hi;
    for r in &outside {
        radius_max = radius_max.max(r.at(family).hi);
    }
    let rise = Ivl::from(motion.pitch()) / Ivl::checked(TAU, TAU);
    let ca = cap_slab(cap_a.position(), origin, axis, rise, radius_max)?;
    let cb = cap_slab(cap_b.position(), origin, axis, rise, radius_max)?;
    let caps = if ca.hi < cb.lo {
        ca.hull(cb)
    } else if cb.hi < ca.lo {
        cb.hull(ca)
    } else {
        return Err(bad("thread endcaps are not proved disjoint"));
    };
    if outside_planes.iter().any(|plane| {
        !plane_clears_thread(
            plane.position(),
            origin,
            axis,
            caps,
            upper.at(family).hi,
            body.tolerance(),
        )
    }) {
        return Ok(None);
    }
    let mut reach = 0.0_f64;
    let mut turns = 0.0_f64;
    let mut displacement = 0.0_f64;
    // A full circular cylinder has no angular support end. At fixed world
    // azimuth, each boundary helix's height changes by G_lambda, so this bound
    // covers every segmented land's axial continuation, including its cap ends.
    for flank in &band.flanks {
        let domain = flank.domain(radii, family, pad)?;
        for group in &groups {
            let radius = group.radius;
            let root = flank.inverse(domain, radius, family)?;
            reach = reach.max(root.height_rate.mag());
            for plane in [cap_a, cap_b] {
                reach = reach.max(cap_axial_motion(
                    plane.position(),
                    axis,
                    rise,
                    Ivl::from(radius_max),
                    &root,
                    radius.rate,
                    group.radius_by_angle,
                )?);
            }
        }
    }
    // The unchanged caps must cover the entire radial disk. Invert the literal
    // placement's Gram matrix; no orthonormality assumption discards its stored
    // tilt. This avoids demanding an irrelevant azimuthal extension proportional
    // to radius/pitch at a moving helix/cap corner. A plane continues exactly, so
    // a cap whose stored support stops short of the disk (a support kept at its
    // face's box) is extended over it: by its overshoot past each side, at the
    // plane's speed along that axis, as that cap's own margin.
    let mut cap_needs = Vec::new();
    for ((plane, height), &id) in [(*cap_a, ca), (*cap_b, cb)].iter().zip(&cap_ids) {
        let (plane, height) = (*plane, *height);
        let scale = plane.uv_scale();
        let [u, v] = cap_disk_parameters(
            plane.position(),
            [scale.x, scale.y],
            origin,
            axis,
            radius_max,
            height,
        )?;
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
        let height = dot(
            subtract(point, boxed(origin.to_array())),
            boxed(axis.to_array()),
        );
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
    if !turns.is_finite() {
        return Err(bad("thread support turns are not finite"));
    }
    Ok(Some(ThreadReach { reach, caps, turns }))
}
