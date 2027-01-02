//! Opt-in plugin workspaces. Declarations are data; hooks never own the live session.
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::json;
use sha2::{Digest, Sha256};
use solidcraft_engine::panels::*;
use solidcraft_engine::plugin::ui::{DesignKind, DockZone, WorkspaceSpec};

use crate::{SolveApp, plugins};

pub(crate) const PREFERENCES_KEY: &str = "plugin_workspace";

type HookReply = Result<solidcraft_engine::plugin::PanelUpdates, String>;
type CommandQueue = Rc<RefCell<VecDeque<(String, String)>>>;

#[derive(Clone)]
pub(crate) struct Workspace {
    pub id: String,
    pub plugin: plugins::Plugin,
    pub spec: WorkspaceSpec,
}

#[derive(Clone, PartialEq, Eq)]
struct HookDocument {
    session: u64,
    id: String,
}
impl HookDocument {
    fn current(app: &SolveApp) -> Self {
        Self { session: app.session.uid, id: app.session.document_id.clone() }
    }
    fn is_current(&self, app: &SolveApp) -> bool {
        self.session == app.session.uid && self.id == app.session.document_id
    }
}

struct QueuedHook {
    workspace: Workspace,
    entering: bool,
    document: HookDocument,
}

struct RunningHook {
    workspace: String,
    document: HookDocument,
    receiver: Receiver<HookReply>,
}

#[derive(Default)]
pub(crate) struct State {
    items: Vec<Workspace>,
    discovered: bool,
    restore: Option<String>,
    active: Option<Workspace>,
    previous: Option<(String, WorkspaceId)>,
    base_layout: Option<Layout>,
    registered: BTreeMap<String, String>,
    drawing_document: Option<HookDocument>,
    tabs: BTreeMap<String, usize>,
    /// The group whose buttons are open as a menu, when the ribbon is too narrow to show them.
    menu: Option<usize>,
    hooks: VecDeque<QueuedHook>,
    running: Option<RunningHook>,
    commands: CommandQueue,
}

impl State {
    pub(crate) fn active_label(&self) -> Option<(String, String)> {
        self.active.as_ref().map(|workspace| (workspace.spec.name.clone(), workspace.spec.icon.clone()))
    }
}

pub(crate) fn active_plugin(app: &SolveApp) -> Option<&str> {
    app.plugin_workspaces.active.as_ref().map(|workspace| workspace.plugin.id.as_str())
}

pub(crate) fn active_id(app: &SolveApp) -> Option<&str> {
    app.plugin_workspaces.active.as_ref().map(|workspace| workspace.id.as_str())
}

/// The plugin workspace id to persist across restarts: the active one, or the one still waiting
/// for initial plugin discovery to reopen it.
pub(crate) fn saved_id(app: &SolveApp) -> Option<&str> {
    active_id(app).or(app.plugin_workspaces.restore.as_deref())
}

fn valid_workspace_id(id: &str) -> bool {
    id.starts_with("plugin:") && id.len() <= 256 && WorkspaceId::new(id).is_ok()
}

