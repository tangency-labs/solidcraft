//! Document context and staged companion Forms are meshed away from the window.
use super::*;
use solidcraft_engine::{Session, doc};

pub(super) struct Entry {
    pub name: Option<String>,
    pub index: Option<Arc<solidcraft_engine::geom::MeshIndex>>,
    pub mesh: Arc<Mesh>,
    pub color: Option<[f32; 3]>,
    pub exact: Option<doc::kernel::Body>,
    pub detached_companion: bool,
}
impl Entry {
    /// The planes of the section that cut this entry: a body of the design keeps its own choice.
    pub(super) fn section<'a>(
        &self,
        scopes: &solidcraft_engine::SectionScopes,
        planes: &'a [solidcraft_engine::SectionPlane],
    ) -> std::borrow::Cow<'a, [solidcraft_engine::SectionPlane]> {
        self.name.as_ref().map_or(std::borrow::Cow::Borrowed(planes), |name| solidcraft_engine::section_for_body(scopes, planes, name))
    }
    pub(super) fn display_color(&self, tokens: &Tokens) -> egui::Color32 {
        if self.detached_companion {
            return tokens.body_selected.to_opaque();
        }
        self.color.map_or(tokens.body, solidcraft_theme::srgb)
    }
}
struct Pending {
    key: u64,
    done: std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>,
}
#[derive(Default)]
pub(super) struct State {
    _document: Option<Arc<doc::Document>>,
    _parts: Vec<Arc<doc::forms::Definition>>,
    desired: Option<u64>,
    requested: Option<u64>,
    ready: Option<u64>,
    pending: Option<Pending>,
    pub entries: Vec<Entry>,
    /// The edited Form's bodies as the features after it leave them (a join, a fillet), drawn
    /// as edges only: a ghost of the result, never picked and never hiding the cage.
    pub ghosts: Vec<Arc<Mesh>>,
    /// The ghosts being built beside the context, for the context key they were asked for.
    ghost_job: Option<(u64, std::sync::mpsc::Receiver<Vec<Arc<Mesh>>>)>,
    pub error: Option<String>,
    pub version: u64,
}
/// Source pickers need the design back: Match, Surface and Pipe for the duration of their tool,
/// Make Symmetric while its mirror face is picked.
pub(super) fn isolated(app: &SolveApp) -> bool {
    !tool_panel::matching(app) && !tool_panel::picking_mirror_face(app) && app.session.forms_prototype.as_ref().is_some_and(|form| form.isolated)
}
pub(super) fn key(app: &SolveApp) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    tool_panel::matching(app).hash(&mut hash);
    isolated(app).hash(&mut hash);
    (Arc::as_ptr(&app.session.doc) as usize).hash(&mut hash);
    app.session.visibility.hidden_bodies.hash(&mut hash);
    app.session.visibility.hidden_occurrences.hash(&mut hash);
    app.session.visibility.hidden_folders.hash(&mut hash);
    app.forms_prototype.other_preview.hash(&mut hash);
    controls::tolerance(app).map(f64::to_bits).hash(&mut hash);
    if let Some(f) = &app.session.forms_prototype {
        serde_json::to_string(&f.profile.as_ref().map(|p| &p.source)).unwrap_or_default().hash(&mut hash);
        f.editing_feature.hash(&mut hash);
        for (id, p) in &f.parts {
            id.hash(&mut hash);
            (Arc::as_ptr(&p.definition) as usize).hash(&mut hash);
        }
        for id in f.consumed_features() {
            id.hash(&mut hash);
        }
    }
    for (id, m) in &app.session.pending_moves {
        id.hash(&mut hash);
        for v in m.iter().flatten() {
            v.to_bits().hash(&mut hash);
        }
    }
    hash.finish()
}
pub(super) fn complete(app: &SolveApp) -> bool {
    app.forms_prototype.context.ready == Some(key(app)) && app.forms_prototype.context.error.is_none()
}
pub(super) fn busy(app: &SolveApp) -> bool {
    !isolated(app) && app.forms_prototype.context.pending.is_some()
}
fn source(session: &Session) -> Arc<doc::ModelState> {
    session.forms_prototype.as_ref().and_then(|f| f.editing_feature).map_or_else(|| session.model.state(), |id| session.model.state_before(id))
}

#[cfg(target_arch = "wasm32")]
const BROWSER_LIMIT: &str = "forms.context.browser_limit";

