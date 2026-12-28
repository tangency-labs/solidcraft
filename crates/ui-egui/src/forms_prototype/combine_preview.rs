//! Preview the same CAD operation that Finish will evaluate, on an isolated session.
use super::*;
use solidcraft_engine::{Session, doc};

#[cfg(any(test, not(target_arch = "wasm32")))]
const NATIVE_DISPLAY_BUDGET: (usize, usize) = (2_000_000, 8_000_000);

#[cfg(any(target_arch = "wasm32", test))]
mod browser {
    use super::*;
    use serde::Deserialize;
    use solidcraft_engine::{forms_prototype::validation::BrowserCheck, recovery};

    #[cfg(target_arch = "wasm32")]
    pub(super) const UNAVAILABLE: &str = "forms.prototype.browser_combination_unavailable";
    pub(super) const SOURCE_LIMIT: &str = "forms.prototype.browser_combination_source_limit";
    pub(super) const DISPLAY_LIMIT: &str = "forms.prototype.browser_combination_display_limit";

    /// The browser shell runs the CAD computation in its dedicated Form worker.
    #[cfg(target_arch = "wasm32")]
    pub trait BrowserPreviewHost: super::super::browser_transform::BrowserTransformHost {
        fn preview_busy(&self) -> bool;
        fn submit_preview(
            &self,
            request: Vec<u8>,
            cancelled: std::rc::Rc<std::cell::Cell<bool>>,
            finished: std::sync::mpsc::Sender<BrowserPreviewOutcome>,
            ctx: &egui::Context,
        ) -> Result<(), String>;
        fn submit_gear_preview(
            &self,
            request: Vec<u8>,
            cancelled: std::rc::Rc<std::cell::Cell<bool>>,
            finished: std::sync::mpsc::Sender<crate::preview::BrowserGearOutcome>,
            ctx: &egui::Context,
        ) -> Result<(), String>;
    }

    pub type BrowserPreviewOutcome = Result<BrowserPreview, String>;

    /// Display-only result. The host never adopts the worker's scratch design or CAD state.
    #[derive(solidcraft_derive::SerializeJson, Deserialize)]
    pub struct BrowserPreview {
        replaced: BTreeSet<String>,
        entries: Vec<DisplayEntry>,
    }

    #[derive(solidcraft_derive::SerializeJson, Deserialize)]
    struct DisplayEntry {
        name: Option<String>,
        mesh: Arc<Mesh>,
        color: Option<[f32; 3]>,
        display_only_edges: bool,
        smooth_edges: Vec<bool>,
        sharp_edges: Vec<bool>,
    }

