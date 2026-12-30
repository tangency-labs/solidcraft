//! The Fill Holes window (`mesh.fill_holes`): the holes of the mesh in a list, those that will be
//! closed picked out in it, and the new triangles drawn over the view before OK.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use cad_geom::mesh_holes::{NoFill, RimFault};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as Measure;
use solidcraft_engine::doc::mesh_fill::{MAX_EDGES, Outcome, Wanted, plan};
use solidcraft_engine::doc::{Mat, apply_point, progress};
use solidcraft_engine::kernel::Body;
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome, Readout};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{BODIES, SelInput};
use crate::tool_form::Field;
use crate::viewport::Proj;

/// The most holes the list names, the largest first.
const LISTED: usize = 200;
/// The most corners of rims and fills drawn.
const DRAWN: usize = 60_000;

/// The two ways to say which holes: every flat one, or those picked in the list.
const MODES: [&str; 2] = ["mesh_fill.every", "mesh_fill.picked"];

/// What the window holds.
#[derive(Clone, Debug, Default)]
pub struct FillForm {
    /// 0: every flat hole of at most `max_edges` edges. 1: those in `picked`.
    pub(crate) mode: usize,
    pub(crate) max_edges: String,
    pub(crate) tolerance: String,
    /// The holes picked, by their place in the mesh's own order.
    picked: BTreeSet<usize>,
    /// The hole whose row the pointer is on.
    hovered: Option<usize>,
    survey: Option<Survey>,
}

/// The holes of one mesh at one tolerance, or the search for them.
#[derive(Clone, Debug)]
struct Survey {
    /// The design's state and the body.
    of: (u64, String),
    tolerance: f64,
    search: Arc<Search>,
    /// Ends the search when the window closes: the thread that looks doesn't hold it.
    _ends: Arc<EndsSearch>,
}

/// Cancels a search when the last copy of its window goes.
#[derive(Debug)]
pub(crate) struct EndsSearch(pub(crate) Arc<progress::Progress>);

