#[path = "module_host_agent.rs"]
mod agent;

use crate::SolveApp;
use crate::ui_intent::{
    ActKind, Described, Dimensions, Effect, Frame, Host, HostCaps, InputSource, InstanceEpoch, IntentSink, ModuleId, PointerPrecision, Role, Screen,
    TextEntry,
};
use crate::ui_kit::{
    PresentationState,
    present::{selection_filter, status_line},
};
pub(crate) use agent::Describe;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct DesktopState {
    presentation: PresentationState,
    dispatch_context: Option<egui::Context>,
    selection_filter: std::cell::RefCell<Option<crate::ui_intent::Described>>,
    unplaced: BTreeSet<Role>,
    agent: agent::AgentView,
    frame: u64,
    /// Frame number and document session that produced the snapshot.
    painted: Option<(u64, u64)>,
    navigation_painted: Option<(u64, u64)>,
    navigation: Option<Arc<Described>>,
    navigation_menu: Option<String>,
    notices_painted: Option<(u64, u64)>,
    notices_home: bool,
    overlay_painted: Option<(u64, u64)>,
    search_painted: Option<(u64, u64)>,
    search: Option<Described>,
    closed_search_revision: Option<u64>,
    waiting: Option<(egui::Context, bool)>,
    /// The instance each module last described, which a focus request belongs to.
    instances: BTreeMap<ModuleId, InstanceEpoch>,
    catalog: Option<CatalogPaint>,
    catalog_menu: Option<(crate::ui_intent::NodeId, Vec<crate::ui_intent::Node>)>,
    catalog_opener: Option<(crate::ui_intent::NodeId, egui::Rect)>,
}

struct CatalogPaint {
    viewport: egui::ViewportId,
    frame: u64,
    document: u64,
    tab: String,
    render: bool,
    description: Arc<Described>,
}

struct DesktopHost<'a> {
    ui: Option<&'a mut egui::Ui>,
    ctx: &'a egui::Context,
    state: DesktopState,
    presented: bool,
    status_rect: Option<egui::Rect>,
}

fn desktop_caps() -> HostCaps {
    use ActKind::*;
    HostCaps {
        inputs: BTreeSet::from([InputSource::Mouse, InputSource::Keyboard]),
        hover: true,
        pointer_precision: PointerPrecision::Fine,
        text_entry: TextEntry::Cheap,
        producible: BTreeSet::from([Activate, Set, Select, Pick, Move, Drop, Rename, Expand, Focus, Hover, Dismiss, Gesture, Canvas]),
        dimensions: Dimensions::Flat,
        screen: Screen::Desktop,
    }
}

impl Host for DesktopHost<'_> {
    fn caps(&self) -> HostCaps {
        desktop_caps()
    }

    fn present(&mut self, frame: &Frame, sink: &IntentSink) {
        for module in &frame.modules {
            self.state.instances.insert(module.module.clone(), module.instance.clone());
        }
        // A settle snapshot follows dispatched input. Paint it on the next pass so
        // the edge only consumes space once and a click only posts one activation.
        let Some(ui) = self.ui.as_deref_mut() else { return };
        if self.presented {
            ui.ctx().request_repaint();
            return;
        }
        self.presented = true;
        for module in &frame.modules {
            // Classic placement until the layout catalogue supplies bands (D4, PR-28).
            match module.role {
                Role::StatusLine => self.status_rect = Some(status_line::show(ui, module, sink, &status_spoken)),
                role if self.state.unplaced.insert(role) => log::warn!("UI role {role:?}: no placement yet"),
                _ => {}
            }
        }
    }

    fn apply_effects(&mut self, effects: &[(ModuleId, Effect)]) {
        for (module, effect) in effects {
            if module.as_str() == "navigation"
                && let Effect::OpenMenu { target, .. } = effect
                && let Some(slot) = target.as_str().strip_prefix("navigation/")
                && !slot.contains('/')
                && slot != "context"
            {
                self.state.navigation_menu = Some(slot.to_owned());
                self.ctx.request_repaint();
            }
            if module.as_str() == "catalog"
                && let Effect::OpenMenu { target, context } = effect
                && let Some(children) = context.get("children")
                && let Ok(choices) = serde::Deserialize::deserialize(children)
            {
                self.state.catalog_menu = Some((target.clone(), choices));
                self.ctx.request_repaint();
            }
        }
        let effects: Vec<_> =
            effects.iter().filter_map(|(module, effect)| Some((self.state.instances.get(module)?.clone(), effect.clone()))).collect();
        self.state.presentation.apply_effects(self.ctx, &effects);
    }
}

