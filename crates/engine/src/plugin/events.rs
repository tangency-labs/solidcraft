//! Design and linked-file invalidations on the command worker.
use super::*;

/// The latest observed state of one changed linked source. The digest is host-only: repeated
/// checks of the same bytes do not enqueue another notification.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LinkChange {
    pub component: u64,
    pub name: Option<String>,
    /// Absolute source path, as held by the open session.
    pub path: String,
    /// Whether the design has read these bytes, rather than only observed them on disk.
    pub read: bool,
    #[serde(skip)]
    pub(crate) digest: String,
}

pub(crate) fn record_link_change(session: &mut Session, component: u64, path: String, digest: String, read: bool) {
    let change =
        LinkChange { component, name: session.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()), path, read, digest };
    if session.plugin_state.link_changes.get(&component) != Some(&change) {
        let changes = std::sync::Arc::make_mut(&mut session.plugin_state.link_changes);
        changes.retain(|component, _| session.doc.links.contains_key(component));
        changes.insert(component, change);
    }
}

/// Record only successful source reads. No filesystem access is added to command completion.
pub(crate) fn record_changed_link_reads(session: &mut Session, before: &solidcraft_doc::Document) {
    let reads: Vec<_> = session
        .doc
        .links
        .iter()
        .filter_map(|(component, link)| {
            let previous = before.links.get(component);
            if previous.is_some_and(|old| old.path == link.path && old.file_sha256 == link.file_sha256) {
                return None;
            }
            Some((*component, link.path.clone(), link.file_sha256.clone()?))
        })
        .collect();
    for (component, path, digest) in reads {
        std::sync::Arc::make_mut(&mut session.plugin_state.link_reads).insert(component);
        record_link_change(session, component, path, digest, true);
    }
}

/// Record the selected components whose source was successfully applied, even if its bytes
/// already match the document. Failed or unselected links never enter this list.
pub(crate) fn record_link_reads(session: &mut Session, components: &[u64]) {
    for component in components {
        let Some((path, digest)) = session.doc.links.get(component).and_then(|link| Some((link.path.clone(), link.file_sha256.clone()?))) else {
            continue;
        };
        std::sync::Arc::make_mut(&mut session.plugin_state.link_reads).insert(*component);
        record_link_change(session, *component, path, digest, true);
    }
}

/// Deliver one already coalesced invalidation. The window calls this on its command worker,
/// after the host action finishes. No guest result is ever adopted into the design.
pub fn design_changed(session: &mut Session, design: Option<DesignToken>) {
    design_notifications(session, design, true, &[]);
}

/// Deliver only the events each approved read listener declared. Disk observations alone do
/// not change the design token or invoke existing whole-design listeners.
pub fn design_notifications(session: &mut Session, design: Option<DesignToken>, changed: bool, links: &[LinkChange]) {
    view_notifications(session, design, changed, links, false);
}

