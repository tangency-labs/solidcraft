//! Ordered navigation controls for the active canvas, including their menu choices.
mod menus;
#[cfg(test)]
pub(crate) use menus::saved_view_key;

use crate::navigation::NavCaps;
use crate::navigation_bar::{self, NavigationBar, Slot};
use crate::ui_intent::*;
use crate::{SolveApp, drawing_sheet_page, viewport::NavMode};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

/// What the current canvas lets the camera do: a flat sheet page or a finished render cannot
/// orbit or pick, the Render workspace has its own caps, and the model has the full set.
pub(crate) fn canvas_caps(app: &SolveApp) -> NavCaps {
    if crate::dialogs_sheet::flat_active(app) || crate::render_workspace::result_active(app) || crate::drawing_workspace::active(app) {
        NavCaps { orbit: false, pick: false }
    } else if crate::render_workspace::active(app) {
        NavCaps::RENDER
    } else {
        NavCaps::MODEL
    }
}

pub(crate) const SHEET_ZOOM: &str = "sheet_zoom";
pub(crate) const LINE_WIDTH: &str = "line_width";
pub(crate) const SELECTION_MODE: &str = "selection_mode";
pub(crate) const ISOLATE: &str = "isolate";
/// The standard views and the design's saved ones (#42875).
pub(crate) const VIEWS: &str = "views";

/// An Isolate is in effect, so the Isolate slot is on and a click brings the rest back (#8120).
pub(crate) fn isolating(app: &SolveApp) -> bool {
    app.session.visibility.before_isolate.is_some()
}

/// Something is selected that Isolate keeps: a placement, or a body or one of its faces, edges
/// or vertices; or welds, which the engine's selection does not hold (W64).
pub(crate) fn can_isolate(app: &SolveApp) -> bool {
    use solidcraft_engine::Sel;
    // Select All's whole-body scope counts too.
    app.session.all_bodies_selected()
        || app.session.selection.iter().any(|item| match item {
            Sel::Occurrence { .. } | Sel::Body { .. } => true,
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => !body.is_empty(),
            _ => false,
        })
        || crate::browser::can_isolate_picked_welds(app)
}

/// The page picks by a rule of its own, not the selection mode: an open sketch picks its own
/// geometry, and Render picks through its own filter.
pub(crate) fn own_pick(app: &SolveApp) -> bool {
    app.session.active_sketch.is_some() || crate::render_workspace::active(app)
}

/// Whether the bar shows `slot` on a page with `caps`: the selection mode and Drag only where a
/// click picks by it and a drag moves parts (not where the page picks by a rule of its own,
/// `own_pick`: a sketch's drags edit its geometry).
pub(crate) fn shows(slot: &Slot, caps: NavCaps, own_pick: bool) -> bool {
    caps.shows(slot) && !(own_pick && (slot.id == SELECTION_MODE || slot.id == crate::navigation_slots::DRAG_SCOPE))
}

pub(crate) fn live_preferences(app: &SolveApp) -> std::borrow::Cow<'_, NavigationBar> {
    let prefs = &app.preferences.navigation_bar;
    if !crate::drawing_workspace::active(app) || crate::drawing_sheet_page::active_sheet(app).is_none() {
        return std::borrow::Cow::Borrowed(prefs);
    }
    let has = |id| prefs.slots.iter().any(|slot| slot == id);
    if has(SHEET_ZOOM) && has(LINE_WIDTH) {
        return std::borrow::Cow::Borrowed(prefs);
    }
    let mut prefs = prefs.clone();
    if !has(SHEET_ZOOM) {
        let position = prefs.slots.iter().position(|id| id == "fit").unwrap_or(prefs.slots.len());
        prefs.slots.insert(position.min(navigation_bar::MAX_SLOTS - 1), SHEET_ZOOM.into());
    }
    if !has(LINE_WIDTH) {
        let position = prefs.slots.iter().position(|id| id == "home").map(|index| index + 1).unwrap_or(prefs.slots.len());
        prefs.slots.insert(position.min(navigation_bar::MAX_SLOTS - 1), LINE_WIDTH.into());
    }
    std::borrow::Cow::Owned(prefs)
}

