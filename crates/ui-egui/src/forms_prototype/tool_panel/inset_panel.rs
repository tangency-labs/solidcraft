//! Inset faces: the border's width, a share or a length, and whether each face gets its own, for the
//! shared modal preview.
use super::*;

/// The width the tool starts with.
pub(super) const START: &str = "25 %";

pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let (unit, width) = match controls::share_or_length(app, &state.distance) {
        Some(controls::Measure::Share(share)) => ("fraction", share),
        Some(controls::Measure::Length(length)) => ("distance", length),
        None => return Err(tr!(app, "forms.prototype.invalid_number").to_owned()),
    };
    if width <= 0.0 {
        return Err(tr!(app, "forms.inset.width_range").to_owned());
    }
    let mut topology = json!({"tool":"inset_faces","faces":state.faces,"each":state.inset_each});
    topology[unit] = json!(width);
    Ok(json!({"topology":topology}))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    crate::ui_kit::expr_row_as(ui, tr!(app, "ui.width"), "forms_inset_width", &mut state.distance);
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.inset.each"), &mut state.inset_each);
    crate::scenario::publish_handle("forms_inset_each", r.rect.center());
    // An error takes the help's place, so that a small window shows it under the fields.
    let refused = state.error.is_some() || app.forms_prototype.live.error.is_some() || app.forms_prototype.context.error.is_some();
    if !refused {
        ui.add(egui::Label::new(tr!(app, "forms.inset.help")).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of 4 by 4 faces of 10 mm about the origin, with two faces side by side selected.
    fn sheet() -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
        select(&mut app);
        app
    }
    fn select(app: &mut SolveApp) {
        app.forms_prototype.elements = [5, 6].map(Element::Face).into();
    }
    fn counts(app: &SolveApp) -> [usize; 2] {
        let cage = &app.session.forms_prototype.as_ref().unwrap().cage;
        [cage.points.len(), cage.faces.len()]
    }

    #[test]
    fn the_panel_requests_a_share_or_a_length_refuses_bad_widths_and_applies_one_edit() {
        let mut app = sheet();
        assert_eq!(unavailable(&app, Mode::Inset), None);
        start(&mut app, Mode::Inset);
        let mut state = app.forms_prototype.tool_panel.take().expect("the tool starts");
        for (text, unit, width) in [
            (START, "fraction", 0.25),
            (" 12.5% ", "fraction", 0.125),
            ("3 mm", "distance", 3.0),
            ("0.2 cm", "distance", 2.0),
            ("4", "distance", 4.0),
        ] {
            state.distance = text.into();
            let mut expected = json!({"tool":"inset_faces","faces":[5,6],"each":false});
            expected[unit] = json!(width);
            assert_eq!(params(&app, &state).unwrap(), json!({"topology":expected}), "{text}");
        }
        for (text, refusal) in [
            ("0", "forms.inset.width_range"),
            ("0 %", "forms.inset.width_range"),
            ("-3 mm", "forms.inset.width_range"),
            ("wide", "forms.prototype.invalid_number"),
            ("%", "forms.prototype.invalid_number"),
            ("", "forms.prototype.invalid_number"),
        ] {
            state.distance = text.into();
            assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id(refusal), "{text}");
        }
        // Too wide: the command names the width that fits, and Apply waits.
        state.distance = "6 mm".into();
        let given = params(&app, &state).unwrap();
        update_request(&mut state, Ok(given.clone()), 0.0);
        compute_sync(&mut app, &mut state, given);
        assert!(state.error.as_ref().is_some_and(|error| error.ends_with("its width must be below 5 mm here")) && !can_apply(&state));
        // One border around both faces: six new points and faces. With one for each: eight.
        for (each, expected) in [(false, [31, 22]), (true, [33, 24])] {
            state.distance = "3 mm".into();
            state.inset_each = each;
            let given = params(&app, &state).unwrap();
            update_request(&mut state, Ok(given.clone()), 1.0);
            compute_sync(&mut app, &mut state, given);
            assert!(can_apply(&state));
            assert_eq!(counts(&app), expected);
        }
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!((counts(&app), app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].clone()), ([33, 24], json!(1)));
    }

    #[test]
    fn the_tool_needs_faces_and_a_form_without_refinement() {
        let mut app = sheet();
        app.forms_prototype.elements.clear();
        assert_eq!(unavailable(&app, Mode::Inset), Some("forms.prototype.select_faces_for_tool"));
        start(&mut app, Mode::Inset);
        assert!(!active(&app));
        app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        select(&mut app);
        assert_eq!(unavailable(&app, Mode::Inset), Some("forms.prototype.base_tool_required"));
    }
}
