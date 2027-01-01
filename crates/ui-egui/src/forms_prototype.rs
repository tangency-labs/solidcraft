//! Opt-in local Forms editing experiment, inside SolidCraft's normal viewport shell.
use crate::gpu::GpuScene;
use crate::{SolveApp, viewport::Proj};
use egui::{Pos2, Stroke};
use serde_json::json;
use solidcraft_engine::forms_prototype::{FormTargetSpace, FormTransformStamp};
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_theme::Tokens;
use solidcraft_viewport::Camera;
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
#[cfg(any(target_arch = "wasm32", test))]
mod browser_transform;
mod cage;
mod cage_check;
mod combine_preview;
mod context;
mod controls;
mod curves;
mod diagnostics;
mod extrusion;
pub mod face_pick;
mod face_press;
mod finish;
mod interchange;
mod live_cad;
mod panel;
mod point_snap;
#[cfg(not(target_arch = "wasm32"))]
mod region_geometry;
mod selection;
mod soft_selection;
mod surface;
mod tool_panel;
mod tools;
pub(crate) use tools::{can_undo_insert_point, undo_insert_point};
mod transform_feedback;
mod transform_job;
mod translation_snap;
#[cfg(target_arch = "wasm32")]
pub use browser_transform::{BrowserTransformHost, BrowserTransformOutcome};
#[cfg(target_arch = "wasm32")]
pub use combine_preview::{BrowserPreview, BrowserPreviewHost, BrowserPreviewOutcome};
#[cfg(target_arch = "wasm32")]
pub use diagnostics::{BrowserCheckHost, BrowserCheckOutcome};
pub(crate) use interchange::pick as pick_blend;
use surface::Element;

#[derive(Clone, Copy, Default, PartialEq)]
enum Pick {
    #[default]
    All,
    Vertex,
    Edge,
    Face,
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Axis {
    #[default]
    View,
    X,
    Y,
    Z,
}
const WORLD_AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
impl Axis {
    fn vector(self, axes: [Vec3; 3]) -> Option<Vec3> {
        match self {
            Self::View => None,
            Self::X => Some(axes[0]),
            Self::Y => Some(axes[1]),
            Self::Z => Some(axes[2]),
        }
    }
}

struct Drag {
    indices: Vec<usize>,
    points: Vec<Vec3>,
    start: Pos2,
    proj: Proj,
    anchor: Vec3,
    axis: Axis,
    constraint_axes: [Vec3; 3],
    moved: bool,
    /// A gizmo drag's pointer has left where it pressed, though a snap may still hold its
    /// change at none (`moved` is false until a change is applied).
    pulled: bool,
    authored: bool,
    source: TransformSource,
    job_source: Option<FormTransformStamp>,
    basis: [Vec3; 3],
    scale: bool,
    length: f64,
    control: bool,
    weights: Vec<f64>,
    influence: std::collections::BTreeMap<usize, f64>,
    extrude: bool,
    toggle: Option<Element>,
    snap: Option<translation_snap::Gesture>,
    point_snap: Option<point_snap::Gesture>,
    scale_step: Option<f64>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct TransformSource {
    document: u64,
    authoring: u64,
    form: (u64, u64),
}
impl TransformSource {
    fn current(app: &SolveApp) -> Option<Self> {
        Some(Self {
            document: app.session.uid,
            authoring: app.session.authoring_revision(),
            form: app.session.forms_prototype.as_ref()?.source_revision(),
        })
    }
}
impl Drag {
    fn record_move(&mut self, source: Option<TransformSource>) {
        self.moved = true;
        if let Some(source) = source {
            self.authored |= self.source.form != source.form;
            self.source = source;
        }
    }
}
struct RepairEntry {
    feature: u64,
    done: std::sync::mpsc::Receiver<Result<solidcraft_engine::ComputedCommands, String>>,
}

pub struct State {
    repair_offer: Option<(u64, String)>,
    repair_entry: Option<RepairEntry>,
    cage_check: cage_check::State,
    combination: combine_preview::State,
    show_combination: bool,
    context: context::State,
    /// The section cut the view shows, taken once a frame ([`view_pre`]): picks stay on its kept side.
    section: Vec<solidcraft_engine::SectionPlane>,
    /// The last frame a dialog was open over the Form in ([`dialog_had_keys`]).
    dialog_frame: Option<u64>,
    curves: curves::State,
    diagnostics: diagnostics::State,
    extrusion: extrusion::State,
    #[cfg(not(target_arch = "wasm32"))]
    face_press: face_press::State,
    transform_job: transform_job::State,
    feedback: Option<transform_feedback::Feedback>,
    other_preview: Option<u64>,
    matching_preview: bool,
    /// Make Symmetric is picking its mirror face: an isolated Form shows the design meanwhile.
    mirror_face_pick: bool,
    selected: BTreeSet<usize>,
    elements: BTreeSet<Element>,
    selection: selection::State,
    soft: soft_selection::State,
    region: Option<selection::RegionDrag>,
    region_jobs: selection::RegionJobs,
    translation_snap: translation_snap::State,
    point_snap: point_snap::State,
    hover: Option<Element>,
    pick: Pick,
    axis: Axis,
    drag: Option<Drag>,
    gizmo_drag: Option<Drag>,
    /// Whether the last frame edited the control cage ([`cage::on`]).
    cage_shown: bool,
    /// The cage as drawn and its index ([`cage::drawn`]), by the shape it was made for.
    cage_mesh: std::sync::Mutex<Option<(u64, Arc<cage::Drawn>)>>,
    points: bool,
    primitive: usize,
    wire: bool,
    orientation: usize,
    scale: bool,
    pivot: Option<Vec3>,
    setting_pivot: bool,
    controls: controls::Fields,
    pending: Option<finish::Pending>,
    /// Finish pressed in the header: started on the next frame, which has the window context.
    finish_requested: bool,
    /// Check Form CAD pressed in the header: started on the next frame, which has the window context.
    check_requested: bool,
    /// Whether the card's More section starts open (tests that reach into it).
    pub(crate) more_open_by_default: bool,
    /// The options card as last laid out (before this frame's shell is drawn): the view ends at
    /// its left edge, so cage points, tools and the gizmo never paint over it.
    card: Option<egui::Rect>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    finish_worker_gate: std::sync::Arc<std::sync::atomic::AtomicBool>,
    interchange: Option<interchange::Pending>,
    blend_surface: Option<bool>,
    live: live_cad::State,
    tools: tools::State,
    tool_panel: Option<tool_panel::State>,
    /// Bumped when what the main view draws for the Form changed without its key seeing it (a
    /// live CAD mesh, a combined preview, another tab shown meanwhile): the scene is sent again.
    scene_serial: u64,
    /// Logical ID, evaluated world point and screen position from the same paint.
    pub(crate) projected: Vec<(usize, Vec3, Pos2)>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            repair_offer: None,
            repair_entry: None,
            cage_check: Default::default(),
            combination: Default::default(),
            show_combination: true,
            context: Default::default(),
            section: Vec::new(),
            dialog_frame: None,
            curves: Default::default(),
            diagnostics: Default::default(),
            extrusion: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            face_press: Default::default(),
            transform_job: Default::default(),
            feedback: None,
            other_preview: None,
            matching_preview: false,
            mirror_face_pick: false,
            selected: BTreeSet::new(),
            elements: BTreeSet::new(),
            selection: Default::default(),
            soft: Default::default(),
            region: None,
            region_jobs: Default::default(),
            translation_snap: Default::default(),
            point_snap: Default::default(),
            hover: None,
            pick: Pick::All,
            axis: Axis::View,
            drag: None,
            gizmo_drag: None,
            cage_shown: false,
            cage_mesh: Default::default(),
            points: true,
            primitive: 0,
            wire: false,
            orientation: 0,
            scale: false,
            pivot: None,
            setting_pivot: false,
            controls: Default::default(),
            pending: None,
            finish_requested: false,
            check_requested: false,
            more_open_by_default: false,
            card: None,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            finish_worker_gate: Default::default(),
            interchange: None,
            blend_surface: None,
            live: Default::default(),
            tools: Default::default(),
            tool_panel: None,
            scene_serial: 0,
            projected: Vec::new(),
        }
    }
}

/// Whether a Form is waiting on work it started (a preview, a fit, an exchange, a tool, a support
/// to reattach): Finish waits for it.
pub(super) fn finish_waits(app: &SolveApp) -> bool {
    app.forms_prototype.pending.is_some()
        || app.forms_prototype.interchange.is_some()
        || tool_panel::active(app)
        || extrusion::active(app)
        || transform_job::active(app)
        || app.session.forms_prototype.as_ref().is_some_and(|f| f.repair.is_some())
}

/// Cancel Form: the Form is dropped with whatever it was waiting on; the design is unchanged.
pub(super) fn cancel_form(app: &mut SolveApp) {
    app.forms_prototype.pending = None;
    app.forms_prototype.interchange = None;
    app.forms_prototype.tool_panel = None;
    app.forms_prototype.finish_requested = false;
    run(app, "form.prototype.close", json!({}));
}

/// A FORM tab button pressed while a Form is open (`environment::Form`): Finish and Cancel, and
/// the cage tools, which are the Form panel's own. `false` for any other command.
pub(crate) fn start_from_header(app: &mut SolveApp, id: &str) -> bool {
    if app.session.forms_prototype.is_none() {
        return false;
    }
    match id {
        "form.prototype.commit" => {
            if !finish_waits(app) {
                app.forms_prototype.finish_requested = true;
            }
        }
        "form.prototype.close" => cancel_form(app),
        "form.prototype.insert_edge" | "form.prototype.insert_points" => {
            if !finish_waits(app) {
                tools::toggle_insert(app, id == "form.prototype.insert_points");
            }
        }
        "form.prototype.weld" => tool_panel::start(app, tool_panel::Mode::Weld),
        "form.prototype.unweld" => tool_panel::start(app, tool_panel::Mode::Unweld),
        "form.prototype.make_symmetric" => tool_panel::start(app, tool_panel::Mode::MakeSymmetric),
        "form.prototype.validate" => app.forms_prototype.check_requested = true,
        _ => return false,
    }
    true
}

/// A tool started while a Form is open that would change the design waits for the Form, with a
/// status saying so: the design is in view and every tab is there, but the view's picks belong
/// to the cage until Finish or Cancel. `false` when no Form is open or the tool changes nothing.
pub(crate) fn waits_for_form(app: &mut SolveApp, id: &str) -> bool {
    if app.session.forms_prototype.is_none() || !changes_the_design(id) {
        return false;
    }
    app.set_status(tr!(app, "forms.prototype.finish_first").to_owned(), true);
    true
}

/// Whether command `id`, started from the ribbon, a key or command search, changes the design:
/// one outside the Form family that makes an undo step or begins an edit. A Section Analysis is an
/// undo step, but only cuts what the view shows.
fn changes_the_design(id: &str) -> bool {
    !id.starts_with("form.")
        && id != "inspect.section"
        && solidcraft_engine::find_command(id).is_some_and(|spec| {
            (spec.undoable || !matches!(spec.edit_start, solidcraft_engine::EditStart::Preserve)) && spec.effect == craft_plugin::Effect::Edit
        })
}
pub(crate) fn enter(app: &mut SolveApp, id: u64) {
    if app.session.active_sketch.is_some() {
        app.finish_sketch();
    }
    if run(app, "form.edit", json!({"feature":id})) {
        opened(app);
    } else if app.session.forms_prototype.is_none()
        && app.session.doc.feature(id).is_some_and(|feature| matches!(&feature.kind, solidcraft_engine::doc::FeatureKind::Form {definition,..} if definition.matching.is_some() || definition.profile.is_some()))
        && let Some((error, _, true)) = &app.status
    {
        app.forms_prototype.repair_offer = Some((id, error.clone()));
    }
}
/// Starts a tool that makes a Form from what the design has: `form.pipe`, `form.extrude`,
/// `form.revolve` or `form.surface`.
pub(crate) fn start_source(app: &mut SolveApp, command: &str) {
    let mode = match command {
        "form.pipe" => tool_panel::Mode::Pipe,
        "form.extrude" => tool_panel::Mode::Extrude,
        "form.revolve" => tool_panel::Mode::Revolve,
        _ => tool_panel::Mode::Surface,
    };
    let pipe = mode != tool_panel::Mode::Surface;
    if app.session.forms_prototype.is_none() {
        let state = app.session.model.state();
        let available = if pipe {
            !state.sketches.is_empty() || state.bodies.iter().any(|b| !b.body.is_mesh() && b.body.edge_count() > 0)
        } else {
            state.bodies.iter().any(|b| !b.body.is_mesh() && !b.body.is_surface())
        };
        if !available {
            app.set_status(
                (if pipe { tr!(app, "forms.prototype.pipe_source_required") } else { tr!(app, "forms.prototype.surface_required") }).to_owned(),
                true,
            );
            return;
        }
        if !run(app, "form.prototype.create", json!({})) {
            return;
        }
        opened(app);
    }
    tool_panel::start(app, mode);
}
/// Whether `body` holds a face feature `id` made: the trace from a face to its feature that a
/// face's double-click follows, so it holds through a join, a cut, a split or a fillet.
pub(crate) fn made_by(body: &solidcraft_engine::doc::ModelBody, id: u64) -> bool {
    body.feature == id
        || solidcraft_engine::doc::naming::face_names(body).iter().any(|name| solidcraft_engine::doc::persistent_name::made_by(name) == Some(id))
}
pub(crate) fn editing_feature(app: &SolveApp, id: u64) -> bool {
    app.session.forms_prototype.as_ref().is_some_and(|form| form.editing_feature == Some(id))
        || app.forms_prototype.repair_offer.as_ref().is_some_and(|(feature, _)| *feature == id)
        || app.forms_prototype.repair_entry.as_ref().is_some_and(|entry| entry.feature == id)
}
pub(crate) fn opened(app: &mut SolveApp) {
    if app.session.forms_prototype.is_some() {
        *app.forms_prototype = State::default();
        app.forms_prototype.controls.tolerance = format!("{} mm", app.preferences.forms_cad_tolerance);
        controls::sync(app);
        panel::sync(app);
        controls::load(app);
        app.home.open = false;
        home(app);
        // The Form being edited is picked out in the browser and the timeline, as an open
        // sketch is: its feature is the selection while Form mode is open.
        if let Some(id) = app.session.forms_prototype.as_ref().and_then(|f| f.editing_feature) {
            app.session.selection = vec![solidcraft_engine::Sel::Feature { id }];
        }
    }
}
pub fn inspect(app: &SolveApp) -> serde_json::Value {
    let projection = app.viewport.rect.map(|rect| crate::viewport::projection(app, rect));
    let edges: Vec<_> = app
        .session
        .forms_prototype
        .iter()
        .flat_map(|f| f.surface.boundaries.iter().enumerate())
        .filter_map(|(i, (edge, initial))| {
            let curve = surface::boundary_curve(app, i, initial);
            let proj = projection.as_ref()?;
            if cage::on(app) {
                let f = app.session.forms_prototype.as_ref()?;
                let [a, b] = edge.map(|id| f.logical.points.get(id).and_then(|p| proj.to_screen(f.world_point(*p))));
                let screen = a? + (b? - a?) * 0.5;
                return Some(json!({"vertices":edge,"screen":[screen.x,screen.y]}));
            }
            let p = if curves::exact_picking(app) { curves::get(app, *edge)?.at(0.5).ok()? } else { *curve.get(curve.len() / 2)? };
            if !surface::visible(app, proj, p) {
                return None;
            }
            let screen = proj.to_screen(p)?;
            Some(json!({"vertices":edge,"screen":[screen.x,screen.y]}))
        })
        .collect();
    let elements: Vec<_> = app
        .forms_prototype
        .elements
        .iter()
        .map(|e| match e {
            Element::Vertex(v) => json!({"kind":"vertex","vertex":v}),
            Element::Edge(e) => json!({"kind":"edge","vertices":e}),
            Element::Face(f) => json!({"kind":"face","face":f}),
            Element::Surface => json!({"kind":"surface"}),
        })
        .collect();
    json!({"active":app.session.forms_prototype.is_some(),"edits":if cage::on(app) { "cage" } else { "surface" },"cage_only":cage::draws_cage(app),"repair_offer":app.forms_prototype.repair_offer,"repair_pending":app.forms_prototype.repair_entry.is_some(),"selected":app.forms_prototype.selected,"elements":elements,
        "edges":edges,"extrusion":extrusion::inspect(app),"transform_job":transform_job::inspect(app),"region_selection":selection::inspect_region(app),"transform_feedback":transform_feedback::inspect(app),
        "point_snap":point_snap::inspect(app),"display":live_cad::inspect(app),"diagnostics":diagnostics::inspect(app),"source_curves":curves::inspect(app),"context":context::inspect(app),"tool":tool_panel::inspect(app),
        "combination":{"ready":combine_preview::ready(app).is_some(),"busy":combine_preview::busy(app),
            "error":combine_preview::result(app).and_then(|r|r.as_ref().err())},
        "vertices":app.forms_prototype.projected.iter().map(|(i,world,p)|json!({"index":i,"world":[world.x,world.y,world.z],"screen":[p.x,p.y]})).collect::<Vec<_>>()})
}
fn run(app: &mut SolveApp, id: &str, p: serde_json::Value) -> bool {
    reply(app, id, p).is_some()
}
/// Runs a command and returns its reply, or shows why it was refused.
fn reply(app: &mut SolveApp, id: &str, p: serde_json::Value) -> Option<serde_json::Value> {
    match app.session.execute(id, &p) {
        Ok(reply) => {
            command_completed(app, id);
            app.status = None;
            Some(reply)
        }
        Err(e) => {
            app.set_status(e.to_string(), true);
            None
        }
    }
}
pub(crate) fn command_completed(app: &mut SolveApp, id: &str) {
    if matches!(id, "form.prototype.finish_options" | "form.prototype.detach_surface") {
        controls::load(app);
    }
    if matches!(id, "form.prototype.undo" | "form.prototype.redo") {
        // Undo and Redo of Make Independent Form bring back the Finish operation of that state.
        controls::load_operation(app);
    }
    if matches!(id, "form.prototype.close" | "form.prototype.commit") {
        app.session.selection.retain(|s| !matches!(s, solidcraft_engine::Sel::Feature { .. }));
        // The cage leaves the main view, and the bodies it stood in for come back.
        app.preview.clear();
        *app.forms_prototype = State::default();
        app.viewport.invalidate_view_uploads();
    }
    if matches!(id, "form.prototype.undo" | "form.prototype.redo") && app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some()) {
        // An insertion tool selected on the free grid has no controls on the attached surface.
        app.forms_prototype.tools = Default::default();
    }
    if matches!(id, "form.prototype.parameters" | "form.prototype.detach_surface" | "form.prototype.undo" | "form.prototype.redo") {
        controls::sync(app);
        panel::sync(app);
    }
    if matches!(
        id,
        "form.prototype.topology"
            | "form.prototype.unweld"
            | "form.prototype.weld"
            | "form.prototype.merge_edge"
            | "form.prototype.insert_edge"
            | "form.prototype.insert_loop"
            | "form.prototype.insert_points"
            | "form.prototype.refine"
            | "form.prototype.undo"
            | "form.prototype.redo"
            | "form.prototype.parameters"
            | "form.prototype.detach_surface"
            | "form.surface"
            | "form.pipe"
            | "form.extrude"
            | "form.revolve"
            | "form.blend.import"
    ) {
        app.forms_prototype.elements.clear();
        app.forms_prototype.selected.clear();
        app.forms_prototype.pivot = None;
        app.forms_prototype.selection = Default::default();
        app.forms_prototype.hover = None;
    }
}
/// The box round the points of the Form being edited, which its surface stays inside. It is no body
/// of the scene, and a parallel view shows it behind the eye too, where [`Proj::ray`] has to start.
pub(crate) fn bounds(app: &SolveApp) -> solidcraft_engine::geom::Aabb3 {
    let mut bounds = solidcraft_engine::geom::Aabb3::EMPTY;
    for p in app.session.forms_prototype.iter().flat_map(|form| form.control_positions()) {
        bounds.add(p);
    }
    bounds
}

pub(crate) fn fit(app: &mut SolveApp) {
    frame(app, app.cam);
}

pub(crate) fn home(app: &mut SolveApp) {
    frame(app, Camera::default());
}

fn frame(app: &mut SolveApp, camera: Camera) {
    if let Some(f) = &app.session.forms_prototype {
        let points = f.control_positions();
        let center = points.iter().copied().fold(Vec3::ZERO, |a, p| a + p) / points.len().max(1) as f64;
        let bounds: f64 = points.iter().map(|p| (*p - center).len()).fold(0.01, f64::max);
        app.cancel_view_animation();
        app.pending_fit = None;
        app.cam = Camera { target: center, distance: bounds * 4.0, ..camera };
        // An explicit Form fit also fulfils the initial application fit. Otherwise
        // an import completed before first layout is replaced by the empty model's view.
        app.fitted = true;
    }
}

pub(crate) fn leave_document(app: &mut SolveApp) {
    face_press::cancel(app);
    selection::cancel_region_work(app);
    extrusion::suspend(app);
    transform_job::suspend(app);
}
pub(crate) fn resume_document(app: &mut SolveApp) {
    // Another tab drew its own scene meanwhile: send the Form's to the main view again.
    app.forms_prototype.scene_serial = app.forms_prototype.scene_serial.wrapping_add(1);
}
/// A Form worker running or about to start (the context, CAD preview, source curves, tool and loop
/// previews, combined preview, a command or a repair). Its answer moves the card's rows and the
/// view, so the scenario harness waits for it before the next input, as for a file loading.
pub(crate) fn workers_busy(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        workers_in_flight(app)
    }
    #[cfg(target_arch = "wasm32")]
    {
        curves::busy(app)
    }
}
#[cfg(all(test, not(target_arch = "wasm32")))]
/// Tests: block until the Form worker behind `done` has answered (two minutes at most) and keep the
/// answer for the next poll.
fn wait_for_answer<T>(done: &mut std::sync::mpsc::Receiver<T>) {
    let (keep, answered) = std::sync::mpsc::channel();
    let answer = done.recv_timeout(std::time::Duration::from_secs(120));
    assert!(!matches!(answer, Err(std::sync::mpsc::RecvTimeoutError::Timeout)), "a Form worker did not answer in two minutes");
    // A stopped worker stays stopped: `keep` is dropped, so the next poll reads it as before.
    if let Ok(answer) = answer {
        let _ = keep.send(answer);
    }
    *done = answered;
}
/// Tests: wait for every Form worker now running (the context, CAD preview, source curves, tool and
/// loop previews, combined preview, a command or a repair), as [`crate::scenario::Harness::frames_after_preview`]
/// does for a dialog: the frame drawn next shows their answers however fast they ran.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn wait_for_workers(app: &mut SolveApp) {
    context::wait_for_worker(app);
    live_cad::wait_for_worker(app);
    curves::wait_for_worker(app);
    tool_panel::wait_for_worker(app);
    tools::wait_for_worker(app);
    combine_preview::wait_for_worker(app);
    finish::wait_for_worker(app);
    if let Some(entry) = app.forms_prototype.repair_entry.as_mut() {
        wait_for_answer(&mut entry.done);
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn workers_in_flight(app: &SolveApp) -> bool {
    context::in_flight(app)
        || live_cad::busy(app)
        || curves::busy(app)
        || tool_panel::in_flight(app)
        || tools::in_flight(app)
        || combine_preview::in_flight(app)
        || app.forms_prototype.pending.is_some()
        || app.forms_prototype.repair_entry.is_some()
}
/// Tests: frames, each drawn once the Form workers have answered, until three in a row start none.
/// Then the panel's rows and the view hold still, and a click lands where the last frame drew its
/// target, however loaded the machine is.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    let mut quiet = 0;
    for _ in 0..600 {
        wait_for_workers(&mut h.app);
        h.frame();
        quiet = if workers_in_flight(&h.app) { 0 } else { quiet + 1 };
        if quiet == 3 {
            break;
        }
    }
    assert_eq!(quiet, 3, "the Form workers kept starting for 600 frames");
}
pub(crate) fn background_tick(app: &mut SolveApp, ctx: &egui::Context) {
    app.forms_prototype.card = app.viewport.palette_rect;
    selection::drain_region(app);
    repair_entry_tick(app);
    interchange::tick(app, ctx);
    diagnostics::prepare(app, ctx);
    diagnostics::tick(app);
    extrusion::tick(app, ctx);
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn validation_prepared(
    app: &SolveApp,
) -> (Option<solidcraft_engine::forms_prototype::validation::Stamp>, Option<Arc<solidcraft_engine::forms_prototype::validation::Input>>) {
    diagnostics::prepared(app)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn validation_preparation_error<'a>(
    app: &'a SolveApp,
    current: &solidcraft_engine::forms_prototype::validation::Stamp,
) -> Option<&'a str> {
    diagnostics::preparation_error_for(app, current)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn install_validation_input_for_test(app: &mut SolveApp, input: Arc<solidcraft_engine::forms_prototype::validation::Input>) {
    diagnostics::install_source(app, input);
}

pub(crate) fn repair_prompt(app: &mut SolveApp, ctx: &egui::Context) {
    let Some((feature, error)) = app.forms_prototype.repair_offer.clone() else { return };
    let (closed, action) = crate::ui_kit::Confirm::new(egui::Id::unique("forms_repair_offer"), "edit", tr!(app, "forms.repair.title"))
        .actions(tr!(app, "forms.repair.open"), tr!(app, "forms.prototype.cancel"), None)
        .show(ctx, app.forms_prototype.repair_entry.is_none(), |ui| {
            ui.add(egui::Label::new(tr!(app, "forms.repair.offer")).wrap());
            if app.forms_prototype.repair_entry.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr!(app, "forms.prototype.previewing"));
                });
            }
            ui.add(egui::Label::new(egui::RichText::new(&error).color(Tokens::get().error)).wrap());
        });
    if action == crate::ui_kit::Action::Ok {
        start_repair_entry(app, ctx, feature);
    } else if closed || action == crate::ui_kit::Action::Cancel {
        app.forms_prototype.repair_entry = None;
        app.forms_prototype.repair_offer = None;
    }
}
fn start_repair_entry(app: &mut SolveApp, ctx: &egui::Context, feature: u64) {
    if app.forms_prototype.repair_entry.is_some() {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let copy = app.session.scratch();
        let wake = ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        match solidcraft_engine::kernel::kernel_thread("form-support-repair").spawn(move || {
            let result = copy.compute_commands(&[("form.repair".into(), json!({"feature":feature}))], None).map_err(|e| e.to_string());
            let _ = tx.send(result);
            wake.request_repaint();
        }) {
            Ok(_) => app.forms_prototype.repair_entry = Some(RepairEntry { feature, done: rx }),
            Err(error) => repair_entry_error(app, feature, error.to_string()),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        if run(app, "form.repair", json!({"feature":feature})) {
            opened(app);
        } else if let Some((error, _, true)) = app.status.clone() {
            repair_entry_error(app, feature, error);
        }
    }
}
fn repair_entry_tick(app: &mut SolveApp) {
    let Some(pending) = app.forms_prototype.repair_entry.as_ref() else { return };
    if !app.forms_prototype.repair_offer.as_ref().is_some_and(|(feature, _)| *feature == pending.feature) {
        app.forms_prototype.repair_entry = None;
        return;
    }
    let feature = pending.feature;
    let result = match pending.done.try_recv() {
        Ok(result) => result,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(_) => Err(tr!(app, "forms.prototype.preview_stopped").to_owned()),
    };
    app.forms_prototype.repair_entry = None;
    // ComputedCommands also checks exact document/draft/authoring context.
    // A changed source or newly opened draft must take precedence over this job.
    match result.and_then(|prepared| app.session.accept_commands(prepared).map_err(|e| e.to_string())) {
        Ok(replies) => {
            for (id, reply) in replies {
                let _ = app.command_completed(&id, Ok(reply));
            }
            app.status = None;
        }
        Err(error) => repair_entry_error(app, feature, error),
    }
}
fn repair_entry_error(app: &mut SolveApp, feature: u64, error: String) {
    if let Some((offered, visible)) = app.forms_prototype.repair_offer.as_mut()
        && *offered == feature
    {
        *visible = error.clone();
    }
    app.set_status(error, true);
}

/// Form mode's work for the frame before the main view draws: the jobs and previews the Form
/// runs, and Finish or Check pressed in the header. `false` when no Form is open.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    note_dialog(app, ctx);
    if std::mem::take(&mut app.forms_prototype.finish_requested) && app.session.forms_prototype.is_some() && !finish_waits(app) {
        finish::start(app, ctx);
    }
    if std::mem::take(&mut app.forms_prototype.check_requested) && app.session.forms_prototype.is_some() {
        diagnostics::start(app, ctx);
    }
    finish::tick(app);
    if app.session.forms_prototype.is_none() {
        app.forms_prototype.tool_panel = None;
        app.forms_prototype.matching_preview = false;
        app.forms_prototype.mirror_face_pick = false;
        ctx.request_repaint();
        return false;
    }
    tool_panel::tick(app);
    live_cad::tick(app, ctx);
    if !app.session.forms_prototype.as_ref().is_some_and(|f| f.repair.is_some()) {
        curves::tick(app, ctx);
        combine_preview::tick(app, ctx);
    }
    context::tick(app, ctx);
    live_cad::restore_fixed_profile_handles(app);
    app.session.forms_prototype.is_some()
}
/// Whether a Form is open, so the main view draws its cage.
pub(crate) fn open(app: &SolveApp) -> bool {
    app.session.forms_prototype.is_some()
}
/// Whether the view's pointer and keys are the open Form's: a dialog opened over it (Section
/// Analysis, Measure) picks and is cancelled as it is without a Form.
fn takes_input(app: &SolveApp) -> bool {
    open(app) && app.dialog.is_none()
}
/// Notes that this frame's keys are the open dialog's.
fn note_dialog(app: &mut SolveApp, ctx: &egui::Context) {
    if app.dialog.is_some() {
        app.forms_prototype.dialog_frame = Some(ctx.cumulative_frame_nr());
    }
}
/// Whether a dialog had this frame's keys, though it may be closed by now: the shortcuts run first,
/// and the Escape that closes the dialog there is still in the frame's input when the view reads it.
fn dialog_had_keys(app: &SolveApp, ctx: &egui::Context) -> bool {
    app.forms_prototype.dialog_frame == Some(ctx.cumulative_frame_nr())
}
/// What Form mode found before the main view reads the pointer: the transform gizmo takes its
/// drag first, as it did in the Form's own view.
pub(crate) struct ViewPre {
    busy: bool,
    escape: bool,
    insertion_active: bool,
    tool_active: bool,
    gizmo_hot: bool,
    dragging_gizmo: bool,
    /// The gizmo's shapes, taken off the view's layer where its input ran: [`view_post`] paints
    /// them again after the view's background and model, which would otherwise cover them.
    gizmo: Vec<egui::epaint::ClippedShape>,
}
/// Whether the Form waits for work under way, so its insert tool takes nothing.
fn busy(app: &SolveApp) -> bool {
    app.forms_prototype.pending.is_some()
        || app.forms_prototype.interchange.is_some()
        || extrusion::released(app)
        || transform_job::released(app)
        || app.session.forms_prototype.as_ref().is_some_and(|f| f.repair.is_some())
}
/// The Form's part of the main view before its camera input (`viewport::show_view`). `None` while
/// a dialog has the pointer: the view then picks for it, and [`view_behind_dialog`] draws the cage.
pub(crate) fn view_pre(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) -> Option<ViewPre> {
    app.forms_prototype.section = crate::viewport::section_planes(app);
    if !takes_input(app) {
        return None;
    }
    let busy = busy(app);
    face_press::before_input(app, ui);
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape)) && !dialog_had_keys(app, ui.ctx());
    let drag_id = transform_drag_id(app, ui);
    cage::follow_choice(app, ui.ctx(), drag_id);
    if escape {
        cancel_transform_gesture(app, ui.ctx(), drag_id);
    } else if !extrusion::active(app) {
        transform_job::discard_stale(app);
        discard_stale_transforms(app, ui.ctx(), drag_id);
    }
    if transform_job::take_gizmo_reset(app) {
        crate::gizmo::cancel(ui.ctx(), drag_id);
    }
    let before = crate::viewport::projection(app, rect);
    let hit_position = ui.input(|i| {
        let press = i.pointer.primary_down().then(|| i.pointer.press_origin()).flatten();
        press.or_else(|| i.pointer.hover_pos())
    });
    let geometry_first = hit_position.is_some_and(|p| {
        matches!(app.forms_prototype.pick, Pick::Vertex | Pick::Edge)
            && if cage::on(app) { cage::before_triad(app, &before, p) } else { surface::nearest(app, &before, p).is_some() }
    });
    let insertion_active = tools::active(app);
    let tool_active = insertion_active || tool_panel::active(app);
    let selecting_region = app.forms_prototype.region.is_some() || face_press::pending(app);
    let gizmo_hot = !selecting_region
        && !geometry_first
        && !tool_active
        && hit_position.is_some_and(|p| oriented_triad(app).is_some_and(|t| crate::gizmo::contains_pointer(&before, &t, p)));
    // On the view's own layer, so the cards and panels over the view cover it.
    let painter = ui.painter().clone();
    let layer = painter.layer_id();
    let gizmo_from = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    let dragging_gizmo = if busy || tool_active || selecting_region || escape {
        false
    } else if geometry_first && app.forms_prototype.gizmo_drag.is_none() {
        ui.add_enabled_ui(false, |ui| {
            show_gizmo(app, ui, &painter, &before);
        });
        false
    } else {
        show_gizmo(app, ui, &painter, &before)
    };
    // The gizmo's input runs here, before the view's camera; its picture waits for the view's
    // background and model, which are painted after this on the same layer.
    let gizmo = ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        let mut taken = Vec::new();
        for i in gizmo_from..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                let shape = std::mem::replace(&mut s.shape, egui::Shape::Noop);
                let mut moved = s.clone();
                moved.shape = shape;
                taken.push(moved);
            });
        }
        taken
    });
    Some(ViewPre { busy, escape, insertion_active, tool_active, gizmo_hot, dragging_gizmo, gizmo })
}
/// The Form's part of the main view after its camera input: picking the cage, dragging, regions,
/// tools and the overlays drawn over the view (`viewport::show_view`). The main view's own
/// picking is off meanwhile: its picks are the cage's.
pub(crate) fn view_post(app: &mut SolveApp, ui: &mut egui::Ui, proj: &crate::viewport::Proj, input: &crate::navigation::CameraInput, pre: ViewPre) {
    let ViewPre { busy, escape, insertion_active, tool_active, gizmo_hot, dragging_gizmo, gizmo } = pre;
    let proj = *proj;
    let block_region_result = busy
        || tool_active
        || dragging_gizmo
        || app.forms_prototype.drag.is_some()
        || input.mode.is_some()
        || selection::region_lost_focus(app, ui.input(|i| i.focused))
        || escape
        || (input.primary_pressed && input.inside);
    selection::poll_region(app, ui.ctx(), &proj, block_region_result);
    let region_owned = selection::region_pointer(app, ui, &proj, input, busy || tool_active || dragging_gizmo);
    if !region_owned
        && input.primary_pressed
        && input.inside
        && input.mode.is_none()
        && !gizmo_hot
        && !dragging_gizmo
        && !busy
        && !escape
        && !tool_active
        && let Some(pos) = input.hover
        && !face_press::direct(app, ui, &proj, input)
    {
        begin_drag(app, &proj, pos, input.mods);
    }
    let replayed = face_press::tick(app, ui, &proj, input, busy || dragging_gizmo || region_owned || escape);
    if let Some(pos) = input.hover
        && !replayed
        && input.primary_down
        && app.forms_prototype.region.is_none()
        && !region_owned
        && input.mode.is_none()
        && !dragging_gizmo
        && !busy
        && !escape
        && !tool_active
    {
        enable_shift_extrusion(app, input.mods.shift);
        pull_with_modifiers(app, pos, input.mods);
    }
    if !input.primary_down
        && !replayed
        && !escape
        && !busy
        && !tool_active
        && input.mode.is_none()
        && app.forms_prototype.drag.as_ref().is_some_and(|drag| !drag.extrude && drag.job_source.is_some())
        && let Some((pos, modifiers)) = ui.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers } => Some((*pos, *modifiers)),
                _ => None,
            })
        })
    {
        pull_with_modifiers(app, pos, modifiers);
    }
    if !input.primary_down
        && let Some(d) = app.forms_prototype.drag.take()
    {
        if !d.moved {
            selection::released(app, d.toggle);
        } else if d.extrude {
            if !extrusion::release(app) {
                select_extruded_edges(app);
            }
        } else {
            transform_job::release(app);
        }
    }
    if !input.primary_down && !escape {
        selection::release_blocked_drag(app);
    }
    if input.inside
        && !region_owned
        && !face_press::pending(app)
        && !tool_active
        && !busy
        && !escape
        && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))
        && let Some(Element::Edge(edge)) = input.hover.and_then(|p| surface::nearest(app, &proj, p))
    {
        app.forms_prototype.elements.insert(Element::Edge(edge));
        selection::apply(app, selection::Step::Loop);
    }
    if escape {
        selection::cancel_region_work(app);
        tool_panel::cancel(app);
        app.forms_prototype.setting_pivot = false;
    }
    // Process input first so a same-frame release, superseding target or
    // Escape wins over an older completed sample.
    transform_job::tick(app, ui.ctx());
    live_cad::restore_fixed_profile_handles(app);
    let hover_blocked = busy
        || tool_active
        || gizmo_hot
        || dragging_gizmo
        || app.forms_prototype.region.is_some()
        || region_owned
        || face_press::pending(app)
        || app.forms_prototype.drag.is_some()
        || extrusion::active(app)
        || transform_job::active(app);
    app.forms_prototype.hover = input.hover.filter(|_| input.inside && !hover_blocked).and_then(|p| surface::nearest(app, &proj, p));
    paint_view(app, ui, &proj, gizmo);
    selection::paint_region(app, ui);
    tool_panel::pointer(app, ui, &proj, input);
    if insertion_active && !busy {
        tools::pointer(app, ui, &proj, input);
    }
}
/// The cage in the main view while a dialog has the pointer: drawn as it is, with nothing hovered
/// and no gizmo. A drag or region the dialog interrupted is given up, as Escape gives it up.
pub(crate) fn view_behind_dialog(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj) {
    if app.forms_prototype.drag.is_some() || app.forms_prototype.gizmo_drag.is_some() || face_press::pending(app) {
        cancel_transform_gesture(app, ui.ctx(), transform_drag_id(app, ui));
        face_press::cancel(app);
    }
    if selection::region_can_cancel(app) {
        selection::cancel_region_work(app);
    }
    transform_job::tick(app, ui.ctx());
    live_cad::restore_fixed_profile_handles(app);
    app.forms_prototype.hover = None;
    paint_view(app, ui, proj, Vec::new());
}
/// The cage's surface where no graphics card draws it, the gizmo's shapes ([`ViewPre::gizmo`]) and
/// the cage's own overlays over the main view.
fn paint_view(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, gizmo: Vec<egui::epaint::ClippedShape>) {
    if app.viewport.gpu.is_none() {
        render_cpu(app, ui, proj);
    }
    // The gizmo over the view's background and model (on the GPU or above), under the cage's
    // overlays as in the Form's own view, and on the view's layer under the cards.
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for shape in gizmo {
            let at = list.add(shape.clip_rect, egui::Shape::Noop);
            list.mutate_shape(at, |s| *s = shape);
        }
    });
    surface::overlay(app, ui, proj);
    soft_selection::paint(app, ui, proj);
    point_snap::paint(app, ui, proj);
    transform_feedback::paint(app, ui, proj);
}
/// The Form feature open in Form mode, if an existing one is.
pub(crate) fn editing(app: &SolveApp) -> Option<u64> {
    app.session.forms_prototype.as_ref().and_then(|f| f.editing_feature)
}
/// Whether Form mode's rows are in the shared options card: a Form is open and no sketch is.
pub(crate) fn card_shown(app: &SolveApp) -> bool {
    app.session.forms_prototype.is_some() && app.session.active_sketch.is_none()
}
/// Form mode's card title: the Form's name, as a sketch's card is titled with the sketch.
pub(crate) fn card_title(app: &SolveApp) -> String {
    panel::title(app)
}
/// Form mode's card rows (`environment::show_card`).
pub(crate) fn card_rows(app: &mut SolveApp, ui: &mut egui::Ui) {
    panel::show(app, ui);
}
/// Cancel Form from the card's foot.
pub(crate) fn cancel_from_card(app: &mut SolveApp) {
    cancel_form(app);
}
/// Finish Form from the card's foot: once what the Form waits on is done.
pub(crate) fn finish_from_card(app: &mut SolveApp, ctx: &egui::Context) {
    if app.session.forms_prototype.is_some() && !finish_waits(app) {
        finish::start(app, ctx);
    }
}
fn cancel_transform_gesture(app: &mut SolveApp, ctx: &egui::Context, id: egui::Id) {
    transform_feedback::clear(app);
    selection::cancel_press(app);
    crate::gizmo::cancel(ctx, id);
    let pointer = app.forms_prototype.drag.take();
    let gizmo = app.forms_prototype.gizmo_drag.take();
    let source = TransformSource::current(app);
    let cancelled_extrusion = extrusion::cancel(app);
    let cancelled_transform = transform_job::cancel(app);
    if !cancelled_extrusion && !cancelled_transform && pointer.into_iter().chain(gizmo).any(|drag| drag.authored && Some(drag.source) == source) {
        run(app, "form.prototype.undo", json!({}));
    }
}
fn discard_stale_transforms(app: &mut SolveApp, ctx: &egui::Context, id: egui::Id) {
    let source = TransformSource::current(app);
    let stale = |drag: &Drag| {
        Some(drag.source) != source
            || (!drag.extrude && !transform_job::active(app) && drag.job_source.as_ref().is_some_and(|stamp| !stamp.is_current(&app.session)))
    };
    let pointer_stale = app.forms_prototype.drag.as_ref().is_some_and(stale);
    let gizmo_stale = app.forms_prototype.gizmo_drag.as_ref().is_some_and(stale);
    if pointer_stale {
        app.forms_prototype.drag = None;
        selection::cancel_press(app);
        transform_feedback::clear(app);
    }
    if gizmo_stale {
        app.forms_prototype.gizmo_drag = None;
        crate::gizmo::cancel(ctx, id);
        transform_feedback::clear(app);
    }
}
fn select_all(app: &mut SolveApp) {
    app.forms_prototype.pivot = None;
    app.forms_prototype.selection.active = None;
    if let Some(form) = &app.session.forms_prototype {
        app.forms_prototype.elements = match app.forms_prototype.pick {
            Pick::Vertex => {
                form.logical.faces.iter().flatten().copied().filter(|&id| live_cad::handle_available(app, id)).map(Element::Vertex).collect()
            }
            Pick::Edge => form.surface.boundaries.iter().map(|(e, _)| Element::Edge(*e)).collect(),
            Pick::Face | Pick::All if form.profile.is_some() => [Element::Surface].into_iter().collect(),
            Pick::Face | Pick::All => form.logical.faces.iter().enumerate().filter(|(_, f)| !f.is_empty()).map(|(i, _)| Element::Face(i)).collect(),
        };
    }
    selection::sync(app);
}
/// Remove a transient Insert Point or Add face pick for Backspace or the configured Undo binding.
pub(crate) fn take_back_pick_key(app: &mut SolveApp, key: egui::Key, mods: egui::Modifiers) -> bool {
    app.dialog.is_none()
        && (can_undo_insert_point(app) || tool_panel::can_take_back_point(app))
        && ((mods.is_none() && key == egui::Key::Backspace)
            || crate::keymap::commands_for(app, &crate::keymap::key_name(key, mods)).contains(&"edit.undo"))
        && (undo_insert_point(app) || tool_panel::take_back_point(app))
}

