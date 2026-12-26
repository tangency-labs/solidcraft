//! Script Recorder (RFC #40611 Phase 1): captures committed outermost engine commands into a
//! clean Recording IR, collapses mid-recording `edit.undo` / `edit.redo`, emits erasable
//! TypeScript for `craft_script::ts` (and JSON command scripts), runs whole-script `oxc` +
//! contract preflight, and replays TypeScript atomically in one Undo step via `Session::scratch`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use craft_script::ts::{TsLimits, TsRuntime, inspect_calls};
use craft_script::{Call, HostError, Outcome, Run, ScriptError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::cmd::{CommandSpec, did_you_mean};
use crate::schema::recorder::{PreflightIssue, PreflightResult, ReplayResult, StepInfo};
use crate::{EngineError, Result, Session, StepId, find_command, script_api};

/// Maximum number of steps held in one live recording session.
pub const MAX_RECORDED_STEPS: usize = 2_000;
/// Maximum serialized byte size of one step's parameter payload.
pub const MAX_STEP_PARAMS_BYTES: usize = 64 * 1024;
/// Maximum recording name length in characters.
pub const MAX_NAME_CHARS: usize = 120;
/// Maximum TypeScript source bytes accepted by preflight or replay.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

/// Worker thread stack size for QuickJS-NG replay on native targets (matches `code_mode.rs`).
#[cfg(not(target_arch = "wasm32"))]
const REPLAY_WORKER_STACK: usize = 16 * 1024 * 1024;

/// Live state of the session's Script Recorder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecorderState {
    #[default]
    Idle,
    Recording,
    Paused,
}

/// One captured command step in the Recording IR.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedStep {
    pub id: u64,
    pub enabled: bool,
    pub command: String,
    pub label: String,
    pub effect: craft_plugin::Effect,
    pub params: Value,
    /// Stable undo snapshot id created by this command, if it pushed an undo step.
    pub undo_step_id: Option<StepId>,
}

/// Per-session recording state (kept outside saved `.sc` files and outside undo snapshots).
#[derive(Clone, Debug)]
pub struct Recorder {
    pub state: RecorderState,
    pub name: String,
    pub include_reads: bool,
    pub collapse_undo: bool,
    pub truncated: bool,
    /// Monotonic counter incremented on every state or step mutation so UI views stay in sync.
    pub revision: u64,
    pub steps: Vec<RecordedStep>,
    /// Steps popped by `edit.undo` while recording so an immediate `edit.redo` restores them.
    undone_steps: Vec<(usize, RecordedStep)>,
    next_id: u64,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            state: RecorderState::Idle,
            name: String::new(),
            include_reads: false,
            collapse_undo: true,
            truncated: false,
            revision: 0,
            steps: Vec::new(),
            undone_steps: Vec::new(),
            next_id: 1,
        }
    }
}

impl Recorder {
    fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    pub fn start(&mut self, name: Option<String>, include_reads: Option<bool>, collapse_undo: Option<bool>, append: bool) {
        if !append {
            self.steps.clear();
            self.undone_steps.clear();
            self.truncated = false;
            self.next_id = 1;
        }
        if let Some(n) = name {
            self.name = n.trim().chars().take(MAX_NAME_CHARS).collect();
        } else if !append || self.name.is_empty() {
            self.name = "Recorded Script".to_owned();
        }
        if let Some(reads) = include_reads {
            self.include_reads = reads;
        }
        if let Some(collapse) = collapse_undo {
            self.collapse_undo = collapse;
        }
        self.state = RecorderState::Recording;
        self.bump();
    }

    pub fn pause(&mut self) -> Result<()> {
        if self.state != RecorderState::Recording {
            return Err(EngineError::BadParams { cmd: "recorder.pause".into(), msg: "script recorder is not currently recording".into() });
        }
        self.state = RecorderState::Paused;
        self.bump();
        Ok(())
    }