impl SolveApp {
    /// Snapshot for the OS menu bar, including its bounded recent-file list and the
    /// bindings it can query while the menu remains installed.
    pub fn native_menu_description(&self, recent: &[String]) -> Option<(crate::ui_intent::Node, crate::MenuBindings)> {
        Some(crate::modules::app_menu::AppMenu::new().ok()?.native(self, recent))
    }

    pub(crate) fn app_menu_rows(&self, name: &str) -> Vec<crate::ui_kit::Item> {
        let _language = solidcraft_ui_text::scope(&self.preferences.language);
        self.ui_runtime
            .describe_matching(self, |id| id.as_str() == "app_menu")
            .modules
            .first()
            .map(|m| {
                let mut rows = crate::ui_kit::present::app_menu::rows(m, name);
                command_ids(&mut rows);
                rows
            })
            .unwrap_or_default()
    }

    /// Popup and OS events enter the ordered queue. Home also needs to drain it,
    /// even though that page has no status-line host.
    pub fn activate_menu_item(&mut self, ctx: &egui::Context, item: &crate::ui_kit::Item) {
        use crate::ui_intent::{Act, Intent, NodeId, Phase};
        if !item.enabled {
            return;
        }
        let Some(path) = item.aliases.iter().find_map(|s| s.strip_prefix("intent:")) else { return };
        let Ok(node) = NodeId::new(path) else { return };
        let intent = Intent { node, instance: InstanceEpoch { module: "app_menu".into(), instance: 0 }, act: Act::Activate, phase: Phase::Commit };
        if self.ui_runtime.post().post(intent).is_ok() {
            self.apply_module_intents(ctx);
        }
    }

    pub(crate) fn run_menu_help(&mut self, item: &str) {
        if let Some(ctx) = self.module_presentation.dispatch_context.clone() {
            crate::help::run(self, &ctx, item);
        }
    }

    /// These two Classic menus are placed by their surrounding ribbon or navigation bar.
    pub(crate) fn selection_filter_rows(&self, placement: selection_filter::Placement) -> Vec<crate::ui_kit::Item> {
        let frame = self.ui_runtime.describe_matching(self, |id| id.as_str() == "selection_filter");
        let Some(module) = frame.modules.into_iter().next() else { return Vec::new() };
        let rows = selection_filter::items(&module, placement);
        self.module_presentation.selection_filter.replace(Some(module));
        rows
    }

    #[cfg(test)]
    pub(crate) fn painted_ribbon(&self) -> Option<&Arc<Described>> {
        self.module_presentation.catalog.as_ref().map(|p| &p.description)
    }

    /// The ribbon lives in several hosts (including an animated overlay). All
    /// presentations in this frame borrow the same validated module description.
    pub(crate) fn ribbon_catalog(&mut self, ctx: &egui::Context) -> Option<Arc<Described>> {
        let previous = self.module_presentation.catalog.as_ref();
        let render = crate::render_workspace::active(self);
        if let Some(p) = previous
            && p.viewport == ctx.viewport_id()
            && p.frame == ctx.cumulative_frame_nr()
            && p.document == self.session.uid
            && p.tab == self.ui.tab
            && p.render == render
        {
            return Some(p.description.clone());
        }
        let catalog = self.ui_runtime.placement(self, "catalog", previous.map(|p| &p.description))?;
        self.module_presentation.catalog = Some(CatalogPaint {
            viewport: ctx.viewport_id(),
            frame: ctx.cumulative_frame_nr(),
            document: self.session.uid,
            tab: self.ui.tab.clone(),
            render,
            description: catalog.clone(),
        });
        Some(catalog)
    }

    pub(crate) fn activate_ribbon_node(&mut self, ctx: &egui::Context, node: &crate::ui_intent::NodeId, rect: Option<egui::Rect>) {
        use crate::ui_intent::{Act, Intent, Phase};
        let Some(module) = self.ribbon_catalog(ctx) else { return };
        let intent = Intent { node: node.clone(), instance: module.instance.clone(), act: Act::Activate, phase: Phase::Commit };
        self.dispatch_placed_intent(ctx, &module, intent, rect);
    }

    pub(crate) fn navigation_placement(&mut self, ctx: &egui::Context) -> Option<Arc<Described>> {
        let module = self.ui_runtime.placement(self, "navigation", self.module_presentation.navigation.as_ref())?;
        self.module_presentation.navigation = Some(module.clone());
        self.module_presentation.navigation_painted = Some((ctx.cumulative_frame_nr(), self.session.uid));
        Some(module)
    }

