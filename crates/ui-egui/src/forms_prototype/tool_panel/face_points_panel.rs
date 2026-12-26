//! Add face: the Form points picked in the view, in order around the new face, for the shared
//! modal preview.
use super::*;

/// A new face takes 3 or 4 points.
const FEWEST: usize = 3;
const MOST: usize = 4;

/// Pick `vertex`, or drop it when it is picked already. A fifth point is not taken.
pub(super) fn pick(state: &mut State, vertex: usize) {
    if let Some(at) = state.face_points.iter().position(|&v| v == vertex) {
        state.face_points.remove(at);
    } else if state.face_points.len() < MOST {
        state.face_points.push(vertex);
    }
}
/// Take back the last picked point; false when none is picked.
pub(super) fn take_back(state: &mut State) -> bool {
    state.face_points.pop().is_some()
}
/// Nothing to preview before the third point: the count above and the help below say what is missing,
/// so the panel shows no error for it (an empty one).
pub(super) fn params(state: &State) -> Result<serde_json::Value, String> {
    if state.face_points.len() < FEWEST {
        return Err(String::new());
    }
    Ok(json!({"topology":{"tool":"add_face","vertices":state.face_points}}))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    ui.add(egui::Label::new(tr!(app, "forms.add_face.picked", count = &state.face_points.len().to_string())).wrap());
    let r = crate::ui_kit::button(ui, tr!(app, "forms.add_face.take_back"), crate::ui_kit::Button::Enabled(!state.face_points.is_empty()));
    crate::scenario::publish_handle("forms_add_face_take_back", r.rect.center());
    if r.clicked() {
        take_back(state);
    }
    ui.add(egui::Label::new(tr!(app, "forms.add_face.help")).wrap());
}
/// The preview goes once its points are no longer picked or were refused, so the view shows the Form
/// as it was and not a face the panel no longer offers.
pub(super) fn drop_stale_preview(app: &mut SolveApp, state: &mut State) {
    let refused = state.failed.as_ref().is_some_and(|(given, _)| state.desired.as_ref() == Some(given));
    if state.pending.is_none()
        && state.applied.is_some()
        && state.applied != state.desired
        && (state.desired.is_none() || refused)
        && run(app, "form.prototype.tool.cancel", json!({}))
        && run(app, "form.prototype.tool.begin", json!({}))
    {
        state.applied = None;
        state.report = None;
    }
}
/// A click on a point of the Form picks it or drops it again. The picked points are joined in their
/// order, and to the point under the cursor while another can be picked.
pub(super) fn pointer(app: &SolveApp, ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput, state: &mut State) {
    let hover =
        input.hover.filter(|_| input.inside && input.mode.is_none()).and_then(|pos| match surface::nearest_with(app, proj, pos, Pick::Vertex) {
            Some(Element::Vertex(vertex)) => Some(vertex),
            _ => None,
        });
    if input.primary_pressed
        && let Some(vertex) = hover
    {
        pick(state, vertex);
    }
    let tokens = Tokens::get();
    let shown = &app.forms_prototype.projected;
    let screen = |vertex: usize| shown.iter().find(|(id, _, _)| *id == vertex).map(|(_, _, at)| *at);
    for &(id, _, at) in shown {
        if !state.face_points.contains(&id) {
            ui.painter().circle_filled(at, 3.5, tokens.body_edge);
        }
    }
    let mut corners: Vec<_> = state.face_points.iter().filter_map(|&vertex| screen(vertex)).collect();
    let picked = corners.len();
    if let Some(at) = hover.filter(|vertex| !state.face_points.contains(vertex) && state.face_points.len() < MOST).and_then(screen) {
        corners.push(at);
    }
    for pair in corners.windows(2) {
        ui.painter().line_segment([pair[0], pair[1]], Stroke::new(2.0, tokens.accent));
    }
    if corners.len() >= FEWEST
        && let (Some(&first), Some(&last)) = (corners.first(), corners.last())
    {
        ui.painter().line_segment([last, first], Stroke::new(1.0, tokens.accent));
    }
    for &at in corners.iter().take(picked) {
        ui.painter().circle_filled(at, 5.0, tokens.accent);
    }
    if let Some(at) = hover.and_then(screen) {
        ui.painter().circle_stroke(at, 7.0, Stroke::new(1.5, tokens.accent));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of 3 × 3 faces of 10 mm about the origin without its middle face, and the gap's corners
    /// anticlockwise from (-5, -5).
    fn holed() -> (SolveApp, [usize; 4]) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[30,30,1],"segments":[3,3,1],"levels":1})).unwrap();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[4]})).unwrap();
        let cage = &app.session.forms_prototype.as_ref().unwrap().cage;
        let at = |x: f64, y: f64| cage.points.iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap();
        let gap = [at(-5.0, -5.0), at(5.0, -5.0), at(5.0, 5.0), at(-5.0, 5.0)];
        (app, gap)
    }
    fn faces(app: &SolveApp) -> usize {
        app.session.forms_prototype.as_ref().unwrap().cage.faces.len()
    }

    #[test]
    fn the_panel_picks_points_in_order_previews_the_face_and_applies_one_edit() {
        let (mut app, gap) = holed();
        assert_eq!(topology_unavailable(&app, "add_face"), None);
        start(&mut app, Mode::AddFace);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // Before the third point there is nothing to preview, and no message: an empty error.
        assert_eq!(params(&state), Err(String::new()));
        for &vertex in &gap[..2] {
            pick(&mut state, vertex);
        }
        assert_eq!(params(&state), Err(String::new()));
        // A picked point clicked again is dropped; a fifth point is not taken.
        pick(&mut state, gap[1]);
        assert_eq!(state.face_points, [gap[0]]);
        for &vertex in &gap[1..] {
            pick(&mut state, vertex);
        }
        pick(&mut state, 0);
        assert_eq!(state.face_points, gap);
        // Backspace and the key bound to Undo each take back the last point, until none is left.
        app.forms_prototype.tool_panel = Some(state);
        let key = |app: &mut SolveApp, key, mods| crate::forms_prototype::take_back_pick_key(app, key, mods);
        assert!(key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE));
        assert!(key(&mut app, egui::Key::Z, egui::Modifiers::COMMAND));
        assert_eq!(app.forms_prototype.tool_panel.as_ref().unwrap().face_points, gap[..2]);
        assert!(key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE));
        assert!(key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE));
        assert!(!key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE), "nothing left to take back");
        assert!(!key(&mut app, egui::Key::X, egui::Modifiers::NONE));
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(!take_back(&mut state));
        for &vertex in &gap {
            pick(&mut state, vertex);
        }
        let given = params(&state).unwrap();
        assert_eq!(given, json!({"topology":{"tool":"add_face","vertices":gap}}));
        // The preview shows the closed sheet; Apply keeps it as one Undo step after the deletion.
        compute_sync(&mut app, &mut state, given.clone());
        update_request(&mut state, Ok(given), 0.0);
        assert!(can_apply(&state));
        assert_eq!(faces(&app), 9);
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 2);
        assert_eq!(faces(&app), 9);
    }

    #[test]
    fn a_refused_or_shrunk_pick_drops_the_preview_and_says_why() {
        let (mut app, gap) = holed();
        start(&mut app, Mode::AddFace);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        for &vertex in &gap[..3] {
            pick(&mut state, vertex);
        }
        // Three corners of the gap: a triangle, which the view shows.
        let triangle = params(&state).unwrap();
        update_request(&mut state, Ok(triangle.clone()), 0.0);
        compute_sync(&mut app, &mut state, triangle);
        assert_eq!(faces(&app), 9);
        // Down to two points: the triangle goes, Apply is held back, and no message shows.
        take_back(&mut state);
        let two = params(&state);
        update_request(&mut state, two, 1.0);
        drop_stale_preview(&mut app, &mut state);
        assert_eq!(faces(&app), 8);
        assert!(!can_apply(&state));
        assert_eq!(state.error.as_deref(), Some(""));
        // A refused face: the preview goes and the reason shows.
        pick(&mut state, gap[2]);
        let triangle = params(&state).unwrap();
        update_request(&mut state, Ok(triangle.clone()), 2.0);
        compute_sync(&mut app, &mut state, triangle);
        let cage = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let far = cage.points.iter().position(|p| (p.x - 15.0).abs() < 1e-9 && (p.y - 15.0).abs() < 1e-9).unwrap();
        pick(&mut state, far);
        let refused = params(&state).unwrap();
        update_request(&mut state, Ok(refused.clone()), 3.0);
        compute_sync(&mut app, &mut state, refused);
        drop_stale_preview(&mut app, &mut state);
        assert_eq!(faces(&app), 8);
        assert!(!can_apply(&state));
        let error = state.error.clone().unwrap();
        assert!(error.contains(&format!("point {far} without sharing an edge")), "{error}");
        // On a refined Form the tool is not offered.
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        assert_eq!(topology_unavailable(&app, "add_face"), Some("forms.prototype.base_tool_required"));
    }
}
