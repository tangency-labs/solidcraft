//! Design and linked-file invalidations delivered beside the window on the command worker.

use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};

use solidcraft_engine::plugin::{AppState, DesignToken, LinkChange, TimerRun};

use crate::SolveApp;

const INTERVAL: f64 = 0.1;

struct Job {
    camera: solidcraft_viewport::Camera,
    uid: u64,
    notification: Notification,
    link_snapshot: Arc<BTreeMap<u64, LinkChange>>,
    panels: BTreeMap<String, solidcraft_engine::plugin::PanelPackage>,
    timers: Vec<solidcraft_engine::plugin::PanelTimer>,
    done: mpsc::Receiver<AppState>,
}

#[derive(Clone)]
struct Notification {
    token: Option<DesignToken>,
    design_changed: bool,
    view_changed: bool,
    links: BTreeMap<u64, LinkChange>,
    panels: std::collections::BTreeSet<(String, String)>,
}

impl Notification {
    /// Neither the design, a link nor an opened panel waits, so no deadline of theirs runs yet.
    fn only_view(&self) -> bool {
        !self.design_changed && self.links.is_empty() && self.panels.is_empty()
    }
}

#[derive(Default)]
pub(crate) struct State {
    opened: std::collections::BTreeSet<(String, String)>,
    observed_uid: Option<u64>,
    observed_view: Option<serde_json::Value>,
    observed: Option<DesignToken>,
    observed_sketch: Option<u64>,
    observed_links: Arc<BTreeMap<u64, LinkChange>>,
    pending: Option<(Notification, f64)>,
    view_due: Option<f64>,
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
        let (pending, due) = self.pending.get_or_insert_with(|| {
            (
                Notification { token: token.clone(), design_changed: false, view_changed: false, links: BTreeMap::new(), panels: Default::default() },
                now + INTERVAL,
            )
        });
        if pending.only_view() {
            *due = now + INTERVAL;
        }
        pending.token = token;
        pending.design_changed = true;
    }

    fn observe_view(&mut self, view: serde_json::Value, now: f64) {
        if self.observed_view.as_ref() == Some(&view) {
            return;
        }
        self.observed_view = Some(view);
        let (pending, _) = self.pending.get_or_insert_with(|| {
            (
                Notification {
                    token: self.observed.clone(),
                    design_changed: false,
                    view_changed: false,
                    links: BTreeMap::new(),
                    panels: Default::default(),
                },
                now + INTERVAL,
            )
        });
        pending.view_changed = true;
        self.view_due = Some(now + INTERVAL);
    }

    fn observe_links(&mut self, links: Arc<BTreeMap<u64, LinkChange>>, now: f64) {
        if self.observed_links == links {
            return;
        }
        // Disk observations do not change the modelling token. Keep their invalidation
        // separate so existing design.changed listeners are not invoked by a link check.
        for (component, link) in links.iter() {
            if self.observed_links.get(component) != Some(link) {
                let (pending, due) = self.pending.get_or_insert_with(|| {
                    (
                        Notification {
                            token: self.observed.clone(),
                            design_changed: false,
                            view_changed: false,
                            links: BTreeMap::new(),
                            panels: Default::default(),
                        },
                        now + INTERVAL,
                    )
                });
                if pending.only_view() {
                    *due = now + INTERVAL;
                }
                pending.links.insert(*component, link.clone());
            }
        }
        if let Some((pending, _)) = &mut self.pending {
            pending.links.retain(|component, _| links.contains_key(component));
        }
        self.observed_links = links;
    }

    fn observe_panels(&mut self, opened: std::collections::BTreeSet<(String, String)>, now: f64) {
        let newly_opened: Vec<_> = opened.difference(&self.opened).cloned().collect();
        if !newly_opened.is_empty() {
            let token = self.observed.clone();
            let (pending, due) = self.pending.get_or_insert_with(|| {
                (
                    Notification { token, design_changed: false, view_changed: false, links: BTreeMap::new(), panels: Default::default() },
                    now + INTERVAL,
                )
            });
            if pending.only_view() {
                *due = now + INTERVAL;
            }
            pending.panels.extend(newly_opened);
        }
        if let Some((pending, _)) = &mut self.pending {
            pending.panels.retain(|panel| opened.contains(panel));
        }
        self.opened = opened;
    }

    fn retry(&mut self, mut notification: Notification, now: f64) {
        notification.links.retain(|component, link| self.observed_links.get(component) == Some(link));
        if notification.view_changed && self.view_due.is_none() {
            self.view_due = Some(now + INTERVAL);
        }
        if let Some((pending, due)) = &mut self.pending {
            if pending.only_view() {
                *due = now + INTERVAL;
            }
            pending.panels.extend(notification.panels.clone());
            pending.design_changed |= notification.design_changed;
            pending.view_changed |= notification.view_changed;
            for (component, link) in notification.links {
                pending.links.entry(component).or_insert(link);
            }
        } else if notification.view_changed || !notification.only_view() {
            self.pending = Some((notification, now + INTERVAL));
        }
    }

    fn take_notification(&mut self, now: f64) -> Option<Notification> {
        let (pending, due) = self.pending.as_mut()?;
        // Publish design, link and opening results independently of camera settlement. Keeping
        // view delivery in a separate job also keeps its stale-camera check local.
        let notification = if now >= *due && !(pending.view_changed && pending.only_view()) {
            Notification {
                token: pending.token.clone(),
                design_changed: std::mem::take(&mut pending.design_changed),
                view_changed: false,
                links: std::mem::take(&mut pending.links),
                panels: std::mem::take(&mut pending.panels),
            }
        } else if pending.view_changed && self.view_due.is_some_and(|due| now >= due) {
            pending.view_changed = false;
            self.view_due = None;
            Notification {
                token: pending.token.clone(),
                design_changed: false,
                view_changed: true,
                links: BTreeMap::new(),
                panels: Default::default(),
            }
        } else {
            return None;
        };
        if !pending.view_changed && pending.only_view() {
            self.pending = None;
        }
        Some(notification)
    }

    /// Test helper for design, linked-file and opening delivery; drain view-only notifications separately.
    #[cfg(test)]
    pub(crate) fn take_due(&mut self, now: f64) -> Option<Option<DesignToken>> {
        while let Some(notification) = self.take_notification(now) {
            if !notification.only_view() {
                return Some(notification.token);
            }
        }
        None
    }
}