#[cfg(any(target_arch = "wasm32", test))]
fn browser_simple_body(body: &doc::kernel::Body) -> bool {
    use solidcraft_kernel::api::{body_values::UseCurveKind, curves::Curve, exchange::Surface, topology::TopoLoop};

    if body.is_mesh() {
        return false;
    }
    let topology = body.topology();
    // Count the infinite region and any bounded voids too. No topology is not a simple body.
    if !(1..=12).contains(&topology.face_count())
        || topology.edge_count() > 32
        || topology.vertex_count() > 32
        || topology.shell_count() > 2
        || topology.region_count() > 2
    {
        return false;
    }
    for face in 0..topology.face_count() {
        if body.with_face_exact(face, |surface, form| form.is_none() && matches!(surface, Surface::Plane { .. } | Surface::PlaneThrough { .. }))
            != Some(true)
        {
            return false;
        }
        let Some(loops) = topology.face_loops_bounded(face, 1, 8) else { return false };
        let [TopoLoop::Edges(edges)] = loops.as_slice() else { return false };
        if edges.is_empty() {
            return false;
        }
        for (i, &(edge, _)) in edges.iter().enumerate() {
            if edge as usize >= topology.edge_count() || edges[..i].iter().any(|&(id, _)| id == edge) {
                return false;
            }
            let Some(info) = body.use_curve_info(face, 0, i) else { return false };
            if !matches!(info.kind, UseCurveKind::Line | UseCurveKind::Spline { knots: 4, controls: 2, rational: false })
                || !info.interval.is_some_and(|[a, b]| a.is_finite() && b.is_finite() && a < b)
            {
                return false;
            }
        }
    }
    // A line label alone is insufficient: the edge may run on a separate NURBS form.
    (0..topology.edge_count()).all(|edge| {
        body.with_edge_exact(edge, |curve, form, [a, b]| {
            form.is_none()
                && a.is_finite()
                && b.is_finite()
                && a < b
                && matches!(curve, Curve::Line { start, end } if start != end && start.iter().chain(end).all(|x| x.is_finite()))
        }) == Some(true)
    })
}

/// Ghosts: when later features changed what the edited Form made (a join, a fillet), its bodies
/// as they end up, so the edit can be judged against the finished part.
/// The browser builds the context on the window's thread and shows no ghosts.
#[cfg(not(target_arch = "wasm32"))]
fn ghosts(session: &Session) -> Result<Vec<Arc<Mesh>>, String> {
    let mut ghosts = Vec::new();
    if let Some(edited) = session.forms_prototype.as_ref().and_then(|f| f.editing_feature)
        && let Some(result) = session.model.result(edited)
        && !Arc::ptr_eq(&result.state, &session.model.state())
    {
        let mut document = session.doc.as_ref().clone();
        for occurrence in &mut document.occurrences {
            if let Some(transform) = session.pending_moves.get(&occurrence.id) {
                occurrence.transform = *transform;
            }
        }
        // Every finished body holding a face the Form made, found by where its faces came from
        // (the trace a face's double-click follows), not by name: a Form joined as a tool into
        // another body, or split in two, is still ghosted whole.
        let finished = doc::world_state(&document, &session.model.state()).map_err(|e| e.to_string())?;
        for body in finished.bodies.iter().filter(|b| super::made_by(b, edited) && session.body_visible(&b.name)) {
            ghosts.push(context_mesh(body)?);
        }
    }
    Ok(ghosts)
}