pub(crate) fn load_prefs(app: &mut SolveApp, saved: &serde_json::Value) {
    let from_key =
        saved.get(PREFERENCES_KEY).and_then(serde_json::Value::as_str).map(str::trim).filter(|id| valid_workspace_id(id)).map(str::to_owned);
    // Earlier builds saved the active plugin workspace in `panel_layout.selected` without a
    // separate key; pick it up on upgrade when `plugin_workspace` is absent.
    let from_layout = saved
        .get(PREFERENCES_KEY)
        .is_none()
        .then(|| {
            saved
                .get(crate::panel_runtime::PREFERENCES_KEY)
                .and_then(|layout| layout.get("selected"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|id| valid_workspace_id(id))
                .map(str::to_owned)
        })
        .flatten();
    app.plugin_workspaces.restore = from_key.or(from_layout);
}

pub(crate) fn clear_pending_restore(app: &mut SolveApp) {
    app.plugin_workspaces.restore = None;
}

pub(crate) fn invalidate(app: &mut SolveApp) {
    app.plugin_workspaces.discovered = false;
}

fn try_restore(app: &mut SolveApp) {
    if !app.plugin_workspaces.discovered
        || app.plugin_workspaces.restore.is_none()
        || app.home.open
        || app.file_load.busy()
        || crate::panel_runtime::preferences_pending(app)
        || !switchable(app)
    {
        return;
    }
    let Some(id) = app.plugin_workspaces.restore.take() else { return };
    let _ = enter(app, &id);
}

/// The name of the tab its own ribbon shows, while a plugin workspace is shown.
pub(crate) fn ribbon_tab(app: &SolveApp) -> Option<&str> {
    let workspace = app.plugin_workspaces.active.as_ref()?;
    let index = app.plugin_workspaces.tabs.get(&workspace.id).copied().unwrap_or_default();
    workspace.spec.ribbon.get(index).map(|tab| tab.name.as_str())
}

pub(crate) fn previous_layout_id(app: &SolveApp) -> Option<&WorkspaceId> {
    app.plugin_workspaces.previous.as_ref().map(|(_, layout)| layout)
}

pub(crate) fn builtin_available(app: &SolveApp, panel: &str) -> bool {
    app.plugin_workspaces.active.as_ref().is_none_or(|workspace| workspace.spec.builtin_panels.iter().any(|id| id == panel))
}

/// How a plugin panel participates in the current workspace layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelAccess {
    /// Built-in workspace, or placed in the active plugin workspace: opens when initially visible
    /// and follows `show-panel` requests.
    Placed,
    /// Belongs to the active plugin workspace's plugin, but is not in its `panels` placements:
    /// stays closed on entry and opens or closes only when the plugin calls `show-panel`.
    OnDemand,
    /// Belongs to another plugin while a plugin workspace is active: stays out of this workspace.
    Hidden,
}

/// How `panel` of `plugin` participates in the current layout. A plugin workspace seeds only the
/// panels it places, opens its own unplaced panels when `show-panel` asks for them, and keeps
/// other plugins' panels out until a built-in workspace is active.
pub(crate) fn panel_access(app: &SolveApp, plugin: &str, panel: &str) -> PanelAccess {
    match &app.plugin_workspaces.active {
        None => PanelAccess::Placed,
        Some(workspace) if workspace.plugin.id != plugin => PanelAccess::Hidden,
        Some(workspace) if workspace.spec.panels.iter().any(|(_, ids)| ids.iter().any(|id| id == panel)) => PanelAccess::Placed,
        Some(_) => PanelAccess::OnDemand,
    }
}

/// The identity the shared panel runtime gives one of a plugin's declared panels.
#[cfg(test)]
pub(crate) fn panel_instance(plugin: &plugins::Plugin, panel: &str) -> Option<InstanceId> {
    let declared = plugin.declarations.panels.iter().find(|declared| declared.id == panel)?;
    crate::panel_runtime::plugin_instance(&plugin.id, declared).ok()
}

pub(crate) fn discovered(app: &mut SolveApp, plugins: &[plugins::Plugin]) {
    app.plugin_workspaces.items = plugins
        .iter()
        .flat_map(|plugin| {
            plugin.declarations.workspaces.iter().map(move |spec| Workspace {
                id: format!("plugin:{}/{}", plugin.id, spec.id),
                plugin: plugin.clone(),
                spec: spec.clone(),
            })
        })
        .take(64)
        .collect();
    app.plugin_workspaces.discovered = true;
    try_restore(app);
}

fn applicable(app: &SolveApp, workspace: &Workspace) -> bool {
    workspace.spec.applies_to.contains(&workspace_kind(app))
}

fn workspace_kind(app: &SolveApp) -> DesignKind {
    if app.plugin_workspaces.drawing_document.as_ref().is_some_and(|document| document.is_current(app)) {
        DesignKind::Drawing
    } else {
        design_kind(app)
    }
}

