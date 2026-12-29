//! Transient plugin panels, shared by the window, commands and headless callers.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct PanelPackage {
    pub name: String,
    pub approval: String,
    pub declarations: ui::Declarations,
    pub data: BTreeMap<String, ui::PanelData>,
    pub visible: BTreeMap<String, bool>,
    /// Explicit guest visibility requests; user docking and closing stays in the workspace layout.
    pub visibility_revision: BTreeMap<String, u64>,
}

#[derive(Clone, Debug)]
pub struct PanelSnapshot {
    pub plugin: String,
    pub units: String,
    pub plugin_name: String,
    pub approval: String,
    pub ui_version: u32,
    pub panel: ui::PanelSpec,
    pub data: ui::PanelData,
    pub visible: bool,
    pub visibility_revision: u64,
}

pub(super) fn register_package(session: &mut Session, package: &Package) -> Result<()> {
    let Some(runtime) = package.manifest.runtime.as_ref() else { return Ok(()) };
    let Some(declarations) = runtime.ui.as_ref() else { return Ok(()) };
    declarations.validate(runtime)?;
    let id = &package.manifest.id;
    if session.plugin_state.panels.get(id).is_some_and(|panels| panels.approval == package.approval) {
        return Ok(());
    }
    session.plugin_state.panels.insert(
        id.clone(),
        PanelPackage {
            name: package.manifest.name.clone(),
            approval: package.approval.clone(),
            declarations: declarations.clone(),
            data: declarations.panels.iter().map(|panel| (panel.id.clone(), ui::PanelData::default())).collect(),
            visible: declarations.panels.iter().map(|panel| (panel.id.clone(), panel.initially_visible)).collect(),
            visibility_revision: declarations.panels.iter().map(|panel| (panel.id.clone(), 0)).collect(),
        },
    );
    Ok(())
}

/// Discover inert declarations when the installed package list changes. No guest code runs.
pub fn sync_panels(session: &mut Session) {
    let mut found = BTreeSet::new();
    for (id, folder) in import::package_folders(session) {
        if session.disabled_plugins.contains(&id) {
            continue;
        }
        let Ok(manifest) = with_installed(session, &folder, || import::read_manifest(&folder)) else { continue };
        if manifest.runtime.as_ref().and_then(|runtime| runtime.ui.as_ref()).is_none() {
            continue;
        }
        let Ok(package) = with_installed(session, &folder, || read_package(&folder)) else { continue };
        if register_package(session, &package).is_ok() {
            found.insert(id.clone());
            session.plugin_state.packages.entry(id).or_insert(folder);
        }
    }
    session.plugin_state.panels.retain(|id, _| found.contains(id));
    // A new document may not have read the grant store yet. Read it once at
    // discovery, never during a paint pass. The worker rechecks before running.
    if session
        .plugin_state
        .panels
        .values()
        .any(|p| p.declarations.panels.iter().any(|panel| panel.surface.as_ref().is_some_and(|surface| surface.on_show.is_some())))
    {
        session.plugin_state.refresh_stored();
    }
}

impl Session {
    /// Adopt successful command updates once at the start of a UI frame.
    pub fn merge_plugin_panel_data(&mut self) {
        for package in self.plugin_state.panels.values_mut() {
            for data in package.data.values_mut() {
                data.merge_frame();
            }
        }
    }
    pub fn plugin_panels(&self) -> Vec<PanelSnapshot> {
        self.plugin_state
            .panels
            .iter()
            .filter(|(id, _)| !self.disabled_plugins.contains(*id))
            .flat_map(|(id, package)| {
                let approved = self.plugin_state.grants.get(id).and_then(|g| g.package_hash.as_deref()) == Some(package.approval.as_str());
                package.declarations.panels.iter().map(move |panel| PanelSnapshot {
                    plugin: id.clone(),
                    units: self.doc.units.clone(),
                    plugin_name: package.name.clone(),
                    approval: package.approval.clone(),
                    ui_version: package.declarations.ui_version,
                    panel: {
                        // Keep the static panel available to an unreviewed install, but never
                        // queue an automatic command until this exact package is approved.
                        let mut spec = panel.clone();
                        if !approved && let Some(surface) = &mut spec.surface {
                            surface.on_show = None;
                        }
                        spec
                    },
                    data: package.data.get(&panel.id).cloned().unwrap_or_default(),
                    visible: package.visible.get(&panel.id).copied().unwrap_or(true),
                    visibility_revision: package.visibility_revision.get(&panel.id).copied().unwrap_or(0),
                })
            })
            .collect()
    }
}

