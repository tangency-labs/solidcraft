//! Where a round to be removed ends against a neighbour that carries the round on: the
//! neighbour meets it along one of the round's own sections, a circle of its radius square to
//! its run (the next round of a tangent chain, running smoothly on from it). Extended past
//! that section, the neighbour only touches the round's other neighbours, so it cannot close
//! the gap; a flat cap in the section's plane can ([`solidcore::blend::feature_executive::EndCap`]).
//!
//! A cylinder's sections are the circles of its radius about its axis, square to it; a
//! torus's are the circles of its minor radius about its spine, in the planes through its axis.
//! A round's supports meet it along its run, never along a section, and a mitre to the next
//! round along an ellipse, so neither is capped.

use solidcore::blend::feature_executive::{
    round_section, round_section_tolerance, EndCap, RoundSection, RoundSurface,
};
use solidcore::math::Vec3;
use solidcore_record::brep::blend::{
    BlendDefinition, RadiusRecord, SupportKindRecord, SupportRecord,
};
use solidcore_record::brep::{Brep as Record, Surface};

use crate::order::{self, Order};
use crate::{Body, Result};

/// Points inside each edge checked to lie on the section, besides its two ends.
const INSIDE: usize = 3;

/// The caps for removing record faces `faces` of `body` (indices into `order`): each
/// neighbour, not a plane, that meets a picked cylinder or torus along a section of it, capped
/// in that section's plane ([`round_section`]). A neighbour meeting the picked faces along two
/// different sections is left out (no one plane caps it). Empty when `order` is not the body's
/// record order.
///
/// # Errors
/// [`crate::Error::Argument`] for a face past `order`; the record's and the kernel's errors.
pub fn round_end_caps(body: &Body, order: &Order, faces: &[usize]) -> Result<Vec<EndCap>> {
    let (record, own) = body.to_record()?;
    if own.faces != order.faces || own.edges != order.edges {
        return Ok(Vec::new());
    }
    let mut found: Vec<(usize, RoundSection)> = Vec::new();
    let mut split: Vec<usize> = Vec::new();
    for (e, edge) in record.edges.iter().enumerate() {
        let on: Vec<usize> = edge.uses.iter().map(|u| u.face as usize).collect();
        let Some(&picked) = on.iter().find(|f| faces.contains(f)) else {
            continue;
        };
        let Some(surface) = record
            .faces
            .get(picked)
            .and_then(|f| round_surface(&f.surface))
        else {
            continue;
        };
        for &n in on.iter().filter(|f| !faces.contains(f)) {
            let Some(face) = record.faces.get(n) else {
                continue;
            };
            if matches!(
                face.surface,
                Surface::Plane { .. } | Surface::PlaneThrough { .. }
            ) {
                continue;
            }
            let mut points = edge_ends(&record, edge.vertices);
            points.extend(body.edge_points(order, e, INSIDE)?.into_iter().map(vec));
            let tol = round_section_tolerance(record.tolerance, edge.tolerance);
            let Some(section) = round_section(&surface, &points, tol) else {
                continue;
            };
            if !continues_round(
                body,
                order,
                &record,
                picked,
                n,
                e,
                edge.vertices,
                faces,
                &surface,
                &face.surface,
                &points,
                &section,
                tol,
            )? {
                continue;
            }
            match found.iter().find(|c| c.0 == n) {
                Some((_, s)) if !s.same_plane(&section, tol) => split.push(n),
                Some(_) => {}
                None => found.push((n, section)),
            }
        }
    }
    found
        .into_iter()
        .filter(|c| !split.contains(&c.0))
        .map(|(n, s)| Ok(s.cap(order::face(order, n)?)))
        .collect()
}

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn edge_ends(record: &Record, [a, b]: [u32; 2]) -> Vec<Vec3> {
    [a, b]
        .iter()
        .filter_map(|&v| record.vertices.get(v as usize))
        .map(|v| vec(v.point))
        .collect()
}

