//! Folder and file consent belongs to one entry invocation, never to a parameter or a saved design.
use super::*;

/// Trusted UI consent. No command accepts this type or deserialises it from JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogFolders {
    pub plugin: String,
    pub approval: String,
    pub entry: String,
    pub folders: Vec<FileGrant>,
}

/// Check path syntax without touching the filesystem (also used by the dialog each frame).
pub fn check_directory_path(path: &Path) -> craft_plugin::Result<()> {
    check_chosen_path(path, ReadGrant::Folder)
}

/// [`check_directory_path`] for a folder or a file field.
pub fn check_chosen_path(path: &Path, kind: ReadGrant) -> craft_plugin::Result<()> {
    let text = path.to_string_lossy();
    if !path.is_absolute() || text.len() > 4096 || text.chars().any(char::is_control) {
        let (field, what) = if kind == ReadGrant::File { ("file", "file") } else { ("folder", "directory") };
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
    chosen(path, ReadGrant::Folder)
}

/// Resolve links in a selected folder, or in a selected file, which must then be a regular file:
/// the runtime opens its folder and reaches only that file in it.
pub fn chosen(path: &Path, kind: ReadGrant) -> craft_plugin::Result<PathBuf> {
    check_chosen_path(path, kind)?;
    let field = if kind == ReadGrant::File { "file" } else { "folder" };
    let text = path.to_string_lossy();
    solidcraft_io::vfs::check(&text).map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
    let resolved = std::fs::canonicalize(path).map_err(|e| HostError::InvalidInput { field: field.into(), reason: e.to_string() })?;
    let kind_matches = match kind {
        ReadGrant::Folder => resolved.is_dir(),
        ReadGrant::File => resolved.is_file(),
    };
    if !kind_matches {
        return Err(wrong_kind(kind));
    }
    solidcraft_io::vfs::check(&resolved.to_string_lossy()).map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
    Ok(resolved)
}

/// A file field's path never names a folder, granted or not. A path that does not exist yet is
/// left to the field's folder approval.
pub fn refuse_folder_for_file(path: &Path) -> craft_plugin::Result<()> {
    if path.is_dir() {
        return Err(wrong_kind(ReadGrant::File));
    }
    Ok(())
}

fn wrong_kind(kind: ReadGrant) -> HostError {
    let (field, reason) = match kind {
        ReadGrant::Folder => ("folder", "not a directory"),
        ReadGrant::File => ("file", "not a file"),
    };
    HostError::InvalidInput { field: field.into(), reason: reason.into() }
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
    let consent = consent.filter(|c| c.plugin == package.manifest.id && c.approval == package.approval && c.entry == entry);
    let approved: Vec<_> = session
        .plugin_state
        .grants
        .get(&package.manifest.id)
        .filter(|g| g.package_hash.as_deref() == Some(package.approval.as_str()))
        .into_iter()
        .flat_map(|g| &g.folders)
        .filter(|g| g.read && runtime.permissions.files.iter().any(|r| r.name == g.name && r.read))
        .filter_map(|g| directory(&g.folder).ok().map(|folder| FileGrant { folder, ..g.clone() }))
        .collect();
    let mut folders = Vec::new();
    for (name, kind) in fields {
        let Some(path) = params.get(&name).and_then(Value::as_str).filter(|p| !p.is_empty()) else { continue };
        let folder = chosen(Path::new(path), kind)?;
        let consented = consent.is_some_and(|c| c.folders.iter().any(|g| g.name == name && g.read && !g.write && g.folder == folder));
        if !consented {
            grant_covers_or(&approved, &folder, false, || messages::say("plugin_error.folder_option_read_approval", &[("option", &name)]))?;
        }
        folders.push(FileGrant { name, folder, read: true, write: false });
    }
    Ok(folders)
}
