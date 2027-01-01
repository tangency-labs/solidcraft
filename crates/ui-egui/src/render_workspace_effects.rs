//! Shared-kit layered weathering and photographic presentation editors.
//! Output presentation edits patch the saved job; legacy master controls retain their draft.
use super::{ImageMethod, materials, setups, studio};
use crate::ui_kit::BackingTooltipExt as _;
use crate::{SolveApp, ui_kit};
use serde_json::json;
use solidcraft_engine::render::job::finishing::Finishing;
use solidcraft_engine::render::job::looks::{LookKind, LookLayer};

#[derive(Clone, Debug, Default)]
pub(super) struct View {
    pub selected_aging: usize,
    pub selected_look: usize,
    style_name: String,
    selected_style: String,
    relative_bloom: bool,
    rows: Vec<serde_json::Value>,
    pub(super) targets: Vec<materials::Target>,
    pub(super) search: String,
}
pub(super) fn note(app: &SolveApp, ui: &mut egui::Ui, key: &'static str) {
    ui_kit::text(ui, app.tr_by_id(key), ui_kit::Text::Note(key));
}
pub(super) fn number(app: &SolveApp, ui: &mut egui::Ui, key: &str, value: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, suffix: &str) {
    let response = ui_kit::row(ui, app.tr_by_id(key), |ui| ui_kit::number_field(ui, value, range, speed, suffix));
    crate::scenario::publish_target(key, response.rect);
}
fn slider(app: &SolveApp, ui: &mut egui::Ui, key: &str, value: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, suffix: &str) {
    let label = match key {
        "render.flare_strength" => "render.children.flare",
        "render.flare_threshold" | "render.bloom_threshold" => "render.children.threshold",
        "render.flare_halo" => "render.children.halo",
        "render.flare_streak" => "render.children.streak",
        "render.chromatic_offset" => "render.children.chromatic",
        "render.radial_distortion" => "render.children.distortion",
        "render.soft_focus" => "render.children.soft_focus",
        "render.sharpening" => "render.children.sharpening",
        "render.film_grain" => "render.children.grain",
        "render.post_contrast" => "render.children.contrast",
        "render.post_saturation" => "render.children.saturation",
        "render.post_vignette" => "render.children.vignette",
        "render.bloom_strength" => "render.children.strength",
        _ => key,
    };
    let mut edited = if value.is_finite() { value.clamp(*range.start(), *range.end()) } else { *range.start() };
    let response = ui_kit::row(ui, app.tr_by_id(label), |ui| {
        if key == "render.chromatic_offset" {
            ui_kit::number_field(ui, &mut edited, range, speed, suffix)
        } else {
            ui_kit::slider(ui, &mut edited, range, Default::default())
        }
    });
    if response.changed() {
        *value = edited;
    }
    crate::scenario::publish_target(key, response.rect);
}
pub(super) fn failure(app: &mut SolveApp, result: Result<(), String>) {
    if let Err(error) = result {
        app.set_status(error, true);
    }
}
pub(super) fn layer_actions(app: &SolveApp, ui: &mut egui::Ui, prefix: &str, selected: usize, length: usize) -> (i32, bool) {
    let mut movement = 0;
    let mut remove = false;
    ui.horizontal_wrapped(|ui| {
        let up = ui_kit::button(ui, tr!(app, "render.layer_up"), ui_kit::Button::Enabled(selected > 0));
        crate::scenario::publish_target(&format!("render:{prefix}-up"), up.rect);
        if up.clicked() {
            movement = -1;
        }
        let down = ui_kit::button(ui, tr!(app, "render.layer_down"), ui_kit::Button::Enabled(selected + 1 < length));
        crate::scenario::publish_target(&format!("render:{prefix}-down"), down.rect);
        if down.clicked() {
            movement = 1;
        }
        let delete = ui_kit::button(ui, tr!(app, "render.layer_remove"), ui_kit::Button::Enabled(length > 0));
        crate::scenario::publish_target(&format!("render:{prefix}-remove"), delete.rect);
        remove = delete.clicked();
    });
    (movement, remove)
}

pub(super) fn presentation_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::banner(ui, ui_kit::AssistantTone::Neutral, |ui| note(app, ui, "render.presentation_banner"));
    let enabled = app.render_workspace.view.method != ImageMethod::Raster;
    if app.render_workspace.view.method == ImageMethod::CpuRaytrace {
        note(app, ui, "render.output_presentation_limits");
    }
    ui.add_enabled_ui(enabled, |ui| presentation_editor(app, ui));
}

