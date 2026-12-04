//! Host-side AI agent runner (`direct`, `api`, `cmd` modes) with approval queue, history, and cancellation.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::serve::discover::{self, DiscoveredAgent};
use crate::serve::session::EngineHandle;

const MAX_HISTORY_MESSAGES: usize = 500;
const MAX_LLM_HISTORY_MESSAGES: usize = 80;
const MAX_LLM_HISTORY_BYTES: usize = 256 * 1024;
const MAX_LLM_REPLAY_BYTES: usize = 128 * 1024;
const MAX_COMPACTED_TOOL_CHARS: usize = 512;
const MAX_API_STEPS: usize = 24;
const MAX_API_RESPONSE_BYTES: usize = 8 << 20;
const MAX_HTTP_HEADER_LINE: usize = 64 * 1024;
const MAX_HTTP_CHUNK_LINE: usize = 256;
const API_TIMEOUT: Duration = Duration::from_secs(120);
const CANCEL_POLL: Duration = Duration::from_millis(25);
const DRAIN_AFTER_EXIT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentMode {
    Direct,
    Api,
    Cmd,
}

impl AgentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Api => "api",
            Self::Cmd => "cmd",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalMode {
    Auto,
    Ask,
}

impl ApprovalMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "ask" => Some(Self::Ask),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ask => "ask",
        }
    }
}

#[derive(Clone)]
pub struct AgentConfig {
    pub mode: AgentMode,
    pub approval: ApprovalMode,
    pub api_url: Option<String>,
    pub api_model: Option<String>,
    pub api_key_env: Option<String>,
    pub agent_cmd: Option<String>,
    pub agent_args: Vec<String>,
    pub work_dir: Option<PathBuf>,
    pub mcp_url: String,
    pub mcp_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveAgent {
    id: String,
    name: String,
    mode: AgentMode,
    api_url: Option<String>,
    api_model: Option<String>,
    api_key_env: Option<String>,
    agent_cmd: Option<String>,
    agent_args: Vec<String>,
}

impl ActiveAgent {
    fn direct() -> Self {
        Self {
            id: "direct".to_string(),
            name: "Direct Commands".to_string(),
            mode: AgentMode::Direct,
            api_url: None,
            api_model: None,
            api_key_env: None,
            agent_cmd: None,
            agent_args: Vec::new(),
        }
    }

    fn model_label(&self) -> String {
        match self.mode {
            AgentMode::Direct => "direct".to_string(),
            AgentMode::Api => self.api_model.clone().unwrap_or_else(|| "api".to_string()),
            AgentMode::Cmd => self.agent_cmd.clone().unwrap_or_else(|| "cmd".to_string()),
        }
    }
}

#[derive(Clone, Debug)]
struct CustomAgent {
    id: String,
    name: String,
    kind: AgentMode,
    program: Option<String>,
    args: Vec<String>,
    api_url: Option<String>,
    api_model: Option<String>,
    api_key_env: Option<String>,
}

impl CustomAgent {
    fn to_active(&self) -> ActiveAgent {
        ActiveAgent {
            id: self.id.clone(),
            name: self.name.clone(),
            mode: self.kind,
            api_url: self.api_url.clone(),
            api_model: self.api_model.clone(),
            api_key_env: self.api_key_env.clone(),
            agent_cmd: self.program.clone(),
            agent_args: self.args.clone(),
        }
    }
}

fn cmd_display_name(program: &str) -> String {
    Path::new(program).file_name().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).map_or_else(|| "Custom CLI".to_string(), str::to_string)
}

struct AgentEnv {
    work_dir: Option<PathBuf>,
    mcp_url: String,
    mcp_token: Option<String>,
}

#[derive(Clone)]
struct ApprovalGate {
    state: Arc<(Mutex<Option<bool>>, Condvar)>,
}

impl ApprovalGate {
    fn new() -> Self {
        Self { state: Arc::new((Mutex::new(None), Condvar::new())) }
    }

    fn resolve(&self, allow: bool) {
        let (lock, cv) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = Some(allow);
        cv.notify_all();
    }

    fn wait(&self, cancel: &AtomicBool, shutdown: &AtomicBool) -> Option<bool> {
        let (lock, cv) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(decision) = *guard {
                return Some(decision);
            }
            if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
                return None;
            }
            let (next, _) = cv.wait_timeout(guard, CANCEL_POLL).unwrap_or_else(PoisonError::into_inner);
            guard = next;
        }
    }
}

struct AgentInner {
    active: ActiveAgent,
    discovered: Vec<DiscoveredAgent>,
    custom_agents: Vec<CustomAgent>,
    busy: bool,
    approval: ApprovalMode,
    messages: Vec<Value>,
    llm_history: Vec<Value>,
    pending_approvals: Vec<Value>,
    approval_gates: HashMap<String, ApprovalGate>,
    active_cancel: Option<Arc<AtomicBool>>,
}

impl AgentInner {
    fn status_json(&self) -> Value {
        json!({
            "id": self.active.id,
            "name": self.active.name,
            "mode": self.active.mode.as_str(),
            "model": self.active.model_label(),
            "busy": self.busy,
            "approval": self.approval.as_str(),
        })
    }

    fn list_agents_json(&self) -> Value {
        let mut agents = Vec::with_capacity(1 + self.discovered.len() + self.custom_agents.len());
        agents.push(json!({
            "id": "direct",
            "name": "Direct Commands",
            "kind": "direct",
            "installed": true,
            "login": "ready",
            "program": Value::Null,
            "args": Vec::<String>::new(),
            "api_url": Value::Null,
            "model": Value::Null,
            "api_key_env": Value::Null,
            "install_hint": Value::Null,
        }));

        for item in &self.discovered {
            if self.custom_agents.iter().any(|c| c.id == item.id) {
                continue;
            }
            agents.push(json!({
                "id": item.id,
                "name": item.name,
                "kind": "cli",
                "installed": item.installed,
                "login": item.login.as_str(),
                "program": item.program,
                "args": item.args,
                "api_url": Value::Null,
                "model": Value::Null,
                "api_key_env": Value::Null,
                "install_hint": item.install_hint,
            }));
        }

        for item in &self.custom_agents {
            agents.push(custom_agent_json(item));
        }

        json!({
            "active_id": self.active.id,
            "agents": agents,
        })
    }

    fn upsert_custom(&mut self, custom: CustomAgent) {
        if let Some(existing) = self.custom_agents.iter_mut().find(|c| c.id == custom.id) {
            *existing = custom;
        } else {
            self.custom_agents.push(custom);
        }
    }
}

fn custom_agent_json(item: &CustomAgent) -> Value {
    match item.kind {
        AgentMode::Cmd => {
            let installed = item.program.as_deref().is_some_and(discover::program_exists);
            json!({
                "id": item.id,
                "name": item.name,
                "kind": "cli",
                "installed": installed,
                "login": "unknown",
                "program": item.program,
                "args": item.args,
                "api_url": Value::Null,
                "model": Value::Null,
                "api_key_env": Value::Null,
                "install_hint": Value::Null,
            })
        }
        AgentMode::Api => {
            let login = match item.api_key_env.as_deref() {
                Some(var) if !var.trim().is_empty() => {
                    if std::env::var_os(var).is_some_and(|v| !v.is_empty()) {
                        "key_in_env"
                    } else {
                        "missing"
                    }
                }
                _ => "ready",
            };
            json!({
                "id": item.id,
                "name": item.name,
                "kind": "api",
                "installed": true,
                "login": login,
                "program": Value::Null,
                "args": Vec::<String>::new(),
                "api_url": item.api_url,
                "model": item.api_model,
                "api_key_env": item.api_key_env,
                "install_hint": Value::Null,
            })
        }
        AgentMode::Direct => json!({
            "id": "direct",
            "name": "Direct Commands",
            "kind": "direct",
            "installed": true,
            "login": "ready",
            "program": Value::Null,
            "args": Vec::<String>::new(),
            "api_url": Value::Null,
            "model": Value::Null,
            "api_key_env": Value::Null,
            "install_hint": Value::Null,
        }),
    }
}

#[derive(Clone)]
pub struct AgentHandle {
    env: Arc<AgentEnv>,
    engine: EngineHandle,
    shutdown: Arc<AtomicBool>,
    inner: Arc<Mutex<AgentInner>>,
    next_id: Arc<AtomicU64>,
}

