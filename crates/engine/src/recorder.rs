//! Script Recorder (RFC #40611 Phase 1): captures committed outermost engine commands into a
//! clean Recording IR, collapses mid-recording `edit.undo` / `edit.redo`, emits erasable
//! TypeScript for `craft_script::ts` (and JSON command scripts), runs whole-script `oxc` +
//! contract preflight, and replays TypeScript atomically in one Undo step via `Session::scratch`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use craft_script::ts::{TsLimits, TsRuntime, inspect_calls};
use craft_script::{Call, HostError, Outcome, Run, ScriptError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::cmd::{CommandSpec, did_you_mean};
use crate::schema::recorder::{
    CapabilityTier, PickHint, PickMode, PreflightIssue, PreflightResult, PromoteMode, PromotedInputInfo, ReplayResult, StepInfo,
};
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

/// Kind of named resource created by a recorded command and rebound in emitted TypeScript.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceKind {
    Sketch,
    Plane,
    Axis,
    Point,
    Component,
    Joint,
    Origin,
}

impl ResourceKind {
    const fn var_prefix(self) -> &'static str {
        match self {
            Self::Sketch => "sketch",
            Self::Plane => "plane",
            Self::Axis => "axis",
            Self::Point => "point",
            Self::Component => "comp",
            Self::Joint => "joint",
            Self::Origin => "origin",
        }
    }

    const fn reply_key(self) -> &'static str {
        match self {
            Self::Origin => "origin",
            Self::Sketch | Self::Plane | Self::Axis | Self::Point | Self::Component | Self::Joint => "name",
        }
    }
}

