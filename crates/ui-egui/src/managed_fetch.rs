//! Shared blocking transport for managed configuration and its pinned assets.
//! Call fetch functions on a worker thread, never from the window thread.

use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// Fetch bytes over HTTPS, following only HTTPS redirects and enforcing the body limit.
/// Raw GitHub files are served as text/plain, which is intentionally accepted.
pub fn fetch_https(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") || url.chars().any(char::is_control) {
        return Err("managed URL must use HTTPS".into());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        solidcraft_engine::plugin::github_http::get_capped(url, max_bytes).map_err(|e| format!("{e:?}"))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = max_bytes;
        Err("managed downloads require the desktop app".into())
    }
}

fn valid_digest(sha256: &str) -> bool {
    sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Download and verify a pinned asset. A malformed or uppercase digest is refused.
pub fn fetch_pinned(url: &str, sha256: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if !valid_digest(sha256) {
        return Err("expected a lowercase SHA-256 digest".into());
    }
    let bytes = fetch_https(url, max_bytes)?;
    verify_digest(&bytes, sha256)?;
    Ok(bytes)
}

/// Verify cached bytes as well as downloaded bytes before using an asset.
pub fn verify_digest(bytes: &[u8], sha256: &str) -> Result<(), String> {
    if !valid_digest(sha256) || format!("{:x}", Sha256::digest(bytes)) != sha256 {
        return Err("managed file SHA-256 does not match".into());
    }
    Ok(())
}

/// A cache entry below the app's configuration directory. Both components are validated so
/// neither a remote document nor another caller can escape the managed cache.
pub fn cache_path(kind: &str, sha256: &str) -> Option<PathBuf> {
    if kind.is_empty() || !kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') || !valid_digest(sha256) {
        return None;
    }
    solidcraft_engine::plugin::user_storage::settings_dir().map(|dir| dir.join("managed").join(kind).join(sha256))
}

/// The shared, persistent notice path used by every managed download.
pub fn notify_managed_failure(app: &mut crate::SolveApp, reason: &str) {
    let text = crate::tr!(app, "managed.update_failed", reason = reason).to_string();
    app.set_localized_status_sticky(text);
}
