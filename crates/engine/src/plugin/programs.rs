//! Trusted installed programs: declaration, explicit consent, identity checks and bounded runs.
use craft_plugin::programs::{Approval, Error, Identity, Output, Program, valid_args};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
pub struct Scratch(pub PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn err(code: &str, reason: impl ToString) -> Error {
    Error::new(code, reason)
}
pub fn available() -> Result<(), Error> {
    platform_support(
        cfg!(target_arch = "wasm32"),
        std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists(),
        std::env::var_os("SNAP").is_some(),
    )
}
pub fn platform_support(web: bool, flatpak: bool, snap: bool) -> Result<(), Error> {
    if web {
        return Err(err("unavailable", "browsers cannot launch installed programs"));
    }
    if flatpak || snap {
        return Err(err("unavailable", "installed program execution is unavailable in Flatpak and Snap sandboxes"));
    }
    Ok(())
}
/// Discovery reads paths only; it never executes a version probe.
pub fn resolve(p: &Program) -> Option<String> {
    if !p.validate() {
        return None;
    }
    let mut candidates = Vec::new();
    if let Some(value) = p.environment.as_ref().and_then(std::env::var_os) {
        candidates.push(PathBuf::from(value));
    }
    let os = std::env::consts::OS;
    candidates.extend(p.install_paths.get(os).into_iter().flatten().map(PathBuf::from));
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths).filter(|p| p.is_absolute()).take(128) {
            for name in p.path_names.get(os).into_iter().flatten() {
                candidates.push(dir.join(name));
            }
        }
    }
    candidates
        .into_iter()
        .take(2048)
        .filter(|p| p.is_absolute() && p.is_file())
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .filter_map(|p| p.to_str().filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control)).map(str::to_string))
        .filter(|p| {
            !["bat", "cmd", "ps1"].iter().any(|ext| Path::new(p).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext)))
        })
        .find(|p| crate::slicers::custom(p).is_some_and(|s| s.command.len() == 1))
}
/// Owns the file used for both verification and execution.
struct Executable {
    file: std::fs::File,
    path: PathBuf,
    /// The path the program was found at: its own name for the child (`argv[0]`), and on macOS
    /// the path checked against the open file around launch.
    #[cfg_attr(windows, allow(dead_code))]
    original: PathBuf,
}
impl Executable {
    fn open(path: &str) -> Result<Self, Error> {
        #[cfg(target_os = "linux")]
        let original = path;
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_SHARE_READ: deny writes, deletion and replacement while open.
            options.share_mode(1);
        }
        let file = options.open(path).map_err(|e| err("approval_needed", e))?;
        if !file.metadata().map_err(|e| err("approval_needed", e))?.is_file() {
            return Err(err("approval_needed", "program is not a regular file"));
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            // The child can reopen the parent's descriptor even after exec closes
            // its CLOEXEC descriptors. This also works for interpreter scripts.
            let path = PathBuf::from(format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd()));
            Ok(Self { file, path, original: PathBuf::from(original) })
        }
        #[cfg(windows)]
        {
            Ok(Self { file, path: PathBuf::from(path), original: PathBuf::from(path) })
        }
        #[cfg(target_os = "macos")]
        {
            // macOS cannot launch from an open file. Programs often need their bundle, so run them
            // in place: `same_file` checks the path still names this open file around launch.
            Ok(Self { file, path: PathBuf::from(path), original: PathBuf::from(path) })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = file;
            Err(err("unavailable", "verified installed program execution is unavailable on this platform"))
        }
    }
    fn fingerprint(&mut self, limit: Duration, cancelled: impl Fn() -> bool) -> Result<Identity, Error> {
        use sha2::{Digest, Sha256};
        use std::io::{Read, Seek, SeekFrom};
        let began = Instant::now();
        let file = &mut self.file;
        file.seek(SeekFrom::Start(0)).map_err(|e| err("approval_needed", e))?;
        let meta = file.metadata().map_err(|e| err("approval_needed", e))?;
        if !meta.is_file() {
            return Err(err("approval_needed", "program is not a regular file"));
        }
        let modified = meta.modified().map_err(|e| err("approval_needed", e))?;
        let mut hash = Sha256::new();
        let mut buffer = [0; 65536];
        loop {
            if cancelled() {
                return Err(err("cancelled", "identity check cancelled"));
            }
            if began.elapsed() >= limit {
                return Err(err("timeout", "identity check exceeded the run deadline"));
            }
            let n = file.read(&mut buffer).map_err(|e| err("approval_needed", e))?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        let after = file.metadata().map_err(|e| err("approval_needed", e))?;
        if after.len() != meta.len() || after.modified().ok() != Some(modified) {
            return Err(err("approval_needed", "program changed during identity check"));
        }
        Ok(Identity {
            size: meta.len(),
            modified_ns: modified.duration_since(std::time::UNIX_EPOCH).map_err(|e| err("approval_needed", e))?.as_nanos(),
            sha256: format!("{:x}", hash.finalize()),
        })
    }
}
impl Executable {
    /// Whether the program's path still names the open, verified file (macOS: see [`Executable::open`]).
    #[cfg(target_os = "macos")]
    fn same_file(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        match (self.file.metadata(), std::fs::metadata(&self.original)) {
            (Ok(open), Ok(named)) => open.dev() == named.dev() && open.ino() == named.ino(),
            _ => false,
        }
    }
}
fn scratch() -> Result<Scratch, Error> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::fs::canonicalize(std::env::temp_dir()).map_err(|e| err("io", e))?;
    for _ in 0..128 {
        let path = base.join(format!("solidcraft-plugin-program-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&path) {
            Ok(()) => return Ok(Scratch(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(err("io", e)),
        }
    }
    Err(err("io", "cannot create a fresh working folder"))
}
fn capture(executable: &Executable, args: &[String], limit: Duration, cancelled: impl Fn() -> bool) -> Result<(Output, Scratch), Error> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};
    if !valid_args(args) {
        return Err(err("invalid_input", "at most 64 NUL-free arguments, 4096 bytes each, 65536 bytes total"));
    }
    if cancelled() {
        return Err(err("cancelled", "program cancelled before launch"));
    }
    if limit.is_zero() {
        return Err(err("timeout", "plugin deadline expired before launch"));
    }
    let dir = scratch()?;
    #[cfg(target_os = "macos")]
    if !executable.same_file() {
        return Err(err("approval_needed", "program changed after it was checked"));
    }
    let mut command = Command::new(&executable.path);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own name, not the descriptor path it is launched through.
        command.arg0(&executable.original);
    }
    let mut child = command
        .args(args)
        .current_dir(&dir.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| err("io", e))?;
    #[cfg(target_os = "macos")]
    if !executable.same_file() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(err("approval_needed", "program changed while it was starting"));
    }
    let stdout = Arc::new(Mutex::new(Vec::new()));
    let stderr = Arc::new(Mutex::new(Vec::new()));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let readers: Vec<Box<dyn Read + Send>> = match (child.stdout.take(), child.stderr.take()) {
        (Some(a), Some(b)) => vec![Box::new(a), Box::new(b)],
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err("io", "missing capture pipe"));
        }
    };
    for (mut reader, bytes) in readers.into_iter().zip([stdout.clone(), stderr.clone()]) {
        let done_tx = done_tx.clone();
        if let Err(e) = std::thread::Builder::new().name("plugin-program-output".into()).spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                let mut bytes = bytes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let left = 65536usize.saturating_sub(bytes.len());
                bytes.extend_from_slice(&buffer[..n.min(left)]);
            }
            let _ = done_tx.send(());
        }) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err("io", e));
        }
    }
    let began = Instant::now();
    let result = loop {
        if cancelled() {
            break Err(err("cancelled", "program cancelled"));
        }
        if began.elapsed() >= limit {
            break Err(err("timeout", "program exceeded the plugin run deadline"));
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s.code()),
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => break Err(err("io", e)),
        }
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let exit_code = result?;
    for _ in 0..2 {
        loop {
            if cancelled() {
                return Err(err("cancelled", "output capture cancelled"));
            }
            let remaining = limit.saturating_sub(began.elapsed());
            if remaining.is_zero() {
                return Err(err("timeout", "output capture exceeded the plugin run deadline"));
            }
            match done_rx.recv_timeout(remaining.min(Duration::from_millis(10))) {
                Ok(()) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(e) => return Err(err("io", e)),
            }
        }
    }
    let output = |data: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&data.lock().unwrap_or_else(std::sync::PoisonError::into_inner)).into_owned();
    Ok((Output { exit_code, stdout: output(&stdout), stderr: output(&stderr), folder: dir.0.to_string_lossy().into_owned() }, dir))
}
fn version(p: &Program, executable: &Executable, limit: Duration, cancelled: impl Fn() -> bool) -> Result<String, Error> {
    let Some(args) = &p.version_args else {
        return Ok(String::new());
    };
    let (out, _dir) = capture(executable, args, limit, cancelled)?;
    if out.exit_code != Some(0) {
        return Err(err("approval_needed", "version probe failed"));
    }
    let json: serde_json::Value = serde_json::from_str(&out.stdout).map_err(|e| err("approval_needed", e))?;
    json.get("version")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(str::to_string)
        .ok_or_else(|| err("approval_needed", "version probe must return JSON with a version string"))
}
/// Explicit install approval authorises the resolved path before any version probe is executed.
pub fn approve(p: &Program, consent: &Approval) -> Result<Approval, Error> {
    available()?;
    let path = resolve(p).ok_or_else(|| err("unavailable", "declared program not found"))?;
    if consent.name != p.name || consent.path != path {
        return Err(err("permission_denied", "approve the resolved absolute program path explicitly"));
    }
    let mut executable = Executable::open(&path)?;
    let identity = executable.fingerprint(Duration::from_secs(5), solidcraft_doc::progress::cancelled)?;
    let version = version(p, &executable, Duration::from_secs(5), solidcraft_doc::progress::cancelled)?;
    if !consent.version.is_empty() && consent.version != version {
        return Err(err("approval_needed", "program version differs from consent"));
    }
    Ok(Approval { name: p.name.clone(), path, version, identity: Some(identity) })
}
pub fn run(p: &Program, grant: &Approval, args: &[String], limit: Duration, cancelled: impl Fn() -> bool) -> Result<(Output, Scratch), Error> {
    available()?;
    if !valid_args(args) {
        return Err(err("invalid_input", "invalid program argument list"));
    }
    if p.name != grant.name {
        return Err(err("permission_denied", "program not granted"));
    }
    let began = Instant::now();
    let path = resolve(p).ok_or_else(|| err("approval_needed", "program no longer found; approve again"))?;
    let mut executable = Executable::open(&path)?;
    if path != grant.path || Some(executable.fingerprint(limit.saturating_sub(began.elapsed()), &cancelled)?) != grant.identity {
        return Err(err("approval_needed", "installed program changed; re-approve it in Plugins"));
    }
    if version(p, &executable, limit.saturating_sub(began.elapsed()), &cancelled)? != grant.version {
        return Err(err("approval_needed", "program version changed; re-approve it in Plugins"));
    }
    capture(&executable, args, limit.saturating_sub(began.elapsed()), cancelled)
}

/// Deterministic race injection, local to this invocation rather than global state.
#[cfg(all(test, target_os = "linux"))]
pub(super) fn capture_after_verification(path: &str, replace: impl FnOnce()) -> Result<(Output, Scratch), Error> {
    let mut executable = Executable::open(path)?;
    executable.fingerprint(Duration::from_secs(5), || false)?;
    replace();
    capture(&executable, &[], Duration::from_secs(5), || false)
}