/// Deliver coalesced view and design events through the same read-only listener boundary.
pub fn view_notifications(session: &mut Session, design: Option<DesignToken>, changed: bool, links: &[LinkChange], view_changed: bool) {
    session.plugin_state.refresh_stored();
    let mut approved_listeners = BTreeSet::new();
    for (id, folder) in import::package_folders(session) {
        if session.disabled_plugins.contains(&id) {
            continue;
        }
        let manifest = with_installed(session, &folder, || import::read_manifest(&folder));
        let Ok(manifest) = manifest else { continue };
        if let Some(failures) = session.plugin_state.listener_entry_failures.get_mut(&id) {
            failures.retain(|entry, _| {
                let runtime = manifest.runtime.as_ref();
                if let Some(panel) = entry.strip_prefix("on_show:") {
                    runtime.and_then(|runtime| runtime.ui.as_ref()).and_then(|ui| ui.panel(panel)).is_some_and(|panel| panel.on_show.is_some())
                } else {
                    true
                }
            });
            if failures.is_empty() {
                session.plugin_state.listener_entry_failures.remove(&id);
                session.plugin_state.listener_failures.remove(&id);
            } else {
                let diagnostic = failures.iter().map(|(entry, error)| format!("{entry}: {error}")).collect::<Vec<_>>().join("\n");
                retain_failure(session, id.clone(), diagnostic);
            }
        }
        if !manifest.runtime.as_ref().is_some_and(|runtime| !runtime.listeners.is_empty()) {
            continue;
        }
        let package = with_installed(session, &folder, || read_package(&folder));
        let package = match package {
            Ok(package) => package,
            Err(error) => {
                retain_failure(session, id, error);
                continue;
            }
        };
        if runtime_has_panels(&package) && !session.plugin_state.listener_open_plugins.as_ref().is_some_and(|open| open.contains(&id)) {
            continue;
        }
        let view_changed = view_changed && session.plugin_state.listener_open_plugins.as_ref().is_some_and(|open| open.contains(&id));
        // Background execution requires approval of this exact declaration and component.
        if session.plugin_state.grants.get(&id).and_then(|grants| grants.package_hash.as_deref()) != Some(package.approval.as_str()) {
            continue;
        }
        // Only the declaration included in the approved bytes authorizes invocations.
        let Some(runtime) = package.manifest.runtime.as_ref() else { continue };
        let granted = session.plugin_state.grants.get(&id).map(|grants| grants.folders.as_slice()).unwrap_or_default();
        // Hidden names inside a granted folder stay out of reach, as they do for the package's reads.
        let scope = solidcraft_io::vfs::PathScope::of_agent([], approved_file_folders(granted, &runtime.permissions.files, false)).without_hidden();
        // Unread disk state has the same folder boundary as the package's file reads.
        // Versions already read into the design remain visible without a file grant.
        // An unread source must lie inside both the plugin's approved read folders and the
        // session's own scope (`--allow-path`), as `granted_folders` narrows file grants.
        let session_scope = solidcraft_io::vfs::current_scope();
        let links: Vec<_> = links
            .iter()
            .filter(|link| link.read || (scope.check(&link.path).is_ok() && session_scope.as_ref().is_none_or(|s| s.check(&link.path).is_ok())))
            .collect();
        let listeners = runtime.listeners.clone();
        approved_listeners.extend(listeners.iter().map(|listener| format!("{id}.{}", listener.entry)));
        if let Some(failures) = session.plugin_state.listener_entry_failures.get_mut(&id) {
            failures.retain(|entry, _| entry.starts_with("on_show:") || listeners.iter().any(|listener| listener.entry == *entry));
        }
        let mut invoked = false;
        for listener in listeners {
            let include_links = !links.is_empty() && listener.on.iter().any(|on| on == "design.links_changed");
            if !(view_changed && listener.on.iter().any(|on| on == "view.changed")
                || include_links
                || changed && listener.on.iter().any(|on| on == "design.changed"))
            {
                continue;
            }
            invoked = true;
            std::sync::Arc::make_mut(&mut session.plugin_state.listener_data).remove(&format!("{id}.{}", listener.entry));
            let mut event = json!({"design":design});
            if include_links {
                event["links"] = json!(links);
            }
            let result = invoke_listener(session, &package, &id, &listener.entry, design.clone(), &event);
            match result {
                Ok(()) => {
                    if let Some(failures) = session.plugin_state.listener_entry_failures.get_mut(&id) {
                        failures.remove(&listener.entry);
                    }
                }
                Err(error) => {
                    session
                        .plugin_state
                        .listener_entry_failures
                        .entry(id.clone())
                        .or_default()
                        .insert(listener.entry, error.to_string().chars().take(4096).collect());
                }
            }
        }
        if !invoked {
            continue;
        }
        let failures = session.plugin_state.listener_entry_failures.get(&id);
        if let Some(failures) = failures.filter(|failures| !failures.is_empty()) {
            let diagnostic = failures.iter().map(|(entry, error)| format!("{entry}: {error}")).collect::<Vec<_>>().join("\n");
            retain_failure(session, id, diagnostic);
        } else {
            session.plugin_state.listener_entry_failures.remove(&id);
            session.plugin_state.listener_failures.remove(&id);
        }
    }
    // A partial event keeps outputs of listeners it did not invoke. Replaced packages cannot
    // retain output under an old approval. Disabled packages keep the engine's existing cache
    // behavior; the window filters their output before publishing it.
    std::sync::Arc::make_mut(&mut session.plugin_state.listener_data)
        .retain(|key, _| approved_listeners.contains(key) || key.split_once('.').is_some_and(|(id, _)| session.disabled_plugins.contains(id)));
}

