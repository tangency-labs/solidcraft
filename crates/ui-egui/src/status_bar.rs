//! The status bar (Preferences › Interface › Status bar, #7243; off by default): a thin bar
//! along the window's bottom edge, below the History strip, with what is being edited, the open
//! sketch's state in that state's colour, and the design's units. A click on the units opens
//! the Units menu, whose rows run Change Design Units (`document.units`, one undo step). Beside
//! it, the mouse mapping (Preferences › Navigation) opens a menu of the mappings, and picking one
//! sets what that page sets for it (#7023). While the bar is on, the sketch's state is not also
//! painted in the view's top-left corner.
//!
//! The bar is window chrome like the application bar: full width and flat in either workspace
//! layout. It is allocated before the viewport, so the view and everything anchored to its
//! bottom (History, the navigation bar, toasts) sit above it, and it is one of the shell's
//! covered rects.

use crate::SolveApp;
use crate::context_menu::Target;
use crate::ui_intent::{Arg, MessageId, Text};
#[cfg(test)]
use egui::Color32;
#[cfg(test)]
use solidcraft_theme::Tokens;

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    app.present_modules(ui);
}

/// The bar's height (logical pixels).
pub(crate) const HEIGHT: f32 = crate::ui_kit::present::status_line::HEIGHT;

/// The bar is drawn: the preference is on, outside the compact browser embed (which has no
/// application chrome).
pub(crate) fn shown(app: &SolveApp) -> bool {
    app.preferences.status_bar && !app.embedded
}

/// The open sketch's state as its solve reports it.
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
        } else if !crate::sketch_palette::has_geometry(&ss.sketch) {
            SketchState::Empty
        } else if ss.report.shown_dof() == 0 {
            SketchState::Full
        } else {
            SketchState::Under(ss.report.shown_dof())
        }
    }

    pub(crate) fn message(self) -> crate::ui_intent::Text {
        let key = match self {
            Self::Conflict => "ui.constraints_conflict",
            Self::Empty => "ui.no_geometry_yet",
            Self::Full => "ui.fully_constrained",
            Self::Under(1) => "status.under_constrained_one",
            Self::Under(_) => "status.under_constrained",
        };
        let mut args = std::collections::BTreeMap::new();
        if let Self::Under(count) = self {
            args.insert("count".into(), Arg::Text(count.to_string()));
        }
        Text::Msg { id: MessageId(key.into()), args }
    }

    pub(crate) fn tint(self) -> &'static str {
        match self {
            Self::Conflict => "error",
            Self::Empty => "text_dim",
            Self::Full => "sketch_fixed",
            Self::Under(_) => "sketch",
        }
    }

    #[cfg(test)]
    fn text(self) -> String {
        crate::ui_kit::present::resolve(&self.message())
    }

    #[cfg(test)]
    fn colour(self, t: &Tokens) -> Color32 {
        crate::ui_kit::present::status_line::colour(t, self.tint())
    }
}

/// What the bar shows now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Contents<T> {
    /// "Editing Sketch1": the feature whose dialog edits it, else the sketch whose plane is being
    /// redefined, else the open sketch; nothing while idle or while a new feature is set up.
    pub editing: Option<T>,
    /// The open sketch's state.
    pub sketch: Option<SketchState>,
    /// The design's units (`mm`, `cm`, `m`, `in`, `ft`).
    pub units: String,
    /// The mouse mapping's name.
    pub navigation: T,
}

/// Read the model once. The desktop and other hosts receive the same message keys.
pub(crate) fn describe_contents(app: &SolveApp) -> Contents<Text> {
    let st = crate::open_meshing::still_world(app);
    let sketch = app.session.active_sketch.and_then(|id| st.sketch(id));
    let edited = app
        .dialog
        .as_ref()
        .and_then(|d| d.editing)
        .map(|(id, _)| id)
        .or(app.tree.redefine)
        .or(app.session.active_sketch)
        .and_then(|id| app.session.doc.feature(id).map(|f| f.name.clone()).or_else(|| st.sketch(id).map(|ss| ss.name.clone())));
    Contents {
        editing: edited
            .map(|name| Text::Msg { id: MessageId("status.editing".into()), args: [("name".into(), Arg::Text(crate::i18n::tr_name(&name)))].into() }),
        sketch: sketch.map(SketchState::of),
        units: app.session.doc.units.clone(),
        navigation: Text::Msg { id: MessageId(crate::prefs::nav_preset(&app.preferences.nav).label_id.into()), args: Default::default() },
    }
}

