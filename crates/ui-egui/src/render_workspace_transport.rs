//! Shared numerical editors for bounded camera sampling and GPU transport extensions.
use crate::{SolveApp, ui_kit};
use solidcraft_engine::render::job::adaptive::MAX_PILOT_SAMPLES;

/// Pilot allocation and conditional transmission sampling share portable intent.
#[cfg(test)]
pub(super) fn sampling_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    adaptive_controls(app, ui);
    glass_controls(app, ui);
}
pub(super) fn adaptive_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let label = tr!(app, "render.texture_filtering").to_string();
    let response = ui_kit::checkbox(ui, &label, &mut app.render_workspace.view.studio.texture_filtering);
    crate::scenario::publish_target("render:texture-filtering", response.rect);
    app.render_workspace.view.dirty |= response.changed();
    ui_kit::text(ui, tr!(app, "render.texture_filtering_help"), ui_kit::Text::Note("render.texture_filtering_help"));
    let label = tr!(app, "render.metal_energy_compensation").to_string();
    let response = ui_kit::checkbox(ui, &label, &mut app.render_workspace.view.studio.metal_energy_compensation);
    crate::scenario::publish_target("render:metal-energy-compensation", response.rect);
    app.render_workspace.view.dirty |= response.changed();
    ui_kit::text(ui, tr!(app, "render.metal_energy_compensation_help"), ui_kit::Text::Note("render.metal_energy_compensation_help"));
    let before = app.render_workspace.view.studio.adaptive;
    let mut enabled = before.is_some();
    let response = ui_kit::checkbox(ui, tr!(app, "render.adaptive_enable"), &mut enabled);
    crate::scenario::publish_target("render:adaptive-enable", response.rect);
    if response.changed() {
        app.render_workspace.view.studio.adaptive = enabled.then(|| {
            let mut options = solidcraft_engine::render::job::adaptive::AdaptiveSampling::default();
            if app.render_workspace.view.method == super::ImageMethod::CpuRaytrace {
                // Explicitly enabling the option does not silently raise the saved
                // production cap, change the image size or choose a larger profile.
                options.pilot_samples = 16;
                options.min_samples = 16;
            }
            options
        });
    }
    let mut options = app.render_workspace.view.studio.adaptive.unwrap_or_default();
    if !enabled {
        ui_kit::text(ui, tr!(app, "render.children.enable_adaptive"), ui_kit::Text::Note("render.children.enable_adaptive"));
    }
    ui.add_enabled_ui(enabled, |ui| {
        for key in
            ["render.adaptive_pilots", "render.adaptive_minimum", "render.adaptive_relative", "render.adaptive_absolute", "render.adaptive_coverage"]
        {
            let label = match key {
                "render.adaptive_pilots" => "render.children.pilots",
                "render.adaptive_minimum" => "render.children.minimum",
                "render.adaptive_relative" => "render.children.relative_error",
                "render.adaptive_absolute" => "render.children.absolute_floor",
                _ => "render.children.coverage_error",
            };
            let response = ui_kit::row(ui, app.tr_by_id(label), |ui| match key {
                "render.adaptive_pilots" => ui_kit::number_field_preserving(ui, &mut options.pilot_samples, 16..=MAX_PILOT_SAMPLES, 1.0, ""),
                "render.adaptive_minimum" => {
                    ui_kit::number_field_preserving(ui, &mut options.min_samples, 16..=super::quality::MAX_UI_SAMPLES, 1.0, "")
                }
                "render.adaptive_relative" => ui_kit::number_field(ui, &mut options.relative_error, 0.0..=1.0, 0.005, ""),
                "render.adaptive_absolute" => ui_kit::number_field(ui, &mut options.absolute_error, 0.000001..=1e6, 0.001, ""),
                _ => ui_kit::number_field(ui, &mut options.coverage_error, 0.001..=0.25, 0.001, ""),
            });
            crate::scenario::publish_target(key, response.rect);
        }
    });
    if enabled {
        app.render_workspace.view.studio.adaptive = Some(options);
    }
    ui_kit::text(ui, tr!(app, "render.adaptive_help"), ui_kit::Text::Note("render.adaptive_help"));
    app.render_workspace.view.dirty |= before != app.render_workspace.view.studio.adaptive;
}
pub(super) fn glass_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    caustics_controls(app, ui);
    if app.render_workspace.view.method == super::ImageMethod::CpuRaytrace {
        cpu_glass_controls(app, ui);
        return;
    }
    see_through_controls(app, ui);
    let before = (app.render_workspace.view.studio.nested_media, app.render_workspace.view.studio.transmission_samples);
    let mut strata = match before.1 {
        2 => 1,
        4 => 2,
        _ => 0,
    };
    ui_kit::row(ui, tr!(app, "render.children.fresnel"), |ui| {
        if ui_kit::segmented(ui, &mut strata, &["1", "2", "4"], Default::default()) {
            app.render_workspace.view.studio.transmission_samples = match strata {
                1 => 2,
                2 => 4,
                _ => 1,
            };
        }
    });
    let label = tr!(app, "render.children.nested").to_string();
    let response = ui_kit::checkbox(ui, &label, &mut app.render_workspace.view.studio.nested_media);
    crate::scenario::publish_target("render:nested-enable", response.rect);
    ui_kit::text(ui, tr!(app, "render.nested_help"), ui_kit::Text::Note("render.nested_help"));
    app.render_workspace.view.dirty |=
        before != (app.render_workspace.view.studio.nested_media, app.render_workspace.view.studio.transmission_samples);
}

