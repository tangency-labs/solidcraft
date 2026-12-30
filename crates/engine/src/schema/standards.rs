//! Contract and result types for the command in `cmd/standards.rs`. The Standards window reads the
//! same reply, so the types can be read back too.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// List which standard each part of the design reads by, and where that comes from. With `standard`
/// it sets the one the whole design follows instead, in one undo step, or with `dry_run` says what
/// that would change.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StandardsParams {
    /// The standard for the whole design. A component or a drawing with one of its own keeps it, and
    /// no tolerance value is converted. Units, language, paper and projection stay as they are.
    #[serde(default)]
    pub standard: Option<DesignStandardName>,
    /// The areas that stay as they are.
    #[serde(default)]
    pub keep: Vec<DesignArea>,
    /// Say what the switch would do, and change nothing.
    #[serde(default)]
    pub dry_run: bool,
}

/// A standard for the whole design.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DesignStandardName {
    /// By the design's units, and each drawing by its first sheet. The design saves nothing for it.
    Automatic,
    Iso,
    Asme,
}

impl DesignStandardName {
    /// The id a design saves it by.
    pub fn id(self) -> &'static str {
        use solidcraft_doc::design_standard::{ASME, AUTOMATIC, ISO};
        match self {
            DesignStandardName::Automatic => AUTOMATIC,
            DesignStandardName::Iso => ISO,
            DesignStandardName::Asme => ASME,
        }
    }
}

/// What follows the design's standard together, and can stay behind together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DesignArea {
    /// Feature control frames, datum features and dimensions on the model.
    ModelTolerances,
    /// The drawings' tolerances and how they write their numbers.
    Drawings,
    /// The welds' symbols and with them their limits, as `weld.standard` sets them.
    WeldSymbols,
    /// The system that standard parts and sheet thicknesses are offered in first.
    FirstChoice,
}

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
    /// It follows the standard chosen for the whole design (`design_standard`).
    Design,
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

/// The standard the whole design follows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DesignStandardInUse {
    /// automatic, iso, asme, or the name that a newer SolidCraft saved.
    pub id: String,
    /// Whether this SolidCraft has it.
    pub known: bool,
    /// What a newer SolidCraft saved in it that this one can't read, by its field in the design.
    /// Those areas read as with automatic, and saving keeps them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<String>,
}

/// What a switch of the design's standard does to one area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AreaOutcome {
    /// It follows the new standard.
    Changed,
    /// It reads as before: it had that standard, or everything in it has one of its own.
    Unchanged,
    /// It is named in `keep`.
    Kept,
    /// It can't follow and stays as it is, for the reason in `refused`. The other areas switch.
    Refused,
}

/// One thing that the new standard has no form for. It stays in the design as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StandardAttention {
    /// A feature control frame on the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    /// The drawing that `drawing_frame` is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<String>,
    /// A feature control frame on that drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_frame: Option<String>,
    pub why: String,
}

/// Why an area can't follow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StandardRefusal {
    /// The weld that has no symbol or no size in the new standard.
    pub weld: u64,
    pub why: String,
}

/// One area in a switch of the design's standard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StandardChange {
    pub area: DesignArea,
    pub outcome: AreaOutcome,
    /// The standard and edition before and after, as a row's `edition`, or metric or inch for
    /// `first_choice`. Null when it is not one for the whole area: drawings can differ, and new welds
    /// take the person's preference in a design with none.
    pub before: Option<String>,
    pub after: Option<String>,
    /// How many feature control frames and datum features read by another standard than before.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tolerances: usize,
    /// The drawings that are drawn differently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawings: Vec<String>,
    /// The welds whose symbols change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub welds: Vec<u64>,
    /// What the new standard refuses and the one before did not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_attention: Vec<StandardAttention>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<StandardRefusal>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// What `document.standards` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StandardsResult {
    /// The standard the whole design follows, after the switch when there was one.
    pub design_standard: DesignStandardInUse,
    /// What a switch did to each area, or would do (`dry_run`). Left out without `standard`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<StandardChange>,
    /// Whether `changes` is only what the switch would do.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// The design's areas first, then each drawing's, in the drawings' order, then what is offered
    /// first for new parts (`new_fasteners`, `new_threads`, `new_sheet_thickness`). Empty in the
    /// reply to a switch, and `findings` too: ask again without `standard` for them.
    pub standards: Vec<StandardInUse>,
    /// What doesn't match, in the drawings' order.
    pub findings: Vec<StandardFinding>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
