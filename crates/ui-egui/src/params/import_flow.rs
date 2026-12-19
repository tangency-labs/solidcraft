//! Opt-in hierarchical JSON/CSV import confirmation flow and structured export triggers.
//!
//! Pre-flight scanning uses pure read-only [`solidcraft_engine::doc::param_interchange::inspect_import`]
//! via the WASM-compatible VFS (`solidcraft_engine::io::vfs`). Programmatic `parameters.import`
//! remains strictly headless; the UI presents a native `ui_kit::Confirm` modal only when flat
//! JSON/CSV input contains dot-notated parameter names whose namespace groups do not yet exist.

use serde_json::json;
use solidcraft_engine::doc::param_interchange::{ImportPreview, inspect_import};

use super::super::*;

/// Same 16 MiB cap enforced by `cmd::parameters::import`.
const MAX_IMPORT_BYTES: usize = 16 << 20;

/// Flat dotted import waiting on explicit user confirmation before creating missing namespaces.
/// Keeps the exact payload bytes inspected during pre-flight so confirmation never re-reads a
/// potentially modified file from disk (TOCTOU safe).
#[derive(Clone, Debug)]
pub(in crate::params_dialog) struct PendingImport {
    pub text: String,
    pub preview: ImportPreview,
}

/// Launch the host file picker and route the chosen file through read-only pre-flight inspection.
pub(in crate::params_dialog) fn start_import(app: &mut SolveApp) {
    app.pick_open_for(IMPORT_TYPES, |app, path| {
        if let Some(path) = path {
            begin_import_from_path(app, path);
        }
    });
}

/// Read `path` through the VFS, inspect it read-only, and either execute immediately (for
/// `StructuredV3` or when zero missing dot-namespaces exist) or queue `ui_kit::Confirm`.
pub(in crate::params_dialog) fn begin_import_from_path(app: &mut SolveApp, path: String) {
    let text = match solidcraft_engine::io::vfs::read_to_string(&path, MAX_IMPORT_BYTES) {
        Ok(text) => text,
        Err(err) => {
            if let Some(d) = app.params.as_mut() {
                d.error = Some(format!("{path}: {err}"));
                d.notice = None;
            }
            return;
        }
    };
    let preview = match inspect_import(&app.session.doc, &text) {
        Ok(preview) => preview,
        Err(err) => {
            if let Some(d) = app.params.as_mut() {
                d.error = Some(err.to_string());
                d.notice = None;
            }
            return;
        }
    };
    if !preview.missing_namespace_paths.is_empty() {
        if let Some(d) = app.params.as_mut() {
            d.error = None;
            d.notice = None;
            d.workbench.pending_import = Some(PendingImport { text, preview });
        }
        return;
    }
    let outcome = app.run("parameters.import", json!({"text": text}));
    if let Some(d) = app.params.as_mut() {
        match outcome {
            Ok(_) => {
                d.error = None;
                d.notice = None;
            }
            Err(err) => {
                d.error = Some(err);
            }
        }
    }
}

/// Render the native `ui_kit::Confirm` modal for pending flat-dotted namespace imports.
pub(in crate::params_dialog) fn confirm_import_modal(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog) {
    let Some(pending) = d.workbench.pending_import.clone() else { return };
    let count = pending.preview.missing_namespace_paths.len();
    let names = summarize_paths(&pending.preview.missing_namespace_paths);
    let count_text = count.to_string();
    let title = tr!("parameters.import.groups_title");
    let body = tr!("parameters.import.groups_body", count = &count_text, names = &names);
    let id = egui::Id::unique("sc_param_import_groups");
    let (closed, action) =
        ui_kit::Confirm::new(id, "folder", title).actions(tr!("parameters.import.create_and_import"), tr!("ui.cancel"), None).show(ctx, true, |ui| {
            ui_kit::text(ui, &body, ui_kit::Text::Hint("import_groups_body"));
        });
    if action == ui_kit::Action::Ok {
        d.workbench.pending_import = None;
        match app.run("parameters.import", json!({"text": pending.text, "create_namespace_groups": true})) {
            Ok(_) => {
                d.error = None;
                d.notice = None;
            }
            Err(err) => {
                d.error = Some(err);
            }
        }
    } else if closed || action == ui_kit::Action::Cancel {
        d.workbench.pending_import = None;
        d.error = None;
        d.notice = Some(tr!("parameters.import.cancelled").to_owned());
    }
}

/// Primary UI JSON export: exports `StructuredV3` whenever the document has user groups or tags
/// (unless explicitly overridden to flat via `structured_override = Some(false)`).
pub(in crate::params_dialog) fn start_export_json(app: &mut SolveApp, structured_override: Option<bool>) {
    let has_structure = !app.session.doc.user_parameter_groups.groups().is_empty() || !app.session.doc.parameter_tags.is_empty();
    let structured = structured_override.unwrap_or(has_structure);
    let params = if structured { json!({"format": "json", "structured": true}) } else { json!({"format": "json"}) };
    app.pick_save_command("parameters.json", &["json"], "parameters.export", params);
}

/// Export CSV (legacy flat by default; `structured = true` adds `group` and `tags` columns).
pub(in crate::params_dialog) fn start_export_csv(app: &mut SolveApp, structured: bool) {
    let params = if structured { json!({"format": "csv", "structured": true}) } else { json!({"format": "csv"}) };
    app.pick_save_command("parameters.csv", &["csv"], "parameters.export", params);
}

fn summarize_paths(paths: &[String]) -> String {
    const LIMIT: usize = 5;
    if paths.len() <= LIMIT {
        paths.iter().map(|p| format!("{p}.")).collect::<Vec<_>>().join(", ")
    } else {
        let head = paths.iter().take(LIMIT).map(|p| format!("{p}.")).collect::<Vec<_>>().join(", ");
        format!("{head}, …")
    }
}
