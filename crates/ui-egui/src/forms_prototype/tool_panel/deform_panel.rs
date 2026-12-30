//! Deform: type, axis, range and size of a twist, a bend or a taper for the shared modal preview.
use super::circular_panel::{named_axes, named_line, show_names};
use super::*;
use cad_geom::axis_geom::is_square_to;
use cad_geom::vec_geom::EPS;
use solidcraft_engine::doc::expr::Kind;

/// The axis choice after the Form's own X, Y and Z axes: a construction axis by name.
const NAMED: usize = 3;
/// The type choices.
const TWIST: usize = 0;
const BEND: usize = 1;
const TAPER: usize = 2;

pub(super) struct Inputs {
    kind: usize,
    axis: usize,
    /// The construction axes to choose by name, each with its feature id.
    names: Vec<(String, u64)>,
    name: usize,
    from: String,
    to: String,
    angle: String,
    scale: String,
    /// The Form's own axis that Bend goes to.
    direction: usize,
}
impl Inputs {
    /// Starts with control points and the axis of the Form's symmetry, or the nearest of its own: the
    /// one a twist of the whole Form can follow.
    pub(super) fn new(app: &SolveApp, vertices: &[usize]) -> Self {
        let symmetry = app.session.forms_prototype.as_ref().and_then(|form| form.symmetry.as_ref());
        let axis = symmetry.map_or(0, |symmetry| symmetry.axis);
        let mut inputs = Self {
            kind: TWIST,
            axis,
            names: named_axes(app),
            name: 0,
            from: String::new(),
            to: String::new(),
            angle: "5 deg".into(),
            scale: "0.9".into(),
            direction: 2,
        };
        inputs.fill_direction(app);
        inputs.fill_range(app, vertices, true);
        inputs
    }
    /// The last of the Form's own axes square to the axis, else the last. Not the normal
    /// of a mirror plane, to which a mirrored Form cannot bend. The axes are those without the preview,
    /// which may turn the whole Form.
    fn fill_direction(&mut self, app: &SolveApp) {
        let Some(form) = app.session.forms_prototype.as_ref().map(|form| form.before_tool()) else { return };
        let own = |axis| form.own_axis(axis).ok().map(|(_, direction)| direction);
        let axis = if self.axis == NAMED {
            let named = self.names.get(self.name);
            let mut axes = solidcraft_engine::view::construction_axes(&app.session).into_iter();
            named.and_then(|(_, id)| axes.find(|(feature, ..)| feature == id)).map(|(.., direction)| direction)
        } else {
            own(self.axis)
        };
        let Some(axis) = axis else { return };
        let normal = form.symmetry.as_ref().filter(|symmetry| symmetry.circular.is_none()).map(|symmetry| symmetry.axis);
        let last = |fits: &dyn Fn(Vec3) -> bool| (0..NAMED).rev().find(|&side| Some(side) != normal && own(side).is_some_and(fits));
        // Beside an axis along one of them there is always a square one left.
        self.direction = last(&|side| is_square_to(side, axis, EPS)).or_else(|| last(&|_| true)).unwrap_or(self.direction);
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
/// What to say where one edge takes too much of the change to stay even.
fn steep(app: &SolveApp, report: &serde_json::Value) -> Option<String> {
    let (turn, rows) = (report["edge_turn"].as_f64()?, report["rows"].as_u64()?);
    Some(tr!(app, "forms.deform.steep", degrees = &format!("{turn:.1}"), count = &rows.to_string()))
}
/// What to say where points move past points of their row that stay.
fn beside(app: &SolveApp, report: &serde_json::Value) -> Option<String> {
    let count = report["passing_held"].as_u64().filter(|&count| count > 0)?;
    Some(tr!(app, "forms.deform.beside", count = &count.to_string()))
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let invalid = || tr!(app, "forms.prototype.invalid_number").to_owned();
    let inputs = state.deform.as_ref().ok_or_else(invalid)?;
    let (key, axis) = inputs.axis(app)?;
    let number = |text: &str, kind| controls::number(app, text, kind).ok_or_else(invalid);
    let mut given = json!({
        "vertices":state.vertices,"from":number(&inputs.from, Kind::Length)?,"to":number(&inputs.to, Kind::Length)?,
        "points":if state.controls{"control"}else{"surface"},
    });
    given[key] = axis;
    if inputs.kind == TAPER {
        given["scale"] = json!(number(&inputs.scale, Kind::Unitless)?);
    } else {
        given["angle"] = json!(number(&inputs.angle, Kind::Angle)?.to_degrees());
    }
    if inputs.kind == BEND {
        given["direction"] = json!(inputs.direction);
    }
    given["type"] = json!(match inputs.kind {
        BEND => "bend",
        TAPER => "taper",
        _ => "twist",
    });
    Ok(json!({"deform":given}))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut inputs) = state.deform.take() else {
        return;
    };
    let kinds = [tr!(app, "ui.twist"), tr!(app, "forms.deform.bend"), tr!(app, "forms.deform.taper")];
    let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.prototype.primitive_label"), "forms_deform_type", &mut inputs.kind, &kinds);
    crate::scenario::publish_handle("forms_deform_type", r.rect.center());
    let axes =
        [tr!(app, "forms.prototype.x"), tr!(app, "forms.prototype.y"), tr!(app, "forms.prototype.z"), tr!(app, "ui.feature_kind.construction_axis")];
    let before = (inputs.axis, inputs.name, state.controls);
    let r = crate::ui_kit::choice_row(ui, tr!(app, "ui.axis"), "forms_deform_axis", &mut inputs.axis, &axes);
    crate::scenario::publish_handle("forms_deform_axis", r.rect.center());
    if inputs.axis == NAMED {
        show_names(app, ui, "forms_deform_axis_name", &inputs.names, &mut inputs.name);
    }
    if (before.0, before.1) != (inputs.axis, inputs.name) {
        inputs.fill_direction(app);
    }
    if inputs.kind == BEND {
        let (sides, labels): (Vec<usize>, Vec<&str>) =
            axes.iter().enumerate().take(NAMED).filter(|(own, _)| *own != inputs.axis).map(|(own, label)| (own, *label)).unzip();
        let mut chosen = sides.iter().position(|own| *own == inputs.direction).unwrap_or(0);
        let r = crate::ui_kit::choice_row(ui, tr!(app, "ui.direction"), "forms_deform_direction", &mut chosen, &labels);
        crate::scenario::publish_handle("forms_deform_direction", r.rect.center());
        inputs.direction = sides.get(chosen).copied().unwrap_or(inputs.direction);
    }
    let size = if inputs.kind == TAPER {
        (tr!(app, "forms.deform.scale"), "forms_deform_scale", &mut inputs.scale)
    } else {
        (tr!(app, "ui.angle"), "forms_deform_angle", &mut inputs.angle)
    };
    for (label, handle, value) in [
        (tr!(app, "forms.deform.from"), "forms_deform_from", &mut inputs.from),
        (tr!(app, "forms.deform.to"), "forms_deform_to", &mut inputs.to),
        size,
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
    for notice in [steep, beside] {
        if let Some(line) = shown_report(state).and_then(|report| notice(app, report)) {
            show_lines(ui, vec![(line, false)]);
        }
    }
    state.deform = Some(inputs);
}
/// What the type does. It stands below the refusal and the notices: a small window shows only its start.
pub(super) fn show_help(app: &SolveApp, ui: &mut egui::Ui, state: &State) {
    let help = match state.deform.as_ref().map(|inputs| inputs.kind) {
        Some(BEND) => tr!(app, "forms.deform.bend_help"),
        Some(TAPER) => tr!(app, "forms.deform.taper_help"),
        _ => tr!(app, "forms.deform.twist_help"),
    };
    ui.add(egui::Label::new(help).wrap());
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

    /// Whether the panel shows `upper` above the help of Twist.
    fn above_help(app: &mut SolveApp, state: &mut State, upper: &str) -> bool {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0, 3000.0))), ..Default::default() };
        let shown = crate::fonts::test_context().run_ui(input, |ui| show_body(app, ui, state)).shapes;
        let height = |text: &str| {
            let found = shown.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => Some(shape.pos.y),
                _ => None,
            });
            found.unwrap_or_else(|| panic!("{text} is not shown"))
        };
        height(upper) < height(tr!(app, "forms.deform.twist_help"))
    }

    /// 15 degrees for each of the two rows a side say nothing, 15.5 do. That and a refusal stand above
    /// the help.
    #[test]
    fn the_panel_says_when_one_edge_turns_too_far() {
        for (angle, said) in [("30", None), ("31", Some("15.5"))] {
            let mut app = wing(Some(0));
            start(&mut app, Mode::Deform);
            let mut state = app.forms_prototype.tool_panel.take().unwrap();
            state.deform.as_mut().unwrap().angle = angle.into();
            let given = params(&app, &state).unwrap();
            compute_sync(&mut app, &mut state, given.clone());
            update_request(&mut state, Ok(given), 0.0);
            let line = steep(&app, shown_report(&state).unwrap());
            assert_eq!(line.is_some(), said.is_some(), "{line:?}");
            if let (Some(line), Some(turn)) = (line, said) {
                assert!(
                    line.contains(turn) && line.contains("at least 3 equally long rows") && line.contains(tr!(app, "forms.prototype.insert_edge")),
                    "{line}"
                );
                assert!(above_help(&mut app, &mut state, &line));
                state.deform.as_mut().unwrap().angle = "abc".into();
                let refused = tr!(app, "forms.prototype.invalid_number").to_owned();
                assert!(above_help(&mut app, &mut state, &refused));
            }
            app.forms_prototype.tool_panel = Some(state);
            cancel(&mut app);
        }
    }

    /// One corner of the tip goes 2 * 10 sin 30 = 10 mm at 60 degrees, as far as its edge is long, beside
    /// the rest of its row, which stays.
    #[test]
    fn the_panel_says_where_part_of_a_row_stays() {
        let mut app = wing(None);
        let corner = at(&app, 40.0, 10.0);
        app.forms_prototype.selected.insert(corner);
        start(&mut app, Mode::Deform);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        for (angle, said) in [("59", false), ("61", true)] {
            let inputs = state.deform.as_mut().unwrap();
            (inputs.angle, inputs.from, inputs.to) = (angle.into(), "0 mm".into(), "40 mm".into());
            let given = params(&app, &state).unwrap();
            compute_sync(&mut app, &mut state, given.clone());
            update_request(&mut state, Ok(given), 0.0);
            let line = beside(&app, shown_report(&state).unwrap());
            assert_eq!(line.is_some(), said, "{line:?}");
            if let Some(line) = line {
                assert!(line.contains(": 1.") && above_help(&mut app, &mut state, &line), "{line}");
            }
        }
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

    /// Each type sends its own numbers. Bend starts toward an own axis in the mirror plane.
    #[test]
    fn a_bend_and_a_taper_send_their_own_fields() {
        let mut app = wing(Some(0));
        start(&mut app, Mode::Deform);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let common = json!({"axis":0,"vertices":[],"from":0.0,"to":40.0,"points":"control"});
        let with = |more: serde_json::Value| {
            let mut given = common.clone();
            given.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            json!({"deform":given})
        };
        state.deform.as_mut().unwrap().kind = TAPER;
        assert_eq!(params(&app, &state).unwrap(), with(json!({"type":"taper","scale":0.9})));
        let inputs = state.deform.as_mut().unwrap();
        (inputs.kind, inputs.angle) = (BEND, "0".into());
        assert_eq!(params(&app, &state).unwrap(), with(json!({"type":"bend","angle":0.0,"direction":2})));
        // Any axis, with the mirror X: along Z not to Z, nor out of the mirror plane to X.
        let inputs = state.deform.as_mut().unwrap();
        for (axis, direction) in [(0, 2), (1, 2), (2, 1)] {
            inputs.axis = axis;
            inputs.fill_direction(&app);
            assert_eq!(inputs.direction, direction, "{axis}");
        }
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        // Mirrored top and bottom it opens on Z, and Bend starts toward Y, also along X.
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[80,20,20],"segments":[4,1,1],"levels":1})).unwrap();
        app.run("form.prototype.symmetry", json!({"axis":2})).unwrap();
        start(&mut app, Mode::Deform);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let inputs = state.deform.as_mut().unwrap();
        assert_eq!((inputs.axis, inputs.direction), (2, 1));
        inputs.axis = 0;
        inputs.fill_direction(&app);
        assert_eq!(inputs.direction, 1);
        // The surface of the box ends 5 mm before its cage at both ends.
        for (controls, ends) in [(true, ["-40 mm", "40 mm"]), (false, ["-35 mm", "35 mm"])] {
            inputs.fill_range(&app, &[], controls);
            assert_eq!([&inputs.from, &inputs.to], ends);
        }
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }

    /// A construction axis along Z leaves Y, one along Y leaves Z. None of the own axes is square to
    /// one along (1, 1, 1), where the last serves; one along (1, 0, 1) is square to Y.
    #[test]
    fn a_bend_starts_square_to_a_construction_axis() {
        let mut app = wing(None);
        for (name, to) in [("Post", [0, 0, 10]), ("Hinge", [0, 10, 0]), ("Corner", [10, 10, 10]), ("Brace", [10, 0, 10])] {
            app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":to},"name":name})).unwrap();
        }
        start(&mut app, Mode::Deform);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let inputs = state.deform.as_mut().unwrap();
        inputs.axis = NAMED;
        for (name, direction) in [("Post", 1), ("Hinge", 2), ("Corner", 2), ("Brace", 1)] {
            inputs.name = inputs.names.iter().position(|(other, _)| other == name).unwrap();
            inputs.direction = 0;
            inputs.fill_direction(&app);
            assert_eq!(inputs.direction, direction, "{name}");
        }
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }

    /// With From and To before all points, a twist turns the whole Form and its axes: the box about Z,
    /// so that its X runs along the world's Y, then about X, so that its Z lies along Y. The next
    /// preview starts from the Form as it was, and so do the range along X and the direction.
    #[test]
    fn a_preview_that_turns_the_whole_form_changes_no_range_and_no_direction() {
        let mut app = wing(None);
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[80,20,20],"segments":[4,1,1],"levels":1})).unwrap();
        app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,0,10]},"name":"Post"})).unwrap();
        start(&mut app, Mode::Deform);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        for (about, own) in [(2, 0), (0, 2)] {
            let given = json!({"type":"twist","axis":about,"vertices":[],"from":-100,"to":-50,"angle":90,"points":"control"});
            compute_sync(&mut app, &mut state, json!({"deform":given}));
            let turned = app.session.forms_prototype.as_ref().unwrap().own_axis(own).unwrap().1;
            assert!((turned.y.abs() - 1.0).abs() < 1e-9, "{turned:?}");
            let inputs = state.deform.as_mut().unwrap();
            (inputs.axis, inputs.direction) = (0, 0);
            inputs.fill_range(&app, &[], true);
            assert_eq!([&inputs.from, &inputs.to], ["-40 mm", "40 mm"]);
            inputs.axis = NAMED;
            inputs.fill_direction(&app);
            assert_eq!(inputs.direction, 1);
        }
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }

    /// Made symmetric about y = 5 the sheet keeps its row at y = 10, and has its others at 5 and 0. The
    /// panel starts across that plane.
    #[test]
    fn a_mirror_off_the_origin_gives_the_axis_and_the_start() {
        let mut app = wing(None);
        app.run("form.prototype.make_symmetric", json!({"plane":{"origin":[0,5,0],"normal":[0,1,0]}})).unwrap();
        start(&mut app, Mode::Deform);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!((state.deform.as_ref().unwrap().axis, range(&state)), (1, ["5 mm", "10 mm"]));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }
}
