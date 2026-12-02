//! Host CAD server (`solidcraft-cli serve`): browser viewer, REST/SSE API, `/mcp` Streamable HTTP,
//! and host-side AI agent runner on one live `Session`.

mod agent;
mod discover;
mod http;
mod session;
pub mod viewer;

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufReader};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use solidcraft_engine::schema::ParamCheck;
use solidcraft_mcp::Options as McpOptions;

use agent::{AgentConfig, AgentHandle, AgentMode, ApprovalMode};
use http::{
    CorsPolicy, HeadError, MAX_BODY_BYTES, MAX_UPLOAD_BODY_BYTES, McpPostFormat, ResponseMeta, TimedStream, WRITE_TIMEOUT, close_stream,
    ensure_empty_body, is_json_content_type, negotiate_mcp_post_format, read_request_body, read_request_head, write_all_deadline, write_bytes,
    write_empty, write_json, write_mcp_sse_single, write_sse_comment, write_sse_event, write_sse_headers, write_unauthorized,
};
use session::{EngineHandle, EngineInit, SceneResponse, SnapshotQuery, default_data_dir, spawn_engine, validate_upload_filename};

const TOKEN_ENV: &str = "SOLIDCRAFT_SERVE_TOKEN";
const MIN_TOKEN_LEN: usize = 32;
const MAX_TOKEN_FILE_BYTES: u64 = 4096;
const MAX_CONNECTIONS: usize = 64;
const MAX_MCP_SESSIONS: usize = 256;
const MCP_SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const ACCEPT_POLL: Duration = Duration::from_millis(10);
const SSE_POLL: Duration = Duration::from_millis(50);
const SSE_KEEPALIVE: Duration = Duration::from_secs(15);

#[derive(Clone)]
struct AuthState {
    enabled: bool,
    token_sha256: [u8; 32],
}

impl AuthState {
    fn disabled() -> Self {
        Self { enabled: false, token_sha256: [0u8; 32] }
    }

    fn from_token(token: &str) -> Self {
        Self { enabled: true, token_sha256: Sha256::digest(token.as_bytes()).into() }
    }

    fn verify(&self, presented: &str) -> bool {
        if !self.enabled {
            return true;
        }
        let digest: [u8; 32] = Sha256::digest(presented.as_bytes()).into();
        let diff = self.token_sha256.iter().zip(digest.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b));
        std::hint::black_box(diff) == 0
    }
}

struct McpSessionStore {
    sessions: HashMap<String, Instant>,
    max_sessions: usize,
}

impl McpSessionStore {
    fn new(max_sessions: usize) -> Self {
        Self { sessions: HashMap::new(), max_sessions }
    }

    fn create(&mut self) -> Option<String> {
        if self.sessions.len() >= self.max_sessions {
            let now = Instant::now();
            self.sessions.retain(|_, last| now.saturating_duration_since(*last) < MCP_SESSION_TTL);
            if self.sessions.len() >= self.max_sessions {
                return None;
            }
        }
        for _ in 0..8 {
            let sid = random_hex_id();
            if !self.sessions.contains_key(&sid) {
                self.sessions.insert(sid.clone(), Instant::now());
                return Some(sid);
            }
        }
        None
    }

    fn touch(&mut self, id: &str) -> bool {
        if let Some(last) = self.sessions.get_mut(id) {
            *last = Instant::now();
            true
        } else {
            false
        }
    }

    fn remove(&mut self, id: &str) -> bool {
        self.sessions.remove(id).is_some()
    }
}

fn random_hex_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0u128, |d| d.as_nanos());
    let mut hasher = Sha256::new();
    for lane in 0..4u64 {
        let mut rh = RandomState::new().build_hasher();
        rh.write_u64(lane);
        rh.write_u64(seq);
        rh.write_u32(pid);
        rh.write_u128(nanos);
        hasher.update(rh.finish().to_le_bytes());
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[derive(Default)]
struct ActiveStreams {
    next_id: AtomicU64,
    streams: Mutex<Vec<(u64, TcpStream)>>,
}

impl ActiveStreams {
    fn lock(&self) -> MutexGuard<'_, Vec<(u64, TcpStream)>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn insert(&self, stream: &TcpStream) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(cloned) = stream.try_clone() {
            self.lock().push((id, cloned));
        }
        id
    }

    fn remove(&self, id: u64) {
        self.lock().retain(|(entry_id, _)| *entry_id != id);
    }

    fn close_all(&self) {
        for (_, stream) in self.lock().drain(..) {
            close_stream(&stream);
        }
    }
}

struct ConnectionGuard<'a> {
    shared: &'a ServerShared,
    stream_id: u64,
}

impl Drop for ConnectionGuard<'_> {
    fn drop(&mut self) {
        self.shared.open_connections.fetch_sub(1, Ordering::Relaxed);
        self.shared.active_streams.remove(self.stream_id);
    }
}

struct ServerShared {
    auth: AuthState,
    cors: CorsPolicy,
    engine: EngineHandle,
    agent: AgentHandle,
    shutdown: Arc<AtomicBool>,
    mcp_sessions: Mutex<McpSessionStore>,
    open_connections: AtomicUsize,
    active_streams: ActiveStreams,
}