#[cfg(test)]
pub(crate) fn contents(app: &SolveApp) -> Contents<String> {
    let Contents { editing, sketch, units, navigation } = describe_contents(app);
    let resolve = crate::ui_kit::present::resolve;
    Contents { editing: editing.as_ref().map(resolve), sketch, units, navigation: resolve(&navigation) }
}

/// Desktop menus anchor to the measured button. A host without screen geometry can
/// still open and close the same target.
pub(crate) fn toggle_menu(app: &mut SolveApp, target: Target) {
    let handle = match target {
        Target::Units => "status:units",
        Target::Navigation => "status:navigation",
        _ => return,
    };
    if app.viewport.context_menu.is_some() && app.menu.target == target {
        crate::context_menu::close(app);
        return;
    }
    let button = solidcraft_ui_registry::rect_of(handle).unwrap_or(egui::Rect::ZERO);
    crate::context_menu::toggle_for(app, button, button.right_top(), target);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_intent_opens_and_closes_units() {
        use crate::ui_intent::{Act, ActionRef, Intent, ModuleId, NodeId, NodeKind, Phase, TestHost, UiAction};
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.home.open = false;
        app.preferences.status_bar = true;
        let mut rt = std::mem::take(&mut app.ui_runtime);
        rt.visible.insert(ModuleId::new("status").unwrap());
        let mut host = TestHost::default();
        rt.frame(&mut app, &mut host);
        let node = NodeId::new("status/units").unwrap();
        let NodeKind::Action(action) = &host.find(&node).unwrap().kind else { panic!("units action") };
        assert_eq!(action.action, ActionRef::Ui(UiAction::OpenMenu { target: node.clone() }));
        let instance = host.last_frame().unwrap().modules[0].instance.clone();
        let click = Intent { node, instance, act: Act::Activate, phase: Phase::Commit };
        for open in [true, false] {
            host.queue(click.clone());
            assert_eq!(rt.frame(&mut app, &mut host).handled, 1);
            assert_eq!(app.viewport.context_menu.is_some(), open);
            assert_eq!(app.menu.target, Target::Units);
        }
    }

    #[test]
    fn sketch_states_take_their_texts_and_the_window_themes_sketch_colours() {
        crate::i18n::install();
        let t = Tokens::light();
        assert_eq!(SketchState::Full.text(), "Fully constrained");
        assert_eq!(SketchState::Conflict.text(), "Constraints conflict");
        assert_eq!(SketchState::Empty.text(), "No geometry yet");
        assert_eq!(SketchState::Under(1).text(), "Under constrained (1 degree of freedom)");
        assert_eq!(SketchState::Under(4).text(), "Under constrained (4 degrees of freedom)");
        assert_eq!(SketchState::Under(4).colour(&t), t.sketch);
        assert_eq!(SketchState::Full.colour(&t), t.sketch_fixed);
        assert_eq!(SketchState::Conflict.colour(&t), t.error);
        // Each state's text reads on the bar in both themes.
        for t in [Tokens::light(), Tokens::dark()] {
            for state in [SketchState::Under(2), SketchState::Full, SketchState::Conflict, SketchState::Empty] {
                let ratio = solidcraft_theme::contrast_ratio(state.colour(&t), t.toolbar);
                assert!(ratio >= 3.0, "{state:?} on the bar: contrast {ratio:.2}");
            }
        }
    }

    /// #23399: the status-bar items are painted by hand, so they lift themselves the way
    /// #23381's shared rows do: a capital's ink sits in the middle of the bar, not low in it.
    #[test]
    fn status_items_read_centred_in_the_bar() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        h.call("ui.prefs", serde_json::json!({"status_bar": true}));
        h.settle();
        for handle in ["status:sketch", "status:editing"] {
            let item = crate::scenario::rect_of(handle).unwrap_or_else(|| panic!("{handle} is drawn"));
            let text = h
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(text) if item.contains(text.pos + text.galley.size() / 2.0) => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{handle}'s text"));
            // A capital in the label's font, laid out alone: where its ink sits in a row.
            let font = text.galley.job.sections[0].format.font_id.clone();
            let job = egui::text::LayoutJob::single_section("H".to_owned(), egui::TextFormat::simple(font, Color32::WHITE));
            let probe = h.ctx.fonts_mut(|fonts| fonts.layout_job(job));
            let ink = text.pos.y + probe.mesh_bounds.center().y;
            assert!((ink - item.center().y).abs() <= 0.5, "{handle}: capital ink at {ink}, the bar's middle at {}", item.center().y);
        }
    }
}