    #[derive(solidcraft_derive::SerializeJson, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        document: String,
        params: serde_json::Value,
        validation: doc::kernel::Validation,
        param_check: String,
    }

    struct BoundedBytes {
        bytes: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
        limit: usize,
    }

    impl BoundedBytes {
        fn new(bytes: Vec<u8>, limit: usize) -> Self {
            Self { bytes: std::rc::Rc::new(std::cell::RefCell::new(bytes)), limit }
        }

        fn shared(&self) -> Self {
            Self { bytes: std::rc::Rc::clone(&self.bytes), limit: self.limit }
        }

        fn into_bytes(self) -> Vec<u8> {
            std::rc::Rc::into_inner(self.bytes).map(std::cell::RefCell::into_inner).unwrap_or_default()
        }
    }

    impl std::io::Write for BoundedBytes {
        fn write(&mut self, source: &[u8]) -> std::io::Result<usize> {
            let mut bytes = self.bytes.try_borrow_mut().map_err(|_| std::io::Error::other(SOURCE_LIMIT))?;
            if source.len() > self.limit.saturating_sub(bytes.len()) {
                return Err(std::io::Error::other(SOURCE_LIMIT));
            }
            bytes.extend_from_slice(source);
            Ok(source.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn independent_design(document: &doc::Document) -> bool {
        document.features.len() <= 64
            && document.links.is_empty()
            && document.parts.is_empty()
            && document.point_clouds.is_empty()
            && document.canvases.is_empty()
            && document.render.is_empty()
            && document.newer_file.is_none()
            && document.features.iter().all(|feature| !matches!(&feature.kind, doc::FeatureKind::Import { .. } | doc::FeatureKind::MeshImport { .. }))
    }

    fn independent_form(session: &Session) -> bool {
        BrowserCheck::available(session)
            && session.forms_prototype.as_ref().is_some_and(|form| form.parts.is_empty() && form.consumed_features().next().is_none())
    }

    impl BrowserPreview {
        pub const MAX_REQUEST: usize = 512 * 1024;
        pub const MAX_REPLY: usize = 8 * 1024 * 1024;

        pub(super) fn capture(session: &Session, params: serde_json::Value) -> Result<Vec<u8>, String> {
            let spec = solidcraft_engine_app::find_command("form.prototype.commit").ok_or("Form commit is not registered")?;
            session.check_command(spec, &params).map_err(|error| error.to_string())?;
            if !independent_form(session) || !independent_design(&session.doc) || !session.pending_moves.is_empty() || !session.exploded.is_empty() {
                return Err(SOURCE_LIMIT.into());
            }
            // Bounded streaming on the page. All feature evaluation and meshing happen in the worker.
            let document = doc::json_layout::to_compact_json(session.doc.as_ref()).map_err(|_| SOURCE_LIMIT.to_owned())?;
            if document.len() > Self::MAX_REQUEST {
                return Err(SOURCE_LIMIT.into());
            }
            let mut wire = BoundedBytes::new(vec![0; 4], Self::MAX_REQUEST);
            let input = Input { document, params, validation: session.validation(), param_check: session.param_check.name().to_owned() };
            doc::json_layout::stream_compact(Box::new(wire.shared()), &input).map_err(|_| SOURCE_LIMIT.to_owned())?;
            {
                let mut bytes = wire.bytes.try_borrow_mut().map_err(|_| SOURCE_LIMIT.to_owned())?;
                let size = u32::try_from(bytes.len() - 4).map_err(|error| error.to_string())?;
                bytes.get_mut(..4).ok_or("missing Form preview header")?.copy_from_slice(&size.to_le_bytes());
            }
            recovery::write_form_preview_source(session, &mut wire).map_err(|_| SOURCE_LIMIT.to_owned())?;
            Ok(wire.into_bytes())
        }

        pub fn run(bytes: &[u8]) -> Result<Vec<u8>, String> {
            let outcome = Self::compute(bytes);
            let wire = BoundedBytes::new(Vec::new(), Self::MAX_REPLY);
            if doc::json_layout::stream_compact(Box::new(wire.shared()), &outcome).is_err() {
                return doc::json_layout::to_compact_bytes(&Err::<Self, _>(DISPLAY_LIMIT)).map_err(|error| error.to_string());
            }
            Ok(wire.into_bytes())
        }

        fn compute(bytes: &[u8]) -> BrowserPreviewOutcome {
            if bytes.len() > Self::MAX_REQUEST {
                return Err(SOURCE_LIMIT.into());
            }
            let (header, bytes) = bytes.split_at_checked(4).ok_or("incomplete Form preview header")?;
            let size = u32::from_le_bytes(header.try_into().map_err(|_| "invalid Form preview header")?) as usize;
            let (input, draft) = bytes.split_at_checked(size).ok_or("incomplete Form preview document")?;
            let Input { document, params, validation, param_check } =
                serde_json::from_slice(input).map_err(|error| format!("invalid Form preview document: {error}"))?;
            let document: doc::Document = doc::json_budget::from_str_bounded_typed(&document, doc::json_budget::MAX_VALUE_MEMORY_BYTES)
                .map_err(|error| format!("invalid Form preview document: {error}"))?;
            if !independent_design(&document) {
                return Err(SOURCE_LIMIT.into());
            }
            let mut session = recovery::restore_form_preview(document, draft, validation).map_err(|error| error.to_string())?;
            if !independent_form(&session) {
                return Err(SOURCE_LIMIT.into());
            }
            session.param_check = solidcraft_engine::schema::ParamCheck::parse(&param_check).ok_or("invalid Form preview parameter mode")?;
            let Preview { replaced, entries } = super::compute(session, &params, (50_000, 150_000))
                .map_err(|error| if error == super::DISPLAY_BUDGET { DISPLAY_LIMIT.to_owned() } else { error })?;
            let entries = entries
                .into_iter()
                .map(|entry| DisplayEntry {
                    name: entry.name,
                    color: entry.color,
                    display_only_edges: entry.mesh.display_only_edges,
                    smooth_edges: entry.mesh.smooth_edges.clone(),
                    sharp_edges: entry.mesh.sharp_edges.clone(),
                    mesh: entry.mesh,
                })
                .collect();
            Ok(Self { replaced, entries })
        }

        pub fn decode_reply(bytes: &[u8]) -> BrowserPreviewOutcome {
            if bytes.len() > Self::MAX_REPLY {
                return Err(DISPLAY_LIMIT.into());
            }
            serde_json::from_slice(bytes).map_err(|error| format!("invalid Form preview result: {error}"))?
        }

        pub(super) fn into_preview(self) -> Preview {
            let entries = self
                .entries
                .into_iter()
                .map(|DisplayEntry { name, mut mesh, color, display_only_edges, smooth_edges, sharp_edges }| {
                    let m = Arc::make_mut(&mut mesh);
                    m.display_only_edges = display_only_edges;
                    m.smooth_edges = smooth_edges;
                    m.sharp_edges = sharp_edges;
                    context::Entry { name, index: None, mesh, color, exact: None, detached_companion: false }
                })
                .collect();
            Preview { replaced: self.replaced, entries }
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::{BrowserPreview, BrowserPreviewHost, BrowserPreviewOutcome};

#[derive(Default)]
pub(super) struct State {
    requested: Option<u64>,
    pending: Option<Pending>,
    ready: Option<(u64, Result<Preview, String>)>,
}

struct Pending {
    key: u64,
    done: std::sync::mpsc::Receiver<PreviewOutcome>,
    #[cfg(target_arch = "wasm32")]
    cancelled: std::rc::Rc<std::cell::Cell<bool>>,
}

#[cfg(not(target_arch = "wasm32"))]
type PreviewOutcome = Result<Preview, String>;
#[cfg(target_arch = "wasm32")]
type PreviewOutcome = BrowserPreviewOutcome;

#[cfg(target_arch = "wasm32")]
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.set(true);
    }
}

pub(super) struct Preview {
    pub replaced: BTreeSet<String>,
    pub entries: Vec<context::Entry>,
}

/// Edit Face in Form mode: the preview is the Edit Face Finish adds, the face on its exact NURBS
/// form with its neighbours following, shown in place of the body (never the cage's subdivision
/// surface, which only approximates it). Nothing is previewed before a point has moved.
pub(super) fn edit_face(app: &SolveApp) -> bool {
    app.session.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some())
}

fn edit_face_moved(form: &solidcraft_engine::forms_prototype::Form) -> bool {
    let Some(source) = &form.edit_face else { return false };
    // The cage's points read back in the body's frame, as Finish reads them (round-off aside).
    form.control_positions().into_iter().map(|p| source.frame.local_point(p)).zip(&source.start).any(|(now, then)| {
        let by = now - *then;
        by.x.abs().max(by.y.abs()).max(by.z.abs()) > 1e-9
    })
}

fn key(app: &SolveApp) -> Option<u64> {
    let form = app.session.forms_prototype.as_ref()?;
    if form.edit_face.is_some() {
        // The browser's preview worker restores only independent Forms; there Finish shows the result.
        if cfg!(target_arch = "wasm32") || !edit_face_moved(form) {
            return None;
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        context::key(app).hash(&mut hash);
        form.source_revision().hash(&mut hash);
        for p in form.control_positions() {
            [p.x, p.y, p.z].map(f64::to_bits).hash(&mut hash);
        }
        app.session.validation().hash(&mut hash);
        return Some(hash.finish());
    }
    if !app.forms_prototype.show_combination
        || controls::operation(app) == 0
        || form.profile.is_some()
        || form.has_tool_preview()
        || context::isolated(app)
    {
        return None;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    context::key(app).hash(&mut hash);
    form.source_revision().hash(&mut hash);
    app.session.validation().hash(&mut hash);
    app.session.param_check.name().hash(&mut hash);
    controls::operation(app).hash(&mut hash);
    controls::tolerance(app)?.to_bits().hash(&mut hash);
    Some(hash.finish())
}

const DISPLAY_BUDGET: &str = "combined preview exceeds its display geometry budget";

fn compute(mut scratch: Session, params: &serde_json::Value, (max_triangles, max_edges): (usize, usize)) -> Result<Preview, String> {
    let reply = scratch.execute("form.prototype.commit", params).map_err(|e| e.to_string())?;
    let id = reply["feature"].as_u64().ok_or("Form evaluation did not return a feature identity")?;
    let result = scratch.model.result(id).ok_or("Form evaluation did not produce a model state")?;
    if let Some(error) = result.error.as_ref().or(result.warning.as_ref()) {
        return Err(error.clone());
    }
    let before = scratch.model.state_before(id);
    let mut previous = before.as_ref().clone();
    let mut changed = result.state.as_ref().clone();
    // Use local body identity before placing occurrences. Comparing re-placed
    // copies would incorrectly mark unchanged parts as Boolean results.
    previous.bodies.retain(|b| changed.body(&b.name).is_none_or(|next| !next.body.same_shape(&b.body)));
    changed.bodies.retain(|b| before.body(&b.name).is_none_or(|old| !old.body.same_shape(&b.body)));

    let mut document = std::borrow::Cow::Borrowed(scratch.doc.as_ref());
    if !scratch.pending_moves.is_empty() {
        for occurrence in &mut document.to_mut().occurrences {
            if let Some(matrix) = scratch.pending_moves.get(&occurrence.id) {
                occurrence.transform = *matrix;
            }
        }
    }
    let replaced = doc::world_state(&document, &previous).map_err(|e| e.to_string())?.bodies.into_iter().map(|body| body.name).collect();
    let mut triangles = 0usize;
    let mut edges = 0usize;
    let mut entries = Vec::new();
    for body in doc::world_state(&document, &changed).map_err(|e| e.to_string())?.bodies {
        if !scratch.body_visible(&body.name) {
            continue;
        }
        let mesh = body.mesh();
        triangles = triangles.saturating_add(mesh.triangle_count());
        edges = edges.saturating_add(mesh.edges.iter().map(Vec::len).sum::<usize>());
        if triangles > max_triangles || edges > max_edges {
            return Err(DISPLAY_BUDGET.into());
        }
        entries.push(context::Entry { name: Some(body.name), index: None, mesh, color: body.body.color(), exact: None, detached_companion: false });
    }
    Ok(Preview { replaced, entries })
}

pub(super) fn result(app: &SolveApp) -> Option<&Result<Preview, String>> {
    let key = key(app)?;
    app.forms_prototype.combination.ready.as_ref().filter(|(given, _)| *given == key).map(|(_, result)| result)
}

pub(super) fn ready(app: &SolveApp) -> Option<&Preview> {
    if extrusion::preview(app).is_some() || cage::draws_cage(app) {
        return None;
    }
    if edit_face(app) && key(app).is_some() {
        // While a drag's next preview computes, the last one stays up (the cage shows the drag),
        // so the view never falls back to the subdivision surface between answers.
        return app.forms_prototype.combination.ready.as_ref().and_then(|(_, result)| result.as_ref().ok());
    }
    result(app)?.as_ref().ok()
}

pub(super) fn busy(app: &SolveApp) -> bool {
    key(app).is_some() && app.forms_prototype.combination.pending.is_some()
}

#[cfg(target_arch = "wasm32")]
fn localized_error(error: String) -> String {
    match error.as_str() {
        browser::UNAVAILABLE | browser::SOURCE_LIMIT | browser::DISPLAY_LIMIT => solidcraft_ui_text::tr_by_id(&error).to_owned(),
        _ => error,
    }
}

pub(super) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let transforming = transform_job::active(app);
    let desired = key(app);
    // An Edit Face preview is one face's field and tessellation: it follows the drag, one job at a
    // time, and a drag's earlier answer is still shown until the latest one arrives.
    let follows_drag = edit_face(app);
    let state = &mut app.forms_prototype.combination;
    #[cfg(target_arch = "wasm32")]
    if state.pending.as_ref().is_some_and(|pending| desired != Some(pending.key)) {
        state.pending = None;
        state.requested = None;
    }
    if let Some(pending) = &state.pending {
        let received = match pending.done.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("combined preview computation stopped".into()),
        };
        if desired == Some(pending.key) || (follows_drag && desired.is_some() && received.is_ok()) {
            #[cfg(target_arch = "wasm32")]
            let received = received.map(BrowserPreview::into_preview).map_err(localized_error);
            state.ready = Some((pending.key, received));
            app.forms_prototype.scene_serial = app.forms_prototype.scene_serial.wrapping_add(1);
            if desired != Some(pending.key) {
                state.requested = None;
            }
        } else {
            // The same inputs can be selected again after a stale job finishes.
            state.requested = None;
        }
        state.pending = None;
    }
    let Some(key) = desired else { return };
    if state.requested == Some(key)
        || (!follows_drag
            && (transforming
                || app.forms_prototype.pending.is_some()
                || app.forms_prototype.drag.is_some()
                || app.forms_prototype.gizmo_drag.is_some()
                || ctx.input(|i| i.pointer.primary_down())))
    {
        return;
    }
    let Ok(params) = controls::commit_params(app) else { return };
    #[cfg(target_arch = "wasm32")]
    if app.browser_form_check.as_ref().is_some_and(|host| host.preview_busy()) {
        // The existing job will wake this page when it replies.
        return;
    }
    let state = &mut app.forms_prototype.combination;
    state.requested = Some(key);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let scratch = app.session.scratch();
        let (tx, done) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        match std::thread::Builder::new().name("form-combined-preview".into()).spawn(move || {
            let _ = tx.send(compute(scratch, &params, NATIVE_DISPLAY_BUDGET));
            wake.request_repaint();
        }) {
            Ok(_) => state.pending = Some(Pending { key, done }),
            Err(e) => state.ready = Some((key, Err(e.to_string()))),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let (finished, done) = std::sync::mpsc::channel();
        let cancelled = std::rc::Rc::new(std::cell::Cell::new(false));
        let queued = app
            .browser_form_check
            .as_ref()
            .ok_or_else(|| browser::UNAVAILABLE.to_owned())
            .and_then(|host| host.submit_preview(BrowserPreview::capture(&app.session, params)?, cancelled.clone(), finished, ctx));
        match queued {
            Ok(()) => state.pending = Some(Pending { key, done, cancelled }),
            Err(error) => state.ready = Some((key, Err(localized_error(error)))),
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
/// Tests: wait for the combined preview (see [`super::wait_for_workers`]).
pub(super) fn wait_for_worker(app: &mut SolveApp) {
    if let Some(pending) = app.forms_prototype.combination.pending.as_mut() {
        super::wait_for_answer(&mut pending.done);
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn in_flight(app: &SolveApp) -> bool {
    app.forms_prototype.combination.pending.is_some()
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Edit Face in Form mode, a cylinder's side (radius 10, height 20) with its top row dragged
    /// out to radius 15: the view shows, before Finish, exactly the body Finish then makes (the
    /// same mesh, point for point), never the cage's subdivision surface. Its top is at radius 15,
    /// its base still at 10, and the design is the cylinder until Finish, which makes the
    /// frustum, pi 20 (10^2 + 10 15 + 15^2) / 3.
    #[test]
    fn the_edit_face_preview_is_the_body_finish_makes() {
        use std::f64::consts::PI;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.step(&json!({"call":"ui.resize","params":{"width":1280,"height":720}})).unwrap();
        h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"})).unwrap();
        let opened = h.app.run("form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true})).unwrap();
        crate::forms_prototype::opened(&mut h.app);
        h.frames(3);
        assert!(edit_face(&h.app) && ready(&h.app).is_none(), "nothing moved: nothing to preview");
        let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
        let (ids, out): (Vec<usize>, Vec<[f64; 3]>) =
            points.iter().enumerate().filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9).map(|(i, p)| (i, [1.5 * p[0], 1.5 * p[1], p[2]])).unzip();
        assert!(!ids.is_empty());
        h.app.run("form.prototype.set_vertices", json!({"vertices": ids, "positions": out})).unwrap();
        for _ in 0..600 {
            if result(&h.app).is_some() {
                break;
            }
            wait_for_worker(&mut h.app);
            h.frames(1);
        }
        let preview = match result(&h.app) {
            Some(Ok(preview)) => preview,
            other => panic!("no preview of the edit: {:?}", other.map(|r| r.as_ref().err())),
        };
        assert!(ready(&h.app).is_some(), "the view draws the preview in place of the subdivision surface");
        let shown = preview.entries.iter().find(|e| e.name.as_deref() == Some("Can")).expect("the preview shows Can");
        let shown = shown.mesh.clone();
        assert_eq!(preview.replaced, BTreeSet::from(["Can".to_owned()]));
        let widest = |z: f64| shown.positions.iter().filter(|p| (p.z - z).abs() < 1e-6).map(|p| (p.x * p.x + p.y * p.y).sqrt()).fold(0.0, f64::max);
        assert!((widest(20.0) - 15.0).abs() < 1e-6 && (widest(0.0) - 10.0).abs() < 1e-6, "{} {}", widest(20.0), widest(0.0));
        let volume = |name: &str, app: &SolveApp| solidcraft_kernel::measure(&app.session.model.state().body(name).unwrap().body).unwrap().volume;
        let cylinder = PI * 100.0 * 20.0;
        assert!((volume("Can", &h.app) - cylinder).abs() <= 1e-6 * cylinder, "the preview changes nothing");
        // Finish as the card runs it (its parameters, form.prototype.commit), on the window thread.
        // The card's button hands it to a worker, and a click that lands while other Form work is
        // in flight can be passed over; this test is about the preview, not that button.
        let params = controls::finish_params(&mut h.app).unwrap();
        h.app.run("form.prototype.commit", params).unwrap();
        h.frames(2);
        assert!(h.app.session.forms_prototype.is_none(), "Finish closes Form mode");
        let frustum = PI * 20.0 * (100.0 + 150.0 + 225.0) / 3.0;
        assert!((volume("Can", &h.app) - frustum).abs() <= 1e-6 * frustum, "{}", volume("Can", &h.app));
        let world = doc::world_state(&h.app.session.doc, &h.app.session.model.state()).unwrap();
        let finished = world.body("Can").unwrap().mesh();
        assert_eq!(finished.triangles, shown.triangles, "the preview's triangles are Finish's");
        assert_eq!(finished.positions.len(), shown.positions.len());
        let apart = finished.positions.iter().zip(&shown.positions).map(|(a, b)| (*a - *b).len()).fold(0.0, f64::max);
        assert!(apart < 1e-9, "the preview's points are Finish's, {apart} apart");
    }

    #[test]
    fn combined_preview_keeps_hidden_component_occurrences_hidden() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let created = app.session.execute("component.create", &json!({"name":"Repeated body"})).unwrap();
        let component = created["component"].as_u64().unwrap();
        let occurrence = created["occurrence"].as_u64().unwrap();
        app.session.execute("solid.box", &json!({"corner":[-0.5,-0.5,-0.5],"length":1,"width":1,"height":1,"body_name":"Base"})).unwrap();
        app.session.execute("component.activate", &json!({"component":0})).unwrap();
        let copy =
            app.session.execute("occurrence.copy", &json!({"occurrence":occurrence,"translate":[20,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
        app.session.execute("component.activate", &json!({"component":component})).unwrap();
        app.session.execute("form.prototype.create", &json!({"size":8,"segments":[1,1,1],"levels":2})).unwrap();
        app.session.execute("form.prototype.finish_options", &json!({"operation":"join","tolerance":"0.05 mm"})).unwrap();
        controls::load(&mut app);
        let params = json!({"operation":"join","tolerance":0.05,"targets":["Base"]});
        let full = compute(app.session.scratch(), &params, NATIVE_DISPLAY_BUDGET).unwrap();
        assert_eq!(full.entries.len(), 2);
        app.session.execute("browser.visibility", &json!({"paths":[[copy]],"visible":false})).unwrap();
        let hidden = compute(app.session.scratch(), &params, NATIVE_DISPLAY_BUDGET).unwrap();
        assert_eq!(hidden.entries.len(), 1);
        assert!(hidden.entries.iter().all(|entry| app.session.body_visible(entry.name.as_ref().unwrap())));
        // A browser reply may contain all placements. Render using the live
        // visibility, even when the source worker did not receive that state.
        app.forms_prototype.combination.ready = Some((key(&app).unwrap(), Ok(full)));
        assert_eq!(context::render_entries(&app).count(), 1);
    }

    #[test]
    fn browser_worker_combined_preview_matches_exact_native_result() {
        let mut session = solidcraft_engine_app::session();
        session.execute("solid.box", &json!({"corner":[-0.5,-0.5,-0.5],"length":1,"width":1,"height":1,"body_name":"Base"})).unwrap();
        session.execute("form.prototype.create", &json!({"size":8,"segments":[1,1,1],"levels":2})).unwrap();
        let params = json!({"operation":"join","tolerance":0.05,"targets":["Base"]});
        let expected = compute(session.scratch(), &params, NATIVE_DISPLAY_BUDGET).unwrap();
        let request = browser::BrowserPreview::capture(&session, params).unwrap();
        let reply = browser::BrowserPreview::run(&request).unwrap();
        let preview = browser::BrowserPreview::decode_reply(&reply).unwrap().into_preview();
        assert_eq!(preview.replaced, expected.replaced);
        assert_eq!(preview.entries.len(), expected.entries.len());
        for (actual, expected) in preview.entries.iter().zip(expected.entries) {
            assert_eq!(actual.name, expected.name);
            assert_eq!(actual.mesh.positions.len(), expected.mesh.positions.len());
            assert_eq!(actual.mesh.triangles.len(), expected.mesh.triangles.len());
            let actual_bounds = actual.mesh.positions.iter().copied().collect::<solidcraft_engine::geom::Aabb3>();
            let expected_bounds = expected.mesh.positions.iter().copied().collect::<solidcraft_engine::geom::Aabb3>();
            assert!((actual_bounds.min - expected_bounds.min).len() < 1e-10);
            assert!((actual_bounds.max - expected_bounds.max).len() < 1e-10);
            assert_eq!(
                actual.mesh.smooth_edges.iter().filter(|&&smooth| smooth).count(),
                expected.mesh.smooth_edges.iter().filter(|&&smooth| smooth).count()
            );
            assert_eq!(
                actual.mesh.sharp_edges.iter().filter(|&&sharp| sharp).count(),
                expected.mesh.sharp_edges.iter().filter(|&&sharp| sharp).count()
            );
        }
        assert!(session.forms_prototype.is_some());
        let reply = browser::BrowserPreview::run(&[0, 0]).unwrap();
        assert!(browser::BrowserPreview::decode_reply(&reply).is_err());
    }

    #[test]
    fn an_enclosed_cutting_forms_handles_remain_editable_behind_its_combined_preview() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"corner":[-10,-10,-10],"length":20,"width":20,"height":20,"body_name":"Base"})).unwrap();
        app.session.execute("form.prototype.create", &json!({"size":8,"segments":[1,1,1],"levels":2})).unwrap();
        app.session.execute("form.prototype.finish_options", &json!({"operation":"cut","tolerance":"0.05 mm"})).unwrap();
        controls::load(&mut app);
        app.cam.target = Vec3::ZERO;
        app.cam.distance = 60.0;
        app.cam.fov = 0.0;
        let projection = crate::viewport::projection(&app, egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let (id, point) = app
            .session
            .forms_prototype
            .as_ref()
            .unwrap()
            .surface
            .vertices
            .iter()
            .copied()
            .enumerate()
            .find(|&(_, point)| surface::visible(&app, &projection, point))
            .unwrap();
        let definition = app.session.forms_prototype.as_ref().unwrap().definition();
        let document = app.session.doc.clone();
        let params = json!({"operation":"cut","tolerance":0.05,"targets":["Base"]});
        let preview = compute(app.session.scratch(), &params, NATIVE_DISPLAY_BUDGET).unwrap();
        assert_eq!(preview.replaced, BTreeSet::from(["Base".into()]));
        assert_eq!(preview.entries.len(), 1);
        let screen = projection.to_screen(point).unwrap();
        let (origin, direction) = projection.ray(screen);
        let depth = (point - origin).dot(direction);
        let replacement_hit = preview.entries[0].mesh.raycast(origin, direction).unwrap().0;
        let scale = origin.x.abs().max(origin.y.abs()).max(origin.z.abs()).max(depth.abs()).max(replacement_hit.abs()).max(1.0);
        let roundoff = 64.0 * f64::EPSILON * scale;
        assert!(
            depth - replacement_hit > 2.0 && depth - replacement_hit > 1_000_000.0 * roundoff,
            "the actual opaque Boolean result is genuinely ahead of this authored cutter handle, not a coincident own-skin hit"
        );
        let base = app.session.world_state().unwrap().body("Base").unwrap().mesh();
        app.forms_prototype.context.entries = vec![context::Entry {
            name: Some("Base".into()),
            index: Some(Arc::new(solidcraft_engine::geom::MeshIndex::new(&base))),
            mesh: base,
            color: None,
            exact: None,
            detached_companion: false,
        }];
        assert!(
            context::occludes(&app, origin, direction, depth),
            "the ordinary opaque Base would block this handle without the Boolean editing exception"
        );
        app.forms_prototype.combination.ready = Some((key(&app).unwrap(), Ok(preview)));
        assert!(ready(&app).is_some());
        assert_eq!(context::render_entries(&app).count(), 1, "render only the replacement Base, not the old source body");
        assert!(!context::occludes(&app, origin, direction, depth), "the combined result includes the authored cutter and is not unrelated context");
        assert!(surface::visible(&app, &projection, point));
        assert_eq!(surface::nearest_with(&app, &projection, screen, Pick::Vertex), Some(Element::Vertex(id)));
        let ctx = egui::Context::default();
        let _ = crate::test_support::frame(&ctx, egui::RawInput { screen_rect: Some(projection.rect), ..Default::default() }, |ui| {
            surface::overlay(&mut app, ui, &projection)
        });
        assert!(app.forms_prototype.projected.iter().any(|&(vertex, _, _)| vertex == id));
        assert!(Arc::ptr_eq(&document, &app.session.doc));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), definition);
    }
    #[test]
    fn combined_preview_matches_finish_and_preserves_the_editing_session() {
        let mut session = solidcraft_engine_app::session();
        session.execute("solid.box", &json!({"corner":[-0.5,-0.5,-0.5],"length":1,"width":1,"height":1,"body_name":"Base"})).unwrap();
        session.execute("form.prototype.create", &json!({"size":8,"segments":[1,1,1],"levels":2})).unwrap();
        let snapshot = session.doc.clone();
        let cage = session.forms_prototype.as_ref().unwrap().cage.clone();
        let params = json!({"operation":"join","tolerance":0.05,"targets":["Base"]});
        let preview = compute(session.scratch(), &params, NATIVE_DISPLAY_BUDGET).unwrap();
        assert_eq!(preview.replaced, BTreeSet::from(["Base".into()]));
        assert_eq!(preview.entries.len(), 1);
        assert!(Arc::ptr_eq(&snapshot, &session.doc));
        assert_eq!(session.forms_prototype.as_ref().unwrap().cage, cage);
        let mut app = SolveApp::new(session.scratch(), Default::default());
        session.execute("form.prototype.commit", &params).unwrap();
        assert_eq!(preview.entries[0].mesh.positions, session.world_state().unwrap().body("Base").unwrap().mesh().positions);
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        app.forms_prototype.elements.insert(Element::Face(0));
        app.forms_prototype.hover = Some(Element::Face(1));
        let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let draw = |app: &mut SolveApp| {
            super::super::view_scene(app, &proj);
            (app.preview.slot.lock().unwrap().clone().unwrap().tris, app.preview.replaced.clone())
        };
        let (before, _) = draw(&mut app);
        assert!(!before.is_empty());
        app.session.execute("form.prototype.finish_options", &json!({"operation":"join","tolerance":"0.05 mm"})).unwrap();
        controls::load(&mut app);
        app.forms_prototype.combination.ready = Some((key(&app).unwrap(), Ok(preview)));
        assert!(ready(&app).is_some());
        let (combined, replaced) = draw(&mut app);
        assert!(!combined.is_empty(), "the actual combined CAD result still renders");
        assert_ne!(combined, before, "the combined result, not the tinted source surface, is drawn");
        assert!(replaced.iter().any(|name| name == "Base"), "the main view hides the body the result replaces: {replaced:?}");
        let lit = |app: &SolveApp| crate::viewport::build_highlight(app).merged().tris;
        let plain = lit(&app);
        app.session.execute("inspect.zebra", &json!({})).unwrap();
        assert_eq!(lit(&app), plain, "Zebra does not light the source surface's faces over the result");
        app.session.execute("inspect.zebra", &json!({"clear":true})).unwrap();
        assert!(app.session.analysis.is_none());
        app.forms_prototype.show_combination = false;
        let (restored, _) = draw(&mut app);
        assert_eq!(restored, before, "the source surface and its tints return when the combined preview is hidden");
        // Cage only draws the cage, the box's six faces of four triangles, not the result, and
        // Base comes back beside it. What Finish makes and its report stay.
        app.forms_prototype.show_combination = true;
        (app.ui.forms_cage, app.ui.forms_cage_only) = (true, true);
        assert!(ready(&app).is_none() && matches!(result(&app), Some(Ok(_))));
        assert_eq!(controls::commit_params(&app).unwrap()["operation"], "join");
        let (caged, replaced) = draw(&mut app);
        assert_eq!(caged.len(), 6 * 4 * 3 * crate::gpu::TRI_SIZE);
        assert!(!replaced.iter().any(|name| name == "Base"), "{replaced:?}");
    }

    /// Edit Face in Form mode previews the Edit Face Finish adds, not the cage's subdivision
    /// surface: a cylinder's top row of points pulled out to 1.5 times the radius shows the
    /// frustum's exact top circle (radius 15 at z = 20, the bottom still 10), drawn in place of
    /// the cylinder. Nothing is previewed before a point moves.
    #[test]
    fn edit_face_in_form_mode_previews_the_exact_edited_face() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"})).unwrap();
        let opened = h.app.run("form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true})).unwrap();
        super::settle(&mut h);
        assert!(key(&h.app).is_none() && ready(&h.app).is_none(), "an unmoved net previews nothing");
        let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
        let (ids, out): (Vec<usize>, Vec<[f64; 3]>) =
            points.iter().enumerate().filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9).map(|(i, p)| (i, [1.5 * p[0], 1.5 * p[1], p[2]])).unzip();
        h.app.run("form.prototype.set_vertices", json!({"vertices": ids, "positions": out})).unwrap();
        super::settle(&mut h);
        assert!(matches!(result(&h.app), Some(Ok(_))), "{:?}", result(&h.app).and_then(|r| r.as_ref().err()));
        let preview = ready(&h.app).expect("the moved net is previewed");
        assert!(preview.replaced.contains("Can"), "{:?}", preview.replaced);
        let cans: Vec<_> = context::render_entries(&h.app).filter(|e| e.name.as_deref() == Some("Can")).collect();
        assert_eq!(cans.len(), 1, "the preview is drawn in place of the cylinder");
        let radius_at =
            |z: f64| cans[0].mesh.positions.iter().filter(|p| (p.z - z).abs() < 1e-6).map(|p| (p.x * p.x + p.y * p.y).sqrt()).fold(0.0, f64::max);
        assert!((radius_at(20.0) - 15.0).abs() < 1e-6, "top radius {}", radius_at(20.0));
        assert!((radius_at(0.0) - 10.0).abs() < 1e-6, "bottom radius {}", radius_at(0.0));
        // The card shows no preview refusal, and Finish adds the same frustum.
        h.app.run("form.prototype.commit", json!({})).unwrap();
        assert!(h.app.session.forms_prototype.is_none());
    }
}