fn design_kind(app: &SolveApp) -> DesignKind {
    if crate::drawing_workspace::active(app) || crate::workspace::sheet_scope(app) {
        DesignKind::Drawing
    } else if app.session.active_sketch.is_some() {
        DesignKind::Sketch
    } else if !app.session.doc.occurrences.is_empty() {
        DesignKind::Assembly
    } else {
        DesignKind::Part
    }
}

pub(crate) fn switcher_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    app.plugin_workspaces
        .items
        .iter()
        .filter(|workspace| plugins::enabled(app, &workspace.plugin.id))
        .map(|workspace| {
            let enabled = applicable(app, workspace) && switchable(app);
            let action = format!("ui.workspace.{}", workspace.id);
            let mut item = crate::context_menu::act(&action, &workspace.spec.name, &workspace.spec.icon)
                .with(json!({"workspace":workspace.id}))
                .key(if active_id(app) == Some(&workspace.id) { "current" } else { "" })
                .on(enabled);
            if !enabled {
                item.tip = Some(tr!(app, "ui.plugin_workspace.unavailable").to_owned());
            }
            item
        })
        .collect()
}

/// Whether the window may change workspace now, by the same rule the built-in switcher uses.
fn switchable(app: &SolveApp) -> bool {
    if app.preferences.workspace_follows_view {
        crate::workspace::switcher_available(app)
    } else {
        app.tool.is_none() && app.dialog.is_none() && !app.file_load.busy()
    }
}

