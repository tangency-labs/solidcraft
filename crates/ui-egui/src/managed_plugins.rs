//! Reconcile the document's Plugins section on a worker, using the normal package checks.
use crate::SolveApp;
#[cfg(not(target_arch = "wasm32"))]
use crate::policy::document::*;
use serde_json::Value;
use solidcraft_engine::{Session, plugin};
use std::path::Path;

pub const ORIGIN: &str = ".managed-configuration";
#[cfg(not(target_arch = "wasm32"))]
const MAX_PLUGINS: usize = 256;
type Grants = std::collections::BTreeMap<String, plugin::Grants>;
type Changes = std::collections::BTreeSet<String>;
type Reply = (plugin::AppState, Grants, Changes, Result<(), String>);
#[derive(Default)]
pub(crate) struct State {
    pending: Option<Value>,
    done: Option<std::sync::mpsc::Receiver<Reply>>,
}

/// Called with the parsed section (an absent section is an empty list).
pub fn apply_plugins(app: &mut SolveApp, section: &Value) {
    app.managed_plugins.pending = Some(section.clone());
}

pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(done) = &app.managed_plugins.done {
        match done.try_recv() {
            Ok((state, baseline, changed, result)) => {
                app.managed_plugins.done = None;
                adopt(app, state, &baseline, &changed, result);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                app.managed_plugins.done = None;
                crate::managed_fetch::notify_managed_failure(app, "plugin worker stopped");
            }
        }
    }
    if crate::plugins::busy(app) || app.plugin_install.ask.is_some() {
        return;
    }
    let Some(section) = app.managed_plugins.pending.take() else { return };
    if !crate::plugin_install::from_addresses() || !crate::plugin_install::available() {
        crate::managed_fetch::notify_managed_failure(app, "managed plugin installation is unavailable in this build");
        return;
    }
    let mut session = app.session.scratch();
    let (send, done) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    match std::thread::Builder::new().name("managed-plugins".into()).spawn(move || {
        let baseline = session.plugin_state.grants.clone();
        let mut changed = Changes::new();
        let result = reconcile_changes(&mut session, &section, &crate::managed_fetch::fetch_pinned, &mut changed);
        let _ = send.send((session.plugin_state, baseline, changed, result));
        ctx.request_repaint();
    }) {
        Ok(_) => app.managed_plugins.done = Some(done),
        Err(error) => crate::managed_fetch::notify_managed_failure(app, &error.to_string()),
    }
}

