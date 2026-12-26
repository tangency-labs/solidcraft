//! Edit by Curve: the handle count for the shared modal preview, and the curve with its handles
//! in the view, where the handles are dragged.
use super::*;
use solidcraft_engine::doc::expr::Kind;
use solidcraft_feature_forms::chain_curve::{MAX_CURVE_HANDLES, chain_image, chain_of, default_handles};

/// A handle is taken when the pointer is within this many points of it.
const REACH: f32 = 10.0;

/// A handle on its way with the pointer.
struct Drag {
    handle: usize,
    /// Where the handle was when the drag began, where the pointer took it and how far beside
    /// it that was on screen, and in which view.
    from: Vec3,
    pressed: Pos2,
    grab: egui::Vec2,
    proj: Proj,
}
pub(super) struct Inputs {
    /// How many points the chain of the selected edges has, and whether it is a ring.
    points: usize,
    closed: bool,
    /// How many handles, as typed.
    count: String,
    /// The points go onto the curve; else each keeps its offset from it.
    on_curve: bool,
    /// The handles as dragged, and whether they carry control points; none while the curve is
    /// the one fitted to the chain.
    positions: Option<Vec<Vec3>>,
    controls: bool,
    drag: Option<Drag>,
}
impl Inputs {
    /// The inputs for the selected edges; none when they are not one chain.
    pub(super) fn new(form: &solidcraft_engine::forms_prototype::Form, edges: &[[usize; 2]]) -> Option<Self> {
        let chain = chain_of(&form.logical.faces, edges).ok()?;
        // A chain that the Form's symmetry does not take onto itself is refused by the preview,
        // in words: the panel opens on it with the usual number of handles.
        let own = (0..chain.points.len()).collect();
        let image = chain_image(&chain, form.symmetry.as_ref()).unwrap_or(own);
        Some(Self {
            points: chain.points.len(),
            closed: chain.closed,
            count: default_handles(chain.points.len(), chain.closed, &image).to_string(),
            on_curve: false,
            positions: None,
            controls: false,
            drag: None,
        })
    }
    /// The fewest and the most handles the chain takes.
    fn range(&self) -> [usize; 2] {
        [if self.closed { 3 } else { 2 }, self.points.min(MAX_CURVE_HANDLES)]
    }
    /// The handle count as typed, refused in words outside the chain's range.
    fn handles(&self, app: &SolveApp) -> Result<usize, String> {
        let [fewest, most] = self.range();
        controls::number(app, &self.count, Kind::Unitless)
            .filter(|count| count.fract() == 0.0 && (fewest as f64..=most as f64).contains(count))
            .map(|count| count as usize)
            .ok_or_else(|| tr!(app, "forms.edit_curve.handles_range", min = &fewest.to_string(), max = &most.to_string()))
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.curve.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let count = inputs.handles(app)?;
    let mut given = json!({"edges":state.edges,"points":if state.controls{"control"}else{"surface"}});
    match inputs.positions.as_ref().filter(|positions| positions.len() == count && inputs.controls == state.controls) {
        Some(positions) => given["positions"] = json!(positions.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>()),
        None => given["handles"] = json!(count),
    }
    if inputs.on_curve {
        given["on_curve"] = json!(true);
    }
    Ok(json!({"edit_curve":given}))
}
/// The places a reply lists under `key`.
fn places(report: &serde_json::Value, key: &str) -> Vec<Vec3> {
    serde_json::from_value::<Vec<[f64; 3]>>(report[key].clone()).unwrap_or_default().into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect()
}
/// A handle is on its way with the pointer: its preview follows without the typing pause.
pub(super) fn dragging(state: &State) -> bool {
    state.curve.as_ref().is_some_and(|inputs| inputs.drag.is_some())
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut inputs) = state.curve.take() else {
        return;
    };
    let count = inputs.points.to_string();
    let chain = if inputs.closed {
        tr!(app, "forms.edit_curve.closed_chain", count = &count)
    } else {
        tr!(app, "forms.edit_curve.open_chain", count = &count)
    };
    ui.add(egui::Label::new(chain).wrap());
    crate::ui_kit::expr_row_as(ui, tr!(app, "forms.edit_curve.handles"), "forms_edit_curve_handles", &mut inputs.count);
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.smooth.controls"), &mut state.controls);
    crate::scenario::publish_handle("forms_tool_controls", r.rect.center());
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.edit_curve.on_curve"), &mut inputs.on_curve);
    crate::scenario::publish_handle("forms_edit_curve_on_curve", r.rect.center());
    // Dragged handles belong to their count and their kind of point: another count or kind
    // starts again from the fitted curve.
    if inputs.positions.as_ref().is_some_and(|positions| inputs.handles(app) != Ok(positions.len()) || inputs.controls != state.controls) {
        (inputs.positions, inputs.drag) = (None, None);
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.edit_curve.reset"), crate::ui_kit::Button::Enabled(inputs.positions.is_some()));
    crate::scenario::publish_handle("forms_edit_curve_reset", r.rect.center());
    if r.clicked() {
        (inputs.positions, inputs.drag) = (None, None);
    }
    ui.add(egui::Label::new(tr!(app, "forms.edit_curve.help")).wrap());
    // Of the newest preview, which stays in sight while the next one is made: the line does not
    // come and go while a handle is dragged.
    let held = state.report.as_ref().and_then(|report| report["held"].as_array()).map_or(0, Vec::len);
    if held > 0 {
        let line = tr!(app, "forms.edit_curve.held", count = &held.to_string());
        ui.add(egui::Label::new(egui::RichText::new(line).color(Tokens::get().warning)).wrap());
    }
    state.curve = Some(inputs);
}
/// The handles as dragged.
fn dragged(state: &State) -> Option<Vec<Vec3>> {
    state.curve.as_ref().and_then(|inputs| inputs.positions.clone())
}
/// The handles to show: as dragged, else those of the newest preview, which stay in sight while
/// the next one is made.
fn handles(state: &State) -> Vec<Vec3> {
    dragged(state).or_else(|| state.report.as_ref().map(|report| places(report, "handles"))).unwrap_or_default()
}
/// The handles the pointer can take: as dragged, else those of the preview on screen. The
/// handles of a curve whose inputs are no longer the panel's wait for the next one.
fn takeable(state: &State) -> Vec<Vec3> {
    dragged(state).or_else(|| shown_report(state).map(|report| places(report, "handles"))).unwrap_or_default()
}
/// The handle within reach of the pointer, the nearest of them.
fn handle_at(state: &State, proj: &Proj, pos: Pos2) -> Option<usize> {
    takeable(state)
        .into_iter()
        .enumerate()
        .filter_map(|(handle, place)| Some((handle, solidcraft_kernel::form_maths::pixel_distance(proj.to_screen(place)?.into(), pos.into()))))
        .filter(|&(_, distance)| distance <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(handle, _)| handle)
}
/// The pointer is on a handle of the curve: a press there drags the handle, not the view.
pub(super) fn owns_pointer(state: &State, proj: &Proj, pos: Pos2) -> bool {
    state.curve.is_some() && handle_at(state, proj, pos).is_some()
}
/// Take the handle under the pointer. Handles of a curve that is still being fitted wait for it.
fn press(state: &mut State, proj: &Proj, pos: Pos2) {
    let Some(handle) = handle_at(state, proj, pos) else { return };
    let places = takeable(state);
    let controls = state.controls;
    let (Some(inputs), Some(&from)) = (state.curve.as_mut(), places.get(handle)) else { return };
    let Some(at) = proj.to_screen(from) else { return };
    (inputs.positions, inputs.controls) = (Some(places), controls);
    inputs.drag = Some(Drag { handle, from, pressed: pos, grab: pos - at, proj: *proj });
}
/// The control point of the Form that each handle of the newest preview sits at.
fn stations(state: &State) -> Vec<usize> {
    let list =
        |key: &str| state.report.as_ref().and_then(|report| serde_json::from_value::<Vec<usize>>(report[key].clone()).ok()).unwrap_or_default();
    let chain = list("vertices");
    list("stations").into_iter().filter_map(|station| chain.get(station).copied()).collect()
}
/// Move the taken handle with the pointer, in the plane through it that faces the view: the
/// handle stays as far beside the pointer on screen as it was taken. With the pointer where it
/// took the handle, the handle is where it was, to the bit: a press that goes nowhere is no edit,
/// which the way through the screen and back would make it. With symmetry on, a handle at a
/// point on the plane stays on the plane, and the handles at the partners of the taken handle's
/// point go with it as its images.
fn drag(app: &SolveApp, state: &mut State, pos: Pos2) {
    let at = stations(state);
    let Some(inputs) = state.curve.as_mut() else { return };
    let (Some(drag), Some(positions)) = (&inputs.drag, inputs.positions.as_mut()) else { return };
    let hit =
        if pos == drag.pressed { Some(drag.from) } else { crate::gizmo::on_plane(&drag.proj, pos - drag.grab, drag.from, drag.proj.cam.back()) };
    if let (Some(to), Some(place)) = (hit, positions.get_mut(drag.handle)) {
        *place = to;
    }
    let form = app.session.forms_prototype.as_ref().filter(|_| at.len() == positions.len());
    if let Some(symmetric) = form.and_then(|form| form.symmetric_places(&at, positions.as_slice(), Some(drag.handle)).ok()) {
        *positions = symmetric;
    }
}
/// One frame of the pointer, which is at `hover` at its end: a press on a handle takes it (the
/// button went down in the frame, `pressed`), the taken handle goes with the pointer, and a
/// release lets it go (the button is not `down` at the frame's end). The frame of the release
/// still tells where the pointer went last, which can be farther than the frame before saw it:
/// the handle goes there before it is let go.
fn track(app: &SolveApp, proj: &Proj, state: &mut State, hover: Option<Pos2>, pressed: bool, down: bool) {
    if let Some(pos) = hover {
        if pressed {
            press(state, proj, pos);
        }
        drag(app, state, pos);
    }
    if !down && let Some(inputs) = state.curve.as_mut() {
        inputs.drag = None;
    }
}
/// Draw the curve and its handles, and drag a handle with the pointer.
pub(super) fn pointer(app: &SolveApp, ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput, state: &mut State) {
    if state.curve.is_none() {
        return;
    }
    let over = input.hover.filter(|_| input.inside && input.mode.is_none());
    track(app, proj, state, input.hover, input.primary_pressed && over.is_some(), input.primary_down);
    let tokens = Tokens::get();
    let curve = state.report.as_ref().map(|report| places(report, "curve")).unwrap_or_default();
    for pair in curve.windows(2) {
        if let (Some(a), Some(b)) = (proj.to_screen(pair[0]), proj.to_screen(pair[1])) {
            ui.painter().line_segment([a, b], Stroke::new(2.0, tokens.accent));
        }
    }
    let taken = state.curve.as_ref().and_then(|inputs| inputs.drag.as_ref()).map(|drag| drag.handle);
    let hot = taken.or_else(|| over.and_then(|pos| handle_at(state, proj, pos)));
    for (handle, place) in handles(state).into_iter().enumerate() {
        let Some(at) = proj.to_screen(place) else { continue };
        // A ring, so that a handle reads apart from the cage's points, which are dots.
        let radius = if hot == Some(handle) { 7.5 } else { 6.0 };
        ui.painter().circle_filled(at, radius, tokens.viewport_top);
        ui.painter().circle_stroke(at, radius, Stroke::new(2.5, if hot == Some(handle) { tokens.sel_vertex } else { tokens.accent }));
        crate::scenario::publish_handle(&format!("forms_edit_curve_handle_{handle}"), at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of 4 by 4 faces of 10 mm about the origin with the edges of its row at
    /// y = 0 selected, and the five points of that row from x = -20 to x = 20.
    fn sheet() -> (SolveApp, [usize; 5]) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
        let row = [-20.0, -10.0, 0.0, 10.0, 20.0].map(|x| point(&app, x, 0.0));
        for pair in row.windows(2) {
            app.forms_prototype.elements.insert(Element::Edge([pair[0].min(pair[1]), pair[0].max(pair[1])]));
        }
        (app, row)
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
    fn place(app: &SolveApp, id: usize) -> Vec3 {
        app.session.forms_prototype.as_ref().unwrap().control_positions()[id]
    }
    /// The open tool with its newest request previewed.
    fn previewed(app: &mut SolveApp, state: &mut State) {
        let given = params(app, state).unwrap();
        compute_sync(app, state, given.clone());
        update_request(state, Ok(given), 0.0);
        assert_eq!(state.error, None);
    }
    /// The view from the front, the sheet edge on: the plane that faces the view through a
    /// point of the row y = 0 is that plane, so the pointer moves a handle along X and Z.
    fn front(app: &mut SolveApp) -> Proj {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        (app.cam.yaw, app.cam.pitch, app.cam.roll) = (0.0, 0.0, 0.0);
        crate::viewport::projection(app, rect)
    }

    #[test]
    fn the_tool_needs_the_edges_of_one_chain() {
        let (mut app, row) = sheet();
        assert!(unavailable(&app, Mode::EditCurve).is_none());
        // A branch off the row, and no edges at all.
        let above = point(&app, 0.0, 10.0);
        app.forms_prototype.elements.insert(Element::Edge([row[2].min(above), row[2].max(above)]));
        assert_eq!(unavailable(&app, Mode::EditCurve), Some("forms.edit_curve.select_chain"));
        start(&mut app, Mode::EditCurve);
        assert!(!active(&app));
        app.forms_prototype.elements.clear();
        assert_eq!(unavailable(&app, Mode::EditCurve), Some("forms.edit_curve.select_chain"));
        app.forms_prototype.elements.insert(Element::Vertex(row[0]));
        assert_eq!(unavailable(&app, Mode::EditCurve), Some("forms.edit_curve.select_chain"));
    }

    #[test]
    fn the_panel_requests_the_fitted_curve_refuses_bad_counts_and_applies_one_edit() {
        let (mut app, row) = sheet();
        start(&mut app, Mode::EditCurve);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let edges = state.edges.clone();
        assert_eq!(edges.len(), 4);
        // Five points: five handles to start with, and the section's surface points.
        assert_eq!(params(&app, &state).unwrap(), json!({"edit_curve":{"edges":edges,"handles":5,"points":"surface"}}));
        state.controls = true;
        assert_eq!(params(&app, &state).unwrap(), json!({"edit_curve":{"edges":edges,"handles":5,"points":"control"}}));
        // The points keep their offsets from the curve unless the panel puts them onto it.
        state.curve.as_mut().unwrap().on_curve = true;
        assert_eq!(params(&app, &state).unwrap(), json!({"edit_curve":{"edges":edges,"handles":5,"points":"control","on_curve":true}}));
        state.curve.as_mut().unwrap().on_curve = false;
        for count in ["1", "6", "2.5", "many", ""] {
            state.curve.as_mut().unwrap().count = count.into();
            assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.edit_curve.handles_range", min = "2", max = "5"));
        }
        state.curve.as_mut().unwrap().count = "4".into();
        previewed(&mut app, &mut state);
        // The fitted handles of the straight row: at its first, second, fourth and fifth point.
        let report = shown_report(&state).unwrap();
        assert_eq!(report["stations"], json!([0, 1, 3, 4]));
        assert_eq!(report["curve"].as_array().unwrap().len(), 37);
        let fitted = handles(&state);
        let expected = if row[0] < row[4] { [row[0], row[1], row[3], row[4]] } else { [row[4], row[3], row[1], row[0]] };
        for (handle, id) in fitted.iter().zip(expected) {
            assert!(handle.dist(place(&app, id)) < 1e-9, "{handle:?}");
        }
        // The handle at x = -10 lifted by 3.2 mm lifts the middle point by 11/16 of it, 2.2 mm
        // (the weights of the four handles there are -3/16, 11/16, 11/16 and -3/16).
        let lifted = fitted.iter().position(|handle| (handle.x + 10.0).abs() < 1e-9).unwrap();
        let mut positions = fitted.clone();
        positions[lifted].z = 3.2;
        let inputs = state.curve.as_mut().unwrap();
        (inputs.positions, inputs.controls) = (Some(positions.clone()), true);
        let request = params(&app, &state).unwrap();
        assert_eq!(request["edit_curve"]["positions"], json!(positions.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>()));
        assert_eq!((request["edit_curve"]["positions"][lifted][2].clone(), request["edit_curve"].get("handles")), (json!(3.2), None));
        previewed(&mut app, &mut state);
        assert!(can_apply(&state));
        assert!(place(&app, row[1]).dist(Vec3::new(-10.0, 0.0, 3.2)) < 1e-9 && place(&app, row[2]).dist(Vec3::new(0.0, 0.0, 2.2)) < 1e-9);
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        assert!(place(&app, row[2]).dist(Vec3::new(0.0, 0.0, 2.2)) < 1e-9);
    }

    #[test]
    fn a_handle_follows_the_pointer_in_the_view_plane_and_the_preview_follows_it() {
        let (mut app, row) = sheet();
        let proj = front(&mut app);
        start(&mut app, Mode::EditCurve);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.controls = true;
        state.curve.as_mut().unwrap().count = "4".into();
        // No handle is taken before the curve is fitted.
        let at = proj.to_screen(Vec3::new(-10.0, 0.0, 0.0)).unwrap();
        assert!(!owns_pointer(&state, &proj, at));
        press(&mut state, &proj, at);
        assert!(!dragging(&state));
        previewed(&mut app, &mut state);
        // Another count in the panel: the four handles stay in sight, but they are the old
        // curve's, and none is taken until the panel's curve is the one on screen again.
        state.curve.as_mut().unwrap().count = "3".into();
        let other = params(&app, &state);
        update_request(&mut state, other, 0.0);
        assert_eq!(handles(&state).len(), 4);
        assert!(!owns_pointer(&state, &proj, at));
        press(&mut state, &proj, at);
        assert!(!dragging(&state) && params(&app, &state).unwrap()["edit_curve"].get("positions").is_none());
        state.curve.as_mut().unwrap().count = "4".into();
        let again = params(&app, &state);
        update_request(&mut state, again, 0.0);
        assert!(owns_pointer(&state, &proj, at));
        // A press beside every handle takes none; one within reach of the handle at x = -10
        // takes that one.
        assert!(!owns_pointer(&state, &proj, at + egui::vec2(0.0, 40.0)));
        press(&mut state, &proj, at + egui::vec2(0.0, 40.0));
        assert!(!dragging(&state) && params(&app, &state).unwrap()["edit_curve"].get("positions").is_none());
        assert!(owns_pointer(&state, &proj, at + egui::vec2(3.0, -4.0)));
        press(&mut state, &proj, at + egui::vec2(3.0, -4.0));
        assert!(dragging(&state));
        // The pointer took the handle 5 points beside its middle and goes to 5 points beside
        // where (-8, 0, 3.2) shows: the handle goes the pointer's way, to (-8, 0, 3.2) itself.
        let to = proj.to_screen(Vec3::new(-8.0, 0.0, 3.2)).unwrap();
        drag(&app, &mut state, to + egui::vec2(3.0, -4.0));
        let lifted = handles(&state).into_iter().find(|handle| handle.z > 1.0).unwrap();
        assert!(lifted.dist(Vec3::new(-8.0, 0.0, 3.2)) < 1e-3, "{lifted:?}");
        previewed(&mut app, &mut state);
        // The handle's own point is on the handle; the middle point goes 11/16 of the handle's
        // way (2, 0, 3.2): to (1.375, 0, 2.2).
        assert!(place(&app, row[1]).dist(lifted) < 1e-9);
        assert!(place(&app, row[2]).dist(Vec3::new(1.375, 0.0, 2.2)) < 1e-3, "{:?}", place(&app, row[2]));
        // Reset: back to the fitted curve and the flat row.
        let inputs = state.curve.as_mut().unwrap();
        (inputs.positions, inputs.drag) = (None, None);
        previewed(&mut app, &mut state);
        assert!(place(&app, row[1]).dist(Vec3::new(-10.0, 0.0, 0.0)) < 1e-9 && place(&app, row[2]).dist(Vec3::new(0.0, 0.0, 0.0)) < 1e-9);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
    }

    /// Frame by frame: where the pointer is at the frame's end, whether the button went down in
    /// the frame, and whether it is down at its end.
    ///
    /// A press that goes nowhere is no edit: let go in its own frame, or held over the next, it
    /// leaves the handles the fitted ones, to the bit. The pointer goes on between the last frame
    /// that sees the button down and the frame of the release, which has the button up and tells
    /// where the pointer went: the handle is let go there, not where the frame before saw it,
    /// and Apply keeps that place.
    #[test]
    fn a_released_handle_stays_where_the_pointer_let_it_go() {
        let (mut app, row) = sheet();
        let proj = front(&mut app);
        start(&mut app, Mode::EditCurve);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.controls = true;
        state.curve.as_mut().unwrap().count = "4".into();
        previewed(&mut app, &mut state);
        let shows = |x: f64, z: f64| proj.to_screen(Vec3::new(x, 0.0, z));
        let fitted = handles(&state);
        track(&app, &proj, &mut state, shows(-10.0, 0.0), true, false);
        assert!(!dragging(&state));
        assert_eq!(handles(&state), fitted);
        // The handle at x = -10 is taken, held, and seen at (-9, 0, 1) with the button down.
        track(&app, &proj, &mut state, shows(-10.0, 0.0), true, true);
        track(&app, &proj, &mut state, shows(-10.0, 0.0), false, true);
        assert!(dragging(&state));
        assert_eq!(handles(&state), fitted);
        track(&app, &proj, &mut state, shows(-9.0, 1.0), false, true);
        let seen = handles(&state).into_iter().find(|handle| handle.z > 0.5).unwrap();
        assert!(seen.dist(Vec3::new(-9.0, 0.0, 1.0)) < 1e-3, "{seen:?}");
        // The button comes up at (-8, 0, 3.2).
        track(&app, &proj, &mut state, shows(-8.0, 3.2), false, false);
        assert!(!dragging(&state));
        let left = handles(&state).into_iter().find(|handle| handle.z > 0.5).unwrap();
        assert!(left.dist(Vec3::new(-8.0, 0.0, 3.2)) < 1e-3, "{left:?}");
        // The pointer going on with the button up takes no handle along.
        track(&app, &proj, &mut state, shows(-5.0, 6.0), false, false);
        assert_eq!(handles(&state).into_iter().find(|handle| handle.z > 0.5), Some(left));
        previewed(&mut app, &mut state);
        assert!(place(&app, row[1]).dist(left) < 1e-9, "{:?}", place(&app, row[1]));
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert!(place(&app, row[1]).dist(left) < 1e-9, "{:?}", place(&app, row[1]));
    }

    /// With symmetry about the plane x = 0 the row is its own mirror image, and so are its
    /// handles.
    #[test]
    fn a_handle_of_a_mirrored_chain_takes_its_mirror_image_along_and_stays_on_the_plane() {
        let (mut app, row) = sheet();
        app.run("form.prototype.symmetry", json!({"axis":0})).unwrap();
        let proj = front(&mut app);
        start(&mut app, Mode::EditCurve);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.controls = true;
        state.curve.as_mut().unwrap().count = "4".into();
        previewed(&mut app, &mut state);
        // The handle at x = -10 goes with the pointer to (-8, 0, 3.2), and the handle at x = 10
        // to the mirror image of that place.
        press(&mut state, &proj, proj.to_screen(Vec3::new(-10.0, 0.0, 0.0)).unwrap());
        assert!(dragging(&state));
        drag(&app, &mut state, proj.to_screen(Vec3::new(-8.0, 0.0, 3.2)).unwrap());
        let moved = handles(&state);
        let mut lifted: Vec<Vec3> = moved.iter().copied().filter(|handle| handle.z > 1.0).collect();
        lifted.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(lifted.len() == 2 && lifted[0].dist(Vec3::new(-8.0, 0.0, 3.2)) < 1e-3, "{moved:?}");
        assert!(lifted[1].dist(Vec3::new(-lifted[0].x, lifted[0].y, lifted[0].z)) < 1e-9, "{moved:?}");
        previewed(&mut app, &mut state);
        // Each handle's own point is on it. The point on the plane goes 11/16 of both handles'
        // ways, (2, 0, 3.2) and (-2, 0, 3.2): 4.4 mm up.
        assert!(place(&app, row[1]).dist(lifted[0]) < 1e-9 && place(&app, row[3]).dist(lifted[1]) < 1e-9);
        assert!(place(&app, row[2]).dist(Vec3::new(0.0, 0.0, 4.4)) < 1e-3, "{:?}", place(&app, row[2]));
        // Five handles: the middle one is at the point on the plane. Taken to (3, 0, 2) it goes
        // up by 2 mm and stays on the plane.
        let inputs = state.curve.as_mut().unwrap();
        (inputs.positions, inputs.drag, inputs.count) = (None, None, "5".into());
        previewed(&mut app, &mut state);
        press(&mut state, &proj, proj.to_screen(Vec3::new(0.0, 0.0, 0.0)).unwrap());
        assert!(dragging(&state));
        drag(&app, &mut state, proj.to_screen(Vec3::new(3.0, 0.0, 2.0)).unwrap());
        let moved = handles(&state);
        assert!(moved[2].dist(Vec3::new(0.0, 0.0, 2.0)) < 1e-3 && moved[2].x.abs() < 1e-9, "{moved:?}");
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }

    #[test]
    fn a_longer_chain_starts_with_five_handles_and_a_ring_with_six() {
        let select = |app: &mut SolveApp, places: &[[f64; 2]]| {
            for pair in places.windows(2) {
                let (a, b) = (point(app, pair[0][0], pair[0][1]), point(app, pair[1][0], pair[1][1]));
                app.forms_prototype.elements.insert(Element::Edge([a.min(b), a.max(b)]));
            }
        };
        // The row and two more edges up the side at x = 20: seven points.
        let (mut app, _) = sheet();
        select(&mut app, &[[20.0, 0.0], [20.0, 10.0], [20.0, 20.0]]);
        start(&mut app, Mode::EditCurve);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(state.edges.len(), 6);
        assert_eq!(params(&app, &state).unwrap()["edit_curve"]["handles"], 5);
        state.curve.as_mut().unwrap().count = "8".into();
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.edit_curve.handles_range", min = "2", max = "7"));
        // The ring of eight points around the middle of the sheet: six handles, and no fewer
        // than three.
        let (mut app, _) = sheet();
        app.forms_prototype.elements.clear();
        let ring = [[-10.0, -10.0], [0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [-10.0, 10.0], [-10.0, 0.0], [-10.0, -10.0]];
        select(&mut app, &ring);
        start(&mut app, Mode::EditCurve);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(state.edges.len(), 8);
        assert_eq!(params(&app, &state).unwrap()["edit_curve"]["handles"], 6);
        for count in ["2", "9"] {
            state.curve.as_mut().unwrap().count = count.into();
            assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.edit_curve.handles_range", min = "3", max = "8"));
        }
    }

    #[test]
    fn dragged_handles_start_again_with_another_count_or_kind_of_point() {
        let (mut app, _) = sheet();
        start(&mut app, Mode::EditCurve);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.controls = true;
        previewed(&mut app, &mut state);
        let mut positions = handles(&state);
        positions[2].z = 4.0;
        let inputs = state.curve.as_mut().unwrap();
        (inputs.positions, inputs.controls) = (Some(positions), true);
        assert!(params(&app, &state).unwrap()["edit_curve"].get("positions").is_some());
        // Another count, or surface points where the handles carried control points: the
        // request asks for the fitted curve again.
        state.curve.as_mut().unwrap().count = "3".into();
        assert_eq!(params(&app, &state).unwrap()["edit_curve"]["handles"], 3);
        state.curve.as_mut().unwrap().count = "5".into();
        state.controls = false;
        let request = params(&app, &state).unwrap();
        assert_eq!((request["edit_curve"]["handles"].clone(), request["edit_curve"].get("positions")), (json!(5), None));
    }
}
