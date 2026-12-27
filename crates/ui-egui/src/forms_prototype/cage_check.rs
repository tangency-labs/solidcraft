//! The cage check in the CAD diagnostics section (`form.prototype.cage_check`): how many star
//! points, n-gons, T-points and free edges the Form's cage has, marks on them in the view while
//! it is on and its section open, and a Select button per kind. Read-only: it never changes the
//! Form, and a closed section runs nothing.
use super::*;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_engine::schema::forms_prototype::CageCheckReply;

/// On from Check cage until Hide; the report follows the Form's edits while its section is open.
#[derive(Default)]
pub(super) struct State {
    on: bool,
    /// The egui pass (`cumulative_pass_nr`) in which the section last drew its rows (`show`). The
    /// check runs only then, and the view marks only in that pass and the next: a closed section,
    /// or a card that is not drawn at all, costs nothing, however large the cage.
    shown_at: Option<u64>,
    /// The Form source (`source_revision`) the report was made for, and the report.
    report: Option<((u64, u64), Result<CageCheckReply, String>)>,
    marks: Marks,
    /// How often the check ran.
    #[cfg(test)]
    runs: usize,
}

/// What the view marks, from the current report.
#[derive(Default)]
pub(super) struct Marks {
    stars: BTreeSet<usize>,
    t_points: BTreeSet<usize>,
    free: BTreeSet<[usize; 2]>,
    /// The sides of the n-gons, each as its two points, the smaller first.
    n_gon_sides: BTreeSet<[usize; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Stars,
    NGons,
    TPoints,
    Free,
}

fn side(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}

/// Whether Select takes this point, by the tests a click uses: not a fixed rim point, nor a star
/// point inside a dissolved region, which no face names.
fn pickable(app: &SolveApp, form: &solidcraft_engine::forms_prototype::Form, id: usize) -> bool {
    form.selectable_control(id) && live_cad::handle_available(app, id)
}

/// Runs the check again when the Form changed since the report (`source_revision`, which every
/// edit raises), while it is on; `show` calls it, so only while the section is open. It waits for
/// a drag to end, which would otherwise run it every frame.
fn refresh(app: &mut SolveApp) {
    if !app.forms_prototype.cage_check.on {
        return;
    }
    let Some(stamp) = app.session.forms_prototype.as_ref().map(|form| form.source_revision()) else { return };
    let current = app.forms_prototype.cage_check.report.as_ref().is_some_and(|(at, _)| *at == stamp);
    if current || app.forms_prototype.drag.is_some() || app.forms_prototype.gizmo_drag.is_some() {
        return;
    }
    #[cfg(test)]
    {
        app.forms_prototype.cage_check.runs += 1;
    }
    let report = app
        .session
        .execute("form.prototype.cage_check", &json!({}))
        .map_err(|error| error.to_string())
        .and_then(|reply| solidcraft_geom::path_de::from_value::<CageCheckReply>(reply).map_err(|error| error.to_string()));
    let mut marks = Marks::default();
    if let (Ok(report), Some(form)) = (&report, &app.session.forms_prototype) {
        // Only points Select takes are marked.
        marks.stars = report.star_points.iter().map(|star| star.vertex).filter(|&id| pickable(app, form, id)).collect();
        marks.t_points = report.t_points.iter().copied().filter(|&id| pickable(app, form, id)).collect();
        marks.free = report.free_edges.iter().copied().collect();
        for n_gon in &report.n_gons {
            let face = form.logical.faces.get(n_gon.face).map(Vec::as_slice).unwrap_or_default();
            marks.n_gon_sides.extend(face.iter().zip(face.iter().cycle().skip(1)).map(|(&a, &b)| side(a, b)));
        }
    }
    let state = &mut app.forms_prototype.cage_check;
    state.report = Some((stamp, report));
    state.marks = marks;
}

/// The marks to draw, while the check is on, its section drawn in this pass or the last (the view
/// may be drawn before the card) and its report good and made for the Form as it is. A closed
/// section's report is not kept up to date, so it marks nothing. A drag that moves points leaves
/// the report it outdates marking the right ones; an extrusion adds faces and edges while the drag
/// goes on, so its marks wait for the report after it.
pub(super) fn marks<'a>(app: &'a SolveApp, ctx: &egui::Context) -> Option<&'a Marks> {
    let state = &app.forms_prototype.cage_check;
    let stamp = app.session.forms_prototype.as_ref()?.source_revision();
    let moving = (app.forms_prototype.drag.is_some() || app.forms_prototype.gizmo_drag.is_some()) && !extrusion::active(app);
    let current = matches!(&state.report, Some((at, Ok(_))) if *at == stamp || moving);
    let shown = state.shown_at.is_some_and(|at| at + 1 >= ctx.cumulative_pass_nr());
    (state.on && shown && current).then_some(&state.marks)
}

