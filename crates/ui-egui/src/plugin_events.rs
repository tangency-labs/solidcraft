//! Design and linked-file invalidations delivered beside the window on the command worker.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, mpsc};

use solidcraft_engine::plugin::{AppState, DesignToken, LinkChange};

use crate::SolveApp;

const INTERVAL: f64 = 0.1;

struct Job {
    uid: u64,
    notification: Notification,
    link_snapshot: Arc<BTreeMap<u64, LinkChange>>,
    panels: BTreeMap<String, solidcraft_engine::plugin::PanelPackage>,
    done: mpsc::Receiver<AppState>,
    /// The listeners' Cancel. A listener has no time limit: a newer design change supersedes the
    /// run (its result would be stale), and so does taking from a plugin what it started with
    /// ([`withdrawn`]), so the run is cancelled, which stops its plugin code.
    progress: Arc<solidcraft_engine::doc::progress::Progress>,
    /// The plugins that were open, switched off and approved when the run started.
    open: BTreeSet<String>,
    disabled: BTreeSet<String>,
    grants: BTreeMap<String, solidcraft_engine::plugin::Grants>,
    withdrawn: bool,
}

/// Whether a plugin that `job` started with has been closed or switched off since, or its approval
/// taken back or changed.
fn withdrawn(app: &SolveApp, job: &Job) -> bool {
    !app.preferences.disabled_plugins.is_subset(&job.disabled)
        || job.grants.iter().any(|(id, grants)| app.preferences.plugin_grants.get(id) != Some(grants))
        || !job.open.is_subset(&open_plugins(app))
}

#[derive(Clone)]
struct Notification {
    token: Option<DesignToken>,
    design_changed: bool,
    links: BTreeMap<u64, LinkChange>,
}

#[derive(Default)]
pub(crate) struct State {
    observed_uid: Option<u64>,
    observed: Option<DesignToken>,
    observed_sketch: Option<u64>,
    observed_links: Arc<BTreeMap<u64, LinkChange>>,
    pending: Option<(Notification, f64)>,
    job: Option<Job>,
}

impl State {
    /// Keep the newest token without postponing a burst indefinitely.
    pub(crate) fn observe(&mut self, token: Option<DesignToken>, now: f64) {
        if self.observed == token {
            return;
        }
        self.invalidate(token, now);
    }

    /// Opening a sketch, or finishing one right after drawing in it, can leave the token as it was,
    /// yet a listener reads another answer from the design.
    fn observe_sketch(&mut self, sketch: Option<u64>, now: f64) {
        if self.observed_sketch == sketch {
            return;
        }
        self.observed_sketch = sketch;
        self.invalidate(self.observed.clone(), now);
    }

    fn invalidate(&mut self, token: Option<DesignToken>, now: f64) {
        self.observed = token.clone();
        let (pending, _) = self
            .pending
            .get_or_insert_with(|| (Notification { token: token.clone(), design_changed: false, links: BTreeMap::new() }, now + INTERVAL));
        pending.token = token;
        pending.design_changed = true;
    }

    fn observe_links(&mut self, links: Arc<BTreeMap<u64, LinkChange>>, now: f64) {
        if self.observed_links == links {
            return;
        }
        // Disk observations do not change the modelling token. Keep their invalidation
        // separate so existing design.changed listeners are not invoked by a link check.
        for (component, link) in links.iter() {
            if self.observed_links.get(component) != Some(link) {
                let (pending, _) = self.pending.get_or_insert_with(|| {
                    (Notification { token: self.observed.clone(), design_changed: false, links: BTreeMap::new() }, now + INTERVAL)
                });
                pending.links.insert(*component, link.clone());
            }
        }
        if let Some((pending, _)) = &mut self.pending {
            pending.links.retain(|component, _| links.contains_key(component));
        }
        self.observed_links = links;
    }

