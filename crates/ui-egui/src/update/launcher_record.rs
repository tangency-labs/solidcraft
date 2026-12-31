//! The ArtCraft Launcher's record of SolidCraft, kept up to date when SolidCraft replaces its
//! AppImage itself (an update from inside the app, for a copy the launcher installed).
//!
//! The launcher's `installed.json` names, for each app, the version, the file (`path`: the
//! AppImage) and the desktop entries it wrote (`files`); a desktop entry's `Exec=` line names the
//! AppImage too. An update renames the new AppImage to its release name, so the old path goes away.
//! Unless the record and the desktop entry follow, the launcher would offer the same update again,
//! and the menu entry would start nothing. Only SolidCraft's own entry is changed, and only when
//! its path is the AppImage this update replaced; the rest of the file stays as it was.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{LAUNCHER_APP_ID, launcher_record_path};

/// The record after the AppImage at `old` was replaced by the one at `new`, which holds `version`:
/// the same record with SolidCraft's entry naming `new`. None when the record does not describe
/// `old` (another copy, another app, a file that is not the launcher's record).
pub fn after_update(bytes: &[u8], old: &str, new: &str, version: &str) -> Option<Value> {
    let mut json: Value = serde_json::from_slice(bytes).ok()?;
    let entry = json.get_mut("apps")?.get_mut(LAUNCHER_APP_ID)?.as_object_mut()?;
    if entry.get("path")?.as_str()? != old {
        return None;
    }
    entry.insert("version".into(), Value::String(version.to_string()));
    entry.insert("path".into(), Value::String(new.to_string()));
    Some(json)
}

/// The desktop entries the launcher wrote for SolidCraft (the `.desktop` files in `files`).
pub fn desktop_entries(json: &Value) -> Vec<PathBuf> {
    let files = json.get("apps").and_then(|a| a.get(LAUNCHER_APP_ID)).and_then(|e| e.get("files")).and_then(Value::as_array);
    files.into_iter().flatten().filter_map(Value::as_str).filter(|f| f.ends_with(".desktop")).map(PathBuf::from).collect()
}

/// A desktop entry's text with its `Exec=` lines naming `old` naming `new` instead. Other lines
/// are kept byte for byte. None when no `Exec=` line names `old`.
pub fn retarget_exec(text: &str, old: &str, new: &str) -> Option<String> {
    let mut changed = false;
    let lines: Vec<String> = text
        .split_inclusive('\n')
        .map(|line| {
            if line.starts_with("Exec=") && line.contains(old) {
                changed = true;
                line.replace(old, new)
            } else {
                line.to_string()
            }
        })
        .collect();
    changed.then(|| lines.concat())
}

/// Writes `bytes` to `path` through a sibling file and a rename, keeping `path`'s permissions.
fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "installed.json".into());
    let part = path.with_file_name(format!("{name}.update"));
    let permissions = std::fs::metadata(path)?.permissions();
    std::fs::write(&part, bytes)?;
    std::fs::set_permissions(&part, permissions)?;
    std::fs::rename(&part, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// Makes the launcher's record follow an update of the AppImage at `old` to `new` (the file the
/// update left, under its release name) which holds `version`. Problems are logged, never raised:
/// the update itself has already succeeded.
pub fn follow_update(old: &Path, new: &Path, version: &str) {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let Some(record) = launcher_record_path(std::env::consts::OS, &env) else { return };
    let (Some(old), Some(new)) = (old.to_str(), new.to_str()) else { return };
    let Ok(bytes) = std::fs::read(&record) else { return };
    let Some(json) = after_update(&bytes, old, new, version) else { return };
    for desktop in desktop_entries(&json) {
        let Ok(text) = std::fs::read_to_string(&desktop) else { continue };
        if let Some(text) = retarget_exec(&text, old, new) {
            if let Err(e) = replace_file(&desktop, text.as_bytes()) {
                log::warn!("update: could not point {} at the new AppImage: {e}", desktop.display());
            }
        }
    }
    // Never write an empty record over the launcher's file.
    let Ok(mut out) = serde_json::to_vec_pretty(&json) else { return };
    out.push(b'\n');
    if let Err(e) = replace_file(&record, &out) {
        log::warn!("update: could not record the new AppImage in the launcher's record: {e}");
    }
}
