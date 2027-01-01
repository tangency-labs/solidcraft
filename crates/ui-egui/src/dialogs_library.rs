//! The first local appearance-library consumer, inside the existing Appearance panel.
use crate::dialogs::tool_body::ToolBody;
#[cfg(not(target_arch = "wasm32"))]
use crate::dialogs_appearance::selected_params;
use crate::tool_form::Field;
#[cfg(not(target_arch = "wasm32"))]
use crate::tool_form::{Accessory, CatalogItem, Content};
use crate::{SolveApp, dialogs_appearance::Ap, selection::SelInput};
use serde_json::json;
use solidcraft_engine::io::catalog::Catalog;
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_engine::io::catalog::Definition;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct LocalLibrary {
    /// A delayed picker may update only the editor that requested it.
    token: Arc<()>,
    pub search: String,
    pub path: String,
    pub catalog: Option<Catalog>,
    pub selected: Option<String>,
    pub overwrite: bool,
    pub materials: bool,
    pub material_name: String,
    /// The remembered library (`Prefs::appearance_library`) was looked at when the panel opened.
    pub restored: bool,
}

/// Hand the kept local library (`Prefs::appearance_library`) to `session`, so
/// `appearance.assign` finds its looks by name (#23643).
pub(crate) fn sync(session: &mut solidcraft_engine::Session, prefs: &crate::prefs::Prefs) {
    if session.appearance_library.as_deref().unwrap_or_default() != prefs.appearance_library {
        session.appearance_library = (!prefs.appearance_library.is_empty()).then(|| prefs.appearance_library.clone());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn visible_entry(entry: &solidcraft_engine::io::catalog::Entry, materials: bool, query: &str) -> bool {
    matches!(&entry.definition, Definition::Material(_)) == materials
        && (entry.definition.name().to_lowercase().contains(query) || entry.id.to_lowercase().contains(query))
}

fn display_order(mut catalog: Catalog) -> Catalog {
    catalog.entries.sort_by(|a, b| a.definition.name().cmp(b.definition.name()).then_with(|| a.id.cmp(&b.id)));
    catalog
}

fn editor<'a>(app: &'a mut SolveApp, token: &Arc<()>) -> Option<&'a mut Ap> {
    let crate::dialogs::Kind::Appearance(k) = &mut app.dialog.as_mut()?.kind else { return None };
    Arc::ptr_eq(&k.local.token, token).then_some(k)
}

/// Parameterless UI activation of the existing export command. JSON execution never picks files.
pub(crate) fn start_export(app: &mut SolveApp) {
    let origin = app.session.doc.clone();
    app.pick_save("my-library.solidcraft-library.json", &["json"], move |app, path| {
        if let Some(path) = path
            && Arc::ptr_eq(&origin, &app.session.doc)
            && let Err(error) = app.run("library.export", json!({"path":path,"overwrite":false}))
        {
            app.set_status(error, true);
        }
    });
}

