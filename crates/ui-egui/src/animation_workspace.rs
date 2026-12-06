//! Experimental animation workspace entry for native motion tools.
//! The existing Motion Study dialog owns transport, editing, pose preview, and
//! timeline semantics. This module owns only selection and workspace navigation.

use crate::SolveApp;
use crate::ui_kit::{Button, button};
use serde_json::{Value, json};
use solidcraft_views::ViewKind;

pub(crate) fn enabled() -> bool {
    std::env::var_os("SOLIDCRAFT_EXPERIMENTAL_ANIMATION").as_deref() == Some(std::ffi::OsStr::new("1"))
}

pub(crate) fn available(app: &SolveApp) -> bool {
    enabled() && app.preferences.workspace_follows_view
}

pub(crate) fn active(app: &SolveApp) -> bool {
    available(app) && app.docs.views.active().kind == ViewKind::Animation
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clip {
    Study(u64),
    Exploded(u64),
}

impl Clip {
    fn selector(self, back: bool) -> Value {
        match self {
            Self::Study(id) => json!({"study":id}),
            Self::Exploded(id) => json!({"view":id,"back":back}),
        }
    }
}

fn choose(clips: &[(Clip, String)], prior: Option<Clip>) -> Option<Clip> {
    prior.filter(|id| clips.iter().any(|(clip, _)| clip == id)).or_else(|| clips.first().map(|(clip, _)| *clip))
}

fn open_timeline(app: &mut SolveApp, selected: Option<Clip>) {
    app.start("motion.study");
    if let Some(Clip::Study(id)) = selected
        && let Some(crate::dialogs::Kind::Motion(dialog)) = app.dialog.as_mut().map(|d| &mut d.kind)
        && let Err(error) = crate::dialogs_motion::preset(&app.session, dialog, &json!({"study":id}))
    {
        app.set_status(error, true);
    }
}

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let sources = &app.session.doc.assembly;
    let clips: Vec<_> = sources.studies.iter().map(|s| (Clip::Study(s.id), s.name.clone()))
        .chain(sources.exploded.iter().map(|v| (Clip::Exploded(v.id), v.name.clone())))
        .collect();
    let id = ui.id().with(("native_animation", app.session.uid, app.docs.views.active().id));
    let prior = ui.data_mut(|d| d.get_temp::<Clip>(id));
    let mut selected = choose(&clips, prior);
    let mut back = ui.data_mut(|d| d.get_temp::<bool>(id.with("return"))).unwrap_or_default();
    let idle = crate::workspace::switcher_available(app) && app.dialog.is_none() && app.tool.is_none();
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr!(app, "tab_strip.workspace_animation"));
        let selected_text = selected.and_then(|id| clips.iter().find(|(clip, _)| *clip == id)).map_or("No saved clip", |(_, name)| name.as_str());
        ui.add_enabled_ui(idle && !clips.is_empty(), |ui| {
            egui::ComboBox::from_id_salt(id).selected_text(selected_text).show_ui(ui, |ui| {
                for (clip, name) in &clips {
                    let group = match clip { Clip::Study(_) => "Study", Clip::Exploded(_) => "Exploded view" };
                    ui.selectable_value(&mut selected, Some(*clip), format!("{group} · {name}"));
                }
            });
        });
        if button(ui, "Motion study / timeline", Button::Enabled(idle)).clicked() {
            open_timeline(app, selected);
        }
        if button(ui, "Exploded view", Button::Enabled(idle)).clicked() {
            app.start("explode.create");
        }
        if matches!(selected, Some(Clip::Exploded(_))) {
            crate::ui_kit::checkbox(ui, "Come back together", &mut back);
        }
        if button(ui, "Export viewport animation…", Button::Enabled(idle && selected.is_some())).clicked()
            && let Some((clip, name)) = selected.and_then(|id| clips.iter().find(|(clip, _)| *clip == id))
        {
            crate::dialogs_motion::export_saved_animation(app, clip.selector(back), name);
        }
    });
    ui.small("Viewport GIF / APNG only. Penumbra frame export and camera / light tracks are not wired here yet.");
    if let Some(clip) = selected {
        ui.data_mut(|d| d.insert_temp(id, clip));
    }
    ui.data_mut(|d| d.insert_temp(id.with("return"), back));
    let rect = ui.available_rect_before_wrap();
    let mut viewport = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    crate::viewport::show(app, &mut viewport);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_stable_across_reorder_and_revalidates_deleted_clip() {
        let study = Clip::Study(31);
        let exploded = Clip::Exploded(31);
        let clips = [(exploded, "same name".into()), (study, "same name".into())];
        assert_eq!(choose(&clips, Some(study)), Some(study));
        assert_eq!(choose(&clips[..1], Some(study)), Some(exploded));
        assert_eq!(choose(&[], Some(study)), None);
    }
    #[test]
    fn saved_motion_selectors_do_not_confuse_studies_with_explosion() {
        assert_eq!(Clip::Study(3).selector(true), json!({"study":3}));
        assert_eq!(Clip::Exploded(3).selector(true), json!({"view":3,"back":true}));
    }
}
