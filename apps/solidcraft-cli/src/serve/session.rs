//! Dedicated engine thread owning the single live `Session` and `solidcraft_mcp::Server`,
//! revision tracking, SSE broadcast bus, display mesh extraction, and snapshot rendering.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::construct::{ConstructGeom, DatumItem};
use solidcraft_engine::doc::{Document, IDENTITY, Mat, apply_point, joints, mat_inverse, mat_mul};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::io::vfs::{self, PathScope};
use solidcraft_engine::kernel::api::{Plane, Vec2, Vec3};
use solidcraft_engine::schema::ParamCheck;
use solidcraft_engine::sketch::CurveKind;
use solidcraft_engine::view::{self, Guides};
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
    Drag { request: Value, reply: Sender<Result<Value, String>> },
    Pick { request: Value, reply: Sender<Result<Value, String>> },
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

    pub fn drag(&self, request: Value) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::Drag { request, reply }).map_err(|_| "engine thread stopped".to_string())?;
        rx.recv().map_err(|_| "engine thread dropped reply".to_string())?
    }

    pub fn pick(&self, request: Value) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(EngineJob::Pick { request, reply }).map_err(|_| "engine thread stopped".to_string())?;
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

#[derive(PartialEq, Eq)]
struct SessionFingerprint {
    doc_id: String,
    revision: u64,
    design_revision: u64,
    active_component: u64,
    active_occurrence_path: Option<Vec<u64>>,
}

fn session_fingerprint(h: &mut Headless) -> SessionFingerprint {
    let design_revision = h.session.design_revision();
    SessionFingerprint {
        doc_id: h.session.document_id.clone(),
        revision: h.session.revision,
        design_revision,
        active_component: h.session.active_component,
        active_occurrence_path: h.session.active_occurrence_path.clone(),
    }
}

struct EngineState {
    headless: Rc<RefCell<Headless>>,
    mcp_server: McpServer,
    scope: PathScope,
    data_dir: PathBuf,
    mcp_options: McpOptions,
    serve_revision: u64,
    last_fingerprint: SessionFingerprint,
    cached_scene: Option<(u64, Arc<Vec<u8>>)>,
    sse: Arc<SseBus>,
    active_drag: Option<ActiveDrag>,
}

impl EngineState {
    fn sync_revision(&mut self) -> u64 {
        let next = {
            let mut h = self.headless.borrow_mut();
            session_fingerprint(&mut h)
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
    let initial_fp = session_fingerprint(&mut headless);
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
        active_drag: None,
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
                state.active_drag = None;
                let scope_now = state.current_scope();
                let res = vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute(&command, &params).map_err(|e| e.to_string()));
                let rev = state.sync_revision();
                let _ = reply.send(res.map(|val| (val, rev)));
            }
            EngineJob::Drag { request, reply } => {
                let res = handle_drag(&mut state, &request);
                let _ = reply.send(res);
            }
            EngineJob::Pick { request, reply } => {
                let res = handle_pick(&mut state, &request);
                let _ = reply.send(res);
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

#[derive(Default)]
struct BrowserNode {
    id: String,
    kind: &'static str,
    label: String,
    icon: &'static str,
    visible: Option<bool>,
    vis_key: Option<String>,
    color: Option<[u8; 3]>,
    opacity: Option<f32>,
    suppressed: bool,
    error: Option<String>,
    badge: Option<String>,
    component_id: Option<u64>,
    active: Option<bool>,
    inactive_dimmed: bool,
    default_open: bool,
    children: Vec<Value>,
}

impl BrowserNode {
    fn into_json(self) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "label": self.label,
            "icon": self.icon,
            "visible": self.visible,
            "vis_key": self.vis_key,
            "color": self.color,
            "opacity": self.opacity,
            "suppressed": self.suppressed,
            "error": self.error,
            "badge": self.badge,
            "component_id": self.component_id,
            "active": self.active,
            "inactive_dimmed": self.inactive_dimmed,
            "default_open": self.default_open,
            "children": self.children,
        })
    }
}

fn occurrence_key(path: &[u64]) -> String {
    use std::fmt::Write;
    let mut key = String::from("o:");
    for (i, id) in path.iter().enumerate() {
        if i != 0 {
            key.push('/');
        }
        let _ = write!(key, "{id}");
    }
    key
}

fn occurrence_vis_key(path: &[u64]) -> String {
    use std::fmt::Write;
    let mut key = String::new();
    for (i, id) in path.iter().enumerate() {
        if i != 0 {
            key.push('/');
        }
        let _ = write!(key, "{id}");
    }
    key
}

fn format_param_badge(val: Option<f64>, expr: &str) -> Option<String> {
    if let Some(v) = val {
        let s = format!("{v:.4}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" || trimmed.is_empty() { Some("0".to_string()) } else { Some(trimmed.to_string()) }
    } else if !expr.is_empty() {
        Some(expr.to_string())
    } else {
        None
    }
}

fn feature_icon(kind: &solidcraft_engine::doc::FeatureKind) -> &'static str {
    use solidcraft_engine::doc::FeatureKind;
    match kind {
        FeatureKind::Sketch { .. } => "sketch",
        FeatureKind::Extrude { .. } | FeatureKind::SurfaceExtrude { .. } => "extrude",
        FeatureKind::Revolve { .. } | FeatureKind::SurfaceRevolve { .. } => "revolve",
        FeatureKind::Fillet { .. } | FeatureKind::SurfaceFillet { .. } => "fillet",
        FeatureKind::Chamfer { .. } | FeatureKind::SurfaceChamfer { .. } => "chamfer",
        FeatureKind::Box { .. } => "box",
        FeatureKind::Cylinder { .. } => "cylinder",
        FeatureKind::Sphere { .. } => "sphere",
        FeatureKind::ConstructionPlane { .. } => "plane",
        FeatureKind::ConstructionAxis { .. } => "axis",
        FeatureKind::ConstructionPoint { .. } => "point",
        FeatureKind::Import { .. } | FeatureKind::MeshImport { .. } | FeatureKind::MeshConvert { .. } => "import",
        _ => "feature",
    }
}

fn joint_kind_label(kind: solidcraft_engine::doc::joints::JointKind) -> &'static str {
    use solidcraft_engine::doc::joints::JointKind;
    match kind {
        JointKind::Rigid => "Rigid",
        JointKind::Revolute => "Revolute",
        JointKind::Slider => "Slider",
        JointKind::Cylindrical => "Cylindrical",
        JointKind::PinSlot => "Pin-Slot",
        JointKind::Planar => "Planar",
        JointKind::Ball => "Ball",
        JointKind::Parallel => "Parallel",
        JointKind::Perpendicular => "Perpendicular",
        JointKind::Angle => "Angle",
        JointKind::PointOnPlane => "Point on Plane",
        JointKind::PointOnLine => "Point on Line",
        JointKind::LineOnPlane => "Line on Plane",
    }
}

struct BrowserTreeCtx<'a> {
    session: &'a Session,
    model_state: &'a solidcraft_engine::doc::ModelState,
    world_names: solidcraft_engine::doc::WorldNames<'a>,
    world_body_map: std::collections::HashMap<&'a str, &'a solidcraft_engine::doc::ModelBody>,
    comp_bodies: std::collections::HashMap<u64, Vec<usize>>,
    comp_sketches: std::collections::HashMap<u64, Vec<usize>>,
    comp_planes: std::collections::HashMap<u64, Vec<usize>>,
    comp_features: std::collections::HashMap<u64, Vec<usize>>,
    feature_errors: std::collections::HashMap<u64, String>,
    occ_by_id: std::collections::HashMap<u64, &'a solidcraft_engine::doc::Occurrence>,
    occ_children: std::collections::HashMap<u64, Vec<u64>>,
    first_comp_seen: std::collections::HashSet<u64>,
    scheduled_placements: usize,
}

impl<'a> BrowserTreeCtx<'a> {
    fn new(session: &'a Session, world: &'a solidcraft_engine::doc::ModelState, model_state: &'a solidcraft_engine::doc::ModelState) -> Self {
        use solidcraft_engine::doc::{FeatureKind, WorldNames};
        use std::collections::{HashMap, HashSet};

        let world_names = WorldNames::new(&session.doc, model_state);
        let mut world_body_map = HashMap::with_capacity(world.bodies.len());
        for body in &world.bodies {
            world_body_map.insert(body.name.as_str(), body);
        }

        let mut comp_bodies: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, comp) in session.doc.model_body_components(model_state).into_iter().enumerate() {
            comp_bodies.entry(comp).or_default().push(i);
        }

