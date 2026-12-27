//! `file.locks`: the design lock files (`.~<design>.lock`, #5467) in a folder, who holds each and
//! whether it still does, and on request the removal of the stale ones (#24214).
use super::CommandSpec;
use crate::{
    EngineError, Result, Session,
    params::bad,
    schema::file_locks::{FileLocksParams, FileLocksResult, LockEntry, LockOwner},
    schema::{TypedContract, output_schema_for},
};
use serde_json::Value;
use solidcraft_io::design_lock::{self, Lock, LockStatus};

const CONTRACT: TypedContract<FileLocksParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("file.locks", "Design File Locks", crate::checked!("file.locks", locks))
    .icon("list")
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<FileLocksResult>)
    .params(concat!(
        "folder: path (the lock files directly in it, not in subfolders); ",
        "prune_stale?: bool (default false; true deletes the stale locks only, never a live one or one that can't be judged) ",
        "→ locks: [{path, design, status: live|stale|unknown, reason? (expired|dead_process|recycled_pid), note?, ",
        "owner?: {host, user, app, pid, exe?, started?, opened, refreshed}, pruned?, prune_error?}], truncated?, pruned? (a count, with prune_stale)"
    ))];

/// What a lock file says about the app that wrote it.
fn owner(lock: &Lock) -> LockOwner {
    LockOwner {
        host: lock.host.clone(),
        user: lock.user.clone(),
        app: lock.app.clone(),
        pid: lock.pid,
        exe: lock.process_exe.clone(),
        started: lock.process_started,
        opened: lock.opened,
        refreshed: lock.refreshed,
    }
}

/// `folder` as the command reads it: text with something in it, under 4096 bytes, no NUL character.
fn folder_arg(p: &Value) -> Result<&str> {
    p.get("folder")
        .and_then(Value::as_str)
        .filter(|f| !f.trim().is_empty() && f.len() < 4096 && !f.contains('\0'))
        .ok_or_else(|| bad("", "A valid folder is required"))
}

/// `prune_stale` as the command reads it: only `true` deletes anything, and a value that is not a
/// switch is refused rather than read as one way or the other.
fn prune_arg(p: &Value) -> Result<bool> {
    match p.get("prune_stale") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(prune)) => Ok(*prune),
        Some(_) => Err(bad("", "`prune_stale` must be true or false")),
    }
}

fn locks(_: &mut Session, p: &Value) -> Result<Value> {
    let folder = folder_arg(p)?;
    let prune = prune_arg(p)?;
    // The folder's network host and the caller's folder scope are judged before the disk is asked.
    solidcraft_io::vfs::check_design_path(folder, None).map_err(|e| EngineError::Other(e.to_string()))?;
    let (found, truncated) = design_lock::lock_files_in(std::path::Path::new(folder)).map_err(|e| EngineError::Other(format!("{folder}: {e}")))?;
    let now = design_lock::now_secs();
    let mut pruned = 0;
    let mut entries = Vec::with_capacity(found.len());
    for file in found {
        let path = file.file.to_string_lossy().into_owned();
        let status = file.lock.as_ref().map_or(LockStatus::Unknown, |lock| lock.status(now));
        let mut entry = LockEntry {
            path: path.clone(),
            design: file.design.clone(),
            status: status.key().to_string(),
            reason: None,
            note: None,
            owner: file.lock.as_ref().map(owner),
            pruned: false,
            prune_error: None,
        };
        match status {
            LockStatus::Live => {}
            LockStatus::Unknown => {
                entry.note = Some(file.lock.as_ref().map_or("not a readable lock file", Lock::unknown_why).to_string());
            }
            LockStatus::Stale(reason) => {
                entry.reason = Some(reason.key().to_string());
                if prune {
                    // The lock is judged again as it is removed: one refreshed since stays.
                    let removed = solidcraft_io::vfs::check_design_path(&path, None)
                        .map_err(|e| e.to_string())
                        .and_then(|()| design_lock::remove_stale(&file.file, now).map_err(|e| e.to_string()));
                    match removed {
                        Ok(Some(_)) => {
                            entry.pruned = true;
                            pruned += 1;
                        }
                        Ok(None) => entry.prune_error = Some("no longer stale: left in place".to_string()),
                        Err(e) => entry.prune_error = Some(e),
                    }
                }
            }
        }
        entries.push(entry);
    }
    let reply =
        FileLocksResult { folder: folder.to_string(), locks: entries, truncated, pruned: prune.then_some(pruned), param_warnings: Vec::new() };
    solidcraft_doc::json_layout::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}