    fn retry(&mut self, mut notification: Notification, now: f64) {
        notification.links.retain(|component, link| self.observed_links.get(component) == Some(link));
        if let Some((pending, _)) = &mut self.pending {
            pending.design_changed |= notification.design_changed;
            for (component, link) in notification.links {
                pending.links.entry(component).or_insert(link);
            }
        } else if notification.design_changed || !notification.links.is_empty() {
            self.pending = Some((notification, now + INTERVAL));
        }
    }

    fn take_notification(&mut self, now: f64) -> Option<Notification> {
        if self.pending.as_ref().is_some_and(|(_, due)| now >= *due) { self.pending.take().map(|(notification, _)| notification) } else { None }
    }

    #[cfg(test)]
    pub(crate) fn take_due(&mut self, now: f64) -> Option<Option<DesignToken>> {
        self.take_notification(now).map(|notification| notification.token)
    }
}

pub(crate) fn observe(app: &mut SolveApp) {
    let token = app.session.design_token();
    if app.plugins.events.observed_uid != Some(app.session.uid) {
        app.session.plugin_state.listener_data = Default::default();
        app.plugins.events.observed_uid = Some(app.session.uid);
        app.plugins.events.pending = None;
        app.plugins.events.observed_links = Default::default();
        app.plugins.events.observed_sketch = app.session.active_sketch;
        app.plugins.events.invalidate(Some(token), app.now);
    } else {
        app.plugins.events.observe(Some(token), app.now);
        app.plugins.events.observe_sketch(app.session.active_sketch, app.now);
    }
    app.plugins.events.observe_links(app.session.plugin_state.link_changes.clone(), app.now);
}

pub(crate) fn command_completed(app: &mut SolveApp, id: &str, succeeded: bool) {
    observe(app);
    // Undo and redo also restore display-only history. Those successful host actions
    // invalidate listeners even when they restore the same modelling token.
    if succeeded && solidcraft_engine::find_command(id).is_some_and(|spec| matches!(spec.id, "edit.undo" | "edit.redo")) {
        app.plugins.events.invalidate(Some(app.session.design_token()), app.now);
    }
}

/// An integration point for the plugin panel host. Listener output is transient host data.
fn panel_data(app: &mut SolveApp, data: Arc<BTreeMap<String, serde_json::Value>>) {
    app.session.plugin_state.listener_data = data;
}

/// A closed dock must not keep a plugin listener running in the background.
fn open_plugins(app: &SolveApp) -> std::collections::BTreeSet<String> {
    let mut open = std::collections::BTreeSet::new();
    if let Some(plugin) = crate::plugin_workspaces::active_plugin(app) {
        open.insert(plugin.to_owned());
    }
    if let Some(integration) = &app.panel_runtime {
        for panel in app.session.plugin_panels() {
            if crate::plugin_workspaces::panel_access(app, &panel.plugin, &panel.panel.id) != crate::plugin_workspaces::PanelAccess::Hidden
                && crate::panel_runtime::plugin_instance(&panel.plugin, &panel.panel)
                    .ok()
                    .is_some_and(|id| integration.runtime().layout().layout().instance(&id).is_ok_and(|instance| instance.requested_open))
            {
                open.insert(panel.plugin);
            }
        }
    }
    open
}

