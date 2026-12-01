//! Dedicated engine thread owning the single live `Session` and `solidcraft_mcp::Server`,
//! revision tracking, SSE broadcast bus, display mesh extraction, and snapshot rendering.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::io::vfs::{self, PathScope};
use solidcraft_engine::schema::ParamCheck;
use solidcraft_engine::view::Guides;
use solidcraft_mcp::{Backend, DesignState, Headless, Options as McpOptions, Server as McpServer};
use solidcraft_viewport::{Camera, StandardView};

use crate::serve::http::etag_matches;

const DEFAULT_BODY_COLOR: [u8; 3] = [176, 186, 198];
const SSE_CHANNEL_CAPACITY: usize = 256;

#[derive(Clone, Debug)]
pub struct SseEvent {
    pub event: &'static str,
    pub data: Value,
}

/// Thread-safe fan-out bus for SSE subscribers (`GET /api/v1/events`).
pub struct SseBus {
    subscribers: Mutex<Vec<SyncSender<SseEvent>>>,
}

impl Default for SseBus {
    fn default() -> Self {
        Self { subscribers: Mutex::new(Vec::new()) }
    }
}

impl SseBus {
    pub fn subscribe(&self) -> Receiver<SseEvent> {
        let (tx, rx) = mpsc::sync_channel(SSE_CHANNEL_CAPACITY);
        let mut guard = self.subscribers.lock().unwrap_or_else(PoisonError::into_inner);
        guard.push(tx);
        rx
    }

    pub fn broadcast(&self, event: &'static str, data: Value) {
        let msg = SseEvent { event, data };
        let mut guard = self.subscribers.lock().unwrap_or_else(PoisonError::into_inner);
        guard.retain(|tx| match tx.try_send(msg.clone()) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(_)) => true,
            Err(mpsc::TrySendError::Disconnected(_)) => false,
        });
    }
}

/// Parameters for `GET /api/v1/snapshot`.
#[derive(Clone, Debug)]
pub struct SnapshotQuery {
    pub width: u32,
    pub height: u32,
    pub view: Option<String>,
    pub yaw: Option<f64>,
    pub pitch: Option<f64>,
    pub distance: Option<f64>,
    pub tx: Option<f64>,
    pub ty: Option<f64>,
    pub tz: Option<f64>,
}

impl Default for SnapshotQuery {
    fn default() -> Self {
        Self { width: 800, height: 600, view: None, yaw: None, pitch: None, distance: None, tx: None, ty: None, tz: None }
    }
}

pub enum SceneResponse {
    NotModified { revision: u64 },
    Data { revision: u64, json_bytes: Arc<Vec<u8>> },
}

enum EngineJob {
    State { auth_required: bool, agent: Value, reply: Sender<Result<Value, String>> },
    Scene { if_none_match: Option<String>, reply: Sender<Result<SceneResponse, String>> },
    Snapshot { query: SnapshotQuery, reply: Sender<Result<Vec<u8>, String>> },
    Execute { command: String, params: Value, reply: Sender<Result<(Value, u64), String>> },
    McpRpc { value: Value, reply: Sender<Option<Value>> },
    CallTool { name: String, args: Value, reply: Sender<(Value, u64)> },
    ToolDefs { reply: Sender<Vec<Value>> },
}

/// Cloneable handle to the dedicated engine thread.
#[derive(Clone)]
pub struct EngineHandle {
    tx: Sender<EngineJob>,
    sse: Arc<SseBus>,
}

impl EngineHandle {
    pub fn sse(&self) -> &Arc<SseBus> {
        &self.sse
    }

    pub fn state(&self, auth_required: bool, agent: Value) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::State { auth_required, agent, reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn scene(&self, if_none_match: Option<&str>) -> Result<SceneResponse, String> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(EngineJob::Scene { if_none_match: if_none_match.map(str::to_string), reply })
            .map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn snapshot(&self, query: SnapshotQuery) -> Result<Vec<u8>, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::Snapshot { query, reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn execute(&self, command: String, params: Value) -> Result<(Value, u64), String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::Execute { command, params, reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn mcp_rpc(&self, value: Value) -> Result<Option<Value>, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::McpRpc { value, reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())
    }

    pub fn call_tool(&self, name: String, args: Value) -> Result<(Value, u64), String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::CallTool { name, args, reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())
    }

    pub fn tool_definitions(&self) -> Result<Vec<Value>, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::ToolDefs { reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())
    }
}