/// Copy only the finishing stack. The receiving shot owns its display transform and output.
fn image_adjustments(app: &SolveApp, ui: &mut egui::Ui, finish: &mut Finishing) {
    let menu = ui_kit::dropdown_menu(ui, "render_adjustments", tr!(app, "render.adjustments_menu"), |ui| {
        note(app, ui, "render.adjustments_help");
        if ui_kit::list_picker(ui, "adjustments-reset", tr!(app, "render.adjustments_reset"), false).clicked() {
            *finish = Finishing::default();
            ui.close();
        }
        let mut candidate = super::ribbon::presentation(app);
        for (name, shot) in &app.session.doc.render.setups {
            if name == &app.render_workspace.view.name {
                continue;
            }
            let Some(source) = shot.finishing() else { continue };
            candidate.finishing = source;
            let label = tr!(app, "render.adjustments_copy", name = name.as_str());
            let allowed = candidate.validate();
            let item = ui.add_enabled_ui(allowed.is_ok(), |ui| ui_kit::list_picker(ui, &format!("adjustments-copy-{name}"), &label, false)).inner;
            if let Err(error) = allowed {
                if candidate.transparent_background {
                    item.backing_on_disabled_hover_text(tr!(app, "render.adjustments_opaque"));
                } else {
                    item.backing_on_disabled_hover_text(error.to_string());
                }
            } else if item.backing_on_hover_text(label).clicked() {
                *finish = candidate.finishing;
                ui.close();
            }
        }
    });
    crate::scenario::publish_target("render:adjustments", menu.rect);
}