impl ServerShared {
    fn mcp_sessions(&self) -> MutexGuard<'_, McpSessionStore> {
        self.mcp_sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct ServeArgs {
    input_path: Option<String>,
    dir: Option<PathBuf>,
    listen: SocketAddr,
    token_file: Option<PathBuf>,
    no_token: bool,
    agent_cmd: Option<String>,
    agent_args: Vec<String>,
    api_url: Option<String>,
    api_model: Option<String>,
    api_key_env: Option<String>,
    approval: ApprovalMode,
    render_gpu: bool,
    allow_origins: Vec<String>,
    param_check: ParamCheck,
    compact: bool,
}

fn take_flag_value(args: &[String], i: &mut usize, name: &str) -> Result<String, String> {
    let arg = &args[*i];
    if let Some(rest) = arg.strip_prefix(&format!("{name}=")) {
        if rest.is_empty() {
            return Err(format!("serve: {name} needs a value"));
        }
        *i += 1;
        return Ok(rest.to_string());
    }
    let Some(val) = args.get(*i + 1) else {
        return Err(format!("serve: {name} needs a value"));
    };
    if name != "--agent-arg" && val.starts_with("--") {
        return Err(format!("serve: {name} needs a value"));
    }
    *i += 2;
    Ok(val.clone())
}

fn set_once(slot: &mut Option<String>, val: String, flag: &str) -> Result<(), String> {
    if slot.replace(val).is_some() { Err(format!("serve: {flag} may be given only once")) } else { Ok(()) }
}

fn parse_listen_addr(raw: &str) -> Result<SocketAddr, String> {
    let trimmed = raw.trim();
    if let Some((host, port_str)) = trimmed.rsplit_once(':')
        && host.eq_ignore_ascii_case("localhost")
    {
        let port = port_str.parse::<u16>().map_err(|_| format!("serve: invalid --listen address `{raw}`"))?;
        return Ok(SocketAddr::from(([127, 0, 0, 1], port)));
    }
    trimmed.parse::<SocketAddr>().map_err(|_| format!("serve: invalid --listen address `{raw}` (expected IP:PORT, e.g. 127.0.0.1:8787)"))
}

fn validate_token(token: &str, source: &str) -> Result<(), String> {
    if token.is_empty() {
        return Err(format!("serve: {source}: bearer token is empty"));
    }
    if token.len() < MIN_TOKEN_LEN {
        return Err(format!("serve: {source}: bearer token must be at least {MIN_TOKEN_LEN} characters"));
    }
    if !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!("serve: {source}: bearer token must contain only printable ASCII without whitespace"));
    }
    Ok(())
}

fn resolve_token(token_file: Option<&Path>) -> Result<(String, &'static str), String> {
    if let Some(path) = token_file {
        use std::io::Read as _;
        let file = std::fs::File::open(path).map_err(|e| format!("serve: --token-file {}: {e}", path.display()))?;
        let mut text = String::new();
        file.take(MAX_TOKEN_FILE_BYTES + 1).read_to_string(&mut text).map_err(|e| format!("serve: --token-file {}: {e}", path.display()))?;
        if text.len() as u64 > MAX_TOKEN_FILE_BYTES {
            return Err(format!("serve: --token-file {}: file exceeds {MAX_TOKEN_FILE_BYTES} bytes", path.display()));
        }
        let token = text.trim();
        validate_token(token, "--token-file")?;
        return Ok((token.to_string(), "token-file"));
    }
    match std::env::var(TOKEN_ENV) {
        Ok(raw) => {
            let token = raw.trim();
            if token.is_empty() {
                return Err(format!("serve: {TOKEN_ENV} is empty"));
            }
            validate_token(token, TOKEN_ENV)?;
            Ok((token.to_string(), TOKEN_ENV))
        }
        Err(std::env::VarError::NotPresent) => Err(format!(
            "serve: bearer token required; set {TOKEN_ENV} or pass --token-file FILE (at least {MIN_TOKEN_LEN} chars), or pass --no-token on loopback"
        )),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("serve: {TOKEN_ENV} is not valid UTF-8")),
    }
}