/// A sketch is always drawn orthographic, so the projection controls stay inert until it ends (#2144).
pub(crate) fn projection_locked(app: &SolveApp) -> bool {
    crate::sketch_view::active_sketch(app).is_some()
}

fn message(key: &str) -> Text {
    Text::Msg { id: MessageId(key.into()), args: Default::default() }
}

fn command(id: &str, params: Value) -> ActionRef {
    ActionRef::Command { id: id.into(), params: Some(params) }
}

fn navigation(action: NavigationAction) -> ActionRef {
    ActionRef::Ui(UiAction::ViewNavigation(action))
}

fn node(id: NodeId, kind: NodeKind) -> Node {
    Node { id, kind, hints: Default::default() }
}

fn action(label: &str, icon: &str, target: ActionRef) -> Action {
    Action {
        label: message(label),
        icon: (!icon.is_empty()).then(|| IconRef(icon.into())),
        action: target,
        availability: Availability::Enabled,
        checked: None,
        pressed: false,
        busy: false,
        help: None,
        shortcut: None,
    }
}

pub(crate) fn slot_icon(app: &SolveApp, slot: &Slot) -> &'static str {
    if slot.id == ISOLATE && isolating(app) {
        "unisolate"
    } else if slot.id == LINE_WIDTH {
        if drawing_sheet_page::line_width_is_ideal(app) { "line_width_ideal" } else { "line_width_paper" }
    } else {
        slot.current_icon(crate::navigation_slots::value(&app.ui, slot))
    }
}

fn slot_action(app: &SolveApp, state: &ViewState, slot: &Slot) -> Option<Action> {
    let pressed = state.selected(slot.id);
    let target = match slot.id {
        "look_at" => navigation(NavigationAction::LookAtSelection),
        "projection" => navigation(NavigationAction::SetProjection { perspective: !state.perspective }),
        LINE_WIDTH => navigation(NavigationAction::ToggleLineWidth),
        ISOLATE => command(if pressed { "browser.unisolate" } else { "browser.isolate" }, json!({})),
        _ => {
            let id = slot.command?;
            let params = match id {
                "view.tool" => json!({"tool": if pressed { "none" } else { slot.id }}),
                "view.ambient_occlusion" => json!({"enabled": !pressed}),
                _ => json!({}),
            };
            command(id, params)
        }
    };
    let mut a = action(slot.label, slot_icon(app, slot), target);
    a.shortcut = slot.command.and_then(|id| crate::keymap::display_for(app, id));
    a.help = Some(message(match slot.id {
        ISOLATE if pressed => "navbar.unisolate",
        "projection" if state.projection_locked => "nav.perspective.sketch",
        LINE_WIDTH if pressed => "navbar.line_width.to_paper",
        LINE_WIDTH => "navbar.line_width.to_ideal",
        "zoom" if a.shortcut.is_some() => "navbar.zoom_hold_tip",
        _ => slot.label,
    }));
    a.pressed = pressed;
    if slot.id == "projection" && state.projection_locked {
        a.availability = Availability::Disabled(message("nav.perspective.sketch"));
    } else if slot.id == ISOLATE && !pressed && !state.can_isolate {
        a.availability = Availability::Disabled(message(slot.description));
    }
    Some(a)
}

pub(crate) struct ViewNavigation {
    id: ModuleId,
    displayed: RefCell<Option<CachedBar>>,
}

/// The live inputs to the slots and their menu rows. Pointer activity, window width,
/// and the open menu only change how the host presents the same snapshot.
#[derive(PartialEq)]
struct ViewState {
    caps: NavCaps,
    own_pick: bool,
    sheet_percent: Option<f32>,
    line_width_ideal: bool,
    nav: Option<NavMode>,
    spin: bool,
    pick_mode: solidcraft_engine::PickMode,
    drag_scope: solidcraft_engine::schema::drag_scope::DragScope,
    visual_style: u8,
    use_body_styles: bool,
    projection_locked: bool,
    perspective: bool,
    perspective_setting: bool,
    auto_ortho: bool,
    grid: bool,
    shadow: &'static str,
    ambient_occlusion: bool,
    preset: &'static str,
    axes: bool,
    scale_bar: bool,
    quick_measure: bool,
    browser: bool,
    timeline: bool,
    tool_cursor: bool,
    view_angles: bool,
    agent_cursor: bool,
    chat: Option<bool>,
    isolating: bool,
    can_isolate: bool,
    isolate_others: solidcraft_engine::schema::view_navigation::IsolateShow,
    isolate_pick: bool,
    /// The names of the design's saved views, while the bar has the Views button.
    saved_views: Vec<String>,
}