fn completed(app: &mut SolveApp, job: Job, mut state: AppState) {
    if job.uid != app.session.uid {
        return;
    }
    let token = Some(app.session.design_token());
    // A cancelled run says nothing about the listeners that may still run: they are asked again.
    if job.withdrawn || job.notification.token != token {
        // A modelling edit also supersedes a links-only result. Carry its links to the
        // latest token without replacing the edit's pending design invalidation.
        observe(app);
        let mut notification = job.notification;
        notification.token = token;
        app.plugins.events.retry(notification, app.now);
        return;
    }
    // A disk check can supersede the worker without changing the modelling token. Preserve
    // any whole-design invalidation too, so rejecting this output cannot lose its delivery.
    if job.link_snapshot != app.session.plugin_state.link_changes {
        app.plugins.events.retry(job.notification, app.now);
        return;
    }
    // A panel action can change transient data without changing the design token.
    // Re-run against that state rather than overwrite it or exceed the worker's
    // retained-data budget by combining independently checked snapshots.
    if job.panels != app.session.plugin_state.panels {
        app.plugins.events.retry(job.notification, app.now);
        return;
    }
    let open = open_plugins(app);
    let Some(candidate) = panel_candidate(app, &state, &open) else {
        app.plugins.events.retry(job.notification, app.now);
        return;
    };
    app.session.plugin_state.panels = candidate.plugin_state.panels;
    let ids: std::collections::BTreeSet<_> =
        app.session.plugin_state.listener_failures.keys().chain(state.listener_failures.keys()).cloned().collect();
    for id in ids {
        // Revoking a grant while a listener runs keeps it revoked. Each successful entry
        // clears its own previous failure, without adopting unrelated scratch state.
        if app.preferences.plugin_grants.get(&id) == state.grants.get(&id) && !app.preferences.disabled_plugins.contains(&id) {
            if let Some(failures) = state.listener_entry_failures.remove(&id) {
                app.session.plugin_state.listener_entry_failures.insert(id.clone(), failures);
            } else {
                app.session.plugin_state.listener_entry_failures.remove(&id);
            }
            if let Some(error) = state.listener_failures.remove(&id) {
                app.session.plugin_state.listener_failures.insert(id, error);
            } else {
                app.session.plugin_state.listener_failures.remove(&id);
            }
        }
    }
    panel_data(app, candidate.plugin_state.listener_data);
}

/// Validate the exact combination that will be published, including closed panels' live data.
pub(crate) fn panel_candidate(app: &SolveApp, state: &AppState, open: &std::collections::BTreeSet<String>) -> Option<solidcraft_engine::Session> {
    let mut candidate = app.session.scratch();
    for (id, package) in &state.panels {
        if open.contains(id)
            && !app.preferences.disabled_plugins.contains(id)
            && app.preferences.plugin_grants.get(id) == state.grants.get(id)
            && app.preferences.plugin_grants.get(id).and_then(|grant| grant.package_hash.as_deref()) == Some(package.approval.as_str())
            && let Some(live) = candidate.plugin_state.panels.get_mut(id).filter(|live| live.approval == package.approval)
        {
            // Adopt data only: a listener cannot change placement or declarations.
            live.data.clone_from(&package.data);
        }
    }
    candidate.plugin_state.listener_data = state.listener_data.clone();
    Arc::make_mut(&mut candidate.plugin_state.listener_data).retain(|key, _| {
        key.split_once('.').is_some_and(|(id, _)| {
            app.preferences.plugin_grants.get(id).is_some_and(|grant| grant.package_hash.is_some())
                && app.preferences.plugin_grants.get(id) == state.grants.get(id)
                && !app.preferences.disabled_plugins.contains(id)
        })
    });
    Some(candidate)
}

/// The running listeners' Cancel, which outlives the run.
#[cfg(test)]
pub(crate) fn progress(app: &SolveApp) -> Option<Arc<solidcraft_engine::doc::progress::Progress>> {
    app.plugins.events.job.as_ref().map(|job| job.progress.clone())
}

#[cfg(test)]
pub(crate) fn drain(app: &mut SolveApp) -> Result<(), String> {
    if let Some(job) = app.plugins.events.job.take() {
        let state = job.done.recv().map_err(|error| error.to_string())?;
        completed(app, job, state);
    }
    Ok(())
}

/// No change of the design is on its way to the listeners.
#[cfg(test)]
pub(crate) fn idle(app: &SolveApp) -> bool {
    app.plugins.events.pending.is_none() && app.plugins.events.job.is_none()
}

pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    tick_on(app, ctx, !cfg!(target_arch = "wasm32"));
}

