//! One-shot plugins share the engine's command surface, file scope and undo history.
use super::CommandSpec;
use crate::schema::plugin::{
    CheckParams, EditParams, FormValidation, GrantStatus, GrantsParams, GrantsResult, ImportParams, ImportedDesign, InspectParams, InspectResult,
    InstallParams, InstallResult, ListParams, ListResult, ListedPlugin, MeshParams, MeshResult, PreviewParams, PreviewResult, RemoveParams,
    RemoveResult, RevokeParams, RevokeResult, RunParams, RunResult, StoredGrant, ToolsParams, ToolsResult,
};
use crate::{
    Result, Session, checked,
    params::bad,
    plugin,
    schema::{TypedContract, output_schema_for},
};
use serde_json::Value;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("file.import", "Import with Plugin", checked!("file.import", import)).icon("import").noundo()
        .contract(&TypedContract::<ImportParams>::new()).output(output_schema_for::<ImportedDesign>)
        .params("path, format?: installed importer plugin_id.entry (default: the one claiming the file's extension; see plugin.list importers), options?: the importer's declared options, named?: bool (refusals name the missing grant and how to approve it); opens the file as a new, unsaved design made by the importer plugin and returns its loss_report; never opens a dialog"),
    CommandSpec::new("model.mesh", "Read Body Mesh", checked!("model.mesh", mesh)).icon("inspect").noundo().read_only()
        .contract(&TypedContract::<MeshParams>::new()).output(output_schema_for::<MeshResult>)
        .params("body, tolerance?: finite positive chord tolerance in mm (default 0.05), max_triangles?: 1…16384 (coarsen tolerance automatically to stay within budget), count_only?: bool (return counts and achieved tolerance without vertex/triangle arrays); evaluated component-local mesh, corners at the same point shared, at most 8192 vertices and 16384 triangles; no files or model changes"),
    CommandSpec::new("plugin.check", "Check Plugin", checked!("plugin.check", check)).icon("inspect").noundo().read_only().doc_only()
        .contract(&TypedContract::<CheckParams>::new()).output(output_schema_for::<crate::schema::plugin::CheckResult>)
        .params("path: plugin package folder or .zip; checks it as Install and a call would (manifest, size limits, permissions, the component's WIT world and version) and lists each problem with how to fix it; runs no plugin code and installs nothing"),
    CommandSpec::new("plugin.edit", "Edit Plugin Operation", checked!("plugin.edit", edit)).icon("edit").noundo().read_only().doc_only()
        .contract(&TypedContract::<EditParams>::new()).output(output_schema_for::<RunResult>)
        .params("plugin, entry, params: open the normal form through ui.start; scripts and MCP receive interactive_required; call the entry with params instead"),
    CommandSpec::new("plugin.grants", "Plugin Approvals", checked!("plugin.grants", grants)).icon("inspect").noundo().doc_only()
        .contract(&TypedContract::<GrantsParams>::new()).output(output_schema_for::<GrantsResult>)
        .params("What the user approved for each plugin (command groups, folders, memory, input_folder), the package each approval is bound to and its status: current, changed (install and approve again), not_installed or unreadable; runs no plugin code"),
    CommandSpec::new("plugin.inspect", "Inspect Plugin", checked!("plugin.inspect", inspect)).icon("inspect").noundo().doc_only()
        .contract(&TypedContract::<InspectParams>::new()).output(output_schema_for::<InspectResult>)
        .params("path: plugin package folder; returns inert manifest and approval hash covering manifest and component; runs no plugin code"),
    CommandSpec::new("plugin.install", "Install Plugin", checked!("plugin.install", install)).icon("import").noundo().doc_only()
        .contract(&TypedContract::<InstallParams>::new()).output(output_schema_for::<InstallResult>)
        .params("path?: plugin .zip, url?: owner/repo[@ref], or an HTTPS repository or release URL on github.com (exactly one of path/url; the Mac App Store build refuses url with unsupported_capability install_from_url); URL installs require both hashes from a reviewed dry run; repository?: GitHub owner/repo to preserve for an update installed from a local path; approval?: exact hash from a reviewed dry run (mismatch refuses installation), archive?: exact .zip hash from that dry run (any changed file refuses installation), replace?: bool (required to replace an installed plugin of the same id), dry_run?: bool, approve?: {command_groups, folders: [{name, path, read, write}], fuel?: exactly the manifest's limits.fuel, at most 10000000000000, memory_mib?: exactly the manifest's limits.memory_mib, allowed above the user's ceiling for this package, input_folder?: bool, only for an importer that asks for it}; validates requested approvals and checks the .zip (one plugin, safe paths, size caps, manifest) and unpacks it into the plugins folder; runs no plugin code"),
    CommandSpec::new("plugin.list", "List Plugins", checked!("plugin.list", list)).icon("inspect").noundo().doc_only()
        .contract(&TypedContract::<ListParams>::new()).output(output_schema_for::<ListResult>)
        .params("List inspected and installed plugin manifests, namespaced entries, declared effects and input schemas; no plugin code runs"),
    CommandSpec::new("plugin.precompile", "Precompile Plugin", checked!("plugin.precompile", precompile)).icon("import").noundo().doc_only()
        .contract(&TypedContract::<crate::schema::plugin::PrecompileParams>::new()).output(output_schema_for::<crate::schema::plugin::PrecompileResult>)
        .params("plugin: name or id of an installed plugin; synchronously compile into the plugin cache without executing guest code"),
    CommandSpec::new("plugin.preview", "Plugin Preview", checked!("plugin.preview", preview)).icon("inspect").noundo().read_only()
        .contract(&TypedContract::<PreviewParams>::new()).output(output_schema_for::<PreviewResult>)
        .params("No parameters. For a plugin's own code: preview is true while a plugin dialog's live preview runs the entry on a scratch design that is thrown away, so the entry can leave out detail the preview does not need (small holes, fastener models); false in a run whose result is kept. Needs no command group"),
    CommandSpec::new("plugin.remove", "Remove Plugin", checked!("plugin.remove", remove)).icon("delete").noundo().doc_only()
        .contract(&TypedContract::<RemoveParams>::new()).output(output_schema_for::<RemoveResult>)
        .params("id: installed plugin id, remove_user_data: optional bool (omitted or false keeps per-user settings, true deletes them too); removes its folder and stored grants without executing code or prompting"),
    CommandSpec::new("plugin.revoke", "Revoke Plugin Approvals", checked!("plugin.revoke", revoke)).icon("delete").noundo().doc_only()
        .contract(&TypedContract::<RevokeParams>::new()).output(output_schema_for::<RevokeResult>)
        .params("id: plugin id; takes back everything approved for it and keeps it installed: it runs with nothing granted until it is installed again with approvals"),
    CommandSpec::new("plugin.run", "Run Plugin", checked!("plugin.run", run)).icon("play")
        .contract(&TypedContract::<RunParams>::new()).output(output_schema_for::<RunResult>)
        .params("path, approval: exact hash from plugin.inspect after reviewing permissions, entry, params?: JSON, ui_event?: explicit typed panel action, expected_design?: {document_id, revision} (refuse stale edits with both expected and actual tokens), named?: bool (refusals name the missing grant and how to approve it); explicit native Wasm component execution, one undo step; errors discard all edits"),
    CommandSpec::new("plugin.screen", "Plugin Screen", checked!("plugin.screen", screen)).icon("appearance")
        .contract(&TypedContract::<crate::schema::plugin::ScreenParams>::new()).output(output_schema_for::<crate::schema::plugin::ScreenResult>)
        .params("plugin: id of a live-screen plugin (screen@0.1); body?, point?: [x, y, z] in mm on a face of that body (omit both to clear) → {plugin, body?, face?}: marks the face the plugin's screen is drawn on, kept with the design by the face's persistent name so edits that keep the face keep the screen; one face per plugin, replacing the last; solid bodies only. The app shows the plugin's frames on it while the screen runs"),
    CommandSpec::new("plugin.screen_run", "Run Plugin Screen", checked!("plugin.screen_run", screen_run)).icon("play").noundo().doc_only()
        .contract(&TypedContract::<crate::schema::plugin::ScreenRunParams>::new()).output(output_schema_for::<crate::schema::plugin::ScreenRunResult>)
        .params("plugin: id of a live-screen plugin (screen@0.1); action: play | pause | stop → {plugin, action}: the app runs the screen on the face plugin.screen marked and gives it the keys (play), takes the keys back and pauses it (pause), or stops it and forgets its face (stop); without the app it changes nothing"),
    CommandSpec::new("plugin.screens", "List Plugin Screens", checked!("plugin.screens", screens)).icon("inspect").noundo().read_only()
        .contract(&TypedContract::<crate::schema::plugin::ScreensParams>::new()).output(output_schema_for::<crate::schema::plugin::ScreensResult>)
        .params("No parameters → {screens: [{plugin, body, face, status: set | lost, problem?}]}: the faces live-screen plugins draw on (plugin.screen); lost: the face was cut away or its body removed. Read-only"),
    CommandSpec::new("plugin.tools", "List Plugin Tools", checked!("plugin.tools", tools)).icon("inspect").noundo().read_only().doc_only()
        .contract(&TypedContract::<ToolsParams>::new()).output(output_schema_for::<ToolsResult>)
        .params("name?: one tool, <plugin>.<entry>; every installed, enabled plugin's entries as tools for agents: name, kind (command, exporter or importer), the plugin's name, version and description, effect and strict input schema, and with name a command entry's approval hash; no plugin code runs"),
];
fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let p: CheckParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.check", e.to_string()))?;
    serde_json::to_value(plugin::check::check(s, &p.path)).map_err(|e| bad("plugin.check", e.to_string()))
}
fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let p: InspectParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.inspect", e.to_string()))?;
    let package = plugin::read_package(&p.path)?;
    s.plugin_state.refresh_stored();
    s.plugin_state.packages.insert(package.manifest.id.clone(), p.path.clone());
    let limits = plugin::host_limits_for(s, &package.manifest.id, &package.approval);
    let limits_error = package
        .manifest
        .runtime
        .as_ref()
        .and_then(|r| if r.is_importer() { limits.check_importer(&r.limits) } else { limits.check(&r.limits) }.err())
        .map(|error| {
            plugin::PluginFailure {
                requested_limits: package.requested_limits.clone(),
                fixed_budget: false,
                plugin: package.manifest.name.clone(),
                file: None,
                exporting: false,
                error,
            }
            .text()
        });
    serde_json::to_value(InspectResult {
        granted_capabilities: package.manifest.granted_capabilities(),
        manifest: package.manifest,
        approval: package.approval,
        host_limits: limits,
        within_host_limits: limits_error.is_none(),
        limits_error,
        param_warnings: vec![],
    })
    .map_err(|e| bad("plugin.inspect", e.to_string()))
}
fn install(s: &mut Session, p: &Value) -> Result<Value> {
    use plugin::install::{InstallError, MAX_ZIP_BYTES, unpack};
    // Serde also accepts sequences for structs; approvals must use the declared object shape.
    if !p.is_object() {
        return Err(bad("plugin.install", "parameters must be an object"));
    }
    if p.get("approve").is_some_and(|approve| !approve.is_null() && !approve.is_object()) {
        return Err(bad("plugin.install", "approve must be an object"));
    }
    if p.pointer("/approve/folders").and_then(Value::as_array).is_some_and(|folders| folders.iter().any(|folder| !folder.is_object())) {
        return Err(bad("plugin.install", "approved folders must be objects"));
    }
    let p: InstallParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.install", e.to_string()))?;
    let failed = |e: InstallError| match e {
        InstallError::Manifest(e) => crate::EngineError::Plugin(e),
        e => crate::EngineError::Other(e.to_string()),
    };
    let dir = s.plugin_state.plugins_dir().ok_or_else(|| failed(InstallError::NoPluginsFolder))?;
    if p.repository.as_ref().is_some_and(|repo| !craft_plugin::valid_github_repo(repo) || p.url.is_some()) {
        return Err(craft_plugin::HostError::InvalidInput {
            field: "repository".into(),
            reason: "use owner/repo with a local path; URL installs infer their repository".into(),
        }
        .into());
    }
    let (zip, source): (Vec<u8>, Option<(plugin::github::Source, String)>) = match (p.path.as_deref(), p.url.as_deref()) {
        (Some(path), None) => {
            (solidcraft_io::vfs::read(path, MAX_ZIP_BYTES).map_err(|e| crate::EngineError::Other(format!("could not read {path}: {e}")))?, None)
        }
        (None, Some(_)) if !plugin::install::NETWORK_INSTALLS => return Err(plugin::install::network_install_refused().into()),
        (None, Some(url)) => {
            let source = plugin::github::Source::parse(url)?;
            if !p.dry_run && (p.approval.as_ref().is_none_or(String::is_empty) || p.archive.as_ref().is_none_or(String::is_empty)) {
                return Err(craft_plugin::HostError::InvalidInput {
                    field: "approval".into(),
                    reason: "URL installation needs approval and archive from a reviewed dry_run".into(),
                }
                .into());
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let client = s.plugin_state.http.clone().unwrap_or_default();
                let (zip, offer) = plugin::github::package(&source, &client.get, &client.download).map_err(crate::EngineError::Other)?;
                (zip, Some((source, offer.version)))
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = source;
                return Err(failed(InstallError::NoPluginsFolder));
            }
        }
        _ => return Err(craft_plugin::HostError::InvalidInput { field: "url".into(), reason: "provide exactly one of path or url".into() }.into()),
    };
    let mut plugin = unpack(&zip).map_err(failed)?;
    if let Some((_, version)) = &source
        && plugin.manifest.version.strip_prefix('v').unwrap_or(&plugin.manifest.version) != version
    {
        return Err(
            craft_plugin::HostError::InvalidInput { field: "url".into(), reason: "the package version does not match the release".into() }.into()
        );
    }
    let repository = match &source {
        Some((source, _)) => Some(source.repository.as_str()),
        None => p.repository.as_deref(),
    };
    if let Some(repository) = repository {
        plugin = plugin::install::with_repository(plugin, repository).map_err(failed)?;
    }
    if p.approval.as_ref().is_some_and(|approval| approval != &plugin.approval) {
        return Err(craft_plugin::HostError::InvalidInput {
            field: "approval".into(),
            reason: "does not match this manifest and component; review the package again".into(),
        }
        .into());
    }
    if p.archive.as_ref().is_some_and(|archive| archive != &plugin.archive) {
        return Err(craft_plugin::HostError::InvalidInput {
            field: "archive".into(),
            reason: "the .zip changed since it was reviewed; review the package again".into(),
        }
        .into());
    }
    let manifest = &plugin.manifest;
    let folder = dir.join(&manifest.id);
    s.plugin_state.refresh_stored();
    // Validate a prospective state before publishing any files. Omitted approval resets grants.
    #[cfg(not(target_arch = "wasm32"))]
    let mut approved_state = {
        let mut scratch = s.scratch();
        plugin::store_grants(&mut scratch, &plugin, p.approve.map(Into::into).unwrap_or_default())?;
        scratch.plugin_state
    };
    #[cfg(not(target_arch = "wasm32"))]
    let replaces = plugin::install::installed(&dir, &manifest.id).map(|(name, version)| format!("{name} {version}").trim().to_string());
    #[cfg(target_arch = "wasm32")]
    let replaces: Option<String> = None;
    let installed = !p.dry_run;
    if installed {
        // The plugins folder is the app's own, but a scoped caller must have been given it.
        solidcraft_io::vfs::check_new(&folder.to_string_lossy()).map_err(|e| crate::EngineError::Other(e.to_string()))?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Only the write holds the lock: the archive was read and checked above without it.
            let _write = plugin::install::write_lock();
            plugin::install::install_locked(&plugin, &dir, p.replace).map_err(failed)?;
            std::mem::swap(&mut s.plugin_state.grants, &mut approved_state.grants);
            // Installed: a later session finds the approvals bound to this exact package.
            s.plugin_state.persist_stored().map_err(|e| crate::EngineError::Other(format!("“{}” is installed, but {e}", manifest.name)))?;
        }
        // Its entries resolve at once, as an inspected package's do.
        s.plugin_state.packages.insert(manifest.id.clone(), folder.to_string_lossy().into_owned());
    }
    let runtime = manifest.runtime.as_ref();
    let keys = |kind: craft_plugin::shader::ShaderKind| -> Vec<String> {
        manifest.shaders.iter().filter(|shader| shader.kind == kind).map(|shader| format!("{}/{}", manifest.id, shader.id)).collect()
    };
    serde_json::to_value(InstallResult {
        panels: runtime.and_then(|r| r.ui.as_ref()).map(|ui| ui.panels.clone()).unwrap_or_default(),
        repository: source.as_ref().map(|(source, _)| source.repository.clone()),
        source: source.as_ref().map(|(source, _)| source.display()),
        workspaces: runtime.and_then(|r| r.ui.as_ref()).map(|ui| ui.workspaces.clone()).unwrap_or_default(),
        approval: plugin.approval.clone(),
        archive: plugin.archive.clone(),
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        description: manifest.description.clone(),
        capabilities: manifest.capabilities.clone(),
        min_host_version: manifest.min_host_version.clone(),
        optional_capabilities: manifest.optional_capabilities.clone(),
        granted_capabilities: manifest.granted_capabilities(),
        extensions: manifest.extensions.clone(),
        permissions: runtime.map(|r| r.permissions.clone()).unwrap_or_default(),
        limits: runtime.map(|r| r.limits.clone()),
        host_limits: s.plugin_limits,
        commands: runtime.map(|r| r.commands.iter().cloned().collect()).unwrap_or_default(),
        entries: runtime.map(|r| r.entries.iter().map(|e| format!("{}.{}", manifest.id, e.name)).collect()).unwrap_or_default(),
        entry_points: runtime.map(|r| r.entries.clone()).unwrap_or_default(),
        opens: runtime
            .map(|r| r.entries.iter().filter(|e| e.kind == plugin::EntryKind::Importer).flat_map(|e| e.extensions.iter().cloned()).collect())
            .unwrap_or_default(),
        writes: runtime
            .map(|r| r.entries.iter().filter(|e| e.kind == plugin::EntryKind::Exporter).flat_map(|e| e.extensions.iter().cloned()).collect())
            .unwrap_or_default(),
        listeners: runtime.map(|r| r.listeners.clone()).unwrap_or_default(),
        shaders: keys(craft_plugin::shader::ShaderKind::Background),
        tints: keys(craft_plugin::shader::ShaderKind::Tint),
        panel_shaders: keys(craft_plugin::shader::ShaderKind::Panel),
        themes: manifest.themes.clone(),
        replaces,
        installed,
        folder: folder.to_string_lossy().into_owned(),
        param_warnings: plugin.swatch_warnings(),
    })
    .map_err(|e| bad("plugin.install", e.to_string()))
}
fn edit(_s: &mut Session, p: &Value) -> Result<Value> {
    let p: EditParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.edit", e.to_string()))?;
    if !plugin::valid_id(&p.plugin) || !plugin::valid_id(&p.entry) {
        return Err(bad("plugin.edit", "invalid plugin or entry id"));
    }
    Err(plugin::HostError::InteractiveRequired { entry: format!("{}.{}", p.plugin, p.entry) }.into())
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let p: RunParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.run", e.to_string()))?;
    // Called by name, an installed plugin is read with the app's authority (a tool call names
    // the plugin, not a path); anything else through the caller's file scope.
    let package = if p.named { plugin::with_installed(s, &p.path, || plugin::read_package(&p.path))? } else { plugin::read_package(&p.path)? };
    if p.approval != package.approval {
        return Err(bad("plugin.run", "approval does not match this manifest and component; inspect and review again"));
    }
    // Session::execute owns this transaction and exclusive access through its commit.
    // The command worker also validates its source session before accepting a computed edit.
    if let Some(expected) = p.expected_design {
        let actual = s.design_token();
        if expected != actual {
            return Err(craft_plugin::HostError::StaleRevision { expected, actual }.into());
        }
    }
    if let Some(guard) = &p.form_guard {
        let entry = package
            .manifest
            .runtime
            .as_ref()
            .and_then(|rt| rt.entries.iter().find(|e| e.name == p.entry))
            .ok_or_else(|| bad("plugin.run", "unknown entry"))?;
        let revision = s.design_revision();
        let errors = plugin::form_errors(s, &entry.input_schema, &p.params);
        let changed = guard.document_id != s.document_id || guard.revision != revision;
        if changed || !errors.is_empty() {
            return serde_json::to_value(RunResult {
                result: Value::Null,
                forms: vec![],
                form_validation: Some(FormValidation { revision, changed, errors }),
                sketch_exits: vec![],
                view: None,
                param_warnings: vec![],
                messages: vec![],
                usage: None,
            })
            .map_err(|e| bad("plugin.run", e.to_string()));
        }
    }
    let manifest = p.named.then(|| package.manifest.clone());
    // The run's scratch session is a copy of this one: it carries the flag into the run.
    let was_preview = s.plugin_state.preview;
    s.plugin_state.preview |= p.preview;
    let result = plugin::run_with_ui_event(s, package, &p.entry, &p.params, p.ui_event.as_ref());
    s.plugin_state.preview = was_preview;
    let result = result.map_err(|e| match &manifest {
        Some(manifest) => plugin::explain_named(s, manifest, &p.entry, e),
        None => e,
    })?;
    serde_json::to_value(result).map_err(|e| bad("plugin.run", e.to_string()))
}

fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    let _: PreviewParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.preview", e.to_string()))?;
    serde_json::to_value(PreviewResult { preview: s.plugin_state.preview, param_warnings: vec![] }).map_err(|e| bad("plugin.preview", e.to_string()))
}

fn tools(s: &mut Session, p: &Value) -> Result<Value> {
    let p: ToolsParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.tools", e.to_string()))?;
    serde_json::to_value(ToolsResult { tools: plugin::tools(s, p.name.as_deref()), param_warnings: vec![] })
        .map_err(|e| bad("plugin.tools", e.to_string()))
}

/// Most doubling steps when bracketing a coarser tolerance for `max_triangles`.
const MESH_BRACKET_STEPS: usize = 24;
/// Geometric-mean bisection steps to refine the tolerance after bracketing.
const MESH_REFINE_STEPS: usize = 6;
/// Upper bound on automatic tolerance coarsening (mm).
const MESH_MAX_SEARCH_TOLERANCE: f64 = 1.0e6;

fn mesh(s: &mut Session, p: &Value) -> Result<Value> {
    let p: MeshParams = serde_json::from_value(p.clone()).map_err(|e| bad("model.mesh", e.to_string()))?;
    if !p.tolerance.is_finite() || p.tolerance <= 0. {
        return Err(bad("model.mesh", "tolerance must be finite and positive"));
    }
    if let Some(limit) = p.max_triangles
        && !(1..=MESH_MAX_TRIANGLES).contains(&limit)
    {
        return Err(bad("model.mesh", format!("`max_triangles` must be between 1 and {MESH_MAX_TRIANGLES}")));
    }
    let state = s.model.state();
    let body = state.body(&p.body).ok_or_else(|| bad("model.mesh", "unknown body"))?;
    let component = body.component;
    let effective_tolerance = body.body.effective_mesh_chord(&solidcraft_kernel::MeshTolerance::chord(p.tolerance));

    if p.count_only && p.max_triangles.is_none() {
        let raw = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(effective_tolerance))?;
        let vertex_count = count_distinct_vertices(raw.positions.iter().map(|v| [v.x, v.y, v.z]), &raw.triangles)?;
        let result = MeshResult {
            body: p.body,
            component,
            frame: "component-local-mm".into(),
            tolerance: effective_tolerance,
            vertex_count,
            triangle_count: raw.triangles.len(),
            positions: Vec::new(),
            triangles: Vec::new(),
            param_warnings: vec![],
        };
        return serde_json::to_value(result).map_err(|e| bad("model.mesh", e.to_string()));
    }

    let tessellate_within = |tolerance: f64, triangle_limit: usize| -> Result<(Vec<[f64; 3]>, Vec<[u32; 3]>)> {
        let mesh = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(tolerance))?;
        // (sharing never changes the triangle count, so a body over that limit is refused before
        // any array of its corners is built)
        if mesh.triangles.len() > triangle_limit {
            return Err(bad(
                "model.mesh",
                format!("mesh exceeds the plugin transfer budget: {} triangles, at most {triangle_limit}", mesh.triangles.len()),
            ));
        }
        shared_corners(mesh.positions.iter().map(|v| [v.x, v.y, v.z]), &mesh.triangles)
    };

    let (tolerance, (positions, triangles)) = match p.max_triangles {
        None => (effective_tolerance, tessellate_within(effective_tolerance, MESH_MAX_TRIANGLES)?),
        Some(budget) => search_tolerance_for_budget(effective_tolerance, body.body.is_mesh(), |tol| tessellate_within(tol, budget))?,
    };
    let vertex_count = positions.len();
    let triangle_count = triangles.len();
    let (positions, triangles) = if p.count_only { (Vec::new(), Vec::new()) } else { (positions, triangles) };
    let result = MeshResult {
        body: p.body,
        component,
        frame: "component-local-mm".into(),
        tolerance,
        vertex_count,
        triangle_count,
        positions,
        triangles,
        param_warnings: vec![],
    };
    serde_json::to_value(result).map_err(|e| bad("model.mesh", e.to_string()))
}