    pub(crate) fn take_navigation_menu(&mut self) -> Option<String> {
        self.module_presentation.navigation_menu.take()
    }

    pub(crate) fn navigation_menu_opened(&mut self, slot: &str) {
        // This viewport already painted the popup in the click frame. Another
        // viewport painting later must not replay its open effect.
        self.module_presentation.navigation_menu.take_if(|pending| pending == slot);
    }

    pub(crate) fn dispatch_placed_intent(
        &mut self,
        ctx: &egui::Context,
        module: &Described,
        intent: crate::ui_intent::Intent,
        rect: Option<egui::Rect>,
    ) {
        let node = intent.node.clone();
        if let Err(error) = self.ui_runtime.post().post(intent) {
            log::warn!("Desktop input for {node}: {error}");
            return;
        }
        let mut rt = std::mem::take(&mut self.ui_runtime);
        let mut host = DesktopHost { ui: None, ctx, state: std::mem::take(&mut self.module_presentation), presented: false, status_rect: None };
        self.module_presentation.catalog_opener = rect.map(|r| (node.clone(), r));
        self.notice_frame.ctx = Some(ctx.clone());
        let mut report = rt.dispatch_placement(self, module, &mut host);
        self.notice_frame.ctx = None;
        self.ui_runtime = rt;
        self.module_presentation = host.state;
        self.module_presentation.agent.applied(self.module_presentation.frame, &mut report);
        ctx.request_repaint();
    }

    pub(crate) fn take_ribbon_menu(&mut self, target: &crate::ui_intent::NodeId) -> Option<Vec<crate::ui_intent::Node>> {
        self.module_presentation.catalog_menu.take_if(|(id, _)| id == target).map(|(_, choices)| choices)
    }

    pub(crate) fn ribbon_opener(&self, node: &crate::ui_intent::NodeId) -> Option<egui::Rect> {
        self.module_presentation.catalog_opener.as_ref().filter(|(id, _)| id == node).map(|(_, rect)| *rect)
    }

    pub(crate) fn record_viewport_module(&mut self, ctx: &egui::Context, id: &str) {
        let stamp = Some((ctx.cumulative_frame_nr(), self.session.uid));
        match id {
            "notices" => {
                self.module_presentation.notices_painted = stamp;
                self.module_presentation.notices_home = self.home.open;
            }
            "viewport_overlay" => self.module_presentation.overlay_painted = stamp,
            _ => {}
        }
    }