fn style_controls(app: &mut SolveApp, ui: &mut egui::Ui, editor: &mut View) {
    let shot = app.render_workspace.view.name.clone();
    let settings = app.session.doc.render.clone();
    let saved = settings.setups.contains_key(&shot);
    let mut edit = None;
    let button = |ui: &mut egui::Ui, label: &str, enabled| ui_kit::button(ui, label, ui_kit::Button::Enabled(enabled)).clicked();
    note(app, ui, "render.style_scope");
    if let Some(name) = settings.style_links.get(&shot) {
        ui_kit::text(ui, &tr!("render.style_linked", name = name.as_str()), ui_kit::Text::Inline);
        if button(ui, tr!(app, "render.style_detach"), true) {
            edit = Some(json!({"action":"detach"}));
        }
    }
    ui_kit::text_field(ui, &mut editor.style_name, tr!(app, "render.style_name"));
    ui_kit::checkbox(ui, tr!(app, "render.style_relative"), &mut editor.relative_bloom);
    let name = editor.style_name.trim().to_owned();
    let new = !name.is_empty() && !settings.styles.contains_key(&name);
    if !saved {
        note(app, ui, "render.style_save_shot");
    }
    if button(ui, tr!(app, "render.style_save"), new && saved) {
        edit = Some(json!({"action":"save","name":name,"relative_bloom":editor.relative_bloom}));
    }
    if !settings.styles.is_empty() {
        let label = if editor.selected_style.is_empty() { tr!(app, "render.style_pick").to_owned() } else { editor.selected_style.clone() };
        ui_kit::dropdown_menu(ui, "render_style_pick", &label, |ui| {
            for (index, key) in settings.styles.keys().enumerate() {
                if ui_kit::list_picker(ui, &format!("style-{index}"), key, key == &editor.selected_style).clicked() {
                    editor.selected_style.clone_from(key);
                    ui.close();
                }
            }
        });
    }
    let selected = editor.selected_style.clone();
    if let Some(style) = settings.styles.get(&selected) {
        if let Some(bloom) = style.finishing.bloom {
            let px = bloom.radius.to_string();
            let label = if let Some(width) = style.reference_width {
                tr!("render.style_fraction", px = &px, width = &width.to_string())
            } else {
                tr!("render.style_pixels", px = &px)
            };
            ui_kit::text(ui, &label, ui_kit::Text::Inline);
        }
        let view = &app.render_workspace.view;
        let (width, height) = (view.draft.width, view.draft.height);
        let mut candidate = super::ribbon::presentation(app);
        let valid = style.at_width(width).map_err(|e| e.to_string()).and_then(|finish| {
            candidate.finishing = finish;
            candidate.validate().map_err(|e| e.to_string())
        });
        if let Err(error) = &valid {
            ui_kit::text(ui, error, ui_kit::Text::Error("render.adjustments_opaque"));
        }
        for (link, key) in [(false, "render.style_local"), (true, "render.style_link")] {
            if button(ui, app.tr_by_id(key), saved && valid.is_ok()) {
                edit = Some(json!({"action":"apply","name":selected,"linked":link}));
            }
        }
        if button(ui, tr!(app, "render.style_duplicate"), saved && new) {
            edit = Some(json!({"action":"duplicate","source":selected,"name":name}));
        }
        if button(ui, tr!(app, "render.style_remove"), saved && !settings.style_links.values().any(|link| link == &selected)) {
            edit = Some(json!({"action":"remove","name":selected}));
        }
        let matches = studio::master_matches_view(app);
        let status = if !matches {
            "render.style_fresh"
        } else if view.studio.denoise {
            "render.style_pass"
        } else {
            "render.style_reuse"
        };
        note(app, ui, status);
        note(app, ui, "render.style_alpha");
        let ready = matches && !super::ribbon::busy(app);
        if button(ui, tr!(app, "render.style_compare"), ready && valid.is_ok()) {
            let params = json!({"job":view.completed,"style":selected,"presentation":candidate});
            let result = super::ribbon::submit_final(app, "render.result.regrade", params);
            failure(app, result);
        }
        let row =
            tr!("render.style_queue", shot = shot.as_str(), style = selected.as_str(), width = &width.to_string(), height = &height.to_string());
        if button(ui, &row, saved && valid.is_ok() && editor.rows.len() < 8) {
            editor
                .rows
                .push(json!({"shot":shot,"style":selected,"width":width,"height":height,"transparent_background":candidate.transparent_background}));
        }
    }
    if !editor.rows.is_empty() {
        for row in &editor.rows {
            let label = format!("{} · {} · {} × {}", row["shot"], row["style"], row["width"], row["height"]);
            ui_kit::text(ui, &label, ui_kit::Text::Inline);
        }
        if button(ui, tr!(app, "render.style_clear"), true) {
            editor.rows.clear();
        } else if button(ui, tr!(app, "render.style_run"), !super::ribbon::busy(app)) {
            let result = super::ribbon::submit_final(app, "render.batch", json!({"style_outputs":editor.rows}));
            failure(app, result);
        }
    }
    if let Some(operation) = edit {
        let action = operation["action"].as_str().unwrap_or_default();
        match app.run("render.settings.set", json!({"name":shot,"set":{},"style":operation})) {
            Ok(_) => match action {
                "save" | "duplicate" => {
                    editor.selected_style = name;
                    editor.style_name.clear();
                }
                "remove" => editor.selected_style.clear(),
                "apply" => {
                    // Preserve in-progress camera, lighting and material edits.
                    if let Some(setup) = app.session.doc.render.setups.get(&shot)
                        && let Some(finish) = setup.finishing()
                    {
                        app.render_workspace.view.studio.finishing = finish;
                    }
                }
                _ => {}
            },
            Err(error) => app.set_status(error, true),
        }
    }
}