fn switch_layout(app: &mut SolveApp, workspace: &WorkspaceId) -> Result<(), String> {
    crate::panel_runtime::refresh_production(app).map_err(|error| error.to_string())?;
    app.panel_runtime
        .as_mut()
        .ok_or_else(|| app_error("ui.plugin_workspace.unavailable"))?
        .command_batch(&app.session, &[json!({"command":"layout.workspace.select","params":{"workspace":workspace}})])
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub(crate) fn enter(app: &mut SolveApp, id: &str) -> Result<(), String> {
    app.plugin_workspaces.restore = None;
    if active_id(app) == Some(id) {
        return Ok(());
    }
    let workspace = app
        .plugin_workspaces
        .items
        .iter()
        .find(|workspace| workspace.id == id && plugins::enabled(app, &workspace.plugin.id))
        .cloned()
        .ok_or_else(|| app_error("ui.plugin_workspace.unknown"))?;
    if !applicable(app, &workspace) || !switchable(app) {
        return Err(app_error("ui.plugin_workspace.unavailable"));
    }
    // Build and validate registrations before changing the current workspace.
    if app.panel_runtime.is_none() {
        crate::panel_runtime::ensure_production(app).map_err(|error| error.to_string())?;
    }
    if app.plugin_workspaces.registered.get(id).is_some_and(|approval| *approval != workspace.plugin.approval) {
        return Err(app_error("ui.plugin_workspace.updated"));
    }
    let base = app
        .plugin_workspaces
        .base_layout
        .clone()
        .or_else(|| app.panel_runtime.as_ref().map(|integration| integration.runtime().layout().layout().clone()))
        .ok_or_else(|| app_error("ui.plugin_workspace.unavailable"))?;
    let integration = app.panel_runtime.as_mut().ok_or_else(|| app_error("ui.plugin_workspace.unavailable"))?;
    integration.register_plugin_workspace(&workspace, &base).map_err(|error| error.to_string())?;
    let previous = integration.runtime().layout().layout().workspace.clone();
    let old_tab = app.ui.tab.clone();
    let kind = workspace_kind(app);
    let old = app.plugin_workspaces.active.replace(workspace.clone());
    app.ui.tab = "PLUGIN".into();
    if let Err(error) = switch_layout(app, &WorkspaceId::new(&workspace.id).map_err(|error| error.to_string())?) {
        app.plugin_workspaces.active = old;
        app.ui.tab = old_tab;
        return Err(error);
    }
    if let Some(old) = old {
        queue_hook(app, old, false);
    } else {
        app.plugin_workspaces.previous = Some((old_tab, previous));
        app.plugin_workspaces.base_layout = Some(base);
    }
    app.plugin_workspaces.drawing_document = (kind == DesignKind::Drawing).then(|| HookDocument::current(app));
    app.plugin_workspaces.registered.insert(id.to_owned(), workspace.plugin.approval.clone());
    // Built-in workspace state is retained. The plugin uses its own ribbon selection.
    app.ui.tab = "PLUGIN".into();
    app.ui.ribbon_context = None;
    queue_hook(app, workspace, true);
    Ok(())
}

/// Leave the plugin workspace whatever happens, so the user can always reach a built-in one.
/// When the layout cannot be switched back, the plugin state is reset anyway and the reason is
/// returned for the caller to show.
pub(crate) fn leave_best_effort(app: &mut SolveApp) -> Option<String> {
    let reason = leave(app).err()?;
    if let Some(workspace) = app.plugin_workspaces.active.take() {
        match app.plugin_workspaces.previous.take() {
            Some((tab, _)) => app.ui.tab = tab,
            None if app.ui.tab == "PLUGIN" => app.ui.tab = "MODEL".into(),
            None => {}
        }
        app.plugin_workspaces.base_layout = None;
        app.plugin_workspaces.drawing_document = None;
        queue_hook(app, workspace, false);
    }
    Some(reason)
}

#[cfg(test)]
pub(crate) fn lose_return_layout(app: &mut SolveApp) {
    app.plugin_workspaces.previous = None;
}

pub(crate) fn leave(app: &mut SolveApp) -> Result<(), String> {
    let Some(workspace) = app.plugin_workspaces.active.take() else { return Ok(()) };
    let Some((tab, layout)) = app.plugin_workspaces.previous.clone() else {
        app.plugin_workspaces.active = Some(workspace);
        return Err(app_error("ui.plugin_workspace.unavailable"));
    };
    let old_tab = std::mem::replace(&mut app.ui.tab, tab);
    if let Err(error) = switch_layout(app, &layout) {
        app.plugin_workspaces.active = Some(workspace);
        app.ui.tab = old_tab;
        return Err(error);
    }
    app.plugin_workspaces.previous = None;
    app.plugin_workspaces.base_layout = None;
    app.plugin_workspaces.drawing_document = None;
    queue_hook(app, workspace, false);
    Ok(())
}

fn app_error(key: &str) -> String {
    solidcraft_ui_text::tr_by_id(key).to_owned()
}

fn queue_hook(app: &mut SolveApp, workspace: Workspace, entering: bool) {
    let hook = if entering { &workspace.spec.on_enter } else { &workspace.spec.on_exit };
    if hook.is_none() {
        return;
    }
    // Bound rapid switching. Hooks are observational; the latest transition stays visible.
    if app.plugin_workspaces.hooks.len() >= 16 {
        app.plugin_workspaces.hooks.pop_front();
    }
    let document = HookDocument::current(app);
    app.plugin_workspaces.hooks.push_back(QueuedHook { workspace, entering, document });
}

#[cfg(test)]
pub(crate) fn queued_commands(app: &SolveApp) -> Vec<(String, String)> {
    app.plugin_workspaces.commands.borrow().iter().cloned().collect()
}

#[cfg(test)]
pub(crate) fn pending_hooks(app: &SolveApp) -> Vec<(String, bool)> {
    app.plugin_workspaces.hooks.iter().map(|hook| (hook.workspace.id.clone(), hook.entering)).collect()
}

fn report_hook_error(app: &mut SolveApp, document: &HookDocument, id: String, error: String) {
    let message = tr!("ui.plugin_workspace.hook_failed", workspace = &id, error = &error);
    if document.is_current(app) && active_id(app) == Some(id.as_str()) {
        app.set_status(message, true);
    } else {
        // A finished exit hook has no ribbon; keep its failure in the shared Messages window.
        app.messages.push(&message, true, crate::now_ms());
    }
}

pub(crate) fn poll_hook(app: &mut SolveApp) {
    let Some(running) = &app.plugin_workspaces.running else { return };
    let completion = running.receiver.try_recv().map(|result| (running.document.clone(), running.workspace.clone(), result));
    match completion {
        Ok((document, id, result)) => {
            app.plugin_workspaces.running = None;
            match result {
                // The hook ran against a snapshot; only its panel updates reach this design, and
                // only if it is still the design the hook started in.
                Ok(updates) if document.is_current(app) => solidcraft_engine::plugin::adopt_panel_updates(&mut app.session, updates),
                Ok(_) => {}
                Err(error) => report_hook_error(app, &document, id, error),
            }
        }
        Err(TryRecvError::Disconnected) => app.plugin_workspaces.running = None,
        Err(TryRecvError::Empty) => {}
    }
}

#[cfg(test)]
pub(crate) fn hook_reply_channel(app: &mut SolveApp, workspace: &str) -> std::sync::mpsc::Sender<HookReply> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.plugin_workspaces.running = Some(RunningHook { workspace: workspace.to_owned(), document: HookDocument::current(app), receiver });
    sender
}

