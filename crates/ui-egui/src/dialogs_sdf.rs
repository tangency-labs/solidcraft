//! Export SDF Model: what File › Export SDF Model… asks before the model's folder is picked
//! (docs/sdf.md). Whether gravity pulls on the links: on unless unticked, as SDFormat has it;
//! unticked, a simulated panel's parts stay where their joints hold them. How `model.sdf` names
//! its meshes and images: relative to itself unless another choice is made, `model://` for
//! Gazebo, `file://` for RViz, or both. Whether the bodies left Automatic collide as simple shapes
//! (#35273): off unless ticked, so each collides as its mesh, as before.
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::{Content, Field};
use serde_json::{Value, json};

/// The `mesh_uris` values of the Mesh paths choices, in their order.
const MESH_URIS: [&str; 4] = ["relative", "model", "file", "both"];

/// The form.
#[derive(Clone, Debug, PartialEq)]
pub struct SdfExport {
    /// Gravity pulls on every link (`gravity`), the default. False writes
    /// `<gravity>false</gravity>` on each.
    pub gravity: bool,
    /// How `model.sdf` names its files: the index in [`MESH_URIS`]. Default 0, relative to
    /// `model.sdf`, as before.
    pub mesh_paths: usize,
    /// Each closed body whose collision shape is Automatic collides as the box, cylinder or sphere
    /// that fits it best (`simple_collisions`). Default false: as its mesh, as before.
    pub simple_collisions: bool,
}

impl Default for SdfExport {
    fn default() -> Self {
        SdfExport { gravity: true, mesh_paths: 0, simple_collisions: false }
    }
}

/// File › Export SDF Model…: the dialog, with gravity on, files named relative to `model.sdf` and
/// meshes as collisions. An editor still open ends first as Cancel ends it, so the timeline marker
/// it rolled back goes back before the model is exported.
pub fn open(app: &mut SolveApp) {
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    app.dialog = Some(Dialog::new(Kind::SdfExport(SdfExport::default()), Vec::new()));
}

pub fn rows(host: &mut impl ToolBody, f: &mut SdfExport) {
    use solidcraft_ui_text::tr_label;
    let mesh_paths = [
        tr_label("sdf_export.mesh_paths_relative"),
        tr_label("sdf_export.mesh_paths_model"),
        tr_label("sdf_export.mesh_paths_file"),
        tr_label("sdf_export.mesh_paths_both"),
    ];
    let simple = tr_label("sdf_export.simple_collisions");
    host.show([
        Field::toggle("gravity", tr_label("sdf_export.gravity"), &mut f.gravity).target("dialog:sdf:gravity"),
        Field::content("sdf_gravity", Content::Note(tr_label("sdf_export.gravity_help"))),
        Field::choice("mesh_paths", tr_label("sdf_export.mesh_paths"), &mut f.mesh_paths, &mesh_paths).target("dialog:sdf:mesh_paths"),
        Field::content("sdf_mesh_paths", Content::Note(tr_label("sdf_export.mesh_paths_help"))),
        Field::toggle("simple_collisions", simple, &mut f.simple_collisions).target("dialog:sdf:simple_collisions"),
        Field::content("sdf_simple_collisions", Content::Note(tr_label("sdf_export.simple_collisions_help"))),
    ]);
}

/// The parameters of `file.export` for the model folder `path`: the assembly with its links and
/// joints, gravity, the files' names and the collision shapes as the form says.
pub fn params(f: &SdfExport, path: &str) -> Value {
    let mesh_uris = MESH_URIS.get(f.mesh_paths).copied().unwrap_or("relative");
    json!({
        "path": path,
        "format": "sdf",
        "kinematics": true,
        "gravity": f.gravity,
        "mesh_uris": mesh_uris,
        "simple_collisions": f.simple_collisions,
    })
}

/// The status once the model folder is written, with the warnings of the export.
pub(crate) fn report(app: &mut SolveApp, path: &str, result: &Value) {
    let folder = result.get("path").and_then(Value::as_str).unwrap_or(path);
    crate::toolbar::exported(app, folder, result, false);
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
            Ok(result) if crate::file_load::waits_for_rebuild(&result) => {}
            Ok(result) => report(app, &path, &result),
            Err(e) => app.set_status(e, true),
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gravity is on unless unticked, as SDFormat has it, the files are named relative to
    /// `model.sdf` and the bodies collide as their meshes unless chosen otherwise, and the export
    /// always writes the links and joints.
    #[test]
    fn the_dialog_leaves_gravity_on_unless_unticked() {
        assert_eq!(
            params(&SdfExport::default(), "m"),
            json!({"path": "m", "format": "sdf", "kinematics": true, "gravity": true, "mesh_uris": "relative", "simple_collisions": false})
        );
        assert_eq!(params(&SdfExport { gravity: false, ..SdfExport::default() }, "m")["gravity"], json!(false));
    }

    /// Each Mesh paths choice names its `mesh_uris`, and the Simple collision shapes tick asks
    /// for `simple_collisions`.
    #[test]
    fn the_mesh_paths_and_simple_collisions_go_to_the_export() {
        for (k, uris) in ["relative", "model", "file", "both"].into_iter().enumerate() {
            assert_eq!(params(&SdfExport { mesh_paths: k, ..SdfExport::default() }, "m")["mesh_uris"], json!(uris));
        }
        assert_eq!(params(&SdfExport { mesh_paths: 9, ..SdfExport::default() }, "m")["mesh_uris"], json!("relative"));
        assert_eq!(params(&SdfExport { simple_collisions: true, ..SdfExport::default() }, "m")["simple_collisions"], json!(true));
    }
}