impl ViewState {
    fn selected(&self, id: &str) -> bool {
        match id {
            "orbit" => self.nav == Some(NavMode::Orbit),
            LINE_WIDTH => self.line_width_ideal,
            "pan" => self.nav == Some(NavMode::Pan),
            "zoom" => self.nav == Some(NavMode::Zoom),
            "spin" => self.spin,
            "projection" => self.perspective,
            "grid" => self.grid,
            "ground_shadow" => self.shadow != "off",
            "ambient_occlusion" => self.ambient_occlusion,
            // On while an Isolate is in effect, in the strong fill (`Catalogue::strong`).
            ISOLATE => self.isolating,
            _ => false,
        }
    }

    fn read(app: &SolveApp) -> Self {
        let prefs = &app.preferences;
        let has_sheet = crate::drawing_workspace::active(app) && drawing_sheet_page::active_sheet(app).is_some();
        Self {
            caps: canvas_caps(app),
            own_pick: own_pick(app),
            sheet_percent: has_sheet.then(|| drawing_sheet_page::navigation_percent(app)),
            line_width_ideal: drawing_sheet_page::line_width_is_ideal(app),
            nav: app.viewport.nav,
            spin: app.viewport.spin,
            pick_mode: app.ui.pick_mode,
            drag_scope: app.ui.drag_scope,
            visual_style: app.ui.visual_style,
            use_body_styles: app.ui.use_body_styles,
            projection_locked: projection_locked(app),
            perspective: app.perspective_view(),
            perspective_setting: app.ui.perspective,
            auto_ortho: app.ui.auto_ortho_faces,
            grid: app.grid_shown(),
            shadow: crate::prefs::ground_shadow_mode(app),
            ambient_occlusion: prefs.ambient_occlusion,
            preset: crate::prefs::graphics_preset(prefs),
            axes: prefs.origin_axes_across_view,
            scale_bar: prefs.scale_bar,
            quick_measure: prefs.quick_measure,
            browser: crate::browser::panel_open(app),
            timeline: crate::timeline::panel_open(app),
            tool_cursor: app.ui.tool_cursor,
            view_angles: prefs.show_view_angles,
            agent_cursor: app.ui.agent_cursor.show,
            chat: crate::agent_chat::shown(app).then_some(app.agent_chat.open),
            isolating: isolating(app),
            can_isolate: prefs.navigation_bar.slots.iter().any(|id| id == ISOLATE) && can_isolate(app),
            isolate_others: prefs.isolate_others,
            isolate_pick: prefs.isolate_others_pick,
            saved_views: if prefs.navigation_bar.slots.iter().any(|id| id == VIEWS) {
                app.session.doc.named_views.iter().map(|view| view.name.clone()).collect()
            } else {
                Vec::new()
            },
        }
    }
}

struct CachedBar {
    state: ViewState,
    slots: Vec<String>,
    language: String,
    profile: String,
    bindings: BTreeMap<String, Vec<String>>,
    /// Where the view is and the shortcut preferences the shown keys depend on (#35620).
    keys: crate::keymap::KeyContext,
    description: Arc<Described>,
}

impl ViewNavigation {
    pub(crate) fn new() -> Result<Self, IdError> {
        Ok(Self { id: ModuleId::new("navigation")?, displayed: RefCell::default() })
    }

    fn tree(&self, app: &SolveApp, state: &ViewState) -> Node {
        let children = self.contents(app, state).inspect_err(|err| log::error!("Invalid navigation node: {err}")).unwrap_or_default();
        node(self.id.as_node_id().clone(), NodeKind::Group { purpose: GroupPurpose::Toolbar, label: None, children })
    }