impl AgentHandle {
    pub fn new(config: AgentConfig, engine: EngineHandle, shutdown: Arc<AtomicBool>) -> Self {
        let approval = config.approval;
        let discovered = discover::discover();
        let mut custom_agents = Vec::new();
        let active = match config.mode {
            AgentMode::Direct => ActiveAgent::direct(),
            AgentMode::Api => {
                let name = config.api_model.clone().unwrap_or_else(|| "Custom API".to_string());
                let custom = CustomAgent {
                    id: "custom_api".to_string(),
                    name,
                    kind: AgentMode::Api,
                    program: None,
                    args: Vec::new(),
                    api_url: config.api_url.clone(),
                    api_model: config.api_model.clone(),
                    api_key_env: config.api_key_env.clone(),
                };
                let active = custom.to_active();
                custom_agents.push(custom);
                active
            }
            AgentMode::Cmd => {
                let prog = config.agent_cmd.clone().unwrap_or_else(|| "custom_cli".to_string());
                let name = cmd_display_name(&prog);
                let custom = CustomAgent {
                    id: "custom_cli".to_string(),
                    name,
                    kind: AgentMode::Cmd,
                    program: Some(prog),
                    args: config.agent_args.clone(),
                    api_url: None,
                    api_model: None,
                    api_key_env: None,
                };
                let active = custom.to_active();
                custom_agents.push(custom);
                active
            }
        };
        let env = AgentEnv { work_dir: config.work_dir, mcp_url: config.mcp_url, mcp_token: config.mcp_token };
        Self {
            env: Arc::new(env),
            engine,
            shutdown,
            inner: Arc::new(Mutex::new(AgentInner {
                active,
                discovered,
                custom_agents,
                busy: false,
                approval,
                messages: Vec::new(),
                llm_history: Vec::new(),
                pending_approvals: Vec::new(),
                approval_gates: HashMap::new(),
                active_cancel: None,
            })),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn status_json(&self) -> Value {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.status_json()
    }

    pub fn list_agents(&self) -> Value {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.list_agents_json()
    }

    pub fn rescan_agents(&self) -> Value {
        let fresh = discover::discover();
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.discovered = fresh;
        guard.list_agents_json()
    }

    pub fn select_agent(&self, req: &Value) -> Result<Value, (u16, String)> {
        let Some(obj) = req.as_object() else {
            return Err((400, "request body must be a JSON object".to_string()));
        };

        let approval_override = match obj.get("approval") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(ApprovalMode::parse(s).ok_or_else(|| (400, "`approval` must be `auto` or `ask`".to_string()))?),
            Some(_) => return Err((400, "`approval` must be `auto` or `ask`".to_string())),
        };

        let req_kind = match obj.get("kind") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let k = s.trim().to_ascii_lowercase();
                if matches!(k.as_str(), "direct" | "cli" | "api") {
                    Some(k)
                } else {
                    return Err((400, "`kind` must be `direct`, `cli`, or `api`".to_string()));
                }
            }
            Some(_) => return Err((400, "`kind` must be a string".to_string())),
        };

