//! The extents of an extrusion along its direction.

use crate::Aabb3;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec2Geom;
use cad_values::{Plane, Vec2};

/// Positive and negative wing `(start, end)` intervals for a symmetric-offset extrude with
/// clearance `gap` on each side of the symmetry plane and `half` distance per wing.
#[must_use]
pub fn symmetric_offset_intervals(gap: f64, half: f64) -> [(f64, f64); 2] {
    let gap = gap.abs();
    [(gap, gap + half), (-gap - half, -gap)]
}

/// Reference frame for growth from the midpoint of an open run. The positive
/// axis is either normal to the drawing or perpendicular to its chord in the drawing.
pub fn wall_axis(plane: Plane, a: Vec2, b: Vec2, normal: bool) -> Option<Plane> {
    let dir = if normal {
        plane.normal()
    } else {
        plane.dir_to_world(crate::sketch::line_direction(a, b)?.perp())
    };
    Plane::from_normal(plane.to_world(a.lerp(b, 0.5)), dir)
}

/// Reasons why no finite forward extrusion reaches a target plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallStopError {
    /// The travel direction runs parallel to the target.
    Parallel,
    /// Part of the start already lies on or beyond the target.
    Behind,
    /// The required extent exceeds the supported range.
    OutOfRange,
}

/// A square stop needs just one depth. For a slant or varying start, span the full wall
/// and its projection on the target, then cut back with the exact plane.
/// Returns the distance and whether an exact trim is needed.
pub fn wall_stop_run(
    plane: Plane,
    pts: &[Vec2],
    t: f64,
    extensions: Option<Aabb3>,
    axis: &Plane,
    stop: &Plane,
) -> Result<(f64, bool), WallStopError> {
    if pts.is_empty() {
        return Err(WallStopError::Behind);
    }
    let mut bounds = Aabb3::EMPTY;
    let mut square = crate::vector::directions_aligned(
        axis.normal().into(),
        stop.normal().into(),
        1. - 1e-12,
        true,
    );
    let mut run = 0.;
    for q in pts {
        let p = plane.to_world(*q);
        let ray = Plane { origin: p, ..*axis };
        let hit = stop
            .intersect_ray(p, axis.normal())
            .ok_or(WallStopError::Parallel)?;
        run = ray.height(hit);
        if !(run > 1e-9 && run <= 1e9) {
            return Err(WallStopError::Behind);
        }
        square &= axis.height(p).abs() <= 1e-9;
        bounds.add(p);
    }
    if square {
        return Ok((run, false));
    }
    if let Some(extra) = extensions {
        bounds = bounds.union(&extra);
    }
    let bounds = bounds.inflated(t);
    let projection = bounds.image_bounds(|p| stop.intersect_ray(p, axis.normal()).unwrap_or(p));
    let far = bounds.union(&projection).diagonal();
    if !(far > run && far <= 1e9) {
        return Err(WallStopError::OutOfRange);
    }
    Ok((far, true))
}