impl Marks {
    /// The colour of a point's mark: star points warn, T-points take the accent.
    pub(super) fn point(&self, id: usize, tokens: &Tokens) -> Option<egui::Color32> {
        if self.stars.contains(&id) {
            Some(tokens.warning)
        } else if self.t_points.contains(&id) {
            Some(tokens.accent)
        } else {
            None
        }
    }
    /// The colour of an edge's mark: an n-gon's sides warn, free edges take the accent.
    pub(super) fn edge(&self, edge: [usize; 2], tokens: &Tokens) -> Option<egui::Color32> {
        let edge = side(edge[0], edge[1]);
        if self.n_gon_sides.contains(&edge) {
            Some(tokens.warning)
        } else if self.free.contains(&edge) {
            Some(tokens.accent)
        } else {
            None
        }
    }
}

/// The section's rows: Check cage or Hide, then one row per kind with its count and Select.
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    app.forms_prototype.cage_check.shown_at = Some(ui.ctx().cumulative_pass_nr());
    refresh(app);
    let on = app.forms_prototype.cage_check.on;
    let (label, handle) = if on {
        (tr!(app, "forms.cage_check.hide"), "forms_cage_check_hide")
    } else {
        (tr!(app, "cmd.form.prototype.cage_check"), "forms_cage_check")
    };
    let response = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal).backing_on_hover_text(tr!(app, "forms.cage_check.help"));
    crate::scenario::publish_handle(handle, response.rect.center());
    if response.clicked() {
        let state = &mut app.forms_prototype.cage_check;
        state.on = !on;
        state.report = None;
        state.marks = Marks::default();
        refresh(app);
    }
    let refined = app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_some());
    let mut chosen = None;
    match app.forms_prototype.cage_check.report.as_ref().filter(|_| on).map(|(_, report)| report) {
        Some(Err(error)) => {
            crate::ui_kit::status_line(ui, error, crate::ui_kit::StatusTone::Error);
        }
        Some(Ok(report)) => {
            let rims = report.open_rims.to_string();
            let rows = [
                (Kind::Stars, report.star_points.len(), "forms_cage_check_select_stars", true),
                (Kind::NGons, report.n_gons.len(), "forms_cage_check_select_n_gons", !refined),
                (Kind::TPoints, report.t_points.len(), "forms_cage_check_select_t_points", refined),
                (Kind::Free, report.free_edges.len(), "forms_cage_check_select_free", true),
            ];
            for (kind, count, handle, shown) in rows {
                if !shown {
                    continue;
                }
                let count_text = count.to_string();
                let text = match kind {
                    Kind::Stars => tr!(app, "forms.cage_check.star_points", count = &count_text),
                    Kind::NGons => tr!(app, "forms.cage_check.n_gons", count = &count_text),
                    Kind::TPoints => tr!(app, "forms.cage_check.t_points", count = &count_text),
                    Kind::Free => tr!(app, "forms.cage_check.free_edges", count = &count_text, rims = &rims),
                };
                // Select first, so that a long count wraps rather than squeezing the button.
                ui.horizontal(|ui| {
                    let select = crate::ui_kit::button(ui, tr!(app, "forms.cage_check.select"), crate::ui_kit::Button::Enabled(count > 0));
                    crate::scenario::publish_handle(handle, select.rect.center());
                    if select.clicked() {
                        chosen = Some(kind);
                    }
                    let line = ui.add(egui::Label::new(text).wrap());
                    crate::scenario::publish_target(&format!("{handle}:count"), line.rect);
                });
            }
        }
        None => {}
    }
    if let Some(kind) = chosen {
        select(app, kind);
    }
}

