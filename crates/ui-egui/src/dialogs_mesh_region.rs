//! The Remove Region window (`mesh.remove_region`): a mesh body and a box round what to take out
//! of it. The triangles that go and the flat fill that replaces them are drawn before OK.

use std::sync::{Arc, Mutex, PoisonError};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as Measure;
use solidcraft_engine::doc::{apply_point, progress};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_mesh_fill::EndsSearch;
use crate::selection::{BODIES, SelInput};
use crate::tool_form::Field;
use crate::viewport::Proj;

/// The most triangles drawn of those that go.
const DRAWN: usize = 20_000;

/// What the window holds.
#[derive(Clone, Debug, Default)]
pub struct RegionForm {
    pub(crate) tolerance: String,
    survey: Option<Survey>,
}

/// What the step will do to one mesh with one region and tolerance, or the search for it.
#[derive(Clone, Debug)]
struct Survey {
    /// The design's state, the mesh body and the region's body.
    of: (u64, String, String),
    tolerance: f64,
    search: Arc<Search>,
    /// Ends the search when the window closes.
    _ends: Arc<EndsSearch>,
}

#[derive(Debug, Default)]
struct Search {
    progress: Arc<progress::Progress>,
    found: Mutex<Option<Arc<Result<Found, String>>>>,
}

impl Search {
    fn found(&self) -> Option<Arc<Result<Found, String>>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// What will happen, in the design's coordinates.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    removed: usize,
    openings: usize,
    /// The triangles that go, as many as are drawn.
    gone: Vec<[Vec3; 3]>,
    rims: Vec<Vec<Vec3>>,
    fill: Vec<[Vec3; 3]>,
}

pub(crate) fn start(app: &solidcraft_engine::Session) -> Dialog {
    let form = RegionForm { tolerance: crate::length_input::model(&app.doc, 0.1), survey: None };
    let inputs = vec![SelInput::new("Mesh body", BODIES, false), SelInput::new("Region", BODIES, false)];
    Dialog::new(Kind::MeshRemoveRegion(Box::new(form)), inputs)
}

fn body(d: &Dialog, input: usize) -> Option<&str> {
    match d.inputs.get(input)?.items.first()? {
        Sel::Body { name } => Some(name),
        _ => None,
    }
}

/// What OK runs.
pub(crate) fn command(d: &Dialog, form: &RegionForm) -> Result<(&'static str, Value), String> {
    let mesh = body(d, 0).ok_or_else(|| tr!("mesh_region.err_body").to_owned())?;
    let inside = body(d, 1).ok_or_else(|| tr!("mesh_region.err_inside").to_owned())?;
    Ok(("mesh.remove_region", json!({ "body": mesh, "inside": inside, "tolerance": form.tolerance })))
}

fn survey(region: &solidcraft_engine::MeshRegion, tolerance: f64) -> Result<Found, String> {
    let plan = region.plan(tolerance).map_err(|e| e.to_string())?;
    let (positions, triangles) = region.mesh.triangle_mesh().unwrap_or_default();
    let at = |corner: u32| positions.get(corner as usize).map_or(Vec3::ZERO, |p| apply_point(&region.frame, *p));
    Ok(Found {
        removed: plan.removed,
        openings: plan.filled.len(),
        gone: triangles.iter().enumerate().filter(|(i, _)| plan.takes(*i)).take(DRAWN).map(|(_, t)| t.map(at)).collect(),
        rims: plan.filled.iter().map(|(hole, _)| hole.rim.iter().map(|&c| at(c)).collect()).collect(),
        fill: plan.filled.iter().flat_map(|(_, fill)| &fill.facets).map(|t| t.map(at)).collect(),
    })
}

