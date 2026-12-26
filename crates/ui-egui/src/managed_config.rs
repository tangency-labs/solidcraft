//! Remote policy sources. Only locally installed policy selects the URL and trust key.
#[cfg(not(target_arch = "wasm32"))]
use crate::policy::{self, Policy, document::*};
#[cfg(not(target_arch = "wasm32"))]
use serde_json::Value;

#[derive(Default)]
pub(crate) struct Runtime {
    pub(crate) profile_pending: bool,
    #[cfg(not(target_arch = "wasm32"))]
    next: Option<std::time::Instant>,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<std::sync::mpsc::Receiver<Result<Policy, String>>>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn identity(local: &Policy) -> Option<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    let url = local.mandatory.config_url.as_ref()?;
    let key = local.mandatory.config_signing_key.as_deref().unwrap_or_default();
    let hash = format!("{:x}", Sha256::digest(format!("{url}\n{key}")));
    crate::managed_fetch::cache_path("config", &hash)
}

/// Revalidate the cached signed bytes against today's local key before applying them.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn with_cached(local: Policy) -> Policy {
    let cached = (|| {
        let path = identity(&local)?;
        let bytes = read_capped(&path, MAX_DOCUMENT_BYTES * 5).ok()?;
        let (doc, sig): (Vec<u8>, String) = serde_json::from_slice(&bytes).ok()?;
        validate(&doc, &sig, &local).ok()?;
        resolve(&doc, false).ok()
    })();
    cached.map_or_else(|| local.clone(), |doc| local.clone().or(doc))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn validate(bytes: &[u8], signature: &str, local: &Policy) -> Result<(), String> {
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err("configuration document exceeds the size limit".into());
    }
    if let Some(key) = &local.mandatory.config_signing_key {
        if key.is_empty() {
            return Err(format!("{CONFIG_SIGNING_KEY} is set but is not a public key"));
        }
        solidcraft_engine::config_signing::verify(bytes, signature, key)?;
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if !value.is_object() || value.get(POLICIES).is_some_and(|v| !v.is_object()) || value.get(RECOMMENDED).is_some_and(|v| !v.is_object()) {
        return Err("configuration document must contain policy objects".into());
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn read_capped(path: &std::path::Path, cap: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(|e| e.to_string())?.take(cap as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > cap {
        return Err("cached file exceeds size limit".into());
    }
    Ok(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("cache has no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    solidcraft_io::safe_write::write_atomic(path, bytes, false).map_err(|e| e.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
fn asset(value: &Value, kind: &str, online: bool) -> Result<String, String> {
    asset_with(value, kind, online, &crate::managed_fetch::fetch_pinned)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn asset_with(
    value: &Value,
    kind: &str,
    online: bool,
    fetch: &dyn Fn(&str, &str, usize) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    let url = value.get(URL).and_then(Value::as_str).ok_or("asset needs Url")?;
    let hash = value.get(SHA256).and_then(Value::as_str).ok_or("asset needs Sha256")?;
    let path = crate::managed_fetch::cache_path(kind, hash).ok_or("invalid cache key")?;
    let bytes = if online {
        fetch(url, hash, MAX_DOCUMENT_BYTES)?
    } else {
        use sha2::{Digest, Sha256};
        let bytes = read_capped(&path, MAX_DOCUMENT_BYTES)?;
        if format!("{:x}", Sha256::digest(&bytes)) != hash {
            return Err("cached asset hash mismatch".into());
        }
        bytes
    };
    if kind == "theme" {
        crate::theme_files::parse(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?;
    }
    if kind == "profile" {
        let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        crate::settings_profiles::sanitize(&value)?;
    }
    save(&path, &bytes)?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn resolve(bytes: &[u8], online: bool) -> Result<Policy, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut values = doc.get(POLICIES).cloned().unwrap_or_else(|| serde_json::json!({}));
    values[RECOMMENDED] = doc.get(RECOMMENDED).cloned().unwrap_or_else(|| serde_json::json!({}));
    log_unknown(&doc);
    // Remote sources cannot select a new URL or signing key, even through nested policy objects.
    if let Some(map) = values.as_object_mut() {
        map.remove(CONFIG_URL);
        map.remove(CONFIG_SIGNING_KEY);
    }
    if let Some(map) = values.get_mut(RECOMMENDED).and_then(Value::as_object_mut) {
        map.remove(CONFIG_URL);
        map.remove(CONFIG_SIGNING_KEY);
    }
    if let Some(theme) = doc.get(THEME_FILE) {
        values[policy::THEME_FILE] = Value::String(asset(theme, "theme", online)?);
    }
    if let Some(profile) = doc.get(SETTINGS_PROFILE) {
        let path = if profile.get(URL).is_some() {
            asset(profile, "profile", online)?
        } else {
            use sha2::{Digest, Sha256};
            let clean = crate::settings_profiles::sanitize(profile)?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            let hash = format!("{:x}", Sha256::digest(&bytes));
            let path = crate::managed_fetch::cache_path("profile", &hash).ok_or("cache unavailable")?;
            save(&path, &bytes)?;
            path.to_string_lossy().into_owned()
        };
        values[SETTINGS_PROFILE] = Value::String(path);
    }
    Ok(Policy::from_json(&values.to_string()))
}

#[cfg(not(target_arch = "wasm32"))]
fn refresh(local: Policy) -> Result<Policy, String> {
    refresh_with(local, &crate::managed_fetch::fetch_https)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn refresh_with(local: Policy, fetch: &dyn Fn(&str, usize) -> Result<Vec<u8>, String>) -> Result<Policy, String> {
    let url = local.mandatory.config_url.as_deref().ok_or("no configuration URL")?;
    let bytes = fetch(url, MAX_DOCUMENT_BYTES)?;
    let signature = if local.mandatory.config_signing_key.is_some() {
        String::from_utf8(fetch(&format!("{url}{SIGNATURE_SUFFIX}"), 256)?).map_err(|e| e.to_string())?
    } else {
        String::new()
    };
    validate(&bytes, &signature, &local)?;
    let doc = resolve(&bytes, true)?;
    let cached = serde_json::to_vec(&(bytes, signature)).map_err(|e| e.to_string())?;
    save(&identity(&local).ok_or("cache unavailable")?, &cached)?;
    Ok(local.or(doc))
}

pub(crate) fn tick(app: &mut crate::SolveApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(result) = app.managed_config.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            app.managed_config.pending = None;
            match result {
                Ok(policy) => {
                    policy::replace_managed(app, policy);
                    if app.managed_config.profile_pending {
                        app.managed_config.profile_pending = false;
                        policy::apply_settings_profile(app);
                    }
                }
                Err(reason) => crate::managed_fetch::notify_managed_failure(app, &reason),
            }
        }
        if app.policy.mandatory.config_url.is_none() {
            return;
        }
        let now = std::time::Instant::now();
        if app.managed_config.pending.is_none() && app.managed_config.next.is_none_or(|next| now >= next) {
            let hours = app.policy.mandatory.update_check_hours().unwrap_or(24);
            app.managed_config.next = Some(now + std::time::Duration::from_secs(u64::from(hours) * 3600));
            let local = policy::load_local();
            let (tx, rx) = std::sync::mpsc::channel();
            app.managed_config.pending = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(refresh(local));
                ctx.request_repaint();
            });
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

#[cfg(not(target_arch = "wasm32"))]
fn log_unknown(doc: &Value) {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeSet<String>>> = std::sync::OnceLock::new();
    let Ok(mut seen) = SEEN.get_or_init(Default::default).lock() else { return };
    for (section, object) in [("document", Some(doc)), (POLICIES, doc.get(POLICIES)), (RECOMMENDED, doc.get(RECOMMENDED))] {
        let Some(map) = object.and_then(Value::as_object) else { continue };
        for name in map.keys() {
            let known = if section == "document" {
                [POLICIES, RECOMMENDED, SETTINGS_PROFILE, THEME_FILE, VIEW_NAVIGATOR, PLUGINS].contains(&name.as_str())
            } else {
                policy::LOCKS.iter().any(|l| l.policy == name)
                    || policy::ALLOWS.iter().any(|(p, _)| p == name)
                    || [
                        policy::UPDATE_CHECK_INTERVAL,
                        policy::UPDATE_FEED_URL,
                        policy::USAGE_STATISTICS,
                        policy::ORGANIZATION_NAME,
                        policy::SHOW_MANAGED_INDICATOR,
                        policy::LOG_FOLDER,
                        SETTINGS_PROFILE,
                        "UpdateMaxVersion",
                    ]
                    .contains(&name.as_str())
            };
            if !known && seen.insert(format!("{section}.{name}")) {
                log::warn!("managed configuration: unknown key {section}.{name}; ignored");
            }
        }
    }
}
