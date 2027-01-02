//! Output, sampling, checks and shared Render editor adapters.
//! Unsupported backend capabilities remain visible with a reason.
use super::{ImageMethod, cpu, library, materials, setups, studio};
use crate::ui_kit::BackingTooltipExt as _;
use crate::{SolveApp, ui_kit};
use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use std::sync::{Arc, Weak};

#[path = "render_ui/appearance.rs"]
pub(super) mod selection_appearance;

#[derive(Clone, Debug, Default)]
pub(super) struct View {
    pub effects: super::effects::View,
    pub hidden: bool,
    reveal: Option<&'static str>,
    pending: Option<Pending>,
    pub checked: Option<Review>,
    quality_plans: Option<[Result<Value, String>; 3]>,
    quality_source: Option<QualitySource>,
    scene_info: Option<Review>,
    selection_appearance: selection_appearance::View,
    pub(super) resolution: Resolution,
}
/// Editor-only coupling. The fixed rational anchor prevents repeated rounded
/// edits drifting; external preset/shot changes deliberately establish a new anchor.
#[derive(Clone, Debug, Default)]
pub(super) struct Resolution {
    locked: bool,
    pub(super) custom: bool,
    anchor: Option<[u32; 2]>,
    observed: Option<[u32; 2]>,
    rejected: bool,
}
impl Resolution {
    fn observe(&mut self, size: [u32; 2]) {
        if self.observed != Some(size) {
            self.anchor = (size[0] > 0 && size[1] > 0).then_some(size);
            self.observed = Some(size);
            self.rejected = false;
        }
    }
    fn edit(&mut self, before: [u32; 2], axis: usize, value: u32, maximum: u32) -> Option<[u32; 2]> {
        self.observe(before);
        let mut candidate = before;
        *candidate.get_mut(axis)? = value;
        if value == 0 || value > maximum {
            self.rejected = true;
            return None;
        }
        if self.locked {
            let Some(anchor) = self.anchor else {
                self.rejected = true;
                return None;
            };
            let Some(other) = 1usize.checked_sub(axis) else {
                self.rejected = true;
                return None;
            };
            let denominator = u64::from(*anchor.get(axis)?);
            let numerator = u64::from(value).checked_mul(u64::from(*anchor.get(other)?))?;
            let paired = numerator.checked_add(denominator / 2)?.checked_div(denominator)?;
            if paired == 0 || paired > u64::from(maximum) {
                self.rejected = true;
                return None;
            }
            *candidate.get_mut(other)? = u32::try_from(paired).ok()?;
        } else {
            self.anchor = (candidate[0] > 0 && candidate[1] > 0).then_some(candidate);
        }
        self.observed = Some(candidate);
        self.rejected = false;
        Some(candidate)
    }
}

#[derive(Clone, Debug)]
struct Pending {
    action: PendingAction,
    document: Weak<Document>,
    revision: u64,
}
#[derive(Clone, Debug)]
enum PendingAction {
    Switch(String),
    ManageShot { name: String, command: String },
    Remove(String),
}
#[derive(Clone, Debug)]
pub(super) struct Review {
    request: Value,
    reply: Value,
    revision: u64,
    document: Weak<Document>,
}
impl Review {
    fn current(&self, app: &SolveApp) -> bool {
        self.revision == app.session.revision && Weak::ptr_eq(&self.document, &Arc::downgrade(&app.session.doc))
    }
}
pub(super) fn record_check(app: &mut SolveApp, request: &Value, reply: &Value) {
    app.render_workspace.view.inspector.checked =
        Some(Review { request: request.clone(), reply: reply.clone(), revision: app.session.revision, document: Arc::downgrade(&app.session.doc) });
}

pub(super) fn switch_shot(app: &mut SolveApp, name: String) {
    setups::refresh_dirty(app);
    request_action(app, PendingAction::Switch(name));
}

pub(super) fn shot_row_action(app: &mut SolveApp, name: String, command: &str) {
    setups::refresh_dirty(app);
    if command == "render.shot.remove" {
        request_action(app, PendingAction::Remove(name));
    } else {
        request_action(app, PendingAction::ManageShot { name, command: command.into() });
    }
}

fn request_action(app: &mut SolveApp, action: PendingAction) {
    // Editor focus is separate from activation. With the saved camera already in
    // place (or in compatibility mode), focusing the active shot keeps its draft.
    if let PendingAction::Switch(name) = &action
        && *name == app.render_workspace.view.name
        && (app.preferences.render_legacy_image_defaults || app.session.doc.render.setups.get(name).is_none_or(|setup| setup.camera == app.cam))
    {
        super::selection_editor(app, &super::RenderSelection::Shot(name.clone()));
        return;
    }
    setups::refresh_dirty(app);
    let replaces_draft = match &action {
        PendingAction::Switch(_) => true,
        PendingAction::ManageShot { name, .. } => *name != app.render_workspace.view.name,
        PendingAction::Remove(_) => false,
    };
    if (replaces_draft && app.render_workspace.view.dirty) || matches!(&action, PendingAction::Remove(_)) {
        app.render_workspace.view.inspector.pending =
            Some(Pending { action, document: Arc::downgrade(&app.session.doc), revision: app.session.revision });
    } else if let Err(error) = perform_action(app, action) {
        app.set_status(error, true);
    }
}
/// Explicit tree/strip activation restores the complete saved camera. Numeric reloads,
/// external edits and Undo keep using the camera-neutral setup adapter.
pub(super) fn activate_saved_shot(app: &mut SolveApp, name: String) -> Result<(), String> {
    if !app.preferences.render_legacy_image_defaults {
        // The command validates the saved setup before any active draft is replaced.
        restore_saved_camera(app, &name)?;
    }
    app.render_workspace.view.name = name;
    setups::load(app);
    Ok(())
}

fn perform_action(app: &mut SolveApp, action: PendingAction) -> Result<(), String> {
    match action {
        PendingAction::Switch(name) => {
            activate_saved_shot(app, name.clone())?;
            super::selection_editor(app, &super::RenderSelection::Shot(name));
        }
        PendingAction::ManageShot { name, command } => {
            if name != app.render_workspace.view.name {
                app.render_workspace.view.name = name;
                setups::load(app);
            }
            // The existing manager owns name validation and command execution.
            app.start(&command);
        }
        PendingAction::Remove(name) => {
            app.run("render.shot.remove", json!({"name":name,"expected_revision":app.session.revision}))?;
            if name == app.render_workspace.view.name {
                app.render_workspace.view.name = app.session.doc.render.setups.keys().next().cloned().unwrap_or_else(|| "Studio".into());
                setups::load(app);
            }
            if matches!(&app.render_workspace.view.selection, super::RenderSelection::Shot(selected) if selected == &name) {
                app.run("view.render_select", json!({"kind":"nothing"}))?;
            }
        }
    }
    Ok(())
}
pub(super) fn confirmation(app: &mut SolveApp, ctx: &egui::Context) {
    super::shots::confirmation(app, ctx);
    materials::confirmation(app, ctx);
    super::light::confirmation(app, ctx);
    let Some(pending) = app.render_workspace.view.inspector.pending.clone() else { return };
    if pending.revision != app.session.revision || !Weak::ptr_eq(&pending.document, &Arc::downgrade(&app.session.doc)) {
        app.render_workspace.view.inspector.pending = None;
        app.set_status(tr!(app, "render.review_stale").to_string(), true);
        return;
    }
    let removing = matches!(&pending.action, PendingAction::Remove(_));
    let title = (if removing { tr!(app, "render.shot_remove_title") } else { tr!(app, "render.draft_confirm_title") }).to_string();
    let keep = (if removing { tr!(app, "render.stage_panels.keep") } else { tr!(app, "render.keep_editing") }).to_string();
    let primary = (if removing { tr!(app, "render.stage_panels.remove_shot") } else { tr!(app, "render.save_continue") }).to_string();
    let discard = tr!(app, "render.discard_continue").to_string();
    let message = (if removing { tr!(app, "render.shot_remove_help") } else { tr!(app, "render.draft_confirm_help") }).to_string();
    let mut confirm = ui_kit::Confirm::new(egui::Id::unique("render_pending_shot"), if removing { "delete" } else { "save" }, &title)
        .tone(if removing { ui_kit::Tone::Danger } else { ui_kit::Tone::Warning })
        .actions(&primary, &keep, (!removing).then_some(discard.as_str()))
        .selected(ui_kit::Action::Cancel);
    // Reserve room for all three translated choices. Window::surface
    // caps the card at the available viewport width.
    if !removing {
        confirm.window = confirm.window.cards(2.5);
    }
    let (closed, answer) = confirm.show(ctx, removing || setups::snapshot(app).is_ok(), |ui| {
        ui_kit::text(ui, &message, ui_kit::Text::Report("render-pending-shot", false));
    });
    if closed || answer == ui_kit::Action::Cancel {
        app.render_workspace.view.inspector.pending = None;
        return;
    }
    if answer == ui_kit::Action::None {
        return;
    }
    if answer == ui_kit::Action::Ok
        && !removing
        && let Err(error) = setups::save(app)
    {
        app.set_status(error, true);
        return;
    }
    app.render_workspace.view.inspector.pending = None;
    if let Err(error) = perform_action(app, pending.action) {
        app.set_status(error, true);
    }
}
fn browse_button(app: &mut SolveApp, ui: &mut egui::Ui, kind: &str, key: &str) {
    if ui_kit::button(ui, app.tr_by_id(key), ui_kit::Button::Normal).clicked() {
        library::open_category(app, kind);
    }
}
/// All visible batch entry points share readiness and the captured, live-draining action.
fn all_shots_button(app: &mut SolveApp, ui: &mut egui::Ui, label: &str, target: &str) -> Option<String> {
    let ready = super::ribbon::action_ready(app, "render.batch");
    let button = ui_kit::button(ui, label, ui_kit::Button::Enabled(ready.is_ok()));
    let button = if let Err(reason) = &ready { button.backing_on_disabled_hover_text(reason) } else { button };
    crate::scenario::publish_target(target, button.rect);
    if button.clicked()
        && let Err(error) = super::ribbon::perform_job(app, "render.batch")
    {
        app.set_status(error, true);
    }
    ready.err()
}
fn batch_explanation(app: &SolveApp, ui: &mut egui::Ui, reason: Option<&str>) {
    if let Some(reason) = reason {
        ui_kit::text(ui, reason, ui_kit::Text::Note("render:batch:reason"));
    }
    ui_kit::text(ui, tr!(app, "render.batch_current_settings_help"), ui_kit::Text::Note("render.batch_current_settings_help"));
}

const QUICK_ENVIRONMENTS: &[(&str, &str, &str)] = &[
    ("studio", "render.quick_environment_studio", "NATIVE-STUDIO-001"),
    ("workbench", "render.quick_environment_workbench", "NATIVE-STUDIO-006"),
    ("dark", "render.quick_environment_dark", "NATIVE-STUDIO-005"),
    ("overcast", "render.quick_environment_overcast", "NATIVE-STUDIO-017"),
];

