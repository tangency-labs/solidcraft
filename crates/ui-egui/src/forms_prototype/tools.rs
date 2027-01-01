//! Local topology tool lifecycle: preview, click to commit, Escape to cancel.
use super::*;

mod curve;
mod loop_position;
mod loop_preview;
pub(crate) use curve::{can_undo_insert_point, undo_insert_point};
use loop_preview::Seed;

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    None,
    Edge,
    Points,
}
pub(super) struct State {
    curve: curve::State,
    loop_position: loop_position::State,
    loop_preview: loop_preview::State,
    mode: Mode,
    axis: usize,
    whole_loop: bool,
    counts: [usize; 2],
    chain: Vec<curve::Point>,
    preview: Option<(u64, usize, usize, bool, Vec<Vec<Vec3>>)>,
    /// Set when the ribbon starts a tool: its options (Whole edge loop, Position) are scrolled
    /// into view the next time the card draws them.
    reveal_options: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            curve: Default::default(),
            loop_position: Default::default(),
            loop_preview: Default::default(),
            mode: Mode::None,
            axis: 0,
            whole_loop: false,
            counts: [1, 1],
            chain: Vec::new(),
            preview: None,
            reveal_options: false,
        }
    }
}
pub(super) fn active(app: &SolveApp) -> bool {
    app.forms_prototype.tools.mode != Mode::None
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct EdgePick {
    axis: usize,
    whole_loop: bool,
}

/// Insert Point is on, and the Form's circular symmetry keeps it from inserting anything. With
/// mirror symmetry it inserts the mirrored chain too.
fn needs_symmetry_off(app: &SolveApp) -> bool {
    app.forms_prototype.tools.mode == Mode::Points
        && app.session.forms_prototype.as_ref().and_then(|form| form.symmetry.as_ref()).is_some_and(|symmetry| symmetry.circular.is_some())
}

/// Says that Insert Point needs circular symmetry off, and scrolls the card to the button that does it: the
/// message there pushes it below the fold.
fn refuse_symmetry(app: &mut SolveApp) {
    app.set_status(tr!(app, "forms.insert.symmetry_on").to_owned(), true);
    app.forms_prototype.tools.reveal_options = true;
}

/// The face click Insert Edge waits for. A loop at the cursor picks an edge instead.
pub(super) fn edge_pick(app: &SolveApp) -> Option<EdgePick> {
    let state = &app.forms_prototype.tools;
    (state.mode == Mode::Edge && !loop_position::at_cursor(app)).then_some(EdgePick { axis: state.axis, whole_loop: state.whole_loop })
}

pub(super) fn commit_face(app: &mut SolveApp, ctx: &egui::Context, face: usize, key: EdgePick) {
    if edge_pick(app) != Some(key) {
        return;
    }
    if key.whole_loop && loop_preview::commit(app, ctx, Seed::Face(face, key.axis)) {
        return;
    }
    if key.whole_loop && app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_none()) {
        let edge = app
            .session
            .forms_prototype
            .as_ref()
            .and_then(|form| form.logical.faces.get(face))
            .and_then(|f| Some([*f.get(key.axis)?, *f.get(key.axis + 1)?]));
        if let Some(edge) = edge {
            apply_edit(app, ctx, "form.prototype.insert_loop", json!({"edge":edge}));
        }
    } else if !key.whole_loop {
        apply_edit(app, ctx, "form.prototype.insert_edge", json!({"face":face,"axis":key.axis}));
    }
}
/// Insert Edge or Insert Points on or off, from the panel's switch or the FORM tab.
fn toggle(app: &mut SolveApp, mode: Mode) {
    app.forms_prototype.tools.mode = if app.forms_prototype.tools.mode == mode { Mode::None } else { mode };
    app.forms_prototype.tools.chain.clear();
    app.forms_prototype.tools.curve = Default::default();
    loop_preview::cancel(app);
    clear_selection(app);
}
/// The FORM tab's Insert Form Edge (`points` false) or Insert Form Points button.
pub(super) fn toggle_insert(app: &mut SolveApp, points: bool) {
    toggle(app, if points { Mode::Points } else { Mode::Edge });
    app.forms_prototype.tools.reveal_options = active(app);
}
pub(super) fn show_switches(app: &mut SolveApp, ui: &mut egui::Ui, compact: bool) {
    ui.horizontal_wrapped(|ui| {
        for (mode, key, handle) in
            [(Mode::Edge, "forms.prototype.insert_edge", "forms_insert_edge"), (Mode::Points, "forms.prototype.insert_points", "forms_insert_points")]
        {
            let r = crate::ui_kit::button(
                ui,
                app.tr_by_id(key),
                if app.forms_prototype.tools.mode == mode { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small },
            );
            crate::scenario::publish_handle(handle, r.rect.center());
            if r.clicked() {
                toggle(app, mode);
                // In a low window the button that turns symmetry off is below the card's fold.
                app.forms_prototype.tools.reveal_options = needs_symmetry_off(app);
            }
        }
        if compact && active(app) {
            let response = crate::ui_kit::button(ui, tr!(app, "forms.prototype.cancel"), crate::ui_kit::Button::Small);
            crate::scenario::publish_handle("forms_cancel_insertion", response.rect.center());
            if response.clicked() {
                cancel(app);
            }
        }
    });
}

