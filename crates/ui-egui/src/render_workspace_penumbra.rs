//! Native opt-in Penumbra Studio entry, reusing the normal job and result owner.
use super::{ImageMethod, PathHost, prepare, ribbon, setups};
use crate::SolveApp;
use serde_json::{Value, json};
use solidcraft_engine::render_preparation::Kind;

pub(super) fn enabled() -> bool {
    std::env::var_os("SOLIDCRAFT_EXPERIMENTAL_PENUMBRA").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn ready(app: &SolveApp) -> bool {
    prepare::enabled(app)
        && !ribbon::busy(app)
        && !app.file_load_holds()
        && app.file_picker.is_none()
        && !super::inspector::confirmation_open(app)
        && !app.session.model.is_stale()
        && app.render_workspace.view.method == ImageMethod::GpuRaytrace
        && matches!(&app.render_workspace.penumbra_host, PathHost::Ready(host) if host.is_available())
}

pub(super) fn request(app: &SolveApp, manual: bool) -> Result<Value, String> {
    use solidcraft_engine::doc::render_settings::RenderJob;
    let v = &app.render_workspace.view;
    let executor = solidcraft_engine::render::PENUMBRA_EXECUTOR_ID;
    let clean_saved = (!v.dirty && v.clean_persisted && !setups::has_runtime_inputs(app))
        .then(|| app.session.doc.render.setups.get(&v.name))
        .flatten()
        .filter(|setup| matches!(setup.job, Some(RenderJob::GpuPath { .. })));
    if let Some(saved) = clean_saved {
        if !manual {
            // The named setup owns every authored setting.
            return Ok(json!({"setup":v.name,"experimental_executor":executor}));
        }
        let mut settings = saved.clone();
        if let Some(RenderJob::GpuPath { options, .. }) = &mut settings.job {
            options.samples = v.samples;
            options.max_depth = v.max_depth;
        }
        // Never translate an existing portable job through partial runtime
        // controls. Preserve document HDR, transparency, seed and all bindings.
        return Ok(json!({"settings":settings,"experimental_executor":executor,"replace":false}));
    }

    // Use the ordinary editor bridge: portable drafts are built as complete
    // typed settings including their pending stable coating/optics edits;
    // genuinely transient paths/ordinal bindings keep existing runtime checks.
    // The native preparation owner applies the transient light visibility.
    // Keep this draft unfiltered here, just like clean named/typed launches,
    // so the check can preserve the original authored request separately.
    let mut request = super::raw_image_request(app)?;
    // A named Auto shot above owns its saved budget. An unsaved Auto shot
    // uses the experimental default until it has a named budget. Manual
    // drafts already carry the editor budget in either request schema.
    if !manual {
        let options = if request.pointer("/settings/job/options").is_some() {
            &mut request["settings"]["job"]["options"]
        } else {
            &mut request
        };
        options["samples"] = json!(144);
        options["max_depth"] = json!(8);
    }
    request["experimental_executor"] = json!(executor);
    request["replace"] = json!(false);
    Ok(request)
}

pub(super) fn controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    if !enabled() || !prepare::enabled(app) {
        return;
    }
    use crate::ui_kit::{Button, button};
    let label = tr!(app, "render.penumbra.title");
    crate::ui_kit::section(ui, "penumbra_experimental", &label, false, |ui| {
        ui.small(tr!(app, "render.penumbra.help"));
        if app.render_workspace.view.method != ImageMethod::GpuRaytrace {
            ui.small(tr!(app, "render.penumbra.method"));
            return;
        }
        match &app.render_workspace.penumbra_host {
            PathHost::NotStarted => {
                if button(ui, tr!(app, "render.penumbra.start_device"), Button::Normal).clicked() {
                    app.render_workspace.penumbra_host.start(|| solidcraft_gpu::wavefront::host().map_err(|e| e.to_string()));
                    ui.ctx().request_repaint();
                }
                return;
            }
            PathHost::Preparing(..) => {
                ui.small(tr!(app, "render.gpu_path_preparing"));
                return;
            }
            PathHost::Failed(error) => {
                ui.small(error.as_str());
                return;
            }
            PathHost::Ready(host) if !host.is_available() => {
                ui.small(tr!(app, "render.gpu_unavailable"));
                return;
            }
            PathHost::Ready(_) => {}
        }
        let manual = app.render_workspace.penumbra_manual;
        let mut next = manual;
        let manual_label = tr!(app, "render.penumbra.manual");
        crate::ui_kit::checkbox(ui, &manual_label, &mut next);
        app.render_workspace.penumbra_manual = next;
        let enabled = ready(app);
        let check = button(ui, tr!(app, "cmd.render_preflight"), Button::Enabled(enabled)).clicked();
        let start = button(ui, tr!(app, "render.penumbra.render"), Button::Enabled(enabled)).clicked();
        let result = if check {
            request(app, next).and_then(|params| prepare::begin_ui(app, Kind::Check, params))
        } else if start {
            request(app, next).and_then(|params| ribbon::submit_explicit_final(app, params))
        } else {
            Ok(())
        };
        if let Err(error) = result {
            app.set_status(error, true);
        }
    });
}

pub(super) fn sync(app: &mut SolveApp) {
    let host = &mut app.render_workspace.penumbra_host;
    let _ = host.poll();
    if let PathHost::Ready(ready) = host {
        use solidcraft_engine::render::job::NativeMemoryPolicy;
        let policy =
            if app.preferences.render_legacy_memory_admission { NativeMemoryPolicy::SoftwarePoolOnly } else { NativeMemoryPolicy::AvailableRam };
        ready.set_native_memory_policy(policy);
        if let Err(error) = app.session.register_render_job_host(ready.clone()) {
            let error = error.to_string();
            *host = PathHost::failed(error.clone());
            app.set_status(error, true);
        }
    }
}
