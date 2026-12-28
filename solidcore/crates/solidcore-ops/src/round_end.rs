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
