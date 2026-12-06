//! Output choices are local to the Animation workspace. The CAD timeline never
//! reads them, and selecting a render preset does not edit the document.
use crate::render_quick_catalog::QUALITY_IDS;
use crate::render_quick_catalog::{QUICK_ENVIRONMENTS, QUICK_QUALITIES, SIZE_PRESETS};
use crate::{SolveApp, ui_kit};
#[cfg(test)]
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    Cad,
    Penumbra,
}

pub(crate) struct ExportSettings {
    backend: Backend,
    pub(crate) size: (u32, u32),
    custom: bool,
    quality: usize,
    environment: Option<usize>,
    shot: Option<String>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self { backend: Backend::Cad, size: (1920, 1080), custom: false, quality: 1, environment: None, shot: None }
    }
}

pub(crate) enum Action {
    Cad,
    Video(crate::animation_video::Options),
}

impl ExportSettings {
    fn video_options(&self) -> crate::animation_video::Options {
        crate::animation_video::Options {
            size: self.size,
            quality: QUALITY_IDS[self.quality],
            environment: self.environment.map(|index| QUICK_ENVIRONMENTS[index].2),
            shot: self.shot.clone(),
        }
    }

    fn max_side(&self) -> u32 {
        if self.backend == Backend::Cad { solidcraft_engine::schema::motion_animation::MAX_SIDE } else { 8192 }
    }

    fn accepts_cad_size(&self) -> bool {
        self.backend == Backend::Cad && self.size.0 <= self.max_side() && self.size.1 <= self.max_side()
    }

    // IDs, rather than presentation names or a copy of the numeric sampling budget.
    // The following Penumbra export slice consumes this plan with render.quality.prepare.
    #[cfg(test)]
    fn penumbra_options(&self) -> Value {
        json!({
            "width": self.size.0, "height": self.size.1,
            "quality": QUALITY_IDS[self.quality],
            "environment": self.environment.map(|index| QUICK_ENVIRONMENTS[index].2),
        })
    }
}

fn pick(ui: &mut egui::Ui, target: &str, label: &str, selected: bool) -> bool {
    let r = ui_kit::list_picker(ui, target, label, selected);
    crate::scenario::publish_target(target, r.rect);
    r.clicked()
}

