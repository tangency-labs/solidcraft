//! Folder and file consent belongs to one entry invocation, never to a parameter or a saved design.
use super::*;

/// Trusted UI consent. No command accepts this type or deserialises it from JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogFolders {
    pub plugin: String,
    pub approval: String,
    pub entry: String,
    pub folders: Vec<FileGrant>,
    /// Files chosen in a panel `file` control with `grant: read`: the name is the control's id,
    /// the `folder` the file's path.
    pub files: Vec<FileGrant>,
}

/// What a chosen path must name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    Folder,
    File,
}

/// Check path syntax without touching the filesystem (also used by the dialog each frame).
pub fn check_directory_path(path: &Path) -> craft_plugin::Result<()> {
    check_chosen_path(path, Chosen::Folder)
}

/// [`check_directory_path`] for a chosen folder or file.
pub fn check_chosen_path(path: &Path, kind: Chosen) -> craft_plugin::Result<()> {
    let text = path.to_string_lossy();
    if !path.is_absolute() || text.len() > 4096 || text.chars().any(char::is_control) {
        let (field, what) = if kind == Chosen::File { ("file", "file") } else { ("folder", "directory") };
        return Err(HostError::InvalidInput { field: field.into(), reason: format!("choose an absolute local {what} path of at most 4096 bytes") });
    }
    if cfg!(windows)
        && let Some(reason) = solidcraft_io::vfs::windows_refusal(&text)
    {
        return Err(HostError::PermissionDenied { permission: reason.into() });
    }
    Ok(())
}

/// Resolve links in the selected root. The runtime confines subsequent access beneath its
/// opened directory handle. The definitive check runs again on the entry's worker.
pub fn directory(path: &Path) -> craft_plugin::Result<PathBuf> {
    chosen(path, Chosen::Folder)
}

/// Resolve links in a selected folder, or in a selected file, which must then be a regular file:
/// the runtime opens its folder and reaches only that file in it.
pub fn chosen(path: &Path, kind: Chosen) -> craft_plugin::Result<PathBuf> {
    check_chosen_path(path, kind)?;
    let field = if kind == Chosen::File { "file" } else { "folder" };
    let text = path.to_string_lossy();
    solidcraft_io::vfs::check(&text).map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
    let resolved = std::fs::canonicalize(path).map_err(|e| HostError::InvalidInput { field: field.into(), reason: e.to_string() })?;
    let (kind_matches, wrong) = match kind {
        Chosen::Folder => (resolved.is_dir(), "not a directory"),
        Chosen::File => (resolved.is_file(), "not a file"),
    };
    if !kind_matches {
        return Err(HostError::InvalidInput { field: field.into(), reason: wrong.into() });
    }
    solidcraft_io::vfs::check(&resolved.to_string_lossy()).map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
    Ok(resolved)
}

/// The folders this exact package was approved to read at install.
fn approved(session: &Session, package: &Package, runtime: &craft_plugin::RuntimeManifest) -> Vec<FileGrant> {
    session
        .plugin_state
        .grants
        .get(&package.manifest.id)
        .filter(|g| g.package_hash.as_deref() == Some(package.approval.as_str()))
        .into_iter()
        .flat_map(|g| &g.folders)
        .filter(|g| g.read && runtime.permissions.files.iter().any(|r| r.name == g.name && r.read))
        .filter_map(|g| directory(&g.folder).ok().map(|folder| FileGrant { folder, ..g.clone() }))
        .collect()
}

fn consent_for<'a>(consent: Option<&'a DialogFolders>, package: &Package, entry: &str) -> Option<&'a DialogFolders> {
    consent.filter(|c| c.plugin == package.manifest.id && c.approval == package.approval && c.entry == entry)
}

pub(super) fn for_entry(
    session: &Session,
    package: &Package,
    entry: &str,
    params: &Value,
    consent: Option<&DialogFolders>,
) -> Result<Vec<FileGrant>> {
    let runtime = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    let declared = runtime.entries.iter().find(|e| e.name == entry).ok_or_else(|| error("unknown entry"))?;
    let fields = craft_plugin::directory_read_fields(&declared.input_schema)?;
    if fields.is_empty() {
        return Ok(Vec::new());
    }
    let consent = consent_for(consent, package, entry);
    let approved = approved(session, package, runtime);
    let mut folders = Vec::new();
    for name in fields {
        let Some(path) = params.get(&name).and_then(Value::as_str).filter(|p| !p.is_empty()) else { continue };
        let folder = directory(Path::new(path))?;
        let chosen = consent.is_some_and(|c| c.folders.iter().any(|g| g.name == name && g.read && !g.write && g.folder == folder));
        if !chosen {
            grant_covers_or(&approved, &folder, false, || messages::say("plugin_error.folder_option_read_approval", &[("option", &name)]))?;
        }
        folders.push(FileGrant { name, folder, read: true, write: false });
    }
    Ok(folders)
}