fn presentation_editor(app: &mut SolveApp, ui: &mut egui::Ui) {
    let presentation_before = super::ribbon::presentation(app);
    let before = presentation_before.finishing;
    let mut finish = before;
    image_adjustments(app, ui, &mut finish);
    let title = tr!(app, "render.children.tone").to_string();
    ui_kit::section(ui, "render_effects_tone", &title, true, |ui| {
        let mut selected = usize::from(app.render_workspace.view.studio.tone_map == solidcraft_engine::render::job::ToneMap::AcesFitted);
        let response = ui.scope(|ui| {
            ui_kit::row(ui, tr!(app, "render.studio_tone_map"), |ui| {
                if ui_kit::segmented(
                    ui,
                    &mut selected,
                    &["Reinhard", "ACES fitted"],
                    ui_kit::Segments { compact: true, targets: &["render:tone:reinhard", "render:tone:aces"], ..Default::default() },
                ) {
                    app.render_workspace.view.studio.tone_map = if selected == 0 {
                        solidcraft_engine::render::job::ToneMap::Reinhard
                    } else {
                        solidcraft_engine::render::job::ToneMap::AcesFitted
                    };
                }
            });
        });
        crate::scenario::publish_target("render:tone-map", response.response.rect);
        super::quality::denoise_controls(app, ui);
    });
    let mut editor = std::mem::take(&mut app.render_workspace.view.inspector.effects);
    let title = tr!(app, "render.style_title").to_string();
    ui_kit::section(ui, "render_styles", &title, false, |ui| style_controls(app, ui, &mut editor));
    let title = tr!(app, "render.children.looks").to_string();
    ui_kit::section(ui, "render_creative_looks", &title, true, |ui| {
        let add = ui_kit::dropdown_menu(ui, "render_look_add", tr!(app, "render.look_add"), |ui| {
            for (index, kind) in LookKind::ALL.into_iter().enumerate() {
                if ui_kit::list_picker(ui, &format!("look-add-{index}"), app.tr_by_id(kind.key()), false).clicked() {
                    match finish.looks.push(LookLayer { kind, ..Default::default() }) {
                        Ok(()) => editor.selected_look = finish.looks.len() - 1,
                        Err(error) => app.set_status(error.to_string(), true),
                    }
                    ui.close();
                }
            }
        });
        crate::scenario::publish_target("render:look-add", add.rect);
        editor.selected_look = editor.selected_look.min(finish.looks.len().saturating_sub(1));
        let (movement, remove) = layer_actions(app, ui, "look", editor.selected_look, finish.looks.len());
        if !finish.looks.is_empty() {
            if remove {
                failure(app, finish.looks.remove(editor.selected_look).map_err(|e| e.to_string()));
                editor.selected_look = editor.selected_look.min(finish.looks.len().saturating_sub(1));
            } else if movement != 0 {
                let next = if movement < 0 { editor.selected_look.saturating_sub(1) } else { editor.selected_look + 1 };
                failure(app, finish.looks.move_layer(editor.selected_look, next).map_err(|e| e.to_string()));
                editor.selected_look = next;
            }
        }
        for index in 0..finish.looks.len() {
            if let Some(layer) = finish.looks.get(index) {
                let label = format!("{} · {}", index + 1, app.tr_by_id(layer.kind.key()));
                let response = ui_kit::list_picker(ui, &format!("look-layer-{index}"), &label, index == editor.selected_look);
                crate::scenario::publish_target(&format!("render:look-layer:{index}"), response.rect);
                if response.clicked() {
                    editor.selected_look = index;
                }
            }
        }
        if finish.looks.is_empty() {
            note(app, ui, "render.children.add_look_reason");
            ui.add_enabled_ui(false, |ui| {
                let mut enabled = true;
                let mut strength = 1.0;
                ui_kit::checkbox(ui, tr!(app, "render.layer_enabled"), &mut enabled);
                slider(app, ui, "render.look_strength", &mut strength, 0.0..=1.0, 0.01, "");
            });
        }
        if let Some(layer) = finish.looks.get_mut(editor.selected_look) {
            let response = ui_kit::checkbox(ui, tr!(app, "render.layer_enabled"), &mut layer.enabled);
            crate::scenario::publish_target("render:look-enabled", response.rect);
            slider(app, ui, "render.look_strength", &mut layer.strength, 0.0..=1.0, 0.01, "");
        }
    });
    let title = tr!(app, "render.children.lens_effects").to_string();
    ui_kit::section(ui, "render_photographic_effects", &title, true, |ui| {
        let photo = &mut finish.photographic;
        for key in [
            "render.flare_strength",
            "render.flare_threshold",
            "render.flare_halo",
            "render.flare_streak",
            "render.chromatic_offset",
            "render.radial_distortion",
            "render.soft_focus",
            "render.sharpening",
            "render.film_grain",
        ] {
            let (field, range, speed, suffix) = match key {
                "render.flare_strength" => (&mut photo.flare.strength, 0.0..=2.0, 0.01, ""),
                "render.flare_threshold" => (&mut photo.flare.threshold, 0.001..=1e6, 0.05, ""),
                "render.flare_halo" => (&mut photo.flare.halo, 0.0..=2.0, 0.01, ""),
                "render.flare_streak" => (&mut photo.flare.streak, 0.0..=2.0, 0.01, ""),
                "render.chromatic_offset" => (&mut photo.chromatic_pixels, 0.0..=12.0, 0.1, " px"),
                "render.radial_distortion" => (&mut photo.radial_distortion, -0.3..=0.3, 0.005, ""),
                "render.soft_focus" => (&mut photo.soft_focus, 0.0..=1.0, 0.01, ""),
                "render.sharpening" => (&mut photo.sharpening, 0.0..=1.0, 0.01, ""),
                _ => (&mut photo.grain, 0.0..=0.15, 0.001, ""),
            };
            slider(app, ui, key, field, range, speed, suffix);
            if key == "render.flare_streak" {
                let response =
                    ui_kit::row(ui, tr!(app, "render.children.ghosts"), |ui| ui_kit::number_field(ui, &mut photo.flare.ghosts, 0..=4, 1.0, ""));
                crate::scenario::publish_target("render:flare-ghosts", response.rect);
            }
        }
        let response = ui_kit::row(ui, tr!(app, "render.effects_seed"), |ui| ui_kit::number_field(ui, &mut photo.seed, 0..=u32::MAX, 1.0, ""));
        crate::scenario::publish_target("render:photo-seed", response.rect);
        note(app, ui, "render.lens_effects_help");
        if ui_kit::button(ui, tr!(app, "render.effects_reset_lens"), ui_kit::Button::Normal).clicked() {
            *photo = Default::default();
        }
    });
    let title = tr!(app, "render.children.finishing").to_string();
    ui_kit::section(ui, "render_effects_finishing", &title, true, |ui| {
        studio::vector(ui, tr!(app, "render.children.rgb_gain"), &mut finish.rgb_gain, 0.1..=8.0, 0.01);
        slider(app, ui, "render.post_contrast", &mut finish.contrast, 0.25..=4.0, 0.01, "");
        slider(app, ui, "render.post_saturation", &mut finish.saturation, 0.0..=2.0, 0.01, "");
        slider(app, ui, "render.post_vignette", &mut finish.vignette, 0.0..=1.0, 0.01, "");
        let mut bloom = finish.bloom.unwrap_or(solidcraft_engine::render::job::bloom::Bloom { strength: 0.15, ..Default::default() });
        let mut enabled = finish.bloom.is_some();
        let response = ui_kit::checkbox(ui, tr!(app, "render.children.bloom"), &mut enabled);
        crate::scenario::publish_target("render:bloom-enable", response.rect);
        if !enabled {
            note(app, ui, "render.children.enable_bloom");
        }
        ui.add_enabled_ui(enabled, |ui| {
            slider(app, ui, "render.bloom_strength", &mut bloom.strength, 0.0..=2.0, 0.01, "");
            slider(app, ui, "render.bloom_threshold", &mut bloom.threshold, 0.0..=1e6, 0.05, "");
            let response = ui_kit::row(ui, tr!(app, "render.children.radius"), |ui| ui_kit::number_field(ui, &mut bloom.radius, 1..=64, 1.0, " px"));
            crate::scenario::publish_target("render.bloom_radius", response.rect);
        });
        finish.bloom = enabled.then_some(bloom);
        if app.render_workspace.view.transparent && enabled {
            note(app, ui, "render.bloom_opaque");
        }
        let response = ui_kit::button(ui, tr!(app, "render.children.reset_finishing"), ui_kit::Button::Normal);
        crate::scenario::publish_target("render:post-reset", response.rect);
        if response.clicked() {
            finish.rgb_gain = [1.0; 3];
            finish.contrast = 1.0;
            finish.saturation = 1.0;
            finish.vignette = 0.0;
            finish.bloom = None;
        }
    });
    if before != finish {
        app.render_workspace.view.studio.finishing = finish;
        app.render_workspace.view.dirty = true;
    }
    app.render_workspace.view.inspector.effects = editor;
    let title = tr!(app, "render.children.regrade").to_string();
    ui_kit::section(ui, "render_effects_regrade", &title, true, |ui| studio::regrade_action(app, ui));
    app.render_workspace.view.dirty |= presentation_before != super::ribbon::presentation(app);
}

/// Output edits save one numerical job patch; merely revealing Effects is read-only.
/// Both the legacy page and the Browser child use this command-backed editor.
pub(super) fn output_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let before_setup = setups::draft(app);
    let before = app.render_workspace.view.studio.clone();
    let dirty = app.render_workspace.view.dirty;
    presentation_controls(app, ui);
    let after = &app.render_workspace.view.studio;
    if (before.finishing, before.tone_map, before.denoise, before.linear_exr, before.denoise_settings, before.denoise_diagnostics)
        == (after.finishing, after.tone_map, after.denoise, after.linear_exr, after.denoise_settings, after.denoise_diagnostics)
    {
        return;
    }
    let result = before_setup.and_then(|setup| setups::persist_editor(app, &setup));
    if let Err(error) = result {
        app.render_workspace.view.studio = before;
        app.render_workspace.view.dirty = dirty;
        app.set_status(error, true);
    }
}
