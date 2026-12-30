//! Taking a region out of an indexed triangle mesh: which triangles reach into the space some
//! half-spaces share, and which holes of what stays that opened. No point is added or moved, and
//! a triangle goes whole or stays whole.
//!
//! Deviations: no upstream counterpart. No recursion.

use crate::mesh_holes::Hole;
use crate::prelude::*;
use cad_values::Vec3;
use std::collections::HashSet;

/// The inner side of a plane: a point of it and its normal, which points away from the region.
pub type Side = (Vec3, Vec3);

/// The sides of the convex solid with these flat faces, each a point of it and its unit normal in
/// either direction, and these corners. `None` when a corner lies more than `tolerance` out of a
/// face's plane on both sides of it: the solid isn't convex. Or when a value isn't finite.
#[must_use]
pub fn convex_sides(faces: &[Side], corners: &[Vec3], tolerance: f64) -> Option<Vec<Side>> {
    if faces.len() < 4 || !corners.iter().all(|p| p.is_finite()) {
        return None;
    }
    faces
        .iter()
        .map(|&(on, normal)| {
            let normal = normal.normalized().filter(|_| on.is_finite())?;
            let within = |out: Vec3| corners.iter().all(|&p| (p - on).dot(out) <= tolerance);
            // A flat "solid" lies in the plane: it has no inside.
            match (within(normal), within(-normal)) {
                (true, false) => Some((on, normal)),
                (false, true) => Some((on, -normal)),
                _ => None,
            }
        })
        .collect()
}

/// For each triangle, whether some of it lies deeper than `tolerance` in the region that all
/// `sides` (unit normals) share. One that only touches the region from outside, or lies in one of
/// its planes, doesn't. One with a corner that isn't there or isn't finite doesn't either.
#[must_use]
pub fn reaches_into(triangle: [Vec3; 3], sides: &[Side], tolerance: f64) -> bool {
    if sides.is_empty() || !triangle.iter().all(|p| p.is_finite()) {
        return false;
    }
    let depth = |p: Vec3, &(on, out): &Side| (on - p).dot(out);
    // Most triangles lie outside one of the planes.
    if sides
        .iter()
        .any(|side| triangle.iter().all(|&p| depth(p, side) <= tolerance))
    {
        return false;
    }
    let mut kept: Vec<Vec3> = triangle.to_vec();
    let mut next: Vec<Vec3> = Vec::with_capacity(8);
    for side in sides {
        next.clear();
        let round = kept.iter().cycle().skip(1);
        for (&p, &q) in kept.iter().zip(round) {
            let (a, b) = (depth(p, side), depth(q, side));
            if a >= 0.0 {
                next.push(p);
            }
            if (a > 0.0 && b < 0.0) || (a < 0.0 && b > 0.0) {
                next.push(p + (q - p) * (a / (a - b)));
            }
        }
        std::mem::swap(&mut kept, &mut next);
        if kept.is_empty() {
            return false;
        }
    }
    // The depths are linear, so the middle of what is left is as deep as its corners are on
    // average: it lies on a plane only when all of it does.
    let middle = kept.iter().fold(Vec3::ZERO, |sum, &p| sum + p) / kept.len() as f64;
    sides.iter().all(|side| depth(middle, side) > tolerance)
}

/// The corners the triangles use, in their order, and the triangles over those.
#[must_use]
pub fn compact(positions: &[Vec3], triangles: &[[u32; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut place: Vec<Option<u32>> = vec![None; positions.len()];
    for &corner in triangles.iter().flatten() {
        if let Some(slot) = place.get_mut(corner as usize) {
            *slot = Some(0);
        }
    }
    let mut used = Vec::new();
    for (slot, &p) in place.iter_mut().zip(positions) {
        if slot.is_some() {
            *slot = u32::try_from(used.len()).ok();
            used.push(p);
        }
    }
    let to = |corner: u32| place.get(corner as usize).copied().flatten();
    let over = triangles
        .iter()
        .filter_map(|&[a, b, c]| Some([to(a)?, to(b)?, to(c)?]));
    let over = over.collect();
    (used, over)
}

/// Those of `holes`, found in what is left of a mesh, that taking `removed` out of it opened or
/// changed: the ones with a corner of a removed triangle on their rim.
#[must_use]
pub fn opened(holes: &[Hole], removed: &[[u32; 3]]) -> Vec<usize> {
    let gone: HashSet<u32> = removed.iter().flatten().copied().collect();
    let touched = |hole: &Hole| hole.rim.iter().any(|corner| gone.contains(corner));
    let which = holes.iter().enumerate().filter(|(_, hole)| touched(hole));
    which.map(|(i, _)| i).collect()
}

#[cfg(test)]
#[path = "mesh_region_tests.rs"]
mod tests;
