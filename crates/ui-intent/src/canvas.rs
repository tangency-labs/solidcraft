use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Canvas data is JSON validated against a per-kind schema registered when the kind is first
/// adopted (D7). Every canvas supplies a mandatory semantic fallback node.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CanvasKind {
    TimelineStrip,
    MotionPlot,
    MaterialSphere,
    ViewNavigator,
    AxisCompass,
    PreferenceFigure,
    HoleFigure,
    WeldFigure,
    SketchDimension,
    Chart,
    ManipulationSet,
}
