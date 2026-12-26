//! Contracts and result types for the Script Recorder commands (`cmd/recorder.rs`, #40611).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::recorder::RecorderState;

/// Empty parameter object for commands that take no arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EmptyParams {}

/// Parameters for `recorder.start`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct StartParams {
    /// Optional human-readable name for the recording (up to 120 characters).
    #[serde(default)]
    pub name: Option<String>,
    /// Also record read-only inspection commands (`Effect::Read`); default false.
    #[serde(default)]
    pub include_reads: Option<bool>,
    /// Pop the last recorded step when `edit.undo` reverts it; default true.
    #[serde(default)]
    pub collapse_undo: Option<bool>,
    /// Keep existing recorded steps instead of clearing before starting; default false.
    #[serde(default)]
    pub append: Option<bool>,
}

/// Reply of `recorder.start`, `recorder.pause`, `recorder.resume`, `recorder.stop`, and
/// `recorder.discard`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StateResult {
    /// Current recorder state (`idle`, `recording`, or `paused`).
    pub state: RecorderState,
    /// Recording name.
    pub name: String,
    /// Total captured steps (including disabled ones).
    pub steps: usize,
    /// Enabled steps that will be emitted and replayed.
    pub enabled_steps: usize,
    /// Whether read-only inspection commands are captured.
    pub include_reads: bool,
    /// Whether `edit.undo` pops the undone recorded step.
    pub collapse_undo: bool,
}

/// Parameters for `recorder.inspect`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InspectParams {
    /// Include the emitted TypeScript preview in the reply; default true.
    #[serde(default)]
    pub include_code: Option<bool>,
}

/// One captured command step returned by `recorder.inspect`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StepInfo {
    /// 1-based position in the recording.
    pub index: usize,
    /// Stable step identifier used by `recorder.edit_step`.
    pub id: u64,
    /// Whether this step is included in code export and replay.
    pub enabled: bool,
    /// Engine command identifier (for example `solid.box`).
    pub command: String,
    /// Human-readable command label (for example `Box`).
    pub label: String,
    /// Command authority (`edit` or `read`).
    pub effect: String,
    /// Parameters recorded for the command.
    pub params: Value,
    /// Compact one-line summary of the parameters for UI display.
    pub summary: String,
}

/// Reply of `recorder.inspect`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectResult {
    /// Current recorder state (`idle`, `recording`, or `paused`).
    pub state: RecorderState,
    /// Recording name.
    pub name: String,
    /// Whether read-only inspection commands are captured.
    pub include_reads: bool,
    /// Whether `edit.undo` pops the undone recorded step.
    pub collapse_undo: bool,
    /// Whether steps were dropped because the session cap was reached.
    pub truncated: bool,
    /// Total captured steps.
    pub step_count: usize,
    /// Enabled steps.
    pub enabled_count: usize,
    /// Captured steps in order.
    pub steps: Vec<StepInfo>,
    /// Generated erasable TypeScript when `include_code` is true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typescript: Option<String>,
}

/// Parameters for `recorder.edit_step`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EditStepParams {
    /// Stable step id from `recorder.inspect`.
    pub id: u64,
    /// Enable or disable the step.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Remove the step permanently when true.
    #[serde(default)]
    pub delete: Option<bool>,
}

/// Reply of `recorder.edit_step`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditStepResult {
    /// Step id that was updated or removed.
    pub id: u64,
    /// Whether the step was deleted.
    pub deleted: bool,
    /// Whether the step is enabled (false when deleted).
    pub enabled: bool,
    /// Total steps remaining.
    pub steps: usize,
    /// Enabled steps remaining.
    pub enabled_steps: usize,
}

/// Parameters for `recorder.preflight`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PreflightParams {
    /// TypeScript source to validate; omit to validate the current recording's emitted TypeScript.
    #[serde(default)]
    pub source: Option<String>,
}

/// One diagnostic found by `recorder.preflight`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PreflightIssue {
    /// 1-based line number in the TypeScript source.
    pub line: usize,
    /// 1-based column number in the TypeScript source.
    pub column: usize,
    /// Diagnostic category (`syntax`, `unknown_command`, `refused_command`, `unknown_key`).
    pub kind: String,
    /// Command id associated with the diagnostic, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Parameter key associated with the diagnostic, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Plain-English explanation of the problem.
    pub message: String,
    /// Closest valid command or parameter key when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// Reply of `recorder.preflight`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PreflightResult {
    /// True when zero issues were found.
    pub ok: bool,
    /// Number of SolidCraft command call sites checked.
    pub commands_checked: usize,
    /// All diagnostics found in source order.
    pub issues: Vec<PreflightIssue>,
}

/// Parameters for `recorder.replay`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReplayParams {
    /// Optional TypeScript source to execute instead of the current recording's emitted TypeScript.
    #[serde(default)]
    pub source: Option<String>,
}

/// Reply of `recorder.replay`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReplayResult {
    /// Number of commands executed inside the replay.
    pub commands_run: usize,
    /// Console / `print` output captured from the script, if any.
    pub output: String,
    /// Return value of the script's last expression, if any.
    pub value: Value,
    /// Whether the design changed (and one Undo step was recorded).
    pub changed: bool,
}

/// Export format for `recorder.export`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// Erasable TypeScript runnable in `craft_script::ts` (`recorder.replay` / `run_script`).
    #[default]
    TsScript,
    /// SolidCraft JSON command script (`{"commands": [...]}`) for `solidcraft-cli run`.
    ScriptJson,
}

/// Parameters for `recorder.export`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportParams {
    /// Output format: `ts_script` (default) or `script_json`.
    #[serde(default)]
    pub format: ExportFormat,
    /// Optional file path to write the exported script to.
    #[serde(default)]
    pub path: Option<String>,
    /// Optional custom TypeScript source to write when `format` is `ts_script` (defaults to the
    /// active recording's generated code).
    #[serde(default)]
    pub source: Option<String>,
}

/// Reply of `recorder.export`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExportResult {
    /// Export format written.
    pub format: ExportFormat,
    /// Number of enabled steps included in the export (when generated from the recording).
    pub steps: usize,
    /// Generated script text.
    pub content: String,
    /// Output path as given, when written to disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Bytes written to disk, when `path` was supplied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
}
