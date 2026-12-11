//! Installed local converters. Discovery never grants execution permission.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

const LIMIT: u64 = 64 * 1024;
/// A manifest and, when kept in preferences, the exact approved invocation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Converter {
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub extensions: Vec<String>,
    #[serde(default)]
    pub version: String,
    /// Host-recorded executable identity. Manifest values never grant approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Identity {
    pub size: u64,
    pub modified_ns: u128,
    pub sha256: String,
}
/// Reads the executable, never executes it. Used only on explicit approval and before launch.
pub fn approve(c: &Converter) -> Result<Converter, Failure> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    if !c.check() {
        return Err(failure(FailureKind::InvalidPath, "invalid converter declaration"));
    }
    let mut file = std::fs::File::open(&c.program).map_err(|e| failure(FailureKind::Unavailable, e))?;
    let before = file.metadata().map_err(|e| failure(FailureKind::Unavailable, e))?;
    let modified = before.modified().map_err(|e| failure(FailureKind::Unavailable, e))?;
    let mut hash = Sha256::new();
    let mut chunk = [0; 65536];
    loop {
        let n = file.read(&mut chunk).map_err(|e| failure(FailureKind::Unavailable, e))?;
        if n == 0 {
            break;
        }
        hash.update(&chunk[..n]);
    }
    let after = file.metadata().map_err(|e| failure(FailureKind::Unavailable, e))?;
    if before.len() != after.len() || after.modified().ok() != Some(modified) {
        return Err(failure(FailureKind::Unapproved, "program changed while reading; approve again"));
    }
    let mut chosen = c.clone();
    chosen.identity = Some(Identity {
        size: before.len(),
        modified_ns: modified.duration_since(std::time::UNIX_EPOCH).map_err(|e| failure(FailureKind::Unavailable, e))?.as_nanos(),
        sha256: format!("{:x}", hash.finalize()),
    });
    Ok(chosen)
}
fn declaration(c: &Converter) -> Converter {
    let mut c = c.clone();
    c.identity = None;
    c
}
impl Converter {
    pub fn check(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.len() <= 80
            && self.version.len() <= 128
            && safe_path(Path::new(&self.program))
            && Path::new(&self.program).is_file()
            && self.args.len() <= 32
            && self.args.iter().all(|a| a.len() <= 1024 && !a.contains('\0'))
            && !self.extensions.is_empty()
            && self.extensions.len() <= 32
            && self.extensions.iter().all(|e| !e.is_empty() && e.len() <= 32 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
    }
    pub fn accepts(&self, path: &str) -> bool {
        Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| self.extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
    }
}
static APPROVED: Mutex<Vec<Converter>> = Mutex::new(Vec::new());
/// Only the application calls this with the choices kept in preferences, never command parameters.
pub fn set_approved(chosen: &[Converter]) {
    *APPROVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = chosen.iter().filter(|c| c.check()).take(24).cloned().collect();
}
pub fn approved() -> Vec<Converter> {
    APPROVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}
pub fn is_approved(c: &Converter) -> bool {
    let Ok(current) = approve(c) else { return false };
    approved().iter().any(|a| a.identity.is_some() && *a == current)
}
fn safe_path(p: &Path) -> bool {
    p.is_absolute()
        && p.to_str().is_some()
        && !p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        && p.ancestors().all(|a| !std::fs::symlink_metadata(a).is_ok_and(|m| m.file_type().is_symlink()))
}
fn read_bounded(p: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    if !safe_path(p) {
        return Err(std::io::Error::other("unsafe path"));
    }
    let f = std::fs::File::open(p)?;
    if !f.metadata()?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(std::io::Error::other("file too large"));
    }
    Ok(bytes)
}
/// Explicit directories make discovery deterministic and testable. No recursive search.
pub fn discover_in(dirs: &[PathBuf], chosen: &[Converter]) -> Vec<Converter> {
    let mut out: Vec<_> = chosen.iter().filter(|c| c.check()).take(24).cloned().collect();
    for dir in dirs.iter().take(16) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.take(128).flatten() {
                let p = entry.path();
                if p.extension().is_none_or(|e| e != "json") {
                    continue;
                }
                if let Some(mut c) = read_bounded(&p).ok().and_then(|b| serde_json::from_slice::<Converter>(&b).ok()).filter(Converter::check) {
                    c.identity = None;
                    out.retain(|a| a.program != c.program || declaration(a) == c);
                    if !out.iter().any(|a| declaration(a) == c) && out.len() < 128 {
                        out.push(c);
                    }
                }
            }
        }
    }
    out
}
pub fn discover() -> Vec<Converter> {
    #[cfg(target_arch = "wasm32")]
    {
        Vec::new()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut dirs = Vec::new();
        #[cfg(target_os = "windows")]
        for key in ["APPDATA", "PROGRAMDATA"] {
            if let Some(p) = std::env::var_os(key) {
                dirs.push(PathBuf::from(p).join("SolidCraft/converters"));
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(p) = std::env::var_os("HOME") {
                dirs.push(PathBuf::from(p).join("Library/Application Support/SolidCraft/converters"));
            }
            dirs.push(PathBuf::from("/Library/Application Support/SolidCraft/converters"));
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            let user = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
            if let Some(p) = user {
                dirs.push(p.join("solidcraft/converters"));
            }
            dirs.extend([PathBuf::from("/usr/local/share/solidcraft/converters"), PathBuf::from("/usr/share/solidcraft/converters")]);
        }
        discover_in(&dirs, &approved())
    }
}
#[derive(Clone, Debug, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Unapproved,
    InvalidPath,
    Unavailable,
    Start,
    Exit,
    Timeout,
    Cancelled,
    Output,
    Report,
}
#[derive(Debug, thiserror::Error)]
#[error("converter {kind:?}: {detail}\n{stderr}")]
pub struct Failure {
    pub kind: FailureKind,
    pub detail: String,
    pub stderr: String,
}
fn failure(kind: FailureKind, detail: impl ToString) -> Failure {
    Failure { kind, detail: detail.to_string(), stderr: String::new() }
}
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    format: String,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    losses: Vec<String>,
}
/// Owns the output until its design has been read, then removes the entire scratch directory.
pub struct Converted {
    pub path: PathBuf,
    pub warnings: Vec<String>,
    pub losses: Vec<String>,
    pub partial: bool,
    dir: PathBuf,
}
impl Drop for Converted {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
/// Runs on the file worker. The caller supplies cancellation; no window-thread work happens here.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(c: &Converter, input: &Path, limit: std::time::Duration, cancelled: impl Fn() -> bool) -> Result<Converted, Failure> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };
    if !is_approved(c) {
        return Err(failure(FailureKind::Unapproved, "approve this converter in the desktop app first"));
    }
    if !c.check() || !safe_path(input) || !input.is_file() {
        return Err(failure(FailureKind::InvalidPath, "absolute UTF-8 regular input and program paths without symlinks are required"));
    }
    crate::io::vfs::check(input.to_str().unwrap_or_default()).map_err(|e| failure(FailureKind::InvalidPath, e))?;
    let program = crate::slicers::custom(&c.program)
        .filter(|p| p.command.len() == 1)
        .ok_or_else(|| failure(FailureKind::Unavailable, "converter executable is unavailable"))?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::fs::canonicalize(std::env::temp_dir()).map_err(|e| failure(FailureKind::Output, e))?;
    let mut converted = None;
    for _ in 0..128 {
        let dir = base.join(format!("solidcraft-convert-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => {
                converted = Some(Converted { path: dir.join("design.sc"), warnings: Vec::new(), losses: Vec::new(), partial: false, dir });
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failure(FailureKind::Output, e)),
        }
    }
    let mut converted = converted.ok_or_else(|| failure(FailureKind::Output, "no fresh output directory"))?;
    let report = converted.dir.join("report.json");
    let mut child = Command::new(program.program())
        .args(&c.args)
        .arg("--input")
        .arg(input)
        .arg("--output")
        .arg(&converted.path)
        .arg("--report")
        .arg(&report)
        .current_dir(&converted.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failure(FailureKind::Start, e))?;
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    if let Some(mut pipe) = child.stderr.take() {
        let tail = tail.clone();
        if let Err(e) = std::thread::Builder::new().name("converter-stderr".into()).spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut bytes = tail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                bytes.extend_from_slice(&chunk[..n]);
                let discard = bytes.len().saturating_sub(8192);
                bytes.drain(..discard);
            }
            let _ = done_tx.send(());
        }) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failure(FailureKind::Start, e));
        }
    }
    let start = std::time::Instant::now();
    let result = loop {
        if cancelled() {
            break Err(failure(FailureKind::Cancelled, "cancelled"));
        }
        if start.elapsed() >= limit {
            break Err(failure(FailureKind::Timeout, "time limit exceeded"));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                break match status.code() {
                    Some(0) => Ok(false),
                    Some(2) => Ok(true),
                    _ => Err(failure(FailureKind::Exit, status)),
                };
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(e) => break Err(failure(FailureKind::Exit, e)),
        }
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = done_rx.recv_timeout(std::time::Duration::from_millis(100));
    let stderr = || String::from_utf8_lossy(&tail.lock().unwrap_or_else(std::sync::PoisonError::into_inner)).into_owned();
    converted.partial = result.map_err(|mut e| {
        e.stderr = stderr();
        e
    })?;
    let validate = || -> Result<(Vec<String>, Vec<String>), Failure> {
        if !safe_path(&converted.path) || !converted.path.is_file() {
            return Err(failure(FailureKind::Output, "missing or unsafe design.sc"));
        }
        std::fs::File::open(&converted.path).map_err(|e| failure(FailureKind::Output, e))?;
        if std::fs::symlink_metadata(&report).is_ok() {
            let bytes = read_bounded(&report).map_err(|e| failure(FailureKind::Report, e))?;
            let r: Report = serde_json::from_slice(&bytes).map_err(|e| failure(FailureKind::Report, e))?;
            if r.format != "solidcraft.converter-report/1" {
                return Err(failure(FailureKind::Report, "unknown converter report format; expected solidcraft.converter-report/1"));
            }
            if converted.partial && r.losses.is_empty() {
                return Err(failure(FailureKind::Report, "partial conversion requires a report describing losses"));
            }
            if r.warnings.len() + r.losses.len() > 128 {
                return Err(failure(FailureKind::Report, "too many messages"));
            }
            return Ok((r.warnings, r.losses));
        }
        if converted.partial {
            return Err(failure(FailureKind::Report, "partial conversion requires a versioned loss report"));
        }
        Ok((Vec::new(), Vec::new()))
    };
    let (warnings, losses) = validate().map_err(|mut e| {
        e.stderr = stderr();
        e
    })?;
    converted.warnings = warnings;
    converted.losses = losses;
    Ok(converted)
}
#[cfg(target_arch = "wasm32")]
pub fn run(_: &Converter, _: &Path, _: std::time::Duration, _: impl Fn() -> bool) -> Result<Converted, Failure> {
    Err(failure(FailureKind::Unavailable, "converters need the desktop app; browsers cannot start local programs"))
}

