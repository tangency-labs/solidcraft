//! The Constraints section of the Sketch Palette (#26053): every constraint of the sketch being
//! edited as a row, with a toggle that suppresses it (keeps it in the design, leaves it out of
//! every solve). Rows are read from the sketch and its solve report; every change is a command
//! (`select.set`, `sketch.suppress`), so the panel never edits the sketch itself.

use solidcraft_engine::Sel;
use solidcraft_engine::doc::SolvedSketch;

use crate::SolveApp;

/// What a row says about its constraint, in the order the solver's report decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Suppressed,
    Held,
    Failing,
    Redundant,
    Driven,
    Ok,
}

/// Why a constraint cannot be suppressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Held,
    Driven,
    Pattern,
    Offset,
    FollowsOffset,
}

/// One constraint as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub id: String,
    pub kind: &'static str,
    pub dimension: bool,
    /// Millimetres, or degrees for an angle.
    pub value: Option<f64>,
    pub unit: Option<&'static str>,
    pub param: Option<String>,
    pub suppressed: bool,
    pub status: Status,
    /// The curves and points it names, in the inspector's short names.
    pub entities: Vec<String>,
    pub refusal: Option<Refusal>,
}

/// The curves and points the list is narrowed to (empty: every constraint).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub curves: Vec<String>,
    pub points: Vec<String>,
}

/// What a click in the panel asks for; [`apply`] runs it as commands.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    Select { items: Vec<Sel>, add: bool },
    Suppress { id: String, suppressed: bool },
    Menu { id: String, at: egui::Pos2 },
}

/// The rows of a solved sketch, narrowed to `filter`.
pub(crate) fn rows(_ss: &SolvedSketch, _filter: &Filter) -> Vec<Row> {
    Vec::new()
}

/// The filter after the selection changes.
pub(crate) fn next_filter(previous: &Filter, _selection: &[Sel]) -> Filter {
    previous.clone()
}

/// The section's body.
pub(crate) fn section(ui: &mut egui::Ui, _app: &SolveApp) -> Option<Action> {
    crate::ui_kit::section(ui, "constraints", "Constraints", false, |_| ());
    None
}

/// Run what a click asked for.
pub(crate) fn apply(_app: &mut SolveApp, _action: Action) {}

#[cfg(test)]
#[path = "sketch_constraint_list_tests.rs"]
mod tests;