/// What a see-through look without glass settings renders as. The choices are in the order of
/// [`SeeThrough`]'s variants, thin glass first: it is the default.
fn see_through_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    use solidcraft_engine::render::see_through::SeeThrough;
    const CHOICES: [SeeThrough; 3] = [SeeThrough::ThinGlass, SeeThrough::Opaque, SeeThrough::Refuse];
    let before = app.render_workspace.view.studio.see_through;
    let mut selected = CHOICES.iter().position(|choice| *choice == before).unwrap_or(0);
    let labels = [tr!(app, "render.see_through.thin_glass"), tr!(app, "render.see_through.opaque"), tr!(app, "render.see_through.refuse")];
    let response = ui_kit::choice_row(ui, tr!(app, "render.see_through.label"), "render_see_through", &mut selected, &labels);
    crate::scenario::publish_target("render:see-through", response.rect);
    if let Some(choice) = CHOICES.get(selected) {
        app.render_workspace.view.studio.see_through = *choice;
    }
    ui_kit::text(ui, tr!(app, "render.see_through.help"), ui_kit::Text::Note("render.see_through.help"));
    app.render_workspace.view.dirty |= before != app.render_workspace.view.studio.see_through;
}

/// The note for a started job whose reply says see-through looks without glass settings were
/// rendered as thin glass or opaque: the first body, how many more, and where glass settings are.
/// `None` when the reply reports none.
pub(super) fn see_through_note(reply: &serde_json::Value) -> Option<String> {
    see_through_looks_note(reply.get("see_through_looks")?)
}

/// The note for a reply's `see_through_looks`, in this thread's language: call it where the text
/// is shown, not on a worker thread, which has no language of its own.
pub(super) fn see_through_looks_note(looks: &serde_json::Value) -> Option<String> {
    let body = looks.get("body")?.as_str()?;
    let others = looks.get("others")?.as_u64()?;
    let key = match (looks.get("rendered_as")?.as_str()?, others) {
        ("thin_glass", 0) => "render.see_through.note_thin_glass_one",
        ("thin_glass", _) => "render.see_through.note_thin_glass_other",
        ("opaque", 0) => "render.see_through.note_opaque_one",
        ("opaque", _) => "render.see_through.note_opaque_other",
        ("thin_glass_and_opaque", 0) => "render.see_through.note_both_one",
        ("thin_glass_and_opaque", _) => "render.see_through.note_both_other",
        _ => return None,
    };
    Some(solidcraft_ui_text::format(key, &[("body", body), ("count", &others.to_string())]))
}