fn parse_serve_args(args: &[String]) -> Result<ServeArgs, String> {
    let mut input_path = None;
    let mut dir = None;
    let mut listen_raw = None;
    let mut token_file = None;
    let mut no_token = false;
    let mut agent_cmd = None;
    let mut agent_args = Vec::new();
    let mut api_url = None;
    let mut api_model = None;
    let mut api_key_env = None;
    let mut approval_raw = None;
    let mut render_gpu = false;
    let mut allow_origins = Vec::new();
    let mut param_check_raw = None;
    let mut compact = false;

    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let key = arg.split_once('=').map_or(arg.as_str(), |(k, _)| k);
        match key {
            "--token" => {
                return Err(format!("serve: --token is not allowed for security; use --token-file FILE or {TOKEN_ENV}"));
            }
            "--in" => set_once(&mut input_path, take_flag_value(args, &mut i, "--in")?, "--in")?,
            "--dir" => set_once(&mut dir, take_flag_value(args, &mut i, "--dir")?, "--dir")?,
            "--listen" => set_once(&mut listen_raw, take_flag_value(args, &mut i, "--listen")?, "--listen")?,
            "--token-file" => set_once(&mut token_file, take_flag_value(args, &mut i, "--token-file")?, "--token-file")?,
            "--no-token" => {
                if arg.contains('=') {
                    return Err("serve: --no-token takes no value".into());
                }
                no_token = true;
                i += 1;
            }
            "--agent-cmd" => set_once(&mut agent_cmd, take_flag_value(args, &mut i, "--agent-cmd")?, "--agent-cmd")?,
            "--agent-arg" => agent_args.push(take_flag_value(args, &mut i, "--agent-arg")?),
            "--api-url" => set_once(&mut api_url, take_flag_value(args, &mut i, "--api-url")?, "--api-url")?,
            "--api-model" => set_once(&mut api_model, take_flag_value(args, &mut i, "--api-model")?, "--api-model")?,
            "--api-key-env" => set_once(&mut api_key_env, take_flag_value(args, &mut i, "--api-key-env")?, "--api-key-env")?,
            "--approval" => set_once(&mut approval_raw, take_flag_value(args, &mut i, "--approval")?, "--approval")?,
            "--render-gpu" => {
                if arg.contains('=') {
                    return Err("serve: --render-gpu takes no value".into());
                }
                render_gpu = true;
                i += 1;
            }
            "--allow-origin" => allow_origins.push(take_flag_value(args, &mut i, "--allow-origin")?),
            "--param-check" => set_once(&mut param_check_raw, take_flag_value(args, &mut i, "--param-check")?, "--param-check")?,
            "--compact" => {
                if arg.contains('=') {
                    return Err("serve: --compact takes no value".into());
                }
                compact = true;
                i += 1;
            }
            other => return Err(format!("serve doesn't take {other}")),
        }
    }

    let listen = match listen_raw.as_deref() {
        Some(raw) => parse_listen_addr(raw)?,
        None => SocketAddr::from(([127, 0, 0, 1], 8787)),
    };

    if token_file.is_some() && no_token {
        return Err("serve: use either --token-file or --no-token, not both".into());
    }
    if no_token && !listen.ip().is_loopback() {
        return Err(format!("serve: --no-token is only allowed on loopback addresses, not {listen}"));
    }

    let dir_path = match dir {
        Some(d) => {
            let p = PathBuf::from(&d);
            if !p.is_dir() {
                return Err(format!("serve: --dir `{d}` is not an existing directory"));
            }
            Some(p)
        }
        None => None,
    };

    if agent_cmd.is_none() && !agent_args.is_empty() {
        return Err("serve: --agent-arg requires --agent-cmd".into());
    }
    let has_api = api_url.is_some() || api_model.is_some() || api_key_env.is_some();
    if agent_cmd.is_some() && has_api {
        return Err("serve: use either --agent-cmd or --api-url/--api-model, not both".into());
    }
    if api_url.is_some() != api_model.is_some() {
        return Err("serve: --api-url and --api-model must be given together".into());
    }
    if api_key_env.is_some() && api_url.is_none() {
        return Err("serve: --api-key-env requires --api-url and --api-model".into());
    }

    let approval = match approval_raw.as_deref() {
        Some(raw) => ApprovalMode::parse(raw).ok_or_else(|| format!("serve: --approval wants auto or ask, not `{raw}`"))?,
        None => ApprovalMode::Auto,
    };

    let param_check = match param_check_raw.as_deref() {
        Some(raw) => ParamCheck::parse(raw).ok_or_else(|| format!("serve: --param-check wants off, warn or strict, not `{raw}`"))?,
        None => ParamCheck::Off,
    };

    Ok(ServeArgs {
        input_path,
        dir: dir_path,
        listen,
        token_file: token_file.map(PathBuf::from),
        no_token,
        agent_cmd,
        agent_args,
        api_url,
        api_model,
        api_key_env,
        approval,
        render_gpu,
        allow_origins,
        param_check,
        compact,
    })
}

