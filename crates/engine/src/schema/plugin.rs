//! Input and output schemas for explicit plugin inspection and execution.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectParams {
    /// Package folder containing plugin.json and its component; subject to the caller's file scope.
    pub path: String,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectResult {
    pub manifest: crate::plugin::Manifest,
    /// Required capabilities and the optional capabilities this host supports; grants no permissions.
    pub granted_capabilities: Vec<String>,
    /// SHA-256 of the exact manifest bytes and component. Review the manifest before using it.
    pub approval: String,
    pub host_limits: crate::plugin::HostLimits,
    /// Whether the requested resources fit the current user ceilings; not an execution grant.
    pub within_host_limits: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunParams {
    pub path: String,
    /// Exact approval hash returned by plugin.inspect, after permission review.
    pub approval: String,
    pub entry: String,
    #[serde(default = "empty_params")]
    pub params: Value,
    /// Explicit panel action notification, separate from the entry's ordinary arguments.
    #[serde(default)]
    pub ui_event: Option<crate::plugin::ui::UiEvent>,
    /// Refuse an edit unless this is still the design state the caller computed against.
    #[serde(default)]
    pub expected_design: Option<craft_plugin::DesignToken>,
    /// Called by name (`<plugin>.<entry>`, as a tool): a missing grant or a read entry's refusal
    /// comes back naming the plugin, the grant and how to approve it, or the refused import.
    #[serde(default)]
    pub named: bool,
    /// Populated forms require explicit acknowledgement of this document revision.
    #[serde(default)]
    pub form_guard: Option<FormGuard>,
    /// Run the entry as a live preview: `plugin.preview` answers true inside it. A dialog's
    /// preview sets it on its scratch design; a script sets it to try that path.
    #[serde(default)]
    pub preview: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditParams {
    pub plugin: String,
    pub entry: String,
    #[serde(default = "empty_params")]
    pub params: Value,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FormGuard {
    pub document_id: String,
    pub revision: u64,
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FormRequest {
    pub plugin: String,
    pub entry: String,
    pub params: Value,
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FormFieldError {
    InvalidValue { reason: String },
    MissingPick,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct FormValidation {
    pub revision: u64,
    pub changed: bool,
    pub errors: std::collections::BTreeMap<String, FormFieldError>,
}
fn empty_params() -> Value {
    Value::Object(Default::default())
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct PluginMessage {
    pub level: craft_plugin::LogLevel,
    pub message: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RunResult {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forms: Vec<FormRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_validation: Option<FormValidation>,
    pub result: Value,
    /// Sketches closed by accepted guest commands, for the caller's authoring-state cleanup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sketch_exits: Vec<Option<u64>>,
    /// The last view command the plugin called. The window moves the camera from this after
    /// the run is accepted. Omitted when the plugin called none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<PluginView>,
    /// The drawing commands the plugin called that change which sheets the window shows, in call
    /// order. The window shows or closes those sheets after the run is accepted, as it does for
    /// the same commands sent to it directly. Omitted when the plugin called none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawing_steps: Vec<PluginDrawingStep>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<PluginMessage>,
    /// The fuel and host calls the entry used, each beside its limit. Omitted when no entry ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<craft_plugin::RunUsage>,
}

/// A drawing command a plugin called (`drawing.open`, `drawing.create`, `drawing.sheet.add` or
/// `drawing.close`), for the window to show or close its sheets after the run lands.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct PluginDrawingStep {
    /// The command's id.
    pub command: String,
    /// The drawing it opened, made, added a sheet to or closed (its id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<String>,
    /// The sheet it shows: the drawing's first sheet, or the sheet added. Omitted for a close.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
}

/// A view command a plugin called, for the window to apply after the run lands.
/// The last one in call order is the only one kept.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginView {
    /// `view.fit`: frame the model, keeping the view direction.
    Fit,
    /// `view.home`: frame the model from the home direction.
    Home,
    /// A command stored this camera on its session (`view.apply` and the others that do).
    /// `null` when the command cleared it.
    Camera { camera: Value },
    /// `view.navigate`: the window applies this reply the way the navigator does.
    /// The command does not store a camera on the session.
    Navigate { reply: Value },
}

/// Read a body's evaluated triangle mesh in its owning component's coordinates (millimetres).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshParams {
    pub body: String,
    /// Chord tolerance in mm. Default: 0.05; must be finite and positive.
    #[serde(default = "mesh_tolerance")]
    pub tolerance: f64,
}
fn mesh_tolerance() -> f64 {
    0.05
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshResult {
    pub body: String,
    pub component: u64,
    pub frame: String,
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {}
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListedPlugin {
    pub manifest: crate::plugin::Manifest,
    pub commands: Vec<String>,
    pub disabled: bool,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResult {
    pub plugins: Vec<ListedPlugin>,
    /// The installed, enabled importers: the files `doc.open` and `file.import` open with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub importers: Vec<ImporterInfo>,
    /// The installed, enabled exporters: the files `file.export` writes with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exporters: Vec<ImporterInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Ask whether the plugin run under way is a live preview (`plugin.preview`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewParams {}
#[derive(Debug, Serialize, JsonSchema)]
pub struct PreviewResult {
    /// True while a plugin dialog's live preview runs the entry on a scratch design that is
    /// thrown away; false in a run whose result is kept.
    pub preview: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Ask for the last failed run of the plugin whose run is under way (`plugin.last_failure`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LastFailureParams {}
#[derive(Debug, Serialize, JsonSchema)]
pub struct LastFailureResult {
    /// The calling plugin's last failed run, until a run of it succeeds; null when there is none
    /// or when no plugin run is under way.
    pub failure: Option<crate::plugin::run_failures::RunFailure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// List the installed, enabled plugins' entries as tools for agents (`plugin.tools`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsParams {
    /// Only this tool (`<plugin>.<entry>`), with its `approval`. Without it every tool is
    /// listed, without approvals, and no component is read.
    #[serde(default)]
    pub name: Option<String>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolsResult {
    /// One tool per entry of every installed, enabled plugin, sorted by name.
    pub tools: Vec<PluginTool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// What a plugin tool does when it is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginToolKind {
    /// A command entry: called as the `<plugin>.<entry>` command with the entry's inputs, one
    /// undo step.
    Command,
    /// An exporter entry: writes the open design through `file.export`.
    Exporter,
    /// An importer entry: opens a file it claims as a new design through `file.import`.
    Importer,
}
/// One installed plugin entry as a tool. Every text field except `name`, `plugin` and `entry`
/// comes from the plugin's own manifest: plugin text, not SolidCraft's.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct PluginTool {
    /// `<plugin>.<entry>`: the tool's name and, for a command entry, the command it runs.
    pub name: String,
    pub kind: PluginToolKind,
    /// The plugin's id.
    pub plugin: String,
    pub entry: String,
    /// The plugin's name, version and description, from its manifest.
    pub plugin_name: String,
    pub plugin_version: String,
    pub description: String,
    pub effect: crate::plugin::Effect,
    /// The extensions a format entry opens or writes, lowercase, without the dot; empty for a command.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// The tool's arguments: a command entry's declared inputs, strict (no undeclared field); a
    /// format entry's `{path, options}`, `options` its declared options.
    pub input_schema: Value,
    /// A command entry's package hash, which its `<plugin>.<entry>` call passes as `approval`;
    /// given when the tool is asked for by `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

/// An installed import or export slot.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ImporterInfo {
    /// `plugin_id.entry`: what `format` names.
    pub id: String,
    /// The plugin's name.
    pub name: String,
    /// The slot's own label, when it has one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The file extensions it claims, lowercase, without the dot.
    pub extensions: Vec<String>,
    /// Its options, as a JSON schema.
    pub input_schema: Value,
    /// Export only: a single file or a zip of relative paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<craft_plugin::ExportOutput>,
}

/// What an exporter plugin wrote: `file.export` with a format an exporter plugin writes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExportedFile {
    /// Every file written: the zip target itself, or the paths inside the destination folder.
    pub files: Vec<String>,
    /// The file or destination folder written.
    pub path: String,
    /// The returned buffer size in bytes (the zip size for multiple files).
    pub bytes: usize,
    /// The exporter that wrote it, as `plugin_id.entry`.
    pub format: String,
    /// That exporter plugin's name.
    pub plugin: String,
    /// The slot asks for the design's plugin data, which no export passes yet: a note saying so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// `file.export` with `model_threads`: how many thread features were modelled in the copy the
    /// exporter wrote from (#24613).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelled_threads: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Open a file with an installed importer plugin, as a new, unsaved design. Never opens a dialog.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// The file to import; subject to the caller's file scope.
    pub path: crate::schema::file::OpenPath,
    /// The importer, as `plugin_id.entry` (see `plugin.list`'s `importers`). Default: the one that
    /// claims the file's extension.
    #[serde(default)]
    pub format: Option<String>,
    /// The importer's declared options. Default: its defaults.
    #[serde(default = "empty_params")]
    pub options: Value,
    /// Called as the importer's tool: a missing grant comes back naming the plugin, the grant and
    /// how to approve it.
    #[serde(default)]
    pub named: bool,
}

/// What an importer made: the new design, and what it could not carry over.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ImportedDesign {
    /// The file imported.
    pub path: String,
    /// The importer that read it, as `plugin_id.entry`.
    pub format: String,
    /// That importer plugin's name.
    pub plugin: String,
    /// The new design's name.
    pub name: String,
    /// How many features the design has.
    pub features: usize,
    /// How many of them failed to evaluate.
    pub errors: usize,
    /// How many bodies it has.
    pub bodies: usize,
    /// What could not be carried over: a summary and one item per loss.
    pub loss_report: crate::plugin::LossReport,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Install a plugin from a local `.zip` or a release package of a GitHub repository.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallParams {
    /// The `.zip` to install; subject to the caller's file scope.
    #[serde(default)]
    pub path: Option<String>,
    /// `owner/repo[@ref]`, or an HTTPS repository or release URL on github.com. Exactly one of path and url is required.
    #[serde(default)]
    pub url: Option<String>,
    /// Preserve the reviewed GitHub owner/repo when installing an update from a local archive.
    #[serde(default)]
    pub repository: Option<String>,
    /// Exact manifest-and-component hash from a reviewed dry run; a mismatch refuses installation.
    #[serde(default)]
    pub approval: Option<String>,
    /// Exact `.zip` hash (`archive`) from a reviewed dry run; any changed file in the archive refuses installation.
    #[serde(default)]
    pub archive: Option<String>,
    /// Replace an installed plugin with the same id. Without it, that is refused.
    #[serde(default)]
    pub replace: bool,
    /// Check the `.zip` and describe the plugin; write nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Permissions approved by the host user. Omission grants nothing, even on replacement.
    #[serde(default)]
    pub approve: Option<InstallApproval>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct InstallResult {
    /// Host-drawn panels declared by the plugin, shown during permission review.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<crate::plugin::ui::PanelSpec>,
    /// Repository recorded for updates when installed from a URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// Where a URL install came from, as `github.com/owner/repo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Workspaces declared by the plugin, shown during permission review. They are inert data;
    /// any enter or exit hook is a read-only entry listed in `entry_points`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<crate::plugin::ui::WorkspaceSpec>,
    /// SHA-256 of the exact manifest and component. Send it as `approval` after reviewing this reply.
    pub approval: String,
    /// SHA-256 of the whole `.zip`. Send it as `archive` after reviewing this reply.
    pub archive: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// Host capabilities it needs, as `name@major.minor`.
    pub capabilities: Vec<String>,
    /// Oldest SolidCraft version it supports, when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_host_version: Option<String>,
    /// Capabilities it uses when available, as `name@major.minor`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional_capabilities: Vec<String>,
    /// Required capabilities and the optional capabilities this host supports; grants no permissions.
    pub granted_capabilities: Vec<String>,
    /// Optional metadata reserved for future hosts; never grants permissions.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    #[schemars(with = "std::collections::BTreeMap<String, Value>")]
    pub extensions: serde_json::Map<String, Value>,
    /// What it asks for: command groups, named folders, the clock.
    pub permissions: craft_plugin::Permissions,
    /// The fuel, memory, host-call count and guest time it asks for. Fuel and memory above
    /// `host_limits` can be approved at install (`approve.fuel`, up to `MAX_APPROVED_FUEL`, and
    /// `approve.memory_mib`); host calls and guest time must fit the user's ceilings in
    /// `host_limits` (importers keep their existing 600000 ms time ceiling).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<craft_plugin::Limits>,
    /// The app's ceilings for plugins, before any approval.
    pub host_limits: craft_plugin::HostLimits,
    /// App commands it calls.
    pub commands: Vec<String>,
    /// Namespace patterns and the exact ids covered by this review.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub command_patterns: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Commands the patterns match but don't cover: the plugin doesn't ask for their group.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub commands_left_out: std::collections::BTreeSet<String>,
    /// Its entries, as namespaced commands (`id.entry`).
    pub entries: Vec<String>,
    /// Entry declarations, including where the host will show them.
    pub entry_points: Vec<craft_plugin::Entry>,
    /// Read-only entries automatically called after design changes, covered by package approval.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listeners: Vec<craft_plugin::Listener>,
    /// For an importer: the file extensions it opens, lowercase, without the dot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opens: Vec<String>,
    /// For an exporter: the file extensions it writes, lowercase, without the dot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<String>,
    /// Its view backgrounds (`shaders@0.1`), as `id/shader`, each checked and compiled at install.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shaders: Vec<String>,
    /// Its tints for the ribbon and panels (`shaders@0.2`), as `id/shader`, checked the same way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tints: Vec<String>,
    /// Its panel shaders (`shaders@0.2`), as `id/shader`, checked the same way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panel_shaders: Vec<String>,
    /// For a plugin with `themes@0.1`: the colour themes it adds to the theme picker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<craft_plugin::theme::ThemeDecl>,
    /// The installed plugin of the same id, `name version`, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// The app commands the installed plugin of the same id may call, when they can be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_commands: Option<std::collections::BTreeSet<String>>,
    /// Whether it was written (false for a dry run).
    pub installed: bool,
    /// Its folder.
    pub folder: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParams {
    pub id: String,
    /// Remove this plugin's per-user settings too. Omitted or false keeps them.
    #[serde(default)]
    pub remove_user_data: bool,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoveResult {
    pub id: String,
    pub removed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrantsParams {}
/// Whether a stored approval still applies to the installed plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GrantStatus {
    /// It was approved for the installed manifest and component.
    Current,
    /// The installed plugin changed since: it runs only after it is installed and approved again.
    Changed,
    /// No plugin of this id is installed.
    NotInstalled,
    /// The app could not read the installed plugin, for example because the package is damaged.
    Unreadable,
}
/// What the user approved for one plugin.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StoredGrant {
    pub id: String,
    pub status: GrantStatus,
    /// The exact manifest and component approved (`approval` of `plugin.install`); none for a
    /// record from before approvals were bound to a package, which needs approval again.
    pub package_hash: Option<String>,
    pub command_groups: std::collections::BTreeSet<String>,
    pub folders: Vec<crate::plugin::FileGrant>,
    /// Fuel approved above Max plugin fuel for this exact package, up to `MAX_APPROVED_FUEL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel: Option<u64>,
    /// Memory in MiB approved above the app's ceiling for plugins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<usize>,
    /// Whether an importer may read the files beside the one it opens.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub input_folder: bool,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct GrantsResult {
    pub grants: Vec<StoredGrant>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RevokeParams {
    pub id: String,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct RevokeResult {
    pub id: String,
    /// Whether anything was approved for it.
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A subset of the manifest's requested permissions; no unrequested access is accepted.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallApproval {
    #[serde(default)]
    pub command_groups: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub folders: Vec<ApprovedFolder>,
    /// Fuel to allow above Max plugin fuel: exactly the manifest's `runtime.limits.fuel`, at
    /// most 10,000,000,000,000. Omitted: the plugin runs under the app's default limit.
    #[serde(default)]
    pub fuel: Option<u64>,
    /// Memory in MiB to allow above the app's ceiling for plugins: exactly the manifest's
    /// `runtime.limits.memory_mib`. Omitted: the plugin runs under the app's ceiling.
    #[serde(default)]
    pub memory_mib: Option<usize>,
    /// Let an importer read the other files in the folder of the file it opens; only when its
    /// manifest asks for `input_folder`.
    #[serde(default)]
    pub input_folder: bool,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovedFolder {
    pub name: String,
    /// An existing absolute folder selected by the host user.
    pub path: std::path::PathBuf,
    pub read: bool,
    pub write: bool,
}
impl From<InstallApproval> for crate::plugin::Grants {
    fn from(approve: InstallApproval) -> Self {
        Self {
            package_hash: None,
            // Filled with the expanded namespace snapshot at install.
            commands: None,
            command_groups: approve.command_groups,
            folders: approve
                .folders
                .into_iter()
                .map(|f| craft_plugin::FileGrant { name: f.name, folder: f.path, read: f.read, write: f.write })
                .collect(),
            fuel: approve.fuel,
            memory_mib: approve.memory_mib,
            input_folder: approve.input_folder,
        }
    }
}

/// Check a plugin package without running it: what Install and a call would check.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckParams {
    /// A package folder (`plugin.json` and its component; its `tests` folder is left out) or a
    /// plugin `.zip`; subject to the caller's file scope.
    pub path: String,
}

/// How bad a problem is: an error stops the plugin installing or running; a warning does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// One thing wrong with a package, and how to fix it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckProblem {
    pub severity: Severity,
    /// The manifest field (`runtime.limits.fuel`), `plugin.json`, `package` or `component`.
    pub field: String,
    /// What is wrong, as the app says it when it refuses the package.
    pub problem: String,
    /// What to change.
    pub fix: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckResult {
    /// Whether the package has no errors: it installs, and its component links to this app.
    pub ok: bool,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Oldest SolidCraft version it supports, when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_host_version: Option<String>,
    /// Capabilities it uses when available, as `name@major.minor`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional_capabilities: Vec<String>,
    /// Required capabilities and the optional capabilities this host supports; grants no permissions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub granted_capabilities: Vec<String>,
    /// Optional metadata reserved for future hosts; never grants permissions.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    #[schemars(with = "std::collections::BTreeMap<String, Value>")]
    pub extensions: serde_json::Map<String, Value>,
    /// `command`, `importer`, or `metadata` for a manifest with no runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// SHA-256 of the exact manifest and component, as `plugin.inspect` and `plugin.install` report it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
    /// The entries it declares.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<craft_plugin::Entry>,
    /// Every problem found, errors first.
    pub problems: Vec<CheckProblem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrecompileParams {
    pub plugin: String,
}
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CacheStatus {
    Already,
    Written,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct PrecompileResult {
    pub plugin: String,
    pub version: String,
    pub cached: CacheStatus,
    pub seconds: f64,
}

/// Mark the face a live-screen plugin (`screen@0.1`) draws on, or clear it. The face is kept with
/// the design by its persistent name, so it is found again after edits; the app shows the
/// plugin's frames on it while the screen runs.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenParams {
    /// The plugin, by id.
    pub plugin: String,
    /// The body the face is on, by name. Omit with `point` to clear the plugin's screen.
    #[serde(default)]
    pub body: Option<String>,
    /// A point on the face, in mm.
    #[serde(default)]
    pub point: Option<super::types::Point3>,
}

/// What `plugin.screen` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScreenResult {
    pub plugin: String,
    /// The body the screen is on. Absent when it was cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The persistent name of the face now marked. Absent when it was cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// List the faces live-screen plugins draw on (`plugin.screen`). Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreensParams {}

/// Whether a screen's face can still be found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScreenStatus {
    /// The face is there: the screen draws on it.
    Set,
    /// The face was cut away or its body removed: mark a new one.
    Lost,
}

/// One plugin's screen.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScreenFace {
    pub plugin: String,
    /// The body, as the design last named it.
    pub body: String,
    /// The face's persistent name.
    pub face: String,
    pub status: ScreenStatus,
    /// For `lost` only: why the face can't be found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// What `plugin.screens` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScreensResult {
    pub screens: Vec<ScreenFace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Start, pause or stop a live-screen plugin's screen in the app.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenRunParams {
    /// The plugin, by id.
    pub plugin: String,
    /// `play`: run it on the face `plugin.screen` marked and give it the keys (it goes on where it
    /// was paused); `pause`: take the keys back and pause it; `stop`: stop it and forget its face.
    pub action: ScreenAction,
}

/// What `plugin.screen_run` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScreenAction {
    Play,
    Pause,
    Stop,
}

/// What `plugin.screen_run` returns: the request, which the app carries out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScreenRunResult {
    pub plugin: String,
    pub action: ScreenAction,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Read the authenticated plugin's own grants; no caller-supplied identity.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OwnGrantsParams {}
#[derive(Debug, Serialize, JsonSchema)]
pub struct OwnGrantsResult {
    pub grants: Option<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UndoOwnResult {
    pub requested: bool,
}