    pub fn resume(&mut self) -> Result<()> {
        if self.state != RecorderState::Paused {
            return Err(EngineError::BadParams { cmd: "recorder.resume".into(), msg: "script recorder is not paused".into() });
        }
        self.state = RecorderState::Recording;
        self.bump();
        Ok(())
    }

    pub fn stop(&mut self) {
        self.state = RecorderState::Idle;
        self.undone_steps.clear();
        self.bump();
    }

    pub fn discard(&mut self) {
        self.state = RecorderState::Idle;
        self.steps.clear();
        self.undone_steps.clear();
        self.truncated = false;
        self.next_id = 1;
        self.bump();
    }

    pub fn enabled_count(&self) -> usize {
        self.steps.iter().filter(|s| s.enabled).count()
    }

    pub fn edit_step(&mut self, id: u64, enabled: Option<bool>, delete: bool) -> Result<(bool, bool)> {
        let Some(pos) = self.steps.iter().position(|s| s.id == id) else {
            return Err(EngineError::BadParams { cmd: "recorder.edit_step".into(), msg: format!("no recorded step with id {id}") });
        };
        if delete {
            self.steps.remove(pos);
            self.bump();
            return Ok((true, false));
        }
        if let Some(flag) = enabled
            && let Some(step) = self.steps.get_mut(pos)
        {
            step.enabled = flag;
        }
        let now_enabled = self.steps.get(pos).is_some_and(|s| s.enabled);
        self.bump();
        Ok((false, now_enabled))
    }

    pub fn step_infos(&self) -> Vec<StepInfo> {
        self.steps
            .iter()
            .enumerate()
            .map(|(i, s)| StepInfo {
                index: i + 1,
                id: s.id,
                enabled: s.enabled,
                command: s.command.clone(),
                label: s.label.clone(),
                effect: match s.effect {
                    craft_plugin::Effect::Read => "read".to_owned(),
                    craft_plugin::Effect::Edit => "edit".to_owned(),
                    craft_plugin::Effect::Open => "open".to_owned(),
                },
                params: s.params.clone(),
                summary: summarize_params(&s.params),
            })
            .collect()
    }

    /// Capture one finished outermost non-live command from `Session::execute_spec_inner` or
    /// `Session::accept_commands`.
    pub(crate) fn note_command(
        &mut self,
        spec: &CommandSpec,
        given_params: &Value,
        changed: bool,
        hidden: bool,
        undo_step_id: Option<StepId>,
        undone_step_id: Option<StepId>,
        redone_step_id: Option<StepId>,
    ) {
        if self.state != RecorderState::Recording {
            return;
        }
        if spec.id.starts_with("recorder.") {
            return;
        }
        if matches!(spec.id, "edit.checkpoint" | "edit.restore_checkpoint") {
            return;
        }
        if spec.id == "edit.undo" {
            if self.collapse_undo
                && let Some(undone_id) = undone_step_id
                && let Some(pos) = self.steps.iter().rposition(|s| s.undo_step_id == Some(undone_id))
            {
                let popped = self.steps.remove(pos);
                self.undone_steps.push((pos, popped));
                self.bump();
            }
            return;
        }
        if spec.id == "edit.redo" {
            if self.collapse_undo
                && let Some(redone_id) = redone_step_id
                && self.undone_steps.last().is_some_and(|(_, s)| s.undo_step_id == Some(redone_id))
                && let Some((pos, restored)) = self.undone_steps.pop()
            {
                let idx = pos.min(self.steps.len());
                self.steps.insert(idx, restored);
                self.bump();
            }
            return;
        }
        if !should_record(spec, changed, hidden, self.include_reads) {
            return;
        }
        if self.steps.len() >= MAX_RECORDED_STEPS {
            self.truncated = true;
            self.bump();
            return;
        }
        let cleaned = clean_params(given_params);
        if serde_json::to_string(&cleaned).is_ok_and(|s| s.len() > MAX_STEP_PARAMS_BYTES) {
            return;
        }
        // Any new recorded edit breaks redo restoration for previously undone steps.
        self.undone_steps.clear();
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.steps.push(RecordedStep {
            id,
            enabled: true,
            command: spec.id.to_owned(),
            label: spec.label.to_owned(),
            effect: spec.effect,
            params: cleaned,
            undo_step_id,
        });
        self.bump();
    }