/// Adopt completed writes even if a later package failed. Concurrent consent edits win.
pub(crate) fn adopt(app: &mut SolveApp, state: plugin::AppState, baseline: &Grants, changed: &Changes, result: Result<(), String>) {
    for id in changed {
        if let Some(path) = state.packages.get(id) {
            app.session.plugin_state.packages.insert(id.clone(), path.clone());
        } else {
            app.session.plugin_state.packages.remove(id);
        }
        if app.session.plugin_state.grants.get(id) == baseline.get(id) && app.preferences.plugin_grants.get(id) == baseline.get(id) {
            if let Some(grants) = state.grants.get(id) {
                app.session.plugin_state.grants.insert(id.clone(), grants.clone());
            } else {
                app.session.plugin_state.grants.remove(id);
            }
        } else if app.preferences.plugin_grants.get(id) != baseline.get(id) {
            // Preferences are the live consent source, including revocation during the job.
            if let Some(grants) = app.preferences.plugin_grants.get(id) {
                app.session.plugin_state.grants.insert(id.clone(), grants.clone());
            } else {
                app.session.plugin_state.grants.remove(id);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::plugin_shaders::forget(app, id);
        #[cfg(not(target_arch = "wasm32"))]
        crate::plugin_tint::forget(app, id);
        #[cfg(not(target_arch = "wasm32"))]
        crate::plugin_panels::forget(app, id);
    }
    if !changed.is_empty() {
        crate::plugin_slots::invalidate(app);
        app.plugin_themes.signature = None;
        if let Err(reason) = crate::plugins::persist_grants(app) {
            crate::managed_fetch::notify_managed_failure(app, &reason);
        }
    }
    crate::plugins::sync_policy(app);
    if let Err(reason) = result {
        crate::managed_fetch::notify_managed_failure(app, &reason);
    }
}

pub(crate) fn busy(app: &SolveApp) -> bool {
    app.managed_plugins.done.is_some()
}

pub(crate) fn owned(dir: &Path, approval: &str) -> bool {
    solidcraft_io::vfs::read(&dir.join(ORIGIN).to_string_lossy(), 256)
        .is_ok_and(|bytes| bytes.split(|b| *b == b'\n').next() == Some(approval.as_bytes()))
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct Budget {
    downloaded: usize,
    unpacked: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Budget {
    pub(crate) fn add(&mut self, downloaded: usize, unpacked: usize) -> Result<(), String> {
        self.downloaded = self.downloaded.saturating_add(downloaded);
        self.unpacked = self.unpacked.saturating_add(unpacked);
        if self.downloaded > plugin::install::MAX_ZIP_BYTES {
            return Err("managed plugin list exceeds the download budget".into());
        }
        if self.unpacked > 256 * 1024 * 1024 {
            return Err("managed plugin list exceeds the unpacked budget".into());
        }
        Ok(())
    }
}

type Fetch<'a> = dyn Fn(&str, &str, usize) -> Result<Vec<u8>, String> + 'a;
#[cfg(test)]
pub(crate) fn reconcile(session: &mut Session, section: &Value, fetch: &Fetch<'_>) -> Result<(), String> {
    reconcile_changes(session, section, fetch, &mut Changes::new())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn reconcile_changes(session: &mut Session, section: &Value, fetch: &Fetch<'_>, changed: &mut Changes) -> Result<(), String> {
    let entries = section.as_array().ok_or("Plugins must be a list")?;
    if entries.len() > MAX_PLUGINS {
        return Err("too many managed plugins".into());
    }
    let dir = session.plugin_state.plugins_dir().ok_or("no plugins directory")?;
    let mut wanted = std::collections::BTreeSet::new();
    let mut prepared = Vec::new();
    let mut budget = Budget::default();
    session.plugin_state.refresh_stored();
    let mut grants_check = session.scratch();
    // Validate and fetch the entire list before changing installed files.
    for entry in entries {
        let text = |key| entry.get(key).and_then(Value::as_str).ok_or_else(|| format!("missing plugin {key}"));
        let (id, version, url, hash) = (text(ID)?, text(VERSION)?, text(URL)?, text(SHA256)?);
        if !crate::plugins::valid_id(id)
            || version.len() > 128
            || !wanted.insert(id.to_owned())
            || !url.starts_with("https://")
            || !crate::managed_fetch::valid_hash(hash)
        {
            return Err("invalid or duplicate managed plugin".into());
        }
        let path = dir.join(id);
        if path.exists() && !path.join(ORIGIN).exists() {
            log::info!("Managed configuration leaves user-installed plugin {id} alone");
            continue;
        }
        if path.exists() {
            let current = plugin::read_package(&path.to_string_lossy()).map_err(|e| e.to_string())?;
            if !owned(&path, &current.approval) {
                log::info!("Managed configuration leaves user-installed plugin {id} alone");
                continue;
            }
            if current.manifest.version == version
                && solidcraft_io::vfs::read(&path.join(ORIGIN).to_string_lossy(), 256)
                    .is_ok_and(|origin| std::str::from_utf8(&origin).is_ok_and(|origin| origin.lines().nth(1) == Some(hash)))
            {
                continue;
            }
        }
        let bytes = fetch(url, hash, plugin::install::MAX_ZIP_BYTES)?;
        crate::managed_fetch::verify(&bytes, hash, plugin::install::MAX_ZIP_BYTES)?;
        budget.add(bytes.len(), 0)?;
        let mut package = plugin::install::unpack(&bytes).map_err(|e| e.to_string())?;
        if package.manifest.id != id || package.manifest.version != version {
            return Err("managed package id or version mismatch".into());
        }
        budget.add(0, package.files.iter().map(|file| file.bytes.len()).sum::<usize>())?;
        let grants = session.plugin_state.grants.get(id).cloned().unwrap_or_default();
        plugin::store_grants(&mut grants_check, &package, grants.clone()).map_err(|e| e.to_string())?;
        package
            .files
            .push(solidcraft_io::safe_zip::File { path: ORIGIN.into(), bytes: format!("{}\n{}", package.approval, package.archive).into_bytes() });
        prepared.push((package, grants));
    }
    for (package, _) in prepared {
        let _lock = plugin::install::write_lock();
        let target = dir.join(&package.manifest.id);
        if target.exists() {
            let current = plugin::read_package(&target.to_string_lossy()).map_err(|e| e.to_string())?;
            if !owned(&target, &current.approval) {
                log::info!("Managed configuration leaves user-installed plugin {} alone", package.manifest.id);
                continue;
            }
        }
        session.plugin_state.refresh_stored();
        let grants = session.plugin_state.grants.get(&package.manifest.id).cloned().unwrap_or_default();
        let mut checked = session.scratch();
        plugin::store_grants(&mut checked, &package, grants.clone()).map_err(|e| e.to_string())?;
        let path = plugin::install::install_locked(&package, &dir, true).map_err(|e| e.to_string())?;
        changed.insert(package.manifest.id.clone());
        plugin::store_grants(session, &package, grants).map_err(|e| e.to_string())?;
        session.plugin_state.packages.insert(package.manifest.id.clone(), path.to_string_lossy().into_owned());
        session.plugin_state.persist_stored().map_err(|e| e.to_string())?;
    }
    if dir.exists() {
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let id = entry.file_name().to_string_lossy().into_owned();
            if !crate::plugins::valid_id(&id) || wanted.contains(&id) {
                continue;
            }
            let path = entry.path();
            if let Ok(package) = plugin::read_package(&path.to_string_lossy())
                && owned(&path, &package.approval)
            {
                let result = plugin::remove_managed(session, &id);
                // A failed removal can already have revoked the stored approval.
                if result.as_ref().is_ok_and(|reply| reply.removed) || !session.plugin_state.grants.contains_key(&id) {
                    changed.insert(id);
                }
                result.map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn reconcile_changes(
    _session: &mut Session,
    _section: &Value,
    _fetch: &Fetch<'_>,
    _changed: &mut Changes,
) -> Result<(), String> {
    Err("managed plugins require the desktop app".into())
}