/// Shared single-thread backend so `solidcraft_mcp::Server` and direct HTTP handlers drive the exact same `Session`.
struct SharedHeadlessBackend(Rc<RefCell<Headless>>);

impl Backend for SharedHeadlessBackend {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.0.borrow_mut().call(method, params)
    }

    fn supports_plugin_tools(&mut self) -> bool {
        self.0.borrow_mut().supports_plugin_tools()
    }

    fn has_ui(&self) -> bool {
        self.0.borrow().has_ui()
    }

    fn describe(&self) -> String {
        self.0.borrow().describe()
    }

    fn design_path(&self) -> Option<String> {
        self.0.borrow().design_path()
    }

    fn in_process(&self) -> bool {
        self.0.borrow().in_process()
    }

    fn notice(&self) -> Option<String> {
        self.0.borrow().notice()
    }

    fn param_check(&self) -> ParamCheck {
        self.0.borrow().param_check()
    }

    fn app_options(&mut self) -> Result<Option<Value>, String> {
        self.0.borrow_mut().app_options()
    }

    fn set_cancel_flag(&mut self, cancel: Option<Arc<std::sync::atomic::AtomicBool>>) {
        self.0.borrow_mut().set_cancel_flag(cancel);
    }

    fn design_state(&mut self) -> Option<DesignState> {
        self.0.borrow_mut().design_state()
    }
}

pub struct EngineInit {
    pub input_path: Option<String>,
    pub dir: Option<PathBuf>,
    pub param_check: ParamCheck,
    pub render_gpu: bool,
    pub mcp_options: McpOptions,
}

pub fn spawn_engine(init: EngineInit) -> Result<(EngineHandle, JoinHandle<()>), String> {
    crate::install_renderer();
    let mut session = match &init.input_path {
        Some(path) => crate::load_checked(path, init.param_check)?,
        None => {
            let mut s = Session::default();
            s.param_check = init.param_check;
            s
        }
    };
    if init.render_gpu {
        let host = solidcraft_gpu::path::host().map_err(|e| e.to_string())?;
        session.register_render_job_host(host).map_err(|e| e.to_string())?;
    }

    let allowed: Vec<PathBuf> = init.dir.into_iter().collect();
    let scope = solidcraft_mcp::agent_scope(allowed).with_design(session.path.as_deref());
    let sse = Arc::new(SseBus::default());
    let (tx, rx) = mpsc::channel::<EngineJob>();

    let sse_thread = Arc::clone(&sse);
    let handle = std::thread::Builder::new()
        .name("solidcraft-serve-engine".into())
        .spawn(move || {
            run_engine_loop(session, scope, init.mcp_options, rx, sse_thread);
        })
        .map_err(|e| format!("failed to spawn engine thread: {e}"))?;

    Ok((EngineHandle { tx, sse }, handle))
}

struct EngineState {
    headless: Rc<RefCell<Headless>>,
    mcp_server: McpServer,
    scope: PathScope,
    mcp_options: McpOptions,
    serve_revision: u64,
    last_fingerprint: (String, u64, u64),
    cached_scene: Option<(u64, Arc<Vec<u8>>)>,
    sse: Arc<SseBus>,
}

impl EngineState {
    fn sync_revision(&mut self) -> u64 {
        let next = {
            let mut h = self.headless.borrow_mut();
            let drev = h.session.design_revision();
            (h.session.document_id.clone(), h.session.revision, drev)
        };
        if next != self.last_fingerprint {
            self.last_fingerprint = next;
            self.serve_revision = self.serve_revision.saturating_add(1);
            self.cached_scene = None;
            let open_path = self.headless.borrow().session.path.clone();
            self.scope = self.scope.clone().with_design(open_path.as_deref());
            self.sse.broadcast("revision", json!({"revision": self.serve_revision}));
        }
        self.serve_revision
    }