        let mut comp_sketches: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut comp_planes: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut comp_features: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, feature) in session.doc.features.iter().enumerate() {
            if !matches!(feature.kind, FeatureKind::Sketch { .. }) {
                comp_features.entry(feature.component).or_default().push(i);
            }
            if session.doc.marker.is_some_and(|marker| i >= marker) {
                continue;
            }
            match feature.kind {
                FeatureKind::Sketch { .. } => comp_sketches.entry(feature.component).or_default().push(i),
                _ if feature.kind.is_construction() => comp_planes.entry(feature.component).or_default().push(i),
                _ => {}
            }
        }

        let mut feature_errors = HashMap::new();
        for r in &session.model.results {
            if let Some(err) = &r.error {
                feature_errors.insert(r.id, err.clone());
            }
        }

        let mut occ_by_id = HashMap::new();
        let mut occ_children: HashMap<u64, Vec<u64>> = HashMap::new();
        for occ in session.doc.active_occurrences() {
            occ_by_id.entry(occ.id).or_insert(occ);
            occ_children.entry(occ.parent).or_default().push(occ.id);
        }
        for (parent, ids) in &mut occ_children {
            session.doc.sort_placements(*parent, ids);
        }

        Self {
            session,
            model_state,
            world_names,
            world_body_map,
            comp_bodies,
            comp_sketches,
            comp_planes,
            comp_features,
            feature_errors,
            occ_by_id,
            occ_children,
            first_comp_seen: HashSet::new(),
            scheduled_placements: 0,
        }
    }

    fn build_folder_children(&self, comp: u64, path: Option<&[u64]>, folder: &str) -> Vec<Value> {
        use solidcraft_engine::doc::{BrowserEntry, FeatureKind, MAX_GROUP_NESTING};
        use std::collections::HashMap;

        let prefix = path.map_or_else(|| format!("c{comp}"), occurrence_key);
        let mut items: Vec<(String, Value)> = Vec::new();
        match folder {
            "bodies" => {
                if let Some(indices) = self.comp_bodies.get(&comp) {
                    for &i in indices {
                        let Some(b) = self.model_state.bodies.get(i) else { continue };
                        if self.session.body_removed_later(&b.name) {
                            continue;
                        }
                        let world_name = match path {
                            Some(p) if !p.is_empty() => self.world_names.name(&b.name, comp, p),
                            _ => b.name.clone(),
                        };
                        let wb = self.world_body_map.get(world_name.as_str()).copied().unwrap_or(b);
                        let color = body_color(self.session, wb);
                        let opacity = (self.session.doc.model_body_opacity(wb) * self.session.display_opacity(&world_name)) as f32;
                        let visible = self.session.body_visible(&world_name);
                        let icon = if b.body.is_mesh() {
                            "mesh_body"
                        } else if b.is_surface() {
                            "surface"
                        } else {
                            "body"
                        };
                        let node = BrowserNode {
                            id: format!("b:{world_name}"),
                            kind: "body",
                            label: b.name.clone(),
                            icon,
                            visible: Some(visible),
                            vis_key: Some(world_name),
                            color: Some(color),
                            opacity: Some(opacity),
                            ..Default::default()
                        }
                        .into_json();
                        items.push((b.name.clone(), node));
                    }
                }
            }
            "sketches" => {
                if let Some(indices) = self.comp_sketches.get(&comp) {
                    for &i in indices {
                        let Some(f) = self.session.doc.features.get(i) else { continue };
                        let visible = !self.session.visibility.hidden_sketches.contains(&f.id)
                            && (self.session.visibility.shown_sketches.contains(&f.id)
                                || !solidcraft_engine::view::sketch_consumed(self.session, f.id));
                        let error = self.feature_errors.get(&f.id).cloned();
                        let id = if path.is_some() { format!("{prefix}/s:{}", f.id) } else { format!("s:{}", f.id) };
                        let node = BrowserNode {
                            id,
                            kind: "sketch",
                            label: f.name.clone(),
                            icon: "sketch",
                            visible: Some(visible),
                            vis_key: Some(f.id.to_string()),
                            suppressed: f.suppressed,
                            error,
                            ..Default::default()
                        }
                        .into_json();
                        items.push((f.id.to_string(), node));
                    }
                }
            }
            _ => {
                if let Some(indices) = self.comp_planes.get(&comp) {
                    for &i in indices {
                        let Some(f) = self.session.doc.features.get(i) else { continue };
                        let visible = !self.session.visibility.hidden_origin.contains(&f.name);
                        let error = self.feature_errors.get(&f.id).cloned();
                        let id = if path.is_some() { format!("{prefix}/p:{}", f.id) } else { format!("p:{}", f.id) };
                        let icon = match f.kind {
                            FeatureKind::ConstructionAxis { .. } => "axis",
                            FeatureKind::ConstructionPoint { .. } => "point",
                            _ => "plane",
                        };
                        let node = BrowserNode {
                            id,
                            kind: "construction",
                            label: f.name.clone(),
                            icon,
                            visible: Some(visible),
                            vis_key: Some(f.id.to_string()),
                            suppressed: f.suppressed,
                            error,
                            ..Default::default()
                        }
                        .into_json();
                        items.push((f.id.to_string(), node));
                    }
                }
            }
        }

        let grouped = self.session.doc.browser_groups.iter().any(|g| g.component == comp && g.folder == folder);
        if items.is_empty() && !grouped {
            return Vec::new();
        }
        if !grouped && !self.session.doc.browser_order.contains_key(&format!("{comp}/{folder}")) {
            return items.into_iter().map(|(_, n)| n).collect();
        }

        let mut index: HashMap<String, usize> = HashMap::with_capacity(items.len());
        for (i, (k, _)) in items.iter().enumerate() {
            index.entry(k.clone()).or_insert(i);
        }
        let mut pool: Vec<Option<Value>> = items.into_iter().map(|(_, v)| Some(v)).collect();
        let mut take = |key: &str| index.get(key).and_then(|i| pool[*i].take());

        fn build_group(
            session: &Session,
            comp: u64,
            folder: &str,
            prefix: &str,
            group_id: u64,
            left: usize,
            take: &mut dyn FnMut(&str) -> Option<Value>,
        ) -> Option<Value> {
            let g = session.doc.browser_group(group_id)?;
            let mut children = Vec::new();
            for e in session.doc.ordered_entries(comp, folder, Some(group_id)) {
                match e {
                    BrowserEntry::Item(k) => {
                        if let Some(node) = take(&k) {
                            children.push(node);
                        }
                    }
                    BrowserEntry::Group(child_id) if left > 0 => {
                        if let Some(child_group) = build_group(session, comp, folder, prefix, child_id, left - 1, take) {
                            children.push(child_group);
                        }
                    }
                    BrowserEntry::Group(_) => {}
                }
            }
            let key = format!("{prefix}/g{group_id}");
            let visible = !session.folder_hidden(&key);
            Some(
                BrowserNode {
                    id: key.clone(),
                    kind: "group",
                    label: g.name.clone(),
                    icon: "folder",
                    visible: Some(visible),
                    vis_key: Some(key),
                    default_open: true,
                    children,
                    ..Default::default()
                }
                .into_json(),
            )
        }

        let order = self.session.doc.ordered_entries(comp, folder, None);
        let mut groups: HashMap<u64, Value> = HashMap::new();
        for e in &order {
            if let BrowserEntry::Group(id) = e
                && let Some(group_node) = build_group(self.session, comp, folder, &prefix, *id, MAX_GROUP_NESTING, &mut take)
            {
                groups.insert(*id, group_node);
            }
        }

        let mut out = Vec::new();
        for e in order {
            match e {
                BrowserEntry::Group(id) => {
                    if let Some(node) = groups.remove(&id) {
                        out.push(node);
                    }
                }
                BrowserEntry::Item(k) => {
                    if let Some(node) = take(&k) {
                        out.push(node);
                    }
                }
            }
        }
        out.extend(pool.into_iter().flatten());
        out
    }

    fn build_folder_node(&self, comp: u64, path: Option<&[u64]>, folder: &str, label: &str, default_open: bool, children: Vec<Value>) -> Value {
        let prefix = path.map_or_else(|| format!("c{comp}"), occurrence_key);
        let key = format!("{prefix}/{folder}");
        let visible = !self.session.folder_hidden(&key);
        BrowserNode {
            id: key.clone(),
            kind: "folder",
            label: label.to_string(),
            icon: "folder",
            visible: Some(visible),
            vis_key: Some(key),
            default_open,
            children,
            ..Default::default()
        }
        .into_json()
    }

    fn build_features_folder_node(&self, comp: u64, path: Option<&[u64]>, always_show: bool) -> Option<Value> {
        let prefix = path.map_or_else(|| format!("c{comp}"), occurrence_key);
        let mut children = Vec::new();
        if let Some(indices) = self.comp_features.get(&comp) {
            for &i in indices {
                let Some(f) = self.session.doc.features.get(i) else { continue };
                let error = self.feature_errors.get(&f.id).cloned();
                let id = if path.is_some() { format!("{prefix}/feature:{}", f.id) } else { format!("feature:{}", f.id) };
                children.push(
                    BrowserNode {
                        id,
                        kind: "feature",
                        label: f.name.clone(),
                        icon: feature_icon(&f.kind),
                        suppressed: f.suppressed,
                        error,
                        badge: Some(f.kind.type_name().to_string()),
                        ..Default::default()
                    }
                    .into_json(),
                );
            }
        }
        if children.is_empty() && !always_show {
            return None;
        }
        Some(
            BrowserNode {
                id: format!("{prefix}/features"),
                kind: "folder",
                label: "Features".to_string(),
                icon: "folder",
                default_open: false,
                children,
                ..Default::default()
            }
            .into_json(),
        )
    }

    fn build_occurrence_joints_node(&self, occ_id: u64, prefix: &str) -> Option<Value> {
        let joints_children: Vec<Value> = self
            .session
            .doc
            .assembly
            .joints
            .iter()
            .filter(|j| j.a.occurrence == occ_id || j.b.occurrence == occ_id)
            .map(|j| {
                BrowserNode {
                    id: format!("{prefix}/joint:{}", j.id),
                    kind: "joint",
                    label: j.name.clone(),
                    icon: "joint",
                    visible: Some(self.session.joint_visible(j.id)),
                    vis_key: Some(j.id.to_string()),
                    suppressed: j.suppressed,
                    badge: Some(joint_kind_label(j.kind).to_string()),
                    ..Default::default()
                }
                .into_json()
            })
            .collect();
        if joints_children.is_empty() {
            return None;
        }
        Some(
            BrowserNode {
                id: format!("{prefix}/joints"),
                kind: "folder",
                label: "Joints".to_string(),
                icon: "folder",
                default_open: false,
                children: joints_children,
                ..Default::default()
            }
            .into_json(),
        )
    }

    fn build_origin_node(&self, path: &[u64]) -> Value {
        let component = !path.is_empty();
        let folder_key = if component { solidcraft_engine::origins::folder(path) } else { "origin".to_string() };
        let visible = if component {
            !self.session.folder_hidden(&folder_key)
        } else {
            self.session.visibility.origin_hidden != Some(true)
                && solidcraft_engine::origins::ITEMS.iter().any(|k| !self.session.visibility.hidden_origin.iter().any(|h| h == k))
        };

        let mut children = Vec::with_capacity(solidcraft_engine::origins::ITEMS.len());
        for k in solidcraft_engine::origins::ITEMS {
            let item_key = if component { solidcraft_engine::origins::key(path, k) } else { k.to_string() };
            let item_id = if component { item_key.clone() } else { format!("origin:{k}") };
            let icon = match k {
                "O" => "point",
                "X" | "Y" | "Z" => "axis",
                _ => "plane",
            };
            let item_visible = !self.session.visibility.hidden_origin.iter().any(|h| h == &item_key);
            children.push(
                BrowserNode {
                    id: item_id,
                    kind: "origin_item",
                    label: k.to_string(),
                    icon,
                    visible: Some(item_visible),
                    vis_key: Some(item_key),
                    ..Default::default()
                }
                .into_json(),
            );
        }

        BrowserNode {
            id: folder_key.clone(),
            kind: "origin",
            label: "Origin".to_string(),
            icon: "origin",
            visible: Some(visible),
            vis_key: Some(folder_key),
            default_open: false,
            children,
            ..Default::default()
        }
        .into_json()
    }

    fn build_occurrence_nodes(&mut self, parent_comp: u64, parent_path: &[u64]) -> Vec<Value> {
        if parent_path.len() >= solidcraft_engine::doc::MAX_PLACEMENT_DEPTH {
            return Vec::new();
        }
        let Some(child_ids) = self.occ_children.get(&parent_comp).cloned() else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for occ_id in child_ids {
            if self.scheduled_placements >= solidcraft_engine::doc::MAX_PLACEMENTS {
                break;
            }
            if parent_path.contains(&occ_id) {
                continue;
            }
            let Some(occ) = self.occ_by_id.get(&occ_id).copied() else {
                continue;
            };
            self.scheduled_placements += 1;

            let mut path = Vec::with_capacity(parent_path.len() + 1);
            path.extend_from_slice(parent_path);
            path.push(occ_id);

            let key = occurrence_key(&path);
            let vis_key = occurrence_vis_key(&path);
            let visible = !self.session.occurrence_hidden(&path);
            let enabled = self.session.occurrence_enabled(&path);

            let mut children = Vec::new();
            // 1. Origin
            children.push(self.build_origin_node(&path));

            // 2. Bodies (single-body folder folding matches desktop `bodies_folded`)
            let bodies = self.build_folder_children(occ.component, Some(&path), "bodies");
            let has_body_groups = self.session.doc.browser_groups.iter().any(|g| g.component == occ.component && g.folder == "bodies");
            let bodies_folder_key = format!("{key}/bodies");
            let bodies_folded = occ.component != 0 && bodies.len() == 1 && !has_body_groups && !self.session.folder_hidden(&bodies_folder_key);
            if bodies_folded {
                children.extend(bodies);
            } else if !bodies.is_empty() || has_body_groups {
                children.push(self.build_folder_node(occ.component, Some(&path), "bodies", "Bodies", true, bodies));
            }

            // 3. Sketches
            let sketches = self.build_folder_children(occ.component, Some(&path), "sketches");
            if !sketches.is_empty() || self.session.doc.browser_groups.iter().any(|g| g.component == occ.component && g.folder == "sketches") {
                children.push(self.build_folder_node(occ.component, Some(&path), "sketches", "Sketches", false, sketches));
            }

            // 4. Construction
            let construction = self.build_folder_children(occ.component, Some(&path), "construction");
            if !construction.is_empty() || self.session.doc.browser_groups.iter().any(|g| g.component == occ.component && g.folder == "construction")
            {
                children.push(self.build_folder_node(occ.component, Some(&path), "construction", "Construction", false, construction));
            }

            // 5. Features
            if let Some(features_node) = self.build_features_folder_node(occ.component, Some(&path), false) {
                children.push(features_node);
            }

            // 6. Joints
            if let Some(joints_node) = self.build_occurrence_joints_node(occ_id, &key) {
                children.push(joints_node);
            }

            // 7. Nested Occurrences
            children.extend(self.build_occurrence_nodes(occ.component, &path));

            let badge = if !enabled {
                Some("Disabled".to_string())
            } else if occ.grounded {
                Some("Grounded".to_string())
            } else {
                None
            };

            let first_placement = self.first_comp_seen.insert(occ.component);
            let active = self.session.active_occurrence_path.as_deref() == Some(path.as_slice())
                || (self.session.active_occurrence_path.is_none() && self.session.active_component == occ.component && first_placement);
            let inactive_dimmed = if self.session.active_component == 0 {
                false
            } else if let Some(active_path) = &self.session.active_occurrence_path {
                !path.starts_with(active_path.as_slice())
            } else {
                !self.session.doc.component_within(occ.component, self.session.active_component)
            };

            out.push(
                BrowserNode {
                    id: key,
                    kind: "component",
                    label: occ.name.clone(),
                    icon: "component",
                    visible: Some(visible),
                    vis_key: Some(vis_key),
                    badge,
                    component_id: Some(occ.component),
                    active: Some(active),
                    inactive_dimmed,
                    default_open: false,
                    children,
                    ..Default::default()
                }
                .into_json(),
            );
        }
        out
    }
}