/// One named resource created by a command (`reply.name` or `reply.origin`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedResource {
    pub kind: ResourceKind,
    pub name: String,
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
    /// Body names created by this command (from `reply.created_bodies`), used so emitted
    /// TypeScript binds created bodies to local variables instead of hardcoding `Body3`.
    pub created_bodies: Vec<String>,
    /// Feature id created by this command (from `reply.feature`), used so emitted TypeScript
    /// rebinds topology face/edge tags like `F6:+z`, `F6:+z|F6:-x`, and `F4:+z@F7.1`.
    pub created_feature: Option<u64>,
    /// Named resource created by this command (sketch, construction plane/axis/point, component,
    /// joint, or joint origin), rebound when referenced by later steps.
    pub created_resource: Option<CreatedResource>,
    /// Numeric sketch id created by `sketch.create` / `sketch.create3d` (from `reply.sketch`),
    /// used when later UI commands pass numeric `sketch: 7` instead of `"Sketch3"`.
    pub created_sketch_id: Option<u64>,
    /// Static capability classification for this step.
    pub capability: CapabilityTier,
    /// Pick resolution metadata synthesized for `faces` / `edges` selections.
    pub pick_hints: Vec<PickHint>,
    /// Parameters promoted to script inputs (`param_key -> input_name`).
    pub promoted: BTreeMap<String, String>,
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

    /// Highest capability tier required across all enabled steps.
    pub fn capability_audit(&self) -> CapabilityTier {
        self.steps.iter().filter(|s| s.enabled).map(|s| s.capability).max().unwrap_or(CapabilityTier::PureModelling)
    }

    /// Collect all promoted script inputs across enabled steps in step order.
    pub fn promoted_inputs(&self) -> Vec<PromotedInputInfo> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for step in self.steps.iter().filter(|s| s.enabled) {
            for (param, input_name) in &step.promoted {
                if !seen.insert(input_name.clone()) {
                    continue;
                }
                let default_value = step.params.get(param).cloned().unwrap_or(Value::Null);
                let ts_type = infer_ts_type(&default_value).to_owned();
                out.push(PromotedInputInfo { name: input_name.clone(), step_id: step.id, param: param.clone(), ts_type, default_value });
            }
        }
        out
    }

    /// Bind or unbind a step parameter as a promoted input, semantic `model.select` query,
    /// active selection, or literal.
    pub fn promote_input(
        &mut self,
        step_id: u64,
        param: &str,
        mode: PromoteMode,
        input_name: Option<String>,
        query: Option<Value>,
    ) -> Result<(Option<String>, usize)> {
        let Some(pos) = self.steps.iter().position(|s| s.id == step_id) else {
            return Err(EngineError::BadParams { cmd: "recorder.promote_input".into(), msg: format!("no recorded step with id {step_id}") });
        };
        let key = param.trim();
        if key.is_empty() {
            return Err(EngineError::BadParams { cmd: "recorder.promote_input".into(), msg: "`param` must not be empty".into() });
        }
        let step = &mut self.steps[pos];
        let mut bound_name = None;
        match mode {
            PromoteMode::Input => {
                if step.params.get(key).is_none() {
                    return Err(EngineError::BadParams {
                        cmd: "recorder.promote_input".into(),
                        msg: format!("step {step_id} ({}) has no parameter `{key}`", step.command),
                    });
                }
                let candidate = input_name.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(key);
                if !is_js_identifier(candidate) {
                    return Err(EngineError::BadParams {
                        cmd: "recorder.promote_input".into(),
                        msg: format!("`{candidate}` is not a valid JavaScript identifier"),
                    });
                }
                step.promoted.insert(key.to_owned(), candidate.to_owned());
                for hint in &mut step.pick_hints {
                    if hint.param == key {
                        hint.mode = PickMode::Input;
                        hint.reason = format!("input `{candidate}`");
                    }
                }
                bound_name = Some(candidate.to_owned());
            }
            PromoteMode::Literal => {
                step.promoted.remove(key);
                for hint in &mut step.pick_hints {
                    if hint.param == key {
                        hint.mode = PickMode::Exact;
                        hint.query = None;
                        hint.reason = "exact pick".to_owned();
                    }
                }
            }
            PromoteMode::Semantic => {
                step.promoted.remove(key);
                let existing = step.pick_hints.iter().position(|h| h.param == key);
                if let Some(q) = query {
                    if let Some(idx) = existing {
                        step.pick_hints[idx].mode = PickMode::Semantic;
                        step.pick_hints[idx].query = Some(q);
                        step.pick_hints[idx].reason = "custom model.select query".to_owned();
                    } else {
                        step.pick_hints.push(PickHint {
                            param: key.to_owned(),
                            index: 0,
                            mode: PickMode::Semantic,
                            query: Some(q),
                            reason: "custom model.select query".to_owned(),
                        });
                    }
                } else if existing.is_some_and(|idx| step.pick_hints[idx].query.is_some()) {
                    if let Some(idx) = existing {
                        step.pick_hints[idx].mode = PickMode::Semantic;
                    }
                } else {
                    return Err(EngineError::BadParams {
                        cmd: "recorder.promote_input".into(),
                        msg: "`query` is required when no semantic query was synthesized for this pick".into(),
                    });
                }
            }
            PromoteMode::ActiveSelection => {
                step.promoted.remove(key);
                if let Some(hint) = step.pick_hints.iter_mut().find(|h| h.param == key) {
                    hint.mode = PickMode::ActiveSelection;
                    hint.reason = "active viewport selection".to_owned();
                } else {
                    step.pick_hints.push(PickHint {
                        param: key.to_owned(),
                        index: 0,
                        mode: PickMode::ActiveSelection,
                        query: None,
                        reason: "active viewport selection".to_owned(),
                    });
                }
            }
        }
        self.bump();
        Ok((bound_name, self.promoted_inputs().len()))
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
                capability: s.capability,
                params: s.params.clone(),
                summary: summarize_params(&s.params),
                pick_hints: s.pick_hints.clone(),
            })
            .collect()
    }

    /// Capture one finished outermost non-live command from `Session::execute_spec_inner` or
    /// `Session::accept_commands`.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_command(
        &mut self,
        spec: &CommandSpec,
        given_params: &Value,
        reply: &Value,
        changed: bool,
        hidden: bool,
        undo_step_id: Option<StepId>,
        undone_step_id: Option<StepId>,
        redone_step_id: Option<StepId>,
    ) {
        self.note_command_with_hints(spec, given_params, reply, changed, hidden, undo_step_id, undone_step_id, redone_step_id, Vec::new());
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_command_with_hints(
        &mut self,
        spec: &CommandSpec,
        given_params: &Value,
        reply: &Value,
        changed: bool,
        hidden: bool,
        undo_step_id: Option<StepId>,
        undone_step_id: Option<StepId>,
        redone_step_id: Option<StepId>,
        pick_hints: Vec<PickHint>,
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
        let cleaned = clean_params(spec.id, given_params);
        if serde_json::to_string(&cleaned).is_ok_and(|s| s.len() > MAX_STEP_PARAMS_BYTES) {
            return;
        }
        // Any new recorded edit breaks redo restoration for previously undone steps.
        self.undone_steps.clear();
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let created_bodies = extract_created_bodies(reply);
        let created_feature = reply.get("feature").and_then(Value::as_u64);
        let created_resource = created_resource_for(spec.id, reply);
        let created_sketch_id = matches!(spec.id, "sketch.create" | "sketch.create3d").then(|| reply.get("sketch").and_then(Value::as_u64)).flatten();
        let capability = capability_for(spec);
        self.steps.push(RecordedStep {
            id,
            enabled: true,
            command: spec.id.to_owned(),
            label: spec.label.to_owned(),
            effect: spec.effect,
            params: cleaned,
            created_bodies,
            created_feature,
            created_resource,
            created_sketch_id,
            capability,
            pick_hints,
            promoted: BTreeMap::new(),
            undo_step_id,
        });
        self.bump();
    }

    /// Emit erasable TypeScript runnable directly in `craft_script::ts`.
    pub fn emit_typescript(&self) -> String {
        self.emit_typescript_with_overrides(None)
    }

    /// Emit erasable TypeScript with optional runtime overrides for promoted `inputs.*`.
    pub fn emit_typescript_with_overrides(&self, overrides: Option<&Map<String, Value>>) -> String {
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

        let inputs = self.promoted_inputs();
        if !inputs.is_empty() {
            let _ = writeln!(out, "interface Inputs {{");
            for inp in &inputs {
                let _ = writeln!(out, "  {}: {};", inp.name, inp.ts_type);
            }
            let _ = writeln!(out, "}}");
            let _ = writeln!(out, "const inputs: Inputs = {{");
            for (idx, inp) in inputs.iter().enumerate() {
                let val = overrides.and_then(|m| m.get(&inp.name)).unwrap_or(&inp.default_value);
                let json_val = serde_json::to_string(val).unwrap_or_else(|_| "null".to_owned());
                let comma = if idx + 1 < inputs.len() { "," } else { "" };
                let _ = writeln!(out, "  {}: {json_val}{comma}", inp.name);
            }
            let _ = writeln!(out, "}};");
            let _ = writeln!(out);
        }

        let bindable: BTreeSet<&'static str> = script_api::script_commands().into_iter().collect();

        // Collect all body names, named resources (sketches, construction planes/axes/points,
        // components, joints, joint origins), and `F<id>:` topology references used by later
        // steps or semantic pick queries so we bind newly created resources to local variables.
        let mut referenced_bodies = BTreeSet::new();
        let mut referenced_resources = BTreeSet::new();
        let mut referenced_sketch_ids = BTreeSet::new();
        let mut referenced_features = BTreeSet::new();
        for step in &enabled {
            collect_referenced_bodies(&step.params, &mut referenced_bodies);
            collect_referenced_resources(&step.params, &mut referenced_resources);
            collect_referenced_sketch_ids(&step.params, &mut referenced_sketch_ids);
            collect_referenced_features(&step.params, &mut referenced_features);
            collect_referenced_feature_ids(&step.params, &mut referenced_features);
            for hint in &step.pick_hints {
                if hint.mode == PickMode::Semantic
                    && let Some(q) = &hint.query
                {
                    collect_referenced_bodies(q, &mut referenced_bodies);
                    if let Some(fid) = q.get("feature").and_then(Value::as_u64) {
                        referenced_features.insert(fid);
                    }
                }
            }
        }

        let mut bindings = EmitBindings::default();
        let mut next_body_var: usize = 1;
        let mut next_resource_var: BTreeMap<ResourceKind, usize> = BTreeMap::new();
        let mut next_sel_var: usize = 1;

        for (i, step) in enabled.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let step_num = i + 1;
            let _ = writeln!(out, "// {step_num}. {}", step.label);

            // Emit verified `model.select` queries for semantic picks before the step call.
            let mut pick_overrides: BTreeMap<(String, usize), String> = BTreeMap::new();
            for hint in &step.pick_hints {
                if hint.mode == PickMode::Semantic
                    && let Some(q) = &hint.query
                {
                    let sel_var = format!("sel{next_sel_var}");
                    next_sel_var = next_sel_var.saturating_add(1);
                    let q_ts = format_select_query(q, &bindings);
                    let _ = writeln!(out, "const {sel_var} = model.select({q_ts});");
                    let expr = if hint.param == "edges" { format!("{sel_var}.matches[0].point") } else { format!("{sel_var}.matches[0].name") };
                    pick_overrides.insert((hint.param.clone(), hint.index), expr);
                }
            }

            let args = format_ts_step_params(&step.params, &bindings, &step.promoted, &pick_overrides);
            let call = if bindable.contains(step.command.as_str()) {
                format!("{}({args})", step.command)
            } else {
                let cmd_lit = serde_json::to_string(&step.command).unwrap_or_else(|_| "\"\"".to_owned());
                format!("cmd({cmd_lit}, {args})")
            };

            let to_bind_bodies: Vec<(usize, &String)> =
                step.created_bodies.iter().enumerate().filter(|(_, name)| referenced_bodies.contains(name.as_str())).collect();
            let bind_feature = step.created_feature.filter(|fid| referenced_features.contains(fid));
            let bind_sketch_id = step.created_sketch_id.filter(|sid| referenced_sketch_ids.contains(sid));
            let bind_resource = step.created_resource.as_ref().filter(|res| referenced_resources.contains(&(res.kind, res.name.clone())));

            if to_bind_bodies.is_empty() && bind_feature.is_none() && bind_sketch_id.is_none() && bind_resource.is_none() {
                let _ = writeln!(out, "{call};");
            } else {
                let step_var = format!("step{step_num}");
                let _ = writeln!(out, "const {step_var} = {call};");
                if let Some(fid) = bind_feature {
                    bindings.feature_vars.insert(fid, step_var.clone());
                }
                if let Some(sid) = bind_sketch_id {
                    bindings.sketch_id_vars.insert(sid, step_var.clone());
                }
                for (idx, body_name) in to_bind_bodies {
                    let var = format!("body{next_body_var}");
                    next_body_var = next_body_var.saturating_add(1);
                    let fallback = serde_json::to_string(body_name).unwrap_or_else(|_| "\"Body1\"".to_owned());
                    let _ = writeln!(out, "const {var} = {step_var}.created_bodies?.[{idx}] ?? {fallback};");
                    bindings.body_vars.insert(body_name.clone(), var);
                }
                if let Some(res) = bind_resource {
                    let counter = next_resource_var.entry(res.kind).or_insert(1);
                    let var = format!("{}{}", res.kind.var_prefix(), *counter);
                    *counter = counter.saturating_add(1);
                    let fallback = serde_json::to_string(&res.name).unwrap_or_else(|_| "\"\"".to_owned());
                    let _ = writeln!(out, "const {var} = {step_var}.{} ?? {fallback};", res.kind.reply_key());
                    bindings.resource_vars.insert((res.kind, res.name.clone()), var);
                }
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
            | "sketch.create3d"
            | "sketch.enter"
            | "sketch.edit"
            | "sketch.finish"
            | "sketch.cancel"
            | "drawing.sketch.create"
            | "drawing.sketch.edit"
            | "component.activate"
            | "component.activate.parent"
            | "document.units"
            | "browser.visibility"
    )
}

/// Strip transient UI/gesture flags from recorded parameters.
fn clean_params(cmd_id: &str, raw: &Value) -> Value {
    let strip_view = matches!(cmd_id, "sketch.create" | "sketch.create3d" | "sketch.edit" | "drawing.sketch.create" | "drawing.sketch.edit");
    match raw {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if k == "live" || (strip_view && k == "view") {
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

/// Extract newly created body names from a command reply.
fn extract_created_bodies(reply: &Value) -> Vec<String> {
    if let Some(arr) = reply.get("created_bodies").and_then(Value::as_array) {
        let names: Vec<String> = arr.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        if !names.is_empty() {
            return names;
        }
    }
    if let Some(name) = reply.get("body").and_then(Value::as_str)
        && !name.is_empty()
    {
        return vec![name.to_owned()];
    }
    Vec::new()
}

fn is_single_body_key(key: &str) -> bool {
    matches!(key, "body" | "target" | "tool" | "solid" | "path_body" | "face_body")
}

fn is_body_list_key(key: &str) -> bool {
    matches!(key, "bodies" | "tools" | "solids" | "targets" | "participants")
}

fn created_resource_for(cmd_id: &str, reply: &Value) -> Option<CreatedResource> {
    let kind = if matches!(cmd_id, "sketch.create" | "sketch.create3d") {
        ResourceKind::Sketch
    } else if cmd_id.starts_with("construct.plane.") {
        ResourceKind::Plane
    } else if cmd_id.starts_with("construct.axis.") {
        ResourceKind::Axis
    } else if cmd_id.starts_with("construct.point.") {
        ResourceKind::Point
    } else if cmd_id == "component.create" {
        ResourceKind::Component
    } else if matches!(cmd_id, "joint.create" | "joint.as_built") {
        ResourceKind::Joint
    } else if cmd_id == "joint.origin" {
        ResourceKind::Origin
    } else {
        return None;
    };
    let name = reply.get(kind.reply_key()).and_then(Value::as_str).filter(|s| !s.is_empty())?.to_owned();
    Some(CreatedResource { kind, name })
}

fn resource_key_kind(key: &str) -> Option<ResourceKind> {
    match key {
        "sketch" | "path_sketch" => Some(ResourceKind::Sketch),
        "plane" | "base" | "plane1" | "plane2" | "plane3" => Some(ResourceKind::Plane),
        "axis" | "axis1" | "axis2" => Some(ResourceKind::Axis),
        "point" | "point1" | "point2" | "point3" => Some(ResourceKind::Point),
        "component" | "parent" | "from" | "to" => Some(ResourceKind::Component),
        "joint" | "joint1" | "joint2" => Some(ResourceKind::Joint),
        "origin" | "a" | "b" => Some(ResourceKind::Origin),
        _ => None,
    }
}

fn resource_list_kind(key: &str) -> Option<ResourceKind> {
    match key {
        "planes" => Some(ResourceKind::Plane),
        "components" => Some(ResourceKind::Component),
        "joints" => Some(ResourceKind::Joint),
        _ => None,
    }
}

fn collect_referenced_bodies(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if is_single_body_key(k)
                    && let Some(s) = v.as_str()
                {
                    out.insert(s.to_owned());
                } else if is_body_list_key(k)
                    && let Some(arr) = v.as_array()
                {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            out.insert(s.to_owned());
                        }
                    }
                } else {
                    collect_referenced_bodies(v, out);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_referenced_bodies(item, out);
            }
        }
        _ => {}
    }
}

