//! Export the camera at the instant Export is pressed as an SVG drawing (#7659), hidden edges left
//! out unless asked for. With "Remember dialog values" on, the values come back the next time the
//! window opens, except Tangent edges, which are in every export unless left out, as for a DXF.
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Field, Numeric};
use crate::{SolveApp, dialogs::Kind, selection::SelInput};
use serde_json::json;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};

pub const COMMAND: &str = "file.export_view_svg";

/// What the window asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Draw hidden edges too, dashed.
    pub dashed: bool,
    /// Draw the edges where two faces run smoothly into each other.
    pub tangent: bool,
    /// The lines' width, the space round the drawing and how closely curves are followed, in mm.
    pub width: f64,
    pub margin: f64,
    pub tolerance: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self { dashed: false, tangent: true, width: 0.25, margin: 5.0, tolerance: 0.01 }
    }
}

pub fn start(id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == COMMAND).then(|| (Kind::ViewSvg(Options::default()), Vec::new()))
}

/// The window's rows. The sizes are the paper's, in mm whatever the design's unit is.
fn fields(o: &mut Options) -> Vec<Field<'_>> {
    vec![
        Field::toggle("hidden", "svg.hidden", &mut o.dashed).target("dialog:svg:hidden"),
        Field::toggle("tangent", "ui.drawing_panel.tangent", &mut o.tangent).target("dialog:svg:tangent"),
        Field::numeric("width", Numeric::Number("svg.line_width", &mut o.width, 0.01..=10.0, 0.05, " mm")).target("dialog:svg:width"),
        Field::numeric("margin", Numeric::Number("ui.drawing_panel.margin", &mut o.margin, 0.0..=1000.0, 1.0, " mm")).target("dialog:svg:margin"),
        Field::numeric("tolerance", Numeric::Number("dxf.tolerance", &mut o.tolerance, 0.0001..=1.0, 0.001, " mm")).target("dialog:svg:tolerance"),
    ]
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, o: &mut Options) {
    host.show(fields(o));
    let perspective = crate::control::drawn(app).fov > 0.0;
    let projection = app.tr_label(if perspective { "Current perspective view" } else { "Current orthographic view (1:1 mm)" });
    let mut hints = vec![Field::hint("projection", projection), Field::hint("help", tr!(app, "svg.help"))];
    if !crate::viewport::section_planes(app).is_empty() {
        hints.push(Field::hint("sectioned", tr!(app, "dxf.sectioned")));
    }
    host.show(hints);
}

pub fn run(app: &mut SolveApp, o: &Options) -> Result<(), String> {
    if !solidcraft_engine::cmd::view_dxf_exportable(&app.session) {
        return Err(app.tr_label("No visible bodies or sketches to export.").into());
    }
    let params = json!({
        "camera": crate::control::drawn(app),
        "hidden": if o.dashed { "dashed" } else { "omit" },
        "tangent_edges": o.tangent,
        "stroke_width": o.width,
        "margin": o.margin,
        "tolerance": o.tolerance,
        "section": crate::dialogs_view_dxf::section(app),
    });
    app.pick_save(&format!("{}-view.svg", app.session.doc.name), &["svg"], move |app, path| {
        if let Some(path) = path {
            let mut request = crate::file_load::Request::new(&path, crate::file_load::Kind::ExportView { svg: true });
            request.options = params.as_object().cloned().unwrap_or_default();
            request.options.insert("path".into(), json!(path));
            let _ = crate::file_load::begin_request(app, request);
        }
    });
    Ok(())
}

/// Every input of the command and where it comes from, for the registry of tools.
pub fn registration() -> Result<Registration, String> {
    let id = |name: &str| NodeId::new(name).map_err(|e| e.to_string());
    let window = id("view_svg")?;
    let field = |name: &str| window.child(name).map_err(|e| e.to_string());
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    let size = |parameter, field, reason| Input { parameter: Some(parameter), route: Route::NonSpatial { field, reason } };
    const CAMERA: &str = "the camera the view is drawn with when Export is pressed";
    const SECTION: &str = "the section on show in the view";
    let inputs = [
        Input { parameter: Some("hidden"), route: Route::Panel(field("hidden")?) },
        Input { parameter: Some("tangent_edges"), route: Route::Panel(field("tangent")?) },
        size("stroke_width", field("width")?, "a width on the paper"),
        size("margin", field("margin")?, "a space on the paper"),
        size("tolerance", field("tolerance")?, "how closely the curves are followed"),
        system("camera.target[]", CAMERA),
        system("camera.yaw", CAMERA),
        system("camera.pitch", CAMERA),
        system("camera.roll", CAMERA),
        system("camera.distance", CAMERA),
        system("camera.fov", CAMERA),
        system("camera.up", CAMERA),
        system("camera.frame.front[]", CAMERA),
        system("camera.frame.top[]", CAMERA),
        system("section[].origin[]", SECTION),
        system("section[].normal[]", SECTION),
        system("path", "the file chosen in the save window"),
    ];
    let mut options = Options::default();
    let mode = Mode::bind(id("export")?, &window, &fields(&mut options), &inputs, None)?;
    Ok(Registration::Interactive { command: COMMAND, boundary: window, modes: vec![mode], inventory: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_viewport::StandardView;

    /// File > Export > CAD & 2D > Current View as SVG writes the view on show with the window's
    /// values. With "Remember dialog values" on, the window opens with them again, tangent edges
    /// back on.
    #[test]
    fn view_svg_file_menu_exports_the_current_view_and_the_values_come_back() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.remember_dialog_values = true;
        h.app.run("solid.cylinder", json!({"radius": 20, "height": 10})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.cam.set_view(StandardView::Top);
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:folder"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Export"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:CAD & 2D"}})).unwrap();
        h.step(&json!({"widget":"Current View as SVG…"})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewSvg(o)) if *o == Options::default()));
        h.step(&json!({"click":{"handle":"dialog:svg:hidden"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:svg:tangent"}})).unwrap();
        if let Some(Kind::ViewSvg(o)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            assert!(o.dashed && !o.tangent);
            (o.width, o.margin) = (0.5, 2.0);
        }
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert!(name.ends_with("-view.svg"));
            assert_eq!(extensions, &["svg"]);
            Box::pin(std::future::ready(Some(dir.join("view.svg").to_string_lossy().into_owned())))
        }));
        h.step(&json!({"click":{"handle":"dialog:svg.button"}})).unwrap();
        crate::dialogs_view_dxf::tests::wait_for_export(&mut h);
        let text = std::fs::read_to_string(h.dir.join("view.svg")).unwrap();
        // The disc's rim, 40 across, with 2 of margin and half the 0.5 line on each side.
        let width: f64 = text.split_once("width=\"").unwrap().1.split_once("mm").unwrap().0.parse().unwrap();
        assert!((width - 44.5).abs() < 0.03 && text.contains("stroke-width=\"0.5\"") && text.contains("id=\"edges\""), "{text}");
        assert!(h.app.dialog.is_none());

        h.app.start(COMMAND);
        let Some(Kind::ViewSvg(o)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the window is open") };
        assert_eq!(*o, Options { dashed: true, tangent: true, width: 0.5, margin: 2.0, tolerance: 0.01 });
    }
}
