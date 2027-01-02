//! Interactive adapters for existing registered commands, shared by ribbon,
//! menus, search and pinned job controls. Direct engine JSON APIs are unchanged.
use super::{cpu, inspector, library, setups, studio};
use crate::SolveApp;
use serde_json::json;
use solidcraft_engine::render::job::Phase;
use solidcraft_engine::{CommandInfo, CommandSpec};

fn is_job_action(id: &str) -> bool {
    matches!(
        id,
        "render.preflight" | "render.start" | "render.batch" | "render.cancel" | "render.export" | "render.result.regrade" | "render.result.copy"
    )
}
pub(super) fn handled(id: &str) -> bool {
    is_job_action(id)
        || matches!(
            id,
            "render.aging.describe"
                | "render.effects.describe"
                | "render.environment.set"
                | "render.preset.resolve"
                | "render.preset.apply"
                | "render.settings.get"
                | "render.settings.set"
                | "render.shot.duplicate"
                | "render.shot.rename"
                | "render.shot.remove"
                | "render.library.appearance.apply"
                | "render.coat.bind"
                | "render.coat.unbind"
                | "render.optics.bind"
                | "render.optics.unbind"
                | "render.library.surface.bind"
                | "render.surface.import"
                | "render.library.surface.unbind"
                | "render.library.surface.prepare"
                | "render.library.physical.prepare"
                | "render.library.studio.prepare"
                | "render.library.studio.apply"
                | "render.library.environment.apply"
                | "render.stage.ground"
                | "render.stage.backdrop"
                | "render.stage.clear"
                | "render.hdr.inspect"
                | "render.settings.capture_hdr"
                | "render.settings.apply"
                | "render.camera.fit"
                | "render.camera.get"
                | "render.camera.set"
                | "render.quality.prepare"
                | "render.status"
                | "render.backends"
                | "render.result.view"
                | "render.result.close"
                | "render.compare"
        )
}

pub(super) fn busy(app: &SolveApp) -> bool {
    if super::prepare::busy(app) || super::penumbra_pending(app) {
        return true;
    }
    if super::live::final_pending(app) {
        return true;
    }
    let queue = app.session.render_queue_state();
    if queue.running != 0 || queue.waiting != 0 {
        return true;
    }
    app.render_workspace
        .view
        .job
        .and_then(|job| app.session.render_job_handle(job).ok())
        .and_then(|job| job.status().ok())
        .is_some_and(|s| matches!(s.progress.phase, Phase::Queued | Phase::Preparing | Phase::Running | Phase::Encoding | Phase::Cancelling))
}