#[cfg(test)]
pub(crate) fn hook_running(app: &SolveApp) -> bool {
    app.plugin_workspaces.running.is_some()
}

pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    poll_hook(app);
    try_restore(app);
    if app.plugin_workspaces.discovered && app.plugin_workspaces.restore.is_some() && !app.home.open && crate::panel_runtime::preferences_pending(app)
    {
        ctx.request_repaint();
    }
    if app.plugin_workspaces.active.as_ref().is_some_and(|workspace| {
        !plugins::enabled(app, &workspace.plugin.id)
            || !app.plugin_workspaces.items.iter().any(|item| item.id == workspace.id && item.plugin.approval == workspace.plugin.approval)
    }) && let Err(error) = leave(app)
    {
        app.set_status(error, true);
    }
    let current_document = HookDocument::current(app);
    app.plugin_workspaces.hooks.retain(|hook| hook.document == current_document);
    if app.plugin_workspaces.running.is_none()
        && let Some(QueuedHook { workspace, entering, document }) = app.plugin_workspaces.hooks.pop_front()
    {
        crate::plugins::sync_policy(app);
        let mut session = app.session.scratch();
        session.disabled_plugins = app.session.disabled_plugins.clone();
        let (sender, receiver) = std::sync::mpsc::channel::<HookReply>();
        let id = workspace.id.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let package_changed = app_error("ui.plugin_workspace.updated");
        #[cfg(not(target_arch = "wasm32"))]
        let started = solidcraft_engine::kernel::kernel_thread("plugin-workspace-hook")
            .spawn(move || {
                let result = solidcraft_engine::plugin::read_package(&workspace.plugin.path)
                    .and_then(|package| {
                        if package.approval != workspace.plugin.approval {
                            return Err(solidcraft_engine::EngineError::Other(package_changed));
                        }
                        solidcraft_engine::plugin::run_workspace_hook(&mut session, package, &workspace.spec.id, entering)
                    })
                    .map(|(_, updates)| updates)
                    .map_err(|error| error.to_string());
                let _ = sender.send(result);
            })
            .map(|_| ());
        #[cfg(target_arch = "wasm32")]
        let started: Result<(), String> = {
            let _ = (session, sender, workspace, entering);
            Err(app_error("ui.plugins_desktop"))
        };
        match started {
            Ok(()) => app.plugin_workspaces.running = Some(RunningHook { workspace: id, document, receiver }),
            Err(error) => report_hook_error(app, &document, id, error.to_string()),
        }
    }
    if app.plugin_workspaces.running.is_some() || !app.plugin_workspaces.hooks.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(25));
    }
    let commands = app.plugin_workspaces.commands.try_borrow_mut().map(|mut commands| std::mem::take(&mut *commands)).unwrap_or_default();
    for (plugin, entry) in commands {
        crate::plugin_menu::ensure_listed(app);
        crate::plugin_menu::choose_ribbon(app, &format!("plugin_entry:{plugin}:{entry}"));
    }
}