    fn contents(&self, app: &SolveApp, state: &ViewState) -> Result<Vec<Node>, IdError> {
        let root = self.id.as_node_id();
        let mut children = Vec::new();
        let context = root.child("context")?;
        let mut settings = Vec::new();
        for (id, label, target) in [
            ("customise", "navbar.custom.customise", ActionRef::Ui(UiAction::OpenPanel { panel: "Interface/Navigation bar".into() })),
            ("hide", "navbar.custom.hide", command("view.navigation_bar", json!({"visible":false}))),
            ("reset", "navbar.custom.reset", navigation(NavigationAction::ResetBar)),
        ] {
            settings.push(node(context.child(id)?, NodeKind::Action(action(label, "", target))));
        }
        let mut separators = 0;
        for key in live_preferences(app).slots.iter().take(navigation_bar::MAX_SLOTS) {
            let Some(slot) = navigation_bar::find(key) else { continue };
            if !shows(slot, state.caps, state.own_pick)
                || (slot.id == SHEET_ZOOM && state.sheet_percent.is_none())
                || (slot.id == LINE_WIDTH && state.sheet_percent.is_none())
            {
                continue;
            }
            let id = if slot.id == "separator" {
                separators += 1;
                root.child(&format!("separator:{separators}"))?
            } else {
                root.child(key)?
            };
            let kind = match slot.id {
                "separator" => NodeKind::Separator,
                SHEET_ZOOM | SELECTION_MODE | VIEWS | crate::navigation_slots::DRAG_SCOPE | "visual_style" | "display" => {
                    menus::slot_menu(app, state, slot, &id)?
                }
                _ => {
                    let Some(a) = slot_action(app, state, slot) else { continue };
                    NodeKind::Action(a)
                }
            };
            if slot.id == ISOLATE {
                settings.push(menus::isolate(state, context.child(ISOLATE)?)?);
            }
            if app.preferences.navigation_bar.slots.contains(key) {
                let name = id.as_str().rsplit('/').next().unwrap_or(key);
                let remove = action("navbar.custom.remove_bar", "", navigation(NavigationAction::RemoveSlot { slot: id.clone() }));
                settings.push(node(context.child(&format!("remove:{name}"))?, NodeKind::Action(remove)));
            }
            children.push(node(id, kind));
        }
        children.push(node(context, NodeKind::Menu { label: message("navbar.custom.customise"), icon: None, children: settings }));
        Ok(children)
    }
}

fn find<'a>(node: &'a Node, id: &NodeId) -> Option<&'a Node> {
    if &node.id == id {
        return Some(node);
    }
    match &node.kind {
        NodeKind::Menu { children, .. } | NodeKind::Group { children, .. } => children.iter().find_map(|n| find(n, id)),
        _ => None,
    }
}

fn run(app: &mut SolveApp, target: &ActionRef) {
    match target {
        ActionRef::Command { id, params } => {
            if id.as_str() == "browser.isolate" && crate::browser::isolate_picked_welds(app) {
                return;
            }
            if let Err(error) = app.run(id, params.clone().unwrap_or_else(|| json!({})))
                && matches!(id.as_str(), "browser.isolate" | "browser.unisolate" | "view.isolate_others")
            {
                app.set_status(error, true);
            }
        }
        ActionRef::Ui(UiAction::OpenPanel { panel }) => {
            let _ = crate::prefs::control(app, &json!({"open":panel}));
        }
        ActionRef::Ui(UiAction::ViewNavigation(action)) => match action {
            NavigationAction::LookAtSelection => crate::viewport::look_at_selection(app),
            NavigationAction::SetProjection { perspective } => set_projection(app, *perspective),
            NavigationAction::StandardView { view } => app.animate_view(view),
            // By its own camera, also when it is called as a standard view is.
            NavigationAction::SavedView { name } => crate::browser::restore_saved_view(app, name),
            NavigationAction::SaveView => drop(crate::browser::save_view(app, None)),
            NavigationAction::ToggleLineWidth => drawing_sheet_page::toggle_line_width(app),
            NavigationAction::SheetFit => drawing_sheet_page::fit(app),
            NavigationAction::SheetActualSize => drawing_sheet_page::set_navigation_zoom(app, 1.0),
            NavigationAction::ResetBar => {
                app.preferences.navigation_bar = NavigationBar::default();
                let _ = app.run("view.navigation_bar", json!({"visible":true}));
            }
            NavigationAction::RemoveSlot { slot } => {
                let Some(key) = slot.as_str().rsplit('/').next() else { return };
                let slots = &app.preferences.navigation_bar.slots;
                let index = if let Some(number) = key.strip_prefix("separator:").and_then(|n| n.parse::<usize>().ok()) {
                    slots.iter().enumerate().filter(|(_, key)| key.as_str() == "separator").nth(number.saturating_sub(1)).map(|(i, _)| i)
                } else {
                    slots.iter().position(|id| id == key)
                };
                if let Some(i) = index {
                    let _ = app.preferences.navigation_bar.remove(i);
                }
            }
        },
        _ => {}
    }
}