        let req_id = match obj.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Err((400, "`id` must be a non-empty string".to_string()));
                }
                Some(trimmed.to_string())
            }
            Some(_) => return Err((400, "`id` must be a string".to_string())),
        };

        let has_program = obj.get("program").is_some_and(|v| !v.is_null());
        let has_api_fields = obj.get("api_url").is_some_and(|v| !v.is_null())
            || obj.get("api_model").is_some_and(|v| !v.is_null())
            || obj.get("model").is_some_and(|v| !v.is_null());

        let parsed_cli_config = if req_kind.as_deref() == Some("cli") && has_program || (req_kind.is_none() && has_program) {
            let program = match obj.get("program") {
                Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                _ => return Err((400, "`program` must be a non-empty string".to_string())),
            };
            let args = match obj.get("args") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(items)) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let Some(s) = item.as_str() else {
                            return Err((400, "`args` must be an array of strings".to_string()));
                        };
                        out.push(s.to_string());
                    }
                    out
                }
                Some(_) => return Err((400, "`args` must be an array of strings".to_string())),
            };
            let name = parse_optional_name(obj.get("name"))?.unwrap_or_else(|| cmd_display_name(&program));
            Some((name, program, args))
        } else {
            None
        };

        let parsed_api_config = if req_kind.as_deref() == Some("api") && has_api_fields || (req_kind.is_none() && has_api_fields) {
            let api_url = match obj.get("api_url") {
                Some(Value::String(s)) if !s.trim().is_empty() => {
                    let trimmed = s.trim().to_string();
                    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
                        return Err((400, "`api_url` must start with `http://` or `https://`".to_string()));
                    }
                    trimmed
                }
                _ => return Err((400, "`api_url` must be a non-empty http(s) URL".to_string())),
            };
            let api_model = match obj.get("api_model").or_else(|| obj.get("model")) {
                Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                _ => return Err((400, "`api_model` must be a non-empty string".to_string())),
            };
            let api_key_env = match obj.get("api_key_env") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => {
                    let trimmed = s.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                }
                Some(_) => return Err((400, "`api_key_env` must be a string or null".to_string())),
            };
            let name = parse_optional_name(obj.get("name"))?.unwrap_or_else(|| api_model.clone());
            Some((name, api_url, api_model, api_key_env))
        } else {
            None
        };

        if parsed_cli_config.is_some() && parsed_api_config.is_some() {
            return Err((400, "cannot configure both CLI and API fields in one request".to_string()));
        }

        let status = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.busy {
                return Err((409, "agent is currently busy".to_string()));
            }

            let next_active = if let Some((name, program, args)) = parsed_cli_config {
                let id = req_id.unwrap_or_else(|| "custom_cli".to_string());
                if id == "direct" {
                    return Err((400, "`direct` cannot be configured as a CLI agent".to_string()));
                }
                let custom =
                    CustomAgent { id, name, kind: AgentMode::Cmd, program: Some(program), args, api_url: None, api_model: None, api_key_env: None };
                let active = custom.to_active();
                guard.upsert_custom(custom);
                active
            } else if let Some((name, api_url, api_model, api_key_env)) = parsed_api_config {
                let id = req_id.unwrap_or_else(|| "custom_api".to_string());
                if id == "direct" {
                    return Err((400, "`direct` cannot be configured as an API agent".to_string()));
                }
                let custom = CustomAgent {
                    id,
                    name,
                    kind: AgentMode::Api,
                    program: None,
                    args: Vec::new(),
                    api_url: Some(api_url),
                    api_model: Some(api_model),
                    api_key_env,
                };
                let active = custom.to_active();
                guard.upsert_custom(custom);
                active
            } else if req_kind.as_deref() == Some("direct") || (req_kind.is_none() && req_id.as_deref() == Some("direct")) {
                if req_id.as_deref().is_some_and(|id| id != "direct") {
                    return Err((400, "`kind` `direct` requires `id` to be `direct`".to_string()));
                }
                ActiveAgent::direct()
            } else if let Some(kind) = req_kind.as_deref() {
                match kind {
                    "cli" => {
                        let id = req_id.unwrap_or_else(|| "custom_cli".to_string());
                        if let Some(custom) = guard.custom_agents.iter().find(|c| c.id == id && c.kind == AgentMode::Cmd) {
                            custom.to_active()
                        } else if let Some(disc) = guard.discovered.iter().find(|d| d.id == id) {
                            if !disc.installed {
                                return Err((400, format!("agent `{id}` is not installed")));
                            }
                            ActiveAgent {
                                id: disc.id.to_string(),
                                name: disc.name.to_string(),
                                mode: AgentMode::Cmd,
                                api_url: None,
                                api_model: None,
                                api_key_env: None,
                                agent_cmd: disc.program.clone(),
                                agent_args: disc.args.clone(),
                            }
                        } else {
                            return Err((400, "`program` is required to configure a custom CLI agent".to_string()));
                        }
                    }
                    "api" => {
                        let id = req_id.unwrap_or_else(|| "custom_api".to_string());
                        let Some(custom) = guard.custom_agents.iter().find(|c| c.id == id && c.kind == AgentMode::Api) else {
                            return Err((400, "`api_url` and `api_model` are required to configure a custom API agent".to_string()));
                        };
                        custom.to_active()
                    }
                    _ => return Err((400, "`kind` must be `direct`, `cli`, or `api`".to_string())),
                }
            } else {
                let Some(id) = req_id else {
                    return Err((400, "`id` or `kind` is required".to_string()));
                };
                if let Some(custom) = guard.custom_agents.iter().find(|c| c.id == id) {
                    custom.to_active()
                } else if let Some(disc) = guard.discovered.iter().find(|d| d.id == id) {
                    if !disc.installed {
                        return Err((400, format!("agent `{id}` is not installed")));
                    }
                    ActiveAgent {
                        id: disc.id.to_string(),
                        name: disc.name.to_string(),
                        mode: AgentMode::Cmd,
                        api_url: None,
                        api_model: None,
                        api_key_env: None,
                        agent_cmd: disc.program.clone(),
                        agent_args: disc.args.clone(),
                    }
                } else {
                    return Err((400, format!("unknown agent `{id}`")));
                }
            };

            if guard.active != next_active {
                guard.active = next_active;
                guard.llm_history.clear();
            }
            if let Some(mode) = approval_override {
                guard.approval = mode;
            }
            guard.status_json()
        };

        self.engine.sse().broadcast("agent_config", status.clone());
        Ok(status)
    }

    pub fn history_json(&self) -> Value {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        json!({
            "messages": guard.messages,
            "pending_approvals": guard.pending_approvals,
        })
    }

    pub fn pending_approvals(&self) -> Vec<Value> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.pending_approvals.clone()
    }

    fn next_uid(&self, prefix: &str) -> String {
        let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}-{seq}")
    }

    fn push_message_locked(guard: &mut AgentInner, msg: Value) {
        if guard.messages.len() >= MAX_HISTORY_MESSAGES {
            let drain = guard.messages.len() - MAX_HISTORY_MESSAGES + 1;
            guard.messages.drain(..drain);
        }
        guard.messages.push(msg);
    }

    fn push_message(&self, msg: Value) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        Self::push_message_locked(&mut guard, msg);
    }

    pub fn start_turn(&self, message: String, approval_override: Option<ApprovalMode>) -> Result<String, (u16, String)> {
        let turn_id = self.next_uid("turn");
        let cancel = Arc::new(AtomicBool::new(false));
        let (effective_approval, active_snapshot) = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.busy {
                return Err((409, "agent turn is already in progress".to_string()));
            }
            let effective_approval = approval_override.unwrap_or(guard.approval);
            guard.busy = true;
            guard.active_cancel = Some(Arc::clone(&cancel));
            let msg_id = format!("msg-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
            Self::push_message_locked(
                &mut guard,
                json!({
                    "id": msg_id,
                    "turn_id": turn_id,
                    "role": "user",
                    "text": message,
                    "timestamp_ms": now_ms(),
                }),
            );
            (effective_approval, guard.active.clone())
        };

        let runner = self.clone();
        let turn_id_worker = turn_id.clone();
        let spawn_res = std::thread::Builder::new().name(format!("solidcraft-agent-{turn_id}")).spawn(move || {
            let raw_outcome = runner.execute_turn(&active_snapshot, &turn_id_worker, &message, effective_approval, &cancel);
            let outcome = match raw_outcome {
                Ok(final_text) => {
                    if cancel.load(Ordering::SeqCst) {
                        Err("stopped by user".to_string())
                    } else {
                        Ok(final_text)
                    }
                }
                Err(e) => Err(e),
            };
            let gates: Vec<ApprovalGate> = {
                let mut guard = runner.inner.lock().unwrap_or_else(PoisonError::into_inner);
                guard.busy = false;
                guard.active_cancel = None;
                guard.pending_approvals.clear();
                let gates = guard.approval_gates.drain().map(|(_, gate)| gate).collect();
                match &outcome {
                    Ok(final_text) => {
                        runner.engine.sse().broadcast("agent_done", json!({"turn_id": turn_id_worker, "text": final_text}));
                    }
                    Err(err) => {
                        Self::push_message_locked(
                            &mut guard,
                            json!({
                                "id": runner.next_uid("msg"),
                                "turn_id": turn_id_worker,
                                "role": "error",
                                "text": err,
                                "timestamp_ms": now_ms(),
                            }),
                        );
                        runner.engine.sse().broadcast("agent_error", json!({"turn_id": turn_id_worker, "error": err}));
                    }
                }
                gates
            };
            for gate in gates {
                gate.resolve(false);
            }
        });

        if let Err(e) = spawn_res {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.busy = false;
            guard.active_cancel = None;
            return Err((500, format!("failed to start agent turn: {e}")));
        }

        Ok(turn_id)
    }

    pub fn stop(&self) {
        let gates: Vec<ApprovalGate> = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(cancel) = &guard.active_cancel {
                cancel.store(true, Ordering::SeqCst);
            }
            guard.pending_approvals.clear();
            guard.approval_gates.drain().map(|(_, gate)| gate).collect()
        };
        for gate in gates {
            gate.resolve(false);
        }
    }

    pub fn approve(&self, id: &str, allow: bool) -> Result<(), String> {
        let gate = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.pending_approvals.retain(|item| item.get("id").and_then(Value::as_str) != Some(id));
            guard.approval_gates.remove(id)
        };
        match gate {
            Some(g) => {
                g.resolve(allow);
                Ok(())
            }
            None => Err(format!("approval request `{id}` not found")),
        }
    }

    fn request_approval(&self, turn_id: &str, tool: &str, args: &Value, summary: &str, cancel: &AtomicBool) -> Result<bool, String> {
        let id = self.next_uid("appr");
        let gate = ApprovalGate::new();
        let entry = json!({
            "id": id,
            "turn_id": turn_id,
            "tool": tool,
            "args": args,
            "input": args,
            "summary": summary,
        });
        {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.pending_approvals.push(entry.clone());
            guard.approval_gates.insert(id.clone(), gate.clone());
        }
        self.engine.sse().broadcast("agent_approval", entry);

        let decision = gate.wait(cancel, &self.shutdown);
        {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.pending_approvals.retain(|item| item.get("id").and_then(Value::as_str) != Some(id.as_str()));
            guard.approval_gates.remove(&id);
        }
        match decision {
            Some(allow) => Ok(allow),
            None => Err("cancelled".to_string()),
        }
    }

    fn emit_assistant_text(&self, turn_id: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        self.push_message(json!({
            "id": self.next_uid("msg"),
            "turn_id": turn_id,
            "role": "assistant",
            "text": text,
            "timestamp_ms": now_ms(),
        }));
        self.engine.sse().broadcast("agent_text", json!({"turn_id": turn_id, "text": text, "thought": false}));
    }

    fn emit_tool_event(&self, call_id: &str, turn_id: &str, name: &str, args: &Value, status: &str, result: Option<&Value>) {
        let mut payload = json!({
            "id": call_id,
            "turn_id": turn_id,
            "name": name,
            "args": args,
            "input": args,
            "status": status,
        });
        if let Some(res) = result {
            payload["result"] = res.clone();
            payload["output"] = res.clone();
        }
        if status != "running" {
            self.push_message(json!({
                "id": call_id,
                "turn_id": turn_id,
                "role": "tool",
                "name": name,
                "status": status,
                "input": args,
                "output": result.cloned().unwrap_or(Value::Null),
                "text": format!("{name}: {status}"),
                "tool": payload,
                "timestamp_ms": now_ms(),
            }));
        }
        self.engine.sse().broadcast("agent_tool", payload);
    }

    fn execute_turn(
        &self,
        active: &ActiveAgent,
        turn_id: &str,
        message: &str,
        approval: ApprovalMode,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        match active.mode {
            AgentMode::Direct => self.run_direct(turn_id, message, approval, cancel),
            AgentMode::Api => self.run_api(active, turn_id, message, approval, cancel),
            AgentMode::Cmd => self.run_cmd(active, turn_id, message, approval, cancel),
        }
    }

    fn run_direct(&self, turn_id: &str, message: &str, approval: ApprovalMode, cancel: &AtomicBool) -> Result<String, String> {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            let reply = "Empty input. Type /help for available commands.";
            self.emit_assistant_text(turn_id, reply);
            return Ok(reply.to_string());
        }

        match parse_direct_input(trimmed) {
            DirectAction::Help => {
                let text = concat!(
                    "Direct mode commands:\n",
                    "  /cmd <command> [json]   Run any SolidCraft engine command\n",
                    "  /inspect                Inspect the current design\n",
                    "  /measure                Measure bodies in the current design\n",
                    "  /commands [filter]      List matching commands\n",
                    "  box <L> [W [H]]         Create a box (mm)\n",
                    "  cube <size>             Create a cube (mm)\n",
                    "  cylinder <D> <H>        Create a cylinder (mm)\n",
                    "  sphere <D>              Create a sphere (mm)\n",
                    "  undo | redo | new       Undo, redo, or start a new design",
                );
                self.emit_assistant_text(turn_id, text);
                Ok(text.to_string())
            }
            DirectAction::Commands(filter) => {
                let tool_id = self.next_uid("tool");
                self.emit_tool_event(&tool_id, turn_id, "engine.commands", &json!({}), "running", None);
                let (val, _) = self.engine.execute("engine.commands".to_string(), json!({}))?;
                let filtered: Vec<Value> = val
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| {
                        filter.as_deref().is_none_or(|f| {
                            let f = f.to_ascii_lowercase();
                            c["id"].as_str().is_some_and(|id| id.to_ascii_lowercase().contains(&f))
                                || c["label"].as_str().is_some_and(|l| l.to_ascii_lowercase().contains(&f))
                        })
                    })
                    .take(25)
                    .cloned()
                    .collect();
                let summary_val = json!(filtered);
                self.emit_tool_event(&tool_id, turn_id, "engine.commands", &json!({}), "done", Some(&summary_val));
                let lines: Vec<String> =
                    filtered.iter().filter_map(|c| Some(format!("{} — {}", c["id"].as_str()?, c["label"].as_str().unwrap_or("")))).collect();
                let text = if lines.is_empty() { "No matching commands found.".to_string() } else { lines.join("\n") };
                self.emit_assistant_text(turn_id, &text);
                Ok(text)
            }
            DirectAction::Execute { command, params } => {
                let tool_id = self.next_uid("tool");
                if approval == ApprovalMode::Ask && !is_read_only_command(&command) {
                    let summary = format!("Run command {command}");
                    let allowed = self.request_approval(turn_id, &command, &params, &summary, cancel)?;
                    if !allowed {
                        self.emit_tool_event(&tool_id, turn_id, &command, &params, "error", Some(&json!({"error": "denied by user"})));
                        let reply = format!("Command `{command}` denied by user.");
                        self.emit_assistant_text(turn_id, &reply);
                        return Ok(reply);
                    }
                }
                if cancel.load(Ordering::SeqCst) {
                    return Err("stopped by user".to_string());
                }
                self.emit_tool_event(&tool_id, turn_id, &command, &params, "running", None);
                match self.engine.execute(command.clone(), params.clone()) {
                    Ok((result, rev)) => {
                        let out = json!({"result": result, "revision": rev});
                        self.emit_tool_event(&tool_id, turn_id, &command, &params, "done", Some(&out));
                        let reply = format!("Executed {command} (revision {rev}): {}", serde_json::to_string(&result).unwrap_or_default());
                        self.emit_assistant_text(turn_id, &reply);
                        Ok(reply)
                    }
                    Err(e) => {
                        self.emit_tool_event(&tool_id, turn_id, &command, &params, "error", Some(&json!({"error": e})));
                        Err(e)
                    }
                }
            }
            DirectAction::Invalid(msg) => {
                self.emit_assistant_text(turn_id, &msg);
                Ok(msg)
            }
        }
    }

    fn run_api(&self, active: &ActiveAgent, turn_id: &str, message: &str, approval: ApprovalMode, cancel: &AtomicBool) -> Result<String, String> {
        let base_url = active.api_url.as_deref().ok_or("missing API URL")?;
        let model = active.api_model.as_deref().ok_or("missing API model")?;
        let api_key = match &active.api_key_env {
            Some(var) => std::env::var(var).ok().filter(|s| !s.trim().is_empty()),
            None => None,
        };
        let endpoint = completions_url(base_url);

        let tool_defs = self.engine.tool_definitions()?;
        let openai_tools: Vec<Value> = tool_defs
            .into_iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?.to_string();
                let desc = t.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                let params = t.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                Some(json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": desc,
                        "parameters": params,
                    }
                }))
            })
            .collect();

        let (mut history, turn_start_idx) = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.llm_history.push(json!({"role": "user", "content": message}));
            let idx = guard.llm_history.len().saturating_sub(1);
            (guard.llm_history.clone(), idx)
        };

        let system_prompt = "You are SolidCraft's CAD modeling assistant. Units are millimetres and degrees, Z is up. Use the provided SolidCraft MCP tools (`find_commands`, `call_command`, `batch`, `inspect_design`, `measure`, `body_topology`) to inspect and modify the live 3D CAD design, then summarize concisely.";
        let mut final_reply = String::new();

        for _step in 0..MAX_API_STEPS {
            if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                return Err("stopped by user".to_string());
            }

            let messages = build_replay_messages(system_prompt, &history, turn_start_idx, MAX_LLM_HISTORY_MESSAGES, MAX_LLM_REPLAY_BYTES);

            let body = json!({
                "model": model,
                "messages": messages,
                "tools": openai_tools,
            });

            let (status, resp_json) = http_post_json(&endpoint, api_key.as_deref(), &body, cancel, &self.shutdown)?;
            if status >= 400 {
                let err_msg = resp_json
                    .get("error")
                    .and_then(|e| e.get("message").or(Some(e)))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("API returned HTTP {status}: {resp_json}"));
                return Err(err_msg);
            }

            let choice_msg = resp_json
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|c| c.first())
                .and_then(|c| c.get("message"))
                .ok_or_else(|| format!("invalid chat completions response: {resp_json}"))?;

            let content_text = choice_msg.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if !content_text.is_empty() {
                self.emit_assistant_text(turn_id, &content_text);
                final_reply = content_text.clone();
            }

            let tool_calls = choice_msg.get("tool_calls").and_then(Value::as_array).cloned().unwrap_or_default();
            history.push(choice_msg.clone());

            if tool_calls.is_empty() {
                let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
                let mut persisted = history;
                trim_stored_llm_history(&mut persisted, MAX_LLM_HISTORY_MESSAGES, MAX_LLM_HISTORY_BYTES);
                guard.llm_history = persisted;
                return Ok(final_reply);
            }

            let mut abort_err: Option<String> = None;
            for (idx, tc) in tool_calls.iter().enumerate() {
                if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                    fill_cancelled_tool_results(&mut history, &tool_calls[idx..], "Cancelled: stopped by user.");
                    abort_err = Some("stopped by user".to_string());
                    break;
                }
                let call_id = tc.get("id").and_then(Value::as_str).unwrap_or("call_0").to_string();
                let fn_obj = tc.get("function").unwrap_or(&Value::Null);
                let tool_name = fn_obj.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let raw_args = fn_obj.get("arguments");
                let parsed_args: Result<Value, String> = match raw_args {
                    Some(Value::String(s)) => {
                        let t = s.trim();
                        if t.is_empty() { Ok(json!({})) } else { serde_json::from_str(t).map_err(|e| format!("invalid JSON tool arguments: {e}")) }
                    }
                    Some(Value::Object(_)) => Ok(raw_args.cloned().unwrap_or_else(|| json!({}))),
                    _ => Ok(json!({})),
                };

                let tool_output = match parsed_args {
                    Err(e) => {
                        self.emit_tool_event(&call_id, turn_id, &tool_name, &json!({}), "error", Some(&json!({"error": e})));
                        format!("Error: {e}")
                    }
                    Ok(args) => {
                        let needs_approval = approval == ApprovalMode::Ask && !is_read_only_tool(&tool_name);
                        let mut allowed = true;
                        if needs_approval {
                            let summary = format!("Call MCP tool {tool_name}");
                            match self.request_approval(turn_id, &tool_name, &args, &summary, cancel) {
                                Ok(v) => allowed = v,
                                Err(e) => {
                                    let msg = if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                                        "stopped by user".to_string()
                                    } else {
                                        e
                                    };
                                    fill_cancelled_tool_results(&mut history, &tool_calls[idx..], "Cancelled: stopped by user.");
                                    abort_err = Some(msg);
                                    break;
                                }
                            }
                        }
                        if !allowed {
                            self.emit_tool_event(&call_id, turn_id, &tool_name, &args, "error", Some(&json!({"error": "denied by user"})));
                            "Tool call denied by user.".to_string()
                        } else {
                            self.emit_tool_event(&call_id, turn_id, &tool_name, &args, "running", None);
                            let (mcp_res, _rev) = match self.engine.call_tool(tool_name.clone(), args.clone()) {
                                Ok(r) => r,
                                Err(e) => {
                                    self.emit_tool_event(&call_id, turn_id, &tool_name, &args, "error", Some(&json!({"error": e})));
                                    fill_cancelled_tool_results(&mut history, &tool_calls[idx..=idx], &format!("Error: {e}"));
                                    fill_cancelled_tool_results(&mut history, &tool_calls[idx + 1..], "Cancelled: previous tool call failed.");
                                    abort_err = Some(e);
                                    break;
                                }
                            };
                            let is_err = mcp_res.get("isError").and_then(Value::as_bool).unwrap_or(false);
                            let text = extract_mcp_text(&mcp_res);
                            self.emit_tool_event(
                                &call_id,
                                turn_id,
                                &tool_name,
                                &args,
                                if is_err { "error" } else { "done" },
                                Some(&json!({"text": text, "isError": is_err})),
                            );
                            text
                        }
                    }
                };

                history.push(json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "content": tool_output,
                }));
            }
            {
                let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
                let mut persisted = history.clone();
                trim_stored_llm_history(&mut persisted, MAX_LLM_HISTORY_MESSAGES, MAX_LLM_HISTORY_BYTES);
                guard.llm_history = persisted;
            }
            if let Some(err) = abort_err {
                return Err(err);
            }
        }

        Err(format!("stopped after {MAX_API_STEPS} tool-calling steps"))
    }

    fn run_cmd(&self, active: &ActiveAgent, turn_id: &str, message: &str, approval: ApprovalMode, cancel: &AtomicBool) -> Result<String, String> {
        let cmd_bin = active.agent_cmd.as_deref().ok_or("missing agent command")?;
        if approval == ApprovalMode::Ask {
            let args_val = json!({"cmd": cmd_bin, "args": active.agent_args, "message": message});
            let summary = format!("Run agent command `{cmd_bin}`");
            let allowed = self.request_approval(turn_id, cmd_bin, &args_val, &summary, cancel)?;
            if !allowed {
                return Err("agent command denied by user".to_string());
            }
        }

        let mut used_placeholder = false;
        let mut resolved_args = Vec::with_capacity(active.agent_args.len());
        for arg in &active.agent_args {
            if arg.contains("{prompt}") {
                used_placeholder = true;
                resolved_args.push(arg.replace("{prompt}", message));
            } else {
                resolved_args.push(arg.clone());
            }
        }

        let mut command = Command::new(cmd_bin);
        command.args(&resolved_args);
        if let Some(path) = discover::merged_path_env() {
            command.env("PATH", path);
        }
        command.env("SOLIDCRAFT_MCP_URL", &self.env.mcp_url);
        command.env("SOLIDCRAFT_PROMPT", message);
        match &self.env.mcp_token {
            Some(token) => {
                command.env("SOLIDCRAFT_MCP_TOKEN", token);
            }
            None => {
                command.env_remove("SOLIDCRAFT_MCP_TOKEN");
            }
        }
        if let Some(dir) = &self.env.work_dir {
            command.current_dir(dir);
        }
        command.stdin(if used_placeholder { Stdio::null() } else { Stdio::piped() });
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|e| format!("failed to spawn `{cmd_bin}`: {e}"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (out_tx, out_rx) = mpsc::channel::<String>();
        let (err_tx, err_rx) = mpsc::channel::<String>();
        if let Some(s) = stdout {
            let _ = std::thread::Builder::new().name("solidcraft-agent-stdout".to_string()).spawn(move || {
                let mut reader = BufReader::new(s);
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line) {
                    if n == 0 {
                        break;
                    }
                    let text = line.trim_end_matches(['\r', '\n']).to_string();
                    if out_tx.send(text).is_err() {
                        break;
                    }
                    line.clear();
                }
            });
        } else {
            drop(out_tx);
        }
        if let Some(s) = stderr {
            let _ = std::thread::Builder::new().name("solidcraft-agent-stderr".to_string()).spawn(move || {
                let mut buf = String::new();
                let mut reader = BufReader::new(s);
                let _ = reader.by_ref().take(64 * 1024).read_to_string(&mut buf);
                let _ = err_tx.send(buf);
            });
        } else {
            drop(err_tx);
        }

        // Start stdin pumping after output readers and supervision are ready so a blocked pipe never delays Stop.
        let _stdin_rx = if used_placeholder { None } else { Some(spawn_stdin_writer(child.stdin.take(), message.as_bytes().to_vec(), true)) };

        let mut collected = Vec::new();
        let mut out_closed = false;
        let status = loop {
            loop {
                match out_rx.try_recv() {
                    Ok(line) => {
                        if !line.is_empty() {
                            self.emit_assistant_text(turn_id, &line);
                            collected.push(line);
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        out_closed = true;
                        break;
                    }
                }
            }
            if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("stopped by user".to_string());
            }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if !out_closed {
                        match out_rx.recv_timeout(CANCEL_POLL) {
                            Ok(line) => {
                                if !line.is_empty() {
                                    self.emit_assistant_text(turn_id, &line);
                                    collected.push(line);
                                }
                            }
                            Err(RecvTimeoutError::Timeout) => {}
                            Err(RecvTimeoutError::Disconnected) => out_closed = true,
                        }
                    } else {
                        std::thread::sleep(CANCEL_POLL);
                    }
                }
                Err(e) => return Err(format!("waiting for `{cmd_bin}`: {e}")),
            }
        };

        if !out_closed {
            loop {
                if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                    return Err("stopped by user".to_string());
                }
                match out_rx.recv_timeout(CANCEL_POLL) {
                    Ok(line) => {
                        if !line.is_empty() {
                            self.emit_assistant_text(turn_id, &line);
                            collected.push(line);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        }

        if !status.success() {
            let drain_deadline = Instant::now() + DRAIN_AFTER_EXIT_TIMEOUT;
            let mut stderr_text = String::new();
            while Instant::now() < drain_deadline {
                if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                    return Err("stopped by user".to_string());
                }
                match err_rx.recv_timeout(CANCEL_POLL) {
                    Ok(s) => {
                        stderr_text = s;
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            let detail = stderr_text.trim();
            return Err(if detail.is_empty() {
                format!("agent command exited with {status}")
            } else {
                format!("agent command exited with {status}: {detail}")
            });
        }
        Ok(collected.join("\n"))
    }
}

enum DirectAction {
    Help,
    Commands(Option<String>),
    Execute { command: String, params: Value },
    Invalid(String),
}

fn parse_direct_input(input: &str) -> DirectAction {
    let trimmed = input.trim();
    if trimmed == "/help" || trimmed.eq_ignore_ascii_case("help") {
        return DirectAction::Help;
    }
    if trimmed == "/inspect" {
        return DirectAction::Execute { command: "document.inspect".to_string(), params: json!({"measure": true}) };
    }
    if trimmed == "/measure" {
        return DirectAction::Execute { command: "inspect.measure".to_string(), params: json!({}) };
    }
    if let Some(rest) = trimmed.strip_prefix("/commands") {
        let filter = rest.trim();
        return DirectAction::Commands((!filter.is_empty()).then(|| filter.to_string()));
    }
    if let Some(rest) = trimmed.strip_prefix("/cmd") {
        let rest = rest.trim();
        if rest.is_empty() {
            return DirectAction::Invalid("Usage: /cmd <command> [json-params]".to_string());
        }
        let (cmd, json_part) = match rest.split_once(char::is_whitespace) {
            Some((c, p)) => (c.trim(), p.trim()),
            None => (rest, ""),
        };
        let params = if json_part.is_empty() {
            json!({})
        } else {
            match serde_json::from_str::<Value>(json_part) {
                Ok(v) => v,
                Err(e) => return DirectAction::Invalid(format!("Invalid JSON params for `{cmd}`: {e}")),
            }
        };
        return DirectAction::Execute { command: cmd.to_string(), params };
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.is_empty() {
        return DirectAction::Help;
    }
    let head = tokens[0].to_ascii_lowercase();
    match head.as_str() {
        "box" => {
            let nums: Option<Vec<f64>> = tokens[1..].iter().map(|s| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)).collect();
            match nums.as_deref() {
                Some([l]) => DirectAction::Execute { command: "solid.box".to_string(), params: json!({"length": l, "width": l, "height": l}) },
                Some([l, w]) => DirectAction::Execute { command: "solid.box".to_string(), params: json!({"length": l, "width": w, "height": w}) },
                Some([l, w, h]) => DirectAction::Execute { command: "solid.box".to_string(), params: json!({"length": l, "width": w, "height": h}) },
                _ => DirectAction::Invalid("Usage: box <length> [width [height]]".to_string()),
            }
        }
        "cube" => match tokens.get(1).and_then(|s| s.parse::<f64>().ok()).filter(|n| n.is_finite() && *n > 0.0 && tokens.len() == 2) {
            Some(s) => DirectAction::Execute { command: "solid.box".to_string(), params: json!({"length": s, "width": s, "height": s}) },
            None => DirectAction::Invalid("Usage: cube <size>".to_string()),
        },
        "cylinder" => {
            let nums: Option<Vec<f64>> = tokens[1..].iter().map(|s| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)).collect();
            match nums.as_deref() {
                Some([d, h]) => DirectAction::Execute { command: "solid.cylinder".to_string(), params: json!({"diameter": d, "height": h}) },
                _ => DirectAction::Invalid("Usage: cylinder <diameter> <height>".to_string()),
            }
        }
        "sphere" => match tokens.get(1).and_then(|s| s.parse::<f64>().ok()).filter(|n| n.is_finite() && *n > 0.0 && tokens.len() == 2) {
            Some(d) => DirectAction::Execute { command: "solid.sphere".to_string(), params: json!({"diameter": d}) },
            None => DirectAction::Invalid("Usage: sphere <diameter>".to_string()),
        },
        "undo" if tokens.len() == 1 => DirectAction::Execute { command: "edit.undo".to_string(), params: json!({}) },
        "redo" if tokens.len() == 1 => DirectAction::Execute { command: "edit.redo".to_string(), params: json!({}) },
        "new" | "clear" if tokens.len() == 1 => DirectAction::Execute { command: "file.new".to_string(), params: json!({}) },
        _ => DirectAction::Invalid(format!(
            "Unknown direct command `{trimmed}`. Type `/help` for syntax, `/cmd <command> <json>` to run any engine command, or `box 30 20 10`."
        )),
    }
}

fn is_read_only_command(cmd: &str) -> bool {
    matches!(
        cmd,
        "document.inspect"
            | "document.revision"
            | "doc.info"
            | "inspect.measure"
            | "inspect.classify_points"
            | "model.faces"
            | "model.edges"
            | "model.threads"
            | "model.body_features"
            | "engine.commands"
            | "engine.describe"
            | "parameters.list"
            | "sketch.inspect"
    )
}

fn is_read_only_tool(name: &str) -> bool {
    matches!(
        name,
        "version"
            | "list_commands"
            | "describe_command"
            | "find_commands"
            | "inspect_design"
            | "sketch_inspect"
            | "measure"
            | "body_topology"
            | "model_faces"
            | "model_edges"
            | "skill_reference"
            | "running"
            | "pending"
            | "selection"
    )
}

fn extract_mcp_text(res: &Value) -> String {
    res.get("content")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|c| c.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn completions_url(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") { trimmed.to_string() } else { format!("{trimmed}/chat/completions") }
}

fn http_post_json(url: &str, bearer: Option<&str>, body: &Value, cancel: &AtomicBool, shutdown: &AtomicBool) -> Result<(u16, Value), String> {
    if url.starts_with("https://") {
        http_post_curl(url, bearer, body, cancel, shutdown)
    } else if let Some(rest) = url.strip_prefix("http://") {
        http_post_tcp(rest, bearer, body, cancel, shutdown)
    } else {
        Err(format!("unsupported --api-url scheme (expected http:// or https://): `{url}`"))
    }
}

fn fill_cancelled_tool_results(history: &mut Vec<Value>, remaining: &[Value], reason: &str) {
    for tc in remaining {
        let call_id = tc.get("id").and_then(Value::as_str).unwrap_or("call_0");
        history.push(json!({
            "role": "tool",
            "tool_call_id": call_id,
            "content": reason,
        }));
    }
}

fn json_msg_bytes(msg: &Value) -> usize {
    serde_json::to_string(msg).map_or(0, |s| s.len())
}

/// Groups `history` into atomic message units so an assistant message with `tool_calls`
/// and all its matching `role == "tool"` responses stay together.
fn history_units(history: &[Value]) -> Vec<std::ops::Range<usize>> {
    let mut units = Vec::new();
    let mut i = 0;
    while i < history.len() {
        let is_tool_caller = history[i].get("role").and_then(Value::as_str) == Some("assistant")
            && history[i].get("tool_calls").and_then(Value::as_array).is_some_and(|calls| !calls.is_empty());
        if is_tool_caller {
            let mut end = i + 1;
            while end < history.len() && history[end].get("role").and_then(Value::as_str) == Some("tool") {
                end += 1;
            }
            units.push(i..end);
            i = end;
        } else {
            units.push(i..i + 1);
            i += 1;
        }
    }
    units
}

fn compact_tool_message(msg: &Value) -> Value {
    if msg.get("role").and_then(Value::as_str) != Some("tool") {
        return msg.clone();
    }
    let Some(content) = msg.get("content").and_then(Value::as_str) else {
        return msg.clone();
    };
    if content.chars().count() <= MAX_COMPACTED_TOOL_CHARS {
        return msg.clone();
    }
    let end = content.char_indices().nth(MAX_COMPACTED_TOOL_CHARS).map_or(content.len(), |(idx, _)| idx);
    let mut out = msg.clone();
    out["content"] = Value::String(format!("{}\n...[compacted]", &content[..end]));
    out
}

fn trim_stored_llm_history(history: &mut Vec<Value>, max_msgs: usize, max_bytes: usize) {
    let units = history_units(history);
    if units.is_empty() {
        return;
    }
    // Find boundaries of user turns so trimmed history always begins on a `user` message when possible.
    let mut turn_starts: Vec<usize> =
        units.iter().filter(|u| history[u.start].get("role").and_then(Value::as_str) == Some("user")).map(|u| u.start).collect();
    if turn_starts.is_empty() {
        turn_starts.push(0);
    }

    let mut total_bytes: usize = history.iter().map(json_msg_bytes).sum();
    let mut drop_until = 0usize;
    let mut turn_idx = 0usize;
    while turn_idx + 1 < turn_starts.len() && (history.len().saturating_sub(drop_until) > max_msgs || total_bytes > max_bytes) {
        let next_start = turn_starts[turn_idx + 1];
        for msg in &history[drop_until..next_start] {
            total_bytes = total_bytes.saturating_sub(json_msg_bytes(msg));
        }
        drop_until = next_start;
        turn_idx += 1;
    }
    if drop_until > 0 {
        history.drain(..drop_until);
    }

    // If a single turn itself exceeds limits, compact older tool outputs in that turn,
    // and only drop oldest intermediate tool-call units after the initial user message.
    let mut cur_bytes: usize = history.iter().map(json_msg_bytes).sum();
    if cur_bytes > max_bytes || history.len() > max_msgs {
        let units = history_units(history);
        let last_unit_start = units.last().map_or(history.len(), |u| u.start);
        for msg in history.iter_mut().take(last_unit_start) {
            if msg.get("role").and_then(Value::as_str) == Some("tool") {
                let compacted = compact_tool_message(msg);
                cur_bytes = cur_bytes.saturating_sub(json_msg_bytes(msg)).saturating_add(json_msg_bytes(&compacted));
                *msg = compacted;
            }
        }
        if (cur_bytes > max_bytes || history.len() > max_msgs) && units.len() > 2 {
            let keep_prefix = units[0].end;
            let mut drop_end = keep_prefix;
            for unit in units.iter().skip(1).take(units.len().saturating_sub(2)) {
                if history.len().saturating_sub(drop_end - keep_prefix) <= max_msgs && cur_bytes <= max_bytes {
                    break;
                }
                for msg in &history[unit.clone()] {
                    cur_bytes = cur_bytes.saturating_sub(json_msg_bytes(msg));
                }
                drop_end = unit.end;
            }
            if drop_end > keep_prefix {
                history.drain(keep_prefix..drop_end);
            }
        }
    }
}

/// Builds the bounded `messages` payload for an OpenAI-compatible chat request,
/// always preserving `system_prompt` and the current turn while keeping tool-call groups intact.
fn build_replay_messages(system_prompt: &str, history: &[Value], turn_start_idx: usize, max_msgs: usize, max_bytes: usize) -> Vec<Value> {
    let split = turn_start_idx.min(history.len());
    let older = &history[..split];
    let current = &history[split..];

    let mut current_msgs = current.to_vec();
    trim_stored_llm_history(&mut current_msgs, max_msgs, max_bytes);

    let mut used_msgs = current_msgs.len();
    let mut used_bytes: usize = current_msgs.iter().map(json_msg_bytes).sum();

    // Group `older` into user turns (or fallback atomic units) and prepend newest-first within budget.
    let older_units = history_units(older);
    let mut turn_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for unit in &older_units {
        if older[unit.start].get("role").and_then(Value::as_str) == Some("user") || turn_ranges.is_empty() {
            turn_ranges.push(unit.clone());
        } else if let Some(last) = turn_ranges.last_mut() {
            last.end = unit.end;
        }
    }

    let mut selected_older_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for range in turn_ranges.into_iter().rev() {
        let slice = &older[range.clone()];
        let count = slice.len();
        let bytes: usize = slice.iter().map(json_msg_bytes).sum();
        if used_msgs.saturating_add(count) <= max_msgs && used_bytes.saturating_add(bytes) <= max_bytes {
            used_msgs += count;
            used_bytes += bytes;
            selected_older_ranges.push(range);
        } else {
            break;
        }
    }
    selected_older_ranges.reverse();

    let mut out = Vec::with_capacity(1 + used_msgs);
    out.push(json!({"role": "system", "content": system_prompt}));
    for range in selected_older_ranges {
        out.extend(older[range].iter().cloned());
    }
    out.extend(current_msgs);
    out
}

fn spawn_stdin_writer(stdin: Option<ChildStdin>, payload: Vec<u8>, append_newline: bool) -> Receiver<io::Result<()>> {
    let (tx, rx) = mpsc::channel();
    if let Some(mut stdin) = stdin {
        let _ = std::thread::Builder::new().name("solidcraft-agent-stdin".to_string()).spawn(move || {
            let mut res = stdin.write_all(&payload);
            if res.is_ok() && append_newline {
                res = stdin.write_all(b"\n");
            }
            if res.is_ok() {
                res = stdin.flush();
            }
            drop(stdin);
            let _ = tx.send(res);
        });
    } else {
        let _ = tx.send(Ok(()));
    }
    rx
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn create_private_temp_file(bytes: &[u8]) -> Result<TempFileGuard, String> {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("solidcraft-curl-body-{pid}-{seq}.json"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut file) => {
                let guard = TempFileGuard(path);
                file.write_all(bytes).map_err(|e| format!("failed to write temporary request body: {e}"))?;
                file.flush().map_err(|e| format!("failed to flush temporary request body: {e}"))?;
                return Ok(guard);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("failed to create temporary request body: {e}")),
        }
    }
    Err("failed to allocate unique temporary request body file".to_string())
}

fn validate_bearer_header(key: &str) -> Result<(), String> {
    if key.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
        return Err("API key contains invalid control or newline characters".to_string());
    }
    Ok(())
}

fn escape_curl_config_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

fn http_post_curl(url: &str, bearer: Option<&str>, body: &Value, cancel: &AtomicBool, shutdown: &AtomicBool) -> Result<(u16, Value), String> {
    let payload = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "120", "-X", "POST", "-H", "Content-Type: application/json"]);

    let (stdin_bytes, _payload_guard) = if let Some(key) = bearer {
        validate_bearer_header(key)?;
        let guard = create_private_temp_file(&payload)?;
        let data_arg = format!("@{}", guard.0.display());
        let header_line = format!("header = \"Authorization: Bearer {}\"\n", escape_curl_config_value(key));
        // Pass Authorization header through `-K -` on stdin so the API key never appears in process argv.
        cmd.args(["-K", "-", "-w", "\n%{http_code}", "--data-binary", &data_arg, url]);
        (header_line.into_bytes(), Some(guard))
    } else {
        cmd.args(["-w", "\n%{http_code}", "--data-binary", "@-", url]);
        (payload, None)
    };
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());

    let started = Instant::now();
    let mut child = cmd.spawn().map_err(|e| format!("failed to run curl for HTTPS API request: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
    let (err_tx, err_rx) = mpsc::channel::<String>();

    if let Some(s) = stdout {
        let _ = std::thread::Builder::new().name("solidcraft-curl-stdout".to_string()).spawn(move || {
            let mut buf = Vec::new();
            let _ = s.take(MAX_API_RESPONSE_BYTES as u64).read_to_end(&mut buf);
            let _ = out_tx.send(buf);
        });
    } else {
        drop(out_tx);
    }
    if let Some(s) = stderr {
        let _ = std::thread::Builder::new().name("solidcraft-curl-stderr".to_string()).spawn(move || {
            let mut buf = String::new();
            let _ = s.take(64 * 1024).read_to_string(&mut buf);
            let _ = err_tx.send(buf);
        });
    } else {
        drop(err_tx);
    }

    let _stdin_rx = spawn_stdin_writer(child.stdin.take(), stdin_bytes, false);

    let status = loop {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("stopped by user".to_string());
        }
        if started.elapsed() > API_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("API request timed out".to_string());
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(CANCEL_POLL),
            Err(e) => return Err(format!("curl wait: {e}")),
        }
    };

    let drain_deadline = Instant::now() + DRAIN_AFTER_EXIT_TIMEOUT;
    let raw_out = recv_until_deadline(&out_rx, cancel, shutdown, drain_deadline)?.unwrap_or_default();
    let raw_err = if status.success() { String::new() } else { recv_until_deadline(&err_rx, cancel, shutdown, drain_deadline)?.unwrap_or_default() };

    if !status.success() {
        return Err(format!("curl failed ({status}): {}", raw_err.trim()));
    }
    let text = String::from_utf8_lossy(&raw_out);
    let (body_str, code_str) = text.rsplit_once('\n').ok_or_else(|| "unexpected curl output".to_string())?;
    let http_status = code_str.trim().parse::<u16>().map_err(|_| format!("invalid HTTP status `{code_str}`"))?;
    let json_val: Value = serde_json::from_str(body_str).unwrap_or_else(|_| json!({"raw": body_str}));
    Ok((http_status, json_val))
}