/// [`tick`], on a platform with worker `threads` or (the web) without.
pub(crate) fn tick_on(app: &mut SolveApp, ctx: &egui::Context, threads: bool) {
    tick_with_spawner(app, ctx, |mut scratch, notification, progress| {
        let run = move || {
            let links: Vec<_> = notification.links.into_values().collect();
            solidcraft_engine::plugin::design_notifications(&mut scratch, notification.token, notification.design_changed, &links);
            scratch.plugin_state
        };
        // Without worker threads (the web) the listeners run here, on the window's frame. A
        // spawn there always fails, and retrying it kept the window repainting at rest (15 frames
        // a second) without ever delivering the change.
        if !threads {
            return Some(answered(run()));
        }
        crate::control_job::spawn(None, progress, run)
    });
}

/// A worker's answer that is already in.
fn answered(state: AppState) -> mpsc::Receiver<AppState> {
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(state);
    rx
}

#[cfg(test)]
pub(crate) fn tick_with_spawner_for_test(
    app: &mut SolveApp,
    ctx: &egui::Context,
    spawn: impl FnOnce(solidcraft_engine::Session, Option<DesignToken>) -> Option<mpsc::Receiver<AppState>>,
) {
    tick_with_spawner(app, ctx, |scratch, notification, _| spawn(scratch, notification.token));
}

fn tick_with_spawner(
    app: &mut SolveApp,
    ctx: &egui::Context,
    spawn: impl FnOnce(solidcraft_engine::Session, Notification, Arc<solidcraft_engine::doc::progress::Progress>) -> Option<mpsc::Receiver<AppState>>,
) {
    // A newer change waiting, or another design, supersedes the listeners still running. So does
    // closing a plugin, switching it off or taking its approval back.
    let withdrawn = app.plugins.events.job.as_ref().is_some_and(|job| withdrawn(app, job));
    if let Some(job) = &mut app.plugins.events.job
        && (withdrawn || app.plugins.events.pending.is_some() || job.uid != app.session.uid)
    {
        job.withdrawn |= withdrawn;
        job.progress.cancel();
    }
    // Preferences can change during this frame, and another tab may hold an older policy.
    // Only synchronize when needed: the frame's normal policy refresh already ran in logic.
    if app.session.disabled_plugins != app.preferences.disabled_plugins || app.session.plugin_state.grants != app.preferences.plugin_grants {
        crate::plugins::sync_policy(app);
    }
    if let Some(job) = app.plugins.events.job.take() {
        match job.done.try_recv() {
            Ok(state) => {
                completed(app, job, state);
                // This frame's panels are drawn already, so the answer needs one more frame: at
                // rest the next would come only with the next input.
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => app.plugins.events.job = Some(job),
            Err(mpsc::TryRecvError::Disconnected) => {
                log::error!("design-changed command worker disconnected");
                if job.uid == app.session.uid {
                    app.plugins.events.retry(job.notification, app.now);
                }
            }
        }
    }
    // The live design remains owned by the window. Evaluation and file loads still under way
    // are not committed changes; their latest invalidation waits for the finished action.
    if app.applying.is_none() && app.deferred.is_none() && app.control_job.is_none() && !app.file_load.busy() {
        observe(app);
        if app.plugins.events.job.is_none()
            && let Some(notification) = app.plugins.events.take_notification(app.now)
        {
            // The worker replaces outputs only for invoked listeners and prunes caches of
            // packages without current approval. Other event subscriptions keep their data.
            let mut scratch = app.session.scratch();
            let open = open_plugins(app);
            scratch.plugin_state.listener_open_plugins = Some(open.clone());
            let retry = notification.clone();
            let progress = Arc::new(solidcraft_engine::doc::progress::Progress::default());
            if let Some(done) = spawn(scratch, notification, progress.clone()) {
                app.plugins.events.job = Some(Job {
                    uid: app.session.uid,
                    notification: retry,
                    link_snapshot: app.session.plugin_state.link_changes.clone(),
                    panels: app.session.plugin_state.panels.clone(),
                    done,
                    progress,
                    open,
                    disabled: app.preferences.disabled_plugins.clone(),
                    grants: app.preferences.plugin_grants.clone(),
                    withdrawn: false,
                });
            } else {
                app.plugins.events.retry(retry, app.now);
            }
        }
    }
    if app.plugins.events.pending.is_some() || app.plugins.events.job.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}