fn quick_setup(app: &mut SolveApp, ui: &mut egui::Ui) {
    let title = tr!(app, "render.quick_setup").to_string();
    ui_kit::section(ui, "render_quick_setup", &title, true, |ui| {
        ui_kit::text(ui, tr!(app, "render.quick_environment_help"), ui_kit::Text::Note("render.quick_environment_help"));
        let scene_disabled = (app.render_workspace.view.method == ImageMethod::Raster).then(|| tr!(app, "render.method_limit_raster").to_string());
        ui_kit::catalog_scope(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for &(key, label, id) in QUICK_ENVIRONMENTS {
                    let target = format!("render:quick:environment:{key}");
                    let response =
                        ui.add_enabled(scene_disabled.is_none(), |ui: &mut egui::Ui| ui_kit::choice_chip(ui, &target, app.tr_by_id(label), false));
                    if let Some(reason) = &scene_disabled {
                        response.clone().backing_on_disabled_hover_text(reason);
                    }
                    crate::scenario::publish_target(&target, response.rect);
                    if response.clicked()
                        && let Err(error) = review_scene(app, id)
                    {
                        app.set_status(error, true);
                    }
                }
            });
        });
        if let Some(reason) = &scene_disabled {
            ui_kit::text(ui, reason, ui_kit::Text::Note("render:quick:environment:unavailable"));
        }
        prepare_quality_choices(app);
        let selected = quality_selection_with_size(app, false);
        ui_kit::text(ui, tr!(app, "render.quick_quality_help"), ui_kit::Text::Note("render.quick_quality_help"));
        ui_kit::catalog_scope(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (index, (key, label)) in [
                    ("quick", "render.quick_quality_quick"),
                    ("standard", "render.quick_quality_standard"),
                    ("final", "render.quick_quality_final"),
                    ("custom", "render.quality_custom"),
                ]
                .into_iter()
                .enumerate()
                {
                    let target = format!("render:quick:quality:{key}");
                    let reason = quality_reason(app, index);
                    let response = ui
                        .add_enabled(reason.is_none(), |ui: &mut egui::Ui| ui_kit::choice_chip(ui, &target, app.tr_by_id(label), selected == index));
                    crate::scenario::publish_target(&target, response.rect);
                    if let Some(reason) = reason {
                        response.clone().backing_on_disabled_hover_text(reason);
                    }
                    if response.clicked()
                        && let Err(error) = choose_quality_with_size(app, index, false)
                    {
                        app.set_status(error, true);
                    }
                }
            });
        });
        penumbra_quality_notice(app, ui);
        if let Some(reason) = quality_reason(app, 0) {
            ui_kit::text(ui, reason, ui_kit::Text::Note("render:quick:quality:unavailable"));
        }
        let title = tr!(app, "render.quick_resolution").to_string();
        ui_kit::section(ui, "render_quick_resolution_section", &title, true, |ui| quick_resolution(app, ui));
    });
}

pub(super) fn scene_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::text(ui, tr!(app, "render.scene_preserves_design"), ui_kit::Text::Note("render.scene_preserves_design"));
    let label = tr!(app, "render.children.method").to_string();
    ui_kit::row(ui, &label, |ui| super::method_dropdown(app, ui));
    gpu_status(app, ui);
    quick_setup(app, ui);
    let title = tr!(app, "render.scene_stages").to_string();
    ui_kit::section(ui, "render_scene_stages", &title, true, |ui| {
        let view = &app.render_workspace.view;
        let overrides = app.session.doc.render.setups.get(&view.name).map_or(0, |s| s.optics.len().saturating_add(s.surfaces.len()));
        let looks = super::scene::groups(app).iter().filter(|g| g.look.is_some()).count();
        let look = tr!("render.scene_look_summary", looks = &looks.to_string(), overrides = &overrides.to_string());
        let light = tr!(
            "render.scene_light_summary",
            environment = &super::scene::environment(app).0,
            lights = &super::scene::light_types(app).len().to_string()
        );
        let lens = if app.cam.fov > 0.0 { format!("{:.0}°", app.cam.fov.to_degrees()) } else { tr!(app, "render.stage_orthographic").to_string() };
        let aspect = super::shot::aspect_label(app, &view.draft);
        let frame = format!("{} · {lens} · {aspect}", view.name);
        let format = studio::export_format_label(app);
        let output = format!("{} × {} · {format} · {}", view.draft.width, view.draft.height, app.tr_by_id(super::method_label(app)));
        for (stage, summary, icon) in [
            (super::Stage::Look, look, "appearance"),
            (super::Stage::Light, light, "environment_map"),
            (super::Stage::Frame, frame, "camera"),
            (super::Stage::Output, output, "export"),
        ] {
            let response = ui_kit::tree_row(
                ui,
                ui.scope_id().with(("scene_stage", stage.key())),
                &ui_kit::Row { compact: true, label: app.tr_by_id(stage.label()), secondary: &summary, icon, ..Default::default() },
            );
            if let Some(rect) = response.rect {
                crate::scenario::publish_target(&format!("render:scene:{}", stage.key()), rect);
            }
            if response.clicked {
                scene_stage(app, stage);
            }
        }
    });
    let title = tr!(app, "render.scene_ready").to_string();
    ui_kit::section(ui, "render_scene_ready", &title, true, |ui| {
        let state = match &app.render_workspace.view.inspector.checked {
            Some(check) if check.current(app) && super::image_params(app).as_ref().ok() == Some(&check.request) => {
                tr!("render.scene_check_passed", notes = &check.reply.get("warnings").and_then(Value::as_array).map_or(0, Vec::len).to_string())
            }
            Some(_) => tr!(app, "render.scene_check_stale").to_string(),
            None => tr!(app, "render.scene_check_unchecked").to_string(),
        };
        ui.horizontal_wrapped(|ui| {
            ui_kit::text(ui, &state, ui_kit::Text::Inline);
            let response = ui_kit::button(ui, tr!(app, "render.scene_open_check"), ui_kit::Button::Normal);
            crate::scenario::publish_target("render:scene:open-check", response.rect);
            if response.clicked() {
                app.start("render.status");
            }
        });
        if app.render_workspace.view.method == ImageMethod::GpuRaytrace && !matches!(super::selected_path_host(app), super::PathHost::Ready(_)) {
            gpu_status(app, ui);
        } else {
            let state = super::ribbon::action_ready(app, "render.start");
            let text = state.err().unwrap_or_else(|| tr!("render.scene_renderer_ready", renderer = app.tr_by_id(super::method_label(app))));
            ui_kit::text(ui, &text, ui_kit::Text::Note("render:scene:renderer"));
        }
        ui.horizontal_wrapped(|ui| {
            for (id, label, command, primary) in
                [("check", "render.scene_check_now", "render.preflight", false), ("render", "render.frame_render_shot", "render.start", true)]
            {
                let ready = super::ribbon::action_ready(app, command);
                let response = ui_kit::icon_label_action(ui, app.tr_by_id(label), None, ready.is_ok(), primary);
                crate::scenario::publish_target(&format!("render:scene:{id}"), response.rect);
                if let Err(reason) = ready {
                    response.clone().backing_on_disabled_hover_text(reason);
                }
                if response.clicked()
                    && let Err(error) = super::ribbon::perform_job(app, command)
                {
                    app.set_status(error, true);
                }
            }
        });
        let label = tr!("render.scene_all_shots", count = &app.session.doc.render.setups.len().to_string());
        let reason = all_shots_button(app, ui, &label, "render:scene:all-shots");
        batch_explanation(app, ui, reason.as_deref());
    });
    let title = tr!(app, "render.scene_reminders").to_string();
    ui_kit::section(ui, "render_scene_reminders", &title, true, |ui| {
        ui_kit::text(ui, tr!(app, "render.scene_reminder"), ui_kit::Text::Note("render.scene_reminder"));
    });
}