pub fn run(args: &[String]) -> Result<(), String> {
    let parsed = parse_serve_args(args)?;

    let (auth, raw_token, auth_desc) = if parsed.no_token {
        (AuthState::disabled(), None, "none (loopback --no-token)")
    } else {
        let (token, src) = resolve_token(parsed.token_file.as_deref())?;
        let auth = AuthState::from_token(&token);
        (auth, Some(token), src)
    };

    let listener = TcpListener::bind(parsed.listen).map_err(|e| format!("serve: bind {}: {e}", parsed.listen))?;
    let local_addr = listener.local_addr().map_err(|e| format!("serve: local_addr: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| format!("serve: set_nonblocking: {e}"))?;

    let mut mcp_options = McpOptions::from_args_and_env(&[]).unwrap_or_default();
    if parsed.compact {
        mcp_options.compact = true;
    }

    let work_dir = parsed.dir.clone().unwrap_or_else(|| default_data_dir(parsed.input_path.as_deref()));

    let (engine, engine_thread) = spawn_engine(EngineInit {
        input_path: parsed.input_path,
        dir: parsed.dir,
        param_check: parsed.param_check,
        render_gpu: parsed.render_gpu,
        mcp_options,
    })?;

    let mode = if parsed.api_url.is_some() {
        AgentMode::Api
    } else if parsed.agent_cmd.is_some() {
        AgentMode::Cmd
    } else {
        AgentMode::Direct
    };

    let mcp_url = match local_addr {
        SocketAddr::V4(v4) if v4.ip().is_unspecified() => format!("http://127.0.0.1:{}/mcp", v4.port()),
        SocketAddr::V4(v4) => format!("http://{}:{}/mcp", v4.ip(), v4.port()),
        SocketAddr::V6(v6) if v6.ip().is_unspecified() => format!("http://[::1]:{}/mcp", v6.port()),
        SocketAddr::V6(v6) => format!("http://[{}]:{}/mcp", v6.ip(), v6.port()),
    };

    let shutdown = Arc::new(AtomicBool::new(false));
    let agent = AgentHandle::new(
        AgentConfig {
            mode,
            approval: parsed.approval,
            api_url: parsed.api_url,
            api_model: parsed.api_model,
            api_key_env: parsed.api_key_env,
            agent_cmd: parsed.agent_cmd,
            agent_args: parsed.agent_args,
            work_dir: Some(work_dir),
            mcp_url,
            mcp_token: raw_token,
        },
        engine.clone(),
        Arc::clone(&shutdown),
    );

    let base_url = match local_addr {
        SocketAddr::V4(v4) => format!("http://{}:{}", v4.ip(), v4.port()),
        SocketAddr::V6(v6) => format!("http://[{}]:{}", v6.ip(), v6.port()),
    };
    solidcraft_engine::note!(
        "solidcraft serve: listening on {base_url} (agent={}, approval={}, auth={auth_desc})",
        mode.as_str(),
        parsed.approval.as_str()
    );

    let shared = Arc::new(ServerShared {
        auth,
        cors: CorsPolicy { allowed_origins: parsed.allow_origins, is_loopback_listener: local_addr.ip().is_loopback() },
        engine,
        agent,
        shutdown: Arc::clone(&shutdown),
        mcp_sessions: Mutex::new(McpSessionStore::new(MAX_MCP_SESSIONS)),
        open_connections: AtomicUsize::new(0),
        active_streams: ActiveStreams::default(),
    });

    std::thread::scope(|scope| {
        loop {
            if shared.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(ACCEPT_POLL);
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            if shared.shutdown.load(Ordering::SeqCst) {
                drop(stream);
                break;
            }
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_nodelay(true);
            let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));

            if shared.open_connections.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
                shared.open_connections.fetch_sub(1, Ordering::Relaxed);
                let mut stream = stream;
                let _ = write_json(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    &json!({"error": "too many concurrent connections"}),
                    &ResponseMeta::close(None),
                );
                close_stream(&stream);
                continue;
            }

            let stream_id = shared.active_streams.insert(&stream);
            let guard = ConnectionGuard { shared: &shared, stream_id };
            if shared.shutdown.load(Ordering::SeqCst) {
                drop(guard);
                close_stream(&stream);
                break;
            }

            let err_stream = stream.try_clone().ok();
            let conn_shared = Arc::clone(&shared);
            let spawn_res = std::thread::Builder::new().name("solidcraft-serve-conn".to_string()).spawn_scoped(scope, move || {
                let _guard = guard;
                handle_connection(stream, &conn_shared);
            });
            if spawn_res.is_err()
                && let Some(mut s) = err_stream
            {
                let _ = write_json(
                    &mut s,
                    503,
                    "Service Unavailable",
                    &json!({"error": "unable to spawn connection worker"}),
                    &ResponseMeta::close(None),
                );
                close_stream(&s);
            }
        }
        shared.active_streams.close_all();
    });

    drop(shared);
    let _ = engine_thread.join();
    Ok(())
}

fn handle_connection(stream: TcpStream, shared: &ServerShared) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(TimedStream::new(stream, Arc::clone(&shared.shutdown)));

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        let head = match read_request_head(&mut reader) {
            Ok(h) => h,
            Err(HeadError::Eof | HeadError::Io) => break,
            Err(HeadError::BadRequest(msg)) => {
                let _ = write_json(&mut writer, 400, "Bad Request", &json!({"error": msg}), &ResponseMeta::close(None));
                break;
            }
            Err(HeadError::HeadersTooLarge) => {
                let _ = write_json(
                    &mut writer,
                    431,
                    "Request Header Fields Too Large",
                    &json!({"error": "headers too large"}),
                    &ResponseMeta::close(None),
                );
                break;
            }
            Err(HeadError::UnsupportedVersion) => {
                let _ =
                    write_json(&mut writer, 505, "HTTP Version Not Supported", &json!({"error": "HTTP/1.1 required"}), &ResponseMeta::close(None));
                break;
            }
        };

        let host = match shared.cors.check_host(&head) {
            Ok(h) => h,
            Err((code, msg)) => {
                let reason = if code == 403 { "Forbidden" } else { "Bad Request" };
                let _ = write_json(&mut writer, code, reason, &json!({"error": msg}), &ResponseMeta::close(None));
                break;
            }
        };

        let cors_origin = match shared.cors.check_origin(&head, host.as_deref()) {
            Ok(o) => o,
            Err((code, msg)) => {
                let reason = if code == 403 { "Forbidden" } else { "Bad Request" };
                let _ = write_json(&mut writer, code, reason, &json!({"error": msg}), &ResponseMeta::close(None));
                break;
            }
        };

        let keep_alive = head.wants_keep_alive() && !shared.shutdown.load(Ordering::SeqCst);
        let cors = cors_origin.as_deref();

        if head.method == "OPTIONS" {
            if !ensure_empty_body(&head, &mut writer, cors) {
                break;
            }
            let meta = ResponseMeta::new(keep_alive, cors);
            if write_empty(&mut writer, 204, "No Content", &meta).is_err() || !keep_alive {
                break;
            }
            continue;
        }

        let is_public_get = head.method == "GET" && matches!(head.path.as_str(), "/" | "/api/v1/health");
        if is_public_get {
            if !ensure_empty_body(&head, &mut writer, cors) {
                break;
            }
            let meta = ResponseMeta::new(keep_alive, cors);
            let keep = dispatch_request(&head, Vec::new(), &mut writer, shared, meta);
            if !keep || !keep_alive {
                break;
            }
            continue;
        }

        if shared.auth.enabled {
            let authorized = match head.bearer_token() {
                Ok(Some(token)) => shared.auth.verify(token),
                _ => false,
            };
            if !authorized {
                let _ = write_unauthorized(&mut writer, cors);
                break;
            }
        }

        if head.method == "GET" && head.path == "/api/v1/events" {
            if !ensure_empty_body(&head, &mut writer, cors) {
                break;
            }
            let stream = reader.into_inner().into_inner();
            serve_sse(stream, shared, cors);
            break;
        }

        let max_body = if head.method == "POST" && head.path == "/api/v1/files/upload" { MAX_UPLOAD_BODY_BYTES } else { MAX_BODY_BYTES };
        let Some(body) = read_request_body(&head, &mut reader, &mut writer, max_body, cors) else {
            break;
        };

        let meta = ResponseMeta::new(keep_alive, cors);
        let keep = dispatch_request(&head, body, &mut writer, shared, meta);
        if !keep || !keep_alive {
            break;
        }
    }
}

