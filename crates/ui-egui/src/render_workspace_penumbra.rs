//! Native opt-in Penumbra Studio entry, reusing the normal job and result owner.
use super::{ImageMethod, PathHost, RenderSetup, materials, prepare, ribbon, studio};
use crate::SolveApp;
use serde_json::{Value, json};
use solidcraft_engine::render_preparation::Kind;

fn opt_in(flag: &str) -> bool {
    std::env::var_os(flag).as_deref() == Some(std::ffi::OsStr::new("1"))
}

pub(super) fn enabled() -> bool {
    opt_in("SOLIDCRAFT_EXPERIMENTAL_PENUMBRA")
}

fn make_host() -> Result<solidcraft_engine::render::job::ImageHost, String> {
    let host = if opt_in("SOLIDCRAFT_EXPERIMENTAL_PENUMBRA_TILED_FINAL") {
        solidcraft_gpu::wavefront::tiled_final_host()
    } else {
        solidcraft_gpu::wavefront::automatic_host()
    };
    host.map_err(|e| e.to_string())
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

fn request(app: &SolveApp, manual: bool) -> Result<Value, String> {
    let v = &app.render_workspace.view;
    // With no manual overrides, a clean saved GPU shot is authoritative for
    // camera, lighting, bindings and job options. Other launches retain the
    // existing transient draft path rather than silently discarding edits.
    use solidcraft_engine::doc::render_settings::RenderJob;
    if opt_in("SOLIDCRAFT_EXPERIMENTAL_PENUMBRA_SAVED_SHOT")
        && !manual
        && !v.dirty
        && v.clean_persisted
        && app.session.doc.render.setups.get(&v.name).is_some_and(|s| matches!(s.job, Some(RenderJob::GpuPath { .. })))
    {
        return Ok(json!({"setup":v.name,"experimental_executor":"wavefront_v2"}));
    }
    // Keep saved/open shape, camera, bindings and feature intent; make only
    // this launch explicit. The host is the authority on unsupported effects.
    let mut setup = RenderSetup { camera: app.cam, job: None, ..v.draft.clone() };
    materials::overlay_coats(app, &mut setup)?;
    let mut request = json!({
        "settings":setup, "transparent_background":v.transparent, "progressive":true,
        "experimental_executor":"wavefront_v2","samples":if manual {v.samples} else {144},
        "max_depth":if manual {v.max_depth} else {8}, "seed":v.seed
    });
    studio::params(app, &mut request)?;
    materials::params(app, &mut request)?;
    // Always retain a scene-linear master in this opt-in path only.
    request["linear_exr"] = json!(true);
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
                    app.render_workspace.penumbra_host.start(make_host);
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

// Only a genuinely new draft may use the preferred executor. The pristine
// check is camera-neutral, but never ignores a numerical edit or an optical
// authoring draft when projecting the launch onto the GPU route.
fn eligible_new_shot(app: &SolveApp) -> bool {
    let view = &app.render_workspace.view;
    if app.preferences.render_legacy_image_defaults
        || view.explicit_image_method
        || view.clean_persisted
        || app.session.doc.render.setups.contains_key(&view.name)
        || view.clean_name != view.name
        || super::setups::has_runtime_inputs(app)
    {
        return false;
    }
    let Some(clean) = &view.clean_setup else { return false };
    super::setups::draft(app).is_ok_and(|draft| RenderSetup { camera: clean.camera, ..draft } == *clean)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DefaultRoute {
    Preparing,
    Penumbra,
    Existing,
}

fn default_route(app: &SolveApp) -> Option<DefaultRoute> {
    if !prepare::enabled(app) || !eligible_new_shot(app) {
        return None;
    }
    Some(match &app.render_workspace.penumbra_host {
        // Headless and software-window configurations do not provision a native
        // adapter. Honour the desktop's existing previous-driver-crash guard.
        PathHost::NotStarted if app.render_workspace.setup_key.is_none() || app.render_workspace.setup_crashed() => DefaultRoute::Existing,
        PathHost::NotStarted | PathHost::Preparing(..) => DefaultRoute::Preparing,
        PathHost::Ready(host)
            if host.is_available()
                && host.descriptor().is_ok_and(|descriptor| {
                    descriptor.availability == solidcraft_engine::render::Availability::Available
                        && descriptor.profiles.iter().any(|profile| profile.features.contains(&solidcraft_engine::render::RenderFeature::Progressive))
                }) =>
        {
            DefaultRoute::Penumbra
        }
        PathHost::Ready(_) | PathHost::Failed(_) => DefaultRoute::Existing,
    })
}

pub(super) fn automatic_request(app: &SolveApp) -> Option<Result<Value, String>> {
    match default_route(app)? {
        DefaultRoute::Preparing => Some(Err(tr!(app, "render.gpu_path_preparing").to_string())),
        DefaultRoute::Penumbra => Some(if app.session.model.is_stale() {
            Err(tr!(app, "render.image_scene_stale").to_string())
        } else {
            // Method and saved settings are untouched. Only this bounded
            // request chooses Penumbra; preparation still owns scene admission.
            request(app, true)
        }),
        // Fall back only if the device/profile is unavailable. A failed
        // preflight or render must never silently launch a second executor.
        DefaultRoute::Existing => None,
    }
}

pub(super) fn automatic_label(app: &SolveApp) -> Option<String> {
    Some(match default_route(app)? {
        DefaultRoute::Preparing => tr!(app, "render.penumbra.auto_preparing").to_string(),
        DefaultRoute::Penumbra => tr!(app, "render.penumbra.auto_ready").to_string(),
        DefaultRoute::Existing => tr!("render.penumbra.auto_fallback", method = app.tr_by_id(app.render_workspace.view.method.label())),
    })
}

pub(super) fn sync(app: &mut SolveApp) {
    if super::active(app) && matches!(default_route(app), Some(DefaultRoute::Preparing)) {
        app.render_workspace.penumbra_host.start(make_host);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use solidcraft_engine::render::{ExecutorDescriptor, ExecutorId, ProductScene, RenderFeature, job};
    use std::{sync::Arc, time::Duration};

    struct TestHost(bool);
    impl job::ImageExecutor for TestHost {
        fn descriptor(&self) -> job::Result<ExecutorDescriptor> {
            let mut result = job::CpuHost::cooperative().descriptor()?;
            result.id = ExecutorId::new("test-penumbra-default").unwrap();
            for profile in &mut result.profiles {
                profile.features.retain(|f| f != &RenderFeature::Progressive);
                if self.0 {
                    profile.features.push(RenderFeature::Progressive);
                }
            }
            Ok(result)
        }

        fn admit(&self, _: &ProductScene, _: &job::ImageRequest, _: job::JobOptions) -> job::Result<job::Admission> {
            panic!("default policy tests must not open a device")
        }

        fn begin(&self, _: ProductScene, _: job::ImageRequest, _: job::JobOptions, _: job::CancelToken) -> job::Result<Box<dyn job::ImageWork>> {
            panic!("default policy tests must not submit jobs")
        }
    }

    fn fixture() -> Harness {
        let mut h = Harness::new();
        h.app.session.set_render_job_host(Some(job::CpuHost::cooperative())).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":15,"height":10,"body_name":"Subject"})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        super::super::setups::load(&mut h.app);
        h.app.apply_off_thread = Some(Duration::ZERO);
        h
    }

    #[test]
    fn new_shot_auto_checks_capability_and_keeps_source_unchanged() {
        let mut h = fixture();
        let method = h.app.render_workspace.view.method;
        let before = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len());
        assert!(super::super::single_image_params(&h.app).is_ok(), "an adapter-less app retains its ordinary route");
        h.app.render_workspace.setup_key = Some("Test GPU".into());
        assert!(super::super::single_image_params(&h.app).is_err(), "wait while host capability is unknown");
        h.app.render_workspace.penumbra_host = PathHost::Ready(job::ImageHost::with_executor(Arc::new(TestHost(false))).unwrap());
        let ordinary = super::super::image_params(&h.app).expect("existing CPU route available");
        assert_eq!(super::super::single_image_params(&h.app).unwrap(), ordinary);
        h.app.render_workspace.penumbra_host = PathHost::Failed("device unavailable".into());
        assert_eq!(super::super::single_image_params(&h.app).unwrap(), ordinary);

        h.app.render_workspace.penumbra_host = PathHost::Ready(job::ImageHost::with_executor(Arc::new(TestHost(true))).unwrap());
        h.app.cam.yaw += 0.25;
        let automatic = super::super::single_image_params(&h.app).unwrap();
        assert_eq!(automatic["experimental_executor"], "wavefront_v2");
        assert_eq!(automatic["settings"]["camera"], json!(h.app.cam));
        assert_eq!(automatic["settings"]["width"], h.app.render_workspace.view.draft.width);
        assert!(h.app.render_workspace.view.job.is_none());
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert_eq!(history, (h.app.session.revision, h.app.session.undo.len()));
        assert_eq!(h.app.render_workspace.view.method, method);
    }

    #[test]
    fn saved_explicit_edited_and_compatibility_shots_do_not_auto_route() {
        for case in 0..4 {
            let mut h = fixture();
            assert!(eligible_new_shot(&h.app));
            match case {
                0 => super::super::setups::save(&mut h.app).unwrap(),
                1 => {
                    let same_method = h.app.render_workspace.view.method;
                    super::super::select_image_method(&mut h.app, same_method);
                }
                2 => h.app.render_workspace.view.draft.width += 1,
                _ => h.app.preferences.render_legacy_image_defaults = true,
            }
            assert!(!eligible_new_shot(&h.app), "case {case}");
            assert!(automatic_request(&h.app).is_none());
        }
    }
}