fn retain_failure(session: &mut Session, id: String, error: impl std::fmt::Display) {
    session.plugin_state.listener_failures.insert(id, error.to_string().chars().take(4096).collect());
}

/// Hook for panel support (#19516). Until the panel contract lands, keep only bounded JSON.
pub(super) fn listener_panel_data(session: &mut Session, plugin: &str, entry: &str, data: Value) -> craft_plugin::Result<()> {
    const MAX_RETAINED_BYTES: usize = 16 * 1024 * 1024;
    let json_bytes = serde_json::to_vec(&data).map_err(|error| HostError::Trap { reason: error.to_string() })?.len();
    if json_bytes > MAX_JSON_BYTES {
        return Err(HostError::LimitExceeded { limit: format!("listener reply exceeds {MAX_JSON_BYTES} JSON bytes") });
    }
    let key = format!("{plugin}.{entry}");
    // Measure the prospective map by reference, before publishing anything. This work stays
    // on the command worker; AppState and Session copies share the retained JSON via Arc.
    let mut retained: BTreeMap<&str, &Value> = session.plugin_state.listener_data.iter().map(|(key, value)| (key.as_str(), value)).collect();
    retained.insert(&key, &data);
    if serde_json::to_vec(&retained).map_err(|error| HostError::Trap { reason: error.to_string() })?.len() > MAX_RETAINED_BYTES {
        return Err(HostError::LimitExceeded { limit: format!("listener panel data exceeds {MAX_RETAINED_BYTES} retained JSON bytes") });
    }
    std::sync::Arc::make_mut(&mut session.plugin_state.listener_data).insert(key, data);
    Ok(())
}

fn runtime_has_panels(package: &Package) -> bool {
    package.manifest.runtime.as_ref().and_then(|runtime| runtime.ui.as_ref()).is_some()
}

/// Publish only successful, bounded output from the component's own namespace.
fn publish_listener(session: &mut Session, scratch: &Session, plugin: &str, entry: &str, data: Value) -> craft_plugin::Result<()> {
    let mut candidate = session.scratch();
    if let Some(after) = scratch.plugin_state.panels.get(plugin)
        && let Some(current) = candidate.plugin_state.panels.get_mut(plugin)
        && current.approval == after.approval
    {
        current.data.clone_from(&after.data);
    }
    listener_panel_data(&mut candidate, plugin, entry, data)?;
    panels::check_retained_data(&candidate)?;
    session.plugin_state.listener_data = candidate.plugin_state.listener_data;
    if let Some(after) = candidate.plugin_state.panels.get(plugin)
        && let Some(current) = session.plugin_state.panels.get_mut(plugin)
    {
        current.data.clone_from(&after.data);
    }
    Ok(())
}