    fn current_scope(&self) -> PathScope {
        let open_path = self.headless.borrow().session.path.clone();
        self.scope.clone().with_design(open_path.as_deref())
    }
}

fn run_engine_loop(session: Session, scope: PathScope, mcp_options: McpOptions, rx: Receiver<EngineJob>, sse: Arc<SseBus>) {
    let mut headless = Headless::new(session);
    let initial_drev = headless.session.design_revision();
    let initial_fp = (headless.session.document_id.clone(), headless.session.revision, initial_drev);
    let shared = Rc::new(RefCell::new(headless));

    let mcp_server =
        McpServer::new(Box::new(SharedHeadlessBackend(Rc::clone(&shared)))).with_path_scope(Some(scope.clone())).with_options(mcp_options);

    let mut state =
        EngineState { headless: shared, mcp_server, scope, mcp_options, serve_revision: 1, last_fingerprint: initial_fp, cached_scene: None, sse };

    for job in rx {
        match job {
            EngineJob::State { auth_required, agent, reply } => {
                let h = state.headless.borrow();
                let res = build_state_json(&h.session, state.serve_revision, auth_required, agent);
                let _ = reply.send(res);
            }
            EngineJob::Scene { if_none_match, reply } => {
                let rev = state.serve_revision;
                let etag = format!("\"rev-{rev}\"");
                if if_none_match.as_deref().is_some_and(|hdr| etag_matches(hdr, &etag)) {
                    let _ = reply.send(Ok(SceneResponse::NotModified { revision: rev }));
                    continue;
                }
                if let Some((cached_rev, bytes)) = &state.cached_scene
                    && *cached_rev == rev
                {
                    let _ = reply.send(Ok(SceneResponse::Data { revision: rev, json_bytes: Arc::clone(bytes) }));
                    continue;
                }
                let res = {
                    let h = state.headless.borrow();
                    build_scene_json(&h.session, rev).and_then(|v| serde_json::to_vec(&v).map_err(|e| e.to_string()))
                };
                match res {
                    Ok(bytes) => {
                        let arc = Arc::new(bytes);
                        state.cached_scene = Some((rev, Arc::clone(&arc)));
                        let _ = reply.send(Ok(SceneResponse::Data { revision: rev, json_bytes: arc }));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            EngineJob::Snapshot { query, reply } => {
                let res = {
                    let h = state.headless.borrow();
                    render_snapshot(&h.session, &query)
                };
                let _ = reply.send(res);
            }
            EngineJob::Execute { command, params, reply } => {
                let scope_now = state.current_scope();
                let res = vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute(&command, &params).map_err(|e| e.to_string()));
                let rev = state.sync_revision();
                let _ = reply.send(res.map(|val| (val, rev)));
            }
            EngineJob::McpRpc { value, reply } => {
                let mcp_tool_name = mcp_tool_call_name(&value);
                let mcp_call_id = mcp_tool_name.as_ref().map(|(n, _)| format!("mcp-{n}"));
                if let (Some((name, args)), Some(cid)) = (&mcp_tool_name, &mcp_call_id) {
                    state.sse.broadcast(
                        "agent_tool",
                        json!({"id": cid, "turn_id": "mcp", "name": name, "args": args, "input": args, "status": "running"}),
                    );
                }
                let out = state.mcp_server.handle(value);
                state.sync_revision();
                if let (Some((name, args)), Some(cid)) = (mcp_tool_name, mcp_call_id) {
                    let is_err = out.as_ref().and_then(|r| r.get("result")).and_then(|r| r.get("isError")).and_then(Value::as_bool).unwrap_or(false);
                    state.sse.broadcast(
                        "agent_tool",
                        json!({
                            "id": cid,
                            "turn_id": "mcp",
                            "name": name,
                            "args": args,
                            "input": args,
                            "status": if is_err { "error" } else { "done" },
                        }),
                    );
                }
                let _ = reply.send(out);
            }
            EngineJob::CallTool { name, args, reply } => {
                let scope_now = state.current_scope();
                let opts = state.mcp_options;
                let res = vfs::scoped(Some(scope_now), || {
                    let mut h = state.headless.borrow_mut();
                    solidcraft_mcp::call_tool_with(&mut *h, &name, &args, opts)
                });
                let rev = state.sync_revision();
                let _ = reply.send((res, rev));
            }
            EngineJob::ToolDefs { reply } => {
                let mut defs = solidcraft_mcp::tool_definitions_with(state.mcp_options);
                if state.mcp_options.core_tools {
                    defs.retain(|t| t["name"].as_str().is_some_and(|n| solidcraft_mcp::CORE_TOOLS.contains(&n)));
                }
                let _ = reply.send(defs);
            }
        }
    }
}

fn mcp_tool_call_name(msg: &Value) -> Option<(String, Value)> {
    let obj = msg.as_object()?;
    if obj.get("method").and_then(Value::as_str) != Some("tools/call") {
        return None;
    }
    let params = obj.get("params")?;
    let name = params.get("name").and_then(Value::as_str)?.to_string();
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    Some((name, args))
}

fn body_color(s: &Session, body: &solidcraft_engine::doc::ModelBody) -> [u8; 3] {
    let to8 = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    if let Some([r, g, b]) = solidcraft_engine::view::component_color(s, body.component) {
        [r, g, b]
    } else {
        s.doc.body_color(body).map_or(DEFAULT_BODY_COLOR, |[r, g, b]| [to8(r), to8(g), to8(b)])
    }
}

fn bounds_json(b: solidcraft_engine::geom::Aabb3) -> Value {
    if b.is_empty()
        || !b.min.x.is_finite()
        || !b.min.y.is_finite()
        || !b.min.z.is_finite()
        || !b.max.x.is_finite()
        || !b.max.y.is_finite()
        || !b.max.z.is_finite()
    {
        json!({"min": [0.0, 0.0, 0.0], "max": [0.0, 0.0, 0.0]})
    } else {
        json!({
            "min": [b.min.x, b.min.y, b.min.z],
            "max": [b.max.x, b.max.y, b.max.z],
        })
    }
}

fn build_state_json(s: &Session, revision: u64, auth_required: bool, agent: Value) -> Result<Value, String> {
    let world = s.world_state().map_err(|e| e.to_string())?;
    let mut bodies = Vec::with_capacity(world.bodies.len());
    for body in &world.bodies {
        let visible = s.body_visible(&body.name);
        let color = body_color(s, body);
        let opacity = (s.doc.model_body_opacity(body) * s.display_opacity(&body.name)) as f32;
        let bounds = bounds_json(body.mesh_bounds());
        bodies.push(json!({
            "name": body.name,
            "visible": visible,
            "color": color,
            "opacity": opacity,
            "bounds": bounds,
        }));
    }

    let mut features = Vec::with_capacity(s.doc.features.len());
    for f in &s.doc.features {
        let error = s.model.result(f.id).and_then(|r| r.error.clone());
        features.push(json!({
            "id": f.id.to_string(),
            "name": f.name,
            "kind": f.kind.type_name(),
            "suppressed": f.suppressed,
            "error": error,
        }));
    }

    let (vals, _) = s.doc.param_values();
    let mut parameters = Vec::with_capacity(s.doc.params.len());
    for p in &s.doc.params {
        let value = vals.get(&p.name).map(|v| v.v).filter(|v| v.is_finite());
        parameters.push(json!({
            "name": p.name,
            "expr": p.expr,
            "value": value,
        }));
    }

    Ok(json!({
        "revision": revision,
        "design_name": s.doc.name,
        "auth_required": auth_required,
        "agent": agent,
        "bodies": bodies,
        "features": features,
        "parameters": parameters,
    }))
}

fn build_scene_json(s: &Session, revision: u64) -> Result<Value, String> {
    let world = s.world_state().map_err(|e| e.to_string())?;
    let visible: Vec<&solidcraft_engine::doc::ModelBody> =
        world.bodies.iter().filter(|b| s.body_visible(&b.name) && s.display_opacity(&b.name) > 0.0).collect();

    if visible.len() > 1 {
        solidcraft_engine::kernel::for_each_on_threads(&visible, 16, |b| {
            let _ = b.mesh();
        });
    }

    let mut scene_bounds = solidcraft_engine::geom::Aabb3::EMPTY;
    let mut bodies = Vec::with_capacity(visible.len());

    for body in visible {
        let b = body.mesh_bounds();
        if !b.is_empty() {
            scene_bounds.add(b.min);
            scene_bounds.add(b.max);
        }
        let mesh = body.mesh();
        let mut positions = Vec::with_capacity(mesh.positions.len() * 3);
        for p in &mesh.positions {
            positions.push(p.x as f32);
            positions.push(p.y as f32);
            positions.push(p.z as f32);
        }
        let mut normals = Vec::with_capacity(mesh.normals.len() * 3);
        for n in &mesh.normals {
            normals.push(n.x as f32);
            normals.push(n.y as f32);
            normals.push(n.z as f32);
        }
        let mut indices = Vec::with_capacity(mesh.triangles.len() * 3);
        for tri in &mesh.triangles {
            indices.push(tri[0]);
            indices.push(tri[1]);
            indices.push(tri[2]);
        }
        let mut edges = Vec::new();
        for (i, poly) in mesh.edges.iter().enumerate() {
            if !mesh.shaded_edge_visible(i) || poly.len() < 2 {
                continue;
            }
            for pair in poly.windows(2) {
                edges.push(pair[0].x as f32);
                edges.push(pair[0].y as f32);
                edges.push(pair[0].z as f32);
                edges.push(pair[1].x as f32);
                edges.push(pair[1].y as f32);
                edges.push(pair[1].z as f32);
            }
        }
        let color = body_color(s, body);
        let opacity = (s.doc.model_body_opacity(body) * s.display_opacity(&body.name)) as f32;
        bodies.push(json!({
            "name": body.name,
            "color": color,
            "opacity": opacity,
            "positions": positions,
            "normals": normals,
            "indices": indices,
            "edges": edges,
        }));
    }

    Ok(json!({
        "revision": revision,
        "bounds": bounds_json(scene_bounds),
        "bodies": bodies,
    }))
}

fn render_snapshot(s: &Session, q: &SnapshotQuery) -> Result<Vec<u8>, String> {
    let mut cam = match s.camera {
        Some(cam) => cam,
        None => solidcraft_engine::view::home_camera(s).map_err(|e| e.to_string())?,
    };

    if let Some(view) = &q.view {
        if let Some(sv) = StandardView::parse(view) {
            cam = solidcraft_engine::view::home_camera(s).map_err(|e| e.to_string())?;
            cam.set_view(sv);
        } else if let Some(nv) = s.doc.named_views.iter().find(|nv| nv.name.eq_ignore_ascii_case(view)) {
            cam = Camera {
                target: nv.target,
                yaw: nv.yaw,
                pitch: nv.pitch,
                distance: nv.distance,
                fov: nv.fov,
                roll: nv.roll,
                up: nv.up,
                frame: nv.frame,
            }
            .in_frame(s.doc.view_frame);
        } else {
            return Err(format!("unknown view `{view}` (expected iso, front, back, top, bottom, left, right, or a saved view name)"));
        }
    }

    if let Some(yaw) = q.yaw {
        cam.yaw = yaw;
    }
    if let Some(pitch) = q.pitch {
        cam.pitch = pitch.clamp(-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
    }
    if let Some(distance) = q.distance
        && distance > 0.0
    {
        cam.distance = distance;
    }
    if let Some(tx) = q.tx {
        cam.target.x = tx;
    }
    if let Some(ty) = q.ty {
        cam.target.y = ty;
    }
    if let Some(tz) = q.tz {
        cam.target.z = tz;
    }

    let scene = solidcraft_engine::view::scene_with_guides(s, &cam, &s.section, Guides::default()).map_err(|e| e.to_string())?;
    let png = solidcraft_engine::capture::png(&scene, &cam, q.width, q.height)?;
    Ok(png.bytes)
}