fn caller<'a>(session: Option<&'a mut Session>, panel: &str) -> craft_plugin::Result<&'a mut PanelPackage> {
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "ui".into(), reason: "no active transaction".into() })?;
    let package = session
        .plugin_state
        .ui_caller
        .as_ref()
        .and_then(|id| session.plugin_state.panels.get_mut(id))
        .ok_or_else(|| HostError::PermissionDenied { permission: "ui: no panel namespace for this component".into() })?;
    if package.declarations.panel(panel).is_none() {
        return Err(HostError::InvalidInput { field: "ui.panel".into(), reason: "unknown panel in this component's namespace".into() });
    }
    Ok(package)
}
pub(super) fn set_data(session: Option<&mut Session>, panel: &str, updates: &[ui::Datum]) -> craft_plugin::Result<()> {
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "ui".into(), reason: "no active transaction".into() })?;
    let mut candidate = session.scratch();
    let package = caller(Some(&mut candidate), panel)?;
    let declaration =
        package.declarations.panel(panel).ok_or_else(|| HostError::InvalidInput { field: "ui.panel".into(), reason: "unknown panel".into() })?;
    package
        .data
        .get_mut(panel)
        .ok_or_else(|| HostError::InvalidInput { field: "ui.panel".into(), reason: "unknown panel".into() })?
        .set_data_for_panel(declaration, updates)?;
    check_retained_data(&candidate)?;
    session.plugin_state.panels = candidate.plugin_state.panels;
    Ok(())
}

/// Count the logical snapshots, including pending frame updates, before retaining them.
pub fn check_retained_data(session: &Session) -> craft_plugin::Result<()> {
    let data: BTreeMap<_, BTreeMap<_, _>> = session
        .plugin_state
        .panels
        .iter()
        .map(|(id, package)| {
            (
                id,
                package
                    .data
                    .iter()
                    .map(|(panel, data)| {
                        let mut data = data.clone();
                        data.merge_frame();
                        (panel, data)
                    })
                    .collect(),
            )
        })
        .collect();
    let bytes =
        serde_json::to_vec(&(data, &session.plugin_state.listener_data)).map_err(|error| HostError::Trap { reason: error.to_string() })?.len();
    if bytes > 16 * 1024 * 1024 {
        return Err(HostError::LimitExceeded { limit: "listener panel data exceeds 16 MiB retained JSON bytes".into() });
    }
    Ok(())
}
pub(super) fn clear_data(session: Option<&mut Session>, panel: &str) -> craft_plugin::Result<()> {
    if let Some(data) = caller(session, panel)?.data.get_mut(panel) {
        data.clear_data();
    }
    Ok(())
}
pub(super) fn show_panel(session: Option<&mut Session>, panel: &str, visible: bool) -> craft_plugin::Result<()> {
    let package = caller(session, panel)?;
    let revision = package
        .visibility_revision
        .get(panel)
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| HostError::LimitExceeded { limit: "ui visibility requests".into() })?;
    package.visible.insert(panel.into(), visible);
    package.visibility_revision.insert(panel.into(), revision);
    Ok(())
}

/// Host-only identity of the source the user released. The guest still receives
/// only the declared row, action and landing point, even when a preview was shown.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DropBinding {
    pub view: String,
    pub element: String,
    pub reference: String,
}

impl DropBinding {
    pub fn matches(&self, view: &ui::surface::View, row: &str, entry: &str) -> bool {
        view.id == self.view
            && view
                .elements
                .iter()
                .any(|e| e.id == self.element && e.row == row && e.drop == entry && e.drag_preview == self.reference && !e.disabled)
    }

