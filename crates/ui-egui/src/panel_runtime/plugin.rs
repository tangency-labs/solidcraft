//! Declarative plugin content. The shared host owns placement, chrome and widgets.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use serde_json::json;
use sha2::{Digest, Sha256};
use solidcraft_engine::panels::*;
use solidcraft_engine::plugin::{PanelSnapshot, ui as model};

use super::*;

pub(super) const PREFIX: &str = "plugin.";
const MAX_ACTIONS: usize = 16;
/// The height a plugin panel opens at when its manifest names none.
const DEFAULT_HEIGHT: f32 = 320.0;
/// The tallest opening height a manifest may ask for; a taller request opens at this height.
pub(super) const MAX_DEFAULT_HEIGHT: f32 = 1200.0;

#[derive(Default)]
struct Snapshot {
    panels: BTreeMap<String, PanelSnapshot>,
    images: BTreeMap<String, BTreeMap<String, String>>,
    /// Each plugin's package folder, for the pictures its kit controls show.
    folders: BTreeMap<String, String>,
    actions: VecDeque<QueuedAction>,
    visibility: BTreeMap<(u64, String, String), u64>,
    document: String,
    listener_failures: BTreeMap<String, String>,
    /// Each plugin's last failed run, as the window keeps it (#30451).
    run_failures: solidcraft_engine::plugin::run_failures::RunFailures,
    /// The failure banners the user closed since the last frame's sync: plugin and the `seq` of
    /// the failure the banner showed, so a later failure stays shown.
    dismissed: BTreeSet<(String, u64)>,
    /// Monotonic count of finished panel runs (`plugin_menu::State::panel_runs_settled`).
    panel_runs_settled: u64,
    /// Whether any panel run for the active design is still waiting or executing.
    panel_runs_in_flight: bool,
    /// Open plugin panels whose earlier default height this run already tried to replace, with the
    /// height asked for (as bits), so a refused claim is not retried every frame.
    reclaimed: BTreeSet<(String, u32)>,
}
struct QueuedAction {
    document: String,
    approval: String,
    plugin: String,
    entry: String,
    event: model::UiEvent,
}
#[derive(Clone, Default)]
pub(super) struct PluginState(Rc<RefCell<Snapshot>>);

impl PluginState {
    pub(super) fn initial(session: &solidcraft_engine::Session) -> PanelResult<Self> {
        let panels = session.plugin_panels().into_iter().map(|panel| Ok((instance(&panel)?.0, panel))).collect::<PanelResult<BTreeMap<_, _>>>()?;
        Ok(Self(Rc::new(RefCell::new(Snapshot { panels, document: session.document_id.clone(), ..Default::default() }))))
    }
    pub(super) fn register_specs(&self, registry: &mut PanelRegistry) -> PanelResult<()> {
        let snapshot = self.0.try_borrow().map_err(|_| error(Rule::Lifecycle, "plugin panel declarations borrowed"))?;
        for panel in snapshot.panels.values() {
            registry.register(registration(panel)?)?;
        }
        Ok(())
    }
    pub(super) fn register_controllers(&self, runtime: &mut PanelRuntime) -> PanelResult<()> {
        let snapshot = self.0.try_borrow().map_err(|_| error(Rule::Lifecycle, "plugin panel declarations borrowed"))?;
        for (id, panel) in &snapshot.panels {
            runtime.register(registration(panel)?.kind, self.binding(id))?;
        }
        Ok(())
    }
    /// Make one declared panel a registered kind, as a workspace layout needs it. Idempotent.
    pub(crate) fn ensure_registered(&self, runtime: &mut PanelRuntime, plugin: &str, panel: &model::PanelSpec) -> PanelResult<InstanceId> {
        let id = instance_for(plugin, panel)?;
        let spec = registration_for(plugin, panel)?;
        if runtime.layout().registry().get(&spec.kind).is_err() {
            runtime.register_panel(spec, self.binding(&id.0))?;
        }
        Ok(id)
    }
    fn binding(&self, id: &str) -> ControllerBinding {
        let state = self.clone();
        let id = id.to_owned();
        ControllerBinding {
            ownership: Ownership::Document,
            create: Box::new(move |_, _| Ok(Box::new(PluginController { id: id.clone(), state: state.clone() }))),
        }
    }
    #[cfg(test)]
    pub(super) fn queued_entries_for_test(&self) -> Vec<(String, model::EventKind, Option<String>)> {
        self.0.borrow().actions.iter().map(|a| (a.entry.clone(), a.event.event, a.event.row.clone())).collect()
    }
}

fn instance(panel: &PanelSnapshot) -> PanelResult<InstanceId> {
    instance_for(&panel.plugin, &panel.panel)
}

/// The panel identity a plugin's declared panel has in every workspace layout.
pub(crate) fn instance_for(plugin: &str, panel: &model::PanelSpec) -> PanelResult<InstanceId> {
    // Full SHA-256 in base32 keeps two 64-byte manifest ids inside the host's
    // 64-byte id bound. Delimit the two names, so their concatenations cannot alias.
    let mut hash = Sha256::new();
    hash.update(plugin.as_bytes());
    hash.update([0]);
    hash.update(panel.id.as_bytes());
    hash.update([0]);
    // A changed zone contract gets a new legal placement; ordinary updates keep
    // the same identity and the user's workspace placement memory.
    for zone in &panel.zones {
        hash.update([match zone {
            model::DockZone::Left => 0,
            model::DockZone::Right => 1,
            model::DockZone::Bottom => 2,
        }]);
    }
    let mut name = String::from(PREFIX);
    let mut buffer = 0_u32;
    let mut bits = 0_u32;
    let letter = |value: u8| char::from(if value < 26 { b'a' + value } else { b'2' + value - 26 });
    for byte in hash.finalize() {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            name.push(letter(((buffer >> bits) & 31) as u8));
        }
    }
    if bits > 0 {
        name.push(letter(((buffer << (5 - bits)) & 31) as u8));
    }
    InstanceId::new(name)
}

pub(super) fn registration(panel: &PanelSnapshot) -> PanelResult<PanelSpec> {
    registration_for(&panel.plugin, &panel.panel)
}

pub(crate) fn registration_for(plugin: &str, panel: &model::PanelSpec) -> PanelResult<PanelSpec> {
    let allowed_zones: BTreeSet<_> = panel
        .zones
        .iter()
        .map(|zone| match zone {
            model::DockZone::Left => Zone::Left,
            model::DockZone::Right => Zone::Right,
            model::DockZone::Bottom => Zone::Bottom,
        })
        .chain([Zone::Floating])
        .collect();
    let default_zone = panel
        .zones
        .first()
        .map(|zone| match zone {
            model::DockZone::Left => Zone::Left,
            model::DockZone::Right => Zone::Right,
            model::DockZone::Bottom => Zone::Bottom,
        })
        .ok_or_else(|| error(Rule::Placement, "plugin panel requires a dock zone"))?;
    let min_height = solidcraft_theme::Tokens::get().control_height;
    Ok(PanelSpec {
        kind: PanelKind::new(instance_for(plugin, panel)?.0)?,
        title_key: "ui.plugin_panel_badge".into(),
        icon: crate::plugin_images::GENERIC.into(),
        allowed_zones,
        default_zone,
        min_size: Size { width: 240.0, height: min_height },
        default_size: Size { width: crate::prefs::DEFAULT_BROWSER_WIDTH, height: default_height(panel.default_height, min_height) },
        max_size: Size { width: MAX_LOGICAL, height: MAX_LOGICAL },
        edge_rule: EdgeRule::None,
        surface: PanelSurface::Translucent,
        features: PanelFeatures { popout: false, ..Default::default() },
        side_height_policy: SideHeightPolicy::Content,
        fixed_bottom_height: None,
        bottom_always_open: false,
        header_actions: Vec::new(),
        text_heavy: true,
    })
}

