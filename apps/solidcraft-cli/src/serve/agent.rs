//! Host-side AI agent runner (`direct`, `api`, `cmd` modes) with approval queue, history, and cancellation.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::serve::discover::{self, DiscoveredAgent};
use crate::serve::session::EngineHandle;

const MAX_HISTORY_MESSAGES: usize = 500;
const MAX_API_STEPS: usize = 24;
const MAX_API_RESPONSE_BYTES: usize = 8 << 20;
const API_TIMEOUT: Duration = Duration::from_secs(120);
const CANCEL_POLL: Duration = Duration::from_millis(25);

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

    fn next_uid(&self, prefix: &str) -> String {
        let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}-{seq}")
    }

    fn push_message(&self, msg: Value) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.messages.len() >= MAX_HISTORY_MESSAGES {
            let drain = guard.messages.len() - MAX_HISTORY_MESSAGES + 1;
            guard.messages.drain(..drain);
        }
        guard.messages.push(msg);
    }

    pub fn start_turn(&self, message: String, approval_override: Option<ApprovalMode>) -> Result<String, (u16, String)> {
        let turn_id = self.next_uid("turn");
        let cancel = Arc::new(AtomicBool::new(false));
        let (effective_approval, active_snapshot) = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.busy {
                return Err((409, "agent turn is already in progress".to_string()));
            }
            if let Some(mode) = approval_override {
                guard.approval = mode;
            }
            guard.busy = true;
            guard.active_cancel = Some(Arc::clone(&cancel));
            let msg_id = format!("msg-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
            if guard.messages.len() >= MAX_HISTORY_MESSAGES {
                guard.messages.remove(0);
            }
            guard.messages.push(json!({
                "id": msg_id,
                "turn_id": turn_id,
                "role": "user",
                "text": message,
                "timestamp_ms": now_ms(),
            }));
            (guard.approval, guard.active.clone())
        };

        let runner = self.clone();
        let turn_id_worker = turn_id.clone();
        let spawn_res = std::thread::Builder::new().name(format!("solidcraft-agent-{turn_id}")).spawn(move || {
            runner.run_turn(&active_snapshot, &turn_id_worker, &message, effective_approval, &cancel);
            let mut guard = runner.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.busy = false;
            guard.active_cancel = None;
            guard.pending_approvals.clear();
            for (_, gate) in guard.approval_gates.drain() {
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

    fn emit_done(&self, turn_id: &str, text: &str) {
        self.engine.sse().broadcast("agent_done", json!({"turn_id": turn_id, "text": text}));
    }

    fn emit_error(&self, turn_id: &str, error: &str) {
        self.push_message(json!({
            "id": self.next_uid("msg"),
            "turn_id": turn_id,
            "role": "error",
            "text": error,
            "timestamp_ms": now_ms(),
        }));
        self.engine.sse().broadcast("agent_error", json!({"turn_id": turn_id, "error": error}));
    }

    fn run_turn(&self, active: &ActiveAgent, turn_id: &str, message: &str, approval: ApprovalMode, cancel: &AtomicBool) {
        let res = match active.mode {
            AgentMode::Direct => self.run_direct(turn_id, message, approval, cancel),
            AgentMode::Api => self.run_api(active, turn_id, message, approval, cancel),
            AgentMode::Cmd => self.run_cmd(active, turn_id, message, approval, cancel),
        };
        match res {
            Ok(final_text) => {
                if cancel.load(Ordering::SeqCst) {
                    self.emit_error(turn_id, "stopped by user");
                } else {
                    self.emit_done(turn_id, &final_text);
                }
            }
            Err(e) => self.emit_error(turn_id, &e),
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

        let mut history = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.llm_history.push(json!({"role": "user", "content": message}));
            guard.llm_history.clone()
        };

        let system_prompt = "You are SolidCraft's CAD modeling assistant. Units are millimetres and degrees, Z is up. Use the provided SolidCraft MCP tools (`find_commands`, `call_command`, `batch`, `inspect_design`, `measure`, `body_topology`) to inspect and modify the live 3D CAD design, then summarize concisely.";
        let mut final_reply = String::new();

        for _step in 0..MAX_API_STEPS {
            if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                return Err("stopped by user".to_string());
            }

            let mut messages = Vec::with_capacity(history.len() + 1);
            messages.push(json!({"role": "system", "content": system_prompt}));
            messages.extend(history.iter().cloned());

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
            {
                let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
                guard.llm_history = history.clone();
            }

            if tool_calls.is_empty() {
                return Ok(final_reply);
            }

            for tc in tool_calls {
                if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                    return Err("stopped by user".to_string());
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
                            allowed = self.request_approval(turn_id, &tool_name, &args, &summary, cancel)?;
                        }
                        if !allowed {
                            self.emit_tool_event(&call_id, turn_id, &tool_name, &args, "error", Some(&json!({"error": "denied by user"})));
                            "Tool call denied by user.".to_string()
                        } else {
                            self.emit_tool_event(&call_id, turn_id, &tool_name, &args, "running", None);
                            let (mcp_res, _rev) = self.engine.call_tool(tool_name.clone(), args.clone())?;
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
                guard.llm_history = history.clone();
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
        if !used_placeholder && let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(message.as_bytes());
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (out_tx, out_rx) = std::sync::mpsc::channel::<String>();
        let stdout_thread = stdout.map(|s| {
            std::thread::spawn(move || {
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
            })
        });
        let stderr_thread = stderr.map(|s| {
            std::thread::spawn(move || {
                let mut buf = String::new();
                let mut reader = BufReader::new(s);
                let _ = reader.by_ref().take(64 * 1024).read_to_string(&mut buf);
                buf
            })
        });

        let mut collected = Vec::new();
        let status = loop {
            while let Ok(line) = out_rx.try_recv() {
                if !line.is_empty() {
                    self.emit_assistant_text(turn_id, &line);
                    collected.push(line);
                }
            }
            if cancel.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(t) = stdout_thread {
                    let _ = t.join();
                }
                if let Some(t) = stderr_thread {
                    let _ = t.join();
                }
                return Err("stopped by user".to_string());
            }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => std::thread::sleep(CANCEL_POLL),
                Err(e) => return Err(format!("waiting for `{cmd_bin}`: {e}")),
            }
        };

        if let Some(t) = stdout_thread {
            let _ = t.join();
        }
        while let Ok(line) = out_rx.try_recv() {
            if !line.is_empty() {
                self.emit_assistant_text(turn_id, &line);
                collected.push(line);
            }
        }
        let stderr_text = stderr_thread.and_then(|t| t.join().ok()).unwrap_or_default();

        if !status.success() {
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

fn http_post_curl(url: &str, bearer: Option<&str>, body: &Value, cancel: &AtomicBool, shutdown: &AtomicBool) -> Result<(u16, Value), String> {
    let payload = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "120", "-X", "POST", "-H", "Content-Type: application/json"]);
    if let Some(key) = bearer {
        cmd.args(["-H", &format!("Authorization: Bearer {key}")]);
    }
    cmd.args(["-w", "\n%{http_code}", "--data-binary", "@-", url]);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("failed to run curl for HTTPS API request: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&payload).map_err(|e| format!("curl stdin: {e}"))?;
    }
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_thread = stdout.map(|s| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.take(MAX_API_RESPONSE_BYTES as u64).read_to_end(&mut buf);
            buf
        })
    });
    let err_thread = stderr.map(|s| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = s.take(64 * 1024).read_to_string(&mut buf);
            buf
        })
    });

    let status = loop {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(t) = out_thread {
                let _ = t.join();
            }
            if let Some(t) = err_thread {
                let _ = t.join();
            }
            return Err("stopped by user".to_string());
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(CANCEL_POLL),
            Err(e) => return Err(format!("curl wait: {e}")),
        }
    };

    let raw_out = out_thread.and_then(|t| t.join().ok()).unwrap_or_default();
    let raw_err = err_thread.and_then(|t| t.join().ok()).unwrap_or_default();
    if !status.success() {
        return Err(format!("curl failed ({status}): {}", raw_err.trim()));
    }
    let text = String::from_utf8_lossy(&raw_out);
    let (body_str, code_str) = text.rsplit_once('\n').ok_or_else(|| "unexpected curl output".to_string())?;
    let http_status = code_str.trim().parse::<u16>().map_err(|_| format!("invalid HTTP status `{code_str}`"))?;
    let json_val: Value = serde_json::from_str(body_str).unwrap_or_else(|_| json!({"raw": body_str}));
    Ok((http_status, json_val))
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
    loop {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            return Err("stopped by user".to_string());
        }
        if started.elapsed() > API_TIMEOUT {
            return Err("API request timed out".to_string());
        }
        let _ = reader.get_ref().set_read_timeout(Some(CANCEL_POLL));
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                raw_head.extend_from_slice(line.as_bytes());
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if raw_head.len() > 64 * 1024 {
                    return Err("API response headers too large".to_string());
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
            Err(e) => return Err(format!("API read: {e}")),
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
        let mut pos = 0;
        while pos < len {
            if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
                return Err("stopped by user".to_string());
            }
            if started.elapsed() > API_TIMEOUT {
                return Err("API response timed out".to_string());
            }
            let _ = reader.get_ref().set_read_timeout(Some(CANCEL_POLL));
            match reader.read(&mut buf[pos..]) {
                Ok(0) => return Err("unexpected EOF reading API body".to_string()),
                Ok(n) => pos += n,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                Err(e) => return Err(format!("API read body: {e}")),
            }
        }
        buf
    } else {
        let mut buf = Vec::new();
        loop {
            if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
                return Err("stopped by user".to_string());
            }
            if started.elapsed() > API_TIMEOUT {
                return Err("API response timed out".to_string());
            }
            let _ = reader.get_ref().set_read_timeout(Some(CANCEL_POLL));
            let mut tmp = [0u8; 4096];
            match reader.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len().saturating_add(n) > MAX_API_RESPONSE_BYTES {
                        return Err("API response exceeds maximum size".to_string());
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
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
        let mut line = String::new();
        loop {
            if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
                return Err("stopped by user".to_string());
            }
            if started.elapsed() > API_TIMEOUT {
                return Err("API response timed out".to_string());
            }
            let _ = reader.get_ref().set_read_timeout(Some(CANCEL_POLL));
            match reader.read_line(&mut line) {
                Ok(0) => return Err("unexpected EOF in chunked API response".to_string()),
                Ok(_) => break,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                Err(e) => return Err(format!("API chunk read: {e}")),
            }
        }
        let hex = line.split_once(';').map_or(line.as_str(), |(h, _)| h).trim();
        let size = usize::from_str_radix(hex, 16).map_err(|_| format!("invalid chunk size `{hex}`"))?;
        if size == 0 {
            break;
        }
        if out.len().saturating_add(size) > MAX_API_RESPONSE_BYTES {
            return Err("API chunked response exceeds maximum size".to_string());
        }
        let start = out.len();
        out.resize(start + size, 0);
        let mut pos = start;
        while pos < start + size {
            if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
                return Err("stopped by user".to_string());
            }
            let _ = reader.get_ref().set_read_timeout(Some(CANCEL_POLL));
            match reader.read(&mut out[pos..start + size]) {
                Ok(0) => return Err("unexpected EOF in chunk data".to_string()),
                Ok(n) => pos += n,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                Err(e) => return Err(format!("API chunk data: {e}")),
            }
        }
        let mut crlf = [0u8; 2];
        let mut cpos = 0;
        while cpos < 2 {
            let _ = reader.get_ref().set_read_timeout(Some(CANCEL_POLL));
            match reader.read(&mut crlf[cpos..]) {
                Ok(0) => return Err("unexpected EOF after chunk".to_string()),
                Ok(n) => cpos += n,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                Err(e) => return Err(format!("API chunk CRLF: {e}")),
            }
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