fn build(session: Session, other: Option<u64>, tolerance: f64, matching: bool) -> Result<Vec<Entry>, String> {
    let Some(form) = &session.forms_prototype else { return Ok(Vec::new()) };
    let base = source(&session);
    let current = session.model.state();
    #[cfg(not(target_arch = "wasm32"))]
    let (document, state, final_state) = {
        let mut document = session.doc.as_ref().clone();
        for occurrence in &mut document.occurrences {
            if let Some(transform) = session.pending_moves.get(&occurrence.id) {
                occurrence.transform = *transform;
            }
        }
        let state = Arc::new(doc::world_state(&document, &base).map_err(|e| e.to_string())?);
        let final_state = Arc::new(doc::world_state(&document, &current).map_err(|e| e.to_string())?);
        (document, state, final_state)
    };
    #[cfg(target_arch = "wasm32")]
    let (document, state, final_state) = {
        // The browser worker handles Check and combined previews. Form context
        // can reuse a prepared world or a small definition state on this thread.
        if !form.parts.is_empty()
            || (!session.doc.occurrences.is_empty() && (!Arc::ptr_eq(&base, &current) || form.consumed_features().next().is_some()))
        {
            return Err(BROWSER_LIMIT.into());
        }
        let world = session.cached_world_state().ok_or(BROWSER_LIMIT)?;
        let state = if session.doc.occurrences.is_empty() { base } else { world.clone() };
        if state.bodies.len().saturating_add(world.bodies.len()) > 32 {
            return Err(BROWSER_LIMIT.into());
        }
        (session.doc.as_ref(), state, world)
    };
    let mut entries = Vec::new();
    let mut triangles = 0usize;
    let mut edge_points = 0usize;
    let mut push =
        |mesh: Arc<Mesh>, body: doc::kernel::Body, color: Option<[f32; 3]>, name: Option<String>, detached_companion: bool| -> Result<(), String> {
            #[cfg(target_arch = "wasm32")]
            if !browser_mesh_fits(&mesh, triangles, edge_points) {
                return Err(BROWSER_LIMIT.into());
            }
            if entries.len() >= 256 {
                return Err("context preview source budget exceeded".into());
            }
            live_cad::validate_display_mesh(&mesh)?;
            triangles = triangles.saturating_add(mesh.triangle_count());
            edge_points = mesh
                .edges
                .iter()
                .try_fold(edge_points, |n, edge| n.checked_add(edge.len()).filter(|n| *n <= 8_000_000))
                .ok_or("context preview geometry budget exceeded")?;
            if triangles > 2_000_000 || edge_points > 8_000_000 {
                return Err("context preview geometry budget exceeded".into());
            }
            // Shared display/picking occlusion uses this worker-built index as well as source settings.
            let index = Some(Arc::new(solidcraft_engine::geom::MeshIndex::new(&mesh)));
            let exact = (!body.is_mesh()).then_some(body);
            entries.push(Entry { mesh, color, name, index, exact, detached_companion });
            Ok(())
        };
    let mut visible = std::collections::BTreeSet::new();
    let mut visible_names = std::collections::BTreeSet::new();
    let mut hidden_names = std::collections::BTreeSet::new();
    for id in form.editing_feature.into_iter().chain(form.consumed_features()) {
        if let Some(result) = session.model.result(id) {
            #[cfg(not(target_arch = "wasm32"))]
            let placed = doc::world_state(&document, &result.state).map_err(|e| e.to_string())?;
            #[cfg(target_arch = "wasm32")]
            let placed = &result.state;
            hidden_names.extend(placed.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()));
        }
    }
    for body in &state.bodies {
        if Some(body.feature) == form.editing_feature || form.consumes(body.feature) || !session.body_visible(&body.name) {
            continue;
        }
        visible.insert(body.feature);
        visible_names.insert(body.name.clone());
        let (mesh, exact) = if !matching
            && let Some(profile) = &form.profile
            && profile.source.body().as_ref() == body.name
        {
            #[cfg(target_arch = "wasm32")]
            if !browser_simple_body(&body.body) {
                return Err(BROWSER_LIMIT.into());
            }
            let (_, face) = profile.resolve(&state).map_err(|e| e.to_string())?;
            let open = doc::kernel::remove_faces(&body.body, &[face]).map_err(|e| e.to_string())?;
            let mesh = Arc::new(open.mesh(&doc::kernel::MeshTolerance::chord(tolerance.min(0.05))).map_err(|e| e.to_string())?);
            (mesh, open)
        } else {
            (context_mesh(body)?, body.body.clone())
        };
        push(mesh, exact, body.body.color(), Some(body.name.clone()), false)?;
    }
    for body in &final_state.bodies {
        if visible_names.contains(&body.name) || hidden_names.contains(&body.name) || form.consumes(body.feature) || !session.body_visible(&body.name)
        {
            continue;
        }
        visible.insert(body.feature);
        visible_names.insert(body.name.clone());
        push(context_mesh(body)?, body.body.clone(), body.body.color(), Some(body.name.clone()), false)?;
    }
    #[cfg(not(target_arch = "wasm32"))]
    for part in form.parts.values() {
        let (mesh, body) = live_cad::compute_context_body(part.definition.as_ref().clone(), tolerance).map_err(|e| format!("{}: {e}", part.name))?;
        let detached_companion = part.definition.hierarchy.as_ref().is_some_and(|hierarchy| hierarchy.has_detached_material());
        push(mesh, body, None, None, detached_companion)?;
    }
    let peer = other.filter(|id| !visible.contains(id) && !form.consumes(*id)).and_then(|id| document.feature(id));
    if let Some(doc::Feature { kind: doc::FeatureKind::Form { definition, .. }, component, .. }) = peer {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (definition, component);
            return Err(BROWSER_LIMIT.into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut definition = definition.as_ref().clone();
            definition.placement =
                doc::forms::Placement::from_matrix(&doc::mat_mul(&document.component_transform(*component), &definition.placement.matrix()))
                    .map_err(|e| e.to_string())?;
            let (mesh, body) = live_cad::compute_context_body(definition, tolerance)?;
            push(mesh, body, None, None, false)?;
        }
    }
    Ok(entries)
}

fn context_mesh(body: &doc::ModelBody) -> Result<Arc<Mesh>, String> {
    #[cfg(target_arch = "wasm32")]
    if let Some(mesh) = body.cached_mesh() {
        return Ok(mesh);
    } else if !browser_simple_body(&body.body) {
        return Err(BROWSER_LIMIT.into());
    }
    Ok(body.mesh())
}

#[cfg(any(target_arch = "wasm32", test))]
fn browser_mesh_fits(mesh: &Mesh, triangles: usize, edge_points: usize) -> bool {
    const TRIANGLES: usize = 16_384;
    const EDGE_POINTS: usize = 32_768;
    triangles.saturating_add(mesh.triangle_count()) <= TRIANGLES
        && mesh.positions.len() <= 3 * TRIANGLES
        && mesh.normals.len() <= 3 * TRIANGLES
        && mesh.edges.len() <= EDGE_POINTS
        && mesh.edge_faces.len() <= EDGE_POINTS
        && mesh.edges.iter().try_fold(edge_points, |n, edge| n.checked_add(edge.len()).filter(|n| *n <= EDGE_POINTS)).is_some()
        && mesh.edge_faces.iter().try_fold(0usize, |n, faces| n.checked_add(faces.len()).filter(|n| *n <= EDGE_POINTS)).is_some()
}