/// The height a panel opens at: the manifest's request kept between the panel's smallest height
/// and [`MAX_DEFAULT_HEIGHT`], or [`DEFAULT_HEIGHT`] without a usable request.
fn default_height(requested: Option<f32>, min_height: f32) -> f32 {
    match requested.filter(|height| height.is_finite()) {
        // `max`/`min` rather than `clamp`, which panics when the bounds cross.
        Some(height) => height.max(min_height).min(MAX_DEFAULT_HEIGHT.max(min_height)),
        None => DEFAULT_HEIGHT,
    }
}

/// Merge writes and capture data once per egui frame. No plugin code runs here.
pub(super) fn sync(app: &mut crate::SolveApp) -> PanelResult<()> {
    // Restore the actual workspace before consuming a guest visibility request.
    if app.panel_runtime.as_ref().and_then(|integration| integration.preferences.as_ref()).is_some_and(|preferences| preferences.pending.is_some()) {
        return Ok(());
    }
    app.session.merge_plugin_panel_data();
    let panels = app.session.plugin_panels();
    let Some(integration) = app.panel_runtime.as_mut().filter(|integration| integration.production.is_some()) else { return Ok(()) };
    let state = integration.plugins.clone();
    let actions = {
        let mut snapshot = state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "plugin panel data borrowed"))?;
        snapshot.document = app.session.document_id.clone();
        snapshot.listener_failures.clone_from(&app.session.plugin_state.listener_failures);
        for (plugin, seq) in std::mem::take(&mut snapshot.dismissed) {
            app.session.plugin_state.run_failures.dismiss(&plugin, seq);
        }
        snapshot.run_failures.clone_from(&app.session.plugin_state.run_failures);
        snapshot.panels = panels.into_iter().map(|panel| Ok((instance(&panel)?.0, panel))).collect::<PanelResult<_>>()?;
        snapshot.images.clear();
        snapshot.folders.clone_from(&app.session.plugin_state.packages);
        for plugin in app.plugin_menu.listed.iter().chain(crate::plugin_slots::discovered_plugins(app)) {
            if !plugin.images.is_empty() && snapshot.panels.values().any(|panel| panel.plugin == plugin.id) {
                snapshot.images.insert(plugin.id.clone(), plugin.images.clone());
            }
        }
        std::mem::take(&mut snapshot.actions)
    };
    for QueuedAction { document, approval, plugin, entry, event } in actions {
        if document != app.session.document_id {
            continue;
        }
        let current = state.0.try_borrow().map_err(|_| error(Rule::Lifecycle, "plugin panel data borrowed"))?;
        let panel =
            current.panels.values().find(|panel| panel.plugin == plugin && panel.panel.id == event.panel && panel.approval == approval).cloned();
        drop(current);
        let mut had_run_error = false;
        if let Some(panel) = panel {
            if event.event == model::EventKind::Change && event.value.is_none() {
                crate::plugin_menu::start_panel_picking(app, plugin, approval, entry, event);
                continue;
            }
            let params = json!({"approval":panel.approval,"params":event,"ui_event":event});
            if let Err(reason) = crate::plugin_menu::run_panel(app, format!("{plugin}.{entry}"), params) {
                app.set_status(reason, true);
                had_run_error = true;
            }
        } else {
            had_run_error = true;
        }
        if had_run_error {
            app.plugin_menu.panel_runs_settled = app.plugin_menu.panel_runs_settled.wrapping_add(1);
        }
    }
    if let Ok(mut snapshot) = state.0.try_borrow_mut() {
        snapshot.panel_runs_settled = app.plugin_menu.panel_runs_settled;
        snapshot.panel_runs_in_flight = crate::plugin_menu::has_panel_runs_in_flight(app);
    }
    let panels = state.0.try_borrow().map_err(|_| error(Rule::Lifecycle, "plugin panel data borrowed"))?.panels.clone();
    let mut failure = None;
    for (id, panel) in panels {
        let access = crate::plugin_workspaces::panel_access(app, &panel.plugin, &panel.panel.id);
        if access == crate::plugin_workspaces::PanelAccess::Hidden {
            continue;
        }
        let result = sync_visibility(app, &state, id, panel, access == crate::plugin_workspaces::PanelAccess::Placed);
        if failure.is_none() {
            failure = result.err();
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Refresh the plugin panel document snapshot when a design tab switch happens
/// after this frame's `tick_app`, without running plugin callbacks or layout edits.
pub(super) fn refresh_document_if_stale(app: &crate::SolveApp) -> PanelResult<()> {
    let Some(integration) = app.panel_runtime.as_ref().filter(|integration| integration.production.is_some()) else {
        return Ok(());
    };
    let stale = integration.plugins.0.try_borrow().is_ok_and(|snapshot| snapshot.document != app.session.document_id);
    if !stale {
        return Ok(());
    }
    let panels = app.session.plugin_panels();
    let mut snapshot = integration.plugins.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "plugin panel data borrowed"))?;
    snapshot.document = app.session.document_id.clone();
    snapshot.listener_failures.clone_from(&app.session.plugin_state.listener_failures);
    snapshot.panels = panels.into_iter().map(|panel| Ok((instance(&panel)?.0, panel))).collect::<PanelResult<_>>()?;
    Ok(())
}

