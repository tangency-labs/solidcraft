//! Explicit, editable examples in the body editor. Only resolved optical numbers
//! belong to the shot. Neither a material name nor its display alpha is a measurement.
use super::{Binding, Boundary, Glass, SolveApp, Transmission, Vec3, note, ui_kit};
use crate::render_workspace::ImageMethod;
use solidcraft_engine::render::{glass_model::GlassModel, transmission::fresnel};

const SHEET: &str = "render.optical.sheet";
const FROST: &str = "render.optical.frost";
const TINT: &str = "render.optical.tint";
const PLASTIC: &str = "render.optical.plastic";
const VESSEL: &str = "render.optical.vessel";
const LIQUID: &str = "render.optical.liquid";
const EXAMPLES: [&str; 6] = [SHEET, FROST, TINT, PLASTIC, VESSEL, LIQUID];

pub(super) fn label(key: &str) -> Option<&'static str> {
    EXAMPLES.into_iter().find(|k| *k == key)
}

fn example(key: &'static str) -> Result<Glass, String> {
    let mut glass = match key {
        SHEET => Glass::recipe("starter.glass.thin-clear")?,
        TINT => Glass::recipe("starter.glass.amber-tint")?,
        VESSEL => Glass::recipe("starter.glass.clear-soda-lime")?,
        // The roughness and tinted lens example are illustrative inputs from #45656.
        FROST => Glass { model: Some(GlassModel { roughness: 0.15, ..Default::default() }), ..Glass::recipe("starter.glass.low-iron-clear")? },
        PLASTIC => Glass { ior: 1.51, absorption: [0.010, 0.003, 0.001], ..Glass::default() },
        // Lossless reference medium from render's dielectric_oracle_tests, not a water specification.
        LIQUID => Glass { ior: 1.33, ..Glass::default() },
        _ => return Err(tr!("render.error_glass_recipe").into()),
    };
    glass.recipe = Some(key);
    Ok(glass)
}

pub(super) fn target_reason(app: &SolveApp, binding: &Binding, boundary: Boundary) -> Option<&'static str> {
    let Some(target) = &binding.target.stable_target else { return Some("render.material_target_missing") };
    let view = &app.render_workspace.view;
    if view.draft.coats.iter().any(|c| &c.target == target) || view.draft.surfaces.iter().any(|s| &s.target == target) {
        return Some("render.material_glass_exclusive");
    }
    if view.method == ImageMethod::CpuRaytrace && view.raytrace.path.is_none() && !view.draft.surfaces.is_empty() {
        return Some("render.cpu_glass_enable_path");
    }
    let state = app.session.model.state();
    let Some(body) = state.body(&target.definition) else { return Some("render.material_target_missing") };
    (boundary != Boundary::Thin && !body.is_closed()).then_some("render.optical.open")
}

pub(super) fn medium_reason(app: &SolveApp, glass: &Glass) -> Option<&'static str> {
    let view = &app.render_workspace.view;
    if view.method == ImageMethod::GpuRaytrace && glass.recipe == Some(LIQUID) && !view.studio.nested_media {
        return Some("render.optical.nesting");
    }
    if view.method == ImageMethod::CpuRaytrace && view.raytrace.path.is_none() && matches!(glass.recipe, Some(VESSEL | LIQUID)) {
        return Some("render.material_cpu_optics_limits");
    }
    None
}

fn unavailable(app: &SolveApp, binding: &Binding, key: &str) -> Option<&'static str> {
    let view = &app.render_workspace.view;
    if view.method == ImageMethod::Raster {
        return Some("render.material_raytrace_required");
    }
    if !binding.current(app) {
        return Some("render.material_revalidate_needed");
    }
    if binding.maps_enabled || binding.coat_enabled || binding.saved_coat_source.is_some() {
        return Some("render.material_glass_exclusive");
    }
    let thin = key == SHEET;
    if let Some(reason) = target_reason(app, binding, if thin { Boundary::Thin } else { Boundary::Closed }) {
        return Some(reason);
    }
    if view.method == ImageMethod::CpuRaytrace && view.raytrace.path.is_none() && matches!(key, FROST | VESSEL | LIQUID) {
        return Some("render.material_cpu_optics_limits");
    }
    if view.method == ImageMethod::GpuRaytrace {
        if key == LIQUID && !view.studio.nested_media {
            return Some("render.optical.nesting");
        }
        if thin && view.studio.nested_media {
            return Some("render.nested_help");
        }
    }
    None
}