fn recv_until_deadline<T>(rx: &Receiver<T>, cancel: &AtomicBool, shutdown: &AtomicBool, deadline: Instant) -> Result<Option<T>, String> {
    loop {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            return Err("stopped by user".to_string());
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        match rx.recv_timeout((deadline - now).min(CANCEL_POLL)) {
            Ok(val) => return Ok(Some(val)),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}

fn read_line_bounded_timed(
    reader: &mut BufReader<TcpStream>,
    max_len: usize,
    cancel: &AtomicBool,
    shutdown: &AtomicBool,
    started: Instant,
) -> Result<Option<Vec<u8>>, String> {
    let mut line = Vec::new();
    loop {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            return Err("stopped by user".to_string());
        }
        let elapsed = started.elapsed();
        if elapsed >= API_TIMEOUT {
            return Err("API response timed out".to_string());
        }
        let wait = (API_TIMEOUT - elapsed).min(CANCEL_POLL);
        let _ = reader.get_ref().set_read_timeout(Some(wait));
        let chunk = match reader.fill_buf() {
            Ok(c) => c,
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => continue,
            Err(e) => return Err(format!("API read: {e}")),
        };
        if chunk.is_empty() {
            return if line.is_empty() { Ok(None) } else { Err("unexpected EOF reading API line".to_string()) };
        }
        let (found, used) = match chunk.iter().position(|&b| b == b'\n') {
            Some(pos) => (true, pos + 1),
            None => (false, chunk.len()),
        };
        if line.len().saturating_add(used) > max_len {
            reader.consume(used);
            return Err("API response line exceeds maximum length".to_string());
        }
        line.extend_from_slice(&chunk[..used]);
        reader.consume(used);
        if found {
            return Ok(Some(line));
        }
    }
}

fn read_exact_timed(
    reader: &mut BufReader<TcpStream>,
    buf: &mut [u8],
    cancel: &AtomicBool,
    shutdown: &AtomicBool,
    started: Instant,
    context: &str,
) -> Result<(), String> {
    let mut pos = 0;
    while pos < buf.len() {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            return Err("stopped by user".to_string());
        }
        let elapsed = started.elapsed();
        if elapsed >= API_TIMEOUT {
            return Err("API response timed out".to_string());
        }
        let wait = (API_TIMEOUT - elapsed).min(CANCEL_POLL);
        let _ = reader.get_ref().set_read_timeout(Some(wait));
        match reader.read(&mut buf[pos..]) {
            Ok(0) => return Err(format!("unexpected EOF reading {context}")),
            Ok(n) => pos += n,
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => continue,
            Err(e) => return Err(format!("API read {context}: {e}")),
        }
    }
    Ok(())
}