fn sync_visibility(app: &mut crate::SolveApp, state: &PluginState, id: String, panel: PanelSnapshot, auto_open: bool) -> PanelResult<()> {
    let spec = registration(&panel)?;
    // Guest counters restart in each document execution context.
    let visibility_key = (app.session.uid, app.session.document_id.clone(), id.clone());
    let integration = app.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "plugin panel host missing"))?;
    if integration.runtime.layout().registry().get(&spec.kind).is_err() {
        integration.runtime.register_panel(spec.clone(), state.binding(&id))?;
    }
    let layout = integration.runtime.layout().layout();
    let existing = layout.instance(&InstanceId(id.clone())).ok();
    let prior =
        state.0.try_borrow().map_err(|_| error(Rule::Lifecycle, "plugin panel visibility borrowed"))?.visibility.get(&visibility_key).copied();
    let request = panel.visibility_revision > 0 && prior != Some(panel.visibility_revision);
    // Placed panels open on initial visibility and follow requests; unplaced panels of the active
    // plugin workspace stay closed on entry and open or close only on explicit `show-panel` calls.
    let open = if auto_open {
        (existing.is_none() && (panel.visible || request)) || (request && panel.visible && existing.is_some_and(|instance| !instance.requested_open))
    } else {
        request && panel.visible && existing.is_none_or(|instance| !instance.requested_open)
    };
    let close = if auto_open {
        request && !panel.visible && (existing.is_none() || existing.is_some_and(|instance| instance.requested_open))
    } else {
        request && !panel.visible && existing.is_some_and(|instance| instance.requested_open)
    };
    if !open && !close {
        // A panel still at an earlier default height (one the user never chose) takes its current one.
        let height = spec.default_size.height;
        let stale = existing.filter(|instance| instance.requested_open).is_some_and(|instance| {
            layout.containing(&instance.id).is_ok_and(|section| sole_side_panel(section) && stale_default_height(instance, section, height))
        });
        if stale
            && state
                .0
                .try_borrow_mut()
                .map_err(|_| error(Rule::Lifecycle, "plugin panel data borrowed"))?
                .reclaimed
                .insert((id.clone(), height.to_bits()))
        {
            // Best effort, like the claim on opening: the panel stays usable at its current height.
            let _ = claim_default_height(app, &InstanceId(id.clone()), height);
        }
        state
            .0
            .try_borrow_mut()
            .map_err(|_| error(Rule::Lifecycle, "plugin panel visibility borrowed"))?
            .visibility
            .insert(visibility_key, panel.visibility_revision);
        return Ok(());
    }
    let mut mutations = Vec::new();
    if open {
        let destination = if existing.is_none() {
            let section = next_section_id_with_reservations(layout, &integration.preference_identity_reservations()?)?;
            Some(
                if let Some(anchor) = layout.sections.iter().find(|section| spec.default_zone.side() && section.location.zone() == spec.default_zone)
                {
                    Destination::Relative {
                        section: anchor.id.clone(),
                        placement: RelativePlacement::Below,
                        new_section: section,
                        new_column: None,
                        size: spec.default_size,
                    }
                } else {
                    Destination::NewSection {
                        section,
                        index: layout.sections.len(),
                        location: SectionLocation::Dock { zone: spec.default_zone },
                        size: spec.default_size,
                    }
                },
            )
        } else {
            None
        };
        mutations.push(Mutation::Open { kind: spec.kind, instance: InstanceId(id.clone()), destination });
    }
    if close {
        mutations.push(Mutation::Close { instance: InstanceId(id.clone()) });
    }
    let revision = integration.runtime.layout().inspect().revision;
    app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: Some(revision), mutations })?;
    state
        .0
        .try_borrow_mut()
        .map_err(|_| error(Rule::Lifecycle, "plugin panel visibility borrowed"))?
        .visibility
        .insert(visibility_key, panel.visibility_revision);
    if open {
        // Best effort: the panel is open either way.
        let _ = claim_default_height(app, &InstanceId(id), spec.default_size.height);
    }
    Ok(())
}

/// A side section a plugin panel just got for itself asks for its default height. A column shares
/// out its height to sized sections first, so without this the new section next to a section the
/// user sized can be left with only its title bar (#26931). The layout records the height as the
/// panel's default, not the user's choice, so a later declared height replaces it (#34838); a
/// height the user set, or one stored before that record existed, stays.
fn claim_default_height(app: &mut crate::SolveApp, instance: &InstanceId, height: f32) -> PanelResult<()> {
    let integration = app.panel_runtime.as_ref().ok_or_else(|| error(Rule::Lifecycle, "plugin panel host missing"))?;
    let layout = integration.runtime.layout().layout();
    let section = layout.containing(instance)?;
    if !sole_side_panel(section) || section.preferred_extent.is_some() && !stale_default_height(layout.instance(instance)?, section, height) {
        return Ok(());
    }
    let mutation = Mutation::ClaimDefaultHeight { instance: instance.clone(), height };
    let revision = integration.runtime.layout().inspect().revision;
    app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: Some(revision), mutations: vec![mutation] })?;
    Ok(())
}

fn sole_side_panel(section: &Section) -> bool {
    section.location.zone().side() && section.tabs.len() == 1
}

/// The section still holds the height this panel claimed as its default, and the default is now another.
fn stale_default_height(instance: &PanelInstance, section: &Section, height: f32) -> bool {
    instance.default_extent.is_some() && instance.default_extent == section.preferred_extent && section.preferred_extent != Some(height)
}

pub(crate) fn queue_selection(app: &crate::SolveApp, plugin: String, approval: String, entry: String, event: model::UiEvent) {
    if let Some(integration) = app.panel_runtime.as_ref()
        && let Ok(mut state) = integration.plugins.0.try_borrow_mut()
        && state.actions.len() < MAX_ACTIONS
    {
        state.actions.push_back(QueuedAction { document: app.session.document_id.clone(), approval, plugin, entry, event });
    }
}

struct PluginController {
    id: String,
    state: PluginState,
}
impl PluginController {
    fn panel(&self) -> PanelResult<PanelSnapshot> {
        self.state
            .0
            .try_borrow()
            .map_err(|_| error(Rule::Lifecycle, "plugin panel data borrowed"))?
            .panels
            .get(&self.id)
            .cloned()
            .ok_or_else(|| error(Rule::Availability, "plugin panel removed or disabled"))
    }
}
impl PanelController for PluginController {
    fn availability(&self, owner: &ContentOwner, _models: &dyn PanelModels) -> Availability {
        let current =
            self.state.0.try_borrow().is_ok_and(|snapshot| matches!(owner, ContentOwner::Document(document) if document.0 == snapshot.document));
        if current && self.panel().is_ok() {
            Availability::Available
        } else {
            Availability::Unavailable { reason: tr!("ui.plugin_dialog_disabled").into() }
        }
    }
    fn update(&mut self, _owner: &ContentOwner, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        Ok(())
    }
    fn presentation(&self) -> PanelPresentation {
        let panel = self.panel().ok();
        PanelPresentation {
            title: panel
                .as_ref()
                .map(|panel| {
                    let title = format!("{} · {} · {}", tr!("ui.plugin_panel_badge"), panel.plugin_name, panel.panel.title);
                    if title.len() <= 256 {
                        title
                    } else {
                        let mut short = String::new();
                        for ch in title.chars() {
                            if short.len() + ch.len_utf8() > 253 {
                                break;
                            }
                            short.push(ch);
                        }
                        short.push('…');
                        short
                    }
                })
                .unwrap_or_else(|| tr!("ui.plugin_panel_badge").into()),
            icon: crate::plugin_images::GENERIC.into(),
            status: Some(tr!("ui.plugin_panel_badge").into()),
            attention: false,
            actions: Vec::new(),
            menu_heading: None,
        }
    }
    fn prepare_lifecycle(&self, _event: &LifecycleEvent) -> PanelResult<()> {
        Ok(())
    }
    fn lifecycle(&mut self, _event: &LifecycleEvent) {}
    fn render(&mut self, slot: ContentSlot, ui: &mut egui::Ui, context: &PanelContext, services: &mut ContentServices<'_>) -> PanelResult<()> {
        if !matches!(slot, ContentSlot::Body | ContentSlot::Inline) {
            return Ok(());
        }
        let panel = self.panel()?;
        if !(1..=model::UI_VERSION).contains(&panel.ui_version) {
            ui.label(tr!("ui.plugin_panel_newer"));
            return Ok(());
        }
        self.availability(&context.owner, services.models).require()?;
        if let Some(failure) = self.state.0.try_borrow().ok().and_then(|snapshot| snapshot.listener_failures.get(&panel.plugin).cloned()) {
            ui.label(tr!("prefs.plugin_listener_failed", error = &failure));
        }
        let run_failure = self.state.0.try_borrow().ok().and_then(|snapshot| snapshot.run_failures.shown(&panel.plugin).cloned());
        if let Some(failure) = run_failure
            && crate::plugin_run_failures::banner(ui, &panel.plugin, &panel.panel.id, &failure)
            && let Ok(mut snapshot) = self.state.0.try_borrow_mut()
        {
            // Hidden at once in every panel of the plugin; the window's record follows at the next sync.
            snapshot.run_failures.dismiss(&panel.plugin, failure.seq);
            snapshot.dismissed.insert((panel.plugin.clone(), failure.seq));
        }
        let units = panel.units.as_str();
        let images = self.state.0.try_borrow().ok().and_then(|snapshot| snapshot.images.get(&panel.plugin).cloned());
        let folder = self.state.0.try_borrow().ok().and_then(|snapshot| snapshot.folders.get(&panel.plugin).cloned());
        let settle = self
            .state
            .0
            .try_borrow()
            .ok()
            .map(|snapshot| PanelSettle { settled: snapshot.panel_runs_settled, in_flight: snapshot.panel_runs_in_flight });
        ui.ctx().data_mut(|data| {
            data.insert_temp(folder_id(&panel.plugin), folder);
            if let Some(settle) = settle {
                data.insert_temp(panel_settle_id(), settle);
            }
        });
        let mut events = Vec::new();
        ui.push_id((&context.workspace.0, &self.id), |ui| {
            draw_above(ui, &panel, images.as_ref(), panel.panel.layout.root, &mut events, units, 0, 0.0);
            if !context.preview_geometry {
                flush_hidden_commit_drafts(ui, &panel, &mut events);
            }
        });
        if !context.preview_geometry {
            let mut snapshot = self.state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "plugin panel actions borrowed"))?;
            let document = snapshot.document.clone();
            for (entry, event) in events {
                if snapshot.actions.len() < MAX_ACTIONS {
                    snapshot.actions.push_back(QueuedAction {
                        document: document.clone(),
                        approval: panel.approval.clone(),
                        plugin: panel.plugin.clone(),
                        entry,
                        event,
                    });
                }
            }
        }
        Ok(())
    }
    fn action(&mut self, _owner: &ContentOwner, _action: &ControlId, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        Err(error(Rule::Capability, "plugin panel has no header actions"))
    }
}

