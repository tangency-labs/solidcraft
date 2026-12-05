//! Resolve a flat drawing view's alignment once, keeping the nearest half-turn-equivalent pose.

use cad_values::Vec2;
use solidcraft_math::prelude::*;

use crate::{Refused, Result};

fn refused(reason: &'static str) -> Refused {
    Refused { operation: "flat view alignment", reason }
}

/// The longest of the supplied exact straight outer edges. Equal lengths retain their source order.
/// The caller supplies only actual line segments, never display chords or hole boundaries.
pub fn longest(edges: impl IntoIterator<Item = [Vec2; 2]>) -> Result<[Vec2; 2]> {
    let mut best = None;
    for edge in edges {
        let length = (edge[1] - edge[0]).len();
        if !edge.iter().all(|p| p.is_finite()) || !length.is_finite() {
            return Err(refused("the outer edge is not finite"));
        }
        if length > 0.0 && best.as_ref().is_none_or(|(_, previous)| length > *previous) {
            best = Some((edge, length));
        }
    }
    best.map(|(edge, _)| edge).ok_or_else(|| refused("the flat has no straight outer edge"))
}

/// Additional rotation for `edge` to lie horizontal (`vertical` false) or vertical on paper.
/// `quarter` is the legacy flat turn, `rotation` its existing additional turn, all in degrees.
/// The two undirected solutions differ by 180 degrees; choose the one nearest the current pose.
/// At an exact quarter-turn tie, choose the clockwise solution. The caller applies saved rounding.
pub fn rotation(edge: [Vec2; 2], vertical: bool, quarter: f64, rotation: f64) -> Result<f64> {
    let delta = edge[1] - edge[0];
    if !edge.iter().all(|p| p.is_finite()) || !delta.is_finite() || !quarter.is_finite() || !rotation.is_finite() {
        return Err(refused("the alignment is not finite"));
    }
    if delta == Vec2::ZERO {
        return Err(refused("the selected line has no direction"));
    }
    let target = if vertical { 90.0 } else { 0.0 };
    let angle = delta.y.atan2(delta.x).to_degrees();
    let current = quarter.rem_euclid(360.0) + rotation.rem_euclid(360.0);
    let by = (target - angle - current + 90.0).rem_euclid(180.0) - 90.0;
    Ok((rotation.rem_euclid(360.0) + by).rem_euclid(360.0))
}
