//! Dedicated engine thread owning the single live `Session` and `solidcraft_mcp::Server`,
//! revision tracking, SSE broadcast bus, display mesh extraction, and snapshot rendering.

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::UNIX_EPOCH;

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
    Commands { reply: Sender<Value> },
    ListFiles { reply: Sender<Result<Value, String>> },
    OpenFile { rel_path: String, reply: Sender<Result<Value, String>> },
    UploadFile { filename: String, bytes: Vec<u8>, reply: Sender<Result<Value, String>> },
    SaveFile { rel_path: Option<String>, reply: Sender<Result<Value, String>> },
    NewDesign { reply: Sender<Result<Value, String>> },
    ExportBytes { format: String, reply: Sender<Result<(String, &'static str, Vec<u8>), String>> },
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

    pub fn commands_json(&self) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::Commands { reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())
    }

    pub fn list_files(&self) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::ListFiles { reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn open_file(&self, rel_path: &str) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::OpenFile { rel_path: rel_path.to_string(), reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn upload_file(&self, filename: &str, bytes: Vec<u8>) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::UploadFile { filename: filename.to_string(), bytes, reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn save_file(&self, rel_path: Option<&str>) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::SaveFile { rel_path: rel_path.map(str::to_string), reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn new_design(&self) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::NewDesign { reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn export_bytes(&self, format: &str) -> Result<(String, &'static str, Vec<u8>), String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::ExportBytes { format: format.to_string(), reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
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

pub(crate) fn default_data_dir(input_path: Option<&str>) -> PathBuf {
    if let Some(raw) = input_path {
        let p = Path::new(raw);
        let abs = if p.is_absolute() {
            Some(p.to_path_buf())
        } else {
            std::fs::canonicalize(p).ok().or_else(|| std::env::current_dir().ok().map(|cwd| cwd.join(p)))
        };
        if let Some(parent) = abs.as_deref().and_then(Path::parent)
            && !parent.as_os_str().is_empty()
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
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

    let explicit_dir = init.dir.is_some();
    let raw_dir = init.dir.unwrap_or_else(|| default_data_dir(init.input_path.as_deref()));
    let data_dir = std::fs::canonicalize(&raw_dir).map_err(|e| format!("serve: --dir {}: {e}", raw_dir.display()))?;
    let mut scope = solidcraft_mcp::agent_scope([data_dir.clone()]).with_design(session.path.as_deref());
    if !explicit_dir {
        scope = scope.without_hidden();
    }
    let sse = Arc::new(SseBus::default());
    let (tx, rx) = mpsc::channel::<EngineJob>();

    let sse_thread = Arc::clone(&sse);
    let handle = std::thread::Builder::new()
        .name("solidcraft-serve-engine".into())
        .spawn(move || {
            run_engine_loop(session, scope, data_dir, init.mcp_options, rx, sse_thread);
        })
        .map_err(|e| format!("failed to spawn engine thread: {e}"))?;

    Ok((EngineHandle { tx, sse }, handle))
}

struct EngineState {
    headless: Rc<RefCell<Headless>>,
    mcp_server: McpServer,
    scope: PathScope,
    data_dir: PathBuf,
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

    fn bump_revision(&mut self) -> u64 {
        let prev = self.serve_revision;
        let rev = self.sync_revision();
        if rev == prev {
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

fn run_engine_loop(session: Session, scope: PathScope, data_dir: PathBuf, mcp_options: McpOptions, rx: Receiver<EngineJob>, sse: Arc<SseBus>) {
    let mut headless = Headless::new(session);
    let initial_drev = headless.session.design_revision();
    let initial_fp = (headless.session.document_id.clone(), headless.session.revision, initial_drev);
    let shared = Rc::new(RefCell::new(headless));

    let mcp_server =
        McpServer::new(Box::new(SharedHeadlessBackend(Rc::clone(&shared)))).with_path_scope(Some(scope.clone())).with_options(mcp_options);

    let mut state = EngineState {
        headless: shared,
        mcp_server,
        scope,
        data_dir,
        mcp_options,
        serve_revision: 1,
        last_fingerprint: initial_fp,
        cached_scene: None,
        sse,
    };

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
            EngineJob::Commands { reply } => {
                let val = {
                    let h = state.headless.borrow();
                    commands_json(&h.session)
                };
                let _ = reply.send(val);
            }
            EngineJob::ListFiles { reply } => {
                let res = list_files(&state.data_dir);
                let _ = reply.send(res);
            }
            EngineJob::OpenFile { rel_path, reply } => {
                let res = open_file(&mut state, &rel_path);
                let _ = reply.send(res);
            }
            EngineJob::UploadFile { filename, bytes, reply } => {
                let res = upload_file(&mut state, &filename, &bytes);
                let _ = reply.send(res);
            }
            EngineJob::SaveFile { rel_path, reply } => {
                let res = save_file(&mut state, rel_path.as_deref());
                let _ = reply.send(res);
            }
            EngineJob::NewDesign { reply } => {
                let res = new_design(&mut state);
                let _ = reply.send(res);
            }
            EngineJob::ExportBytes { format, reply } => {
                let res = export_bytes(&mut state, &format);
                let _ = reply.send(res);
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

const MAX_LIST_DEPTH: usize = 8;
const MAX_LIST_FILES: usize = 500;

struct StaticCommandEntry {
    spec: &'static solidcraft_engine::CommandSpec,
    category: String,
    input_schema: Value,
}

fn command_category(spec: &solidcraft_engine::CommandSpec) -> String {
    if !spec.tab.is_empty() && !spec.panel.is_empty() {
        format!("{} / {}", spec.tab, spec.panel)
    } else if !spec.tab.is_empty() {
        spec.tab.to_string()
    } else {
        spec.id.split('.').next().unwrap_or("general").to_string()
    }
}

fn static_command_entries() -> &'static [StaticCommandEntry] {
    static ENTRIES: std::sync::OnceLock<Vec<StaticCommandEntry>> = std::sync::OnceLock::new();
    ENTRIES.get_or_init(|| {
        solidcraft_engine::command_specs()
            .into_iter()
            .map(|spec| StaticCommandEntry {
                spec,
                category: command_category(spec),
                input_schema: spec.contract.map(|c| c.input_schema().to_value()).unwrap_or(Value::Null),
            })
            .collect()
    })
}

pub(crate) fn commands_json(s: &Session) -> Value {
    let entries = static_command_entries();
    let mut commands = Vec::with_capacity(entries.len());
    for entry in entries {
        let info = entry.spec.info(s);
        commands.push(json!({
            "id": entry.spec.id,
            "label": entry.spec.label,
            "category": entry.category,
            "tab": entry.spec.tab,
            "panel": entry.spec.panel,
            "icon": entry.spec.icon,
            "shortcut": entry.spec.shortcut,
            "description": entry.spec.params,
            "enabled": info.enabled,
            "disabled_reason": info.disabled_reason,
            "planned": entry.spec.planned,
            "input_schema": entry.input_schema,
        }));
    }
    json!({ "commands": commands })
}

fn path_to_slash_string(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn is_cad_or_design_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(ext.to_ascii_lowercase().as_str(), "sc" | "solidcraft" | "json" | "step" | "stp" | "stl" | "3mf" | "obj" | "gltf" | "glb")
}

fn strip_non_hidden_rel(root: &Path, canonical: &Path, empty_msg: &str) -> Result<String, String> {
    let rel = canonical.strip_prefix(root).map_err(|_| "forbidden: path is outside configured --dir root".to_string())?;
    if rel.as_os_str().is_empty() {
        return Err(empty_msg.to_string());
    }
    for comp in rel.components() {
        if let Component::Normal(part) = comp
            && part.to_string_lossy().starts_with('.')
        {
            return Err("forbidden: hidden files and folders are not allowed".to_string());
        }
    }
    Ok(path_to_slash_string(rel))
}

fn resolve_in_data_dir(root: &Path, raw_path: &str, must_exist: bool) -> Result<(PathBuf, String), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("path must not be empty".to_string());
    }
    if trimmed.contains('\0') {
        return Err("forbidden: path contains null byte".to_string());
    }
    if trimmed.contains('\\') {
        return Err("forbidden: backslashes are not allowed in paths".to_string());
    }
    if trimmed.split('/').any(|seg| seg == "..") {
        return Err("forbidden: path traversal (`..`) is not allowed".to_string());
    }

    let raw = Path::new(trimmed);
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        let mut clean_rel = PathBuf::new();
        for comp in raw.components() {
            match comp {
                Component::Normal(part) => {
                    let s = part.to_string_lossy();
                    if s.starts_with('.') {
                        return Err(format!("forbidden: hidden path component `{s}` is not allowed"));
                    }
                    clean_rel.push(part);
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err("forbidden: path escapes workspace root".to_string());
                }
            }
        }
        if clean_rel.as_os_str().is_empty() {
            return Err("path must name a file".to_string());
        }
        root.join(&clean_rel)
    };

    if must_exist {
        let canonical = match std::fs::canonicalize(&candidate) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if raw.is_absolute() && !candidate.starts_with(root) {
                    return Err("forbidden: path is outside configured --dir root".to_string());
                }
                return Err(format!("file not found: {trimmed}"));
            }
            Err(e) => return Err(format!("cannot access `{trimmed}`: {e}")),
        };
        if !canonical.is_file() {
            return Err(format!("`{trimmed}` is not a regular file"));
        }
        let rel_str = strip_non_hidden_rel(root, &canonical, "path must name a file, not the root directory")?;
        return Ok((canonical, rel_str));
    }

    if let Ok(meta) = std::fs::symlink_metadata(&candidate) {
        if meta.is_dir() {
            return Err(format!("`{trimmed}` is a directory"));
        }
        let canonical =
            std::fs::canonicalize(&candidate).map_err(|_| "forbidden: symlink target cannot be resolved inside --dir root".to_string())?;
        let rel_str = strip_non_hidden_rel(root, &canonical, "path must name a file")?;
        return Ok((canonical, rel_str));
    }

    let Some(file_name) = candidate.file_name() else {
        return Err("path must name a file".to_string());
    };
    if file_name.to_string_lossy().starts_with('.') {
        return Err("forbidden: hidden files are not allowed".to_string());
    }

    let mut tail: Vec<std::ffi::OsString> = vec![file_name.to_os_string()];
    let mut cursor = candidate.parent();
    let resolved_ancestor = loop {
        let Some(anc) = cursor else {
            return Err("forbidden: path is outside configured --dir root".to_string());
        };
        match std::fs::canonicalize(anc) {
            Ok(c) => break c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if std::fs::symlink_metadata(anc).is_ok() {
                    return Err("forbidden: dangling symlink in path".to_string());
                }
                let Some(name) = anc.file_name() else {
                    return Err("forbidden: path is outside configured --dir root".to_string());
                };
                let s = name.to_string_lossy();
                if s.starts_with('.') || s == ".." {
                    return Err("forbidden: invalid or hidden folder in path".to_string());
                }
                tail.push(name.to_os_string());
                cursor = anc.parent();
            }
            Err(e) => return Err(format!("cannot resolve parent directory: {e}")),
        }
    };

    let anc_rel = resolved_ancestor.strip_prefix(root).map_err(|_| "forbidden: path is outside configured --dir root".to_string())?;
    for comp in anc_rel.components() {
        if let Component::Normal(part) = comp
            && part.to_string_lossy().starts_with('.')
        {
            return Err("forbidden: hidden folders are not allowed".to_string());
        }
    }

    let mut final_rel = anc_rel.to_path_buf();
    let mut final_abs = resolved_ancestor;
    for part in tail.into_iter().rev() {
        if part.to_string_lossy().starts_with('.') {
            return Err("forbidden: hidden files and folders are not allowed".to_string());
        }
        final_abs.push(&part);
        final_rel.push(&part);
    }
    Ok((final_abs, path_to_slash_string(&final_rel)))
}

fn collect_files_in_dir(root: &Path, dir: &Path, depth: usize, out: &mut Vec<Value>) -> Result<(), String> {
    let entries_iter = std::fs::read_dir(dir).map_err(|e| format!("cannot read directory {}: {e}", dir.display()))?;
    let mut entries: Vec<std::fs::DirEntry> = entries_iter.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        if out.len() >= MAX_LIST_FILES {
            break;
        }
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let entry_path = entry.path();
        if ft.is_dir() {
            if depth < MAX_LIST_DEPTH {
                collect_files_in_dir(root, &entry_path, depth + 1, out)?;
            }
            continue;
        }
        if ft.is_symlink() {
            let Ok(canon) = std::fs::canonicalize(&entry_path) else {
                continue;
            };
            if !canon.is_file() {
                continue;
            }
            let Ok(canon_rel) = canon.strip_prefix(root) else {
                continue;
            };
            if canon_rel.components().any(|c| matches!(c, Component::Normal(p) if p.to_string_lossy().starts_with('.'))) {
                continue;
            }
        } else if !ft.is_file() {
            continue;
        }

        if !is_cad_or_design_extension(&entry_path) {
            continue;
        }
        let Ok(rel) = entry_path.strip_prefix(root) else {
            continue;
        };
        let Ok(meta) = std::fs::metadata(&entry_path) else {
            continue;
        };
        let size = meta.len();
        let modified_ms =
            meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0u64, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        out.push(json!({
            "path": path_to_slash_string(rel),
            "name": name.as_ref(),
            "size": size,
            "modified_ms": modified_ms,
        }));
    }
    Ok(())
}

fn list_files(root: &Path) -> Result<Value, String> {
    let mut files = Vec::new();
    collect_files_in_dir(root, root, 0, &mut files)?;
    Ok(json!({
        "root": root.display().to_string(),
        "files": files,
    }))
}

fn open_file(state: &mut EngineState, rel_path: &str) -> Result<Value, String> {
    let root = state.data_dir.clone();
    let (abs_path, norm_rel) = resolve_in_data_dir(&root, rel_path, true)?;
    let abs_str = abs_path.to_string_lossy().into_owned();
    let scope_now = state.current_scope();
    vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("doc.open", &json!({ "path": abs_str })).map_err(|e| e.to_string()))?;
    let rev = state.bump_revision();
    let design_name = state.headless.borrow().session.doc.name.clone();
    Ok(json!({
        "opened": norm_rel,
        "revision": rev,
        "design_name": design_name,
    }))
}

pub(crate) fn validate_upload_filename(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("`name` query parameter must be a non-empty filename".to_string());
    }
    if name.contains('\0') || name.contains('/') || name.contains('\\') {
        return Err("filename must be a basename without path separators".to_string());
    }
    if name.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("filename must not contain control characters".to_string());
    }
    if name == "." || name == ".." || name.starts_with('.') {
        return Err("hidden or relative filenames are not allowed".to_string());
    }
    let path = Path::new(name);
    let mut comps = path.components();
    if !matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) {
        return Err("filename must be a plain basename".to_string());
    }
    if path.file_stem().is_none_or(|s| s.is_empty()) {
        return Err("filename must have a non-empty stem".to_string());
    }
    if !is_cad_or_design_extension(path) {
        return Err("unsupported file extension (expected .sc, .solidcraft, .json, .step, .stp, .stl, .3mf, .obj, .gltf, or .glb)".to_string());
    }
    Ok(name.to_string())
}

fn upload_file(state: &mut EngineState, raw_name: &str, bytes: &[u8]) -> Result<Value, String> {
    static UPLOAD_SEQ: AtomicU64 = AtomicU64::new(1);

    let filename = validate_upload_filename(raw_name)?;
    if bytes.is_empty() {
        return Err("uploaded file must not be empty".to_string());
    }

    let base_dir = solidcraft_mcp::scratch_dir().unwrap_or_else(vfs::temp_dir);
    let seq = UPLOAD_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_dir = base_dir.join(format!("upload-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&temp_dir).map_err(|e| format!("failed to create upload directory: {e}"))?;
    let guard = TempDirGuard(temp_dir.clone());

    let temp_file = temp_dir.join(&filename);
    std::fs::write(&temp_file, bytes).map_err(|e| format!("failed to write uploaded file: {e}"))?;
    let temp_file_str = temp_file.to_string_lossy().into_owned();

    let scope_now = state.current_scope().with_design_folder(&temp_dir);
    vfs::scoped(Some(scope_now), || {
        state.headless.borrow_mut().session.execute("doc.open", &json!({ "path": temp_file_str })).map_err(|e| e.to_string())
    })?;

    {
        let mut h = state.headless.borrow_mut();
        // Keep the uploaded model unsaved in memory rather than pointing at the deleted temp file.
        h.session.path = None;
        h.session.disk = None;
    }

    drop(guard);

    let rev = state.bump_revision();
    let design_name = state.headless.borrow().session.doc.name.clone();
    Ok(json!({
        "opened": filename,
        "revision": rev,
        "design_name": design_name,
    }))
}

fn save_file(state: &mut EngineState, rel_path: Option<&str>) -> Result<Value, String> {
    let root = state.data_dir.clone();
    let scope_now = state.current_scope();

    let (cmd, params, norm_rel) = match rel_path {
        Some(raw) => {
            let (abs_path, norm_rel) = resolve_in_data_dir(&root, raw, false)?;
            if let Some(parent) = abs_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("cannot create parent folder: {e}"))?;
            }
            let abs_str = abs_path.to_string_lossy().into_owned();
            let same_path = state.headless.borrow().session.path.as_deref() == Some(abs_str.as_str());
            let cmd = if same_path { "file.save" } else { "file.save_as" };
            (cmd, json!({ "path": abs_str }), norm_rel)
        }
        None => {
            let current = state.headless.borrow().session.path.clone().ok_or_else(|| "the design has no file yet: provide `path`".to_string())?;
            let current_abs = if Path::new(&current).is_absolute() {
                current
            } else {
                std::fs::canonicalize(&current).map(|p| p.to_string_lossy().into_owned()).unwrap_or(current)
            };
            let (_abs_path, norm_rel) = resolve_in_data_dir(&root, &current_abs, false)?;
            ("file.save", json!({}), norm_rel)
        }
    };

    vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute(cmd, &params).map_err(|e| e.to_string()))?;
    let rev = state.sync_revision();
    Ok(json!({
        "saved": norm_rel,
        "revision": rev,
    }))
}