/// Hands the session the camera as the window draws it now, for `view.camera` and for a plugin that
/// reads it on a copy of the session: a command can have moved the view since the last frame.
pub(crate) fn note_camera(app: &mut SolveApp) -> solidcraft_viewport::Camera {
    let camera = crate::control::drawn(app);
    app.session.plugin_state.view_camera = Some(camera);
    camera
}

pub(crate) fn observe(app: &mut SolveApp) {
    let token = app.session.design_token();
    if app.plugins.events.observed_uid != Some(app.session.uid) {
        app.session.plugin_state.listener_data = Default::default();
        app.plugins.events.observed_uid = Some(app.session.uid);
        app.plugins.events.pending = None;
        app.plugins.events.view_due = None;
        // Another design's panels have not heard of this view, even when it looks the same way.
        app.plugins.events.observed_view = None;
        app.plugins.events.opened.clear();
        app.plugins.events.observed_links = Default::default();
        app.plugins.events.observed_sketch = app.session.active_sketch;
        app.plugins.events.invalidate(Some(token), app.now);
    } else {
        app.plugins.events.observe(Some(token), app.now);
        app.plugins.events.observe_sketch(app.session.active_sketch, app.now);
    }
    let camera = note_camera(app);
    if let Ok(view) = serde_json::to_value(camera) {
        app.plugins.events.observe_view(view, app.now);
    }
    let opened: std::collections::BTreeSet<_> = app
        .session
        .plugin_panels()
        .into_iter()
        .filter(|panel| {
            panel.panel.on_show.is_some()
                && crate::plugin_workspaces::panel_access(app, &panel.plugin, &panel.panel.id) != crate::plugin_workspaces::PanelAccess::Hidden
                && app.panel_runtime.as_ref().is_some_and(|integration| {
                    crate::panel_runtime::plugin_instance(&panel.plugin, &panel.panel)
                        .ok()
                        .is_some_and(|id| integration.runtime().layout().layout().instance(&id).is_ok_and(|instance| instance.requested_open))
                })
        })
        .map(|panel| (panel.plugin, panel.panel.id))
        .collect();
    app.plugins.events.observe_panels(opened, app.now);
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
    let mut open = open_panels(app);
    if let Some(plugin) = crate::plugin_workspaces::active_plugin(app) {
        open.insert(plugin.to_owned());
    }
    open
}

