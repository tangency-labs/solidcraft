//! Smooth and Even out: mode, strength and iterations for the shared modal preview.
use super::*;
use solidcraft_engine::doc::expr::Kind;

const MODES: [&str; 2] = ["smooth", "even_out"];

pub(super) struct Inputs {
    /// The soft selection weight of each of the tool's points; none when all move in full.
    weights: Option<Vec<f64>>,
    mode: usize,
    strength: String,
    iterations: String,
}
impl Inputs {
    /// The inputs for the selection, and with soft selection on the points it reaches in place of
    /// `vertices`. No selection moves every point in full.
    pub(super) fn new(app: &SolveApp, vertices: &mut Vec<usize>) -> Result<Self, String> {
        let mut weights = None;
        if app.forms_prototype.soft.enabled && !vertices.is_empty() {
            let reached = soft_selection::targets(app, false)?.influence;
            *vertices = reached.keys().copied().collect();
            weights = Some(reached.into_values().collect());
        }
        Ok(Self { weights, mode: 0, strength: "0.5".into(), iterations: "1".into() })
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.smooth.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let number = |text: &str| controls::number(app, text, Kind::Unitless).ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned());
    let strength = number(&inputs.strength)?;
    if strength <= 0.0 || strength > 1.0 {
        return Err(tr!(app, "forms.smooth.strength_range").to_owned());
    }
    let iterations = number(&inputs.iterations)?;
    if !(1.0..=100.0).contains(&iterations) || iterations.fract() != 0.0 {
        return Err(tr!(app, "forms.smooth.iterations_range").to_owned());
    }
    Ok(json!({"smooth":{
        "vertices":state.vertices,"weights":inputs.weights,"mode":MODES.get(inputs.mode),"strength":strength,"iterations":iterations as usize,
        "points":if state.controls{"control"}else{"surface"},
    }}))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(inputs) = state.smooth.as_mut() else {
        return;
    };
    let modes = [tr!(app, "forms.smooth.smooth"), tr!(app, "forms.smooth.even_out")];
    let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.smooth.mode"), "forms_smooth_mode", &mut inputs.mode, &modes);
    crate::scenario::publish_handle("forms_smooth_mode", r.rect.center());
    for (label, handle, value) in [
        (tr!(app, "ui.fair_strength"), "forms_smooth_strength", &mut inputs.strength),
        (tr!(app, "ui.fair_iterations"), "forms_smooth_iterations", &mut inputs.iterations),
    ] {
        crate::ui_kit::expr_row_as(ui, label, handle, value);
    }
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.smooth.controls"), &mut state.controls);
    crate::scenario::publish_handle("forms_tool_controls", r.rect.center());
    ui.add(egui::Label::new(tr!(app, "forms.smooth.help")).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of 4 by 4 faces of 10 mm about the origin, its centre lifted by 6 mm.
    fn bumped() -> (SolveApp, usize) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
        let centre = point(&app, 0.0, 0.0);
        app.run("form.prototype.set_vertices", json!({"vertices":[centre],"positions":[[0,0,6]]})).unwrap();
        (app, centre)
    }
    fn point(app: &SolveApp, x: f64, y: f64) -> usize {
        app.session
            .forms_prototype
            .as_ref()
            .unwrap()
            .control_positions()
            .iter()
            .position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9)
            .unwrap()
    }
    fn height(app: &SolveApp, id: usize) -> f64 {
        app.session.forms_prototype.as_ref().unwrap().control_positions()[id].z
    }
    fn request(vertices: &[usize], weights: Option<&[f64]>, mode: &str, strength: f64, iterations: usize, points: &str) -> serde_json::Value {
        json!({"smooth":{"vertices":vertices,"weights":weights,"mode":mode,"strength":strength,"iterations":iterations,"points":points}})
    }

    #[test]
    fn the_panel_requests_its_fields_refuses_bad_numbers_and_applies_one_edit() {
        let (mut app, centre) = bumped();
        app.forms_prototype.selected.insert(centre);
        start(&mut app, Mode::Smooth);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // Control points, though the section has surface points.
        assert!(!controls::projection_settings(&app).1);
        assert_eq!(params(&app, &state).unwrap(), request(&[centre], None, "smooth", 0.5, 1, "control"));
        state.controls = false;
        assert_eq!(params(&app, &state).unwrap(), request(&[centre], None, "smooth", 0.5, 1, "surface"));
        state.controls = true;
        for (strength, iterations, refusal) in [
            ("0", "1", "forms.smooth.strength_range"),
            ("1.5", "1", "forms.smooth.strength_range"),
            ("1", "0", "forms.smooth.iterations_range"),
            ("1", "2.5", "forms.smooth.iterations_range"),
            ("1", "101", "forms.smooth.iterations_range"),
            ("much", "1", "forms.prototype.invalid_number"),
        ] {
            let inputs = state.smooth.as_mut().unwrap();
            (inputs.strength, inputs.iterations) = (strength.into(), iterations.into());
            assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id(refusal));
        }
        *state.smooth.as_mut().unwrap() = Inputs { weights: None, mode: 1, strength: "1".into(), iterations: "3".into() };
        assert_eq!(params(&app, &state).unwrap(), request(&[centre], None, "even_out", 1.0, 3, "control"));
        // Smooth at full strength brings the centre down to its four neighbours.
        state.smooth.as_mut().unwrap().mode = 0;
        let given = params(&app, &state).unwrap();
        compute_sync(&mut app, &mut state, given.clone());
        update_request(&mut state, Ok(given), 0.0);
        assert!(can_apply(&state) && height(&app, centre).abs() < 1e-9);
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 2);
        assert!(height(&app, centre).abs() < 1e-9);
    }

    #[test]
    fn soft_selection_gives_the_points_it_reaches_with_their_weights() {
        let (mut app, centre) = bumped();
        let beside = point(&app, 10.0, 0.0);
        // Nothing selected: every point, in full, whether soft selection is on or not.
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "12 mm".into();
        start(&mut app, Mode::Smooth);
        assert_eq!(params(&app, app.forms_prototype.tool_panel.as_ref().unwrap()).unwrap(), request(&[], None, "smooth", 0.5, 1, "control"));
        cancel(&mut app);
        // The centre selected: a radius of 12 mm reaches its four neighbours at 10 mm.
        app.forms_prototype.selected.insert(centre);
        let reached = soft_selection::targets(&app, false).unwrap().influence;
        let weight = reached[&beside];
        assert!(reached.len() == 5 && reached[&centre] == 1.0 && weight > 0.0 && weight < 1.0);
        start(&mut app, Mode::Smooth);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let (ids, weights): (Vec<_>, Vec<_>) = reached.into_iter().unzip();
        assert_eq!(params(&app, &state).unwrap(), request(&ids, Some(&weights), "smooth", 0.5, 1, "control"));
        // A neighbour sees the centre at 6 mm and three points at 0: its full step is 1.5 mm.
        state.smooth.as_mut().unwrap().strength = "1".into();
        let given = params(&app, &state).unwrap();
        compute_sync(&mut app, &mut state, given);
        assert_eq!(state.error, None);
        assert!((height(&app, beside) - 1.5 * weight).abs() < 1e-9 && height(&app, centre).abs() < 1e-9);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        // A soft selection that is refused does not start the tool. (Cancel put back the selection
        // the tool started with, which the view knows nothing of here.)
        app.forms_prototype.selected.insert(centre);
        app.forms_prototype.soft.radius = "none".into();
        start(&mut app, Mode::Smooth);
        assert!(!active(&app));
    }
}
