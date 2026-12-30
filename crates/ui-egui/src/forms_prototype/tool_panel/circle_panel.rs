//! Fit to circle: the diameter for the shared modal preview, and how round the ring came out.
use super::*;
use solidcraft_engine::doc::expr::Kind;
use solidcraft_feature_forms::chain_curve::chain_of;

pub(super) struct Inputs {
    /// How many points the ring of the selected edges has.
    points: usize,
    /// The diameter, as typed or as the preview filled it in.
    diameter: String,
    /// What the preview filled in: that of the circle nearest the ring. While the field still
    /// says it, the command is asked for that circle and not for the rounded number.
    nearest: Option<String>,
}
impl Inputs {
    /// The inputs for the selected edges; none when they are not one closed ring.
    pub(super) fn new(form: &solidcraft_engine::forms_prototype::Form, edges: &[[usize; 2]]) -> Option<Self> {
        let ring = chain_of(&form.logical.faces, edges).ok().filter(|chain| chain.closed)?;
        Some(Self { points: ring.points.len(), diameter: String::new(), nearest: None })
    }
    /// The field says what the preview filled in, or waits for it.
    fn untouched(&self) -> bool {
        self.nearest.as_ref().map_or(self.diameter.is_empty(), |nearest| *nearest == self.diameter)
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.circle.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let mut given = json!({"edges":state.edges,"points":if state.controls{"control"}else{"surface"}});
    if !inputs.untouched() {
        let diameter = controls::number(app, &inputs.diameter, Kind::Length)
            .filter(|diameter| *diameter > 0.0)
            .ok_or_else(|| tr!(app, "forms.fit_circle.diameter_range").to_owned())?;
        given["diameter"] = json!(diameter);
    }
    Ok(json!({"fit_circle":given}))
}
/// Fill in the diameter of the nearest circle once its preview is there, and again when that
/// changes (surface or control points), as long as nothing else was typed.
fn fill_in(state: &mut State) {
    let Some(diameter) = shown_report(state).map(|report| interpolate_panel::mm(&report["diameter"])) else { return };
    if let Some(inputs) = state.circle.as_mut().filter(|inputs| inputs.untouched()) {
        inputs.diameter = format!("{diameter} mm");
        inputs.nearest = Some(inputs.diameter.clone());
    }
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    fill_in(state);
    let Some(mut inputs) = state.circle.take() else {
        return;
    };
    ui.add(egui::Label::new(tr!(app, "forms.fit_circle.loop", count = &inputs.points.to_string())).wrap());
    crate::ui_kit::expr_row_as(ui, tr!(app, "forms.fit_circle.diameter"), "forms_fit_circle_diameter", &mut inputs.diameter);
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.smooth.controls"), &mut state.controls);
    crate::scenario::publish_handle("forms_tool_controls", r.rect.center());
    state.circle = Some(inputs);
    if let Some(deviation) = shown_report(state).and_then(|report| report.get("deviation")) {
        show_lines(ui, vec![(tr!(app, "forms.fit_circle.deviation", deviation = &interpolate_panel::mm(deviation)), true)]);
    }
    ui.add(egui::Label::new(tr!(app, "forms.fit_circle.help")).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of 4 by 4 faces of 10 mm with the ring of eight edges about its centre
    /// selected.
    fn sheet() -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":2})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let points = form.control_positions();
        let on_ring = |id: usize| (points[id].x.abs().max(points[id].y.abs()) - 10.0).abs() < 1e-9;
        let edges: Vec<[usize; 2]> = form
            .logical
            .faces
            .iter()
            .flat_map(|face| face.iter().zip(face.iter().cycle().skip(1)).map(|(&a, &b)| [a.min(b), a.max(b)]))
            .filter(|edge| edge.iter().all(|&id| on_ring(id)))
            .collect();
        app.forms_prototype.elements.extend(edges.into_iter().map(Element::Edge));
        assert_eq!(app.forms_prototype.elements.len(), 8);
        app
    }
    fn previewed(app: &mut SolveApp, state: &mut State) {
        let given = params(app, state).unwrap();
        compute_sync(app, state, given.clone());
        update_request(state, Ok(given), 0.0);
        assert_eq!(state.error, None);
        fill_in(state);
    }
    fn typed(state: &mut State, diameter: &str) {
        state.circle.as_mut().unwrap().diameter = diameter.into();
    }

    #[test]
    fn the_tool_needs_the_edges_of_one_closed_ring() {
        let mut app = sheet();
        assert!(unavailable(&app, Mode::FitCircle).is_none());
        // Without one of its edges the ring is an open chain, which Edit by Curve still takes.
        app.forms_prototype.elements.pop_first();
        assert!(unavailable(&app, Mode::EditCurve).is_none());
        assert_eq!(unavailable(&app, Mode::FitCircle), Some("forms.fit_circle.select_loop"));
        start(&mut app, Mode::FitCircle);
        assert!(!active(&app));
        app.forms_prototype.elements.clear();
        assert_eq!(unavailable(&app, Mode::FitCircle), Some("forms.fit_circle.select_loop"));
    }

    #[test]
    fn match_is_detached_before_the_tool_opens() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let s = &mut app.session;
        s.execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
        let rim = s.forms_prototype.as_ref().unwrap().cage.boundary_loops().unwrap().remove(0);
        app.forms_prototype.elements.extend(rim.iter().zip(rim.iter().cycle().skip(1)).map(|(&a, &b)| Element::Edge([a.min(b), a.max(b)])));
        assert!(unavailable(&app, Mode::FitCircle).is_none());
        let request = json!({"body":"Support","face":top,"edge":[rim[0], rim[1]],"order":0,"tolerance":0.01});
        app.session.execute("form.prototype.match", &request).unwrap();
        assert_eq!(unavailable(&app, Mode::FitCircle), Some("forms.symmetry.detach_match"));
    }

