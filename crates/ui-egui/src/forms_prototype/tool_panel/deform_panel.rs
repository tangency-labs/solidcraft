//! Deform: axis, range and angle of a twist for the shared modal preview.
use super::circular_panel::{named_axes, named_line, show_names};
use super::*;
use solidcraft_engine::doc::expr::Kind;

/// The axis choice after the Form's own X, Y and Z axes: a construction axis by name.
const NAMED: usize = 3;

pub(super) struct Inputs {
    axis: usize,
    /// The construction axes to choose by name, each with its feature id.
    names: Vec<(String, u64)>,
    name: usize,
    from: String,
    to: String,
    angle: String,
}
impl Inputs {
    /// Starts with control points and the axis of the Form's symmetry, or the nearest of its own: the
    /// one a twist of the whole Form can follow.
    pub(super) fn new(app: &SolveApp, vertices: &[usize]) -> Self {
        let symmetry = app.session.forms_prototype.as_ref().and_then(|form| form.symmetry.as_ref());
        let axis = symmetry.map_or(0, |symmetry| symmetry.axis);
        let mut inputs = Self { axis, names: named_axes(app), name: 0, from: String::new(), to: String::new(), angle: "5 deg".into() };
        inputs.fill_range(app, vertices, true);
        inputs
    }
    /// The axis as the command takes it, under its key.
    fn axis(&self, app: &SolveApp) -> Result<(&'static str, serde_json::Value), String> {
        if self.axis == NAMED { Ok(("line", named_line(app, &self.names, self.name)?)) } else { Ok(("axis", json!(self.axis))) }
    }
    /// From and To where the points begin and end along the axis; empty while there is no axis.
    fn fill_range(&mut self, app: &SolveApp, vertices: &[usize], controls: bool) {
        let range = self.axis(app).ok().and_then(|(key, axis)| {
            let (own, line) = if key == "axis" { (Some(self.axis), None) } else { (None, Some(&axis)) };
            solidcraft_engine::cmd::form_deform_stretch(&app.session, own, line, vertices, !controls).ok()
        });
        // A nanometre is finer than any point needs, and `+ 0.0` writes a negative zero as zero.
        [self.from, self.to] = range.map_or_else(Default::default, |range| range.map(|v| format!("{} mm", (v * 1e6).round() / 1e6 + 0.0)));
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let invalid = || tr!(app, "forms.prototype.invalid_number").to_owned();
    let inputs = state.deform.as_ref().ok_or_else(invalid)?;
    let (key, axis) = inputs.axis(app)?;
    let number = |text: &str, kind| controls::number(app, text, kind).ok_or_else(invalid);
    let mut given = json!({
        "type":"twist","vertices":state.vertices,"from":number(&inputs.from, Kind::Length)?,"to":number(&inputs.to, Kind::Length)?,
        "angle":number(&inputs.angle, Kind::Angle)?.to_degrees(),"points":if state.controls{"control"}else{"surface"},
    });
    given[key] = axis;
    Ok(json!({"deform":given}))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut inputs) = state.deform.take() else {
        return;
    };
    let axes =
        [tr!(app, "forms.prototype.x"), tr!(app, "forms.prototype.y"), tr!(app, "forms.prototype.z"), tr!(app, "ui.feature_kind.construction_axis")];
    let before = (inputs.axis, inputs.name, state.controls);
    let r = crate::ui_kit::choice_row(ui, tr!(app, "ui.axis"), "forms_deform_axis", &mut inputs.axis, &axes);
    crate::scenario::publish_handle("forms_deform_axis", r.rect.center());
    if inputs.axis == NAMED {
        show_names(app, ui, "forms_deform_axis_name", &inputs.names, &mut inputs.name);
    }
    for (label, handle, value) in [
        (tr!(app, "forms.deform.from"), "forms_deform_from", &mut inputs.from),
        (tr!(app, "forms.deform.to"), "forms_deform_to", &mut inputs.to),
        (tr!(app, "ui.angle"), "forms_deform_angle", &mut inputs.angle),
    ] {
        crate::ui_kit::expr_row_as(ui, label, handle, value);
    }
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.smooth.controls"), &mut state.controls);
    crate::scenario::publish_handle("forms_tool_controls", r.rect.center());
    // A range along another axis means nothing on this one, and the surface of a closed Form ends
    // before its control points do.
    if before != (inputs.axis, inputs.name, state.controls) {
        inputs.fill_range(app, &state.vertices, state.controls);
    }
    if let Some(held) = shown_report(state).and_then(|report| report["held"].as_u64()).filter(|&held| held > 0) {
        show_lines(ui, vec![(tr!(app, "forms.interpolate.held", count = &held.to_string()), false)]);
    }
    ui.add(egui::Label::new(tr!(app, "forms.deform.twist_help")).wrap());
    state.deform = Some(inputs);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of 80 mm along X and 20 mm along Y in rows 20 and 10 mm apart.
    fn wing(symmetry: Option<usize>) -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[80,20,1],"segments":[4,2,1],"levels":1})).unwrap();
        app.run("form.prototype.symmetry", json!({"axis":symmetry})).unwrap();
        app
    }
    fn points(app: &SolveApp) -> Vec<Vec3> {
        app.session.forms_prototype.as_ref().unwrap().control_positions()
    }
    fn at(app: &SolveApp, x: f64, y: f64) -> usize {
        points(app).iter().position(|p| p.dist(Vec3::new(x, y, 0.0)) < 1e-9).unwrap()
    }
    fn range(state: &State) -> [&str; 2] {
        let inputs = state.deform.as_ref().unwrap();
        [&inputs.from, &inputs.to]
    }

    #[test]
    fn the_panel_twists_a_mirrored_wing_from_its_middle_and_applies_one_edit() {
        let mut app = wing(Some(0));
        let steps = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let tips = [at(&app, 40.0, 10.0), at(&app, -40.0, 10.0)];
        start(&mut app, Mode::Deform);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // Control points, though the section has surface points.
        assert!(!controls::projection_settings(&app).1 && state.controls);
        assert_eq!(range(&state), ["0 mm", "40 mm"]);
        state.deform.as_mut().unwrap().angle = "30".into();
        let mut given = params(&app, &state).unwrap();
        assert!((given["deform"]["angle"].as_f64().unwrap() - 30.0).abs() < 1e-12);
        given["deform"]["angle"] = json!(30);
        assert_eq!(given, json!({"deform":{"type":"twist","axis":0,"vertices":[],"from":0.0,"to":40.0,"angle":30,"points":"control"}}));
        compute_sync(&mut app, &mut state, given.clone());
        update_request(&mut state, Ok(given), 0.0);
        assert!(can_apply(&state), "{:?}", state.error);
        assert_eq!(shown_report(&state).unwrap()["moved"], 8);
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        // 10 mm of chord at 30 degrees: 8.660 mm along and 5 mm up, at both tips.
        for (tip, x) in tips.into_iter().zip([40.0, -40.0]) {
            assert!(points(&app)[tip].dist(Vec3::new(x, 8.660254037844386, 5.0)) < 1e-9);
        }
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], steps + 1);
    }

    #[test]
    fn the_range_follows_the_axis_and_the_selection() {
        let mut app = wing(None);
        app.run("construct.axis.two_points", json!({"a":{"point":[0,5,0]},"b":{"point":[0,15,0]},"name":"Hinge"})).unwrap();
        for (x, y) in [(20.0, 0.0), (40.0, 10.0)] {
            let id = at(&app, x, y);
            app.forms_prototype.selected.insert(id);
        }
        start(&mut app, Mode::Deform);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(range(&state), ["20 mm", "40 mm"]);
        let vertices = state.vertices.clone();
        let inputs = state.deform.as_mut().unwrap();
        inputs.axis = 1;
        inputs.fill_range(&app, &vertices, true);
        assert_eq!(range(&state), ["0 mm", "10 mm"]);
        // The axis through y = 5 measures from there.
        let inputs = state.deform.as_mut().unwrap();
        assert_eq!(inputs.names.len(), 1);
        inputs.axis = NAMED;
        inputs.fill_range(&app, &vertices, true);
        assert_eq!(range(&state), ["-5 mm", "5 mm"]);
        assert!(params(&app, &state).unwrap()["deform"]["line"].is_string());
        // No number, and no axis to choose, are refused before the command runs.
        state.deform.as_mut().unwrap().to = "far".into();
        assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id("forms.prototype.invalid_number"));
        state.deform.as_mut().unwrap().names.clear();
        assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id("forms.circular.axis_required"));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }

    /// The surface of the box ends 5 mm before its cage at both ends.
    #[test]
    fn the_range_of_surface_points_is_their_own() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[80,20,20],"segments":[4,1,1],"levels":1})).unwrap();
        let mut inputs = Inputs::new(&app, &[]);
        assert_eq!([&inputs.from, &inputs.to], ["-40 mm", "40 mm"]);
        inputs.fill_range(&app, &[], false);
        assert_eq!([&inputs.from, &inputs.to], ["-35 mm", "35 mm"]);
    }

    /// Made symmetric about y = 5 the sheet keeps its row at y = 10, and has its others at 5 and 0. The
    /// panel starts across that plane, and a row on its lower side is reached from the plane too.
    #[test]
    fn a_mirror_off_the_origin_gives_the_axis_and_the_start() {
        let mut app = wing(None);
        app.run("form.prototype.make_symmetric", json!({"plane":{"origin":[0,5,0],"normal":[0,1,0]}})).unwrap();
        start(&mut app, Mode::Deform);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!((state.deform.as_ref().unwrap().axis, range(&state)), (1, ["5 mm", "10 mm"]));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        let row: Vec<usize> = points(&app).iter().enumerate().filter(|(_, p)| p.y.abs() < 1e-9).map(|(id, _)| id).collect();
        assert_eq!(row.len(), 5);
        let inputs = Inputs::new(&app, &row);
        assert_eq!([&inputs.from, &inputs.to], ["5 mm", "0 mm"]);
    }

    /// The points inside its rim can be twisted.
    #[test]
    fn a_form_surface_opens_the_tool() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        assert_eq!(unavailable(&app, Mode::Deform), Some("forms.prototype.active_form_required"));
        app.session.execute("solid.box", &json!({"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
        assert_eq!(unavailable(&app, Mode::Deform), None);
        start(&mut app, Mode::Deform);
        assert!(active(&app));
        cancel(&mut app);
    }
}