fn scene_stage(app: &mut SolveApp, stage: super::Stage) {
    let name = app.render_workspace.view.name.clone();
    let _ = app.run("view.render_stage", json!({"stage":stage.key()}));
    let params = match stage {
        super::Stage::Look => json!({"kind":"nothing"}),
        super::Stage::Light => json!({"kind":"environment"}),
        super::Stage::Frame if app.session.doc.render.setups.contains_key(&name) => json!({"kind":"shot","id":name}),
        super::Stage::Frame => json!({"kind":"nothing"}),
        super::Stage::Output => json!({"kind":"output"}),
    };
    let _ = app.run("view.render_select", params);
}
pub(super) fn apply_camera_draft(app: &mut SolveApp, camera: solidcraft_viewport::Camera) -> Result<(), String> {
    app.run("render.camera.set", json!({"camera":camera}))?;
    app.follow_view_request(false);
    app.render_workspace.view.dirty = true;
    Ok(())
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Editor {
    Scene,
    Appearance,
    Environment,
    Wear,
    Lighting,
    Light,
    Camera,
    Output,
    Sampling,
    Effects,
    Check,
}

/// Existing fixtures navigate the same selection model as Browser clicks.
#[cfg(test)]
pub(super) fn select_editor(app: &mut SolveApp, editor: Editor) {
    use super::RenderSelection;
    let selection = match editor {
        Editor::Appearance => {
            if !app.session.has_selection()
                && let Some(group) = super::scene::groups(app).first()
            {
                app.run(
                    "select.set",
                    json!({"items":group.objects.iter().map(|name| solidcraft_engine::Sel::Body { name: name.clone() }).collect::<Vec<_>>()}),
                )
                .unwrap();
            }
            super::object_selection(app)
        }
        Editor::Camera => super::current_shot_selection(app),
        _ => {
            let kind = match editor {
                Editor::Environment => "environment",
                Editor::Wear => "wear",
                Editor::Lighting => "lighting",
                Editor::Output => "output",
                Editor::Sampling => "sampling",
                Editor::Effects => "effects",
                Editor::Check => "check",
                Editor::Scene => "nothing",
                Editor::Light | Editor::Appearance | Editor::Camera => panic!("use the exact object, light or shot selection"),
            };
            app.run("view.render_select", json!({"kind":kind})).unwrap();
            return;
        }
    };
    if let RenderSelection::Shot(name) = &selection {
        app.run("view.render_select", json!({"kind":"shot","id":name})).unwrap();
    } else {
        super::selection_editor(app, &selection);
    }
}

#[cfg(test)]
pub(super) fn selected_editor(app: &SolveApp) -> Editor {
    use super::RenderSelection;
    match app.render_workspace.view.selection {
        RenderSelection::Nothing => Editor::Scene,
        RenderSelection::Object(_) => Editor::Appearance,
        RenderSelection::Environment => Editor::Environment,
        RenderSelection::Wear => Editor::Wear,
        RenderSelection::Lighting => Editor::Lighting,
        RenderSelection::Light(_) => Editor::Light,
        RenderSelection::Shot(_) => Editor::Camera,
        RenderSelection::Output => Editor::Output,
        RenderSelection::Sampling => Editor::Sampling,
        RenderSelection::Effects => Editor::Effects,
        RenderSelection::Check => Editor::Check,
    }
}
fn editor_section(app: &mut SolveApp, ui: &mut egui::Ui, id: &'static str, key: &'static str, draw: fn(&mut SolveApp, &mut egui::Ui)) {
    reveal_section(app, ui, id);
    let title = app.tr_by_id(key).to_string();
    ui_kit::section(ui, id, &title, true, |ui| draw(app, ui));
}
pub(super) fn output_editor(app: &mut SolveApp, ui: &mut egui::Ui) {
    let summary = check_summary(app);
    let notes = ui_kit::button(ui, &summary, ui_kit::Button::Normal);
    crate::scenario::publish_target("render:output:check", notes.rect);
    if notes.clicked() {
        let _ = app.run("view.render_select", json!({"kind":"check"}));
    }
    for (id, key, draw) in [
        ("render_output_renderer", "render.children.renderer", renderer_controls as fn(&mut SolveApp, &mut egui::Ui)),
        ("render_output_image", "render.output_image", output_controls),
        ("render_output_destination", "render.output_destination", destination_controls),
        ("render_output_render", "render.children.render", render_controls),
    ] {
        editor_section(app, ui, id, key, draw);
    }
}
fn renderer_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let label = tr!(app, "render.children.method").to_string();
    ui_kit::row(ui, &label, |ui| super::method_dropdown(app, ui));
    gpu_status(app, ui);
    let status = super::image_host(app, app.render_workspace.view.method).map_or_else(|e| e, |_| tr!(app, "render.output_backend_ready").into());
    // gpu_status already shows this exact, wrapped cold-start note. Keep
    // other host errors and the ready status visible; no readiness changes.
    let duplicate_cold_note = super::penumbra_selected(app)
        && matches!(super::selected_path_host(app), super::PathHost::NotStarted)
        && status == tr!(app, "render.penumbra.click_to_prepare");
    if !duplicate_cold_note {
        ui_kit::text(ui, &status, ui_kit::Text::Inline);
    }
    let key = match app.render_workspace.view.method {
        ImageMethod::Raster => "render.opaque_image_summary",
        ImageMethod::CpuRaytrace => "render.cpu_summary",
        ImageMethod::GpuRaytrace => "render.progressive_image_summary",
    };
    ui_kit::text(ui, app.tr_by_id(key), ui_kit::Text::Note(key));
}
fn output_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let side = match app.render_workspace.view.method {
        ImageMethod::CpuRaytrace | ImageMethod::GpuRaytrace => solidcraft_engine::render::job::MAX_OUTPUT_DIMENSION,
        ImageMethod::Raster => 4096,
    };
    let before = [app.render_workspace.view.draft.width, app.render_workspace.view.draft.height];
    app.render_workspace.view.inspector.resolution.observe(before);
    let mut width = before[0];
    let mut height = before[1];
    let [w, h] = ui_kit::number_pair_preserving(ui, tr!(app, "render.output_dimensions"), [&mut width, &mut height], 1..=side, 1.0, " px");
    crate::scenario::publish_target("render:output-width", w.rect);
    crate::scenario::publish_target("render:output-height", h.rect);
    let edit = if w.changed() {
        Some((0, width))
    } else if h.changed() {
        Some((1, height))
    } else {
        None
    };
    if let Some((axis, value)) = edit
        && let Some([width, height]) = app.render_workspace.view.inspector.resolution.edit(before, axis, value, side)
        && let Err(error) = apply_size(app, width, height, true)
    {
        app.render_workspace.view.inspector.resolution.observe(before);
        app.render_workspace.view.inspector.resolution.rejected = true;
        app.set_status(error, true);
    }
    if app.render_workspace.view.inspector.resolution.rejected {
        ui_kit::text(ui, tr!(app, "render.output_ratio_refused"), ui_kit::Text::Error("render.output_ratio_refused"));
    }
    let largest = largest_output(app);
    let (w, h) = largest.map_or_else(|| ("—".to_string(), "—".to_string()), |(w, h)| (w.to_string(), h.to_string()));
    let largest_label = tr!("render.output_largest", width = &w, height = &h);
    for choices in [
        ("720", tr!("render.size_hd").to_string(), Some((1280, 720))),
        ("1080", tr!("render.size_full_hd").to_string(), Some((1920, 1080))),
        ("4k", tr!("render.size_4k_uhd").to_string(), Some((3840, 2160))),
        ("8k", tr!("render.size_8k_uhd").to_string(), Some((7680, 4320))),
        ("largest", largest_label, largest),
    ]
    .chunks(2)
    {
        ui_kit::catalog_scope(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (key, label, size) in choices {
                    let allowed = size.filter(|&(w, h)| cpu::size_selection_limits(app).fit(w, h, None) == Some((w, h)));
                    // Keep profile advice in tooltips for selectable and disabled sizes.
                    // Allocate each chip directly in the wrapping row, like quick quality.
                    let selected = *size == Some((u64::from(before[0]), u64::from(before[1])));
                    let response = ui.add_enabled(allowed.is_some(), |ui: &mut egui::Ui| ui_kit::choice_chip(ui, key, label, selected));
                    crate::scenario::publish_target(&format!("render:size:{key}"), response.rect);
                    let mark = size_mark(app, label, *size);
                    let response = if allowed.is_some() {
                        match mark {
                            Some(hint) => response.backing_on_hover_text(hint),
                            None => response,
                        }
                    } else {
                        let reason = match (mark, *size) {
                            (Some(_), Some((w, h))) => {
                                size_limit_reason(app, u32::try_from(w).unwrap_or(u32::MAX), u32::try_from(h).unwrap_or(u32::MAX))
                            }
                            _ => tr!(app, "render.output_over_budget").to_string(),
                        };
                        response.backing_on_disabled_hover_text(reason)
                    };
                    if response.clicked()
                        && let Some((w, h)) = allowed
                        && let (Ok(w), Ok(h)) = (u32::try_from(w), u32::try_from(h))
                        && let Err(error) = apply_size(app, w, h, false)
                    {
                        app.set_status(error, true);
                    }
                }
            })
        });
    }
    let size = (u64::from(before[0]), u64::from(before[1]));
    if cpu::image_limits(app).fit(size.0, size.1, None) != Some(size) {
        ui_kit::text(ui, &size_limit_reason(app, before[0], before[1]), ui_kit::Text::Error("render.output_over_budget"));
    }
    super::quality::supersampling_controls(app, ui);
    studio::export_controls(app, ui);
    let raytrace = app.render_workspace.view.method != ImageMethod::Raster;
    if !raytrace {
        ui_kit::text(ui, tr!(app, "render.output_raytrace_only"), ui_kit::Text::Note("render.output_raytrace_only"));
    }
    ui.add_enabled_ui(raytrace, |ui| {
        let label = tr!(app, "render.children.keep_master").to_string();
        let response = ui_kit::checkbox(ui, &label, &mut app.render_workspace.view.studio.linear_exr);
        crate::scenario::publish_target("render:retain-exr", response.rect);
        app.render_workspace.view.dirty |= response.changed();
    });
    let label = tr!(app, "render.image_transparent").to_string();
    let cpu = app.render_workspace.view.method == ImageMethod::CpuRaytrace;
    if cpu {
        ui_kit::text(ui, tr!(app, "render.cpu_transparent_help"), ui_kit::Text::Note("render.cpu_transparent_help"));
    }
    let response = ui_kit::checkbox(ui, &label, &mut app.render_workspace.view.transparent);
    crate::scenario::publish_target("render:transparent-background", response.rect);
    reveal_section(app, ui, "render_output_advanced");
    let title = tr!(app, "render.output_advanced").to_string();
    ui_kit::section(ui, "render_output_advanced", &title, false, |ui| {
        let label = tr!(app, "render.output_lock_ratio").to_string();
        let lock = ui_kit::checkbox(ui, &label, &mut app.render_workspace.view.inspector.resolution.locked);
        crate::scenario::publish_target("render:aspect-lock", lock.rect);
        let swap = ui_kit::button(ui, tr!(app, "render.output_swap_orientation"), ui_kit::Button::Normal);
        crate::scenario::publish_target("render:swap-size", swap.rect);
        if swap.clicked() {
            if let Err(error) = apply_size(app, before[1], before[0], true) {
                app.set_status(error, true);
            }
            let draft = &app.render_workspace.view.draft;
            app.render_workspace.view.inspector.resolution.observe([draft.width, draft.height]);
        }
        ui_kit::text(ui, tr!(app, "render.output_format_status"), ui_kit::Text::Note("render.output_format_status"));
    });
}
fn destination_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let label = tr!(app, "render.image_overwrite").to_string();
    ui_kit::checkbox(ui, &label, &mut app.render_workspace.view.overwrite);
    ui.horizontal_wrapped(|ui| {
        for (id, label) in
            [("render.export", studio::export_label(app).to_string()), ("render.result.copy", tr!(app, "render.children.copy_image").to_string())]
        {
            let ready = super::ribbon::action_ready(app, id);
            let button = ui_kit::button(ui, &label, ui_kit::Button::Enabled(ready.is_ok()));
            if button.clicked() {
                app.start(id);
            }
            if let Err(reason) = ready {
                button.backing_on_disabled_hover_text(reason);
            }
        }
    });
}
fn render_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let last = app.render_workspace.view.completed.and_then(|job| app.session.render_job_handle(job).ok()).and_then(|h| h.status().ok());
    let text = last.map_or_else(
        || tr!(app, "render.shots_no_result").to_string(),
        |s| {
            tr!(
                "render.children.last_result",
                number = &s.job.serial.to_string(),
                width = &s.request.width.to_string(),
                height = &s.request.height.to_string(),
                phase = app.tr_by_id(&format!("render.image_{:?}", s.progress.phase).to_lowercase())
            )
        },
    );
    ui_kit::completion_text(ui, &text, app.render_workspace.view.completed.is_some());
    if super::ribbon::busy(app) {
        super::progress_pill(app, ui, "render:output-progress");
        return;
    }
    let mut batch_reason = None;
    ui.horizontal_wrapped(|ui| {
        let ready = super::ribbon::action_ready(app, "render.start");
        let button = ui_kit::button(ui, tr!(app, "render.children.render_shot"), ui_kit::Button::Enabled(ready.is_ok()));
        if button.clicked() {
            app.start("render.start");
        }
        if let Err(reason) = ready {
            button.backing_on_disabled_hover_text(reason);
        }
        let label = tr!(app, "render.children.all_shots").to_string();
        batch_reason = all_shots_button(app, ui, &label, "render:output:section-all-shots");
    });
    batch_explanation(app, ui, batch_reason.as_deref());
    if ui_kit::button(ui, tr!(app, "render.output_view_image"), ui_kit::Button::Enabled(app.render_workspace.view.completed.is_some())).clicked() {
        let _ = app.run("render.result.view", json!({"view":"image"}));
    }
}
pub(super) fn sampling_editor(app: &mut SolveApp, ui: &mut egui::Ui) {
    editor_section(app, ui, "render_sampling_quality", "render.output_quality", |app, ui| {
        quality_choices(app, ui);
        penumbra_quality_notice(app, ui);
        if app.render_workspace.view.method == ImageMethod::GpuRaytrace {
            let view = &app.render_workspace.view;
            let summary = quality_summary(app, view.draft.width, view.draft.height, view.samples, view.max_depth, view.seed, view.studio.denoise);
            ui_kit::text(ui, &summary, ui_kit::Text::Note("render:quality:summary"));
        }
        if app.render_workspace.view.method == ImageMethod::CpuRaytrace {
            let view = &app.render_workspace.view;
            if let Some(sampling) = view.raytrace.progressive {
                let summary =
                    cpu_quality_summary(app, view.draft.width, view.draft.height, sampling.samples_per_pixel, sampling.seed, view.raytrace.budget);
                ui_kit::text(ui, &summary, ui_kit::Text::Note("render:quality:summary"));
            }
            ui_kit::text(ui, tr!(app, "render.cpu_quality_budget_help"), ui_kit::Text::Note("render.cpu_quality_budget_help"));
        } else {
            ui_kit::text(ui, tr!(app, "render.quality_budget_help"), ui_kit::Text::Note("render.quality_budget_help"));
            if app.render_workspace.view.method == ImageMethod::GpuRaytrace {
                browse_button(app, ui, "quality", "render.children.review_quality");
                library::inspect_kinds(app, ui, &["quality"]);
            }
        }
    });
    for (id, key, method, draw) in [
        ("render_sampling_path", "render.children.path", ImageMethod::GpuRaytrace, path_controls as fn(&mut SolveApp, &mut egui::Ui)),
        ("render_sampling_glass", "render.children.glass", ImageMethod::GpuRaytrace, super::transport::glass_controls),
        ("render_sampling_cpu", "render.children.cpu", ImageMethod::CpuRaytrace, cpu_sampling),
    ] {
        let title = app.tr_by_id(key).to_string();
        let glass = id == "render_sampling_glass";
        let reason = if glass {
            (app.render_workspace.view.method == ImageMethod::Raster).then(|| tr!(app, "render.method_limit_raster").to_string())
        } else {
            (app.render_workspace.view.method != method).then(|| {
                (if method == ImageMethod::GpuRaytrace { tr!(app, "render.effects_gpu_only") } else { tr!(app, "render.children.needs_cpu") })
                    .to_string()
            })
        };
        ui_kit::method_section(
            ui,
            id,
            &title,
            if glass {
                "CPU / GPU"
            } else if method == ImageMethod::GpuRaytrace {
                "GPU"
            } else {
                "CPU"
            },
            reason.as_deref(),
            |ui| draw(app, ui),
        );
        if id == "render_sampling_path" {
            let title = tr!(app, "render.children.adaptive").to_string();
            let reason = (app.render_workspace.view.method == ImageMethod::Raster).then(|| tr!(app, "render.method_limit_raster").to_string());
            ui_kit::method_section(ui, "render_sampling_adaptive", &title, "CPU / GPU", reason.as_deref(), |ui| {
                super::transport::adaptive_controls(app, ui)
            });
        }
    }
}
fn path_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let label = tr!(app, "render.children.samples").to_string();
    let mut samples = app.render_workspace.view.samples;
    let response = ui_kit::row(ui, &label, |ui| {
        let field = ui_kit::number_field_preserving(ui, &mut samples, 1..=super::quality::MAX_UI_SAMPLES, 1.0, "");
        crate::scenario::publish_target("render:gpu-samples", field.rect);
        field
    });
    // Keep typed and saved budgets literal. Only offer runnable sample chips.
    let max_preset = if super::penumbra_selected(app) { PENUMBRA_MAX_SAMPLES } else { super::quality::MAX_UI_SAMPLES };
    let preset = super::quality::sample_presets(ui, &mut samples, 1..=max_preset, "render:gpu-samples-preset");
    if response.changed() || preset {
        app.render_workspace.view.samples = if app.preferences.render_legacy_image_defaults {
            samples.checked_next_power_of_two().unwrap_or(super::quality::MAX_UI_SAMPLES).min(super::quality::MAX_UI_SAMPLES)
        } else {
            samples
        };
        app.render_workspace.view.dirty = true;
    }
    super::quality::legacy_samples_note(app, ui, app.render_workspace.view.samples);
    let label = tr!(app, "render.children.depth").to_string();
    let mut depth = app.render_workspace.view.max_depth.clamp(1, u32::from(solidcraft_engine::render::job::MAX_PATH_DEPTH));
    let response =
        ui_kit::row(ui, &label, |ui| ui_kit::number_field(ui, &mut depth, 1..=u32::from(solidcraft_engine::render::job::MAX_PATH_DEPTH), 1.0, ""));
    crate::scenario::publish_target("render:gpu-depth", response.rect);
    if response.changed() {
        app.render_workspace.view.max_depth = depth;
    }
    let label = tr!(app, "render.children.seed").to_string();
    let response = ui_kit::row(ui, &label, |ui| ui_kit::number_field(ui, &mut app.render_workspace.view.seed, 0..=u32::MAX, 1.0, ""));
    crate::scenario::publish_target("render:gpu-seed", response.rect);
    super::quality::denoise_controls(app, ui);
}
fn cpu_sampling(app: &mut SolveApp, ui: &mut egui::Ui) {
    super::cpu_sampling_controls(app, ui);
    super::quality::cpu_threads_controls(app, ui);
    super::quality::denoise_controls(app, ui);
    let mut reflections = app.render_workspace.view.raytrace.reflections.clone().unwrap_or_default();
    if app.render_workspace.view.raytrace.reflections.is_none() {
        ui_kit::text(ui, tr!(app, "render.cpu_reflection_empty"), ui_kit::Text::Note("render.cpu_reflection_empty"));
    }
    let depth = tr!(app, "render.children.reflect_depth").to_string();
    let samples = tr!(app, "render.children.reflect_samples").to_string();
    let maximum = if app.render_workspace.view.raytrace.progressive.is_some() { 1 } else { 64 };
    ui.add_enabled_ui(app.render_workspace.view.raytrace.reflections.is_some(), |ui| {
        ui_kit::row(ui, &depth, |ui| ui_kit::number_field(ui, &mut reflections.max_bounces, 1..=8, 1.0, ""));
        let response = ui_kit::row(ui, &samples, |ui| {
            let field = ui_kit::number_field_preserving(ui, &mut reflections.samples, 1..=maximum, 1.0, "");
            crate::scenario::publish_target("render:cpu-reflection-samples-field", field.rect);
            field
        });
        crate::scenario::publish_target("render:cpu-reflection-samples", response.rect);
    });
    if let Some(value) = &mut app.render_workspace.view.raytrace.reflections {
        *value = reflections;
    }
}
pub(super) fn check_editor(app: &mut SolveApp, ui: &mut egui::Ui) {
    editor_section(app, ui, "render_check_check", "render.children.check", check_controls);
    editor_section(app, ui, "render_check_request", "render.children.request", request_controls);
    editor_section(app, ui, "render_check_renderers", "render.children.renderers", renderer_status);
    editor_section(app, ui, "render_check_denoising", "render.denoise_diagnostics_title", super::quality::diagnostics);
    let title = tr!(app, "render.children.under_hood").to_string();
    ui_kit::section(ui, "render_check_under_hood", &title, false, |ui| diagnostics(app, ui));
}
fn check_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let ready = super::ribbon::action_ready(app, "render.preflight");
    let check = ui_kit::button(ui, tr!(app, "render.children.check_now"), ui_kit::Button::Enabled(ready.is_ok()));
    crate::scenario::publish_target("render:check", check.rect);
    if check.clicked() {
        app.start("render.preflight");
    }
    if let Err(reason) = ready {
        check.backing_on_disabled_hover_text(reason);
    }
    output_check(app, ui);
    let report = check_report(app);
    let copy = ui_kit::button(ui, tr!(app, "render.output_copy_report"), ui_kit::Button::Enabled(report.is_some()));
    crate::scenario::publish_target("render:check:copy", copy.rect);
    if copy.clicked()
        && let Some(text) = report
        && let Err(error) = app.run("render.preflight.copy", json!({"text":text}))
    {
        app.set_status(error, true);
    }
}
fn check_note_link(app: &mut SolveApp, ui: &mut egui::Ui, index: usize, line: &CheckLine) {
    if line.status == ui_kit::CheckStatus::Ok || line.key == "backend_pending" {
        return;
    }
    let message = line.label.to_ascii_lowercase();
    let (kind, key) = match line.key {
        "transparency" => ("nothing", "render.page_appearance"),
        "stale" => ("check", "render.children.check"),
        _ if ["sample", "sampling", "depth", "budget", "memory", "denois"].iter().any(|word| message.contains(word)) => {
            ("sampling", "render.children.sampling")
        }
        _ if ["hdr", "environment"].iter().any(|word| message.contains(word)) => ("environment", "render.page_environment"),
        _ if ["exposure", "camera", "lens"].iter().any(|word| message.contains(word)) => ("nothing", "render.page_camera"),
        _ if ["bloom", "tone", "look", "effect"].iter().any(|word| message.contains(word)) => ("effects", "render.output_effects"),
        _ if ["glass", "optic", "material", "texture", "coat"].iter().any(|word| message.contains(word)) => ("nothing", "render.page_appearance"),
        _ => ("output", "render.page_output"),
    };
    let label = tr!("render.children.go_to", editor = app.tr_by_id(key));
    let response = ui_kit::button(ui, &label, ui_kit::Button::Normal);
    crate::scenario::publish_target(&format!("render:check:go-to:{index}"), response.rect);
    if response.clicked() {
        if key == "render.page_camera" {
            let selection = super::current_shot_selection(app);
            if let super::RenderSelection::Shot(name) = selection {
                let _ = app.run("view.render_select", json!({"kind":"shot","id":name}));
            }
        } else if kind == "nothing" {
            super::selection_editor(app, &super::object_selection(app));
        } else {
            let _ = app.run("view.render_select", json!({"kind":kind}));
        }
    }
}
fn request_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let view = &app.render_workspace.view;
    let check = view.inspector.checked.as_ref().filter(|c| c.current(app) && super::image_params(app).as_ref().ok() == Some(&c.request));
    let memory = check
        .and_then(|c| c.reply["admission"]["estimated_total_bytes"].as_u64())
        .map_or_else(|| tr!(app, "render.children.not_checked").into(), |b| format!("{:.2} MiB", b as f64 / 1048576.0));
    let hdr = check.map_or_else(
        || tr!(app, "render.children.not_checked").into(),
        |c| {
            if c.reply["environment"].is_null() { tr!(app, "render.studio_environment_none").to_string() } else { c.reply["environment"].to_string() }
        },
    );
    let sampling = if view.method == ImageMethod::GpuRaytrace {
        format!("{} spp · {}", view.samples, view.max_depth)
    } else {
        format!("{} spp", view.raytrace.progressive.map_or(u32::from(view.raytrace.primary_samples), |p| p.samples_per_pixel))
    };
    let scene = view.inspector.scene_info.as_ref().filter(|s| s.current(app)).map_or_else(
        || tr!(app, "render.children.not_checked").to_string(),
        |s| {
            let bodies = s.reply["bodies"].as_array();
            let triangles = bodies.map_or(0, |b| b.iter().filter_map(|v| v["triangles"].as_u64()).fold(0u64, u64::saturating_add));
            tr!("render.children.scene_summary", bodies = &bodies.map_or(0, Vec::len).to_string(), triangles = &triangles.to_string())
        },
    );
    let preview = app.render_workspace.preview_upload_bytes.map_or_else(
        || tr!(app, "render.children.not_checked").to_string(),
        |b| format!("{:.2} / {} MiB", b as f64 / 1048576.0, super::MAX_GEOMETRY_BYTES / 1048576),
    );
    for (key, value) in [
        ("render.children.method", app.tr_by_id(super::method_label(app)).to_string()),
        ("render.output_image", format!("{} × {} · {}", view.draft.width, view.draft.height, studio::export_format_label(app))),
        ("render.children.sampling", sampling),
        ("render.children.memory", memory),
        ("render.children.hdr", hdr),
        ("render.page_scene", scene),
        ("render.children.preview", preview),
    ] {
        ui_kit::row(ui, app.tr_by_id(key), |ui| ui_kit::text(ui, &value, ui_kit::Text::Inline));
    }
    if ui_kit::button(ui, tr!(app, "render.inspect_scene"), ui_kit::Button::Normal).clicked() {
        match app.run("render.scene", json!({})) {
            Ok(reply) => {
                app.render_workspace.view.inspector.scene_info =
                    Some(Review { request: json!({}), reply, revision: app.session.revision, document: Arc::downgrade(&app.session.doc) })
            }
            Err(error) => app.set_status(error, true),
        }
    }
}
fn renderer_status(app: &mut SolveApp, ui: &mut egui::Ui) {
    gpu_status(app, ui);
    let backend = app.session.render_backend();
    for (method, penumbra) in
        [(ImageMethod::GpuRaytrace, true), (ImageMethod::GpuRaytrace, false), (ImageMethod::CpuRaytrace, false), (ImageMethod::Raster, false)]
    {
        if penumbra && cfg!(target_arch = "wasm32") && !super::penumbra_selected(app) {
            continue;
        }
        let status = super::image_host_for(app, method, penumbra).map_or_else(|e| e, |_| tr!(app, "render.output_backend_ready").to_string());
        let label = if penumbra { "render.penumbra.renderer_name" } else { method.label() };
        ui_kit::row(ui, app.tr_by_id(label), |ui| ui_kit::text(ui, &status, ui_kit::Text::Inline));
    }
    ui_kit::text(ui, &backend.label, ui_kit::Text::Inline);
    for executor in backend.executors.iter().take(16) {
        let status = match &executor.availability {
            super::Availability::Available => tr!(app, "render.output_backend_ready"),
            super::Availability::Unavailable { reason } => reason,
        };
        ui_kit::check_status_line(
            ui,
            &format!("render:check:backend:{}", executor.id.as_str()),
            &format!("{} · {status}", executor.id.as_str()),
            if matches!(executor.availability, super::Availability::Available) { ui_kit::CheckStatus::Ok } else { ui_kit::CheckStatus::Warning },
        );
    }
    if let Some(error) = &app.render_workspace.scene_error {
        ui_kit::text(ui, error, ui_kit::Text::Error("render.preview_cached_error"));
    }
}
/// Fit an oversized same-aspect candidate, since fit deliberately never upscales.
pub(super) fn largest_output(app: &SolveApp) -> Option<(u64, u64)> {
    let limits = cpu::size_selection_limits(app);
    let draft = &app.render_workspace.view.draft;
    limits.fit(u64::from(draft.width).checked_mul(limits.max_dimension)?, u64::from(draft.height).checked_mul(limits.max_dimension)?, None)
}
const QUALITY_IDS: [&str; 3] = ["Q-001", "Q-002", "Q-003"];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct QualitySource {
    method: ImageMethod,
    penumbra: bool,
    progressive: bool,
    budget: solidcraft_engine::render::job::CpuBudget,
    adaptive: Option<(u32, u32, [u64; 3])>,
}
fn quality_source(app: &SolveApp) -> QualitySource {
    let view = &app.render_workspace.view;
    let cpu = view.method == ImageMethod::CpuRaytrace;
    QualitySource {
        method: view.method,
        penumbra: super::penumbra_selected(app),
        progressive: cpu && view.raytrace.progressive.is_some(),
        budget: if cpu { view.raytrace.budget } else { Default::default() },
        adaptive: if cpu {
            view.studio
                .adaptive
                .map(|a| (a.pilot_samples, a.min_samples, [a.relative_error.to_bits(), a.absolute_error.to_bits(), a.coverage_error.to_bits()]))
        } else {
            None
        },
    }
}
fn quality_request(app: &SolveApp, id: &str) -> Result<Value, String> {
    let view = &app.render_workspace.view;
    match view.method {
        ImageMethod::GpuRaytrace => Ok(json!({"id":id,"variant":"fixed_samples_png","acknowledge_omissions":true})),
        ImageMethod::CpuRaytrace => {
            if view.raytrace.progressive.is_none() {
                return Err(tr!(app, "render.cpu_quality_progressive_required").to_string());
            }
            Ok(json!({"id":id,"variant":"cpu_progressive_png","acknowledge_omissions":true,
                "cpu":{"minimum_budget":view.raytrace.budget,"adaptive":view.studio.adaptive}}))
        }
        ImageMethod::Raster => Err(tr!(app, "render.method_limit_raster").to_string()),
    }
}

