//! Export URDF with Options: the options of `file.export` for a robot description
//! (docs/urdf.md), with the motion-link and mesh-placement choices remembered.
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::{Content, Control, Element, Field, Report, render};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UrdfExport {
    pub mesh_prefix: String,
    /// Empty: the export's default, with its warning.
    pub effort: String,
    pub velocity: String,
    pub mimic: bool,
    /// Write the meshes where `mesh_prefix` points (`place_meshes`).
    pub place_meshes: bool,
}

/// The form as last chosen: the remembered choices, the rest empty.
fn remembered(app: &SolveApp) -> UrdfExport {
    UrdfExport { mimic: app.preferences.urdf_mimic, place_meshes: app.preferences.urdf_place_meshes, ..Default::default() }
}

/// Export URDF with Options (`file.export_urdf_options`, from command search): the options dialog, with the
/// choices last made. File › Export URDF… goes straight to the save picker, as it always has.
pub fn open(app: &mut SolveApp) {
    let form = remembered(app);
    app.dialog = Some(Dialog::new(Kind::UrdfExport(form), Vec::new()));
}

pub fn rows(ui: &mut egui::Ui, f: &mut UrdfExport) -> bool {
    let fallback = [Report::Note("urdf_fallback".into(), solidcraft_ui_text::tr_label("urdf.fallback_help").into())];
    render(
        ui,
        [
            Field {
                id: "mesh_prefix",
                element: Element::Content(Content::Text {
                    label: "Mesh file prefix",
                    value: &mut f.mesh_prefix,
                    placeholder: "package://robot/meshes/",
                }),
                help: None,
                target: None,
                enabled: true,
            },
            Field {
                id: "effort",
                element: Element::Content(Content::Text { label: "Joint effort", value: &mut f.effort, placeholder: "1000" }),
                help: None,
                target: None,
                enabled: true,
            },
            Field {
                id: "velocity",
                element: Element::Content(Content::Text { label: "Joint velocity", value: &mut f.velocity, placeholder: "10" }),
                help: None,
                target: None,
                enabled: true,
            },
            Field { id: "fallback_help", element: Element::Content(Content::Report(&fallback)), help: None, target: None, enabled: true },
            Field {
                id: "mimic",
                element: Element::Control(Control::Check {
                    label: solidcraft_ui_text::tr_label("Couple motion links"),
                    value: &mut f.mimic,
                    enabled: true,
                    tip: "",
                    handle: "dialog:urdf:mimic",
                }),
                help: None,
                target: None,
                enabled: true,
            },
            Field {
                id: "place_meshes",
                element: Element::Toggle(solidcraft_ui_text::tr_label("urdf.place_meshes"), &mut f.place_meshes),
                help: None,
                target: None,
                enabled: true,
            },
        ],
    )
}

/// The parameters of `file.export`, or what is wrong with the form.
pub fn params(f: &UrdfExport, path: &str) -> Result<Value, String> {
    let mut p = json!({"path": path, "format": "urdf", "mimic": f.mimic, "place_meshes": f.place_meshes});
    if !f.mesh_prefix.trim().is_empty() {
        p["mesh_prefix"] = json!(f.mesh_prefix.trim());
    }
    for (key, label, text) in [("effort", "Joint effort", &f.effort), ("velocity", "Joint velocity", &f.velocity)] {
        let text = text.trim();
        if !text.is_empty() {
            let x = text.parse::<f64>().ok().filter(|x| x.is_finite() && *x > 0.0);
            let x = x.ok_or_else(|| format!("{}: {}", solidcraft_ui_text::tr_label(label), solidcraft_ui_text::tr_label("urdf.positive_number")))?;
            p[key] = json!(x);
        }
    }
    Ok(p)
}

pub fn run(app: &mut SolveApp, f: &UrdfExport) -> Result<(), String> {
    params(f, "")?;
    app.preferences.urdf_mimic = f.mimic;
    app.preferences.urdf_place_meshes = f.place_meshes;
    let form = f.clone();
    let name = format!("{}.urdf", app.session.doc.name);
    app.pick_save(&name, &["urdf"], move |app, path| {
        let Some(path) = path else { return };
        let Ok(p) = params(&form, &path) else { return };
        if let Ok(r) = app.run("file.export", p) {
            report(app, &path, &r);
        }
    });
    Ok(())
}

