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
#[cfg(test)]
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

    fn capture_host(h: &mut crate::scenario::Harness, name: &str, width: f32, height: f32) {
        let Some(dir) = std::env::var_os("SOLIDCRAFT_TOUCH_HOST_EVIDENCE").map(std::path::PathBuf::from) else { return };
        h.ctx = crate::fonts::test_context();
        h.ctx.enable_accesskit();
        solidcraft_theme::apply(&h.ctx);
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        let mut textures = std::collections::HashMap::new();
        let mut output = egui::FullOutput::default();
        for _ in 0..8 {
            output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), focused: true, ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            });
            crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
        }
        std::fs::create_dir_all(&dir).unwrap();
        crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures).save(dir.join(format!("{name}.png"))).unwrap();
    }

    #[test]
    fn touch_host_describes_the_same_status_nodes_with_its_actual_capabilities() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.call("ui.prefs", json!({"status_bar": true}));
        let desktop = h.call("ui.describe", json!({"module":"status"}))["result"].clone();
        assert_eq!(desktop["caps"]["screen"], "desktop");
        assert_eq!(crate::scenario::rect_of("status:bar").unwrap().height(), 24.0);
        capture_host(&mut h, "desktop-1280x720", 1280.0, 720.0);

        h.app.set_ui_host(crate::UiHost::Touch);
        h.settle();
        let touch = h.call("ui.describe", json!({"module":"status"}))["result"].clone();
        assert_eq!(touch["modules"], desktop["modules"], "one description, independent of presentation");
        assert_eq!(touch["strings"], desktop["strings"]);
        assert_eq!(touch["caps"]["screen"], "tablet");
        assert_eq!(touch["caps"]["pointer_precision"], "coarse");
        assert_eq!(touch["caps"]["text_entry"], "costly");
        assert_eq!(touch["caps"]["hover"], false);
        for source in ["finger", "pen", "mouse", "keyboard"] {
            assert!(touch["caps"]["inputs"].as_array().unwrap().contains(&json!(source)));
        }
        assert!(!touch["caps"]["producible"].as_array().unwrap().contains(&json!("hover")));
        for id in ["status:units", "status:navigation"] {
            let rect = crate::scenario::rect_of(id).unwrap();
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{id}: {rect:?}");
        }
        capture_host(&mut h, "touch-1280x720", 1280.0, 720.0);
        capture_host(&mut h, "touch-480x720", 480.0, 720.0);
        h.app.set_ui_host(crate::UiHost::Desktop);
        h.settle();
        assert_eq!(crate::scenario::rect_of("status:bar").unwrap().height(), 24.0);
    }

    #[test]
    fn finger_and_pen_status_taps_use_the_shared_menu_path_once_without_moving_the_view() {
        use crate::input_sources::{Phase as PointerPhase, PointerEvent, PointerFrame, Source};
        use serde_json::json;
        for source in [Source::Touch, Source::Pen] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.set_ui_host(crate::UiHost::Touch);
            h.call("ui.prefs", json!({"status_bar": true}));
            let camera = h.app.cam;
            for (handle, target) in [("status:units", Target::Units), ("status:navigation", Target::Navigation)] {
                for open in [true, false] {
                    let rect = crate::scenario::rect_of(handle).unwrap();
                    let pos = rect.center();
                    for down in [true, false] {
                        let phase = if down { PointerPhase::Down } else { PointerPhase::Up };
                        let mut pointer = PointerEvent::new(source, 1, phase, pos, 0.0);
                        pointer.buttons = u16::from(down);
                        pointer.button = Some(0);
                        let input = PointerFrame { events: vec![pointer], ..Default::default() };
                        let mut events = vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() },
                        ];
                        // The native adapter reports the pen through pointer events. Only a
                        // finger also supplies egui touch events (and loses its pointer on lift).
                        if source == Source::Touch {
                            events.push(egui::Event::Touch {
                                device_id: egui::TouchDeviceId(1),
                                id: egui::TouchId(1),
                                phase: if down { egui::TouchPhase::Start } else { egui::TouchPhase::End },
                                pos,
                                force: Some(0.5),
                            });
                            if !down {
                                events.push(egui::Event::PointerGone);
                            }
                        }
                        h.frame_with_input(events, input);
                    }
                    h.settle();
                    assert_eq!(h.app.viewport.context_menu.is_some(), open, "{source:?}: {handle}, open={open}");
                    assert_eq!(h.app.menu.target, target);
                    assert_eq!(h.app.cam, camera, "the status bar owns these contacts");
                    assert_eq!(crate::scenario::rect_of("status:bar").unwrap().height(), h.app.module_status_height());
                }
            }
        }
    }

    #[test]
    fn touch_host_survives_preferences_and_logic_only_intents_without_showing_hidden_modules() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.set_ui_host(crate::UiHost::Touch);
        h.app.home.open = false;
        h.app.preferences.status_bar = true;
        let saved = h.app.prefs();
        h.app.load_prefs(&saved);
        h.settle();
        let described = h.call("ui.describe", json!({"module":"status"}))["result"].clone();
        let instance = described["modules"][0]["instance"].clone();
        h.app.home.open = true;
        h.settle();
        let (reply, _) = h.call_queued("ui.intent", json!({"node":"status/units","instance":instance,"act":"activate","phase":"commit"}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(h.app.viewport.context_menu.is_none());
        let hidden = h.call("ui.describe", json!({"module":"status","all":true}))["result"].clone();
        assert_eq!(hidden["caps"]["screen"], "tablet");
        assert_eq!(hidden["modules"][0]["visible"], false);
        assert!(h.app.shell.status_bar.is_none());
        h.app.home.open = false;
        h.settle();
        assert_eq!(crate::scenario::rect_of("status:bar").unwrap().height(), h.app.module_status_height());
    }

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