/// Shared policy for file dialogs, drop, startup, Recent, and engine opens.
#[derive(Clone, Debug)]
pub enum OpenRoute {
    Native,
    Converter(Converter),
    NeedsConverter,
}
pub fn route(path: &str) -> OpenRoute {
    if crate::cmd::reads_natively(path) {
        return OpenRoute::Native;
    }
    match discover().into_iter().find(|c| c.accepts(path)) {
        Some(c) => OpenRoute::Converter(c),
        None => OpenRoute::NeedsConverter,
    }
}
pub fn open_extensions() -> Vec<String> {
    let mut exts: Vec<String> = crate::io::formats::open_extensions(true).into_iter().map(str::to_string).collect();
    for c in discover() {
        exts.extend(c.extensions);
    }
    exts.sort();
    exts.dedup();
    exts
}
pub const NEEDS_CONVERTER: &str = "This file needs an installed converter. Add and approve a converter for its extension in Preferences > General > Installed converters. Converters require the desktop app.";

/// A custom program supplies its own declaration next to the executable.
pub fn custom_declaration(program: &str) -> Result<Converter, Failure> {
    let path = Path::new(program).with_extension("converter.json");
    let bytes = read_bounded(&path).map_err(|e| failure(FailureKind::Unavailable, e))?;
    let mut c: Converter = serde_json::from_slice(&bytes).map_err(|e| failure(FailureKind::Report, e))?;
    c.identity = None;
    if c.program != program || !c.check() {
        return Err(failure(FailureKind::InvalidPath, "custom declaration must name the chosen program and its input extensions"));
    }
    Ok(c)
}