fn open_panels(app: &SolveApp) -> std::collections::BTreeSet<String> {
    let mut open = std::collections::BTreeSet::new();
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
    if job.notification.view_changed && job.camera != crate::control::drawn(app) {
        observe(app);
        app.plugins.events.retry(job.notification, app.now);
        return;
    }
    // An answer that is out of date is dropped whole, so each retry below keeps the openings
    // too: an opening entry only reads, and running it again fills the panel it was asked for.
    let token = Some(app.session.design_token());
    if job.notification.token != token {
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
    if job.panels != app.session.plugin_state.panels || job.timers != app.session.plugin_state.timers {
        app.plugins.events.retry(job.notification, app.now);
        return;
    }
    let open = open_plugins(app);
    let Some(candidate) = panel_candidate(app, &state, &open) else {
        // Too much retained data can stay so: a few tries, not one after another without end.
        solidcraft_engine::plugin::settle_panel_timers(&mut app.session, TimerRun::Lost);
        app.plugins.events.retry(job.notification, app.now);
        return;
    };
    app.session.plugin_state.panels = candidate.plugin_state.panels;
    solidcraft_engine::plugin::settle_panel_timers(&mut app.session, TimerRun::Delivered);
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
    solidcraft_engine::plugin::check_retained_data(&candidate).ok()?;
    Some(candidate)
}

#[cfg(test)]
pub(crate) fn drain(app: &mut SolveApp) -> Result<(), String> {
    if let Some(job) = app.plugins.events.job.take() {
        let state = job.done.recv().map_err(|error| error.to_string())?;
        completed(app, job, state);
    }
    Ok(())
}

/// Give the session this frame's time, and when it was read, for the timers plugins ask for.
pub(crate) fn read_clock(app: &mut SolveApp) {
    app.session.plugin_state.timer_now_ms = (app.now * 1000.0).max(0.0) as u64;
    app.session.plugin_state.timer_clock = Some(web_time::Instant::now());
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
    tick_with_spawner(app, ctx, |mut scratch, notification| {
        let run = move || {
            let links: Vec<_> = notification.links.into_values().collect();
            if notification.design_changed || notification.view_changed || !links.is_empty() {
                solidcraft_engine::plugin::view_notifications(
                    &mut scratch,
                    notification.token,
                    notification.design_changed,
                    &links,
                    notification.view_changed,
                );
            }
            for (plugin, panel) in &notification.panels {
                solidcraft_engine::plugin::panel_shown(&mut scratch, plugin, panel);
            }
            let now_ms = scratch.plugin_state.timer_now_ms;
            solidcraft_engine::plugin::timer_notifications(&mut scratch, now_ms);
            scratch.plugin_state
        };
        // Without worker threads (the web) the listeners run here, on the window's frame. A
        // spawn there always fails, and retrying it kept the window repainting at rest (15 frames
        // a second) without ever delivering the change.
        if !threads {
            return Some(answered(run()));
        }
        let progress = Arc::new(solidcraft_engine::doc::progress::Progress::default());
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
    tick_with_spawner(app, ctx, |scratch, notification| spawn(scratch, notification.token));
}

fn tick_with_spawner(
    app: &mut SolveApp,
    ctx: &egui::Context,
    spawn: impl FnOnce(solidcraft_engine::Session, Notification) -> Option<mpsc::Receiver<AppState>>,
) {
    // Preferences can change during this frame, and another tab may hold an older policy.
    // Only synchronize when needed: the frame's normal policy refresh already ran in logic.
    if app.session.disabled_plugins != app.preferences.disabled_plugins
        || app.session.plugin_state.grants != app.preferences.plugin_grants
        || app.session.plugin_limits != crate::plugins::host_limits(&app.preferences)
    {
        crate::plugins::sync_policy(app);
    }
    app.session.plugin_state.timer_now_ms = (app.now * 1000.0).max(0.0) as u64;
    app.session.plugin_state.listener_open_plugins = Some(open_plugins(app));
    app.session.plugin_state.timer_open_plugins = Some(open_panels(app));
    solidcraft_engine::plugin::prune_panel_timers(&mut app.session);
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
                    solidcraft_engine::plugin::settle_panel_timers(&mut app.session, TimerRun::Lost);
                    app.plugins.events.retry(job.notification, app.now);
                }
            }
        }
    }
    // A callback runs only in this session's job. Without one its result was thrown away, here or
    // when the tab was left, and it is due again.
    if app.plugins.events.job.as_ref().is_none_or(|job| job.uid != app.session.uid) {
        solidcraft_engine::plugin::settle_panel_timers(&mut app.session, TimerRun::Discarded);
    }
    // The live design remains owned by the window. Evaluation and file loads still under way
    // are not committed changes; their latest invalidation waits for the finished action.
    if app.applying.is_none() && app.deferred.is_none() && app.control_job.is_none() && !app.file_load.busy() {
        observe(app);
        if app.plugins.events.job.is_none()
            && let Some(notification) = app.plugins.events.take_notification(app.now).or_else(|| {
                app.session.plugin_state.timers.iter().any(|timer| timer.is_due(app.session.plugin_state.timer_now_ms)).then(|| Notification {
                    token: Some(app.session.design_token()),
                    design_changed: false,
                    view_changed: false,
                    links: BTreeMap::new(),
                    panels: Default::default(),
                })
            })
            // Only open panels hear of the view: with none open there is nobody to copy the session for.
            && (!notification.view_changed || !open_plugins(app).is_empty())
        {
            // The worker replaces outputs only for invoked listeners and prunes caches of
            // packages without current approval. Other event subscriptions keep their data.
            let mut scratch = app.session.scratch();
            scratch.plugin_state.listener_open_plugins = Some(open_plugins(app));
            let camera = crate::control::drawn(app);
            scratch.camera = Some(camera);
            let retry = notification.clone();
            if let Some(done) = spawn(scratch, notification) {
                // A one-time timer stays listed as running until its result is in: a stale result
                // or a lost worker makes it due again, unless it was stopped meanwhile.
                let now_ms = app.session.plugin_state.timer_now_ms;
                let _ = solidcraft_engine::plugin::advance_panel_timers(&mut app.session, now_ms);
                app.plugins.events.job = Some(Job {
                    camera,
                    uid: app.session.uid,
                    notification: retry,
                    link_snapshot: app.session.plugin_state.link_changes.clone(),
                    panels: app.session.plugin_state.panels.clone(),
                    timers: app.session.plugin_state.timers.clone(),
                    done,
                });
            } else {
                app.plugins.events.retry(retry, app.now);
            }
        }
    }
    let working = app.plugins.events.pending.is_some() || app.plugins.events.job.is_some();
    if let Some(wait) = next_tick(working, &app.session.plugin_state) {
        ctx.request_repaint_after(wait);
    }
}