    pub(crate) fn describe_modules(&self, ctx: &egui::Context, query: Describe) -> Result<Value, String> {
        let _language = solidcraft_ui_text::scope(&self.preferences.language);
        let state = &self.module_presentation;
        // A page can bypass the module host altogether (e.g. Home). Discard its
        // previous page's visibility once a frame has passed without presentation.
        let window_visible = ctx.input(|i| i.viewport().visible() != Some(false));
        let painted = |stamp: Option<(u64, u64)>| {
            window_visible && stamp.is_some_and(|(frame, uid)| uid == self.session.uid && ctx.cumulative_frame_nr().saturating_sub(frame) <= 1)
        };
        let selected = |id: &ModuleId| query.module.as_ref().is_none_or(|filter| filter == id);
        let cached = |id: &ModuleId| painted(state.painted) && self.ui_runtime.visible.contains(id) && self.module_wanted(id.as_str());
        // The search editor paints at its ribbon anchor, after the module host lays out the status bar.
        let search_shown = |id: &ModuleId| id.as_str() == "search" && !self.home.open && painted(state.search_painted);
        let menu_shown = window_visible
            && (self.native_file_menu || self.help.menu || ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("sc_file_menu")) == Some(true)));
        let navigation_shown =
            |id: &ModuleId| id.as_str() == "navigation" && self.ui.show_navigation_bar && !self.home.open && painted(state.navigation_painted);
        let viewport_shown = |id: &ModuleId| match id.as_str() {
            "viewport_overlay" => !self.home.open && painted(state.overlay_painted),
            "notices" => self.home.open == state.notices_home && painted(state.notices_painted),
            _ => false,
        };
        let shown = |id: &ModuleId| search_shown(id) || navigation_shown(id) || viewport_shown(id) || (id.as_str() == "app_menu" && menu_shown);
        let search = state.search.iter().filter(|m| selected(&m.module) && search_shown(&m.module));
        // The selection filter is shown while one of its menus (ribbon or navigation bar) is on screen.
        let filter_shown = painted(state.painted) && !self.home.open && !solidcraft_ui_registry::handles("intent:selection_filter/").is_empty();
        let filter = state.selection_filter.borrow();
        let visible_filter = filter.iter().filter(|m| filter_shown && selected(&m.module));
        let mut other = self.ui_runtime.describe_matching(self, |id| {
            selected(id)
                && !cached(id)
                && !(search_shown(id) && state.search.is_some())
                && !(id.as_str() == "selection_filter" && filter_shown)
                && (query.all || query.module.is_some() || shown(id))
        });
        // Keep the command catalog ahead of menu placements of the same commands in the agent response.
        other.modules.sort_by_key(|m| m.role == Role::AppMenu);
        let visible = self.ui_runtime.last_frame().modules.iter().filter(|m| cached(&m.module) && selected(&m.module));
        let tools = crate::tool_form::adapter::descriptions(ctx, |instance| tool_panel_open(self.dialog.as_ref(), &self.plugin_menu, instance));
        let modules = visible
            .chain(search)
            .chain(visible_filter)
            .chain(tools.iter().filter(|m| window_visible && !self.home.open && selected(&m.module)))
            .map(|m| (m, true))
            .chain(other.modules.iter().map(|m| (m, shown(&m.module))));
        agent::AgentView::describe(state.frame, modules)
    }

    pub(crate) fn record_search(
        &mut self,
        ctx: &egui::Context,
        search: &crate::modules::command_search::CommandSearch,
        results: crate::modules::command_search::SearchResults,
        input: bool,
    ) {
        use crate::ui_intent::Module;
        self.module_presentation.search_painted = Some((ctx.cumulative_frame_nr(), self.session.uid));
        let closed = (!self.ui.palette_open).then_some(self.sbox.query_revision);
        if closed.is_some() && self.module_presentation.closed_search_revision == closed && self.module_presentation.search.is_some() {
            return;
        }
        self.module_presentation.closed_search_revision = closed;
        let root = if input {
            search.describe(self)
        } else {
            search.tree(search.query_value(self), if self.ui.palette_open { results.into_rows() } else { Vec::new() })
        };
        self.module_presentation.search = Some(Described { module: search.id().clone(), role: search.role(), instance: search.instance(), root });
    }

    /// Whether the app wants a module on screen now (Classic placement, D4).
    fn module_wanted(&self, id: &str) -> bool {
        match id {
            "status" => crate::status_bar::shown(self) && !self.home.open,
            _ => false,
        }
    }

    pub(crate) fn post_module_intents(&mut self, ctx: &egui::Context, p: &Value, reply: Sender<Value>) -> Result<(), String> {
        let dialog = self.dialog.as_ref();
        let plugins = &self.plugin_menu;
        self.module_presentation.agent.enqueue(ctx, p, &self.ui_runtime.post(), reply, |instance| tool_panel_open(dialog, plugins, instance))?;
        self.module_presentation.waiting.get_or_insert_with(|| (ctx.clone(), false));
        ctx.request_repaint();
        Ok(())
    }

    /// Called at the control frame boundary. A minimized window gets logic
    /// ticks only, and some pages can finish a paint without placing modules.
    pub(crate) fn finish_module_replies(&mut self) {
        if let Some((ctx, waited_for_paint)) = self.module_presentation.waiting.take() {
            if waited_for_paint || ctx.input(|i| i.viewport().visible() == Some(false)) {
                self.run_module_frame(&ctx, None);
            } else {
                self.module_presentation.waiting = Some((ctx, true));
            }
        }
        self.module_presentation.agent.reply();
    }

    /// The commands that the intents of a `ui.intent` request target, as engine steps
    /// (`{"command", "params"}`), read from every module's current description.
    pub(crate) fn intent_commands(&self, p: &Value) -> Vec<Value> {
        let nodes: Vec<&str> = match p.get("intents").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(|i| i.get("node").and_then(Value::as_str)).collect(),
            None => p.get("node").and_then(Value::as_str).into_iter().collect(),
        };
        let Ok(frame) = serde_json::to_value(self.ui_runtime.describe_all(self)) else { return Vec::new() };
        let queries = std::iter::once(self.sbox.text.as_str()).chain(
            p.get("intents")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|i| i["node"] == "search/query")
                .filter_map(|i| i.pointer("/act/set/search").and_then(Value::as_str)),
        );
        let mut found: Vec<_> = nodes
            .iter()
            .filter_map(|path| {
                // A preceding intent can add a recent file after this snapshot.
                if path.starts_with("app_menu/file/file.open_recent/") && path.rsplit('/').next().is_some_and(|id| id.starts_with("recent:")) {
                    return Some(serde_json::json!({"command":"ui.file.open_recent"}));
                }
                crate::modules::command_search::result_command(path)
                    .map(|c| serde_json::json!({"command": c.id, "params": null}))
                    .or_else(|| crate::modules::command_search::typed_step(path, queries.clone()))
            })
            .collect();
        let mut pending = vec![&frame];
        while let Some(value) = pending.pop() {
            match value {
                Value::Object(o) => {
                    if let (Some(id), Some(command)) =
                        (o.get("id").and_then(Value::as_str), o.get("kind").and_then(|k| k.pointer("/action/action/command")))
                        && nodes.contains(&id)
                    {
                        found.push(serde_json::json!({"command": command.get("id"), "params": command.get("params")}));
                    }
                    pending.extend(o.values());
                }
                Value::Array(a) => pending.extend(a),
                _ => {}
            }
        }
        // An action without parameters is started, and New Design started so opens a tab of its own.
        for step in &mut found {
            if step["command"] == "file.new" && step["params"].is_null() {
                step["params"] = serde_json::json!({"new_tab": true});
            }
        }
        found
    }

    /// Apply queued intents now, without painting (see `ui.intent` in control.rs).
    pub(crate) fn apply_module_intents(&mut self, ctx: &egui::Context) {
        self.run_module_frame(ctx, None);
        ctx.request_repaint();
    }

    pub(crate) fn present_modules(&mut self, ui: &mut egui::Ui) {
        self.run_module_frame(&ui.ctx().clone(), Some(ui));
    }

    fn run_module_frame(&mut self, ctx: &egui::Context, ui: Option<&mut egui::Ui>) {
        let mut rt = std::mem::take(&mut self.ui_runtime);
        let painting = ui.is_some();
        if painting && self.module_wanted("status") {
            if !rt.visible.contains("status")
                && let Ok(id) = ModuleId::new("status")
            {
                rt.visible.insert(id);
            }
        } else if painting || !self.module_wanted("status") {
            rt.visible.remove("status");
        }
        let mut state = std::mem::take(&mut self.module_presentation);
        if painting {
            state.painted = Some((ctx.cumulative_frame_nr(), self.session.uid));
        }
        let mut host = DesktopHost { ui, ctx, state, presented: false, status_rect: None };
        self.module_presentation.dispatch_context = Some(ctx.clone());
        self.notice_frame.ctx = Some(ctx.clone());
        let mut report = rt.frame(self, &mut host);
        self.notice_frame.ctx = None;
        self.ui_runtime = rt;
        if painting {
            self.shell.status_bar = host.status_rect;
        }
        self.module_presentation = host.state;
        let state = &mut self.module_presentation;
        if report.handled > 0 {
            state.search = None;
        }
        state.frame = state.frame.saturating_add(1);
        state.waiting = None;
        state.agent.applied(state.frame, &mut report);
        for intent in report.stale {
            log::warn!("Stale UI intent for {} ({:?})", intent.node, intent.instance);
        }
        for intent in report.unroutable {
            log::warn!("Unroutable UI intent for {}", intent.node);
        }
        for (module, errors) in report.invalid {
            log::warn!("Invalid UI module {module}: {errors:?}");
        }
        if let Some(ms) = report.repaint_after_ms {
            ctx.request_repaint_after(std::time::Duration::from_millis(ms));
        }
    }
}

/// The status line's accessible names, as the status bar has always spoken them.
fn status_spoken(node: &str, shown: &str) -> Option<String> {
    match node {
        "status/units" => Some(solidcraft_ui_text::format("browser.units", &[("units", shown)])),
        "status/navigation" => Some(solidcraft_ui_text::format("status.navigation", &[("mapping", shown)])),
        _ => None,
    }
}

/// Node ids are lower case; a row the host runs as a command carries the command's own id.
fn command_ids(rows: &mut [crate::ui_kit::Item]) {
    for row in rows {
        if row.id == "ui.appbarcustomize" {
            row.id = "ui.appBarCustomize".into();
        }
        command_ids(&mut row.children);
    }
}

fn tool_panel_open(dialog: Option<&crate::dialogs::Dialog>, plugins: &crate::plugin_menu::State, instance: &crate::ui_intent::InstanceEpoch) -> bool {
    if instance.module == "tool" {
        return dialog.is_some_and(|d| d.opened == instance.instance);
    }
    if instance.module.starts_with("tool:plugin:") {
        return plugins.has_dialog(instance.instance);
    }
    true
}