fn http_post_tcp(rest: &str, bearer: Option<&str>, body: &Value, cancel: &AtomicBool, shutdown: &AtomicBool) -> Result<(u16, Value), String> {
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let host_port = if authority.starts_with('[') {
        if authority.contains("]:") { authority.to_string() } else { format!("{authority}:80") }
    } else if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };

    if let Some(key) = bearer {
        validate_bearer_header(key)?;
    }

    let mut stream = TcpStream::connect(&host_port).map_err(|e| format!("connecting to {host_port}: {e}"))?;
    let _ = stream.set_write_timeout(Some(API_TIMEOUT));

    let payload = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        payload.len()
    );
    if let Some(key) = bearer {
        req.push_str(&format!("Authorization: Bearer {key}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| format!("API write: {e}"))?;
    stream.write_all(&payload).map_err(|e| format!("API write: {e}"))?;
    stream.flush().map_err(|e| format!("API flush: {e}"))?;

    let started = Instant::now();
    let mut reader = BufReader::new(stream);
    let mut raw_head = Vec::new();
    while let Some(line) = read_line_bounded_timed(&mut reader, MAX_HTTP_HEADER_LINE, cancel, shutdown, started)? {
        if raw_head.len().saturating_add(line.len()) > MAX_HTTP_HEADER_LINE {
            return Err("API response headers too large".to_string());
        }
        let is_blank = line == b"\r\n" || line == b"\n";
        raw_head.extend_from_slice(&line);
        if is_blank {
            break;
        }
    }

    let head_str = String::from_utf8_lossy(&raw_head);
    let mut lines = head_str.lines();
    let status_line = lines.next().ok_or("empty API HTTP response")?;
    let http_status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed API status line: {status_line}"))?;

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().ok();
            } else if k.trim().eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
        }
    }

    let body_bytes = if chunked {
        read_chunked_client_body(&mut reader, cancel, shutdown, started)?
    } else if let Some(len) = content_length {
        if len > MAX_API_RESPONSE_BYTES {
            return Err("API response exceeds maximum size".to_string());
        }
        let mut buf = vec![0u8; len];
        read_exact_timed(&mut reader, &mut buf, cancel, shutdown, started, "API body")?;
        buf
    } else {
        let mut buf = Vec::new();
        loop {
            if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
                return Err("stopped by user".to_string());
            }
            let elapsed = started.elapsed();
            if elapsed >= API_TIMEOUT {
                return Err("API response timed out".to_string());
            }
            let wait = (API_TIMEOUT - elapsed).min(CANCEL_POLL);
            let _ = reader.get_ref().set_read_timeout(Some(wait));
            let mut tmp = [0u8; 4096];
            match reader.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len().saturating_add(n) > MAX_API_RESPONSE_BYTES {
                        return Err("API response exceeds maximum size".to_string());
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => continue,
                Err(e) => return Err(format!("API read body: {e}")),
            }
        }
        buf
    };

    let json_val: Value = serde_json::from_slice(&body_bytes).unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&body_bytes)}));
    Ok((http_status, json_val))
}