fn new_design(state: &mut EngineState) -> Result<Value, String> {
    let scope_now = state.current_scope();
    vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("file.new", &json!({})).map_err(|e| e.to_string()))?;
    let rev = state.bump_revision();
    let design_name = state.headless.borrow().session.doc.name.clone();
    Ok(json!({
        "revision": rev,
        "design_name": design_name,
    }))
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sanitize_download_stem(name: &str) -> String {
    let cleaned: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    let trimmed = cleaned.trim_matches(['.', '_']);
    if trimmed.is_empty() { "design".to_string() } else { trimmed.to_string() }
}

fn export_bytes(state: &mut EngineState, format: &str) -> Result<(String, &'static str, Vec<u8>), String> {
    static EXPORT_SEQ: AtomicU64 = AtomicU64::new(1);

    let normalized = format.trim().to_ascii_lowercase();
    let (ext, content_type) = match normalized.as_str() {
        "step" => ("step", "model/step"),
        "stl" => ("stl", "model/stl"),
        "3mf" => ("3mf", "model/3mf"),
        "obj" => ("obj", "model/obj"),
        other => return Err(format!("unsupported export format `{other}` (expected step, stl, 3mf, or obj)")),
    };

    let base_dir = solidcraft_mcp::scratch_dir().unwrap_or_else(vfs::temp_dir);
    let seq = EXPORT_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_dir = base_dir.join(format!("export-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&temp_dir).map_err(|e| format!("failed to create export directory: {e}"))?;
    let _guard = TempDirGuard(temp_dir.clone());

    let temp_file = temp_dir.join(format!("export.{ext}"));
    let temp_file_str = temp_file.to_string_lossy().into_owned();
    let scope_now = state.current_scope();
    vfs::scoped(Some(scope_now), || {
        state.headless.borrow_mut().session.execute("file.export", &json!({ "path": temp_file_str, "format": ext })).map_err(|e| e.to_string())
    })?;

    let bytes = std::fs::read(&temp_file).map_err(|e| format!("failed to read exported {ext} file: {e}"))?;
    let stem = sanitize_download_stem(&state.headless.borrow().session.doc.name);
    let filename = format!("{stem}.{ext}");
    Ok((filename, content_type, bytes))
}
