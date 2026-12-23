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
//! Nothing is stored: the sets are read from the app whenever a pick is asked for, so they can't
//! fall behind a tool, a filter or an environment that changed. A dialog's active input still
//! decides its own picks ([`crate::dialogs::Dialog::candidate_on`]), and Pick only in this sketch
//! keeps its own rule ([`crate::sketch_pick_scope`]): neither is a set of kinds alone.

use crate::SolveApp;
use crate::selection::{self, Accept};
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
        // It measures seams: a face it ignores lights nothing over the seam colours it draws.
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