/// Returns `Some(already shown)` when a tab was clicked, like the built-in ribbon.
pub(crate) fn ribbon(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect, folded: bool) -> Option<bool> {
    let workspace = app.plugin_workspaces.active.clone()?;
    let t = solidcraft_theme::Tokens::get();
    let tab = app.plugin_workspaces.tabs.entry(workspace.id.clone()).or_default();
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("plugin-workspace-ribbon").max_rect(rect));
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child.visuals_mut().selection.stroke.color = t.accent;
    let mut clicked = None;
    egui::ScrollArea::horizontal().id_salt("plugin-workspace-tabs").auto_shrink([false, true]).show(&mut child, |ui| {
        ui.horizontal(|ui| {
            for (index, ribbon) in workspace.spec.ribbon.iter().enumerate() {
                let kind = if *tab == index { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small };
                if crate::ui_kit::button(ui, &ribbon.name, kind).clicked() {
                    clicked = Some(*tab == index);
                    *tab = index;
                }
            }
        });
    });
    let selected = *tab;
    if folded {
        return clicked;
    }
    if let Some(tab) = workspace.spec.ribbon.get(selected) {
        groups(app, &mut child, rect, &workspace, tab);
    }
    clicked
}

/// One entry of a workspace's ribbon group, as the Model tab's Plugins group draws it: the
/// entry's title and icon, with the plugin's name on hover.
struct EntryButton {
    id: String,
    entry: String,
    label: String,
    name: String,
    icon: String,
}