fn build_browser_tree(s: &Session, world: &solidcraft_engine::doc::ModelState, param_entries: &[(&str, &str, Option<f64>)]) -> Value {
    let model_state = s.model.state();
    let mut ctx = BrowserTreeCtx::new(s, world, &model_state);
    let mut root_children = Vec::new();

    // 1. Document Settings (Units + Parameters)
    let mut settings_children = Vec::with_capacity(1 + param_entries.len());
    settings_children.push(
        BrowserNode { id: "units".to_string(), kind: "settings", label: format!("Units: {}", s.doc.units), icon: "settings", ..Default::default() }
            .into_json(),
    );
    for &(name, expr, val) in param_entries {
        settings_children.push(
            BrowserNode {
                id: format!("param:{name}"),
                kind: "param",
                label: name.to_string(),
                icon: "params",
                vis_key: Some(expr.to_string()),
                badge: format_param_badge(val, expr),
                ..Default::default()
            }
            .into_json(),
        );
    }
    root_children.push(
        BrowserNode {
            id: "docsettings".to_string(),
            kind: "settings",
            label: "Document Settings".to_string(),
            icon: "settings",
            default_open: false,
            children: settings_children,
            ..Default::default()
        }
        .into_json(),
    );

    // 2. Named Views (TOP, FRONT, RIGHT, ISO + doc.named_views)
    let mut view_children = Vec::with_capacity(4 + s.doc.named_views.len());
    for (label, view_key) in [("TOP", "top"), ("FRONT", "front"), ("RIGHT", "right"), ("ISO", "iso")] {
        view_children.push(
            BrowserNode {
                id: format!("stdview:{view_key}"),
                kind: "view",
                label: label.to_string(),
                icon: "view",
                vis_key: Some(view_key.to_string()),
                ..Default::default()
            }
            .into_json(),
        );
    }
    for nv in &s.doc.named_views {
        view_children.push(
            BrowserNode {
                id: format!("view:{}", nv.name),
                kind: "view",
                label: nv.name.clone(),
                icon: "perspective",
                vis_key: Some(nv.name.clone()),
                ..Default::default()
            }
            .into_json(),
        );
    }
    root_children.push(
        BrowserNode {
            id: "namedviews".to_string(),
            kind: "views",
            label: "Named Views".to_string(),
            icon: "folder",
            default_open: false,
            children: view_children,
            ..Default::default()
        }
        .into_json(),
    );

    // 3. Origin
    root_children.push(ctx.build_origin_node(&[]));

    // 4. Bodies (root component 0)
    let root_bodies = ctx.build_folder_children(0, None, "bodies");
    root_children.push(ctx.build_folder_node(0, None, "bodies", "Bodies", true, root_bodies));

    // 5. Sketches (root component 0)
    let root_sketches = ctx.build_folder_children(0, None, "sketches");
    let sketches_open = !root_sketches.is_empty();
    root_children.push(ctx.build_folder_node(0, None, "sketches", "Sketches", sketches_open, root_sketches));

    // 6. Construction (root component 0, omitted if empty)
    let root_construction = ctx.build_folder_children(0, None, "construction");
    if !root_construction.is_empty() || s.doc.browser_groups.iter().any(|g| g.component == 0 && g.folder == "construction") {
        root_children.push(ctx.build_folder_node(0, None, "construction", "Construction", false, root_construction));
    }

    // 7. Features (closed by default; primary History lives in the bottom timeline bar)
    if let Some(features_node) = ctx.build_features_folder_node(0, None, true) {
        root_children.push(features_node);
    }

    // 8. Joints (omitted if empty)
    if !s.doc.assembly.joints.is_empty() {
        let joints_children: Vec<Value> = s
            .doc
            .assembly
            .joints
            .iter()
            .map(|j| {
                BrowserNode {
                    id: format!("joint:{}", j.id),
                    kind: "joint",
                    label: j.name.clone(),
                    icon: "joint",
                    visible: Some(s.joint_visible(j.id)),
                    vis_key: Some(j.id.to_string()),
                    suppressed: j.suppressed,
                    badge: Some(joint_kind_label(j.kind).to_string()),
                    ..Default::default()
                }
                .into_json()
            })
            .collect();
        let joints_visible = !s.folder_hidden("c0/joints");
        root_children.push(
            BrowserNode {
                id: "c0/joints".to_string(),
                kind: "folder",
                label: "Joints".to_string(),
                icon: "folder",
                visible: Some(joints_visible),
                vis_key: Some("c0/joints".to_string()),
                default_open: false,
                children: joints_children,
                ..Default::default()
            }
            .into_json(),
        );
    }

    // 9. Sub-components / Occurrences (sorted via doc.sort_placements, closed by default)
    root_children.extend(ctx.build_occurrence_nodes(0, &[]));

    let root_label = if s.doc.name.is_empty() { "Untitled".to_string() } else { s.doc.name.clone() };
    BrowserNode {
        id: "c0".to_string(),
        kind: "root",
        label: root_label,
        icon: "component",
        visible: None,
        component_id: Some(0),
        active: Some(s.active_component == 0),
        inactive_dimmed: s.active_component != 0,
        default_open: true,
        children: root_children,
        ..Default::default()
    }
    .into_json()
}

fn active_body_name_set(s: &Session) -> Option<std::collections::HashSet<String>> {
    s.active_occurrence_path.as_deref().and_then(|p| s.occurrence_bodies(p, true).ok()).map(|names| names.into_iter().collect())
}

fn is_body_faded(s: &Session, body: &solidcraft_engine::doc::ModelBody, active_names: &Option<std::collections::HashSet<String>>) -> bool {
    if s.body_disabled(&body.name) {
        return true;
    }
    if let Some(names) = active_names {
        !names.contains(&body.name)
    } else {
        s.active_component != 0 && !s.doc.component_within(body.component, s.active_component)
    }
}

fn body_owning_feature(s: &Session, body: &solidcraft_engine::doc::ModelBody) -> Option<(String, String)> {
    if let Some(f) = s.doc.feature(body.feature) {
        return Some((f.id.to_string(), f.name.clone()));
    }
    if let Some(link) = s.doc.links.get(&body.component)
        && let Some(f) = s.doc.feature(link.feature)
    {
        return Some((f.id.to_string(), f.name.clone()));
    }
    None
}

fn build_state_json(s: &Session, revision: u64, auth_required: bool, agent: Value) -> Result<Value, String> {
    let world = s.world_state().map_err(|e| e.to_string())?;
    let active_names = active_body_name_set(s);
    let mut bodies = Vec::with_capacity(world.bodies.len());
    for body in &world.bodies {
        let visible = s.body_visible(&body.name);
        let faded = is_body_faded(s, body, &active_names);
        let color = body_color(s, body);
        let opacity = (s.doc.model_body_opacity(body) * s.display_opacity(&body.name)) as f32;
        let bounds = bounds_json(body.mesh_bounds());
        let owner_feature = body_owning_feature(s, body);
        bodies.push(json!({
            "name": body.name,
            "component_id": body.component,
            "feature_id": owner_feature.as_ref().map(|(id, _)| id.as_str()),
            "feature_name": owner_feature.as_ref().map(|(_, name)| name.as_str()),
            "visible": visible,
            "faded": faded,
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
            "icon": feature_icon(&f.kind),
            "component_id": f.component,
            "suppressed": f.suppressed,
            "error": error,
        }));
    }

    let (vals, _) = s.doc.param_values();
    let mut parameters = Vec::with_capacity(s.doc.params.len());
    let mut param_entries = Vec::with_capacity(s.doc.params.len());
    for p in &s.doc.params {
        let value = vals.get(&p.name).map(|v| v.v).filter(|v| v.is_finite());
        parameters.push(json!({
            "name": p.name,
            "expr": p.expr,
            "value": value,
        }));
        param_entries.push((p.name.as_str(), p.expr.as_str(), value));
    }

    let named_views: Vec<Value> = s
        .doc
        .named_views
        .iter()
        .map(|nv| {
            json!({
                "name": nv.name,
                "target": [nv.target.x, nv.target.y, nv.target.z],
                "yaw": nv.yaw,
                "pitch": nv.pitch,
                "distance": nv.distance,
                "fov": nv.fov,
            })
        })
        .collect();

    let browser_tree = build_browser_tree(s, &world, &param_entries);
    let isolated = s.visibility.before_isolate.is_some();

    Ok(json!({
        "revision": revision,
        "design_name": s.doc.name,
        "auth_required": auth_required,
        "active_component": s.active_component,
        "isolated": isolated,
        "agent": agent,
        "bodies": bodies,
        "features": features,
        "parameters": parameters,
        "named_views": named_views,
        "browser_tree": browser_tree,
    }))
}

struct SceneSketchCurve {
    id: String,
    kind: &'static str,
    construction: bool,
    color: [u8; 3],
    points: Vec<Vec3>,
}

struct SceneSketchPoint {
    id: String,
    point: Vec3,
}

struct SceneSketch {
    feature_id: u64,
    name: String,
    node_id: String,
    visible: bool,
    active: bool,
    curves: Vec<SceneSketchCurve>,
    points: Vec<SceneSketchPoint>,
}

enum SceneConstructionDetail {
    Plane { normal: Vec3, u: Vec3, v: Vec3, size: f64, quad: [Vec3; 4] },
    Axis { dir: Vec3, endpoints: [Vec3; 2] },
    Point,
}

struct SceneConstructionItem {
    feature_id: u64,
    name: String,
    node_id: String,
    kind: &'static str,
    visible: bool,
    origin: Vec3,
    detail: SceneConstructionDetail,
}

enum SceneOriginDetail {
    Point,
    Axis { dir: Vec3, endpoints: [Vec3; 2], color: [u8; 3] },
    Plane { normal: Vec3, u: Vec3, v: Vec3, size: f64, quad: [Vec3; 4] },
}

struct SceneOriginItem {
    name: String,
    label: String,
    node_id: String,
    select_name: String,
    kind: &'static str,
    visible: bool,
    origin: Vec3,
    detail: SceneOriginDetail,
}

struct SceneJointItem {
    id: u64,
    name: String,
    kind: &'static str,
    visible: bool,
    node_id: String,
    origin: Vec3,
    axis: Vec3,
}

fn vec3_f32(v: Vec3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}

fn vec3_f64(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn flatten_points_f32(pts: &[Vec3]) -> Vec<f32> {
    let mut out = Vec::with_capacity(pts.len() * 3);
    for p in pts {
        out.push(p.x as f32);
        out.push(p.y as f32);
        out.push(p.z as f32);
    }
    out
}

fn feature_browser_node_id(s: &Session, feature_id: u64, prefix: char) -> String {
    let comp = s.doc.feature(feature_id).map_or(0, |f| f.component);
    if comp == 0 {
        format!("{prefix}:{feature_id}")
    } else {
        let path = s.feature_path(comp);
        if path.is_empty() { format!("{prefix}:{feature_id}") } else { format!("{}/{prefix}:{feature_id}", occurrence_key(&path)) }
    }
}

fn sketch_curve_kind_label(kind: &CurveKind) -> &'static str {
    match kind {
        CurveKind::Line { .. } => "line",
        CurveKind::Circle { .. } => "circle",
        CurveKind::Arc { .. } => "arc",
        CurveKind::Ellipse { .. } => "ellipse",
        CurveKind::Spline { .. } => "spline",
        CurveKind::Conic { .. } => "conic",
    }
}

fn origin_size_for_session(s: &Session) -> f64 {
    let half_h = view::home_camera(s).map(|c| c.half_height()).unwrap_or(45.0);
    (half_h * 2.0 * 0.075).max(3.0)
}

fn extract_scene_sketches(s: &Session, world: &solidcraft_engine::doc::ModelState) -> Vec<SceneSketch> {
    // Dark-background readable SolidCraft sketch palette colors.
    const COL_SKETCH: [u8; 3] = [88, 162, 255];
    const COL_DONE: [u8; 3] = [180, 212, 248];
    const COL_CONSTRUCTION: [u8; 3] = [235, 148, 56];
    const COL_CENTERLINE: [u8; 3] = [224, 130, 72];
    const COL_LOCKED: [u8; 3] = [88, 206, 118];
    const COL_PROJECTED: [u8; 3] = [182, 108, 232];
    const COL_LOST: [u8; 3] = [226, 78, 108];

    let mut out = Vec::with_capacity(world.sketches.len());
    for ss in &world.sketches {
        let active = s.active_sketch == Some(ss.feature) || s.feature_edit_sketch == Some(ss.feature);
        let visible = view::sketch_shown(s, ss.feature);
        let name = s.doc.feature(ss.feature).map(|f| f.name.clone()).unwrap_or_else(|| format!("Sketch {}", ss.feature));
        let node_id = feature_browser_node_id(s, ss.feature, 's');

        let mut curves = Vec::new();
        for (i, c) in ss.sketch.curves.iter().enumerate() {
            if !view::sketch_curve_visible(&ss.sketch, i) {
                continue;
            }
            let color = if c.link.is_some() && !ss.sketch.is_text_curve(i) {
                if ss.sketch.is_lost_curve(i) { COL_LOST } else { COL_PROJECTED }
            } else if c.fixed {
                COL_LOCKED
            } else if c.centerline {
                COL_CENTERLINE
            } else if c.construction {
                COL_CONSTRUCTION
            } else if active {
                COL_SKETCH
            } else {
                COL_DONE
            };
            let kind = sketch_curve_kind_label(&c.kind);
            let is_construction = c.construction || c.centerline;
            for pts in view::world_curve_parts(&ss.sketch, i, &ss.plane) {
                if pts.len() >= 2 {
                    curves.push(SceneSketchCurve { id: c.id.clone(), kind, construction: is_construction, color, points: pts });
                }
            }
        }

        let hidden_link = |w: &solidcraft_engine::sketch::Wire| w.link.as_deref().and_then(|l| ss.sketch.link(l)).is_some_and(|l| l.hidden);
        for w in
            ss.sketch.wires.iter().filter(|w| w.ink_diameter.is_none() && (!w.fit.is_empty() || !ss.sketch.view.hide_projected) && !hidden_link(w))
        {
            if w.pts.len() < 2 {
                continue;
            }
            let color = if w.fit.is_empty() {
                COL_PROJECTED
            } else if active {
                COL_SKETCH
            } else {
                COL_DONE
            };
            let kind = if w.fit.len() == 2 && w.pts.len() == 2 { "line" } else { "spline" };
            curves.push(SceneSketchCurve { id: w.id.clone(), kind, construction: false, color, points: w.pts.clone() });
        }

        let mut points = Vec::new();
        if !ss.sketch.view.hide_points {
            let pvis = view::SketchPointVisibility::new(&ss.sketch);
            for p in &ss.sketch.points {
                if (!active && p.id == "origin") || !pvis.takes(p) {
                    continue;
                }
                let wp = ss.plane.to_world(p.pos);
                if wp.is_finite() {
                    points.push(SceneSketchPoint { id: p.id.clone(), point: wp });
                }
            }
        }

        out.push(SceneSketch { feature_id: ss.feature, name, node_id, visible, active, curves, points });
    }
    out
}