impl Drop for EndsSearch {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[derive(Debug, Default)]
struct Search {
    progress: Arc<progress::Progress>,
    found: Mutex<Option<Arc<Result<Vec<Row>, String>>>>,
}

impl Search {
    fn found(&self) -> Option<Arc<Result<Vec<Row>, String>>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// A hole as listed and drawn, in the design's coordinates.
#[derive(Clone, Debug)]
struct Row {
    /// Its place in the mesh's own order.
    index: usize,
    center: Vec3,
    edges: usize,
    size: f64,
    outcome: Outcome,
    rim: Vec<Vec3>,
    fill: Vec<[Vec3; 3]>,
}

impl Row {
    fn closable(&self) -> bool {
        matches!(self.outcome, Outcome::Filled(_))
    }
}

pub(crate) fn start(app: &solidcraft_engine::Session) -> Dialog {
    let form = FillForm {
        mode: 0,
        max_edges: MAX_EDGES.to_string(),
        tolerance: crate::length_input::model(&app.doc, 0.1),
        picked: BTreeSet::new(),
        hovered: None,
        survey: None,
    };
    Dialog::new(Kind::MeshFillHoles(Box::new(form)), vec![SelInput::new("Mesh body", BODIES, false)])
}

fn max_edges(form: &FillForm) -> Result<usize, String> {
    form.max_edges.trim().parse().ok().filter(|n| *n >= 3).ok_or_else(|| tr!("mesh_fill.err_max_edges").to_owned())
}

fn body(d: &Dialog) -> Option<&str> {
    match d.inputs.first()?.items.first()? {
        Sel::Body { name } => Some(name),
        _ => None,
    }
}

/// Whether the hole will be closed.
fn closes(form: &FillForm, row: &Row) -> bool {
    row.closable() && if form.mode == 0 { max_edges(form).is_ok_and(|most| row.edges <= most) } else { form.picked.contains(&row.index) }
}

/// Why a hole that won't be closed stays open. The search sets no limit on the edges.
fn open_as(form: &FillForm, row: &Row) -> Outcome {
    let over = form.mode == 0 && row.closable() && max_edges(form).is_ok_and(|most| row.edges > most);
    if over { Outcome::TooLong } else { row.outcome.clone() }
}

/// What OK runs.
pub(crate) fn command(d: &Dialog, form: &FillForm) -> Result<(&'static str, Value), String> {
    let body = body(d).ok_or_else(|| tr!("mesh_fill.err_body").to_owned())?;
    let mut params = json!({ "body": body, "tolerance": form.tolerance });
    if form.mode == 0 {
        params["max_edges"] = json!(max_edges(form)?);
        return Ok(("mesh.fill_holes", params));
    }
    let found = form.survey.as_ref().and_then(|s| s.search.found());
    let Some(Ok(rows)) = found.as_deref() else { return Err(tr!("mesh_fill.searching").to_owned()) };
    let holes: Vec<Value> = rows.iter().filter(|row| closes(form, row)).map(|row| json!({ "at": <[f64; 3]>::from(row.center) })).collect();
    if holes.is_empty() {
        return Err(tr!("mesh_fill.err_none_picked").to_owned());
    }
    params["holes"] = json!(holes);
    Ok(("mesh.fill_holes", params))
}

/// The holes of `mesh`, which stands at `frame`, the largest first.
fn survey(mesh: &Body, frame: &Mat, tolerance: f64) -> Result<Vec<Row>, String> {
    let plan = plan(mesh, &Wanted { holes: None, tolerance, max_edges: usize::MAX }).map_err(|e| e.to_string())?;
    let (positions, _) = mesh.triangle_mesh().unwrap_or_default();
    let at = |corner: u32| positions.get(corner as usize).map_or(Vec3::ZERO, |p| apply_point(frame, *p));
    let mut rows: Vec<Row> = plan
        .holes
        .into_iter()
        .enumerate()
        .map(|(index, (hole, outcome))| Row {
            index,
            center: apply_point(frame, hole.center),
            edges: hole.edges,
            size: hole.size,
            rim: if hole.fault.is_none() { hole.rim.iter().map(|&c| at(c)).collect() } else { Vec::new() },
            fill: if let Outcome::Filled(fill) = &outcome { fill.facets.iter().map(|t| t.map(at)).collect() } else { Vec::new() },
            outcome,
        })
        .collect();
    rows.sort_by(|a, b| b.size.total_cmp(&a.size));
    Ok(rows)
}

/// Starts looking for the holes when the mesh or the tolerance is another one, on a thread of its
/// own: a scan can have millions of triangles.
fn search(app: &SolveApp, name: Option<&str>, form: &mut FillForm) -> Result<(), String> {
    let stop = |form: &mut FillForm| {
        if let Some(old) = form.survey.take() {
            old.search.progress.cancel();
        }
    };
    let Some(name) = name else {
        // The holes picked are those of the mesh that was there.
        form.picked.clear();
        form.hovered = None;
        stop(form);
        return Ok(());
    };
    let of = (app.session.revision, name.to_owned());
    let tolerance = crate::length_input::eval(&app.session.doc, &form.tolerance, Measure::Length).map_err(|e| e.to_string())?;
    if form.survey.as_ref().is_some_and(|s| s.of == of && s.tolerance == tolerance) {
        return Ok(());
    }
    // Another tolerance leaves the holes and their order as they were.
    if form.survey.as_ref().is_some_and(|s| s.of != of) {
        form.picked.clear();
    }
    stop(form);
    let (mesh, frame) = solidcraft_engine::mesh_to_fill(&app.session, name).map_err(|e| e.to_string())?;
    let search = Arc::new(Search::default());
    let ends = Arc::new(EndsSearch(search.progress.clone()));
    form.survey = Some(Survey { of, tolerance, search: search.clone(), _ends: ends });
    let look = move |search: &Search| {
        let found = progress::watch(search.progress.clone(), || survey(&mesh, &frame, tolerance));
        *search.found.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(found));
    };
    let (there, look) = (search.clone(), Arc::new(look));
    let work = look.clone();
    // The web, and a system out of threads, look for them here.
    if cfg!(any(target_arch = "wasm32", test)) || crate::worker::spawn("mesh holes", move || work(&there)).is_err() {
        look(&search);
    }
    Ok(())
}

fn why(app: &SolveApp, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Refused(NoFill::Off(off)) => {
            // Never as nought: the rim is off by more than the tolerance.
            let shown = crate::prefs::show_mm(app, *off, 1);
            let rounded_away = !shown.chars().any(|c| ('1'..='9').contains(&c));
            tr!("mesh_fill.off", distance = &if rounded_away { crate::length_input::precise(&app.session.doc, *off) } else { shown })
        }
        Outcome::Refused(NoFill::Rim(RimFault::Branched)) => tr!("mesh_fill.branched").to_owned(),
        Outcome::Refused(NoFill::Rim(RimFault::Wound)) => tr!("mesh_fill.wound").to_owned(),
        Outcome::Refused(NoFill::NoArea) => tr!("mesh_fill.crack").to_owned(),
        Outcome::Refused(NoFill::InTheWay) => tr!("mesh_fill.in_the_way").to_owned(),
        Outcome::Refused(NoFill::Crossed) => tr!("mesh_fill.crossed").to_owned(),
        Outcome::TooLong => tr!("mesh_fill.too_long").to_owned(),
        Outcome::Filled(_) | Outcome::NotAsked => tr!("mesh_fill.stays_open").to_owned(),
    }
}

