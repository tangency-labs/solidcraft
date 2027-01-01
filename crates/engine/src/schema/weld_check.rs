//! What the weld check says (#24180 W69).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How a weld stands in the model, the worst of what its builder said of it: ok, nothing off (what the user asked for
/// himself is nothing off); notice, not as asked, or off a standard's value by no more than its last limit; fault, past
/// that limit (ISO: level D's), the weld is not built, or a
/// space it closes in a galvanised part has no hole. A check of the model, not of the weld made.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WeldGrade {
    Ok,
    Notice,
    Fault,
}

/// Check the welds in the model and show or hide the Weld Check colours, the Inspect panel's toggle.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldCheckParams {
    /// True colours each weld's beads by its grade, false shows their own colours; left out, the command toggles them.
    pub enabled: Option<bool>,
    /// True turns the check off, as `enabled: false` does: how a client ends any view status.
    pub clear: Option<bool>,
    /// True reads the vent and drain holes of the welded parts whose finish says hot dip galvanised, while the check is
    /// on: in the background, and slow on a large weldment. Not while an exploded view shows the parts apart. False stops
    /// it.
    pub vents: Option<bool>,
}

/// How far the vent and drain holes of welded parts to be hot dip galvanised are read.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WeldVents {
    /// Not asked for since a part or a bead last changed: nothing is said of the holes.
    Unread,
    Reading,
    Read,
}

/// One thing the check says of a weld.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct WeldFinding {
    /// Weld identity.
    pub weld: u64,
    /// Visible weld number, W1, W2, etc.
    pub number: String,
    /// The label shown in place of the number, where the weld has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// What it is about: gap, overlap, tilt, drift, misalignment, convexity, concavity, throat, leg, leg_along_edge,
    /// leg_over_part, angle, preparation_angle, toe_angle, branch_ratio, face_below_sheets, groove, joins_nothing,
    /// joints_lost, root_gap, root_face, preparation, preparation_thickness, through_thickness, not_built, symbol, runs_into (the bead of a weld made before it),
    /// spots_hidden (with their suppressed sheet); of the weld's record quality_level (against the design's execution class) and
    /// record_empty (what is not filled in); of welded parts whose finish says hot dip galvanised (ISO 14713-2:2009)
    /// vent_missing, vent_size, vent_place, vent_overlap and vent_unread; notice for anything else.
    pub rule: String,
    /// ok: information, nothing off.
    pub grade: WeldGrade,
    /// What the model has, in `unit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The limit it is past, in `unit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// mm or deg; left out for a ratio and where there is no value.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// Where the limit comes from: a standard's clause, "set on this weld", or that it is proposed and no standard gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The builder's words, lengths in the design's unit.
    pub text: String,
}

/// How the welds stand in the model. A weld that is suppressed or a body now is in no count.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldChecked {
    /// Whether the beads are coloured by grade now. A view setting: never saved with the design.
    pub enabled: bool,
    /// Welds with nothing off.
    pub ok: usize,
    /// Welds with a notice that is not past a standard's last limit.
    pub notice: usize,
    /// Welds past a standard's last limit, not built, or round a closed space without a hole in a galvanised part.
    pub fault: usize,
    /// What was said of the welds, the worst first, then in the design's order.
    pub findings: Vec<WeldFinding>,
    /// Beads are still being built: their welds count as they stood before, new ones not yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub building: bool,
    /// How far the vent and drain holes are read; left out where no part whose finish says hot dip galvanised is welded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vents: Option<WeldVents>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

impl From<solidcraft_feature_weld::weld_grade::Grade> for WeldGrade {
    fn from(grade: solidcraft_feature_weld::weld_grade::Grade) -> Self {
        use solidcraft_feature_weld::weld_grade::Grade;
        match grade {
            Grade::Ok => Self::Ok,
            Grade::Notice => Self::Notice,
            Grade::Fault => Self::Fault,
        }
    }
}