fn is_js_identifier(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn format_ts_key(key: &str) -> String {
    if is_js_identifier(key) { key.to_owned() } else { serde_json::to_string(key).unwrap_or_else(|_| "\"\"".to_owned()) }
}

#[derive(Default)]
struct EmitBindings {
    body_vars: BTreeMap<String, String>,
    resource_vars: BTreeMap<(ResourceKind, String), String>,
    sketch_id_vars: BTreeMap<u64, String>,
    feature_vars: BTreeMap<u64, String>,
}

fn collect_referenced_sketch_ids(value: &Value, out: &mut BTreeSet<u64>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if matches!(k.as_str(), "sketch" | "path_sketch")
                    && let Some(id) = v.as_u64()
                {
                    out.insert(id);
                } else {
                    collect_referenced_sketch_ids(v, out);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_referenced_sketch_ids(item, out);
            }
        }
        _ => {}
    }
}

fn collect_referenced_feature_ids(value: &Value, out: &mut BTreeSet<u64>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if k == "feature"
                    && let Some(id) = v.as_u64()
                {
                    out.insert(id);
                } else {
                    collect_referenced_feature_ids(v, out);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_referenced_feature_ids(item, out);
            }
        }
        _ => {}
    }
}

fn collect_referenced_resources(value: &Value, out: &mut BTreeSet<(ResourceKind, String)>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if let Some(kind) = resource_key_kind(k)
                    && let Some(s) = v.as_str()
                {
                    out.insert((kind, s.to_owned()));
                } else if let Some(kind) = resource_list_kind(k)
                    && let Some(arr) = v.as_array()
                {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            out.insert((kind, s.to_owned()));
                        }
                    }
                } else {
                    collect_referenced_resources(v, out);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_referenced_resources(item, out);
            }
        }
        _ => {}
    }
}