    /// Emit erasable TypeScript runnable directly in `craft_script::ts`.
    pub fn emit_typescript(&self) -> String {
        let mut out = String::new();
        let title = if self.name.is_empty() { "Recorded Script" } else { self.name.as_str() };
        for line in title.split(['\n', '\r', '\u{2028}', '\u{2029}']) {
            if !line.is_empty() {
                let _ = writeln!(out, "// {line}");
            }
        }
        let _ = writeln!(out, "// Recorded with SolidCraft Script Recorder");
        let enabled: Vec<&RecordedStep> = self.steps.iter().filter(|s| s.enabled).collect();
        if enabled.is_empty() {
            let _ = writeln!(out, "// (no recorded steps yet)");
            return out;
        }
        let _ = writeln!(out);
        let bindable: BTreeSet<&'static str> = script_api::script_commands().into_iter().collect();
        for (i, step) in enabled.iter().enumerate() {
            let _ = writeln!(out, "// {}. {}", i + 1, step.label);
            let args = format_js_object(&step.params);
            if bindable.contains(step.command.as_str()) {
                let _ = writeln!(out, "{}({args});", step.command);
            } else {
                let cmd_lit = serde_json::to_string(&step.command).unwrap_or_else(|_| "\"\"".to_owned());
                let _ = writeln!(out, "cmd({cmd_lit}, {args});");
            }
        }
        out
    }

    /// Emit a SolidCraft JSON command script (`{"commands": [...]}`) compatible with
    /// `solidcraft-cli run`.
    pub fn emit_script_json(&self) -> Value {
        let commands: Vec<Value> = self.steps.iter().filter(|s| s.enabled).map(|s| json!({ "command": s.command, "params": s.params })).collect();
        json!({ "commands": commands })
    }
}

/// Whether a finished outermost command should be captured into the recording.
fn should_record(spec: &CommandSpec, changed: bool, hidden: bool, include_reads: bool) -> bool {
    if script_api::NOT_IN_SCRIPTS.contains(&spec.id) || is_replay_refused(spec.id) {
        return false;
    }
    if is_replay_context_command(spec.id) {
        return true;
    }
    if spec.effect == craft_plugin::Effect::Edit {
        return changed || hidden || spec.id.starts_with("file.export") || spec.id.starts_with("drawing.export");
    }
    if include_reads {
        // Skip noisy viewport/cursor/panel commands even when include_reads is enabled.
        return !spec.id.starts_with("view.")
            && !spec.id.starts_with("tab.")
            && !spec.id.starts_with("panel.")
            && !spec.id.starts_with("layout.")
            && !spec.id.starts_with("select.");
    }
    false
}

/// Context-switching commands that leave `Document` unchanged on their own but are required to
/// replay subsequent commands accurately.
fn is_replay_context_command(id: &str) -> bool {
    matches!(
        id,
        "sketch.create"
            | "sketch.enter"
            | "sketch.finish"
            | "sketch.cancel"
            | "component.activate"
            | "component.activate.parent"
            | "document.units"
            | "browser.visibility"
    )
}

/// Strip transient live-gesture flags from recorded parameters.
fn clean_params(raw: &Value) -> Value {
    match raw {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if k == "live" {
                    continue;
                }
                out.insert(k.clone(), v.clone());
            }
            Value::Object(out)
        }
        Value::Null => json!({}),
        other => other.clone(),
    }
}