fn expand_aabb_into_plane(pl: &Plane, b: &solidcraft_engine::geom::Aabb3, u_range: &mut (f64, f64), v_range: &mut (f64, f64)) {
    if b.is_empty() {
        return;
    }
    for cx in [b.min.x, b.max.x] {
        for cy in [b.min.y, b.max.y] {
            for cz in [b.min.z, b.max.z] {
                let lp = pl.to_local(Vec3::new(cx, cy, cz));
                if lp.x.is_finite() && lp.y.is_finite() {
                    u_range.0 = u_range.0.min(lp.x);
                    u_range.1 = u_range.1.max(lp.x);
                    v_range.0 = v_range.0.min(lp.y);
                    v_range.1 = v_range.1.max(lp.y);
                }
            }
        }
    }
}

fn extract_scene_construction(s: &Session, world: &solidcraft_engine::doc::ModelState, origin_sz: f64) -> Vec<SceneConstructionItem> {
    let mut visible_body_aabbs = Vec::new();
    let mut model_aabb = solidcraft_engine::geom::Aabb3::EMPTY;
    for b in &world.bodies {
        if !s.body_visible(&b.name) {
            continue;
        }
        let ab = b.outline_bounds();
        if !ab.is_empty() {
            model_aabb.add(ab.min);
            model_aabb.add(ab.max);
            visible_body_aabbs.push(ab);
        }
    }

    let attached_faces: HashMap<String, (String, Vec<usize>)> =
        view::construction_plane_faces(s).into_iter().map(|(pname, bname, faces)| (pname, (bname, faces))).collect();

    let mut out = Vec::new();

    for (id, name, pl) in view::construction_planes(s) {
        let visible = s.construction_visible(&name);
        let node_id = feature_browser_node_id(s, id, 'p');
        let pad = (origin_sz * 1.2).max(4.0);
        let mut u_range = (-pad, pad);
        let mut v_range = (-pad, pad);

        if let Some((bname, _faces)) = attached_faces.get(&name)
            && let Some(body) = world.body(bname)
        {
            expand_aabb_into_plane(&pl, &body.outline_bounds(), &mut u_range, &mut v_range);
        } else {
            for ab in &visible_body_aabbs {
                expand_aabb_into_plane(&pl, ab, &mut u_range, &mut v_range);
            }
        }

        let u_pad = ((u_range.1 - u_range.0) * 0.12).max(2.0);
        let v_pad = ((v_range.1 - v_range.0) * 0.12).max(2.0);
        let (u0, u1) = (u_range.0 - u_pad, u_range.1 + u_pad);
        let (v0, v1) = (v_range.0 - v_pad, v_range.1 + v_pad);

        let q0 = pl.to_world(Vec2::new(u0, v0));
        let q1 = pl.to_world(Vec2::new(u1, v0));
        let q2 = pl.to_world(Vec2::new(u1, v1));
        let q3 = pl.to_world(Vec2::new(u0, v1));
        let center = (q0 + q2) * 0.5;
        let n = pl.normal().normalized().unwrap_or(Vec3::Z);
        let size = 0.5 * (u1 - u0).max(v1 - v0);

        out.push(SceneConstructionItem {
            feature_id: id,
            name,
            node_id,
            kind: "plane",
            visible,
            origin: center,
            detail: SceneConstructionDetail::Plane { normal: n, u: pl.x, v: pl.y, size, quad: [q0, q1, q2, q3] },
        });
    }

    for (id, name, origin, dir) in view::construction_axes(s) {
        let visible = s.construction_visible(&name);
        let node_id = feature_browser_node_id(s, id, 'p');
        let d = dir.normalized().unwrap_or(Vec3::Z);
        let mut s_min = -(origin_sz * 1.6).max(5.0);
        let mut s_max = (origin_sz * 1.6).max(5.0);
        if !model_aabb.is_empty() {
            for cx in [model_aabb.min.x, model_aabb.max.x] {
                for cy in [model_aabb.min.y, model_aabb.max.y] {
                    for cz in [model_aabb.min.z, model_aabb.max.z] {
                        let t = (Vec3::new(cx, cy, cz) - origin).dot(d);
                        if t.is_finite() {
                            s_min = s_min.min(t - origin_sz * 0.5);
                            s_max = s_max.max(t + origin_sz * 0.5);
                        }
                    }
                }
            }
        }
        let endpoints = [origin + d * s_min, origin + d * s_max];
        out.push(SceneConstructionItem {
            feature_id: id,
            name,
            node_id,
            kind: "axis",
            visible,
            origin,
            detail: SceneConstructionDetail::Axis { dir: d, endpoints },
        });
    }

    for (id, name, pt) in view::construction_points(s) {
        let visible = s.construction_visible(&name);
        let node_id = feature_browser_node_id(s, id, 'p');
        out.push(SceneConstructionItem { feature_id: id, name, node_id, kind: "point", visible, origin: pt, detail: SceneConstructionDetail::Point });
    }

    out
}

fn origin_item_from_geom(
    name: String,
    label: String,
    node_id: String,
    select_name: String,
    visible: bool,
    geom: &ConstructGeom,
    origin_sz: f64,
) -> SceneOriginItem {
    const AXIS_COLORS: [[u8; 3]; 3] = [[224, 92, 92], [87, 199, 122], [82, 158, 245]];
    match geom {
        ConstructGeom::Point(p) => {
            SceneOriginItem { name, label, node_id, select_name, kind: "point", visible, origin: *p, detail: SceneOriginDetail::Point }
        }
        ConstructGeom::Axis { origin, dir } => {
            let d = dir.normalized().unwrap_or(Vec3::Z);
            let axis_len = origin_sz * 1.4;
            let color = if label == "X" {
                AXIS_COLORS[0]
            } else if label == "Y" {
                AXIS_COLORS[1]
            } else {
                AXIS_COLORS[2]
            };
            SceneOriginItem {
                name,
                label,
                node_id,
                select_name,
                kind: "axis",
                visible,
                origin: *origin,
                detail: SceneOriginDetail::Axis { dir: d, endpoints: [*origin, *origin + d * axis_len], color },
            }
        }
        ConstructGeom::Plane(pl) => {
            let s = origin_sz;
            let q0 = pl.origin;
            let q1 = pl.origin + pl.x * s;
            let q2 = pl.origin + pl.x * s + pl.y * s;
            let q3 = pl.origin + pl.y * s;
            let n = pl.normal().normalized().unwrap_or(Vec3::Z);
            SceneOriginItem {
                name,
                label,
                node_id,
                select_name,
                kind: "plane",
                visible,
                origin: pl.origin,
                detail: SceneOriginDetail::Plane { normal: n, u: pl.x, v: pl.y, size: s, quad: [q0, q1, q2, q3] },
            }
        }
    }
}

fn extract_origin_items(s: &Session, origin_sz: f64) -> Vec<SceneOriginItem> {
    let mut out = Vec::new();
    let root_origin_vis = s.visibility.origin_hidden != Some(true);

    for k in solidcraft_engine::origins::ITEMS {
        let Some(datum) = DatumItem::parse(k) else { continue };
        let visible = root_origin_vis && !s.visibility.hidden_origin.iter().any(|h| h == k);
        let geom = datum.geom();
        out.push(origin_item_from_geom(k.to_string(), k.to_string(), format!("origin:{k}"), k.to_string(), visible, &geom, origin_sz));
    }

    for (key, geom) in s.shown_component_origins() {
        let label = key.rsplit('/').next().unwrap_or(&key).to_string();
        out.push(origin_item_from_geom(key.clone(), label, key.clone(), key, true, &geom, origin_sz));
    }

    out
}

fn extract_scene_joints(s: &Session) -> Vec<SceneJointItem> {
    let model_state = s.model.state();
    let placed_doc = s.placed_document();
    let inactive = s.doc.inactive_pattern_occurrences();
    let mut out = Vec::new();
    for j in &s.doc.assembly.joints {
        if j.suppressed || j.uses_any_occurrence(&inactive) {
            continue;
        }
        let Ok(m_base) = placed_doc.origin_world(&model_state, &j.a) else {
            continue;
        };
        let m = j.offset_frame_a(m_base);
        let origin = apply_point(&m, Vec3::ZERO);
        let axis_raw = Vec3::new(m[2][0], m[2][1], m[2][2]);
        let axis = axis_raw.normalized().unwrap_or(Vec3::Z);
        if !origin.is_finite() || !axis.is_finite() {
            continue;
        }
        let visible = s.joint_drawn(j.id);
        out.push(SceneJointItem {
            id: j.id,
            name: j.name.clone(),
            kind: joint_kind_label(j.kind),
            visible,
            node_id: format!("joint:{}", j.id),
            origin,
            axis,
        });
    }
    out
}

fn scene_sketches_json(sketches: &[SceneSketch]) -> Vec<Value> {
    sketches
        .iter()
        .map(|sk| {
            let curves: Vec<Value> = sk
                .curves
                .iter()
                .map(|c| {
                    json!({
                        "id": c.id,
                        "kind": c.kind,
                        "construction": c.construction,
                        "color": c.color,
                        "points": flatten_points_f32(&c.points),
                    })
                })
                .collect();
            let points: Vec<Value> = sk
                .points
                .iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "point": vec3_f32(p.point),
                    })
                })
                .collect();
            json!({
                "feature_id": sk.feature_id,
                "name": sk.name,
                "node_id": sk.node_id,
                "visible": sk.visible,
                "active": sk.active,
                "curves": curves,
                "points": points,
            })
        })
        .collect()
}

fn scene_construction_json(items: &[SceneConstructionItem]) -> Vec<Value> {
    items
        .iter()
        .map(|c| {
            let mut obj = serde_json::Map::new();
            obj.insert("feature_id".to_string(), json!(c.feature_id));
            obj.insert("name".to_string(), json!(c.name));
            obj.insert("node_id".to_string(), json!(c.node_id));
            obj.insert("kind".to_string(), json!(c.kind));
            obj.insert("visible".to_string(), json!(c.visible));
            obj.insert("origin".to_string(), json!(vec3_f32(c.origin)));
            match &c.detail {
                SceneConstructionDetail::Plane { normal, u, v, size, quad } => {
                    obj.insert("normal".to_string(), json!(vec3_f32(*normal)));
                    obj.insert("u".to_string(), json!(vec3_f32(*u)));
                    obj.insert("v".to_string(), json!(vec3_f32(*v)));
                    obj.insert("size".to_string(), json!(*size as f32));
                    obj.insert("quad".to_string(), json!(flatten_points_f32(quad)));
                }
                SceneConstructionDetail::Axis { dir, endpoints } => {
                    obj.insert("dir".to_string(), json!(vec3_f32(*dir)));
                    obj.insert("endpoints".to_string(), json!(flatten_points_f32(endpoints)));
                }
                SceneConstructionDetail::Point => {}
            }
            Value::Object(obj)
        })
        .collect()
}

fn scene_origin_items_json(items: &[SceneOriginItem]) -> Vec<Value> {
    items
        .iter()
        .map(|item| {
            let mut obj = serde_json::Map::new();
            obj.insert("name".to_string(), json!(item.name));
            obj.insert("label".to_string(), json!(item.label));
            obj.insert("node_id".to_string(), json!(item.node_id));
            obj.insert("select_name".to_string(), json!(item.select_name));
            obj.insert("kind".to_string(), json!(item.kind));
            obj.insert("visible".to_string(), json!(item.visible));
            obj.insert("origin".to_string(), json!(vec3_f32(item.origin)));
            match &item.detail {
                SceneOriginDetail::Point => {}
                SceneOriginDetail::Axis { dir, endpoints, color } => {
                    obj.insert("dir".to_string(), json!(vec3_f32(*dir)));
                    obj.insert("endpoints".to_string(), json!(flatten_points_f32(endpoints)));
                    obj.insert("color".to_string(), json!(color));
                }
                SceneOriginDetail::Plane { normal, u, v, size, quad } => {
                    obj.insert("normal".to_string(), json!(vec3_f32(*normal)));
                    obj.insert("u".to_string(), json!(vec3_f32(*u)));
                    obj.insert("v".to_string(), json!(vec3_f32(*v)));
                    obj.insert("size".to_string(), json!(*size as f32));
                    obj.insert("quad".to_string(), json!(flatten_points_f32(quad)));
                }
            }
            Value::Object(obj)
        })
        .collect()
}

fn scene_joints_json(joints: &[SceneJointItem]) -> Vec<Value> {
    joints
        .iter()
        .map(|j| {
            json!({
                "id": j.id,
                "name": j.name,
                "kind": j.kind,
                "visible": j.visible,
                "node_id": j.node_id,
                "origin": vec3_f32(j.origin),
                "axis": vec3_f32(j.axis),
            })
        })
        .collect()
}

