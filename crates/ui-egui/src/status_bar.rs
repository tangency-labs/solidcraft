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

/// Body picks use unique world names. Components and sketches can share display names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parent<'a> {
    Body(&'a str),
    Component(u64),
    Sketch(u64),
}

/// A selection entry is grouped by kind. Only report a parent shared by the
/// entire group. In particular, edges of two bodies never inherit the last body's name.
pub(crate) fn selection_summary(app: &SolveApp) -> Option<String> {
    use solidcraft_engine::{Sel, doc::FeatureKind};
    if !app.session.has_selection() {
        return None;
    }
    let doc = &app.session.doc;
    let active = app.session.active_sketch;
    let mut groups: Vec<(&str, usize, Option<Parent<'_>>)> = Vec::new();
    if app.session.all_bodies_selected() {
        // Select All above the item cap is a scope. Count shown bodies without listing the picks.
        let count = app.session.selected_count().ok()?;
        if count == 0 {
            return None;
        }
        groups.push(("body", count, None));
    }
    let body_count = app.session.selection.iter().filter(|s| matches!(s, Sel::Body { .. })).take(2).count();
    let world = (body_count > 0).then(|| crate::open_meshing::session_world(&app.session));
    let bodies = world.as_ref().filter(|_| body_count > 1).map(|state| state.bodies_by_name());
    for item in &app.session.selection {
        let (kind, parent) = match item {
            Sel::Body { name } => {
                let body = match &bodies {
                    Some(index) => index.get(name.as_str()).copied(),
                    None => world.as_ref().and_then(|state| state.body(name)),
                };
                ("body", body.map(|b| Parent::Component(doc.model_body_component(b))))
            }
            Sel::Face { body, .. } => ("face", Some(Parent::Body(body))),
            Sel::CutFace { body, .. } => ("cut_face", Some(Parent::Body(body))),
            Sel::Edge { body, .. } => ("edge", Some(Parent::Body(body))),
            Sel::Vertex { body, .. } => ("vertex", Some(Parent::Body(body))),
            Sel::Feature { id } => {
                let f = doc.feature(*id);
                let kind = if f.is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. })) { "sketch" } else { "feature" };
                (kind, f.map(|f| Parent::Component(f.component)))
            }
            Sel::SketchCurve { sketch: owner, .. } => ("curve", owner.or(active).map(Parent::Sketch)),
            Sel::ExternalSketchCurve { sketch: id, .. } => ("curve", Some(Parent::Sketch(*id))),
            Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. } => ("point", active.map(Parent::Sketch)),
            Sel::PlacedSketchPoint { sketch: id, .. } | Sel::ExternalSketchPoint { sketch: id, .. } => ("point", Some(Parent::Sketch(*id))),
            Sel::SketchConstraint { .. } => ("constraint", active.map(Parent::Sketch)),
            Sel::Profile { sketch: id, .. } => ("profile", Some(Parent::Sketch(*id))),
            Sel::Occurrence { .. } => ("occurrence", None),
            Sel::Plane { .. } => ("plane", None),
            Sel::Axis { .. } => ("axis", None),
            Sel::ConstructionPoint { .. } | Sel::PointCloudPoint { .. } => ("point", None),
            Sel::Drawing { .. } | Sel::JointOrigin { .. } => ("object", None),
        };
        if let Some((_, count, common)) = groups.iter_mut().find(|g| g.0 == kind) {
            *count += 1;
            if *common != parent {
                *common = None;
            }
        } else {
            groups.push((kind, 1, parent));
        }
    }
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let parts: Vec<_> = groups
        .into_iter()
        .map(|(kind, count, parent)| {
            let plural = if count == 1 { "one" } else { "other" };
            let items = solidcraft_ui_text::format(&format!("status.selected.{kind}_{plural}"), &[("count", &count.to_string())]);
            let name = parent.and_then(|parent| match parent {
                Parent::Body(name) => Some(name),
                Parent::Component(id) => component(app, id),
                Parent::Sketch(id) => doc.feature(id).map(|f| f.name.as_str()),
            });
            match name.filter(|name| !name.is_empty()) {
                Some(name) => tr!("status.selected.parent", items = &items, name = &crate::i18n::tr_name(name)),
                None => items,
            }
        })
        .collect();
    Some(parts.join(solidcraft_ui_text::tr_by_id("forms.selection.separator")))
}

