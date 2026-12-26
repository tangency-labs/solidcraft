//! Apply saved breaks to the drawing's original view frame and validated paper curves.
use cad_values::{Seg2, Vec2};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_break::{BreakMap, Invalid, placed};
use solidcraft_geom::drawing_view::ViewFrame;

use crate::{Refused, Result};

pub use placed::{CutStroke, MAX_CUT_WORK, cut_coordinate, same_shortening_axis, zigzag};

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

/// Whether the straight line through unbroken paper points `a` and `b` keeps its direction on the
/// broken view: an angle laid out on it shows as it measures.
pub fn keeps_direction(frame: &ViewFrame, map: &BreakMap, a: Vec2, b: Vec2) -> Result<bool> {
    placed::keeps_direction(&placement(frame)?, map.geometry(), a, b).map_err(invalid)
}

/// Retained pieces of an unbroken straight paper segment, in displayed paper coordinates.
pub fn line(frame: &ViewFrame, map: &BreakMap, a: Vec2, b: Vec2) -> Result<Vec<[Vec2; 2]>> {
    placed::line(&placement(frame)?, map.geometry(), a, b).map_err(invalid)
}

/// Retained pieces of an unbroken circular paper arc, split exactly at the break lines it
/// crosses, in displayed paper coordinates and the arc's order.
pub fn arc(frame: &ViewFrame, map: &BreakMap, arc: &Seg2) -> Result<Vec<Seg2>> {
    placed::arc(&placement(frame)?, map.geometry(), arc).map_err(invalid)
}

/// An unbroken paper stroke cut at the breaks, each retained run in displayed paper
/// coordinates; curves other than circular arcs as chords within `chord_mm` on paper. It spends
/// `left`, the view's remaining cutting work (start it at [`MAX_CUT_WORK`]).
pub fn stroke(frame: &ViewFrame, map: &BreakMap, path: &[Seg2], chord_mm: f64, left: &mut usize) -> Result<CutStroke> {
    placed::stroke(&placement(frame)?, map.geometry(), path, chord_mm, left).map_err(invalid)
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

/// Break marks of cut strokes ([`stroke`]): their outlines cross a break line only at their cut
/// points, where a removed part met it, so a stroke that only touches a line is no crossing.
pub fn cut_end_markers(frame: &ViewFrame, map: &BreakMap, parts: &[[Vec2; 2]], cut_points: &[Vec2]) -> Result<Vec<[Vec2; 2]>> {
    placed::cut_end_markers(&placement(frame)?, map.geometry(), parts, cut_points).map_err(invalid)
}

#[cfg(test)]
#[path = "view_break_tests.rs"]
mod tests;
