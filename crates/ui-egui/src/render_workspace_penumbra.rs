//! The native Penumbra producer is opened only for an explicit image action.
//! The existing preparation/result owner receives exactly one guarded request.
use super::{PathHost, ribbon};
use crate::SolveApp;
use solidcraft_engine::render::job::ImageHost;

fn make_host() -> Result<ImageHost, String> {
    solidcraft_gpu::wavefront::automatic_host().map_err(|error| error.to_string())
}

pub(super) fn host(app: &SolveApp) -> Result<&ImageHost, String> {
    if !crate::safe_graphics::path_tracer(app) {
        return Err(tr!(app, "render.gpu_unavailable").into());
    }
    let host = match &app.render_workspace.penumbra_host {
        PathHost::NotStarted => return Err(tr!(app, "render.penumbra.click_to_prepare").into()),
        PathHost::Preparing(..) => return Err(tr!(app, "render.gpu_path_preparing").into()),
        PathHost::Failed(error) => return Err(format!("{}: {error}", tr!(app, "render.gpu_path_failed"))),
        PathHost::Ready(host) => host,
    };
    if !host.is_available()
        || host.descriptor().map_err(|error| error.to_string())?.id.as_str() != solidcraft_engine::render::EXPERIMENTAL_WAVEFRONT_V2_ID
    {
        return Err(tr!(app, "render.gpu_unavailable").into());
    }
    Ok(host)
}

/// No driver work during painting. A failed initialization may be retried by
/// another deliberate Render/Check click; never retry automatically.
pub(super) fn can_prepare(app: &SolveApp) -> bool {
    super::prepare::enabled(app) && crate::safe_graphics::path_tracer(app) && !matches!(&app.render_workspace.penumbra_host, PathHost::Ready(_))
}

pub(super) fn defer(app: &mut SolveApp, pending: ribbon::PendingFinal) -> Result<bool, String> {
    if !super::penumbra_selected(app) || host(app).is_ok() {
        return Ok(false);
    }
    if !can_prepare(app) || app.render_workspace.penumbra_pending.is_some() {
        return Err(host(app).err().unwrap_or_else(|| tr!(app, "render.ribbon_job_active").into()));
    }
    super::live::suspend_for_preparation(app);
    let slot = &mut app.render_workspace.penumbra_host;
    if matches!(slot, PathHost::Failed(_)) {
        *slot = PathHost::NotStarted;
    }
    if !matches!(app.render_workspace.path_host, PathHost::Preparing(..)) {
        slot.start(make_host);
    }
    app.render_workspace.penumbra_pending = Some(pending);
    Ok(true)
}

pub(super) fn cancel(app: &mut SolveApp) -> bool {
    // GPU driver initialization cannot be interrupted safely. Drop only the
    // image intent; retain the producer's eventual result for a future click.
    app.render_workspace.penumbra_pending.take().is_some()
}

pub(super) fn sync(app: &mut SolveApp) {
    let slot = &mut app.render_workspace.penumbra_host;
    let _ = slot.poll();
    if !crate::safe_graphics::path_tracer(app) {
        if cancel(app) {
            app.set_status(tr!(app, "render.gpu_unavailable"), true);
        }
        return;
    }
    if let PathHost::Ready(ready) = &app.render_workspace.penumbra_host {
        use solidcraft_engine::render::job::NativeMemoryPolicy;
        let policy =
            if app.preferences.render_legacy_memory_admission { NativeMemoryPolicy::SoftwarePoolOnly } else { NativeMemoryPolicy::AvailableRam };
        ready.set_native_memory_policy(policy);
        if let Err(error) = app.session.register_render_job_host(ready.clone()) {
            let error = error.to_string();
            app.render_workspace.penumbra_host = PathHost::failed(error.clone());
            app.set_status(error, true);
        }
    }
    if app.render_workspace.penumbra_pending.is_none() {
        return;
    }
    // A changed shot, camera, settings, visibility, document or workspace
    // cancels the queued intent even while the driver is still preparing.
    if !super::active(app)
        || app.file_load_holds()
        || app.file_picker.is_some()
        || super::inspector::confirmation_open(app)
        || app.render_workspace.penumbra_pending.as_ref().is_some_and(|p| !ribbon::pending_current(app, p))
    {
        cancel(app);
        app.set_status(tr!(app, "render.live.final_changed"), true);
        return;
    }
    if matches!(&app.render_workspace.penumbra_host, PathHost::NotStarted) {
        if !matches!(&app.render_workspace.path_host, PathHost::Preparing(..)) {
            app.render_workspace.penumbra_host.start(make_host);
        }
        return;
    }
    if matches!(&app.render_workspace.penumbra_host, PathHost::Preparing(..)) {
        return;
    }
    let Some(pending) = app.render_workspace.penumbra_pending.take() else { return };
    let result = host(app).map(|_| ()).and_then(|()| ribbon::submit_after_host(app, pending));
    if let Err(error) = result {
        app.set_status(error, true);
    }
}
