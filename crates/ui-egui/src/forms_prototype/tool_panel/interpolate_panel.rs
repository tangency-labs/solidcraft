//! Interpolate: which points the surface is to pass through, and what the preview did, for the
//! shared modal preview. The tool has nothing to set: the selection it starts with is its input.
use super::*;

pub(super) fn params(state: &State) -> serde_json::Value {
    json!({"interpolate":{"vertices":state.vertices}})
}
/// A distance in mm: three decimals, and a power of ten for one too small for them.
fn mm(value: &serde_json::Value) -> String {
    match value.as_f64() {
        None => "?".to_owned(),
        Some(0.0) => "0".to_owned(),
        Some(v) if v.abs() < 0.0005 => solidcraft_engine::doc::display_units::power_of_ten(&format!("{v:.1e}")),
        Some(v) => format!("{v:.3}"),
    }
}
/// The result in words, and whether each line is good news.
pub(super) fn lines(app: &SolveApp, report: &serde_json::Value) -> Vec<(String, bool)> {
    let count = |key: &str| report[key].as_u64().unwrap_or(0);
    let mut out = vec![
        (tr!(app, "forms.interpolate.result", points = &count("points").to_string()), true),
        (tr!(app, "forms.interpolate.deviation", deviation = &mm(&report["deviation"])), true),
        (
            tr!(
                app,
                "forms.interpolate.moved",
                moved = &count("moved").to_string(),
                distance = &mm(&report["largest_move"]),
                before = &mm(&report["before"])
            ),
            true,
        ),
    ];
    if count("held") > 0 {
        out.push((tr!(app, "forms.interpolate.held", count = &count("held").to_string()), false));
    }
    out
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &State) {
    // Which points, in Pull's words: both tools take the selection they start with.
    let points = if state.vertices.is_empty() {
        tr!(app, "forms.pull.all_points").to_owned()
    } else {
        tr!(app, "forms.pull.selected_points", count = &state.vertices.len().to_string())
    };
    ui.add(egui::Label::new(points).wrap());
    // The result stands above the help, so that it shows without scrolling in a small window.
    if let Some(report) = shown_report(state) {
        show_lines(ui, lines(app, report));
    }
    ui.add(egui::Label::new(tr!(app, "forms.interpolate.help")).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box of `size` mm with one face a side: its eight corners are its points.
    fn cube(size: f64) -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[size,size,size],"segments":[1,1,1],"levels":2})).unwrap();
        app
    }
    fn points(app: &SolveApp) -> Vec<Vec3> {
        app.session.forms_prototype.as_ref().unwrap().control_positions()
    }
    fn corner(app: &SolveApp, at: [f64; 3]) -> usize {
        points(app).iter().position(|p| p.dist(Vec3::new(at[0], at[1], at[2])) < 1e-9).unwrap()
    }
    /// Run the preview the panel asks for, as a frame does.
    fn preview(app: &mut SolveApp, state: &mut State) {
        let given = params(state);
        compute_sync(app, state, given.clone());
        update_request(state, Ok(given), 0.0);
    }

    #[test]
    fn the_panel_previews_every_point_tells_the_result_and_applies_one_edit() {
        // A corner of a cube has its place on the surface at half the corner (see the kernel's
        // tests), so the cube of 12 mm grows to 24 mm: every corner goes from 6 to 12 mm along
        // each axis, 6 √3 = 10.392 mm, and the surface was 3 √3 = 5.196 mm off before.
        let mut app = cube(12.0);
        start(&mut app, Mode::Interpolate);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&state), json!({"interpolate":{"vertices":[]}}));
        assert!(shown_report(&state).is_none());
        preview(&mut app, &mut state);
        assert_eq!(state.error, None);
        assert!(can_apply(&state));
        assert!(points(&app).iter().all(|p| [p.x, p.y, p.z].iter().all(|v| (v.abs() - 12.0).abs() < 1e-6)));
        let report = shown_report(&state).unwrap().clone();
        assert_eq!([&report["points"], &report["held"], &report["moved"]], [&json!(8), &json!(0), &json!(8)]);
        assert!((report["largest_move"].as_f64().unwrap() - 10.392304845413264).abs() < 1e-6);
        assert!((report["before"].as_f64().unwrap() - 5.196152422706632).abs() < 1e-6);
        assert!(report["deviation"].as_f64().unwrap() <= 1e-6);
        let told = lines(&app, &report);
        assert_eq!(told.iter().map(|(_, good)| *good).collect::<Vec<_>>(), [true, true, true]);
        assert_eq!(told[0].0, "Points the surface now passes through: 8");
        assert_eq!(told[2].0, "Control points moved: 8, the farthest by 10.392 mm. Before, the surface was up to 5.196 mm off.");
        // A deviation too small for three decimals is told as a power of ten, none as 0.
        assert_eq!([mm(&json!(0.0)), mm(&json!(2.5e-10)), mm(&json!(0.0125)), mm(&json!(null))], ["0", "2.5 × 10⁻¹⁰", "0.013", "?"]);
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        assert!(points(&app).iter().all(|p| (p.x.abs() - 12.0).abs() < 1e-6));
    }

    #[test]
    fn the_selection_is_what_moves_and_cancel_puts_the_form_back() {
        // One corner of the cube of 6 mm: its place is half the corner plus 9/24 of its own move,
        // so it moves by (24/9) 1.5 = 4 mm along each axis, from (3, 3, 3) to (7, 7, 7).
        let mut app = cube(6.0);
        let before = points(&app);
        let picked = corner(&app, [3.0, 3.0, 3.0]);
        app.forms_prototype.selected.insert(picked);
        start(&mut app, Mode::Interpolate);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&state), json!({"interpolate":{"vertices":[picked]}}));
        preview(&mut app, &mut state);
        assert!(can_apply(&state), "{:?}", state.error);
        let after = points(&app);
        assert!(after[picked].dist(Vec3::new(7.0, 7.0, 7.0)) < 1e-6);
        assert!((0..8).filter(|&id| id != picked).all(|id| after[id] == before[id]));
        assert_eq!(shown_report(&state).unwrap()["points"], 1);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(points(&app), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
    }

    #[test]
    fn a_frozen_point_is_told_and_a_refused_preview_cannot_be_applied() {
        let mut app = cube(12.0);
        let frozen = corner(&app, [6.0, 6.0, 6.0]);
        app.run("form.prototype.freeze", json!({"vertices":[frozen]})).unwrap();
        start(&mut app, Mode::Interpolate);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        preview(&mut app, &mut state);
        assert!(can_apply(&state), "{:?}", state.error);
        let report = shown_report(&state).unwrap().clone();
        assert_eq!([&report["points"], &report["held"]], [&json!(7), &json!(1)]);
        let told = lines(&app, &report);
        assert_eq!(told.iter().map(|(_, good)| *good).collect::<Vec<_>>(), [true, true, true, false]);
        assert_eq!(told[3].0, "Frozen points left out: 1. They stay where they are.");
        assert!(points(&app)[frozen].dist(Vec3::new(6.0, 6.0, 6.0)) < 1e-12);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        // Only the frozen point: nothing to solve, the command's refusal is the panel's error.
        app.forms_prototype.selected.insert(frozen);
        start(&mut app, Mode::Interpolate);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        preview(&mut app, &mut state);
        assert!(!can_apply(&state) && shown_report(&state).is_none());
        assert!(state.error.as_ref().unwrap().contains("frozen"), "{:?}", state.error);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }

    #[test]
    fn a_form_surface_does_not_open_the_tool() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        assert_eq!(unavailable(&app, Mode::Interpolate), Some("forms.prototype.active_form_required"));
        app.session.execute("solid.box", &json!({"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
        // Its guide points are on its surface already; the panel says what every tool that
        // moves the grid is told there.
        assert_eq!(unavailable(&app, Mode::Interpolate), Some("forms.prototype.surface_fixed_grid"));
        start(&mut app, Mode::Interpolate);
        assert!(!active(&app));
    }
}
