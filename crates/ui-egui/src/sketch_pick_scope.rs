//! Pick only this sketch (#29459): while a sketch is edited and the Sketch Palette's option is
//! on, a pick in the view finds only that sketch's own curves, points and profiles, and an origin
//! axis that is its own x or y axis. Model faces, edges, vertices, planes, other axes,
//! construction points, point clouds and other sketches can't be picked or snapped to. One rule
//! for every pick ([`crate::viewport`]'s `scoped_hits`): a click, a tool's pick, a snap, the hover
//! and Select Other.

use crate::SolveApp;
use crate::viewport::Hit;

/// The sketch tools that take their picks from the model: they still reach it with the option on.
const MODEL_TOOLS: &[&str] =
    &["sketch.include_3d", "sketch.intersect", "sketch.intersection_curve", "sketch.project", "sketch.project_to_surface", "sketch.repair_link"];

/// Whether picks keep to the edited sketch now: the option is on, a sketch is edited in this view,
/// no dialog other than one of the sketch's own takes the pick, and `tool` (the running tool) is
/// none or a sketch tool that doesn't pick in the model.
pub(crate) fn applies(app: &SolveApp, tool: Option<&crate::tools::Tool>) -> bool {
    app.preferences.sketch_picks_inside_only
        && crate::sketch_view::active_sketch(app).is_some()
        && app.dialog.as_ref().is_none_or(|d| matches!(d.kind, crate::dialogs::Kind::SketchModify(_)))
        && tool.is_none_or(|t| t.cmd.starts_with("sketch.") && !MODEL_TOOLS.contains(&t.cmd))
}

/// Whether `hit` belongs to the sketch edited in this view: its own curves, points and profiles
/// (projected ones included), or an origin axis that is its own x or y axis.
pub(crate) fn inside(app: &SolveApp, hit: &Hit) -> bool {
    let active = crate::sketch_view::active_sketch(app);
    match hit {
        Hit::SketchPoint { sketch, .. }
        | Hit::SketchPoint3d { sketch, .. }
        | Hit::PlacedSketchPoint { sketch, .. }
        | Hit::SketchMidpoint { sketch, .. }
        | Hit::SketchCurve { sketch, .. }
        | Hit::Profile { sketch, .. } => active == Some(*sketch),
        // Only an origin axis can be the sketch's own; a construction axis carries its feature.
        Hit::Axis { name, feature: None } => crate::tools::sketch_axis_of(app, name).is_some(),
        Hit::Axis { .. }
        | Hit::Vertex { .. }
        | Hit::Edge { .. }
        | Hit::Face { .. }
        | Hit::Plane { .. }
        | Hit::ConstructionPoint { .. }
        | Hit::PointCloudPoint { .. } => false,
        // The handles of a dialog that is open; `applies` leaves those dialogs alone anyway.
        Hit::MemberEnd { .. } | Hit::Centreline { .. } | Hit::PatternOpening { .. } => true,
    }
}

/// `hits` without what lies outside the edited sketch, when the option applies to `tool`.
pub(crate) fn keep_inside(app: &SolveApp, tool: Option<&crate::tools::Tool>, mut hits: Vec<Hit>) -> Vec<Hit> {
    if applies(app, tool) {
        hits.retain(|hit| inside(app, hit));
    }
    hits
}
