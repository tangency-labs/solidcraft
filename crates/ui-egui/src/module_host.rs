#[path = "module_host_agent.rs"]
mod agent;

use crate::SolveApp;
use crate::ui_intent::{
    ActKind, Dimensions, Effect, Frame, Host, HostCaps, InputSource, InstanceEpoch, IntentSink, ModuleId, PointerPrecision, Role, Screen, TextEntry,
};
use crate::ui_kit::{PresentationState, present::status_line};
pub(crate) use agent::Describe;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct DesktopState {
    presentation: PresentationState,
    unplaced: BTreeSet<Role>,
    agent: agent::AgentView,
    frame: u64,
    /// Frame number and document session that produced the snapshot.
    painted: Option<(u64, u64)>,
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
    description: Arc<Frame>,
}

impl DesktopState {
    fn catalog_for(&self, ctx: &egui::Context, document: u64) -> Option<&Arc<Frame>> {
        self.catalog
            .as_ref()
            .filter(|p| p.viewport == ctx.viewport_id() && p.frame == ctx.cumulative_frame_nr() && p.document == document)
            .map(|p| &p.description)
    }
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
    /// The ribbon lives in several hosts (including an animated overlay). All
    /// presentations in this frame borrow the same validated module description.
    pub(crate) fn ribbon_catalog(&mut self, ctx: &egui::Context) -> Arc<Frame> {
        if let Some(catalog) = self.module_presentation.catalog_for(ctx, self.session.uid) {
            return catalog.clone();
        }
        let catalog = Arc::new(self.ui_runtime.describe_matching(self, |id| id.as_str() == "catalog"));
        self.module_presentation.catalog = Some(CatalogPaint {
            viewport: ctx.viewport_id(),
            frame: ctx.cumulative_frame_nr(),
            document: self.session.uid,
            description: catalog.clone(),
        });
        catalog
    }

    pub(crate) fn activate_ribbon_node(&mut self, ctx: &egui::Context, node: &crate::ui_intent::NodeId, rect: Option<egui::Rect>) {
        use crate::ui_intent::{Act, Intent, Phase};
        let catalog = self.ribbon_catalog(ctx);
        let Some(module) = catalog.modules.first() else { return };
        let intent = Intent { node: node.clone(), instance: module.instance.clone(), act: Act::Activate, phase: Phase::Commit };
        if let Err(error) = self.ui_runtime.post().post(intent) {
            log::warn!("Ribbon input for {node}: {error}");
            return;
        }
        let mut rt = std::mem::take(&mut self.ui_runtime);
        let mut host = DesktopHost { ui: None, ctx, state: std::mem::take(&mut self.module_presentation), presented: false, status_rect: None };
        self.module_presentation.catalog_opener = rect.map(|r| (node.clone(), r));
        let mut report = rt.dispatch_presented(self, &catalog, &mut host);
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

    pub(crate) fn describe_modules(&self, ctx: &egui::Context, query: Describe) -> Result<Value, String> {
        let _language = solidcraft_ui_text::scope(&self.preferences.language);
        let state = &self.module_presentation;
        // A page can bypass the module host altogether (e.g. Home). Discard its
        // previous page's visibility once a frame has passed without presentation.
        let painted = state.painted.is_some_and(|(frame, uid)| uid == self.session.uid && ctx.cumulative_frame_nr().saturating_sub(frame) <= 1)
            && ctx.input(|i| i.viewport().visible() != Some(false));
        let selected = |id: &ModuleId| query.module.as_ref().is_none_or(|filter| filter == id);
        // A preference can hide a module before the next paint: the cached tree is
        // only reported as visible while the app still wants it shown.
        let shown = |id: &ModuleId| painted && self.ui_runtime.visible.contains(id) && self.module_wanted(std::borrow::Borrow::<str>::borrow(id));
        // The toolbar still owns its surface. Keep the control channel's visibility
        // contract for separately placed content, reusing a snapshot from this paint.
        let catalog = state
            .catalog_for(ctx, self.session.uid)
            .and_then(|frame| frame.modules.first())
            .filter(|m| (query.all || query.module.is_some()) && selected(&m.module));
        let hidden = if query.all || query.module.is_some() {
            self.ui_runtime.describe_matching(self, |id| selected(id) && !shown(id) && catalog.is_none_or(|m| m.module != *id))
        } else {
            Frame::default()
        };
        let visible = self.ui_runtime.last_frame().modules.iter().filter(|m| shown(&m.module) && selected(&m.module)).map(|m| (m, true));
        let modules = visible.chain(catalog.into_iter().chain(&hidden.modules).map(|m| (m, false)));
        agent::AgentView::describe(state.frame, modules)
    }

    /// Whether the app wants a module on screen now (Classic placement, D4).
    fn module_wanted(&self, id: &str) -> bool {
        match id {
            "status" => crate::status_bar::shown(self) && !self.home.open,
            _ => false,
        }
    }

    pub(crate) fn post_module_intents(&mut self, ctx: &egui::Context, p: &Value, reply: Sender<Value>) -> Result<(), String> {
        self.module_presentation.agent.enqueue(p, &self.ui_runtime.post(), reply)?;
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
        let mut found = Vec::new();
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
        found
    }

    /// Apply queued intents now, without painting (see `ui.intent` in control.rs).
    pub(crate) fn apply_module_intents(&mut self, ctx: &egui::Context) {
        self.run_module_frame(ctx, None);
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
        let mut report = rt.frame(self, &mut host);
        self.ui_runtime = rt;
        self.shell.status_bar = host.status_rect;
        self.module_presentation = host.state;
        let state = &mut self.module_presentation;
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