/// Whether a tool or a drag holds the cage's selection, so a selection key must wait (and still be
/// consumed): a cage, gizmo or Shift-drag extrusion keeps working on the targets of its press.
fn selection_held(app: &SolveApp) -> bool {
    tools::active(app)
        || tool_panel::active(app)
        || transform_job::active(app)
        || app.forms_prototype.drag.is_some()
        || app.forms_prototype.gizmo_drag.is_some()
        || extrusion::active(app)
}
/// Context shortcuts must never delete document bodies while a cage is being edited.
pub(crate) fn shortcut(app: &mut SolveApp, ctx: &egui::Context, key: egui::Key, mods: egui::Modifiers) -> bool {
    if app.session.forms_prototype.is_none() {
        return false;
    }
    note_dialog(app, ctx);
    if mods.is_none() && !dialog_had_keys(app, ctx) && tools::active(app) && !busy(app) && tools::key(app, ctx, key) {
        return true;
    }
    if (tools::active(app) || tool_panel::active(app) || transform_job::active(app))
        && (matches!(key, egui::Key::Delete | egui::Key::Backspace) || (mods.command && matches!(key, egui::Key::A | egui::Key::Z | egui::Key::Y)))
    {
        return true;
    }
    // A dialog over the Form (Section Analysis) has these keys: they leave the cage as it is.
    if app.dialog.is_some() && (matches!(key, egui::Key::Delete | egui::Key::Backspace) || (mods.command && key == egui::Key::A)) {
        return true;
    }
    if mods.command && !mods.alt && !mods.shift && key == egui::Key::A {
        if !selection_held(app) {
            select_all(app);
        }
        return true;
    }
    // Invert Selection has no key of its own; one bound to it in Preferences inverts the cage's
    // selection here, not the bodies behind the Form.
    if crate::keymap::commands_for(app, &crate::keymap::key_name(key, mods)).contains(&"select.invert") {
        if !selection_held(app) {
            selection::apply(app, selection::Step::Invert);
        }
        return true;
    }
    if mods.is_none() && matches!(key, egui::Key::Delete | egui::Key::Backspace) {
        if controls::delete_selected_cap(app, ctx) {
            return true;
        }
        let faces: Vec<_> = surface::selected_faces(app).into_iter().collect();
        let edges: Vec<_> = app.forms_prototype.elements.iter().filter_map(|e| if let Element::Edge(e) = e { Some(*e) } else { None }).collect();
        let tool = if !faces.is_empty() {
            Some("delete_faces")
        } else if !edges.is_empty() {
            Some("dissolve")
        } else {
            None
        };
        if let Some(tool) = tool
            && run(app, "form.prototype.topology", json!({"tool":tool,"faces":faces,"edges":edges}))
        {
            app.forms_prototype.elements.clear();
            app.forms_prototype.selected.clear();
            app.forms_prototype.pivot = None;
            app.forms_prototype.selection = Default::default();
        }
        return true;
    }
    false
}

fn begin_drag(app: &mut SolveApp, proj: &Proj, pos: Pos2, mods: egui::Modifiers) {
    if let Some(hit) = surface::nearest(app, proj, pos) {
        begin_drag_hit(app, proj, pos, mods, hit);
        return;
    }
    transform_feedback::clear(app);
    selection::cancel_region_work(app);
    if !app.forms_prototype.setting_pivot && selection::begin_region(app, proj, pos, mods) {
        return;
    }
    clear_empty_press(app, mods);
}

fn clear_empty_press(app: &mut SolveApp, mods: egui::Modifiers) {
    transform_feedback::clear(app);
    if !(mods.shift || mods.ctrl || mods.command) {
        app.forms_prototype.selected.clear();
        app.forms_prototype.elements.clear();
        app.forms_prototype.selection = Default::default();
        app.forms_prototype.pivot = None;
    }
}

fn begin_drag_hit(app: &mut SolveApp, proj: &Proj, pos: Pos2, mods: egui::Modifiers, hit: Element) {
    transform_feedback::clear(app);
    selection::cancel_region_work(app);
    let add = mods.shift || mods.ctrl || mods.command || app.preferences.forms_greedy_selection;
    let Some(form) = &app.session.forms_prototype else { return };
    if app.forms_prototype.setting_pivot {
        let from = cage::positions(app);
        let points: Vec<_> = hit.vertices(&form.logical).iter().filter_map(|&i| from.get(i).copied()).collect();
        drop(from);
        if !points.is_empty() {
            app.forms_prototype.pivot = Some(points.iter().copied().fold(Vec3::ZERO, |a, b| a + b) / points.len() as f64);
        }
        app.forms_prototype.setting_pivot = false;
        return;
    }
    let previous = app.forms_prototype.elements.clone();
    let toggle = (add && previous.contains(&hit)).then_some(hit);
    if cage::on(app) {
        cage::pick(app, hit, add || previous.contains(&hit));
    } else {
        if !add && !app.forms_prototype.elements.contains(&hit) {
            app.forms_prototype.elements.clear();
        }
        if toggle.is_none() {
            app.forms_prototype.elements.insert(hit);
        }
        app.forms_prototype.selected = app.forms_prototype.elements.iter().flat_map(|e| e.vertices(&form.logical)).collect();
    }
    if app.forms_prototype.selected.is_empty() {
        app.forms_prototype.drag = None;
        return;
    }
    if previous != app.forms_prototype.elements {
        app.forms_prototype.pivot = None;
    }
    let extrudes = app.session.forms_prototype.as_ref().is_some_and(|form| form.profile.is_none());
    let from = cage::positions(app);
    let skin: Vec<_> = app.forms_prototype.selected.iter().filter_map(|&i| from.get(i).copied()).collect();
    drop(from);
    let anchor = skin.iter().copied().fold(Vec3::ZERO, |a, p| a + p) / skin.len().max(1) as f64;
    let extrude = extrudes && mods.shift && matches!(hit, Element::Face(_) | Element::Edge(_));
    selection::activate(app, hit);
    if surface::cap_selected(app) && (cfg!(target_arch = "wasm32") || extrude) {
        app.forms_prototype.drag = None;
        selection::pressed(app, hit, mods.shift);
        selection::blocked_drag(app, toggle);
        app.set_status(tr!(app, "forms.fill.cap_rim_editing").to_owned(), false);
        return;
    }
    let dirs = match basis(app) {
        Ok(dirs) => dirs,
        Err(key) => {
            selection::pressed(app, hit, mods.shift);
            selection::blocked_drag(app, toggle);
            app.set_status(app.tr_by_id(key).to_owned(), true);
            return;
        }
    };
    let constraint_axes = constraint_axes(app, dirs);
    let ready = soft_selection::targets(app, extrude)
        .and_then(|targets| Ok((targets, translation_snap::pointer(app, proj, app.forms_prototype.axis.vector(constraint_axes))?)));
    let (targets, snap) = match ready {
        Ok(ready) => ready,
        Err(error) => {
            app.forms_prototype.drag = None;
            selection::pressed(app, hit, mods.shift);
            selection::blocked_drag(app, toggle);
            app.set_status(error, true);
            return;
        }
    };
    let Some(source) = TransformSource::current(app) else { return };
    app.forms_prototype.drag = Some(Drag {
        indices: targets.indices,
        points: targets.points,
        start: pos,
        proj: *proj,
        anchor,
        axis: app.forms_prototype.axis,
        constraint_axes,
        moved: false,
        pulled: false,
        authored: false,
        source,
        job_source: transform_job::source(app),
        basis: dirs,
        scale: false,
        length: 1.0,
        control: targets.control,
        weights: targets.weights,
        influence: targets.influence,
        extrude,
        toggle,
        snap,
        point_snap: point_snap::pointer(app, extrude),
        scale_step: None,
    });
    selection::pressed(app, hit, mods.shift);
}
fn basis(app: &SolveApp) -> Result<[Vec3; 3], &'static str> {
    if let Some(d) = &app.forms_prototype.gizmo_drag {
        return Ok(d.basis);
    }
    if app.forms_prototype.orientation == 1 {
        let (x, y, z) = app.cam.basis();
        return Ok([x, y, z]);
    }
    if app.forms_prototype.orientation != 2 {
        return Ok(WORLD_AXES);
    }
    let selected = &app.forms_prototype.elements;
    let element =
        if selected.len() == 1 { selected.first().copied() } else { selection::active(app) }.ok_or("forms.selection_frame.single_element")?;
    let exact = live_cad::selection_geometry(app).ok_or("forms.selection_frame.current_cad")?;
    exact.frame(element).ok_or("forms.selection_frame.unavailable")
}
fn constraint_axes(app: &SolveApp, dirs: [Vec3; 3]) -> [Vec3; 3] {
    if app.forms_prototype.orientation == 2 { dirs } else { WORLD_AXES }
}
fn triad(app: &SolveApp) -> Option<crate::gizmo::Triad> {
    let from = cage::positions(app);
    let points: Vec<_> = app.forms_prototype.selected.iter().filter_map(|&i| from.get(i).copied()).collect();
    if points.is_empty() {
        return None;
    }
    triad_at(app, points.iter().copied().fold(Vec3::ZERO, |a, p| a + p) / points.len() as f64)
}
/// The triad on the selected points, whose middle is `middle`, or on the pivot picked for them.
fn triad_at(app: &SolveApp, middle: Vec3) -> Option<crate::gizmo::Triad> {
    if cfg!(target_arch = "wasm32") && surface::cap_selected(app)
        || app.forms_prototype.selected.iter().any(|&id| !live_cad::handle_available(app, id))
    {
        return None;
    }
    Some(crate::gizmo::Triad::world(app.forms_prototype.pivot.unwrap_or(middle), true, !app.forms_prototype.scale))
}
fn oriented_triad(app: &SolveApp) -> Option<crate::gizmo::Triad> {
    Some(crate::gizmo::Triad { frame: basis(app).ok()?, ..triad(app)? })
}
pub(crate) fn owns_pointer(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    takes_input(app)
        && (face_press::owns_pointer(app)
            || tool_panel::owns_pointer(app, proj, pos)
            || surface::nearest(app, proj, pos).is_some()
            || oriented_triad(app).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, pos)))
}
pub(crate) fn owns_key(app: &SolveApp, key: egui::Key) -> bool {
    let tool_active = tools::active(app) || tool_panel::active(app);
    takes_input(app)
        && match key {
            egui::Key::Escape => {
                tool_active
                    || app.forms_prototype.drag.is_some()
                    || app.forms_prototype.gizmo_drag.is_some()
                    || extrusion::active(app)
                    || transform_job::active(app)
                    || selection::region_can_cancel(app)
            }
            egui::Key::M | egui::Key::Enter => tool_active,
            _ => false,
        }
}
fn transform_drag_id(app: &SolveApp, ui: &egui::Ui) -> egui::Id {
    ui.scope_id().with("forms_transform_drag").with(app.session.uid)
}
/// Whether a drag of the triad extrudes the picked faces and edges: Shift is held.
fn shift_extrudes(app: &SolveApp, ui: &egui::Ui) -> bool {
    app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_none())
        && ui.input(|i| i.modifiers.shift)
        && app.forms_prototype.elements.iter().any(|e| matches!(e, Element::Face(_) | Element::Edge(_)))
}
fn show_gizmo(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) -> bool {
    let Some(t) = oriented_triad(app) else { return false };
    if cage::on(app) {
        return crate::cage_edit::drag::<cage::FormCage>(app, ui, painter, proj) || app.forms_prototype.gizmo_drag.is_some();
    }
    let scale = app.forms_prototype.scale && !shift_extrudes(app, ui);
    let Some(event) = crate::gizmo::show_mode(ui, painter, proj, transform_drag_id(app, ui), &t, 0.0, scale) else {
        return app.forms_prototype.gizmo_drag.is_some();
    };
    triad_dragged(app, ui, proj, t, event)
}
/// The triad `t` is being dragged: move, turn, scale or extrude the selection by `event`. False
/// when there is nothing to move.
fn triad_dragged(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, t: crate::gizmo::Triad, event: crate::gizmo::Drag) -> bool {
    let dirs = t.frame;
    let id = transform_drag_id(app, ui);
    let shift_extrude = shift_extrudes(app, ui);
    let scale = app.forms_prototype.scale && !shift_extrude;
    if shift_extrude && surface::cap_selected(app) {
        crate::gizmo::cancel(ui.ctx(), id);
        app.set_status(tr!(app, "forms.fill.cap_rim_editing").to_owned(), false);
        return true;
    }
    if event.started || app.forms_prototype.gizmo_drag.is_none() {
        let Some(source) = TransformSource::current(app) else { return false };
        transform_feedback::clear(app);
        let targets = match soft_selection::targets(app, shift_extrude) {
            Ok(targets) => targets,
            Err(error) => {
                crate::gizmo::cancel(ui.ctx(), id);
                app.set_status(error, true);
                return true;
            }
        };
        let snap = match translation_snap::gizmo(
            app,
            proj,
            t.center,
            dirs,
            event.handle,
            !scale && matches!(event.change, crate::gizmo::Change::Translate(_)),
        ) {
            Ok(snap) => snap,
            Err(error) => {
                end_failed_snap_gizmo(app, ui.ctx(), id, error);
                return true;
            }
        };
        let translation = !scale && !shift_extrude && matches!(event.change, crate::gizmo::Change::Translate(_));
        let point_snap = point_snap::gizmo(app, event.handle, translation);
        let scale_step = match translation_snap::scale_gizmo(app, scale) {
            Ok(step) => step,
            Err(error) => {
                end_failed_snap_gizmo(app, ui.ctx(), id, error);
                return true;
            }
        };
        app.forms_prototype.drag = None;
        let (right, _, _) = app.cam.basis();
        let pixels = proj
            .to_screen(t.center)
            .zip(proj.to_screen(t.center + right))
            .map_or(1.0, |(a, b)| solidcraft_kernel::form_maths::pixel_distance(a.into(), b.into()).max(1e-6));
        app.forms_prototype.gizmo_drag = Some(Drag {
            indices: targets.indices,
            points: targets.points,
            start: Pos2::ZERO,
            proj: *proj,
            anchor: t.center,
            axis: Axis::View,
            constraint_axes: WORLD_AXES,
            moved: false,
            pulled: false,
            authored: false,
            source,
            job_source: transform_job::source(app),
            basis: dirs,
            scale,
            length: crate::gizmo::LEN_PX / f64::from(pixels),
            control: targets.control,
            weights: targets.weights,
            influence: targets.influence,
            extrude: shift_extrude,
            toggle: None,
            snap,
            point_snap,
            scale_step,
        });
    }
    if shift_extrude && app.forms_prototype.gizmo_drag.as_ref().is_some_and(|d| !d.moved && !d.pulled && !d.extrude) {
        let snap = match translation_snap::gizmo(app, proj, t.center, dirs, event.handle, matches!(event.change, crate::gizmo::Change::Translate(_)))
        {
            Ok(snap) => snap,
            Err(error) => {
                end_failed_snap_gizmo(app, ui.ctx(), id, error);
                return true;
            }
        };
        if let Some(d) = app.forms_prototype.gizmo_drag.as_mut() {
            d.extrude = true;
            d.scale = false;
            d.snap = snap;
        }
    }
    if let Some(d) = app.forms_prototype.gizmo_drag.as_mut() {
        d.pulled |= match event.change {
            crate::gizmo::Change::Translate(delta) => delta != Vec3::ZERO,
            crate::gizmo::Change::Rotate { angle, .. } => angle != 0.0,
        };
    }
    let free = crate::prefs::manipulator_free_held(app, ui.input(|i| i.modifiers));
    let snapped = match event.change {
        crate::gizmo::Change::Translate(delta) => point_snap::snap(app, true, delta, proj, free),
        crate::gizmo::Change::Rotate { .. } => None,
    };
    if let Some(d) = &app.forms_prototype.gizmo_drag {
        let change = match (event.change, snapped) {
            (crate::gizmo::Change::Translate(_), Some(delta)) => crate::gizmo::Change::Translate(delta),
            (crate::gizmo::Change::Translate(delta), None) if !d.scale => match translation_snap::apply(d.snap.as_ref(), delta, free) {
                Ok(delta) => crate::gizmo::Change::Translate(delta),
                Err(error) => {
                    end_failed_snap_gizmo(app, ui.ctx(), id, error);
                    return true;
                }
            },
            (other, _) => other,
        };
        let readout = match translation_snap::apply_scale(d.scale_step, transform_feedback::gizmo_value(change, d, event.handle, &app.cam), free) {
            Ok(readout) => readout,
            Err(error) => {
                end_failed_snap_gizmo(app, ui.ctx(), id, error);
                return true;
            }
        };
        if !d.extrude && transform_job::repeats(app, transform_job::Owner::Gizmo, readout) {
            if event.done
                && let Some(drag) = app.forms_prototype.gizmo_drag.take()
            {
                finish_gizmo_drag(app, drag);
            }
            return true;
        }
        let feedback_basis = d.basis;
        let feedback_soft = d.weights.iter().any(|&weight| weight > 0.0 && weight < 1.0);
        let positions: Option<Vec<[f64; 3]>> = d
            .points
            .iter()
            .zip(&d.weights)
            .map(|(&p, &weight)| {
                let q = match readout {
                    transform_feedback::Value::Scale(factors) => solidcraft_kernel::form_maths::scale(p, d.anchor, d.basis, factors, weight),
                    transform_feedback::Value::Move(delta) => solidcraft_kernel::form_maths::translate(p, delta, weight),
                    transform_feedback::Value::Rotate { axis, angle } => {
                        solidcraft_kernel::form_maths::rotate(p, d.anchor, d.basis[axis], angle, weight)?
                    }
                };
                Some([q.x, q.y, q.z])
            })
            .collect();
        let Some(positions) = positions else {
            let error = tr!(app, "forms.prototype.invalid_number").to_owned();
            end_failed_snap_gizmo(app, ui.ctx(), id, error);
            return true;
        };
        let changed = app.session.forms_prototype.as_ref().is_some_and(|f| {
            let controls;
            let points = if d.control {
                controls = f.control_positions();
                &controls
            } else {
                &f.surface.vertices
            };
            d.indices.iter().zip(&positions).any(|(&i, p)| points.get(i).is_some_and(|q| q.dist(Vec3::new(p[0], p[1], p[2])) > 1e-9))
        });
        let space = if d.control { FormTargetSpace::Control } else { FormTargetSpace::Surface };
        let background = d.job_source.is_some();
        let extrude = d.extrude && matches!(change, crate::gizmo::Change::Translate(_));
        let params = if extrude {
            let crate::gizmo::Change::Translate(delta) = change else { return true };
            extrusion_params(app, delta, !d.moved)
        } else {
            json!({"vertices":d.indices,"positions":positions,"checkpoint":!d.authored})
        };
        if changed || (!extrude && transform_job::active(app)) {
            let applied = if extrude {
                let axis = match event.handle {
                    crate::gizmo::Handle::Axis(index) => feedback_basis.get(index).copied(),
                    _ => None,
                };
                extrusion::command(app, params, axis)
            } else if background {
                transform_job::submit(app, transform_job::Owner::Gizmo, space, readout, params)
            } else {
                Some(d.source) == TransformSource::current(app) && run(app, space.command(), params)
            };
            if applied {
                transform_feedback::record(app, readout, feedback_basis, feedback_soft);
                let source = if extrude { None } else { TransformSource::current(app) };
                if let Some(d) = app.forms_prototype.gizmo_drag.as_mut() {
                    d.record_move(source);
                }
                if extrude
                    && let Some(form) = &app.session.forms_prototype
                    && form.hierarchy.is_some()
                {
                    app.forms_prototype.selected = app.forms_prototype.elements.iter().flat_map(|e| e.vertices(&form.logical)).collect();
                }
            } else {
                transform_feedback::clear(app);
            }
        }
    }
    if event.done
        && let Some(d) = app.forms_prototype.gizmo_drag.take()
    {
        finish_gizmo_drag(app, d);
    }
    true
}
fn end_failed_snap_gizmo(app: &mut SolveApp, ctx: &egui::Context, id: egui::Id, error: String) {
    transform_feedback::clear(app);
    let drag = app.forms_prototype.gizmo_drag.take();
    crate::gizmo::cancel(ctx, id);
    if let Some(drag) = drag {
        finish_gizmo_drag(app, drag);
    }
    app.set_status(error, true);
}
fn finish_gizmo_drag(app: &mut SolveApp, drag: Drag) {
    if !drag.extrude {
        transform_job::release(app);
    } else if drag.moved && !extrusion::release(app) {
        select_extruded_edges(app);
    }
}
fn displacement(d: &Drag, pos: Pos2) -> Option<Vec3> {
    if let Some(axis) = d.axis.vector(d.constraint_axes) {
        let a = d.proj.to_screen(d.anchor)?;
        let b = d.proj.to_screen(d.anchor + axis * 10.0)?;
        let screen = b - a;
        if screen.length_sq() < 1.0 {
            return None;
        }
        Some(axis * f64::from(solidcraft_kernel::form_maths::pixel_component((pos - d.start).into(), screen.into()) / screen.length_sq()) * 10.0)
    } else {
        let hit = |at| crate::gizmo::on_plane(&d.proj, at, d.anchor, d.proj.cam.back());
        Some(hit(pos)? - hit(d.start)?)
    }
}
#[cfg(test)]
fn pull(app: &mut SolveApp, pos: Pos2) {
    pull_with_modifiers(app, pos, egui::Modifiers::NONE);
}
fn enable_shift_extrusion(app: &mut SolveApp, shift: bool) {
    if shift
        && !surface::cap_selected(app)
        && app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_none())
        && app.forms_prototype.elements.iter().any(|e| matches!(e, Element::Face(_) | Element::Edge(_)))
        && let Some(drag) = app.forms_prototype.drag.as_mut()
        && !drag.moved
    {
        drag.extrude = true;
    }
}
fn pull_with_modifiers(app: &mut SolveApp, pos: Pos2, mods: egui::Modifiers) {
    let Some(d) = app.forms_prototype.drag.as_ref() else { return };
    if !d.extrude && Some(d.source) != TransformSource::current(app) {
        return;
    }
    if pos.distance_sq(d.start) < 4.0 && !d.moved {
        return;
    }
    let Some(delta) = displacement(d, pos) else { return };
    let free = crate::prefs::manipulator_free_held(app, mods);
    let proj = d.proj;
    let snapped = point_snap::snap(app, false, delta, &proj, free);
    let Some(d) = app.forms_prototype.drag.as_ref() else { return };
    let delta = match snapped.map_or_else(|| translation_snap::apply(d.snap.as_ref(), delta, free), Ok) {
        Ok(delta) => delta,
        Err(error) => {
            transform_feedback::clear(app);
            app.set_status(error, true);
            return;
        }
    };
    // Do not author a zero-height extrusion or consume a click before the first grid step, nor
    // before a snap to a point lets go of the point the selection already sits on.
    if (d.snap.is_some() || snapped.is_some()) && !d.moved && delta.len() < 1e-12 {
        return;
    }
    let feedback_basis = d.basis;
    let feedback_soft = d.weights.iter().any(|&weight| weight > 0.0 && weight < 1.0);
    if d.extrude {
        let params = extrusion_params(app, delta, !d.moved);
        if extrusion::command(app, params, d.axis.vector(d.constraint_axes)) {
            transform_feedback::record(app, transform_feedback::Value::Move(delta), feedback_basis, feedback_soft);
            if let Some(d) = app.forms_prototype.drag.as_mut() {
                d.moved = true;
            }
            if let Some(f) = &app.session.forms_prototype {
                app.forms_prototype.selected = app.forms_prototype.elements.iter().flat_map(|e| e.vertices(&f.logical)).collect();
            }
        } else {
            transform_feedback::clear(app);
        }
        return;
    }
    let readout = transform_feedback::Value::Move(delta);
    if transform_job::repeats(app, transform_job::Owner::Pointer, readout) {
        return;
    }
    let positions: Vec<[f64; 3]> = d
        .points
        .iter()
        .zip(&d.weights)
        .map(|(&p, &weight)| {
            let q = solidcraft_kernel::form_maths::translate(p, delta, weight);
            [q.x, q.y, q.z]
        })
        .collect();
    let params = json!({"vertices":d.indices,"positions":positions,"checkpoint":!d.authored});
    let space = if d.control { FormTargetSpace::Control } else { FormTargetSpace::Surface };
    let applied = if d.job_source.is_some() {
        transform_job::submit(app, transform_job::Owner::Pointer, space, readout, params)
    } else {
        run(app, space.command(), params)
    };
    if applied {
        transform_feedback::record(app, readout, feedback_basis, feedback_soft);
        let source = TransformSource::current(app);
        if let Some(d) = app.forms_prototype.drag.as_mut() {
            d.record_move(source);
        }
    } else {
        transform_feedback::clear(app);
    }
}
fn select_extruded_edges(app: &mut SolveApp) {
    let Some(form) = &app.session.forms_prototype else { return };
    let edges = form.extruded_edges();
    if edges.is_empty() {
        return;
    }
    app.forms_prototype.elements = edges.iter().copied().map(Element::Edge).collect();
    app.forms_prototype.selected = edges.iter().flatten().copied().collect();
    app.forms_prototype.selection = Default::default();
    app.forms_prototype.pivot = None;
}
fn extrusion_params(app: &SolveApp, delta: Vec3, checkpoint: bool) -> serde_json::Value {
    let faces: Vec<_> = app.forms_prototype.elements.iter().filter_map(|e| if let Element::Face(f) = e { Some(*f) } else { None }).collect();
    let edges: Vec<_> = app.forms_prototype.elements.iter().filter_map(|e| if let Element::Edge(e) = e { Some(*e) } else { None }).collect();
    json!({"faces":faces,"edges":edges,"displacement":[delta.x,delta.y,delta.z],"checkpoint":checkpoint,"surface":!cage::on(app)})
}