fn build_scene_json(s: &Session, revision: u64) -> Result<Value, String> {
    let world = s.world_state().map_err(|e| e.to_string())?;
    let active_names = active_body_name_set(s);
    let all_bodies: Vec<&solidcraft_engine::doc::ModelBody> = world.bodies.iter().collect();

    if all_bodies.len() > 1 {
        solidcraft_engine::kernel::for_each_on_threads(&all_bodies, 16, |b| {
            let _ = b.mesh();
        });
    }

    let mut visible_bounds = solidcraft_engine::geom::Aabb3::EMPTY;
    let mut all_bounds = solidcraft_engine::geom::Aabb3::EMPTY;
    let mut bodies = Vec::with_capacity(all_bodies.len());

    for body in all_bodies {
        let visible = s.body_visible(&body.name);
        let disp_opacity = s.display_opacity(&body.name);
        let b = body.mesh_bounds();
        if !b.is_empty() {
            all_bounds.add(b.min);
            all_bounds.add(b.max);
            if visible && disp_opacity > 0.0 {
                visible_bounds.add(b.min);
                visible_bounds.add(b.max);
            }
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
        let edge_chord = (body.body.size() * 1e-3).max(1e-4);
        let edge_polylines: Vec<Value> = body
            .body
            .edges(edge_chord)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.points.len() >= 2)
            .map(|e| {
                json!({
                    "edge": e.index as u32,
                    "points": flatten_points_f32(&e.points),
                })
            })
            .collect();
        let vertices: Vec<Value> = if body.body.is_mesh() {
            Vec::new()
        } else {
            (0..body.body.vertex_count())
                .filter_map(|v| {
                    body.body.vertex_point(v).map(|pt| {
                        json!({
                            "vertex": v as u32,
                            "point": vec3_f32(pt),
                        })
                    })
                })
                .collect()
        };
        let color = body_color(s, body);
        let opacity = (s.doc.model_body_opacity(body) * disp_opacity) as f32;
        let faded = is_body_faded(s, body, &active_names);
        let isolate_ghost =
            s.visibility.before_isolate.as_ref().is_some_and(|before| before.shown_bodies.contains(&body.name) && !visible && disp_opacity > 0.0);
        bodies.push(json!({
            "name": body.name,
            "component_id": body.component,
            "visible": visible,
            "faded": faded,
            "isolate_ghost": isolate_ghost,
            "color": color,
            "opacity": opacity,
            "bounds": bounds_json(b),
            "positions": positions,
            "normals": normals,
            "indices": indices,
            "face_ids": &mesh.tri_face,
            "edges": edges,
            "edge_polylines": edge_polylines,
            "vertices": vertices,
        }));
    }

    let origin_sz = origin_size_for_session(s);
    let sketches = extract_scene_sketches(s, &world);
    let construction = extract_scene_construction(s, &world, origin_sz);
    let origin_items = extract_origin_items(s, origin_sz);
    let joints = extract_scene_joints(s);

    for sk in &sketches {
        if !sk.visible {
            continue;
        }
        for c in &sk.curves {
            for pt in &c.points {
                if pt.is_finite() {
                    visible_bounds.add(*pt);
                    all_bounds.add(*pt);
                }
            }
        }
        for pt in &sk.points {
            if pt.point.is_finite() {
                visible_bounds.add(pt.point);
                all_bounds.add(pt.point);
            }
        }
    }

    let scene_bounds = if visible_bounds.is_empty() { all_bounds } else { visible_bounds };

    Ok(json!({
        "revision": revision,
        "active_component": s.active_component,
        "isolated": s.visibility.before_isolate.is_some(),
        "bounds": bounds_json(scene_bounds),
        "bodies": bodies,
        "sketches": scene_sketches_json(&sketches),
        "construction": scene_construction_json(&construction),
        "origin_items": scene_origin_items_json(&origin_items),
        "joints": scene_joints_json(&joints),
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
    state.active_drag = None;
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

    state.active_drag = None;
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
    state.active_drag = None;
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

enum ActiveDrag {
    JointReach(Box<JointReachDrag>),
    FreeChain(FreeChainDrag),
    RootBody(RootBodyDrag),
}

struct JointReachDrag {
    design: Arc<Document>,
    pose: Document,
    occurrence: u64,
    reach_path: Vec<u64>,
    local: Vec3,
    carry: joints::FrameCarry,
    initial_inv_frames: HashMap<String, Mat>,
    last_point: Vec3,
}

struct FreeChainDrag {
    design: Arc<Document>,
    path: Vec<u64>,
    at: Vec3,
    last_point: Vec3,
    body_names: Vec<String>,
}

struct RootBodyDrag {
    design: Arc<Document>,
    body_name: String,
    at: Vec3,
    last_point: Vec3,
}

fn parse_drag_vec3(payload: &Value, key: &str) -> Result<Vec3, String> {
    let arr = payload.get(key).and_then(Value::as_array).ok_or_else(|| format!("`{key}` must be [x, y, z]"))?;
    if arr.len() != 3 {
        return Err(format!("`{key}` must have 3 coordinates"));
    }
    let x = arr[0].as_f64().ok_or_else(|| format!("`{key}` coordinates must be numbers"))?;
    let y = arr[1].as_f64().ok_or_else(|| format!("`{key}` coordinates must be numbers"))?;
    let z = arr[2].as_f64().ok_or_else(|| format!("`{key}` coordinates must be numbers"))?;
    let v = Vec3::new(x, y, z);
    if !v.is_finite() || v.len() >= 1e9 {
        return Err(format!("`{key}` coordinates must be finite and within range"));
    }
    Ok(v)
}

fn mat_to_f32_col_major(m: &Mat) -> [f32; 16] {
    [
        m[0][0] as f32,
        m[0][1] as f32,
        m[0][2] as f32,
        m[0][3] as f32,
        m[1][0] as f32,
        m[1][1] as f32,
        m[1][2] as f32,
        m[1][3] as f32,
        m[2][0] as f32,
        m[2][1] as f32,
        m[2][2] as f32,
        m[2][3] as f32,
        m[3][0] as f32,
        m[3][1] as f32,
        m[3][2] as f32,
        m[3][3] as f32,
    ]
}

fn translation_mat_f32(d: Vec3) -> [f32; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, d.x as f32, d.y as f32, d.z as f32, 1.0]
}

fn is_identity_tol(m: &Mat, tol: f64) -> bool {
    m.iter().flatten().zip(IDENTITY.iter().flatten()).all(|(a, b)| (a - b).abs() <= tol)
}

fn preview_joint_reach_step(jr: &mut JointReachDrag, model_state: &solidcraft_engine::doc::ModelState, point: Vec3) -> HashMap<String, [f32; 16]> {
    let reach = joints::Reach { occurrence: jr.occurrence, path: jr.reach_path.clone(), point: jr.local, to: point, axis: None, joints: None };
    let _ = solidcraft_engine::cmd::reach_preview(&mut jr.pose, model_state, &reach, &mut jr.carry);
    jr.last_point = point;

    let mut transforms = HashMap::new();
    for (world_name, _comp, _path, m_new) in jr.pose.body_frames(model_state) {
        let Some(m0_inv) = jr.initial_inv_frames.get(&world_name) else {
            continue;
        };
        let delta = mat_mul(&m_new, m0_inv);
        if !is_identity_tol(&delta, 1e-7) {
            transforms.insert(world_name, mat_to_f32_col_major(&delta));
        }
    }
    transforms
}

fn handle_drag(state: &mut EngineState, payload: &Value) -> Result<Value, String> {
    let phase = payload.get("phase").and_then(Value::as_str).ok_or_else(|| "`phase` must be start, move, end, or cancel".to_string())?;
    match phase {
        "start" => drag_start(state, payload),
        "move" => drag_move(state, payload),
        "end" => drag_end(state, payload),
        "cancel" => {
            state.active_drag = None;
            Ok(json!({ "ok": true, "cancelled": true }))
        }
        other => Err(format!("unknown drag phase `{other}` (expected start, move, end, or cancel)")),
    }
}

fn drag_start(state: &mut EngineState, payload: &Value) -> Result<Value, String> {
    state.active_drag = None;
    let body_name = payload
        .get("body")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "`body` must be a non-empty string".to_string())?
        .to_string();
    let at = parse_drag_vec3(payload, "at")?;

    let active_drag = {
        let h = state.headless.borrow();
        let s = &h.session;
        let world = s.world_state().map_err(|e| e.to_string())?;
        if world.body(&body_name).is_none() {
            return Err(format!("unknown body `{body_name}`"));
        }
        let model = s.model.state();
        let placed_doc = s.placed_document();
        let path =
            placed_doc.body_frames_with_source(&model).into_iter().find(|(w, ..)| *w == body_name).map(|(_, _, _, p, _)| p).unwrap_or_default();

        if path.is_empty() {
            (
                ActiveDrag::RootBody(RootBodyDrag { design: s.doc.clone(), body_name: body_name.clone(), at, last_point: at }),
                json!({ "ok": true, "draggable": true, "mode": "root_body", "bodies": [body_name] }),
            )
        } else {
            let active = if s.active_component == 0 {
                Vec::new()
            } else {
                s.active_occurrence_path
                    .clone()
                    .filter(|p| s.occurrence_placement(p).is_ok_and(|x| x.component == s.active_component))
                    .unwrap_or_else(|| s.doc.first_path(s.active_component))
            };
            let drag_path = if path.len() > active.len() && path.starts_with(&active) { path[..active.len() + 1].to_vec() } else { path.clone() };

            match s.drag_group(&drag_path) {
                Ok(group_paths) => {
                    let mut seen = BTreeSet::new();
                    let mut body_names = Vec::new();
                    for p in &group_paths {
                        for b in s.occurrence_bodies(p, true).map_err(|e| e.to_string())? {
                            if seen.insert(b.clone()) {
                                body_names.push(b);
                            }
                        }
                    }
                    if body_names.is_empty() {
                        body_names.push(body_name);
                    }
                    let resp = json!({ "ok": true, "draggable": true, "mode": "free_chain", "bodies": body_names });
                    (ActiveDrag::FreeChain(FreeChainDrag { design: s.doc.clone(), path: drag_path, at, last_point: at, body_names }), resp)
                }
                Err(drag_err) => {
                    let is_grounded = s.occurrence_placement(&drag_path).is_ok_and(|p| p.grounded);
                    let mut sol_cache: Option<joints::Solution> = None;
                    let mut chosen: Option<(u64, Vec<u64>)> = None;
                    let mut zero_dof_reason: Option<String> = None;

                    for k in (1..=path.len()).rev() {
                        let occ = path[k - 1];
                        if s.doc.link_keeping_occurrence(occ).is_some() {
                            let sub_path = path[..k].to_vec();
                            if !joints::motion_axes(&s.doc, &model, occ, &sub_path).is_empty() {
                                chosen = Some((occ, sub_path));
                                break;
                            }
                        } else if s.doc.assembly.joints.iter().any(|j| !j.suppressed && (j.a.occurrence == occ || j.b.occurrence == occ)) {
                            let sol = sol_cache.get_or_insert_with(|| joints::solve(&s.doc, &model));
                            if sol.world.contains_key(&occ) && sol.dof.get(&occ).is_some_and(|d| *d > 0) {
                                chosen = Some((occ, Vec::new()));
                                break;
                            }
                            if zero_dof_reason.is_none() && sol.dof.get(&occ) == Some(&0) {
                                let probe =
                                    joints::Reach { occurrence: occ, point: Vec3::ZERO, to: Vec3::ZERO, axis: None, joints: None, path: Vec::new() };
                                let mut probe_carry = joints::FrameCarry::default();
                                if let Err(msg) = joints::reach_frame(&s.doc, &model, &probe, &mut probe_carry) {
                                    zero_dof_reason = Some(msg);
                                }
                            }
                        }
                    }

                    let Some((reach_occ, reach_path)) = chosen else {
                        let reason = if is_grounded { drag_err.to_string() } else { zero_dof_reason.unwrap_or_else(|| drag_err.to_string()) };
                        return Ok(json!({ "ok": false, "draggable": false, "reason": reason }));
                    };

                    let occ_world = if reach_path.is_empty() {
                        joints::occurrence_world(&placed_doc, reach_occ)
                    } else {
                        placed_doc.path_placement(&reach_path).map_or_else(|| joints::occurrence_world(&placed_doc, reach_occ), |(_, m)| m)
                    };
                    let inv = mat_inverse(&occ_world).ok_or_else(|| "occurrence transform is singular".to_string())?;
                    let local = apply_point(&inv, at);
                    let pose = placed_doc.into_owned();
                    let mut initial_inv_frames = HashMap::new();
                    for (wname, _comp, _p, m0) in pose.body_frames(&model) {
                        if let Some(m0_inv) = mat_inverse(&m0) {
                            initial_inv_frames.insert(wname, m0_inv);
                        }
                    }
                    let resp = json!({ "ok": true, "draggable": true, "mode": "joint_reach", "occurrence": reach_occ });
                    (
                        ActiveDrag::JointReach(Box::new(JointReachDrag {
                            design: s.doc.clone(),
                            pose,
                            occurrence: reach_occ,
                            reach_path,
                            local,
                            carry: joints::FrameCarry::default(),
                            initial_inv_frames,
                            last_point: at,
                        })),
                        resp,
                    )
                }
            }
        }
    };

    state.active_drag = Some(active_drag.0);
    Ok(active_drag.1)
}

fn drag_move(state: &mut EngineState, payload: &Value) -> Result<Value, String> {
    let point = parse_drag_vec3(payload, "point")?;
    let h = state.headless.borrow();
    let current_doc = &h.session.doc;
    let model = h.session.model.state();

    let Some(active) = state.active_drag.as_mut() else {
        return Err("no active drag".to_string());
    };

    match active {
        ActiveDrag::JointReach(jr) => {
            if !Arc::ptr_eq(&jr.design, current_doc) {
                drop(h);
                state.active_drag = None;
                return Err("design changed during drag".to_string());
            }
            let transforms = preview_joint_reach_step(jr, &model, point);
            Ok(json!({ "ok": true, "mode": "joint_reach", "transforms": transforms }))
        }
        ActiveDrag::FreeChain(fc) => {
            if !Arc::ptr_eq(&fc.design, current_doc) {
                drop(h);
                state.active_drag = None;
                return Err("design changed during drag".to_string());
            }
            fc.last_point = point;
            let mat = translation_mat_f32(point - fc.at);
            let mut transforms = HashMap::with_capacity(fc.body_names.len());
            for name in &fc.body_names {
                transforms.insert(name.clone(), mat);
            }
            Ok(json!({ "ok": true, "mode": "free_chain", "transforms": transforms }))
        }
        ActiveDrag::RootBody(rb) => {
            if !Arc::ptr_eq(&rb.design, current_doc) {
                drop(h);
                state.active_drag = None;
                return Err("design changed during drag".to_string());
            }
            rb.last_point = point;
            let mat = translation_mat_f32(point - rb.at);
            let mut transforms = HashMap::with_capacity(1);
            transforms.insert(rb.body_name.clone(), mat);
            Ok(json!({ "ok": true, "mode": "root_body", "transforms": transforms }))
        }
    }
}

fn drag_end(state: &mut EngineState, payload: &Value) -> Result<Value, String> {
    let maybe_point = if payload.get("point").is_some_and(|v| !v.is_null()) { Some(parse_drag_vec3(payload, "point")?) } else { None };
    let Some(active) = state.active_drag.take() else {
        return Err("no active drag".to_string());
    };

    let scope_now = state.current_scope();
    match active {
        ActiveDrag::JointReach(mut jr) => {
            let (model, at_world, contact_enabled, joint_count, matches_doc) = {
                let h = state.headless.borrow();
                let s = &h.session;
                let matches = Arc::ptr_eq(&jr.design, &s.doc);
                let world_at = if jr.reach_path.is_empty() {
                    joints::occurrence_world(&s.doc, jr.occurrence)
                } else {
                    s.doc.path_placement(&jr.reach_path).map_or_else(|| joints::occurrence_world(&s.doc, jr.occurrence), |(_, m)| m)
                };
                (s.model.state(), apply_point(&world_at, jr.local), s.doc.assembly.contact_enabled, s.doc.assembly.joints.len(), matches)
            };
            if !matches_doc {
                return Err("design changed during drag".to_string());
            }
            if let Some(pt) = maybe_point
                && pt.dist(jr.last_point) > 1e-9
            {
                let _ = preview_joint_reach_step(&mut jr, &model, pt);
            }
            let shown_world_mat = if jr.reach_path.is_empty() {
                joints::occurrence_world(&jr.pose, jr.occurrence)
            } else {
                jr.pose.path_placement(&jr.reach_path).map_or_else(|| joints::occurrence_world(&jr.pose, jr.occurrence), |(_, m)| m)
            };
            let shown_world = apply_point(&shown_world_mat, jr.local);
            let pose_values: BTreeMap<u64, Vec<f64>> = jr.pose.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect();
            let from = solidcraft_engine::cmd::reach_from(&jr.design, &pose_values);
            let has_from = from.as_array().is_some_and(|f| !f.is_empty());
            let use_from = !contact_enabled && joint_count <= solidcraft_engine::cmd::MAX_REACH_JOINTS;

            if has_from || at_world.dist(shown_world) > 1e-9 {
                let mut params = json!({
                    "occurrence": jr.occurrence,
                    "at": [at_world.x, at_world.y, at_world.z],
                    "point": [shown_world.x, shown_world.y, shown_world.z],
                    "quiet": true,
                });
                if !jr.reach_path.is_empty() {
                    params["path"] = json!(jr.reach_path);
                }
                if use_from && has_from {
                    params["from"] = from;
                }
                vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("joint.reach", &params).map_err(|e| e.to_string()))?;
            }
            let rev = state.sync_revision();
            Ok(json!({ "ok": true, "committed": true, "revision": rev }))
        }
        ActiveDrag::FreeChain(mut fc) => {
            if !Arc::ptr_eq(&fc.design, &state.headless.borrow().session.doc) {
                return Err("design changed during drag".to_string());
            }
            if let Some(pt) = maybe_point {
                fc.last_point = pt;
            }
            if fc.last_point.dist(fc.at) > 1e-9 {
                let params = json!({
                    "path": fc.path,
                    "at": [fc.at.x, fc.at.y, fc.at.z],
                    "point": [fc.last_point.x, fc.last_point.y, fc.last_point.z],
                });
                vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("occurrence.drag", &params).map_err(|e| e.to_string()))?;
            }
            let rev = state.sync_revision();
            Ok(json!({ "ok": true, "committed": true, "revision": rev }))
        }
        ActiveDrag::RootBody(mut rb) => {
            if !Arc::ptr_eq(&rb.design, &state.headless.borrow().session.doc) {
                return Err("design changed during drag".to_string());
            }
            if let Some(pt) = maybe_point {
                rb.last_point = pt;
            }
            let d = rb.last_point - rb.at;
            if d.len() > 1e-9 {
                let params = json!({
                    "bodies": [rb.body_name],
                    "translate": [d.x, d.y, d.z],
                });
                vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("solid.move", &params).map_err(|e| e.to_string()))?;
            }
            let rev = state.sync_revision();
            Ok(json!({ "ok": true, "committed": true, "revision": rev }))
        }
    }
}