pub(crate) fn fields(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) {
    let name = body(d).map(str::to_owned);
    let Kind::MeshFillHoles(form) = &mut d.kind else { return };
    let _ = host.show(settings(form));
    if let Err(problem) = search(app, name.as_deref(), form) {
        host.show([Field::warning("mesh_fill_problem", &problem)]);
        return;
    }
    let Some(state) = &form.survey else { return };
    let Some(found) = state.search.found() else {
        host.show([Field::hint("mesh_fill_searching", tr!("mesh_fill.searching"))]);
        host.request_frame_after(std::time::Duration::from_millis(50));
        return;
    };
    let rows = match &*found {
        Ok(rows) if rows.is_empty() => {
            host.show([Field::hint("mesh_fill_none", tr!("mesh_fill.none"))]);
            return;
        }
        Ok(rows) => rows,
        Err(problem) => {
            host.show([Field::warning("mesh_fill_problem", problem)]);
            return;
        }
    };
    let count = rows.iter().filter(|row| closes(form, row)).count();
    let summary = tr!("mesh_fill.summary", closed = &count.to_string(), holes = &rows.len().to_string());
    let listed: Vec<Readout> = rows
        .iter()
        .take(LISTED)
        .enumerate()
        .map(|(i, row)| {
            let size = crate::prefs::show_mm(app, row.size, 1);
            // Those that will be closed are lit up in the list, as in the view.
            let value = if closes(form, row) { String::new() } else { why(app, &open_as(form, row)) };
            let name = tr!("mesh_fill.hole", number = &(i + 1).to_string(), edges = &row.edges.to_string(), size = &size);
            Readout {
                key: format!("hole_{}", i + 1),
                copy_text: String::new(),
                name,
                value,
                secondary: None,
                selected: Some(closes(form, row)),
                copy: false,
                flagged: false,
            }
        })
        .collect();
    let (mut chosen, mut hovered) = (None, None);
    let list = Accessory::Readouts {
        namespace: "mesh_fill",
        secondary_label: None,
        wrapped: true,
        rows: listed,
        chosen: &mut chosen,
        hovered: &mut hovered,
    };
    host.show([Field::hint("mesh_fill_summary", &summary).with_help(tr!("mesh_fill.list_tip")), Field::accessory("mesh_fill_holes", list)]);
    if rows.len() > LISTED {
        let more = tr!("mesh_fill.more", count = &(rows.len() - LISTED).to_string());
        host.show([Field::hint("mesh_fill_more", &more)]);
    }
    form.hovered = hovered.and_then(|i| rows.get(i)).map(|row| row.index);
    if let Some(row) = chosen.and_then(|i| rows.get(i)).filter(|row| row.closable()) {
        toggle(form, rows, row.index);
    }
}