fn caustics_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let before = app.render_workspace.view.studio.caustics;
    let mut enabled = before.is_some();
    let can_enable = app.render_workspace.view.method == super::ImageMethod::GpuRaytrace
        || (app.render_workspace.view.method == super::ImageMethod::CpuRaytrace && app.render_workspace.view.raytrace.path.is_some());
    let response = ui.add_enabled_ui(enabled || can_enable, |ui| ui_kit::checkbox(ui, tr!(app, "render.caustics_enable"), &mut enabled));
    crate::scenario::publish_target("render:caustics:enable", response.inner.rect);
    if response.inner.changed() {
        app.render_workspace.view.studio.caustics = enabled.then(solidcraft_engine::render::job::CausticOptions::default);
    }
    if let Some(options) = &mut app.render_workspace.view.studio.caustics {
        let area_lights = tr!("render.caustics_area_lights");
        let response = ui_kit::checkbox(ui, area_lights, &mut options.area_lights);
        crate::scenario::publish_target("render:caustics:area-lights", response.rect);
        let environment = tr!("render.caustics_environment");
        let response = ui_kit::checkbox(ui, environment, &mut options.environment);
        crate::scenario::publish_target("render:caustics:environment", response.rect);
        let photons = tr!("render.caustics_photons");
        ui_kit::row(ui, photons, |ui| {
            let field = ui_kit::number_field_preserving(ui, &mut options.photons, 1..=solidcraft_engine::render::job::MAX_CAUSTIC_PHOTONS, 64.0, "");
            crate::scenario::publish_target("render:caustics:photons", field.rect);
            field
        });
        let radius = tr!("render.caustics_radius");
        ui_kit::row(ui, radius, |ui| {
            let field = ui_kit::number_field_preserving(ui, &mut options.radius_mm, 1e-6..=1e6, 0.1, " mm");
            crate::scenario::publish_target("render:caustics:radius", field.rect);
            field
        });
        let seed = tr!("render.children.seed");
        ui_kit::row(ui, seed, |ui| {
            let field = ui_kit::number_field_preserving(ui, &mut options.seed, 0..=u32::MAX, 1.0, "");
            crate::scenario::publish_target("render:caustics:seed", field.rect);
            field
        });
        let depth = tr!("render.caustics_depth");
        ui_kit::row(ui, depth, |ui| {
            let field = ui_kit::number_field_preserving(ui, &mut options.max_depth, 1..=solidcraft_engine::render::job::MAX_PATH_DEPTH, 1.0, "");
            crate::scenario::publish_target("render:caustics:depth", field.rect);
            field
        });
    }
    ui_kit::text(ui, tr!(app, "render.caustics_help"), ui_kit::Text::Note("render.caustics_help"));
    app.render_workspace.view.dirty |= before != app.render_workspace.view.studio.caustics;
}

/// CPU has one progressive Fresnel event per film ordinal. GPU strata and its
/// nested-media flag are deliberately absent from this method's controls.
fn cpu_glass_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::text(ui, tr!(app, "render.material_cpu_optics_limits"), ui_kit::Text::Note("render.cpu_glass_limits"));
    if app.render_workspace.view.raytrace.progressive.is_none() {
        let reason = super::cpu::progressive_adoption_reason(app);
        let button = ui_kit::button(ui, tr!(app, "render.cpu_progressive_adopt"), ui_kit::Button::Enabled(reason.is_none()));
        crate::scenario::publish_target("render:cpu-glass-adopt-progressive", button.rect);
        if button.clicked()
            && let Err(error) = super::cpu::adopt_progressive(app)
        {
            app.set_status(error, true);
        }
        if let Some(reason) = reason {
            ui_kit::text(ui, &reason, ui_kit::Text::Note("render.cpu_glass_adoption_reason"));
        }
    }
    if let Some(path) = app.render_workspace.view.raytrace.path {
        ui_kit::row(ui, tr!(app, "render.cpu_path_depth"), |ui| ui_kit::text(ui, &path.max_depth.to_string(), ui_kit::Text::Inline));
    } else {
        let reason = super::cpu::path_reason(app);
        let button = ui_kit::button(ui, tr!(app, "render.cpu_glass_enable_path"), ui_kit::Button::Enabled(reason.is_none()));
        crate::scenario::publish_target("render:cpu-glass-enable-path", button.rect);
        if button.clicked() {
            app.render_workspace.view.raytrace.path = Some(Default::default());
            app.render_workspace.view.dirty = true;
        }
        if let Some(reason) = reason {
            ui_kit::text(ui, &reason, ui_kit::Text::Note("render.cpu_glass_path_reason"));
        }
    }
    ui_kit::text(ui, tr!(app, "render.cpu_path_help"), ui_kit::Text::Note("render.cpu_glass_path_help"));
}
