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
type Reply = (plugin::AppState, Result<(), String>);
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
            Ok((state, result)) => {
                app.managed_plugins.done = None;
                app.session.plugin_state.packages = state.packages;
                app.session.plugin_state.grants = state.grants;
                app.plugin_themes.signature = None;
                crate::plugins::sync_policy(app);
                if let Err(reason) = result {
                    crate::managed_fetch::notify_managed_failure(app, &reason);
                }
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
        let result = reconcile(&mut session, &section, &crate::managed_fetch::fetch_pinned);
        let _ = send.send((session.plugin_state, result));
        ctx.request_repaint();
    }) {
        Ok(_) => app.managed_plugins.done = Some(done),
        Err(error) => crate::managed_fetch::notify_managed_failure(app, &error.to_string()),
    }
}

pub(crate) fn busy(app: &SolveApp) -> bool {
    app.managed_plugins.done.is_some()
}

pub(crate) fn owned(dir: &Path, approval: &str) -> bool {
    solidcraft_io::vfs::read(&dir.join(ORIGIN).to_string_lossy(), 256)
        .is_ok_and(|bytes| bytes.split(|b| *b == b'\n').next() == Some(approval.as_bytes()))
}

type Fetch<'a> = dyn Fn(&str, &str, usize) -> Result<Vec<u8>, String> + 'a;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn reconcile(session: &mut Session, section: &Value, fetch: &Fetch<'_>) -> Result<(), String> {
    let entries = section.as_array().ok_or("Plugins must be a list")?;
    if entries.len() > MAX_PLUGINS {
        return Err("too many managed plugins".into());
    }
    let dir = session.plugin_state.plugins_dir().ok_or("no plugins directory")?;
    let mut wanted = std::collections::BTreeSet::new();
    let mut prepared = Vec::new();
    let mut total_bytes = 0usize;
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
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > plugin::install::MAX_ZIP_BYTES {
            return Err("managed plugin list exceeds the download budget".into());
        }
        let mut package = plugin::install::unpack(&bytes).map_err(|e| e.to_string())?;
        if package.manifest.id != id || package.manifest.version != version {
            return Err("managed package id or version mismatch".into());
        }
        total_bytes = total_bytes.saturating_add(package.files.iter().map(|file| file.bytes.len()).sum::<usize>());
        if total_bytes > 256 * 1024 * 1024 {
            return Err("managed plugin list exceeds the unpacked budget".into());
        }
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
        plugin::store_grants(session, &package, grants).map_err(|e| e.to_string())?;
        session.plugin_state.packages.insert(package.manifest.id.clone(), path.to_string_lossy().into_owned());
        session.plugin_state.persist_stored().map_err(|e| e.to_string())?;
    }
    if dir.exists() {
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.take(1024) {
            let entry = entry.map_err(|e| e.to_string())?;
            let id = entry.file_name().to_string_lossy().into_owned();
            if !crate::plugins::valid_id(&id) || wanted.contains(&id) {
                continue;
            }
            let path = entry.path();
            if let Ok(package) = plugin::read_package(&path.to_string_lossy())
                && owned(&path, &package.approval)
            {
                plugin::remove_managed(session, &id).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn reconcile(_session: &mut Session, _section: &Value, _fetch: &Fetch<'_>) -> Result<(), String> {
    Err("managed plugins require the desktop app".into())
}