fn event(panel: &PanelSnapshot, kind: model::EventKind, path: &str, row: Option<String>, value: Option<model::UiValue>) -> model::UiEvent {
    model::UiEvent { panel: panel.panel.id.clone(), event: kind, path: path.into(), row, value }
}
pub(super) type Actions = Vec<(String, model::UiEvent)>;

/// The edits of a field a [`Draft`] waits for.
const MAX_PENDING_EDITS: usize = 64;

/// The panel-run settlement state shared from `sync` to `commit_only` form drafts.
#[derive(Clone, Copy, Default)]
pub(super) struct PanelSettle {
    pub(super) settled: u64,
    pub(super) in_flight: bool,
}

fn panel_settle_id() -> egui::Id {
    egui::Id::unique("plugin-panel-runs-settle")
}

fn current_settle(ui: &egui::Ui) -> PanelSettle {
    ui.ctx().data(|data| data.get_temp::<PanelSettle>(panel_settle_id())).unwrap_or_default()
}

#[cfg(test)]
pub(super) fn set_panel_settle_for_test(ctx: &egui::Context, settled: u64, in_flight: bool) {
    ctx.data_mut(|data| data.insert_temp(panel_settle_id(), PanelSettle { settled, in_flight }));
}

#[derive(Clone)]
enum PendingDraftValue {
    Text(String),
    Number(f64),
}

#[derive(Clone)]
struct PendingCommit {
    path: String,
    entry: String,
    value: model::UiValue,
    draft: PendingDraftValue,
    rendered_pass: u64,
}

fn panel_pending_commits_id(panel: &PanelSnapshot) -> egui::Id {
    egui::Id::unique((&panel.plugin, &panel.panel.id, "pending-commit-drafts"))
}

fn record_pending_commit(ui: &egui::Ui, panel: &PanelSnapshot, field_id: egui::Id, pending: Option<PendingCommit>) {
    let key = panel_pending_commits_id(panel);
    ui.ctx().data_mut(|data| {
        let mut entries = data.get_temp::<Vec<(egui::Id, PendingCommit)>>(key).unwrap_or_default();
        match pending {
            Some(entry) => {
                if let Some((_, existing)) = entries.iter_mut().find(|(id, _)| *id == field_id) {
                    *existing = entry;
                } else {
                    entries.push((field_id, entry));
                }
            }
            None => {
                entries.retain(|(id, _)| *id != field_id);
            }
        }
        data.insert_temp(key, entries);
    });
}

fn flush_hidden_commit_drafts(ui: &egui::Ui, panel: &PanelSnapshot, actions: &mut Actions) {
    let key = panel_pending_commits_id(panel);
    let pass = ui.ctx().cumulative_pass_nr();
    let settle = current_settle(ui);
    let flushed: Vec<(egui::Id, PendingCommit)> = ui.ctx().data_mut(|data| {
        let Some(mut entries) = data.get_temp::<Vec<(egui::Id, PendingCommit)>>(key) else {
            return Vec::new();
        };
        let mut due = Vec::new();
        entries.retain(|(id, entry)| {
            if entry.rendered_pass != pass {
                due.push((*id, entry.clone()));
                false
            } else {
                true
            }
        });
        data.insert_temp(key, entries);
        due
    });
    for (field_id, pending) in flushed {
        actions.push((pending.entry, event(panel, model::EventKind::Change, &pending.path, None, Some(pending.value))));
        ui.ctx().data_mut(|data| match pending.draft {
            PendingDraftValue::Text(submitted) => {
                if let Some(mut draft) = data.get_temp::<Draft<String>>(field_id) {
                    draft.dirty = false;
                    draft.submitted.clear();
                    draft.submitted.push(submitted);
                    draft.submitted_at_settled = Some(settle.settled);
                    data.insert_temp(field_id, draft);
                }
            }
            PendingDraftValue::Number(submitted) => {
                if let Some(mut draft) = data.get_temp::<Draft<f64>>(field_id) {
                    draft.dirty = false;
                    draft.submitted.clear();
                    draft.submitted.push(submitted);
                    draft.submitted_at_settled = Some(settle.settled);
                    data.insert_temp(field_id, draft);
                }
            }
        });
    }
}

