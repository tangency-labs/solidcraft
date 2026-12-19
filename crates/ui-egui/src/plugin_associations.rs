//! Association consent is rendered with plugin approval and on its Preferences card.
use crate::{SolveApp, ui_kit};
use serde_json::json;
use std::collections::BTreeSet;

pub(crate) fn extensions(entries: &[solidcraft_engine::plugin::Entry]) -> BTreeSet<String> {
    entries.iter().filter(|e| e.kind == solidcraft_engine::plugin::EntryKind::Importer).flat_map(|e| e.extensions.clone()).collect()
}
pub(crate) fn default_selected(extension: &str) -> bool {
    !matches!(extension, "asm" | "prt")
}
/// Draw only newly claimed extensions. Answers are recorded by the caller after approval.
pub(crate) fn offer(app: &mut SolveApp, ui: &mut egui::Ui, id: &str, claims: &BTreeSet<String>) -> BTreeSet<String> {
    if !app.preferences.plugin_file_associations {
        return BTreeSet::new();
    }
    let seen = app.preferences.plugin_association_offers.get(id).cloned().unwrap_or_default();
    let new: BTreeSet<_> = claims.difference(&seen).cloned().collect();
    if new.is_empty() {
        return new;
    }
    if !solidcraft_engine::plugin::associations::supported() {
        ui.label(tr!("ui.plugin_associations_unavailable"));
        return BTreeSet::new();
    }
    ui.label(tr!("ui.plugin_associations_offer"));
    let draft = app.plugin_menu.association_drafts.entry(id.into()).or_insert_with(|| new.iter().filter(|e| default_selected(e)).cloned().collect());
    for extension in &new {
        let mut checked = draft.contains(extension);
        let response = ui_kit::checkbox(ui, &format!(".{extension}"), &mut checked);
        crate::scenario::publish_target(&format!("associations:{id}:{extension}"), response.rect);
        if checked {
            draft.insert(extension.clone());
        } else {
            draft.remove(extension);
        }
    }
    draft.intersection(&new).cloned().collect()
}
pub(crate) fn apply(app: &mut SolveApp, id: &str, selected: BTreeSet<String>) {
    if !selected.is_empty() && !app.preferences.plugin_file_associations {
        return;
    }
    if let Err(error) = crate::plugins::start_package(
        app,
        "plugin.set_associations",
        json!({"plugin":id,"extensions":selected}),
        crate::plugins::PackageAction::Associations,
    ) {
        app.set_status(error, true);
    }
}
pub(crate) fn card(app: &mut SolveApp, ui: &mut egui::Ui, plugin: &crate::plugins::Plugin) {
    let claims = extensions(&plugin.entries);
    if claims.is_empty() || !app.preferences.plugin_file_associations {
        return;
    }
    if !solidcraft_engine::plugin::associations::supported() {
        ui.label(tr!("ui.plugin_associations_unavailable"));
        return;
    }
    if !crate::plugins::enabled(app, &plugin.id) {
        return;
    }
    let seen = app.preferences.plugin_association_offers.get(&plugin.id).cloned().unwrap_or_default();
    let new: BTreeSet<_> = claims.difference(&seen).cloned().collect();
    if !new.is_empty() {
        let selected = offer(app, ui, &plugin.id, &claims);
        let add = ui.button(tr!("ui.plugin_associations_add"));
        let decline = ui.button(tr!("ui.plugin_associations_not_now"));
        crate::scenario::publish_target(&format!("associations:{}:add", plugin.id), add.rect);
        crate::scenario::publish_target(&format!("associations:{}:decline", plugin.id), decline.rect);
        if add.clicked() || decline.clicked() {
            app.plugin_menu.association_drafts.remove(&plugin.id);
            app.preferences.plugin_association_offers.entry(plugin.id.clone()).or_default().extend(new);
            if add.clicked() {
                let mut added = solidcraft_engine::plugin::associations::status(&app.session, &plugin.id)
                    .ok()
                    .map(|s| s.extensions.into_iter().filter(|e| e.added).map(|e| e.extension).collect::<BTreeSet<_>>())
                    .unwrap_or_default();
                added.extend(selected);
                apply(app, &plugin.id, added);
            }
        }
    }
    ui.label(tr!("ui.plugin_associations_heading"));
    if let Ok(status) = solidcraft_engine::plugin::associations::status(&app.session, &plugin.id) {
        let mut added: BTreeSet<_> = status.extensions.iter().filter(|e| e.added).map(|e| e.extension.clone()).collect();
        let mut changed = false;
        for extension in status.extensions {
            let mut checked = extension.added;
            if ui_kit::checkbox(ui, &format!(".{}", extension.extension), &mut checked).changed() {
                changed = true;
                if checked {
                    added.insert(extension.extension);
                } else {
                    added.remove(&extension.extension);
                }
            }
        }
        if changed {
            apply(app, &plugin.id, added);
        }
    }
    let choices: Vec<_> = app
        .preferences
        .plugin_importer_choice
        .iter()
        .filter(|(_, id)| id.starts_with(&format!("{}.", plugin.id)))
        .map(|(e, id)| (e.clone(), id.clone()))
        .collect();
    for (extension, id) in choices {
        ui.horizontal(|ui| {
            ui.label(format!(".{extension}: {id}"));
            if ui.button(tr!("ui.plugin_import_clear")).clicked() {
                app.preferences.plugin_importer_choice.remove(&extension);
            }
        });
    }
}

/// Reconcile switches changed through Preferences' programmatic surface as well as its cards.
pub(crate) fn tick(app: &mut SolveApp) {
    if crate::plugins::busy(app) || !app.plugin_menu.loaded {
        return;
    }
    if !app.preferences.plugin_file_associations {
        let registered = app.plugin_menu.listed.iter().find_map(|plugin| {
            solidcraft_engine::plugin::associations::status(&app.session, &plugin.id)
                .ok()
                .filter(|status| status.extensions.iter().any(|extension| extension.added))
                .map(|_| plugin.id.clone())
        });
        if let Some(id) = registered {
            apply(app, &id, Default::default());
        }
        return;
    }
    let disabled = app.preferences.disabled_plugins.clone();
    let newly_disabled: Vec<_> = disabled.difference(&app.plugin_menu.association_disabled).cloned().collect();
    for id in newly_disabled {
        if app.plugin_menu.listed.iter().any(|plugin| plugin.id == id) {
            apply(app, &id, Default::default());
            app.plugin_menu.association_disabled.insert(id);
            return;
        }
    }
    app.plugin_menu.association_disabled = disabled;
}