/// Return true when `s` starts with a topology feature tag prefix (`F<digits>:`).
fn is_topology_tag(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('F') else { return false };
    let Some((digits, _)) = rest.split_once(':') else { return false };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Parse an `F<digits>` token at the start of `s` when followed by `:` or `.`.
/// Returns `(feature_id, byte_len_of_token)` without panicking on any UTF-8 input.
fn parse_leading_feature_token(s: &str) -> Option<(u64, usize)> {
    let rest = s.strip_prefix('F')?;
    let digit_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_len == 0 {
        return None;
    }
    let after = rest.as_bytes().get(digit_len)?;
    if *after != b':' && *after != b'.' {
        return None;
    }
    let id = rest.get(..digit_len)?.parse::<u64>().ok()?;
    Some((id, 1 + digit_len))
}

fn collect_referenced_features(value: &Value, out: &mut BTreeSet<u64>) {
    match value {
        Value::String(s) if is_topology_tag(s) => {
            let mut pos = 0;
            let mut prev_is_ident = false;
            while let Some(tail) = s.get(pos..) {
                if tail.is_empty() {
                    break;
                }
                if !prev_is_ident && let Some((fid, len)) = parse_leading_feature_token(tail) {
                    out.insert(fid);
                    pos += len;
                    prev_is_ident = true;
                    continue;
                }
                let Some(ch) = tail.chars().next() else { break };
                prev_is_ident = ch.is_ascii_alphanumeric() || ch == '_';
                pos += ch.len_utf8();
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_referenced_features(item, out);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_referenced_features(v, out);
            }
        }
        _ => {}
    }
}

/// Rewrite every bound `F<id>` token inside a topology tag (`F6:+z`, `F3:+z|F3:-x`,
/// `F1:+z@F3.1`, `F12:blend(F5:bore:base@F12.2|F5:bore:side:0@F12.2)`, etc.).
fn rewrite_feature_tag(s: &str, feature_vars: &BTreeMap<u64, String>) -> Option<String> {
    if !is_topology_tag(s) {
        return None;
    }
    let mut changed = false;
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    let mut prev_is_ident = false;
    while let Some(tail) = s.get(pos..) {
        if tail.is_empty() {
            break;
        }
        if !prev_is_ident && let Some((fid, len)) = parse_leading_feature_token(tail) {
            if let Some(step_var) = feature_vars.get(&fid) {
                changed = true;
                let _ = write!(out, "F${{{step_var}.feature}}");
            } else if let Some(tok) = tail.get(..len) {
                out.push_str(tok);
            }
            pos += len;
            prev_is_ident = true;
            continue;
        }
        let Some(ch) = tail.chars().next() else { break };
        match ch {
            '\\' => out.push_str("\\\\"),
            '`' => out.push_str("\\`"),
            '$' => out.push_str("\\$"),
            other => out.push(other),
        }
        prev_is_ident = ch.is_ascii_alphanumeric() || ch == '_';
        pos += ch.len_utf8();
    }
    changed.then(|| format!("`{out}`"))
}

/// Static capability classification of one command from its id.
fn capability_for(spec: &CommandSpec) -> CapabilityTier {
    if spec.id.starts_with("plugin.") {
        return CapabilityTier::NeedsPlugin;
    }
    if spec.id.starts_with("file.")
        || spec.id.starts_with("drawing.export")
        || spec.id.starts_with("document.")
        || spec.id.starts_with("preferences.")
        || spec.id.starts_with("view.")
        || spec.id.starts_with("tab.")
        || spec.id.starts_with("panel.")
        || spec.id.starts_with("layout.")
    {
        return CapabilityTier::SessionScript;
    }
    CapabilityTier::PureModelling
}

fn infer_ts_type(value: &Value) -> &'static str {
    match value {
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number | string",
        Value::String(_) => "string",
        Value::Array(arr) if arr.iter().all(Value::is_string) => "string[]",
        Value::Array(arr) if arr.iter().all(Value::is_number) => "number[]",
        Value::Array(_) => "unknown[]",
        Value::Object(_) => "Record<string, unknown>",
        Value::Null => "unknown",
    }
}