/// What a form field shows while the plugin has yet to answer its newest edit. The next edit goes on
/// from this, not from the older value still in the panel's data.
#[derive(Clone)]
struct Draft<T> {
    observed_source: T,
    value: T,
    /// The source values that will acknowledge the edits not answered yet, oldest first.
    submitted: Vec<T>,
    /// True while a `commit_only` field has unsent user edits, so an unrelated host update does
    /// not overwrite what the user is typing or dragging (while a clean focused field still adopts
    /// host updates).
    dirty: bool,
    /// True when the host updated a clean (`!dirty`) `commit_only` field while its widget may
    /// still hold an older internal text buffer (such as `egui::DragValue`'s edit string), so
    /// blurring without typing does not send the stale buffer back.
    clean_host_updated: bool,
    /// The `panel_runs_settled` count when the last `commit_only` value was submitted; once a
    /// subsequent panel run finishes with no runs left in flight, an unchanged source settles the
    /// draft back to the host value.
    submitted_at_settled: Option<u64>,
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Draft<T> {
    /// The field's draft, brought up to date with the panel's `source` value.
    fn load(ui: &egui::Ui, id: egui::Id, source: T) -> Self {
        let Some(mut draft) = ui.ctx().data_mut(|data| data.get_temp::<Self>(id)) else {
            return Self {
                observed_source: source.clone(),
                value: source,
                submitted: Vec::new(),
                dirty: false,
                clean_host_updated: false,
                submitted_at_settled: None,
            };
        };
        if draft.observed_source != source {
            // Only an observed acknowledgement of the latest edit ends its pending state: one of an
            // older edit, also an equal one (up, up, down), leaves the newer ones pending. It keeps
            // the value as it was typed: one converted between units may differ in its last bit.
            if let Some(at) = draft.submitted.iter().position(|submitted| *submitted == source) {
                draft.submitted.drain(..=at);
            } else if draft.submitted.is_empty() && !draft.dirty {
                draft.value.clone_from(&source);
            }
            draft.observed_source = source;
        }
        draft
    }

    /// `commit_only` counterpart of [`Self::load`]: a `commit_only` field submits discrete edits,
    /// so any host update (exact ack or clamped/normalized result) or completed panel run settles
    /// pending submissions, while an actively edited (`dirty`) draft keeps the user's newer input.
    fn load_commit_only(ui: &egui::Ui, id: egui::Id, source: T) -> Self {
        let settle = current_settle(ui);
        let Some(mut draft) = ui.ctx().data_mut(|data| data.get_temp::<Self>(id)) else {
            return Self {
                observed_source: source.clone(),
                value: source,
                submitted: Vec::new(),
                dirty: false,
                clean_host_updated: false,
                submitted_at_settled: None,
            };
        };
        let settled_by_run = !settle.in_flight && draft.submitted_at_settled.is_some_and(|at| at != settle.settled);
        if draft.observed_source != source {
            draft.submitted.clear();
            draft.submitted_at_settled = None;
            if !draft.dirty {
                draft.value.clone_from(&source);
                draft.clean_host_updated = true;
            }
            draft.observed_source = source;
        } else if settled_by_run {
            draft.submitted.clear();
            draft.submitted_at_settled = None;
            if !draft.dirty && draft.value != source {
                draft.value.clone_from(&source);
                draft.clean_host_updated = true;
            }
        }
        draft
    }

    /// Keep the draft after its control drew. `submitted` is the source value that will
    /// acknowledge an edit made in this frame; a `finished` edit goes back to following the panel.
    fn store(mut self, ui: &egui::Ui, id: egui::Id, submitted: Option<T>, finished: bool) {
        self.submitted.extend(submitted);
        // The plugin may answer only some of the edits: the oldest are forgotten.
        let forgotten = self.submitted.len().saturating_sub(MAX_PENDING_EDITS);
        self.submitted.drain(..forgotten);
        self.dirty = false;
        self.clean_host_updated = false;
        self.submitted_at_settled = None;
        if finished {
            self.submitted.clear();
            self.value.clone_from(&self.observed_source);
        }
        ui.ctx().data_mut(|data| data.insert_temp(id, self));
    }

    fn store_commit_only(mut self, ui: &egui::Ui, id: egui::Id, submitted: Option<T>, finished: bool, dirty: bool) {
        if let Some(sent) = submitted {
            self.submitted.clear();
            self.submitted.push(sent);
            self.submitted_at_settled = Some(current_settle(ui).settled);
        }
        self.dirty = dirty;
        if dirty || finished {
            self.clean_host_updated = false;
        }
        if finished {
            self.submitted.clear();
            self.submitted_at_settled = None;
            self.value.clone_from(&self.observed_source);
            self.dirty = false;
        }
        ui.ctx().data_mut(|data| data.insert_temp(id, self));
    }
}

fn panel_selection_id(panel: &PanelSnapshot) -> egui::Id {
    egui::Id::unique((&panel.plugin, &panel.panel.id, "active-selection"))
}

/// Resolve a panel button's icon: a value ending in `.svg` looks up the plugin's checked package
/// image (omitted if missing or refused so the button shows its label alone); anything else names
/// the host's icon registry.
pub(crate) fn resolve_icon<'a>(icon: Option<&'a str>, images: Option<&'a BTreeMap<String, String>>) -> Option<&'a str> {
    let icon = icon?;
    if icon.ends_with(".svg") { images.and_then(|images| images.get(icon)).map(String::as_str) } else { Some(icon) }
}

fn button(ui: &mut egui::Ui, panel: &PanelSnapshot, images: Option<&BTreeMap<String, String>>, spec: &model::ButtonSpec, actions: &mut Actions) {
    let icon = resolve_icon(spec.icon.as_deref(), images);
    let value = spec.enabled.as_ref().and_then(|value| serde_json::to_value(value).ok());
    let enabled = crate::ui_kit::plugin_ui::resolve_flag(value.as_ref(), &|path| panel.data.get(path).map(ui_value_json), true, false);
    let response = crate::ui_kit::icon_label_action(ui, &spec.label, icon, enabled, false);
    crate::scenario::publish_rect(&format!("plugin-panel:{}:{}:button:{}", panel.plugin, panel.panel.id, spec.entry), response.rect);
    if enabled && response.clicked() {
        let row = ui.ctx().data_mut(|data| data.get_temp::<Option<String>>(panel_selection_id(panel))).flatten();
        actions.push((spec.entry.clone(), event(panel, model::EventKind::Press, &spec.entry, row, None)));
    }
}

fn value_text(value: Option<&model::UiValue>, unit: Option<&str>, units: &str) -> String {
    match value {
        Some(model::UiValue::Text(text) | model::UiValue::GeometryRef(text)) => text.clone(),
        Some(model::UiValue::Flag(flag)) => flag.to_string(),
        Some(model::UiValue::Integer(number)) => match unit {
            Some("length" | "mm") => crate::prefs::format_length(*number as f64, units, 3),
            Some("angle" | "deg") => format!("{number}°"),
            _ => number.to_string(),
        },
        Some(model::UiValue::Number(number)) => match unit {
            Some("length" | "mm") => crate::prefs::format_length(*number, units, 3),
            Some("angle" | "deg") => format!("{number}°"),
            _ => number.to_string(),
        },
        _ => String::new(),
    }
}

#[cfg(test)]
pub(super) fn draw(ui: &mut egui::Ui, panel: &PanelSnapshot, index: u32, actions: &mut Actions, units: &str, depth: usize) {
    draw_with_images(ui, panel, None, index, actions, units, depth);
}

#[cfg(test)]
pub(crate) fn draw_with_images(
    ui: &mut egui::Ui,
    panel: &PanelSnapshot,
    images: Option<&BTreeMap<String, String>>,
    index: u32,
    actions: &mut Actions,
    units: &str,
    depth: usize,
) {
    draw_above(ui, panel, images, index, actions, units, depth, 0.0);
    if depth == 0 {
        flush_hidden_commit_drafts(ui, panel, actions);
    }
}

/// Draws a node with `below` points kept free under it for the controls laid out after it, so a
/// long table or list scrolls inside what is left and the buttons after it stay in the panel (#26057).
fn draw_above(
    ui: &mut egui::Ui,
    panel: &PanelSnapshot,
    images: Option<&BTreeMap<String, String>>,
    index: u32,
    actions: &mut Actions,
    units: &str,
    depth: usize,
    below: f32,
) {
    if depth == 0 && !(1..=model::UI_VERSION).contains(&panel.ui_version) {
        ui.label(tr!("ui.plugin_panel_newer"));
        return;
    }
    if depth >= model::MAX_WIDGETS {
        return;
    }
    let Some(node) = usize::try_from(index).ok().and_then(|index| panel.panel.layout.nodes.get(index)) else { return };
    ui.push_id(index, |ui| match &node.widget {
        model::Widget::Group(children) => {
            let spacing = ui.spacing().item_spacing.y;
            let heights: Vec<f32> = children.iter().map(|child| last_height(ui, *child)).collect();
            for (at, child) in children.iter().enumerate() {
                let after: f32 = heights.iter().skip(at + 1).map(|height| height + spacing).sum();
                measured(ui, *child, |ui| draw_above(ui, panel, images, *child, actions, units, depth + 1, below + after));
            }
        }
        model::Widget::Tabs(tabs) => {
            let id = ui.scope_id().with("plugin-tabs");
            let mut active = ui.ctx().data_mut(|data| data.get_temp::<usize>(id).filter(|index| *index < tabs.len()).unwrap_or_default());
            let labels: Vec<&str> = tabs.iter().map(|tab| tab.label.as_str()).collect();
            inset(ui, |ui| crate::ui_kit::segmented(ui, &mut active, &labels, crate::ui_kit::Segments { compact: true, ..Default::default() }));
            ui.ctx().data_mut(|data| data.insert_temp(id, active));
            if let Some(tab) = tabs.get(active) {
                draw_above(ui, panel, images, tab.child, actions, units, depth + 1, below);
            }
        }
        model::Widget::Split(split) => {
            if split.vertical {
                let after = last_height(ui, split.second) + ui.spacing().item_spacing.y;
                draw_above(ui, panel, images, split.first, actions, units, depth + 1, below + after);
                measured(ui, split.second, |ui| {
                    ui.separator();
                    draw_above(ui, panel, images, split.second, actions, units, depth + 1, below);
                });
            } else {
                ui.columns(2, |columns| {
                    if let Some(first) = columns.first_mut() {
                        draw_above(first, panel, images, split.first, actions, units, depth + 1, below);
                    }
                    if let Some(second) = columns.get_mut(1) {
                        draw_above(second, panel, images, split.second, actions, units, depth + 1, below);
                    }
                });
            }
        }
        model::Widget::Toolbar(buttons) => inset(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for spec in buttons {
                    button(ui, panel, images, spec, actions);
                }
            });
        }),
        model::Widget::Button(spec) => inset(ui, |ui| button(ui, panel, images, spec, actions)),
        model::Widget::Table(spec) => above(ui, below, |ui| table(ui, panel, spec, actions, units)),
        model::Widget::ItemList(spec) => inset(ui, |ui| {
            let rows = panel.data.rows(&spec.bind);
            if rows.is_empty() {
                ui.label(tr!("ui.plugin_panel_empty"));
            }
            let selected_id = ui.scope_id().with("plugin-list-selection");
            let mut selected = ui.ctx().data_mut(|data| data.get_temp::<String>(selected_id));
            let mut picked = false;
            above(ui, below, |ui| {
                egui::ScrollArea::vertical().id_salt("plugin-list").show_rows(ui, crate::ui_kit::row_height(), rows.len(), |ui, range| {
                    for index in range {
                        if let Some((id, fields)) = rows.get(index) {
                            let text = value_text(fields.get("label").or_else(|| fields.get("name")).or_else(|| fields.values().next()), None, "mm");
                            let response = crate::ui_kit::list_picker(ui, id, &text, selected.as_ref() == Some(id));
                            if response.clicked()
                                && let Some(entry) = &spec.on_select
                            {
                                selected = Some(id.clone());
                                picked = true;
                                actions.push((entry.clone(), event(panel, model::EventKind::Select, &spec.bind, Some(id.clone()), None)));
                            }
                        }
                    }
                });
            });
            ui.ctx().data_mut(|data| {
                if picked {
                    data.insert_temp(panel_selection_id(panel), selected.clone());
                }
                // Nothing selected stores nothing: an empty row id would have every press of the
                // panel's buttons refused (#23395).
                if let Some(selected) = selected {
                    data.insert_temp(selected_id, selected);
                }
            });
        }),
        model::Widget::Form(spec) => inset(ui, |ui| form(ui, panel, spec, actions, units)),
        model::Widget::Text(text) | model::Widget::EmptyState(text) => inset(ui, |ui| {
            let response = ui.label(text);
            crate::scenario::publish_rect(&format!("plugin-panel:{}:{}:text:{index}", panel.plugin, panel.panel.id), response.rect);
        }),
        model::Widget::Progress(path) => inset(ui, |ui| {
            let amount = match panel.data.get(path) {
                Some(model::UiValue::Number(value)) => *value,
                Some(model::UiValue::Integer(value)) => *value as f64,
                _ => 0.0,
            };
            let fraction = amount.clamp(0.0, 1.0) as f32;
            crate::ui_kit::progress(ui, &format!("plugin_panel:{}:{}", panel.plugin, panel.panel.id), fraction);
            ui.label(format!("{:.0} %", fraction * 100.0));
        }),
        model::Widget::Controls(controls) => inset(ui, |ui| kit_controls(ui, panel, controls, actions)),
        model::Widget::ItemTree(_) | model::Widget::Chart(_) | model::Widget::Unknown => inset(ui, |ui| {
            ui.label(tr!("ui.plugin_panel_newer"));
        }),
    });
}