/// A picked face's surface as [`round_section`] reads it: a cylinder or a torus.
fn round_surface(surface: &Surface) -> Option<RoundSurface> {
    match surface {
        Surface::Cylinder { frame, radius } => Some(RoundSurface::Cylinder {
            origin: vec(frame.origin),
            x_axis: vec(frame.x_axis),
            y_axis: vec(frame.y_axis),
            radius: *radius,
        }),
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            ..
        } => Some(RoundSurface::Torus {
            centre: vec(frame.origin),
            x_axis: vec(frame.x_axis),
            y_axis: vec(frame.y_axis),
            major_radius: *major_radius,
            minor_radius: *minor_radius,
        }),
        _ => None,
    }
}

/// Whether neighbour `n` carries the picked round `picked` on across `section` (the next
/// round of its tangent chain), rather than being a later round rolling on `picked` or another
/// curved face that happens to meet `picked` along one of its sections.
#[allow(clippy::too_many_arguments)]
fn continues_round(
    body: &Body,
    order: &Order,
    record: &Record,
    picked_face: usize,
    neighbour_face: usize,
    edge_idx: usize,
    edge_verts: [u32; 2],
    excluded: &[usize],
    picked: &RoundSurface,
    neighbour: &Surface,
    points: &[Vec3],
    section: &RoundSection,
    tol: f64,
) -> Result<bool> {
    Ok(match neighbour {
        Surface::Cylinder { .. } | Surface::Torus { .. } => {
            round_surface(neighbour).is_some_and(|ns| {
                round_section(&ns, points, tol).is_some_and(|s| s.same_section(section, tol))
            })
        }
        Surface::Sphere { frame, radius } => {
            section.is_sphere_great_circle(vec(frame.origin), *radius, tol)
        }
        Surface::BallPatch { center, radius } => {
            section.is_sphere_great_circle(vec(*center), *radius, tol)
        }
        Surface::Blend { definition } => blend_continues(picked, definition, section, tol),
        Surface::Spline { .. } | Surface::RationalSpline { .. } => spline_continues_round(
            body,
            order,
            record,
            picked_face,
            neighbour_face,
            edge_idx,
            edge_verts,
            excluded,
            section,
        )?,
        Surface::Plane { .. }
        | Surface::PlaneThrough { .. }
        | Surface::Cone { .. }
        | Surface::PlacedRevolution { .. }
        | Surface::Sweep { .. } => false,
    })
}