/// Parse a simple cardinal planar face suffix (`+z`, `-x`, etc., optionally followed by `@F...`)
/// into its exact unit normal vector.
fn cardinal_face_normal(tag: &str) -> Option<[f64; 3]> {
    let (_, rest) = tag.split_once(':')?;
    let role = rest.split('@').next().unwrap_or(rest);
    match role {
        "+x" => Some([1.0, 0.0, 0.0]),
        "-x" => Some([-1.0, 0.0, 0.0]),
        "+y" => Some([0.0, 1.0, 0.0]),
        "-y" => Some([0.0, -1.0, 0.0]),
        "+z" => Some([0.0, 0.0, 1.0]),
        "-z" => Some([0.0, 0.0, -1.0]),
        _ => None,
    }
}

/// Synthesize verified unique `model.select` queries for `faces` / `edges` picks against the
/// **pre-command** state of `Session`. Never silently guesses: only returns `PickMode::Semantic`
/// when running `model.select(..., mode: "one")` returns the exact picked face or edge.
pub(crate) fn synthesize_pick_hints(s: &Session, cmd_id: &str, params: &Value) -> Vec<PickHint> {
    if !matches!(cmd_id, "solid.fillet" | "solid.chamfer" | "solid.shell") {
        return Vec::new();
    }
    let Some(map) = params.as_object() else {
        return Vec::new();
    };
    let created_bodies: BTreeSet<&str> =
        s.recorder.steps.iter().filter(|st| st.enabled).flat_map(|st| st.created_bodies.iter().map(String::as_str)).collect();
    let created_features: BTreeMap<&str, u64> = s
        .recorder
        .steps
        .iter()
        .filter(|st| st.enabled)
        .filter_map(|st| st.created_feature.map(|fid| (fid, &st.created_bodies)))
        .flat_map(|(fid, bodies)| bodies.iter().map(move |b| (b.as_str(), fid)))
        .collect();
    let top_body = map.get("body").and_then(Value::as_str);

    let mut hints = Vec::new();
    if let Some(faces) = map.get("faces").and_then(Value::as_array) {
        for (idx, item) in faces.iter().enumerate() {
            let Some(face_name) = item.as_str() else { continue };
            let Some(body_name) = top_body else {
                hints.push(PickHint {
                    param: "faces".to_owned(),
                    index: idx,
                    mode: PickMode::Exact,
                    query: None,
                    reason: "exact face pick — promote or refine".to_owned(),
                });
                continue;
            };
            if !created_bodies.contains(body_name) {
                hints.push(PickHint {
                    param: "faces".to_owned(),
                    index: idx,
                    mode: PickMode::Exact,
                    query: None,
                    reason: "pre-existing face — promote to input".to_owned(),
                });
                continue;
            }
            let Some(fid) = created_features.get(body_name).copied() else {
                hints.push(PickHint {
                    param: "faces".to_owned(),
                    index: idx,
                    mode: PickMode::Exact,
                    query: None,
                    reason: "exact face pick — no recorded feature".to_owned(),
                });
                continue;
            };
            let mut matched = None;
            if let Some(norm) = cardinal_face_normal(face_name) {
                let candidate = json!({
                    "kind": "face",
                    "body": body_name,
                    "feature": fid,
                    "type": "plane",
                    "normal": norm,
                    "furthest": norm,
                    "mode": "one"
                });
                if let Ok(res) = crate::cmd::model_select::query(s, &candidate)
                    && res.get("matches").and_then(Value::as_array).and_then(|a| a.first()).and_then(|m| m.get("name")).and_then(Value::as_str)
                        == Some(face_name)
                {
                    matched = Some(candidate);
                }
            }
            if let Some(q) = matched {
                hints.push(PickHint {
                    param: "faces".to_owned(),
                    index: idx,
                    mode: PickMode::Semantic,
                    query: Some(q),
                    reason: "verified unique model.select face".to_owned(),
                });
            } else {
                hints.push(PickHint {
                    param: "faces".to_owned(),
                    index: idx,
                    mode: PickMode::Exact,
                    query: None,
                    reason: "exact face pick — ambiguous or non-cardinal".to_owned(),
                });
            }
        }
    }

    if let Some(edges) = map.get("edges").and_then(Value::as_array) {
        for (idx, item) in edges.iter().enumerate() {
            let edge_body = item.get("body").and_then(Value::as_str).or(top_body);
            let edge_idx = item.get("index").and_then(Value::as_u64);
            let Some(body_name) = edge_body else {
                hints.push(PickHint {
                    param: "edges".to_owned(),
                    index: idx,
                    mode: PickMode::Exact,
                    query: None,
                    reason: "exact edge pick — promote or refine".to_owned(),
                });
                continue;
            };
            if !created_bodies.contains(body_name) {
                hints.push(PickHint {
                    param: "edges".to_owned(),
                    index: idx,
                    mode: PickMode::Exact,
                    query: None,
                    reason: "pre-existing edge — promote to input".to_owned(),
                });
                continue;
            }
            let mut matched = None;
            if let Some(eidx) = edge_idx
                && let Some(fid) = created_features.get(body_name).copied()
                && let Ok(all) = crate::cmd::model_select::query(s, &json!({ "kind": "edge", "body": body_name, "mode": "all" }))
                && let Some(row) = all
                    .get("matches")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.iter().find(|m| m.get("index").and_then(Value::as_u64) == Some(eidx)))
                && let Some(etype) = row.get("type").and_then(Value::as_str)
                && matches!(etype, "line" | "circle")
                && let Some(axis) = row.get("axis").cloned()
                && let Some(pt) = row.get("point").and_then(Value::as_array)
                && pt.len() == 3
            {
                // Try the edge's own axis first, then paired with furthest cardinal axis.
                let mut candidates = vec![json!({
                    "kind": "edge",
                    "body": body_name,
                    "feature": fid,
                    "type": etype,
                    "axis": axis,
                    "mode": "one"
                })];
                if let (Some(px), Some(py), Some(pz)) = (pt[0].as_f64(), pt[1].as_f64(), pt[2].as_f64()) {
                    let furthest_dir = if pz.abs() >= px.abs() && pz.abs() >= py.abs() {
                        [0.0, 0.0, if pz >= 0.0 { 1.0 } else { -1.0 }]
                    } else if py.abs() >= px.abs() {
                        [0.0, if py >= 0.0 { 1.0 } else { -1.0 }, 0.0]
                    } else {
                        [if px >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0]
                    };
                    candidates.push(json!({
                        "kind": "edge",
                        "body": body_name,
                        "feature": fid,
                        "type": etype,
                        "axis": axis,
                        "furthest": furthest_dir,
                        "mode": "one"
                    }));
                }
                for cand in candidates {
                    if let Ok(res) = crate::cmd::model_select::query(s, &cand)
                        && res.get("matches").and_then(Value::as_array).and_then(|a| a.first()).and_then(|m| m.get("index")).and_then(Value::as_u64)
                            == Some(eidx)
                    {
                        matched = Some(cand);
                        break;
                    }
                }
            }
            if let Some(q) = matched {
                hints.push(PickHint {
                    param: "edges".to_owned(),
                    index: idx,
                    mode: PickMode::Semantic,
                    query: Some(q),
                    reason: "verified unique model.select edge".to_owned(),
                });
            } else {
                hints.push(PickHint {
                    param: "edges".to_owned(),
                    index: idx,
                    mode: PickMode::Exact,
                    query: None,
                    reason: "exact edge pick — ambiguous or non-unique".to_owned(),
                });
            }
        }
    }
    hints
}