/// Immutable catalogue budgets are cached for comparison and hover summaries only.
/// An actual preset click prepares and applies a fresh canonical plan.
fn prepare_quality_choices(app: &mut SolveApp) {
    let source = quality_source(app);
    if app.render_workspace.view.inspector.quality_source != Some(source) || app.render_workspace.view.inspector.quality_plans.is_none() {
        let plans = QUALITY_IDS.map(|id| {
            quality_request(app, id).and_then(|params| app.session.execute("render.quality.prepare", &params).map_err(|error| error.to_string()))
        });
        app.render_workspace.view.inspector.quality_plans = Some(plans);
        app.render_workspace.view.inspector.quality_source = Some(source);
    }
}

fn quality_selection(app: &SolveApp) -> usize {
    quality_selection_with_size(app, true)
}

fn quality_selection_with_size(app: &SolveApp, include_size: bool) -> usize {
    let view = &app.render_workspace.view;
    if view.method == ImageMethod::Raster || (view.method == ImageMethod::CpuRaytrace && view.raytrace.progressive.is_none()) {
        return 3;
    }
    view.inspector
        .quality_plans
        .as_ref()
        .and_then(|plans| {
            plans.iter().position(|plan| {
                plan.as_ref().is_ok_and(|plan| {
                    (!include_size
                        || (plan["settings"]["width"].as_u64() == Some(u64::from(view.draft.width))
                            && plan["settings"]["height"].as_u64() == Some(u64::from(view.draft.height))))
                        && match view.method {
                            ImageMethod::GpuRaytrace => {
                                plan["variant"] == "fixed_samples_png"
                                    && plan["gpu_options"]["samples"].as_u64() == Some(u64::from(view.samples))
                                    && plan["gpu_options"]["max_depth"].as_u64() == Some(u64::from(view.max_depth))
                                    && plan["gpu_options"]["seed"].as_u64() == Some(u64::from(view.seed))
                                    && inline_quality_denoise(app, plan) == Some(view.studio.denoise)
                            }
                            ImageMethod::CpuRaytrace => view.raytrace.progressive.is_some_and(|sampling| {
                                plan["variant"] == "cpu_progressive_png"
                                    && plan["cpu_options"]["progressive"]["samples_per_pixel"].as_u64() == Some(u64::from(sampling.samples_per_pixel))
                                    && plan["cpu_options"]["progressive"]["seed"].as_u64() == Some(u64::from(sampling.seed))
                                    && plan["cpu_options"]["budget"] == json!(view.raytrace.budget)
                            }),
                            ImageMethod::Raster => false,
                        }
                })
            })
        })
        .unwrap_or(3)
}

