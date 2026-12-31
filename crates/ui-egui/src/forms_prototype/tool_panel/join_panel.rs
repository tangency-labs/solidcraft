//! Join triangles: the largest angle between two that are joined, and what the preview made of them.
use super::*;

/// Whether the tool has a triangle to take: among the selected faces, or in the whole cage when nothing
/// is selected.
pub(super) fn has_triangle(app: &SolveApp, faces: &[Vec<usize>]) -> bool {
    let selected = &app.forms_prototype.elements;
    faces.iter().enumerate().any(|(id, face)| face.len() == 3 && (selected.is_empty() || selected.contains(&Element::Face(id))))
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let angle = controls::number(app, &state.join_angle, solidcraft_engine::doc::expr::Kind::Angle)
        .ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    // The field reads radians and the command takes degrees: rounded, so that 40 stays 40.
    let angle = (angle.to_degrees() * 1e9).round() / 1e9;
    if !(0.0..=90.0).contains(&angle) {
        return Err(tr!(app, "forms.join.angle_range").to_owned());
    }
    Ok(json!({"topology":{"tool":"join_triangles","faces":state.faces,"angle":angle}}))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    crate::ui_kit::expr_row_as(ui, tr!(app, "ui.angle"), "forms_join_angle", &mut state.join_angle);
    // The result stands above the help, so that it shows without scrolling in a small window.
    if let Some(line) = result(app, state) {
        ui.add(egui::Label::new(line).wrap());
    }
    // An error takes the help's place, so that a small window shows it under the field.
    if state.error.is_none() {
        ui.add(egui::Label::new(tr!(app, "forms.join.help")).wrap());
    }
}
/// What the preview made: "New four-sided faces: 12. Triangles left: 3."
fn result(app: &SolveApp, state: &State) -> Option<String> {
    let report = shown_report(state)?;
    let [faces, left] = ["faces", "left"].map(|key| report.get(key).and_then(serde_json::Value::as_u64).map(|n| n.to_string()));
    Some(tr!(app, "forms.join.result", faces = &faces?, left = &left?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of 3 by 3 faces of 10 mm, whose middle face is two triangles, the last two faces.
    fn sheet() -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[30,30,1],"segments":[3,3,1],"levels":1})).unwrap();
        let [a, b, c, d] = app.session.forms_prototype.as_ref().unwrap().cage.faces[4][..] else { panic!("four sides") };
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[4]})).unwrap();
        for corners in [[a, b, c], [a, c, d]] {
            app.run("form.prototype.topology", json!({"tool":"add_face","vertices":corners})).unwrap();
        }
        app.forms_prototype.elements.clear();
        app
    }
    fn sides(app: &SolveApp) -> Vec<usize> {
        app.session.forms_prototype.as_ref().unwrap().cage.faces.iter().map(Vec::len).collect()
    }

    #[test]
    fn the_panel_joins_the_triangles_tells_the_result_and_applies_one_edit() {
        let mut app = sheet();
        let undo = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let before = undo(&app);
        assert_eq!((sides(&app), topology_unavailable(&app, "join_triangles")), (vec![4, 4, 4, 4, 4, 4, 4, 4, 3, 3], None));
        start(&mut app, Mode::JoinTriangles);
        let mut state = app.forms_prototype.tool_panel.take().expect("the tool starts");
        for (text, angle) in [("40", 40.0), ("35 deg", 35.0), ("90", 90.0), ("0", 0.0)] {
            state.join_angle = text.into();
            assert_eq!(params(&app, &state).unwrap(), json!({"topology":{"tool":"join_triangles","faces":[],"angle":angle}}), "{text}");
        }
        for (text, refusal) in [("90.5", "forms.join.angle_range"), ("-1", "forms.join.angle_range"), ("flat", "forms.prototype.invalid_number")] {
            state.join_angle = text.into();
            assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id(refusal), "{text}");
        }
        state.join_angle = "40".into();
        let given = params(&app, &state).unwrap();
        update_request(&mut state, Ok(given.clone()), 0.0);
        assert_eq!(result(&app, &state), None, "nothing is told before the preview");
        compute_sync(&mut app, &mut state, given);
        assert!(can_apply(&state));
        assert_eq!((sides(&app), result(&app, &state).as_deref()), (vec![4; 9], Some("New four-sided faces: 1. Triangles left: 0.")));
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!((sides(&app), undo(&app)), (vec![4; 9], before + 1));
        // No triangle is left for another run.
        assert_eq!(topology_unavailable(&app, "join_triangles"), Some("forms.join.triangles_required"));
    }

    #[test]
    fn the_tool_needs_a_triangle_among_the_selected_faces_and_no_refinement() {
        let mut app = sheet();
        let [none, some] = [Some("forms.join.triangles_required"), None];
        for (elements, reason) in [
            (vec![Element::Face(0), Element::Face(1)], none),
            (vec![Element::Edge([2, 10])], none),
            (vec![], some),
            (vec![Element::Face(1), Element::Face(8), Element::Edge([2, 10])], some),
        ] {
            app.forms_prototype.elements = elements.into_iter().collect();
            assert_eq!(topology_unavailable(&app, "join_triangles"), reason);
        }
        // The last selection starts the tool with its faces, and Cancel brings it back.
        start(&mut app, Mode::JoinTriangles);
        let state = app.forms_prototype.tool_panel.as_ref().expect("the tool starts");
        assert_eq!(params(&app, state).unwrap()["topology"]["faces"], json!([1, 8]));
        assert_eq!(state.elements.len(), 3);
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[30,30,1],"segments":[3,3,1],"levels":1})).unwrap();
        app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        assert_eq!(topology_unavailable(&app, "join_triangles"), Some("forms.prototype.base_tool_required"));
    }
}