/// Whether a free-form (`Spline` / `RationalSpline`) neighbour `neighbour_face` (as STEP import
/// produces for blend corners and ball corners) continues `picked_face` across `edge_idx`:
///
/// 1. **Shared support continuation**: `neighbour_face` shares an edge with at least one support
///    face of `picked_face` (a face bordering `picked_face` along an edge incident to
///    `edge_verts`). A tangent-chain corner patch stays on the chain's support face, whereas a
///    later round rolling across `picked_face` is separated from `picked_face`'s two supports by
///    the later round's own straight stretches.
/// 2. **Equal-radius ball corner**: `neighbour_face` has no edge on any plane and every analytic
///    round (`Cylinder` / `Torus`) bordering `neighbour_face` across its other edges matches
///    `section`'s radius (with at least one such round edge).
#[allow(clippy::too_many_arguments)]
fn spline_continues_round(
    body: &Body,
    order: &Order,
    record: &Record,
    picked_face: usize,
    neighbour_face: usize,
    edge_idx: usize,
    edge_verts: [u32; 2],
    excluded: &[usize],
    section: &RoundSection,
) -> Result<bool> {
    let mut supports: Vec<usize> = Vec::new();
    for oe in &record.edges {
        let touches_end = oe.vertices[0] == edge_verts[0]
            || oe.vertices[0] == edge_verts[1]
            || oe.vertices[1] == edge_verts[0]
            || oe.vertices[1] == edge_verts[1];
        if !touches_end || !oe.uses.iter().any(|u| u.face as usize == picked_face) {
            continue;
        }
        for u in &oe.uses {
            let f = u.face as usize;
            if f != picked_face
                && f != neighbour_face
                && !excluded.contains(&f)
                && !supports.contains(&f)
            {
                supports.push(f);
            }
        }
    }
    let shares_support = record.edges.iter().any(|oe| {
        oe.uses.iter().any(|u| u.face as usize == neighbour_face)
            && oe
                .uses
                .iter()
                .any(|u| supports.contains(&(u.face as usize)))
    });
    if shares_support {
        return Ok(true);
    }

    // Equal-radius ball corner (e.g. three equal rounds meeting at a STEP spline patch): no edge
    // on a plane, and every other analytic-round neighbour meets it along a section of the same
    // radius.
    let mut saw_matching_round = false;
    for (oe_idx, oe) in record.edges.iter().enumerate() {
        if oe_idx == edge_idx || !oe.uses.iter().any(|u| u.face as usize == neighbour_face) {
            continue;
        }
        for u in &oe.uses {
            let other = u.face as usize;
            if other == neighbour_face {
                continue;
            }
            let Some(other_face) = record.faces.get(other) else {
                continue;
            };
            match &other_face.surface {
                Surface::Plane { .. } | Surface::PlaneThrough { .. } => return Ok(false),
                Surface::Cylinder { radius, .. } => {
                    let oe_tol = round_section_tolerance(record.tolerance, oe.tolerance);
                    if !section.matches_radius(*radius, oe_tol) {
                        return Ok(false);
                    }
                    let Some(ns) = round_surface(&other_face.surface) else {
                        return Ok(false);
                    };
                    let mut pts = edge_ends(record, oe.vertices);
                    pts.extend(
                        body.edge_points(order, oe_idx, INSIDE)?
                            .into_iter()
                            .map(vec),
                    );
                    if round_section(&ns, &pts, oe_tol).is_none() {
                        return Ok(false);
                    }
                    saw_matching_round = true;
                }
                Surface::Torus { minor_radius, .. } => {
                    let oe_tol = round_section_tolerance(record.tolerance, oe.tolerance);
                    if !section.matches_radius(*minor_radius, oe_tol) {
                        return Ok(false);
                    }
                    let Some(ns) = round_surface(&other_face.surface) else {
                        return Ok(false);
                    };
                    let mut pts = edge_ends(record, oe.vertices);
                    pts.extend(
                        body.edge_points(order, oe_idx, INSIDE)?
                            .into_iter()
                            .map(vec),
                    );
                    if round_section(&ns, &pts, oe_tol).is_none() {
                        return Ok(false);
                    }
                    saw_matching_round = true;
                }
                _ => {}
            }
        }
    }
    Ok(saw_matching_round)
}

/// Whether a blend neighbour continues `picked` across `section`: not an offset, not a chamfer,
/// not rolling on `picked` as one of its supports, and (when constant-radius) of `section`'s
/// radius.
fn blend_continues(
    picked: &RoundSurface,
    definition: &BlendDefinition,
    section: &RoundSection,
    tol: f64,
) -> bool {
    let (supports, same_radius) = match definition {
        BlendDefinition::Procedural(d) => {
            let ok = match &d.radius {
                RadiusRecord::Constant { offsets } => {
                    section.matches_radius(offsets[0], tol)
                        && section.matches_radius(offsets[1], tol)
                }
                RadiusRecord::Law(_) | RadiusRecord::EqualSetback => true,
                RadiusRecord::Edge => false,
            };
            (&d.supports, ok)
        }
        BlendDefinition::ExactRound(d) => {
            let ok = d.chamfer.is_none() && section.matches_radius(d.radius, tol);
            (&d.supports, ok)
        }
        BlendDefinition::Offset(_) | BlendDefinition::BlendOffset(_) => return false,
    };
    same_radius && !supports.iter().any(|s| support_is_round(s, picked, tol))
}

/// Whether `support` is the cylinder `picked` itself (a later round rolling on `picked`).
fn support_is_round(support: &SupportRecord, picked: &RoundSurface, tol: f64) -> bool {
    let SupportRecord::Nurbs {
        kind: SupportKindRecord::Cylinder,
        revolution: Some(rev),
        ..
    } = support
    else {
        return false;
    };
    picked.same_cylinder(
        vec(rev.origin),
        vec(rev.x_axis),
        vec(rev.y_axis),
        rev.radius,
        rev.semi_angle_deg,
        tol,
    )
}