pub(crate) fn show(app: &SolveApp, ui: &mut egui::Ui, id: egui::Id, state: &mut ExportSettings, can_export: bool) -> Option<Action> {
    ui_kit::section(ui, id.with("animation_export"), tr!(app, "animation.workspace.export_settings"), true, |ui| {
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            let backend = if state.backend == Backend::Cad { tr!(app, "animation.workspace.export_cad") } else { "Penumbra" };
            let response = ui_kit::compact_dropdown_menu(ui, id.with("export_backend"), backend, |ui| {
                for (value, label, target) in [
                    (Backend::Cad, tr!(app, "animation.workspace.export_cad"), "animation:export:cad"),
                    (Backend::Penumbra, "Penumbra", "animation:export:penumbra"),
                ] {
                    if pick(ui, target, label, state.backend == value) {
                        state.backend = value;
                    }
                }
            });
            crate::scenario::publish_target("animation:export:backend", response.rect);

            let matched = SIZE_PRESETS.iter().find(|(_, _, size)| !state.custom && *size == Some(state.size));
            let (w, h) = state.size;
            let name = matched.map_or_else(|| tr!(app, "render.size_custom"), |(_, label, _)| app.tr_by_id(label));
            let response = ui_kit::compact_dropdown_menu(
                ui,
                id.with("export_size"),
                &format!("{}: {name} · {w} × {h}", tr!(app, "render.quick_resolution")),
                |ui| {
                    for (key, label, size) in SIZE_PRESETS {
                        let title = size.map_or_else(|| app.tr_by_id(label).to_owned(), |(w, h)| format!("{} · {w} × {h}", app.tr_by_id(label)));
                        let max = state.max_side();
                        let allowed = size.is_none_or(|(w, h)| w <= max && h <= max);
                        if ui
                            .add_enabled_ui(allowed, |ui| {
                                pick(ui, &format!("animation:export:size:{key}"), &title, matched.is_some_and(|(selected, _, _)| *selected == key))
                            })
                            .inner
                        {
                            state.custom = size.is_none();
                            if let Some(size) = size {
                                state.size = size;
                            }
                        }
                    }
                },
            );
            crate::scenario::publish_target("animation:export:size", response.rect);

            if state.backend == Backend::Penumbra {
                let quality = app.tr_by_id(QUICK_QUALITIES[state.quality].1);
                let response = ui_kit::compact_dropdown_menu(
                    ui,
                    id.with("export_quality"),
                    &format!("{}: {quality}", tr!(app, "render.output_quality")),
                    |ui| {
                        for (i, (key, label)) in QUICK_QUALITIES.into_iter().enumerate() {
                            if pick(ui, &format!("animation:export:quality:{key}"), app.tr_by_id(label), state.quality == i) {
                                state.quality = i;
                            }
                        }
                    },
                );
                crate::scenario::publish_target("animation:export:quality", response.rect);
                let label = state.environment.map_or_else(|| tr!(app, "animation.workspace.export_scene"), |i| app.tr_by_id(QUICK_ENVIRONMENTS[i].1));
                let response = ui_kit::compact_dropdown_menu(ui, id.with("export_environment"), label, |ui| {
                    if pick(ui, "animation:export:environment:scene", tr!(app, "animation.workspace.export_scene"), state.environment.is_none()) {
                        state.environment = None;
                    }
                    for (i, &(key, label, _)) in QUICK_ENVIRONMENTS.iter().enumerate() {
                        if pick(ui, &format!("animation:export:environment:{key}"), app.tr_by_id(label), state.environment == Some(i)) {
                            state.environment = Some(i);
                        }
                    }
                });
                crate::scenario::publish_target("animation:export:environment", response.rect);
                let shot = state.shot.as_deref().map_or_else(|| tr!(app, "animation.workspace.export_current_view"), |name| name);
                let shot = ui_kit::ellipsize_middle(ui, shot, egui::FontId::default(), 150.0);
                let response = ui_kit::compact_dropdown_menu(ui, id.with("animation_export_shot"), &shot, |ui| {
                    if pick(ui, "animation:export:shot:current", tr!(app, "animation.workspace.export_current_view"), state.shot.is_none()) {
                        state.shot = None;
                    }
                    for (name, setup) in &app.session.doc.render.setups {
                        if !matches!(setup.job, Some(solidcraft_engine::doc::render_settings::RenderJob::GpuPath { .. })) {
                            continue;
                        }
                        if pick(ui, &format!("animation:export:shot:{name}"), name, state.shot.as_ref() == Some(name)) {
                            state.shot = Some(name.to_owned());
                        }
                    }
                });
                crate::scenario::publish_target("animation:export:shot", response.rect);
                let ready = crate::render_workspace::animation_video_available(app);
                let button = ui_kit::compact_icon_label_button(ui, tr!(app, "animation.workspace.export_mp4"), "export", can_export && ready);
                crate::scenario::publish_target("animation:export:video", button.rect);
                if button.clicked() {
                    action = Some(Action::Video(state.video_options()));
                }
            } else {
                let button = ui_kit::compact_icon_label_button(
                    ui,
                    tr!(app, "animation.workspace.export_viewport"),
                    "export",
                    can_export && state.accepts_cad_size(),
                );
                crate::scenario::publish_target("animation:export:viewport", button.rect);
                if button.clicked() {
                    action = Some(Action::Cad);
                }
            }
        });
        if state.custom {
            let max = state.max_side();
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut state.size.0).range(16..=max).suffix(" px"));
                ui.label("×");
                ui.add(egui::DragValue::new(&mut state.size.1).range(16..=max).suffix(" px"));
            });
        }
        action
    })
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quality_and_environment_do_not_change_resolution() {
        let mut s = ExportSettings::default();
        assert_eq!(s.penumbra_options(), json!({"width":1920,"height":1080,"quality":"Q-002","environment":null}));
        s.quality = 2;
        s.environment = Some(1);
        assert_eq!(s.penumbra_options(), json!({"width":1920,"height":1080,"quality":"Q-003","environment":"NATIVE-STUDIO-006"}));
        s.size = (7680, 4320);
        assert!(!s.accepts_cad_size());
    }
}