fn quality_plan_samples(plan: &Value) -> Option<u64> {
    if plan["variant"] == "cpu_progressive_png" {
        plan["cpu_options"]["progressive"]["samples_per_pixel"].as_u64()
    } else {
        plan["gpu_options"]["samples"].as_u64()
    }
}

// Keep the cached choices, freshly prepared plans and authored shots in sync
// with Wavefront's per-pixel check_request limit. Tiling cannot raise it.
const PENUMBRA_MAX_SAMPLES: u32 = 512;

fn quality_sample_limit<'a>(app: &'a SolveApp, plan: &Value) -> Option<&'a str> {
    let samples = quality_plan_samples(plan)?;
    if super::penumbra_selected(app) && samples > u64::from(PENUMBRA_MAX_SAMPLES) {
        return Some(tr!(app, "render.penumbra.samples_unavailable"));
    }
    (samples > u64::from(super::quality::MAX_UI_SAMPLES)).then(|| tr!(app, "render.quality_preset_limit"))
}

fn quality_reason(app: &SolveApp, index: usize) -> Option<&str> {
    if index == 3 {
        return None;
    }
    if super::penumbra_selected(app) && super::quality::penumbra_denoise_requested(app) {
        return Some(tr!(app, "render.penumbra.clear_denoise_required"));
    }
    if app.render_workspace.view.method == ImageMethod::Raster {
        return Some(tr!(app, "render.method_limit_raster"));
    }
    if app.render_workspace.view.method == ImageMethod::CpuRaytrace && app.render_workspace.view.raytrace.progressive.is_none() {
        return Some(tr!(app, "render.cpu_quality_progressive_required"));
    }
    match app.render_workspace.view.inspector.quality_plans.as_ref().and_then(|plans| plans.get(index)) {
        Some(Ok(plan)) => quality_sample_limit(app, plan),
        Some(Err(reason)) => Some(reason),
        None => Some(tr!(app, "render.error_quality_projection")),
    }
}

/// Project canonical *inline* preset denoise intent to the selected producer.
/// Library plans remain literal and must refuse unsupported options.
fn inline_quality_denoise(app: &SolveApp, plan: &Value) -> Option<bool> {
    plan["gpu_options"]["denoise"].as_bool().map(|denoise| denoise && !super::penumbra_selected(app))
}

// Current native Wavefront request envelope (check_request); do not silently
// reduce High/Final's authored sample budget to 512.
pub(super) fn penumbra_quality_refusal(app: &SolveApp) -> Option<&'static str> {
    if !super::penumbra_selected(app) {
        return None;
    }
    if super::quality::penumbra_denoise_requested(app) {
        return Some("render.penumbra.clear_denoise_required");
    }
    if app.render_workspace.view.samples > PENUMBRA_MAX_SAMPLES {
        return Some("render.penumbra.samples_unavailable");
    }
    None
}