pub(in crate::render_workspace) fn choose(app: &SolveApp, binding: &mut Binding, key: &'static str) -> Result<(), String> {
    if let Some(reason) = unavailable(app, binding, key) {
        return Err(app.tr_by_id(reason).to_owned());
    }
    binding.glass = example(key)?;
    binding.enabled = true;
    binding.glass_enabled = true;
    Ok(())
}

pub(super) fn picker(app: &mut SolveApp, ui: &mut egui::Ui, binding: &mut Binding) {
    if let Some(target) = &binding.target.stable_target {
        let material = app.session.doc.resolved_body_material(&target.definition);
        let mut line = format!("{} · {}", app.render_workspace.view.name, binding.target.name);
        if let Some(value) = material {
            line.push_str(" · ");
            line.push_str(value);
        }
        ui_kit::text(ui, &line, ui_kit::Text::Note("render:optical:source"));
    }
    note(app, ui, "render.optical.assumptions");
    let title = tr!(app, "render.optical.examples").to_owned();
    let menu = ui_kit::dropdown_menu(ui, "render_optical_examples", &title, |ui| {
        for key in EXAMPLES {
            let reason = unavailable(app, binding, key);
            let row =
                ui.add_enabled_ui(reason.is_none(), |ui| ui_kit::list_picker(ui, key, app.tr_by_id(key), binding.glass.recipe == Some(key))).inner;
            crate::scenario::publish_target(key, row.rect);
            if let Some(reason) = reason {
                note(app, ui, reason);
            } else if row.clicked() {
                match choose(app, binding, key) {
                    Ok(()) => ui.close(),
                    Err(error) => app.set_status(error, true),
                }
            }
        }
    });
    crate::scenario::publish_target("render:optical:examples", menu.rect);
}

pub(in crate::render_workspace) fn comparison(glass: &Glass) -> Option<([Vec3; 2], f64)> {
    let [r, g, b] = glass.absorption;
    let medium = Transmission::new(Vec3::new(r, g, b), None).ok()?;
    // The comparison isolates bulk absorption. Report the single smooth,
    // uncoated interface in air separately, even for an edited rough model.
    let reflection = fresnel(1.0, 1.0, glass.ior).ok()?.reflectance();
    Some(([medium.attenuation(5.0).ok()?, medium.attenuation(10.0).ok()?], reflection))
}

pub(super) fn preview(app: &SolveApp, ui: &mut egui::Ui, binding: &Binding) {
    if !binding.glass_enabled {
        return;
    }
    let view = &app.render_workspace.view;
    note(app, ui, "render.optical.paths");
    if let Some(([five, ten], reflection)) = comparison(&binding.glass) {
        note(app, ui, "render.optical.absorption");
        for (mm, rgb) in [(5, five), (10, ten)] {
            let values = format!("{mm} mm · {:.5} · {:.5} · {:.5}", rgb.x, rgb.y, rgb.z);
            ui_kit::text(ui, &values, ui_kit::Text::Inline);
        }
        let value = format!("{:.3}%", reflection * 100.0);
        ui_kit::text(ui, &tr!(app, "render.optical.interface", value = &value), ui_kit::Text::Note("render.optical.interface"));
    }
    if view.method == ImageMethod::GpuRaytrace {
        note(app, ui, if view.studio.nested_media { "render.nested_help" } else { "render.check_glass_gpu" });
    }
    if matches!(binding.glass.recipe, Some(VESSEL | LIQUID))
        || view.draft.optics.iter().any(|o| Some(&o.target) != binding.target.stable_target.as_ref())
    {
        note(app, ui, "render.optical.contact");
    }
    if let Some(reason) = binding.optics_save_reason(app) {
        note(app, ui, reason);
    }
}