fn read_chunked_client_body(
    reader: &mut BufReader<TcpStream>,
    cancel: &AtomicBool,
    shutdown: &AtomicBool,
    started: Instant,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let Some(raw_line) = read_line_bounded_timed(reader, MAX_HTTP_CHUNK_LINE, cancel, shutdown, started)? else {
            return Err("unexpected EOF in chunked API response".to_string());
        };
        let line = String::from_utf8_lossy(&raw_line);
        let hex = line.split_once(';').map_or(line.as_ref(), |(h, _)| h).trim();
        let size = usize::from_str_radix(hex, 16).map_err(|_| format!("invalid chunk size `{hex}`"))?;
        if size == 0 {
            while let Some(trailer) = read_line_bounded_timed(reader, MAX_HTTP_HEADER_LINE, cancel, shutdown, started)? {
                if trailer == b"\r\n" || trailer == b"\n" {
                    break;
                }
            }
            break;
        }
        if out.len().saturating_add(size) > MAX_API_RESPONSE_BYTES {
            return Err("API chunked response exceeds maximum size".to_string());
        }
        let start = out.len();
        out.resize(start + size, 0);
        read_exact_timed(reader, &mut out[start..start + size], cancel, shutdown, started, "chunk data")?;

        let mut crlf = [0u8; 2];
        read_exact_timed(reader, &mut crlf, cancel, shutdown, started, "chunk CRLF")?;
        if crlf != *b"\r\n" {
            return Err("malformed chunk terminator".to_string());
        }
    }
    Ok(out)
}

