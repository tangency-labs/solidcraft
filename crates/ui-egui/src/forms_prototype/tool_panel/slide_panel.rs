//! Slide Edge: the amount, typed or dragged in the view, for the shared modal preview.
use super::*;
use solidcraft_engine::doc::expr::Kind;

/// How near the pointer has to be to an edge the points slide along to take hold of it, in pixels.
const GRAB: f32 = 12.0;
/// The shares a drag gives: the command takes more than nothing and less than the whole edge.
const SHARES: std::ops::RangeInclusive<f32> = 0.001..=0.99;

/// Where one point was when the tool started, and where the edge it slides along ends on the
/// positive side and on the negative: none on a side it cannot slide to.
type Way = (Vec3, [Option<Vec3>; 2]);

pub(super) struct Inputs {
    /// A share (`25 %`) or a length (`3 mm`); negative slides to the other side.
    amount: String,
    curved: bool,
    /// The ways of the surface points, then those of the control points.
    ways: [Vec<Way>; 2],
    /// The way a drag in the view holds.
    held: Option<usize>,
}
impl Inputs {
    /// The inputs for the selected edges, or why they do not slide to either side.
    pub(super) fn new(app: &SolveApp, edges: &[[usize; 2]]) -> Result<Self, String> {
        let form = app.session.forms_prototype.as_ref().ok_or_else(|| tr!(app, "forms.prototype.active_form_required").to_owned())?;
        let sides = [false, true].map(|back| form.cage.slide_rails(edges, back, false));
        let ways = [&form.surface.vertices[..], &form.control_positions()[..]].map(|points| {
            let mut ways = std::collections::BTreeMap::<usize, Way>::new();
            for (side, rails) in sides.iter().enumerate() {
                for rail in rails.iter().flatten() {
                    if let (Some(&from), Some(&toward)) = (points.get(rail.point), points.get(rail.toward)) {
                        ways.entry(rail.point).or_insert((from, [None; 2])).1[side] = Some(toward);
                    }
                }
            }
            ways.into_values().collect()
        });
        let [toward, back] = sides;
        // A quarter of the way, to the side the edges can slide to.
        let amount = match (toward, back) {
            (Ok(_), _) => "25 %",
            (Err(_), Ok(_)) => "-25 %",
            // In the words a refused preview has, which come from the command.
            (Err(refusal), Err(_)) => return Err(refusal.to_string()),
        };
        Ok(Self { amount: amount.into(), curved: true, ways, held: None })
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.slide.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let number = |text: &str, kind| controls::number(app, text.trim(), kind).ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned());
    let text = inputs.amount.trim();
    let (unit, amount) = match text.strip_suffix('%') {
        Some(percent) => ("fraction", number(percent, Kind::Unitless)? / 100.0),
        None => ("distance", number(text, Kind::Length)?),
    };
    if amount == 0.0 || (unit == "fraction" && amount.abs() >= 1.0) {
        return Err(tr!(app, "forms.slide.amount_range").to_owned());
    }
    let mut slide = json!({
        "edges":state.edges,"path":if inputs.curved{"curved"}else{"straight"},"points":if state.controls{"control"}else{"surface"},
    });
    slide[unit] = json!(amount);
    Ok(json!({"slide_edge":slide}))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(inputs) = state.slide.as_mut() else {
        return;
    };
    crate::ui_kit::expr_row_as(ui, tr!(app, "forms.slide.amount"), "forms_slide_amount", &mut inputs.amount);
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.slide.curved"), &mut inputs.curved);
    crate::scenario::publish_handle("forms_slide_curved", r.rect.center());
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.slide.controls"), &mut state.controls);
    crate::scenario::publish_handle("forms_tool_controls", r.rect.center());
    ui.add(egui::Label::new(tr!(app, "forms.slide.help")).wrap());
}
/// The share a pointer at `at` gives the way from `from` to the ends `toward` and `back` on the
/// screen: how far it has gone along the edge on the side it is on, negative on the back side.
fn share(from: egui::Pos2, [toward, back]: [Option<egui::Pos2>; 2], at: egui::Pos2) -> Option<f32> {
    use solidcraft_kernel::form_maths::pixel_component;
    let along = |end: egui::Pos2| {
        let edge = end - from;
        let squared = pixel_component(edge.into(), edge.into());
        (squared > 1.0).then(|| pixel_component((at - from).into(), edge.into()) / squared)
    };
    let (toward, back) = (toward.and_then(along), back.and_then(along));
    let share = |along: f32| along.clamp(*SHARES.start(), *SHARES.end());
    match (toward, back) {
        (Some(toward), Some(back)) if back > toward => Some(-share(back)),
        (Some(toward), _) => Some(share(toward)),
        (None, Some(back)) => Some(-share(back)),
        (None, None) => None,
    }
}
/// The edges the points slide along, drawn over the view, and a drag along one of them as the amount.
pub(super) fn pointer(ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput, state: &mut State) {
    let controls = usize::from(state.controls);
    let Some(inputs) = state.slide.as_mut() else { return };
    let tokens = Tokens::get();
    let ways: Vec<_> = inputs.ways[controls]
        .iter()
        .map(|(from, ends)| proj.to_screen(*from).map(|from| (from, ends.map(|end| end.and_then(|end| proj.to_screen(end))))))
        .collect();
    for (from, ends) in ways.iter().flatten() {
        for end in ends.iter().flatten() {
            ui.painter().line_segment([*from, *end], Stroke::new(1.5, tokens.accent));
        }
        ui.painter().circle_filled(*from, 3.5, tokens.accent);
    }
    let at = input.hover.filter(|_| input.inside && input.mode.is_none());
    if !input.primary_down {
        inputs.held = None;
    } else if input.primary_pressed
        && let Some(at) = at
    {
        let near = |(from, ends): &(egui::Pos2, [Option<egui::Pos2>; 2])| {
            let to = |end: &egui::Pos2| solidcraft_kernel::form_maths::pixel_segment_distance(at.into(), (*from).into(), (*end).into());
            ends.iter().flatten().map(to).min_by(f32::total_cmp)
        };
        inputs.held = ways
            .iter()
            .enumerate()
            .filter_map(|(index, way)| Some((near(way.as_ref()?)?, index)))
            .filter(|(distance, _)| *distance < GRAB)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, index)| index);
    }
    if let Some((from, ends)) = inputs.held.and_then(|held| ways.get(held).copied().flatten())
        && let Some(at) = input.hover
        && let Some(share) = share(from, ends, at)
    {
        inputs.amount = format!("{:.1} %", share * 100.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of 4 by 4 faces of 10 mm about the origin, with the edges of its row y = 0 selected.
    fn sheet() -> (SolveApp, [usize; 5]) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
        let row = [-20.0, -10.0, 0.0, 10.0, 20.0].map(|x| point(&app, x, 0.0));
        select(&mut app, &row);
        (app, row)
    }
    fn select(app: &mut SolveApp, row: &[usize]) {
        app.forms_prototype.elements = row.windows(2).map(|pair| Element::Edge([pair[0].min(pair[1]), pair[0].max(pair[1])])).collect();
    }
    fn point(app: &SolveApp, x: f64, y: f64) -> usize {
        let points = app.session.forms_prototype.as_ref().unwrap().control_positions();
        points.iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap()
    }
    fn place(app: &SolveApp, id: usize) -> [f64; 3] {
        let p = app.session.forms_prototype.as_ref().unwrap().control_positions()[id];
        [p.x, p.y, p.z].map(|v| (v * 1e9).round() / 1e9 + 0.0)
    }

    #[test]
    fn the_panel_requests_its_fields_refuses_bad_amounts_and_applies_one_edit() {
        let (mut app, row) = sheet();
        assert_eq!(unavailable(&app, Mode::SlideEdge), None);
        start(&mut app, Mode::SlideEdge);
        let mut state = app.forms_prototype.tool_panel.take().expect("the tool starts");
        let edges = state.edges.clone();
        assert_eq!(edges.len(), 4);
        // A quarter of the way along the curve, for the points on the surface.
        assert_eq!(params(&app, &state).unwrap(), json!({"slide_edge":{"edges":edges,"path":"curved","points":"surface","fraction":0.25}}));
        state.controls = true;
        state.slide.as_mut().unwrap().curved = false;
        for (text, request) in [
            ("-40%", json!({"fraction":-0.4})),
            (" 12.5 % ", json!({"fraction":0.125})),
            ("3 mm", json!({"distance":3.0})),
            ("-0.5 cm", json!({"distance":-5.0})),
            ("2", json!({"distance":2.0})),
        ] {
            state.slide.as_mut().unwrap().amount = text.into();
            let mut expected = json!({"edges":edges,"path":"straight","points":"control"});
            expected.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
            assert_eq!(params(&app, &state).unwrap(), json!({"slide_edge":expected}), "{text}");
        }
        for (text, refusal) in [
            ("0", "forms.slide.amount_range"),
            ("0 %", "forms.slide.amount_range"),
            ("100 %", "forms.slide.amount_range"),
            ("-150%", "forms.slide.amount_range"),
            ("far", "forms.prototype.invalid_number"),
            ("", "forms.prototype.invalid_number"),
        ] {
            state.slide.as_mut().unwrap().amount = text.into();
            assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id(refusal), "{text}");
        }
        // The row goes 4 mm to one side: every point of it, and no other.
        state.slide.as_mut().unwrap().amount = "40 %".into();
        let given = params(&app, &state).unwrap();
        compute_sync(&mut app, &mut state, given.clone());
        update_request(&mut state, Ok(given), 0.0);
        assert_eq!(state.error, None);
        assert!(can_apply(&state));
        let side = place(&app, row[0])[1];
        assert_eq!(side.abs(), 4.0);
        assert_eq!(row.map(|id| place(&app, id)), [-20.0, -10.0, 0.0, 10.0, 20.0].map(|x| [x, side, 0.0]));
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        assert_eq!(row.map(|id| place(&app, id)[1]), [side; 5]);
    }

    #[test]
    fn the_tool_needs_edges_that_slide_and_starts_toward_the_side_they_can_go_to() {
        let (mut app, row) = sheet();
        // No edge selected.
        app.forms_prototype.elements.clear();
        assert_eq!(unavailable(&app, Mode::SlideEdge), Some("forms.prototype.select_edges_for_tool"));
        // Two edges that do not meet: the command's refusal, and no tool.
        select(&mut app, &row[..2]);
        app.forms_prototype.elements.insert(Element::Edge([row[3].min(row[4]), row[3].max(row[4])]));
        start(&mut app, Mode::SlideEdge);
        assert!(!active(&app));
        assert_eq!(
            app.status.as_ref().map(|status| status.0.as_str()),
            Some("subdivision: the selected edges are more than one chain: select edges that join end to end")
        );
        // A rim has one side: whichever way its first edge reads, the amount starts toward the sheet.
        let rim = [-20.0, -10.0, 0.0, 10.0, 20.0].map(|x| point(&app, x, -20.0));
        select(&mut app, &rim);
        start(&mut app, Mode::SlideEdge);
        let mut state = app.forms_prototype.tool_panel.take().expect("the tool starts");
        let inputs = state.slide.as_ref().unwrap();
        assert!(inputs.ways.iter().all(|ways| ways.len() == 5 && ways.iter().all(|(_, ends)| ends.iter().flatten().count() == 1)));
        state.controls = true;
        let given = params(&app, &state).unwrap();
        compute_sync(&mut app, &mut state, given);
        assert_eq!(state.error, None);
        assert_eq!(rim.map(|id| place(&app, id)), [-20.0, -10.0, 0.0, 10.0, 20.0].map(|x| [x, -17.5, 0.0]));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        // A refined Form has no base cage to slide on.
        app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        select(&mut app, &row);
        assert_eq!(unavailable(&app, Mode::SlideEdge), Some("forms.prototype.base_tool_required"));
    }

    #[test]
    fn a_drag_along_an_edge_gives_the_share_of_it_and_the_side() {
        let at = egui::pos2;
        // A way of 200 px to the right and one of 100 px up (screen y runs down).
        let (from, ends) = (at(100.0, 300.0), [Some(at(300.0, 300.0)), Some(at(100.0, 200.0))]);
        assert_eq!(share(from, ends, at(150.0, 310.0)), Some(0.25));
        assert_eq!(share(from, ends, at(100.0, 250.0)), Some(-0.5));
        // Along both: the side the pointer has gone the larger share of.
        assert_eq!(share(from, ends, at(160.0, 250.0)), Some(-0.5));
        assert_eq!(share(from, ends, at(260.0, 250.0)), Some(0.8));
        // Past the end, and on neither side: the shares the command takes.
        assert_eq!(share(from, ends, at(900.0, 300.0)), Some(0.99));
        assert_eq!(share(from, ends, at(100.0, 0.0)), Some(-0.99));
        assert_eq!(share(from, ends, at(50.0, 400.0)), Some(0.001));
        // One side only.
        assert_eq!(share(from, [None, ends[1]], at(250.0, 275.0)), Some(-0.25));
        assert_eq!(share(from, [ends[0], None], at(100.0, 200.0)), Some(0.001));
        // An edge seen end on has no length on the screen.
        assert_eq!(share(from, [Some(at(100.5, 300.0)), None], at(150.0, 300.0)), None);
        assert_eq!(share(from, [None, None], at(150.0, 300.0)), None);
    }
}