fn penumbra_quality_notice(app: &SolveApp, ui: &mut egui::Ui) {
    if super::penumbra_selected(app) {
        ui_kit::text(ui, tr!(app, "render.penumbra.preset_denoise_off"), ui_kit::Text::Note("render:penumbra:preset-denoise"));
        if let Some(reason) = penumbra_quality_refusal(app) {
            ui_kit::text(ui, app.tr_by_id(reason), ui_kit::Text::Error("render:penumbra:quality-refusal"));
        }
    }
}

fn choose_quality(app: &mut SolveApp, index: usize) -> Result<(), String> {
    choose_quality_with_size(app, index, true)
}

fn choose_quality_with_size(app: &mut SolveApp, index: usize, include_size: bool) -> Result<(), String> {
    if index == 3 {
        return app.run("view.render_select", json!({"kind":"sampling"})).map(|_| ());
    }
    if super::penumbra_selected(app) && super::quality::penumbra_denoise_requested(app) {
        return Err(tr!(app, "render.penumbra.clear_denoise_required").to_string());
    }
    let id = QUALITY_IDS.get(index).ok_or_else(|| tr!(app, "render.error_quality_projection").to_string())?;
    let request = quality_request(app, id)?;
    // Canonical chips are reversible numerical presets. Imported library plans keep
    // their separate acknowledged review; comparison caches never author an edit.
    let mut plan = app.run("render.quality.prepare", request)?;
    if !include_size {
        let draft = &app.render_workspace.view.draft;
        plan["settings"]["width"] = json!(draft.width);
        plan["settings"]["height"] = json!(draft.height);
    }
    if super::penumbra_selected(app) {
        let denoise = inline_quality_denoise(app, &plan).ok_or_else(|| tr!(app, "render.error_denoise_setting").to_string())?;
        plan["gpu_options"]["denoise"] = json!(denoise);
    }
    apply_quality_transaction(app, &plan)
}

fn quality_summary(app: &SolveApp, width: u32, height: u32, samples: u32, depth: u32, seed: u32, denoise: bool) -> String {
    tr!(
        "render.quality_summary",
        width = &width.to_string(),
        height = &height.to_string(),
        samples = &samples.to_string(),
        depth = &depth.to_string(),
        seed = &seed.to_string(),
        denoise = if denoise { tr!(app, "render.quality_denoise_on") } else { tr!(app, "render.quality_denoise_off") }
    )
}