pub(crate) fn set_projection(app: &mut SolveApp, perspective: bool) {
    if !projection_locked(app) {
        app.ui.auto_ortho_faces = false;
        app.ui.perspective = perspective;
        crate::render_workspace::apply_camera_projection(app);
    }
}

impl Module<SolveApp> for ViewNavigation {
    fn id(&self) -> &ModuleId {
        &self.id
    }
    fn role(&self) -> Role {
        Role::ViewNavigation
    }
    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.id.to_string(), instance: 0 }
    }
    fn describe(&self, app: &SolveApp) -> Node {
        self.tree(app, &ViewState::read(app))
    }

    fn placement(&self, app: &SolveApp) -> Arc<Described> {
        let state = ViewState::read(app);
        let prefs = &app.preferences;
        let mut displayed = self.displayed.borrow_mut();
        if let Some(bar) = displayed.as_ref()
            && bar.state == state
            && bar.slots == prefs.navigation_bar.slots
            && bar.language == prefs.language
            && bar.profile == prefs.keyboard_profile
            && bar.bindings == app.keymap.custom
            && bar.keys == crate::keymap::KeyContext::read(app)
        {
            return bar.description.clone();
        }
        let description = Arc::new(Described { module: self.id.clone(), role: self.role(), instance: self.instance(), root: self.tree(app, &state) });
        *displayed = Some(CachedBar {
            state,
            slots: prefs.navigation_bar.slots.clone(),
            language: prefs.language.clone(),
            profile: prefs.keyboard_profile.clone(),
            bindings: app.keymap.custom.clone(),
            keys: crate::keymap::KeyContext::read(app),
            description: description.clone(),
        });
        description
    }
    fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
        if intent.phase != Phase::Commit || !app.ui.show_navigation_bar {
            return Outcome::default();
        }
        // A preceding intent in this batch may have changed the tool, mode, or selection.
        let current = self.placement(app);
        let Some(target) = find(&current.root, &intent.node) else { return Outcome::default() };
        match (&target.kind, intent.act) {
            (NodeKind::Action(a), Act::Activate) if a.availability == Availability::Enabled => run(app, &a.action),
            (NodeKind::Value(ValueNode { ty: ValueType::Bool, .. }), Act::Set(ValueData::Bool(on))) => match target.id.as_str() {
                "navigation/visual_style/body_styles" => {
                    let _ = app.run("view.body_styles", json!({"enabled": on}));
                }
                "navigation/display/auto_ortho_faces" => app.ui.auto_ortho_faces = on,
                "navigation/display/tool_cursor" => app.ui.tool_cursor = on,
                "navigation/display/agent_cursor" => app.ui.agent_cursor.show = on,
                "navigation/display/agent_chat" => app.agent_chat.open = on,
                _ => return Outcome::default(),
            },
            (NodeKind::Value(ValueNode { ty: ValueType::Number { .. }, .. }), Act::Set(ValueData::Number(percent))) if percent.is_finite() => {
                if target.id.as_str() == "navigation/display/line_width_scale" {
                    drawing_sheet_page::set_line_width_scale(app, percent / 100.0);
                } else {
                    drawing_sheet_page::set_navigation_zoom(app, percent / 100.0);
                }
            }
            (NodeKind::Menu { children, .. }, Act::Activate) => {
                return Outcome {
                    effects: vec![Effect::OpenMenu { target: intent.node, context: json!({"children":children}) }],
                    ..Outcome::default()
                };
            }
            _ => return Outcome::default(),
        }
        Outcome { undo: UndoClass::Ui, ..Outcome::default() }
    }
}
