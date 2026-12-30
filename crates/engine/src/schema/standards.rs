//! Contract and result types for the command in `cmd/standards.rs`. The Standards window reads the
//! same reply, so the types can be read back too.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// List which standard each part of the design reads by, and where that comes from. It takes no
/// parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct StandardsParams {}

/// What a standard is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StandardArea {
    /// Feature control frames, datum features and dimensions on the model. `value`: iso or asme.
    ModelTolerances,
    /// The welds' symbols in the design. `value`: iso2553_2019_a, iso2553_2019_b or aws_a2_4_2020.
    WeldSymbols,
    /// The limits a weld is built and checked by. `value`: iso5817, iso10042 or aws_d1_1.
    WeldLimits,
    /// Feature control frames, datum features and dimensions on a drawing. `value`: iso or asme.
    DrawingTolerances,
    /// How a drawing writes its numbers. `value`: its drafting profile's id.
    DrawingNumbers,
    /// Which side a drawing's projected views go on. `value`: first or third (angle).
    DrawingProjection,
    /// The weld symbols placed on a drawing. `value`: as weld_symbols.
    DrawingWeldSymbols,
    /// The unit system Insert Part lists the standard parts of first. `value`: metric or inch, as
    /// `parts.library` gives a family's `system`.
    NewFasteners,
    /// The series a new thread or tapped hole starts on. `value`: the series' id, such as
    /// iso_metric_coarse.
    NewThreads,
    /// The thickness new sheet metal starts with: that of the rule it takes when it names none
    /// (`rule`). `value`: the thickness as the rule has it, such as 2.5 mm.
    NewSheetThickness,
}

/// Where a standard comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StandardSource {
    /// Saved with the design, the weld or the drawing: it follows nothing else.
    Chosen,
    /// Nobody chose one: it follows the design's units.
    Units,
    /// Nobody chose one: it follows the size of the drawing's first sheet.
    Paper,
    /// It follows the drawing's tolerances (`drawing_tolerances`).
    Tolerances,
    /// It follows the drawing's numbers (`drawing_numbers`).
    Numbers,
    /// It follows the welds' symbols (`weld_symbols`).
    Symbols,
    /// The design has none: a new weld takes the person's preference, which is not in the design.
    Preference,
    /// The design has none yet: SolidCraft's own applies until it does.
    BuiltIn,
    /// SolidCraft has one only: nothing in the design changes it.
    Fixed,
}

/// One area and the standard it reads by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StandardInUse {
    pub area: StandardArea,
    /// The standard, in the words of the area; null when the design has none, or when a newer
    /// SolidCraft saved it and this one can't read it.
    pub value: Option<String>,
    /// The standard and its edition, for example "ASME Y14.5-2018"; null when there is none, as for
    /// a drafting profile of the shop's own.
    pub edition: Option<String>,
    pub source: StandardSource,
    /// The component that chose it (0 is the design itself). Left out of a `model_tolerances` row
    /// that applies to every component with no row of its own, and of the other areas' rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// The drawing's id, for the drawing areas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<String>,
    /// The welds it applies to, when it doesn't apply to all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub welds: Vec<u64>,
    /// The sheet metal rule the value is from, for `new_sheet_thickness`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// What doesn't match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StandardFindingKind {
    /// A drawing's tolerances read by another standard than those on the model it draws.
    DrawingDiffersFromModel,
    /// A drawing writes its numbers by one standard and its tolerances by another.
    NumbersDifferFromTolerances,
    /// A drawing draws its weld symbols to another standard than the design's welds.
    WeldSymbolsDifferFromModel,
}

/// One mismatch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StandardFinding {
    pub kind: StandardFindingKind,
    /// The drawing it is on.
    pub drawing: String,
    /// What the drawing uses, in the words of its row's `value`.
    pub value: String,
    /// What it is compared with, in the words of that row's `value`.
    pub against: String,
    /// The components whose annotations read by `against` (0 is the design itself) and that the
    /// drawing draws, for `drawing_differs_from_model`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<u64>,
    /// The ids of the drawing's weld symbols that are drawn as `value`, for
    /// `weld_symbols_differ_from_model`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weld_symbols: Vec<String>,
    pub why: String,
    /// What makes the two match, with the commands that do it.
    pub fix: String,
}

/// What `document.standards` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StandardsResult {
    /// The design's areas first, then each drawing's, in the drawings' order, then what is offered
    /// first for new parts (`new_fasteners`, `new_threads`, `new_sheet_thickness`).
    pub standards: Vec<StandardInUse>,
    /// What doesn't match, in the drawings' order.
    pub findings: Vec<StandardFinding>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