/// Starts working out the step when a body or the tolerance is another one, on a thread of its
/// own: a scan can have millions of triangles.
fn search(app: &SolveApp, bodies: Option<(String, String)>, form: &mut RegionForm) -> Result<(), String> {
    let stop = |form: &mut RegionForm| {
        if let Some(old) = form.survey.take() {
            old.search.progress.cancel();
        }
    };
    let Some((mesh, inside)) = bodies else {
        stop(form);
        return Ok(());
    };
    let tolerance = crate::length_input::eval(&app.session.doc, &form.tolerance, Measure::Length).map_err(|e| e.to_string())?;
    let of = (app.session.revision, mesh, inside);
    if form.survey.as_ref().is_some_and(|s| s.of == of && s.tolerance == tolerance) {
        return Ok(());
    }
    stop(form);
    let region = solidcraft_engine::mesh_region(&app.session, &of.1, &of.2).map_err(|e| e.to_string())?;
    let search = Arc::new(Search::default());
    let ends = Arc::new(EndsSearch(search.progress.clone()));
    form.survey = Some(Survey { of, tolerance, search: search.clone(), _ends: ends });
    let look = Arc::new(move |search: &Search| {
        let found = progress::watch(search.progress.clone(), || survey(&region, tolerance));
        *search.found.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(found));
    });
    let (there, work) = (search.clone(), look.clone());
    // The web, and a system out of threads, work it out here.
    if cfg!(any(target_arch = "wasm32", test)) || crate::worker::spawn("mesh region", move || work(&there)).is_err() {
        look(&search);
    }
    Ok(())
}

pub(crate) fn fields(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) {
    let bodies = body(d, 0).map(str::to_owned).zip(body(d, 1).map(str::to_owned));
    let Kind::MeshRemoveRegion(form) = &mut d.kind else { return };
    let _ = host.show(settings(form));
    if bodies.is_none() {
        host.show([Field::hint("mesh_region_how", tr!("mesh_region.how"))]);
    }
    if let Err(problem) = search(app, bodies, form) {
        host.show([Field::warning("mesh_region_problem", &problem)]);
        return;
    }
    let Some(state) = &form.survey else { return };
    match state.search.found().as_deref() {
        None => {
            host.show([Field::hint("mesh_region_searching", tr!("mesh_region.searching"))]);
            host.request_frame_after(std::time::Duration::from_millis(50));
        }
        Some(Ok(found)) => {
            let summary = tr!("mesh_region.summary", count = &found.removed.to_string(), openings = &found.openings.to_string());
            host.show([Field::hint("mesh_region_summary", &summary)]);
        }
        Some(Err(problem)) => {
            host.show([Field::warning("mesh_region_problem", problem)]);
        }
    }
}

fn settings(form: &mut RegionForm) -> Vec<Field<'_>> {
    vec![Field::expr("tolerance", tr!("mesh_fill.tolerance"), &mut form.tolerance, "").with_help(tr!("mesh_fill.tolerance_tip"))]
}

/// The window's fields, checked against the command's parameters (`tools::REGISTRATIONS`).
pub(crate) fn registration() -> Result<Registration, String> {
    let command = "mesh.remove_region";
    let boundary = NodeId::new(command).map_err(|e| format!("{command}: {e}"))?;
    let id = |name: &str| boundary.child(name).map_err(|e| format!("{command}: {name}: {e}"));
    let pick = |label: &'static str| GeometryPick {
        label,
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
    let (mesh, region) = (pick("Mesh body"), pick("Region"));
    let mut form = RegionForm { tolerance: "0.1 mm".into(), survey: None };
    let visit = Visit::new(boundary.clone())
        .batch(&[Field::accessory("body", Accessory::GeometryPick(&mesh, &mut PickOutcome::default()))])?
        .batch(&[Field::accessory("inside", Accessory::GeometryPick(&region, &mut PickOutcome::default()))])?
        .batch(&settings(&mut form))?;
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    let inputs = [
        Input { parameter: Some("body"), route: Route::Pick(id("body")?) },
        Input { parameter: Some("inside"), route: Route::Pick(id("inside")?) },
        Input {
            parameter: Some("tolerance"),
            route: Route::NonSpatial { field: id("tolerance")?, reason: "a limit the opening is checked against, no place in the view" },
        },
        system("name", "the feature's name, given in the timeline"),
        system("participants", "the two picked bodies are the only ones it reads"),
        system("participants[]", "the two picked bodies are the only ones it reads"),
    ];
    let modes = vec![visit.finish(id("region")?, &inputs, None)?];
    Ok(Registration::Interactive { command, boundary, modes, inventory: None })
}