/// Closes the hole or leaves it open; from here on the holes are the picked ones.
fn toggle(form: &mut FillForm, rows: &[Row], index: usize) {
    if form.mode == 0 {
        form.picked = rows.iter().filter(|row| closes(form, row)).map(|row| row.index).collect();
        form.mode = 1;
    }
    if !form.picked.remove(&index) {
        form.picked.insert(index);
    }
}

fn settings(form: &mut FillForm) -> Vec<Field<'_>> {
    let every = form.mode == 0;
    vec![
        Field::segments("mesh_fill_mode", tr!("mesh_fill.close"), &mut form.mode, &MODES, &["mesh_fill:every", "mesh_fill:picked"]),
        // It stays when holes are picked, so that the list doesn't move under the pointer at the first click.
        Field::text("max_edges", tr!("mesh_fill.max_edges"), &mut form.max_edges, "").with_help(tr!("mesh_fill.max_edges_tip")).enabled(every),
        Field::expr("tolerance", tr!("mesh_fill.tolerance"), &mut form.tolerance, "").with_help(tr!("mesh_fill.tolerance_tip")),
    ]
}

/// The window's fields, checked against the command's parameters (`tools::REGISTRATIONS`).
pub(crate) fn registration() -> Result<Registration, String> {
    let command = "mesh.fill_holes";
    let boundary = NodeId::new(command).map_err(|e| format!("{command}: {e}"))?;
    let id = |name: &str| boundary.child(name).map_err(|e| format!("{command}: {name}: {e}"));
    let mut modes = Vec::new();
    for (mode, name) in ["every", "picked"].into_iter().enumerate() {
        let pick = GeometryPick {
            label: "Mesh body",
            prompt: "",
            help: "",
            active: true,
            filled: false,
            available: true,
            clearable: false,
            expanded: None,
            chain: None,
            listed: None,
            colour: None,
        };
        let mut form = FillForm { mode, max_edges: MAX_EDGES.to_string(), tolerance: "0.1 mm".into(), ..FillForm::default() };
        let visit = Visit::new(boundary.clone())
            .batch(&[Field::accessory("body", Accessory::GeometryPick(&pick, &mut PickOutcome::default()))])?
            .batch(&settings(&mut form))?;
        let mut inputs = vec![
            Input { parameter: Some("body"), route: Route::Pick(id("body")?) },
            Input { parameter: None, route: Route::Panel(id("mesh_fill_mode")?) },
            Input {
                parameter: Some("tolerance"),
                route: Route::NonSpatial { field: id("tolerance")?, reason: "a limit the holes are checked against, no place in the view" },
            },
        ];
        if mode == 0 {
            inputs.push(Input { parameter: Some("max_edges"), route: Route::Panel(id("max_edges")?) });
        } else {
            inputs.push(Input { parameter: Some("max_edges"), route: Route::System { reason: "not for holes that are picked" } });
            inputs.push(Input { parameter: None, route: Route::Panel(id("max_edges")?) });
        }
        for (parameter, reason) in [
            ("holes[].at[]", "the middle of a hole picked in the list, or left out for every flat one"),
            ("name", "the feature's name, given in the timeline"),
            ("participants", "the mesh body is the only one it reads"),
            ("participants[]", "the mesh body is the only one it reads"),
        ] {
            inputs.push(Input { parameter: Some(parameter), route: Route::System { reason } });
        }
        modes.push(visit.finish(id(name)?, &inputs, None)?);
    }
    Ok(Registration::Interactive { command, boundary, modes, inventory: None })
}