/// Compact one-line summary of a command's parameters for the UI step list.
pub fn summarize_params(params: &Value) -> String {
    let Some(map) = params.as_object() else {
        return String::new();
    };
    if map.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    for (k, v) in map.iter().take(4) {
        let val = match v {
            Value::String(s) => {
                if s.chars().count() > 20 {
                    let cut: String = s.chars().take(18).collect();
                    format!("\"{cut}…\"")
                } else {
                    format!("\"{s}\"")
                }
            }
            Value::Array(a) if a.len() > 3 => format!("[{} items]", a.len()),
            Value::Object(o) => format!("{{{} keys}}", o.len()),
            other => {
                let s = other.to_string();
                if s.len() > 24 { format!("{}…", s.chars().take(22).collect::<String>()) } else { s }
            }
        };
        parts.push(format!("{k}: {val}"));
    }
    if map.len() > 4 {
        parts.push(format!("+{} more", map.len() - 4));
    }
    parts.join(", ")
}

/// Format a JSON object cleanly as a TypeScript object literal (valid erasable TS/JS).
fn format_js_object(value: &Value) -> String {
    let compact = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_owned());
    if compact.len() <= 96 {
        return compact;
    }
    serde_json::to_string_pretty(value).unwrap_or(compact)
}

/// Commands that cannot safely run inside an atomic `recorder.replay` transaction.
pub fn is_replay_refused(id: &str) -> bool {
    id.starts_with("recorder.")
        || id.starts_with("tab.")
        || id.starts_with("panel.")
        || id.starts_with("layout.")
        || matches!(
            id,
            "component.edit_in_place"
                | "component.finish_edit"
                | "edit.checkpoint"
                | "edit.restore_checkpoint"
                | "view.next_tab"
                | "view.previous_tab"
                | "document.activate"
                | "document.close"
                | "doc.open"
                | "doc.new"
                | "file.import"
                | "file.new"
        )
}

/// Whole-script static validation: runs `oxc` syntax & erasable-TS checks and verifies every
/// command call and static object-literal key against the engine command registry and contracts.
pub fn preflight_typescript(source: &str) -> PreflightResult {
    if source.len() > MAX_SOURCE_BYTES {
        return PreflightResult {
            ok: false,
            commands_checked: 0,
            issues: vec![PreflightIssue {
                line: 1,
                column: 1,
                kind: "limit".to_owned(),
                command: None,
                key: None,
                message: format!("script is {} bytes; at most {MAX_SOURCE_BYTES} bytes are allowed", source.len()),
                suggestion: None,
            }],
        };
    }

    let calls = match inspect_calls(source) {
        Ok(c) => c,
        Err(e) => {
            return PreflightResult {
                ok: false,
                commands_checked: 0,
                issues: vec![PreflightIssue {
                    line: e.line,
                    column: e.column,
                    kind: "syntax".to_owned(),
                    command: None,
                    key: None,
                    message: e.message,
                    suggestion: None,
                }],
            };
        }
    };

    let mut issues = Vec::new();
    for site in &calls {
        let Some(spec) = find_command(&site.command).filter(|s| s.planned.is_none()) else {
            let suggestion = closest_command_name(&site.command);
            let near = did_you_mean(&site.command);
            issues.push(PreflightIssue {
                line: site.line,
                column: site.column,
                kind: "unknown_command".to_owned(),
                command: Some(site.command.clone()),
                key: None,
                message: format!("unknown command `{}`{near}", site.command),
                suggestion,
            });
            continue;
        };

        if script_api::NOT_IN_SCRIPTS.contains(&spec.id) || is_replay_refused(spec.id) {
            issues.push(PreflightIssue {
                line: site.line,
                column: site.column,
                kind: "refused_command".to_owned(),
                command: Some(spec.id.to_owned()),
                key: None,
                message: format!("`{}` cannot run inside a recorded script", spec.id),
                suggestion: None,
            });
            continue;
        }

        if let (Some(contract), Some(arg_keys)) = (spec.contract, &site.arg_keys) {
            let allowed = contract.allowed_keys();
            for arg in arg_keys {
                if !allowed.contains(&arg.key) {
                    let suggestion = crate::schema::check::nearest(&arg.key, &allowed);
                    let message = match &suggestion {
                        Some(s) => format!("{}: unknown key `{}`; did you mean `{s}`?", spec.id, arg.key),
                        None => format!("{}: unknown key `{}`", spec.id, arg.key),
                    };
                    issues.push(PreflightIssue {
                        line: arg.line,
                        column: arg.column,
                        kind: "unknown_key".to_owned(),
                        command: Some(spec.id.to_owned()),
                        key: Some(arg.key.clone()),
                        message,
                        suggestion,
                    });
                }
            }
        }
    }

    PreflightResult { ok: issues.is_empty(), commands_checked: calls.len(), issues }
}

