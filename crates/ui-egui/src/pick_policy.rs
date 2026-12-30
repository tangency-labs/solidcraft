//! The pick policy: which kinds of thing under the pointer count now, so that what lights up is
//! what a click takes.
//!
//! Each party that narrows a pick says so as a set of kinds, in the bits of
//! [`selection::Accept`], and the policy is where they meet:
//! - the open environment ([`crate::environment::ContextualEnvironment::picks`]): Sketch,
//!   Assemble or Form;
//! - the running tool ([`tool_kinds`], a table keyed by command id);
//! - the selection mode and its pick filters ([`crate::selection_mode::kinds`]).
//!
//! What is lit is asked separately ([`lights`]): the hover stays what the pointer is on, which
//! snapping reads, and the highlight leaves out what the running tool does nothing with.
//!
//! Nothing is stored: the sets are read from the app whenever a pick is asked for, so they can't
//! fall behind a tool, a filter or an environment that changed. A dialog's active input still
//! decides its own picks ([`crate::dialogs::Dialog::candidate_on`]), and Pick only in this sketch
//! keeps its own rule ([`crate::sketch_pick_scope`]): neither is a set of kinds alone.

use crate::SolveApp;
use crate::selection::{self, Accept};
use crate::tools::{Kind, Tool};
use crate::viewport::Hit;

/// The handles a dialog or an editor draws in the view (a member end, a centreline, a pattern
/// opening, a T-spline marker): not a kind an input accepts, so a bit of their own.
pub(crate) const HANDLES: Accept = 1 << 31;

/// Every kind a hit can be.
pub(crate) const EVERYTHING: Accept = selection::PROFILES
    | selection::EDGES
    | selection::FACES
    | selection::PLANES
    | selection::AXES
    | selection::VERTICES
    | selection::CURVES
    | selection::SKETCH_POINTS
    | selection::CONSTRUCTION_POINTS
    | selection::CLOUD_POINTS
    | selection::CUT_FACES
    | selection::CUT_EDGES
    | selection::CUT_VERTICES
    | HANDLES;

/// The kind of `hit`: one bit of [`EVERYTHING`]. A sketch point is [`selection::SKETCH_POINTS`]
/// and a sketch curve [`selection::CURVES`] whichever sketch they are in.
pub(crate) fn kind_of(hit: &Hit) -> Accept {
    match hit {
        Hit::SketchCurve { .. } => selection::CURVES,
        Hit::SketchPoint { .. } | Hit::PlacedSketchPoint { .. } | Hit::SketchPoint3d { .. } | Hit::SketchMidpoint { .. } => selection::SKETCH_POINTS,
        Hit::Profile { .. } => selection::PROFILES,
        Hit::Vertex { .. } => selection::VERTICES,
        Hit::Edge { .. } => selection::EDGES,
        Hit::Face { .. } => selection::FACES,
        Hit::CutFace { .. } => selection::CUT_FACES,
        Hit::CutEdge { .. } => selection::CUT_EDGES,
        Hit::CutVertex { .. } => selection::CUT_VERTICES,
        Hit::Plane { .. } => selection::PLANES,
        Hit::Axis { .. } => selection::AXES,
        Hit::ConstructionPoint { .. } => selection::CONSTRUCTION_POINTS,
        Hit::PointCloudPoint { .. } => selection::CLOUD_POINTS,
        Hit::MemberEnd { .. } | Hit::Centreline { .. } | Hit::PatternOpening { .. } | Hit::TsplineMarker { .. } => HANDLES,
    }
}

/// The kinds a click with tool `cmd` acts on. A tool with no row takes everything.
fn tool_kinds(cmd: &str) -> Accept {
    match cmd {
        // It measures seams: a face it ignores lights nothing over the seam colours it draws. A
        // field of it waiting for a body takes its faces too.
        "inspect.continuity" if crate::sketch_tools::between().active.is_some() => selection::EDGES | selection::FACES,
        "inspect.continuity" => selection::EDGES,
        _ => EVERYTHING,
    }
}

/// The kinds the open environment works with; everything with none open.
fn environment_kinds(app: &SolveApp) -> Accept {
    crate::environment::open(app).map_or(EVERYTHING, |env| env.picks(app))
}