fn serve_sse(mut writer: TcpStream, shared: &ServerShared, cors: Option<&str>) {
    // Subscribe before snapshotting pending approvals so no approval emitted concurrently can be missed.
    let rx = shared.engine.sse().subscribe();
    if write_sse_headers(&mut writer, cors).is_err() {
        return;
    }

    let mut replayed_approvals = HashSet::new();
    for entry in shared.agent.pending_approvals() {
        if write_sse_event(&mut writer, "agent_approval", &entry).is_err() {
            return;
        }
        if let Some(id) = entry.get("id").and_then(Value::as_str) {
            replayed_approvals.insert(id.to_string());
        }
    }

    let mut last_send = Instant::now();
    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        match rx.recv_timeout(SSE_POLL) {
            Ok(ev) => {
                if ev.event == "agent_approval"
                    && let Some(id) = ev.data.get("id").and_then(Value::as_str)
                    && replayed_approvals.remove(id)
                {
                    continue;
                }
                if write_sse_event(&mut writer, ev.event, &ev.data).is_err() {
                    break;
                }
                last_send = Instant::now();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if last_send.elapsed() >= SSE_KEEPALIVE {
                    if write_sse_comment(&mut writer, "keepalive").is_err() {
                        break;
                    }
                    last_send = Instant::now();
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn dispatch_request(head: &http::RequestHead, body: Vec<u8>, writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    match (head.method.as_str(), head.path.as_str()) {
        ("GET", "/") => write_bytes(writer, 200, "OK", "text/html; charset=utf-8", viewer::INDEX_HTML.as_bytes(), &meta).is_ok(),
        ("GET", "/api/v1/health") => write_json(writer, 200, "OK", &json!({"ok": true}), &meta).is_ok(),
        ("GET", "/api/v1/state") => {
            let agent = shared.agent.status_json();
            match shared.engine.state(shared.auth.enabled, agent) {
                Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
                Err(e) => write_json(writer, 500, "Internal Server Error", &json!({"error": e}), &meta).is_ok(),
            }
        }
        ("GET", "/api/v1/scene") => {
            let if_none_match = head.single_header("if-none-match").ok().flatten();
            match shared.engine.scene(if_none_match) {
                Ok(SceneResponse::NotModified { revision }) => {
                    let meta = meta.with_etag(format!("\"rev-{revision}\""));
                    write_empty(writer, 304, "Not Modified", &meta).is_ok()
                }
                Ok(SceneResponse::Data { revision, json_bytes }) => {
                    let meta = meta.with_etag(format!("\"rev-{revision}\""));
                    write_bytes(writer, 200, "OK", "application/json", &json_bytes, &meta).is_ok()
                }
                Err(e) => write_json(writer, 500, "Internal Server Error", &json!({"error": e}), &meta).is_ok(),
            }
        }
        ("GET", "/api/v1/snapshot") => match parse_snapshot_query(&head.query_params()) {
            Ok(query) => match shared.engine.snapshot(query) {
                Ok(png) => write_bytes(writer, 200, "OK", "image/png", &png, &meta).is_ok(),
                Err(e) => write_json(writer, 400, "Bad Request", &json!({"error": e}), &meta).is_ok(),
            },
            Err(e) => write_json(writer, 400, "Bad Request", &json!({"error": e}), &meta).is_ok(),
        },
        ("GET", "/api/v1/agents") => write_json(writer, 200, "OK", &shared.agent.list_agents(), &meta).is_ok(),
        ("POST", "/api/v1/agents/rescan") => write_json(writer, 200, "OK", &shared.agent.rescan_agents(), &meta).is_ok(),
        ("POST", "/api/v1/agents/select") => handle_agents_select(&body, writer, shared, meta),
        ("GET", "/api/v1/chat/history") => {
            let history = shared.agent.history_json();
            write_json(writer, 200, "OK", &history, &meta).is_ok()
        }
        ("POST", "/api/v1/chat") => handle_chat_post(&body, writer, shared, meta),
        ("POST", "/api/v1/chat/stop") => {
            shared.agent.stop();
            write_json(writer, 200, "OK", &json!({"stopped": true}), &meta).is_ok()
        }
        ("POST", "/api/v1/chat/approve") => handle_chat_approve(&body, writer, shared, meta),
        ("POST", "/api/v1/execute") => handle_execute(&body, writer, shared, meta),
        ("POST", "/api/v1/drag") => handle_drag(&body, writer, shared, meta),
        ("POST", "/api/v1/pick") => handle_pick(&body, writer, shared, meta),
        ("GET", "/api/v1/commands") => match shared.engine.commands_json() {
            Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
            Err(e) => write_json(writer, 500, "Internal Server Error", &json!({"error": e}), &meta).is_ok(),
        },
        ("GET", "/api/v1/files") => match shared.engine.list_files() {
            Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
            Err(e) => write_file_error(writer, &e, &meta),
        },
        ("POST", "/api/v1/files/new") => match shared.engine.new_design() {
            Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
            Err(e) => write_json(writer, 400, "Bad Request", &json!({"error": e}), &meta).is_ok(),
        },
        ("POST", "/api/v1/files/open") => handle_files_open(&body, writer, shared, meta),
        ("POST", "/api/v1/files/upload") => handle_files_upload(head, body, writer, shared, meta),
        ("POST", "/api/v1/files/save") => handle_files_save(&body, writer, shared, meta),
        ("GET", "/api/v1/export") => handle_export(head, writer, shared, meta),
        (_, "/mcp") => handle_mcp(head, &body, writer, shared, meta),
        (_, path) if is_known_route(path) => {
            let allow = allowed_methods(path);
            let meta = meta.with_allow(allow);
            write_json(writer, 405, "Method Not Allowed", &json!({"error": "method not allowed"}), &meta).is_ok()
        }
        _ => write_json(writer, 404, "Not Found", &json!({"error": "not found"}), &meta).is_ok(),
    }
}

fn is_known_route(path: &str) -> bool {
    matches!(
        path,
        "/" | "/api/v1/health"
            | "/api/v1/state"
            | "/api/v1/scene"
            | "/api/v1/snapshot"
            | "/api/v1/events"
            | "/api/v1/agents"
            | "/api/v1/agents/rescan"
            | "/api/v1/agents/select"
            | "/api/v1/chat/history"
            | "/api/v1/chat"
            | "/api/v1/chat/stop"
            | "/api/v1/chat/approve"
            | "/api/v1/execute"
            | "/api/v1/drag"
            | "/api/v1/pick"
            | "/api/v1/commands"
            | "/api/v1/files"
            | "/api/v1/files/new"
            | "/api/v1/files/open"
            | "/api/v1/files/upload"
            | "/api/v1/files/save"
            | "/api/v1/export"
            | "/mcp"
    )
}

fn allowed_methods(path: &str) -> &'static str {
    match path {
        "/"
        | "/api/v1/health"
        | "/api/v1/state"
        | "/api/v1/scene"
        | "/api/v1/snapshot"
        | "/api/v1/events"
        | "/api/v1/agents"
        | "/api/v1/chat/history"
        | "/api/v1/commands"
        | "/api/v1/files"
        | "/api/v1/export" => "GET",
        "/api/v1/agents/rescan"
        | "/api/v1/agents/select"
        | "/api/v1/chat"
        | "/api/v1/chat/stop"
        | "/api/v1/chat/approve"
        | "/api/v1/execute"
        | "/api/v1/drag"
        | "/api/v1/pick"
        | "/api/v1/files/new"
        | "/api/v1/files/open"
        | "/api/v1/files/upload"
        | "/api/v1/files/save" => "POST",
        "/mcp" => "POST, DELETE",
        _ => "",
    }
}

fn parse_json_body(body: &[u8]) -> Result<Value, &'static str> {
    serde_json::from_slice(body).map_err(|_| "request body must be valid JSON")
}

fn handle_agents_select(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let payload = match parse_json_body(body) {
        Ok(v) => v,
        Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    };
    match shared.agent.select_agent(&payload) {
        Ok(status) => write_json(writer, 200, "OK", &status, &meta).is_ok(),
        Err((409, msg)) => write_json(writer, 409, "Conflict", &json!({"error": msg}), &meta).is_ok(),
        Err((_, msg)) => write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    }
}

fn handle_chat_post(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let payload = match parse_json_body(body) {
        Ok(v) => v,
        Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    };
    let Some(message) = payload.get("message").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
        return write_json(writer, 400, "Bad Request", &json!({"error": "`message` must be a non-empty string"}), &meta).is_ok();
    };
    let approval_override = match payload.get("approval") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match ApprovalMode::parse(s) {
            Some(mode) => Some(mode),
            None => {
                return write_json(writer, 400, "Bad Request", &json!({"error": "`approval` must be `auto` or `ask`"}), &meta).is_ok();
            }
        },
        Some(_) => {
            return write_json(writer, 400, "Bad Request", &json!({"error": "`approval` must be `auto` or `ask`"}), &meta).is_ok();
        }
    };
    match shared.agent.start_turn(message.to_string(), approval_override) {
        Ok(turn_id) => write_json(writer, 202, "Accepted", &json!({"turn_id": turn_id}), &meta).is_ok(),
        Err((409, msg)) => write_json(writer, 409, "Conflict", &json!({"error": msg}), &meta).is_ok(),
        Err((_, msg)) => write_json(writer, 500, "Internal Server Error", &json!({"error": msg}), &meta).is_ok(),
    }
}