fn cold_penumbra_check(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return super::penumbra_selected(app) && super::penumbra::can_prepare(app);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// Reads only current host/job metadata and the numerical draft. No preflight,
/// scene preparation, device discovery, resource IO or rendering during painting.
pub(super) fn action_ready(app: &SolveApp, id: &str) -> Result<(), String> {
    if app.file_load_holds() || app.file_picker.is_some() || inspector::confirmation_open(app) {
        return Err(tr!(app, "render.ribbon_finish_dialog").into());
    }
    match id {
        "render.batch" => {
            if app.session.doc.render.setups.is_empty() {
                return Err(tr!(app, "render.batch_empty").into());
            }
            if app.session.doc.render.setups.len() > 32 {
                return Err(tr!(app, "render.batch_limit").into());
            }
            if busy(app) {
                return Err(tr!(app, "render.ribbon_job_active").into());
            }
            image_action_params(app).map(|_| ())
        }
        "render.compare" if app.render_workspace.view.retained.is_empty() => Err(tr!(app, "render.ribbon_no_result").into()),
        "render.preflight" | "render.start" => {
            if super::prepare::busy(app) || super::penumbra_pending(app) || ((id == "render.start" || cold_penumbra_check(app)) && busy(app)) {
                return Err(tr!(app, "render.ribbon_job_active").into());
            }
            image_action_params(app).map(|_| ())
        }
        "render.result.regrade" => {
            if busy(app) {
                return Err(tr!(app, "render.ribbon_job_active").into());
            }
            if !studio::linear_export_available(app) {
                return Err(tr!(app, "render.linear_unavailable").into());
            }
            presentation(app).validate().map_err(|error| error.to_string())
        }
        "render.cancel" if !busy(app) => Err(tr!(app, "render.ribbon_no_active_job").into()),
        "render.result.close" if !super::result_active(app) => Err(tr!(app, "render.ribbon_no_result").into()),
        "render.export" | "render.result.copy" => {
            let completed = app
                .render_workspace
                .view
                .completed
                .and_then(|id| app.session.render_job_handle(id).ok())
                .and_then(|handle| handle.frame().ok().flatten());
            if completed.is_none() {
                return Err(tr!(app, "render.ribbon_no_result").into());
            }
            if id == "render.export" && app.render_workspace.view.studio.export_exr && !studio::linear_export_available(app) {
                return Err(tr!(app, "render.linear_unavailable").into());
            }
            if id == "render.export" && app.render_workspace.view.studio.export_denoise_mask && !super::quality::mask_available(app) {
                return Err(tr!(app, "render.denoise_mask_unavailable").into());
            }
            if id == "render.result.copy" && super::quality::mask_active(app) {
                return Err(tr!(app, "render.denoise_mask_copy_help").into());
            }
            Ok(())
        }
        "render.settings.set" => setups::snapshot(app).map(|_| ()),
        "render.settings.apply" if !app.session.doc.render.setups.contains_key(&app.render_workspace.view.name) => {
            Err(tr!(app, "render.ribbon_no_saved_camera").into())
        }
        _ => Ok(()),
    }
}

fn image_action_params(app: &SolveApp) -> Result<serde_json::Value, String> {
    // Refuse the active unsupported draft before any native producer initialization.
    // Saved/imported requests remain literal; never strip their requested options.
    if let Some(reason) = inspector::penumbra_quality_refusal(app) {
        return Err(app.tr_by_id(reason).to_string());
    }
    #[cfg(not(target_arch = "wasm32"))]
    if super::penumbra_selected(app) && super::penumbra::can_prepare(app) {
        if app.session.model.is_stale() {
            return Err(tr!(app, "render.image_scene_stale").into());
        }
        return super::image_request(app);
    }
    super::image_params(app)
}

pub(super) fn command_info(app: &SolveApp, command: &CommandSpec) -> CommandInfo {
    // Play History swaps to Stop History while it runs, wherever the command is shown.
    if command.id == "timeline.play" {
        return crate::timeline::playback_command_info(app, command);
    }
    let mut info = command.info(&app.session);
    if info.enabled
        && super::active(app)
        && handled(command.id)
        && let Err(reason) = action_ready(app, command.id)
    {
        info.enabled = false;
        info.disabled_reason = Some(reason);
    }
    info
}

/// Execute the same explicit request from either the ribbon or the sticky footer.
/// No action falls back to a default executor, saved shot or a different result.
pub(super) fn perform_job(app: &mut SolveApp, id: &str) -> Result<(), String> {
    // Undo and the next action can arrive before another frame.
    if matches!(id, "render.start" | "render.preflight" | "render.batch") {
        super::sync_focused_setup(app);
    }
    action_ready(app, id)?;
    if matches!(id, "render.start" | "render.batch" | "render.result.regrade") {
        let params = match id {
            "render.batch" => json!({"request":image_action_params(app)?}),
            "render.result.regrade" => {
                let source = app.render_workspace.view.completed.ok_or_else(|| tr!(app, "render.ribbon_no_result").to_string())?;
                json!({"job":source,"presentation":presentation(app)})
            }
            _ => image_action_params(app)?,
        };
        return submit_final(app, id, params);
    }
    match id {
        "render.preflight" => {
            let request = image_action_params(app)?;
            #[cfg(not(target_arch = "wasm32"))]
            if super::penumbra_selected(app) {
                let pending = capture_pending(app, id, request.clone());
                if super::penumbra::defer(app, pending)? {
                    return Ok(());
                }
            }
            if super::prepare::enabled(app) {
                return super::prepare::begin_ui(app, solidcraft_engine::render_preparation::Kind::Check, request);
            }
            let reply = match app.run(id, request.clone()) {
                Ok(reply) => reply,
                Err(error) => {
                    inspector::record_check(app, &request, &json!({"error":error}));
                    return Err(error);
                }
            };
            cpu::record_checked(app, &request, &reply);
            inspector::record_check(app, &request, &reply);
            app.set_status(tr!(app, "render.image_supported").to_string(), false);
        }
        "render.result.copy" => {
            let job = app.render_workspace.view.completed.ok_or_else(|| tr!(app, "render.ribbon_no_result").to_string())?;
            app.run(id, json!({"job":job}))?;
        }
        "render.cancel" => {
            #[cfg(not(target_arch = "wasm32"))]
            if super::penumbra::cancel(app) {
                // A cancelled initialization must not immediately launch a Live image.
                app.render_workspace.view.live_paused = true;
                app.set_status(tr!(app, "render.preparation_cancelled"), false);
                return Ok(());
            }
            if super::prepare::cancel(app) {
                return Ok(());
            }
            if super::live::cancel_final(app) {
                return Ok(());
            }
            let job = app
                .session
                .render_queue_state()
                .job
                .or(app.render_workspace.view.job)
                .ok_or_else(|| tr!(app, "render.ribbon_no_active_job").to_string())?;
            app.run(id, json!({"job":job}))?;
        }
        "render.export" => {
            let job = app.render_workspace.view.completed.ok_or_else(|| tr!(app, "render.ribbon_no_result").to_string())?;
            let overwrite = app.render_workspace.view.overwrite;
            if app.render_workspace.view.studio.export_denoise_mask {
                super::export_denoise_mask(app, job, overwrite);
            } else if app.render_workspace.view.studio.export_exr {
                super::export_linear_image(app, job, overwrite);
            } else {
                super::export_image(app, job, overwrite);
            }
        }
        _ => return Err(tr!("render.error_job_action").into()),
    }
    Ok(())
}

fn submit_final(app: &mut SolveApp, action: &str, params: serde_json::Value) -> Result<(), String> {
    let pending = capture_pending(app, action, params);
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(action, "render.start" | "render.batch") && super::penumbra::defer(app, pending.clone())? {
        return Ok(());
    }
    submit_after_host(app, pending)
}

fn capture_pending(app: &SolveApp, action: &str, params: serde_json::Value) -> PendingFinal {
    PendingFinal {
        action: action.into(),
        params,
        uid: app.session.uid,
        exploded: app.session.exploded.clone(),
        lights: app.render_workspace.view.lights.visibility.clone(),
        document: std::sync::Arc::downgrade(&app.session.doc),
        revision: app.session.revision,
        model: std::sync::Arc::downgrade(&app.session.model.state()),
        moves: app.session.pending_moves.clone(),
        shot: app.render_workspace.view.name.clone(),
        visual: final_visual(app),
    }
}

pub(super) fn submit_after_host(app: &mut SolveApp, pending: PendingFinal) -> Result<(), String> {
    if pending.action != "render.preflight" && super::live::defer_final(app, pending.clone()) {
        return Ok(());
    }
    submit_deferred(app, pending)
}

#[derive(Clone)]
pub(super) struct PendingFinal {
    action: String,
    params: serde_json::Value,
    uid: u64,
    exploded: std::collections::BTreeMap<u64, solidcraft_engine::doc::Mat>,
    lights: solidcraft_engine::schema::render_lights::Visibility,
    document: std::sync::Weak<solidcraft_engine::doc::Document>,
    revision: u64,
    model: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    moves: std::collections::BTreeMap<u64, solidcraft_engine::doc::Mat>,
    shot: String,
    visual: serde_json::Value,
}
pub(super) fn final_visual(app: &SolveApp) -> serde_json::Value {
    // The preference recolours existing beads without editing the document.
    // Avoid waiting for a bead mesh while the device is starting.
    let uses_standard = !app.session.welds_folder_hidden()
        && app.session.doc.welds.iter().any(|w| !w.suppressed && w.settings.bead_colour.is_none() && !app.session.weld_hidden(w.id));
    let bead_colour = uses_standard.then(|| app.preferences.weld_bead_colour.unwrap_or(solidcraft_engine::doc::weld_process::BLUE));
    json!({"request":super::image_request(app).ok(),"presentation":presentation(app),
        "visibility":app.session.visibility,"bead_colour":bead_colour})
}
pub(super) fn pending_current(app: &SolveApp, pending: &PendingFinal) -> bool {
    std::sync::Weak::ptr_eq(&pending.document, &std::sync::Arc::downgrade(&app.session.doc))
        && pending.uid == app.session.uid
        && pending.exploded == app.session.exploded
        && pending.lights == app.render_workspace.view.lights.visibility
        // Regrade reads the retained master, not the current geometry.
        && (pending.action == "render.result.regrade" || !app.session.model.is_stale())
        && pending.revision == app.session.revision
        && std::sync::Weak::ptr_eq(&pending.model, &std::sync::Arc::downgrade(&app.session.model.state()))
        && pending.moves == app.session.pending_moves
        && pending.shot == app.render_workspace.view.name
        && pending.visual == final_visual(app)
}
/// Submit the exact click-time request only after live capture/work has released its leases.
/// This bypasses the pending action's own busy flag, never its captured source guard.
pub(super) fn submit_deferred(app: &mut SolveApp, pending: PendingFinal) -> Result<(), String> {
    // A command or automation may have submitted an original-session job while the
    // live job drained. Never preempt it or bypass normal final-job priority.
    if busy(app) {
        return Err(tr!(app, "render.ribbon_job_active").into());
    }
    if !pending_current(app, &pending) {
        return Err(tr!(app, "render.live.final_changed").into());
    }
    let id = pending.action.as_str();
    match id {
        "render.preflight" => {
            return super::prepare::begin_ui(app, solidcraft_engine::render_preparation::Kind::Check, pending.params);
        }
        "render.batch" => {
            if super::prepare::enabled(app) {
                return super::prepare::begin_batch_ui(app, pending.params);
            }
            app.run(id, pending.params)?;
        }
        "render.start" => {
            if super::prepare::enabled(app) {
                return super::prepare::begin_ui(app, solidcraft_engine::render_preparation::Kind::Start, pending.params);
            }
            let reply = app.run(id, pending.params)?;
            follow_started(app, &reply)?;
        }
        "render.result.regrade" => {
            let reply = app.run(id, pending.params)?;
            let job =
                serde_json::from_value(reply["job"].clone()).map_err(|error| tr!("render.error_regrade_identity", error = &error.to_string()))?;
            app.render_workspace.view.job = Some(job);
        }

        _ => return Err(tr!("render.error_job_action").into()),
    }
    Ok(())
}

/// The explicit Render click follows its newly minted real-session job. The
/// asynchronous preparation path reuses this after the same command post-hooks.
pub(super) fn follow_started(app: &mut SolveApp, reply: &serde_json::Value) -> Result<(), String> {
    let job = serde_json::from_value(reply["job"].clone()).map_err(|e| tr!("render.error_job_identity", error = &e.to_string()))?;
    app.render_workspace.view.job = Some(job);
    app.render_workspace.view.job_shot = Some(app.render_workspace.view.name.clone());
    // An explicit UI Render action must show the image being computed. Otherwise
    // complete passes remain hidden behind the unchanged integrated model preview.
    // Keep an intentional comparison open and retain the compatibility workflow.
    if !app.preferences.render_legacy_image_defaults && app.render_workspace.view.compare.is_none() {
        app.render_workspace.view.auto_result_job = if app.render_workspace.view.result {
            None
        } else {
            Some(super::AutoResultJob { job, handle: app.session.render_job_handle(job).map_err(|error| error.to_string())? })
        };
        app.render_workspace.view.result = true;
        app.render_workspace.view.follow_job = true;
        app.render_workspace.view.result_scale = super::ResultScale::Fit;
        app.cancel_view_animation();
        app.viewport.nav = None;
        app.viewport.key_hold = None;
        app.viewport.orbit_free = None;
    }
    Ok(())
}

pub(super) fn presentation(app: &SolveApp) -> solidcraft_engine::render::job::presentation::Presentation {
    let view = &app.render_workspace.view;
    solidcraft_engine::render::job::presentation::Presentation {
        exposure_ev: view.draft.exposure_ev,
        tone_map: view.studio.tone_map,
        finishing: view.studio.finishing,
        backdrop: view.studio.backdrop_enabled.then_some(view.studio.backdrop),
        background: view.draft.background,
        transparent_background: view.transparent,
    }
}

fn focus(app: &mut SolveApp, selection: super::RenderSelection, category: Option<&str>) {
    use super::RenderSelection;
    if matches!(selection, RenderSelection::Object(_)) {
        // Object shortcuts keep the shared modelling selection.
        super::selection_editor(app, &selection);
    } else {
        let kind = match &selection {
            RenderSelection::Nothing => "nothing",
            RenderSelection::Environment => "environment",
            RenderSelection::Wear => "wear",
            RenderSelection::Lighting => "lighting",
            RenderSelection::Light(_) => "light",
            RenderSelection::Shot(_) => "shot",
            RenderSelection::Output => "output",
            RenderSelection::Sampling => "sampling",
            RenderSelection::Effects => "effects",
            RenderSelection::Check => "check",
            RenderSelection::Object(_) => return,
        };
        let mut params = json!({"kind":kind});
        if let RenderSelection::Shot(id) | RenderSelection::Light(id) = &selection {
            params["id"] = json!(id);
        }
        let _ = app.run("view.render_select", params);
    }
    if let Some(category) = category {
        library::open_category(app, category);
    }
}

/// Parameterless command activation opens the already implemented editor. The
/// engine's explicit resolve/apply methods still require their original params.
pub(super) fn start(app: &mut SolveApp, id: &str) -> bool {
    if !handled(id) {
        return false;
    }
    if !super::active(app) {
        if let Err(error) = super::enter(app, true) {
            app.set_status(error, true);
            return true;
        }
        // Entering from Design never starts an expensive render with hidden defaults.
        focus(app, super::RenderSelection::Output, None);
        if is_job_action(id) {
            return true;
        }
    }
    let result = if is_job_action(id) { perform_job(app, id) } else { navigate(app, id) };
    if let Err(error) = result {
        app.set_status(error, true);
    }
    true
}

fn navigate(app: &mut SolveApp, id: &str) -> Result<(), String> {
    action_ready(app, id)?;
    use super::RenderSelection;
    let object = super::object_selection(app);
    let shot = super::current_shot_selection(app);
    match id {
        "render.aging.describe" => {
            let _ = app.run("view.render_select", json!({"kind":"wear"}));
        }
        "render.compare" => super::compare::start_default(app)?,
        "render.result.close" => {
            app.run(id, json!({}))?;
        }
        "render.result.view" => {
            app.run(id, json!({"view":"image"}))?;
        }
        "render.effects.describe" => focus(app, RenderSelection::Effects, None),
        "render.preset.resolve" | "render.preset.apply" => focus(app, RenderSelection::Nothing, Some("native_scenes")),
        "render.settings.get" | "render.shot.duplicate" | "render.shot.rename" | "render.shot.remove" => {
            focus(app, shot, None);
        }
        "render.settings.set" => app.render_workspace.view.save_shot_name = Some(String::new()),
        "render.library.appearance.apply" | "render.coat.bind" | "render.coat.unbind" | "render.optics.bind" | "render.optics.unbind" => {
            focus(app, object, Some("surfaces"))
        }
        "render.library.surface.bind" | "render.library.surface.prepare" | "render.library.surface.unbind" => {
            focus(app, object, Some("surfaces"));
        }
        "render.surface.import" => {
            focus(app, object, Some("surfaces"));
            library::reveal_import(app);
        }
        "render.library.physical.prepare" => focus(app, object, Some("physical_profiles")),
        "render.library.studio.prepare" => focus(app, RenderSelection::Lighting, Some("rigs")),
        "render.library.studio.apply" => focus(app, RenderSelection::Lighting, None),
        "render.library.environment.apply" => focus(app, RenderSelection::Environment, Some("hdr")),
        "render.environment.set" | "render.hdr.inspect" | "render.settings.capture_hdr" => focus(app, RenderSelection::Environment, None),
        "render.stage.backdrop" => focus(app, RenderSelection::Environment, None),
        "render.stage.ground" | "render.stage.clear" => {
            focus(app, RenderSelection::Environment, None);
            inspector::reveal(app, "render_ground_details");
        }
        "render.settings.apply" => inspector::restore_camera(app)?,
        "render.camera.fit" => inspector::fit_subject(app)?,
        "render.camera.get" | "render.camera.set" => focus(app, shot, None),
        "render.quality.prepare" => {
            focus(app, RenderSelection::Sampling, Some("quality"));
            library::review_selected_quality(app)?;
        }
        "render.status" | "render.backends" => focus(app, RenderSelection::Check, None),
        _ => return Err(tr!("render.error_interactive_command").into()),
    }
    Ok(())
}