/// When the window next has to look: soon while a change or a callback is under way, otherwise
/// when the earliest timer is due. Until then a waiting timer costs no frame.
pub(crate) fn next_tick(working: bool, state: &AppState) -> Option<std::time::Duration> {
    const SOON: std::time::Duration = std::time::Duration::from_millis(50);
    if working {
        return Some(SOON);
    }
    // One already due waits for work in the way of it, which is looked at as often.
    let due = state.timers.iter().map(|timer| timer.due_ms).min()?;
    Some(std::time::Duration::from_millis(due.saturating_sub(state.timer_now_ms)).max(SOON))
}

#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn camera_changes_do_not_postpone_design_notifications() {
        let mut state = State::default();
        state.invalidate(None, 0.0);
        state.observe_view(serde_json::json!({"yaw": 1}), 0.0);
        state.observe_view(serde_json::json!({"yaw": 2}), 0.05);
        state.observe_view(serde_json::json!({"yaw": 3}), 0.1);
        let design = state.take_notification(0.1).unwrap();
        assert!(design.design_changed);
        assert!(!design.view_changed);
        state.observe_view(serde_json::json!({"yaw": 4}), 0.15);
        assert!(state.take_notification(0.2).is_none());
        let view = state.take_notification(0.26).unwrap();
        assert!(view.view_changed);
        assert!(!view.design_changed);
    }

    #[test]
    fn settled_view_is_delivered_separately_from_design() {
        let mut state = State::default();
        state.invalidate(None, 0.0);
        state.observe_view(serde_json::json!({"yaw": 1}), 0.0);
        assert!(!state.take_notification(0.11).unwrap().view_changed);
        let view = state.take_notification(0.11).unwrap();
        assert!(view.view_changed);
        assert!(!view.design_changed);
        assert!(state.take_notification(1.0).is_none());
    }

    #[test]
    fn view_changes_settle_and_coalesce() {
        let mut state = State::default();
        state.observe_view(serde_json::json!({"yaw": 1}), 0.0);
        state.observe_view(serde_json::json!({"yaw": 2}), 0.05);
        assert!(state.take_notification(0.11).is_none());
        let notification = state.take_notification(0.16).unwrap();
        assert!(notification.view_changed);
        assert!(!notification.design_changed);
        state.observe_view(serde_json::json!({"yaw": 2}), 0.2);
        assert!(state.take_notification(1.0).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Openings are let go only once the worker's answer is taken over.
    #[test]
    fn a_completed_worker_lets_go_of_its_opening_hooks() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        observe(&mut app);
        let mut notification = app.plugins.events.take_notification(0.2).unwrap();
        notification.token = Some(app.session.design_token());
        notification.panels.insert(("sample".into(), "jobs".into()));
        let state = app.session.scratch().plugin_state;
        let (_, done) = mpsc::channel();
        let job = Job {
            camera: app.cam,
            uid: app.session.uid,
            notification,
            link_snapshot: app.session.plugin_state.link_changes.clone(),
            panels: app.session.plugin_state.panels.clone(),
            timers: app.session.plugin_state.timers.clone(),
            done,
        };
        completed(&mut app, job, state);
        assert!(app.plugins.events.take_due(1.0).is_none(), "nothing is left to ask for");
    }

    /// Render draws with its camera's own angle of view; the model view with its perspective setting.
    #[test]
    fn plugins_read_the_angle_of_view_the_window_draws_with() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.cam.fov = 0.5;
        app.ui.perspective = false;
        observe(&mut app);
        assert_eq!(app.session.plugin_state.view_camera.unwrap().fov, 0.0, "the model view is parallel");
        app.ui.tab = "RENDER".into();
        observe(&mut app);
        assert_eq!(app.session.plugin_state.view_camera.unwrap().fov, 0.5, "Render keeps its own");
    }

    /// Two designs seen from the same side: the panels of the one that comes to the front still
    /// hear of its view, since they were told nothing about it yet.
    #[test]
    fn a_design_that_comes_to_the_front_is_a_new_view() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let view_waits = |app: &SolveApp| app.plugins.events.pending.as_ref().is_some_and(|(pending, _)| pending.view_changed);
        observe(&mut app);
        while app.plugins.events.take_notification(1.0).is_some() {}
        observe(&mut app);
        assert!(!view_waits(&app), "a view at rest is no news");
        app.session = solidcraft_engine::Session::default();
        observe(&mut app);
        assert!(view_waits(&app));
    }

    #[test]
    fn stale_completed_worker_retries_its_opening_hooks() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        observe(&mut app);
        let mut notification = app.plugins.events.take_notification(0.2).unwrap();
        let opening = ("sample".to_owned(), "jobs".to_owned());
        notification.panels.insert(opening.clone());
        let state = app.session.scratch().plugin_state;
        let (_, done) = mpsc::channel();
        let job = Job {
            camera: app.cam,
            uid: app.session.uid,
            notification,
            link_snapshot: app.session.plugin_state.link_changes.clone(),
            panels: app.session.plugin_state.panels.clone(),
            timers: app.session.plugin_state.timers.clone(),
            done,
        };
        app.run("document.metadata.set", serde_json::json!({"key":"description","value":"New design"})).unwrap();
        completed(&mut app, job, state);
        let retry = app.plugins.events.take_notification(1.0).unwrap();
        assert!(retry.design_changed, "the design invalidation still retries");
        assert_eq!(retry.token, Some(app.session.design_token()));
        assert!(retry.panels.contains(&opening), "the dropped answer is asked for again");
    }

    #[test]
    fn unstarted_worker_retains_opening_hooks_on_retry() {
        let mut state = State::default();
        let opened = std::collections::BTreeSet::from([("sample".into(), "jobs".into())]);
        state.observe_panels(opened.clone(), 0.0);
        let notification = state.take_notification(0.2).unwrap();
        // A failed spawn returns the undelivered notification to the queue.
        state.retry(notification, 0.2);
        assert!(state.take_notification(0.25).is_none());
        assert_eq!(state.take_notification(0.4).unwrap().panels, opened);
    }

    #[test]
    fn on_show_is_queued_once_per_opening() {
        let mut state = State::default();
        let opened = std::collections::BTreeSet::from([("sample".into(), "jobs".into())]);
        state.observe_panels(opened.clone(), 0.0);
        let first = state.take_notification(0.2).unwrap();
        assert_eq!(first.panels, opened);
        assert!(!first.design_changed);
        state.observe_panels(opened.clone(), 1.0);
        assert!(state.take_notification(1.2).is_none());
        state.observe_panels(Default::default(), 2.0);
        state.observe_panels(opened.clone(), 3.0);
        assert_eq!(state.take_notification(3.2).unwrap().panels, opened);
        state.observe_panels(Default::default(), 4.0);
        state.observe_panels(opened, 5.0);
        state.observe_panels(Default::default(), 5.01);
        assert!(state.take_notification(5.2).unwrap().panels.is_empty());
    }
}