fn handle_chat_approve(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let payload = match parse_json_body(body) {
        Ok(v) => v,
        Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    };
    let Some(id) = payload.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return write_json(writer, 400, "Bad Request", &json!({"error": "`id` is required"}), &meta).is_ok();
    };
    let Some(allow) = payload.get("allow").and_then(Value::as_bool) else {
        return write_json(writer, 400, "Bad Request", &json!({"error": "`allow` boolean is required"}), &meta).is_ok();
    };
    match shared.agent.approve(id, allow) {
        Ok(()) => write_json(writer, 200, "OK", &json!({"ok": true}), &meta).is_ok(),
        Err(msg) => write_json(writer, 404, "Not Found", &json!({"error": msg}), &meta).is_ok(),
    }
}

fn handle_execute(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let payload = match parse_json_body(body) {
        Ok(v) => v,
        Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    };
    let Some(command) = payload.get("command").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
        return write_json(writer, 400, "Bad Request", &json!({"error": "`command` must be a non-empty string"}), &meta).is_ok();
    };
    let params = payload.get("params").cloned().filter(|v| !v.is_null()).unwrap_or_else(|| json!({}));
    match shared.engine.execute(command.to_string(), params) {
        Ok((result, revision)) => write_json(writer, 200, "OK", &json!({"result": result, "revision": revision}), &meta).is_ok(),
        Err(msg) => write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    }
}

