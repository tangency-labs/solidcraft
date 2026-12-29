//! Contracts and result types for the Script Recorder commands (`cmd/recorder.rs`, #40611).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::recorder::RecorderState;

/// Static capability classification of a recorded step or full recording (RFC #40611).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityTier {
    /// Pure modelling and read-only exact geometry queries; safe headlessly and in dry-runs.
    #[default]
    PureModelling,
    /// Includes document, export, preference, or view commands suitable for Saved Scripts.
    SessionScript,
    /// Invokes external plugins or grants that require plugin-scoped execution.
    NeedsPlugin,
}

/// How a geometric pick inside a recorded step is represented in emitted TypeScript.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PickMode {
    /// Exact persistent tag, index, or coordinate pick (fallback when no unique query exists).
    #[default]
    Exact,
    /// Verified unique `model.select` semantic query synthesized against live kernel geometry.
    Semantic,
    /// Promoted to a declared script input (`inputs.<name>`).
    Input,
    /// Reads the active viewport selection at replay time.
    ActiveSelection,
}

/// Per-pick resolution metadata synthesized for `faces` / `edges` arrays on recorded steps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PickHint {
    /// Parameter key (`"faces"` or `"edges"`).
    pub param: String,
    /// 0-based element index inside that parameter array.
    pub index: usize,
    /// Resolution mode used when emitting TypeScript.
    pub mode: PickMode,
    /// Verified `model.select` query parameters when `mode` is `semantic`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<Value>,
    /// Short human-readable explanation of how this pick was resolved.
    pub reason: String,
}

/// One promoted script input declared in the generated `interface Inputs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromotedInputInfo {
    /// JavaScript identifier name inside `inputs.<name>`.
    pub name: String,
    /// Recorded step id that reads this input.
    pub step_id: u64,
    /// Parameter key on that step.
    pub param: String,
    /// Emitted TypeScript type annotation (for example `number | string`).
    pub ts_type: String,
    /// Default value captured from the recording.
    pub default_value: Value,
}

/// Binding mode requested by `recorder.promote_input`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PromoteMode {
    /// Promote this parameter to a named input inside `interface Inputs`.
    Input,
    /// Revert this parameter back to its recorded literal value.
    Literal,
    /// Bind a `faces`/`edges` pick parameter to a `model.select` query (requires `query` or keeps
    /// the synthesized one).
    Semantic,
    /// Mark a pick parameter as coming from the active selection at replay time.
    ActiveSelection,
}

/// Parameters for `recorder.promote_input`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PromoteInputParams {
    /// Stable step id from `recorder.inspect`.
    pub step_id: u64,
    /// Parameter key on that step (for example `radius`, `length`, `faces`, `edges`).
    pub param: String,
    /// Desired binding mode.
    pub mode: PromoteMode,
    /// Optional JavaScript identifier name when `mode` is `input` (defaults to `param`).
    #[serde(default)]
    pub input_name: Option<String>,
    /// Optional `model.select` query object when `mode` is `semantic`.
    #[serde(default)]
    pub query: Option<Value>,
}

/// Reply of `recorder.promote_input`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PromoteInputResult {
    /// Updated step id.
    pub step_id: u64,
    /// Updated parameter key.
    pub param: String,
    /// Applied binding mode.
    pub mode: PromoteMode,
    /// Bound input name when `mode` is `input`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_name: Option<String>,
    /// Total promoted inputs currently declared on the recording.
    pub promoted_count: usize,
}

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
    /// Static capability classification for this step.
    pub capability: CapabilityTier,
    /// Parameters recorded for the command.
    pub params: Value,
    /// Compact one-line summary of the parameters for UI display.
    pub summary: String,
    /// Pick resolution metadata for geometric `faces` / `edges` selections.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pick_hints: Vec<PickHint>,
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
    /// Overall capability tier across all enabled steps.
    pub capability_audit: CapabilityTier,
    /// Total captured steps.
    pub step_count: usize,
    /// Enabled steps.
    pub enabled_count: usize,
    /// Promoted script inputs declared in `interface Inputs`.
    pub promoted_inputs: Vec<PromotedInputInfo>,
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
    /// Optional runtime overrides for promoted inputs (`inputs.<name>`).
    #[serde(default)]
    pub inputs: Option<Map<String, Value>>,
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