fn closest_command_name(id: &str) -> Option<String> {
    let hint = did_you_mean(id);
    let rest = hint.split('`').nth(1)?;
    Some(rest.to_owned())
}

/// Host bridging `craft_script::ts` calls onto an isolated scratch [`Session`].
struct ScratchScriptHost {
    session: Mutex<Option<Session>>,
    commands_run: Mutex<usize>,
    #[cfg(target_arch = "wasm32")]
    use_host_call: bool,
}

impl ScratchScriptHost {
    fn new(scratch: Session) -> Self {
        Self {
            session: Mutex::new(Some(scratch)),
            commands_run: Mutex::new(0),
            #[cfg(target_arch = "wasm32")]
            use_host_call: true,
        }
    }

    fn take_session(&self) -> Option<Session> {
        self.session.lock().ok().and_then(|mut guard| guard.take())
    }

    fn count(&self) -> usize {
        self.commands_run.lock().map(|c| *c).unwrap_or(0)
    }
}

impl script_api::ScriptHost for ScratchScriptHost {
    fn command(&self, _call: &Call<'_>, id: &str, params: Value, options: Option<Value>) -> std::result::Result<Value, HostError> {
        if script_api::NOT_IN_SCRIPTS.contains(&id) || is_replay_refused(id) {
            return Err(HostError::Refused { kind: "refused_command".into(), message: format!("`{id}` cannot run inside a recorded script") });
        }
        if let Some(opts) = &options
            && let Some(obj) = opts.as_object()
            && !obj.is_empty()
        {
            return Err(HostError::failed(format!("{id}: step options are not supported during local script replay")));
        }
        let mut guard = self.session.lock().map_err(|_| HostError::failed("script replay session lock poisoned"))?;
        let Some(session) = guard.as_mut() else {
            return Err(HostError::failed("script replay session is no longer available"));
        };
        #[cfg(target_arch = "wasm32")]
        let _host_call = self.use_host_call.then(crate::frames::host_call);
        let reply =
            session.execute(id, &params).map_err(|e| HostError::Command { command: id.to_owned(), error: json!({ "message": e.to_string() }) })?;
        if let Ok(mut c) = self.commands_run.lock() {
            *c = c.saturating_add(1);
        }
        Ok(reply)
    }

    fn expect(&self, _call: &Call<'_>, expectation: Value) -> std::result::Result<Value, HostError> {
        let mut guard = self.session.lock().map_err(|_| HostError::failed("script replay session lock poisoned"))?;
        let Some(session) = guard.as_mut() else {
            return Err(HostError::failed("script replay session is no longer available"));
        };
        let measure = session.execute("inspect.measure", &json!({})).map_err(|e| HostError::failed(format!("expect: measure failed: {e}")))?;
        let bodies = measure["bodies"].as_array().map_or(0, Vec::len);
        let volume_mm3 = measure["total"]["volume_mm3"].as_f64();
        let mut mismatches = Vec::new();
        if let Some(want_bodies) = expectation.get("bodies").and_then(Value::as_u64)
            && bodies as u64 != want_bodies
        {
            mismatches.push(format!("expected {want_bodies} bodies, got {bodies}"));
        }
        if let Some(want_vol) = expectation.get("volume_mm3").and_then(Value::as_f64) {
            let tol = expectation.get("tol").and_then(Value::as_f64).filter(|t| t.is_finite() && *t > 0.0).unwrap_or(0.002);
            match volume_mm3 {
                Some(got) if (got - want_vol).abs() <= want_vol.abs().max(1.0) * tol => {}
                Some(got) => mismatches.push(format!("expected volume_mm3 {want_vol}, got {got:.4}")),
                None => mismatches.push(format!("expected volume_mm3 {want_vol}, got no closed volume")),
            }
        }
        if !mismatches.is_empty() {
            return Err(HostError::Refused { kind: "expectation".into(), message: format!("expect failed: {}", mismatches.join("; ")) });
        }
        Ok(json!({ "ok": true, "measured": { "volume_mm3": volume_mm3, "bodies": bodies } }))
    }
}