fn invoke_listener(session: &mut Session, package: &Package, id: &str, entry: &str, design: Option<DesignToken>, event: &Value) -> Result<()> {
    let mut scratch = session.scratch();
    scratch.plugin_state.listener_data = Default::default();
    scratch.plugin_state.listener_design = Some(design);
    let mut manifest = package.manifest.clone();
    let runtime = manifest.runtime.as_mut().ok_or_else(|| error("no executable runtime"))?;
    // These independent budgets never borrow time/fuel from the action that notified us.
    runtime.limits.fuel = runtime.limits.fuel.min(FIXED_ENTRY_FUEL);
    runtime.limits.memory_mib = runtime.limits.memory_mib.min(16);
    runtime.limits.deadline_ms = runtime.limits.deadline_ms.min(100);
    runtime.limits.stack_kib = Some(runtime.limits.stack_kib.unwrap_or(512).min(512));
    runtime.permissions.files.clear();
    // run_package restricts execution groups without changing the grants view.
    if let Some(entry) = runtime.entries.iter_mut().find(|declared| declared.name == entry) {
        // The host supplies the event envelope, independently of user entry inputs.
        entry.input_schema = json!({"type":"object"});
    }
    let invocation = Package {
        requested_limits: package.requested_limits.clone(),
        manifest,
        approval: package.approval.clone(),
        component: package.component.clone(),
    };
    let named = messages::named_fixed_budget(&package.manifest.name, invocation.requested_limits.clone());
    run_package(&mut scratch, invocation, entry, event, None, false)
        .map_err(named)
        .and_then(|reply| publish_listener(session, &scratch, id, entry, reply.result).map_err(EngineError::from))
}

/// Milliseconds since `timer_now_ms` was read, or 0 with no clock reading. Delays count from now,
/// not from the last frame, so a timer never comes before its delay is over.
fn since_clock_read(session: &Session) -> u64 {
    session.plugin_state.timer_clock.map_or(0, |read| u64::try_from(read.elapsed().as_millis()).unwrap_or(u64::MAX))
}

/// The plugin whose timers this call may change. A callback's own changes would be lost with its
/// scratch state, so a listener is refused rather than ignored.
fn timer_caller(session: &Session) -> craft_plugin::Result<String> {
    if session.plugin_state.listener_design.is_some() {
        return Err(HostError::PermissionDenied { permission: "scheduling timers from a listener".into() });
    }
    session.plugin_state.ui_caller.clone().ok_or_else(|| HostError::PermissionDenied { permission: "timer needs an open panel".into() })
}

/// Set the entry's timer, in place of the one it may already have.
pub(super) fn register_timer(session: &mut Session, ms: u64, entry: &str, repeating: bool) -> craft_plugin::Result<()> {
    if ms < 250 {
        return Err(HostError::InvalidInput { field: "timer.ms".into(), reason: "timers need at least 250 ms".into() });
    }
    let id = timer_caller(session)?;
    if !session.plugin_state.timer_open_plugins.as_ref().is_some_and(|open| open.contains(&id)) {
        return Err(HostError::PermissionDenied { permission: "timer needs an open panel".into() });
    }
    let package =
        session.plugin_state.panels.get(&id).ok_or_else(|| HostError::PermissionDenied { permission: "timer needs a panel plugin".into() })?;
    if session.plugin_state.timers.iter().filter(|timer| timer.plugin == id && timer.entry != entry).count() >= 8 {
        return Err(HostError::LimitExceeded { limit: "at most 8 timers per plugin".into() });
    }
    let late = since_clock_read(session);
    let due_ms = session
        .plugin_state
        .timer_now_ms
        .checked_add(late)
        .and_then(|now| now.checked_add(ms))
        .ok_or_else(|| HostError::InvalidInput { field: "timer.ms".into(), reason: "timer delay is too large".into() })?;
    let timer = PanelTimer {
        plugin: id,
        entry: entry.into(),
        approval: package.approval.clone(),
        due_ms,
        interval_ms: repeating.then_some(ms),
        running: false,
        lost: 0,
    };
    set_timer(&mut session.plugin_state.timers, timer);
    Ok(())
}

/// Stop the entry's timer. One whose callback is running doesn't come back when its result is lost.
pub(super) fn cancel_timer(session: &mut Session, entry: &str) -> craft_plugin::Result<()> {
    let id = timer_caller(session)?;
    session.plugin_state.timers.retain(|timer| timer.plugin != id || timer.entry != entry);
    Ok(())
}

impl PanelTimer {
    /// Whether its callback waits to be called at `now_ms`.
    pub fn is_due(&self, now_ms: u64) -> bool {
        !self.running && self.due_ms <= now_ms
    }
}

