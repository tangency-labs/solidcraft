//! Script Recorder commands (RFC #40611 Phase 1): `recorder.start`, `recorder.pause`,
//! `recorder.resume`, `recorder.stop`, `recorder.discard`, `recorder.inspect`,
//! `recorder.edit_step`, `recorder.preflight`, `recorder.replay`, and `recorder.export`.

use serde_json::{Value, json};

use super::CommandSpec;
use crate::params::bad;
use crate::recorder::{self, Recorder};
use crate::schema::recorder::{
    EditStepParams, EditStepResult, EmptyParams, ExportFormat, ExportParams, ExportResult, InspectParams, InspectResult, PreflightParams,
    PreflightResult, PromoteInputParams, PromoteInputResult, ReplayParams, ReplayResult, StartParams, StateResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const EMPTY_CONTRACT: TypedContract<EmptyParams> = TypedContract::new();
const START_CONTRACT: TypedContract<StartParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();
const EDIT_STEP_CONTRACT: TypedContract<EditStepParams> = TypedContract::new();
const PROMOTE_INPUT_CONTRACT: TypedContract<PromoteInputParams> = TypedContract::new();
const PREFLIGHT_CONTRACT: TypedContract<PreflightParams> = TypedContract::new();
const REPLAY_CONTRACT: TypedContract<ReplayParams> = TypedContract::new();
const EXPORT_CONTRACT: TypedContract<ExportParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("recorder.start", "Script Recorder", crate::checked!("recorder.start", start))
        .at("MANAGE", "DESIGN")
        .icon("timeline_play")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&START_CONTRACT)
        .output(output_schema_for::<StateResult>)
        .params(
            "name?: recording title; include_reads?: true|false (default false); collapse_undo?: true|false (default true); \
             append?: keep existing steps (default false) → state, name, steps, enabled_steps, include_reads, collapse_undo",
        ),
    CommandSpec::new("recorder.pause", "Pause Recording", crate::checked!("recorder.pause", pause))
        .icon("timeline_stop")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&EMPTY_CONTRACT)
        .output(output_schema_for::<StateResult>)
        .params("→ state, name, steps, enabled_steps, include_reads, collapse_undo"),
    CommandSpec::new("recorder.resume", "Resume Recording", crate::checked!("recorder.resume", resume))
        .icon("timeline_play")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&EMPTY_CONTRACT)
        .output(output_schema_for::<StateResult>)
        .params("→ state, name, steps, enabled_steps, include_reads, collapse_undo"),
    CommandSpec::new("recorder.stop", "Stop Recording", crate::checked!("recorder.stop", stop))
        .icon("timeline_stop")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&EMPTY_CONTRACT)
        .output(output_schema_for::<StateResult>)
        .params("→ state, name, steps, enabled_steps, include_reads, collapse_undo"),
    CommandSpec::new("recorder.discard", "Discard Recording", crate::checked!("recorder.discard", discard))
        .icon("delete")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&EMPTY_CONTRACT)
        .output(output_schema_for::<StateResult>)
        .params("→ state, name, steps, enabled_steps, include_reads, collapse_undo"),
    CommandSpec::new("recorder.inspect", "Inspect Recording", crate::checked!("recorder.inspect", inspect))
        .icon("list")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<InspectResult>)
        .params("include_code?: true|false (default true) → state, name, step_count, enabled_count, steps, typescript?"),
    CommandSpec::new("recorder.edit_step", "Edit Recorded Step", crate::checked!("recorder.edit_step", edit_step))
        .icon("edit")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&EDIT_STEP_CONTRACT)
        .output(output_schema_for::<EditStepResult>)
        .params("id: step id; enabled?: true|false; delete?: true|false → id, deleted, enabled, steps, enabled_steps"),
    CommandSpec::new("recorder.promote_input", "Promote Input or Pick", crate::checked!("recorder.promote_input", promote_input))
        .icon("edit")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&PROMOTE_INPUT_CONTRACT)
        .output(output_schema_for::<PromoteInputResult>)
        .params("step_id: step id; param: parameter key; mode: input|literal|semantic|active_selection; input_name?: JS identifier; query?: model.select query → step_id, param, mode, input_name?, promoted_count"),
    CommandSpec::new("recorder.preflight", "Check Recorded Script", crate::checked!("recorder.preflight", preflight))
        .icon("drawing_check")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&PREFLIGHT_CONTRACT)
        .output(output_schema_for::<PreflightResult>)
        .params("source?: TypeScript source (defaults to the current recording) → ok, commands_checked, issues"),
    CommandSpec::new("recorder.replay", "Replay Recorded Script", crate::checked!("recorder.replay", replay))
        .icon("play")
        .contract(&REPLAY_CONTRACT)
        .output(output_schema_for::<ReplayResult>)
        .params("source?: TypeScript source (defaults to the current recording); inputs?: overrides for promoted inputs. Runs in craft_script::ts as one Undo step → commands_run, output, value, changed"),
    CommandSpec::new("recorder.export", "Export Recorded Script", crate::checked!("recorder.export", export))
        .icon("export")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&EXPORT_CONTRACT)
        .output(output_schema_for::<ExportResult>)
        .params("format?: ts_script (default) | script_json; path?: write to file; source?: custom TypeScript when format is ts_script → format, steps, content, path?, bytes?"),
];