/// Draws a widget that is not a table as far from the panel's sides as a table's card is
/// (`ui_kit::table_custom`'s outer margin), so text, buttons and tables share one left and right
/// edge instead of only the tables being set in (#29501).
fn inset<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let side = solidcraft_theme::Tokens::get().space_12 as i8;
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(side, 0)).show(ui, add).inner
}

fn height_id(ui: &egui::Ui, child: u32) -> egui::Id {
    ui.scope_id().with(("plugin-node-height", child))
}

/// How tall a node was on the last frame; nothing yet is zero.
fn last_height(ui: &egui::Ui, child: u32) -> f32 {
    ui.ctx().data(|data| data.get_temp::<f32>(height_id(ui, child))).unwrap_or_default()
}

/// Draws a node and keeps its height for the scrolling widget before it. A changed height lays
/// the frame out again, so the controls are not pushed out of the panel for a frame.
fn measured(ui: &mut egui::Ui, child: u32, add: impl FnOnce(&mut egui::Ui)) {
    let id = height_id(ui, child);
    let height = ui.scope(add).response.rect.height();
    let previous = ui.ctx().data_mut(|data| {
        let old = data.get_temp::<f32>(id);
        data.insert_temp(id, height);
        old
    });
    if previous.is_none_or(|old| (old - height).abs() > 0.5) {
        ui.ctx().request_discard("plugin panel controls measured");
    }
}

/// Gives a scrolling table or list the height that is left after `below`, never less than a
/// few rows, so it scrolls inside it instead of pushing the controls after it out of the panel.
fn above(ui: &mut egui::Ui, below: f32, add: impl FnOnce(&mut egui::Ui)) {
    let available = ui.available_height();
    if below <= 0.0 || !available.is_finite() {
        add(ui);
        return;
    }
    let least = crate::ui_kit::table_row_height() * 4.0;
    let height = (available - below).max(least.min(available));
    ui.allocate_ui(egui::vec2(ui.available_width(), height), add);
}