fn component(app: &SolveApp, id: u64) -> Option<&str> {
    app.session.doc.components.iter().find(|c| c.id == id).map(|c| c.name.as_str())
}

pub(crate) fn active_component(app: &SolveApp) -> Option<Text> {
    let id = app.session.active_component;
    let name = if id == 0 { crate::documents::tab_name(app, &app.session) } else { crate::i18n::tr_name(component(app, id)?) };
    Some(Text::Msg { id: MessageId("status.active_component".into()), args: [("name".into(), Arg::Text(name))].into() })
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
        navigation: Text::Msg { id: MessageId(crate::prefs::nav_preset(&app.preferences.navigation.nav).label_id.into()), args: Default::default() },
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
    fn selection_counts_keep_only_shared_parents_and_track_the_active_sketch() {
        use solidcraft_engine::Sel;
        let mut app = SolveApp::new(Default::default(), Default::default());
        assert_eq!(selection_summary(&app), None);
        let edge = |body: &str, index| Sel::Edge { body: body.into(), index, point: [0., 0., 0.].into() };
        app.session.selection = vec![edge("Bracket", 0), edge("Bracket", 1)];
        assert_eq!(selection_summary(&app).as_deref(), Some("2 edges of Bracket"));
        app.session.selection.push(edge("Base", 0));
        app.session.selection.push(Sel::Plane { name: "XY".into(), feature: None });
        assert_eq!(selection_summary(&app).as_deref(), Some("3 edges, 1 plane"));
        app.run("sketch.create", serde_json::json!({"plane":"XY", "name":"Footprint"})).unwrap();
        app.session.selection = vec![Sel::SketchCurve { id: "l1".into(), sketch: None }];
        assert_eq!(selection_summary(&app).as_deref(), Some("1 curve of Footprint"));
        let id = app.session.active_sketch.unwrap();
        app.session.selection = vec![Sel::Feature { id }];
        assert_eq!(selection_summary(&app).as_deref(), Some("1 sketch"));
    }

    #[test]
    fn status_shows_the_active_component_and_body_owner() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let part = app.run("component.create", serde_json::json!({"name":"Bracket"})).unwrap();
        app.run("component.activate", serde_json::json!({"component":part["component"]})).unwrap();
        assert_eq!(crate::ui_kit::present::resolve(&active_component(&app).unwrap()), "Active component: Bracket");
        app.run("solid.box", serde_json::json!({"length":10,"width":10,"height":10,"body_name":"Base"})).unwrap();
        app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Base".into() }];
        assert_eq!(selection_summary(&app).as_deref(), Some("1 body of Bracket"));
    }

    #[test]
    fn status_shows_root_before_any_children_and_counts_only_visible_bodies_in_a_scope() {
        use serde_json::json;
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("component.rename", json!({"component":0,"name":"Bench"})).unwrap();
        assert_eq!(crate::ui_kit::present::resolve(&active_component(&app).unwrap()), "Active component: Bench");
        for (name, x) in [("Base", 0), ("Cover", 20)] {
            app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
        }
        // Exercise the compact representation used above 10,000 bodies on a small design.
        app.session.clear_selection();
        app.session.selection_all_bodies = true;
        assert_eq!(selection_summary(&app).as_deref(), Some("2 bodies"));
        app.session.visibility.hidden_bodies.push("Cover".into());
        assert_eq!(selection_summary(&app).as_deref(), Some("1 body"));
        assert!(app.session.selection.is_empty());
    }

    #[test]
    fn status_finds_the_component_of_a_placed_body_alone_and_in_a_group() {
        use serde_json::json;
        use solidcraft_engine::Sel;
        let mut app = SolveApp::new(Default::default(), Default::default());
        let part = app.run("component.create", json!({"name":"Bracket"})).unwrap();
        app.run("component.activate", json!({"component":part["component"]})).unwrap();
        app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"})).unwrap();
        app.run("component.activate", json!({"component":0})).unwrap();
        app.run("occurrence.copy", json!({"component":part["component"],"translate":[30,0,0]})).unwrap();
        let world = app.session.world_state().unwrap();
        let copy = world.bodies.iter().find(|b| b.name != "Base").unwrap();
        app.session.selection = vec![Sel::Body { name: copy.name.clone() }];
        assert_eq!(selection_summary(&app).as_deref(), Some("1 body of Bracket"));
        app.session.selection.push(Sel::Body { name: "Base".into() });
        assert_eq!(selection_summary(&app).as_deref(), Some("2 bodies of Bracket"));
    }

    #[test]
    fn status_does_not_group_distinct_components_or_sketches_by_display_name() {
        use serde_json::json;
        use solidcraft_engine::Sel;
        let mut app = SolveApp::new(Default::default(), Default::default());
        let mut sketches = Vec::new();
        for name in ["Left", "Right"] {
            let part = app.run("component.create", json!({"name":name})).unwrap();
            app.run("component.activate", json!({"component":part["component"]})).unwrap();
            app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            let id = app.session.active_sketch.unwrap();
            app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[5,5]})).unwrap();
            app.run("sketch.finish", json!({})).unwrap();
            app.run("component.activate", json!({"component":0})).unwrap();
            app.run("component.rename", json!({"component":part["component"],"name":"Bracket"})).unwrap();
            app.session.doc_mut().feature_mut(id).unwrap().name = "Layout".into();
            sketches.push(id);
        }
        app.session.selection = sketches.iter().map(|&id| Sel::Feature { id }).collect();
        assert_eq!(selection_summary(&app).as_deref(), Some("2 sketches"));
        let curve = |owner, id: &str| Sel::SketchCurve { id: id.into(), sketch: Some(owner) };
        app.session.selection = vec![curve(sketches[0], "l1"), curve(sketches[0], "l2")];
        assert_eq!(selection_summary(&app).as_deref(), Some("2 curves of Layout"));
        app.session.selection.push(curve(sketches[1], "l1"));
        assert_eq!(selection_summary(&app).as_deref(), Some("3 curves"));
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

    fn catalog_children(node: &crate::ui_intent::Node) -> &[crate::ui_intent::Node] {
        use crate::ui_intent::NodeKind;
        match &node.kind {
            NodeKind::Group { children, .. } | NodeKind::ActionSet { children, .. } => children,
            _ => &[],
        }
    }

    fn catalog_snapshot(app: &SolveApp) -> crate::ui_intent::Node {
        let frame = app.ui_runtime.describe_matching(app, |id| id.as_str() == "catalog");
        let catalog = frame.modules.into_iter().next().expect("valid registered catalog");
        assert_eq!(catalog.role, crate::ui_intent::Role::CommandCatalog);
        crate::ui_intent::validate(&catalog.root).unwrap(); // Includes duplicate IDs at every depth.
        catalog.root
    }

    fn assert_catalog_parity(app: &SolveApp) {
        use crate::toolbar::{self, MenuPart};
        use crate::ui_intent::{ActionRef, GroupPurpose, NodeKind, Text};
        let root = catalog_snapshot(app);
        assert!(matches!(root.kind, NodeKind::Group { purpose: GroupPurpose::Tabs, .. }));
        let tabs = crate::workspace::visible_tabs(app);
        assert_eq!(catalog_children(&root).len(), tabs.len());
        let mut section_count = 0;
        let mut action_count = 0;
        for (tab, node) in tabs.iter().zip(catalog_children(&root)) {
            let panels = toolbar::ribbon_panels(app, tab);
            assert_eq!(node.id.as_str(), format!("catalog/{}", tab.to_ascii_lowercase().replace(' ', "_")));
            assert_eq!(catalog_children(node).len(), panels.len(), "{tab}");
            section_count += panels.len();
            let start_count = action_count;
            for ((panel, commands, shown), section) in panels.into_iter().zip(catalog_children(node)) {
                let key = panel.to_ascii_lowercase().replace(' ', "_").replace('&', ":26");
                assert_eq!(section.id.as_str(), format!("{}/{key}", node.id));
                let mut expected = Vec::new();
                let visible: Vec<_> = shown.iter().map(|pin| pin.id).collect();
                for &pin in &shown {
                    if crate::toolbar_custom::in_gallery(app, tab, panel, pin.id) {
                        expected.push(pin.id);
                    } else {
                        let (family, selected) = toolbar::ribbon_button(app, tab, panel, pin);
                        expected.push(selected.id);
                        if let Some(family) = family {
                            expected.extend_from_slice(family.commands);
                        }
                    }
                }
                let menu = toolbar::panel_menu_commands(app, &commands, &shown, &visible, false);
                for part in toolbar::menu_parts(app, tab, panel, &menu) {
                    match part {
                        MenuPart::Command(c) => expected.push(c.id),
                        MenuPart::Family { variants, .. } => expected.extend(variants.into_iter().map(|c| c.id)),
                        _ => {}
                    }
                }
                let actual: Vec<_> = catalog_children(section)
                    .iter()
                    .flat_map(catalog_children)
                    .filter_map(|n| {
                        let NodeKind::Action(a) = &n.kind else { panic!("command set child") };
                        let ActionRef::Command { id, .. } = &a.action else { return None };
                        assert!(matches!(a.label, Text::Msg { .. }), "{id}: {:?}", a.label);
                        Some(id.as_str())
                    })
                    .collect();
                action_count += actual.len();
                assert_eq!(actual, expected, "{tab}/{panel}");
                if (*tab, panel) == ("MODEL", "CREATE") {
                    assert_eq!(&actual[..3], ["solid.extrude", "solid.revolve", "solid.hole"]);
                }
            }
            if *tab == "MODEL" {
                eprintln!("Model tab: {} sections, {} command actions", catalog_children(node).len(), action_count - start_count);
            }
        }
        eprintln!("{}: {} tabs, {section_count} sections, {action_count} command actions", app.ui.tab, tabs.len());
    }

    #[test]
    fn catalog_order_matches_model_sketch_and_drawing_ribbons() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.home.open = false;
        assert_catalog_parity(&app);
        app.run("sketch.create", serde_json::json!({"plane":"XY"})).unwrap();
        assert!(crate::workspace::visible_tabs(&app).contains(&"SKETCH"));
        app.preferences.sketch_variants.remember("sketch.rectangle.center");
        assert_catalog_parity(&app);
        app.run("sketch.finish", serde_json::json!({})).unwrap();
        crate::workspace::enter(&mut app, "drawing").unwrap();
        assert_eq!(crate::workspace::visible_tabs(&app), crate::workspace::DRAWING_TABS);
        assert_catalog_parity(&app);
    }

    #[test]
    fn catalog_activation_matches_ribbon_click_and_rejects_unknown_nodes() {
        use crate::ui_intent::{Act, InstanceEpoch, Intent, NodeId, Phase, TestHost};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        h.step(&serde_json::json!({"click":{"handle":"button:solid.extrude"}})).unwrap();
        let clicked = h.app.dialog.as_ref().and_then(|d| d.command());
        assert_eq!(clicked, Some("solid.extrude"));
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.home.open = false;
        let mut rt = std::mem::take(&mut app.ui_runtime);
        let mut host = TestHost::default();
        for path in ["catalog/model/create/solid.extrude", "catalog/model/create/absent"] {
            host.queue(Intent {
                node: NodeId::new(path).unwrap(),
                instance: InstanceEpoch { module: "catalog".into(), instance: 0 },
                act: Act::Activate,
                phase: Phase::Commit,
            });
        }
        let report = rt.frame(&mut app, &mut host);
        assert_eq!(report.handled, 1);
        assert_eq!(report.unroutable.len(), 1);
        assert_eq!(app.dialog.as_ref().and_then(|d| d.command()), clicked);
        assert!(!rt.visible.contains("catalog"));
    }

    #[test]
    fn catalog_split_opens_its_variant_menu_and_disabled_commands_are_inert() {
        use crate::ui_intent::{
            Act, ActionSetPurpose, Availability, Effect, InstanceEpoch, Intent, ModuleId, NodeId, NodeKind, Phase, Priority, TestHost,
        };
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.home.open = false;
        app.run("sketch.create", serde_json::json!({"plane":"XY"})).unwrap();
        app.preferences.ribbon_small_icons = true;
        app.preferences.sketch_variants.remember("sketch.rectangle.two_point");
        let mut rt = std::mem::take(&mut app.ui_runtime);
        rt.visible.insert(ModuleId::new("catalog").unwrap());
        let mut host = TestHost::default();
        rt.frame(&mut app, &mut host);
        let find = |path| host.find(&NodeId::new(path).unwrap()).unwrap();
        let split = find("catalog/sketch/create/split:sketch.rectangle.two_point");
        let NodeKind::ActionSet { purpose: ActionSetPurpose::Split { default }, children, .. } = &split.kind else { panic!("split") };
        assert_eq!(&children[0].id, default);
        let previous_primary = default.clone();
        assert_eq!(children[0].hints.priority, Some(Priority::Essential));
        assert_eq!(children[1].hints.priority, Some(Priority::Overflow));
        assert!(matches!(find("catalog/sketch/create/gallery").kind, NodeKind::ActionSet { purpose: ActionSetPurpose::Gallery, .. }));
        let exit = find("catalog/sketch/finish_sketch");
        assert!(matches!(catalog_children(exit)[0].kind, NodeKind::ActionSet { purpose: ActionSetPurpose::Exit, .. }));
        let post = |host: &mut TestHost, node: &str| {
            host.queue(Intent {
                node: NodeId::new(node).unwrap(),
                instance: InstanceEpoch { module: "catalog".into(), instance: 0 },
                act: Act::Activate,
                phase: Phase::Commit,
            });
        };
        post(&mut host, "catalog/sketch/create/split:sketch.rectangle.two_point/dropdown");
        assert_eq!(rt.frame(&mut app, &mut host).handled, 1);
        let [(_, Effect::OpenMenu { target, context })] = host.effects() else { panic!("variant menu") };
        assert_eq!(target.as_str(), "catalog/sketch/create/split:sketch.rectangle.two_point");
        let choices = context["children"].as_array().unwrap();
        assert_eq!(choices.len(), crate::sketch_families::family("sketch.rectangle.center").unwrap().commands.len());
        let center = choices.iter().find(|c| c["kind"]["action"]["action"]["command"]["id"] == "sketch.rectangle.center").unwrap();
        let center = center["id"].as_str().unwrap().to_owned();
        app.preferences.ribbon_click_ends_tool = true;
        post(&mut host, &center);
        post(&mut host, &center);
        assert_eq!(rt.frame(&mut app, &mut host).handled, 2);
        assert_eq!(app.tool.as_ref().map(|t| t.cmd), Some("sketch.rectangle.center"));
        assert!(host.find(&previous_primary).is_none());
        let disabled = host
            .last_frame()
            .unwrap()
            .modules
            .iter()
            .flat_map(|m| catalog_children(&m.root))
            .flat_map(catalog_children)
            .flat_map(catalog_children)
            .flat_map(catalog_children)
            .find(|n| matches!(&n.kind, NodeKind::Action(a) if matches!(a.availability, Availability::Disabled(_))))
            .unwrap()
            .id
            .clone();
        let rev = app.session.revision;
        post(&mut host, disabled.as_str());
        assert_eq!(rt.frame(&mut app, &mut host).handled, 1);
        assert_eq!(app.session.revision, rev);
        assert_eq!(app.tool.as_ref().map(|t| t.cmd), Some("sketch.rectangle.center"));
    }

    #[test]
    fn catalog_render_stage_actions_follow_job_readiness() {
        use crate::ui_intent::{ActionRef, Availability, NodeKind};
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.home.open = false;
        crate::workspace::enter(&mut app, "render").unwrap();
        let root = catalog_snapshot(&app);
        let jobs = &catalog_children(&catalog_children(&root)[0])[0];
        let actions = catalog_children(&catalog_children(jobs)[0]);
        assert_eq!(actions.len(), 2);
        for (node, id) in actions.iter().zip(["render.start", "render.cancel"]) {
            let NodeKind::Action(action) = &node.kind else { panic!("stage action") };
            assert_eq!(action.action, ActionRef::Command { id: id.into(), params: None });
            assert_eq!(action.availability == Availability::Enabled, crate::render_workspace::job_ready(&app, id).is_ok());
        }
    }

    #[test]
    fn catalog_units_activation_toggles_without_a_ribbon_opener() {
        use crate::ui_intent::{Act, InstanceEpoch, Intent, NodeId, Phase, TestHost};
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.home.open = false;
        let mut rt = std::mem::take(&mut app.ui_runtime);
        let mut host = TestHost::default();
        for open in [true, false] {
            host.queue(Intent {
                node: NodeId::new("catalog/manage/design/document.units").unwrap(),
                instance: InstanceEpoch { module: "catalog".into(), instance: 0 },
                act: Act::Activate,
                phase: Phase::Commit,
            });
            assert_eq!(rt.frame(&mut app, &mut host).handled, 1);
            assert_eq!(app.viewport.context_menu.is_some(), open);
            assert_eq!(app.menu.target, crate::context_menu::Target::Units);
        }
    }

    #[test]
    fn catalog_hidden_description_has_translated_labels_and_engine_toggle_state() {
        use crate::ui_intent::{ModuleId, NodeId, NodeKind, TestHost};
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "de".into();
        let result = h.call("ui.describe", json!({"module":"catalog"}));
        let view = &result["result"];
        let module = &view["modules"][0];
        assert_eq!(view["modules"].as_array().unwrap().len(), 1);
        assert_eq!(module["id"], "catalog");
        assert_eq!(module["visible"], false);
        assert_eq!(module["role"], "command_catalog");
        let model = &module["root"]["kind"]["group"]["children"][0];
        let sections = model["kind"]["group"]["children"].as_array().unwrap();
        let create = sections.iter().find(|s| s["id"] == "catalog/model/create").unwrap();
        let extrude = &create["kind"]["group"]["children"][0]["kind"]["action_set"]["children"][0];
        assert_eq!(extrude["id"], "catalog/model/create/solid.extrude");
        let label = extrude["kind"]["action"]["label"]["msg"]["id"].as_str().unwrap();
        assert_eq!(view["strings"][label], h.app.tr_command("solid.extrude", "Extrude"));
        let set = &create["kind"]["group"]["children"][0];
        eprintln!(
            "{}",
            json!({"id":create["id"], "kind":{"group":{"purpose":create["kind"]["group"]["purpose"], "children":[{
                "id":set["id"], "kind":{"action_set":{"purpose":set["kind"]["action_set"]["purpose"], "children":[{
                    "id":extrude["id"], "kind":{"action":{"label":extrude["kind"]["action"]["label"], "action":extrude["kind"]["action"]["action"]}}
                }]}}
            }]}}})
        );
        let mut rt = std::mem::take(&mut h.app.ui_runtime);
        rt.visible.insert(ModuleId::new("catalog").unwrap());
        let mut host = TestHost::default();
        let id = NodeId::new("catalog/inspect/surface_quality/inspect.zebra").unwrap();
        for on in [false, true] {
            if on {
                h.app.session.execute("inspect.zebra", &json!({})).unwrap();
            }
            rt.frame(&mut h.app, &mut host);
            let NodeKind::Action(action) = &host.find(&id).unwrap().kind else { panic!("toggle") };
            let state = solidcraft_engine::cmd::state::command_state(&h.app.session, &crate::toolbar::state_overlay(&h.app), "inspect.zebra");
            assert_eq!(action.checked, state.checked);
            assert_eq!(action.checked, Some(on));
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
