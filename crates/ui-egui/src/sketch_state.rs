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

    /// The mark a sketch's name follows in the Browser and History with `sketch_state_marks` on:
    /// `(-)` while degrees of freedom remain, `(+)` while its constraints conflict. None when it is
    /// fully constrained or has nothing drawn yet.
    pub(crate) fn mark(self) -> Option<&'static str> {
        match self {
            SketchState::Under(_) => Some("(-)"),
            SketchState::Conflict => Some("(+)"),
            SketchState::Empty | SketchState::Full => None,
        }
    }

    /// `name` as a tree row shows it with `sketch_state_marks` on: after this state's mark, if it
    /// has one. None when the name is shown as it is.
    pub(crate) fn marked(state: Option<SketchState>, on: bool, name: &str) -> Option<String> {
        state.filter(|_| on).and_then(SketchState::mark).map(|mark| format!("{mark} {name}"))
    }

    /// The state in words, for the row's tooltip.
    pub(crate) fn text(self) -> String {
        match self {
            SketchState::Empty => tr!("ui.no_geometry_yet").to_string(),
            SketchState::Under(dof) => solidcraft_ui_text::format(
                if dof == 1 { "history.sketch_under_constrained_one" } else { "history.sketch_under_constrained" },
                &[("count", &dof.to_string())],
            ),
            SketchState::Full => tr!("ui.fully_constrained").to_string(),
            SketchState::Conflict => tr!("ui.constraints_conflict").to_string(),
        }
    }
}

/// The colour sketch `id`'s icon is drawn in, with `state` its solve state when shown: the
/// sketch's own colour (#18115) while it is not being edited, as its finished curves take it in
/// the view, unless its constraints conflict; otherwise its state's ([`SketchState::ink`]). The
/// own colour is read from the design and is drawn whether or not `sketch_state_icons` is on.
pub(crate) fn icon_ink(app: &SolveApp, id: u64, state: Option<SketchState>, t: &Tokens) -> Option<Color32> {
    ink_with(app, id, app.session.doc.sketch_color(id), state, t)
}

/// [`icon_ink`] with the sketch's own colour `own` already looked up. A conflict takes the place of
/// the own colour in red even when `state` is not shown (the preference is off): it is read from
/// the model then. A sketch without its own colour shows no state while the preference is off.
fn ink_with(app: &SolveApp, id: u64, own: Option<[u8; 3]>, state: Option<SketchState>, t: &Tokens) -> Option<Color32> {
    let editing = app.session.active_sketch == Some(id);
    let conflict = || {
        state == Some(SketchState::Conflict) || app.session.model.state().sketch(id).is_some_and(|ss| SketchState::of(ss) == SketchState::Conflict)
    };
    match own.filter(|_| !editing) {
        Some(_) if conflict() => Some(t.error),
        Some([r, g, b]) => Some(Color32::from_rgb(r, g, b)),
        None => state.and_then(|state| state.ink(t)),
    }
}

/// Every solved sketch's state, by its feature id: one pass over the model's solved sketches;
/// and the sketches' own colours (#18115), one pass over the design's features.
#[derive(Default)]
pub(crate) struct SketchStates {
    states: HashMap<u64, SketchState>,
    colors: HashMap<u64, [u8; 3]>,
    /// `sketch_state_icons`: the states colour the icons and name themselves in tooltips.
    icons: bool,
    /// `sketch_state_marks`: the states mark the names ([`SketchState::mark`]).
    marks: bool,
}

impl SketchStates {
    /// No states while both preferences are off; the colours always.
    pub(crate) fn of(app: &SolveApp) -> SketchStates {
        let colors = app
            .session
            .doc
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                solidcraft_engine::doc::FeatureKind::Sketch { sketch, .. } => sketch.view.color.map(|c| (f.id, c)),
                _ => None,
            })
            .collect();
        let (icons, marks) = (app.preferences.sketch_state_icons, app.preferences.sketch_state_marks);
        if !icons && !marks {
            return SketchStates { states: HashMap::new(), colors, icons, marks };
        }
        let st = app.session.model.state();
        SketchStates { states: st.sketches.iter().map(|ss| (ss.feature, SketchState::of(ss))).collect(), colors, icons, marks }
    }

    /// The state the icon and tooltip show: none while `sketch_state_icons` is off.
    pub(crate) fn get(&self, sketch: u64) -> Option<SketchState> {
        self.states.get(&sketch).copied().filter(|_| self.icons)
    }

    /// `name` after its state's mark, while `sketch_state_marks` is on ([`SketchState::marked`]).
    pub(crate) fn marked(&self, sketch: u64, name: &str) -> Option<String> {
        SketchState::marked(self.states.get(&sketch).copied(), self.marks, name)
    }

    /// [`icon_ink`] for `sketch`, from the tables instead of a search of the design.
    pub(crate) fn ink(&self, app: &SolveApp, sketch: u64, t: &Tokens) -> Option<Color32> {
        ink_with(app, sketch, self.colors.get(&sketch).copied(), self.get(sketch), t)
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
