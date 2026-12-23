//! Export SDF Model: what File › Export SDF Model… asks before the model's folder is picked
//! (docs/sdf.md): whether gravity pulls on the links. It is asked for each export, and on unless
//! unticked, as SDFormat has it; unticked, a simulated panel's parts stay where their joints hold
//! them.
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::{Content, Field};
use serde_json::{Value, json};

/// The form.
#[derive(Clone, Debug, PartialEq)]
pub struct SdfExport {
    /// Gravity pulls on every link (`gravity`), the default. False writes
    /// `<gravity>false</gravity>` on each.
    pub gravity: bool,
}

impl Default for SdfExport {
    fn default() -> Self {
        SdfExport { gravity: true }
    }
}

/// File › Export SDF Model…: the dialog, with gravity on. An editor still open ends first as
/// Cancel ends it, so the timeline marker it rolled back goes back before the model is exported.
pub fn open(app: &mut SolveApp) {
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    app.dialog = Some(Dialog::new(Kind::SdfExport(SdfExport::default()), Vec::new()));
}

pub fn rows(host: &mut impl ToolBody, f: &mut SdfExport) {
    host.show([
        Field::toggle("gravity", solidcraft_ui_text::tr_label("sdf_export.gravity"), &mut f.gravity).target("dialog:sdf:gravity"),
        Field::content("sdf_gravity", Content::Note(solidcraft_ui_text::tr_label("sdf_export.gravity_help"))),
    ]);
}

/// The parameters of `file.export` for the model folder `path`: the assembly with its links and
/// joints, gravity as the form says.
pub fn params(f: &SdfExport, path: &str) -> Value {
    json!({"path": path, "format": "sdf", "kinematics": true, "gravity": f.gravity})
}

/// Ask where the model goes, then export it. A Gazebo model is a folder, so the save dialog offers
/// the model's name with no `.sdf` ending and no file type, and the name given is the folder made,
/// with `model.sdf`, `model.config`, `meshes/` and `textures/` in it. The format is named, as the
/// path has no extension to name it. A refused export says why on the status line.
pub fn run(app: &mut SolveApp, f: &SdfExport) -> Result<(), String> {
    let form = f.clone();
    let body = crate::export_name::first_body(app);
    let name = crate::export_name::offered(app, body.as_deref(), &app.session.doc.name);
    app.pick_save(&name, &[], move |app, path| {
        let Some(path) = path else { return };
        match app.run("file.export", params(&form, &path)) {
            Ok(result) => {
                let folder = result.get("path").and_then(Value::as_str).map_or_else(|| path.clone(), str::to_string);
                crate::toolbar::exported(app, &folder, &result, false);
            }
            Err(e) => app.set_status(e, true),
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gravity is on unless unticked, as SDFormat has it, and the export always writes the links
    /// and joints.
    #[test]
    fn the_dialog_leaves_gravity_on_unless_unticked() {
        assert_eq!(params(&SdfExport::default(), "m"), json!({"path": "m", "format": "sdf", "kinematics": true, "gravity": true}));
        assert_eq!(params(&SdfExport { gravity: false }, "m")["gravity"], json!(false));
    }
}