fn handle_drag(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let payload = match parse_json_body(body) {
        Ok(v) => v,
        Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    };
    match shared.engine.drag(payload) {
        Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
        Err(msg) => write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    }
}

fn handle_pick(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let payload = match parse_json_body(body) {
        Ok(v) => v,
        Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    };
    match shared.engine.pick(payload) {
        Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
        Err(msg) => write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    }
}

fn write_file_error(writer: &mut TcpStream, msg: &str, meta: &ResponseMeta) -> bool {
    if let Some(rest) = msg.strip_prefix("forbidden:") {
        write_json(writer, 403, "Forbidden", &json!({"error": rest.trim()}), meta).is_ok()
    } else {
        write_json(writer, 400, "Bad Request", &json!({"error": msg}), meta).is_ok()
    }
}

fn handle_files_open(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let payload = match parse_json_body(body) {
        Ok(v) => v,
        Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    };
    let Some(path) = payload.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
        return write_json(writer, 400, "Bad Request", &json!({"error": "`path` must be a non-empty string"}), &meta).is_ok();
    };
    match shared.engine.open_file(path) {
        Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
        Err(msg) => write_file_error(writer, &msg, &meta),
    }
}

fn handle_files_upload(head: &http::RequestHead, body: Vec<u8>, writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let filename = head.query_params().into_iter().find(|(k, _)| k == "name").map(|(_, v)| v).unwrap_or_default();
    let valid_name = match validate_upload_filename(&filename) {
        Ok(name) => name,
        Err(msg) => return write_file_error(writer, &msg, &meta),
    };
    if body.is_empty() {
        return write_file_error(writer, "uploaded file must not be empty", &meta);
    }
    match shared.engine.upload_file(&valid_name, body) {
        Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
        Err(msg) => write_file_error(writer, &msg, &meta),
    }
}

fn handle_files_save(body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let rel_path = if body.is_empty() {
        None
    } else {
        let payload = match parse_json_body(body) {
            Ok(v) => v,
            Err(msg) => return write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
        };
        match payload.get("path") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return write_json(writer, 400, "Bad Request", &json!({"error": "`path` must not be empty"}), &meta).is_ok();
                }
                Some(trimmed.to_string())
            }
            Some(_) => {
                return write_json(writer, 400, "Bad Request", &json!({"error": "`path` must be a string"}), &meta).is_ok();
            }
        }
    };
    match shared.engine.save_file(rel_path.as_deref()) {
        Ok(val) => write_json(writer, 200, "OK", &val, &meta).is_ok(),
        Err(msg) => write_file_error(writer, &msg, &meta),
    }
}

fn handle_export(head: &http::RequestHead, writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    let format = head.query_params().into_iter().find(|(k, _)| k == "format").map(|(_, v)| v).unwrap_or_default();
    let trimmed = format.trim();
    if trimmed.is_empty() {
        return write_json(writer, 400, "Bad Request", &json!({"error": "`format` query parameter is required (step, stl, 3mf, or obj)"}), &meta)
            .is_ok();
    }
    match shared.engine.export_bytes(trimmed) {
        Ok((filename, content_type, bytes)) => write_attachment(writer, content_type, &filename, &bytes, &meta).is_ok(),
        Err(msg) => write_json(writer, 400, "Bad Request", &json!({"error": msg}), &meta).is_ok(),
    }
}

fn write_attachment(writer: &mut TcpStream, content_type: &str, filename: &str, body: &[u8], meta: &ResponseMeta) -> io::Result<()> {
    use std::io::Write as _;
    let mut buf = Vec::with_capacity(256 + body.len());
    let conn = if meta.keep_alive { "keep-alive" } else { "close" };
    let _ = write!(
        buf,
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"{filename}\"\r\nCache-Control: {}\r\nConnection: {conn}\r\n",
        body.len(),
        meta.cache_control,
    );
    if let Some(origin) = meta.cors_origin.as_deref() {
        let _ = write!(
            buf,
            "Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, Accept, Mcp-Session-Id, MCP-Protocol-Version, If-None-Match\r\nAccess-Control-Expose-Headers: ETag, Mcp-Session-Id, Content-Disposition\r\nVary: Origin\r\n"
        );
    }
    buf.extend_from_slice(b"\r\n");
    buf.extend_from_slice(body);
    write_all_deadline(writer, &buf, WRITE_TIMEOUT)
}