pub(super) fn show_options(app: &mut SolveApp, ui: &mut egui::Ui, compact: bool) {
    let start = ui.cursor().min;
    show_option_rows(app, ui, compact);
    let shown = egui::Rect::from_min_max(start, egui::pos2(ui.max_rect().right(), ui.cursor().min.y));
    if std::mem::take(&mut app.forms_prototype.tools.reveal_options) {
        // Started from the ribbon: the options may be below the card's fold.
        ui.scroll_to_rect(shown, None);
    }
}
fn show_option_rows(app: &mut SolveApp, ui: &mut egui::Ui, compact: bool) {
    loop_preview::poll(app);
    let at_cursor = loop_position::at_cursor(app);
    if app.forms_prototype.tools.mode == Mode::Edge
        && crate::ui_kit::button(ui, tr!(app, "forms.prototype.swap_direction"), crate::ui_kit::Button::Enabled(!at_cursor)).clicked()
    {
        app.forms_prototype.tools.axis = 1 - app.forms_prototype.tools.axis;
    }
    if app.forms_prototype.tools.mode == Mode::Edge {
        let unavailable = loop_preview::unavailable(app);
        let label = tr!(app, "forms.prototype.whole_loop").to_owned();
        let can_change = unavailable.is_none() || app.forms_prototype.tools.whole_loop;
        let r = ui.add_enabled_ui(can_change, |ui| crate::ui_kit::checkbox(ui, &label, &mut app.forms_prototype.tools.whole_loop)).inner;
        crate::scenario::publish_handle("forms_insert_whole_loop", r.rect.center());
        if r.changed() {
            loop_preview::cancel(app);
        }
        if let Some(reason) = unavailable {
            ui.add(egui::Label::new(app.tr_by_id(reason)).wrap());
        }
        if app.forms_prototype.tools.whole_loop {
            loop_position::show(app, ui);
        }
        loop_preview::show_status(app, ui);
    }
    if !compact || !active(app) {
        show_refinement(app, ui);
    }
    if needs_symmetry_off(app) {
        // Said before the first pick. More, with the symmetry row, is hidden while a tool is on.
        ui.add(egui::Label::new(tr!(app, "forms.insert.symmetry_on")).wrap());
        let r = crate::ui_kit::button(ui, tr!(app, "forms.insert.symmetry_off"), crate::ui_kit::Button::Normal);
        crate::scenario::publish_handle("forms_symmetry_off", r.rect.center());
        if r.clicked() {
            run(app, "form.prototype.symmetry", json!({"axis":null}));
        }
        return;
    }
    if app.forms_prototype.tools.mode == Mode::Points {
        let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.commit_chain"), crate::ui_kit::Button::Normal);
        crate::scenario::publish_handle("forms_commit_chain", r.rect.center());
        if r.clicked() {
            commit_chain(app, ui.ctx());
        }
    }
    if active(app) {
        let help = match (compact, app.forms_prototype.tools.mode) {
            _ if loop_position::at_cursor(app) => "forms.insert.cursor_help",
            (true, Mode::Edge) => "forms.prototype.insert_edge_help",
            (true, Mode::Points) => "forms.prototype.insert_points_help",
            _ => "forms.prototype.insert_help",
        };
        ui.add(egui::Label::new(app.tr_by_id(help)).wrap());
        if app.forms_prototype.tools.mode == Mode::Points
            && app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_none() && form.matching.is_none())
        {
            ui.add(egui::Label::new(tr!(app, "forms.insert.corner_help")).wrap());
        }
    }
}
fn show_refinement(app: &mut SolveApp, ui: &mut egui::Ui) {
    let labels: [String; 2] = [msg!("forms.prototype.u"), msg!("forms.prototype.v")].map(|s| app.tr(s).to_owned());
    let options = ["1", "2", "4", "8", "16"];
    ui.columns(2, |columns| {
        for (i, ui) in columns.iter_mut().enumerate() {
            crate::ui_kit::choice_row(
                ui,
                &labels[i],
                if i == 0 { "form_refine_u" } else { "form_refine_v" },
                &mut app.forms_prototype.tools.counts[i],
                &options,
            );
        }
    });
    let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.refine_selected"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_refine_selected", r.rect.center());
    if r.clicked() {
        let faces: Vec<_> = surface::selected_faces(app).into_iter().collect();
        let counts = app.forms_prototype.tools.counts.map(|n| 1_usize << n.min(4));
        apply_edit(app, ui.ctx(), "form.prototype.refine", json!({"faces":faces,"counts":counts}));
    }
}
fn clear_selection(app: &mut SolveApp) {
    app.forms_prototype.selected.clear();
    app.forms_prototype.elements.clear();
    app.forms_prototype.pivot = None;
}
fn commit_chain(app: &mut SolveApp, ctx: &egui::Context) {
    if needs_symmetry_off(app) {
        refuse_symmetry(app);
        return;
    }
    if curve::defer_commit(app) {
        return;
    }
    let points: Vec<_> = app.forms_prototype.tools.chain.iter().map(|(e, t, _)| json!({"edge":e,"fraction":t})).collect();
    if let Some(tolerance) = controls::tolerance(app) {
        apply_edit(app, ctx, "form.prototype.insert_points", json!({"points":points,"tolerance":tolerance}));
    }
}
fn apply_edit(app: &mut SolveApp, ctx: &egui::Context, id: &'static str, params: serde_json::Value) {
    if id == "form.prototype.insert_points" || app.session.forms_prototype.as_ref().is_some_and(|f| f.matching.is_some()) {
        finish::command(app, ctx, id, params);
    } else if run(app, id, params) {
        completed(app, id);
    }
}
pub(super) fn completed(app: &mut SolveApp, id: &str) {
    loop_preview::cancel(app);
    if id == "form.prototype.insert_points" {
        app.forms_prototype.tools.chain.clear();
        app.forms_prototype.tools.curve = Default::default();
    }
    app.forms_prototype.tools.preview = None;
}
fn cancel(app: &mut SolveApp) {
    loop_preview::cancel(app);
    face_press::cancel(app);
    let loop_preview = std::mem::take(&mut app.forms_prototype.tools.loop_preview);
    app.forms_prototype.tools = State { loop_preview, ..Default::default() };
}
fn paint_preview(app: &SolveApp, ui: &egui::Ui, proj: &Proj) {
    if let Some((_, _, _, _, curves)) = &app.forms_prototype.tools.preview {
        for pair in curves.iter().flat_map(|c| c.windows(2)) {
            if surface::visible(app, proj, (pair[0] + pair[1]) * 0.5)
                && let (Some(a), Some(b)) = (proj.to_screen(pair[0]), proj.to_screen(pair[1]))
            {
                ui.painter().line_segment([a, b], Stroke::new(2.5, Tokens::get().accent));
            }
        }
    }
}
/// The insert tool's own keys, from the global shortcuts: so none typed into a text field or the
/// command search, or answering a question card, reaches the tool.
pub(super) fn key(app: &mut SolveApp, ctx: &egui::Context, key: egui::Key) -> bool {
    match key {
        egui::Key::Escape => cancel(app),
        egui::Key::M if !loop_position::at_cursor(app) => app.forms_prototype.tools.axis = 1 - app.forms_prototype.tools.axis,
        egui::Key::Enter if app.forms_prototype.tools.mode == Mode::Points => commit_chain(app, ctx),
        _ => return false,
    }
    true
}
pub(super) fn pointer(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput) {
    curve::tick(app, ui.ctx());
    loop_position::tick(app, ui);
    let pos = input.hover.filter(|_| input.inside && input.mode.is_none());
    if app.forms_prototype.tools.mode == Mode::Points {
        let point = pos.and_then(|pos| curve::point(app, ui.ctx(), proj, pos, input.primary_pressed));
        let tokens = Tokens::get();
        let mut points = app.forms_prototype.tools.chain.clone();
        points.extend(point);
        curve::show_landing(app, &mut points);
        for &(_, _, p) in &points {
            if let Some(p) = proj.to_screen(p) {
                ui.painter().circle_filled(p, 5.0, tokens.accent);
            }
        }
        for pair in points.windows(2) {
            let line: Option<Vec<_>> = curve::between(app, pair[0], pair[1]).into_iter().map(|p| proj.to_screen(p)).collect();
            ui.painter().line(line.unwrap_or_default(), Stroke::new(2.0, tokens.accent));
        }
        // Every click, including an already cached one, is consumed by the FIFO.
        if pos.is_some() && ui.input(|i| i.pointer.secondary_clicked()) {
            if curve::empty(app) {
                app.forms_prototype.tools.mode = Mode::None;
            } else {
                commit_chain(app, ui.ctx());
            }
        }
        return;
    }
    let Some(pos) = pos else { return };
    let secondary = ui.input(|i| i.pointer.secondary_clicked());
    if secondary && (face_press::enabled(app) || loop_position::at_cursor(app)) {
        loop_preview::cancel(app);
        face_press::cancel(app);
        app.forms_prototype.tools.mode = Mode::None;
        return;
    }
    if loop_position::at_cursor(app) {
        loop_position::pointer(app, ui, proj, pos, input.primary_pressed);
        return;
    }
    let exact_press = input.primary_pressed && face_press::insert(app, ui, proj, input);
    let Some(Element::Face(face)) = surface::nearest_with(app, proj, pos, Pick::Face) else { return };
    let Some(form) = &app.session.forms_prototype else { return };
    let key = (form.revision, face, app.forms_prototype.tools.axis, app.forms_prototype.tools.whole_loop);
    if key.3 {
        loop_preview::hover(app, ui.ctx(), Seed::Face(face, key.2));
    } else if app.forms_prototype.tools.preview.as_ref().is_none_or(|p| (p.0, p.1, p.2, p.3) != key) {
        let preview = (|| {
            let mut candidate = form.clone();
            candidate.refine(&[face], if key.2 == 0 { [2, 1] } else { [1, 2] }).ok()?;
            let h = candidate.hierarchy.as_ref()?;
            let ends = h.seam_endpoints(face, key.2).ok()?;
            let (_, curve) = candidate.surface.boundaries.iter().find(|(edge, _)| edge.contains(&ends[0]) && edge.contains(&ends[1]))?;
            let mut curves = vec![curve.clone()];
            if let Some(map) = form.symmetry.as_ref().and_then(|symmetry| symmetry.map().ok()) {
                for steps in 1..map.order() {
                    let reflected: Vec<_> = curve.iter().map(|p| form.world_point(map.point(form.placement.local_point(*p), steps))).collect();
                    if curve.iter().zip(&reflected).any(|(a, b)| a.dist(*b) > 1e-9) {
                        curves.push(reflected);
                    }
                }
            }
            Some(curves)
        })()
        .unwrap_or_default();
        app.forms_prototype.tools.preview = Some((key.0, key.1, key.2, key.3, preview));
    }
    paint_preview(app, ui, proj);
    if input.primary_pressed
        && !exact_press
        && let Some(key) = edge_pick(app)
    {
        commit_face(app, ui.ctx(), face, key);
    }
    if secondary {
        loop_preview::cancel(app);
        app.forms_prototype.tools.mode = Mode::None;
    }
}