fn cpu_quality_summary(
    app: &SolveApp,
    width: u32,
    height: u32,
    samples: u32,
    seed: u32,
    budget: solidcraft_engine::render::job::CpuBudget,
) -> String {
    tr!(
        "render.cpu_quality_summary",
        width = &width.to_string(),
        height = &height.to_string(),
        samples = &samples.to_string(),
        seed = &seed.to_string(),
        profile = cpu::budget_name(app, budget)
    )
}
fn quality_hover(app: &SolveApp) -> String {
    let labels = ["render.quality_draft", "render.quality_balanced", "render.quality_high"];
    app.render_workspace.view.inspector.quality_plans.as_ref().map_or_else(String::new, |plans| {
        plans
            .iter()
            .zip(labels)
            .filter_map(|(plan, label)| {
                let plan = plan.as_ref().ok()?;
                let field = |section: &str, key: &str| plan[section][key].as_u64().and_then(|n| u32::try_from(n).ok());
                if plan["variant"] == "cpu_progressive_png" {
                    let sampling = &plan["cpu_options"]["progressive"];
                    let samples = sampling["samples_per_pixel"].as_u64().and_then(|n| u32::try_from(n).ok())?;
                    let seed = sampling["seed"].as_u64().and_then(|n| u32::try_from(n).ok())?;
                    let budget = serde_json::from_value(plan["cpu_options"]["budget"].clone()).ok()?;
                    let summary = cpu_quality_summary(app, field("settings", "width")?, field("settings", "height")?, samples, seed, budget);
                    return Some(format!("{}: {summary}", app.tr_by_id(label)));
                }
                let summary = quality_summary(
                    app,
                    field("settings", "width")?,
                    field("settings", "height")?,
                    field("gpu_options", "samples")?,
                    field("gpu_options", "max_depth")?,
                    field("gpu_options", "seed")?,
                    inline_quality_denoise(app, plan)?,
                );
                Some(format!("{}: {summary}", app.tr_by_id(label)))
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

pub(super) fn quality_choices(app: &mut SolveApp, ui: &mut egui::Ui) {
    prepare_quality_choices(app);
    let labels = ["render.quality_draft", "render.quality_balanced", "render.quality_high", "render.quality_custom"].map(|key| app.tr_by_id(key));
    let mut quality = quality_selection(app);
    let choice = ui.scope(|ui| {
        ui_kit::segmented(
            ui,
            &mut quality,
            &labels,
            ui_kit::Segments {
                workspace_accent: true,
                intrinsic: true,
                compact: true,
                targets: &["render:quality:draft", "render:quality:balanced", "render:quality:high", "render:quality:custom"],
                disabled_reasons: &[quality_reason(app, 0), quality_reason(app, 1), quality_reason(app, 2), None],
                ..Default::default()
            },
        )
    });
    let help = quality_hover(app);
    if !help.is_empty() {
        choice.response.backing_on_hover_text(help);
    }
    if choice.inner
        && let Err(error) = choose_quality(app, quality)
    {
        app.set_status(error, true);
    }
}

pub(super) fn check_summary(app: &SolveApp) -> String {
    if let Some(reason) = penumbra_quality_refusal(app) {
        return app.tr_by_id(reason).to_string();
    }
    let state = match &app.render_workspace.view.inspector.checked {
        Some(check) if check.current(app) && super::image_params(app).as_ref().ok() == Some(&check.request) => {
            if check.reply["error"].is_string() {
                return tr!(app, "render.output_check_failed").into();
            }
            let count = check.reply["warnings"].as_array().map_or(0, Vec::len)
                + usize::from(check.reply["transparency"].as_str() == Some("sorted_alpha_approximation"));
            return tr!("render.output_check_summary", count = &count.to_string());
        }
        Some(_) => "render.studio_needs_review",
        None => return tr!(app, "render.children.not_checked").into(),
    };
    format!("{} · {}", tr!(app, "render.output_check"), app.tr_by_id(state))
}

const SIZE_PRESETS: [(&str, &str, Option<(u32, u32)>); 6] = [
    ("720", "render.size_preview", Some((1280, 720))),
    ("1080", "render.size_full_hd", Some((1920, 1080))),
    ("4k", "render.size_4k", Some((3840, 2160))),
    ("8k", "render.size_8k_uhd", Some((7680, 4320))),
    ("square", "render.size_square", Some((2048, 2048))),
    ("custom", "render.size_custom", None),
];
/// Keep the same sizes and backend admission checks as Output. Choosing a size
/// never applies a sampling preset and Custom opens the existing editor.
fn quick_resolution(app: &mut SolveApp, ui: &mut egui::Ui) {
    let draft = &app.render_workspace.view.draft;
    let current = (draft.width, draft.height);
    let custom = app.render_workspace.view.inspector.resolution.custom;
    let selected = SIZE_PRESETS.iter().find(|(_, _, size)| !custom && *size == Some(current));
    let label = selected.map_or("render.size_custom", |(_, label, _)| *label);
    let dimensions = |(w, h)| format!("{w} × {h}");
    let caption = format!("{} · {}", app.tr_by_id(label), dimensions(current));
    let dropdown = ui_kit::dropdown_menu(ui, "render_quick_resolution", &caption, |ui| {
        let limits = cpu::size_selection_limits(app);
        for (key, label, size) in SIZE_PRESETS {
            let caption = size.map_or_else(|| app.tr_by_id(label).to_owned(), |size| format!("{} · {}", app.tr_by_id(label), dimensions(size)));
            let active = size.map_or(selected.is_none(), |size| !custom && size == current);
            let enabled = size.is_none_or(|(w, h)| limits.fit(u64::from(w), u64::from(h), None) == Some((u64::from(w), u64::from(h))));
            let row = ui.add_enabled_ui(enabled, |ui| ui_kit::list_picker(ui, key, &caption, active)).inner;
            crate::scenario::publish_target(&format!("render:quick:resolution:{key}"), row.rect);
            let row = if let Some((w, h)) = size.filter(|_| !enabled) {
                row.backing_on_disabled_hover_text(size_selection_limit_reason(app, w, h))
            } else {
                row
            };
            if row.clicked() {
                choose_size(app, size);
                ui.close();
            }
        }
    });
    crate::scenario::publish_target("render:quick:resolution", dropdown.rect);
}

fn choose_size(app: &mut SolveApp, size: Option<(u32, u32)>) {
    let custom = size.is_none();
    let (width, height) = size.unwrap_or((app.render_workspace.view.draft.width, app.render_workspace.view.draft.height));
    let result = if custom {
        app.run("render.output.size", json!({"width":width,"height":height,"custom":true})).map(|_| ())
    } else {
        apply_size(app, width, height, false)
    };
    if let Err(error) = result {
        app.set_status(error, true);
    } else if custom {
        let _ = app.run("view.render_select", json!({"kind":"output"}));
        reveal(app, "render_output_image");
    }
}
fn apply_size(app: &mut SolveApp, width: u32, height: u32, custom: bool) -> Result<(), String> {
    if cpu::size_selection_limits(app).fit(u64::from(width), u64::from(height), None) != Some((u64::from(width), u64::from(height))) {
        return Err(size_selection_limit_reason(app, width, height));
    }
    let name = app.render_workspace.view.name.clone();
    let mut patch = json!({"width":width,"height":height});
    let mut saved = app.session.doc.render.setups.get(&name).cloned().unwrap_or_default();
    saved.width = width;
    saved.height = height;
    if saved.validate().is_err() {
        // A larger preset needs the explicitly selected executor's resource profile,
        // rather than the smaller raster profile of an older saved shot.
        patch["job"] = serde_json::to_value(setups::snapshot(app)?.job).map_err(|error| error.to_string())?;
    }
    app.run("render.settings.set", json!({"name":name,"set":patch}))?;
    app.render_workspace.view.draft.width = width;
    app.render_workspace.view.draft.height = height;
    app.render_workspace.view.inspector.resolution.custom = custom;
    app.render_workspace.view.dirty = true;
    Ok(())
}
pub(super) fn size_limit_reason(app: &SolveApp, width: u32, height: u32) -> String {
    size_limit_reason_with(app, width, height, cpu::image_limits(app), cpu::profile_for_size(app, u64::from(width), u64::from(height)))
}

fn size_selection_limit_reason(app: &SolveApp, width: u32, height: u32) -> String {
    let profile = solidcraft_engine::render::job::supersampled_dimensions(width, height, 1)
        .ok()
        .and_then(|_| cpu::profile_for_size(app, u64::from(width), u64::from(height)));
    size_limit_reason_with(app, width, height, cpu::size_selection_limits(app), profile)
}

fn size_limit_reason_with(
    app: &SolveApp,
    width: u32,
    height: u32,
    limits: solidcraft_engine::render::RenderLimits,
    profile: Option<solidcraft_engine::render::job::CpuBudget>,
) -> String {
    let (w, h) = limits.fit(u64::from(width), u64::from(height), None).unwrap_or((0, 0));
    let reason = tr!(
        "render.output_size_limit",
        method = app.tr_by_id(super::method_label(app)),
        dimension = &limits.max_dimension.to_string(),
        pixels = &limits.max_pixels.to_string(),
        width = &w.to_string(),
        height = &h.to_string()
    );
    let Some(profile) = profile else {
        return reason;
    };
    let (profile, method) = (cpu::budget_name(app, profile), app.tr_by_id(ImageMethod::CpuRaytrace.label()));
    let (width, height) = (width.to_string(), height.to_string());
    let args = [("profile", profile), ("method", method), ("width", width.as_str()), ("height", height.as_str())];
    // CPU raster has no profile selector: the way out includes changing the method.
    let key =
        if app.render_workspace.view.method == ImageMethod::Raster { "render.output_size_method_profile" } else { "render.output_size_profile" };
    format!("{reason} {}", solidcraft_ui_text::format(key, &args))
}
/// A preset a CPU method refuses carries the profile that renders it (#8941). Kept short for the
/// narrow size lists; the reason in its tooltip says what to choose, method included.
pub(super) fn size_mark(app: &SolveApp, text: &str, size: Option<(u64, u64)>) -> Option<String> {
    let (width, height) = size?;
    // A profile hint must not advertise a size that no new UI selection accepts.
    solidcraft_engine::render::job::supersampled_dimensions(u32::try_from(width).ok()?, u32::try_from(height).ok()?, 1).ok()?;
    let profile = cpu::budget_name(app, cpu::profile_for_size(app, width, height)?);
    Some(tr!("render.size_needs_profile", size = text, profile = profile))
}
pub(super) fn size_presets(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::scope(ui, |ui| {
        let current = (app.render_workspace.view.draft.width, app.render_workspace.view.draft.height);
        let custom = app.render_workspace.view.inspector.resolution.custom || !SIZE_PRESETS.iter().any(|(_, _, size)| *size == Some(current));
        for (key, label, size) in SIZE_PRESETS {
            let summary = size.map_or_else(String::new, |(w, h)| format!("{w} × {h}"));
            let summary = size_mark(app, &summary, size.map(|(w, h)| (u64::from(w), u64::from(h)))).unwrap_or(summary);
            let enabled =
                size.is_none_or(|(w, h)| cpu::size_selection_limits(app).fit(u64::from(w), u64::from(h), None) == Some((u64::from(w), u64::from(h))));
            let response = ui
                .add_enabled_ui(enabled, |ui| {
                    ui_kit::settings_choice_row(
                        ui,
                        &ui_kit::SettingsChoice {
                            icon: None,
                            key: &format!("render:preset:{key}"),
                            title: app.tr_by_id(label),
                            summary: &summary,
                            detail: app.tr_by_id(label),
                        },
                        if size.is_none() { custom } else { !custom && size == Some(current) },
                    )
                })
                .inner;
            let reason = size.map_or_else(String::new, |(w, h)| size_limit_reason(app, w, h));
            if response.backing_on_disabled_hover_text(reason).clicked() {
                choose_size(app, size);
            }
        }
        ui_kit::text(ui, tr!(app, "render.output_presets_help"), ui_kit::Text::Note("render.output_presets_help"));
    });
}
pub(super) fn stage_tools(app: &mut SolveApp, ui: &mut egui::Ui) {
    let (size, _) = super::output_summary(app);
    let dropdown = ui_kit::compact_dropdown_menu(ui, "render_stage_size", &size, |ui| {
        for (key, label, size) in SIZE_PRESETS {
            let enabled =
                size.is_none_or(|(w, h)| cpu::size_selection_limits(app).fit(u64::from(w), u64::from(h), None) == Some((u64::from(w), u64::from(h))));
            let mark = size_mark(app, app.tr_by_id(label), size.map(|(w, h)| (u64::from(w), u64::from(h))));
            let response = ui.add_enabled_ui(enabled, |ui| ui_kit::list_picker(ui, key, mark.as_deref().unwrap_or(app.tr_by_id(label)), false)).inner;
            crate::scenario::publish_target(&format!("render:stage:size:{key}"), response.rect);
            let reason = size.map_or_else(String::new, |(w, h)| size_limit_reason(app, w, h));
            if response.backing_on_disabled_hover_text(reason).clicked() {
                choose_size(app, size);
                ui.close();
            }
        }
    });
    crate::scenario::publish_target("render:stage:size", dropdown.rect);
    studio::format_choices(app, ui);
    quality_choices(app, ui);
    let summary = check_summary(app);
    let response = ui_kit::button(ui, &summary, ui_kit::Button::Normal).backing_on_hover_text(tr!(app, "render.output_check_help"));
    crate::scenario::publish_target("render:stage:check", response.rect);
    if response.clicked() {
        let _ = app.run("view.render_select", json!({"kind":"check"}));
    }
}

struct CheckLine {
    key: &'static str,
    label: String,
    status: ui_kit::CheckStatus,
}
fn check_lines(app: &SolveApp) -> Vec<CheckLine> {
    use ui_kit::CheckStatus::{Error, Ok, Warning};
    if let Some(reason) = penumbra_quality_refusal(app) {
        return vec![CheckLine { key: "penumbra_quality", label: app.tr_by_id(reason).into(), status: Error }];
    }
    if app.render_workspace.view.method == ImageMethod::GpuRaytrace
        && let Some(key) = super::selected_path_host(app).pending_message_key()
    {
        return vec![CheckLine { key: "backend_pending", label: app.tr_by_id(key).into(), status: Warning }];
    }
    if let Err(error) = super::image_params(app) {
        return vec![CheckLine { key: "error", label: error, status: Error }];
    }
    let Some(check) = &app.render_workspace.view.inspector.checked else {
        return Vec::new();
    };
    if !check.current(app) || super::image_params(app).as_ref().ok() != Some(&check.request) {
        return vec![CheckLine { key: "stale", label: tr!(app, "render.review_stale").into(), status: Warning }];
    }
    if let Some(error) = check.reply["error"].as_str() {
        return vec![CheckLine { key: "error", label: error.into(), status: Error }];
    }
    let mut lines = vec![CheckLine { key: "ready", label: tr!(app, "render.output_ready").into(), status: Ok }];
    if let (Some(w), Some(h)) = (check.reply["request"]["width"].as_u64(), check.reply["request"]["height"].as_u64()) {
        let label = tr!("render.output_size_ok", width = &w.to_string(), height = &h.to_string());
        lines.push(CheckLine { key: "size", label, status: Ok });
    }
    if let Some(transparency) = check.reply["transparency"].as_str() {
        let key = match transparency {
            "physical_transmission" => "render.check_transmission",
            "opaque_only" => "render.check_opaque",
            _ => "render.check_sorted_alpha",
        };
        lines.push(CheckLine {
            key: "transparency",
            label: app.tr_by_id(key).into(),
            status: if transparency == "sorted_alpha_approximation" { Warning } else { Ok },
        });
    }
    if check.reply["welds_left_out"].as_bool() == Some(true) {
        lines.push(CheckLine { key: "welds", label: tr!("render.welds_left_out").into(), status: Warning });
    }
    if let Some(warnings) = check.reply["warnings"].as_array() {
        for warning in warnings.iter().take(32) {
            lines.push(CheckLine { key: "warning", label: warning.as_str().map_or_else(|| warning.to_string(), str::to_string), status: Warning });
        }
    }
    lines
}
fn output_check(app: &mut SolveApp, ui: &mut egui::Ui) {
    let lines = check_lines(app);
    if lines.is_empty() {
        ui_kit::text(ui, tr!(app, "render.children.not_checked"), ui_kit::Text::Inline);
        ui_kit::text(ui, tr!(app, "render.output_check_help"), ui_kit::Text::Note("render.output_check_help"));
    }
    for (index, line) in lines.iter().enumerate() {
        let key = format!("render:check:{}:{index}", line.key);
        let response = if line.status == ui_kit::CheckStatus::Error {
            ui_kit::check_status_line(ui, &key, &line.label, line.status)
        } else {
            ui_kit::check_line(ui, &key, &line.label, line.status == ui_kit::CheckStatus::Warning)
        };
        crate::scenario::publish_rect(&format!("render:check:{}", line.key), response.rect);
        check_note_link(app, ui, index, line);
    }
}
fn check_report(app: &SolveApp) -> Option<String> {
    let lines = check_lines(app);
    if lines.is_empty() {
        return None;
    }
    let mut report = tr!(app, "render.output_check").to_string();
    for line in lines {
        let status = line.status.text_marker();
        report.push_str(&format!("\n{status} {}", line.label));
    }
    let backend = app.session.render_backend();
    report.push_str(&format!("\n{}: {}", tr!(app, "cmd.render_backends"), backend.label));
    for executor in backend.executors.iter().take(16) {
        let status = match &executor.availability {
            super::Availability::Available => tr!(app, "render.output_backend_ready"),
            super::Availability::Unavailable { reason } => reason,
        };
        report.push_str(&format!("\n{}: {status}", executor.id.as_str()));
    }
    if let Some(check) = &app.render_workspace.view.inspector.checked {
        report.push_str(&format!("\n{}", check.reply));
    }
    if let Some(review) = &app.render_workspace.view.library.review
        && let library::review::Apply::Quality(quality) = &review.action
    {
        report.push_str(&format!("\n{}: {quality}", tr!(app, "render.quality_review")));
    }
    // The clipboard command accepts at most 64 KiB; truncate on character boundaries.
    let end = report.char_indices().map(|(i, _)| i).take_while(|i| *i <= 65536).last().unwrap_or(0);
    if report.len() > 65536 {
        report.truncate(end);
    }
    Some(report)
}

fn review_scene(app: &mut SolveApp, id: &str) -> Result<(), String> {
    let mut view = library::View::default();
    library::choose(app, &mut view, "native_scenes", id)?;
    library::review::light(app, &view, id)
}

pub(super) fn scene_resource(app: &mut SolveApp, ui: &mut egui::Ui, id: &str) {
    if ui_kit::button(ui, tr!(app, "render.scene_review"), ui_kit::Button::Enabled(app.render_workspace.view.method != ImageMethod::Raster)).clicked()
        && let Err(error) = review_scene(app, id)
    {
        app.set_status(error, true);
    }
}
pub(super) fn quality_resource(app: &mut SolveApp, ui: &mut egui::Ui, id: &str) {
    ui_kit::text(ui, tr!(app, "render.quality_projection_help"), ui_kit::Text::Note("render.quality_projection_help"));
    if ui_kit::button(ui, tr!(app, "render.quality_review"), ui_kit::Button::Enabled(app.render_workspace.view.method == ImageMethod::GpuRaytrace))
        .clicked()
        && let Err(error) = library::review::quality(app, id)
    {
        app.set_status(error, true);
    }
}
/// Share one non-camera numerical transaction between canonical presets and library reviews.
pub(super) fn apply_quality_transaction(app: &mut SolveApp, plan: &Value) -> Result<(), String> {
    let before = setups::draft(app)?;
    let previous = app.render_workspace.view.clone();
    let result = apply_quality(app, plan).and_then(|()| setups::persist_editor(app, &before));
    if let Err(error) = result {
        app.render_workspace.view = previous;
        return Err(error);
    }
    Ok(())
}

pub(super) fn apply_quality(app: &mut SolveApp, plan: &Value) -> Result<(), String> {
    if let Some(reason) = quality_sample_limit(app, plan) {
        return Err(reason.to_owned());
    }
    if app.render_workspace.view.method == ImageMethod::CpuRaytrace {
        return apply_cpu_quality(app, plan);
    }
    if app.render_workspace.view.method != ImageMethod::GpuRaytrace || plan["variant"] != "fixed_samples_png" {
        return Err(tr!("render.error_quality_method").into());
    }
    let u32_at = |section: &str, key: &str| {
        plan[section][key].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| tr!("render.error_quality_projection").to_string())
    };
    let (width, height, samples, depth, seed) = (
        u32_at("settings", "width")?,
        u32_at("settings", "height")?,
        u32_at("gpu_options", "samples")?,
        u32_at("gpu_options", "max_depth")?,
        u32_at("gpu_options", "seed")?,
    );
    let denoise = plan["gpu_options"]["denoise"].as_bool().ok_or(tr!("render.error_denoise_setting"))?;
    if super::penumbra_selected(app) && (denoise || super::quality::penumbra_denoise_requested(app)) {
        return Err(tr!(app, "render.penumbra.clear_denoise_required").to_string());
    }
    if !(1..=solidcraft_engine::render::job::MAX_SAMPLES_PER_PIXEL).contains(&samples)
        || !(1..=u32::from(solidcraft_engine::render::job::MAX_PATH_DEPTH)).contains(&depth)
        || solidcraft_engine::render::job::GPU_PATH_LIMITS.fit(u64::from(width), u64::from(height), None)
            != Some((u64::from(width), u64::from(height)))
    {
        return Err(tr!("render.error_quality_bounds").into());
    }
    let view = &mut app.render_workspace.view;
    view.draft.width = width;
    view.draft.height = height;
    view.samples = samples;
    view.max_depth = depth;
    view.seed = seed;
    view.studio.denoise = denoise;
    view.dirty = true;
    Ok(())
}
fn apply_cpu_quality(app: &mut SolveApp, plan: &Value) -> Result<(), String> {
    use solidcraft_engine::render::job::{CpuBudget, CpuProgressiveOptions, cpu_camera_sampling};
    let view = &app.render_workspace.view;
    if view.raytrace.progressive.is_none() {
        return Err(tr!(app, "render.cpu_quality_progressive_required").to_string());
    }
    if plan["variant"] != "cpu_progressive_png"
        || plan["cpu_context"] != json!({"minimum_budget":view.raytrace.budget,"adaptive":view.studio.adaptive})
    {
        return Err(tr!(app, "render.error_quality_projection").to_string());
    }
    let integer = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| tr!(app, "render.error_quality_projection").to_string());
    let width = integer(&plan["settings"]["width"])?;
    let height = integer(&plan["settings"]["height"])?;
    let progressive: CpuProgressiveOptions = serde_json::from_value(plan["cpu_options"]["progressive"].clone()).map_err(|error| error.to_string())?;
    let budget: CpuBudget = serde_json::from_value(plan["cpu_options"]["budget"].clone()).map_err(|error| error.to_string())?;
    if !CpuBudget::ALL.into_iter().skip_while(|b| *b != view.raytrace.budget).any(|b| b == budget) {
        return Err(tr!(app, "render.error_quality_bounds").to_string());
    }
    let sampling = cpu_camera_sampling(Some(progressive), view.studio.adaptive, budget).map_err(|error| error.to_string())?;
    let (trace_width, trace_height) =
        solidcraft_engine::render::job::supersampled_dimensions(width, height, view.studio.supersampling).map_err(|error| error.to_string())?;
    budget.validate_image(trace_width, trace_height, sampling).map_err(|error| error.to_string())?;
    if view.studio.denoise {
        solidcraft_engine::render::job::validate_cpu_denoise_image(trace_width, trace_height).map_err(|error| error.to_string())?;
    }
    let view = &mut app.render_workspace.view;
    view.draft.width = width;
    view.draft.height = height;
    view.raytrace.progressive = Some(progressive);
    view.raytrace.budget = budget;
    view.dirty = true;
    Ok(())
}
fn diagnostics(app: &mut SolveApp, ui: &mut egui::Ui) {
    let request = super::image_request(app);
    let job = app
        .render_workspace
        .view
        .job
        .or(app.render_workspace.view.completed)
        .and_then(|job| app.session.execute("render.status", &json!({"job":job})).ok());
    for (key, value) in [("render.children.copy_request", request.as_ref().ok()), ("render.children.copy_job", job.as_ref())] {
        let response = ui_kit::button(ui, app.tr_by_id(key), ui_kit::Button::Enabled(value.is_some()));
        crate::scenario::publish_target(
            if key == "render.children.copy_request" { "render:check:copy-request" } else { "render:check:copy-job" },
            response.rect,
        );
        if response.clicked()
            && let Some(value) = value
        {
            copy_json(app, ui, value);
        }
    }
    if let Err(error) = &request {
        ui_kit::text(ui, error, ui_kit::Text::Error("render.native-error"));
    }
    if let Ok(value) = request {
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        ui_kit::read_only_text(ui, &text);
    }
    if let Some(check) = &app.render_workspace.view.inspector.checked {
        json_details(app, ui, "render.diag_preflight_details", &check.reply);
    }
    cpu::checked_status(app, ui, super::image_params(app).as_ref().ok());
    if let Some(job) = job {
        cpu::captured_status(app, ui, &job);
        json_details(app, ui, "render.diag_job_details", &job);
    }
    for key in ["render.adaptive_pending", "render.exr_pending"] {
        ui_kit::text(ui, app.tr_by_id(key), ui_kit::Text::Note(key));
    }
    let glass = match app.render_workspace.view.method {
        ImageMethod::Raster => "render.output_raytrace_only",
        ImageMethod::CpuRaytrace => "render.check_glass_cpu",
        ImageMethod::GpuRaytrace => "render.check_glass_gpu",
    };
    ui_kit::text(ui, app.tr_by_id(glass), ui_kit::Text::Note(glass));
    if app.render_workspace.view.method != ImageMethod::Raster {
        let key = "render.check_media_scope";
        ui_kit::text(ui, app.tr_by_id(key), ui_kit::Text::Note(key));
    }
    for key in ["render.check_media_remaining", "render.queue_pending"] {
        ui_kit::text(ui, app.tr_by_id(key), ui_kit::Text::Note(key));
    }
    browse_button(app, ui, "capabilities", "render.browse_capabilities");
    library::inspect_kinds(app, ui, &["capabilities"]);
}
fn copy_json(app: &mut SolveApp, _ui: &mut egui::Ui, value: &Value) {
    if let Ok(text) = serde_json::to_string_pretty(value)
        && let Err(error) = app.run("render.preflight.copy", json!({"text":text}))
    {
        app.set_status(error, true);
    }
}
fn json_details(app: &SolveApp, ui: &mut egui::Ui, key: &str, value: &Value) {
    let title = app.tr_by_id(key).to_string();
    ui_kit::section(ui, key, &title, false, |ui| {
        let text = serde_json::to_string_pretty(value).unwrap_or_default();
        ui_kit::read_only_text(ui, &text);
    });
}
#[cfg(test)]
#[path = "render_workspace_inspector_tests.rs"]
mod tests;

pub(super) fn fit_subject(app: &mut SolveApp) -> Result<(), String> {
    // Capture the current navigation orientation before the engine's view command, which fits
    // the product to the picture's aspect: what the preview frames and Export PNG writes.
    app.run("render.camera.set", json!({"camera":app.cam}))?;
    app.run("render.camera.fit", json!({"aspect":super::image_aspect(&app.render_workspace.view.draft)}))?;
    app.follow_view_request(false);
    app.fit_view();
    Ok(())
}

/// Revert accepts only the restored camera as clean. Numerical and temporary
/// material drafts retain their independent dirty state and confirmation guard.
pub(super) fn restore_saved_camera(app: &mut SolveApp, name: &str) -> Result<(), String> {
    app.run("render.settings.apply", json!({"name":name}))?;
    app.follow_view_request(false);
    app.ui.perspective = app.cam.fov > 0.0;
    if app.render_workspace.view.name == name
        && let Some(clean) = &mut app.render_workspace.view.clean_setup
    {
        clean.camera = app.cam;
    }
    setups::refresh_dirty(app);
    Ok(())
}

pub(super) fn restore_camera(app: &mut SolveApp) -> Result<(), String> {
    let name = app.render_workspace.view.name.clone();
    restore_saved_camera(app, &name)
}
pub(super) fn confirmation_open(app: &SolveApp) -> bool {
    app.render_workspace.view.inspector.pending.is_some()
        || app.render_workspace.view.save_shot_name.is_some()
        || materials::confirmation_open(app)
        || library::review_open(app)
        || super::assign::replacement_open(app)
}
pub(super) fn reveal(app: &mut SolveApp, section: &'static str) {
    app.render_workspace.view.inspector.reveal = Some(section);
}
fn reveal_section(app: &mut SolveApp, ui: &mut egui::Ui, section: &'static str) {
    if app.render_workspace.view.inspector.reveal == Some(section) {
        let identity = ui.make_persistent_id(section);
        ui.ctx().data_mut(|data| data.insert_persisted(identity, true));
        ui.scroll_to_cursor(Some(egui::Align::Min));
        app.render_workspace.view.inspector.reveal = None;
    }
}

fn gpu_status(app: &mut SolveApp, ui: &mut egui::Ui) {
    match super::selected_path_host(app) {
        super::PathHost::Preparing(_, started) => super::setup_progress(ui, app, *started),
        super::PathHost::Failed(error) => {
            ui_kit::text(ui, &format!("{}: {error}", tr!(app, "render.gpu_path_failed")), ui_kit::Text::Error("render.gpu_path_failed"));
            super::retry_crashed_setup(app, ui);
            super::backend_recovery(app, ui);
        }
        super::PathHost::NotStarted if app.render_workspace.view.method == ImageMethod::GpuRaytrace => {
            let key = if super::penumbra_selected(app) { "render.penumbra.click_to_prepare" } else { "render.gpu_path_not_started" };
            ui_kit::text(ui, app.tr_by_id(key), ui_kit::Text::Note(key));
        }
        super::PathHost::NotStarted | super::PathHost::Ready(_) => {}
    }
}