/// The tab's groups below the tab row, drawn by the shared ribbon row so the buttons are the
/// ribbon buttons of the Model tab's Plugins group.
fn groups(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect, workspace: &Workspace, tab: &solidcraft_engine::plugin::ui::RibbonTab) {
    use crate::ribbon;
    use crate::ui_kit::BackingTooltipExt as _;
    let t = solidcraft_theme::Tokens::get();
    let labels = crate::toolbar::labels(app);
    let built: Vec<(String, Vec<EntryButton>)> = tab
        .groups
        .iter()
        .map(|group| {
            let buttons = group
                .entries
                .iter()
                .map(|entry| {
                    let declared = workspace.plugin.entries.iter().find(|declared| declared.name == *entry);
                    let title = declared.map_or_else(|| entry.clone(), |declared| crate::plugin_menu::command_title(&workspace.plugin, declared));
                    let icon =
                        declared.map_or(crate::plugin_images::GENERIC, |declared| crate::plugin_menu::command_icon(&workspace.plugin, declared));
                    let name = if title == workspace.plugin.name { title.clone() } else { format!("{}: {title}", workspace.plugin.name) };
                    EntryButton {
                        id: format!("{}{}:{entry}", crate::plugin_menu::RIBBON_PREFIX, workspace.plugin.id),
                        entry: entry.clone(),
                        label: title,
                        name,
                        icon: icon.to_owned(),
                    }
                })
                .collect();
            (group.name.clone(), buttons)
        })
        .collect();
    let keys: Vec<String> = (0..built.len()).map(|index| format!("{}:{index}", workspace.id)).collect();
    let open = app.plugin_workspaces.menu.filter(|group| *group < built.len());
    let row = ribbon::Row {
        groups: built
            .iter()
            .zip(&keys)
            .enumerate()
            .map(|(index, ((name, buttons), key))| ribbon::Group {
                key,
                name,
                label: name,
                tip: name,
                buttons: buttons
                    .iter()
                    .map(|b| ribbon::Button {
                        id: &b.id,
                        run: &b.id,
                        label: &b.label,
                        name: &b.name,
                        icon: &b.icon,
                        size: if labels {
                            ribbon::ButtonSize { width: ribbon::button_width(ui.painter(), &b.label), min_width: ribbon::BUTTON_MIN_WIDTH }
                        } else {
                            ribbon::ButtonSize { width: 40.0, min_width: 40.0 }
                        },
                        planned: false,
                        enabled: true,
                        pressed: false,
                        exit: false,
                        split: None,
                        app_paints: false,
                        covers: &[],
                    })
                    .collect(),
                cells: Vec::new(),
                commands: buttons.iter().map(|b| b.id.as_str()).collect(),
                icon: Some("prefs_plugins"),
                enabled: true,
                open: open == Some(index),
                running: None,
                more: buttons.iter().map(|button| crate::ui_kit::Item::action(&button.id, &button.label, &button.icon)).collect(),
            })
            .collect(),
        labels,
        small_icons: false,
        accent: crate::workspace::tab_accent(&t, &app.ui.tab),
        exit: false,
        reveal: None,
        more_tip: solidcraft_ui_text::tr_label("More toolbar panels"),
        handles: crate::toolbar::RIBBON_HANDLES,
    };
    let below = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.top() + ribbon::TAB_ROW_HEIGHT), rect.max);
    let out = ribbon::show(ui, &row, below, &mut |_| None);
    let button_of = |id: &str| built.iter().flat_map(|(_, buttons)| buttons).find(|b| b.id == id);
    for drawn in &out.buttons {
        if let Some(button) = built.get(drawn.group).and_then(|(_, buttons)| buttons.get(drawn.index)) {
            let _ = drawn.response.clone().backing_on_hover_text(&button.name);
        }
    }
    let run = |app: &mut SolveApp, id: &str| {
        if let Some(button) = button_of(id)
            && let Ok(mut queue) = app.plugin_workspaces.commands.try_borrow_mut()
        {
            queue.push_back((workspace.plugin.id.clone(), button.entry.clone()));
        }
    };
    for picked in &out.menu_picked {
        run(app, &picked.id);
    }
    for action in &out.actions {
        match action {
            ribbon::Action::Run { id, .. } => run(app, id),
            ribbon::Action::Section { group } | ribbon::Action::Open { group } => {
                app.plugin_workspaces.menu = if app.plugin_workspaces.menu == Some(*group) { None } else { Some(*group) };
            }
            ribbon::Action::Menu { .. } | ribbon::Action::Drop { .. } => {}
        }
    }
    // A group too narrow to show its buttons opens them as a menu under its label.
    let Some((index, group)) = app.plugin_workspaces.menu.and_then(|index| Some((index, built.get(index)?))) else { return };
    let Some(drawn) = out.groups.iter().find(|drawn| drawn.group == index) else { return };
    let ctx = ui.ctx().clone();
    let popup = ui.scope_id().with(("plugin-workspace-group-menu", index));
    let mut items = vec![crate::ui_kit::Item::heading(&group.0)];
    items.extend(group.1.iter().map(|button| crate::ui_kit::Item::action(&button.id, &button.label, &button.icon)));
    let output = crate::ui_kit::Menu::popup(&ctx, popup, crate::ui_kit::MenuAnchor::Rect(drawn.label), &items, open != Some(index));
    if let Some(picked) = output.picked {
        run(app, &picked.id);
    }
    if output.close {
        app.plugin_workspaces.menu = None;
    }
}

pub(crate) fn identity(plugin: &str, panel: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(plugin.as_bytes());
    digest.update([0]);
    digest.update(panel.as_bytes());
    format!("plugin.{:x}", digest.finalize()).chars().take(63).collect()
}

pub(crate) fn zone(zone: DockZone) -> Zone {
    match zone {
        DockZone::Left => Zone::Left,
        DockZone::Right => Zone::Right,
        DockZone::Bottom => Zone::Bottom,
    }
}
