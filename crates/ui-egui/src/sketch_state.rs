//! A sketch's solve state on its rows (#7245): the History strip, the left History and the
//! browser's Sketches folder show the state on the sketch icon (under constrained: orange
//! defining points; fully constrained: points in the line colour; constraints conflict: the whole
//! icon in `error`), and the row's tooltip names the state. An empty sketch keeps its icon as it
//! is.
//!
//! The states come from the solves the model already holds ([`SolvedSketch::report`]): the
//! History reads them in one pass per frame, the browser when it re-indexes an evaluated model.
//! Drawing a row never solves anything. A sketch the model holds no solve for (rolled back behind
//! the history marker) keeps its icon too. The Sketch preference `sketch_state_icons` (on by
//! default) turns it all off: then every sketch row looks as before.
//!
//! [`SolvedSketch::report`]: solidcraft_engine::doc::SolvedSketch

use std::collections::HashMap;

use egui::Color32;

use crate::SolveApp;
use solidcraft_theme::Tokens;

/// A sketch's state as its last solve reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SketchState {
    /// Nothing drawn in it yet.
    Empty,
    /// Degrees of freedom remain.
    Under(usize),
    Full,
    /// The constraints conflict (the solve failed).
    Conflict,
}

impl SketchState {
    pub(crate) fn of(ss: &solidcraft_engine::doc::SolvedSketch) -> SketchState {
        if !ss.report.shown_ok() {
            SketchState::Conflict
        } else if ss.sketch.curves.is_empty() && ss.sketch.wires.is_empty() {
            SketchState::Empty
        } else if ss.report.shown_dof() == 0 {
            SketchState::Full
        } else {
            SketchState::Under(ss.report.shown_dof())
        }
    }

    /// The one colour the whole icon is inked in: the error red for a conflict (the
    /// `sketch_conflict` token of #7244, once it lands, is the one to use). None otherwise: the
    /// icon keeps its artwork.
    pub(crate) fn ink(self, t: &Tokens) -> Option<Color32> {
        (self == SketchState::Conflict).then_some(t.error)
    }

    /// The artwork for a sketch drawn with `icon` in this state: a fully constrained sketch has
    /// its defining points in the line colour (`sketch_full`) instead of the orange of points that
    /// can still move.
    pub(crate) fn icon(self, icon: &'static str) -> &'static str {
        if self == SketchState::Full && icon == "sketch" { "sketch_full" } else { icon }
    }

    /// The state in words, for the row's tooltip.
    pub(crate) fn text(self) -> String {
        match self {
            SketchState::Empty => solidcraft_ui_text::tr("ui.no_geometry_yet").to_string(),
            SketchState::Under(dof) => solidcraft_ui_text::format(
                if dof == 1 { "history.sketch_under_constrained_one" } else { "history.sketch_under_constrained" },
                &[("count", &dof.to_string())],
            ),
            SketchState::Full => solidcraft_ui_text::tr("ui.fully_constrained").to_string(),
            SketchState::Conflict => solidcraft_ui_text::tr("ui.constraints_conflict").to_string(),
        }
    }
}

/// Every solved sketch's state, by its feature id: one pass over the model's solved sketches.
#[derive(Default)]
pub(crate) struct SketchStates(HashMap<u64, SketchState>);

impl SketchStates {
    /// Nothing while the preference is off.
    pub(crate) fn of(app: &SolveApp) -> SketchStates {
        if !app.preferences.sketch_state_icons {
            return SketchStates::default();
        }
        let st = app.session.model.state();
        SketchStates(st.sketches.iter().map(|ss| (ss.feature, SketchState::of(ss))).collect())
    }

    pub(crate) fn get(&self, sketch: u64) -> Option<SketchState> {
        self.0.get(&sketch).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_ink_their_icons_in_the_sketch_colours_and_name_themselves() {
        crate::i18n::install();
        for t in [Tokens::light(), Tokens::dark()] {
            assert_eq!(SketchState::Under(3).ink(&t), None);
            assert_eq!(SketchState::Full.ink(&t), None);
            assert_eq!(SketchState::Conflict.ink(&t), Some(t.error));
            assert_eq!(SketchState::Empty.ink(&t), None);
            assert_eq!(SketchState::Full.icon("sketch"), "sketch_full");
            assert_eq!(SketchState::Under(2).icon("sketch"), "sketch");
            assert_eq!(SketchState::Full.icon("sketch3d"), "sketch3d");
        }
        assert_eq!(SketchState::Under(1).text(), "Under constrained (1 degree of freedom)");
        assert_eq!(SketchState::Under(4).text(), "Under constrained (4 degrees of freedom)");
        assert_eq!(SketchState::Full.text(), "Fully constrained");
        assert_eq!(SketchState::Conflict.text(), "Constraints conflict");
        assert_eq!(SketchState::Empty.text(), "No geometry yet");
    }
}