/// A tree of kit controls (docs/design/plugin-ui.md): the kit checks it against its vocabulary and
/// draws each node with the kit's own control; presses and changes come back by node id.
fn kit_controls(ui: &mut egui::Ui, panel: &PanelSnapshot, controls: &model::ControlsSpec, actions: &mut Actions) {
    use crate::ui_kit::plugin_ui;
    let prefix = format!("plugin-panel:{}:{}", panel.plugin, panel.panel.id);
    let data = |path: &str| panel.data.get(path).map(ui_value_json);
    let pictures = ui.ctx().data(|data| data.get_temp::<Option<String>>(folder_id(&panel.plugin))).flatten().map(|folder| {
        let folder = std::path::PathBuf::from(folder);
        let approval = panel.approval.clone();
        let read = move |ctx: &egui::Context, path: &str| crate::plugin_images::panel_picture(ctx, &folder, &approval, path);
        std::sync::Arc::new(read) as plugin_ui::Pictures
    });
    let host = plugin_ui::Host { prefix: &prefix, data: &data, pictures };
    // Every `on_*` prop was checked against the manifest's command entries at install.
    match plugin_ui::draw(ui, &controls.root, panel.ui_version, &host, &|_| true) {
        Ok(fired) => {
            for fired in fired {
                let (kind, row) = match fired.kind {
                    plugin_ui::EventKind::Press => {
                        (model::EventKind::Press, ui.ctx().data_mut(|data| data.get_temp::<Option<String>>(panel_selection_id(panel))).flatten())
                    }
                    plugin_ui::EventKind::Change => (model::EventKind::Change, None),
                };
                let value = fired.value.as_ref().and_then(json_ui_value);
                actions.push((fired.entry, event(panel, kind, &fired.id, row, value)));
            }
        }
        Err(refusal) => {
            // Once per refusal, not every frame the panel is drawn.
            let said = egui::Id::unique(("plugin-controls-refusal", &panel.plugin, &panel.panel.id, refusal.to_string()));
            if !ui.ctx().data_mut(|data| data.get_temp::<bool>(said)).unwrap_or(false) {
                log::warn!("plugin {} panel {}: {refusal}", panel.plugin, panel.panel.id);
                ui.ctx().data_mut(|data| data.insert_temp(said, true));
            }
            ui.label(tr!("ui.plugin_panel_newer"));
        }
    }
}

fn folder_id(plugin: &str) -> egui::Id {
    egui::Id::unique(("plugin-folder", plugin))
}

fn ui_value_json(value: &model::UiValue) -> serde_json::Value {
    match value {
        model::UiValue::None => serde_json::Value::Null,
        model::UiValue::Flag(flag) => json!(flag),
        model::UiValue::Integer(number) => json!(number),
        model::UiValue::Number(number) => json!(number),
        model::UiValue::Text(text) | model::UiValue::GeometryRef(text) => json!(text),
    }
}

fn json_ui_value(value: &serde_json::Value) -> Option<model::UiValue> {
    match value {
        serde_json::Value::Bool(flag) => Some(model::UiValue::Flag(*flag)),
        serde_json::Value::Number(number) => number.as_f64().map(model::UiValue::Number),
        serde_json::Value::String(text) => Some(model::UiValue::Text(text.clone())),
        _ => None,
    }
}

pub(super) const TABLE_ROW_INDENT: f32 = 14.0;

fn table(ui: &mut egui::Ui, panel: &PanelSnapshot, spec: &model::TableSpec, actions: &mut Actions, units: &str) {
    let rows = panel.data.rows(&spec.bind);
    let columns: Vec<_> = spec.columns.iter().map(|column| crate::ui_kit::Column::new(&column.label, 1.0).flex()).collect();
    let selected_id = ui.scope_id().with("plugin-selection");
    let mut selected = ui.ctx().data_mut(|data| data.get_temp::<BTreeSet<String>>(selected_id).unwrap_or_default());
    let mut picked = false;
    crate::ui_kit::table_custom(
        ui,
        &format!("plugin:{}:{}:{}", panel.plugin, panel.panel.id, spec.bind),
        &columns,
        tr!("ui.plugin_panel_empty"),
        |ui, table| {
            table.headers(ui, |_, _| false);
            egui::ScrollArea::vertical().id_salt("plugin-table").show_rows(ui, crate::ui_kit::table_row_height(), rows.len(), |ui, range| {
                for index in range {
                    if let Some((key, fields)) = rows.get(index) {
                        let row_id = value_text(fields.get(&spec.row_id), None, "mm");
                        let row_id = if row_id.is_empty() { key.clone() } else { row_id };
                        let indent = match fields.get("indent") {
                            Some(model::UiValue::Integer(level)) => (*level).clamp(0, model::MAX_TABLE_ROW_INDENT as i64) as usize,
                            Some(model::UiValue::Number(level)) => (*level as i64).clamp(0, model::MAX_TABLE_ROW_INDENT as i64) as usize,
                            Some(model::UiValue::Text(text)) => {
                                text.parse::<i64>().unwrap_or(0).clamp(0, model::MAX_TABLE_ROW_INDENT as i64) as usize
                            }
                            _ => 0,
                        };
                        let response = table.row(ui, key, selected.contains(&row_id), |row| {
                            for (column_index, column) in spec.columns.iter().enumerate() {
                                row.cell(|ui| {
                                    if column_index == 0 && indent > 0 {
                                        ui.add_space(indent as f32 * TABLE_ROW_INDENT);
                                    }
                                    // Keep cell text non-selectable so clicks and double-clicks over
                                    // cell labels reach `table.row`'s row interaction (#23396).
                                    ui.add(egui::Label::new(value_text(fields.get(&column.key), column.unit.as_deref(), units)).selectable(false));
                                });
                            }
                        });
                        crate::scenario::publish_rect(&format!("plugin-panel:{}:{}:row:{row_id}", panel.plugin, panel.panel.id), response.rect);
                        if response.double_clicked()
                            && let Some(entry) = &spec.on_edit
                        {
                            actions.push((entry.clone(), event(panel, model::EventKind::Edit, &spec.bind, Some(row_id.clone()), None)));
                        } else if response.clicked() && spec.select != model::SelectionMode::None {
                            if spec.select == model::SelectionMode::Single {
                                selected.clear();
                            }
                            picked = true;
                            if !selected.insert(row_id.clone()) {
                                selected.remove(&row_id);
                            }
                            if let Some(entry) = &spec.on_select {
                                actions.push((entry.clone(), event(panel, model::EventKind::Select, &spec.bind, Some(row_id), None)));
                            }
                        }
                    }
                }
            });
        },
    );
    let selection_str = if selected.is_empty() {
        None
    } else if selected.len() == 1 {
        selected.iter().next().cloned()
    } else {
        Some(selected.iter().cloned().collect::<Vec<_>>().join(","))
    };
    ui.ctx().data_mut(|data| {
        // A button acts on the table or list picked in last, so only a pick writes this: a table
        // drawn later, with nothing picked in it, leaves it alone (#23397).
        if picked {
            data.insert_temp(panel_selection_id(panel), selection_str);
        }
        data.insert_temp(selected_id, selected);
    });
}