/// Replay `source` in `craft_script::ts` against an isolated scratch copy of `session`.
/// On error, the scratch copy is dropped and `session` is untouched. On success, the scratch
/// copy is adopted into `session` so the outer `Session::execute("recorder.replay")` records
/// exactly one Undo step.
pub fn replay_typescript(session: &mut Session, source: &str) -> Result<ReplayResult> {
    let check = preflight_typescript(source);
    if !check.ok {
        let summary = check.issues.iter().take(5).map(|i| format!("line {}:{}: {}", i.line, i.column, i.message)).collect::<Vec<_>>().join("; ");
        return Err(EngineError::BadParams { cmd: "recorder.replay".into(), msg: format!("preflight failed: {summary}") });
    }

    let mut scratch = session.scratch();
    // Ensure a replay never records into the scratch copy.
    scratch.recorder.state = RecorderState::Idle;

    let host = Arc::new(ScratchScriptHost::new(scratch));
    let outcome = run_ts_on_host(source, host.clone()).map_err(|e| EngineError::Other(format_script_error(&e)))?;

    let commands_run = host.count();
    let Some(mut computed) = host.take_session() else {
        return Err(EngineError::Other("script replay did not return its scratch session".into()));
    };
    let changed = !Arc::ptr_eq(&session.doc, &computed.doc) || session.visibility != computed.visibility;
    if changed {
        computed.undo.clear();
        computed.redo.clear();
        session.accept_computed(computed)?;
    }
    Ok(ReplayResult { commands_run, output: outcome.output, value: outcome.value, changed })
}

#[cfg(not(target_arch = "wasm32"))]
fn run_ts_on_host(source: &str, host: Arc<ScratchScriptHost>) -> std::result::Result<Outcome, ScriptError> {
    let src = source.to_owned();
    let vfs_ctx = solidcraft_io::vfs::ThreadContext::current();
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new().name("recorder_replay".into()).stack_size(REPLAY_WORKER_STACK).spawn_scoped(scope, move || {
            vfs_ctx.run(|| {
                let rt = TsRuntime::new(script_api::profile(TsLimits::agent(), host))
                    .map_err(|e| ScriptError::Internal { message: format!("script binding: {e}") })?;
                rt.run(&src, &Run::new())
            })
        });
        match worker {
            Ok(handle) => {
                handle.join().unwrap_or_else(|_| Err(ScriptError::Internal { message: "script replay thread stopped unexpectedly".into() }))
            }
            Err(e) => Err(ScriptError::Internal { message: format!("could not start script replay thread: {e}") }),
        }
    })
}

#[cfg(target_arch = "wasm32")]
fn run_ts_on_host(source: &str, host: Arc<ScratchScriptHost>) -> std::result::Result<Outcome, ScriptError> {
    let rt = TsRuntime::new(script_api::profile(TsLimits::agent(), host))
        .map_err(|e| ScriptError::Internal { message: format!("script binding: {e}") })?;
    rt.run(source, &Run::new())
}

fn format_script_error(e: &ScriptError) -> String {
    match e {
        ScriptError::Command { line, column, command, error } => {
            let detail = error.get("message").and_then(Value::as_str).map_or_else(|| error.to_string(), str::to_owned);
            match (line, column) {
                (Some(l), Some(c)) => format!("line {l}:{c} ({command}): {detail}"),
                (Some(l), None) => format!("line {l} ({command}): {detail}"),
                _ => format!("{command}: {detail}"),
            }
        }
        other => other.to_string(),
    }
}