/// The rims of the holes, and the triangles that will close them.
pub(crate) fn overlay(painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let Kind::MeshFillHoles(form) = &d.kind else { return };
    let found = form.survey.as_ref().and_then(|s| s.search.found());
    let Some(Ok(rows)) = found.as_deref() else { return };
    let t = Tokens::get();
    let mut budget = DRAWN;
    for row in rows {
        budget = budget.saturating_sub(row.rim.len().saturating_mul(4));
        if budget == 0 {
            break;
        }
        let hovered = form.hovered == Some(row.index);
        let closes = closes(form, row);
        if closes {
            let mut mesh = egui::Mesh::default();
            let colour = t.accent.gamma_multiply(if hovered { 0.75 } else { 0.5 });
            for corners in &row.fill {
                let [Some(a), Some(b), Some(c)] = corners.map(|p| proj.to_screen(p)) else { continue };
                let first = mesh.vertices.len() as u32;
                for p in [a, b, c] {
                    mesh.colored_vertex(p, colour);
                }
                mesh.add_triangle(first, first + 1, first + 2);
            }
            painter.add(mesh);
        }
        let points: Option<Vec<egui::Pos2>> = row.rim.iter().map(|&p| proj.to_screen(p)).collect();
        if let Some(points) = points.filter(|points| points.iter().all(|p| p.x.is_finite() && p.y.is_finite())) {
            let stroke = egui::Stroke::new(if hovered { 3.5 } else { 1.75 }, if closes { t.accent } else { t.warning });
            // Side by side, not as one outline: seen edge-on, its corners would be drawn as long spikes.
            for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
                painter.line_segment([a, b], stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_engine::doc::{FeatureKind, MeshData};

    use super::*;
    use crate::scenario::Harness;

    /// A window over a 20 mm cube mesh "Scan" whose top lacks its middle, 8 x 8 mm, and whose
    /// underside lacks a 4 x 4 mm piece, the corners of which lie `lift` below and above it in turn.
    fn scan(lift: f64) -> Harness {
        let ring = |z: f64, half: f64, lift: f64| {
            let (lo, hi) = (10. - half, 10. + half);
            [[0., 0., z], [20., 0., z], [20., 20., z], [0., 20., z], [lo, lo, z + lift], [hi, lo, z - lift], [hi, hi, z + lift], [lo, hi, z - lift]]
        };
        let positions: Vec<f64> = ring(0., 2., lift).into_iter().chain(ring(20., 4., 0.)).flatten().collect();
        let mut triangles: Vec<u32> = Vec::new();
        for i in 0..4 {
            let j = (i + 1) % 4;
            triangles.extend([i, 4 + j, j, i, 4 + i, 4 + j]);
            triangles.extend([8 + i, 8 + j, 12 + j, 8 + i, 12 + j, 12 + i]);
            triangles.extend([i, j, 8 + j, i, 8 + j, 8 + i]);
        }
        let mesh = MeshData {
            name: "Scan".into(),
            positions: positions.into(),
            triangles: triangles.into(),
            color: None,
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
        };
        let mut h = Harness::new();
        h.app.session.doc_mut().add_feature(FeatureKind::MeshImport { file: "scan.stl".into(), meshes: vec![mesh] }, None).unwrap();
        h.app.session.refresh();
        h.app.session.selection = vec![Sel::Body { name: "Scan".into() }];
        h.app.start("mesh.fill_holes");
        h.frames(3);
        h
    }

    fn form(h: &Harness) -> &FillForm {
        let Kind::MeshFillHoles(form) = &h.app.dialog.as_ref().unwrap().kind else { panic!("the Fill Holes window is open") };
        form
    }

    /// Each listed hole's size, and whether it will be closed.
    fn listed(h: &Harness) -> Vec<(f64, bool)> {
        let form = form(h);
        let found = form.survey.as_ref().unwrap().search.found().unwrap();
        found.as_ref().as_ref().unwrap().iter().map(|row| (row.size, closes(form, row))).collect()
    }

    fn press(h: &mut Harness, name: &str) {
        h.step(&json!({"click": {"handle": name}})).unwrap();
        h.frames(2);
    }

    #[test]
    fn a_click_in_the_list_leaves_a_hole_open_and_ok_closes_the_rest() {
        let mut h = scan(0.);
        let sizes = listed(&h);
        assert!(sizes.len() == 2 && sizes[0].0 > sizes[1].0 && sizes.iter().all(|row| row.1), "largest first, all closed: {sizes:?}");
        let place = || crate::scenario::rect_of("dialog:list:hole_1").unwrap();
        let before = place();
        press(&mut h, "dialog:list:hole_1");
        assert_eq!(place(), before, "the list stays where it is");
        assert_eq!(form(&h).mode, 1, "from here on the holes are the picked ones");
        assert_eq!(listed(&h).iter().map(|row| row.1).collect::<Vec<_>>(), [false, true]);
        press(&mut h, "dialog:ok");
        assert!(h.app.dialog.is_none());
        let state = h.app.session.model.state();
        assert_eq!(state.body("Scan").unwrap().body.triangle_mesh().unwrap().1.len(), 24);
        assert_eq!(state.body("Scan Filled").unwrap().body.triangle_mesh().unwrap().1.len(), 26, "one hole, two triangles");
        assert!(!state.body("Scan Filled").unwrap().body.is_closed_mesh());
    }

    #[test]
    fn a_hole_that_is_not_flat_cannot_be_picked_until_the_tolerance_allows_it() {
        let mut h = scan(0.5);
        assert_eq!(listed(&h).iter().map(|row| row.1).collect::<Vec<_>>(), [true, false]);
        press(&mut h, "dialog:list:hole_2");
        assert_eq!((form(&h).mode, listed(&h)[1].1), (0, false));
        let Kind::MeshFillHoles(form) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the Fill Holes window is open") };
        form.tolerance = "0.6 mm".into();
        h.frames(2);
        assert!(listed(&h).iter().all(|row| row.1));
        press(&mut h, "dialog:ok");
        assert!(h.app.session.model.state().body("Scan Filled").unwrap().body.is_closed_mesh());
    }

    #[test]
    fn a_hole_over_the_edge_limit_says_so_and_one_left_open_by_a_click_does_not() {
        let mut h = scan(0.);
        let said = |h: &Harness| {
            let form = form(h);
            let found = form.survey.as_ref().unwrap().search.found().unwrap();
            why(&h.app, &open_as(form, &found.as_ref().as_ref().unwrap()[0]))
        };
        let Kind::MeshFillHoles(form) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the Fill Holes window is open") };
        form.max_edges = "3".into();
        h.frames(2);
        assert!(listed(&h).iter().all(|row| !row.1), "both have four edges");
        assert_eq!(said(&h), tr!("mesh_fill.too_long"));
        let mut h = scan(0.);
        press(&mut h, "dialog:list:hole_1");
        assert_eq!(said(&h), tr!("mesh_fill.stays_open"));
    }

    #[test]
    fn without_a_mesh_the_picks_go_and_a_closed_window_ends_its_search() {
        let mut h = scan(0.);
        press(&mut h, "dialog:list:hole_1");
        assert_eq!(form(&h).picked.len(), 1);
        let progress = form(&h).survey.as_ref().unwrap().search.progress.clone();
        let copy = h.app.dialog.clone().unwrap();
        drop(copy);
        assert!(!progress.is_cancelled(), "a copy of the window that goes ends nothing");
        let mesh = h.app.dialog.as_mut().unwrap().inputs[0].items.pop().unwrap();
        h.frames(2);
        assert!(form(&h).survey.is_none() && form(&h).picked.is_empty());
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(mesh);
        h.frames(2);
        assert_eq!(form(&h).mode, 1);
        assert!(listed(&h).iter().all(|row| !row.1), "nothing is picked for the mesh that comes next");
        let progress = form(&h).survey.as_ref().unwrap().search.progress.clone();
        h.app.dialog = None;
        assert!(progress.is_cancelled());
    }

    #[test]
    fn nothing_picked_and_a_limit_that_is_no_number_are_refused() {
        let mut h = scan(0.);
        press(&mut h, "dialog:list:hole_1");
        press(&mut h, "dialog:list:hole_2");
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(command(d, form(&h)).unwrap_err(), tr!("mesh_fill.err_none_picked"));
        for wrong in ["2", "-1", "many", ""] {
            let form = FillForm { max_edges: wrong.into(), mode: 0, ..form(&h).clone() };
            assert_eq!(command(d, &form).unwrap_err(), tr!("mesh_fill.err_max_edges"), "{wrong}");
        }
    }
}