/// Format a `model.select` query object, substituting bound `body` and `feature` variables so
/// synthesized semantic picks work on both empty and occupied designs.
fn format_select_query(q: &Value, bindings: &EmitBindings) -> String {
    let Some(map) = q.as_object() else {
        return format_ts_value(q, bindings, None, 0);
    };
    let parts: Vec<String> = map
        .iter()
        .map(|(k, v)| {
            let rendered = if k == "feature"
                && let Some(fid) = v.as_u64()
                && let Some(step_var) = bindings.feature_vars.get(&fid)
            {
                format!("{step_var}.feature")
            } else {
                format_ts_field(k, v, bindings, None, 1)
            };
            format!("{}: {rendered}", format_ts_key(k))
        })
        .collect();
    format!("{{ {} }}", parts.join(", "))
}

/// Format command parameters for one step, applying promoted `inputs.<name>` bindings and
/// synthesized `model.select` pick overrides.
fn format_ts_step_params(
    value: &Value,
    bindings: &EmitBindings,
    promoted: &BTreeMap<String, String>,
    pick_overrides: &BTreeMap<(String, usize), String>,
) -> String {
    if promoted.is_empty() && pick_overrides.is_empty() {
        return format_ts_params(value, bindings);
    }
    let Some(map) = value.as_object() else {
        return format_ts_params(value, bindings);
    };
    let render = |indent_step: Option<usize>| {
        let mut parts = Vec::with_capacity(map.len());
        for (k, v) in map {
            let val_str = if let Some(input_name) = promoted.get(k) {
                format!("inputs.{input_name}")
            } else if let Some(arr) = v.as_array()
                && arr.iter().enumerate().any(|(idx, _)| pick_overrides.contains_key(&(k.clone(), idx)))
            {
                let items: Vec<String> = arr
                    .iter()
                    .enumerate()
                    .map(|(idx, item)| pick_overrides.get(&(k.clone(), idx)).cloned().unwrap_or_else(|| format_ts_value(item, bindings, None, 1)))
                    .collect();
                format!("[{}]", items.join(", "))
            } else {
                format_ts_field(k, v, bindings, indent_step, 1)
            };
            parts.push(format!("{}: {val_str}", format_ts_key(k)));
        }
        match indent_step {
            None => format!("{{ {} }}", parts.join(", ")),
            Some(step) => {
                let pad = " ".repeat(step);
                format!("{{\n{pad}{}\n}}", parts.join(&format!(",\n{pad}")))
            }
        }
    };
    let compact = render(None);
    if compact.len() <= 64 { compact } else { render(Some(2)) }
}