/// The triangles that go, and those that will close the opening.
pub(crate) fn overlay(painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let Kind::MeshRemoveRegion(form) = &d.kind else { return };
    let found = form.survey.as_ref().and_then(|s| s.search.found());
    let Some(Ok(found)) = found.as_deref() else { return };
    let t = Tokens::get();
    let paint = |triangles: &[[Vec3; 3]], colour: egui::Color32| {
        let mut mesh = egui::Mesh::default();
        for corners in triangles.iter().take(DRAWN) {
            let [Some(a), Some(b), Some(c)] = corners.map(|p| proj.to_screen(p)) else { continue };
            let first = mesh.vertices.len() as u32;
            for p in [a, b, c] {
                mesh.colored_vertex(p, colour);
            }
            mesh.add_triangle(first, first + 1, first + 2);
        }
        painter.add(mesh);
    };
    paint(&found.fill, t.accent.gamma_multiply(0.5));
    paint(&found.gone, t.warning.gamma_multiply(0.25));
    for rim in &found.rims {
        let points: Option<Vec<egui::Pos2>> = rim.iter().take(DRAWN).map(|&p| proj.to_screen(p)).collect();
        let Some(points) = points.filter(|points| points.iter().all(|p| p.x.is_finite() && p.y.is_finite())) else { continue };
        // Side by side, not as one outline: seen edge-on, its corners would be drawn as long spikes.
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
            painter.line_segment([a, b], egui::Stroke::new(1.75, t.accent));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    /// A 40 x 24 x 10 mm block "Scan" on a grid of 2 mm with a 6 x 6 x 2 mm pad on its top, and a
    /// box round the pad from `bottom` on.
    fn scan(bottom: f64) -> Harness {
        let mut h = Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-mesh-region-{}-{}", std::process::id(), bottom));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scan.stl");
        h.app.run("solid.box", json!({"length": 40, "width": 24, "height": 10, "body_name": "Block"})).unwrap();
        h.app
            .run("solid.box", json!({"length": 6, "width": 6, "height": 2, "corner": [17, 9, 10], "body_name": "Pad", "operation": "join"}))
            .unwrap();
        h.app.run("file.save_mesh", json!({"path": path})).unwrap();
        let mut h = Harness::new();
        h.app.run("file.insert_mesh", json!({"path": path, "name": "Scan"})).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        h.app.session.active_component = 0;
        h.app.session.active_occurrence_path = None;
        h.app.run("solid.box", json!({"length": 8, "width": 8, "height": 4, "corner": [16, 8, bottom], "body_name": "Region"})).unwrap();
        h
    }

    fn open(h: &mut Harness) -> String {
        let scan = h.app.session.model.state().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone();
        h.app.start("mesh.remove_region");
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: scan.clone() }];
        d.inputs[1].items = vec![Sel::Body { name: "Region".into() }];
        h.frames(3);
        scan
    }

    fn found(h: &Harness) -> Result<Found, String> {
        let Kind::MeshRemoveRegion(form) = &h.app.dialog.as_ref().unwrap().kind else { panic!("the Remove Region window is open") };
        let found = form.survey.as_ref().unwrap().search.found().unwrap();
        (*found).clone()
    }

    #[test]
    fn the_window_shows_what_goes_and_ok_makes_the_copy() {
        let mut h = scan(10.5);
        let name = open(&mut h);
        let will = found(&h).unwrap();
        assert_eq!((will.openings, will.gone.len(), will.rims.len()), (1, will.removed, 1));
        assert!(will.gone.iter().all(|t| t.iter().any(|p| p.z > 11.) && t.iter().all(|p| p.z > 9.999)), "the pad's top and walls");
        assert_eq!(will.fill.len(), will.rims[0].len() - 2);
        assert!(will.fill.iter().flatten().all(|p| (p.z - 10.).abs() < 1e-4), "level with the top");
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none());
        let state = h.app.session.model.state();
        assert!(state.body(&format!("{name} Cleaned")).unwrap().body.is_closed_mesh());
        assert!(state.body(&name).is_some() && state.body("Region").is_some());
    }

    #[test]
    fn a_region_beside_the_scan_is_explained_before_ok() {
        let mut h = scan(60.);
        open(&mut h);
        let why = found(&h).unwrap_err();
        assert!(why.contains("no triangle of the mesh is inside"), "{why}");
    }
}