fn handle_mcp(head: &http::RequestHead, body: &[u8], writer: &mut TcpStream, shared: &ServerShared, meta: ResponseMeta) -> bool {
    match head.method.as_str() {
        "GET" => {
            match head.single_header("mcp-session-id") {
                Ok(None) => {}
                Ok(Some(sid)) => {
                    if !shared.mcp_sessions().touch(sid) {
                        return write_json(writer, 404, "Not Found", &json!({"error": "session not found"}), &meta).is_ok();
                    }
                }
                Err(()) => {
                    return write_json(writer, 400, "Bad Request", &json!({"error": "duplicate Mcp-Session-Id header"}), &meta).is_ok();
                }
            }
            let meta = meta.with_allow("POST, DELETE");
            write_json(writer, 405, "Method Not Allowed", &json!({"error": "method not allowed"}), &meta).is_ok()
        }
        "DELETE" => {
            let sid = match head.single_header("mcp-session-id") {
                Ok(Some(s)) if !s.is_empty() => s,
                Ok(_) => return write_json(writer, 400, "Bad Request", &json!({"error": "missing Mcp-Session-Id header"}), &meta).is_ok(),
                Err(()) => return write_json(writer, 400, "Bad Request", &json!({"error": "duplicate Mcp-Session-Id header"}), &meta).is_ok(),
            };
            if shared.mcp_sessions().remove(sid) {
                write_empty(writer, 204, "No Content", &meta).is_ok()
            } else {
                write_json(writer, 404, "Not Found", &json!({"error": "session not found"}), &meta).is_ok()
            }
        }
        "POST" => {
            if let Ok(Some(ct)) = head.single_header("content-type")
                && !is_json_content_type(ct)
            {
                return write_json(writer, 415, "Unsupported Media Type", &json!({"error": "Content-Type must be application/json"}), &meta).is_ok();
            }
            let Some(format) = negotiate_mcp_post_format(head.single_header("accept").ok().flatten()) else {
                return write_json(writer, 406, "Not Acceptable", &json!({"error": "Accept must allow application/json"}), &meta).is_ok();
            };

            let req_sid = match head.single_header("mcp-session-id") {
                Ok(sid) => sid.map(str::to_owned),
                Err(()) => {
                    return write_json(writer, 400, "Bad Request", &json!({"error": "duplicate Mcp-Session-Id header"}), &meta).is_ok();
                }
            };
            if let Some(sid) = req_sid.as_deref()
                && !shared.mcp_sessions().touch(sid)
            {
                return write_json(writer, 404, "Not Found", &json!({"error": "session not found"}), &meta).is_ok();
            }

            let Ok(text) = std::str::from_utf8(body) else {
                let err = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error: input is not UTF-8"}});
                return write_json(writer, 400, "Bad Request", &err, &meta.with_session_id(req_sid)).is_ok();
            };
            let parsed: Value = match serde_json::from_str(text) {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}});
                    return write_json(writer, 400, "Bad Request", &err, &meta.with_session_id(req_sid)).is_ok();
                }
            };

            let initializing = parsed
                .as_object()
                .is_some_and(|o| o.get("method").and_then(Value::as_str) == Some("initialize") && o.get("id").is_some_and(|id| !id.is_null()));
            if initializing {
                if req_sid.is_some() {
                    return write_json(writer, 400, "Bad Request", &json!({"error": "initialize must not include Mcp-Session-Id"}), &meta).is_ok();
                }
            } else if req_sid.is_none() {
                return write_json(writer, 400, "Bad Request", &json!({"error": "missing Mcp-Session-Id header"}), &meta).is_ok();
            }

            let reply = match shared.engine.mcp_rpc(parsed) {
                Ok(r) => r,
                Err(e) => {
                    return write_json(writer, 503, "Service Unavailable", &json!({"error": e}), &meta).is_ok();
                }
            };

            let resp_sid = if initializing {
                if reply.as_ref().is_some_and(|r| r.get("result").is_some()) {
                    let Some(sid) = shared.mcp_sessions().create() else {
                        return write_json(writer, 503, "Service Unavailable", &json!({"error": "too many active MCP sessions"}), &meta).is_ok();
                    };
                    Some(sid)
                } else {
                    None
                }
            } else {
                req_sid
            };

            match reply {
                Some(val) => match format {
                    McpPostFormat::Json => write_json(writer, 200, "OK", &val, &meta.with_session_id(resp_sid)).is_ok(),
                    McpPostFormat::Sse => write_mcp_sse_single(writer, resp_sid.as_deref(), &val, &meta).is_ok(),
                },
                None => write_empty(writer, 202, "Accepted", &meta.with_session_id(resp_sid)).is_ok(),
            }
        }
        _ => {
            let meta = meta.with_allow("POST, DELETE");
            write_json(writer, 405, "Method Not Allowed", &json!({"error": "method not allowed"}), &meta).is_ok()
        }
    }
}

fn parse_snapshot_query(params: &[(String, String)]) -> Result<SnapshotQuery, String> {
    let mut q = SnapshotQuery::default();
    let parse_dim = |name: &str, raw: &str| -> Result<u32, String> {
        raw.parse::<u32>()
            .ok()
            .filter(|n| (16..=4096).contains(n))
            .ok_or_else(|| format!("{name} must be an integer between 16 and 4096, not `{raw}`"))
    };
    let parse_f64 = |name: &str, raw: &str| -> Result<f64, String> {
        raw.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{name} must be a finite number, not `{raw}`"))
    };
    for (k, v) in params {
        match k.as_str() {
            "width" => q.width = parse_dim("width", v)?,
            "height" => q.height = parse_dim("height", v)?,
            "view" if !v.is_empty() => q.view = Some(v.clone()),
            "yaw" => q.yaw = Some(parse_f64("yaw", v)?),
            "pitch" => q.pitch = Some(parse_f64("pitch", v)?),
            "distance" => {
                let d = parse_f64("distance", v)?;
                if d <= 0.0 {
                    return Err("distance must be positive".to_string());
                }
                q.distance = Some(d);
            }
            "tx" => q.tx = Some(parse_f64("tx", v)?),
            "ty" => q.ty = Some(parse_f64("ty", v)?),
            "tz" => q.tz = Some(parse_f64("tz", v)?),
            _ => {}
        }
    }
    Ok(q)
}