#[cfg(test)]
pub(super) fn queue_point_for_test(app: &mut SolveApp, projection: Proj, position: Pos2) {
    curve::queue_for_test(app, projection, position);
}
#[cfg(test)]
pub(super) fn commit_points_for_test(app: &mut SolveApp, ctx: &egui::Context) {
    commit_chain(app, ctx);
}
#[cfg(test)]
pub(super) fn tick_points_for_test(app: &mut SolveApp, ctx: &egui::Context) {
    curve::tick(app, ctx);
}

#[cfg(test)]
pub(super) fn point_count_for_test(app: &SolveApp) -> usize {
    app.forms_prototype.tools.chain.len()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) fn wait_for_worker(app: &mut SolveApp) {
    loop_preview::wait_for_worker(app);
}
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn in_flight(app: &SolveApp) -> bool {
    loop_preview::in_flight(app)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_loop_reports_its_trim_wall_restriction_without_editing_the_form() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
        app.run("form.prototype.refine", json!({"faces":[5],"counts":[2,2]})).unwrap();
        let old = app.session.forms_prototype.as_ref().unwrap().logical.faces[16].clone();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[16]})).unwrap();
        let hierarchy = app.session.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap();
        let edge = old
            .iter()
            .copied()
            .zip(old.iter().copied().cycle().skip(1))
            .take(old.len())
            .find_map(|(a, b)| hierarchy.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5).map(|t| t.edge))
            .unwrap();
        app.run("form.prototype.extrude_drag", json!({"edges":[edge],"displacement":[0,0,2]})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(form.hierarchy.as_ref().unwrap().has_trim_wall());
        let before = form.definition();
        app.forms_prototype.tools.mode = Mode::Edge;
        app.forms_prototype.tools.whole_loop = true;
        let key = edge_pick(&app).unwrap();
        commit_face(&mut app, &egui::Context::default(), 0, key);
        let (message, _, error) = app.status.as_ref().unwrap();
        assert!(*error);
        assert_eq!(message, tr!(app, "forms.insert.whole_loop_trim_wall"));
        assert!(app.forms_prototype.pending.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn base_loop_hover_reuses_the_prepared_insert_transaction() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"face","segments":[1,1,1],"size":10,"levels":0})).unwrap();
        app.forms_prototype.tools.mode = Mode::Edge;
        app.forms_prototype.tools.whole_loop = true;
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        let (geometry, expected) = loop_preview::install_for_test(&mut app, Seed::Face(0, 0));
        assert_eq!(geometry.unwrap().len(), 1);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);

        let ctx = egui::Context::default();
        assert!(loop_preview::commit(&mut app, &ctx, Seed::Face(0, 0)));
        finish::flush_for_test(&mut app).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), expected);
    }

    fn hierarchical_hover_fixture() -> (SolveApp, usize) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"size":10,"levels":0})).unwrap();
        app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let f = app.session.forms_prototype.as_ref().unwrap();
        let vertex = *f.hierarchy.as_ref().unwrap().controls.iter().find(|(_, level)| **level == 1).unwrap().0;
        let p = f.cage.points[vertex] + Vec3::new(0.02, -0.01, 0.03);
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[vertex],"positions":[[p.x,p.y,p.z]]})).unwrap();
        let face = app.session.forms_prototype.as_ref().unwrap().logical.faces.iter().position(|face| !face.is_empty()).unwrap();
        app.forms_prototype.controls.tolerance = "0.01 mm".into();
        app.forms_prototype.tools.mode = Mode::Edge;
        app.forms_prototype.tools.whole_loop = true;
        (app, face)
    }

    #[test]
    fn hierarchical_loop_hover_draws_the_qualified_candidate_and_click_reuses_its_one_checkpoint() {
        let (mut app, face) = hierarchical_hover_fixture();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let old_undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let recovery = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
        let (geometry, expected) = loop_preview::install_for_test(&mut app, Seed::Face(face, 0));
        assert!(!geometry.as_ref().unwrap().is_empty());
        loop_preview::hover(&mut app, &egui::Context::default(), Seed::Face(face, 0));
        assert_eq!(&app.forms_prototype.tools.preview.as_ref().unwrap().4, geometry.as_ref().unwrap());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), recovery);
        loop_preview::commit(&mut app, &egui::Context::default(), Seed::Face(face, 0));
        assert!(app.forms_prototype.pending.is_some(), "the existing command worker handoff owns acceptance");
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        finish::tick(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), expected);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap(), old_undo + 1);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn mixed_depth_hover_previews_a_seam_between_two_existing_t_controls() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[12,4,1],"segments":[3,1,1],"levels":0})).unwrap();
        app.session.execute("form.prototype.refine", &json!({"faces":[0,2],"counts":[2,2]})).unwrap();
        app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
        app.forms_prototype.controls.tolerance = "0.01 mm".into();
        app.forms_prototype.tools.mode = Mode::Edge;
        app.forms_prototype.tools.axis = 1;
        app.forms_prototype.tools.whole_loop = true;
        let form = app.session.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let old_undo = form.inspect()["undo"].as_u64().unwrap();
        // In this 12 x 4 strip the coarse middle root has both transverse
        // sides split at Y=0 by the two refined outer roots. The entire loop
        // has existing stations, and only the middle seam is newly inserted.
        let ends = [-2.0, 2.0].map(|x| *form.logical.faces[1].iter().find(|&&id| form.cage.points[id].dist(Vec3::new(x, 0.0, 0.0)) < 1e-12).unwrap());
        let endpoints = ends.map(|id| form.surface.vertices[id]);
        assert_eq!(form.logical.faces[1].len(), 6);
        let controls = &before.hierarchy.as_ref().unwrap().controls;
        assert!(ends.iter().all(|id| controls.contains_key(id)));

        let (geometry, expected) = loop_preview::install_for_test(&mut app, Seed::Face(1, 1));
        let curves = geometry.unwrap();
        let [curve] = curves.as_slice() else { panic!("only the new middle seam should be previewed") };
        let first = *curve.first().unwrap();
        let last = *curve.last().unwrap();
        assert!(
            first.dist(endpoints[0]) < 1e-10 && last.dist(endpoints[1]) < 1e-10
                || first.dist(endpoints[1]) < 1e-10 && last.dist(endpoints[0]) < 1e-10
        );
        assert_eq!(&expected.hierarchy.as_ref().unwrap().controls, controls, "no new station IDs are needed for the middle seam");
        let ctx = egui::Context::default();
        loop_preview::hover(&mut app, &ctx, Seed::Face(1, 1));
        assert_eq!(app.forms_prototype.tools.preview.as_ref().unwrap().4, curves);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        loop_preview::commit(&mut app, &ctx, Seed::Face(1, 1));
        finish::tick(&mut app);
        let after = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(after.definition(), expected);
        assert_eq!(after.inspect()["undo"].as_u64().unwrap(), old_undo + 1);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        app.session.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), expected);
    }

    #[test]
    fn hierarchical_loop_click_can_handoff_an_unpolled_worker_without_applying_preview_state() {
        let (mut app, face) = hierarchical_hover_fixture();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let (_, expected) = loop_preview::install_for_test(&mut app, Seed::Face(face, 0));
        assert!(app.forms_prototype.tools.preview.is_none());
        loop_preview::commit(&mut app, &egui::Context::default(), Seed::Face(face, 0));
        assert!(app.forms_prototype.pending.is_some());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        finish::tick(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), expected);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hierarchical_loop_hover_waits_for_preview_capacity_and_preserves_the_click() {
        let (mut app, face) = hierarchical_hover_fixture();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let hold = loop_preview::occupy_worker_for_test(&app).unwrap();
        let ctx = egui::Context::default();
        loop_preview::hover(&mut app, &ctx, Seed::Face(face, 0));
        assert!(!loop_preview::has_pending_for_test(&app));
        assert!(app.forms_prototype.tools.preview.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        drop(hold);
        loop_preview::hover(&mut app, &ctx, Seed::Face(face, 0));
        assert!(loop_preview::has_pending_for_test(&app));
        loop_preview::commit(&mut app, &ctx, Seed::Face(face, 0));
        finish::flush_for_test(&mut app).unwrap();
        assert_ne!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn hierarchical_loop_cancel_drains_one_worker_and_never_authors_or_accepts_its_result() {
        let (mut app, face) = hierarchical_hover_fixture();
        let before = app.session.forms_prototype.as_ref().unwrap().inspect();
        let recovery = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
        let _ = loop_preview::install_for_test(&mut app, Seed::Face(face, 0));
        loop_preview::cancel(&mut app);
        assert!(loop_preview::has_pending_for_test(&app), "cancellation retains a running worker until its result drains");
        loop_preview::poll(&mut app);
        assert!(!loop_preview::has_pending_for_test(&app));
        assert!(!loop_preview::has_ready_for_test(&app));
        assert!(app.forms_prototype.tools.preview.is_none() && app.forms_prototype.pending.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), recovery);
    }

    #[test]
    fn hierarchical_loop_worker_feedback_is_discarded_after_source_or_document_changes() {
        for new_document in [false, true] {
            let (mut app, face) = hierarchical_hover_fixture();
            let _ = loop_preview::install_for_test(&mut app, Seed::Face(face, 0));
            if new_document {
                app.session = solidcraft_engine::Session::default();
            } else {
                let p = app.session.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::new(0.1, 0.0, 0.0);
                app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
            }
            let recovery = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
            loop_preview::poll(&mut app);
            assert!(!loop_preview::has_ready_for_test(&app));
            assert!(app.forms_prototype.tools.preview.is_none() && app.forms_prototype.pending.is_none());
            assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), recovery);
        }
    }

    #[test]
    fn hierarchical_loop_prepared_click_keeps_full_source_qualification_after_handoff() {
        for geometry in [false, true] {
            let (mut app, face) = hierarchical_hover_fixture();
            let _ = loop_preview::install_for_test(&mut app, Seed::Face(face, 0));
            loop_preview::commit(&mut app, &egui::Context::default(), Seed::Face(face, 0));
            if geometry {
                let p = app.session.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::new(0.1, 0.0, 0.0);
                app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
            } else {
                // Finish options leave cage/revision/feature unchanged. Only
                // the full transaction source check can reject this result.
                app.session.execute("form.prototype.finish_options", &json!({"tolerance":"0.02 mm"})).unwrap();
            }
            let before = app.session.forms_prototype.as_ref().unwrap().inspect();
            let recovery = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
            finish::tick(&mut app);
            assert!(app.forms_prototype.pending.is_none());
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
            assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), recovery);
        }
    }

    fn fixture() -> (SolveApp, Vec<solidcraft_engine::doc::forms::EdgeCurve>, Proj, Pos2, Pos2) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[10,10,1],"segments":[1,1,1],"levels":0})).unwrap();
        app.forms_prototype.controls.tolerance = "0.01 mm".into();
        let face = app.session.forms_prototype.as_ref().unwrap().cage.faces[0].clone();
        let a = [face[0].min(face[1]), face[0].max(face[1])];
        let b = [face[2].min(face[3]), face[2].max(face[3])];
        let curves = solidcraft_engine::forms_prototype::insertion_curves(&app.session, 0.01, &[]).unwrap();
        fit(&mut app);
        app.cam.pitch = std::f64::consts::FRAC_PI_2;
        let projection = crate::viewport::projection(&app, egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let first = projection.to_screen(curves.iter().find(|curve| curve.edge == a).unwrap().at(0.3).unwrap()).unwrap();
        let second = projection.to_screen(curves.iter().find(|curve| curve.edge == b).unwrap().at(0.65).unwrap()).unwrap();
        curves::install_for_test(&mut app, Ok(curves.clone()));
        (app, curves, projection, first, second)
    }
    #[test]
    fn the_loop_position_snaps_and_measures_from_the_end_nearest_the_cursor() {
        let (mut app, curves, projection, ..) = fixture();
        let edge = curves[0].edge;
        let mut at = |cursor: f64, distance: &str| {
            app.forms_prototype.tools.loop_position.distance = distance.into();
            let pos = projection.to_screen(curves[0].at(cursor).unwrap()).unwrap();
            loop_position::station(&app, &projection, pos)
        };
        for (cursor, distance, expected) in [
            (0.304, "", 0.3),
            (0.696, "", 0.7),
            (0.517, "", 0.5),
            (0.484, "", 0.5),
            (0.53, "", 0.53),
            (0.003, "", 0.01),
            (0.2, "25 %", 0.25),
            (0.8, "25%", 0.75),
            (0.2, "70 %", 0.7),
        ] {
            let (given, fraction, from_end) = at(cursor, distance).unwrap().unwrap();
            assert_eq!((given, from_end), (edge, cursor > 0.5));
            assert!((fraction - expected).abs() < 1e-6, "cursor at {cursor}, distance {distance:?}: {fraction}");
        }
        // A refused position offers steps such as 1/12, met up to rounding.
        assert_eq!(at(0.2, "33.3333333333 %").unwrap().unwrap().1, 1.0 / 3.0);
        // A length runs along the bent edge, here against the sum of short chords.
        for (cursor, distance, expected) in [(0.2, "1.5 mm", 1.5), (0.8, "1.5 mm", 1.5), (0.8, "0.1 cm + 2 mm", 3.0)] {
            let (_, fraction, from_end) = at(cursor, distance).unwrap().unwrap();
            let end = f64::from(u8::from(from_end));
            let on = |i: usize| curves[0].at(end + (fraction - end) * i as f64 / 1000.0).unwrap();
            let length: f64 = (0..1000).map(|i| on(i).dist(on(i + 1))).sum();
            assert!((length - expected).abs() < 1e-4, "cursor at {cursor}, distance {distance:?}: {length}");
        }
        // Half of a 10 mm edge beside a finer face: the kernel's length says 0.49999999999999983, the Form takes exactly 0.5.
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[80,80,1],"segments":[8,8,1],"levels":0})).unwrap();
        app.session.execute("form.prototype.refine", &json!({"faces":[27],"counts":[2,2]})).unwrap();
        let sheet = solidcraft_engine::forms_prototype::insertion_curves(&app.session, 0.01, &[]).unwrap();
        curves::install_for_test(&mut app, Ok(sheet.clone()));
        fit(&mut app);
        let projection = crate::viewport::projection(&app, egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        app.forms_prototype.tools.loop_position.distance = "5 mm".into();
        let inner = |p: Vec3| p.x.abs().max(p.y.abs()) < 25.0;
        let edges: Vec<_> = sheet.iter().filter(|c| inner(c.at(0.0).unwrap()) && inner(c.at(1.0).unwrap())).collect();
        assert!(edges.len() > 20);
        for curve in edges.iter().filter(|c| c.at(0.0).unwrap().dist(c.at(1.0).unwrap()) > 9.0) {
            let pos = projection.to_screen(curve.at(0.3).unwrap()).unwrap();
            assert_eq!(loop_position::station(&app, &projection, pos).unwrap().unwrap().1, 0.5);
        }
        let (mut app, curves, projection, ..) = fixture();
        let mut at = |cursor: f64, distance: &str| {
            app.forms_prototype.tools.loop_position.distance = distance.into();
            loop_position::station(&app, &projection, projection.to_screen(curves[0].at(cursor).unwrap()).unwrap())
        };
        let invalid = tr!("forms.insert.distance_invalid");
        let range = tr!("forms.insert.distance_range");
        for (distance, message) in
            [("near", invalid), ("%", invalid), ("0 %", range), ("99.5 %", range), ("-3 mm", range), ("0 mm", range), ("12 mm", range)]
        {
            assert_eq!(at(0.2, distance).unwrap_err(), message, "{distance}");
        }
    }

    /// Run frames until `done`, for the workers behind the panel.
    fn until(h: &mut crate::scenario::Harness, what: &str, done: impl Fn(&SolveApp) -> bool) {
        for _ in 0..3000 {
            if done(&h.app) {
                return;
            }
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("timed out waiting for {what}");
    }

    /// Frames until `done`, each drawn once the Form's workers have answered: how many it takes does not
    /// depend on how loaded the machine is.
    fn settled_until(h: &mut crate::scenario::Harness, what: &str, done: impl Fn(&SolveApp) -> bool) {
        for _ in 0..600 {
            if done(&h.app) {
                return;
            }
            crate::forms_prototype::wait_for_workers(&mut h.app);
            h.frame();
        }
        panic!("{what} did not come in 600 frames");
    }
    /// Click a panel handle once the Form's workers have answered and the panel holds still.
    fn settled_click(h: &mut crate::scenario::Harness, handle: &str) {
        crate::forms_prototype::settle(h);
        crate::test_support::click(h, handle);
    }

    fn look_down(h: &mut crate::scenario::Harness) {
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.fov = 0.0;
        h.app.cam.distance = 60.0;
        h.app.cam.target = Vec3::ZERO;
        h.frames(3);
    }
    fn shown(h: &crate::scenario::Harness, part: &str) -> bool {
        let mut found = false;
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                found |= matches!(shape, egui::Shape::Text(text) if text.galley.text().contains(part));
            });
        }
        found
    }

    #[test]
    fn a_loop_at_the_cursor_is_chosen_previewed_and_inserted_in_the_panel_and_the_view() {
        // Form mode has one layout, the shared card, so only the refined case varies.
        for refined in [false, true] {
            let mut h = crate::scenario::Harness::new();
            // Tall enough that the full panel shows the tool's options without scrolling.
            h.call("ui.resize", json!({"width":1600,"height":1400}));
            h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[40,20,1],"segments":[2,1,1],"levels":1})).unwrap();
            h.app.run("form.prototype.symmetry", json!({"axis":0})).unwrap();
            if refined {
                h.app.run("form.prototype.refine", json!({"faces":[0,1],"counts":[2,2]})).unwrap();
            }
            look_down(&mut h);
            settled_click(&mut h, "forms_insert_edge");
            settled_click(&mut h, "forms_insert_whole_loop");
            assert!(edge_pick(&h.app).is_some(), "Middle is the default");
            crate::forms_prototype::settle(&mut h);
            h.step(&json!({"widget":"Middle"})).unwrap();
            crate::forms_prototype::settle(&mut h);
            h.step(&json!({"widget":"At cursor"})).unwrap();
            crate::forms_prototype::settle(&mut h);
            assert!(loop_position::at_cursor(&h.app) && edge_pick(&h.app).is_none());
            assert_eq!(shown(&h, "moves the surface"), !refined, "a plain split lands beside the chosen place");
            settled_until(&mut h, "the edge curves", curves::current);

            // The edge on the plus side whose middle lies furthest out along -Y.
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let (before, undo, old) = (form.definition(), form.inspect()["undo"].as_u64().unwrap(), form.surface.vertices.len());
            let curve = curves::ready(&h.app).unwrap().unwrap().iter().filter(|c| c.at(0.5).unwrap().x > 1.0);
            let curve = curve.min_by(|a, b| a.at(0.5).unwrap().y.total_cmp(&b.at(0.5).unwrap().y)).unwrap().clone();
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let pos = proj.to_screen(curve.at(0.304).unwrap()).unwrap();
            for at in [0.4, 0.304] {
                h.frame_with(vec![egui::Event::PointerMoved(proj.to_screen(curve.at(at).unwrap()).unwrap())]);
                assert!(!refined || !loop_preview::has_pending_for_test(&h.app), "no costly preview while the cursor moves on");
                assert!(!refined || !shown(&h, "Updating preview"), "nothing is computed yet");
            }
            settled_until(&mut h, "the preview", |app| loop_preview::has_ready_for_test(app) && app.forms_prototype.tools.preview.is_some());
            h.frames(1);
            assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before, "a preview changes nothing");
            assert!(shown(&h, "30%"), "the cursor shows the position");
            let preview = h.app.forms_prototype.tools.preview.as_ref().unwrap().4.clone();
            // One seam across each side of the plane, two where the refinement halves the sheet.
            assert_eq!(preview.len(), if refined { 4 } else { 2 });

            h.frame_with(crate::test_support::pointer(pos, true));
            h.frame_with(crate::test_support::pointer(pos, false));
            settled_until(&mut h, "the insert", |app| app.session.forms_prototype.as_ref().unwrap().inspect()["undo"] == undo + 1);
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let added: Vec<_> = form.surface.vertices[old..].to_vec();
            for end in preview.iter().flat_map(|seam| [seam[0], *seam.last().unwrap()]) {
                assert!(added.iter().any(|p| p.dist(end) < 1e-9), "{end:?} was previewed but not inserted: {added:?}");
            }
            let [a, b] = curve.edge;
            let reflected = |p: Vec3| Vec3::new(-p.x, p.y, p.z);
            if refined {
                let target = curve.at(0.3).unwrap();
                for target in [target, reflected(target)] {
                    assert!(added.iter().any(|p| p.dist(target) < 0.05), "a refined Form takes the loop at the chosen point itself: {added:?}");
                }
            } else {
                let target = before.cage.points[a].lerp(before.cage.points[b], 0.3);
                for target in [target, reflected(target)] {
                    assert!(form.cage.points[old..].iter().any(|p| p.dist(target) < 1e-9), "{target:?} {:?}", form.cage.points);
                }
            }
            h.app.run("form.prototype.undo", json!({})).unwrap();
            assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }

    /// A 15 mm edge takes 3 mm. By hand on its straight cage line: the cut's limit point is the mean of its neighbours
    /// and four times itself. One loop has the neighbours 0 and 15, a mirrored one 0 and 12.
    #[test]
    fn a_typed_length_on_an_unrefined_form_shows_where_the_loop_lands() {
        for (segments, symmetric, cursor, lands) in [
            ([2, 2, 1], false, -14.0, "lands at 4.50 mm"),
            ([2, 2, 1], false, -1.0, "lands at 6.50 mm"),
            ([1, 2, 1], true, -14.0, "lands at 4.00 mm"),
        ] {
            let mut h = crate::scenario::Harness::new();
            let width = 15 * segments[0];
            h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[width,30,1],"segments":segments,"levels":1})).unwrap();
            if symmetric {
                h.app.run("form.prototype.symmetry", json!({"axis":0})).unwrap();
            }
            look_down(&mut h);
            settled_click(&mut h, "forms_insert_edge");
            settled_click(&mut h, "forms_insert_whole_loop");
            h.app.forms_prototype.tools.loop_position.choice = 1;
            h.app.forms_prototype.tools.loop_position.distance = "3 mm".into();
            until(&mut h, "the edge curves", curves::current);
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let x = if symmetric { cursor + 7.5 } else { cursor };
            h.frame_with(vec![egui::Event::PointerMoved(proj.to_screen(Vec3::new(x, 0.0, 0.0)).unwrap())]);
            until(&mut h, "the preview", loop_preview::has_ready_for_test);
            h.frames(1);
            assert!(shown(&h, lands), "{segments:?} cursor at {cursor}: {:?}", loop_preview::landing(&h.app));
        }
    }

    #[test]
    fn a_loop_position_the_form_cannot_take_says_why_and_changes_nothing() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[40,20,1],"segments":[2,1,1],"levels":1})).unwrap();
        h.app.run("form.prototype.refine", json!({"faces":[1],"counts":[2,2]})).unwrap();
        look_down(&mut h);
        settled_click(&mut h, "forms_insert_edge");
        settled_click(&mut h, "forms_insert_whole_loop");
        h.app.forms_prototype.tools.loop_position.choice = 1;
        until(&mut h, "the edge curves", curves::current);
        let before = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        // The outer edge of the coarse face: the refined face beside it has two edges where this loop arrives.
        let curve = curves::ready(&h.app).unwrap().unwrap().iter();
        let curve = curve.min_by(|a, b| a.at(0.5).unwrap().x.total_cmp(&b.at(0.5).unwrap().x)).unwrap().clone();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let pos = proj.to_screen(curve.at(0.3).unwrap()).unwrap();
        h.frame_with(vec![egui::Event::PointerMoved(pos)]);
        until(&mut h, "the refusal", loop_preview::refused);
        h.frames(1);
        assert!(shown(&h, "refined to different depths"), "the panel says why");
        h.frame_with(crate::test_support::pointer(pos, true));
        h.frame_with(crate::test_support::pointer(pos, false));
        until(&mut h, "the answer", |app| app.forms_prototype.pending.is_none());
        let (message, _, error) = h.app.status.clone().unwrap();
        assert!(error && message.contains("refined to different depths"), "{message}");
        // A distance past the edge and a click beside every edge.
        h.app.forms_prototype.tools.loop_position.distance = "50 mm".into();
        h.frame_with(crate::test_support::pointer(pos, true));
        h.frame_with(crate::test_support::pointer(pos, false));
        assert_eq!(h.app.status.clone().unwrap().0, tr!("forms.insert.distance_range"));
        let middle = proj.to_screen(Vec3::new(-10.0, 3.0, 0.0)).unwrap();
        h.frame_with(crate::test_support::pointer(middle, true));
        h.frame_with(crate::test_support::pointer(middle, false));
        assert_eq!(h.app.status.clone().unwrap().0, tr!("forms.prototype.insert_curve_miss"));
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), before);
        // Where the fine face has an edge already, the loop is possible.
        h.app.forms_prototype.tools.loop_position.distance = "25 %".into();
        h.frame_with(crate::test_support::pointer(pos, true));
        h.frame_with(crate::test_support::pointer(pos, false));
        let undo = before["undo"].as_u64().unwrap();
        until(&mut h, "the insert", |app| app.session.forms_prototype.as_ref().unwrap().inspect()["undo"] == undo + 1);
    }

    /// The edge curves are prepared again after every insert. A quarter of the sheet's 20 mm is 5 mm.
    #[test]
    fn a_click_while_the_edge_curves_are_prepared_inserts_its_loop_once_when_they_are_ready() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[40,20,1],"segments":[2,1,1],"levels":1})).unwrap();
        look_down(&mut h);
        settled_click(&mut h, "forms_insert_edge");
        settled_click(&mut h, "forms_insert_whole_loop");
        h.app.forms_prototype.tools.loop_position.choice = 1;
        h.app.forms_prototype.tools.loop_position.distance = "25 %".into();
        until(&mut h, "the edge curves", curves::current);
        let prepared = curves::ready(&h.app).unwrap().unwrap().to_vec();
        let curve = prepared.iter().min_by(|a, b| a.at(0.5).unwrap().x.total_cmp(&b.at(0.5).unwrap().x)).unwrap().clone();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let pos = proj.to_screen(curve.at(0.2).unwrap()).unwrap();
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let (before, undo, old) = (form.definition(), form.inspect()["undo"].as_u64().unwrap(), form.cage.points.len());
        let start = form.cage.points[curve.edge[0]].y;
        let undo_now = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();

        let pending = curves::pending_for_test(&mut h.app);
        // A first click at the other end is replaced by the second.
        let first = proj.to_screen(curve.at(0.8).unwrap()).unwrap();
        h.frame_with(crate::test_support::pointer(first, true));
        h.frame_with(crate::test_support::pointer(first, false));
        h.frame_with(crate::test_support::pointer(pos, true));
        h.frame_with(crate::test_support::pointer(pos, false));
        h.frames(3);
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before, "nothing is inserted before the curves are ready");
        pending.send(Ok(prepared.clone())).unwrap();
        until(&mut h, "the insert", |app| undo_now(app) == undo + 1);
        let added: Vec<_> = h.app.session.forms_prototype.as_ref().unwrap().cage.points[old..].to_vec();
        assert!(added.len() == 3 && added.iter().all(|p| ((p.y - start).abs() - 5.0).abs() < 1e-9), "{added:?}");
        until(&mut h, "the next edge curves", curves::current);
        h.frames(5);
        assert_eq!(undo_now(&h.app), undo + 1, "the click is used once");
        h.app.run("form.prototype.undo", json!({})).unwrap();
        until(&mut h, "the edge curves", curves::current);

        // The click does not outlive the tool being put away. The clicks on the panel come while the
        // curves are held back, so every other worker answers first.
        crate::forms_prototype::settle(&mut h);
        let pending = curves::pending_for_test(&mut h.app);
        h.frame_with(crate::test_support::pointer(pos, true));
        h.frame_with(crate::test_support::pointer(pos, false));
        let button = crate::scenario::handle_at("forms_insert_edge").unwrap();
        for on in [false, true] {
            h.frame_with(crate::test_support::pointer(button, true));
            h.frame_with(crate::test_support::pointer(button, false));
            assert_eq!(loop_position::at_cursor(&h.app), on);
        }
        pending.send(Ok(prepared.clone())).unwrap();
        h.frames(10);
        assert!(curves::current(&h.app) && h.app.forms_prototype.pending.is_none());
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before);

        // It stood for the distance it was made with.
        let pending = curves::pending_for_test(&mut h.app);
        h.frame_with(crate::test_support::pointer(pos, true));
        h.frame_with(crate::test_support::pointer(pos, false));
        h.app.forms_prototype.tools.loop_position.distance = "40 %".into();
        pending.send(Ok(prepared)).unwrap();
        h.frames(10);
        assert!(curves::current(&h.app) && h.app.forms_prototype.pending.is_none());
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before);

        // And for the Form it was made on: another one drops it, and says so.
        let pending = curves::pending_for_test(&mut h.app);
        h.frame_with(crate::test_support::pointer(pos, true));
        h.frame_with(crate::test_support::pointer(pos, false));
        h.app.run("form.prototype.quality", json!({"levels":2})).unwrap();
        let changed = h.app.session.forms_prototype.as_ref().unwrap().definition();
        drop(pending);
        until(&mut h, "the edge curves", curves::current);
        h.frames(5);
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), changed);
        assert_eq!(h.app.status.clone().unwrap().0, tr!("forms.prototype.changed_during_fit"));
    }

    #[test]
    fn insertion_click_fifo_keeps_cached_a_cold_b_then_a_in_actual_click_order() {
        let (mut app, descriptors, projection, a, b) = fixture();
        let original = app.session.forms_prototype.as_ref().unwrap().inspect();
        let recovery = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
        let expected_a = curves::nearest(&app, &projection, a).unwrap();
        let expected_b = curves::nearest(&app, &projection, b).unwrap();
        curve::point(&mut app, &egui::Context::default(), &projection, a, true);
        assert_eq!(app.forms_prototype.tools.chain.len(), 1);
        let pending = curves::pending_for_test(&mut app);
        curve::point(&mut app, &egui::Context::default(), &projection, b, true);
        curve::point(&mut app, &egui::Context::default(), &projection, a, true);
        assert_eq!(app.forms_prototype.tools.chain.len(), 1, "a later cached/ready click cannot overtake an earlier pending click");
        pending.send(Ok(descriptors)).unwrap();
        curve::tick(&mut app, &egui::Context::default());
        let chain = &app.forms_prototype.tools.chain;
        assert_eq!(chain.iter().map(|point| point.0).collect::<Vec<_>>(), vec![expected_a.0, expected_b.0, expected_a.0]);
        for (actual, expected) in chain.iter().zip([expected_a, expected_b, expected_a]) {
            assert!(actual.2.dist(expected.2) < 1e-8);
        }
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), original);
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), recovery);
    }
    /// M, Enter and Escape are Insert Point's own keys only while nothing else has the keyboard: not
    /// while they are typed into the command search, nor when they answer a question card.
    #[test]
    fn insert_point_takes_no_keys_from_the_command_search_or_a_question_card() {
        let points = |h: &mut crate::scenario::Harness| {
            h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[40,20,1],"segments":[2,1,1],"levels":1})).unwrap();
            look_down(h);
            settled_click(h, "forms_insert_points");
            until(h, "the edge curves", curves::current);
            // The middles of the two opposite edges of one face.
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let picks: Vec<_> =
                curves::ready(&h.app).unwrap().unwrap().iter().map(|c| c.at(0.5).unwrap()).filter(|p| (p.x + 10.0).abs() < 2.0).collect();
            for p in picks {
                curve::point(&mut h.app, &egui::Context::default(), &proj, proj.to_screen(p).unwrap(), true);
            }
            h.frames(3);
            assert_eq!(h.app.forms_prototype.tools.chain.len(), 2);
        };
        let form = |h: &crate::scenario::Harness| h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].clone();
        let key = |h: &mut crate::scenario::Harness, key: &str| {
            h.step(&json!({"key": key})).unwrap();
            crate::forms_prototype::settle(h);
            h.frames(5);
        };

        for pressed in ["M", "Enter", "Escape"] {
            let mut h = crate::scenario::Harness::new();
            points(&mut h);
            let before = form(&h);
            key(&mut h, "S");
            assert!(crate::shortcut_box::open_here(&h.app), "the command search is open");
            key(&mut h, pressed);
            assert_eq!(h.app.forms_prototype.tools.axis, 0, "{pressed} in the search box");
            assert_eq!(h.app.forms_prototype.tools.chain.len(), 2, "{pressed} in the search box keeps the points");
            assert!(h.app.forms_prototype.tools.mode == Mode::Points, "{pressed} in the search box keeps the tool");
            assert_eq!(form(&h), before, "{pressed} in the search box inserts nothing");
        }
        for pressed in ["M", "Enter", "Escape"] {
            let mut h = crate::scenario::Harness::new();
            points(&mut h);
            let before = form(&h);
            crate::documents::request_quit(&mut h.app);
            h.frames(3);
            assert!(h.app.docs.quitting.is_some(), "the question is up");
            key(&mut h, pressed);
            assert_eq!(h.app.forms_prototype.tools.axis, 0, "{pressed} at the card");
            assert_eq!(h.app.forms_prototype.tools.chain.len(), 2, "{pressed} at the card keeps the points");
            assert_eq!(form(&h), before, "{pressed} at the card inserts nothing");
        }
        // With the keyboard free they work as before.
        let mut h = crate::scenario::Harness::new();
        points(&mut h);
        let undo = form(&h).as_u64().unwrap();
        key(&mut h, "M");
        assert_eq!(h.app.forms_prototype.tools.axis, 1);
        key(&mut h, "Enter");
        until(&mut h, "the insert", |app| app.session.forms_prototype.as_ref().unwrap().inspect()["undo"] == undo + 1);
    }
    #[test]
    fn insert_point_on_a_circular_form_offers_to_turn_symmetry_off_before_any_pick() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[40,20,1],"segments":[2,1,1],"levels":1})).unwrap();
        // A half turn about Z carries the sheet onto itself.
        h.app.run("form.prototype.make_circular", json!({"axis":2,"sectors":2})).unwrap();
        assert!(h.app.session.forms_prototype.as_ref().unwrap().symmetry.as_ref().unwrap().circular.is_some());
        look_down(&mut h);
        settled_click(&mut h, "forms_insert_points");
        let handle = crate::scenario::handle_at;
        assert!(handle("forms_symmetry_off").is_some());
        assert!(handle("forms_commit_chain").is_none(), "nothing can be committed yet");
        // A click on an edge and Enter say why nothing is picked, and change nothing.
        let before = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        curve::point(&mut h.app, &egui::Context::default(), &proj, proj.to_screen(Vec3::new(-10.0, 10.0, 0.0)).unwrap(), true);
        assert!(curve::empty(&h.app));
        assert_eq!(h.app.status.take().unwrap().0, tr!("forms.insert.symmetry_on"));
        assert!(h.app.forms_prototype.tools.reveal_options, "the card scrolls to the button");
        commit_chain(&mut h.app, &egui::Context::default());
        assert_eq!(h.app.status.take().unwrap().0, tr!("forms.insert.symmetry_on"));
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), before);

        settled_click(&mut h, "forms_symmetry_off");
        h.frames(3);
        assert!(h.app.session.forms_prototype.as_ref().unwrap().symmetry.is_none());
        assert!(h.app.forms_prototype.tools.mode == Mode::Points, "the tool stays on");
        assert!(handle("forms_commit_chain").is_some());
        // One undo step, like the row under More.
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.forms_prototype.as_ref().unwrap().symmetry.as_ref().unwrap().circular.is_some());
    }
    /// A chain across the left face of a 40 x 20 mm sheet mirrored about YZ: its image crosses the right face.
    #[test]
    fn insert_point_with_mirror_symmetry_picks_and_inserts_the_mirrored_chain_without_the_symmetry_button() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[40,20,1],"segments":[2,1,1],"levels":1})).unwrap();
        h.app.run("form.prototype.symmetry", json!({"axis":0})).unwrap();
        look_down(&mut h);
        settled_click(&mut h, "forms_insert_points");
        let handle = crate::scenario::handle_at;
        assert!(handle("forms_symmetry_off").is_none(), "mirror symmetry stays on");
        assert!(handle("forms_commit_chain").is_some());
        assert!(!h.app.forms_prototype.tools.reveal_options);
        settled_until(&mut h, "the edge curves", curves::current);
        let undo = h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        // The middles of the left face's top and bottom edges.
        let prepared = curves::ready(&h.app).unwrap().unwrap().to_vec();
        let middles: Vec<_> = prepared.iter().map(|c| c.at(0.5).unwrap()).filter(|p| p.x < -1.0 && p.y.abs() > 5.0).collect();
        assert_eq!(middles.len(), 2, "{middles:?}");
        for middle in middles {
            curve::point(&mut h.app, &egui::Context::default(), &proj, proj.to_screen(middle).unwrap(), true);
        }
        assert_eq!(h.app.forms_prototype.tools.chain.len(), 2, "both picks are collected: {:?}", h.app.status);
        assert!(h.app.status.as_ref().is_none_or(|(message, _, _)| message != tr!("forms.insert.symmetry_on")));
        commit_chain(&mut h.app, &egui::Context::default());
        settled_until(&mut h, "the insert", |app| app.session.forms_prototype.as_ref().unwrap().inspect()["undo"] == undo + 1);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert!(form.symmetry.as_ref().is_some_and(|symmetry| symmetry.circular.is_none()), "the mirror stays on");
        // Both faces are split, the left one by the chain and the right one by its image: 4 leaves of 2.
        let leaves = form.hierarchy.as_ref().unwrap().leaves.iter().filter(|leaf| leaf.active).count();
        assert_eq!(leaves, 4);
    }
    /// With Insert Point in hand, Enter is the tool's even with the keyboard on a Browser row: the
    /// same press does not open the row too. With the tool put away the row has Enter.
    #[test]
    fn insert_point_keeps_enter_from_the_browser_row_under_the_keyboard() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[40,20,1],"segments":[2,1,1],"levels":1})).unwrap();
        look_down(&mut h);
        settled_click(&mut h, "forms_insert_points");
        settled_click(&mut h, "row:Body1");
        h.frames(2);
        assert!(h.app.forms_prototype.tools.mode == Mode::Points, "the click leaves the tool in hand");
        assert!(crate::browser::has_keyboard(&h.app, &h.ctx), "the Browser has the keyboard");
        assert!(!crate::browser::takes_key(&h.app, &h.ctx, egui::Key::Enter), "Enter is the tool's");
        h.app.forms_prototype.tools.mode = Mode::None;
        assert!(crate::browser::takes_key(&h.app, &h.ctx, egui::Key::Enter), "and the row's without the tool");
    }

    /// The first edge picked again gives the first point back, and the preview goes around a corner through
    /// the face. The whole loop with clicks is in the scenario `forms_insert_point_corners`.
    #[test]
    fn insert_point_closes_on_the_first_edge_and_shows_the_corner() {
        let (mut app, curves, projection, first, _) = fixture();
        let ctx = egui::Context::default();
        app.forms_prototype.tools.mode = Mode::Points;
        curve::point(&mut app, &ctx, &projection, first, true);
        let start = app.forms_prototype.tools.chain[0];
        let on = |curve: &solidcraft_engine::doc::forms::EdgeCurve, share| projection.to_screen(curve.at(share).unwrap()).unwrap();
        let again = on(curves.iter().find(|curve| curve.edge == start.0).unwrap(), 0.6);
        // One pick has nothing to close yet.
        assert_ne!(curve::point(&mut app, &ctx, &projection, again, false).unwrap(), start);
        let beside = curves.iter().find(|curve| curve.edge != start.0 && curve.edge.iter().any(|id| start.0.contains(id))).unwrap();
        curve::point(&mut app, &ctx, &projection, on(beside, 0.5), true);
        assert_eq!(curve::point(&mut app, &ctx, &projection, again, true).unwrap(), start);
        assert_eq!(app.forms_prototype.tools.chain[2], start);
        // The preview shows where the cut lands, nearer the middle of the edge than the pick at 30 %.
        let mut shown = app.forms_prototype.tools.chain.clone();
        curve::show_landing(&app, &mut shown);
        let edge = curves.iter().find(|curve| curve.edge == start.0).unwrap();
        assert!(shown[0].2.dist(edge.at(start.1 * 2.0 / 3.0 + 1.0 / 6.0).unwrap()) < 1e-9);
        // Sharp points hold the surface: at 1 the way is half as long, at the highest sharpness it is none.
        for (sharpness, way) in [(1.0, 0.5), (10.0, 0.0)] {
            let form = app.session.forms_prototype.as_mut().unwrap();
            form.cage.vertex_creases = start.0.map(|vertex| solidcraft_feature_forms::VertexCrease { vertex, sharpness }).to_vec();
            let mut shown = app.forms_prototype.tools.chain.clone();
            curve::show_landing(&app, &mut shown);
            assert!(shown[0].2.dist(edge.at(start.1 + way * (0.5 - start.1) / 3.0).unwrap()) < 1e-3, "{sharpness}");
        }
        app.session.forms_prototype.as_mut().unwrap().cage.vertex_creases.clear();
        let mut straight = vec![start];
        curve::show_landing(&app, &mut straight);
        assert_eq!(straight, [start]);
        let turn = curve::between(&app, start, app.forms_prototype.tools.chain[1]);
        assert_eq!(turn.len(), 3);
        // The picks, the shared corner and the turn are the corners of a parallelogram.
        let corner = start.0.into_iter().find(|id| beside.edge.contains(id)).unwrap();
        let corner = app.session.forms_prototype.as_ref().unwrap().surface.vertices[corner];
        assert!(((turn[0] + turn[2]) * 0.5).dist((turn[1] + corner) * 0.5) < 1e-9);
        assert_eq!(curve::between(&app, start, start).len(), 2);
    }
    #[test]
    fn undo_insert_points_removes_the_latest_pending_click_then_the_latest_ready_point() {
        let (mut app, descriptors, projection, a, b) = fixture();
        let ctx = egui::Context::default();
        let original = app.session.forms_prototype.as_ref().unwrap().inspect();
        app.forms_prototype.tools.mode = Mode::Points;
        curve::point(&mut app, &ctx, &projection, a, true);
        let first = app.forms_prototype.tools.chain.clone();
        assert_eq!(first.len(), 1);
        let pending = curves::pending_for_test(&mut app);
        curve::queue_for_test(&mut app, projection, b);
        curve::queue_for_test(&mut app, projection, a);
        assert!(curve::defer_commit(&mut app));

        app.home.open = false;
        assert!(crate::toolbar::FileAction::Undo.enabled(&app));
        assert_eq!(app.run("edit.undo", json!({})).unwrap(), original);
        pending.send(Ok(descriptors)).unwrap();
        curve::tick(&mut app, &ctx);
        assert!(app.forms_prototype.pending.is_none());
        assert_eq!(app.forms_prototype.tools.chain.len(), 2);
        assert_eq!(app.forms_prototype.tools.chain.last().unwrap().0, curves::nearest(&app, &projection, b).unwrap().0);

        assert!(take_back_pick_key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE));
        assert_eq!(app.forms_prototype.tools.chain, first);
        assert!(take_back_pick_key(&mut app, egui::Key::Z, egui::Modifiers::COMMAND));
        assert!(curve::empty(&app));
        assert!(active(&app));
        assert!(!undo_insert_point(&mut app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), original);
    }
    #[test]
    fn undo_last_unresolved_insert_survives_a_stale_curve_reply() {
        let (mut app, descriptors, projection, a, _) = fixture();
        let ctx = egui::Context::default();
        app.forms_prototype.tools.mode = Mode::Points;
        let pending = curves::pending_for_test(&mut app);
        curve::queue_for_test(&mut app, projection, a);
        assert!(curve::defer_commit(&mut app));
        assert!(undo_insert_point(&mut app));
        app.session.execute("form.prototype.quality", &json!({"levels":3})).unwrap();
        let changed = app.session.forms_prototype.as_ref().unwrap().inspect();
        pending.send(Ok(descriptors)).unwrap();
        curve::tick(&mut app, &ctx);
        assert!(curve::empty(&app));
        assert!(app.forms_prototype.pending.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), changed);
        cancel(&mut app);
        assert!(!undo_insert_point(&mut app));
        let restored = app.run("edit.undo", json!({})).unwrap();
        assert_ne!(restored["levels"], changed["levels"]);
    }
    #[test]
    fn deferred_insertion_commit_is_cancelled_by_failed_stale_or_cancelled_prefix() {
        for mode in [0, 1, 2, 3] {
            let (mut app, descriptors, projection, a, b) = fixture();
            let original = app.session.forms_prototype.as_ref().unwrap().inspect();
            let pending = curves::pending_for_test(&mut app);
            curve::queue_for_test(&mut app, projection, a);
            curve::queue_for_test(&mut app, projection, b);
            assert!(curve::defer_commit(&mut app));
            if mode == 0 {
                pending.send(Err("exact curve preparation failed".into())).unwrap();
            } else if mode == 1 {
                app.session.execute("form.prototype.quality", &json!({"levels":3})).unwrap();
                pending.send(Ok(descriptors)).unwrap();
            } else if mode == 2 {
                app.forms_prototype.tools = State::default();
                pending.send(Ok(descriptors)).unwrap();
            } else {
                app.forms_prototype.tools = State::default();
                curve::queue_for_test(&mut app, projection, a + egui::vec2(4000.0, 4000.0));
                curve::queue_for_test(&mut app, projection, b);
                assert!(curve::defer_commit(&mut app));
                pending.send(Ok(descriptors)).unwrap();
            }
            curve::tick(&mut app, &egui::Context::default());
            assert!(app.forms_prototype.tools.chain.is_empty());
            assert!(app.forms_prototype.pending.is_none(), "failed prefix must cancel deferred Enter instead of committing a surviving suffix");
            if mode != 1 {
                assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), original);
            }
        }
    }
    #[test]
    fn escape_discards_a_deferred_insert_when_curves_become_ready() {
        let (mut app, descriptors, proj, a, b) = fixture();
        let original = app.session.forms_prototype.as_ref().unwrap().inspect();
        let pending = curves::pending_for_test(&mut app);
        app.forms_prototype.tools.mode = Mode::Points;
        curve::queue_for_test(&mut app, proj, a);
        curve::queue_for_test(&mut app, proj, b);
        assert!(curve::defer_commit(&mut app));
        pending.send(Ok(descriptors)).unwrap();
        let ctx = egui::Context::default();
        let raw =
            egui::RawInput { screen_rect: Some(proj.rect), events: crate::test_support::key(egui::Key::Escape), focused: true, ..Default::default() };
        let _ = crate::test_support::frame(&ctx, raw, |ui| {
            crate::toolbar::shortcuts(&mut app, ui.ctx());
            let response = ui.interact(proj.rect, ui.scope_id().with("form_insert_escape"), egui::Sense::click());
            let input = crate::navigation::handle(&mut app, ui, proj.rect, &response, crate::navigation::NavCaps::MODEL);
            pointer(&mut app, ui, &proj, &input);
        });
        assert!(curve::empty(&app));
        assert!(!active(&app));
        assert!(app.forms_prototype.pending.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), original);
    }
    #[test]
    fn insertion_click_limit_covers_ready_and_pending_points() {
        let (mut app, descriptors, projection, a, _) = fixture();
        let point = curves::nearest(&app, &projection, a).unwrap();
        app.forms_prototype.tools.chain = vec![point; 32];
        curve::point(&mut app, &egui::Context::default(), &projection, a, true);
        assert_eq!(app.forms_prototype.tools.chain.len(), 32);
        app.forms_prototype.tools.chain.truncate(31);
        let pending = curves::pending_for_test(&mut app);
        curve::point(&mut app, &egui::Context::default(), &projection, a, true);
        curve::point(&mut app, &egui::Context::default(), &projection, a, true);
        assert_eq!(app.forms_prototype.tools.chain.len(), 31);
        assert!(app.forms_prototype.pending.is_none());
        pending.send(Ok(descriptors)).unwrap();
        curve::tick(&mut app, &egui::Context::default());
        assert_eq!(app.forms_prototype.tools.chain.len(), 32, "the rejected click leaves the accepted pending click in the queue");
    }
}
