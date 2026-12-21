//! Transient plugin panels, shared by the window, commands and headless callers.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct PanelPackage {
    pub point_at_granted: bool,
    pub point_at: Option<(String, String)>,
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
    session.plugin_state.panel_open.retain(|(plugin, _), _| plugin != id);
    session.plugin_state.panels.insert(
        id.clone(),
        PanelPackage {
            point_at_granted: craft_plugin::has_capability(&package.manifest.granted_capabilities(), "point-at", (0, 1)),
            point_at: None,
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
}

impl Session {
    /// Host-only marker state; no coordinates are shared with a guest.
    pub fn plugin_point_at_targets(&self) -> Vec<(String, String, String)> {
        self.plugin_state
            .panels
            .iter()
            .filter(|(id, _)| !self.disabled_plugins.contains(*id))
            .filter_map(|(id, package)| {
                package
                    .point_at
                    .as_ref()
                    .filter(|(panel, _)| {
                        self.plugin_state
                            .panel_open
                            .get(&(id.to_string(), panel.clone()))
                            .copied()
                            .unwrap_or_else(|| package.visible.get(panel).copied().unwrap_or(false))
                    })
                    .map(|(panel, target)| (id.clone(), panel.clone(), target.clone()))
            })
            .collect()
    }
    pub fn clear_plugin_point_at(&mut self, plugin: &str) {
        if let Some(package) = self.plugin_state.panels.get_mut(plugin) {
            package.point_at = None;
        }
    }
    /// Track host docking state and clear guidance only for its closing owner.
    pub fn set_plugin_panel_open(&mut self, plugin: &str, panel: &str, open: bool) {
        if let Some(package) = self.plugin_state.panels.get_mut(plugin)
            && package.declarations.panel(panel).is_some()
        {
            self.plugin_state.panel_open.insert((plugin.into(), panel.into()), open);
            if !open && package.point_at.as_ref().is_some_and(|(owner, _)| owner == panel) {
                package.point_at = None;
            }
        }
    }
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
                package.declarations.panels.iter().map(move |panel| PanelSnapshot {
                    plugin: id.clone(),
                    units: self.doc.units.clone(),
                    plugin_name: package.name.clone(),
                    approval: package.approval.clone(),
                    ui_version: package.declarations.ui_version,
                    panel: panel.clone(),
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
    let layout = &package
        .declarations
        .panel(panel)
        .ok_or_else(|| HostError::InvalidInput { field: "ui.panel".into(), reason: "unknown panel".into() })?
        .layout;
    package
        .data
        .get_mut(panel)
        .ok_or_else(|| HostError::InvalidInput { field: "ui.panel".into(), reason: "unknown panel".into() })?
        .set_data_for(layout, updates)?;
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
pub(super) fn point_at(session: Option<&mut Session>, panel: &str, target: Option<&str>) -> craft_plugin::Result<()> {
    if let Some(target) = target
        && target != "browser"
        && target != "timeline-marker"
        && catalog_command(target).is_none()
    {
        return Err(HostError::InvalidInput { field: "ui.point_at.target".into(), reason: "unknown host control".into() });
    }
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "ui".into(), reason: "no active transaction".into() })?;
    let open = session
        .plugin_state
        .ui_caller
        .as_ref()
        .and_then(|id| session.plugin_state.panel_open.get(&(id.clone(), panel.into())))
        .copied();
    let package = caller(Some(&mut *session), panel)?;
    if !package.point_at_granted {
        return Err(HostError::PermissionDenied { permission: "point-at@0.1 is not granted".into() });
    }
    if target.is_some() && !open.unwrap_or_else(|| package.visible.get(panel).copied().unwrap_or(false)) {
        return Err(HostError::PermissionDenied { permission: "ui.point_at requires an open panel".into() });
    }
    package.point_at = target.map(|target| (panel.into(), target.into()));
    Ok(())
}
pub(super) fn show_panel(session: Option<&mut Session>, panel: &str, visible: bool) -> craft_plugin::Result<()> {
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "ui".into(), reason: "no active transaction".into() })?;
    let plugin = session.plugin_state.ui_caller.clone();
    let package = caller(Some(&mut *session), panel)?;
    let revision = package
        .visibility_revision
        .get(panel)
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| HostError::LimitExceeded { limit: "ui visibility requests".into() })?;
    if !visible && package.point_at.as_ref().is_some_and(|(owner, _)| owner == panel) {
        package.point_at = None;
    }
    package.visible.insert(panel.into(), visible);
    package.visibility_revision.insert(panel.into(), revision);
    if let Some(plugin) = plugin {
        session.plugin_state.panel_open.insert((plugin, panel.into()), visible);
    }
    Ok(())
}

/// Only the host envelope opts into event delivery; entry input remains plugin-owned.
#[cfg(any(test, all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64"))))]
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