/// Find the finest chord tolerance `>= start` for which `attempt` succeeds within budget (#25864).
fn search_tolerance_for_budget<T>(start: f64, fixed_mesh: bool, attempt: impl Fn(f64) -> Result<T>) -> Result<(f64, T)> {
    let first_err = match attempt(start) {
        Ok(mesh) => return Ok((start, mesh)),
        Err(err) if fixed_mesh => return Err(err),
        Err(err) => {
            // A non-budget kernel failure should not be masked by tolerance retries.
            if !matches!(&err, crate::EngineError::BadParams { msg, .. } if msg.contains("transfer budget")) {
                return Err(err);
            }
            err
        }
    };
    let mut lo = start;
    let mut hi = start;
    let mut best: Option<(f64, T)> = None;
    let mut last_err = first_err;
    for _ in 0..MESH_BRACKET_STEPS {
        let next = hi * 2.0;
        if !next.is_finite() || next > MESH_MAX_SEARCH_TOLERANCE {
            break;
        }
        hi = next;
        match attempt(hi) {
            Ok(mesh) => {
                best = Some((hi, mesh));
                break;
            }
            Err(err) => {
                if !matches!(&err, crate::EngineError::BadParams { msg, .. } if msg.contains("transfer budget")) {
                    return Err(err);
                }
                lo = hi;
                last_err = err;
            }
        }
    }
    let Some((mut best_tol, mut best_val)) = best else {
        return Err(last_err);
    };
    for _ in 0..MESH_REFINE_STEPS {
        let mid = (lo * best_tol).sqrt();
        if !mid.is_finite() || mid <= lo || mid >= best_tol {
            break;
        }
        match attempt(mid) {
            Ok(mesh) => {
                best_tol = mid;
                best_val = mesh;
            }
            Err(err) => {
                if !matches!(&err, crate::EngineError::BadParams { msg, .. } if msg.contains("transfer budget")) {
                    return Err(err);
                }
                lo = mid;
            }
        }
    }
    Ok((best_tol, best_val))
}