/// Whether a click with tool `cmd` acts on `hit`: what is under the pointer lights up only when
/// the tool takes it, so the hover shows what a click does.
pub(crate) fn tool_takes(app: &SolveApp, cmd: &str, hit: &Hit) -> bool {
    let kind = kind_of(hit);
    kind & tool_kinds(cmd) != 0 && kind & environment_kinds(app) != 0
}

/// Whether a click picks `hit` with no dialog and no tool taking it: what the selection mode, the
/// pick filters and the open environment all let through.
pub(crate) fn idle_takes(app: &SolveApp, hit: &Hit) -> bool {
    let kind = kind_of(hit);
    kind & crate::selection_mode::kinds(app) != 0 && kind & environment_kinds(app) != 0
}

/// Whether a click with the running `tool` can act on a model face. Tools outside a sketch keep
/// their faces, and so does every tool of a 3D sketch, where a face gives a point its depth.
fn tool_takes_faces(app: &SolveApp, tool: &Tool) -> bool {
    if !tool.cmd.starts_with("sketch.") || crate::sketch3d::active(app) {
        return true;
    }
    match tool.kind {
        Kind::Brush3d => true,
        Kind::Draw(_) | Kind::HorizontalVertical | Kind::Dimension => false,
        // Parallel, Perpendicular and Tangent take a face as a plane once a drawn 3D curve is
        // among their picks.
        Kind::Pick(_) => crate::tools::plane_pick_open(app, tool),
        Kind::Ext => crate::sketch_tools::picks_model(tool.cmd),
    }
}

/// Whether the running `tool` places points on the plane of an open 2D sketch. Its points snap to
/// corners, woken snap points and the sketch's own geometry, never to a place along a body's edge
/// or a profile's outline. In a 3D sketch model geometry gives a point its depth.
fn places_flat_points(app: &SolveApp, tool: &Tool) -> bool {
    tool.cmd.starts_with("sketch.")
        && crate::sketch_tools::places_points(tool)
        && app.session.active_sketch.is_some()
        && !crate::sketch3d::active(app)
}

/// Whether the hovered `hit` is lit. A face under a sketch tool that takes no face is not: the
/// tool does nothing with it, and lit whole it hides the sketch drawn on it. Nor is a body's edge
/// or a profile under a tool that places points on the sketch ([`places_flat_points`]). Each stays
/// the hover, so its snap points still wake and show ([`crate::snap_wake`]): those are what the
/// tool takes.
pub(crate) fn lights(app: &SolveApp, hit: &Hit) -> bool {
    let Some(tool) = app.tool.as_ref() else { return true };
    match hit {
        Hit::Face { .. } => tool_takes_faces(app, tool),
        Hit::Edge { .. } | Hit::Profile { .. } => !places_flat_points(app, tool),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    #[test]
    fn every_hit_is_one_kind_and_a_tool_without_a_row_takes_them_all() {
        let hits = [
            Hit::Face { body: "B".into(), index: 0, point: Vec3::ZERO },
            Hit::Edge { body: "B".into(), index: 0, mid: Vec3::ZERO, point: Vec3::ZERO },
            Hit::Vertex { body: "B".into(), point: Vec3::ZERO },
            Hit::CutFace { body: "B".into(), plane: 1, point: Vec3::ZERO, face: None },
            Hit::CutEdge { body: "B".into(), plane: 1, mid: Vec3::ZERO, point: Vec3::ZERO },
            Hit::CutVertex { body: "B".into(), plane: 1, point: Vec3::ZERO },
            Hit::Profile { sketch: 1, index: 0 },
            Hit::Plane { name: "XY".into(), point: Vec3::ZERO, feature: None },
            Hit::Axis { name: "X".into(), feature: None },
            Hit::Centreline { line: "l1".into() },
        ];
        let mut seen = 0;
        for hit in &hits {
            let kind = kind_of(hit);
            assert_eq!(kind.count_ones(), 1, "{hit:?}");
            assert_eq!(kind & EVERYTHING, kind, "{hit:?}");
            assert_eq!(seen & kind, 0, "{hit:?} shares a kind with an earlier hit");
            seen |= kind;
            assert_ne!(kind & tool_kinds("sketch.line"), 0, "{hit:?}");
        }
        assert_eq!(tool_kinds("inspect.continuity"), selection::EDGES);
    }
}