/// Without a graphics card: the cage's surface (or the combined result) drawn by the CPU over
/// the main view, which draws the design itself.
fn render_cpu(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj) {
    let Some(form) = &app.session.forms_prototype else { return };
    let tokens = Tokens::get();
    for entry in context::drawn_with_form(app) {
        fallback(ui, proj, &entry.mesh, entry.display_color(&tokens));
    }
    if let Some(preview) = combine_preview::ready(app) {
        for entry in preview.entries.iter().filter(|entry| entry.name.as_ref().is_none_or(|name| app.session.body_visible(name))) {
            fallback(ui, proj, &entry.mesh, entry.display_color(&tokens));
        }
    } else {
        let cage = cage::drawn(app);
        fallback(ui, proj, drawn_mesh(app, form, cage.as_deref()), tokens.body);
        extrusion::scene_submitted(app, proj);
    }
}
/// The bodies the open Form stands in for in the main view, hidden there while it is edited:
/// every body holding a face the edited Form made ([`made_by`]; as later features left them,
/// drawn as ghosts instead),
/// the features it consumes, and what a combined preview replaces.
fn replaced_bodies(app: &SolveApp) -> Vec<String> {
    let Some(form) = &app.session.forms_prototype else { return Vec::new() };
    let state = app.session.model.state();
    let mut names: Vec<String> = state
        .bodies
        .iter()
        .filter(|b| form.editing_feature.is_some_and(|id| made_by(b, id)) || form.consumes(b.feature))
        .map(|b| b.name.clone())
        .collect();
    if let Some(preview) = combine_preview::ready(app) {
        names.extend(preview.replaced.iter().cloned());
    }
    names.sort();
    names.dedup();
    names
}
/// The cage's surface, its picked and hovered faces, its edges and the ghosts of later features,
/// as the main view's preview scene: the main view draws it with the design, its grid and its
/// ground, and hides the bodies the Form stands in for ([`replaced_bodies`]).
pub(crate) fn view_scene(app: &mut SolveApp, proj: &Proj) {
    let Some(form) = &app.session.forms_prototype else { return };
    if app.viewport.gpu.is_none() {
        return;
    }
    let ghost = extrusion::preview(app);
    let combined = combine_preview::ready(app);
    let combining = combined.is_some();
    let replaced = replaced_bodies(app);
    // Cut open by a section, the cage shows its inside, which is what a click there picks: no cut
    // face covers it, as one covers a solid's.
    let cut = !app.forms_prototype.section.is_empty();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    "solidcraft-form-in-main-view".hash(&mut hash);
    app.forms_prototype.scene_serial.hash(&mut hash);
    form.levels.hash(&mut hash);
    app.forms_prototype.context.version.hash(&mut hash);
    context::key(app).hash(&mut hash);
    controls::operation(app).hash(&mut hash);
    combining.hash(&mut hash);
    cut.hash(&mut hash);
    form.revision.hash(&mut hash);
    extrusion::preview_revision(app).hash(&mut hash);
    live_cad::mesh(app).is_some().hash(&mut hash);
    form.cage.faces.hash(&mut hash);
    let tokens = Tokens::get();
    tokens.body.to_array().hash(&mut hash);
    tokens.body_selected.to_array().hash(&mut hash);
    app.forms_prototype.elements.hash(&mut hash);
    app.forms_prototype.hover.hash(&mut hash);
    app.forms_prototype.wire.hash(&mut hash);
    let draws_cage = cage::draws_cage(app);
    draws_cage.hash(&mut hash);
    replaced.hash(&mut hash);
    for p in &form.cage.points {
        p.x.to_bits().hash(&mut hash);
        p.y.to_bits().hash(&mut hash);
        p.z.to_bits().hash(&mut hash);
    }
    let key = hash.finish();
    if app.preview.key != key || !app.preview.active {
        let (scene, bounds) = {
            let mut scene = GpuScene::default();
            let mut bounds = solidcraft_engine::geom::Aabb3::EMPTY;
            let edge_color = scene.color(tokens.body_edge.to_array());
            let ghost_color = scene.color(tokens.text_dim.to_array());
            for mesh in &app.forms_prototype.context.ghosts {
                for (i, curve) in mesh.edges.iter().enumerate() {
                    if mesh.edge_visible(i) {
                        for pair in curve.windows(2) {
                            scene.line(pair[0].to_f32(), pair[1].to_f32(), ghost_color, 1.0, false);
                        }
                    }
                }
            }
            // Staged parts and a previewed companion Form are not the design's bodies: the main
            // view draws none of them, so they go in the Form's scene, as in the Form's own view.
            for entry in context::drawn_with_form(app) {
                let color = scene.color(entry.display_color(&tokens).to_array());
                for triangle in entry.mesh.triangle_indices() {
                    for &id in triangle {
                        if let (Some(p), Some(n)) = (entry.mesh.positions.get(id as usize), entry.mesh.normals.get(id as usize)) {
                            scene.tri(p.to_f32(), n.to_f32(), color);
                            bounds.add(*p);
                        }
                    }
                }
                for (i, curve) in entry.mesh.edges.iter().enumerate() {
                    if entry.mesh.edge_visible(i) {
                        for pair in curve.windows(2) {
                            line_on_faces(&mut scene, pair[0].to_f32(), pair[1].to_f32(), edge_color, 1.0);
                        }
                    }
                }
            }
            if let Some(preview) = combined {
                // The combined result stands in for the bodies it replaces.
                for entry in preview.entries.iter().filter(|entry| entry.name.as_ref().is_none_or(|name| app.session.body_visible(name))) {
                    let color = scene.color(entry.display_color(&tokens).to_array());
                    for triangle in entry.mesh.triangle_indices() {
                        for &id in triangle {
                            if let (Some(p), Some(n)) = (entry.mesh.positions.get(id as usize), entry.mesh.normals.get(id as usize)) {
                                scene.tri(p.to_f32(), n.to_f32(), color);
                                bounds.add(*p);
                            }
                        }
                    }
                    for (i, curve) in entry.mesh.edges.iter().enumerate() {
                        if entry.mesh.edge_visible(i) {
                            for pair in curve.windows(2) {
                                line_on_faces(&mut scene, pair[0].to_f32(), pair[1].to_f32(), edge_color, 1.0);
                            }
                        }
                    }
                }
            } else {
                let color = scene.color(
                    match controls::operation(app) {
                        1 => tokens.preview_add,
                        2 | 3 => tokens.preview_cut,
                        _ => tokens.body,
                    }
                    .to_array(),
                );
                // Picked and hovered faces are tinted in the surface itself. Under a surface
                // analysis, [`light_faces`] draws them over it again.
                let selected = scene.color(tokens.sel_face.to_array());
                let hovered = scene.color(tokens.body_selected.to_array());
                let tint = face_tint(app, form, selected, hovered);
                let cage = cage::drawn(app);
                let mesh = drawn_mesh(app, form, cage.as_deref());
                for (ti, triangle) in mesh.triangle_indices().iter().enumerate() {
                    let root = mesh.tri_face.get(ti).copied().unwrap_or(u32::MAX) as usize;
                    let c = tint(root).unwrap_or(color);
                    for &i in triangle {
                        if let (Some(p), Some(n)) = (mesh.positions.get(i as usize), mesh.normals.get(i as usize)) {
                            if cut {
                                scene.open_tri(p.to_f32(), n.to_f32(), c);
                            } else {
                                scene.tri(p.to_f32(), n.to_f32(), c);
                            }
                            bounds.add(*p);
                        }
                    }
                }
                // The cage editor draws the cage's own lines.
                if draws_cage {
                } else if ghost.is_none() && live_cad::mesh(app).is_some() {
                    for (i, curve) in mesh.edges.iter().enumerate() {
                        if !mesh.seams.get(i).copied().unwrap_or(false) {
                            for pair in curve.windows(2) {
                                line_on_faces(&mut scene, pair[0].to_f32(), pair[1].to_f32(), edge_color, 1.4);
                            }
                        }
                    }
                } else {
                    for (_, curve) in ghost.map_or(&form.surface.boundaries, |p| &p.boundaries) {
                        for pair in curve.windows(2) {
                            line_on_faces(&mut scene, pair[0].to_f32(), pair[1].to_f32(), edge_color, 1.4);
                        }
                    }
                }
                if app.forms_prototype.wire && !draws_cage {
                    let wire_mesh = ghost.map_or(&form.surface.mesh, |p| &p.mesh);
                    for t in wire_mesh.triangle_indices() {
                        for [a, b] in [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]] {
                            if let (Some(a), Some(b)) = (wire_mesh.positions.get(a as usize), wire_mesh.positions.get(b as usize)) {
                                line_on_faces(&mut scene, a.to_f32(), b.to_f32(), edge_color, 0.6);
                            }
                        }
                    }
                }
            }
            (scene, bounds)
        };
        if let Ok(mut slot) = app.preview.slot.lock() {
            *slot = Some(scene);
        }
        app.preview.key = key;
        app.preview.active = true;
        app.preview.bounds = bounds;
        app.preview.replaced = replaced;
        app.preview.casts = None;
    }
    if !combining {
        extrusion::scene_submitted(app, proj);
    }
}
/// The surface drawn for the open Form: the cage's own faces, a dragged extrusion, the CAD preview
/// or the subdivision surface.
fn drawn_mesh<'a>(app: &'a SolveApp, form: &'a solidcraft_engine::forms_prototype::Form, cage: Option<&'a cage::Drawn>) -> &'a Mesh {
    cage.map(|(mesh, _)| mesh).or(extrusion::preview(app).map(|p| &p.mesh)).or_else(|| live_cad::mesh(app)).unwrap_or(&form.surface.mesh)
}
/// The colour of a cage face of the open Form, by its index, when it is picked or hovered.
fn face_tint(
    app: &SolveApp,
    form: &solidcraft_engine::forms_prototype::Form,
    selected: crate::gpu::PaletteIndex,
    hovered: crate::gpu::PaletteIndex,
) -> impl Fn(usize) -> Option<crate::gpu::PaletteIndex> {
    let faces = surface::selected_faces(app);
    move |face| {
        if faces.contains(&face) {
            Some(selected)
        } else if app.forms_prototype.hover == Some(Element::Face(face))
            || (form.profile.is_some() && app.forms_prototype.hover == Some(Element::Surface))
        {
            Some(hovered)
        } else {
            None
        }
    }
}
/// While a surface analysis colours the open Form, its picked and hovered faces lit over it in the
/// view's highlight scene, as a body's are.
pub(crate) fn light_faces(app: &SolveApp, scene: &mut GpuScene) {
    let Some(form) = app.session.forms_prototype.as_ref().filter(|_| app.session.analysis.is_some() && combine_preview::ready(app).is_none()) else {
        return;
    };
    let tokens = Tokens::get();
    let selected = scene.color(tokens.sel_face.to_array());
    let hovered = scene.color(tokens.body_selected.to_array());
    let tint = face_tint(app, form, selected, hovered);
    let cage = cage::drawn(app);
    let mesh = drawn_mesh(app, form, cage.as_deref());
    crate::viewport::mesh_faces(
        mesh,
        |face| tint(face as usize).is_some(),
        |face, p, n| {
            if let Some(c) = tint(face) {
                scene.tri(p, n, c);
            }
        },
    );
}
/// A line lying on the faces of the Form's scene, raised by a pixel and half its width. Faces are
/// pushed back by their slope over one pixel of the frame as drawn, which supersampling makes
/// smaller than the line is wide: a plain line sank into a sloping patch and broke into dashes.
fn line_on_faces(scene: &mut GpuScene, a: [f32; 3], b: [f32; 3], color: crate::gpu::PaletteIndex, width: f32) {
    scene.lifted_line(a, b, color, width, [[0.0; 3]; 2]);
}
fn fallback(ui: &egui::Ui, proj: &Proj, mesh: &Mesh, color: egui::Color32) {
    let mut triangles: Vec<_> = mesh
        .triangle_indices()
        .iter()
        .filter_map(|t| {
            let p = [*mesh.positions.get(t[0] as usize)?, *mesh.positions.get(t[1] as usize)?, *mesh.positions.get(t[2] as usize)?];
            Some((((p[0] + p[1] + p[2]) / 3.0 - proj.cam.eye()).len2(), p))
        })
        .collect();
    triangles.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, p) in triangles {
        if let [Some(a), Some(b), Some(c)] = p.map(|p| proj.to_screen(p)) {
            let mut triangle = egui::Mesh::default();
            for point in [a, b, c] {
                triangle.colored_vertex(point, color);
            }
            triangle.add_triangle(0, 1, 2);
            ui.painter().add(egui::Shape::mesh(triangle));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn forms_viewport_preserves_visible_canvas_guides_on_both_renderers() {
        let mut h = crate::scenario::Harness::new();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 2, image::Rgba([90, 180, 220, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        for name in ["Guide", "Hidden"] {
            h.app.run("canvas.insert", json!({"path":data,"name":name,"plane":"XY","width":16,"opacity":0.5})).unwrap();
        }
        h.app.run("canvas.edit", json!({"canvas":"Hidden","visible":false})).unwrap();
        let guide = h.app.session.doc.canvases[0].id;
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":0})).unwrap();
        h.frames(3);
        // The main view draws the design's guides around the cage, on the GPU and on the CPU.
        let images = crate::ref_images::gpu_images(&h.app);
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].id, crate::ref_images::gpu_key(guide));
        assert_eq!(images[0].opacity, 0.5);
        assert_eq!(images[0].corners[0], [-8.0, -4.0, 0.0]);

        let textures = h.ctx.tex_manager();
        let textures = textures.read();
        let painted: Vec<_> = h
            .shapes
            .iter()
            .filter_map(|s| {
                let egui::Shape::Mesh(mesh) = &s.shape else { return None };
                textures.meta(mesh.texture_id)?.name.strip_prefix("sc_canvas_")
            })
            .collect();
        assert_eq!(painted, [guide.to_string()]);
    }

    #[test]
    fn an_open_form_leaves_no_search_commands_box_over_its_panel() {
        let mut h = crate::scenario::Harness::new();
        let slot = egui::Id::unique("sc_ribbon_search");
        h.ctx.data_mut(|d| d.insert_temp(slot, egui::Rect::from_min_size(egui::pos2(900.0, 4.0), egui::vec2(200.0, 24.0))));
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":0})).unwrap();
        h.frames(3);
        // Form mode draws the ribbon (its FORM tab), which places the search box in its own row:
        // the stale place is gone and the box is above the Form panel and view, never over them.
        let panel = crate::scenario::rect_of("sketch_palette:outer").expect("the options card");
        let search = h.ctx.data(|d| d.get_temp::<egui::Rect>(slot));
        assert!(search.is_none_or(|search| search != egui::Rect::from_min_size(egui::pos2(900.0, 4.0), egui::vec2(200.0, 24.0))), "stale slot");
        assert!(search.is_none_or(|search| search.bottom() <= panel.top()), "the search box {search:?} is above the Form panel {panel:?}");
    }

    #[test]
    fn forms_viewport_axis_click_switches_to_top() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.home.open = false;
        h.frames(3);
        assert!(!h.app.shell.cards.is_empty());
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":0})).unwrap();
        settle(&mut h);
        let p = crate::scenario::handle_at("axis_view:z").unwrap();
        h.call("ui.move", json!({"x":p.x,"y":p.y}));
        assert_eq!(crate::scenario::count_of("axis_view_highlights"), Some(1.0));
        h.call("ui.click", json!({"x":p.x,"y":p.y}));
        assert!(h.app.cam.back().dist(Vec3::Z) < 1e-6);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn create_capped_form(app: &mut SolveApp) -> usize {
        app.run("form.prototype.create", json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":0})).unwrap();
        let edge: [usize; 2] = app.session.forms_prototype.as_ref().unwrap().logical.faces[10][..2].try_into().unwrap();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[10]})).unwrap();
        app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        app.run("form.prototype.topology", json!({"tool":"fill_hole","edges":[edge],"fill_mode":"new_cap","tolerance":0.05})).unwrap();
        app.run("form.prototype.finish_options", json!({"tolerance":"0.05 mm"})).unwrap();
        app.forms_prototype.controls.tolerance = "0.05 mm".into();
        let cap = app.session.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().quad_cap_face().unwrap();
        app.forms_prototype.elements = BTreeSet::from([Element::Face(cap)]);
        selection::sync(app);
        live_cad::install_for_test(app);
        cap
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn desktop_cap_face_can_be_clicked_with_native_ownership_and_selection_axes() {
        use solidcraft_kernel::api::eval::SurfaceEval as _;
        let mut h = crate::scenario::Harness::new();
        let cap = create_capped_form(&mut h.app);
        assert!(!h.app.preferences.forms_exact_face_picking);
        assert!(face_press::enabled(&h.app));
        h.app.forms_prototype.elements.clear();
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.yaw = 0.0;
        settle(&mut h);
        live_cad::install_for_test(&mut h.app);
        let exact = live_cad::selection_geometry(&h.app).unwrap();
        let native = exact.faces.iter().position(|owner| *owner == live_cad::ExactFaceOwner::Face(cap)).unwrap();
        let face = &exact.body.try_record().unwrap().faces[native];
        let [[a, b], [c, d]] = face.domain;
        let chart = solidcraft_kernel::record_surface(face.parameters()).unwrap();
        let point = chart.point([(a + b) * 0.5, (c + d) * 0.5]).unwrap();
        let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let at = projection.to_screen(point).unwrap();
        let _permit = face_press::hold_for_test(&h.app).unwrap();
        h.frame_with(crate::test_support::pointer(at, true));
        let answer = face_press::solve_for_test(&h.app).unwrap().unwrap();
        assert!(matches!(answer, face_pick::Answer::Hit { owner: face_pick::Owner::Face(id), .. } if id == cap));
        let done = face_press::response_for_test(&mut h.app).unwrap();
        h.frame_with(crate::test_support::pointer(at, false));
        done.send(Ok(answer)).unwrap();
        h.frames(1);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(cap)]));
        assert!(triad(&h.app).is_some());
        h.app.forms_prototype.orientation = 2;
        assert!(basis(&h.app).is_ok());
        assert!(oriented_triad(&h.app).is_some());
        assert!(tool_panel::topology_unavailable(&h.app, "extrude_faces").is_some());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn desktop_cap_gizmo_move_rotate_and_scale_use_one_qualified_worker_checkpoint() {
        for (handle, scale) in [("z", false), ("rz", false), ("x", true), ("xy", true), ("ball", true)] {
            let mut h = crate::scenario::Harness::new();
            let cap = create_capped_form(&mut h.app);
            h.app.forms_prototype.scale = scale;
            h.app.forms_prototype.pick = Pick::Face;
            settle(&mut h);
            live_cad::install_for_test(&mut h.app);
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let before = form.definition();
            let undo = form.inspect()["undo"].as_u64().unwrap();
            let triad = triad(&h.app).unwrap();
            let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let (right, _, _) = h.app.cam.basis();
            let pixels = projection.to_screen(triad.center).unwrap().distance(projection.to_screen(triad.center + right).unwrap());
            let length = crate::gizmo::LEN_PX / f64::from(pixels);
            let delta = match handle {
                "z" => Vec3::Z * 0.3,
                "x" => Vec3::X * (length * 0.12),
                "xy" => (Vec3::X + Vec3::Y) * (length * 0.12),
                "ball" => right * (length * 0.12),
                _ => Vec3::ZERO,
            };
            let from = if handle == "rz" { json!({"gizmo":handle,"turn":35}) } else { json!({"gizmo":handle}) };
            let to = if handle == "rz" { json!({"gizmo":handle,"turn":47}) } else { json!({"gizmo":handle,"by":[delta.x,delta.y,delta.z]}) };
            let [x0, y0] = h.at(&from).unwrap();
            let [x1, y1] = h.at(&to).unwrap();
            let from = egui::pos2(x0 as f32, y0 as f32);
            let to = egui::pos2(x1 as f32, y1 as f32);
            let gate = h.app.forms_prototype.transform_job.gate.clone();
            let permit = extrusion::WorkerPermit::acquire(gate).unwrap();
            h.frame_with(vec![egui::Event::PointerMoved(from)]);
            h.frame_with(crate::test_support::pointer(from, true));
            h.frame_with(vec![egui::Event::PointerMoved(to)]);
            assert!(transform_job::active(&h.app), "{handle}: {:?}", h.app.status);
            assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before);
            drop(permit);
            transform_job::flush_for_test(&mut h.app, &h.ctx).unwrap();
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            assert_ne!(form.definition(), before, "{handle}: {:?}", h.app.status);
            assert_eq!(form.inspect()["undo"], undo + 1, "{handle}");
            assert!(form.hierarchy.as_ref().unwrap().is_quad_cap_face(cap));
            assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(cap)]));
            h.frame_with(crate::test_support::pointer(to, false));
            transform_job::flush_for_test(&mut h.app, &h.ctx).unwrap();
            assert!(!transform_job::active(&h.app));
            assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 1);
            h.app.run("form.prototype.undo", json!({})).unwrap();
            assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn desktop_cap_direct_drag_cancels_accepted_and_pending_samples_together() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let cap = create_capped_form(&mut app);
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].clone();
        let ctx = egui::Context::default();
        let projection = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let center = triad(&app).unwrap().center;
        let at = projection.to_screen(center).unwrap();
        let pivot = Some(center + Vec3::X);
        app.forms_prototype.pivot = pivot;
        app.forms_prototype.axis = Axis::Z;
        begin_drag_hit(&mut app, &projection, at, egui::Modifiers::NONE, Element::Face(cap));
        assert!(app.forms_prototype.drag.is_some());
        assert_eq!(selection::active(&app), Some(Element::Face(cap)));
        pull(&mut app, projection.to_screen(center + Vec3::Z * 0.15).unwrap());
        transform_job::flush_for_test(&mut app, &ctx).unwrap();
        assert_ne!(app.session.forms_prototype.as_ref().unwrap().definition(), before, "{:?}", app.status);
        pull(&mut app, projection.to_screen(center + Vec3::Z * 0.3).unwrap());
        let (job, done) = transform_job::hold_for_test(&mut app).unwrap();
        cancel_transform_gesture(&mut app, &ctx, egui::Id::unique("cap_cancel"));
        assert!(done.send(job.compute().map_err(|error| error.to_string())).is_err());
        assert!(!transform_job::active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(app.forms_prototype.elements, BTreeSet::from([Element::Face(cap)]));
        assert_eq!(app.forms_prototype.pivot, pivot);
        assert_eq!(selection::active(&app), Some(Element::Face(cap)));
    }

    #[test]
    fn form_fit_keeps_orbit_and_home_resets_it() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box"})).unwrap();
        app.cam = Camera { target: Vec3::new(100.0, 0.0, 0.0), distance: 600.0, yaw: -0.4, pitch: 0.7, roll: 0.3, fov: 0.5, ..Camera::default() };
        let orbit = app.cam;
        app.run("view.fit", json!({})).unwrap();
        assert_ne!(app.cam.target, orbit.target);
        assert_ne!(app.cam.distance, orbit.distance);
        let framed = Camera { target: app.cam.target, distance: app.cam.distance, ..orbit };
        assert_eq!(app.cam, framed);
        app.run("view.home", json!({})).unwrap();
        assert_eq!(app.cam, Camera { target: framed.target, distance: framed.distance, ..Camera::default() });
    }

    #[test]
    fn editing_a_component_form_keeps_its_occurrence_active_until_the_editor_closes() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let created = app.run("component.create", json!({"name":"Form Component"})).unwrap();
        let component = app.session.active_component;
        let occurrence = created["occurrence"].as_u64().unwrap();
        assert_ne!(component, 0);
        app.run("form.prototype.create", json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        let saved = app.run("form.prototype.commit", json!({"name":"Skin","tolerance":0.05})).unwrap();
        let feature = saved["feature"].as_u64().unwrap();
        app.run("component.activate", json!({"component":0})).unwrap();

        app.edit_feature_in(feature, Some((component, &[occurrence])));
        assert!(editing_feature(&app, feature));
        assert_eq!(app.session.active_component, component);
        app.return_from_feature_edit();
        assert_eq!(app.session.active_component, component);

        app.run("form.prototype.close", json!({})).unwrap();
        app.return_from_feature_edit();
        assert_eq!(app.session.active_component, 0);
    }

    fn settle_released_extrusion(h: &mut crate::scenario::Harness) {
        extrusion::flush_for_test(&mut h.app, &h.ctx).unwrap();
        assert!(!extrusion::active(&h.app), "the released gesture must finish before inspecting its source");
        h.frame();
    }

    #[test]
    fn live_feedback_reports_the_submitted_snapped_move_and_clears_stale_or_failed_edits() {
        let (mut app, proj, start, id) = snap_plane();
        app.preferences.language = "en".into();
        app.preferences.length_decimals = 2;
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "6 mm".into();
        let original = app.session.forms_prototype.as_ref().unwrap().surface.vertices[id];
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        pull(&mut app, proj.to_screen(original + Vec3::X * 1.3).unwrap());
        let shown = transform_feedback::current(&app).unwrap();
        assert!(matches!(shown.value,transform_feedback::Value::Move(delta) if delta.dist(Vec3::X*2.0)<1e-7));
        assert!(shown.soft);
        assert_eq!(shown.basis, app.forms_prototype.drag.as_ref().unwrap().basis);
        let text = transform_feedback::text(&app, shown);
        assert!(text.contains("2.00 mm"));
        assert!(!text.contains("1.30"));
        assert!(text.contains("soft selection"));
        assert!(app.session.forms_prototype.as_ref().unwrap().surface.vertices[id].dist(original + Vec3::X * 2.0) < 1e-6);
        let source = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
        let inspected = inspect(&app)["transform_feedback"].clone();
        assert_eq!(inspected["request"]["kind"], "move");
        let delta = inspected["request"]["delta_mm"].as_array().unwrap();
        assert!((delta[0].as_f64().unwrap() - 2.0).abs() < 1e-7);
        assert_eq!(inspected["soft"], true);
        assert_eq!(inspected["text"], text);
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), source);
        let ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&ctx);
        let painted = crate::test_support::frame(&ctx, egui::RawInput { screen_rect: Some(proj.rect), ..Default::default() }, |ui| {
            transform_feedback::paint(&mut app, ui, &proj)
        });
        let mut texts = Vec::new();
        for clipped in painted.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    texts.push(text.galley.text().to_owned())
                }
            });
        }
        assert!(texts.iter().any(|painted| painted == &text));
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), source);
        app.preferences.forms_drag_feedback = false;
        assert!(transform_feedback::current(&app).is_none());
        assert!(inspect(&app)["transform_feedback"].is_null());
        let output = crate::test_support::frame(&ctx, egui::RawInput { screen_rect: Some(proj.rect), ..Default::default() }, |ui| {
            transform_feedback::paint(&mut app, ui, &proj)
        });
        let mut disabled_text = Vec::new();
        for clipped in output.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    disabled_text.push(text.galley.text().to_owned());
                }
            });
        }
        assert!(disabled_text.is_empty(), "the legacy display has no transform readout");
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), source);
        app.preferences.forms_drag_feedback = true;
        pull(&mut app, proj.to_screen(original + Vec3::X * 3.3).unwrap());
        assert!(transform_feedback::current(&app).is_some());
        app.session.execute("parameters.add", &json!({"name":"outside","expression":"2 mm"})).unwrap();
        assert!(transform_feedback::current(&app).is_none(), "external document edits invalidate the cached source stamp");
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        discard_stale_transforms(&mut app, &ctx, egui::Id::unique("forms_feedback_test_gizmo"));
        assert!(app.forms_prototype.drag.is_none());
        assert!(app.forms_prototype.feedback.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);

        // A command refusal must discard the last successful readout rather
        // than displaying an old value as if it had just been applied. A fresh
        // drag is needed because the stale gesture cannot submit a command.
        let current = app.session.forms_prototype.as_ref().unwrap().surface.vertices[id];
        begin_drag(&mut app, &proj, proj.to_screen(current).unwrap(), egui::Modifiers::NONE);
        pull(&mut app, proj.to_screen(current + Vec3::X * 1.3).unwrap());
        assert!(transform_feedback::current(&app).is_some());
        app.forms_prototype.drag.as_mut().unwrap().points[0] = Vec3::new(f64::NAN, 0.0, 0.0);
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        pull(&mut app, proj.to_screen(current + Vec3::X * 3.3).unwrap());
        assert!(app.status.as_ref().is_some_and(|(_, _, error)| *error));
        assert!(transform_feedback::current(&app).is_none());
        assert!(app.forms_prototype.feedback.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn live_extrusion_feedback_separates_queued_accepted_and_fitted_requests_and_cancels() {
        let (mut app, proj, _, _) = snap_plane();
        let ctx = egui::Context::default();
        app.preferences.language = "en".into();
        app.forms_prototype.pick = Pick::Face;
        app.forms_prototype.axis = Axis::Z;
        let form = app.session.forms_prototype.as_ref().unwrap();
        let source = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let face = 5;
        let center = form.logical.faces[face].iter().map(|&id| form.surface.vertices[id]).fold(Vec3::ZERO, |a, b| a + b) / 4.0;
        let start = proj.to_screen(center).unwrap();
        begin_drag(&mut app, &proj, start, egui::Modifiers::SHIFT);
        pull_with_modifiers(&mut app, proj.to_screen(center + Vec3::Z * 1.3).unwrap(), egui::Modifiers::SHIFT);
        let requested = transform_feedback::current(&app).unwrap();
        assert_eq!(requested.phase, transform_feedback::Phase::Requested);
        assert_eq!(inspect(&app)["transform_feedback"]["phase"], "requested");
        assert!(matches!(requested.value,transform_feedback::Value::Move(delta) if delta.dist(Vec3::Z*2.0)<1e-7));
        assert!(transform_feedback::text(&app, requested).starts_with("Request"));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source, "a requested target is not applied geometry");
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert_eq!(transform_feedback::current(&app).unwrap().phase, transform_feedback::Phase::Fitting);
        assert_eq!(inspect(&app)["transform_feedback"]["phase"], "fitting");
        let form = app.session.forms_prototype.as_ref().unwrap();
        let cap = form.logical.faces[face].iter().map(|&id| form.surface.vertices[id]).fold(Vec3::ZERO, |a, b| a + b) / 4.0;
        assert!(cap.dist(center + Vec3::Z * 2.0) < 1e-6);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        live_cad::install_for_test(&mut app);
        assert_eq!(transform_feedback::current(&app).unwrap().phase, transform_feedback::Phase::Accepted);
        assert_eq!(inspect(&app)["transform_feedback"]["phase"], "accepted");
        let accepted = app.session.forms_prototype.as_ref().unwrap().definition();
        assert!(extrusion::command(&mut app, json!({"faces":[face],"edges":[],"displacement":[0,0,1e12],"surface":true,"checkpoint":false}), None));
        transform_feedback::record(&mut app, transform_feedback::Value::Move(Vec3::Z * 1e12), [Vec3::X, Vec3::Y, Vec3::Z], false);
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(app.status.as_ref().is_some_and(|(_, _, error)| *error));
        assert!(app.forms_prototype.feedback.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), accepted);
        // A refused later sequence must not inherit the earlier target's
        // accepted status, even if the pointer repeats that same invalid value.
        transform_feedback::record(&mut app, transform_feedback::Value::Move(Vec3::Z * 1e12), [Vec3::X, Vec3::Y, Vec3::Z], false);
        assert!(transform_feedback::current(&app).is_none());
        pull_with_modifiers(&mut app, proj.to_screen(center + Vec3::Z * 3.3).unwrap(), egui::Modifiers::SHIFT);
        assert_eq!(transform_feedback::current(&app).unwrap().phase, transform_feedback::Phase::Requested);
        assert!(extrusion::release(&mut app));
        app.forms_prototype.drag = None;
        assert!(transform_feedback::current(&app).is_some(), "released pending work retains its requested value");
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(transform_feedback::current(&app).is_none());
        let form = app.session.forms_prototype.as_ref().unwrap();
        let cap = form.logical.faces[face].iter().map(|&id| form.surface.vertices[id]).fold(Vec3::ZERO, |a, b| a + b) / 4.0;
        assert!(cap.dist(center + Vec3::Z * 4.0) < 1e-6);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        begin_drag(&mut app, &proj, start, egui::Modifiers::SHIFT);
        pull_with_modifiers(&mut app, proj.to_screen(center + Vec3::Z * 1.3).unwrap(), egui::Modifiers::SHIFT);
        assert!(extrusion::cancel(&mut app));
        assert!(transform_feedback::current(&app).is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn live_feedback_keeps_joined_mirror_request_distinct_from_projected_cap_motion() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "en".into();
        app.preferences.length_decimals = 2;
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[16,12,1],"segments":[4,3,1],"levels":1})).unwrap();
        app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let source = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let face = form
            .logical
            .faces
            .iter()
            .position(|face| face.iter().all(|&id| form.logical.points[id].x >= 0.0) && face.iter().any(|&id| form.logical.points[id].x == 0.0))
            .unwrap();
        let mirrored = form.mirror_face_selection(&[face]).unwrap();
        let original_faces = form.logical.faces.clone();
        let original = form.surface.vertices.clone();
        app.forms_prototype.elements.insert(Element::Face(face));
        selection::sync(&mut app);
        let request = Vec3::new(0.5, 0.0, 2.0);
        let params = json!({"faces":[face],"edges":[],"displacement":[request.x,request.y,request.z],"surface":true,"checkpoint":true});
        let mut canonical = app.session.scratch();
        canonical.execute("form.prototype.extrude_drag", &params).unwrap();
        assert!(extrusion::command(&mut app, params, None));
        transform_feedback::record(&mut app, transform_feedback::Value::Move(request), [Vec3::X, Vec3::Y, Vec3::Z], false);
        let queued = transform_feedback::current(&app).unwrap();
        assert_eq!(queued.phase, transform_feedback::Phase::Requested);
        assert_eq!(queued.value, transform_feedback::Value::Move(request));
        assert!(transform_feedback::text(&app, queued).starts_with("Request"));
        extrusion::flush_for_test(&mut app, &egui::Context::default()).unwrap();
        let accepted = transform_feedback::current(&app).unwrap();
        assert_eq!(accepted.value, transform_feedback::Value::Move(request));
        let caption = transform_feedback::text(&app, accepted);
        assert!(caption.starts_with("Request accepted"));
        assert!(caption.contains("X 0.50 mm"));
        assert!(!caption.contains("Applied"));
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(
            form.definition(),
            canonical.forms_prototype.as_ref().unwrap().definition(),
            "HUD must not alter the canonical projected geometry"
        );
        for face in mirrored {
            for (&old, &new) in original_faces[face].iter().zip(&form.logical.faces[face]) {
                let motion = form.surface.vertices[new] - original[old];
                assert!(motion.dist(Vec3::Z * 2.0) < 1e-7, "joined component projects the requested X motion");
                assert!(motion.dist(request) > 0.49, "the request is not the measured cap displacement");
            }
        }
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        form.symmetry.as_ref().unwrap().validate_reflection(&form.cage).unwrap();
        let recovery = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
        live_cad::install_for_test(&mut app);
        let ready = transform_feedback::current(&app).unwrap();
        assert_eq!(ready.phase, transform_feedback::Phase::Accepted);
        assert_eq!(ready.value, transform_feedback::Value::Move(request));
        assert!(transform_feedback::text(&app, ready).starts_with("Request accepted"));
        app.preferences.forms_drag_feedback = false;
        transform_feedback::record(&mut app, transform_feedback::Value::Move(request), [Vec3::X, Vec3::Y, Vec3::Z], false);
        assert!(transform_feedback::current(&app).is_none());
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), recovery);
        assert!(extrusion::cancel(&mut app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }

    #[test]
    fn live_gizmo_feedback_reports_submitted_axis_plane_uniform_scale_and_snapped_rotation() {
        for (handle, hierarchical) in [("x", false), ("xy", false), ("ball", false), ("rz", false), ("x", true), ("rz", true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.language = "en".into();
            h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[2,2,1],"levels":0})).unwrap();
            if hierarchical {
                h.app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
            }
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let undo = form.inspect()["undo"].as_u64().unwrap();
            let ids = if hierarchical {
                form.logical.faces.iter().find(|face| !face.is_empty() && face.iter().all(|&id| form.selectable_control(id))).unwrap().clone()
            } else {
                (0..form.logical.points.len()).collect()
            };
            h.app.forms_prototype.elements = ids.into_iter().map(Element::Vertex).collect();
            selection::sync(&mut h.app);
            h.app.forms_prototype.pick = Pick::Face;
            h.app.forms_prototype.scale = handle != "rz";
            h.app.cam.fov = 0.0;
            fit(&mut h.app);
            h.app.cam.fov = 0.0;
            settle(&mut h);
            let triad = triad(&h.app).unwrap();
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let (right, _, _) = h.app.cam.basis();
            let pixels = proj.to_screen(triad.center).unwrap().distance(proj.to_screen(triad.center + right).unwrap());
            let length = crate::gizmo::LEN_PX / f64::from(pixels);
            let delta = match handle {
                "x" => Vec3::X * (length * 0.5),
                "xy" => (Vec3::X - Vec3::Y) * (length * 0.25),
                "ball" => right * (length * 0.25),
                _ => Vec3::ZERO,
            };
            let from = if handle == "rz" { json!({"gizmo":handle,"turn":35}) } else { json!({"gizmo":handle}) };
            let to = if handle == "rz" { json!({"gizmo":handle,"turn":82}) } else { json!({"gizmo":handle,"by":[delta.x,delta.y,delta.z]}) };
            let [x0, y0] = h.at(&from).unwrap();
            let [x1, y1] = h.at(&to).unwrap();
            let from = egui::pos2(x0 as f32, y0 as f32);
            let to = egui::pos2(x1 as f32, y1 as f32);
            h.frame_with(vec![egui::Event::PointerMoved(from)]);
            h.frame_with(crate::test_support::pointer(from, true));
            h.frame_with(vec![egui::Event::PointerMoved(to)]);
            #[cfg(not(target_arch = "wasm32"))]
            if hierarchical {
                assert_eq!(transform_feedback::current(&h.app).unwrap().phase, transform_feedback::Phase::Requested);
                assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
                transform_job::flush_for_test(&mut h.app, &h.ctx).unwrap();
                assert_ne!(transform_feedback::current(&h.app).unwrap().phase, transform_feedback::Phase::Requested);
            }
            let shown = transform_feedback::current(&h.app).unwrap();
            let inspected = inspect(&h.app)["transform_feedback"].clone();
            assert_eq!(inspected["request"]["kind"], if handle == "rz" { "rotate" } else { "scale" });
            assert_eq!(inspected["basis"], json!(shown.basis.map(|axis| [axis.x, axis.y, axis.z])));
            assert_eq!(inspected["text"], transform_feedback::text(&h.app, shown));
            let drag = h.app.forms_prototype.gizmo_drag.as_ref().unwrap();
            assert_eq!(shown.basis, drag.basis);
            assert!(!shown.soft);
            match (handle, shown.value) {
                ("x", transform_feedback::Value::Scale(f)) => {
                    assert!((f[0] - 1.5).abs() < 1e-5);
                    assert!((f[1] - 1.0).abs() < 1e-5);
                    assert!((f[2] - 1.0).abs() < 1e-5);
                }
                ("xy", transform_feedback::Value::Scale(f)) => {
                    assert!((f[0] - 1.25).abs() < 1e-5);
                    assert!((f[1] - 0.75).abs() < 1e-5);
                    assert!((f[2] - 1.0).abs() < 1e-5);
                }
                ("ball", transform_feedback::Value::Scale(f)) => assert!(f.iter().all(|f| (*f - 1.25).abs() < 1e-5)),
                ("rz", transform_feedback::Value::Rotate { axis, angle }) => {
                    assert_eq!(axis, 2);
                    assert!((angle.to_degrees() - 45.0).abs() < 1e-6);
                }
                _ => panic!("wrong transform readout for {handle}: {shown:?}"),
            }
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let positions = if drag.control { form.control_positions() } else { form.surface.vertices.clone() };
            for (&id, &original) in drag.indices.iter().zip(&drag.points) {
                let expected = match shown.value {
                    transform_feedback::Value::Scale(f) => {
                        let p = original - drag.anchor;
                        drag.anchor + Vec3::new(p.x * f[0], p.y * f[1], p.z * f[2])
                    }
                    transform_feedback::Value::Rotate { angle, .. } => {
                        let p = original - drag.anchor;
                        let (sin, cos) = angle.det_sin_cos();
                        drag.anchor + Vec3::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos, p.z)
                    }
                    transform_feedback::Value::Move(_) => panic!("scale and rotation fixtures must not report a move request"),
                };
                assert!(positions[id].dist(expected) < 1e-6, "{handle}: readout and applied geometry diverged");
            }
            assert_eq!(form.inspect()["undo"], undo + 1);
            h.frame_with(crate::test_support::key(egui::Key::Escape));
            assert!(transform_feedback::current(&h.app).is_none());
            assert!(inspect(&h.app)["transform_feedback"].is_null());
            *h.app.forms_prototype = Default::default();
            assert!(transform_feedback::current(&h.app).is_none());
        }
    }

    /// A box of 40 mm in parallel view with Edit set to Cage: its control points stand off the surface.
    fn caged_box() -> (SolveApp, Proj) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":2})).unwrap();
        app.ui.forms_cage = true;
        fit(&mut app);
        app.cam.fov = 0.0;
        app.forms_prototype.cage_shown = true;
        app.forms_prototype.pick = Pick::Vertex;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        (app, proj)
    }
    /// The control point farthest on screen from its point on the surface: a corner of the outline.
    fn outer_control(app: &SolveApp, proj: &Proj) -> (usize, Vec3) {
        let form = app.session.forms_prototype.as_ref().unwrap();
        let away = |id: usize, p: Vec3| proj.to_screen(p).unwrap().distance(proj.to_screen(form.surface.vertices[id]).unwrap());
        form.control_positions().into_iter().enumerate().max_by(|a, b| away(a.0, a.1).total_cmp(&away(b.0, b.1))).unwrap()
    }
    fn undo_steps(app: &SolveApp) -> u64 {
        app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap()
    }

    #[test]
    fn cage_points_are_picked_off_the_surface_and_dragged_as_control_points_in_one_undo_step() {
        let (mut app, proj) = caged_box();
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        let before = app.session.forms_prototype.as_ref().unwrap().control_positions();
        let (id, point) = outer_control(&app, &proj);
        let (at, skin) = (proj.to_screen(point).unwrap(), app.session.forms_prototype.as_ref().unwrap().surface.vertices[id]);
        assert!(at.distance(proj.to_screen(skin).unwrap()) > 20.0, "the corner stands well off the rounded surface");
        assert_eq!(surface::nearest(&app, &proj, at), Some(Element::Vertex(id)));
        app.ui.forms_cage = false;
        assert_ne!(surface::nearest(&app, &proj, at), Some(Element::Vertex(id)), "Surface picks the point on the surface only");
        assert_eq!(surface::nearest(&app, &proj, proj.to_screen(skin).unwrap()), Some(Element::Vertex(id)));
        app.ui.forms_cage = true;

        let undo = undo_steps(&app);
        app.forms_prototype.axis = Axis::Z;
        begin_drag(&mut app, &proj, at, egui::Modifiers::NONE);
        for by in [2.0, 5.0, 7.0] {
            pull(&mut app, proj.to_screen(point + Vec3::Z * by).unwrap());
        }
        let form = app.session.forms_prototype.as_ref().unwrap();
        for (k, (now, was)) in form.control_positions().iter().zip(&before).enumerate() {
            let expected = if k == id { *was + Vec3::Z * 7.0 } else { *was };
            assert!(now.dist(expected) < 1e-4, "point {k} went to {now:?}, not {expected:?}");
        }
        assert!(form.surface.vertices[id].z > skin.z + 1.0, "the surface follows");
        assert_eq!(undo_steps(&app), undo + 1);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }
    /// The opaque triangles' vertices of a scene: position, normal, in the picked faces' colour.
    fn vertices(scene: &mut GpuScene) -> Vec<([f32; 3], [f32; 3], bool)> {
        use crate::gpu::TRI_SIZE;
        let picked = scene.color(Tokens::get().sel_face.to_array()).0;
        let word = |v: &[u8], k: usize| u32::from_le_bytes(v[4 * k..4 * k + 4].try_into().unwrap());
        let float = |v: &[u8], k: usize| f32::from_bits(word(v, k));
        let vertex = |v: &[u8; TRI_SIZE]| ([0, 1, 2].map(|k| float(v, k)), [3, 4, 5].map(|k| float(v, k)), word(v, 6) == picked);
        scene.tris.as_chunks::<TRI_SIZE>().0.iter().map(vertex).collect()
    }
    /// The vertices of the Form's main-view scene and how many lines it has.
    fn drawn(app: &mut SolveApp) -> (Vec<([f32; 3], [f32; 3], bool)>, usize) {
        let proj = crate::viewport::projection(app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        app.preview.active = false;
        view_scene(app, &proj);
        let mut scene = app.preview.slot.lock().unwrap().take().unwrap();
        (vertices(&mut scene), scene.lines.as_chunks::<32>().0.len())
    }
    /// Cage only, with Edit: Cage, draws the 40 mm box's six cage faces where the rounded surface
    /// was: four triangles each, round the face's middle (one coordinate ±20, the others 0) to two
    /// corners (±20 on every axis), lit flat facing out, and no lines. A picked face is tinted.
    /// With Surface chosen, or while an insertion tool is on, the surface is drawn.
    #[test]
    fn cage_only_draws_the_cage_faces_flat_in_place_of_the_surface() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        app.session.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[1,1,1],"levels":2})).unwrap();
        app.forms_prototype.wire = true;
        let (surface, surface_lines) = drawn(&mut app);
        assert!(surface.iter().any(|(p, ..)| p.iter().all(|c| c.abs() < 19.0)), "the rounded surface is drawn");
        assert!(surface_lines > 0);

        let ctx = egui::Context::default();
        let click = |app: &mut SolveApp| {
            let mut draw = |events| {
                let _ = crate::test_support::frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| panel::display(app, ui));
            };
            draw(Vec::new());
            let pos = crate::scenario::handle_at("forms_cage_only").unwrap();
            draw(crate::test_support::pointer(pos, true));
            draw(crate::test_support::pointer(pos, false));
            app.ui.forms_cage_only
        };
        assert!(!click(&mut app), "the check box waits for Edit: Cage");
        app.ui.forms_cage = true;
        assert!(click(&mut app));
        app.ui.forms_cage = false;
        assert_eq!(drawn(&mut app).0.len(), surface.len(), "with Surface chosen, the surface");
        app.ui.forms_cage = true;
        assert!(cage::draws_cage(&app) && inspect(&app)["cage_only"] == true);
        let (cage, lines) = drawn(&mut app);
        assert_eq!(cage.len(), 6 * 4 * 3, "six faces of four triangles");
        assert_eq!(lines, 0, "neither the surface's lines nor its preview edges");
        for triangle in cage.as_chunks::<3>().0 {
            let normal = triangle[0].1;
            let axis = (0..3).find(|&k| normal[k].abs() > 0.5).unwrap();
            assert!((normal[axis].abs() - 1.0).abs() < 1e-6 && (0..3).all(|k| k == axis || normal[k] == 0.0), "{normal:?}");
            assert!(triangle.iter().all(|(p, n, picked)| *n == normal && p[axis] * normal[axis] > 0.0 && !picked), "faces out: {triangle:?}");
            let middle = triangle[0].0;
            assert!((0..3).all(|k| if k == axis { (middle[k].abs() - 20.0).abs() < 1e-4 } else { middle[k] == 0.0 }), "{middle:?}");
            assert!(triangle[1..].iter().all(|(p, ..)| p.iter().all(|c| (c.abs() - 20.0).abs() < 1e-4)), "{triangle:?}");
        }
        app.forms_prototype.elements = BTreeSet::from([Element::Face(0)]);
        let tinted: Vec<_> = drawn(&mut app).0.into_iter().filter(|(.., picked)| *picked).collect();
        assert_eq!(tinted.len(), 12, "one face's four triangles");
        assert!(tinted.iter().all(|(_, n, _)| *n == tinted[0].1));
        app.forms_prototype.elements.clear();

        tools::toggle_insert(&mut app, false);
        assert!(tools::active(&app) && !cage::draws_cage(&app));
        assert_eq!(drawn(&mut app).0.len(), surface.len(), "an insertion tool works on the surface, so the surface is drawn");
        tools::toggle_insert(&mut app, false);
        assert_eq!(drawn(&mut app).0.len(), cage.len());
    }
    /// Under Zebra the picked face is lit in the view's highlight scene, over the stripes: the same
    /// triangles the Form's own scene tints. Without an analysis the Form's scene alone tints it.
    #[test]
    fn a_picked_face_is_lit_over_a_surface_analysis() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        app.session.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[1,1,1],"levels":2})).unwrap();
        app.forms_prototype.elements = BTreeSet::from([Element::Face(0)]);
        let lit = |app: &SolveApp| {
            let mut lit = vertices(&mut crate::viewport::build_highlight(app).merged());
            lit.retain(|(.., picked)| *picked);
            lit
        };
        let tinted: Vec<_> = drawn(&mut app).0.into_iter().filter(|(.., picked)| *picked).collect();
        assert!(!tinted.is_empty());
        assert!(lit(&app).is_empty(), "no analysis: the Form's scene tints it");
        app.session.execute("inspect.zebra", &json!({})).unwrap();
        assert_eq!(lit(&app), tinted, "over the stripes");
        app.forms_prototype.elements.clear();
        let _ = drawn(&mut app);
        assert!(lit(&app).is_empty(), "nothing picked");
    }
    /// What is behind the drawn cage is behind for picking: on a 40 mm box with one face a side,
    /// turned 10 degrees, the far corner lies inside the outline, behind the near faces but clear of
    /// the much smaller rounded surface. Under the Points filter it is no point in front there.
    #[test]
    fn a_cage_corner_behind_the_drawn_cage_is_behind() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[1,1,1],"levels":2})).unwrap();
        (app.ui.forms_cage, app.ui.forms_cage_only) = (true, true);
        app.forms_prototype.cage_shown = true;
        app.forms_prototype.pick = Pick::Vertex;
        fit(&mut app);
        app.cam.fov = 0.0;
        (app.cam.yaw, app.cam.pitch) = (10f64.to_radians(), 10f64.to_radians());
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        let points = form.control_positions();
        let eye = proj.cam.eye();
        let far = (0..points.len()).max_by(|&a, &b| points[a].dist(eye).total_cmp(&points[b].dist(eye))).unwrap();
        let at = proj.to_screen(points[far]).unwrap();
        let outline = points.iter().filter_map(|p| proj.to_screen(*p)).fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(p, p)));
        assert!(outline.shrink(5.0).contains(at), "inside the outline");
        assert!(!cage::before_triad(&app, &proj, at), "the far corner is behind the near faces");
        app.ui.forms_cage_only = false;
        assert!(cage::before_triad(&app, &proj, at), "the rounded surface hides nothing there");
    }
    #[test]
    fn cage_lines_and_faces_are_picked_nearest_first_as_the_filter_allows() {
        let (mut app, proj) = caged_box();
        let points = app.session.forms_prototype.as_ref().unwrap().control_positions();
        let faces = app.session.forms_prototype.as_ref().unwrap().logical.faces.clone();
        let middle = |ids: &[usize]| ids.iter().fold(Vec3::ZERO, |a, &id| a + points[id]) / ids.len() as f64;
        let near = |p: Vec3| p.dist(proj.cam.eye());
        let face = (0..faces.len()).min_by(|&a, &b| near(middle(&faces[a])).total_cmp(&near(middle(&faces[b])))).unwrap();
        let edge = [faces[face][0].min(faces[face][1]), faces[face][0].max(faces[face][1])];
        let on_face = proj.to_screen(middle(&faces[face])).unwrap();
        let on_edge = proj.to_screen(middle(&edge)).unwrap();
        app.forms_prototype.pick = Pick::All;
        assert_eq!(surface::nearest(&app, &proj, on_face), Some(Element::Face(face)), "the far side of the box lies behind it");
        assert_eq!(surface::nearest(&app, &proj, on_edge), Some(Element::Edge(edge)));
        app.forms_prototype.pick = Pick::Face;
        assert!(matches!(surface::nearest(&app, &proj, on_edge), Some(Element::Face(_))));
        app.forms_prototype.pick = Pick::Edge;
        assert!(matches!(surface::nearest(&app, &proj, on_face), Some(Element::Edge(line)) if line != edge), "a line of the far side");

        let undo = undo_steps(&app);
        app.forms_prototype.pick = Pick::Face;
        begin_drag(&mut app, &proj, on_face, egui::Modifiers::NONE);
        assert!(app.forms_prototype.drag.as_ref().unwrap().control);
        app.forms_prototype.drag.as_mut().unwrap().axis = Axis::Z;
        pull(&mut app, proj.to_screen(middle(&faces[face]) + Vec3::Z * 3.0).unwrap());
        let moved = app.session.forms_prototype.as_ref().unwrap().control_positions();
        for (k, (now, was)) in moved.iter().zip(&points).enumerate() {
            let expected = if faces[face].contains(&k) { *was + Vec3::Z * 3.0 } else { *was };
            assert!(now.dist(expected) < 1e-4);
        }
        assert_eq!(undo_steps(&app), undo + 1);
    }
    /// The first face of a thin plate under the pointer, from close up and near its ends, where a face
    /// behind can have its middle nearer to the eye.
    #[test]
    fn a_cage_face_is_picked_where_the_pointers_ray_first_meets_the_cage() {
        for (dimensions, segments, aim, zoom) in [
            ([200, 200, 10], [2, 2, 1], 0.0, 0.4),
            ([200, 200, 10], [2, 2, 1], 80.0, 0.4),
            ([200, 20, 20], [2, 1, 1], 80.0, 0.4),
            ([40, 40, 40], [2, 2, 2], 0.0, 0.05),
            ([40, 40, 40], [2, 2, 2], 0.0, 0.02),
        ] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.session.execute("form.prototype.create", &json!({"primitive":"box","dimensions":dimensions,"segments":segments,"levels":2})).unwrap();
            app.ui.forms_cage = true;
            app.forms_prototype.cage_shown = true;
            app.forms_prototype.pick = Pick::Face;
            fit(&mut app);
            app.cam.distance *= zoom;
            app.cam.target.x += aim;
            let form = app.session.forms_prototype.as_ref().unwrap();
            let (points, faces) = (form.control_positions(), form.logical.faces.clone());
            // The cage of a box is that box: its slabs say where a ray enters it.
            let low = points.iter().fold(points[0], |a, p| Vec3::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)));
            let high = points.iter().fold(points[0], |a, p| Vec3::new(a.x.max(p.x), a.y.max(p.y), a.z.max(p.z)));
            let array = |p: Vec3| <[f64; 3]>::from(p);
            let (low, high) = (array(low), array(high));
            let mut checked = 0;
            for (yaw, pitch) in (0..12).flat_map(|k| [0.15, 0.6, 1.2].map(|pitch| (f64::from(k) * 0.5, pitch))) {
                app.cam.yaw = yaw;
                app.cam.pitch = pitch;
                let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
                for at in (0..18).flat_map(|x| (0..14).map(move |y| Pos2::new(x as f32 * 50.0 + 25.0, y as f32 * 50.0 + 25.0))) {
                    let (mut origin, direction) = proj.ray(at);
                    if proj.cam.fov <= 0.0 {
                        // A parallel view shows what is behind the eye too.
                        origin -= direction * 1000.0;
                    }
                    let (o, d) = (array(origin), array(direction));
                    let span = |k: usize| {
                        let (a, b) = ((low[k] - o[k]) / d[k], (high[k] - o[k]) / d[k]);
                        (a.min(b), a.max(b))
                    };
                    let enter = (0..3).map(|k| span(k).0).fold(f64::NEG_INFINITY, f64::max);
                    let leave = (0..3).map(|k| span(k).1).fold(f64::INFINITY, f64::min);
                    let picked = surface::nearest(&app, &proj, at);
                    if enter > leave || leave < 0.0 {
                        assert_eq!(picked, None);
                        continue;
                    }
                    if enter < 0.0 {
                        continue; // The eye is inside the cage.
                    }
                    let first = array(origin + direction * enter);
                    let Some(Element::Face(face)) = picked else { panic!("no face at {at:?}") };
                    let corners: Vec<[f64; 3]> = faces[face].iter().map(|&id| array(points[id])).collect();
                    for k in 0..3 {
                        let (a, b) = corners.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[k]), b.max(p[k])));
                        assert!((a - 1e-6..=b + 1e-6).contains(&first[k]), "face {face} at {at:?} is not where the ray enters, {first:?}");
                    }
                    checked += 1;
                }
            }
            assert!(checked > 1000, "only {checked} places on the cage");
        }
    }
    /// In a parallel view the eye can be anywhere along the view without changing the picture, and so
    /// without changing what is picked. Zoomed in, it is inside the Form or past it.
    #[test]
    fn a_parallel_view_picks_the_same_wherever_along_it_the_eye_is() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":2})).unwrap();
        app.forms_prototype.cage_shown = true;
        app.cam.fov = 0.0;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0));
        let mut picked = [0; 6];
        let views = [(0.4, 0.5), (2.2, 0.9), (4.0, 0.2)];
        for ((zoom, side), (yaw, pitch)) in
            [1.0, 0.3, 0.05, 0.02].into_iter().flat_map(|zoom| [(zoom, 1.0), (zoom, -1.0)]).flat_map(|at| views.map(|view| (at, view)))
        {
            fit(&mut app);
            app.cam.distance *= zoom;
            app.cam.yaw = yaw;
            app.cam.pitch = pitch;
            // Look at a corner of the cage, where points, lines and faces are all near: one in front, and
            // the one across from it, with the whole Form before it.
            app.cam.target = app.session.forms_prototype.as_ref().unwrap().control_positions()[0] * side;
            for (kind, (cage, pick)) in
                [false, true].into_iter().flat_map(|cage| [Pick::Vertex, Pick::Edge, Pick::Face].map(|pick| (cage, pick))).enumerate()
            {
                app.ui.forms_cage = cage;
                app.forms_prototype.pick = pick;
                let near = crate::viewport::projection(&app, rect);
                let target = app.cam.target;
                app.cam.target = target + app.cam.back() * 500.0;
                let far = crate::viewport::projection(&app, rect);
                app.cam.target = target;
                for at in (0..15).flat_map(|x| (0..11).map(move |y| Pos2::new(x as f32 * 59.0 + 33.3, y as f32 * 61.0 + 41.7))) {
                    let found = surface::nearest(&app, &near, at);
                    assert_eq!(found, surface::nearest(&app, &far, at), "cage {cage}, kind {kind} at {at:?}, zoom {zoom}, turned {yaw}");
                    picked[kind] += usize::from(found.is_some());
                }
            }
        }
        assert!(picked.iter().all(|n| *n >= 5), "{picked:?}");
    }
    /// With the Edges filter, an arrow drawn over a line of the Form's far side keeps the press.
    #[test]
    fn a_cage_line_behind_the_form_leaves_the_press_to_the_triad() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[40,40,40],"segments":[4,4,4],"levels":2})).unwrap();
        h.app.ui.forms_cage = true;
        h.app.cam.fov = 0.0;
        h.app.forms_prototype.pick = Pick::Edge;
        settle(&mut h);
        let count = h.app.session.forms_prototype.as_ref().unwrap().control_positions().len();
        let mut found = None;
        for id in 0..count {
            h.app.forms_prototype.elements = BTreeSet::from([Element::Vertex(id)]);
            selection::sync(&mut h.app);
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let Some(shown) = triad(&h.app) else { continue };
            let foot = proj.to_screen(shown.center).unwrap();
            let up = (proj.to_screen(shown.center + Vec3::Z).unwrap() - foot).normalized();
            // Along the Z arrow, clear of the ball and the other handles.
            found = (30..70).map(|k| foot + up * k as f32).find(|&at| {
                crate::gizmo::contains_pointer(&proj, &shown, at)
                    && matches!(surface::nearest(&h.app, &proj, at), Some(Element::Edge(_)))
                    && !cage::before_triad(&h.app, &proj, at)
            });
            if let Some(at) = found {
                let undo = undo_steps(&h.app);
                let was = h.app.session.forms_prototype.as_ref().unwrap().control_positions()[id];
                settle(&mut h);
                h.frame_with(vec![egui::Event::PointerMoved(at)]);
                h.frame_with(crate::test_support::pointer(at, true));
                h.frame_with(vec![egui::Event::PointerMoved(at + up * 40.0)]);
                h.frame_with(crate::test_support::pointer(at + up * 40.0, false));
                settle(&mut h);
                assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Vertex(id)]), "the pick stays");
                let now = h.app.session.forms_prototype.as_ref().unwrap().control_positions()[id];
                assert!(now.z > was.z + 0.5 && (now.x - was.x).abs() + (now.y - was.y).abs() < 1e-4, "{was:?} went to {now:?}");
                assert_eq!(undo_steps(&h.app), undo + 1);
                break;
            }
        }
        assert!(found.is_some(), "no arrow lies over a line behind the Form");
    }
    #[test]
    fn a_box_takes_cage_points_and_the_filtered_lines_and_faces() {
        let (mut app, proj) = caged_box();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let (points, lines) = (form.logical.points.len(), form.surface.boundaries.len());
        let (faces, face) = (form.logical.faces.len(), form.logical.faces[0].clone());
        let all = crate::selection::BoxSel::from_drag(Pos2::ZERO, Pos2::new(900.0, 700.0));
        for (pick, count) in [(Pick::All, points), (Pick::Vertex, points), (Pick::Edge, lines), (Pick::Face, faces)] {
            app.forms_prototype.pick = pick;
            assert_eq!(cage::boxed(&app, &proj, &all).len(), count);
        }
        let (id, point) = outer_control(&app, &proj);
        let at = proj.to_screen(point).unwrap();
        let around = |r: f32| crate::selection::BoxSel::from_drag(at - egui::Vec2::splat(r), at + egui::Vec2::splat(r));
        app.forms_prototype.pick = Pick::All;
        assert!(cage::boxed(&app, &proj, &around(12.0)).contains(&Element::Vertex(id)));
        assert!(!cage::boxed(&app, &proj, &around(4.0)).contains(&Element::Vertex(id)), "a window holds the whole marker");
        app.forms_prototype.pick = Pick::Face;
        assert!(cage::boxed(&app, &proj, &around(12.0)).is_empty(), "a window holds whole faces");
        assert_eq!(face.len(), 4);
    }
    #[test]
    fn switching_between_surface_and_cage_keeps_the_selection_and_leaves_surface_as_it_was() {
        let (mut app, proj) = caged_box();
        app.ui.forms_cage = false;
        app.forms_prototype.cage_shown = false;
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        let (id, control) = outer_control(&app, &proj);
        let skin = app.session.forms_prototype.as_ref().unwrap().surface.vertices[id];
        let picked = BTreeSet::from([Element::Vertex(id)]);
        app.forms_prototype.elements.clone_from(&picked);
        selection::sync(&mut app);
        app.forms_prototype.pivot = Some(Vec3::ZERO);
        let ctx = egui::Context::default();
        let drag = egui::Id::unique("forms_cage_switch");
        let stands = |app: &SolveApp| {
            let targets = soft_selection::targets(app, false).unwrap();
            (targets.control, targets.points[0], triad(app).unwrap().center)
        };
        cage::follow_choice(&mut app, &ctx, drag);
        assert_eq!(app.forms_prototype.pivot.take(), Some(Vec3::ZERO), "nothing changed, nothing is reset");
        assert_eq!(stands(&app), (false, skin, skin));
        app.forms_prototype.pivot = Some(Vec3::ZERO);
        app.ui.forms_cage = true;
        cage::follow_choice(&mut app, &ctx, drag);
        assert_eq!((&app.forms_prototype.elements, app.forms_prototype.pivot), (&picked, None));
        assert_eq!(stands(&app), (true, control, control));
        app.ui.forms_cage = false;
        cage::follow_choice(&mut app, &ctx, drag);
        assert_eq!(app.forms_prototype.elements, picked);
        assert_eq!(stands(&app), (false, skin, skin));
        // Dragged in Surface, the point on the surface goes where it is put.
        app.forms_prototype.axis = Axis::Z;
        begin_drag(&mut app, &proj, proj.to_screen(skin).unwrap(), egui::Modifiers::NONE);
        pull(&mut app, proj.to_screen(skin + Vec3::Z * 2.0).unwrap());
        assert!(app.session.forms_prototype.as_ref().unwrap().surface.vertices[id].dist(skin + Vec3::Z * 2.0) < 1e-4);
        // Switching while it is dragged takes the drag back, and the point stays picked.
        app.ui.forms_cage = true;
        cage::follow_choice(&mut app, &ctx, drag);
        assert!(app.forms_prototype.drag.is_none());
        assert_eq!((&app.forms_prototype.elements, &app.forms_prototype.selected), (&picked, &BTreeSet::from([id])));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source, "the choice is not part of the Form");
    }
    #[test]
    fn a_mirrored_form_stays_mirrored_when_its_cage_is_dragged() {
        let (mut app, proj) = caged_box();
        app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let (id, point) = outer_control(&app, &proj);
        assert!(point.x.abs() > 1.0);
        let undo = undo_steps(&app);
        begin_drag(&mut app, &proj, proj.to_screen(point).unwrap(), egui::Modifiers::NONE);
        pull(&mut app, proj.to_screen(point).unwrap() + egui::vec2(25.0, -14.0));
        let form = app.session.forms_prototype.as_ref().unwrap();
        let symmetry = form.symmetry.as_ref().unwrap();
        symmetry.validate_reflection(&form.cage).unwrap();
        let partner = symmetry.orbit(id).unwrap().into_iter().find(|&k| k != id).unwrap();
        let (a, b) = (form.control_positions()[id], form.control_positions()[partner]);
        assert!(a.dist(point) > 0.5 && b.dist(Vec3::new(-a.x, a.y, a.z)) < 1e-6);
        assert_eq!(undo_steps(&app), undo + 1);
    }
    #[test]
    fn soft_selection_frozen_points_and_snapping_work_on_the_cage() {
        let (mut app, proj) = caged_box();
        let (id, point) = outer_control(&app, &proj);
        let faces = app.session.forms_prototype.as_ref().unwrap().logical.faces.clone();
        let next = faces.iter().find_map(|f| f.iter().position(|&k| k == id).map(|i| f[(i + 1) % f.len()])).unwrap();
        app.session.execute("form.prototype.freeze", &json!({"vertices":[next]})).unwrap();
        let before = app.session.forms_prototype.as_ref().unwrap().control_positions();
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "45 mm".into();
        app.forms_prototype.axis = Axis::Z;
        app.forms_prototype.translation_snap.enabled = true;
        app.forms_prototype.translation_snap.increment = "2 mm".into();
        begin_drag(&mut app, &proj, proj.to_screen(point).unwrap(), egui::Modifiers::NONE);
        let drag = app.forms_prototype.drag.as_ref().unwrap();
        assert!(drag.control && !drag.indices.contains(&next));
        let weights: std::collections::BTreeMap<_, _> = drag.indices.iter().copied().zip(drag.weights.iter().copied()).collect();
        assert!(weights.values().any(|w| *w > 0.0 && *w < 1.0));
        pull(&mut app, proj.to_screen(point + Vec3::Z * 3.3).unwrap());
        for (k, now) in app.session.forms_prototype.as_ref().unwrap().control_positions().iter().enumerate() {
            let by = 4.0 * weights.get(&k).copied().unwrap_or(0.0);
            assert!(now.dist(before[k] + Vec3::Z * by) < 1e-6, "point {k}");
        }
        app.forms_prototype.drag = None;
        app.forms_prototype.soft.enabled = false;
        let held = app.session.forms_prototype.as_ref().unwrap().definition();
        app.forms_prototype.elements = [Element::Vertex(next)].into();
        selection::sync(&mut app);
        let at = proj.to_screen(before[next]).unwrap();
        begin_drag_hit(&mut app, &proj, at, egui::Modifiers::NONE, Element::Vertex(next));
        pull(&mut app, proj.to_screen(before[next] + Vec3::Z * 6.0).unwrap());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), held, "a frozen control point stays");
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_refined_forms_cage_point_goes_where_it_is_dragged() {
        let (mut app, proj) = caged_box();
        app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let points = form.control_positions();
        let controls = &form.hierarchy.as_ref().unwrap().controls;
        let picks = [0, 1].map(|depth| *controls.iter().find(|(id, at)| **at == depth && form.selectable_control(**id)).unwrap().0);
        for id in picks {
            let source = app.session.forms_prototype.as_ref().unwrap().definition();
            let undo = undo_steps(&app);
            app.forms_prototype.elements = [Element::Vertex(id)].into();
            selection::sync(&mut app);
            app.forms_prototype.axis = Axis::Z;
            begin_drag_hit(&mut app, &proj, proj.to_screen(points[id]).unwrap(), egui::Modifiers::NONE, Element::Vertex(id));
            pull(&mut app, proj.to_screen(points[id] + Vec3::Z * 1.5).unwrap());
            transform_job::flush_for_test(&mut app, &egui::Context::default()).unwrap();
            let now = app.session.forms_prototype.as_ref().unwrap().control_positions()[id];
            assert!(now.dist(points[id] + Vec3::Z * 1.5) < 1e-4, "point {id} went to {now:?}");
            assert_eq!(undo_steps(&app), undo + 1);
            app.forms_prototype.drag = None;
            transform_job::release(&mut app);
            app.session.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn shift_drag_of_a_cage_face_moves_the_new_cage_points_by_the_drag_and_escape_takes_it_back() {
        let (mut app, _, _, _) = snap_plane();
        let ctx = egui::Context::default();
        app.ui.forms_cage = true;
        app.forms_prototype.cage_shown = true;
        app.forms_prototype.translation_snap.enabled = false;
        app.forms_prototype.pick = Pick::Face;
        app.forms_prototype.axis = Axis::Z;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        let (source, undo) = (form.definition(), undo_steps(&app));
        let cap = |app: &SolveApp| {
            let form = app.session.forms_prototype.as_ref().unwrap();
            let points = form.control_positions();
            form.logical.faces[5].iter().map(|&id| points[id]).fold(Vec3::ZERO, |a, b| a + b) / 4.0
        };
        let from = cap(&app);
        for keep in [false, true] {
            begin_drag(&mut app, &proj, proj.to_screen(from).unwrap(), egui::Modifiers::SHIFT);
            pull_with_modifiers(&mut app, proj.to_screen(from + Vec3::Z * 3.0).unwrap(), egui::Modifiers::SHIFT);
            extrusion::flush_for_test(&mut app, &ctx).unwrap();
            assert!(cap(&app).dist(from + Vec3::Z * 3.0) < 1e-4, "{:?}", app.status);
            assert_eq!(undo_steps(&app), undo + 1);
            if !keep {
                cancel_transform_gesture(&mut app, &ctx, egui::Id::unique("forms_cage_extrusion"));
                assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
            }
        }
    }
    /// Drag control point `id` 1.5 mm up in Cage: it lands there, in one undo step.
    fn lift_control(app: &mut SolveApp, id: usize) {
        assert!(cage::on(app));
        fit(app);
        app.cam.fov = 0.0;
        app.forms_prototype.axis = Axis::Z;
        let proj = crate::viewport::projection(app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let (point, undo) = (app.session.forms_prototype.as_ref().unwrap().control_positions()[id], undo_steps(app));
        begin_drag_hit(app, &proj, proj.to_screen(point).unwrap(), egui::Modifiers::NONE, Element::Vertex(id));
        pull(app, proj.to_screen(point + Vec3::Z * 1.5).unwrap());
        let now = app.session.forms_prototype.as_ref().unwrap().control_positions()[id];
        assert!(now.dist(point + Vec3::Z * 1.5) < 1e-4, "{now:?}, {:?}", app.status);
        assert_eq!(undo_steps(app), undo + 1);
    }
    #[test]
    fn the_cage_of_an_edited_face_and_of_a_matched_form_can_be_dragged() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.ui.forms_cage = true;
        app.run("solid.cylinder", json!({"radius":10,"height":20,"base":[0,0,0],"axis":"Z","body_name":"Can"})).unwrap();
        app.run("form.edit_face", json!({"face":[10,0,10],"body":"Can","freeform":true})).unwrap();
        let points = app.session.forms_prototype.as_ref().unwrap().control_positions();
        let top = points.iter().position(|p| (p.z - 20.0).abs() < 1e-9).unwrap();
        lift_control(&mut app, top);

        let mut app = SolveApp::new(Default::default(), Default::default());
        app.ui.forms_cage = true;
        app.session.execute("solid.box", &json!({"length":8,"width":8,"height":1,"corner":[-4,-4,-1],"body_name":"Support"})).unwrap();
        let body = app.session.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":1})).unwrap();
        let ring = app.session.forms_prototype.as_ref().unwrap().cage.boundary_loops().unwrap().remove(0);
        app.session.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[ring[0],ring[1]],"order":1})).unwrap();
        lift_control(&mut app, 12);
    }
    #[test]
    fn a_form_surface_and_a_capped_form_stay_on_the_surface() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        (app.ui.forms_cage, app.ui.forms_cage_only) = (true, true);
        app.session.execute("solid.box", &json!({"length":20,"width":20,"height":5,"body_name":"Support"})).unwrap();
        let body = app.session.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,3],"continuity":0,"partition":false})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(cage::unavailable(form).is_some() && !cage::on(&app) && !cage::draws_cage(&app));
        assert_eq!(&*cage::positions(&app), &form.surface.vertices[..]);

        let mut app = SolveApp::new(Default::default(), Default::default());
        app.ui.forms_cage = true;
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":1})).unwrap();
        app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        assert!(cage::on(&app));
        let edge = app.session.forms_prototype.as_ref().unwrap().logical.faces[10][..2].to_vec();
        app.session.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[10]})).unwrap();
        app.session.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[edge],"fill_mode":"new_cap","tolerance":0.05})).unwrap();
        assert!(!cage::on(&app));
    }

    fn snap_plane() -> (SolveApp, Proj, Pos2, usize) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        fit(&mut app);
        app.cam.fov = 0.0;
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.axis = Axis::X;
        app.forms_prototype.translation_snap.enabled = true;
        app.forms_prototype.translation_snap.increment = "2 mm".into();
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let id = 12;
        let start = proj.to_screen(app.session.forms_prototype.as_ref().unwrap().surface.vertices[id]).unwrap();
        assert_eq!(surface::nearest(&app, &proj, start), Some(Element::Vertex(id)));
        (app, proj, start, id)
    }
    #[test]
    fn translation_snap_pointer_freezes_units_weights_and_one_undo_step() {
        let (mut app, proj, start, id) = snap_plane();
        app.forms_prototype.translation_snap.increment = "0.2 cm".into();
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "6 mm".into();
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        let before = app.session.forms_prototype.as_ref().unwrap().inspect();
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        let drag = app.forms_prototype.drag.as_ref().unwrap();
        let indices = drag.indices.clone();
        let points = drag.points.clone();
        let weights = drag.weights.clone();
        assert!(weights.iter().any(|&w| w > 0.0 && w < 1.0));
        let from = app.session.forms_prototype.as_ref().unwrap().surface.vertices[id];
        let at = |distance| proj.to_screen(from + Vec3::X * distance).unwrap();
        pull_with_modifiers(&mut app, at(0.4), egui::Modifiers::NONE);
        assert!(!app.forms_prototype.drag.as_ref().unwrap().moved);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
        pull_with_modifiers(&mut app, at(1.3), egui::Modifiers::NONE);
        // Programmatic editing of the field does not replace the frozen gesture increment.
        app.forms_prototype.translation_snap.increment = "100 mm".into();
        pull_with_modifiers(&mut app, at(3.3), egui::Modifiers::NONE);
        let form = app.session.forms_prototype.as_ref().unwrap();
        for ((&vertex, &p), &w) in indices.iter().zip(&points).zip(&weights) {
            assert!(form.surface.vertices[vertex].dist(p + Vec3::X * (4.0 * w)) < 1e-6);
        }
        assert_eq!(form.inspect()["undo"].as_u64(), before["undo"].as_u64().map(|n| n + 1));
        pull_with_modifiers(&mut app, at(3.3), egui::Modifiers::COMMAND);
        assert!(app.session.forms_prototype.as_ref().unwrap().surface.vertices[id].dist(from + Vec3::X * 3.3) < 1e-6);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }
    #[test]
    fn translation_snap_respects_existing_free_modifier_preference_and_shift() {
        let (mut app, proj, _, _) = snap_plane();
        let gesture = translation_snap::pointer(&app, &proj, Some(Vec3::X)).unwrap().unwrap();
        let delta = Vec3::X * 3.3;
        let alt = egui::Modifiers::ALT;
        assert_eq!(translation_snap::apply(Some(&gesture), delta, crate::prefs::manipulator_free_held(&app, alt)).unwrap(), delta);
        app.preferences.manipulator_free_alt = false;
        assert_eq!(translation_snap::apply(Some(&gesture), delta, crate::prefs::manipulator_free_held(&app, alt)).unwrap(), Vec3::X * 4.0);
        assert_eq!(
            translation_snap::apply(Some(&gesture), delta, crate::prefs::manipulator_free_held(&app, egui::Modifiers::SHIFT)).unwrap(),
            Vec3::X * 4.0
        );
        assert_eq!(
            translation_snap::apply(Some(&gesture), delta, crate::prefs::manipulator_free_held(&app, egui::Modifiers::COMMAND)).unwrap(),
            delta
        );
    }
    #[test]
    fn translation_snap_gizmo_plane_keeps_view_orientation_and_soft_weights() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.cam.roll = 0.35;
        h.app.forms_prototype.elements.insert(Element::Vertex(12));
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        h.app.forms_prototype.orientation = 1;
        h.app.forms_prototype.soft.enabled = true;
        h.app.forms_prototype.soft.radius = "6 mm".into();
        h.app.forms_prototype.translation_snap.enabled = true;
        h.app.forms_prototype.translation_snap.increment = "2 mm".into();
        settle(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let source = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let targets = soft_selection::targets(&h.app, false).unwrap();
        let dirs = basis(&h.app).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let from = crate::gizmo::handle_point("xy", Vec3::ZERO, 0.0).unwrap();
        let to = from + dirs[0] * 3.3 + dirs[1] * 1.3;
        let start = proj.to_screen(from).unwrap();
        let end = proj.to_screen(to).unwrap();
        h.call("ui.drag", json!({"x0":start.x,"y0":start.y,"x1":end.x,"y1":end.y,"steps":8}));
        crate::test_support::play(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let expected = dirs[0] * 4.0 + dirs[1] * 2.0;
        for ((&id, &p), &w) in targets.indices.iter().zip(&targets.points).zip(&targets.weights) {
            assert!(form.surface.vertices[id].dist(p + expected * w) < 1e-5, "{:?}", h.app.status);
        }
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        h.app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }

    /// The gizmo's input runs before the main view's camera, but its picture is painted after the
    /// view's background (and the model drawn over it): painted where its input ran, the
    /// background mesh covered it on the same layer while its handles still took drags.
    #[test]
    fn the_gizmo_is_painted_over_the_main_views_background() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.forms_prototype.elements.insert(Element::Vertex(12));
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        settle(&mut h);
        assert!(oriented_triad(&h.app).is_some(), "a picked point shows the gizmo");
        let view = h.app.viewport.rect.unwrap();
        let background = h
            .shapes
            .iter()
            .position(|s| {
                matches!(&s.shape, egui::Shape::Mesh(mesh)
                    if mesh.vertices.first().is_some_and(|v| v.pos == view.left_top())
                        && mesh.vertices.get(2).is_some_and(|v| v.pos == view.right_bottom()))
            })
            .expect("the view's background mesh");
        // The gizmo's centre ball: a 6 px disc with a grey rim (`gizmo::show_with`).
        let ball = h
            .shapes
            .iter()
            .position(|s| {
                matches!(&s.shape, egui::Shape::Circle(c)
                    if c.radius == 6.0 && c.stroke == egui::Stroke::new(1.5, egui::Color32::from_gray(60)) && view.contains(c.center))
            })
            .expect("the gizmo is painted");
        assert!(background < ball, "the gizmo (shape {ball}) is painted after the view's background (shape {background})");
    }

    /// Form jobs run whichever views draw the cage: Finish on the card of a tiled window starts its
    /// worker there, and its result lands without the window going back to one view.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn finish_on_the_card_of_a_tiled_window_lands() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("tab.view.layout", json!({"layout":"side_by_side","window":0})).unwrap();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":0})).unwrap();
        settle(&mut h);
        assert!(crate::view_tiles::shown(&h.app), "the window shows its views tiled");
        let features = h.app.session.doc.features.len();
        crate::test_support::click(&mut h, "forms_finish");
        assert!(app_finishing(&h.app), "the card's Finish starts its worker: {:?}", h.app.status);
        for _ in 0..20 {
            if h.app.session.forms_prototype.is_none() {
                break;
            }
            wait_for_workers(&mut h.app);
            h.frame();
        }
        assert!(h.app.session.forms_prototype.is_none(), "Finish landed in the tiled window: {:?}", h.app.status);
        assert!(crate::view_tiles::shown(&h.app), "still tiled");
        assert_eq!(h.app.session.doc.features.len(), features + 1, "the Form feature was added");
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn app_finishing(app: &SolveApp) -> bool {
        (app.forms_prototype.pending.is_some() && finish::pending_label(app) == "forms.prototype.fitting") || app.session.forms_prototype.is_none()
    }

    #[test]
    fn fast_first_move_keeps_the_pressed_gizmo_axis() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.forms_prototype.elements.insert(Element::Vertex(12));
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        settle(&mut h);

        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let original = form.surface.vertices[12];
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let from = crate::gizmo::handle_point("z", Vec3::ZERO, 0.0).unwrap();
        let start = proj.to_screen(from).unwrap();
        let distance = from.dist(original) * 0.5;
        let end = proj.to_screen(from + Vec3::Z * distance).unwrap();
        assert!(end.distance(start) > 12.0);
        assert!(crate::gizmo::contains_pointer(&proj, &triad(&h.app).unwrap(), start));
        assert!(!crate::gizmo::contains_pointer(&proj, &triad(&h.app).unwrap(), end));

        h.frame_with(vec![egui::Event::PointerMoved(start)]);
        h.frame_with(crate::test_support::pointer(start, true));
        h.frame_with(vec![egui::Event::PointerMoved(end)]);
        let shown = transform_feedback::current(&h.app).unwrap();
        assert!(matches!(shown.value, transform_feedback::Value::Move(delta) if delta.dist(Vec3::Z * distance) < 1e-5));
        h.frame_with(crate::test_support::pointer(end, false));
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert!(form.surface.vertices[12].dist(original + Vec3::Z * distance) < 1e-5);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
    }

    #[test]
    fn invert_selection_key_waits_while_a_drag_holds_the_targets_of_its_press() {
        let (mut app, proj, start, id) = snap_plane();
        let ctx = egui::Context::default();
        let (key, mods) = (egui::Key::I, egui::Modifiers::COMMAND | egui::Modifiers::ALT);
        app.keymap.custom.insert("select.invert".into(), vec![crate::keymap::key_name(key, mods)]);
        // A cage drag moves the point taken at the press; the key is consumed, so it can't reach
        // the bodies' Invert Selection, and the selection stays what the drag moves.
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        assert!(app.forms_prototype.drag.is_some());
        let held: BTreeSet<_> = [Element::Vertex(id)].into_iter().collect();
        assert_eq!(app.forms_prototype.elements, held);
        assert!(shortcut(&mut app, &ctx, key, mods));
        assert_eq!(app.forms_prototype.elements, held);
        // Select All waits the same way.
        assert!(shortcut(&mut app, &ctx, egui::Key::A, egui::Modifiers::COMMAND));
        assert_eq!(app.forms_prototype.elements, held);
        // A gizmo drag holds its targets the same way.
        app.forms_prototype.gizmo_drag = app.forms_prototype.drag.take();
        assert!(!transform_job::active(&app) && !tools::active(&app) && !tool_panel::active(&app));
        assert!(shortcut(&mut app, &ctx, key, mods));
        assert_eq!(app.forms_prototype.elements, held);
        // With no drag left, the key inverts: the other 24 points of the 5 by 5 face.
        app.forms_prototype.gizmo_drag = None;
        assert!(shortcut(&mut app, &ctx, key, mods));
        assert_eq!(app.forms_prototype.elements.len(), 24);
        assert!(!app.forms_prototype.elements.contains(&Element::Vertex(id)));
        // A released Shift-drag extrusion still lands on the faces of its press; until its last
        // update is accepted, a changed selection would no longer show what it extruded.
        app.forms_prototype.pick = Pick::Face;
        app.forms_prototype.axis = Axis::Z;
        app.forms_prototype.translation_snap.enabled = false;
        app.forms_prototype.elements.clear();
        selection::sync(&mut app);
        let form = app.session.forms_prototype.as_ref().unwrap();
        let face = 5;
        let center = form.logical.faces[face].iter().map(|&i| form.surface.vertices[i]).fold(Vec3::ZERO, |a, p| a + p) / 4.0;
        begin_drag(&mut app, &proj, proj.to_screen(center).unwrap(), egui::Modifiers::SHIFT);
        assert!(app.forms_prototype.drag.as_ref().unwrap().extrude);
        pull_with_modifiers(&mut app, proj.to_screen(center + Vec3::Z * 1.3).unwrap(), egui::Modifiers::SHIFT);
        assert!(extrusion::release(&mut app));
        app.forms_prototype.drag = None;
        assert!(extrusion::active(&app));
        assert!(app.forms_prototype.gizmo_drag.is_none() && !transform_job::active(&app));
        let held: BTreeSet<_> = [Element::Face(face)].into_iter().collect();
        assert_eq!(app.forms_prototype.elements, held);
        assert!(shortcut(&mut app, &ctx, key, mods));
        assert_eq!(app.forms_prototype.elements, held);
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(!extrusion::active(&app), "{:?}", app.status);
        assert_eq!(app.forms_prototype.elements, held);
    }

    #[test]
    fn translation_snap_shift_extrusion_uses_the_same_increment_once() {
        let (mut app, proj, _, _) = snap_plane();
        let ctx = egui::Context::default();
        app.forms_prototype.pick = Pick::Face;
        app.forms_prototype.axis = Axis::Z;
        let form = app.session.forms_prototype.as_ref().unwrap();
        let source = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let face = 5;
        let center = form.logical.faces[face].iter().map(|&i| form.surface.vertices[i]).fold(Vec3::ZERO, |a, p| a + p) / 4.0;
        let start = proj.to_screen(center).unwrap();
        assert_eq!(surface::nearest(&app, &proj, start), Some(Element::Face(face)));
        begin_drag(&mut app, &proj, start, egui::Modifiers::SHIFT);
        assert!(app.forms_prototype.drag.as_ref().unwrap().extrude);
        pull_with_modifiers(&mut app, proj.to_screen(center + Vec3::Z * 1.3).unwrap(), egui::Modifiers::SHIFT);
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage.faces.len(), source.cage.faces.len() + 4, "{:?}", app.status);
        let cap = form.logical.faces[face].iter().map(|&i| form.surface.vertices[i]).fold(Vec3::ZERO, |a, p| a + p) / 4.0;
        assert!((cap - center - Vec3::Z * 2.0).len() < 1e-6, "snapped cap={cap:?}, original={center:?}, status={:?}", app.status);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        assert!(extrusion::active(&app), "the first accepted displacement must retain the live gesture");
        pull_with_modifiers(&mut app, proj.to_screen(center + Vec3::Z * 3.3).unwrap(), egui::Modifiers::SHIFT);
        assert!(extrusion::release(&mut app));
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(!extrusion::active(&app));
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage.faces.len(), source.cage.faces.len() + 4, "updating the same gesture must not add another extrusion");
        let cap = form.logical.faces[face].iter().map(|&i| form.surface.vertices[i]).fold(Vec3::ZERO, |a, p| a + p) / 4.0;
        assert!((cap - center - Vec3::Z * 4.0).len() < 1e-6, "snapped cap={cap:?}, original={center:?}, status={:?}", app.status);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        let extruded = form.definition();
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        app.session.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), extruded);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }
    #[test]
    fn translation_snap_invalid_input_is_atomic_and_off_retains_free_drag() {
        assert!(!translation_snap::State::default().enabled);
        let (mut app, proj, start, id) = snap_plane();
        let before = app.session.forms_prototype.as_ref().unwrap().inspect();
        for value in ["0 mm", "-1 mm", "not a length", "1e300 mm"] {
            app.forms_prototype.translation_snap.increment = value.into();
            begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
            assert!(app.forms_prototype.drag.is_none());
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
        }
        assert!(
            translation_snap::gizmo(&app, &proj, Vec3::ZERO, [Vec3::X, Vec3::Y, Vec3::Z], crate::gizmo::Handle::Ring(2), false).unwrap().is_none()
        );
        assert!(
            translation_snap::gizmo(&app, &proj, Vec3::ZERO, [Vec3::X, Vec3::Y, Vec3::Z], crate::gizmo::Handle::Axis(0), false).unwrap().is_none()
        );
        app.forms_prototype.translation_snap.enabled = false;
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        let from = app.session.forms_prototype.as_ref().unwrap().surface.vertices[id];
        pull_with_modifiers(&mut app, proj.to_screen(from + Vec3::X * 1.3).unwrap(), egui::Modifiers::NONE);
        assert!(app.session.forms_prototype.as_ref().unwrap().surface.vertices[id].dist(from + Vec3::X * 1.3) < 1e-6);
    }
    #[test]
    fn translation_snap_hierarchy_and_mirror_constraints_survive_pointer_undo() {
        let (mut app, _, _, _) = snap_plane();
        app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        fit(&mut app);
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        let source = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let (id, point, start) = form
            .surface
            .vertices
            .iter()
            .enumerate()
            .filter(|(i, p)| form.selectable_control(*i) && p.x > 0.1)
            .find_map(|(id, &p)| {
                let at = proj.to_screen(p)?;
                (surface::nearest(&app, &proj, at) == Some(Element::Vertex(id))).then_some((id, p, at))
            })
            .unwrap();
        app.forms_prototype.axis = Axis::Z;
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        pull_with_modifiers(&mut app, proj.to_screen(point + Vec3::Z * 1.3).unwrap(), egui::Modifiers::NONE);
        #[cfg(not(target_arch = "wasm32"))]
        transform_job::flush_for_test(&mut app, &egui::Context::default()).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(form.surface.vertices[id].dist(point + Vec3::Z * 2.0) < 1e-6);
        form.symmetry.as_ref().unwrap().validate_reflection(&form.cage).unwrap();
        assert_eq!(form.hierarchy.as_ref().unwrap().leaves, source.hierarchy.as_ref().unwrap().leaves);
        assert_eq!(form.hierarchy.as_ref().unwrap().controls, source.hierarchy.as_ref().unwrap().controls);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn hierarchical_pointer() -> (SolveApp, Proj, Vec3, usize) {
        let (mut app, _, _, _) = snap_plane();
        app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        fit(&mut app);
        app.cam.fov = 0.0;
        app.forms_prototype.axis = Axis::Z;
        app.forms_prototype.translation_snap.enabled = false;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        let (id, point) = form
            .surface
            .vertices
            .iter()
            .copied()
            .enumerate()
            .find(|(id, point)| {
                form.selectable_control(*id)
                    && proj.to_screen(*point).is_some_and(|screen| surface::nearest(&app, &proj, screen) == Some(Element::Vertex(*id)))
            })
            .unwrap();
        begin_drag(&mut app, &proj, proj.to_screen(point).unwrap(), egui::Modifiers::NONE);
        (app, proj, point, id)
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hierarchical_pointer_discards_a_superseded_worker_and_keeps_one_authored_checkpoint() {
        let (mut app, proj, point, vertex) = hierarchical_pointer();
        let ctx = egui::Context::default();
        let at = |distance| proj.to_screen(point + Vec3::Z * distance).unwrap();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        pull(&mut app, at(1.4));
        let (first, old_result) = transform_job::hold_for_test(&mut app).unwrap();
        pull(&mut app, at(3.4));
        assert!(old_result.send(first.compute().map_err(|error| error.to_string())).is_ok());
        assert_eq!(transform_feedback::current(&app).unwrap().phase, transform_feedback::Phase::Requested);
        transform_job::tick(&mut app, &ctx);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        transform_job::flush_for_test(&mut app, &ctx).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(form.surface.vertices[vertex].dist(point + Vec3::Z * 3.4) < 1e-5);
        assert_eq!(form.inspect()["undo"], undo + 1);
        assert!(app.forms_prototype.drag.as_ref().unwrap().authored);

        pull(&mut app, at(5.2));
        let (latest, result) = transform_job::hold_for_test(&mut app).unwrap();
        let latest = latest.compute().map_err(|error| error.to_string());
        cancel_transform_gesture(&mut app, &ctx, egui::Id::unique("cancel_pending_transform"));
        assert!(result.send(latest).is_err(), "Escape discards the pending result receiver");
        assert!(!transform_job::active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn released_hierarchical_transform_waits_for_a_permit_retained_by_an_abandoned_editor() {
        let (mut abandoned, proj, point, _) = hierarchical_pointer();
        let gate = abandoned.forms_prototype.transform_job.gate.clone();
        let permit = extrusion::WorkerPermit::acquire(gate.clone()).unwrap();
        pull(&mut abandoned, proj.to_screen(point + Vec3::Z * 1.4).unwrap());
        let (_, abandoned_result) = transform_job::hold_for_test(&mut abandoned).unwrap();
        *abandoned.forms_prototype = Default::default();
        assert!(abandoned_result.send(Err("abandoned fixture".into())).is_err());

        let (mut app, proj, point, vertex) = hierarchical_pointer();
        app.forms_prototype.transform_job.gate = gate;
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let ctx = egui::Context::default();
        pull(&mut app, proj.to_screen(point + Vec3::Z * 2.4).unwrap());
        app.forms_prototype.drag = None;
        transform_job::release(&mut app);
        transform_job::tick(&mut app, &ctx);
        assert!(transform_job::released(&app));
        assert_eq!(transform_job::inspect(&app)["pending"], false);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        drop(permit);
        transform_job::flush_for_test(&mut app, &ctx).unwrap();
        assert!(!transform_job::active(&app));
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(form.surface.vertices[vertex].dist(point + Vec3::Z * 2.4) < 1e-5);
        assert_eq!(form.inspect()["undo"], undo + 1);
    }

    #[test]
    fn translation_snap_ball_and_oriented_planes_do_not_leak_normal_motion() {
        let (mut app, _, _, _) = snap_plane();
        app.cam.fov = 0.7;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let center = Vec3::new(7.0, 3.0, 2.0);
        let normal = proj.ray(proj.to_screen(center).unwrap()).1;
        let (right, _, _) = proj.cam.basis();
        let x = (right - normal * right.dot(normal)).normalized().unwrap();
        let y = x.cross(normal).normalized().unwrap();
        let snap = translation_snap::gizmo(&app, &proj, center, [Vec3::X, Vec3::Y, Vec3::Z], crate::gizmo::Handle::Ball, true).unwrap().unwrap();
        let moved = translation_snap::apply(Some(&snap), x * 3.3 + y * 1.3, false).unwrap();
        assert!(moved.dist(x * 4.0 + y * 2.0) < 1e-9);
        assert!(moved.dot(normal).abs() < 1e-9);
        assert!(translation_snap::apply(Some(&snap), Vec3::new(f64::INFINITY, 0.0, 0.0), false).is_err());
        assert!(translation_snap::gizmo(&app, &proj, center, [Vec3::X, Vec3::Y, Vec3::Z], crate::gizmo::Handle::Axis(usize::MAX), true).is_err());
    }

    /// A 20 mm sheet on XY centred on the origin (points 5 mm apart) beside a 4 mm box whose
    /// corner is at (11, -2, 0), fitted in an orthographic 900 × 700 view, with Snap to points on.
    fn point_snap_sheet() -> (SolveApp, Proj) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let target = json!({"length":4,"width":4,"height":4,"corner":[11,-2,0],"operation":"new","body_name":"Target"});
        app.session.execute("solid.box", &target).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        fit(&mut app);
        app.cam.fov = 0.0;
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.point_snap.enabled = true;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        (app, proj)
    }
    fn sheet_point(app: &SolveApp, at: Vec3) -> usize {
        let vertices = &app.session.forms_prototype.as_ref().unwrap().surface.vertices;
        vertices.iter().position(|p| p.dist(at) < 1e-9).unwrap_or_else(|| panic!("no sheet point at {at:?}: {vertices:?}"))
    }
    #[test]
    fn point_snap_lands_a_view_plane_drag_exactly_on_a_form_point_or_a_body_corner() {
        assert!(!point_snap::State::default().enabled, "Snap to points is off until it is turned on");
        let (mut app, proj) = point_snap_sheet();
        let centre = sheet_point(&app, Vec3::ZERO);
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let point = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().surface.vertices[centre];
        // Two pixels right of and one below where a point is on screen: within the reach.
        let near = |at: Vec3| proj.to_screen(at).unwrap() + egui::vec2(2.0, 1.0);
        let surface = |app: &SolveApp, id: usize| app.session.forms_prototype.as_ref().unwrap().surface.vertices[id];
        let (rim, beside) = (sheet_point(&app, Vec3::new(10.0, 0.0, 0.0)), sheet_point(&app, Vec3::new(5.0, 0.0, 0.0)));
        begin_drag(&mut app, &proj, proj.to_screen(Vec3::ZERO).unwrap(), egui::Modifiers::NONE);
        assert!(app.forms_prototype.drag.as_ref().unwrap().point_snap.is_some());
        // Onto the sheet's rim point at (10, 0, 0): exactly there, and marked as a point. It shares
        // no face with the centre, so the surface solve leaves it where it is.
        pull(&mut app, near(Vec3::new(10.0, 0.0, 0.0)));
        assert_eq!(point(&app), Vec3::new(10.0, 0.0, 0.0), "{:?}", app.status);
        assert!(surface(&app, rim).dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-9, "{:?}", surface(&app, rim));
        assert_eq!(point_snap::inspect(&app), json!({"at":[10.0,0.0,0.0],"kind":"vertex"}));
        // The point at (5, 0, 0) shares a face with the centre: the solve that puts the centre's
        // surface point there moves its cage point 9/4 as far, which takes that neighbour's surface
        // point along by 4/36 of it, to (6.25, 0, 0). It is no target: the point follows the pointer.
        pull(&mut app, near(Vec3::new(5.0, 0.0, 0.0)));
        assert!(point_snap::inspect(&app).is_null(), "snapped to {}, which went on to {:?}", point_snap::inspect(&app), surface(&app, beside));
        assert!(proj.to_screen(point(&app)).unwrap().distance(near(Vec3::new(5.0, 0.0, 0.0))) < 0.01);
        // Halfway to the rim no point is in reach: the point follows the pointer in the view plane.
        let halfway = proj.to_screen(Vec3::new(7.5, 0.0, 0.0)).unwrap();
        pull(&mut app, halfway);
        assert!(proj.to_screen(point(&app)).unwrap().distance(halfway) < 0.01);
        assert!(point_snap::inspect(&app).is_null());
        // Where the point started is no target: the moving points never snap onto themselves.
        pull(&mut app, near(Vec3::ZERO));
        assert!(proj.to_screen(point(&app)).unwrap().distance(near(Vec3::ZERO)) < 0.01);
        assert!(point_snap::inspect(&app).is_null());
        // The bypass modifier keeps the drag free beside the point.
        pull_with_modifiers(&mut app, near(Vec3::new(10.0, 0.0, 0.0)), egui::Modifiers::COMMAND);
        assert!(proj.to_screen(point(&app)).unwrap().distance(near(Vec3::new(10.0, 0.0, 0.0))) < 0.01);
        assert_ne!(point(&app), Vec3::new(10.0, 0.0, 0.0));
        assert!(point_snap::inspect(&app).is_null());
        // Onto the box's corner, out of the sheet's plane's way: exactly there.
        pull(&mut app, near(Vec3::new(11.0, -2.0, 0.0)));
        assert_eq!(point(&app), Vec3::new(11.0, -2.0, 0.0));
        assert_eq!(point_snap::inspect(&app)["at"], json!([11.0, -2.0, 0.0]));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64(), Some(undo + 1));
        app.forms_prototype.drag = None;
        assert!(point_snap::inspect(&app).is_null());

        // An axis constraint keeps its own snapping: no snap to points.
        app.forms_prototype.axis = Axis::X;
        let rim = sheet_point(&app, Vec3::new(10.0, 0.0, 0.0));
        begin_drag(&mut app, &proj, proj.to_screen(Vec3::new(10.0, 0.0, 0.0)).unwrap(), egui::Modifiers::NONE);
        assert_eq!(app.forms_prototype.drag.as_ref().unwrap().indices, vec![rim]);
        assert!(app.forms_prototype.drag.as_ref().unwrap().point_snap.is_none());
        pull(&mut app, near(Vec3::new(11.0, -2.0, 0.0)));
        assert!(point_snap::inspect(&app).is_null());
        // Of the gizmo, only a move on its centre ball snaps to points.
        assert!(point_snap::gizmo(&app, crate::gizmo::Handle::Ball, true).is_some());
        assert!(point_snap::gizmo(&app, crate::gizmo::Handle::Ball, false).is_none());
        assert!(point_snap::gizmo(&app, crate::gizmo::Handle::Axis(0), true).is_none());
        assert!(point_snap::gizmo(&app, crate::gizmo::Handle::Plane(2), true).is_none());
        app.forms_prototype.point_snap.enabled = false;
        assert!(point_snap::gizmo(&app, crate::gizmo::Handle::Ball, true).is_none());
        app.forms_prototype.axis = Axis::View;
        assert!(point_snap::pointer(&app, false).is_none());
    }
    #[test]
    fn point_snap_lands_the_gizmo_centre_ball_on_a_body_corner() {
        let mut h = crate::scenario::Harness::new();
        let target = json!({"length":4,"width":4,"height":4,"corner":[11,-2,0],"operation":"new","body_name":"Target"});
        h.app.run("solid.box", target).unwrap();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        let centre = sheet_point(&h.app, Vec3::ZERO);
        h.app.forms_prototype.elements.insert(Element::Vertex(centre));
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        h.app.forms_prototype.point_snap.enabled = true;
        settle(&mut h);
        let undo = h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let start = proj.to_screen(crate::gizmo::handle_point("ball", Vec3::ZERO, 0.0).unwrap()).unwrap();
        let end = proj.to_screen(Vec3::new(11.0, -2.0, 0.0)).unwrap() + egui::vec2(2.0, 1.0);
        h.call("ui.drag", json!({"x0":start.x,"y0":start.y,"x1":end.x,"y1":end.y,"steps":8}));
        crate::test_support::play(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert!(form.surface.vertices[centre].dist(Vec3::new(11.0, -2.0, 0.0)) < 1e-9, "{:?} {:?}", form.surface.vertices[centre], h.app.status);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
    }
    /// With Cage chosen, a drag moves the control point: it, not its point on the surface, lands on
    /// a body's corner or on another control point, and one that shares a face with it stays.
    #[test]
    fn point_snap_lands_a_dragged_control_point_in_cage() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        // Wide enough that the middles of its edges are out of reach on screen from its corner.
        let target = json!({"length":12,"width":12,"height":12,"corner":[60,-2,0],"operation":"new","body_name":"Target"});
        app.session.execute("solid.box", &target).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":2})).unwrap();
        app.ui.forms_cage = true;
        app.forms_prototype.cage_shown = true;
        fit(&mut app);
        app.cam.fov = 0.0;
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.point_snap.enabled = true;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let (id, from) = outer_control(&app, &proj);
        let controls = app.session.forms_prototype.as_ref().unwrap().control_positions();
        let skin = app.session.forms_prototype.as_ref().unwrap().surface.vertices.clone();
        let screen = |at: Vec3| proj.to_screen(at).unwrap();
        assert!(screen(from).distance(screen(skin[id])) > 20.0, "the control point stands well off the surface");
        begin_drag_hit(&mut app, &proj, screen(from), egui::Modifiers::NONE, Element::Vertex(id));
        assert!(app.forms_prototype.drag.as_ref().unwrap().control);
        // A shown control point of a face the dragged one is on, alone where it is on screen.
        let beside = {
            let form = app.session.forms_prototype.as_ref().unwrap();
            let faces = form.logical.faces.iter().filter(|face| face.contains(&id));
            let alone = |v: usize| (0..controls.len()).all(|w| w == v || screen(controls[w]).distance(screen(controls[v])) > 25.0);
            let shown = |v: &usize| *v != id && alone(*v) && surface::visible(&app, &proj, controls[*v]);
            faces.flatten().copied().find(shown).unwrap()
        };
        let near = controls[beside] - from + proj.cam.basis().0 * 1e-3;
        let landed = point_snap::snap(&mut app, false, near, &proj, false).unwrap();
        assert!((from + landed).dist(controls[beside]) < 1e-9, "{landed:?}");
        // Where a point on the surface is, no control point is: nothing to land on.
        let off = skin[id] - from;
        let found = point_snap::snap(&mut app, false, off, &proj, false);
        assert!(found.is_none_or(|landed| (from + landed).dist(skin[id]) > 1e-3), "{found:?}");
        // Onto the body's corner: the control point is exactly there, in one undo step, and the
        // others stay.
        let (corner, undo) = (Vec3::new(60.0, -2.0, 0.0), undo_steps(&app));
        pull(&mut app, screen(corner) + egui::vec2(2.0, 1.0));
        assert_eq!(point_snap::inspect(&app)["at"], json!([60.0, -2.0, 0.0]), "{:?}", app.status);
        let form = app.session.forms_prototype.as_ref().unwrap();
        for (v, now) in form.control_positions().into_iter().enumerate() {
            let expected = if v == id { corner } else { controls[v] };
            assert!(now.dist(expected) < 1e-9, "control point {v} is at {now:?}, not {expected:?}");
        }
        assert!(form.surface.vertices[id].dist(corner) > 1.0, "the surface stays off its control point");
        assert_eq!(undo_steps(&app), undo + 1);
    }
    #[test]
    fn point_snap_reads_where_the_points_start_even_when_the_first_pull_is_free() {
        let (mut app, proj) = point_snap_sheet();
        let centre = sheet_point(&app, Vec3::ZERO);
        let point = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().surface.vertices[centre];
        let near = |at: Vec3| proj.to_screen(at).unwrap() + egui::vec2(2.0, 1.0);
        begin_drag(&mut app, &proj, proj.to_screen(Vec3::ZERO).unwrap(), egui::Modifiers::NONE);
        // The first pull holds the bypass and moves the centre freely to (-2.5, 7.5, 0).
        let first = proj.to_screen(Vec3::new(-2.5, 7.5, 0.0)).unwrap();
        pull_with_modifiers(&mut app, first, egui::Modifiers::COMMAND);
        assert!(proj.to_screen(point(&app)).unwrap().distance(first) < 0.01, "{:?}", app.status);
        // A move of (13.5, -9.5, 0) from the start would take a point read where the first pull
        // left the centre onto the box's corner at (11, -2, 0); the centre itself goes to
        // (13.5, -9.5, 0), which nothing is near. It must not snap.
        pull(&mut app, near(Vec3::new(13.5, -9.5, 0.0)));
        assert!(point_snap::inspect(&app).is_null(), "snapped to {} with the centre at {:?}", point_snap::inspect(&app), point(&app));
        assert!(proj.to_screen(point(&app)).unwrap().distance(near(Vec3::new(13.5, -9.5, 0.0))) < 0.01);
        // Near the corner itself the centre lands exactly on it.
        pull(&mut app, near(Vec3::new(11.0, -2.0, 0.0)));
        assert_eq!(point(&app), Vec3::new(11.0, -2.0, 0.0), "{:?}", app.status);
    }
    #[test]
    fn point_snap_leaves_frozen_points_and_mirrored_copies_that_cannot_land_out() {
        // A frozen point in the selection stays put, so neither it nor the middle of the
        // selection is a point that lands.
        let (mut app, proj) = point_snap_sheet();
        let near = |at: Vec3| proj.to_screen(at).unwrap() + egui::vec2(2.0, 1.0);
        let (centre, rim) = (sheet_point(&app, Vec3::ZERO), sheet_point(&app, Vec3::new(-10.0, 5.0, 0.0)));
        app.session.execute("form.prototype.freeze", &json!({"vertices":[rim]})).unwrap();
        app.forms_prototype.elements = BTreeSet::from([Element::Vertex(centre), Element::Vertex(rim)]);
        selection::sync(&mut app);
        begin_drag(&mut app, &proj, proj.to_screen(Vec3::ZERO).unwrap(), egui::Modifiers::NONE);
        assert_eq!(app.forms_prototype.drag.as_ref().unwrap().indices.len(), 2);
        // A move of (21, -7, 0) would take the frozen rim point onto the box's corner at
        // (11, -2, 0), and the middle of the two, (-5, 2.5, 0), to (16, -4.5, 0); the centre goes
        // to (21, -7, 0).
        pull(&mut app, near(Vec3::new(21.0, -7.0, 0.0)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(
            point_snap::inspect(&app).is_null(),
            "snapped to {} with the centre at {:?}",
            point_snap::inspect(&app),
            form.surface.vertices[centre]
        );
        assert_eq!(form.control_positions()[rim], Vec3::new(-10.0, 5.0, 0.0), "the frozen cage point stays");

        // Mirrored about x = 0: the centre lies on the mirror plane, which holds it, so it does not
        // land where it is pulled; nor do a point and its mirror image moved together, which
        // meet halfway. A rim point whose image is not selected lands exactly.
        let drag_to_corner = |selection: &[Vec3], grab: Vec3| {
            let (mut app, proj) = point_snap_sheet();
            app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
            let ids: BTreeSet<usize> = selection.iter().map(|&at| sheet_point(&app, at)).collect();
            let grabbed = sheet_point(&app, grab);
            app.forms_prototype.elements = ids.iter().map(|&id| Element::Vertex(id)).collect();
            selection::sync(&mut app);
            begin_drag(&mut app, &proj, proj.to_screen(grab).unwrap(), egui::Modifiers::NONE);
            assert_eq!(app.forms_prototype.drag.as_ref().unwrap().indices.iter().copied().collect::<BTreeSet<_>>(), ids);
            pull(&mut app, proj.to_screen(Vec3::new(11.0, -2.0, 0.0)).unwrap() + egui::vec2(2.0, 1.0));
            (point_snap::inspect(&app), app.session.forms_prototype.as_ref().unwrap().surface.vertices[grabbed])
        };
        let (snapped, at) = drag_to_corner(&[Vec3::ZERO], Vec3::ZERO);
        assert!(snapped.is_null(), "snapped to {snapped} with the centre at {at:?}");
        let (snapped, at) = drag_to_corner(&[Vec3::new(-5.0, 5.0, 0.0), Vec3::new(5.0, 5.0, 0.0)], Vec3::new(5.0, 5.0, 0.0));
        assert!(snapped.is_null(), "snapped to {snapped} with the grabbed point at {at:?}");
        let (snapped, at) = drag_to_corner(&[Vec3::new(10.0, -5.0, 0.0)], Vec3::new(10.0, -5.0, 0.0));
        assert!(at.dist(Vec3::new(11.0, -2.0, 0.0)) < 1e-9, "{at:?}");
        assert_eq!(snapped["at"], json!([11.0, -2.0, 0.0]));
    }
    #[test]
    fn point_snap_never_lands_a_fixed_rim_handle_of_a_form_surface() {
        // A Form Surface on the top cap (z = 2) of a 3 mm cylinder, seen from above, beside a 4 mm
        // box whose corner is at (11, -2, 0). The surface solve never moves the rim handles' cage
        // points, so a selected rim handle, and the middle of a selection holding one, never lands.
        let surface_form = || {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.session.execute("solid.cylinder", &json!({"radius":3,"height":2,"body_name":"Support"})).unwrap();
            let body = app.session.model.state().bodies[0].body.clone();
            let top = (0..body.face_count()).find(|&id| body.planar_face(id).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
            let target = json!({"length":4,"width":4,"height":4,"corner":[11,-2,0],"operation":"new","body_name":"Target"});
            app.session.execute("solid.box", &target).unwrap();
            app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0})).unwrap();
            live_cad::install_for_test(&mut app);
            fit(&mut app);
            app.cam.fov = 0.0;
            app.cam.pitch = std::f64::consts::FRAC_PI_2;
            app.cam.yaw = 0.0;
            app.forms_prototype.pick = Pick::Vertex;
            app.forms_prototype.point_snap.enabled = true;
            let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
            let form = app.session.forms_prototype.as_ref().unwrap();
            let boundary = form.profile.as_ref().unwrap().boundary();
            let at = |id: usize| form.surface.vertices[id];
            // The rim handle furthest towards the box, and the inner point nearest the cap's middle.
            let middle = boundary.iter().map(|&id| at(id)).fold(Vec3::ZERO, |a, p| a + p) / boundary.len() as f64;
            let rim = boundary.iter().copied().max_by(|&a, &b| at(a).x.total_cmp(&at(b).x)).unwrap();
            let inner = (0..form.logical.points.len())
                .filter(|id| !boundary.contains(id) && form.selectable_control(*id))
                .min_by(|&a, &b| at(a).dist(middle).total_cmp(&at(b).dist(middle)))
                .unwrap();
            let (rim_at, inner_at) = (at(rim), at(inner));
            app.forms_prototype.elements = BTreeSet::from([Element::Vertex(rim), Element::Vertex(inner)]);
            selection::sync(&mut app);
            begin_drag(&mut app, &proj, proj.to_screen(inner_at).unwrap(), egui::Modifiers::NONE);
            assert_eq!(app.forms_prototype.drag.as_ref().unwrap().indices.iter().copied().collect::<BTreeSet<_>>(), BTreeSet::from([rim, inner]));
            (app, proj, rim, inner, rim_at, inner_at)
        };
        // The middle of the box's vertical edge at (11, -2), at the cap's height: from above it
        // covers the corners below and above it, and it is the one at the moving points' depth.
        let target = Vec3::new(11.0, -2.0, 2.0);
        let near = |proj: &Proj, at: Vec3| proj.to_screen(at).unwrap() + egui::vec2(2.0, 1.0);
        // Pulled so that the rim handle would reach the target: the inner point and the middle of
        // the two end up left of the box, near nothing, and the rim handle's cage point stays.
        // No snap (before the rim handles were left out, it snapped there and only the inner point
        // moved).
        let (mut app, proj, rim, inner, rim_at, inner_at) = surface_form();
        let rim_cage = app.session.forms_prototype.as_ref().unwrap().control_positions()[rim];
        pull(&mut app, near(&proj, inner_at + (target - rim_at)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(
            point_snap::inspect(&app).is_null(),
            "snapped to {} with the rim handle at {:?} and the inner point at {:?}",
            point_snap::inspect(&app),
            form.surface.vertices[rim],
            form.surface.vertices[inner]
        );
        assert_eq!(form.control_positions()[rim], rim_cage, "the rim handle's cage point stays");
        // Pulled so that the inner point reaches the target: it lands there.
        let (mut app, proj, _, inner, _, inner_at) = surface_form();
        pull(&mut app, near(&proj, target));
        assert_eq!(point_snap::inspect(&app)["at"], json!([11.0, -2.0, 2.0]), "{:?}", app.status);
        let landed = app.session.forms_prototype.as_ref().unwrap().surface.vertices[inner];
        assert!(landed.dist(target) < 1e-9, "the inner point from {inner_at:?} went to {landed:?}");
    }
    #[test]
    fn point_snap_tries_every_point_of_a_large_selection() {
        // A whole 32 mm sheet of 17 × 17 points (2 mm apart) dragged, seen from above: the point
        // with the highest number, a corner, is past the first 256 the drag moves. A 4 mm box
        // sits off that corner so that the corner alone can reach it: every other point of the
        // sheet lands on the far side of the box's nearest corner.
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[32,32,1],"segments":[16,16,1],"levels":0})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let cage = form.control_positions();
        assert_eq!(cage.len(), 289);
        let corner = (0..cage.len()).rev().find(|&id| cage[id].x.abs() > 15.999 && cage[id].y.abs() > 15.999).unwrap();
        let (sx, sy) = (cage[corner].x.signum(), cage[corner].y.signum());
        // The box corner nearest the sheet's corner, 6 mm beyond it on both axes.
        let target = Vec3::new(sx * 22.0, sy * 22.0, 0.0);
        let low = |s: f64| if s > 0.0 { 22.0 } else { -26.0 };
        let box_at = json!({"length":4,"width":4,"height":4,"corner":[low(sx),low(sy),0],"operation":"new","body_name":"Target"});
        app.session.execute("solid.box", &box_at).unwrap();
        fit(&mut app);
        app.cam.fov = 0.0;
        app.cam.pitch = std::f64::consts::FRAC_PI_2;
        app.cam.yaw = 0.0;
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.point_snap.enabled = true;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        let ids = 0..form.logical.points.len();
        app.forms_prototype.elements = ids.map(Element::Vertex).collect();
        selection::sync(&mut app);
        let centre = sheet_point(&app, Vec3::ZERO);
        let from = app.session.forms_prototype.as_ref().unwrap().surface.vertices[corner];
        begin_drag(&mut app, &proj, proj.to_screen(Vec3::ZERO).unwrap(), egui::Modifiers::NONE);
        let drag = app.forms_prototype.drag.as_ref().unwrap();
        assert_eq!(drag.indices.len(), 289);
        assert!(drag.indices.contains(&centre));
        assert!(drag.indices.iter().position(|&id| id == corner).unwrap() >= 256, "the corner is past the first 256 moving points");
        pull(&mut app, proj.to_screen(target - from).unwrap() + egui::vec2(2.0, 1.0));
        let landed = app.session.forms_prototype.as_ref().unwrap().surface.vertices[corner];
        assert_eq!(point_snap::inspect(&app)["at"], json!([target.x, target.y, 0.0]), "the corner went to {landed:?}; {:?}", app.status);
        assert!(landed.dist(target) < 1e-9, "{landed:?}");
    }
    #[test]
    fn point_snap_lands_on_a_sketch_on_another_copy_of_its_part() {
        // A component holding only a sketch line from (11, -2) to (14, -5) on XY, copied 8 mm up
        // in Y: the copy's end (11, 6, 0) is drawn, so the sheet's middle lands on it.
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name":"B","grounded":false})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Target"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[11,-2],[14,-5]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        let first = h.app.session.doc.occurrences[0].id;
        h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[0,8,0]})).unwrap();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.forms_prototype.pick = Pick::Vertex;
        h.app.forms_prototype.point_snap.enabled = true;
        settle(&mut h);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let centre = sheet_point(&h.app, Vec3::ZERO);
        begin_drag(&mut h.app, &proj, proj.to_screen(Vec3::ZERO).unwrap(), egui::Modifiers::NONE);
        pull(&mut h.app, proj.to_screen(Vec3::new(11.0, 6.0, 0.0)).unwrap() + egui::vec2(2.0, 1.0));
        let landed = h.app.session.forms_prototype.as_ref().unwrap().surface.vertices[centre];
        assert_eq!(point_snap::inspect(&h.app)["at"], json!([11.0, 6.0, 0.0]), "the middle went to {landed:?}; {:?}", h.app.status);
        assert!(landed.dist(Vec3::new(11.0, 6.0, 0.0)) < 1e-9, "{landed:?}");
    }
    #[test]
    fn point_snap_leaves_curves_the_view_hides_out() {
        // A construction line from (11, -2) to (14, -5): in a sketch that hides its construction
        // geometry nothing is drawn there, so the sheet's middle pulled near (11, -2, 0) does not
        // snap; in one that shows it, the middle lands there.
        let pulled = |shown: bool| {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY","name":"Target"})).unwrap();
            h.app.run("sketch.line", json!({"points":[[11,-2],[14,-5]],"construction":true})).unwrap();
            h.app.run("sketch.options", json!({"show_construction":shown})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
            h.app.cam.fov = 0.0;
            h.app.forms_prototype.pick = Pick::Vertex;
            h.app.forms_prototype.point_snap.enabled = true;
            settle(&mut h);
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let centre = sheet_point(&h.app, Vec3::ZERO);
            let near = proj.to_screen(Vec3::new(11.0, -2.0, 0.0)).unwrap() + egui::vec2(2.0, 1.0);
            begin_drag(&mut h.app, &proj, proj.to_screen(Vec3::ZERO).unwrap(), egui::Modifiers::NONE);
            pull(&mut h.app, near);
            let at = h.app.session.forms_prototype.as_ref().unwrap().surface.vertices[centre];
            (point_snap::inspect(&h.app), at, proj.to_screen(at).unwrap().distance(near))
        };
        let (snapped, at, off) = pulled(false);
        assert!(snapped.is_null(), "snapped to {snapped} with the middle at {at:?}");
        assert!(off < 0.01, "the middle follows the pointer: {off} px off");
        let (snapped, at, _) = pulled(true);
        assert_eq!(snapped["at"], json!([11.0, -2.0, 0.0]), "the middle went to {at:?}");
        assert!(at.dist(Vec3::new(11.0, -2.0, 0.0)) < 1e-9, "{at:?}");
    }
    #[test]
    fn point_snap_lands_on_a_shown_sketch_point() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Target"})).unwrap();
        h.app.run("sketch.rectangle.center", json!({"center":[13,0],"corner":[11,-2]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.forms_prototype.pick = Pick::Vertex;
        h.app.forms_prototype.point_snap.enabled = true;
        settle(&mut h);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let centre = sheet_point(&h.app, Vec3::ZERO);
        let undo = h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        begin_drag(&mut h.app, &proj, proj.to_screen(Vec3::ZERO).unwrap(), egui::Modifiers::NONE);
        pull(&mut h.app, proj.to_screen(Vec3::new(11.0, -2.0, 0.0)).unwrap() + egui::vec2(2.0, 1.0));
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.surface.vertices[centre], Vec3::new(11.0, -2.0, 0.0), "{:?}", h.app.status);
        assert_eq!(point_snap::inspect(&h.app)["at"], json!([11.0, -2.0, 0.0]));
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
    }
    #[test]
    fn scale_snap_steps_gizmo_factors_from_one_and_the_bypass_keeps_them_free() {
        assert!(!translation_snap::State::default().scale_enabled, "Snap scale is off until it is turned on");
        let factors = |value| match value {
            transform_feedback::Value::Scale(factors) => factors,
            other => panic!("{other:?}"),
        };
        let asked = transform_feedback::Value::Scale([1.3, 1.0, 1.0]);
        // 1.3 is 1.2 quarter steps above one: one step, 1.25. The other axes stay exactly one.
        assert_eq!(factors(translation_snap::apply_scale(Some(0.25), asked, false).unwrap()), [1.25, 1.0, 1.0]);
        assert_eq!(translation_snap::apply_scale(Some(0.25), asked, true).unwrap(), asked);
        assert_eq!(translation_snap::apply_scale(None, asked, false).unwrap(), asked);
        let moved = transform_feedback::Value::Move(Vec3::X * 1.3);
        assert_eq!(translation_snap::apply_scale(Some(0.25), moved, false).unwrap(), moved);
        // A factor that is not finite is the numeric fields' error, not the increment's: the
        // increment was fine when the gesture began.
        let broken = transform_feedback::Value::Scale([f64::NAN, 1.0, 1.0]);
        assert_eq!(translation_snap::apply_scale(Some(0.25), broken, false), Err(tr!("forms.prototype.invalid_number").to_owned()));

        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        for value in ["0", "-0.5", "1000", "not a number"] {
            h.app.forms_prototype.translation_snap.scale_enabled = true;
            h.app.forms_prototype.translation_snap.scale_increment = value.into();
            assert!(translation_snap::scale_gizmo(&h.app, true).is_err(), "{value}");
        }
        h.app.forms_prototype.translation_snap.scale_increment = "0.25".into();
        assert_eq!(translation_snap::scale_gizmo(&h.app, true), Ok(Some(0.25)));
        assert_eq!(translation_snap::scale_gizmo(&h.app, false), Ok(None));
        // The corner face of the sheet (its outer cage point is not at (-10, -10) itself): the
        // gizmo's pivot is the middle of its four points.
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let corner = |&v: &usize| form.logical.points[v].x <= -5.0 + 1e-9 && form.logical.points[v].y <= -5.0 + 1e-9;
        let face = form.logical.faces.iter().position(|f| f.len() == 4 && f.iter().all(corner)).unwrap();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        h.app.forms_prototype.elements.insert(Element::Face(face));
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        h.app.forms_prototype.scale = true;
        settle(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let before: Vec<(usize, Vec3)> = h.app.forms_prototype.selected.iter().map(|&v| (v, form.surface.vertices[v])).collect();
        assert_eq!(before.len(), 4, "{before:?}");
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let centre = triad(&h.app).unwrap().center;
        let ball = crate::gizmo::handle_point("ball", Vec3::ZERO, 0.0).unwrap();
        let x = crate::gizmo::handle_point("x", Vec3::ZERO, 0.0).unwrap();
        let middle = before.iter().fold(Vec3::ZERO, |sum, (_, p)| sum + *p) / 4.0;
        assert!(centre.dist(middle) < 1e-9, "pivot {centre:?} of {before:?}");
        assert!(ball.dist(centre) < 1e-9, "drawn gizmo {ball:?}, pivot {centre:?}");
        // The X handle dragged 0.3 arrow lengths (its point sits at 0.75 of one) asks for 1.3.
        let to = x + Vec3::X * ((x.x - ball.x) / 0.75 * 0.3);
        let (start, end) = (proj.to_screen(x).unwrap(), proj.to_screen(to).unwrap());
        h.call("ui.drag", json!({"x0":start.x,"y0":start.y,"x1":end.x,"y1":end.y,"steps":8}));
        crate::test_support::play(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        for (v, p) in before {
            // Scaled by 1.25 along X about the pivot (not the 1.3 asked for); Y and Z unchanged.
            let want = Vec3::new(middle.x + (p.x - middle.x) * 1.25, p.y, p.z);
            assert!(form.surface.vertices[v].dist(want) < 1e-9, "{:?} from {p:?}, want {want:?}: {:?}", form.surface.vertices[v], h.app.status);
        }
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
    }
    /// A flat sheet with a corner face selected and the gizmo drawn to scale or to move, `snap`
    /// set from the arrow's length, and a drag of the gizmo's X handle that goes 0.08, 0.15 and 0.2
    /// arrow lengths, then takes Shift and ends at 0.6. Returns the harness after the release, the
    /// face's points before, the arrow's length, and the Form's face and Undo counts before.
    fn late_shift_on_the_gizmo_x_handle(
        scale: bool,
        snap: impl Fn(&mut SolveApp, f64),
    ) -> (crate::scenario::Harness, Vec<(usize, Vec3)>, f64, usize, u64) {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let corner = |&v: &usize| form.logical.points[v].x <= -5.0 + 1e-9 && form.logical.points[v].y <= -5.0 + 1e-9;
        let face = form.logical.faces.iter().position(|f| f.len() == 4 && f.iter().all(corner)).unwrap();
        let (faces, undo) = (form.cage.faces.len(), form.inspect()["undo"].as_u64().unwrap());
        h.app.forms_prototype.elements.insert(Element::Face(face));
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        h.app.forms_prototype.scale = scale;
        settle(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let before: Vec<(usize, Vec3)> = h.app.forms_prototype.selected.iter().map(|&v| (v, form.surface.vertices[v])).collect();
        assert_eq!(before.len(), 4, "{before:?}");
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let ball = crate::gizmo::handle_point("ball", Vec3::ZERO, 0.0).unwrap();
        let x = crate::gizmo::handle_point("x", Vec3::ZERO, 0.0).unwrap();
        // The X handle's point sits at 0.75 of an arrow length.
        let length = (x.x - ball.x) / 0.75;
        snap(&mut h.app, length);
        let at = |lengths: f64| proj.to_screen(x + Vec3::X * (length * lengths)).unwrap();
        let shift = egui::Modifiers { shift: true, ..Default::default() };
        let primary = egui::PointerButton::Primary;
        h.app.synthetic.extend([
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            egui::Event::PointerMoved(at(0.0)),
            egui::Event::PointerButton { pos: at(0.0), button: primary, pressed: true, modifiers: egui::Modifiers::NONE },
            egui::Event::PointerMoved(at(0.08)),
            egui::Event::PointerMoved(at(0.15)),
            egui::Event::PointerMoved(at(0.2)),
            egui::Event::ModifiersChanged(shift),
            egui::Event::PointerMoved(at(0.6)),
            egui::Event::PointerButton { pos: at(0.6), button: primary, pressed: false, modifiers: shift },
        ]);
        crate::test_support::play(&mut h);
        (h, before, length, faces, undo)
    }
    #[test]
    fn shift_keeps_a_snapped_gizmo_scale_a_scale_once_the_pointer_has_left_its_press() {
        let (h, before, _, faces, undo) = late_shift_on_the_gizmo_x_handle(true, |app, _| {
            app.forms_prototype.translation_snap.scale_enabled = true;
            app.forms_prototype.translation_snap.scale_increment = "0.5".into();
        });
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage.faces.len(), faces, "no extrusion: {:?}", h.app.status);
        let middle = before.iter().fold(Vec3::ZERO, |sum, (_, p)| sum + *p) / 4.0;
        for (v, p) in before {
            // Up to 0.2 arrow lengths asks for at most 1.2, nearer 1 than 1.5: nothing has changed
            // when Shift comes. 0.6 then asks for 1.6, 1.2 steps of 0.5 above one: one step, 1.5.
            let want = Vec3::new(middle.x + (p.x - middle.x) * 1.5, p.y, p.z);
            assert!(form.surface.vertices[v].dist(want) < 1e-9, "{:?} from {p:?}, want {want:?}: {:?}", form.surface.vertices[v], h.app.status);
        }
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
    }
    #[test]
    fn shift_keeps_a_snapped_gizmo_move_a_move_once_the_pointer_has_left_its_press() {
        let (h, before, length, faces, undo) = late_shift_on_the_gizmo_x_handle(false, |app, length| {
            app.forms_prototype.translation_snap.enabled = true;
            app.forms_prototype.translation_snap.increment = format!("{} mm", length * 0.5);
        });
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage.faces.len(), faces, "no extrusion: {:?}", h.app.status);
        for (v, p) in before {
            // The step is half an arrow length. Up to 0.2 arrow lengths is under half a step: nothing
            // has moved when Shift comes. 0.6 is then 1.2 steps: one step.
            let want = p + Vec3::X * (length * 0.5);
            assert!(form.surface.vertices[v].dist(want) < 1e-9, "{:?} from {p:?}, want {want:?}: {:?}", form.surface.vertices[v], h.app.status);
        }
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
    }
    #[test]
    fn translation_snap_failed_gizmo_releases_pointer_and_preserves_last_undoable_edit() {
        let (mut app, proj, start, id) = snap_plane();
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        let point = app.session.forms_prototype.as_ref().unwrap().surface.vertices[id];
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        pull_with_modifiers(&mut app, proj.to_screen(point + Vec3::X * 1.3).unwrap(), egui::Modifiers::NONE);
        assert!(app.forms_prototype.drag.as_ref().unwrap().moved);
        app.forms_prototype.gizmo_drag = app.forms_prototype.drag.take();
        let accepted = app.session.forms_prototype.as_ref().unwrap().inspect();
        end_failed_snap_gizmo(&mut app, &egui::Context::default(), egui::Id::unique("snap_failure"), "invalid movement".into());
        assert!(app.forms_prototype.gizmo_drag.is_none());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), accepted);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }

    fn diagnostics_fixture() -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        app.forms_prototype.controls.tolerance = "0.01 mm".into();
        app
    }

    #[test]
    fn form_diagnostics_worker_feedback_is_read_only_and_source_qualified() {
        for change in [0, 1, 2, 3, 4] {
            let mut app = diagnostics_fixture();
            let result = diagnostics::compute_for_test(&app);
            assert!(result.is_ok());
            diagnostics::inject_for_test(&mut app, result);
            if change == 1 {
                app.session.execute("form.prototype.finish_options", &json!({"tolerance":"0.02 mm"})).unwrap();
            } else if change == 2 {
                app.session = solidcraft_engine::Session::default();
            } else if change == 3 {
                let point = app.session.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::Z;
                app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[point.x,point.y,point.z]]})).unwrap();
            } else if change == 4 {
                app.session.execute("form.prototype.finish_options", &json!({"tolerance":"0.02 mm"})).unwrap();
                app.session.execute("form.prototype.finish_options", &json!({"tolerance":null})).unwrap();
            }
            let recovery = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
            diagnostics::tick_for_test(&mut app);
            assert_eq!(diagnostics::current_for_test(&app).is_some(), change == 0);
            assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), recovery);
        }
    }

    #[test]
    fn form_diagnostics_distinguish_incomplete_coverage_and_keep_source_options_unchanged() {
        use solidcraft_engine::schema::forms_prototype::CheckStatus;
        let app = diagnostics_fixture();
        let mut report = diagnostics::compute_for_test(&app).unwrap();
        report.conversion.status = CheckStatus::Passed;
        report.record.status = CheckStatus::Passed;
        report.smlib.status = CheckStatus::Passed;
        assert_eq!(diagnostics::summary_for_test(&report), "forms.diagnostics.completed");
        for status in [CheckStatus::NotSupported, CheckStatus::NotRun] {
            report.smlib.status = status;
            assert_eq!(diagnostics::summary_for_test(&report), "forms.diagnostics.partial");
        }
        report.record.status = CheckStatus::Failed;
        assert_eq!(diagnostics::summary_for_test(&report), "forms.diagnostics.attention");
        // No diagnostics value is installed in the Form or its Finish options.
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().finish_options, Default::default());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
    }

    #[test]
    fn soft_weights_follow_authored_topology_and_pin_fixed_guides() {
        use std::collections::BTreeMap;
        let points = vec![Vec3::ZERO, Vec3::X, Vec3::X * 2.0, Vec3::Y * 0.1, Vec3::new(0.1, 0.1, 0.0), Vec3::new(0.2, 0.1, 0.0)];
        let faces = vec![vec![0, 1, 2], vec![3, 4, 5]];
        let seeds = [0].into_iter().collect();
        let editable = (0..6).collect();
        let weights = soft_selection::weights(&points, &faces, &seeds, &editable, &BTreeSet::new(), 2.0, 1).unwrap();
        assert_eq!(weights, BTreeMap::from([(0, 1.0), (1, 0.5)]), "nearby disconnected islands must not move");
        let locked = [1].into_iter().collect();
        let weights = soft_selection::weights(&points, &faces, &seeds, &editable, &locked, 3.0, 1).unwrap();
        assert!(!weights.contains_key(&1), "profile rim guides stay fixed");
        assert!(soft_selection::weights(&points, &faces, &seeds, &editable, &locked, f64::NAN, 0).is_err());
        let mut hostile = points.clone();
        hostile[1].x = f64::INFINITY;
        assert!(soft_selection::weights(&hostile, &faces, &seeds, &editable, &locked, 3.0, 0).is_err());
        assert!(soft_selection::weights(&points, &[vec![0, usize::MAX, 2]], &seeds, &editable, &locked, 3.0, 0).is_err());
    }
    #[test]
    fn soft_gesture_preserves_refinement_and_is_one_undo_step() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":1})).unwrap();
        app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let id = (0..form.surface.vertices.len()).find(|&i| form.selectable_control(i)).unwrap();
        app.forms_prototype.selected.insert(id);
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "15 mm".into();
        let targets = soft_selection::targets(&app, false).unwrap();
        assert!(!targets.control);
        assert!(targets.weights.iter().any(|&w| w < 1.0));
        let before_undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        for (step, distance) in [0.05, 0.1].into_iter().enumerate() {
            let positions: Vec<_> = targets
                .points
                .iter()
                .zip(&targets.weights)
                .map(|(&p, &w)| {
                    let p = solidcraft_kernel::form_maths::translate(p, Vec3::Z * distance, w);
                    [p.x, p.y, p.z]
                })
                .collect();
            app.session
                .execute("form.prototype.set_surface_vertices", &json!({"vertices":targets.indices,"positions":positions,"checkpoint":step == 0}))
                .unwrap();
        }
        let edited = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(edited.inspect()["undo"].as_u64().unwrap(), before_undo + 1);
        assert_eq!(edited.hierarchy.as_ref().unwrap().leaves, source.hierarchy.as_ref().unwrap().leaves);
        assert_eq!(edited.hierarchy.as_ref().unwrap().controls, source.hierarchy.as_ref().unwrap().controls);
        assert_ne!(edited.definition(), source);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }
    #[test]
    fn soft_mirror_targets_have_one_driver_and_engine_preserves_reflection() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":1})).unwrap();
        app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let id = form.surface.vertices.iter().position(|p| p.x > 0.1).unwrap();
        app.forms_prototype.selected.insert(id);
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "100 mm".into();
        let targets = soft_selection::targets(&app, false).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let symmetry = form.symmetry.as_ref().unwrap();
        let ids: BTreeSet<_> = targets.indices.iter().copied().collect();
        for &i in &ids {
            let j = symmetry.partners[i];
            assert!(i == j || !ids.contains(&j));
            assert_eq!(targets.influence.get(&i), targets.influence.get(&j));
        }
        let positions: Vec<_> = targets
            .points
            .iter()
            .zip(&targets.weights)
            .map(|(&p, &w)| {
                let q = solidcraft_kernel::form_maths::translate(p, Vec3::Z * 0.1, w);
                [q.x, q.y, q.z]
            })
            .collect();
        app.session.execute("form.prototype.set_surface_vertices", &json!({"vertices":targets.indices,"positions":positions})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        form.symmetry.as_ref().unwrap().validate_reflection(&form.cage).unwrap();
    }
    #[test]
    fn soft_circular_targets_have_one_driver_per_group_and_engine_preserves_the_repeat() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session
            .execute("form.prototype.create", &json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1}))
            .unwrap();
        app.session.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":8})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let id = form.surface.vertices.iter().position(|p| p.x > 15.0 && p.y.abs() < 1e-6 && p.z > 1.0).unwrap();
        app.forms_prototype.selected.insert(id);
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "100 mm".into();
        let targets = soft_selection::targets(&app, false).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let symmetry = form.symmetry.as_ref().unwrap();
        let ids: BTreeSet<_> = targets.indices.iter().copied().collect();
        for &i in &ids {
            let orbit = symmetry.orbit(i).unwrap();
            // One driver per group of eight turned copies, all with the same influence.
            assert_eq!(orbit.iter().filter(|v| ids.contains(v)).count(), 1);
            assert!(orbit.iter().all(|v| targets.influence.get(v) == targets.influence.get(&i)));
        }
        assert!(ids.contains(&id));
        let positions: Vec<_> = targets
            .points
            .iter()
            .zip(&targets.weights)
            .map(|(&p, &w)| {
                let q = solidcraft_kernel::form_maths::translate(p, Vec3::Z * 0.1, w);
                [q.x, q.y, q.z]
            })
            .collect();
        app.session.execute("form.prototype.set_surface_vertices", &json!({"vertices":targets.indices,"positions":positions})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        form.symmetry.as_ref().unwrap().validate_reflection(&form.cage).unwrap();
    }
    #[test]
    fn sharp_selection_default_and_soft_extrusion_targets_are_unchanged() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({})).unwrap();
        app.forms_prototype.selected.insert(0);
        assert!(!app.forms_prototype.soft.enabled);
        let sharp = soft_selection::targets(&app, false).unwrap();
        assert_eq!(sharp.indices, vec![0]);
        assert_eq!(sharp.weights, vec![1.0]);
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "not a length".into();
        assert!(soft_selection::targets(&app, false).is_err());
        let extrude = soft_selection::targets(&app, true).unwrap();
        assert_eq!(extrude.indices, sharp.indices);
        assert_eq!(extrude.points, sharp.points);
        assert_eq!(extrude.weights, sharp.weights);
    }
    #[test]
    fn soft_pointer_drag_freezes_influence_and_keeps_one_undo_step() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
        fit(&mut app);
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "6 mm".into();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let pos = proj.to_screen(app.session.forms_prototype.as_ref().unwrap().surface.vertices[12]).unwrap();
        begin_drag(&mut app, &proj, pos, egui::Modifiers::NONE);
        let drag = app.forms_prototype.drag.as_ref().unwrap();
        assert!(drag.weights.iter().any(|&w| w > 0.0 && w < 1.0));
        let frozen = drag.weights.clone();
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        // Even a programmatic settings change cannot reshape an already-running gesture.
        app.forms_prototype.soft.radius = "invalid during gesture".into();
        pull(&mut app, pos + egui::vec2(12.0, 0.0));
        pull(&mut app, pos + egui::vec2(24.0, 0.0));
        assert_eq!(app.forms_prototype.drag.as_ref().unwrap().weights, frozen);
        assert!(app.forms_prototype.drag.as_ref().unwrap().moved);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap(), undo + 1);
        assert_ne!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
    }
    #[test]
    fn oversized_soft_radius_refuses_without_source_history_or_selection_changes() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[16,16,1],"segments":[16,16,1],"levels":1})).unwrap();
        app.forms_prototype.selected.insert(0);
        app.forms_prototype.elements.insert(Element::Vertex(0));
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "1000 mm".into();
        let before = app.session.forms_prototype.as_ref().unwrap().inspect();
        let selected = app.forms_prototype.elements.clone();
        assert!(soft_selection::targets(&app, false).is_err());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(app.forms_prototype.elements, selected);
    }
    #[test]
    fn soft_preview_key_tracks_worker_point_acceptance_without_authoring_changes() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({})).unwrap();
        let key = soft_selection::preview_key(&app);
        let authoring = app.session.authoring_revision();
        let form = app.session.forms_prototype.as_mut().unwrap();
        let revision = form.revision;
        Arc::make_mut(&mut form.surface).vertices[0] += Vec3::X * 0.01;
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().revision, revision);
        assert_eq!(app.session.authoring_revision(), authoring);
        assert_ne!(soft_selection::preview_key(&app), key);
    }
    #[test]
    fn failed_saved_surface_edit_offers_explicit_retained_repair_and_blocks_finish() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session.execute("solid.box", &json!({"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = h.app.session.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        h.app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
        let feature = h.app.session.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let solidcraft_engine::doc::FeatureKind::Form { definition, .. } = &mut h.app.session.doc_mut().feature_mut(feature).unwrap().kind else {
            panic!("Form")
        };
        let solidcraft_engine::doc::forms::SupportRef::Face { body, .. } = &mut definition.profile.as_mut().unwrap().source else { panic!("face") };
        *body = "Missing support".into();
        h.app.session.refresh();
        let document = serde_json::to_value(h.app.session.doc.as_ref()).unwrap();
        // Programmatic strict Edit refuses and never opens a prompt.
        assert!(h.app.run("form.edit", json!({"feature":feature})).is_err());
        assert!(h.app.forms_prototype.repair_offer.is_none());
        enter(&mut h.app, feature);
        assert!(h.app.session.forms_prototype.is_none());
        assert!(h.app.forms_prototype.repair_offer.is_some());
        h.frames(3);
        assert!(h.ctx.memory(|memory| memory.top_modal_layer().is_some()), "retained entry uses the standard input-blocking modal");
        crate::test_support::click(&mut h, "dialog:ok");
        if let Some(pending) = h.app.forms_prototype.repair_entry.take() {
            let result = pending.done.recv().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(result).unwrap();
            h.app.forms_prototype.repair_entry = Some(RepairEntry { feature: pending.feature, done: rx });
            h.frames(3);
        }
        assert!(h.app.forms_prototype.repair_offer.is_none());
        let retained = h.app.session.forms_prototype.as_ref().unwrap().definition();
        assert!(h.app.session.forms_prototype.as_ref().unwrap().repair.is_some());
        // The retained Form's workers (its preview and context) start as it opens: wait for them
        // before clicking the card, as a fixed frame count misses on a loaded machine.
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_finish");
        assert!(h.app.session.forms_prototype.as_ref().unwrap().repair.is_some());
        assert_eq!(serde_json::to_value(h.app.session.doc.as_ref()).unwrap(), document);
        crate::test_support::click(&mut h, "forms_repair_reattach");
        h.frames(3);
        assert_eq!(tool_panel::inspect(&h.app)["desired"], serde_json::Value::Null, "an explicit mapping is required before preview");
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_tool_cancel");
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), retained);
        assert!(h.app.session.forms_prototype.as_ref().unwrap().repair.is_some());
        crate::test_support::click(&mut h, "forms_cancel");
        assert!(h.app.session.forms_prototype.is_none());
        assert_eq!(serde_json::to_value(h.app.session.doc.as_ref()).unwrap(), document);
    }
    #[test]
    fn retained_entry_worker_discards_cancelled_or_changed_document_and_draft_results() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
        let feature = app.session.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let solidcraft_engine::doc::FeatureKind::Form { definition, .. } = &mut app.session.doc_mut().feature_mut(feature).unwrap().kind else {
            panic!("Form")
        };
        let solidcraft_engine::doc::forms::SupportRef::Face { body, .. } = &mut definition.profile.as_mut().unwrap().source else { panic!("face") };
        *body = "Missing support".into();
        app.session.refresh();
        let commands = [("form.repair".into(), json!({"feature":feature}))];
        let inject = |app: &mut SolveApp, result| {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(result).unwrap();
            app.forms_prototype.repair_offer = Some((feature, "missing support".into()));
            app.forms_prototype.repair_entry = Some(RepairEntry { feature, done: rx });
        };
        let before = serde_json::to_value(app.session.doc.as_ref()).unwrap();
        let cancelled = app.session.scratch().compute_commands(&commands, None).unwrap();
        inject(&mut app, Ok(cancelled));
        app.forms_prototype.repair_offer = None;
        repair_entry_tick(&mut app);
        assert!(app.session.forms_prototype.is_none());
        assert!(app.forms_prototype.repair_entry.is_none());
        assert_eq!(serde_json::to_value(app.session.doc.as_ref()).unwrap(), before);
        let stale = app.session.scratch().compute_commands(&commands, None).unwrap();
        inject(&mut app, Ok(stale));
        app.session.doc_mut().feature_mut(feature).unwrap().name.push_str(" changed");
        app.session.refresh();
        let changed = serde_json::to_value(app.session.doc.as_ref()).unwrap();
        repair_entry_tick(&mut app);
        assert!(app.session.forms_prototype.is_none());
        assert_eq!(serde_json::to_value(app.session.doc.as_ref()).unwrap(), changed);
        let stale_draft = app.session.scratch().compute_commands(&commands, None).unwrap();
        inject(&mut app, Ok(stale_draft));
        app.session.execute("form.prototype.create", &json!({"primitive":"face","size":8,"segments":[2,2,1]})).unwrap();
        let draft = app.session.forms_prototype.as_ref().unwrap().definition();
        repair_entry_tick(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), draft);
        assert_eq!(serde_json::to_value(app.session.doc.as_ref()).unwrap(), changed);
        app.session.execute("form.prototype.close", &json!({})).unwrap();
        let failed = app.session.scratch().compute_commands(&[("form.repair".into(), json!({"feature":u64::MAX}))], None).map_err(|e| e.to_string());
        let failure = failed.as_ref().err().unwrap().clone();
        inject(&mut app, failed);
        repair_entry_tick(&mut app);
        assert_eq!(app.forms_prototype.repair_offer.as_ref().unwrap().1, failure, "the modal must show the actual failed opening reason");
        assert!(app.session.forms_prototype.is_none());
        assert_eq!(serde_json::to_value(app.session.doc.as_ref()).unwrap(), changed);
        let current = app.session.scratch().compute_commands(&commands, None).unwrap();
        inject(&mut app, Ok(current));
        repair_entry_tick(&mut app);
        assert!(app.session.forms_prototype.as_ref().unwrap().repair.is_some());
        assert!(app.forms_prototype.repair_offer.is_none());
        assert!(app.forms_prototype.repair_entry.is_none());
        assert_eq!(serde_json::to_value(app.session.doc.as_ref()).unwrap(), changed);
    }
    #[test]
    fn returning_to_a_form_tab_shows_its_cage_in_the_main_view_again() {
        for other_form in [false, true] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.home.open = false;
            app.session.execute("form.prototype.create", &json!({"size":4,"segments":[2,2,2],"levels":1})).unwrap();
            let p = app.session.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::new(0.2, 0.0, 0.0);
            app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
            app.forms_prototype.elements.insert(Element::Face(0));
            selection::sync(&mut app);
            app.forms_prototype.pivot = Some(Vec3::new(2.0, 3.0, 4.0));
            app.forms_prototype.scale = true;
            app.viewport.gpu = Some(crate::gpu::GpuTarget {
                format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
                depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
                samples: 1,
                tess: false,
                oit: false,
                edges: false,
            });
            let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
            let scene = |app: &mut SolveApp| {
                view_scene(app, &proj);
                assert!(app.preview.active, "the cage is the main view's preview scene");
                app.preview.slot.lock().unwrap().clone().unwrap().tris
            };
            let original = app.session.forms_prototype.as_ref().unwrap().inspect();
            let selection = app.forms_prototype.selected.clone();
            let body = scene(&mut app);
            assert!(!body.is_empty());
            crate::documents::open_tab(&mut app, solidcraft_engine::Session::default()).unwrap();
            if other_form {
                app.session.execute("form.prototype.create", &json!({"size":7,"segments":[1,1,1],"levels":1})).unwrap();
                let other = scene(&mut app);
                assert_ne!(other, body);
            }
            crate::documents::switch(&mut app, 0);
            assert_eq!(app.docs.active, 0);
            assert_eq!(scene(&mut app), body, "back on the Form's tab, the main view draws its cage again");
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), original);
            assert_eq!(app.forms_prototype.elements, BTreeSet::from([Element::Face(0)]));
            assert_eq!(app.forms_prototype.selected, selection);
            assert_eq!(app.forms_prototype.pivot, Some(Vec3::new(2.0, 3.0, 4.0)));
            assert!(app.forms_prototype.scale);
        }
    }
    #[test]
    fn create_primitive_replaces_only_a_form_without_edits() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,2,2]})).unwrap();
        assert!(panel::primitive_replaceable(&app), "a new Form can still start from another primitive");
        app.run("form.prototype.set_vertices", json!({"vertices":[0],"positions":[[-25,-25,25]]})).unwrap();
        assert!(!panel::primitive_replaceable(&app), "a sculpted Form is not replaced by one click");
        app.run("form.prototype.undo", json!({})).unwrap();
        assert!(panel::primitive_replaceable(&app), "undoing every edit offers it again");
        let id = app.run("form.prototype.commit", json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        app.run("form.edit", json!({"feature":id})).unwrap();
        assert!(!panel::primitive_replaceable(&app), "a saved Form reopened for editing keeps its shape");
    }
    #[test]
    fn insert_edge_from_the_ribbon_shows_its_options_in_a_small_window() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.app.run("form.prototype.create", json!({"primitive":"box","segments":[2,2,2]})).unwrap();
        settle(&mut h);
        assert!(start_from_header(&mut h.app, "form.prototype.insert_edge"));
        settle(&mut h);
        let whole_loop = crate::scenario::handle_at("forms_insert_whole_loop").expect("Whole edge loop is drawn");
        assert!(whole_loop.y < 720.0, "Whole edge loop at {whole_loop:?} is below the window");
    }
    #[test]
    fn form_card_keeps_insertion_controls_focused() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        // Refining faces is under the card's More.
        h.app.forms_prototype.more_open_by_default = true;
        settle(&mut h);
        let before = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        let handle = crate::scenario::handle_at;
        let inserted_at = handle("forms_insert_points").unwrap();
        assert!(handle("forms_pick_vertex").unwrap().y < inserted_at.y);
        assert!(handle("forms_create_primitive").is_none());
        assert!(handle("forms_check_cad").is_none());
        assert!(handle("forms_refine_selected").is_some());

        crate::test_support::click(&mut h, "forms_insert_points");
        settle(&mut h);
        assert!(handle("forms_pick_vertex").unwrap().y < handle("forms_insert_points").unwrap().y);
        assert!(handle("forms_commit_chain").is_some());
        assert!(handle("forms_insert_whole_loop").is_none());
        assert!(handle("forms_refine_selected").is_none());
        assert!(handle("forms.prototype.topology_section").is_none());

        let edge_button = handle("forms_insert_edge").unwrap();
        let cancel_button = handle("forms_cancel_insertion").unwrap();
        h.app.set_status("An exact-fit diagnostic changed the height of the status block", true);
        h.frames(2);
        assert_eq!(handle("forms_insert_edge"), Some(edge_button), "fit feedback must never move the insertion tabs");
        assert_eq!(handle("forms_cancel_insertion"), Some(cancel_button), "fit feedback must never move Cancel");
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_insert_edge");
        h.frames(2);
        assert!(handle("forms_insert_whole_loop").is_some());
        assert!(handle("forms_commit_chain").is_none());
        assert!(handle("forms_refine_selected").is_none());
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_cancel_insertion");
        h.frames(2);
        assert!(!tools::active(&h.app));
        assert!(handle("forms_refine_selected").is_some());
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), before);

        // Making the Form and checking its CAD are under the card's folded More, and on the
        // FORM tab; there is one layout, with no preference for another.
        assert!(handle("forms_create_primitive").is_none());
        assert!(handle("forms_check_cad").is_none());
    }
    #[test]
    fn finish_form_takes_a_click_held_while_the_card_gains_rows() {
        // A background answer can add rows between a press and its release. The card takes its
        // column's whole height, so its foot, and the button under the pointer, stay put.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
        settle(&mut h);
        let finish = crate::scenario::handle_at("forms_finish").unwrap();
        let pointer =
            |pressed| egui::Event::PointerButton { pos: finish, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![egui::Event::PointerMoved(finish)]);
        h.frame_with(vec![pointer(true)]);
        // An error status is shown as two more rows of the card.
        h.app.set_status("An exact-fit diagnostic changed the height of the status block", true);
        h.frames(2);
        assert_eq!(crate::scenario::handle_at("forms_finish"), Some(finish), "new rows must not move Finish Form");
        h.frame_with(vec![pointer(false)]);
        settle(&mut h);
        assert!(h.app.session.forms_prototype.is_none(), "the held click finished the Form: {:?}", h.app.status);
    }
    #[test]
    fn the_card_takes_clicks_over_cage_points_drawn_under_it() {
        // Form mode edits in the main view, as a sketch does: the view runs under the options
        // card, and the card, drawn over it, keeps its clicks.
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"plane","size":4,"segments":[2,2,2],"levels":2})).unwrap();
        settle(&mut h);
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.fov = 0.0;
        h.app.cam.distance = 8.0;
        h.app.cam.target = Vec3::ZERO;
        h.frames(2);
        let pick = crate::scenario::handle_at("forms_pick_vertex").unwrap();
        // Move the cage's centre under the card's Points button.
        let rect = h.app.viewport.rect.unwrap();
        let projection = crate::viewport::projection(&h.app, rect);
        let (origin, direction) = projection.ray(pick);
        let under = origin + direction * (-origin.z / direction.z);
        h.app.cam.target -= under;
        h.frames(2);
        let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        assert!(projection.to_screen(Vec3::ZERO).unwrap().distance(pick) < 2.0, "the cage's centre lies under the button");
        assert!(rect.contains(pick), "the view runs under the card");
        let source = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_pick_vertex");
        assert!(matches!(h.app.forms_prototype.pick, Pick::Vertex), "the card's button took the click");
        assert!(h.app.forms_prototype.elements.is_empty(), "no cage point under the card was picked");
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), source);
    }
    #[test]
    fn fresh_and_selected_edges_double_click_expand_the_same_loop_at_sixty_hertz() {
        for preselected in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("form.prototype.create", json!({"primitive":"plane","size":4,"segments":[2,2,2],"levels":2})).unwrap();
            h.app.preferences.forms_greedy_selection = false;
            h.app.forms_prototype.pick = Pick::Edge;
            h.app.cam.target = Vec3::ZERO;
            h.app.cam.distance = 12.0;
            h.app.cam.yaw = 0.65;
            h.app.cam.pitch = 0.9;
            h.app.cam.fov = 0.0;
            live_cad::install_for_test(&mut h.app);
            let descriptors =
                solidcraft_engine::forms_prototype::insertion_curves(&h.app.session, controls::tolerance(&h.app).unwrap(), &[]).unwrap();
            curves::install_for_test(&mut h.app, Ok(descriptors));
            h.frames(3);
            let source = h.app.session.forms_prototype.as_ref().unwrap().inspect();
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let edge = form
                .surface
                .boundaries
                .iter()
                .map(|(edge, _)| *edge)
                .find(|edge| edge.iter().all(|&id| form.cage.points[id].x.abs() < 1e-10))
                .unwrap();
            let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let position = projection.to_screen(curves::get(&h.app, edge).unwrap().at(0.5).unwrap()).unwrap();
            assert_eq!(surface::nearest(&h.app, &projection, position), Some(Element::Edge(edge)));
            assert!(h.app.forms_prototype.elements.is_empty());
            let pointer = |pressed| egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            h.frame_with(vec![egui::Event::PointerMoved(position)]);
            if preselected {
                h.frame_with(vec![pointer(true)]);
                h.frame_with(vec![pointer(false)]);
                h.frames(60);
                assert_eq!(h.app.forms_prototype.elements, [Element::Edge(edge)].into_iter().collect());
            }
            // The Harness advances precisely 1/60 s per frame. Both releases occur 1/30 s apart,
            // independent of worker scheduling, native redraw load or control round trips.
            h.frame_with(vec![pointer(true)]);
            h.frame_with(vec![pointer(false)]);
            h.frame_with(vec![pointer(true)]);
            h.frame_with(vec![pointer(false)]);
            assert!(h.ctx.input(|input| input.pointer.button_double_clicked(egui::PointerButton::Primary)));
            h.frames(3);
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let wanted: BTreeSet<_> = form
                .surface
                .boundaries
                .iter()
                .map(|(edge, _)| *edge)
                .filter(|edge| edge.iter().all(|&id| form.cage.points[id].x.abs() < 1e-10))
                .map(Element::Edge)
                .collect();
            assert_eq!(wanted.len(), 2);
            assert_eq!(h.app.forms_prototype.elements, wanted, "preselected={preselected}");
            assert_eq!(h.app.forms_prototype.selected.len(), 3);
            assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), source);
        }
    }
    fn source_curve_pick_fixture() -> (SolveApp, Vec<solidcraft_engine::doc::forms::EdgeCurve>, [usize; 2], Proj, Pos2) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":0})).unwrap();
        let p = app.session.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::new(2.0, 0.0, 3.0);
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        app.forms_prototype.controls.tolerance = "0.01 mm".into();
        let source = solidcraft_engine::forms_prototype::insertion_curves(&app.session, 0.01, &[]).unwrap();
        let edge = [0, 1];
        let curve = source.iter().find(|curve| curve.edge == edge).unwrap();
        let mut camera = app.cam;
        camera.yaw = 0.0;
        camera.pitch = std::f64::consts::FRAC_PI_2;
        camera.fov = 0.0;
        camera.target = Vec3::ZERO;
        camera.distance = 700.0 / (2.0 * 60.0 * 0.4);
        let projection = Proj {
            cam: camera,
            vp: camera.view_proj(900.0 / 700.0, 20.0),
            rect: egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)),
            bounds: None,
        };
        let position = projection.to_screen(curve.at(0.3).unwrap()).unwrap();
        (app, source, edge, projection, position)
    }

    #[test]
    fn fitted_cad_edge_picking_uses_source_curves_at_level_zero_before_face_selection() {
        let (mut app, source, edge, projection, position) = source_curve_pick_fixture();
        let original = app.session.forms_prototype.as_ref().unwrap().inspect();
        assert!(app.forms_prototype.elements.is_empty() && app.forms_prototype.selected.is_empty());
        // The real source curve is over25px away from its level0 chord here.
        assert_eq!(surface::nearest_with(&app, &projection, position, Pick::Edge), None);
        curves::install_for_test(&mut app, Ok(source.clone()));
        assert_eq!(surface::nearest_with(&app, &projection, position, Pick::Edge), None, "pre-CAD fallback is unchanged");
        live_cad::install_for_test(&mut app);
        let pending = curves::pending_for_test(&mut app);
        assert_eq!(curves::inspect(&app)["pending"], true);
        assert_eq!(curves::inspect(&app)["ready"], false);
        assert_eq!(surface::nearest_with(&app, &projection, position, Pick::Edge), None, "CAD-ready picking waits for the exact source cache");
        pending.send(Ok(source)).unwrap();
        curves::poll_for_test(&mut app);
        assert_eq!(curves::inspect(&app)["pending"], false);
        assert_eq!(curves::inspect(&app)["ready"], true);
        assert_eq!(surface::nearest_with(&app, &projection, position, Pick::Edge), Some(Element::Edge(edge)));
        assert_eq!(surface::nearest_with(&app, &projection, position, Pick::All), Some(Element::Edge(edge)));
        assert_eq!(surface::nearest_with(&app, &projection, position, Pick::Vertex), None);
        assert!(!matches!(surface::nearest_with(&app, &projection, position, Pick::Face), Some(Element::Edge(_))));
        let curve = curves::get(&app, edge).unwrap();
        let a = projection.to_screen(curve.at(0.29).unwrap()).unwrap();
        let b = projection.to_screen(curve.at(0.31).unwrap()).unwrap();
        let tangent = (b - a).normalized();
        let outside = position + egui::vec2(-tangent.y, tangent.x) * 12.0;
        assert!(curves::project(curve, &projection, outside).is_none(), "the exact hit threshold remains 9 px");
        let vertex = projection.to_screen(app.session.forms_prototype.as_ref().unwrap().surface.vertices[0]).unwrap();
        assert_eq!(surface::nearest_with(&app, &projection, vertex, Pick::All), Some(Element::Vertex(0)));
        assert!(matches!(surface::nearest_with(&app, &projection, vertex, Pick::Edge), Some(Element::Edge(_))));
        let highlight = surface::highlight_curve(&app, edge).unwrap();
        assert_eq!(highlight.len(), 65);
        for (i, point) in highlight.iter().enumerate() {
            assert!(point.dist(curve.at(i as f64 / 64.0).unwrap()) < 1e-12);
        }
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), original);
        assert!(app.session.doc.features.is_empty());
    }

    #[test]
    fn source_curve_cache_refuses_changed_and_identical_replacement_drafts_and_other_tabs() {
        let (mut app, source, _, projection, position) = source_curve_pick_fixture();
        live_cad::install_for_test(&mut app);
        curves::install_for_test(&mut app, Ok(source.clone()));
        assert!(curves::nearest(&app, &projection, position).is_some());
        let p = app.session.forms_prototype.as_ref().unwrap().cage.points[0];
        let sender = curves::pending_for_test(&mut app);
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x+0.1,p.y,p.z]]})).unwrap();
        sender.send(Ok(source.clone())).unwrap();
        curves::poll_for_test(&mut app);
        assert!(curves::ready(&app).is_none());
        assert!(curves::nearest(&app, &projection, position).is_none());

        let (mut app, source, _, projection, position) = source_curve_pick_fixture();
        live_cad::install_for_test(&mut app);
        let original = app.session.forms_prototype.as_ref().unwrap().inspect();
        let initial = curves::source(&app).unwrap();
        curves::install_for_test(&mut app, Ok(source));
        app.session.execute("form.prototype.close", &json!({})).unwrap();
        app.session.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":0})).unwrap();
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[-3,-5,8]]})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), original);
        assert_ne!(curves::source(&app).unwrap(), initial);
        assert!(curves::ready(&app).is_none());
        assert!(curves::nearest(&app, &projection, position).is_none());

        let (mut app, source, _, projection, position) = source_curve_pick_fixture();
        live_cad::install_for_test(&mut app);
        let document = app.session.document_id.clone();
        curves::install_for_test(&mut app, Ok(source));
        crate::documents::new_design(&mut app);
        assert_ne!(app.session.document_id, document);
        assert!(curves::ready(&app).is_none());
        assert!(curves::nearest(&app, &projection, position).is_none());
        crate::documents::switch(&mut app, 0);
        assert_eq!(app.session.document_id, document);
        assert!(curves::nearest(&app, &projection, position).is_some(), "an unchanged tab keeps its own current source cache");
        curves::clear_for_test(&mut app);
        assert!(!curves::current(&app));
    }
    #[test]
    fn preferences_draw_the_forms_settings_while_an_edit_session_stays_open() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"segments":[1,1,1]})).unwrap();
        let original = h.app.session.forms_prototype.as_ref().unwrap().definition();
        h.frames(3);
        h.call("ui.prefs", json!({"open":"Design"}));
        h.frames(4);
        assert!(h.app.prefs_window.shell.open);
        crate::prefs::reveal_preference(&mut h, "prefs:forms_drag_feedback");
        assert!(h.at(&json!({"handle":"prefs:forms_drag_feedback"})).is_ok());
        crate::prefs::reveal_preference(&mut h, "prefs:forms_preserve_selection");
        assert!(h.at(&json!({"handle":"prefs:forms_preserve_selection"})).is_ok());
        crate::prefs::reveal_preference(&mut h, "prefs:forms_mesh_while_dragging");
        assert!(h.at(&json!({"handle":"prefs:forms_mesh_while_dragging"})).is_ok());
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), original);
        h.call("ui.prefs", json!({"button":"cancel"}));
        h.frames(2);
        assert!(!h.app.prefs_window.shell.open);
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), original);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn exact_face_press_fixture() -> (crate::scenario::Harness, Vec3, Proj) {
        exact_face_press_fixture_with_segments([1, 1, 1])
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn exact_face_press_fixture_with_segments(segments: [usize; 3]) -> (crate::scenario::Harness, Vec3, Proj) {
        use solidcraft_kernel::api::eval::SurfaceEval as _;
        let mut h = crate::scenario::Harness::new();
        assert!(!h.app.preferences.forms_exact_face_picking);
        h.app.preferences.forms_exact_face_picking = true;
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[12,12,1],"segments":segments,"levels":0})).unwrap();
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.distance = 24.0;
        h.app.cam.target = Vec3::ZERO;
        h.app.forms_prototype.pick = Pick::Face;
        live_cad::install_for_test(&mut h.app);
        settle(&mut h);
        assert!(context::complete(&h.app));
        let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let exact = live_cad::selection_geometry(&h.app).unwrap();
        let native = exact.faces.iter().position(|owner| matches!(owner, live_cad::ExactFaceOwner::Face(0))).unwrap();
        let face = &exact.body.try_record().unwrap().faces[native];
        let [[a, b], [c, d]] = face.domain;
        let chart = solidcraft_kernel::record_surface(face.parameters()).unwrap();
        let point = chart.point([a + 0.37 * (b - a), c + 0.63 * (d - c)]).unwrap();
        (h, point, projection)
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn exact_face_click_uses_one_released_press_and_preserves_the_source() {
        let (mut h, point, projection) = exact_face_press_fixture();
        let at = projection.to_screen(point).unwrap();
        h.app.set_status(tr!(h.app, "forms.face_pick.unresolved").to_owned(), true);
        let before = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        let _permit = face_press::hold_for_test(&h.app).unwrap();
        let empty = egui::pos2(projection.rect.left() + 12.0, projection.rect.center().y);
        let mut press = crate::test_support::pointer(at, true);
        press.push(egui::Event::PointerMoved(empty));
        h.frame_with(press);
        assert!(face_press::pending(&h.app));
        assert!(h.app.forms_prototype.elements.is_empty());
        let answer = face_press::solve_for_test(&h.app).unwrap().unwrap();
        assert!(matches!(answer, face_pick::Answer::Hit { owner: face_pick::Owner::Face(0), .. }));
        let complete = face_press::response_for_test(&mut h.app).unwrap();
        h.frame_with(crate::test_support::pointer(at, false));
        complete.send(Ok(answer)).unwrap();
        h.frames(1);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(0)]));
        assert!(h.app.forms_prototype.drag.is_none());
        assert!(h.app.status.is_none(), "a qualified retry clears the previous exact-pick error");
        assert!(!face_press::pending(&h.app));
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_press_and_escape_discard_delayed_native_face_drags() {
        let (mut h, point, projection) = exact_face_press_fixture();
        let at = projection.to_screen(point).unwrap();
        let before = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        let _permit = face_press::hold_for_test(&h.app).unwrap();
        h.frame_with(crate::test_support::pointer(at, true));
        let answer = face_press::solve_for_test(&h.app).unwrap();
        let old = face_press::response_for_test(&mut h.app).unwrap();
        h.frame_with(crate::test_support::pointer(at + egui::vec2(4.0, 0.0), false));
        let next = at + egui::vec2(6.0, 0.0);
        h.frame_with(crate::test_support::pointer(next, true));
        old.send(answer).unwrap();
        h.frames(1);
        assert!(face_press::pending(&h.app));
        assert!(h.app.forms_prototype.elements.is_empty());
        let answer = face_press::solve_for_test(&h.app).unwrap();
        let latest = face_press::response_for_test(&mut h.app).unwrap();
        h.frame_with(crate::test_support::key(egui::Key::Escape));
        latest.send(answer).unwrap();
        h.frame_with(crate::test_support::pointer(next, false));
        assert!(!face_press::pending(&h.app));
        assert!(h.app.forms_prototype.elements.is_empty());
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn delayed_native_face_clicks_apply_additive_selection_and_toggles_in_order() {
        use solidcraft_kernel::api::eval::SurfaceEval as _;
        let (mut h, first, projection) = exact_face_press_fixture_with_segments([2, 1, 1]);
        let exact = live_cad::selection_geometry(&h.app).unwrap();
        let native = exact.faces.iter().position(|owner| matches!(owner, live_cad::ExactFaceOwner::Face(1))).unwrap();
        let face = &exact.body.try_record().unwrap().faces[native];
        let [[a, b], [c, d]] = face.domain;
        let chart = solidcraft_kernel::record_surface(face.parameters()).unwrap();
        let second = chart.point([a + 0.37 * (b - a), c + 0.63 * (d - c)]).unwrap();
        let points = [projection.to_screen(first).unwrap(), projection.to_screen(second).unwrap()];
        let before = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        let _permit = face_press::hold_for_test(&h.app).unwrap();
        // An additive click as the platform sends it: Command on macOS, where Control with a click
        // is a secondary click (`control_click`), Control elsewhere.
        let additive = if cfg!(target_os = "macos") { egui::Modifiers::MAC_CMD } else { egui::Modifiers::CTRL } | egui::Modifiers::COMMAND;
        let events = |at, pressed, add| {
            let mods = if add { additive } else { egui::Modifiers::NONE };
            crate::test_support::pointer(at, pressed)
                .into_iter()
                .map(|event| match event {
                    egui::Event::PointerButton { pos, button, pressed, .. } => egui::Event::PointerButton { pos, button, pressed, modifiers: mods },
                    event => event,
                })
                .collect()
        };
        h.frame_with(events(points[0], true, false));
        let first_answer = face_press::solve_for_test(&h.app).unwrap();
        assert!(matches!(first_answer, Ok(face_pick::Answer::Hit { owner: face_pick::Owner::Face(0), .. })));
        let first_result = face_press::response_for_test(&mut h.app).unwrap();
        h.frame_with(events(points[0], false, false));
        h.frame_with(events(points[1], true, true));
        h.frame_with(events(points[1], false, true));
        h.frame_with(events(points[0], true, true));
        h.frame_with(events(points[0], false, true));
        assert!(h.app.forms_prototype.elements.is_empty());
        first_result.send(first_answer).unwrap();
        h.frames(1);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(0)]));
        for (owner, expected) in [(1, BTreeSet::from([Element::Face(0), Element::Face(1)])), (0, BTreeSet::from([Element::Face(1)]))] {
            let answer = face_press::solve_for_test(&h.app).unwrap();
            assert!(matches!(answer, Ok(face_pick::Answer::Hit { owner: face_pick::Owner::Face(id), .. }) if id == owner));
            face_press::response_for_test(&mut h.app).unwrap().send(answer).unwrap();
            h.frames(1);
            assert_eq!(h.app.forms_prototype.elements, expected);
            assert!(h.app.forms_prototype.drag.is_none());
        }
        assert!(!face_press::pending(&h.app));
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn native_face_drag_replays_the_release_position_from_the_original_press() {
        let (mut h, point, projection) = exact_face_press_fixture();
        let start = projection.to_screen(point).unwrap();
        let end = projection.to_screen(point + Vec3::X * 2.0).unwrap();
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let initial = form.surface.vertices[0];
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let _permit = face_press::hold_for_test(&h.app).unwrap();
        h.frame_with(crate::test_support::pointer(start, true));
        let answer = face_press::solve_for_test(&h.app).unwrap();
        let complete = face_press::response_for_test(&mut h.app).unwrap();
        h.frame_with(crate::test_support::pointer(end, false));
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().surface.vertices[0], initial);
        complete.send(answer).unwrap();
        h.frames(1);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert!(form.surface.vertices[0].dist(initial + Vec3::X * 2.0) < 1e-5);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        assert!(h.app.forms_prototype.drag.is_none());
    }
    // Exercise the real outer panel and pointer events while producer completion
    // is controlled explicitly; unrelated viewport polling must not race the
    // status transition whose original hit rectangle this test retains.
    fn draw_forms_panel(app: &mut SolveApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        crate::scenario::clear_handles();
        let _ = crate::test_support::frame(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| panel::show(app, ui),
        );
    }
    #[test]
    fn primary_filter_rectangles_and_real_clicks_survive_source_status_changes() {
        for preserve in [true, false] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.preferences.language = "en".into();
            app.preferences.forms_preserve_selection = preserve;
            app.run("form.prototype.create", json!({"primitive":"face","dimensions":[8,8,1],"segments":[2,2,1],"levels":0})).unwrap();
            live_cad::install_for_test(&mut app);
            let curves = solidcraft_engine::forms_prototype::insertion_curves(&app.session, controls::tolerance(&app).unwrap(), &[]).unwrap();
            let mut completed = Some(curves::pending_for_test(&mut app));
            let ctx = egui::Context::default();
            crate::fonts::setup_bundled_fonts(&ctx);
            for _ in 0..3 {
                draw_forms_panel(&mut app, &ctx, Vec::new());
            }
            let source = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
            let handles = ["forms_pick_all", "forms_pick_vertex", "forms_pick_edge", "forms_pick_face", "forms_move_mode", "forms_scale_mode"];
            let mut moved_status = false;
            for (transition, handle, mode) in [
                ("curves-ready", "forms_pick_vertex", Pick::Vertex),
                ("cad-unavailable", "forms_pick_edge", Pick::Edge),
                ("cad-ready-curves-error", "forms_pick_all", Pick::All),
                ("curves-recovered", "forms_pick_face", Pick::Face),
            ] {
                app.forms_prototype.elements = BTreeSet::from([Element::Face(0)]);
                selection::sync(&mut app);
                let selected = app.forms_prototype.selected.clone();
                let pivot = Vec3::new(1.0, 2.0, 0.0);
                app.forms_prototype.pivot = Some(pivot);
                draw_forms_panel(&mut app, &ctx, Vec::new());
                let rectangles = handles.map(|name| crate::scenario::rect_of(name).unwrap());
                let old_at = crate::scenario::rect_of(handle).unwrap().center();
                let status_at = crate::scenario::handle_at("forms_fit_status").unwrap();
                // Resolve/hover before completion, then press that SAME position
                // after the actual producer states and wrapped messages change.
                draw_forms_panel(&mut app, &ctx, vec![egui::Event::PointerMoved(old_at)]);
                match transition {
                    "curves-ready" => {
                        completed.take().unwrap().send(Ok(curves.clone())).unwrap();
                        curves::poll_for_test(&mut app);
                        assert!(matches!(curves::ready(&app), Some(Ok(_))));
                    }
                    "cad-unavailable" => {
                        app.forms_prototype.live = Default::default();
                        assert!(live_cad::mesh(&app).is_none());
                    }
                    "cad-ready-curves-error" => {
                        live_cad::install_for_test(&mut app);
                        curves::install_for_test(&mut app, Err("Source curve preparation stopped before the current boundary guides could be made available. Retry after checking the Form source.".into()));
                        assert!(live_cad::mesh(&app).is_some());
                        assert!(matches!(curves::ready(&app), Some(Err(_))));
                    }
                    "curves-recovered" => curves::install_for_test(&mut app, Ok(curves.clone())),
                    _ => panic!("unknown status transition {transition}"),
                }
                draw_forms_panel(
                    &mut app,
                    &ctx,
                    vec![egui::Event::PointerButton {
                        pos: old_at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                for (name, rectangle) in handles.into_iter().zip(rectangles) {
                    assert_eq!(
                        crate::scenario::rect_of(name),
                        Some(rectangle),
                        "{transition}, preserve={preserve}: asynchronous status moved {name}"
                    );
                }
                moved_status |= crate::scenario::handle_at("forms_fit_status").unwrap().y != status_at.y;
                draw_forms_panel(
                    &mut app,
                    &ctx,
                    vec![egui::Event::PointerButton {
                        pos: old_at,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                assert!(app.forms_prototype.pick == mode, "{transition}, preserve={preserve}: original-coordinate click missed its filter");
                if preserve {
                    assert_eq!(app.forms_prototype.elements, BTreeSet::from([Element::Face(0)]));
                    assert_eq!(app.forms_prototype.selected, selected);
                    assert_eq!(app.forms_prototype.pivot, Some(pivot));
                } else {
                    assert!(app.forms_prototype.elements.is_empty(), "{transition}: legacy filter click must clear entities");
                    assert!(app.forms_prototype.selected.is_empty());
                    assert!(app.forms_prototype.pivot.is_none());
                }
                assert_eq!(
                    solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(),
                    source,
                    "{transition}: filtering must not author source/history"
                );
            }
            assert!(moved_status, "the regression must exercise actual status layout movement below the stable targets");
        }
    }
    #[test]
    fn pinned_filter_controls_still_yield_to_tool_and_repair_modes() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "en".into();
        app.run("form.prototype.create", json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        live_cad::install_for_test(&mut app);
        let ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&ctx);
        draw_forms_panel(&mut app, &ctx, Vec::new());
        assert!(crate::scenario::rect_of("forms_pick_vertex").is_some());
        assert!(crate::scenario::rect_of("forms_scale_mode").is_some());
        app.run("form.prototype.tool.begin", json!({})).unwrap();
        draw_forms_panel(&mut app, &ctx, Vec::new());
        assert!(tool_panel::active(&app));
        assert!(crate::scenario::rect_of("forms_pick_vertex").is_none());
        assert!(crate::scenario::rect_of("forms_scale_mode").is_none());
        app.run("form.prototype.tool.cancel", json!({})).unwrap();
        app.session.forms_prototype.as_mut().unwrap().repair = Some("Saved support requires reattachment".into());
        draw_forms_panel(&mut app, &ctx, Vec::new());
        assert!(crate::scenario::rect_of("forms_pick_vertex").is_none());
        assert!(crate::scenario::rect_of("forms_scale_mode").is_none());
        assert!(crate::scenario::handle_at("forms_repair_reattach").is_some());
    }
    #[test]
    fn filter_buttons_keep_selected_entities_pivot_and_history_while_the_filter_changes() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        h.app.preferences.forms_preserve_selection = true;
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[8,8,1],"segments":[2,2,1],"levels":0})).unwrap();
        h.app.cam.target = Vec3::ZERO;
        h.app.cam.distance = 18.0;
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.fov = 0.0;
        live_cad::install_for_test(&mut h.app);
        h.frames(3);
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_pick_face");
        let at_face = |h: &crate::scenario::Harness, id: usize| {
            let form = h.app.session.forms_prototype.as_ref().unwrap();
            let face = &form.logical.faces[id];
            let center = face.iter().map(|&vertex| form.surface.vertices[vertex]).fold(Vec3::ZERO, |sum, point| sum + point) / face.len() as f64;
            crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()).to_screen(center).unwrap()
        };
        let point = at_face(&h, 0);
        h.call("ui.click", json!({"x":point.x,"y":point.y}));
        crate::test_support::play(&mut h);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(0)]));
        assert!(h.app.forms_prototype.selected.len() > 1, "one selected face contains multiple points");
        let entities = h.app.forms_prototype.elements.clone();
        let selected = h.app.forms_prototype.selected.clone();
        let pivot = Vec3::new(3.5, 3.5, 0.0);
        h.app.forms_prototype.pivot = Some(pivot);
        let source = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
        // Leave a range anchor and a press from the old filter pending. A filter
        // switch must discard them without changing the persistent selection.
        selection::pressed(&mut h.app, Element::Face(0), false);
        selection::released(&mut h.app, None);
        selection::pressed(&mut h.app, Element::Face(1), true);
        for (filter, mode) in [("vertex", Pick::Vertex), ("vertex", Pick::Vertex), ("edge", Pick::Edge), ("all", Pick::All), ("face", Pick::Face)] {
            crate::test_support::click(&mut h, &format!("forms_pick_{filter}"));
            assert!(h.app.forms_prototype.pick == mode);
            selection::released(&mut h.app, None);
            h.frames(1);
            assert_eq!(h.app.forms_prototype.elements, entities);
            assert_eq!(h.app.forms_prototype.selected, selected);
            assert_eq!(h.app.forms_prototype.pivot, Some(pivot));
            assert_eq!(panel::selection_summary(&h.app), "Selected: 1 face");
            assert!(h.widget("Selected: 1 face").is_some(), "the rendered summary describes selection, not the current filter");
            assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), source);
        }
        let point = at_face(&h, 1);
        h.call("ui.click", json!({"x":point.x,"y":point.y}));
        crate::test_support::play(&mut h);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(1)]));
        assert!(h.app.forms_prototype.pivot.is_none(), "an actual selection change still resets the pivot");
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), source);
    }
    #[test]
    fn legacy_filter_buttons_clear_selection_and_pivot_even_when_the_same_filter_is_clicked() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        h.app.run("form.prototype.create", json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        // Handle lookup, hover and press each advance the real UI. Qualify the
        // immutable producers before those frames: a newly wrapped CAD report
        // or disappearing source-curve status row above the filters must not
        // move a button between coordinate lookup and the actual press.
        live_cad::install_for_test(&mut h.app);
        let curves = solidcraft_engine::forms_prototype::insertion_curves(&h.app.session, controls::tolerance(&h.app).unwrap(), &[]).unwrap();
        curves::install_for_test(&mut h.app, Ok(curves));
        h.call("ui.prefs", json!({"forms_preserve_selection":false}));
        h.frames(3);
        assert!(!h.app.preferences.forms_preserve_selection);
        let source = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
        for (filter, mode) in [("vertex", Pick::Vertex), ("vertex", Pick::Vertex), ("edge", Pick::Edge), ("all", Pick::All), ("face", Pick::Face)] {
            h.app.forms_prototype.elements = BTreeSet::from([Element::Face(0)]);
            selection::sync(&mut h.app);
            h.app.forms_prototype.pivot = Some(Vec3::new(1.0, 2.0, 0.0));
            h.frames(1);
            assert!(live_cad::mesh(&h.app).is_some(), "filter {filter}: CAD fixture must remain qualified before the real click");
            assert!(matches!(curves::ready(&h.app), Some(Ok(_))), "filter {filter}: exact source curves must remain prepared");
            let handle = format!("forms_pick_{filter}");
            let at = crate::scenario::handle_at(&handle).unwrap();
            crate::test_support::click(&mut h, &handle);
            let current = match h.app.forms_prototype.pick {
                Pick::All => "all",
                Pick::Vertex => "vertex",
                Pick::Edge => "edge",
                Pick::Face => "face",
            };
            assert!(h.app.forms_prototype.pick == mode, "filter {filter} at {at:?}: real button click left current filter {current}");
            assert!(
                h.app.forms_prototype.elements.is_empty(),
                "filter {filter} at {at:?}, current {current}: legacy click retained entities {:?}",
                h.app.forms_prototype.elements
            );
            assert!(h.app.forms_prototype.selected.is_empty(), "filter {filter}, current {current}: legacy click retained expanded points");
            assert!(h.app.forms_prototype.pivot.is_none(), "filter {filter}, current {current}: legacy click retained the custom pivot");
            assert_eq!(panel::selection_summary(&h.app), "Nothing selected");
            assert!(h.widget("Nothing selected").is_some());
            assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), source);
        }
    }
    #[test]
    fn selection_summary_counts_mixed_entities_and_a_whole_surface_instead_of_its_points() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        h.app.run("form.prototype.create", json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        let face = h.app.session.forms_prototype.as_ref().unwrap().logical.faces[0].clone();
        let edge = [face[0].min(face[1]), face[0].max(face[1])];
        h.app.forms_prototype.elements = BTreeSet::from([Element::Vertex(face[2]), Element::Edge(edge), Element::Face(0)]);
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Vertex;
        h.frames(3);
        assert_eq!(panel::selection_summary(&h.app), "Selected: 1 point, 1 edge, 1 face");
        assert!(h.widget("Selected: 1 point, 1 edge, 1 face").is_some());
        let next = h.app.session.forms_prototype.as_ref().unwrap().logical.faces[1].clone();
        h.app.forms_prototype.elements.extend([
            Element::Vertex(face[3]),
            Element::Edge([next[0].min(next[1]), next[0].max(next[1])]),
            Element::Face(1),
        ]);
        selection::sync(&mut h.app);
        h.frames(1);
        assert_eq!(panel::selection_summary(&h.app), "Selected: 2 points, 2 edges, 2 faces");
        assert!(h.widget("Selected: 2 points, 2 edges, 2 faces").is_some());
        h.app.run("form.prototype.close", json!({})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let body = h.app.session.model.state().bodies[0].clone();
        let top = (0..body.body.face_count()).find(|&id| body.body.planar_face(id).is_some_and(|plane| plane.normal().dot(Vec3::Z) > 0.99)).unwrap();
        h.app.run("form.surface", json!({"body":"Support","face":top,"segments":[2,2],"partition":false})).unwrap();
        live_cad::install_for_test(&mut h.app);
        h.app.forms_prototype.elements = BTreeSet::from([Element::Surface]);
        selection::sync(&mut h.app);
        assert!(h.app.forms_prototype.selected.len() > 1);
        h.frames(3);
        assert_eq!(panel::selection_summary(&h.app), "Selected: 1 surface");
        assert!(h.widget("Selected: 1 surface").is_some());
    }
    #[test]
    fn freeze_buttons_freeze_the_selection_and_soft_selection_holds_frozen_points() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        h.app.run("form.prototype.create", json!({"primitive":"face","segments":[2,2,1],"levels":1})).unwrap();
        let face = h.app.session.forms_prototype.as_ref().unwrap().logical.faces[0].clone();
        h.app.forms_prototype.elements = BTreeSet::from([Element::Vertex(face[0]), Element::Vertex(face[1])]);
        selection::sync(&mut h.app);
        // Freeze and Unfreeze are under the card's More, below the fold of the card's scroll
        // area at the default window height: a tall window shows the whole open card.
        h.app.forms_prototype.more_open_by_default = true;
        h.call("ui.resize", json!({"width":1600,"height":2400}));
        h.frames(3);
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_freeze");
        let frozen = h.app.session.forms_prototype.as_ref().unwrap().frozen.clone();
        assert_eq!(frozen, BTreeSet::from([face[0], face[1]]));
        assert_eq!(panel::selection_summary(&h.app), "Selected: 2 points, 2 frozen");
        // Soft selection around a free point neither drives nor drags the frozen ones.
        h.app.forms_prototype.elements = BTreeSet::from([Element::Vertex(face[2])]);
        selection::sync(&mut h.app);
        h.app.forms_prototype.soft.enabled = true;
        h.app.forms_prototype.soft.radius = "100 mm".into();
        let targets = soft_selection::targets(&h.app, false).unwrap();
        assert!(targets.indices.len() > 1, "the soft region reaches beyond the selected point");
        assert!(targets.indices.iter().all(|id| !frozen.contains(id)));
        assert!(frozen.iter().all(|id| targets.influence.get(id).is_none_or(|w| *w == 0.0)));
        h.app.forms_prototype.soft.enabled = false;
        h.frames(2);
        settle(&mut h);
        crate::test_support::click(&mut h, "forms_unfreeze_all");
        assert!(h.app.session.forms_prototype.as_ref().unwrap().frozen.is_empty());
    }
    #[test]
    fn shift_ranges_ctrl_toggling_and_live_greedy_preferences_use_logical_points() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","segments":[3,3,1]})).unwrap();
        h.app.forms_prototype.pick = Pick::Vertex;
        settle(&mut h);
        let position = |h: &crate::scenario::Harness, id: usize| {
            let f = h.app.session.forms_prototype.as_ref().unwrap();
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            proj.to_screen(f.surface.vertices[id]).unwrap()
        };
        let a = position(&h, 0);
        let b = position(&h, 15);
        h.call("ui.click", json!({"x":a.x,"y":a.y}));
        crate::test_support::play(&mut h);
        h.call("ui.click", json!({"x":b.x,"y":b.y,"shift":true}));
        crate::test_support::play(&mut h);
        assert_eq!(h.app.forms_prototype.elements.len(), 16);
        let p = position(&h, 5);
        h.call("ui.click", json!({"x":p.x,"y":p.y,"ctrl":true}));
        crate::test_support::play(&mut h);
        assert_eq!(h.app.forms_prototype.elements.len(), 15);
        h.app.forms_prototype.elements.clear();
        h.app.forms_prototype.selected.clear();
        h.call("ui.prefs", json!({"forms_greedy_selection":true}));
        for p in [a, b] {
            h.call("ui.click", json!({"x":p.x,"y":p.y}));
            crate::test_support::play(&mut h);
        }
        assert_eq!(h.app.forms_prototype.elements.len(), 2);
        h.call("ui.prefs", json!({"forms_greedy_selection":false}));
        let p = position(&h, 4);
        h.call("ui.click", json!({"x":p.x,"y":p.y}));
        crate::test_support::play(&mut h);
        assert_eq!(h.app.forms_prototype.elements.len(), 1);
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
    }
    use egui::Rect;
    #[test]
    fn the_cage_tints_picked_and_hovered_faces_in_the_main_views_preview() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({})).unwrap();
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let draw = |app: &mut SolveApp| {
            view_scene(app, &proj);
            (app.preview.key, app.preview.slot.lock().unwrap().clone().unwrap().tris)
        };
        let (plain_key, plain) = draw(&mut app);
        assert!(!plain.is_empty());
        app.forms_prototype.elements.insert(Element::Face(0));
        app.forms_prototype.hover = Some(Element::Face(1));
        let (tinted_key, tinted) = draw(&mut app);
        assert_ne!(tinted_key, plain_key, "a pick or hover sends the scene again");
        assert_eq!(tinted.len(), plain.len(), "tints recolour the surface; they add no geometry");
        assert_ne!(tinted, plain);
        app.forms_prototype.elements.clear();
        app.forms_prototype.hover = None;
        let (cleared_key, cleared) = draw(&mut app);
        assert_ne!(cleared_key, tinted_key);
        assert_eq!(cleared, plain, "clearing the pick leaves no tint behind");
    }
    #[test]
    fn cancelling_new_form_reuploads_empty_design_scene() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0));
        let ctx = egui::Context::default();
        let draw_design = |app: &mut SolveApp| {
            let _ = crate::test_support::frame(&ctx, egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                crate::viewport::show(app, ui);
            });
        };
        let consume_design_uploads = |app: &SolveApp| {
            let [model, sketch, hl, _] = app.viewport.upload_slots_for_test();
            (model.lock().unwrap().take(), sketch.lock().unwrap().take(), hl.lock().unwrap().take())
        };

        draw_design(&mut app);
        let (initial_model, initial_sketch, initial_hl) = consume_design_uploads(&app);
        assert!(initial_model.is_some() && initial_sketch.is_some() && initial_hl.is_some());
        let initial_keys = app.viewport.upload_keys_for_test();
        assert_ne!(initial_keys[0], 0);

        app.run("form.prototype.create", json!({})).unwrap();
        let proj = crate::viewport::projection(&app, rect);
        view_scene(&mut app, &proj);
        let form_scene = app.preview.slot.lock().unwrap().take().unwrap();
        assert!(!form_scene.tris.is_empty(), "creating a form uploads form geometry to the shared GPU renderer");

        app.run("form.prototype.close", json!({})).unwrap();
        assert!(app.session.forms_prototype.is_none());

        draw_design(&mut app);
        let (reuploaded_model, reuploaded_sketch, reuploaded_hl) = consume_design_uploads(&app);
        let restored = reuploaded_model.expect("cancelling a new form must re-upload the empty design scene to replace the form's GPU batches");
        assert!(restored.tris.is_empty() && restored.instanced.is_empty(), "empty design scene has no form body geometry");
        assert!(reuploaded_sketch.is_some(), "sketch scene must re-upload after cancelling a form");
        assert!(reuploaded_hl.is_some(), "highlight scene must re-upload after cancelling a form");
    }
    /// The patch lines and the wire lie on the Form's own faces, so they are raised lines: the top
    /// bit of a line's width word. Plain ones broke into dashes with supersampling on.
    #[test]
    fn the_forms_lines_are_raised_off_its_faces() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        app.run("form.prototype.create", json!({})).unwrap();
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let mut lines = |wire: bool| {
            app.forms_prototype.wire = wire;
            view_scene(&mut app, &proj);
            let scene = app.preview.slot.lock().unwrap().take().unwrap();
            let words: Vec<u32> = scene.lines.as_chunks::<32>().0.iter().map(|line| u32::from_le_bytes(line[28..].try_into().unwrap())).collect();
            assert!(words.iter().all(|word| word >> 31 == 1), "every line on the Form is raised (wire {wire})");
            words.len()
        };
        let patches = lines(false);
        assert!(patches > 0);
        assert!(lines(true) > patches, "the wire adds its own");
    }
    #[test]
    fn cancelling_edited_form_reuploads_original_design_scene() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[10,10,10],"segments":[1,1,1],"levels":0})).unwrap();
        let feature = app.run("form.prototype.commit", json!({"name":"BoxForm","tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();

        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0));
        let ctx = egui::Context::default();
        let draw_design = |app: &mut SolveApp| {
            let _ = crate::test_support::frame(&ctx, egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                crate::viewport::show(app, ui);
            });
        };
        let consume_design_uploads = |app: &SolveApp| {
            let [model, sketch, hl, _] = app.viewport.upload_slots_for_test();
            (model.lock().unwrap().take(), sketch.lock().unwrap().take(), hl.lock().unwrap().take())
        };

        draw_design(&mut app);
        let (initial_model, _, _) = consume_design_uploads(&app);
        assert!(initial_model.is_some());
        let original_key = app.viewport.upload_keys_for_test()[0];
        assert_ne!(original_key, 0);

        app.run("form.edit", json!({"feature":feature})).unwrap();
        app.run("form.prototype.parameters", json!({"dimensions":[25,25,25]})).unwrap();
        let proj = crate::viewport::projection(&app, rect);
        view_scene(&mut app, &proj);
        assert!(app.preview.slot.lock().unwrap().take().is_some());

        app.run("form.prototype.close", json!({})).unwrap();
        assert!(app.session.forms_prototype.is_none());

        draw_design(&mut app);
        assert_eq!(app.viewport.upload_keys_for_test()[0], original_key, "document scene key is unchanged after cancelling form edit");
        let (reuploaded_model, reuploaded_sketch, reuploaded_hl) = consume_design_uploads(&app);
        assert!(
            reuploaded_model.is_some(),
            "cancelling an edited form must re-upload the original design scene even when the document scene key matches"
        );
        assert!(reuploaded_sketch.is_some());
        assert!(reuploaded_hl.is_some());
    }
    #[test]
    fn all_filter_paints_unselected_surface_points_and_clicks_them() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({})).unwrap();
        settle(&mut h);
        assert!(h.app.forms_prototype.selected.is_empty());
        let positions = h.app.forms_prototype.projected.clone();
        assert!(positions.len() >= 4);
        let inspected = inspect(&h.app);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        for &(index, world, p) in &positions {
            let handle = inspected["vertices"].as_array().unwrap().iter().find(|handle| handle["index"] == index).unwrap();
            assert_eq!(handle["world"], json!([world.x, world.y, world.z]));
            assert_eq!(handle["screen"], json!([p.x, p.y]));
            assert_eq!(proj.to_screen(world), Some(p), "inspection must report the exact point used to paint this handle");
            let mut painted = false;
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Circle(c) = shape
                        && c.center.distance(p) < 0.1
                        && c.radius >= 3.0
                    {
                        painted = true;
                    }
                });
            }
            assert!(painted, "surface point at {p:?} was hidden with the default All filter");
        }
        let (index, _, p) = positions[0];
        h.call("ui.click", json!({"x":p.x,"y":p.y}));
        crate::test_support::play(&mut h);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Vertex(index)]));
    }
    #[test]
    fn shift_gizmo_extrudes_box_and_quadball_even_when_scale_is_selected() {
        for primitive in ["box", "quadball"] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("form.prototype.create", json!({"primitive":primitive})).unwrap();
            settle(&mut h);
            let f = h.app.session.forms_prototype.as_ref().unwrap();
            let before = f.cage.clone();
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let pos = f
                .logical
                .faces
                .iter()
                .enumerate()
                .find_map(|(id, face)| {
                    let p = face.iter().map(|&i| f.surface.vertices[i]).fold(Vec3::ZERO, |s, p| s + p) / face.len() as f64;
                    let screen = proj.to_screen(p)?;
                    (surface::nearest(&h.app, &proj, screen) == Some(Element::Face(id))).then_some(screen)
                })
                .unwrap();
            h.call("ui.click", json!({"x":pos.x,"y":pos.y}));
            crate::test_support::play(&mut h);
            settle(&mut h);
            crate::test_support::click(&mut h, "forms_scale_mode");
            let [x0, y0] = h.at(&json!({"gizmo":"x"})).unwrap();
            let [x1, y1] = h.at(&json!({"gizmo":"x","by":[8,0,0]})).unwrap();
            h.call("ui.drag", json!({"x0":x0,"y0":y0,"x1":x1,"y1":y1,"shift":true,"steps":8}));
            crate::test_support::play(&mut h);
            settle_released_extrusion(&mut h);
            let after = h.app.session.forms_prototype.as_ref().unwrap();
            assert_eq!(after.cage.faces.len(), before.faces.len() + 4, "{primitive}: {:?}", h.app.status);
            assert_eq!(after.inspect()["undo"], 1);
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().cage, before);
            settle(&mut h);
            crate::test_support::click(&mut h, "forms_pick_all");
            let end = pos + egui::vec2(35.0, -20.0);
            let shift = egui::Modifiers { shift: true, ..Default::default() };
            h.app.synthetic.extend([
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                egui::Event::ModifiersChanged(shift),
                egui::Event::PointerMoved(end),
                egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: shift },
            ]);
            crate::test_support::play(&mut h);
            settle_released_extrusion(&mut h);
            let after = h.app.session.forms_prototype.as_ref().unwrap();
            assert_eq!(after.cage.faces.len(), before.faces.len() + 4, "Shift pressed after mouse-down: {primitive}");
            assert_eq!(after.inspect()["undo"], 1);
        }
    }
    #[test]
    fn shift_drag_extrudes_once_and_undo_restores_source() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"segments":[1,1,1]})).unwrap();
        fit(&mut app);
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        app.forms_prototype.pick = Pick::Face;
        let form = app.session.forms_prototype.as_ref().unwrap();
        let cage = form.cage.clone();
        let start = form
            .logical
            .faces
            .iter()
            .enumerate()
            .find_map(|(id, face)| {
                let center = face.iter().map(|&i| form.surface.vertices[i]).fold(Vec3::ZERO, |s, p| s + p) / face.len() as f64;
                let p = proj.to_screen(center)?;
                (surface::nearest(&app, &proj, p) == Some(Element::Face(id))).then_some(p)
            })
            .unwrap();
        let ctx = egui::Context::default();
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        begin_drag(&mut app, &proj, start, egui::Modifiers { shift: true, ..Default::default() });
        for distance in [35.0, 70.0] {
            pull(&mut app, start + egui::vec2(distance, -20.0));
            extrusion::flush_for_test(&mut app, &ctx).unwrap();
            let f = app.session.forms_prototype.as_ref().unwrap();
            assert_eq!(f.logical.faces.len(), 14, "six original faces and eight editable walls");
            assert_eq!(f.cage.faces.len(), 32, "24 refined source cells and eight wall cells");
            assert_eq!(f.hierarchy.as_ref().unwrap().base, cage);
            assert_eq!(f.inspect()["undo"], 1);
        }
        assert!(extrusion::release(&mut app));
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(!extrusion::active(&app));
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage, cage);
    }

    #[test]
    fn shift_drag_of_refined_free_edge_selects_the_translated_wall_rim() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[10,10,1],"segments":[2,2,1],"levels":1})).unwrap();
        h.app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        h.app.forms_prototype.pick = Pick::Edge;
        fit(&mut h.app);
        // Edges are picked on curves a worker prepares. Between the CAD preview's answer and theirs no
        // edge can be picked, and on a loaded machine a fixed frame count can stop right there.
        settle(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let ring = form.cage.boundary_loops().unwrap().remove(0);
        let rim: BTreeSet<_> =
            ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)).take(ring.len()).map(|(a, b)| (a.min(b), a.max(b))).collect();
        let layout = form.hierarchy.as_ref().unwrap().layout().unwrap();
        let (start, wall_count) = layout
            .paths
            .iter()
            .filter(|(_, path)| path.len() > 2 && path.windows(2).all(|p| rim.contains(&(p[0].min(p[1]), p[0].max(p[1])))))
            .find_map(|(edge, path)| {
                let (_, points) = form.surface.boundaries.iter().find(|(e, _)| e == edge)?;
                let point = proj.to_screen(*points.get(points.len() / 2)?)?;
                (surface::nearest(&h.app, &proj, point) == Some(Element::Edge(*edge))).then_some((point, path.len() - 1))
            })
            .unwrap();
        h.call("ui.drag", json!({"x0":start.x,"y0":start.y,"x1":start.x+35.0,"y1":start.y-20.0,"shift":true,"steps":8}));
        crate::test_support::play(&mut h);
        settle_released_extrusion(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage.faces.len(), before.cage.faces.len() + wall_count, "{:?}", h.app.status);
        assert_eq!(form.inspect()["undo"], 2);
        let front: BTreeSet<_> = form.extruded_edges().iter().copied().map(Element::Edge).collect();
        assert_eq!(front.len(), wall_count);
        assert_eq!(h.app.forms_prototype.elements, front);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn shift_drag_on_a_refined_mirror_face_extrudes_both_sides_once() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[16,12,1],"segments":[4,3,1],"levels":1})).unwrap();
        app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let root = {
            let f = app.session.forms_prototype.as_ref().unwrap();
            f.logical.faces.iter().position(|face| face.iter().all(|&v| f.cage.points[v].x >= 4.0)).unwrap()
        };
        app.session.execute("form.prototype.refine", &json!({"faces":[root],"counts":[2,2]})).unwrap();
        fit(&mut app);
        app.forms_prototype.pick = Pick::Face;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let f = app.session.forms_prototype.as_ref().unwrap();
        let before = f.definition();
        let checkpoint_count = f.inspect()["undo"].as_u64().unwrap();
        let start = f
            .logical
            .faces
            .iter()
            .enumerate()
            .skip(before.hierarchy.as_ref().unwrap().base.faces.len())
            .find_map(|(id, face)| {
                if face.is_empty() || !face.iter().all(|&v| f.cage.points[v].x > 3.5) {
                    return None;
                }
                let center = face.iter().map(|&i| f.surface.vertices[i]).fold(Vec3::ZERO, |a, b| a + b) / face.len() as f64;
                let p = proj.to_screen(center)?;
                (surface::nearest(&app, &proj, p) == Some(Element::Face(id))).then_some(p)
            })
            .unwrap();
        let ctx = egui::Context::default();
        begin_drag(&mut app, &proj, start, egui::Modifiers { shift: true, ..Default::default() });
        for distance in [22.0, 44.0] {
            pull(&mut app, start + egui::vec2(distance, -15.0));
            extrusion::flush_for_test(&mut app, &ctx).unwrap();
            let f = app.session.forms_prototype.as_ref().unwrap();
            assert_eq!(f.cage.faces.len(), before.cage.faces.len() + 8, "{:?}", app.status);
            assert_eq!(f.inspect()["undo"], checkpoint_count + 1);
            f.symmetry.as_ref().unwrap().validate_reflection(&f.cage).unwrap();
        }
        assert!(extrusion::release(&mut app));
        extrusion::flush_for_test(&mut app, &ctx).unwrap();
        assert!(!extrusion::active(&app));
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn shift_drag_of_a_trimmed_edge_selects_editable_wall_rim() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
        h.app.run("form.prototype.refine", json!({"faces":[5],"counts":[2,2]})).unwrap();
        let old = h.app.session.forms_prototype.as_ref().unwrap().logical.faces[16].clone();
        h.app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[16]})).unwrap();
        h.app.forms_prototype.pick = Pick::Edge;
        fit(&mut h.app);
        settle(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let hierarchy = form.hierarchy.as_ref().unwrap();
        let start = old
            .iter()
            .copied()
            .zip(old.iter().copied().cycle().skip(1))
            .take(old.len())
            .find_map(|(a, b)| {
                let attachment = hierarchy.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5)?;
                let key = [attachment.edge[0].min(attachment.edge[1]), attachment.edge[0].max(attachment.edge[1])];
                let (_, path) = form.surface.boundaries.iter().find(|(edge, _)| *edge == key)?;
                let point = proj.to_screen(path[path.len() / 2])?;
                (surface::nearest(&h.app, &proj, point) == Some(Element::Edge(key))).then_some(point)
            })
            .unwrap();
        h.call("ui.drag", json!({"x0":start.x,"y0":start.y,"x1":start.x+23.0,"y1":start.y-32.0,"shift":true,"steps":8}));
        crate::test_support::play(&mut h);
        settle_released_extrusion(&mut h);
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage, before.cage, "{:?}", h.app.status);
        let first = before.cage.points.len();
        assert_eq!(form.extruded_edges(), &[[first, first + 1]], "{:?}", h.app.status);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Edge([first, first + 1])]));
        assert!(form.selectable_control(first));
        assert_eq!(form.logical.faces.len(), before.hierarchy.unwrap().leaves.len() + 1);
        assert_eq!(form.inspect()["undo"], 3);
        let h_form = form.hierarchy.as_ref().unwrap();
        let wall = h_form.validated_trim_wall().unwrap().unwrap();
        let a = wall.attachment().edge[0];
        live_cad::install_for_test(&mut h.app);
        let exact = live_cad::selection_geometry(&h.app).unwrap();
        let solidcraft_engine::doc::forms::SelectionGuides::Subdivision(curves) = &exact.guides else { panic!("missing exact trim wall guides") };
        let cap = curves.iter().find(|curve| curve.edge == [first, first + 1]).unwrap();
        let side = curves.iter().find(|curve| curve.edge == [a, first]).unwrap();
        let (range, cap) = cap.rational_pieces().unwrap().into_iter().find(|(r, _)| r[0] <= 0.5 && r[1] >= 0.5).unwrap();
        let domain = [cap.knots[cap.degree], cap.knots[cap.ctrl.len()]];
        let t = (0.5 - range[0]) / (range[1] - range[0]);
        let (_, tangent) = cap.eval(domain[0] * (1.0 - t) + domain[1] * t).unwrap();
        let tangent = Vec3::new(tangent[0], tangent[1], tangent[2]).normalized().unwrap();
        let sweep = (side.at(1.0).unwrap() - side.at(0.0).unwrap()).normalized().unwrap();
        h.app.forms_prototype.orientation = 2;
        h.app.forms_prototype.gizmo_drag = None;
        let directions = basis(&h.app).unwrap();
        assert!(directions[0].dot(tangent) > 0.999999);
        assert!(directions[2].dot(tangent).abs() < 1e-6);
        assert!(directions[2].dot(sweep).abs() < 1e-6);
        assert!(directions[0].cross(directions[1]).dot(directions[2]) > 0.999999);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.forms_prototype.as_ref().unwrap().hierarchy.as_ref().is_some_and(|h| !h.has_trim_wall()));
    }

    #[test]
    fn exact_selection_axes_follow_placement_for_faces_edges_and_points() {
        for refined in [false, true] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[12,9,1],"segments":[3,3,1],"levels":0})).unwrap();
            if refined {
                app.session.execute("form.prototype.refine", &json!({"faces":[4],"counts":[2,1]})).unwrap();
            }
            let face = if refined { 9 } else { 4 };
            let f = app.session.forms_prototype.as_ref().unwrap();
            let [a, b] = [f.logical.faces[face][0], f.logical.faces[face][1]];
            let elements = [Element::Face(face), Element::Edge([a.min(b), a.max(b)]), Element::Vertex(a)];
            app.forms_prototype.orientation = 2;
            live_cad::install_for_test(&mut app);
            let mut original = Vec::new();
            for element in elements {
                app.forms_prototype.elements = BTreeSet::from([element]);
                let dirs = basis(&app).unwrap();
                assert!(dirs[2].dist(Vec3::Z) < 1e-8);
                assert!(dirs[0].cross(dirs[1]).dist(dirs[2]) < 1e-8);
                original.push(dirs);
            }
            fit(&mut app);
            app.forms_prototype.pick = Pick::Vertex;
            app.forms_prototype.axis = Axis::X;
            let projection = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
            let at = projection.to_screen(app.session.forms_prototype.as_ref().unwrap().surface.vertices[a]).unwrap();
            begin_drag(&mut app, &projection, at, egui::Modifiers::NONE);
            let drag = app.forms_prototype.drag.as_ref().unwrap();
            assert_eq!(drag.basis, original[2]);
            assert_eq!(drag.constraint_axes, original[2]);
            app.cam.roll = 0.74;
            assert_eq!(app.forms_prototype.drag.as_ref().unwrap().basis, original[2]);
            app.forms_prototype.drag = None;
            selection::cancel_press(&mut app);
            let axis = Vec3::new(0.6, 0.8, 0.0);
            let matrix = solidcraft_engine::doc::rigid(Vec3::new(6.0, 2.0, -3.0), Vec3::ZERO, axis, std::f64::consts::PI);
            let placement = solidcraft_engine::doc::forms::Placement::from_matrix(&matrix).unwrap();
            app.session.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
            assert_eq!(basis(&app), Err("forms.selection_frame.current_cad"));
            app.cam.roll = 0.74;
            live_cad::tick(&mut app, &egui::Context::default());
            assert!(live_cad::selection_geometry(&app).is_some());
            for (element, before) in elements.into_iter().zip(original) {
                app.forms_prototype.elements = BTreeSet::from([element]);
                let dirs = basis(&app).unwrap();
                for (actual, local) in dirs.into_iter().zip(before) {
                    assert!(actual.dist(placement.vector(local)) < 1e-8);
                }
                assert!(dirs[2].dist(-Vec3::Z) < 1e-8);
                assert!(dirs[0].cross(dirs[1]).dist(dirs[2]) < 1e-8);
            }
            app.forms_prototype.elements.extend(elements);
            app.forms_prototype.selection.active = None;
            assert_eq!(basis(&app), Err("forms.selection_frame.single_element"));
        }
    }

    #[test]
    fn mixed_selection_axes_follow_the_last_direct_pick_and_forget_a_removed_member() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        fit(&mut app);
        live_cad::install_for_test(&mut app);
        app.forms_prototype.orientation = 2;
        app.forms_prototype.pick = Pick::Vertex;
        let face = Element::Face(0);
        // Point 4 is the rounded corner with collinear fitted derivatives.
        // This gesture tests a point with its own qualified selection frame.
        let vertex_id = 1;
        let vertex = Element::Vertex(vertex_id);
        let exact = live_cad::selection_geometry(&app).unwrap();
        let face_axes = exact.frame(face).unwrap();
        let vertex_axes = exact.frame(vertex).unwrap();
        assert!(face_axes[0].dist(vertex_axes[0]) > 0.1, "the fixture must discriminate the two frames");
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let screen = proj.to_screen(exact.points.as_ref().unwrap()[&vertex_id]).unwrap();
        assert_eq!(surface::nearest(&app, &proj, screen), Some(vertex));

        app.forms_prototype.elements = BTreeSet::from([face]);
        assert_eq!(basis(&app), Ok(face_axes));
        begin_drag(&mut app, &proj, screen, egui::Modifiers::COMMAND);
        assert_eq!(app.forms_prototype.elements, BTreeSet::from([face, vertex]));
        assert_eq!(selection::active(&app), Some(vertex));
        assert_eq!(app.forms_prototype.drag.as_ref().unwrap().basis, vertex_axes);
        assert_eq!(basis(&app), Ok(vertex_axes));
        let click = app.forms_prototype.drag.take().unwrap();
        selection::released(&mut app, click.toggle);

        begin_drag(&mut app, &proj, screen, egui::Modifiers::COMMAND);
        let click = app.forms_prototype.drag.take().unwrap();
        selection::released(&mut app, click.toggle);
        assert_eq!(app.forms_prototype.elements, BTreeSet::from([face]));
        assert_eq!(selection::active(&app), None);
        assert_eq!(basis(&app), Ok(face_axes));
        select_all(&mut app);
        assert!(app.forms_prototype.elements.len() > 1);
        assert_eq!(basis(&app), Err("forms.selection_frame.single_element"));
    }

    #[test]
    fn missing_selection_frame_keeps_click_and_refuses_to_author_a_drag() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        fit(&mut app);
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.orientation = 2;
        let projection = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let f = app.session.forms_prototype.as_ref().unwrap();
        let id = f.cage.points.iter().position(|&p| p == Vec3::ZERO).unwrap();
        let point = projection.to_screen(f.surface.vertices[id]).unwrap();
        let source = f.definition();
        begin_drag(&mut app, &projection, point, egui::Modifiers::NONE);
        assert!(app.forms_prototype.drag.is_none());
        pull(&mut app, point + egui::vec2(30.0, 10.0));
        selection::release_blocked_drag(&mut app);
        assert_eq!(app.forms_prototype.elements, BTreeSet::from([Element::Vertex(id)]));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
    }

    #[test]
    fn ctrl_click_deselects_a_frozen_point_with_soft_selection_on() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        fit(&mut app);
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "1 mm".into();
        let projection = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let f = app.session.forms_prototype.as_ref().unwrap();
        let id = f.cage.points.iter().position(|&p| p == Vec3::ZERO).unwrap();
        let point = projection.to_screen(f.surface.vertices[id]).unwrap();
        app.session.execute("form.prototype.freeze", &json!({"vertices":[id]})).unwrap();
        for selected in [true, false] {
            begin_drag(&mut app, &projection, point, egui::Modifiers::COMMAND);
            assert!(app.forms_prototype.drag.is_none());
            selection::release_blocked_drag(&mut app);
            assert_eq!(app.forms_prototype.elements.contains(&Element::Vertex(id)), selected);
        }
    }

    #[test]
    fn screen_drag_moves_picked_vertices_and_undo_restores_them() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({})).unwrap();
        fit(&mut app);
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let cage = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let start = proj.to_screen(app.session.forms_prototype.as_ref().unwrap().surface.vertices[0]).unwrap();
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        assert!(!app.forms_prototype.selected.is_empty());
        pull(&mut app, start + egui::vec2(70.0, -40.0));
        assert_ne!(app.session.forms_prototype.as_ref().unwrap().cage, cage);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage, cage);
    }

    #[test]
    fn cancelling_a_transform_only_undoes_its_current_authored_edit() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        fit(&mut app);
        app.forms_prototype.pick = Pick::Vertex;
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let form = app.session.forms_prototype.as_ref().unwrap();
        let vertex = form.cage.points.iter().position(|&point| point == Vec3::ZERO).unwrap();
        let point = form.surface.vertices[vertex];
        let before = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        assert!(undo > 0);
        let start = proj.to_screen(point).unwrap();
        let end_x = proj.to_screen(point + Vec3::X * 3.0).unwrap();
        let end_y = proj.to_screen(point + Vec3::Y * 3.0).unwrap();
        let ctx = egui::Context::default();
        let id = egui::Id::unique("cancel_form_transform");

        app.forms_prototype.axis = Axis::X;
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        assert_eq!(app.forms_prototype.drag.as_ref().unwrap().indices, [vertex]);
        pull(&mut app, end_x);
        let drag = app.forms_prototype.drag.as_ref().unwrap();
        assert!(drag.moved && !drag.authored, "the symmetry plane constrains this sample to a no-op");
        cancel_transform_gesture(&mut app, &ctx, id);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);

        // A no-op sample must leave the first checkpoint available to the
        // first effective sample, such as free motion along the symmetry plane.
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        pull(&mut app, end_x);
        app.forms_prototype.drag.as_mut().unwrap().axis = Axis::Y;
        pull(&mut app, end_y);
        assert!(app.forms_prototype.drag.as_ref().unwrap().authored);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 1);
        cancel_transform_gesture(&mut app, &ctx, id);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);

        app.forms_prototype.axis = Axis::Y;
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        pull(&mut app, end_y);
        assert!(app.forms_prototype.drag.as_ref().unwrap().authored);
        let unrelated = app.session.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::Z;
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[unrelated.x,unrelated.y,unrelated.z]]})).unwrap();
        let latest = app.session.forms_prototype.as_ref().unwrap().definition();
        pull(&mut app, end_y + egui::vec2(60.0, -40.0));
        cancel_transform_gesture(&mut app, &ctx, id);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), latest);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 2);
    }

    #[test]
    fn new_form_tolerance_is_a_preference_and_saved_forms_keep_theirs() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        // A Form a script or an agent finishes without a tolerance fits as the Finish button does.
        assert_eq!(app.preferences.forms_cad_tolerance, solidcraft_engine::forms_prototype::DEFAULT_FINISH_TOLERANCE_MM);
        for invalid in [0.0, -0.01, 1.01] {
            assert!(crate::prefs::control(&mut app, &json!({"forms_cad_tolerance":invalid})).is_err());
            assert_eq!(app.preferences.forms_cad_tolerance, 0.05);
        }
        for value in [0.05, 0.01] {
            crate::prefs::control(&mut app, &json!({"forms_cad_tolerance":value})).unwrap();
            app.session.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
            opened(&mut app);
            assert_eq!(controls::tolerance(&app), Some(value));
            app.session.execute("form.prototype.close", &json!({})).unwrap();
        }
        app.preferences.forms_cad_tolerance = 0.05;
        app.session.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let id = app.session.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap()["feature"].as_u64().unwrap();
        app.session.execute("form.edit", &json!({"feature":id})).unwrap();
        opened(&mut app);
        assert_eq!(controls::tolerance(&app), Some(0.02));
    }
    #[test]
    fn numeric_fields_accept_units_and_keep_angles_and_scale_distinct() {
        use solidcraft_engine::doc::expr::Kind;
        let app = SolveApp::new(Default::default(), Default::default());
        assert_eq!(controls::number(&app, "1 cm + 2 mm", Kind::Length), Some(12.0));
        assert!((controls::number(&app, "90 deg", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((controls::number(&app, "90", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(controls::number(&app, "3/2", Kind::Unitless), Some(1.5));
        assert_eq!(controls::number(&app, "2 mm", Kind::Unitless), None);
        assert_eq!(controls::number(&app, "NaN", Kind::Length), None);
        assert_eq!(controls::number(&app, "inf", Kind::Length), None);
    }
    #[test]
    fn keyboard_selection_and_deletion_stay_inside_the_form() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":1})).unwrap();
        let ctx = egui::Context::default();
        let primary = egui::Modifiers { command: true, ctrl: true, ..Default::default() };
        app.forms_prototype.pick = Pick::Vertex;
        assert!(shortcut(&mut app, &ctx, egui::Key::A, primary));
        assert_eq!(app.forms_prototype.elements.len(), 9);
        assert!(app.forms_prototype.elements.iter().all(|e| matches!(e, Element::Vertex(_))));
        assert!(shortcut(&mut app, &ctx, egui::Key::Delete, egui::Modifiers::NONE));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage.faces.len(), 4);
        app.forms_prototype.pick = Pick::Edge;
        shortcut(&mut app, &ctx, egui::Key::A, primary);
        assert_eq!(app.forms_prototype.elements.len(), 12);
        app.forms_prototype.elements = [Element::Face(0)].into_iter().collect();
        selection::sync(&mut app);
        assert!(shortcut(&mut app, &ctx, egui::Key::Delete, egui::Modifiers::NONE));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage.faces.len(), 3);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        assert!(app.session.doc.features.is_empty());
        assert!(app.forms_prototype.elements.is_empty());
        app.forms_prototype.pick = Pick::Face;
        shortcut(&mut app, &ctx, egui::Key::A, primary);
        assert_eq!(app.forms_prototype.elements.len(), 3);
        assert!(!shortcut(&mut app, &ctx, egui::Key::F, egui::Modifiers::NONE));
        tool_panel::start(&mut app, tool_panel::Mode::Thicken);
        shortcut(&mut app, &ctx, egui::Key::Delete, egui::Modifiers::NONE);
        assert!(app.session.forms_prototype.as_ref().unwrap().has_tool_preview());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage.faces.len(), 3);
        tool_panel::cancel(&mut app);
    }
    #[test]
    fn axis_pull_changes_only_the_requested_coordinate() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({})).unwrap();
        fit(&mut app);
        let proj = crate::viewport::projection(&app, Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let cage = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let start = proj.to_screen(app.session.forms_prototype.as_ref().unwrap().surface.vertices[0]).unwrap();
        app.forms_prototype.axis = Axis::X;
        begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
        let selected = app.forms_prototype.selected.clone();
        pull(&mut app, start + egui::vec2(70.0, -20.0));
        let changed = &app.session.forms_prototype.as_ref().unwrap().cage;
        assert_ne!(changed, &cage);
        for (i, (a, b)) in cage.points.iter().zip(&changed.points).enumerate() {
            if selected.contains(&i) {
                assert_eq!(a.y, b.y);
                assert_eq!(a.z, b.z);
            } else {
                assert_eq!(a, b);
            }
        }
    }
    /// A 20 mm box Form at the origin, open in Form mode with its workers done.
    fn box_form(h: &mut crate::scenario::Harness) {
        h.app.home.open = false;
        h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
        opened(&mut h.app);
        settle(h);
    }
    /// Look along an axis at `target`: from +X with a quarter turn back, from -Y with none.
    fn look(h: &mut crate::scenario::Harness, yaw: f64, target: Vec3) -> Proj {
        h.app.cam_anim = None;
        (h.app.cam.yaw, h.app.cam.pitch, h.app.cam.roll, h.app.cam.fov) = (yaw, 0.0, 0.0, 0.0);
        (h.app.cam.target, h.app.cam.distance) = (target, 150.0);
        settle(h);
        crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap())
    }
    /// The mean X of the control points of the cage face a click at `at` picks.
    fn picked_face_x(app: &SolveApp, proj: &Proj, at: Pos2) -> Option<f64> {
        let Element::Face(face) = surface::nearest(app, proj, at)? else { panic!("a face is picked") };
        let form = app.session.forms_prototype.as_ref().unwrap();
        Some(form.logical.faces[face].iter().map(|&p| form.world_point(form.logical.points[p]).x).sum::<f64>() / 4.0)
    }
    /// Whether the cage's surface is sent as a closed body's, whose cut a section fills, or as an
    /// open one's, whose inside it shows.
    fn cage_is_filled(app: &mut SolveApp, proj: &Proj) -> bool {
        let gpu = app.viewport.gpu.replace(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        view_scene(app, proj);
        app.viewport.gpu = gpu;
        let scene = app.preview.slot.lock().unwrap().clone().unwrap();
        assert_ne!(scene.tris.is_empty(), scene.open_tris.is_empty());
        !scene.tris.is_empty()
    }
    fn view_click(h: &mut crate::scenario::Harness, at: Pos2) {
        assert!(!crate::shell::covered(&h.app, at), "the click is on the view");
        h.frame_with(crate::test_support::pointer(at, true));
        h.frame_with(crate::test_support::pointer(at, false));
        settle(h);
    }

    /// Section Analysis starts while a Form is open. Its dialog takes the view's clicks (a point of
    /// the design and an origin axis) and Escape, and the cage and its selection stay as they were.
    #[test]
    fn section_analysis_opens_over_a_form_and_its_dialog_has_the_pointer_and_escape() {
        use solidcraft_engine::Sel;

        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.app.run("solid.box", json!({"corner":[30,-10,-10],"length":20,"width":20,"height":20,"body_name":"Reference"})).unwrap();
        box_form(&mut h);
        let proj = look(&mut h, 0.0, Vec3::new(25.0, 0.0, 0.0));
        h.app.forms_prototype.pick = Pick::Face;
        h.app.forms_prototype.elements = BTreeSet::from([Element::Face(0)]);
        selection::sync(&mut h.app);
        let source = h.app.session.forms_prototype.as_ref().unwrap().inspect();
        let section = |app: &SolveApp| app.dialog.as_ref().is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::Section { .. }));

        h.app.start("inspect.section");
        h.frames(3);
        assert!(section(&h.app), "Section Analysis opens over the Form: {:?}", h.app.status);
        assert!(open(&h.app));
        let [form, reference] = [Vec3::new(0.0, -10.0, 0.0), Vec3::new(40.0, -10.0, 0.0)].map(|p| proj.to_screen(p).unwrap());
        // The point first: once the picks give a plane, Section Analysis takes no more of them (#44065).
        view_click(&mut h, reference);
        view_click(&mut h, form);
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(0)]), "the click was the dialog's, not the cage's");
        let items = &h.app.dialog.as_ref().unwrap().inputs[0].items;
        // The point in the middle of the design's face, then the X axis, which runs through the Form at
        // the second click: together they give the plane Z = 0.
        assert!(matches!(items.as_slice(), [Sel::Vertex { body, .. }, Sel::Axis { name, .. }] if name == "X" && body == "Reference"), "{items:?}");
        assert!(!cage_is_filled(&mut h.app, &proj), "the dialog's cut opens the cage");
        h.frame_with(crate::test_support::key(egui::Key::Delete));
        h.frame_with(crate::test_support::key(egui::Key::Escape));
        h.frames(2);
        assert!(h.app.dialog.is_none() && open(&h.app), "Escape closes the dialog alone");
        assert_eq!(h.app.forms_prototype.elements, BTreeSet::from([Element::Face(0)]));
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().inspect(), source);

        // Nor do the insert tool's own keys reach it while the dialog has them.
        tools::toggle_insert(&mut h.app, true);
        h.frames(2);
        assert!(tools::active(&h.app));
        h.app.start("inspect.section");
        h.frames(3);
        assert!(section(&h.app));
        h.frame_with(crate::test_support::key(egui::Key::Escape));
        h.frames(2);
        assert!(h.app.dialog.is_none() && tools::active(&h.app), "Escape closes the dialog alone, not the tool under it");
        h.frame_with(crate::test_support::key(egui::Key::Escape));
        h.frames(2);
        assert!(!tools::active(&h.app));

        // Off its middle, clear of the points a click takes first, the design's face gives the plane.
        h.app.start("inspect.section");
        h.frames(3);
        view_click(&mut h, proj.to_screen(Vec3::new(35.0, -10.0, -2.0)).unwrap());
        let items = &h.app.dialog.as_ref().unwrap().inputs[0].items;
        assert!(matches!(items.as_slice(), [Sel::Face { body, .. }] if body == "Reference"), "{items:?}");
        h.step(&json!({"widget":"Save"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none() && open(&h.app));
        assert_eq!(h.app.session.section.len(), 1);
        // A tool that changes the design still waits, and the Form finishes with the section on show.
        h.app.start("solid.extrude");
        assert!(h.app.dialog.is_none());
        h.app.run("form.prototype.commit", json!({})).unwrap();
        assert!(!open(&h.app));
        assert_eq!(h.app.session.section.len(), 1);
    }

    /// Picks stay on the side of a section that is drawn. Looking from +X, the plate hides the box
    /// Form; a YZ cut at the origin takes away the plate and the Form's near half, so the far
    /// half's inside is what the pointer is on. Hiding the cut brings the plate back.
    #[test]
    fn a_form_is_picked_only_where_a_section_keeps_it() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.app.run("solid.box", json!({"corner":[20,-15,-15],"length":5,"width":30,"height":30,"body_name":"Plate"})).unwrap();
        box_form(&mut h);
        let proj = look(&mut h, -std::f64::consts::FRAC_PI_2, Vec3::ZERO);
        let at = proj.to_screen(Vec3::ZERO).unwrap();
        assert!(proj.ray(at).1.x < -0.99, "the view looks along -X");
        h.app.forms_prototype.pick = Pick::Face;
        assert_eq!(picked_face_x(&h.app, &proj, at), None, "the plate is in front");
        assert!(cage_is_filled(&mut h.app, &proj));

        h.app.run("inspect.section", json!({"plane":"YZ","at":0})).unwrap();
        settle(&mut h);
        assert_eq!(picked_face_x(&h.app, &proj, at), Some(-10.0));
        assert!(!cage_is_filled(&mut h.app, &proj), "the inside that is picked is what the view shows");
        view_click(&mut h, at);
        let picked: Vec<_> = h.app.forms_prototype.elements.iter().copied().collect();
        assert!(matches!(picked.as_slice(), [Element::Face(_)]), "a click picks it too: {picked:?}");
        h.app.forms_prototype.pick = Pick::Vertex;
        settle(&mut h);
        let shown = &h.app.forms_prototype.projected;
        assert!(!shown.is_empty() && shown.iter().all(|(_, point, _)| point.x < 0.0), "no point of the cut-away half: {shown:?}");

        let id = h.app.session.section[0].id;
        h.app.run("inspect.section", json!({"hide":id})).unwrap();
        h.app.forms_prototype.pick = Pick::Face;
        settle(&mut h);
        assert_eq!(picked_face_x(&h.app, &proj, at), None);
    }

    /// A mesh body around an open Form is drawn hollow: its feature edges alone, or see-through
    /// when it has none (a smooth scan). It hides no part of the cage from a pick, and exact face
    /// picks, which need exact bodies, work with it shown. It is solid again without the Form.
    #[test]
    fn a_mesh_around_a_form_is_hollow_and_leaves_its_picks_alone() {
        for (command, params, edges) in [
            ("solid.box", json!({"corner":[-30,-30,-30],"length":60,"width":60,"height":60}), true),
            ("solid.sphere", json!({"center":[0,0,0],"radius":30}), false),
        ] {
            let mut h = crate::scenario::Harness::new();
            let path = h.dir.join("scan.stl");
            h.app.run(command, params).unwrap();
            h.app.run("file.save_mesh", json!({"path":path})).unwrap();
            h.app.run("file.new", json!({})).unwrap();
            h.app.run("file.insert_mesh", json!({"path":path})).unwrap();
            let scene = |app: &SolveApp| crate::viewport::build_scene(app).merged();
            let wire = |app: &SolveApp| {
                let world = crate::open_meshing::shown_world(app);
                let [body] = world.bodies.as_slice() else { panic!("one mesh body") };
                assert!(body.body.is_mesh());
                crate::viewport::wire_ghost(app, body)
            };
            assert!(!wire(&h.app) && !scene(&h.app).tris.is_empty(), "{command}: solid without a Form");

            box_form(&mut h);
            let hollow = scene(&h.app);
            assert_eq!(wire(&h.app), edges, "{command}");
            assert!(hollow.tris.is_empty(), "{command}: no opaque face");
            assert_eq!((hollow.lines.is_empty(), hollow.trans.is_empty()), (!edges, edges), "{command}");
            let proj = look(&mut h, -std::f64::consts::FRAC_PI_2, Vec3::ZERO);
            h.app.forms_prototype.pick = Pick::Face;
            let at = proj.to_screen(Vec3::ZERO).unwrap();
            assert_eq!(picked_face_x(&h.app, &proj, at), Some(10.0), "{command}: the cage is picked through the mesh");
            #[cfg(not(target_arch = "wasm32"))]
            assert!(face_press::query_for_test(&mut h.app).is_ok(), "{command}: exact picks work");

            h.app.run("form.prototype.close", json!({})).unwrap();
            h.frames(1);
            assert!(!wire(&h.app) && !scene(&h.app).tris.is_empty(), "{command}: solid again");
        }
    }

    #[test]
    fn a_batch_whose_save_fails_in_background_tab_clears_stale_form_state_when_restored() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.agent_off_thread = true;
        h.app.session.execute("form.prototype.create", &json!({"segments": [1, 1, 1], "size": 10})).unwrap();
        opened(&mut h.app);
        h.app.session.execute("form.prototype.finish_options", &json!({"operation": "new_component", "tolerance": "0.02 mm"})).unwrap();
        controls::load(&mut h.app);
        let orig_tab = h.app.docs.active_tab();
        crate::documents::open_tab_behind(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        let other_tab = h.app.docs.background_mut().next().expect("a tab behind").tab;

        let bad = h.dir.join("missing").join("Form.sc");
        let steps = json!([
            {"command": "form.prototype.close", "params": {}},
            {"command": "file.save", "params": {"path": bad}},
        ]);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let (req, reply) = crate::control::ControlRequest::new("engine.batch", json!({"commands": steps}));
        h.app.run_control(&h.ctx, req);
        assert!(h.app.saving.is_some());
        assert!(h.app.session.forms_prototype.is_none(), "form.prototype.close ran before worker save");

        // Another design is shown while the save runs, as a detached window does, so the closing
        // Form tab waits in background with its stale default `forms`.
        assert!(crate::documents::select_tab(&mut h.app, other_tab));
        assert_ne!(h.app.docs.current_tab(), orig_tab);

        crate::save_job::tick(&mut h.app, true);
        let got = reply.try_recv().expect("batch answers after save fails in background tab");
        assert_eq!(got["result"]["rolled_back"], json!(true), "{got}");

        assert!(crate::documents::select_tab(&mut h.app, orig_tab));
        let finish = &h.app.session.forms_prototype.as_ref().expect("form restored").finish_options;
        assert_eq!(finish.tolerance.as_deref(), Some("0.02 mm"));
        assert_eq!(finish.operation.as_deref(), Some("new_component"));
        assert_eq!(h.app.forms_prototype.controls.tolerance, "0.02 mm");
        assert_eq!(controls::finish_params(&mut h.app).unwrap()["operation"], "new_component");
    }

    /// Regression test for #35053: the Edit Form transform gizmo must paint above the form
    /// viewport, yet strictly below floating windows such as Settings/Preferences.
    #[test]
    fn forms_transform_gizmo_paints_below_preferences_window() {
        fn has_ball_circle(shape: &egui::Shape, center: Pos2) -> bool {
            match shape {
                egui::Shape::Circle(circle) => circle.center.distance(center) < 1.5 && (circle.radius - 6.0).abs() < 0.5,
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| has_ball_circle(s, center)),
                _ => false,
            }
        }
        fn has_rect_near(shape: &egui::Shape, target: Rect, tol: f32) -> bool {
            match shape {
                egui::Shape::Rect(rect) => {
                    let r = rect.rect;
                    r.is_finite()
                        && (r.left() - target.left()).abs() <= tol
                        && (r.top() - target.top()).abs() <= tol
                        && (r.right() - target.right()).abs() <= tol
                        && (r.bottom() - target.bottom()).abs() <= tol
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| has_rect_near(s, target, tol)),
                _ => false,
            }
        }

        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.forms_prototype.elements.insert(Element::Vertex(12));
        selection::sync(&mut h.app);
        h.app.forms_prototype.pick = Pick::Face;
        h.frames(3);

        let viewport_rect = h.app.viewport.rect.unwrap();
        let proj = crate::viewport::projection(&h.app, viewport_rect);
        let ball_world = crate::gizmo::handle_point("ball", Vec3::ZERO, 0.0).unwrap();
        let ball = proj.to_screen(ball_world).unwrap();

        // With no window open, the gizmo paints after the viewport background so it stays visible.
        let viewport_bg_idx =
            h.shapes.iter().position(|clipped| has_rect_near(&clipped.shape, viewport_rect, 4.0)).expect("forms viewport background must paint");
        let gizmo_idx_open =
            h.shapes.iter().rposition(|clipped| has_ball_circle(&clipped.shape, ball)).expect("forms transform gizmo ball must paint");
        assert!(gizmo_idx_open > viewport_bg_idx, "gizmo must paint after the viewport background (gizmo={gizmo_idx_open}, bg={viewport_bg_idx})");

        // Open Settings/Preferences over the viewport and verify it overlaps the gizmo handle.
        h.call("ui.prefs", json!({"open": "Interface"}));
        h.frames(3);
        let prefs_rect = crate::scenario::rect_of("prefs:window").expect("Preferences window rect");
        assert!(prefs_rect.contains(ball), "Preferences window {prefs_rect:?} must overlap gizmo ball {ball:?}");

        let gizmo_idx =
            h.shapes.iter().rposition(|clipped| has_ball_circle(&clipped.shape, ball)).expect("forms transform gizmo ball must still be emitted");
        let viewport_bg_idx_prefs = h
            .shapes
            .iter()
            .position(|clipped| has_rect_near(&clipped.shape, viewport_rect, 4.0))
            .expect("forms viewport background must paint behind Preferences");
        let prefs_bg_idx =
            h.shapes.iter().position(|clipped| has_rect_near(&clipped.shape, prefs_rect, 8.0)).expect("Preferences window background must paint");
        assert!(
            gizmo_idx > viewport_bg_idx_prefs,
            "gizmo (shape {gizmo_idx}) must still paint above viewport background (shape {viewport_bg_idx_prefs})"
        );
        assert!(
            gizmo_idx < prefs_bg_idx,
            "forms transform gizmo (shape {gizmo_idx}) must paint before Settings/Preferences window (shape {prefs_bg_idx})"
        );
        let top_layer = h.ctx.layer_id_at(ball).expect("layer at gizmo ball");
        assert_eq!(top_layer.order, egui::Order::Middle, "Preferences window must own pointer events over the gizmo");

        // Dragging on the occluded gizmo handle while Settings is over it must not move the form.
        let original = h.app.session.forms_prototype.as_ref().unwrap().surface.vertices[12];
        let z_from = crate::gizmo::handle_point("z", Vec3::ZERO, 0.0).unwrap();
        let z_start = proj.to_screen(z_from).unwrap();
        let z_end = proj.to_screen(z_from + Vec3::Z * (z_from.dist(original) * 0.5)).unwrap();
        assert!(prefs_rect.contains(z_start), "Preferences window must also cover the z handle");
        h.frame_with(vec![egui::Event::PointerMoved(z_start)]);
        h.frame_with(crate::test_support::pointer(z_start, true));
        h.frame_with(vec![egui::Event::PointerMoved(z_end)]);
        h.frame_with(crate::test_support::pointer(z_end, false));
        assert_eq!(
            h.app.session.forms_prototype.as_ref().unwrap().surface.vertices[12],
            original,
            "occluded gizmo handle must not move vertex while Preferences covers it"
        );
    }
}