fn same_timer(a: &PanelTimer, b: &PanelTimer) -> bool {
    a.plugin == b.plugin && a.entry == b.entry
}

fn set_timer(timers: &mut Vec<PanelTimer>, timer: PanelTimer) {
    timers.retain(|old| !same_timer(old, &timer));
    timers.push(timer);
}

/// Apply to the `live` timers what a run changed between `source`, the list it started from, and
/// `computed`: the timers it set, replaced or cancelled. The rest stay as they are now.
pub(crate) fn merge_panel_timers(live: &mut Vec<PanelTimer>, source: &[PanelTimer], computed: &[PanelTimer]) {
    let has = |timers: &[PanelTimer], timer: &PanelTimer| timers.iter().any(|other| same_timer(other, timer));
    live.retain(|timer| !has(source, timer) || has(computed, timer));
    for timer in computed.iter().filter(|timer| !source.contains(timer)) {
        set_timer(live, timer.clone());
    }
}

/// How the run of the due callbacks ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerRun {
    /// Its result is in, or its failure is.
    Delivered,
    /// Its result was thrown away: the state it read had changed.
    Discarded,
    /// The worker stopped without an answer, or its answer can't be shown.
    Lost,
}

/// How often a one-time timer is tried when its answers are lost.
const LOST_RUNS: u8 = 3;

/// End the one-time timers whose callbacks ran, or make them due again. Callbacks can't edit
/// anything, so calling one twice is harmless, and a hint that is never shown isn't.
pub fn settle_panel_timers(session: &mut Session, run: TimerRun) {
    session.plugin_state.timers.retain_mut(|timer| {
        if !timer.running {
            return true;
        }
        timer.running = false;
        timer.lost = timer.lost.saturating_add(u8::from(run == TimerRun::Lost));
        run != TimerRun::Delivered && timer.lost < LOST_RUNS
    });
}

/// Closing the last panel or stopping/replacing a plugin revokes its timers immediately.
pub fn prune_panel_timers(session: &mut Session) {
    session.plugin_state.timers.retain(|timer| {
        !session.disabled_plugins.contains(&timer.plugin)
            && session.plugin_state.timer_open_plugins.as_ref().is_some_and(|open| open.contains(&timer.plugin))
            && session.plugin_state.panels.get(&timer.plugin).is_some_and(|package| package.approval == timer.approval)
            && session.plugin_state.grants.get(&timer.plugin).and_then(|grant| grant.package_hash.as_deref()) == Some(timer.approval.as_str())
    });
}

/// Deliver each due timer once, skipping missed intervals rather than building a queue.
pub fn timer_notifications(session: &mut Session, now_ms: u64) {
    session.plugin_state.refresh_stored();
    prune_panel_timers(session);
    session.plugin_state.timer_now_ms = now_ms;
    let due = advance_panel_timers(session, now_ms);
    for timer in due {
        let result = (|| {
            let folder = import::package_folders(session)
                .into_iter()
                .find(|(id, _)| id == &timer.plugin)
                .map(|(_, folder)| folder)
                .ok_or_else(|| error("timer plugin is no longer installed"))?;
            let package = with_installed(session, &folder, || read_package(&folder))?;
            if package.approval != timer.approval {
                return Err(error("timer plugin needs re-approval"));
            }
            let entry = package.manifest.runtime.as_ref().and_then(|rt| rt.entries.iter().find(|e| e.name == timer.entry));
            if !entry.is_some_and(|e| e.effect == Effect::Read) {
                return Err(error("timer needs a declared read entry"));
            }
            let design = Some(session.design_token());
            invoke_listener(session, &package, &timer.plugin, &timer.entry, design.clone(), &json!({"design":design}))
        })();
        match result {
            Ok(()) => {
                if let Some(failures) = session.plugin_state.listener_entry_failures.get_mut(&timer.plugin) {
                    failures.remove(&timer.entry);
                    if failures.is_empty() {
                        session.plugin_state.listener_failures.remove(&timer.plugin);
                    }
                }
            }
            Err(error) => {
                session
                    .plugin_state
                    .listener_entry_failures
                    .entry(timer.plugin.clone())
                    .or_default()
                    .insert(timer.entry, error.to_string().chars().take(4096).collect());
                retain_failure(session, timer.plugin, error);
            }
        }
    }
    settle_panel_timers(session, TimerRun::Delivered);
}