pub(super) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let matching = tool_panel::matching(app);
    let hide = isolated(app);
    let requested = key(app);
    let tolerance = controls::tolerance(app).unwrap_or(0.01);
    let other = app.forms_prototype.other_preview;
    let state = &mut app.forms_prototype.context;
    if state.desired != Some(requested) {
        state._document = Some(app.session.doc.clone());
        state._parts = app.session.forms_prototype.iter().flat_map(|f| f.parts.values().map(|p| p.definition.clone())).collect();
        state.desired = Some(requested);
        state.entries.clear();
        state.ghosts.clear();
        state.error = None;
        state.ready = None;
        state.version = state.version.wrapping_add(1);
    }
    if let Some((key, job)) = &state.ghost_job {
        match job.try_recv() {
            Ok(ghosts) => {
                if *key == requested {
                    state.ghosts = ghosts;
                    state.version = state.version.wrapping_add(1);
                }
                state.ghost_job = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => state.ghost_job = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    if let Some(pending) = &state.pending {
        let result = match pending.done.try_recv() {
            Ok(r) => Some(r),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("context preview stopped".into())),
        };
        if let Some(result) = result {
            if pending.key == requested {
                match result {
                    Ok(entries) => {
                        state.entries = entries;
                        state.error = None;
                        state.ready = Some(requested);
                    }
                    Err(error) => {
                        state.error = Some(error);
                    }
                }
                state.version = state.version.wrapping_add(1);
            }
            state.pending = None;
        }
    }
    // An empty context is immediately valid for exact picks. Keep draining
    // any older request above, but never install it over the isolated view.
    if hide {
        state.ready = Some(requested);
        state.requested = Some(requested);
        return;
    }
    if state.pending.is_some() || state.requested == Some(requested) {
        return;
    }
    state.requested = Some(requested);
    let form = app.session.forms_prototype.as_ref();
    if source(&app.session).bodies.is_empty()
        && app.session.model.state().bodies.is_empty()
        && other.is_none()
        && form.is_none_or(|f| f.parts.is_empty())
    {
        state.ready = Some(requested);
        return;
    }
    let session = app.session.scratch();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let (ghost_tx, ghost_rx) = std::sync::mpsc::channel();
        state.ghost_job = Some((requested, ghost_rx));
        let wake = ctx.clone();
        match solidcraft_engine::kernel::kernel_thread("form-context-preview").spawn(move || {
            // A ghost that can't be built is left out: the context still shows.
            let runs_on = session.doc.runs_on.clone();
            runs_on.run(|| {
                let _ = ghost_tx.send(ghosts(&session).unwrap_or_default());
                let _ = tx.send(build(session, other, tolerance, matching));
            });
            wake.request_repaint();
        }) {
            Ok(_) => state.pending = Some(Pending { key: requested, done: rx }),
            Err(e) => state.error = Some(e.to_string()),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        let runs_on = session.doc.runs_on.clone();
        match runs_on.run(|| build(session, other, tolerance, matching)) {
            Ok(entries) => {
                state.entries = entries;
                state.ready = Some(requested);
            }
            Err(e) if e == BROWSER_LIMIT => state.error = Some(solidcraft_ui_text::tr_by_id(BROWSER_LIMIT).to_owned()),
            Err(e) => state.error = Some(e),
        }
        state.version = state.version.wrapping_add(1);
    }
}
pub(super) fn retained_entries(app: &SolveApp) -> impl Iterator<Item = &Entry> {
    let combined = combine_preview::ready(app);
    app.forms_prototype
        .context
        .entries
        .iter()
        .filter(move |entry| !entry.name.as_ref().is_some_and(|name| combined.is_some_and(|preview| preview.replaced.contains(name))))
}
/// The context the main view does not draw itself, so Form mode draws it with the cage: the
/// staged parts (pieces split off by Unweld, the other objects of an import as New Body) and the
/// other Form previewed beside this one. The named entries are the design's bodies, which the
/// main view draws.
pub(super) fn drawn_with_form(app: &SolveApp) -> impl Iterator<Item = &Entry> {
    retained_entries(app).filter(|entry| entry.name.is_none())
}
#[cfg(test)]
pub(super) fn render_entries(app: &SolveApp) -> impl Iterator<Item = &Entry> {
    retained_entries(app).chain(
        combine_preview::ready(app)
            .into_iter()
            .flat_map(|preview| preview.entries.iter())
            .filter(|entry| entry.name.as_ref().is_none_or(|name| app.session.body_visible(name))),
    )
}
/// Unchanged opaque context shares exactly the renderer's visibility/replacement filter.
/// Boolean replacement meshes include the authored Form/cutter itself: its editing
/// handles retain their existing overlay semantics, rather than guessing triangle ownership.
pub(super) fn occludes(app: &SolveApp, origin: Vec3, direction: Vec3, depth: f64) -> bool {
    let (section, scopes) = (crate::viewport::section_planes(app), crate::viewport::section_scopes(app));
    retained_entries(app).any(|entry| {
        let section = entry.section(&scopes, &section);
        let Some((hit, _)) = entry.index.as_ref().and_then(|index| super::surface::kept_hit(&section, index, &entry.mesh, origin, direction)) else {
            return false;
        };
        // Only arithmetic roundoff at a coincident hit is allowed, independent of fit
        // tolerance, camera pixel size or a world-space geometry/display lift.
        solidcraft_kernel::form_maths::occludes(origin, depth, hit)
    })
}

pub(super) fn inspect(app: &SolveApp) -> serde_json::Value {
    let mut ghost_bounds = solidcraft_engine::geom::Aabb3::EMPTY;
    for p in app.forms_prototype.context.ghosts.iter().flat_map(|mesh| mesh.positions.iter()) {
        ghost_bounds.add(*p);
    }
    let ghost_bounds = (!ghost_bounds.is_empty())
        .then_some([[ghost_bounds.min.x, ghost_bounds.min.y, ghost_bounds.min.z], [ghost_bounds.max.x, ghost_bounds.max.y, ghost_bounds.max.z]]);
    json!({"bodies":app.forms_prototype.context.entries.len(),"isolated":isolated(app),"ghosts":app.forms_prototype.context.ghosts.len(),"ghost_bounds":ghost_bounds,"busy":busy(app),"ready":complete(app),"error":app.forms_prototype.context.error})
}

#[cfg(all(test, not(target_arch = "wasm32")))]
/// Tests: wait for the context and its ghosts to be built (see [`super::wait_for_workers`]).
pub(super) fn wait_for_worker(app: &mut SolveApp) {
    let state = &mut app.forms_prototype.context;
    if let Some((_, ghosts)) = state.ghost_job.as_mut() {
        super::wait_for_answer(ghosts);
    }
    if let Some(pending) = state.pending.as_mut() {
        super::wait_for_answer(&mut pending.done);
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn in_flight(app: &SolveApp) -> bool {
    app.forms_prototype.context.pending.is_some() || app.forms_prototype.context.ghost_job.is_some()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_context_admits_small_planar_sources_and_bounds_index_inputs() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        app.session.execute("solid.sphere", &json!({"radius":4,"body_name":"Curved","operation":"new"})).unwrap();
        let state = app.session.model.state();
        let body = state.body("Support").unwrap();
        assert!(browser_simple_body(&body.body));
        assert!(!browser_simple_body(&state.body("Curved").unwrap().body));
        let mesh = body.mesh();
        assert!(browser_mesh_fits(&mesh, 0, 0));
        assert!(!browser_mesh_fits(&mesh, 16_384, 0));
        assert!(!browser_mesh_fits(&mesh, 0, 32_768));
    }

    #[test]
    fn browser_context_rejects_a_line_with_a_separate_parameter_form() {
        use solidcraft_kernel::{Body, api::curves::Curve, box_solid};

        let body = box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert!(browser_simple_body(&body));
        let mut record = body.try_record().unwrap().clone();
        let edge = &mut record.edges[0];
        let Curve::Line { start, end } = edge.curve else { panic!("box line") };
        let [a, b] = edge.interval;
        edge.nurbs = Some(Curve::Spline { knots: vec![a, a, b, b], points: vec![start, end] }.into());
        let labelled = Body::from_record(record).unwrap();
        assert!(matches!(labelled.edge_exact(0).unwrap().curve, Curve::Line { .. }));
        assert!(!browser_simple_body(&labelled));
    }

    #[test]
    fn browser_context_counts_a_closed_void_as_a_third_region() {
        use solidcraft_kernel::{api::BoolOp, boolean, box_solid};

        let outer = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let inner = box_solid(Vec3::new(3.0, 3.0, 3.0), Vec3::new(7.0, 7.0, 7.0)).unwrap();
        let hollow = boolean(&outer, &inner, BoolOp::Cut).unwrap().unwrap();
        let t = hollow.topology();
        assert_eq!((t.face_count(), t.edge_count(), t.vertex_count(), t.shell_count()), (12, 24, 16, 2));
        assert_eq!((t.material_region_count(), t.void_faces().len()), (1, 1));
        assert!(!browser_simple_body(&hollow));
    }

    #[test]
    fn independent_form_ignores_late_context_and_restores_the_original_visibility() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        for name in ["Visible", "Hidden"] {
            app.session.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":name,"operation":"new"})).unwrap();
        }
        app.session.execute("browser.visibility", &json!({"items":["Hidden"],"visible":false})).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"box","size":4})).unwrap();
        let ctx = egui::Context::default();
        let old = key(&app);
        let (tx, rx) = std::sync::mpsc::channel();
        let entries = build(app.session.scratch(), None, 0.05, false).unwrap();
        assert_eq!(entries.len(), 1);
        app.forms_prototype.context.pending = Some(Pending { key: old, done: rx });
        app.session.execute("form.prototype.isolate", &json!({"isolated":true})).unwrap();
        tick(&mut app, &ctx);
        assert!(complete(&app) && !busy(&app));
        tx.send(Ok(entries)).unwrap();
        tick(&mut app, &ctx);
        assert!(complete(&app) && render_entries(&app).next().is_none());
        app.session.execute("form.prototype.isolate", &json!({"isolated":false})).unwrap();
        assert_eq!(key(&app), old);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(build(app.session.scratch(), None, 0.05, false).unwrap())).unwrap();
        app.forms_prototype.context.pending = Some(Pending { key: old, done: rx });
        app.forms_prototype.context.requested = Some(old);
        tick(&mut app, &ctx);
        assert!(complete(&app));
        assert_eq!(render_entries(&app).filter_map(|e| e.name.as_deref()).collect::<Vec<_>>(), ["Visible"]);
        app.session.execute("form.prototype.close", &json!({})).unwrap();
        assert!(app.session.body_visible("Visible"));
        assert!(!app.session.body_visible("Hidden"));
    }

    #[test]
    fn independent_form_can_be_isolated_and_detached_from_the_panel() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        h.frames(3);
        let search = egui::Id::unique("sc_ribbon_search");
        assert!(h.ctx.data(|data| data.get_temp::<egui::Rect>(search)).is_some());
        let body = h.app.session.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        h.app.run("form.surface", json!({"body":"Support","face":top})).unwrap();
        h.frames(5);
        // Form mode is a contextual environment that keeps the ribbon (#33306, #33352), so its search box stays.
        assert!(h.ctx.data(|data| data.get_temp::<egui::Rect>(search)).is_some());
        // The card's rows move when a Form background job (the context, the CAD preview) lands, so
        // a click waits until the button has stayed put for a few frames with nothing pending.
        let click = |h: &mut crate::scenario::Harness, handle: &str| {
            let mut still = 0;
            for _ in 0..500 {
                let before = crate::scenario::handle_at(handle);
                h.frames(1);
                let quiet = !busy(&h.app) && !live_cad::busy(&h.app) && !combine_preview::busy(&h.app) && !curves::busy(&h.app);
                if before.is_some() && crate::scenario::handle_at(handle) == before && quiet {
                    still += 1;
                    if still == 3 {
                        break;
                    }
                } else {
                    still = 0;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            let p = crate::scenario::handle_at(handle).unwrap();
            h.call("ui.click", json!({"x":p.x,"y":p.y}));
            h.frames(3);
        };
        assert!(crate::scenario::handle_at("forms_insert_edge").is_none());
        click(&mut h, "forms_isolate");
        assert!(isolated(&h.app) && complete(&h.app));
        assert_eq!(render_entries(&h.app).count(), 0);
        assert!(h.app.session.body_visible("Support"));
        click(&mut h, "forms_surface_settings");
        assert!(!isolated(&h.app), "a source picker must see the support");
        tool_panel::cancel(&mut h.app);
        h.frames(5);
        assert!(isolated(&h.app));
        click(&mut h, "forms_detach_surface");
        assert!(isolated(&h.app));
        assert!(h.app.session.forms_prototype.as_ref().unwrap().profile.is_none());
        assert!(crate::scenario::handle_at("forms_insert_edge").is_some());
        assert!(crate::scenario::handle_at("forms_insert_points").is_some());
        assert_eq!(controls::commit_params(&h.app).unwrap()["operation"], "new");
        click(&mut h, "forms_insert_edge");
        assert!(tools::active(&h.app));
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert!(!tools::active(&h.app));
        assert!(crate::scenario::handle_at("forms_detach_surface").is_some());
        assert!(crate::scenario::handle_at("forms_insert_edge").is_none());
        click(&mut h, "forms_isolate");
        assert!(!isolated(&h.app));
        assert!(h.app.session.body_visible("Support"));
    }

    #[test]
    fn surface_context_omits_its_source_face_but_keeps_it_pickable_in_source_settings() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
        let editing = build(app.session.scratch(), None, 0.05, false).unwrap();
        let picking = build(app.session.scratch(), None, 0.05, true).unwrap();
        assert_eq!(editing.len(), 1);
        assert_eq!(picking.len(), 1);
        assert_eq!(editing[0].mesh.tri_face.iter().copied().collect::<BTreeSet<_>>().len(), 5);
        assert_eq!(picking[0].mesh.tri_face.iter().copied().collect::<BTreeSet<_>>().len(), 6);
        assert_eq!(editing[0].exact.as_ref().unwrap().face_count(), 5);
        assert_eq!(picking[0].exact.as_ref().unwrap().face_count(), 6);
        assert!(editing[0].index.is_some());
        assert!(picking[0].index.is_some());
    }
    #[test]
    fn opaque_support_hides_surface_guides_from_drawing_and_picking_and_context_off_restores_them() {
        for offset in [Vec3::ZERO, Vec3::new(100.0, -50.0, 20.0)] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.session
                .execute(
                    "solid.box",
                    &json!({"corner":[offset.x,offset.y,offset.z],"length":12,"width":8,"height":2,"body_name":"Support","operation":"new"}),
                )
                .unwrap();
            let body = app.session.model.state().bodies[0].body.clone();
            let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
            app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
            let points = app.session.forms_prototype.as_ref().unwrap().surface.vertices.clone();
            let moved = [points[5] + Vec3::new(0.2, -0.3, 1.25), points[6] + Vec3::new(-0.15, 0.1, 0.4)];
            app.session
                .execute(
                    "form.prototype.set_surface_vertices",
                    &json!({"vertices":[5,6],"positions":moved.iter().map(|p|[p.x,p.y,p.z]).collect::<Vec<_>>()}),
                )
                .unwrap();
            let definition = app.session.forms_prototype.as_ref().unwrap().definition();
            let document = app.session.doc.clone();
            // The active mesh is the actual fitted Surface, not a box or fabricated blocker.
            let (mesh, _) =
                definition.profile.as_ref().unwrap().display(&app.session.model.state(), &definition.cage, &definition.placement, 0.01).unwrap();
            let form = app.session.forms_prototype.as_mut().unwrap();
            let surface = Arc::make_mut(&mut form.surface);
            surface.index = solidcraft_engine::geom::MeshIndex::new(&mesh);
            surface.mesh = mesh;
            let points = [form.surface.vertices[5], form.surface.vertices[6]];
            app.forms_prototype.context.entries = build(app.session.scratch(), None, 0.01, false).unwrap();
            assert_eq!(app.forms_prototype.context.entries.len(), 1);
            app.cam.target = Vec3::new(6.0, 4.0, 2.2) + offset;
            app.cam.distance = 28.9;
            app.cam.yaw = -std::f64::consts::FRAC_PI_4;
            app.cam.pitch = -1.5;
            app.cam.fov = 0.0;
            let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0));
            let bottom = crate::viewport::projection(&app, rect);
            let ctx = egui::Context::default();
            let draw = |app: &mut SolveApp, projection: &Proj| {
                let _ = crate::test_support::frame(&ctx, egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                    surface::overlay(app, ui, projection)
                });
            };
            draw(&mut app, &bottom);
            for (id, point) in [5, 6].into_iter().zip(points) {
                let screen = bottom.to_screen(point).unwrap();
                let (origin, direction) = bottom.ray(screen);
                let depth = (point - origin).dot(direction);
                let hit = app.forms_prototype.context.entries[0].mesh.raycast(origin, direction).unwrap().0;
                assert!(hit < depth - 2.0, "the actual opaque support bottom, not own-skin roundoff, blocks the guide");
                assert!(!surface::visible(&app, &bottom, point));
                assert!(!app.forms_prototype.projected.iter().any(|&(i, _, _)| i == id));
                assert_eq!(surface::nearest_with(&app, &bottom, screen, Pick::Vertex), None);
                assert_eq!(surface::nearest_with(&app, &bottom, screen, Pick::Face), None);
            }
            // Above the removed source face, actual own-skin guides remain available.
            app.cam.pitch = 0.6154797086703874;
            let above = crate::viewport::projection(&app, rect);
            let touching = Vec3::new(12.0, 0.0, 2.0) + offset;
            assert!(surface::visible(&app, &above, touching), "a guide touching the actual support rim is not hidden by its side wall");
            for (id, point) in [5, 6].into_iter().zip(points) {
                assert!(surface::visible(&app, &above, point));
                assert_eq!(surface::nearest_with(&app, &above, above.to_screen(point).unwrap(), Pick::Vertex), Some(Element::Vertex(id)));
            }
            // #43453: a section between the two points hides one of them from the view and from picks.
            let x = (points[0].x + points[1].x) / 2.0;
            app.session.execute("inspect.section", &json!({"plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}})).unwrap();
            let section = crate::viewport::section_planes(&app);
            let kept = points.map(|p| crate::view_pick::section_keeps(&section, p));
            assert_ne!(kept[0], kept[1]);
            for ((id, point), kept) in [5, 6].into_iter().zip(points).zip(kept) {
                assert_eq!(surface::visible(&app, &above, point), kept);
                let picked = surface::nearest_with(&app, &above, above.to_screen(point).unwrap(), Pick::Vertex);
                assert_eq!(picked == Some(Element::Vertex(id)), kept);
            }
            // What a box or a lasso asks takes only the kept one too.
            let mesh = app.session.forms_prototype.as_ref().unwrap().surface.mesh.clone();
            super::super::live_cad::install_occlusion_for_test(&mut app, mesh);
            let seen = super::super::region_geometry::snapshot_visible_for_test(&app, &above, &points);
            assert_eq!(seen, kept);
            // Cut away below the points, the support no longer hides them from below, unless the
            // section leaves it whole.
            for (scope, seen) in [(json!("all"), true), (json!({"exclude": ["Support"]}), false)] {
                let below = json!({"origin": [0, 0, 2.2 + offset.z], "normal": [0, 0, -1]});
                app.session.execute("inspect.section", &json!({"plane": below, "scope": scope})).unwrap();
                assert!(points.into_iter().all(|p| surface::visible(&app, &bottom, p) == seen), "{scope}");
                assert_eq!(super::super::region_geometry::snapshot_visible_for_test(&app, &bottom, &points), [seen; 2], "{scope}");
            }
            app.session.execute("inspect.section", &json!({"clear": true})).unwrap();
            // The edit-only switch removes the same occluder for drawing and picking
            // without changing the support's visibility in the document.
            app.session.execute("form.prototype.isolate", &json!({"isolated":true})).unwrap();
            tick(&mut app, &ctx);
            assert!(complete(&app) && app.session.body_visible("Support"));
            assert_eq!(render_entries(&app).count(), 0);
            draw(&mut app, &bottom);
            for (id, point) in [5, 6].into_iter().zip(points) {
                assert!(app.forms_prototype.projected.iter().any(|&(i, _, _)| i == id));
                assert_eq!(surface::nearest_with(&app, &bottom, bottom.to_screen(point).unwrap(), Pick::Vertex), Some(Element::Vertex(id)));
            }
            app.session.execute("form.prototype.isolate", &json!({"isolated":false})).unwrap();
            // Toggle the actual source body rather than bypassing the visibility predicate.
            app.session.execute("browser.visibility", &json!({"items":["Support"],"visible":false})).unwrap();
            app.forms_prototype.context.entries = build(app.session.scratch(), None, 0.01, false).unwrap();
            assert!(app.forms_prototype.context.entries.is_empty());
            draw(&mut app, &bottom);
            for (id, point) in [5, 6].into_iter().zip(points) {
                assert!(surface::visible(&app, &bottom, point));
                assert!(app.forms_prototype.projected.iter().any(|&(i, _, _)| i == id));
                assert_eq!(surface::nearest_with(&app, &bottom, bottom.to_screen(point).unwrap(), Pick::Vertex), Some(Element::Vertex(id)));
            }
            app.session.execute("browser.visibility", &json!({"items":["Support"],"visible":true})).unwrap();
            app.forms_prototype.context.entries = build(app.session.scratch(), None, 0.01, false).unwrap();
            assert!(points.into_iter().all(|p| !surface::visible(&app, &bottom, p)));
            assert!(Arc::ptr_eq(&document, &app.session.doc));
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), definition);
        }
    }
    fn fixture() -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":10,"width":8,"height":6,"name":"Base"})).unwrap();
        app.session.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let feature = app.session.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        app.session.execute("form.edit", &json!({"feature":feature})).unwrap();
        app
    }
    fn preview_split(app: &mut SolveApp) {
        let face = app.session.forms_prototype.as_ref().unwrap().cage.faces[0].clone();
        let edges: Vec<_> = face.iter().copied().zip(face.iter().copied().cycle().skip(1)).take(4).map(|(a, b)| [a, b]).collect();
        app.session.execute("form.prototype.tool.begin", &json!({})).unwrap();
        app.session.execute("form.prototype.tool.preview", &json!({"unweld":{"edges":edges}})).unwrap();
    }
    #[test]
    fn context_shows_the_preceding_body_and_staged_part_without_the_old_active_form() {
        let mut app = fixture();
        let edited = app.session.forms_prototype.as_ref().unwrap().editing_feature.unwrap();
        app.session.execute("form.prototype.close", &json!({})).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"face","size":5,"segments":[1,1,1],"levels":1})).unwrap();
        let matrix = doc::rigid(Vec3::X * 30.0, Vec3::ZERO, Vec3::Z, 0.0);
        app.session.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
        app.session.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        app.session.execute("form.edit", &json!({"feature":edited})).unwrap();
        let document = serde_json::to_value(app.session.doc.as_ref()).unwrap();
        let entries = build(app.session.scratch(), None, 0.05, false).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|entry| entry.index.is_some()), "opaque display context is indexed once in its worker");
        let pickable = build(app.session.scratch(), None, 0.05, true).unwrap();
        assert!(pickable.iter().all(|entry| entry.name.is_some() && entry.index.is_some()));
        let bounds: solidcraft_engine::geom::Aabb3 = entries[0].mesh.positions.iter().copied().collect();
        assert!(bounds.size().dist(Vec3::new(10.0, 8.0, 6.0)) < 1e-9);
        preview_split(&mut app);
        assert_eq!(build(app.session.scratch(), None, 0.05, false).unwrap().len(), 3);
        app.session.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(build(app.session.scratch(), None, 0.05, false).unwrap().len(), 2);
        assert_eq!(serde_json::to_value(app.session.doc.as_ref()).unwrap(), document);
    }
    #[test]
    fn later_saved_forms_start_a_context_worker_without_any_preceding_body() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let mut features = Vec::new();
        for _ in 0..2 {
            app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":1})).unwrap();
            features.push(app.session.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap());
        }
        app.session.execute("form.edit", &json!({"feature":features[0]})).unwrap();
        assert!(source(&app.session).bodies.is_empty());
        tick(&mut app, &egui::Context::default());
        assert!(app.forms_prototype.context.pending.is_some());
        assert!(!complete(&app));
        assert_eq!(build(app.session.scratch(), None, 0.05, false).unwrap().len(), 1);
    }
    /// The main view draws the design's bodies; a part Unweld stages (or a multi-object import
    /// as New Body) is in no body of the design, so Form mode's scene draws it with the cage, all
    /// of its triangles, and none of the named bodies the main view already draws.
    #[test]
    fn staged_parts_are_drawn_with_the_form_in_the_main_view() {
        let mut app = fixture();
        preview_split(&mut app);
        app.forms_prototype.context.entries = build(app.session.scratch(), None, 0.05, false).unwrap();
        assert!(app.forms_prototype.context.entries.iter().any(|entry| entry.name.is_some()), "the design's box is context too");
        let staged: usize = drawn_with_form(&app).map(|entry| entry.mesh.triangle_indices().len()).sum();
        assert!(staged > 0, "Unweld stages a part");
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(egui_wgpu::wgpu::TextureFormat::Depth32Float),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0)));
        // `GpuScene::tri` adds one corner: a triangle is three of them.
        let corner_bytes = {
            let mut one = GpuScene::default();
            let color = one.color(Tokens::get().body.to_array());
            one.tri([0.0; 3], [0.0, 0.0, 1.0], color);
            one.tris.len()
        };
        let drawn = |app: &mut SolveApp| {
            super::super::view_scene(app, &proj);
            app.preview.slot.lock().unwrap().clone().unwrap().tris.len() / corner_bytes / 3
        };
        let with_parts = drawn(&mut app);
        app.forms_prototype.context.entries.clear();
        app.forms_prototype.context.version += 1;
        let without = drawn(&mut app);
        assert_eq!(with_parts - without, staged, "the staged part's triangles are in the Form's scene");
    }
    #[test]
    fn a_late_companion_preview_cannot_return_after_cancel() {
        let mut app = fixture();
        preview_split(&mut app);
        let old = key(&app);
        let entries = build(app.session.scratch(), None, 0.05, false).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(entries)).unwrap();
        app.forms_prototype.context.pending = Some(Pending { key: old, done: rx });
        app.forms_prototype.context.requested = Some(old);
        app.forms_prototype.context.desired = Some(old);
        app.session.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        let current = key(&app);
        assert_ne!(current, old);
        tick(&mut app, &egui::Context::default());
        assert!(app.forms_prototype.context.entries.is_empty());
        assert_ne!(app.forms_prototype.context.ready, Some(old));
        assert_eq!(app.forms_prototype.context.pending.as_ref().unwrap().key, current);
    }
}