/// The one file a panel `file` control with `grant: read` chose, for the entry its change runs.
/// The control is looked up in the approved manifest's panel, never taken from the event. The
/// file needs the user's choice in the app for this run, or an approved folder that holds it.
pub(super) fn for_panel_event(
    session: &Session,
    package: &Package,
    entry: &str,
    event: Option<&ui::UiEvent>,
    consent: Option<&DialogFolders>,
) -> Result<Vec<FileGrant>> {
    let Some(event) = event.filter(|event| event.event == ui::EventKind::Change) else { return Ok(Vec::new()) };
    let runtime = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    let Some(node) = runtime.ui.as_ref().and_then(|ui| ui.control_node(&event.panel, &event.path)) else { return Ok(Vec::new()) };
    let prop = |name: &str| node.get(name).and_then(Value::as_str);
    if prop("control") != Some("file") || prop("grant") != Some("read") || prop("on_change") != Some(entry) {
        return Ok(Vec::new());
    }
    let Some(ui::UiValue::Text(path)) = event.value.as_ref().filter(|value| !matches!(value, ui::UiValue::Text(path) if path.is_empty())) else {
        return Ok(Vec::new());
    };
    let file = chosen(Path::new(path), Chosen::File)?;
    let name = event.path.clone();
    let consented =
        consent_for(consent, package, entry).is_some_and(|c| c.files.iter().any(|g| g.name == name && g.read && !g.write && g.folder == file));
    if !consented {
        grant_covers_or(&approved(session, package, runtime), &file, false, || {
            messages::say("plugin_error.folder_option_read_approval", &[("option", &name)])
        })?;
    }
    Ok(vec![FileGrant { name, folder: file, read: true, write: false }])
}

/// A save target may not exist yet; its existing parent is resolved before consent is compared.
pub fn run_file(path: &Path, write: bool) -> craft_plugin::Result<PathBuf> {
    check_chosen_path(path, Chosen::File)?;
    if !write || path.exists() {
        return chosen(path, Chosen::File);
    }
    let parent = path.parent().ok_or_else(|| HostError::InvalidInput { field: "file".into(), reason: "no parent directory".into() })?;
    let parent = directory(parent)?;
    let name = path.file_name().ok_or_else(|| HostError::InvalidInput { field: "file".into(), reason: "no file name".into() })?;
    let target = parent.join(name);
    solidcraft_io::vfs::check_new(&target.to_string_lossy()).map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
    Ok(target)
}

pub(super) fn for_run_files(
    session: &Session,
    package: &Package,
    entry: &str,
    params: &Value,
    consent: Option<&DialogFolders>,
) -> Result<Vec<FileGrant>> {
    let runtime = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    let declared = runtime.entries.iter().find(|declared| declared.name == entry).ok_or_else(|| error("unknown entry"))?;
    let consent = consent_for(consent, package, entry);
    let mut files = Vec::new();
    for (name, write) in craft_plugin::file_dialog_fields(&declared.input_schema)? {
        let Some(answer) = params.get(&name) else { continue };
        if answer.get("status").and_then(Value::as_str) == Some("cancelled") {
            continue;
        }
        let path = answer.get("path").and_then(Value::as_str).ok_or_else(|| error("a selected file needs a path"))?;
        let file = run_file(Path::new(path), write)?;
        let consented = consent.is_some_and(|consent| {
            consent.files.iter().any(|grant| grant.name == name && grant.folder == file && grant.write == write && grant.read != write)
        });
        if !consented {
            // Programmatic calls can use their existing caller scope, or an installation grant.
            if let Some(scope) = solidcraft_io::vfs::current_scope() {
                let allowed = if write { scope.check_new(&file.to_string_lossy()) } else { scope.check(&file.to_string_lossy()) };
                allowed.map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
            } else {
                let grants: Vec<_> = session
                    .plugin_state
                    .grants
                    .get(&package.manifest.id)
                    .filter(|grants| grants.package_hash.as_deref() == Some(package.approval.as_str()))
                    .into_iter()
                    .flat_map(|grants| &grants.folders)
                    .filter(|grant| {
                        runtime.permissions.files.iter().any(|request| request.name == grant.name && if write { request.write } else { request.read })
                    })
                    .cloned()
                    .collect();
                grant_covers(&grants, &file, write)?;
            }
        }
        files.push(FileGrant { name, folder: file, read: !write, write });
    }
    Ok(files)
}