    #[test]
    fn the_diameter_starts_with_the_nearest_circle_and_a_typed_one_replaces_it() {
        let mut app = sheet();
        start(&mut app, Mode::FitCircle);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let edges = state.edges.clone();
        let nearest = json!({"fit_circle":{"edges":edges,"points":"surface"}});
        assert_eq!(params(&app, &state).unwrap(), nearest);
        previewed(&mut app, &mut state);
        // Four points at 10 mm and four at 10 √2: the diameter is 2 sqrt(150) = 24.4949 mm. The
        // field shows it rounded, and the request stays the one for the circle itself.
        assert_eq!(state.circle.as_ref().unwrap().diameter, "24.495 mm");
        assert_eq!(params(&app, &state).unwrap(), nearest);
        assert!(can_apply(&state) && shown_report(&state).unwrap()["deviation"].as_f64().is_some());
        state.controls = true;
        assert_eq!(params(&app, &state).unwrap(), json!({"fit_circle":{"edges":edges,"points":"control"}}));
        for wrong in ["", "0", "-4 mm", "wide"] {
            typed(&mut state, wrong);
            assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.fit_circle.diameter_range"), "{wrong}");
            // The field is the user's while it says something else.
            fill_in(&mut state);
            assert_eq!(state.circle.as_ref().unwrap().diameter, wrong);
        }
        typed(&mut state, "3 cm");
        assert_eq!(params(&app, &state).unwrap(), json!({"fit_circle":{"edges":edges,"points":"control","diameter":30.0}}));
        previewed(&mut app, &mut state);
        assert_eq!(state.circle.as_ref().unwrap().diameter, "3 cm");
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect()["undo"], 1);
        let points = form.control_positions();
        let ring: std::collections::BTreeSet<usize> = edges.into_iter().flatten().collect();
        assert!(ring.iter().all(|&id| (points[id].length() - 15.0).abs() < 1e-9));
    }
}