fn parse_optional_name(val: Option<&Value>) -> Result<Option<String>, (u16, String)> {
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        Some(_) => Err((400, "`name` must be a string or null".to_string())),
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn replay_budget_preserves_system_current_turn_and_tool_groups() {
        let big = "x".repeat(400);
        let history = vec![
            json!({"role": "user", "content": "turn 1"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "function": {"name": "a"}}]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": big}),
            json!({"role": "assistant", "content": "done 1"}),
            json!({"role": "user", "content": "turn 2"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c2", "function": {"name": "b"}}]}),
            json!({"role": "tool", "tool_call_id": "c2", "content": "ok 2"}),
            json!({"role": "user", "content": "current turn"}),
        ];

        let replayed = build_replay_messages("sys", &history, 7, 10, 450);
        assert_eq!(replayed[0]["role"], "system");
        assert_eq!(replayed[0]["content"], "sys");
        assert_eq!(replayed.last().and_then(|m| m["content"].as_str()), Some("current turn"));
        // Turn 2 fits cleanly with its complete tool-call group, while Turn 1 (>450 bytes) was dropped atomically.
        assert!(!replayed.iter().any(|m| m["tool_call_id"] == "c1"));
        assert!(replayed.iter().any(|m| m["tool_call_id"] == "c2"));
        assert_eq!(replayed[1]["role"], "user");
        assert_eq!(replayed[1]["content"], "turn 2");
    }

    #[test]
    fn curl_config_escaping_and_bearer_validation() {
        assert!(validate_bearer_header("sk-valid_123").is_ok());
        assert!(validate_bearer_header("bad\nheader").is_err());
        assert!(validate_bearer_header("bad\rheader").is_err());
        assert_eq!(escape_curl_config_value(r#"a"b\c"#), r#"a\"b\\c"#);
    }

    #[test]
    fn tcp_line_reader_retains_partial_lines_across_timeouts_and_enforces_limit() {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            return;
        };
        let writer = std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let _ = s.write_all(b"HTTP/1.1 ");
                let _ = s.flush();
                std::thread::sleep(Duration::from_millis(60));
                let _ = s.write_all(b"200 OK\r\n");
                let _ = s.flush();
                let _ = s.write_all(&vec![b'a'; 300]);
                let _ = s.flush();
            }
        });

        if let Ok(stream) = TcpStream::connect(addr) {
            let mut reader = BufReader::new(stream);
            let cancel = AtomicBool::new(false);
            let shutdown = AtomicBool::new(false);
            let started = Instant::now();

            let first = read_line_bounded_timed(&mut reader, 128, &cancel, &shutdown, started);
            assert_eq!(first.ok().flatten().as_deref(), Some(b"HTTP/1.1 200 OK\r\n".as_slice()));

            let second = read_line_bounded_timed(&mut reader, 128, &cancel, &shutdown, started);
            assert!(second.is_err());
        }
        let _ = writer.join();
    }

    #[test]
    fn chunked_reader_cancels_during_stalled_crlf_terminator() {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            return;
        };
        let writer = std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let _ = s.write_all(b"5\r\nhello");
                let _ = s.flush();
                std::thread::sleep(Duration::from_millis(400));
            }
        });

        if let Ok(stream) = TcpStream::connect(addr) {
            let mut reader = BufReader::new(stream);
            let cancel = Arc::new(AtomicBool::new(false));
            let shutdown = AtomicBool::new(false);
            let started = Instant::now();

            let cancel_trigger = Arc::clone(&cancel);
            let killer = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                cancel_trigger.store(true, Ordering::SeqCst);
            });

            let res = read_chunked_client_body(&mut reader, &cancel, &shutdown, started);
            assert!(res.is_err());
            let _ = killer.join();
        }
        let _ = writer.join();
    }
}