/// Selects every element of one kind the check found, with the filter that picks such elements.
fn select(app: &mut SolveApp, kind: Kind) {
    let Some((_, Ok(report))) = &app.forms_prototype.cage_check.report else { return };
    let Some(form) = &app.session.forms_prototype else { return };
    let point = |id: usize| pickable(app, form, id).then_some(Element::Vertex(id));
    let (pick, elements): (Pick, BTreeSet<Element>) = match kind {
        Kind::Stars => (Pick::Vertex, report.star_points.iter().filter_map(|star| point(star.vertex)).collect()),
        Kind::TPoints => (Pick::Vertex, report.t_points.iter().filter_map(|&id| point(id)).collect()),
        Kind::NGons => (Pick::Face, report.n_gons.iter().map(|n_gon| Element::Face(n_gon.face)).collect()),
        Kind::Free => (Pick::Edge, report.free_edges.iter().map(|&edge| Element::Edge(edge)).collect()),
    };
    // A region still being worked out was drawn before this click: it must not replace the set,
    // also when Select leaves the selection and the filter as they were.
    selection::cancel_region_work(app);
    if app.forms_prototype.pick != Pick::All && app.forms_prototype.pick != pick {
        app.forms_prototype.selection = Default::default();
        app.forms_prototype.pick = pick;
    }
    app.forms_prototype.pivot = None;
    app.forms_prototype.selection.active = None;
    app.forms_prototype.elements = elements;
    selection::sync(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(primitive: &str, segments: [usize; 3]) -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        h.app.run("form.prototype.create", json!({"primitive":primitive,"dimensions":[40,40,40],"segments":segments,"levels":1})).unwrap();
        h
    }

    /// The check on and its section drawn, as Check cage in the open section leaves it.
    fn on_and_shown(h: &mut crate::scenario::Harness) {
        h.app.forms_prototype.cage_check.on = true;
        h.app.forms_prototype.cage_check.shown_at = Some(h.ctx.cumulative_pass_nr());
    }

    fn runs(h: &crate::scenario::Harness) -> usize {
        h.app.forms_prototype.cage_check.runs
    }

    #[test]
    fn the_check_runs_only_while_its_section_is_open_and_again_after_an_edit() {
        let mut h = open("box", [2, 2, 2]);
        h.run(&json!([
            {"call": "ui.resize", "params": {"width": 1280, "height": 2000}},
            {"until": {"shown_handles": ["forms_card:more"]}},
            {"click": {"handle": "forms_card:more"}},
            {"until": {"shown_handles": ["forms.diagnostics.details"]}},
            {"click": {"handle": "forms.diagnostics.details"}},
            {"until": {"shown_handles": ["forms_cage_check"]}},
            {"click": {"handle": "forms_cage_check"}},
            {"until": {"shown": "Star points: 8"}}
        ]))
        .unwrap();
        assert_eq!(runs(&h), 1);
        assert!(marks(&h.app, &h.ctx).is_some());
        // Nothing changed: no second run, however many frames.
        h.frames(10);
        assert_eq!(runs(&h), 1);
        // An edit while the section is open: one more run, and the counts follow. The edits here
        // bypass the harness, so the Form workers they start (the live CAD fit, whose answer
        // changes the status line above the section and moves its heading) are waited for before
        // the next click, which reads the heading's position before it waits itself.
        h.app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[0]})).unwrap();
        crate::forms_prototype::settle(&mut h);
        h.run(&json!([{"until": {"shown": "Free edges: 4, open rims: 1"}}])).unwrap();
        h.frames(10);
        assert_eq!(runs(&h), 2);

        // Closed, the check still on: a change (Undo here) runs nothing and the view marks nothing.
        h.run(&json!([{"click": {"handle": "forms.diagnostics.details"}}, {"until": {"not_shown": "Free edges: 4, open rims: 1"}}])).unwrap();
        assert!(h.app.forms_prototype.cage_check.on);
        assert!(marks(&h.app, &h.ctx).is_none());
        h.app.run("form.prototype.undo", json!({})).unwrap();
        crate::forms_prototype::settle(&mut h);
        h.frames(10);
        assert_eq!(runs(&h), 2);
        assert!(marks(&h.app, &h.ctx).is_none());

        // Opened again: one run for the Form as it is now, the whole box again, and the marks
        // are back.
        h.run(&json!([
            {"click": {"handle": "forms.diagnostics.details"}},
            {"until": {"shown": "Free edges: 0, open rims: 0"}},
            {"expect": {"shown": "Star points: 8"}}
        ]))
        .unwrap();
        h.frames(10);
        assert_eq!(runs(&h), 3);
        assert!(marks(&h.app, &h.ctx).is_some());
        // A card that was not drawn for two passes (a sketch open, another tool's panel) leaves
        // no marks behind, though nothing closed the section.
        h.app.forms_prototype.cage_check.shown_at = Some(h.ctx.cumulative_pass_nr() - 2);
        assert!(marks(&h.app, &h.ctx).is_none());
    }

    #[test]
    fn check_cage_counts_marks_and_selects_each_kind_and_follows_edits() {
        let mut h = open("box", [2, 2, 2]);
        on_and_shown(&mut h);
        refresh(&mut h.app);
        let undo = h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].clone();
        let Some((_, Ok(report))) = &h.app.forms_prototype.cage_check.report else { panic!("no report") };
        assert_eq!(report.star_points.len(), 8);
        let stars: BTreeSet<usize> = report.star_points.iter().map(|star| star.vertex).collect();
        let tokens = Tokens::get();
        let marked = marks(&h.app, &h.ctx).unwrap();
        assert!(stars.iter().all(|&id| marked.point(id, &tokens) == Some(tokens.warning)));
        assert_eq!(marked.free.len(), 0);
        h.app.forms_prototype.pick = Pick::Face;
        select(&mut h.app, Kind::Stars);
        assert!(h.app.forms_prototype.pick == Pick::Vertex);
        assert_eq!(h.app.forms_prototype.selected, stars);
        assert_eq!(panel::selection_summary(&h.app), "Selected: 8 points");
        // Read-only: no undo step.
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);

        // Deleting a face opens a rim of its four edges; the report follows without another click.
        h.app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[0]})).unwrap();
        refresh(&mut h.app);
        let Some((_, Ok(report))) = &h.app.forms_prototype.cage_check.report else { panic!("no report") };
        assert_eq!((report.free_edges.len(), report.open_rims), (4, 1));
        let free = report.free_edges.clone();
        let marked = marks(&h.app, &h.ctx).unwrap();
        assert!(free.iter().all(|&edge| marked.edge(edge, &tokens) == Some(tokens.accent)));
        h.app.forms_prototype.pick = Pick::All;
        select(&mut h.app, Kind::Free);
        // All stays All: it picks edges too.
        assert!(h.app.forms_prototype.pick == Pick::All);
        let edges: BTreeSet<Element> = free.iter().map(|&edge| Element::Edge(edge)).collect();
        assert_eq!(h.app.forms_prototype.elements, edges);

        // Hide takes the marks away.
        h.app.forms_prototype.cage_check.on = false;
        assert!(marks(&h.app, &h.ctx).is_none());
    }

    #[test]
    fn n_gons_and_t_points_are_marked_and_selected_as_faces_and_points() {
        use solidcraft_engine::doc::forms::Definition;
        use solidcraft_feature_forms::primitives::Parameters;
        // A 10 mm cube with one corner cut off, as a Blender cage can come: the cut is a
        // triangle (face 6) and the top, back and right faces (1, 3, 5) are pentagons.
        let points = [[0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0], [0, 0, 10], [10, 0, 10], [0, 10, 10], [10, 5, 10], [5, 10, 10], [10, 10, 5]];
        let faces = [&[0, 3, 2, 1][..], &[4, 5, 7, 8, 6], &[0, 1, 5, 4], &[3, 6, 8, 9, 2], &[0, 4, 6, 3], &[1, 2, 9, 7, 5], &[8, 7, 9]];
        let cage = solidcraft_feature_forms::Cage {
            points: points.iter().map(|p| Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))).collect(),
            faces: faces.iter().map(|face| face.to_vec()).collect(),
            ..Default::default()
        };
        let definition = Definition {
            cage,
            parameters: Parameters { kind: "box".into(), ..Default::default() },
            placement: Default::default(),
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session.forms_prototype = Some(Box::new(solidcraft_engine::forms_prototype::Form::from_definition(definition, 1, None).unwrap()));
        on_and_shown(&mut h);
        refresh(&mut h.app);
        let Some((_, Ok(report))) = &h.app.forms_prototype.cage_check.report else { panic!("no report") };
        let n_gons: Vec<_> = report.n_gons.iter().map(|n| (n.face, n.sides)).collect();
        assert_eq!(n_gons, [(1, 5), (3, 5), (5, 5), (6, 3)]);
        assert_eq!(report.star_points.len(), 10);
        let tokens = Tokens::get();
        // The triangle's sides are marked; an edge between two quads only is not.
        let marked = marks(&h.app, &h.ctx).unwrap();
        assert!([[7, 8], [7, 9], [8, 9]].into_iter().all(|edge| marked.edge(edge, &tokens) == Some(tokens.warning)));
        assert_eq!(marked.edge([0, 3], &tokens), None);
        h.app.forms_prototype.pick = Pick::Vertex;
        select(&mut h.app, Kind::NGons);
        assert!(h.app.forms_prototype.pick == Pick::Face);
        assert_eq!(h.app.forms_prototype.elements, [1, 3, 5, 6].map(Element::Face).into());

        // A refined face: its T-points are selected as points.
        let mut h = open("face", [2, 2, 1]);
        on_and_shown(&mut h);
        h.app.run("form.prototype.refine", json!({"faces":[3],"counts":[2,2]})).unwrap();
        refresh(&mut h.app);
        let Some((_, Ok(report))) = &h.app.forms_prototype.cage_check.report else { panic!("no report") };
        // Face 3 of 2 by 2 sits in a corner: two of its sides are shared, two on the rim.
        assert_eq!(report.t_points.len(), 2);
        let t_points: BTreeSet<usize> = report.t_points.iter().copied().collect();
        select(&mut h.app, Kind::TPoints);
        assert_eq!(h.app.forms_prototype.selected, t_points);
    }

    #[test]
    fn a_star_point_no_face_names_is_counted_but_neither_marked_nor_selected() {
        // A cube of one face a side with two of the three edges at a corner dissolved: the corner
        // is inside the merged region, still a star point of the cage, but no face has it.
        let mut h = open("box", [1, 1, 1]);
        let corner = h.app.session.forms_prototype.as_ref().unwrap().logical.faces[0][0];
        let faces = h.app.session.forms_prototype.as_ref().unwrap().logical.faces.clone();
        let mut edges: Vec<[usize; 2]> = faces
            .iter()
            .flat_map(|face| face.iter().zip(face.iter().cycle().skip(1)).map(|(&a, &b)| side(a, b)))
            .filter(|edge| edge.contains(&corner))
            .collect();
        edges.sort_unstable();
        edges.dedup();
        assert_eq!(edges.len(), 3);
        h.app.run("form.prototype.topology", json!({"tool":"dissolve","edges":&edges[..2]})).unwrap();
        on_and_shown(&mut h);
        refresh(&mut h.app);
        let Some((_, Ok(report))) = &h.app.forms_prototype.cage_check.report else { panic!("no report") };
        assert_eq!(report.star_points.len(), 8);
        assert!(report.t_points.is_empty());
        let marked = marks(&h.app, &h.ctx).unwrap();
        assert_eq!(marked.stars.len(), 7);
        assert!(!marked.stars.contains(&corner));
        select(&mut h.app, Kind::Stars);
        assert_eq!(h.app.forms_prototype.selected.len(), 7);
    }

    #[test]
    fn marks_stay_while_a_point_is_dragged_and_wait_while_an_extrusion_drag_changes_the_cage() {
        // A flat sheet of 2 by 2 faces without subdivision: its 8 rim edges are free, in one rim.
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[2,2,1],"levels":0})).unwrap();
        fit(&mut app);
        let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let ctx = egui::Context::default();
        app.forms_prototype.cage_check.on = true;
        app.forms_prototype.cage_check.shown_at = Some(ctx.cumulative_pass_nr());
        refresh(&mut app);
        let Some((_, Ok(report))) = &app.forms_prototype.cage_check.report else { panic!("no report") };
        assert_eq!((report.free_edges.len(), report.open_rims), (8, 1));
        let before: BTreeSet<[usize; 2]> = report.free_edges.iter().copied().collect();
        let edge = report.free_edges[0];
        let stamp = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().source_revision();

        // Dragging a point only moves it: the report it outdates still marks the right edges.
        app.forms_prototype.pick = Pick::Vertex;
        let start = proj.to_screen(app.session.forms_prototype.as_ref().unwrap().surface.vertices[edge[0]]).unwrap();
        assert_eq!(surface::nearest(&app, &proj, start), Some(Element::Vertex(edge[0])));
        let reported = stamp(&app);
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        pull(&mut app, start + egui::vec2(30.0, -20.0));
        assert!(app.forms_prototype.drag.is_some());
        assert_ne!(stamp(&app), reported, "the point moved");
        assert_eq!(marks(&app, &ctx).map(|marks| marks.free.len()), Some(8));
        app.forms_prototype.drag = None;
        refresh(&mut app);

        // Shift-dragging a free edge extrudes it: the worker installs the new wall while the drag
        // goes on, which the report from before does not know.
        app.forms_prototype.pick = Pick::Edge;
        app.forms_prototype.elements = [Element::Edge(edge)].into();
        selection::sync(&mut app);
        let form = app.session.forms_prototype.as_ref().unwrap();
        let start = proj.to_screen((form.surface.vertices[edge[0]] + form.surface.vertices[edge[1]]) * 0.5).unwrap();
        let faces = form.cage.faces.len();
        begin_drag_hit(&mut app, &proj, start, egui::Modifiers::SHIFT, Element::Edge(edge));
        assert!(app.forms_prototype.drag.as_ref().unwrap().extrude);
        pull_with_modifiers(&mut app, start + egui::vec2(30.0, -20.0), egui::Modifiers::SHIFT);
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(app.forms_prototype.drag.is_some() && extrusion::active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage.faces.len(), faces + 1, "{:?}", app.status);
        assert!(marks(&app, &ctx).is_none(), "the report from before the extrusion marks the cage before it");

        // Released, the gesture finishes and the next run marks the free edges as they are now:
        // the extruded edge has two faces, the wall three free edges of its own (8 - 1 + 3).
        app.forms_prototype.drag = None;
        assert!(extrusion::release(&mut app));
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(!extrusion::active(&app));
        refresh(&mut app);
        let Some((_, Ok(report))) = &app.forms_prototype.cage_check.report else { panic!("no report") };
        let after: BTreeSet<[usize; 2]> = report.free_edges.iter().copied().collect();
        assert_eq!((after.len(), report.open_rims), (10, 1));
        assert_ne!(after, before);
        assert_eq!(marks(&app, &ctx).map(|marks| &marks.free), Some(&after));
    }

    #[test]
    fn select_drops_a_region_selection_still_being_worked_out() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"box","levels":1})).unwrap();
        fit(&mut app);
        live_cad::install_for_test(&mut app);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
        let proj = crate::viewport::projection(&app, rect);
        app.viewport.rect = Some(rect);
        let ctx = egui::Context::default();
        app.forms_prototype.cage_check.on = true;
        app.forms_prototype.cage_check.shown_at = Some(ctx.cumulative_pass_nr());
        refresh(&mut app);
        app.forms_prototype.pick = Pick::Vertex;
        select(&mut app, Kind::Stars);
        let stars = app.forms_prototype.elements.clone();
        assert_eq!(stars.len(), 8);

        // A box drawn over an empty corner of the view and released: its query waits for the
        // region worker, with the star points as the selection it started from.
        let start = rect.left_top() + egui::vec2(5.0, 5.0);
        assert!(selection::begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let end = start + egui::vec2(60.0, 50.0);
        let raw = egui::RawInput {
            screen_rect: Some(rect),
            focused: true,
            events: vec![
                egui::Event::PointerMoved(end),
                egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
            ],
            ..Default::default()
        };
        let _ = crate::test_support::frame(&ctx, raw, |ui| {
            let response = ui.interact(rect, ui.scope_id().with("cage_check_test_view"), egui::Sense::click());
            let input = crate::navigation::handle(&mut app, ui, rect, &response, crate::navigation::NavCaps::MODEL);
            assert!(selection::region_pointer(&mut app, ui, &proj, &input, false));
        });
        assert!(selection::region_busy(&app));

        // Select on the star points again, before the worker answers: the selection and the
        // filter stay as they were, and the region, drawn earlier, must not replace them.
        select(&mut app, Kind::Stars);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while selection::region_busy(&app) {
            assert!(std::time::Instant::now() < deadline, "the region worker did not answer");
            selection::poll_region(&mut app, &ctx, &proj, false);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(app.forms_prototype.elements, stars);
    }
}