fn form(ui: &mut egui::Ui, panel: &PanelSnapshot, spec: &model::FormSpec, actions: &mut Actions, units: &str) {
    for field in &spec.fields {
        let path = format!("{}/{}", spec.bind, field.key);
        let current = panel.data.get(&path);
        let mut changed = None;
        ui.add_enabled_ui(field.on_change.is_some(), |ui| match field.kind {
            model::FieldKind::Toggle => {
                let mut value = matches!(current, Some(model::UiValue::Flag(true)));
                if crate::ui_kit::row(ui, &field.label, |ui| crate::ui_kit::checkbox(ui, "", &mut value)).changed() {
                    changed = Some(model::UiValue::Flag(value));
                }
            }
            model::FieldKind::Choice => {
                let mut selected =
                    field.choices.iter().position(|choice| matches!(current, Some(model::UiValue::Text(text)) if text == choice)).unwrap_or_default();
                let options: Vec<_> = field.choices.iter().map(String::as_str).collect();
                if crate::ui_kit::choice_row(ui, &field.label, &path, &mut selected, &options).changed()
                    && let Some(value) = field.choices.get(selected)
                {
                    changed = Some(model::UiValue::Text(value.clone()));
                }
            }
            model::FieldKind::Number | model::FieldKind::Length | model::FieldKind::Angle => {
                let source = match current {
                    Some(model::UiValue::Number(value)) => *value,
                    Some(model::UiValue::Integer(value)) => *value as f64,
                    _ => 0.0,
                };
                let (scale, unit) = crate::prefs::unit_scale(units);
                let scale = if field.kind == model::FieldKind::Length { scale } else { 1.0 };
                let suffix = match field.kind {
                    model::FieldKind::Length => format!(" {unit}"),
                    model::FieldKind::Angle => "°".into(),
                    _ => String::new(),
                };
                // A draft is in the unit it was typed in: any change of units, a switch back too,
                // starts again from the panel's value.
                let id = ui.scope_id().with(&path);
                let unit = id.with("unit");
                if ui.ctx().data_mut(|data| data.get_temp::<String>(unit)).is_some_and(|was| was != suffix) {
                    ui.ctx().data_mut(|data| data.remove::<Draft<f64>>(id));
                }
                ui.ctx().data_mut(|data| data.insert_temp(unit, suffix.clone()));
                let mut draft = if field.commit_only { Draft::load_commit_only(ui, id, source * scale) } else { Draft::load(ui, id, source * scale) };
                let response = crate::ui_kit::row(ui, &field.label, |ui| {
                    crate::ui_kit::number_field(ui, &mut draft.value, f64::NEG_INFINITY..=f64::INFINITY, 0.1, &suffix)
                });
                if field.commit_only {
                    let escaped = (response.lost_focus() || response.drag_stopped()) && ui.input(|input| input.key_pressed(egui::Key::Escape));
                    if escaped {
                        ui.ctx().request_repaint();
                    }
                    let active = response.has_focus() || response.dragged();
                    let was_dirty = draft.dirty;
                    // When the host updated a clean focused DragValue, blurring re-parses egui's
                    // stale text buffer and sets `response.changed()` even though the user never
                    // edited the field. Ignore that blur-only change and restore the host value.
                    let stale_blur = !was_dirty && draft.clean_host_updated && response.lost_focus();
                    let edited = was_dirty || (response.changed() && !stale_blur);
                    let baseline = draft.submitted.last().copied().unwrap_or(draft.observed_source);
                    let ended = (response.lost_focus() && !escaped) || (response.drag_stopped() && !escaped) || (response.changed() && !active);
                    let commit = ended && edited && draft.value != baseline;
                    if stale_blur {
                        ui.ctx().request_repaint();
                    }
                    let sent = commit.then(|| draft.value / scale);
                    changed = sent.map(model::UiValue::Number);
                    let still_dirty = active && edited && !escaped && !commit;
                    let pending = still_dirty
                        .then(|| {
                            field.on_change.as_ref().filter(|_| draft.value != baseline).map(|entry| PendingCommit {
                                path: path.clone(),
                                entry: entry.clone(),
                                value: model::UiValue::Number(draft.value / scale),
                                draft: PendingDraftValue::Number(draft.value),
                                rendered_pass: ui.ctx().cumulative_pass_nr(),
                            })
                        })
                        .flatten();
                    record_pending_commit(ui, panel, id, pending);
                    let finished = !active
                        && (escaped
                            || ((response.lost_focus() || response.drag_stopped()) && !commit)
                            || (sent.is_none() && draft.submitted.is_empty()));
                    draft.store_commit_only(ui, id, sent.map(|sent| sent * scale), finished, still_dirty);
                } else {
                    let sent = response.changed().then(|| draft.value / scale);
                    changed = sent.map(model::UiValue::Number);
                    draft.store(ui, id, sent.map(|sent| sent * scale), !response.has_focus() && !response.dragged());
                }
            }
            model::FieldKind::Selection => {
                let text = value_text(current, None, units);
                let response = crate::ui_kit::row(ui, &field.label, |ui| {
                    crate::ui_kit::selection_field(ui, &text, crate::ui_kit::Selection { active: false, filled: !text.is_empty() })
                });
                if response.clicked()
                    && let Some(entry) = &field.on_change
                {
                    actions.push((entry.clone(), event(panel, model::EventKind::Change, &path, None, None)));
                }
            }
            model::FieldKind::Text => {
                let id = ui.scope_id().with(&path);
                let source = value_text(current, None, units);
                let mut draft = if field.commit_only { Draft::load_commit_only(ui, id, source) } else { Draft::load(ui, id, source) };
                let (_, response) = crate::ui_kit::row(ui, &field.label, |ui| crate::ui_kit::text_field_reserving(ui, &mut draft.value, "", 0.0));
                if field.commit_only {
                    let escaped = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape));
                    if escaped {
                        ui.ctx().request_repaint();
                    }
                    let was_dirty = draft.dirty;
                    let edited = was_dirty || response.changed();
                    let baseline = draft.submitted.last().unwrap_or(&draft.observed_source);
                    let commit = response.lost_focus() && !escaped && edited && &draft.value != baseline;
                    let sent = commit.then(|| draft.value.clone());
                    changed = sent.clone().map(model::UiValue::Text);
                    let still_dirty = response.has_focus() && edited && !escaped && !commit;
                    let pending = still_dirty
                        .then(|| {
                            field.on_change.as_ref().filter(|_| &draft.value != baseline).map(|entry| PendingCommit {
                                path: path.clone(),
                                entry: entry.clone(),
                                value: model::UiValue::Text(draft.value.clone()),
                                draft: PendingDraftValue::Text(draft.value.clone()),
                                rendered_pass: ui.ctx().cumulative_pass_nr(),
                            })
                        })
                        .flatten();
                    record_pending_commit(ui, panel, id, pending);
                    let finished = response.lost_focus() && (escaped || !commit);
                    draft.store_commit_only(ui, id, sent, finished, still_dirty);
                } else {
                    let sent = response.changed().then(|| draft.value.clone());
                    changed = sent.clone().map(model::UiValue::Text);
                    draft.store(ui, id, sent, response.lost_focus());
                }
            }
        });
        if let (Some(value), Some(entry)) = (changed, &field.on_change) {
            actions.push((entry.clone(), event(panel, model::EventKind::Change, &path, None, Some(value))));
        }
    }
}
