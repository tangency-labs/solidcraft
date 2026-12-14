//! Shared pinned managed downloads. Blocking: callers must use a worker.
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(crate) fn verify(bytes: &[u8], hash: &str, max: usize) -> Result<(), String> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err("invalid lowercase SHA-256".into());
    }
    if bytes.len() > max {
        return Err("managed download is too large".into());
    }
    if format!("{:x}", Sha256::digest(bytes)) != hash {
        return Err("SHA-256 mismatch".into());
    }
    Ok(())
}

pub fn fetch_pinned(url: &str, sha256: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") || url.len() > 8192 {
        return Err("managed URL must use https".into());
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (sha256, max_bytes);
        Err("managed downloads require the desktop app".into())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let mut child = Command::new("curl")
            .args([
                "--fail",
                "--silent",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                "60",
                "--max-redirs",
                "5",
                "--url",
                url,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        let read = child
            .stdout
            .take()
            .ok_or_else(|| "download pipe unavailable".to_string())
            .and_then(|out| out.take(max_bytes.saturating_add(1) as u64).read_to_end(&mut bytes).map_err(|e| e.to_string()));
        if read.is_err() || bytes.len() > max_bytes {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        read?;
        verify(&bytes, sha256, max_bytes)?;
        if !status.success() {
            return Err("managed download failed".into());
        }
        Ok(bytes)
    }
}

pub fn cache_path(kind: &str, sha256: &str) -> Option<PathBuf> {
    if kind.is_empty()
        || !kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || sha256.len() != 64
        || !sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let root = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("APPDATA").map(PathBuf::from)).or_else(|| {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }))
    })?;
    Some(root.join("solidcraft").join("managed").join(kind).join(sha256))
}

pub fn notify_managed_failure(app: &mut crate::SolveApp, reason: impl AsRef<str>) {
    app.set_status(solidcraft_ui_text::tr!("managed.update_failed", reason = reason.as_ref()), true);
}