fn state_reply(rec: &Recorder) -> Result<Value> {
    let reply = StateResult {
        state: rec.state,
        name: rec.name.clone(),
        steps: rec.steps.len(),
        enabled_steps: rec.enabled_count(),
        include_reads: rec.include_reads,
        collapse_undo: rec.collapse_undo,
    };
    serde_json::to_value(reply).map_err(|e| bad("recorder", e.to_string()))
}

fn start(s: &mut Session, p: &Value) -> Result<Value> {
    let args: StartParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.start", e.to_string()))?;
    s.recorder.start(args.name, args.include_reads, args.collapse_undo, args.append.unwrap_or(false));
    state_reply(&s.recorder)
}

fn pause(s: &mut Session, p: &Value) -> Result<Value> {
    let _: EmptyParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.pause", e.to_string()))?;
    s.recorder.pause()?;
    state_reply(&s.recorder)
}

fn resume(s: &mut Session, p: &Value) -> Result<Value> {
    let _: EmptyParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.resume", e.to_string()))?;
    s.recorder.resume()?;
    state_reply(&s.recorder)
}

fn stop(s: &mut Session, p: &Value) -> Result<Value> {
    let _: EmptyParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.stop", e.to_string()))?;
    s.recorder.stop();
    state_reply(&s.recorder)
}

fn discard(s: &mut Session, p: &Value) -> Result<Value> {
    let _: EmptyParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.discard", e.to_string()))?;
    s.recorder.discard();
    state_reply(&s.recorder)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let args: InspectParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.inspect", e.to_string()))?;
    let include_code = args.include_code.unwrap_or(true);
    let reply = InspectResult {
        state: s.recorder.state,
        name: s.recorder.name.clone(),
        include_reads: s.recorder.include_reads,
        collapse_undo: s.recorder.collapse_undo,
        truncated: s.recorder.truncated,
        capability_audit: s.recorder.capability_audit(),
        step_count: s.recorder.steps.len(),
        enabled_count: s.recorder.enabled_count(),
        promoted_inputs: s.recorder.promoted_inputs(),
        steps: s.recorder.step_infos(),
        typescript: include_code.then(|| s.recorder.emit_typescript()),
    };
    serde_json::to_value(reply).map_err(|e| bad("recorder.inspect", e.to_string()))
}

fn edit_step(s: &mut Session, p: &Value) -> Result<Value> {
    let args: EditStepParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.edit_step", e.to_string()))?;
    let (deleted, enabled) = s.recorder.edit_step(args.id, args.enabled, args.delete.unwrap_or(false))?;
    let reply = EditStepResult { id: args.id, deleted, enabled, steps: s.recorder.steps.len(), enabled_steps: s.recorder.enabled_count() };
    serde_json::to_value(reply).map_err(|e| bad("recorder.edit_step", e.to_string()))
}

fn promote_input(s: &mut Session, p: &Value) -> Result<Value> {
    let args: PromoteInputParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.promote_input", e.to_string()))?;
    let (input_name, promoted_count) = s.recorder.promote_input(args.step_id, &args.param, args.mode, args.input_name, args.query)?;
    let reply = PromoteInputResult { step_id: args.step_id, param: args.param, mode: args.mode, input_name, promoted_count };
    serde_json::to_value(reply).map_err(|e| bad("recorder.promote_input", e.to_string()))
}

fn preflight(s: &mut Session, p: &Value) -> Result<Value> {
    let args: PreflightParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.preflight", e.to_string()))?;
    let source = match args.source {
        Some(src) => src,
        None => s.recorder.emit_typescript(),
    };
    let reply = recorder::preflight_typescript(&source);
    serde_json::to_value(reply).map_err(|e| bad("recorder.preflight", e.to_string()))
}

fn replay(s: &mut Session, p: &Value) -> Result<Value> {
    let args: ReplayParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.replay", e.to_string()))?;
    let source = match args.source {
        Some(src) => src,
        None => {
            if s.recorder.enabled_count() == 0 {
                return Err(bad("recorder.replay", "no recorded steps to replay"));
            }
            s.recorder.emit_typescript_with_overrides(args.inputs.as_ref())
        }
    };
    let reply = recorder::replay_typescript(s, &source)?;
    serde_json::to_value(reply).map_err(|e| bad("recorder.replay", e.to_string()))
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let args: ExportParams = serde_json::from_value(p.clone()).map_err(|e| bad("recorder.export", e.to_string()))?;
    let steps = s.recorder.enabled_count();
    let content = match args.format {
        ExportFormat::TsScript => args.source.unwrap_or_else(|| s.recorder.emit_typescript()),
        ExportFormat::ScriptJson => {
            let script = s.recorder.emit_script_json();
            serde_json::to_string_pretty(&script).unwrap_or_else(|_| json!({"commands": []}).to_string()) + "\n"
        }
    };
    let mut written_path = None;
    let mut written_bytes = None;
    if let Some(path) = args.path {
        if path.trim().is_empty() {
            return Err(bad("recorder.export", "`path` must not be empty"));
        }
        solidcraft_io::vfs::write(&path, content.as_bytes()).map_err(|e| EngineError::Other(format!("could not write `{path}`: {e}")))?;
        written_bytes = Some(content.len());
        written_path = Some(path);
    }
    let reply = ExportResult { format: args.format, steps, content, path: written_path, bytes: written_bytes };
    serde_json::to_value(reply).map_err(|e| bad("recorder.export", e.to_string()))
}