/// The export's status. What the URDF leaves out (a free coupled joint, a body without
/// collision) is said, each warning in the output.
fn report(app: &mut SolveApp, path: &str, r: &Value) {
    let shown = crate::display_user_path(path);
    let warnings: Vec<&str> = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    match warnings.first() {
        None => app.set_localized_status(format!("Exported {shown}"), false),
        Some(first) => {
            for w in &warnings {
                app.session.echo(format!("URDF: {w}"));
            }
            app.set_localized_status(format!("Exported {shown} with {} warning(s): {}", warnings.len(), crate::i18n::tr_diagnostic(first)), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> UrdfExport {
        UrdfExport { mimic: true, place_meshes: true, ..Default::default() }
    }

    #[test]
    fn empty_numbers_are_left_to_the_exports_fallback() {
        let p = params(&form(), "r.urdf").unwrap();
        assert_eq!(p, json!({"path": "r.urdf", "format": "urdf", "mimic": true, "place_meshes": true}));
    }

    #[test]
    fn the_dialog_passes_every_option_to_file_export() {
        let f =
            UrdfExport { mesh_prefix: "package://r/meshes/".into(), effort: "5".into(), velocity: "2.5".into(), mimic: false, place_meshes: true };
        let p = params(&f, "r.urdf").unwrap();
        assert_eq!(
            p,
            json!({"path": "r.urdf", "format": "urdf", "mimic": false, "place_meshes": true, "mesh_prefix": "package://r/meshes/", "effort": 5.0, "velocity": 2.5})
        );
    }

    #[test]
    fn export_warnings_are_shown_not_just_success() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        report(&mut app, "r.urdf", &json!({"warnings": ["`J1` is left free", "body `B` has no collision"]}));
        assert!(app.messages.iter().any(|m| m.text.contains("2 warning") && m.text.contains("J1")));
        assert!(app.session.log.iter().any(|l| l.contains("body `B` has no collision")));
        report(&mut app, "s.urdf", &json!({"warnings": []}));
        assert!(app.messages.iter().any(|m| m.text == "Exported s.urdf"));
    }

    /// A robot file named like an English engine sentence keeps its name in the German status.
    #[cfg(unix)]
    #[test]
    fn german_urdf_export_status_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let path = format!("/work/{sentence}urdf");
        report(&mut app, &path, &json!({"warnings": []}));
        let line = app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(line, format!("Exported {path}"));
        report(&mut app, &path, &json!({"warnings": [sentence]}));
        let line = app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(line, format!("Exported {path} with 1 warning(s): {}", crate::i18n::tr_diagnostic(sentence)));
    }

    #[test]
    fn a_number_the_export_would_refuse_stops_here() {
        for bad in ["lots", "0", "-1", "inf"] {
            assert!(params(&UrdfExport { effort: bad.into(), ..form() }, "r.urdf").is_err(), "{bad}");
        }
    }

    /// Export URDF with Options, its own command, opens the dialog with the choices last made.
    #[test]
    fn the_options_command_opens_the_dialog_with_the_choices_last_made() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.preferences.urdf_mimic = true;
        h.app.preferences.urdf_place_meshes = true;
        h.app.start("file.export_urdf_options");
        let open = h.app.dialog.as_ref().map(|d| &d.kind);
        assert!(matches!(open, Some(Kind::UrdfExport(UrdfExport { mimic: true, place_meshes: true, .. }))), "{open:?}");
    }

    /// Two boxes on revolute joints to a grounded one, the second driven by the first.
    fn coupled(h: &mut crate::scenario::Harness) {
        for (name, x) in [("H", 0), ("A", 20), ("B", 40)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        for (name, x) in [("A", 20), ("B", 40)] {
            let b = json!({"occurrence": format!("{name}:1"), "face": [x + 5, 5, 0]});
            h.app.run("joint.create", json!({"type": "revolute", "a": {"occurrence": "H:1", "face": [5, 5, 10]}, "b": b, "name": name})).unwrap();
        }
        h.app.run("joint.gear", json!({"a": "A", "b": "B", "ra": 10, "rb": 20})).unwrap();
    }

    #[test]
    fn by_default_export_goes_straight_to_the_save_picker_and_writes_the_old_urdf() {
        let mut h = crate::scenario::Harness::new();
        let fresh = SolveApp::new(Default::default(), Default::default());
        let defaults = &fresh.preferences;
        assert!(!defaults.urdf_mimic && !defaults.urdf_place_meshes);
        // Even with the dialog's choices on, File › Export URDF… writes the plain URDF.
        h.app.preferences.urdf_mimic = true;
        h.app.preferences.urdf_place_meshes = true;
        coupled(&mut h);
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(dir.join("r.urdf").to_string_lossy().into_owned())))));
        crate::toolbar::export(&mut h.app, "urdf");
        assert!(h.app.dialog.is_none());
        h.settle();
        assert!(h.dir.join("r-H.stl").exists(), "meshes beside the URDF");
        assert!(!std::fs::read_to_string(h.dir.join("r.urdf")).unwrap().contains("<mimic"));
    }

    #[test]
    fn mesh_placement_off_keeps_the_meshes_beside_the_urdf_and_is_remembered() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(dir.join("r.urdf").to_string_lossy().into_owned())))));
        run(&mut h.app, &UrdfExport { mesh_prefix: "meshes/".into(), place_meshes: false, ..Default::default() }).unwrap();
        h.settle();
        assert!(h.dir.join("r-base.stl").exists() && !h.dir.join("meshes").exists());
        assert!(!h.app.preferences.urdf_place_meshes);
        run(&mut h.app, &UrdfExport { mesh_prefix: "meshes/".into(), place_meshes: true, ..Default::default() }).unwrap();
        h.settle();
        assert!(h.dir.join("meshes/r-base.stl").exists());
    }

    fn export(h: &mut crate::scenario::Harness, mimic: bool) -> String {
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(dir.join("r.urdf").to_string_lossy().into_owned())))));
        run(&mut h.app, &UrdfExport { mimic, ..Default::default() }).unwrap();
        h.settle();
        std::fs::read_to_string(h.dir.join("r.urdf")).unwrap()
    }

    #[test]
    fn the_preference_off_exports_no_mimic_and_is_remembered() {
        let mut h = crate::scenario::Harness::new();
        coupled(&mut h);
        assert!(export(&mut h, true).contains("<mimic"));
        assert!(h.app.preferences.urdf_mimic);
        assert!(!export(&mut h, false).contains("<mimic"));
        let saved = h.app.prefs();
        let mut restored = SolveApp::new(Default::default(), Default::default());
        restored.load_prefs(&saved);
        assert!(!restored.preferences.urdf_mimic);
    }
}