/// The timers due now. A repeating one starts its next interval as it is dispatched, so missed
/// intervals are skipped; a one-time one is marked as running until [`settle_panel_timers`].
pub fn advance_panel_timers(session: &mut Session, now_ms: u64) -> Vec<PanelTimer> {
    let started = now_ms.saturating_add(since_clock_read(session));
    let mut due = Vec::new();
    for timer in session.plugin_state.timers.iter_mut().filter(|timer| timer.is_due(now_ms)) {
        due.push(timer.clone());
        match timer.interval_ms {
            Some(ms) => timer.due_ms = started.saturating_add(ms),
            None => timer.running = true,
        }
    }
    due
}

/// Initialise a newly opened panel. Failure is diagnostic data, never an opening failure.
pub fn panel_shown(session: &mut Session, plugin: &str, panel: &str) {
    let result = (|| -> Result<()> {
        session.plugin_state.refresh_stored();
        if session.disabled_plugins.contains(plugin) {
            return Err(error("plugin is disabled"));
        }
        let folder = import::package_folders(session)
            .into_iter()
            .find(|(id, _)| id == plugin)
            .map(|(_, folder)| folder)
            .ok_or_else(|| error("unknown installed plugin"))?;
        let mut package = with_installed(session, &folder, || read_package(&folder))?;
        // As for the listeners: what runs by itself needs approval of this exact package.
        if session.plugin_state.grants.get(plugin).and_then(|grants| grants.package_hash.as_deref()) != Some(package.approval.as_str()) {
            return Ok(());
        }
        let Some(runtime) = package.manifest.runtime.as_mut() else { return Ok(()) };
        let Some(entry) = runtime.ui.as_ref().and_then(|ui| ui.panel(panel)).and_then(|panel| panel.on_show.clone()) else {
            return Ok(());
        };
        runtime.limits.fuel = runtime.limits.fuel.min(FIXED_ENTRY_FUEL);
        runtime.limits.memory_mib = runtime.limits.memory_mib.min(16);
        runtime.limits.deadline_ms = runtime.limits.deadline_ms.min(100);
        runtime.limits.stack_kib = Some(runtime.limits.stack_kib.unwrap_or(512).min(512));
        runtime.permissions.files.clear();
        // run_package restricts execution groups without changing the grants view.
        if let Some(entry) = runtime.entries.iter_mut().find(|item| item.name == entry) {
            entry.input_schema = json!({"type":"object"});
            entry.dialog_hook = false;
        }
        let mut scratch = session.scratch();
        scratch.plugin_state.listener_design = Some(Some(session.design_token()));
        scratch.plugin_state.on_show_panel = Some(panel.to_owned());
        let name = package.manifest.name.clone();
        let named = messages::named_fixed_budget(&name, package.requested_limits.clone());
        let reply = run_package(&mut scratch, package, &entry, &json!({"panel":panel}), None, false).map_err(named)?;
        publish_listener(session, &scratch, plugin, &entry, reply.result)?;
        Ok(())
    })();
    let key = format!("on_show:{panel}");
    let failures = session.plugin_state.listener_entry_failures.entry(plugin.into()).or_default();
    if let Err(error) = result {
        failures.insert(key, error.to_string().chars().take(4096).collect());
    } else {
        failures.remove(&key);
    }
    if failures.is_empty() {
        session.plugin_state.listener_entry_failures.remove(plugin);
        session.plugin_state.listener_failures.remove(plugin);
    } else {
        let diagnostic = failures.iter().map(|(entry, error)| format!("{entry}: {error}")).collect::<Vec<_>>().join("\n");
        retain_failure(session, plugin.into(), diagnostic);
    }
}
