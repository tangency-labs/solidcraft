//! Exporting FBX: which program the file is for, and whether it is a custom FBX, one that program
//! reads all of (`fbx_preset` and `fbx_custom` of `file.export`).
//!
//! File › Export asks the two in a small dialog, then for the file, as it does for STEP and IGES. A
//! body's own Export… names the type in the Save dialog, so there they are asked after it. Both
//! start as they were last chosen. A script, the control channel or MCP calls `file.export` with
//! its own parameters and never meets the dialog.

use serde_json::{Value, json};
use solidcraft_engine::io::Format;
use solidcraft_engine::io::formats::FBX_PRESETS;
use solidcraft_ui_text::tr_label;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::{Content, Field};

/// Where the file goes.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    /// Still to be asked, with this file name offered. A failure is said on the status line too.
    Ask(String),
    /// Here. `status_error` is as [`crate::file_load::export`] takes it.
    Known { path: String, status_error: bool },
}

/// The form: what is asked of an FBX file, and the export it is asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct FbxExport {
    /// The program, an index into [`FBX_PRESETS`].
    pub preset: usize,
    pub custom: bool,
    /// The export's other parameters.
    params: Value,
    target: Target,
}

/// File › Export › FBX: asks what the file is for, then where to save it with `name` offered.
pub(crate) fn open(app: &mut SolveApp, name: String, params: Value) {
    ask(app, params, Target::Ask(name));
}

/// Exports to `path`, whose extension names the format; for FBX, asks what the file is for first.
pub(crate) fn export_to(app: &mut SolveApp, path: &str, params: Value, status_error: bool) {
    if Format::from_name(path).is_ok_and(|format| format == Format::FBX) {
        ask(app, params, Target::Known { path: path.into(), status_error });
    } else {
        crate::file_load::export(app, path, params, status_error);
    }
}

/// Opens the dialog. An editor still open ends first, as Cancel ends it.
fn ask(app: &mut SolveApp, params: Value, target: Target) {
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    let preset = FBX_PRESETS.iter().position(|(id, _)| *id == app.preferences.fbx_export_preset).unwrap_or(0);
    let form = FbxExport { preset, custom: app.preferences.fbx_export_custom, params, target };
    app.dialog = Some(Dialog::new(Kind::FbxExport(form), Vec::new()));
}

pub fn rows(host: &mut impl ToolBody, form: &mut FbxExport) {
    let programs: Vec<&str> = FBX_PRESETS.iter().map(|(_, label)| *label).collect();
    host.show([
        Field::choice("fbx_preset", tr_label("fbx_export.preset"), &mut form.preset, &programs).target("dialog:fbx:preset"),
        Field::toggle("fbx_custom", tr_label("fbx_export.custom"), &mut form.custom).target("dialog:fbx:custom"),
        Field::content("fbx_custom_help", Content::Note(tr_label("fbx_export.custom_help"))),
    ]);
}

/// OK in the dialog: asks where to save, unless that is known, and exports.
pub fn run(app: &mut SolveApp, form: &FbxExport) -> Result<(), String> {
    let form = form.clone();
    match form.target.clone() {
        Target::Known { path, status_error } => write(app, form, &path, status_error),
        Target::Ask(name) => app.pick_save(&name, &["fbx"], move |app, path| {
            if let Some(path) = path {
                write(app, form, &path, true);
            }
        }),
    }
    Ok(())
}

fn write(app: &mut SolveApp, form: FbxExport, path: &str, status_error: bool) {
    let mut params = form.params;
    params["path"] = json!(path);
    params["format"] = json!("fbx");
    if let Some((preset, _)) = FBX_PRESETS.get(form.preset) {
        params["fbx_preset"] = json!(preset);
        params["fbx_custom"] = json!(form.custom);
        (app.preferences.fbx_export_preset, app.preferences.fbx_export_custom) = ((*preset).to_string(), form.custom);
    }
    crate::file_load::export(app, path, params, status_error);
}

#[cfg(test)]
#[path = "fbx_export_tests.rs"]
mod tests;
