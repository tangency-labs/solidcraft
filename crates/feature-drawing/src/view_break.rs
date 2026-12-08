//! Apply saved breaks to the drawing's original view frame and validated paper curves.
use cad_values::{Seg2, Vec2};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_break::{BreakMap, Invalid, placed};
use solidcraft_geom::drawing_view::ViewFrame;

use crate::{Refused, Result};

pub use placed::{cut_coordinate, same_shortening_axis, zigzag};

fn refused(reason: &'static str) -> Refused {
    Refused { operation: "view break", reason }
}

fn invalid(e: Invalid) -> Refused {
    refused(e.0)
}

fn placement(frame: &ViewFrame) -> Result<placed::Placement> {
    placed::Placement::new(frame.paper_map().apply(Vec2::ZERO), frame.scale().factor()).map_err(invalid)
}

/// A point in the unbroken frame's paper coordinates, shortened on that same frame.
pub fn paper_point(frame: &ViewFrame, map: &BreakMap, paper: Vec2) -> Result<Option<Vec2>> {
    placed::paper_point(&placement(frame)?, map.geometry(), paper).map_err(invalid)
}

/// A displayed point in the original model plane. An empty paper gap has no point.
pub fn model_point(frame: &ViewFrame, map: Option<&BreakMap>, paper: Vec2) -> Result<Option<Vec2>> {
    placed::model_point(&placement(frame)?, map.map(BreakMap::geometry), paper).map_err(invalid)
}

/// Retained pieces of an unbroken straight paper segment, in displayed paper coordinates.
pub fn line(frame: &ViewFrame, map: &BreakMap, a: Vec2, b: Vec2) -> Result<Vec<[Vec2; 2]>> {
    placed::line(&placement(frame)?, map.geometry(), a, b).map_err(invalid)
}

/// Translate an analytic circular arc only when its whole cut-normal support is
/// proved to occupy one retained region, or omit it inside one removed band.
/// Crossings and boundary contacts require curve clipping, which is not supported.
pub fn arc(frame: &ViewFrame, map: &BreakMap, arc: &Seg2) -> Result<Option<Seg2>> {
    placed::arc(&placement(frame)?, map.geometry(), arc).map_err(invalid)
}

/// A conservative box after clipping the original paper box along the same breaks.
pub fn boundary(frame: &ViewFrame, map: &BreakMap, bounds: Aabb2) -> Result<Aabb2> {
    placed::boundary(&placement(frame)?, map.geometry(), bounds).map_err(invalid)
}

/// A pending cut clipped against the original model-plane box, then displayed
/// through the current breaks. A line crossing a removed band can have several parts.
pub fn marker(frame: &ViewFrame, map: Option<&BreakMap>, original_plane_box: Aabb2, angle_rad: f64, coordinate: f64) -> Result<Vec<[Vec2; 2]>> {
    placed::marker(&placement(frame)?, map.map(BreakMap::geometry), original_plane_box, angle_rad, coordinate).map_err(invalid)
}

/// Break boundaries crossing retained strokes. Both ends of every band must meet
/// the profile and continue into the retained side. A surviving exterior edge alone
/// has no retained area and cannot stand in for a crossing.
pub fn end_markers(frame: &ViewFrame, map: &BreakMap, parts: &[[Vec2; 2]]) -> Result<Vec<[Vec2; 2]>> {
    placed::end_markers(&placement(frame)?, map.geometry(), parts).map_err(invalid)
}

#[cfg(test)]
#[path = "view_break_tests.rs"]
mod tests;
