//! Inputs and replies for previewing and saving drawing view breaks.
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BreakBand {
    pub start: f64,
    pub end: f64,
    pub gap_mm: f64,
}

/// Replace the parallel breaks on one saved view. An empty list clears them.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewBreakParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: super::drawing_view::ViewIdParam,
    /// Direction of the cut lines, counterclockwise in the original view plane.
    pub angle_rad: f64,
    #[serde(default = "horizontal_axis")]
    pub shortening_axis: [f64; 2],
    /// Positions in model mm along the cut normal. Each gap is measured on paper.
    #[schemars(length(max = 64))]
    pub breaks: Vec<BreakBand>,
}

#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ViewBreakResult {
    pub view: String,
    pub count: usize,
    pub shortening_mm: f64,
}

/// The breaks a saved view owns, in the same coordinates as the editing command.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SavedBreaks {
    pub angle_rad: f64,
    pub shortening_axis: [f64; 2],
    pub breaks: Vec<BreakBand>,
}

impl From<&solidcraft_doc::drawing::view::ViewBreaks> for SavedBreaks {
    fn from(value: &solidcraft_doc::drawing::view::ViewBreaks) -> Self {
        Self {
            angle_rad: value.line_angle,
            shortening_axis: value.shortening_axis,
            breaks: value.bands.iter().map(|b| BreakBand { start: b.start, end: b.end, gap_mm: b.gap_mm }).collect(),
        }
    }
}

#[derive(Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewParams {
    /// Angle of all break lines, anticlockwise in radians.
    pub angle_rad: f64,
    /// Alignment/shortening axis, normalized by the map. Defaults to horizontal.
    #[serde(default = "horizontal_axis")]
    pub shortening_axis: [f64; 2],
    /// Paper:model scale, such as 1:2.
    pub scale: String,
    /// At most 64 disjoint bands along the cut normal; gaps are paper mm along the shortening axis.
    #[serde(default)]
    pub breaks: Vec<BreakBand>,
    /// At most 2,000 original straight segments. Curves must not be silently approximated.
    #[serde(default)]
    pub lines: Vec<[[f64; 2]; 2]>,
    /// At most 2,000 displayed points to map back for picking; gaps return null.
    #[serde(default)]
    pub paper_points: Vec<[f64; 2]>,
}

#[derive(Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct PreviewResult {
    pub normal: [f64; 2],
    pub shortening_axis: [f64; 2],
    pub shortening_mm: f64,
    pub breaks: Vec<BreakBand>,
    /// Displayed intervals along `normal`, rather than distances along `shortening_axis`.
    pub gaps: Vec<[f64; 2]>,
    pub lines: Vec<[[f64; 2]; 2]>,
    pub model_points: Vec<Option<[f64; 2]>>,
}

fn horizontal_axis() -> [f64; 2] {
    [1.0, 0.0]
}