fn save_library(app: &mut SolveApp, token: Arc<()>, overwrite: bool) {
    let origin = app.session.doc.clone();
    app.pick_save("my-library.solidcraft-library.json", &["json"], move |app, path| {
        let Some(path) = path else { return };
        if !Arc::ptr_eq(&origin, &app.session.doc) {
            app.set_status(tr!(app, "library.export_design_changed"), true);
            return;
        }
        match app.run("library.export", json!({"path":path,"overwrite":overwrite})) {
            Ok(result) => {
                let parsed = result.get("catalog").cloned().and_then(|v| serde_json::from_value::<Catalog>(v).ok()).map(display_order);
                let count = parsed.as_ref().map_or(0, |c| c.entries.len());
                let note = tr!(app, "library.saved", count = &count.to_string());
                if let Some(k) = editor(app, &token) {
                    k.local.path = path;
                    k.local.catalog = parsed;
                    k.local.selected = None;
                    k.local.search.clear();
                    k.note = Some(note);
                }
            }
            Err(error) => {
                if let Some(k) = editor(app, &token) {
                    k.note = Some(error);
                }
            }
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn open_library(app: &mut SolveApp, token: Arc<()>) {
    app.pick_open(move |app, path| {
        let Some(path) = path else { return };
        let Some(k) = editor(app, &token) else { return };
        let mut local = k.local.clone();
        local.path = path;
        local.catalog = None;
        local.selected = None;
        let note = load(app, &mut local).unwrap_or_else(|error| error);
        if let Some(k) = editor(app, &token) {
            k.local = local;
            k.note = Some(note);
        }
    });
}

/// Exports the design's library to `path` and shows it as the local library.
fn export(app: &mut SolveApp, k: &mut Ap, path: String, overwrite: bool) {
    k.note = Some(match app.run("library.export", json!({"path":path,"overwrite":overwrite})) {
        Ok(result) => {
            let parsed = result.get("catalog").cloned().and_then(|v| serde_json::from_value::<Catalog>(v).ok()).map(display_order);
            let count = parsed.as_ref().map_or(0, |c| c.entries.len());
            k.local.path = path;
            k.local.catalog = parsed;
            k.local.selected = None;
            k.local.search.clear();
            tr!(app, "library.saved", count = &count.to_string())
        }
        Err(error) => error,
    });
}

/// The first time the panel draws, the library it was asked to keep (`Prefs::appearance_library`) is
/// loaded again, unless a library is already named. A library that no longer reads says why in the note.
#[cfg(not(target_arch = "wasm32"))]
fn restore(app: &mut SolveApp, k: &mut Ap) {
    if std::mem::replace(&mut k.local.restored, true) || !k.local.path.is_empty() || app.preferences.appearance_library.is_empty() {
        return;
    }
    k.local.path = app.preferences.appearance_library.clone();
    k.note = Some(load(app, &mut k.local).unwrap_or_else(|error| error));
}

/// The appearances of the loaded local library, as the panel's swatches show them.
pub(crate) fn local_looks(k: &Ap) -> Vec<crate::dialogs_appearance::Look> {
    k.local
        .catalog
        .iter()
        .flat_map(|catalog| &catalog.entries)
        .filter_map(|entry| match &entry.definition {
            solidcraft_engine::io::catalog::Definition::Appearance(look) => Some(crate::dialogs_appearance::Look {
                preset: None,
                name: look.name.clone(),
                category: catalog_name(k),
                color: look.color,
                opacity: look.opacity,
                pbr: look.pbr,
                emissive: None,
            }),
            _ => None,
        })
        .collect()
}

fn catalog_name(k: &Ap) -> String {
    k.local.catalog.as_ref().map(|c| c.name.clone()).unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn load(app: &mut SolveApp, library: &mut LocalLibrary) -> Result<String, String> {
    let result = app.run("library.inspect", json!({"path":library.path}))?;
    let catalog: Catalog = serde_json::from_value(result.get("catalog").cloned().ok_or("Library response is missing")?).map_err(|e| e.to_string())?;
    let note = tr!(app, "library.opened", name = &catalog.name, count = &catalog.entries.len().to_string());
    library.catalog = Some(display_order(catalog));
    library.selected = None;
    library.search.clear();
    Ok(note)
}

/// Shared export fields for local and browser sessions.
fn export_fields<'a>(overwrite: &'a mut bool, save: &'a mut bool) -> Vec<Field<'a>> {
    vec![
        Field::toggle("library_overwrite", "Replace existing library file", overwrite),
        Field::action("library_export", "Export design library...", true, save).target("library:export"),
        Field::hint(
            "library_export_hint",
            solidcraft_ui_text::tr_label("Apply your appearance first. Exports assigned appearances and materials created in this design."),
        ),
    ]
}

#[cfg(target_arch = "wasm32")]
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Ap, _: &[SelInput]) {
    let mut save = false;
    let mut fields = vec![Field::hint(
        "library_platform",
        solidcraft_ui_text::tr_label("Open local libraries in the desktop app. You can export this design's library here."),
    )];
    fields.extend(export_fields(&mut k.local.overwrite, &mut save));
    host.show([Field::section("local_library", "Local library", true, fields)]);
    if save {
        export_selected(app, k);
    }
}

fn export_selected(app: &mut SolveApp, k: &mut Ap) {
    if app.services.pick_save.is_some() {
        save_library(app, k.local.token.clone(), k.local.overwrite);
    } else if !k.local.path.is_empty() {
        export(app, k, k.local.path.clone(), k.local.overwrite);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Ap, inputs: &[SelInput]) {
    restore(app, k);
    let local = &k.local;
    let path = local.path.clone();
    let search = local.search.clone();
    let materials = local.materials;
    let kept = !path.is_empty() && path == app.preferences.appearance_library;
    let picked = inputs.first().map(|input| input.items.as_slice()).unwrap_or_default();
    let selected = selected_params(&app.session.doc, k, picked);
    let entry = local
        .catalog
        .as_ref()
        .and_then(|cat| {
            cat.entries.iter().find(|e| Some(&e.id) == local.selected.as_ref() && matches!(&e.definition, Definition::Material(_)) == materials)
        })
        .cloned();
    let (mut open, mut load_selected, mut apply, mut copy, mut save, mut keep) = (false, false, false, false, false, kept);
    let mut chosen = None;
    let mut activated = false;
    let material = entry.as_ref().and_then(|entry| if let Definition::Material(m) = &entry.definition { Some(m) } else { None });
    let density = material.map(|m| format!("{}: {} g/cm³", tr!("material.editor.assigned_density"), m.density_g_cm3));
    let record = material.and_then(|m| m.physical_card.as_ref());
    let make_report = || record.map(crate::material_card_review::record_rows).unwrap_or_default();
    let can_import = entry.is_some() && !local.material_name.trim().is_empty();
    let mut fields = vec![
        Field::text("library_path", "Library file", &mut k.local.path, "Library file").target("library:path"),
        Field::action("library_open", "Open library...", true, &mut open),
        Field::action("library_load", "Load library", !path.is_empty(), &mut load_selected).target("library:load"),
        Field::toggle("library_keep", tr!(app, "appearance.keep_library"), &mut keep)
            .enabled(k.local.catalog.is_some() || kept)
            .target("library:keep"),
    ];
    if let Some(catalog) = &k.local.catalog {
        fields.extend([
            Field::hint("library_name", &catalog.name),
            Field::toggle("library_materials", "Physical material definitions", &mut k.local.materials).target("library:materials"),
            Field::content(
                "library_search",
                Content::Filter { label: "Search this library", query: &mut k.local.search, placeholder: "Search this library" },
            )
            .target("library:search"),
        ]);
        let query = search.trim().to_lowercase();
        let items: Vec<_> = catalog
            .entries
            .iter()
            .filter(|entry| visible_entry(entry, materials, &query))
            .enumerate()
            .map(|(index, entry)| {
                let appearance = match &entry.definition {
                    Definition::Appearance(look) => Some(look),
                    Definition::Material(m) => m.appearance.as_ref(),
                };
                CatalogItem {
                    key: entry.id.clone(),
                    label: entry.definition.name().to_owned(),
                    image: None,
                    color: appearance.map(|look| look.color),
                    removable: false,
                    target: format!("library:entry:{index}"),
                    tip: {
                        let about = format!(
                            "{} · {} · {}",
                            entry.id,
                            entry.provenance.license,
                            entry.provenance.source_url.as_deref().unwrap_or("Local definition")
                        );
                        if materials { about } else { format!("{about}\n{}", tr!(app, "appearance.library_apply_tip")) }
                    },
                }
            })
            .collect();
        if items.is_empty() {
            fields.push(Field::hint(
                "empty",
                solidcraft_ui_text::tr_label(if materials { "No matching physical materials." } else { "No matching appearance presets." }),
            ));
        }
        fields.push(Field::accessory(
            "local_library_entries",
            Accessory::List { items, selected: k.local.selected.as_deref(), chosen: &mut chosen, activated: &mut activated, visible_rows: 15 },
        ));
    }
    if materials {
        fields.push(Field::text("material_name", "Name on import", &mut k.local.material_name, "").target("library:material-name"));
        if let Some(density) = &density {
            fields.push(Field::hint("library_material_density", density));
        }
        if record.is_some() {
            fields.push(Field::content(
                "saved_physical_card",
                Content::ReportSection { label: tr!("ui.material_review.properties"), rows: &make_report },
            ));
        }
        fields.extend([
            Field::hint(
                "library_material_copy",
                solidcraft_ui_text::tr_label("Copies the definition only. Assign it from Physical Material when ready."),
            ),
            Field::action("copy_material", "Import material into design", can_import, &mut copy).target("library:material-import"),
        ]);
    } else {
        fields.push(Field::action("apply", "Apply library appearance", entry.is_some() && selected.is_some(), &mut apply).target("library:apply"));
    }
    fields.extend(export_fields(&mut k.local.overwrite, &mut save));
    host.show([Field::section("local_library", "Local library", true, fields)]);
    if k.local.path != path {
        k.local.catalog = None;
        k.local.selected = None;
    }
    if materials != k.local.materials {
        k.local.selected = None;
        k.local.material_name.clear();
    }
    if search != k.local.search && entry.as_ref().is_some_and(|entry| !visible_entry(entry, k.local.materials, &k.local.search.trim().to_lowercase()))
    {
        k.local.selected = None;
    }
    if keep != kept {
        app.preferences.appearance_library = if keep { k.local.path.clone() } else { String::new() };
    }
    if let Some(id) = chosen
        && let Some(chosen) = k.local.catalog.as_ref().and_then(|cat| cat.entries.iter().find(|e| e.id == id))
    {
        k.local.selected = Some(id);
        k.local.material_name = chosen.definition.name().to_owned();
    }
    // A double-click's first click chose the look, so the button's own way applies it on the second.
    if activated && !materials && entry.as_ref().map(|entry| &entry.id) == k.local.selected.as_ref() {
        if selected.is_some() {
            apply = true;
        } else {
            k.note = Some(tr!(app, "appearance.library_select_first").to_string());
        }
    }
    if open {
        open_library(app, k.local.token.clone());
    }
    if load_selected {
        k.local.catalog = None;
        k.local.selected = None;
        k.note = Some(load(app, &mut k.local).unwrap_or_else(|error| error));
    }
    if save {
        export_selected(app, k);
    }
    if copy && let Some(entry) = &entry {
        k.note = Some(
            match app.run("library.apply", json!({"path":k.local.path,"entry":entry.id,"revision":entry.revision,"name":k.local.material_name})) {
                Ok(_) => solidcraft_ui_text::tr_label("Material copied. Existing body assignments are unchanged.").to_string(),
                Err(error) => error,
            },
        );
    }
    if apply && let (Some(entry), Some(selected)) = (entry, selected) {
        let mut targets = serde_json::Map::new();
        for key in ["bodies", "faces", "features", "components"] {
            if let Some(value) = selected.get(key) {
                targets.insert(key.into(), value.clone());
            }
        }
        k.note = Some(match app.run("library.apply", json!({"path":k.local.path,"entry":entry.id,"revision":entry.revision,"targets":targets})) {
            Ok(_) => {
                if let Definition::Appearance(look) = entry.definition {
                    k.color = look.color;
                    k.opacity = look.opacity;
                    k.pbr = look.pbr;
                    k.emissive = None;
                    k.look = Some(look.name.clone());
                    k.preset_id = None;
                    k.remove_override = false;
                    k.applied = selected_params(&app.session.doc, k, picked);
                    format!("{} copied into this design", look.name)
                } else {
                    "This panel applies appearance presets only".into()
                }
            }
            Err(error) => error,
        });
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "dialogs_library_tests.rs"]
mod tests;