/// Count distinct vertices using the same exact finite-point sharing rule as [`shared_corners`],
/// without capping at [`MESH_MAX_VERTICES`] (for `count_only: true`).
fn count_distinct_vertices(positions: impl ExactSizeIterator<Item = [f64; 3]>, triangles: &[[u32; 3]]) -> Result<usize> {
    let corners = positions.len();
    if triangles.iter().flatten().any(|&i| usize::try_from(i).ok().is_none_or(|idx| idx >= corners)) {
        return Err(bad("model.mesh", "mesh triangle names a vertex it does not have"));
    }
    let mut seen: std::collections::HashSet<[u64; 3]> = std::collections::HashSet::with_capacity(corners.min(MESH_MAX_VERTICES));
    let mut count = 0usize;
    for p in positions {
        if p.iter().all(|c| c.is_finite()) {
            if seen.insert(p.map(|c| (c + 0.).to_bits())) {
                count += 1;
            }
        } else {
            count += 1;
        }
    }
    Ok(count)
}

/// The most distinct vertices `model.mesh` hands a plugin.
const MESH_MAX_VERTICES: usize = 8192;
/// The most triangles `model.mesh` hands a plugin.
const MESH_MAX_TRIANGLES: usize = 16384;

/// `positions` and `triangles` with each vertex at exactly the position of an earlier one replaced
/// by that one, in first-seen order. A mesh body comes with three corners of its own per triangle;
/// shared, a corner counts once against the transfer budget. Positions are compared exactly (`-0`
/// and `0` are the same point), so no vertex moves and no triangle changes shape; a vertex that is
/// not finite is never shared. Refused as soon as more than [`MESH_MAX_VERTICES`] distinct vertices
/// are seen, so what is built stays within the budget.
pub(crate) fn shared_corners(positions: impl ExactSizeIterator<Item = [f64; 3]>, triangles: &[[u32; 3]]) -> Result<(Vec<[f64; 3]>, Vec<[u32; 3]>)> {
    let corners = positions.len();
    let mut first: std::collections::HashMap<[u64; 3], u32> = std::collections::HashMap::with_capacity(corners.min(MESH_MAX_VERTICES));
    let mut shared: Vec<[f64; 3]> = Vec::with_capacity(corners.min(MESH_MAX_VERTICES));
    let mut remap: Vec<u32> = Vec::with_capacity(corners);
    for p in positions {
        let next = u32::try_from(shared.len()).map_err(|_| bad("model.mesh", "mesh has too many vertices"))?;
        let index = if p.iter().all(|c| c.is_finite()) {
            // (adding 0 turns -0 into 0, so the two spellings of the same point share)
            *first.entry(p.map(|c| (c + 0.).to_bits())).or_insert(next)
        } else {
            next
        };
        if index == next {
            if shared.len() == MESH_MAX_VERTICES {
                return Err(bad(
                    "model.mesh",
                    format!("mesh exceeds the plugin transfer budget: more than {MESH_MAX_VERTICES} distinct vertices (of {corners} corners)"),
                ));
            }
            shared.push(p);
        }
        remap.push(index);
    }
    let triangles = triangles
        .iter()
        .map(|t| {
            let corner = |i: u32| usize::try_from(i).ok().and_then(|i| remap.get(i).copied());
            match (corner(t[0]), corner(t[1]), corner(t[2])) {
                (Some(a), Some(b), Some(c)) => Ok([a, b, c]),
                _ => Err(bad("model.mesh", "mesh triangle names a vertex it does not have")),
            }
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((shared, triangles))
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    // Discovery is inert; installed packages use the app's authority.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(root) = s.plugin_state.plugins_dir()
        && let Ok(folders) = std::fs::read_dir(root)
    {
        for folder in folders.flatten().take(1024) {
            let path = folder.path().to_string_lossy().into_owned();
            if let Ok(package) = plugin::with_installed(s, &path, || plugin::read_package(&path)) {
                s.plugin_state.register_discovered(package.manifest.id, path);
            }
        }
    }
    let mut plugins = Vec::new();
    for path in s.plugin_state.packages.values() {
        // An installed plugin is listed whatever folders the caller may use: the plugins folder
        // is the app's own (an inspected package elsewhere is read through the caller's scope).
        if let Ok(package) = plugin::with_installed(s, path, || plugin::read_package(path)) {
            let commands = package
                .manifest
                .runtime
                .as_ref()
                .map(|r| {
                    r.entries.iter().filter(|e| e.kind == plugin::EntryKind::Command).map(|e| format!("{}.{}", package.manifest.id, e.name)).collect()
                })
                .unwrap_or_default();
            plugins.push(ListedPlugin { disabled: s.disabled_plugins.contains(&package.manifest.id), manifest: package.manifest, commands });
        }
    }
    serde_json::to_value(ListResult {
        plugins,
        importers: plugin::describe_importers(s),
        exporters: plugin::describe_exporters(s),
        param_warnings: vec![],
    })
    .map_err(|e| bad("plugin.list", e.to_string()))
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let p: ImportParams = serde_json::from_value(p.clone()).map_err(|e| bad("file.import", e.to_string()))?;
    let path = p.path.0;
    let importer = plugin::importer_for(s, &path, p.format.as_deref())?
        .ok_or_else(|| bad("file.import", "no installed, enabled importer plugin reads this file"))?;
    let imported = plugin::import_file(s, &importer, &path, &p.options).map_err(|e| match p.named {
        true => plugin::explain_importer(s, &importer, e),
        false => e,
    })?;
    serde_json::to_value(imported).map_err(|e| bad("file.import", e.to_string()))
}

fn grants(s: &mut Session, _p: &Value) -> Result<Value> {
    s.plugin_state.refresh_stored();
    let installed = s.plugin_state.plugins_dir();
    let grants = s
        .plugin_state
        .grants
        .iter()
        .map(|(id, grants)| {
            let folder = installed.as_ref().map(|dir| dir.join(id));
            let status = match folder {
                Some(folder) if folder.exists() => match plugin::read_package(&folder.to_string_lossy()) {
                    Ok(package) if grants.package_hash.as_deref() == Some(package.approval.as_str()) => GrantStatus::Current,
                    Ok(_) => GrantStatus::Changed,
                    Err(_) => GrantStatus::Unreadable,
                },
                _ => GrantStatus::NotInstalled,
            };
            StoredGrant {
                id: id.clone(),
                status,
                package_hash: grants.package_hash.clone(),
                command_groups: grants.command_groups.clone(),
                folders: grants.folders.clone(),
                fuel: grants.fuel,
                memory_mib: grants.memory_mib,
                input_folder: grants.input_folder,
            }
        })
        .collect();
    serde_json::to_value(GrantsResult { grants, param_warnings: vec![] }).map_err(|e| bad("plugin.grants", e.to_string()))
}

fn revoke(s: &mut Session, p: &Value) -> Result<Value> {
    let p: RevokeParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.revoke", e.to_string()))?;
    let revoked = plugin::revoke(s, &p.id)?;
    serde_json::to_value(RevokeResult { id: p.id, revoked, param_warnings: vec![] }).map_err(|e| bad("plugin.revoke", e.to_string()))
}

/// Mark or clear the face a live-screen plugin draws on.
fn screen(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::schema::plugin::{ScreenParams, ScreenResult};
    let cmd = "plugin.screen";
    let p: ScreenParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if !craft_plugin::valid_id(&p.plugin) {
        return Err(bad(cmd, "`plugin` must be a plugin id: lowercase letters, digits and dashes"));
    }
    let (body, face) = match (p.body, p.point) {
        (None, None) => {
            s.doc_mut().plugin_screens.remove(&p.plugin);
            (None, None)
        }
        (Some(name), Some(point)) => {
            let world = s.world_state()?;
            let body = world.body(&name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
            let index = solidcraft_doc::appearance::face_index_at(body, point.0).ok_or_else(|| bad(cmd, "no face of the body at `point`"))?;
            if body.body.is_mesh() {
                return Err(bad(cmd, "not supported yet: a screen on a mesh body"));
            }
            let target = s.doc.strong_face_target(body, index, point.0).map_err(|_| {
                bad(cmd, "this face can't be a screen: the body's history no longer tells it apart from its other faces; pick a face of another body, or edit the feature that reshaped it")
            })?;
            let face = target.name.clone();
            s.doc_mut().plugin_screens.insert(p.plugin.clone(), target);
            (Some(name), Some(face))
        }
        _ => return Err(bad(cmd, "give both `body` and `point` to mark a face, or neither to clear")),
    };
    serde_json::to_value(ScreenResult { plugin: p.plugin, body, face, param_warnings: vec![] }).map_err(|e| bad(cmd, e.to_string()))
}

/// Check a request to run a plugin's screen and echo it: the app runs the screen.
fn screen_run(_s: &mut Session, p: &Value) -> Result<Value> {
    use crate::schema::plugin::{ScreenRunParams, ScreenRunResult};
    let cmd = "plugin.screen_run";
    let p: ScreenRunParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if !craft_plugin::valid_id(&p.plugin) {
        return Err(bad(cmd, "`plugin` must be a plugin id: lowercase letters, digits and dashes"));
    }
    serde_json::to_value(ScreenRunResult { plugin: p.plugin, action: p.action, param_warnings: vec![] }).map_err(|e| bad(cmd, e.to_string()))
}

/// The faces live-screen plugins draw on, and whether each can still be found.
fn screens(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::schema::plugin::{ScreenFace, ScreenStatus, ScreensParams, ScreensResult};
    let cmd = "plugin.screens";
    let _: ScreensParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let world = s.world_state()?;
    let screens = s
        .doc
        .plugin_screens
        .iter()
        .map(|(plugin, target)| {
            let (status, problem) = match s.doc.plugin_screen(&world, plugin) {
                Some(Err(e)) => (ScreenStatus::Lost, Some(e.to_string())),
                _ => (ScreenStatus::Set, None),
            };
            ScreenFace { plugin: plugin.clone(), body: target.body.clone(), face: target.name.clone(), status, problem }
        })
        .collect();
    serde_json::to_value(ScreensResult { screens, param_warnings: vec![] }).map_err(|e| bad(cmd, e.to_string()))
}

fn remove(_s: &mut Session, p: &Value) -> Result<Value> {
    let p: RemoveParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.remove", e.to_string()))?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        serde_json::to_value(plugin::remove(_s, &p.id, p.remove_user_data)?).map_err(|e| bad("plugin.remove", e.to_string()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = p;
        Err(bad("plugin.remove", "plugin management is desktop only"))
    }
}

fn precompile(s: &mut Session, p: &Value) -> Result<Value> {
    let p: crate::schema::plugin::PrecompileParams = serde_json::from_value(p.clone()).map_err(|e| bad("plugin.precompile", e.to_string()))?;
    #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let start = std::time::Instant::now();
        let root = s.plugin_state.plugins_dir().ok_or_else(|| bad("plugin.precompile", "no plugins folder configured"))?;
        let folders = std::fs::read_dir(root).map_err(|_| bad("plugin.precompile", "unknown installed plugin"))?;
        let mut found = None;
        for folder in folders.flatten().take(1024) {
            let path = folder.path().to_string_lossy().into_owned();
            if !plugin::is_installed_folder(s, &path) {
                continue;
            }
            if let Ok(package) = plugin::with_installed(s, &path, || plugin::read_package(&path))
                && (package.manifest.id == p.plugin || package.manifest.name == p.plugin)
            {
                if found.is_some() {
                    return Err(bad("plugin.precompile", "ambiguous plugin name; use its id"));
                }
                found = Some(package);
            }
        }
        let package = found.ok_or_else(|| bad("plugin.precompile", "unknown installed plugin"))?;
        let already = craft_plugin_wasm::precompile(&package.manifest, &package.component, craft_plugin_wasm::RuntimeOptions::default())?;
        serde_json::to_value(crate::schema::plugin::PrecompileResult {
            plugin: package.manifest.id,
            version: package.manifest.version,
            cached: if already { crate::schema::plugin::CacheStatus::Already } else { crate::schema::plugin::CacheStatus::Written },
            seconds: start.elapsed().as_secs_f64(),
        })
        .map_err(|e| bad("plugin.precompile", e.to_string()))
    }
    #[cfg(not(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    {
        let _ = (s, p);
        Err(bad("plugin.precompile", "plugin precompilation requires the plugins feature and a native x86-64 or AArch64 build"))
    }
}