fn parse_pick_vec3(payload: &Value, key: &str) -> Result<[f64; 3], String> {
    let arr = payload.get(key).and_then(Value::as_array).ok_or_else(|| format!("`{key}` must be [x, y, z]"))?;
    if arr.len() != 3 {
        return Err(format!("`{key}` must have 3 coordinates"));
    }
    let x = arr[0].as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("`{key}` coordinates must be finite numbers"))?;
    let y = arr[1].as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("`{key}` coordinates must be finite numbers"))?;
    let z = arr[2].as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("`{key}` coordinates must be finite numbers"))?;
    Ok([x, y, z])
}

fn ray_point_distance(ro: Vec3, rd: Vec3, p: Vec3) -> Option<(f64, f64)> {
    let diff = p - ro;
    let depth = diff.dot(rd);
    if !depth.is_finite() || depth < 0.0 {
        return None;
    }
    let closest = ro + rd * depth;
    Some((depth, closest.dist(p)))
}

fn ray_segment_closest(ro: Vec3, rd: Vec3, a: Vec3, b: Vec3) -> Option<(f64, f64, Vec3)> {
    let d1 = rd;
    let d2 = b - a;
    let r = ro - a;
    let a_dot = d1.dot(d1);
    let e_dot = d2.dot(d2);
    let f = d2.dot(r);
    if a_dot <= 1e-18 {
        return None;
    }
    let (mut s, mut t) = if e_dot <= 1e-18 {
        let depth = (a - ro).dot(d1) / a_dot;
        (depth.max(0.0), 0.0)
    } else {
        let c = d1.dot(r);
        let b_dot = d1.dot(d2);
        let denom = a_dot * e_dot - b_dot * b_dot;
        let (mut s, mut t) = if denom.abs() > 1e-18 {
            let s0 = (b_dot * f - c * e_dot) / denom;
            let mut t0 = (b_dot * s0 + f) / e_dot;
            let mut s1 = s0;
            if !(0.0..=1.0).contains(&t0) {
                t0 = t0.clamp(0.0, 1.0);
                s1 = (t0 * b_dot - c) / a_dot;
            }
            (s1, t0)
        } else {
            let s0 = -c / a_dot;
            let s1 = (b_dot - c) / a_dot;
            if s0 >= 0.0 && s1 >= 0.0 { if s0 <= s1 { (s0, 0.0) } else { (s1, 1.0) } } else { (0.0, (f / e_dot).clamp(0.0, 1.0)) }
        };
        if s < 0.0 {
            s = 0.0;
            t = (f / e_dot).clamp(0.0, 1.0);
        }
        (s, t)
    };
    if !s.is_finite() || !t.is_finite() || s < 0.0 {
        return None;
    }
    s = s.max(0.0);
    t = t.clamp(0.0, 1.0);
    let p_ray = ro + d1 * s;
    let p_seg = a + d2 * t;
    Some((s, p_ray.dist(p_seg), p_seg))
}

fn ray_polyline_closest(ro: Vec3, rd: Vec3, pts: &[Vec3]) -> Option<(f64, f64, Vec3)> {
    let mut best: Option<(f64, f64, Vec3)> = None;
    for pair in pts.windows(2) {
        if let Some((depth, dist, hit_pt)) = ray_segment_closest(ro, rd, pair[0], pair[1])
            && best.is_none_or(|(bd, bdist, _)| dist < bdist - 1e-9 || ((dist - bdist).abs() <= 1e-9 && depth < bd))
        {
            best = Some((depth, dist, hit_pt));
        }
    }
    best
}

fn ray_quad_intersect(ro: Vec3, rd: Vec3, quad: [Vec3; 4], edge_tol: f64) -> Option<(f64, Vec3, Vec3)> {
    let u = quad[1] - quad[0];
    let v = quad[3] - quad[0];
    let n = u.cross(v).normalized()?;
    let denom = rd.dot(n);
    if denom.abs() > 1e-6 {
        let t = (quad[0] - ro).dot(n) / denom;
        if t.is_finite() && t >= 0.0 {
            let hit_pt = ro + rd * t;
            let rel = hit_pt - quad[0];
            let uu = u.dot(u);
            let vv = v.dot(v);
            if uu > 1e-12 && vv > 1e-12 {
                let u_frac = rel.dot(u) / uu;
                let v_frac = rel.dot(v) / vv;
                let u_pad = edge_tol / uu.sqrt();
                let v_pad = edge_tol / vv.sqrt();
                if u_frac >= -u_pad && u_frac <= 1.0 + u_pad && v_frac >= -v_pad && v_frac <= 1.0 + v_pad {
                    let oriented_n = if denom < 0.0 { n } else { -n };
                    return Some((t, hit_pt, oriented_n));
                }
            }
        }
    }
    // Grazing fallback along quad border edges.
    let edges = [(quad[0], quad[1]), (quad[1], quad[2]), (quad[2], quad[3]), (quad[3], quad[0])];
    let mut best_border: Option<(f64, f64, Vec3)> = None;
    for (a, b) in edges {
        if let Some((depth, dist, pt)) = ray_segment_closest(ro, rd, a, b)
            && dist <= edge_tol
            && best_border.is_none_or(|(bd, bdist, _)| dist < bdist - 1e-9 || ((dist - bdist).abs() <= 1e-9 && depth < bd))
        {
            best_border = Some((depth, dist, pt));
        }
    }
    best_border.map(|(depth, _, pt)| {
        let oriented_n = if rd.dot(n) < 0.0 { n } else { -n };
        (depth, pt, oriented_n)
    })
}

enum ResolvedPick {
    Match { select_item: Option<Value>, hit: Value },
    Miss,
}