/// Format command parameters as clean, readable TypeScript object literals, substituting tracked
/// body-name strings and `F<id>:` topology tags with their bound local variables.
fn format_ts_params(value: &Value, bindings: &EmitBindings) -> String {
    let compact = format_ts_value(value, bindings, None, 0);
    if compact.len() <= 64 {
        return compact;
    }
    format_ts_value(value, bindings, Some(2), 0)
}

fn format_ts_value(value: &Value, bindings: &EmitBindings, indent_step: Option<usize>, depth: usize) -> String {
    match value {
        Value::String(s) => {
            if let Some(rewritten) = rewrite_feature_tag(s, &bindings.feature_vars) {
                return rewritten;
            }
            serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned())
        }
        Value::Object(map) => {
            if map.is_empty() {
                return "{}".to_owned();
            }
            match indent_step {
                None => {
                    let parts: Vec<String> =
                        map.iter().map(|(k, v)| format!("{}: {}", format_ts_key(k), format_ts_field(k, v, bindings, None, depth + 1))).collect();
                    format!("{{ {} }}", parts.join(", "))
                }
                Some(step) => {
                    let inner_pad = " ".repeat((depth + 1) * step);
                    let outer_pad = " ".repeat(depth * step);
                    let mut out = String::from("{\n");
                    for (idx, (k, v)) in map.iter().enumerate() {
                        let rendered = format_ts_field(k, v, bindings, Some(step), depth + 1);
                        let comma = if idx + 1 < map.len() { "," } else { "" };
                        let _ = writeln!(out, "{inner_pad}{}: {rendered}{comma}", format_ts_key(k));
                    }
                    let _ = write!(out, "{outer_pad}}}");
                    out
                }
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                return "[]".to_owned();
            }
            let compact_items: Vec<String> = arr.iter().map(|v| format_ts_value(v, bindings, None, depth + 1)).collect();
            let one_line = format!("[{}]", compact_items.join(", "));
            if indent_step.is_none() || one_line.len() <= 48 {
                return one_line;
            }
            let step = indent_step.unwrap_or(2);
            let inner_pad = " ".repeat((depth + 1) * step);
            let outer_pad = " ".repeat(depth * step);
            let mut out = String::from("[\n");
            for (idx, item) in arr.iter().enumerate() {
                let rendered = format_ts_value(item, bindings, Some(step), depth + 1);
                let comma = if idx + 1 < arr.len() { "," } else { "" };
                let _ = writeln!(out, "{inner_pad}{rendered}{comma}");
            }
            let _ = write!(out, "{outer_pad}]");
            out
        }
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".to_owned()),
    }
}