    pub(crate) fn check(&self, session: &Session, package: &Package, entry: &str, event: Option<&ui::UiEvent>) -> Result<()> {
        let stale = || error("this panel drop is no longer available");
        let event = event.filter(|e| e.event == ui::EventKind::Press && e.path == entry && e.value.is_some()).ok_or_else(stale)?;
        let row = event.row.as_deref().ok_or_else(stale)?;
        let current = session.plugin_state.panels.get(&package.manifest.id).filter(|p| p.approval == package.approval);
        let view = current.and_then(|p| p.data.get(&event.panel)).and_then(ui::PanelData::latest_surface).ok_or_else(stale)?;
        if !self.matches(view, row, entry) {
            return Err(stale());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelAction {
    Invoke,
    Initialize,
    AlreadyLoaded,
}

/// Re-check the exact action, target and kind on the worker. A view can have changed
/// while the click waited in the command queue. The first frame may only run the
/// read-only initializer or one of the original static layout's actions.
pub(super) fn panel_action(session: &Session, package: &Package, entry: &str, event: &ui::UiEvent) -> Result<PanelAction> {
    let plugin = &package.manifest.id;
    let declarations = package.manifest.runtime.as_ref().and_then(|r| r.ui.as_ref()).ok_or_else(|| error("unknown panel package"))?;
    let panel = declarations.panel(&event.panel).ok_or_else(|| error("unknown panel"))?;
    let Some(spec) = &panel.surface else { return Ok(PanelAction::Invoke) };
    let current = session.plugin_state.panels.get(plugin).filter(|p| p.approval == package.approval);
    let view = current.and_then(|p| p.data.get(&panel.id)).and_then(ui::PanelData::latest_surface);
    if spec.on_show.as_deref() == Some(entry)
        && entry == event.path
        && event.event == ui::EventKind::Press
        && event.row.is_none()
        && event.value.is_none()
    {
        // Another command may have populated the view after this opening was queued.
        return Ok(if view.is_some() { PanelAction::AlreadyLoaded } else { PanelAction::Initialize });
    }
    if let Some(view) = view {
        if entry != event.path || !view.allows(event) {
            return Err(error("this panel action is no longer available"));
        }
    } else {
        // Static buttons may carry a selected row, but only a live surface drop
        // sends a value with a press. A fallback button can share its entry.
        if event.event == ui::EventKind::Press && event.value.is_some() {
            return Err(error("this panel action is no longer available"));
        }
        // While empty the ordinary layout is active. Its actions are independent
        // of which entries the surface may use once its first view arrives.
        let mut fallback = declarations.clone();
        if let Some(declaration) = fallback.panels.iter_mut().find(|p| p.id == panel.id) {
            declaration.surface = None;
        }
        let command = format!("{plugin}.{entry}");
        if !(0..panel.layout.nodes.len()).any(|n| fallback.action_command(plugin, n as u32, event).as_ref().ok() == Some(&command)) {
            return Err(error("the panel has no active surface"));
        }
    }
    Ok(PanelAction::Invoke)
}

/// Only the host envelope opts into event delivery; entry input remains plugin-owned.
pub(super) fn event_for(manifest: &Manifest, entry: &str, event: Option<&ui::UiEvent>) -> Result<Option<ui::UiEvent>> {
    let Some(event) = event else { return Ok(None) };
    let declarations = manifest
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.ui.as_ref())
        .ok_or_else(|| HostError::InvalidInput { field: "ui_event".into(), reason: "the plugin does not declare a panel UI".into() })?;
    event.validate()?;
    let panel = declarations.panel(&event.panel).ok_or_else(|| error("unknown panel event target"))?;
    let command = format!("{}.{}", manifest.id, entry);
    if !panel.layout.nodes.iter().enumerate().any(|(index, _)| {
        u32::try_from(index).ok().and_then(|node| declarations.action_command(&manifest.id, node, event).ok()).as_ref() == Some(&command)
    }) {
        return Err(error("panel event does not name this entry's declared action"));
    }
    Ok(Some(event.clone()))
}