fn handle_pick(state: &mut EngineState, payload: &Value) -> Result<Value, String> {
    if !payload.is_object() {
        return Err("request body must be a JSON object".to_string());
    }
    let clear = match payload.get("clear") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("`clear` must be a boolean".to_string()),
    };
    let additive = match payload.get("additive") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("`additive` must be a boolean".to_string()),
    };
    let pixel_radius_mm = match payload.get("pixel_radius_mm") {
        None | Some(Value::Null) => 0.5,
        Some(Value::Number(n)) => {
            let v = n.as_f64().ok_or_else(|| "`pixel_radius_mm` must be finite".to_string())?;
            if !v.is_finite() || v < 0.0 {
                return Err("`pixel_radius_mm` must be non-negative".to_string());
            }
            v
        }
        Some(_) => return Err("`pixel_radius_mm` must be a number".to_string()),
    };
    let camera_distance = match payload.get("camera_distance") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => {
            let v = n.as_f64().ok_or_else(|| "`camera_distance` must be finite".to_string())?;
            (v.is_finite() && v > 0.0).then_some(v)
        }
        Some(_) => return Err("`camera_distance` must be a number".to_string()),
    };

    let scope_now = state.current_scope();
    if clear {
        vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("select.clear", &json!({})).map_err(|e| e.to_string()))?;
        state.last_fingerprint = session_fingerprint(&mut state.headless.borrow_mut());
        return Ok(json!({ "hit": null, "selection": [] }));
    }

    let origin_arr = parse_pick_vec3(payload, "origin")?;
    let dir_arr = parse_pick_vec3(payload, "dir")?;
    let ro = Vec3::new(origin_arr[0], origin_arr[1], origin_arr[2]);
    let rd = Vec3::new(dir_arr[0], dir_arr[1], dir_arr[2]).normalized().ok_or_else(|| "`dir` must be non-zero".to_string())?;

    let pick_params = json!({
        "rays": [{
            "origin": origin_arr,
            "dir": [rd.x, rd.y, rd.z],
        }]
    });
    let pick_out =
        vfs::scoped(Some(scope_now.clone()), || state.headless.borrow_mut().session.execute("view.pick", &pick_params).map_err(|e| e.to_string()))?;

    let raw_hit = pick_out.get("hits").and_then(Value::as_array).and_then(|arr| arr.first()).cloned().unwrap_or(Value::Null);
    let face_depth = raw_hit.get("point").and_then(Value::as_array).and_then(|arr| {
        if arr.len() != 3 {
            return None;
        }
        let p = Vec3::new(arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?);
        let d = (p - ro).dot(rd);
        d.is_finite().then_some(d)
    });

    let tol_at = |depth: f64| -> f64 {
        match camera_distance {
            Some(cam_d) => pixel_radius_mm * (depth / cam_d).clamp(0.1, 10.0),
            None => pixel_radius_mm,
        }
    };
    let wire_slack = (pixel_radius_mm * 0.25).clamp(0.05, 0.35);
    let not_occluded_wire = |depth: f64| -> bool { face_depth.is_none_or(|fd| depth <= fd + wire_slack) };
    let not_occluded_plane = |depth: f64| -> bool { face_depth.is_none_or(|fd| depth < fd - 1e-4) };

    let resolved = {
        let h = state.headless.borrow();
        let s = &h.session;
        let world = s.world_state().map_err(|e| e.to_string())?;
        let shown_bodies: Vec<&solidcraft_engine::doc::ModelBody> =
            world.bodies.iter().filter(|b| s.body_visible(&b.name) && s.display_opacity(&b.name) > 0.0).collect();

        // 1. Exact B-rep Vertices
        let mut best_vertex: Option<(f64, f64, &solidcraft_engine::doc::ModelBody, usize, Vec3)> = None;
        if let Some(bname) = raw_hit.get("body").and_then(Value::as_str)
            && let Some(v_idx) = raw_hit.get("vertex").and_then(|v| v.get("index")).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok())
            && let Some(body) = world.body(bname)
            && let Some(pt) = body.body.vertex_point(v_idx)
            && let Some((depth, dist)) = ray_point_distance(ro, rd, pt)
        {
            best_vertex = Some((dist, depth, body, v_idx, pt));
        }
        for &body in &shown_bodies {
            if body.body.is_mesh() {
                continue;
            }
            for v_idx in 0..body.body.vertex_count() {
                let Some(pt) = body.body.vertex_point(v_idx) else { continue };
                let Some((depth, dist)) = ray_point_distance(ro, rd, pt) else { continue };
                if !not_occluded_wire(depth) || dist > tol_at(depth) * 1.4 {
                    continue;
                }
                if best_vertex.is_none_or(|(bdist, bdepth, ..)| dist < bdist - 1e-9 || ((dist - bdist).abs() <= 1e-9 && depth < bdepth)) {
                    best_vertex = Some((dist, depth, body, v_idx, pt));
                }
            }
        }

        if let Some((_dist, _depth, body, v_idx, pt)) = best_vertex {
            let owner_feature = body_owning_feature(s, body);
            let node_id = format!("b:{}", body.name);
            let pt_arr = vec3_f64(pt);
            let hit = json!({
                "kind": "vertex",
                "label": format!("Vertex #{v_idx} · {}", body.name),
                "body": body.name,
                "vertex": { "index": v_idx },
                "point": pt_arr,
                "node_id": node_id,
                "feature_id": owner_feature.as_ref().map(|(id, _)| id.as_str()),
                "feature_name": owner_feature.as_ref().map(|(_, name)| name.as_str()),
                "highlight_points": flatten_points_f32(&[pt]),
            });
            ResolvedPick::Match { select_item: Some(json!({ "type": "vertex", "body": body.name, "point": pt_arr })), hit }
        } else {
            // 2. Exact B-rep Edges
            let mut best_edge: Option<(f64, f64, &solidcraft_engine::doc::ModelBody, usize, Vec3, Vec<Vec3>)> = None;
            for &body in &shown_bodies {
                if body.body.is_mesh() {
                    continue;
                }
                let chord = (body.body.size() * 1e-3).max(1e-4);
                for einfo in body.body.edges(chord).unwrap_or_default() {
                    if einfo.points.len() < 2 {
                        continue;
                    }
                    let Some((depth, dist, hit_pt)) = ray_polyline_closest(ro, rd, &einfo.points) else { continue };
                    if !not_occluded_wire(depth) || dist > tol_at(depth) {
                        continue;
                    }
                    if best_edge.as_ref().is_none_or(|(bdist, bdepth, ..)| dist < *bdist - 1e-9 || ((dist - *bdist).abs() <= 1e-9 && depth < *bdepth))
                    {
                        best_edge = Some((dist, depth, body, einfo.index, hit_pt, einfo.points));
                    }
                }
            }
            if best_edge.is_none()
                && let Some(bname) = raw_hit.get("body").and_then(Value::as_str)
                && let Some(edge_idx) = raw_hit.get("edge").and_then(|e| e.get("index")).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok())
                && let Some(body) = world.body(bname)
                && let Some(pt_arr) = raw_hit.get("point").and_then(Value::as_array)
                && pt_arr.len() == 3
                && let (Some(px), Some(py), Some(pz)) = (pt_arr[0].as_f64(), pt_arr[1].as_f64(), pt_arr[2].as_f64())
            {
                let chord = (body.body.size() * 1e-3).max(1e-4);
                let pts = body.body.edges(chord).unwrap_or_default().into_iter().find(|e| e.index == edge_idx).map(|e| e.points).unwrap_or_default();
                let pt = Vec3::new(px, py, pz);
                let depth = (pt - ro).dot(rd).max(0.0);
                best_edge = Some((0.0, depth, body, edge_idx, pt, pts));
            }

            if let Some((_dist, depth, body, edge_idx, pt, poly)) = best_edge {
                let owner_feature = body_owning_feature(s, body);
                let edge_names = solidcraft_engine::doc::naming::edge_names(body);
                let edge_name = edge_names.get(edge_idx).filter(|n| !n.is_empty()).cloned();
                let mut edge_obj = serde_json::Map::new();
                edge_obj.insert("index".to_string(), json!(edge_idx));
                if let Some(ref ename) = edge_name {
                    edge_obj.insert("name".to_string(), json!(ename));
                }
                let pt_arr = vec3_f64(pt);
                let face = if raw_hit.get("body").and_then(Value::as_str) == Some(body.name.as_str()) {
                    raw_hit.get("face").and_then(Value::as_u64)
                } else {
                    None
                };
                let mut hit_obj = serde_json::Map::new();
                hit_obj.insert("kind".to_string(), json!("edge"));
                hit_obj.insert("label".to_string(), json!(format!("Edge #{edge_idx} · {}", body.name)));
                hit_obj.insert("body".to_string(), json!(body.name));
                hit_obj.insert("edge".to_string(), Value::Object(edge_obj));
                if let Some(fidx) = face {
                    hit_obj.insert("face".to_string(), json!(fidx));
                }
                hit_obj.insert("point".to_string(), json!(pt_arr));
                if let Some(normal) = raw_hit.get("normal") {
                    hit_obj.insert("normal".to_string(), normal.clone());
                }
                hit_obj.insert("depth".to_string(), json!(depth));
                hit_obj.insert("node_id".to_string(), json!(format!("b:{}", body.name)));
                hit_obj.insert("feature_id".to_string(), owner_feature.as_ref().map_or(Value::Null, |(id, _)| json!(id)));
                hit_obj.insert("feature_name".to_string(), owner_feature.as_ref().map_or(Value::Null, |(_, name)| json!(name)));
                hit_obj.insert("highlight_points".to_string(), json!(flatten_points_f32(&poly)));
                ResolvedPick::Match {
                    select_item: Some(json!({ "type": "edge", "body": body.name, "index": edge_idx, "point": pt_arr })),
                    hit: Value::Object(hit_obj),
                }
            } else {
                // 3. Visible 2D & 3D Sketch Points and Curves
                let sketches = extract_scene_sketches(s, &world);
                let mut best_sk_pt: Option<(f64, f64, &SceneSketch, &SceneSketchPoint)> = None;
                for sk in sketches.iter().filter(|sk| sk.visible) {
                    for sp in &sk.points {
                        let Some((depth, dist)) = ray_point_distance(ro, rd, sp.point) else { continue };
                        if (!sk.active && !not_occluded_wire(depth)) || dist > tol_at(depth) * 1.2 {
                            continue;
                        }
                        if best_sk_pt.is_none_or(|(bdist, bdepth, ..)| dist < bdist - 1e-9 || ((dist - bdist).abs() <= 1e-9 && depth < bdepth)) {
                            best_sk_pt = Some((dist, depth, sk, sp));
                        }
                    }
                }

                if let Some((_dist, depth, sk, sp)) = best_sk_pt {
                    let select_item = if s.active_sketch == Some(sk.feature_id) {
                        json!({ "type": "sketch_point", "id": sp.id })
                    } else {
                        json!({ "type": "external_sketch_point", "sketch": sk.feature_id, "id": sp.id })
                    };
                    let hit = json!({
                        "kind": "sketch_point",
                        "label": format!("Sketch Point · {}", sk.name),
                        "sketch_id": sk.feature_id,
                        "sketch_name": sk.name,
                        "entity_id": sp.id,
                        "feature_id": sk.feature_id.to_string(),
                        "feature_name": sk.name,
                        "node_id": sk.node_id,
                        "point": vec3_f64(sp.point),
                        "depth": depth,
                        "highlight_points": flatten_points_f32(&[sp.point]),
                    });
                    ResolvedPick::Match { select_item: Some(select_item), hit }
                } else {
                    let mut best_sk_curve: Option<(f64, f64, Vec3, &SceneSketch, &SceneSketchCurve)> = None;
                    for sk in sketches.iter().filter(|sk| sk.visible) {
                        for sc in &sk.curves {
                            let Some((depth, dist, hit_pt)) = ray_polyline_closest(ro, rd, &sc.points) else { continue };
                            if (!sk.active && !not_occluded_wire(depth)) || dist > tol_at(depth) {
                                continue;
                            }
                            if best_sk_curve.is_none_or(|(bdist, bdepth, ..)| dist < bdist - 1e-9 || ((dist - bdist).abs() <= 1e-9 && depth < bdepth))
                            {
                                best_sk_curve = Some((dist, depth, hit_pt, sk, sc));
                            }
                        }
                    }

                    if let Some((_dist, depth, hit_pt, sk, sc)) = best_sk_curve {
                        let select_item = if s.active_sketch == Some(sk.feature_id) {
                            json!({ "type": "sketch_curve", "id": sc.id, "sketch": sk.feature_id })
                        } else {
                            json!({ "type": "external_sketch_curve", "sketch": sk.feature_id, "id": sc.id })
                        };
                        let hit = json!({
                            "kind": "sketch_curve",
                            "label": format!("Sketch {} · {}", sc.kind, sk.name),
                            "sketch_id": sk.feature_id,
                            "sketch_name": sk.name,
                            "entity_id": sc.id,
                            "feature_id": sk.feature_id.to_string(),
                            "feature_name": sk.name,
                            "node_id": sk.node_id,
                            "point": vec3_f64(hit_pt),
                            "depth": depth,
                            "highlight_points": flatten_points_f32(&sc.points),
                        });
                        ResolvedPick::Match { select_item: Some(select_item), hit }
                    } else {
                        // 4. Visible Construction Geometry & Origin Items (Point -> Axis -> Plane)
                        let origin_sz = origin_size_for_session(s);
                        let construction = extract_scene_construction(s, &world, origin_sz);
                        let origin_items = extract_origin_items(s, origin_sz);

                        enum DatumPoint<'a> {
                            Construction(&'a SceneConstructionItem),
                            Origin(&'a SceneOriginItem),
                        }
                        let mut best_datum_pt: Option<(f64, f64, DatumPoint<'_>)> = None;
                        for c in construction.iter().filter(|c| c.visible && matches!(c.detail, SceneConstructionDetail::Point)) {
                            if let Some((depth, dist)) = ray_point_distance(ro, rd, c.origin)
                                && not_occluded_wire(depth)
                                && dist <= tol_at(depth) * 1.2
                                && best_datum_pt
                                    .as_ref()
                                    .is_none_or(|(bd, bdepth, _)| dist < *bd - 1e-9 || ((dist - *bd).abs() <= 1e-9 && depth < *bdepth))
                            {
                                best_datum_pt = Some((dist, depth, DatumPoint::Construction(c)));
                            }
                        }
                        for o in origin_items.iter().filter(|o| o.visible && matches!(o.detail, SceneOriginDetail::Point)) {
                            if let Some((depth, dist)) = ray_point_distance(ro, rd, o.origin)
                                && not_occluded_wire(depth)
                                && dist <= tol_at(depth) * 1.2
                                && best_datum_pt
                                    .as_ref()
                                    .is_none_or(|(bd, bdepth, _)| dist < *bd - 1e-9 || ((dist - *bd).abs() <= 1e-9 && depth < *bdepth))
                            {
                                best_datum_pt = Some((dist, depth, DatumPoint::Origin(o)));
                            }
                        }

                        if let Some((_dist, depth, dp)) = best_datum_pt {
                            match dp {
                                DatumPoint::Construction(c) => {
                                    let hit = json!({
                                        "kind": "construction_point",
                                        "label": format!("Construction Point · {}", c.name),
                                        "construction_name": c.name,
                                        "feature_id": c.feature_id.to_string(),
                                        "feature_name": c.name,
                                        "node_id": c.node_id,
                                        "point": vec3_f64(c.origin),
                                        "depth": depth,
                                        "highlight_points": flatten_points_f32(&[c.origin]),
                                    });
                                    ResolvedPick::Match { select_item: Some(json!({ "type": "construction_point", "name": c.name })), hit }
                                }
                                DatumPoint::Origin(o) => {
                                    let sel = if o.select_name == "O" {
                                        json!({ "type": "vertex", "body": "", "point": [0.0, 0.0, 0.0] })
                                    } else {
                                        json!({ "type": "construction_point", "name": o.select_name })
                                    };
                                    let hit = json!({
                                        "kind": "origin_item",
                                        "item_kind": "point",
                                        "label": format!("Origin {}", o.label),
                                        "construction_name": o.select_name,
                                        "node_id": o.node_id,
                                        "point": vec3_f64(o.origin),
                                        "depth": depth,
                                        "highlight_points": flatten_points_f32(&[o.origin]),
                                    });
                                    ResolvedPick::Match { select_item: Some(sel), hit }
                                }
                            }
                        } else {
                            enum DatumAxis<'a> {
                                Construction(&'a SceneConstructionItem, [Vec3; 2], Vec3),
                                Origin(&'a SceneOriginItem, [Vec3; 2], Vec3),
                            }
                            let mut best_axis: Option<(f64, f64, Vec3, DatumAxis<'_>)> = None;
                            for c in &construction {
                                let SceneConstructionDetail::Axis { dir, endpoints } = &c.detail else { continue };
                                if !c.visible {
                                    continue;
                                }
                                if let Some((depth, dist, hit_pt)) = ray_segment_closest(ro, rd, endpoints[0], endpoints[1])
                                    && not_occluded_wire(depth)
                                    && dist <= tol_at(depth)
                                    && best_axis
                                        .as_ref()
                                        .is_none_or(|(bd, bdepth, ..)| dist < *bd - 1e-9 || ((dist - *bd).abs() <= 1e-9 && depth < *bdepth))
                                {
                                    best_axis = Some((dist, depth, hit_pt, DatumAxis::Construction(c, *endpoints, *dir)));
                                }
                            }
                            for o in &origin_items {
                                let SceneOriginDetail::Axis { dir, endpoints, .. } = &o.detail else { continue };
                                if !o.visible {
                                    continue;
                                }
                                if let Some((depth, dist, hit_pt)) = ray_segment_closest(ro, rd, endpoints[0], endpoints[1])
                                    && not_occluded_wire(depth)
                                    && dist <= tol_at(depth)
                                    && best_axis
                                        .as_ref()
                                        .is_none_or(|(bd, bdepth, ..)| dist < *bd - 1e-9 || ((dist - *bd).abs() <= 1e-9 && depth < *bdepth))
                                {
                                    best_axis = Some((dist, depth, hit_pt, DatumAxis::Origin(o, *endpoints, *dir)));
                                }
                            }

                            if let Some((_dist, depth, hit_pt, da)) = best_axis {
                                match da {
                                    DatumAxis::Construction(c, endpoints, dir) => {
                                        let hit = json!({
                                            "kind": "construction_axis",
                                            "label": format!("Construction Axis · {}", c.name),
                                            "construction_name": c.name,
                                            "feature_id": c.feature_id.to_string(),
                                            "feature_name": c.name,
                                            "node_id": c.node_id,
                                            "point": vec3_f64(hit_pt),
                                            "normal": vec3_f64(dir),
                                            "depth": depth,
                                            "highlight_points": flatten_points_f32(&endpoints),
                                        });
                                        ResolvedPick::Match { select_item: Some(json!({ "type": "axis", "name": c.name })), hit }
                                    }
                                    DatumAxis::Origin(o, endpoints, dir) => {
                                        let hit = json!({
                                            "kind": "origin_item",
                                            "item_kind": "axis",
                                            "label": format!("Origin {}", o.label),
                                            "construction_name": o.select_name,
                                            "node_id": o.node_id,
                                            "point": vec3_f64(hit_pt),
                                            "normal": vec3_f64(dir),
                                            "depth": depth,
                                            "highlight_points": flatten_points_f32(&endpoints),
                                        });
                                        ResolvedPick::Match { select_item: Some(json!({ "type": "axis", "name": o.select_name })), hit }
                                    }
                                }
                            } else {
                                enum DatumPlane<'a> {
                                    Construction(&'a SceneConstructionItem, [Vec3; 4]),
                                    Origin(&'a SceneOriginItem, [Vec3; 4]),
                                }
                                let mut best_plane: Option<(f64, Vec3, Vec3, DatumPlane<'_>)> = None;
                                for c in &construction {
                                    let SceneConstructionDetail::Plane { quad, .. } = &c.detail else { continue };
                                    if !c.visible {
                                        continue;
                                    }
                                    let approx_depth = (c.origin - ro).dot(rd).max(1.0);
                                    if let Some((depth, hit_pt, normal)) = ray_quad_intersect(ro, rd, *quad, tol_at(approx_depth))
                                        && not_occluded_plane(depth)
                                        && best_plane.as_ref().is_none_or(|(bdepth, ..)| depth < *bdepth)
                                    {
                                        best_plane = Some((depth, hit_pt, normal, DatumPlane::Construction(c, *quad)));
                                    }
                                }
                                for o in &origin_items {
                                    let SceneOriginDetail::Plane { quad, .. } = &o.detail else { continue };
                                    if !o.visible {
                                        continue;
                                    }
                                    let approx_depth = (o.origin - ro).dot(rd).max(1.0);
                                    if let Some((depth, hit_pt, normal)) = ray_quad_intersect(ro, rd, *quad, tol_at(approx_depth))
                                        && not_occluded_plane(depth)
                                        && best_plane.as_ref().is_none_or(|(bdepth, ..)| depth < *bdepth)
                                    {
                                        best_plane = Some((depth, hit_pt, normal, DatumPlane::Origin(o, *quad)));
                                    }
                                }

                                if let Some((depth, hit_pt, normal, dpl)) = best_plane {
                                    match dpl {
                                        DatumPlane::Construction(c, quad) => {
                                            let hit = json!({
                                                "kind": "construction_plane",
                                                "label": format!("Construction Plane · {}", c.name),
                                                "construction_name": c.name,
                                                "feature_id": c.feature_id.to_string(),
                                                "feature_name": c.name,
                                                "node_id": c.node_id,
                                                "point": vec3_f64(hit_pt),
                                                "normal": vec3_f64(normal),
                                                "depth": depth,
                                                "highlight_quad": flatten_points_f32(&quad),
                                            });
                                            ResolvedPick::Match { select_item: Some(json!({ "type": "plane", "name": c.name })), hit }
                                        }
                                        DatumPlane::Origin(o, quad) => {
                                            let hit = json!({
                                                "kind": "origin_item",
                                                "item_kind": "plane",
                                                "label": format!("Origin {}", o.label),
                                                "construction_name": o.select_name,
                                                "node_id": o.node_id,
                                                "point": vec3_f64(hit_pt),
                                                "normal": vec3_f64(normal),
                                                "depth": depth,
                                                "highlight_quad": flatten_points_f32(&quad),
                                            });
                                            ResolvedPick::Match { select_item: Some(json!({ "type": "plane", "name": o.select_name })), hit }
                                        }
                                    }
                                } else {
                                    // 5. Visible Joint markers
                                    let joints = extract_scene_joints(s);
                                    let glyph_len = (origin_sz * 0.7).max(2.0);
                                    let mut best_joint: Option<(f64, f64, &SceneJointItem)> = None;
                                    for j in joints.iter().filter(|j| j.visible) {
                                        let seg_end = j.origin + j.axis * glyph_len;
                                        let pt_cand = ray_point_distance(ro, rd, j.origin);
                                        let seg_cand = ray_segment_closest(ro, rd, j.origin, seg_end).map(|(d, dist, _)| (d, dist));
                                        let cand = match (pt_cand, seg_cand) {
                                            (Some(a), Some(b)) => Some(if a.1 <= b.1 { a } else { b }),
                                            (Some(a), None) => Some(a),
                                            (None, Some(b)) => Some(b),
                                            (None, None) => None,
                                        };
                                        if let Some((depth, dist)) = cand
                                            && not_occluded_wire(depth)
                                            && dist <= tol_at(depth) * 1.5
                                            && best_joint
                                                .is_none_or(|(bd, bdepth, _)| dist < bd - 1e-9 || ((dist - bd).abs() <= 1e-9 && depth < bdepth))
                                        {
                                            best_joint = Some((dist, depth, j));
                                        }
                                    }

                                    if let Some((_dist, depth, j)) = best_joint {
                                        let axis_end = j.origin + j.axis * glyph_len;
                                        let hit = json!({
                                            "kind": "joint",
                                            "label": format!("Joint · {}", j.name),
                                            "joint_id": j.id,
                                            "joint_name": j.name,
                                            "joint_kind": j.kind,
                                            "node_id": j.node_id,
                                            "point": vec3_f64(j.origin),
                                            "normal": vec3_f64(j.axis),
                                            "depth": depth,
                                            "highlight_points": flatten_points_f32(&[j.origin, axis_end]),
                                        });
                                        ResolvedPick::Match { select_item: None, hit }
                                    } else if let Some(body_name) = raw_hit.get("body").and_then(Value::as_str).map(str::to_string) {
                                        // 6. Exact B-rep Face (or Body fallback) from view.pick
                                        let face = raw_hit.get("face").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
                                        let point = raw_hit.get("point").cloned();
                                        let select_item = match (face, point.as_ref()) {
                                            (Some(face_idx), Some(pt)) => {
                                                json!({ "type": "face", "body": body_name, "index": face_idx, "point": pt })
                                            }
                                            _ => json!({ "type": "body", "name": body_name }),
                                        };
                                        let body_ref = world.body(&body_name);
                                        let owner_feature = body_ref.and_then(|b| body_owning_feature(s, b));
                                        let face_name = body_ref.and_then(|b| {
                                            let idx = face?;
                                            let names = solidcraft_engine::doc::naming::face_names(b);
                                            names.get(idx).filter(|n| !n.is_empty()).cloned()
                                        });
                                        let kind = if face.is_some() { "face" } else { "body" };
                                        let label = match (face, &face_name) {
                                            (_, Some(fname)) => format!("Face \"{fname}\" · {body_name}"),
                                            (Some(idx), None) => format!("Face #{idx} · {body_name}"),
                                            (None, None) => format!("Body \"{body_name}\""),
                                        };

                                        let mut hit_obj = serde_json::Map::new();
                                        hit_obj.insert("kind".to_string(), json!(kind));
                                        hit_obj.insert("label".to_string(), json!(label));
                                        hit_obj.insert("body".to_string(), json!(body_name));
                                        hit_obj.insert("node_id".to_string(), json!(format!("b:{body_name}")));
                                        hit_obj.insert("face".to_string(), face.map_or(Value::Null, |f| json!(f)));
                                        if let Some(fname) = face_name {
                                            hit_obj.insert("face_name".to_string(), json!(fname));
                                        }
                                        if let Some(pt) = point {
                                            hit_obj.insert("point".to_string(), pt);
                                        }
                                        if let Some(normal) = raw_hit.get("normal") {
                                            hit_obj.insert("normal".to_string(), normal.clone());
                                        }
                                        if let Some(depth) = raw_hit.get("depth") {
                                            hit_obj.insert("depth".to_string(), depth.clone());
                                        }
                                        if let Some(occurrence) = raw_hit.get("occurrence") {
                                            hit_obj.insert("occurrence".to_string(), occurrence.clone());
                                        }
                                        if let Some(occ_name) = raw_hit.get("occurrence_name") {
                                            hit_obj.insert("occurrence_name".to_string(), occ_name.clone());
                                        }
                                        if let Some(component) = raw_hit.get("component") {
                                            hit_obj.insert("component".to_string(), component.clone());
                                        }
                                        hit_obj.insert("feature_id".to_string(), owner_feature.as_ref().map_or(Value::Null, |(id, _)| json!(id)));
                                        hit_obj
                                            .insert("feature_name".to_string(), owner_feature.as_ref().map_or(Value::Null, |(_, name)| json!(name)));
                                        ResolvedPick::Match { select_item: Some(select_item), hit: Value::Object(hit_obj) }
                                    } else {
                                        ResolvedPick::Miss
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };

    let hit_val = match resolved {
        ResolvedPick::Miss => {
            if !additive {
                vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("select.clear", &json!({})).map_err(|e| e.to_string()))?;
                state.last_fingerprint = session_fingerprint(&mut state.headless.borrow_mut());
                return Ok(json!({ "hit": null, "selection": [] }));
            }
            let sel_json = {
                let h = state.headless.borrow();
                serde_json::to_value(&h.session.selection).map_err(|e| e.to_string())?
            };
            return Ok(json!({ "hit": null, "selection": sel_json }));
        }
        ResolvedPick::Match { select_item, hit } => {
            if let Some(item) = select_item {
                let set_params = json!({
                    "items": [item],
                    "add": additive,
                });
                vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("select.set", &set_params).map_err(|e| e.to_string()))?;
            } else if !additive {
                vfs::scoped(Some(scope_now), || state.headless.borrow_mut().session.execute("select.clear", &json!({})).map_err(|e| e.to_string()))?;
            }
            state.last_fingerprint = session_fingerprint(&mut state.headless.borrow_mut());
            hit
        }
    };

    let selection_val = {
        let h = state.headless.borrow();
        serde_json::to_value(&h.session.selection).map_err(|e| e.to_string())?
    };

    Ok(json!({
        "hit": hit_val,
        "selection": selection_val,
    }))
}