fn format_ts_field(key: &str, value: &Value, bindings: &EmitBindings, indent_step: Option<usize>, depth: usize) -> String {
    if is_single_body_key(key)
        && let Some(name) = value.as_str()
        && let Some(var) = bindings.body_vars.get(name)
    {
        return var.clone();
    }
    if matches!(key, "sketch" | "path_sketch")
        && let Some(id) = value.as_u64()
        && let Some(step_var) = bindings.sketch_id_vars.get(&id)
    {
        return format!("{step_var}.sketch");
    }
    if key == "feature"
        && let Some(id) = value.as_u64()
        && let Some(step_var) = bindings.feature_vars.get(&id)
    {
        return format!("{step_var}.feature");
    }
    if let Some(kind) = resource_key_kind(key)
        && let Some(name) = value.as_str()
        && let Some(var) = bindings.resource_vars.get(&(kind, name.to_owned()))
    {
        return var.clone();
    }
    if let Some(kind) = resource_list_kind(key)
        && let Some(arr) = value.as_array()
    {
        let items: Vec<String> = arr
            .iter()
            .map(|item| {
                if let Some(name) = item.as_str()
                    && let Some(var) = bindings.resource_vars.get(&(kind, name.to_owned()))
                {
                    return var.clone();
                }
                format_ts_value(item, bindings, None, depth + 1)
            })
            .collect();
        return format!("[{}]", items.join(", "));
    }
    if is_body_list_key(key)
        && let Some(arr) = value.as_array()
    {
        let items: Vec<String> = arr
            .iter()
            .map(|item| {
                if let Some(name) = item.as_str()
                    && let Some(var) = bindings.body_vars.get(name)
                {
                    return var.clone();
                }
                format_ts_value(item, bindings, None, depth + 1)
            })
            .collect();
        return format!("[{}]", items.join(", "));
    }
    // Nested objects/arrays stay compact unless they themselves are wide.
    let compact = format_ts_value(value, bindings, None, depth);
    if indent_step.is_none() || compact.len() <= 48 {
        return compact;
    }
    format_ts_value(value, bindings, indent_step, depth)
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
